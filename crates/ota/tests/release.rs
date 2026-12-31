//! A release on its way from the key to the unit: signed by this program, sent with the commands of the manual, and taken in by
//! the unit's own server.
#![cfg(unix)]
use web_page::{Hub, Input};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use velo_core::release::{self, Release};
use velo_core::update::{check, part_head};

const VERSION: &str = "1.2.3";

/// A folder like that of the project, for one test.
struct Folder(PathBuf);
impl Folder {
    fn new(name: &str) -> Self {
        let f = std::env::temp_dir().join(format!("velo-{name}-{}", std::process::id()));
        std::fs::create_dir_all(f.join("firmware")).unwrap();
        std::fs::create_dir_all(f.join("out")).unwrap();
        Folder(f)
    }
    fn at(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
    fn read(&self, name: &str) -> Vec<u8> {
        std::fs::read(self.at(name)).unwrap_or_else(|e| panic!("{name}: {e}"))
    }
    fn ota(&self, words: &[&str], key: Option<&str>) -> Output {
        let mut c = Command::new(env!("CARGO_BIN_EXE_ota"));
        c.args(words).current_dir(&self.0).env_remove("OTA_KEY");
        if let Some(k) = key {
            c.env("OTA_KEY", k);
        }
        c.output().unwrap()
    }
    /// The public half of a key, as the firmware has it.
    fn public(&self, name: &str) -> [u8; 32] {
        let t = String::from_utf8(self.read(name)).unwrap();
        std::array::from_fn(|i| u8::from_str_radix(&t[2 * i..2 * i + 2], 16).unwrap())
    }
    /// What a build leaves in `out`: a firmware that knows a public key, and its web page.
    fn build(&self, public: &str, page_of: &str) {
        let mut d = vec![0u8; 24 + 8 + 80_000];
        (d[0], d[1], d[12], d[23]) = (0xe9, 1, 9, 1);
        d[28..32].copy_from_slice(&80_000u32.to_le_bytes());
        d[32..36].copy_from_slice(&0xABCD_5432u32.to_le_bytes());
        d[48..53].copy_from_slice(VERSION.as_bytes());
        d[80..87].copy_from_slice(b"velo-fw");
        d[50_000..50_065].copy_from_slice(&self.read(public));
        d[60_000..60_000 + release::MARK.len()].copy_from_slice(release::MARK.as_bytes());
        d.resize(d.len() + 16 - d.len() % 16 + 32, 0);
        std::fs::write(self.at("out/velo-fw.bin"), d).unwrap();
        std::fs::write(self.at("out/velo-page.bin"), [&part_head("page", page_of)[..], b"the page"].concat()).unwrap();
    }
}
impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn said(o: &Output) -> String {
    [&o.stdout[..], &o.stderr].concat().iter().map(|b| *b as char).collect()
}

/// The unit's server with a rider who allows everything, and notes what was asked and what was installed.
struct Unit {
    address: String,
    hub: Arc<Hub>,
    /// The page or not, for each question.
    asked: Arc<Mutex<Vec<bool>>>,
    installed: Arc<Mutex<Vec<Vec<u8>>>>,
    stop: Arc<AtomicBool>,
    threads: Vec<std::thread::JoinHandle<()>>,
}
impl Unit {
    fn new(key: [u8; 32]) -> Self {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}/123456", l.local_addr().unwrap());
        let (hub, stop) = (Arc::new(Hub::default()), Arc::new(AtomicBool::new(false)));
        hub.program(VERSION, key);
        hub.version(VERSION.into());
        let (asked, installed) = (Arc::new(Mutex::new(vec![])), Arc::new(Mutex::new(vec![])));
        let server = std::thread::spawn({
            let (hub, stop) = (hub.clone(), stop.clone());
            move || web_page::serve(l, "123456", hub, stop, || {}).unwrap()
        });
        let rider = std::thread::spawn({
            let (hub, stop, asked, installed) = (hub.clone(), stop.clone(), asked.clone(), installed.clone());
            move || {
                while !stop.load(Relaxed) {
                    if let Some(p) = hub.take_permission() {
                        asked.lock().unwrap().push(p.page);
                        p.decide(Ok(()));
                    }
                    if let Some(mut u) = hub.take_update() {
                        let r = check(&mut *u.image, &u.signature, &key).map_err(String::from);
                        if r.is_ok() {
                            let mut d = vec![0; u.image.size()];
                            u.image.read(0, &mut d).unwrap();
                            installed.lock().unwrap().push(d);
                        }
                        hub.decide(r);
                        hub.not_installed();
                    }
                    std::thread::sleep(Duration::from_millis(5));
                }
            }
        });
        Unit { address, hub, asked, installed, stop, threads: vec![server, rider] }
    }
}
impl Drop for Unit {
    fn drop(&mut self) {
        self.stop.store(true, Relaxed);
        for t in self.threads.drain(..) {
            let _ = t.join();
        }
    }
}

/// The commands that the manual gives for a release, for another address.
fn manual(address: &str) -> Vec<String> {
    let t = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/MANUAL.md")).unwrap();
    let all: Vec<_> = t.lines().map(str::trim).filter(|l| l.starts_with("curl ")).map(|l| l.replace("https://192.168.1.50/123456", address)).collect();
    assert!(all.len() == 2 && all.iter().all(|l| l.contains(address)), "{all:?}");
    all
}

