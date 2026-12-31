//! The newest release, from GitHub: its list, and its files after a yes. What it says and offers is in `velo_core::release`.
use crate::http::Stream;
use crate::net::Worker;
use crate::tiles::clock;
use crate::{Event, HUB};
use library::letters::Arriving;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::Duration;
use velo_core::memory::{self, User};
use velo_core::net::NetEvent;
use velo_core::release::{list_name, Release, MAX_LIST, VARIANT};

/// In the emulator a program on the computer plays GitHub; which address it has can be said when that firmware is built.
#[cfg(feature = "emulator")]
const RELEASES: &str = match option_env!("VELO_RELEASES") {
    Some(at) => at,
    None => "http://10.0.2.2:8099/releases",
};
#[cfg(not(feature = "emulator"))]
use velo_core::release::RELEASES;
use velo_core::say;

const NO_ANSWER: &str = "GitHub does not answer";
/// GitHub sends one on twice: to the release, and to the server that has the files.
const HOPS: u32 = 5;

/// Whether this program was made for the key that the releases are signed with.
pub fn takes_releases() -> bool {
    cfg!(feature = "emulator") || include_str!("../ota.pub").trim() == include_str!("../release-ota.pub").trim()
}

/// A file of a release from this byte on. The address it ends at is good for some minutes only, so each try begins at GitHub.
fn open(url: &str, from: u64) -> Result<Stream, String> {
    let mut url = String::from(url);
    for _ in 0..HOPS {
        let s = Stream::open(&url, from, None, "", None)?;
        match s.head.status {
            200 | 206 => return Ok(s),
            301 | 302 | 303 | 307 | 308 if cfg!(feature = "emulator") || s.head.moved.starts_with("https://") => url = s.head.moved.clone(),
            n => return Err(format!("answer {n}")),
        }
    }
    Err("sent on too often".into())
}

struct Line(Stream);
impl Arriving for Line {
    fn next(&mut self) -> Result<&[u8], String> {
        self.0.read()
    }
}

impl Worker {
    pub fn newest(&mut self) -> Result<Box<Release>, String> {
        let began = clock();
        let mut s = open(&format!("{RELEASES}/latest/download/{}", list_name(VARIANT)), 0).map_err(|e| {
            log!("release: {e}");
            if e == "answer 404" { "there is no release with updates for this unit yet" } else { NO_ANSWER }
        })?;
        let size = s.head.size as usize;
        if size > MAX_LIST {
            return Err("the list of the release is damaged".into());
        }
        let list = s.all(size).map_err(|e| {
            log!("release: {e}");
            NO_ANSWER
        })?;
        let r = Release::read(&list, VARIANT, &crate::updates::update_key())?;
        log!("release: {} is the newest, found in {} ms", r.version, (clock() - began) / 1000);
        Ok(Box::new(r))
    }

    /// Fetches both files, and hands the firmware to the main program, which installs it.
    pub fn release(&mut self, r: &Release, stop: &AtomicBool) -> Result<(), String> {
        let library = self.library.clone().ok_or("The storage chip is not available")?;
        let _claim = memory::claim(User::Update, r.page as usize + (100 << 10));
        self.bluetooth.off();
        self.lines.clear();
        let _fast = crate::clocks::Hurry::now();
        let (began, mut told) = (clock(), 0);
        let mut start = |url: &str, from: u32| {
            let s = open(url, from as u64)?;
            Ok((if s.head.status == 206 { from } else { 0 }, Box::new(Line(s)) as Box<dyn Arriving>))
        };
        let total = r.bytes() as usize / 1000;
        let mut each = |n: u32| {
            if clock() - told > 500_000 {
                told = clock();
                let done = n as usize / 1000;
                self.tell(NetEvent::Progress { done, total, bytes: n as usize });
                self.meanwhile();
            }
            !stop.load(Relaxed)
        };
        let mut wait = |tries: u32| {
            log!("release: it broke off, try {tries}");
            Stream::other_server();
            std::thread::sleep(Duration::from_millis(500 * tries as u64));
        };
        let at = r.addresses(RELEASES, VARIANT);
        library.fetch_release(r, &at, &crate::updates::update_key(), &mut start, &mut each, &mut wait).map_err(|e| {
            log!("release: {e}");
            if e.starts_with("answer") || e.contains("connection") { NO_ANSWER.into() } else { e }
        })?;
        log!("release: {} KB in {:.1} s", total, (clock() - began) as f32 / 1e6);
        let up = HUB.stored_update(&library, r.image as usize, r.signature.to_vec()).map_err(|e| say!("The storage chip: {}", e))?;
        // The download is over before the installation begins.
        self.tell(NetEvent::Finished(Ok(r.version.clone())));
        let _ = self.events.send(Event::Release(up));
        Ok(())
    }
}
