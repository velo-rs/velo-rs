//! ota keygen                      makes the signing key (once): keys/ota.key and firmware/ota.pub
//! ota push ADDRESS [IMAGE]        asks to send a signed image, waits for installation and asks to send the page
//! ota page ADDRESS [FILE]         signs and sends the web page only; the unit keeps it on its storage chip
//!
//! ADDRESS is the one shown on the unit under Settings, Web page, such as http://192.168.1.50/123456
use ed25519_compact::{KeyPair, SecretKey, Seed};
use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::path::Path;
use std::time::{Duration, Instant};
use velo_core::update::{check, describe, part, part_head};

const KEY: &str = "keys/ota.key";
/// Built together with the firmware: see tools/pack_page.py.
const PAGE: &str = "velo-page.bin";
const PUB: &str = "firmware/ota.pub";
/// The unit checks the update, asks on its screen, and waits for somebody to say yes.
const ANSWER: Duration = Duration::from_secs(velo_core::consent::ASK_MS as u64 / 1000 + 60);

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let r = match args.as_slice() {
        ["keygen"] => keygen(),
        ["push", to] => push(to, "out/velo-fw.bin"),
        ["push", to, file] if !file.starts_with('-') => push(to, file),
        ["page", to] => address(to).and_then(|unit| page(&unit, &format!("out/{PAGE}"))),
        ["page", to, file] if !file.starts_with('-') => address(to).and_then(|unit| page(&unit, file)),
        _ => Err("ota keygen | ota push http://ADDRESS/CODE [IMAGE] | ota page http://ADDRESS/CODE [FILE]     (run it from the velo-rs folder)".into()),
    };
    if let Err(e) = r {
        eprintln!("{e}");
        std::process::exit(1);
    }
}

fn keygen() -> Result<(), String> {
    if Path::new(KEY).exists() {
        return Err(format!("{KEY} exists already. Units with firmware made for it accept only updates signed with it."));
    }
    let k = KeyPair::from_seed(Seed::generate());
    std::fs::create_dir_all("keys").map_err(|e| e.to_string())?;
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
    o.open(KEY).and_then(|mut f| f.write_all(&*k.sk)).map_err(|e| format!("{KEY}: {e}"))?;
    let hex: String = k.pk.iter().map(|b| format!("{b:02x}")).collect();
    std::fs::write(PUB, hex + "\n").map_err(|e| format!("{PUB}: {e}"))?;
    println!("made {KEY} (keep it private) and {PUB} (built into the firmware)");
    Ok(())
}

struct Unit {
    host: String,
    code: String,
}

fn offer(path: &str, size: usize, signature: &[u8], key: &SecretKey) -> String {
    let signed = key.sign(velo_core::update::offer(path, size, signature), None);
    let hex = |d: &[u8]| d.iter().map(|b| format!("{b:02x}")).collect::<String>();
    format!("Expect: 100-continue\r\nX-Signature: {}\r\nX-Offer: {}\r\n", hex(signature), hex(&*signed))
}

fn response(mut r: Vec<u8>) -> Result<(u16, Vec<u8>), String> {
    let status = std::str::from_utf8(r.get(9..12).unwrap_or(b"")).ok().and_then(|s| s.parse().ok()).ok_or("not the unit's answer")?;
    let at = r.windows(4).position(|w| w == b"\r\n\r\n").map_or(r.len(), |i| i + 4);
    Ok((status, r.split_off(at)))
}

