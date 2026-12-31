//! ota keygen                      makes the signing key (once): keys/ota.key and firmware/ota.pub
//! ota keygen release              the same for the releases: keys/release-ota.key and firmware/release-ota.pub
//! ota push ADDRESS [IMAGE]        asks to send a signed image, waits for installation and asks to send the page
//! ota page ADDRESS [FILE]         asks to send the web page only; the unit keeps it on its storage chip
//! ota sign FOLDER                 signs velo-fw.bin and velo-page.bin there, so that people without the key can send them, and
//!                                 makes the list that units look at on the internet, with the files as it calls them
//!
//! ADDRESS is the one shown on the unit under Settings, Web page, such as https://192.168.1.50/123456
use ed25519_compact::{KeyPair, SecretKey, Seed};
use std::io::{Read, Write};
use std::path::Path;
use std::time::{Duration, Instant};
use velo_core::release::{file_names, list_name, Release, MARKS, VARIANTS};
use velo_core::update::{check, describe, part, part_head};
use visit::Address;

const KEY: &str = "keys/ota.key";
const PUB: &str = "firmware/ota.pub";
/// The releases have a key of their own, so that nobody has to hand theirs to GitHub.
const RELEASE_KEY: &str = "keys/release-ota.key";
const RELEASE_PUB: &str = "firmware/release-ota.pub";
/// `ota sign` takes the key from here, if it is set: GitHub has it only as a secret, not as a file.
const KEY_VARIABLE: &str = "OTA_KEY";
const IMAGE: &str = "velo-fw.bin";
/// Built together with the firmware: see tools/pack_page.py.
const PAGE: &str = "velo-page.bin";
/// The unit checks the update, asks on its screen, and waits for somebody to say yes.
const ANSWER: Duration = Duration::from_secs(velo_core::consent::ASK_MS as u64 / 1000 + 60);

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let r = match args.as_slice() {
        ["keygen"] => keygen(KEY, PUB),
        ["keygen", "release"] => keygen(RELEASE_KEY, RELEASE_PUB),
        ["sign", folder] => sign(Path::new(folder)),
        ["push", to] => push(to, &Path::new("out").join(IMAGE)),
        ["push", to, file] if !file.starts_with('-') => push(to, Path::new(file)),
        ["page", to] => address(to).and_then(|unit| page(&unit, &Path::new("out").join(PAGE))),
        ["page", to, file] if !file.starts_with('-') => address(to).and_then(|unit| page(&unit, Path::new(file))),
        _ => Err("ota keygen [release] | ota push https://ADDRESS/CODE [IMAGE] | ota page https://ADDRESS/CODE [FILE] | ota sign FOLDER     (run it from the velo-rs folder)".into()),
    };
    if let Err(e) = r {
        eprintln!("{e}");
        std::process::exit(1);
    }
}

fn hex(d: &[u8]) -> String {
    d.iter().map(|b| format!("{b:02x}")).collect()
}

fn keygen(key: &str, public: &str) -> Result<(), String> {
    if Path::new(key).exists() {
        return Err(format!("{key} exists already. Units with firmware made for it accept only updates signed with it."));
    }
    let k = KeyPair::from_seed(Seed::generate());
    std::fs::create_dir_all("keys").map_err(|e| e.to_string())?;
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
    // As text, which a secret on GitHub has to be.
    o.open(key).and_then(|mut f| writeln!(f, "{}", hex(&*k.sk))).map_err(|e| format!("{key}: {e}"))?;
    std::fs::write(public, hex(&*k.pk) + "\n").map_err(|e| format!("{public}: {e}"))?;
    println!("made {key} (keep it private) and {public} (built into the firmware)");
    Ok(())
}

/// A key as `keygen` writes it. Older ones are the 64 bytes themselves.
fn secret(d: &[u8]) -> Result<SecretKey, String> {
    let text = std::str::from_utf8(d).map(str::trim).unwrap_or("").as_bytes();
    let read = |h: &[u8]| std::str::from_utf8(h).ok().and_then(|h| u8::from_str_radix(h, 16).ok());
    let bytes = if d.len() == 64 { Some(d.to_vec()) } else { text.chunks(2).map(read).collect() };
    let key = bytes.and_then(|b| SecretKey::from_slice(&b).ok()).ok_or("the key is damaged")?;
    // The second half is the public one. If it does not belong to the first, nothing signed with it would ever be accepted.
    key.validate_public_key(&key.public_key()).map_err(|_| "the key is damaged")?;
    Ok(key)
}
fn key() -> Result<SecretKey, String> {
    std::fs::read(KEY).map_err(|e| format!("{KEY}: {e}")).and_then(|d| secret(&d))
}