#[test]
fn a_release_is_sent_with_the_commands_of_the_manual_and_without_a_key() {
    let f = Folder::new("release");
    let made = f.ota(&["keygen", "release"], None);
    assert!(made.status.success(), "{}", said(&made));
    assert!(!said(&made).contains(String::from_utf8(f.read("keys/release-ota.key")).unwrap().trim()), "it shows no secret");
    assert!(!f.ota(&["keygen", "release"], None).status.success(), "a key is never replaced");
    f.build("firmware/release-ota.pub", VERSION);
    let image = f.read("out/velo-fw.bin");
    // GitHub has the key only as a secret.
    let key = String::from_utf8(f.read("keys/release-ota.key")).unwrap();
    std::fs::remove_dir_all(f.at("keys")).unwrap();
    assert!(!f.ota(&["sign", "out"], None).status.success());
    let signed = f.ota(&["sign", "out"], Some(&key));
    assert!(signed.status.success() && !said(&signed).contains(key.trim()), "{}", said(&signed));
    let files = ["out/velo-fw.bin", "out/velo-fw.sig", "out/velo-page.bin", "out/velo-page.sig"];
    let first = files.map(|n| f.read(n));
    assert!(first[0] == image, "the firmware itself stays as it was built");
    assert!(f.ota(&["sign", "out"], Some(&key)).status.success());
    assert!(files.map(|n| f.read(n)) == first, "signing again makes the same files");
    // What a unit finds that looks for the newest release by itself.
    let public = f.public("firmware/release-ota.pub");
    let list = f.read(&format!("out/{}", release::list_name(release::VARIANT)));
    let r = Release::read(&list, release::VARIANT, &public).unwrap();
    assert!(r.version == VERSION && r.image as usize == image.len() && r.page as usize == first[2].len());
    assert!(check(&mut &image[..], &r.signature, &public).is_ok());
    let there = release::file_names(release::VARIANT).map(|n| f.read(&format!("out/{n}")));
    assert!(there[0] == image && there[1] == first[2], "the same two files under names of their own");
    assert!(Release::read(&list, release::VARIANT, &[7; 32]).is_err());

    let u = Unit::new(f.public("firmware/release-ota.pub"));
    for (n, line) in manual(&u.address).iter().enumerate() {
        let r = Command::new("sh").args(["-c", line]).current_dir(f.at("out")).output().unwrap();
        assert!(r.status.success(), "{line}: {}", said(&r));
        assert_eq!(*u.asked.lock().unwrap(), [false, true][..=n], "{line}: the rider was asked once, and for the right file: {}", said(&r));
    }
    assert!(*u.installed.lock().unwrap() == [image]);
    let there = f.ota(&["page", &u.address], None);
    assert!(there.status.success(), "this program sends it without a key too: {}", said(&there));
    assert_eq!(*u.asked.lock().unwrap(), [false, true, true]);
    assert!(u.hub.next_input().is_some_and(|i| matches!(i, Input::Visitor(_))));
}

#[test]
fn a_unit_takes_only_what_belongs_to_its_firmware() {
    let f = Folder::new("strangers");
    assert!(f.ota(&["keygen"], None).status.success() && f.ota(&["keygen", "release"], None).status.success());
    f.build("firmware/release-ota.pub", VERSION);
    let key = String::from_utf8(f.read("keys/release-ota.key")).unwrap();
    assert!(f.ota(&["sign", "out"], Some(&key)).status.success());
    // With a build of one's own on the unit, the signatures of a release count for nothing, and the rider is not bothered.
    let own = Unit::new(f.public("firmware/ota.pub"));
    for line in manual(&own.address) {
        let r = Command::new("sh").args(["-c", &line]).current_dir(f.at("out")).output().unwrap();
        assert!(said(&r).contains("the signature is wrong"), "{line}: {}", said(&r));
    }
    assert!(own.asked.lock().unwrap().is_empty());
    // Whoever has the key of the unit can send the release all the same.
    let r = f.ota(&["page", &own.address], None);
    assert!(r.status.success(), "{}", said(&r));
    assert_eq!(*own.asked.lock().unwrap(), [true]);
    let other = Unit::new([7; 32]);
    let r = f.ota(&["page", &other.address], None);
    assert!(!r.status.success() && said(&r).contains("by cable") && other.asked.lock().unwrap().is_empty(), "{}", said(&r));
}

#[test]
fn nothing_is_signed_that_no_unit_would_take() {
    let f = Folder::new("signing");
    assert!(f.ota(&["keygen"], None).status.success() && f.ota(&["keygen", "release"], None).status.success());
    let release = String::from_utf8(f.read("keys/release-ota.key")).unwrap();
    f.build("firmware/ota.pub", VERSION);
    let r = f.ota(&["sign", "out"], Some(&release));
    assert!(!r.status.success() && said(&r).contains("another key"), "{}", said(&r));
    f.build("firmware/ota.pub", "1.2.4");
    let r = f.ota(&["sign", "out"], None);
    assert!(!r.status.success() && said(&r).contains("not the page of 1.2.3"), "{}", said(&r));
    for damaged in ["", "12", &release[2..], &release.replace(&release[..2], if &release[..2] == "00" { "01" } else { "00" })] {
        let r = f.ota(&["sign", "out"], Some(damaged));
        assert!(!r.status.success() && said(&r).contains("the key is damaged"), "{damaged}: {}", said(&r));
    }
    assert!(!f.at("out/velo-fw.sig").exists() && !f.at("out/velo-page.sig").exists());
    // A key as older versions wrote it.
    f.build("firmware/ota.pub", VERSION);
    let own = String::from_utf8(f.read("keys/ota.key")).unwrap();
    let raw: Vec<u8> = (0..64).map(|i| u8::from_str_radix(&own[2 * i..2 * i + 2], 16).unwrap()).collect();
    std::fs::write(f.at("keys/ota.key"), raw).unwrap();
    let r = f.ota(&["sign", "out"], None);
    assert!(r.status.success(), "{}", said(&r));
}