impl Unit {
    fn ask(&self, method: &str, path: &str, extra: &str, body: &[u8], wait: Duration, then: Option<&str>) -> Result<(u16, Vec<u8>), String> {
        let at = if self.host.contains(':') { self.host.clone() } else { format!("{}:80", self.host) };
        let at = at.to_socket_addrs().map_err(|e| e.to_string())?.next().ok_or("unknown address")?;
        let e = |e: std::io::Error| e.to_string();
        let mut s = TcpStream::connect_timeout(&at, Duration::from_secs(4)).map_err(e)?;
        s.set_read_timeout(Some(wait)).map_err(e)?;
        s.set_write_timeout(Some(Duration::from_secs(20))).map_err(e)?;
        write!(s, "{method} /{}/{path} HTTP/1.1\r\nHost: {}\r\nContent-Length: {}\r\n{extra}\r\n", self.code, self.host, body.len()).map_err(e)?;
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
    let (host, code) = to.trim_start_matches("http://").trim_end_matches('/').split_once('/').ok_or("the address needs the code: http://ADDRESS/CODE")?;
    Ok(Unit { host: host.into(), code: code.into() })
}
fn key() -> Result<SecretKey, String> {
    let key = std::fs::read(KEY).map_err(|e| format!("{KEY}: {e}"))?;
    SecretKey::from_slice(&key).map_err(|_| "the key file is damaged".into())
}

/// Sends the web page, which has to be of the version that is running.
fn page(unit: &Unit, file: &str) -> Result<(), String> {
    let (status, b) = unit.ask("GET", "parts", "", b"", Duration::from_secs(8), None)?;
    if status != 200 {
        return Err("this version has its page in the firmware".into());
    }
    let there = String::from_utf8_lossy(&b).into_owned();
    let version = there.split(' ').nth(1).ok_or("not the unit's answer")?;
    let mut d = std::fs::read(file).map_err(|e| format!("{file}: {e}"))?;
    if !d.starts_with(&part_head("page", version)) {
        return Err(format!("{file} is not the page of {version}, which is on the unit"));
    }
    let key = key()?;
    let s = key.sign(&d, None);
    d.extend_from_slice(&*s);
    part(&d, "page", version, &key.public_key()).map_err(|e| format!("own check failed: {e}"))?;
    let mut tries = 0;
    let (status, b) = loop {
        tries += 1;
        match unit.ask("POST", "part", &offer("part", d.len(), &*s, &key), &d, ANSWER, None) {
            Err(e) if tries < 4 => {
                println!("{e}; once more");
                std::thread::sleep(Duration::from_secs(2));
            }
            r => break r?,
        }
    };
    println!("the web page, {} bytes: {}", d.len(), String::from_utf8_lossy(&b).trim());
    if status == 200 { Ok(()) } else { Err("the unit has no new page".into()) }
}

fn push(to: &str, image: &str) -> Result<(), String> {
    let unit = address(to)?;
    let mut d = std::fs::read(image).map_err(|e| format!("{image}: {e}"))?;
    let version = describe(&mut d).ok_or("this file is not a firmware image for the unit")?;
    let key = key()?;
    let signature = key.sign(&d, None);
    // The same check the unit will make.
    check(&mut d, &*signature, &key.public_key()).map_err(|e| format!("own check failed: {e}"))?;
    let before = unit.version()?;
    println!("on the unit: {before}\nsending: {version}, {} bytes", d.len());
    let headers = offer("update", d.len(), &*signature, &key);
    let t = Instant::now();
    // Until the unit has accepted it nothing is changed, so trying again does no harm.
    let mut tries = 0;
    let (status, b) = loop {
        tries += 1;
        match unit.ask("POST", "update", &headers, &d, ANSWER, Some("Sent. The unit asks on its screen. Tap Install there.")) {
            Ok((422, b)) if tries < 4 && b.starts_with(b"it did not arrive") => println!("it did not arrive completely; once more"),
            Err(e) if tries < 4 => {
                println!("{e}; once more");
                std::thread::sleep(Duration::from_secs(3));
                // If the answer was what got lost, the unit may be installing already.
                if unit.version().is_ok_and(|v| v != before) {
                    break (200, b"it is installed already".to_vec());
                }
            }
            r => break r?,
        }
    };
    println!("the unit says: {} ({:.0} s)", String::from_utf8_lossy(&b).trim(), t.elapsed().as_secs_f32());
    if status != 200 {
        return Err("nothing was changed".into());
    }
    println!("installing and restarting; the page comes back by itself");
    let t = Instant::now();
    std::thread::sleep(Duration::from_secs(8));
    while t.elapsed() < Duration::from_secs(90) {
        if let Ok(v) = unit.version() {
            // Before it restarts it may still answer with the old start number.
            if v != before {
                println!("back after {:.0} s: {v}", t.elapsed().as_secs_f32());
                let file = Path::new(image).with_file_name(PAGE);
                if file.exists() {
                    // The storage chip is ready a moment after the network.
                    std::thread::sleep(Duration::from_secs(2));
                    page(&unit, &file.to_string_lossy())?;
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
                let unit = Unit { host: listener.local_addr().unwrap().to_string(), code: "123456".into() };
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
                let headers = offer(path, 7, &[42; 64], &KeyPair::from_seed(Seed::new([1; 32])).sk);
                let (status, _) = unit.ask("POST", path, &headers, b"payload", Duration::from_secs(3), None).unwrap();
                assert_eq!(status, if allow { 200 } else { 422 });
                server.join().unwrap();
            }
        }
    }
}