/// A file as it goes to the unit, with the signature of it and that of the offer to send it.
struct Signed {
    body: Vec<u8>,
    file: String,
    offer: String,
}
impl Signed {
    /// The web page carries its signature at its end too, because the unit keeps the two together.
    fn new(path: &str, mut body: Vec<u8>, key: &SecretKey) -> Self {
        let file = key.sign(&body, None);
        if path == "part" {
            body.extend_from_slice(&*file);
        }
        let offer = key.sign(velo_core::update::offer(path, body.len(), &*file), None);
        Signed { body, file: hex(&*file), offer: hex(&*offer) }
    }
    /// What comes with a release: the file and, beside it, its signatures.
    fn read(path: &str, file: &Path) -> Option<Self> {
        let (body, t) = (std::fs::read(file).ok()?, std::fs::read_to_string(file.with_extension("sig")).ok()?);
        let find = |name: &str| {
            let v = t.lines().find_map(|l| l.strip_prefix(name))?.trim();
            (v.len() == 128 && v.bytes().all(|b| b.is_ascii_hexdigit())).then(|| v.to_ascii_lowercase())
        };
        let s = Signed { file: find("X-Signature:")?, offer: find("X-Offer:")?, body };
        // A page that was made anew has no signature at its end: the other file is an old one.
        (path != "part" || s.body.last_chunk::<64>().is_some_and(|l| hex(l) == s.file)).then_some(s)
    }
    /// Also a file that curl takes with -H, so that nobody needs this program to send a release.
    fn headers(&self, end: &str) -> String {
        format!("Expect: 100-continue{end}X-Signature: {}{end}X-Offer: {}{end}", self.file, self.offer)
    }
}

/// The ways to offer a file: as it was signed for a release, and with the key in this folder. The unit looks at the signature
/// before it asks anybody, so the wrong one costs only a moment.
fn offers(path: &str, file: &Path) -> Result<Vec<Signed>, String> {
    let mut plain = std::fs::read(file).map_err(|e| format!("{}: {e}", file.display()))?;
    let mut v = Vec::new();
    if let Some(s) = Signed::read(path, file) {
        if path == "part" {
            plain.truncate(plain.len() - 64);
        }
        v.push(s);
    }
    match key() {
        Ok(k) => v.push(Signed::new(path, plain, &k)),
        Err(e) if v.is_empty() => return Err(e),
        Err(_) => {}
    }
    Ok(v)
}

/// Signs the firmware and the web page of a release. Whoever has the files can then send them to a unit with that firmware.
fn sign(folder: &Path) -> Result<(), String> {
    let key = match std::env::var(KEY_VARIABLE) {
        Ok(k) => secret(k.as_bytes()).map_err(|e| format!("{KEY_VARIABLE}: {e}"))?,
        Err(_) => key()?,
    };
    let public = key.public_key();
    let read = |name: &str| std::fs::read(folder.join(name)).map_err(|e| format!("{}: {e}", folder.join(name).display()));
    let mut image = read(IMAGE)?;
    let version = describe(&mut image).ok_or(format!("{IMAGE} is not a firmware image for the unit"))?;
    let own = hex(&*public);
    if !image.windows(own.len()).any(|w| w == own.as_bytes()) {
        return Err(format!("{IMAGE} was built for another key, and would not accept what is signed with this one"));
    }
    let mut page = read(PAGE)?;
    if Signed::read("part", &folder.join(PAGE)).is_some() {
        page.truncate(page.len() - 64); // signed before
    }
    if !page.starts_with(&part_head("page", &version)) {
        return Err(format!("{PAGE} is not the page of {version}"));
    }
    let (mut image, page) = (Signed::new("update", image, &key), Signed::new("part", page, &key));
    // The same checks the unit will make.
    let raw = |s: &str| (0..s.len()).step_by(2).filter_map(|i| u8::from_str_radix(&s[i..i + 2], 16).ok()).collect::<Vec<_>>();
    check(&mut image.body, &raw(&image.file), &public).and_then(|_| part(&page.body, "page", &version, &public)).map_err(|e| format!("own check failed: {e}"))?;
    for (name, s) in [(IMAGE, &image), (PAGE, &page)] {
        let file = folder.join(name);
        let write = |to: &Path, d: &[u8]| std::fs::write(to, d).map_err(|e| format!("{}: {e}", to.display()));
        if name == PAGE {
            write(&file, &s.body)?;
        }
        write(&file.with_extension("sig"), s.headers("\n").as_bytes())?;
    }
    // A unit that looks for the newest release reads this first.
    let has = |mark: &str| image.body.windows(mark.len()).any(|w| w == mark.as_bytes());
    let variant = match MARKS.map(has) {
        [true, false] => VARIANTS[0],
        [false, true] => VARIANTS[1],
        _ => return Err(format!("{IMAGE} does not say whether it is the standard or the developer build")),
    };
    let list = Release::list(variant, &version, image.body.len(), &image.file, page.body.len());
    let list = [&*list, &Release::end(&hex(&*key.sign(&list, None)))].concat();
    Release::read(list.as_bytes(), variant, &public).map_err(|e| format!("own check failed: {e}"))?;
    for (name, d) in file_names(variant).iter().zip([&image.body, &page.body]).chain([(&list_name(variant), &list.into_bytes())]) {
        std::fs::write(folder.join(name), d).map_err(|e| format!("{name}: {e}"))?;
    }
    println!("signed {IMAGE} and {PAGE} of {version}, the {variant} build, in {}", folder.display());
    Ok(())
}

