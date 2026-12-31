//! New versions of the program and of the page: signed, asked for on the unit, and checked before anything is replaced.
use super::*;

/// An image on the storage chip.
pub(super) struct Stored(File, usize);

impl Image for Stored {
    fn size(&self) -> usize {
        self.1
    }
    fn read(&mut self, at: usize, b: &mut [u8]) -> Result<(), &'static str> {
        self.0.seek(SeekFrom::Start(at as u64)).and_then(|_| self.0.read_exact(b)).map_err(|_| "it cannot be read from the storage chip")
    }
}

impl Hub {
    /// A release that has come from the internet, after a yes on the unit.
    pub fn stored_update(&self, l: &Library, len: usize, signature: Vec<u8>) -> std::io::Result<Upload> {
        Ok(Upload { image: Box::new(Stored(l.open_update()?, len)), signature, from: "GitHub".into(), agreed: true })
    }
}

/// Read only a signed offer. No allocation for the file, storage writes or body reads before a local yes.
pub(super) fn authorize(s: &Link, path: &str, head: &str, early: &[u8], hub: &Hub, stop: &AtomicBool) -> Result<(usize, Vec<u8>), &'static str> {
    use library::post::{sync_channel, RecvTimeoutError};
    if hub.installing.load(Relaxed) {
        return Err("another update is being installed");
    }
    if !early.is_empty() || header(head, "expect") != Some("100-continue") || header(head, "transfer-encoding").is_some() {
        return Err("use the current ota tool and wait for approval on the unit");
    }
    let page = path == "part";
    let max = if page { MAX_PART } else { MAX_IMAGE };
    let len = header(head, "content-length").and_then(|v| v.parse::<usize>().ok()).filter(|n| (1..=max).contains(n)).ok_or("the size is wrong")?;
    let signature = |name| header(head, name).and_then(update::signature).map(|s| s.to_vec());
    let file = signature("x-signature").ok_or("the signature is missing")?;
    let signed = signature("x-offer").ok_or("the offer is missing")?;
    let mut proof = update::Proof::new(&signed, &hub.program.lock().unwrap().1)?;
    proof.add(&update::offer(path, len, &file));
    proof.good()?;
    if page && len < 64 {
        return Err("it is too short");
    }
    let from = s.peer_addr().map_err(|_| "unknown sender")?.ip().to_string();
    let (answer, wait) = sync_channel(1);
    *hub.permission.lock().unwrap() = Some(Permission { page, bytes: len, from, answer });
    let start = Instant::now();
    while !stop.load(Relaxed) && start.elapsed() < Duration::from_millis(DECIDE_MS) {
        match wait.recv_timeout(Duration::from_millis(100)) {
            Ok(r) if !stop.load(Relaxed) => return r.map(|_| (len, file)),
            Err(RecvTimeoutError::Timeout) => continue,
            _ => break,
        }
    }
    hub.take_permission();
    Err("the unit did not approve the upload")
}

/// Takes in an approved update and waits for a separate installation decision.
pub(super) fn receive(s: &mut Link, len: usize, signature: Vec<u8>, hub: &Hub) -> std::io::Result<Result<String, String>> {
    // The unit lets go of its map as soon as it hears of an update, which takes a moment.
    hub.receiving.store(1, Relaxed);
    let mut file = hub.library.get().and_then(|l| l.new_update(len as u64));
    let mut image = Vec::new();
    if file.is_none() {
        if len > MAX_IN_MEMORY {
            drain(s, len)?;
            return Ok(Err("without the storage chip there is no room for it".into()));
        }
        // Downloads wait, and the map gives back what it can.
        let _claim = velo_core::memory::claim(velo_core::memory::User::Update, len);
        let mut tries = 0;
        while velo_core::memory::exactly(&mut image, len).is_err() {
            tries += 1;
            if tries > 30 {
                drain(s, len)?;
                return Ok(Err("there is not enough memory now: restart the unit and try again".into()));
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }
    // The chip likes large pieces.
    let mut part = vec![0u8; 32 << 10];
    let mut have = 0;
    // Wi-Fi may be gone for some seconds; that is no reason to give up.
    s.set_read_timeout(Some(Duration::from_secs(20)))?;
    let mut done = 0;
    while done < len {
        while have < part.len().min(len - done) {
            let most = part.len().min(len - done);
            match s.read(&mut part[have..most]) {
                Ok(n) if n > 0 => have += n,
                r => {
                    hub.log(&format!("update: stopped after {} of {len} bytes: {r:?}", done + have));
                    return Ok(Err("it did not arrive completely".into()));
                }
            }
        }
        match &mut file {
            Some(to) => {
                if let Err(e) = to.write_all(&part[..have]) {
                    hub.log(&format!("update: the storage chip: {e}"));
                    drain(s, len - done)?;
                    return Ok(Err("the storage chip does not take it".into()));
                }
            }
            None => image.extend_from_slice(&part[..have]),
        }
        (done, have) = (done + have, 0);
        hub.receiving.store((done * 99 / len).max(1) as u32, Relaxed);
    }
    let image: Box<dyn Image + Send> = match file {
        Some(to) => {
            let there = to.sync_all().and_then(|_| {
                drop(to);
                hub.library.get().ok_or(std::io::ErrorKind::NotFound)?.open_update()
            });
            match there {
                Ok(f) => Box::new(Stored(f, len)),
                Err(e) => return Ok(Err(format!("the storage chip does not take it: {e}"))),
            }
        }
        None => Box::new(image),
    };
    *hub.verdict.lock().unwrap() = None;
    let from = s.peer_addr().map_or("?".into(), |a| a.ip().to_string());
    *hub.update.lock().unwrap() = Some(Upload { image, signature, from, agreed: false });
    let v = hub.verdict.lock().unwrap();
    let (mut v, _) = hub.decided.wait_timeout_while(v, Duration::from_millis(DECIDE_MS), |v| v.is_none()).unwrap();
    Ok(v.take().unwrap_or(Err("the unit did not decide in time".into())))
}