struct Unit(Address);

fn response(mut r: Vec<u8>) -> Result<(u16, Vec<u8>), String> {
    let status = std::str::from_utf8(r.get(9..12).unwrap_or(b"")).ok().and_then(|s| s.parse().ok()).ok_or("not the unit's answer")?;
    let at = r.windows(4).position(|w| w == b"\r\n\r\n").map_or(r.len(), |i| i + 4);
    Ok((status, r.split_off(at)))
}

impl Unit {
    fn ask(&self, method: &str, path: &str, extra: &str, body: &[u8], wait: Duration, then: Option<&str>) -> Result<(u16, Vec<u8>), String> {
        let e = |e: std::io::Error| e.to_string();
        let mut s = self.0.connect(Duration::from_secs(4)).map_err(e)?;
        s.timeouts(wait, Duration::from_secs(20)).map_err(e)?;
        write!(s, "{method} /{}/{path} HTTP/1.1\r\nHost: {}\r\nContent-Length: {}\r\n{extra}\r\n", self.0.code, self.0.host(), body.len()).map_err(e)?;
        if extra.starts_with("Expect:") {
            let kind = if path == "part" { "web page" } else { "firmware" };
            println!("Waiting for permission to upload the {kind}. Tap Allow on the unit.");
            let mut first = Vec::new();
            while !first.ends_with(b"\r\n\r\n") && first.len() < 4096 {
                let mut byte = [0];
                s.read_exact(&mut byte).map_err(e)?;
                first.push(byte[0]);
            }
            if first != b"HTTP/1.1 100 Continue\r\n\r\n" {
                s.read_to_end(&mut first).map_err(e)?;
                let (status, msg) = response(first)?;
                return Ok((if status == 200 { 422 } else { status }, msg));
            }
            println!("Upload approved on the unit.");
        }
        for (i, part) in body.chunks(16 * 1024).enumerate() {
            s.write_all(part).map_err(|e| format!("sending stopped: {e}"))?;
            if i % 16 == 15 {
                println!("  sent {}%", (i + 1) * 16 * 1024 * 100 / body.len());
            }
        }
        if let Some(t) = then {
            println!("{t}");
        }
        let mut r = Vec::new();
        s.read_to_end(&mut r).map_err(|e| format!("no answer: {e}"))?;
        response(r)
    }
    /// The line in the log that says which version is running, and for how long.
    fn version(&self) -> Result<String, String> {
        let (status, b) = self.ask("GET", "version", "", b"", Duration::from_secs(5), None)?;
        if status == 200 { Ok(String::from_utf8_lossy(&b).trim().into()) } else { Err(format!("the unit says {status}: check the web page address and code")) }
    }
}

fn address(to: &str) -> Result<Unit, String> {
    Address::new(to).map(Unit).ok_or("the address needs the code: https://ADDRESS/CODE".into())
}

/// Offers a file until the unit takes it or says no. The unit changes nothing before it has accepted a whole file, so trying
/// again does no harm. `before` is what ran on it when an update began.
fn send(unit: &Unit, path: &str, file: &Path, before: &str, then: Option<&str>) -> Result<String, String> {
    const STRANGER: &str = "the signature is wrong";
    let mut said = String::new();
    for s in offers(path, file)? {
        let mut tries = 0;
        let (status, b) = loop {
            tries += 1;
            match unit.ask("POST", path, &s.headers("\r\n"), &s.body, ANSWER, then) {
                Ok((422, b)) if tries < 4 && b.starts_with(b"it did not arrive") => println!("it did not arrive completely; once more"),
                Err(e) if tries < 4 => {
                    println!("{e}; once more");
                    std::thread::sleep(Duration::from_secs(3));
                    // If the answer was what got lost, the unit may be installing already.
                    if path == "update" && unit.version().is_ok_and(|v| v != before) {
                        break (200, b"it is installed already".to_vec());
                    }
                }
                r => break r?,
            }
        };
        said = String::from_utf8_lossy(&b).trim().into();
        if status == 200 {
            return Ok(said);
        }
        if !said.ends_with(STRANGER) {
            break;
        }
    }
    println!("the unit says: {said}");
    Err(if said.ends_with(STRANGER) {
        format!("{} was signed with another key than the firmware on the unit wants. A release takes only releases, and your own build only what you signed: to change from one to the other, install it by cable.", file.display())
    } else {
        "nothing was changed".into()
    })
}

/// Sends the web page, which has to be of the version that is running.
fn page(unit: &Unit, file: &Path) -> Result<(), String> {
    let (status, b) = unit.ask("GET", "parts", "", b"", Duration::from_secs(8), None)?;
    if status != 200 {
        return Err("this version has its page in the firmware".into());
    }
    let there = String::from_utf8_lossy(&b).into_owned();
    let version = there.split(' ').nth(1).ok_or("not the unit's answer")?;
    let d = std::fs::read(file).map_err(|e| format!("{}: {e}", file.display()))?;
    if !d.starts_with(&part_head("page", version)) {
        return Err(format!("{} is not the page of {version}, which is on the unit", file.display()));
    }
    println!("the web page: {}", send(unit, "part", file, "", None)?);
    Ok(())
}

fn push(to: &str, image: &Path) -> Result<(), String> {
    let unit = address(to)?;
    let mut d = std::fs::read(image).map_err(|e| format!("{}: {e}", image.display()))?;
    let version = describe(&mut d).ok_or("this file is not a firmware image for the unit")?;
    let before = unit.version()?;
    println!("on the unit: {before}\nsending: {version}, {} bytes", d.len());
    let t = Instant::now();
    let said = send(&unit, "update", image, &before, Some("Sent. The unit asks on its screen. Tap Install there."))?;
    println!("the unit says: {said} ({:.0} s)", t.elapsed().as_secs_f32());
    println!("installing and restarting; the page comes back by itself");
    let t = Instant::now();
    std::thread::sleep(Duration::from_secs(8));
    while t.elapsed() < Duration::from_secs(90) {
        if let Ok(v) = unit.version() {
            // Before it restarts it may still answer with the old start number.
            if v != before {
                println!("back after {:.0} s: {v}", t.elapsed().as_secs_f32());
                let file = image.with_file_name(PAGE);
                if file.exists() {
                    // The storage chip is ready a moment after the network.
                    std::thread::sleep(Duration::from_secs(2));
                    page(&unit, &file)?;
                }
                return Ok(());
            }
        }
        std::thread::sleep(Duration::from_secs(1));
    }
    Err("the unit did not come back within 90 s. Look at its screen: its address may have changed.".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    #[test]
    fn no_file_bytes_before_an_explicit_continue() {
        for path in ["part", "update"] {
            for allow in [false, true] {
                let listener = TcpListener::bind("127.0.0.1:0").unwrap();
                let unit = address(&format!("http://{}/123456", listener.local_addr().unwrap())).unwrap();
                let server = std::thread::spawn(move || {
                    let (mut socket, _) = listener.accept().unwrap();
                    socket.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
                    let mut head = Vec::new();
                    while !head.ends_with(b"\r\n\r\n") {
                        let mut byte = [0];
                        socket.read_exact(&mut byte).unwrap();
                        head.push(byte[0]);
                    }
                    assert!(String::from_utf8(head).unwrap().contains("Expect: 100-continue"));
                    socket.set_read_timeout(Some(Duration::from_millis(100))).unwrap();
                    let mut body = [0; 7];
                    let err = socket.read(&mut body).unwrap_err();
                    assert!(matches!(err.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut));
                    if allow {
                        socket.write_all(b"HTTP/1.1 100 Continue\r\n\r\n").unwrap();
                        socket.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
                        socket.read_exact(&mut body).unwrap();
                        assert_eq!(&body, b"payload");
                        socket.write_all(b"HTTP/1.1 200 OK\r\n\r\n").unwrap();
                    } else {
                        socket.write_all(b"HTTP/1.1 422 Declined\r\n\r\ndeclined").unwrap();
                    }
                });
                let headers = Signed { body: vec![], file: hex(&[42; 64]), offer: hex(&[43; 64]) }.headers("\r\n");
                let (status, _) = unit.ask("POST", path, &headers, b"payload", Duration::from_secs(3), None).unwrap();
                assert_eq!(status, if allow { 200 } else { 422 });
                server.join().unwrap();
            }
        }
    }
}
