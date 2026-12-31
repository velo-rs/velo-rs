use super::*;
use std::net::{TcpListener, TcpStream};
use std::thread;

fn start(code: &'static str) -> (Arc<Hub>, String, Arc<AtomicBool>, thread::JoinHandle<()>) {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let at = l.local_addr().unwrap().to_string();
    let (hub, stop) = (Arc::new(Hub::default()), Arc::new(AtomicBool::new(false)));
    let (h, st) = (hub.clone(), stop.clone());
    (hub, at, stop, thread::spawn(move || serve(l, code, h, st, || {}).unwrap()))
}
fn ask(at: &str, request: &str) -> Vec<u8> {
    let mut s = TcpStream::connect(at).unwrap();
    s.write_all(format!("{request} HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n").as_bytes()).unwrap();
    let mut b = Vec::new();
    s.read_to_end(&mut b).unwrap();
    b
}
fn body(r: &[u8]) -> &[u8] {
    let i = r.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
    &r[i + 4..]
}

#[test]
fn no_tab_has_the_name_of_something_on_the_page() {
    // The address ends in the name of the open tab, and a browser scrolls to what is called so.
    let page = include_str!("page.html");
    let tabs: Vec<&str> = page.split("data-t=\"").skip(1).map(|t| t.split('"').next().unwrap()).collect();
    assert!(tabs.len() > 5 && tabs.contains(&"screen"));
    for t in tabs {
        assert!(!page.contains(&format!(" id=\"{t}\"")), "{t}");
    }
}

fn signing_key() -> ed25519_compact::KeyPair {
    ed25519_compact::KeyPair::from_seed(ed25519_compact::Seed::new([1; 32]))
}

fn transfer(hub: &Hub, at: &str, path: &str, signature: &[u8], len: usize, data: &[u8], accept: bool) -> String {
    use std::io::{BufRead, BufReader};
    let hex = |d: &[u8]| d.iter().map(|b| format!("{b:02x}")).collect::<String>();
    let signed = signing_key().sk.sign(update::offer(path, len, signature), None);
    let mut s = TcpStream::connect(at).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    write!(s, "POST /123456/{path} HTTP/1.1\r\nExpect: 100-continue\r\nContent-Length: {len}\r\nX-Signature: {}\r\nX-Offer: {}\r\n\r\n", hex(signature), hex(&*signed)).unwrap();
    let mut reply = BufReader::new(s);
    let start = Instant::now();
    reply.get_ref().set_nonblocking(true).unwrap();
    loop {
        if let Some(p) = hub.take_permission() {
            assert_eq!((p.page, p.bytes), (path == "part", len));
            assert!(hub.receiving().is_none() && hub.take_update().is_none());
            assert_eq!(reply.get_ref().peek(&mut [0]).unwrap_err().kind(), std::io::ErrorKind::WouldBlock);
            p.decide(if accept { Ok(()) } else { Err("declined") });
            break;
        }
        if reply.get_ref().peek(&mut [0]).is_ok() { break; }
        assert!(start.elapsed() < Duration::from_secs(5));
        thread::sleep(Duration::from_millis(2));
    }
    reply.get_ref().set_nonblocking(false).unwrap();
    let mut out = String::new();
    reply.read_line(&mut out).unwrap();
    if out == "HTTP/1.1 100 Continue\r\n" {
        assert!(accept);
        out.clear();
        reply.read_line(&mut out).unwrap();
        assert_eq!(out, "\r\n");
        out.clear();
        let _ = reply.get_mut().write_all(data);
        let _ = reply.get_ref().shutdown(std::net::Shutdown::Write);
    }
    let _ = reply.read_to_string(&mut out);
    out
}

#[test]
fn both_uploads_wait_for_the_unit_before_receiving_anything() {
    let (hub, at, stop, t) = start("123456");
    hub.program("1.0.0", *signing_key().pk);
    for path in ["part", "update"] {
        let old = ask(&at, &format!("POST /123456/{path}"));
        assert!(old.starts_with(b"HTTP/1.1 422"));
        let result = transfer(&hub, &at, path, &[2; 64], 4096, &[], false);
        assert!(result.ends_with("declined"), "{result}");
        assert!(hub.receiving().is_none() && hub.take_update().is_none() && hub.page.lock().unwrap().is_none());
    }
    hub.program("1.0.0", *ed25519_compact::KeyPair::from_seed(ed25519_compact::Seed::new([2; 32])).pk);
    assert!(transfer(&hub, &at, "part", &[2; 64], 4096, &[], false).ends_with("signature is wrong"));
    stop.store(true, Relaxed);
    t.join().unwrap();
}

#[test]
fn screen_text_and_input() {
    let (hub, at, stop, t) = start("123456");
    assert!(ask(&at, "GET /123456").starts_with(b"HTTP/1.1 302"));
    // Without the page itself, there is one that says so.
    let bare = String::from_utf8(ask(&at, "GET /123456/")).unwrap();
    assert!(bare.contains("\r\n\r\n<!doctype html>") && bare.contains("ota page"));
    assert_eq!(bare.contains("href=\"log\""), velo_core::dev::ENABLED, "no link to what is not there");
    hub.log("one");
    hub.log("two");
    hub.figures("fps 9".into());
    let response = ask(&at, "GET /123456/text?1");
    if velo_core::dev::ENABLED {
        assert_eq!(body(&response), b"2\n1\ntwo\nfps 9");
    } else {
        assert!(response.starts_with(b"HTTP/1.1 404"));
    }
    // What is for developers answers only in their build.
    for request in ["GET /123456/log", "POST /123456/delete-log", "POST /123456/profile?start", "POST /123456/lines?0"] {
        assert_eq!(!ask(&at, request).starts_with(b"HTTP/1.1 404"), velo_core::dev::ENABLED, "{request}");
    }
    let h = hub.clone();
    let painter = thread::spawn(move || {
        while !h.wanted() {
            thread::sleep(Duration::from_millis(1));
        }
        let mut px = vec![7u16; SCREEN_W * SCREEN_H];
        px[300] = 9;
        h.publish(&px);
    });
    let r = ask(&at, "GET /123456/screen");
    painter.join().unwrap();
    let mut px = Vec::new();
    for r in body(&r).chunks(3) {
        px.extend(std::iter::repeat_n(u16::from_le_bytes([r[1], r[2]]), r[0] as usize));
    }
    assert!(px.len() == SCREEN_W * SCREEN_H && px[300] == 9 && px[299] == 7 && px[301] == 7);
    ask(&at, "POST /123456/input?touch=10,20;999,-5");
    ask(&at, "POST /123456/input?touch=");
    ask(&at, "POST /123456/input?left");
    ask(&at, "GET /123456/input?right");
    ask(&at, "POST /123456/input?touch=a,b");
    assert_eq!(hub.next_input(), Some(Input::Visitor("127.0.0.1".into())), "somebody new");
    assert_eq!(hub.next_input(), Some(Input::Touch(vec![(10, 20), (239, 0)])));
    assert_eq!(hub.next_input(), Some(Input::Touch(vec![])));
    assert_eq!(hub.next_input(), Some(Input::Button(Button::Left)));
    assert_eq!(hub.next_input(), None);
    stop.store(true, Relaxed);
    t.join().unwrap();
}

#[test]
fn an_update_is_handed_over_whole_and_the_answer_comes_back() {
    let (hub, at, stop, t) = start("123456");
    hub.version("1.0.0".into());
    assert_eq!(body(&ask(&at, "GET /123456/version")), b"1.0.0");
    hub.program("1.0.0", *signing_key().pk);
    let send = |sig: &[u8], len: usize, data: &[u8]| transfer(&hub, &at, "update", sig, len, data, true);
    let data: Vec<u8> = (0..300_000u32).map(|i| (i * 7) as u8).collect();
    let sig = [0xab; 64];
    assert!(send(&[], data.len(), &data).contains("signature is missing"));
    assert!(send(&sig, MAX_IMAGE + 1, b"").contains("size is wrong"));
    assert!(send(&sig, data.len(), &data[..1000]).contains("completely"));
    assert!(hub.take_update().is_none());
    for ok in [true, false] {
        let (h, d) = (hub.clone(), data.clone());
        let unit = thread::spawn(move || {
            let u = loop {
                if let Some(u) = h.take_update() {
                    break u;
                }
                thread::sleep(Duration::from_millis(2));
            };
            let mut u = u;
            let mut got = vec![0; u.image.size()];
            u.image.read(0, &mut got).unwrap();
            assert!(got == d && u.signature == [0xab; 64]);
            h.decide(if ok { Ok("fine".into()) } else { Err("no thanks".into()) });
        });
        let r = send(&sig, data.len(), &data);
        unit.join().unwrap();
        assert!(if ok { r.starts_with("HTTP/1.1 200") && r.ends_with("fine") } else { r.starts_with("HTTP/1.1 422") && r.ends_with("no thanks") }, "{r}");
        if ok {
            // While it is being installed no other one may take its place.
            assert!(send(&sig, data.len(), &data).ends_with("another update is being installed"));
            hub.not_installed();
        }
    }
    assert!(hub.receiving().is_none());
    stop.store(true, Relaxed);
    t.join().unwrap();
}

#[test]
fn the_page_and_an_update_lie_on_the_storage_chip() {
    use ed25519_compact::{KeyPair, Seed};
    let (ours, theirs) = (KeyPair::from_seed(Seed::new([1; 32])), KeyPair::from_seed(Seed::new([2; 32])));
    let part = |k: &KeyPair, version: &str| {
        let mut d = update::part_head(PART, version);
        d.extend_from_slice(b"the page");
        let s = k.sk.sign(&d, None);
        d.extend_from_slice(&*s);
        d
    };
    let dir = std::env::temp_dir().join(format!("velo-parts-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    for run in 0..3 {
        let (hub, at, stop, t) = start("123456");
        hub.program("1.0.0", *ours.pk);
        if run > 0 {
            hub.set_library(Arc::new(Library::new(&dir, |_| Some((4 << 30, 3 << 30)))));
        }
        let there = || String::from_utf8_lossy(body(&ask(&at, "GET /123456/parts"))).into_owned();
        let page = |b: &[u8]| transfer(&hub, &at, "part", b.get(b.len().wrapping_sub(64)..).unwrap_or(&[0; 64]), b.len(), b, true);
        // The third time it is still there from the second.
        assert_eq!(there(), if run == 2 { "page 1.0.0 there\n" } else { "page 1.0.0 missing\n" });
        for (bad, why) in [(part(&theirs, "1.0.0"), "signature is wrong"), (part(&ours, "1.0.1"), "another version"), (vec![1; 9], "too short")] {
            assert!(page(&bad).ends_with(why), "{why}");
        }
        if run < 2 {
            assert!(page(&part(&ours, "1.0.0")).starts_with("HTTP/1.1 200"));
        }
        assert_eq!(body(&ask(&at, "GET /123456/")), b"the page");
        // More than memory would take, but there is the chip.
        let image: Vec<u8> = (0..MAX_IN_MEMORY as u32 + 77_777).map(|i| (i >> 5) as u8 ^ i as u8).collect();
        let h = hub.clone();
        let unit = thread::spawn(move || {
            for _ in 0..2500 {
                if let Some(mut u) = h.take_update() {
                    let mut b = vec![0; 100_000];
                    u.image.read(3_000_000, &mut b).unwrap();
                    assert!(u.image.read(u.image.size() - 5, &mut [0; 6]).is_err());
                    h.decide(Ok(format!("{} bytes", u.image.size())));
                    return Some(b);
                }
                thread::sleep(Duration::from_millis(2));
            }
            None
        });
        let r = transfer(&hub, &at, "update", &[0xab; 64], image.len(), &image, true);
        if run == 0 {
            assert!(r.ends_with("there is no room for it"), "{r}");
            assert!(hub.take_update().is_none() && hub.receiving().is_none());
        } else {
            assert!(r.ends_with(&format!("{} bytes", image.len())), "{r}");
            assert!(unit.join().unwrap().unwrap() == image[3_000_000..3_100_000]);
        }
        stop.store(true, Relaxed);
        t.join().unwrap();
    }
    assert!(dir.join("VELO/PROGRAM/update.part").exists());
    Library::new(&dir, |_| None).tidy();
    assert!(!dir.join("VELO/PROGRAM/update.part").exists() && dir.join("VELO/PROGRAM/page.vprt").exists());
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn maps_are_uploaded_listed_saved_and_deleted() {
    let (hub, at, stop, t) = start("123456");
    let dir = std::env::temp_dir().join(format!("velo-page-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("FITS")).unwrap();
    std::fs::write(dir.join("FITS/secret.fit"), b"where I ride").unwrap();
    assert_eq!(body(&ask(&at, "GET /123456/storage")), b"null");
    let l = Arc::new(Library::new(&dir, |_| Some((4 << 30, 3 << 30))));
    hub.set_library(l.clone());
    let mut m = velo_core::online::MemoryStore(vec![0; 1 << 16]);
    let plan = velo_core::online::Plan::around(velo_core::geo::Pt::from_lat_lon(47.0, 11.0), 3.0);
    let n = velo_core::online::Download::new(&mut m, plan, vec![], 0).unwrap().finish().unwrap();
    let file = m.0[..n].to_vec();
    let post = |q: &str, b: &[u8]| {
        let mut s = TcpStream::connect(&at).unwrap();
        s.write_all(format!("POST /123456/{q} HTTP/1.1\r\nContent-Length: {}\r\n\r\n", b.len()).as_bytes()).unwrap();
        let _ = s.write_all(b);
        let _ = s.shutdown(std::net::Shutdown::Write);
        let mut r = Vec::new();
        let _ = s.read_to_end(&mut r);
        String::from_utf8_lossy(&r).into_owned()
    };
    let map = |name: &str, b: &[u8]| post("maps", &[library::parcel::head(library::parcel::What::Map, name, b.len() as u32), b.to_vec()].concat());
    assert!(map("Übersee \"1\"", &file).contains("422"), "quotes cannot be in a file name");
    assert!(map("Übersee 1", &file).ends_with("1 files"));
    assert!(map("broken", &file[..n - 9]).contains("422") && map("../../FITS/x", &file).contains("422"));
    assert!(post("maps", b"").ends_with("0 files"));
    assert!(post("map?x", &file).contains("404"));
    // The table about the battery: there once something was written.
    assert!(ask(&at, "GET /123456/battery").starts_with(b"HTTP/1.1 404"));
    l.append_battery("1798000300,300,96,95,4168,0,20,100,0,26\n").unwrap();
    assert!(body(&ask(&at, "GET /123456/battery")).ends_with(b"busy\n1798000300,300,96,95,4168,0,20,100,0,26\n"));
    let list = String::from_utf8(body(&ask(&at, "GET /123456/storage")).to_vec()).unwrap();
    assert!(list.contains("\"name\":\"Übersee 1\"") && list.contains("{\"name\":\"FITS\",\"bytes\":12,\"files\":1}"), "{list}");
    assert!(!list.contains("secret"), "no names of the rider's files");
    assert_eq!(body(&ask(&at, "GET /123456/map?%C3%9Cbersee%201")), file);
    // Routes come as GPX and go as GPX.
    let gpx = "<gpx><trk><name>x</name><trkseg><trkpt lat=\"47.0\" lon=\"11.0\"><ele>600</ele></trkpt><trkpt lat=\"47.01\" lon=\"11.0\"><ele>650.5</ele></trkpt></trkseg></trk></gpx>";
    assert!(post("route?Sunday%20loop", gpx.as_bytes()).ends_with("Sunday loop"));
    assert!(post("route?Sunday%20loop", gpx.as_bytes()).ends_with("Sunday loop (2)"));
    assert!(post("route?bad", b"<html>").contains("422"));
    let back = String::from_utf8(body(&ask(&at, "GET /123456/route?Sunday%20loop")).to_vec()).unwrap();
    assert!(back.contains("lat=\"47.01") && back.contains("<ele>650.5</ele>"), "{back}");
    assert!(post("find?%20", b"").contains("422") && post("find?Col%20de%20la%20Forcl%C3%A2z%0a", b"").contains("200"));
    assert!(std::iter::from_fn(|| hub.next_input()).any(|i| i == Input::Find("Col de la Forclâz".into())));
    assert!(post("ride?nothing", b"").contains("422") && post("ride?%3CSunday%20loop", b"").contains("200"));
    assert!(std::iter::from_fn(|| hub.next_input()).any(|i| i == Input::Ride("<Sunday loop".into())));
    assert!(post("rename-route?Sunday%20loop", "Zum Übungsberg".as_bytes()).ends_with("the route is now called Zum Übungsberg"));
    assert!(std::iter::from_fn(|| hub.next_input()).any(|i| i == Input::Renamed("Sunday loop".into(), "Zum Übungsberg".into())));
    assert!(post("rename-route?Sunday%20loop", b"x").contains("422") && post("rename-route?Zum%20%C3%9Cbungsberg", b"sunday loop (2)").contains("422"));
    assert!(post("rename-route?Zum%20%C3%9Cbungsberg", b"\xff\xfe").contains("422") && post("rename-route?Zum%20%C3%9Cbungsberg", &[b'a'; 500]).contains("422"));
    assert!(post("rename-route?Zum%20%C3%9Cbungsberg", b"Sunday loop").contains("200"));
    assert!(post("delete-route?Sunday%20loop", b"").contains("200") && l.routes().len() == 1);
    // Regions: asked for when missing, listed when there.
    assert_eq!(body(&ask(&at, "GET /123456/regions")), b"null");
    assert_eq!(body(&ask(&at, "GET /123456/outline?corse")), b"null");
    let asked: Vec<Input> = std::iter::from_fn(|| hub.next_input()).filter(|i| !matches!(i, Input::StorageChanged | Input::Renamed(..))).collect();
    assert_eq!(asked, [Input::Regions, Input::Outline("corse".into())]);
    l.save_outline(&Outline::parse("corse", "Corse", "x\n1\n 8.5 41.3\n 9.6 41.3\n 9.6 43.1\nEND\nEND\n").unwrap()).unwrap();
    let o = String::from_utf8(body(&ask(&at, "GET /123456/outline?corse")).to_vec()).unwrap();
    assert!(o.starts_with(&format!("{{\"id\":\"corse\",\"name\":\"Corse\",\"share\":{},\"land\":\"M268.", velo_core::map::share("corse"))) && o.contains("Z\",\"water\":null,\"squares\":[["), "{o}");
    // The page comes back for the coasts every few seconds; the unit is asked for them once a minute.
    assert_eq!(hub.next_input(), None);
    let mut whole = l.whole_outline("corse").unwrap();
    whole.water = Some(vec![]);
    l.save_outline(&whole).unwrap();
    assert!(String::from_utf8(body(&ask(&at, "GET /123456/outline?corse")).to_vec()).unwrap().contains("\"water\":[],"));
    assert!(["whole-size?corse", "whole?corse", "update-whole?corse"].iter().all(|w| post(w, b"").contains("200")));
    assert_eq!([hub.next_input(), hub.next_input(), hub.next_input()].map(Option::unwrap), [Input::WholeSize("corse".into()), Input::Whole("corse".into(), false), Input::Whole("corse".into(), true)]);
    assert!(post("square?268,190", b"").contains("200") && post("square?9999,1", b"").contains("404"));
    assert_eq!(hub.next_input(), Some(Input::GetSquare((268, 190))));
    for q in ["..%2F..%2FFITS%2Fsecret", "../../FITS/secret.fit", "secret.fit"] {
        assert!(ask(&at, &format!("GET /123456/map?{q}")).starts_with(b"HTTP/1.1 404"));
    }
    assert!(post("delete?%C3%9Cbersee%201", b"").contains("200") && l.list().is_empty());
    assert_eq!(std::fs::read(dir.join("FITS/secret.fit")).unwrap(), b"where I ride");
    stop.store(true, Relaxed);
    t.join().unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_setup_goes_both_ways_and_nonsense_does_no_harm() {
    let (hub, at, stop, t) = start("123456");
    let send = |head: &str, b: &[u8]| {
        let mut s = TcpStream::connect(&at).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let _ = s.write_all(head.as_bytes()).and_then(|_| s.write_all(b));
        let _ = s.shutdown(std::net::Shutdown::Write);
        let mut r = Vec::new();
        let _ = s.read_to_end(&mut r);
        String::from_utf8_lossy(&r).into_owned()
    };
    let post = |b: &[u8]| send(&format!("POST /123456/setup HTTP/1.1\r\nContent-Length: {}\r\n\r\n", b.len()), b);
    let mut mine = Setup::default();
    mine.profiles[0].name = "Été".into();
    mine.keys = setup::key_set(2);
    mine.numbers.set(velo_core::training::Number::Power, Some(245));
    let mut unit = velo_core::ui::App::new(vec![], None);
    unit.take_setup(mine.clone());
    hub.setup(unit.setup_file());
    let file = body(&ask(&at, "GET /123456/setup")).to_vec();
    assert_eq!(file, mine.to_file());
    unit.set_setup(Setup::default());
    assert!(post(&file).contains("200"));
    assert_eq!(hub.next_input(), Some(Input::Visitor("127.0.0.1".into())));
    let Some(Input::Setup(s)) = hub.next_input() else { panic!("no setup from the browser") };
    unit.take_setup(*s);
    assert_eq!(unit.config().setup, mine);
    assert!(post(&file[..60]).contains("422") && post(b"").contains("422") && post(&[7; 20_000]).contains("422"));
    assert_eq!(hub.next_input(), None);
    // The lists have as many entries as there are, and the brackets match.
    let w = String::from_utf8(body(&ask(&at, "GET /123456/words")).to_vec()).unwrap();
    let (mut depth, mut text, mut skip) = (0, false, false);
    for c in w.chars() {
        match c {
            _ if skip => skip = false,
            '\\' => skip = true,
            '"' => text ^= true,
            '{' | '[' if !text => depth += 1,
            '}' | ']' if !text => depth -= 1,
            _ => {}
        }
        assert!(depth >= 0);
    }
    assert!(depth == 0 && !text && !w.contains("Alarm") && w.contains("\"Zoom in\"") && w.contains("Distance to top"));
    assert_eq!(w.matches("\"help\"").count(), velo_core::training::Number::ALL.len() + Opt::ALL.len() + setup::KEY_SETS.len() + setup::PROFILE_IDEAS.len());
    // Whatever arrives, the page goes on answering.
    let mut x = 0x2545_f491u32;
    let mut dice = |n: u32| {
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        x % n
    };
    let what = ["", "text", "storage", "outline", "map", "route", "rename-route", "setup", "input", "may", "square", "update", "activity", "again", "delete-ride", "words", "state", "\u{0}", "%"];
    let query = ["", "?", "?%", "?%zz", "?%c3", "?-1", "?99999999999999999999", "?touch=1,2;3", "?touch=;;;", "?a/b/../c", "?1,", "?,", "?twice-left", "?18446744073709551615/x"];
    let headers = ["", "Content-Length: -1\r\n", "Content-Length: 9999999999999999999999\r\n", "Content-Length: 5\r\n", "content-length:\r\n", ":\r\n", "X-Signature: \u{e9}\u{e9}\r\n"];
    for _ in 0..400 {
        let m = ["GET", "POST", "PUT", "", "GET GET"][dice(5) as usize];
        let head = format!("{m} /123456/{}{} HTTP/1.1\r\n{}\r\n", what[dice(18) as usize], query[dice(14) as usize], headers[dice(7) as usize]);
        let junk: Vec<u8> = (0..dice(40)).map(|_| dice(256) as u8).collect();
        // A picture that nobody paints would take its time.
        send(&head, &junk);
    }
    send("", &[0xff; 3000]);
    assert!(ask(&at, "GET /123456/version").starts_with(b"HTTP/1.1 200"), "still there");
    stop.store(true, Relaxed);
    t.join().unwrap();
}

#[test]
fn other_sites_get_nothing_even_with_the_code() {
    let (hub, at, stop, t) = start("123456");
    let says = |method: &str, more: &str| {
        let mut s = TcpStream::connect(&at).unwrap();
        s.write_all(format!("{method} /123456/input?left HTTP/1.1\r\n{more}\r\n").as_bytes()).unwrap();
        let mut b = Vec::new();
        s.read_to_end(&mut b).unwrap();
        String::from_utf8_lossy(&b).split(' ').nth(1).unwrap_or("").to_string()
    };
    // The address the unit shows, with or without a port; programs that are no browser.
    assert_eq!(says("GET", ""), "404", "changing something takes a POST");
    assert_eq!(hub.next_input(), Some(Input::Visitor("127.0.0.1".into())));
    for good in ["Host: 192.168.1.50\r\n", "Host: 127.0.0.1:8180\r\nOrigin: http://127.0.0.1:8180\r\n", "Host: localhost:8180\r\n", "Host: [fe80::1]:80\r\n", ""] {
        assert_eq!(says("POST", good), "200", "{good}");
        assert_eq!(hub.next_input(), Some(Input::Button(Button::Left)));
    }
    // A name that somebody has made point here; a page from elsewhere; one that hides where it is from.
    for bad in ["Host: rebind.example\r\n", "Host: 192.168.1.50.example:80\r\n", "Host: 192.168.1.50\r\nOrigin: http://evil.example\r\n", "Host: 192.168.1.50\r\nOrigin: null\r\n", "Host: 192.168.1.50\r\nOrigin: http://192.168.1.51\r\n", "Origin: http://evil.example\r\n"] {
        assert_eq!(says("POST", bad), "403", "{bad}");
        assert_eq!(hub.next_input(), None);
    }
    let head = String::from_utf8_lossy(&ask(&at, "GET /123456/")).into_owned();
    for h in ["Referrer-Policy: no-referrer", "frame-ancestors 'none'", "Cache-Control: no-store", "Cross-Origin-Resource-Policy: same-origin"] {
        assert!(head.contains(h), "{h}");
    }
    stop.store(true, Relaxed);
    t.join().unwrap();
}

#[test]
fn a_slow_visitor_does_not_keep_the_others_out() {
    let (_, at, stop, t) = start("123456");
    let mut slow = TcpStream::connect(&at).unwrap();
    let drip = thread::spawn(move || (0..40).take_while(|_| { thread::sleep(Duration::from_millis(400)); slow.write_all(b"x").is_ok() }).count());
    thread::sleep(Duration::from_millis(100));
    let began = Instant::now();
    assert!(ask(&at, "GET /123456/version").starts_with(b"HTTP/1.1 200"));
    assert!(began.elapsed() < Duration::from_millis(HEAD_MS + 2_000), "{:?}", began.elapsed());
    assert!(drip.join().unwrap() < 25);
    stop.store(true, Relaxed);
    t.join().unwrap();
}

#[test]
fn a_browser_asks_many_things_over_one_connection() {
    let (hub, at, stop, t) = start("123456");
    hub.version("test".into());
    let mut kept: Vec<TcpStream> = (0..link::GUESTS).map(|_| TcpStream::connect(&at).unwrap()).collect();
    let one = |s: &mut TcpStream, ask: &str| -> String {
        s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        s.write_all(format!("{ask} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: keep-alive\r\nContent-Length: 0\r\n\r\n").as_bytes()).unwrap();
        let (mut b, mut c) = (Vec::new(), [0]);
        while !b.ends_with(b"\r\n\r\n") {
            s.read_exact(&mut c).unwrap();
            b.push(c[0]);
        }
        let head = String::from_utf8(b).unwrap();
        let mut body = vec![0; header(&head, "content-length").unwrap().parse().unwrap()];
        s.read_exact(&mut body).unwrap();
        head + &String::from_utf8_lossy(&body)
    };
    // In turn and all of them connected: nobody waits until another has left.
    let began = Instant::now();
    for _ in 0..20 {
        for s in &mut kept {
            let r = one(s, "GET /123456/version");
            assert!(r.contains("Connection: keep-alive") && r.ends_with("test"), "{r}");
        }
    }
    assert!(began.elapsed() < Duration::from_secs(3), "{:?}", began.elapsed());
    assert!(one(&mut kept[1], "POST /123456/input?left").starts_with("HTTP/1.1 200"));
    // One more: the first has been silent for longest and makes room. A wrong code ends its connection.
    let mut more = TcpStream::connect(&at).unwrap();
    assert!(one(&mut more, "GET /123456/version").ends_with("test"));
    assert_eq!(kept[0].read(&mut [0]).unwrap(), 0);
    assert!(one(&mut more, "GET /000000/version").contains("Connection: close"));
    assert_eq!(more.read(&mut [0]).unwrap(), 0);
    // Whoever does not ask to stay is let go, as programs expect that read until the end.
    assert!(String::from_utf8_lossy(&ask(&at, "GET /123456/version")).contains("Connection: close"));
    stop.store(true, Relaxed);
    t.join().unwrap();
}

#[test]
fn the_old_address_leads_to_the_encrypted_one() {
    let (l, old) = (TcpListener::bind("127.0.0.1:0").unwrap(), TcpListener::bind("127.0.0.1:0").unwrap());
    let at = old.local_addr().unwrap().to_string();
    let (hub, stop) = (Arc::new(Hub::default()), Arc::new(AtomicBool::new(false)));
    let t = thread::spawn({
        let (hub, stop) = (hub.clone(), stop.clone());
        move || serve(Door { listener: l, lock: None, old: Some(old) }, "123456", hub, stop, || {}).unwrap()
    });
    let says = |ask: &str| {
        let mut s = TcpStream::connect(&at).unwrap();
        s.write_all(ask.as_bytes()).unwrap();
        let mut b = String::new();
        s.read_to_string(&mut b).unwrap();
        b
    };
    let r = says("GET /123456/#maps HTTP/1.1\r\nHost: 192.168.1.50\r\n\r\n");
    assert!(r.starts_with("HTTP/1.1 307") && r.contains("\r\nLocation: https://192.168.1.50/123456/#maps\r\n"), "{r}");
    assert!(says("POST /123456/input?left HTTP/1.1\r\nHost: 192.168.1.50:80\r\n\r\n").contains("Location: https://192.168.1.50/123456/input?left\r\n"));
    assert!(says("GET / HTTP/1.1\r\nHost: [fe80::1]\r\n\r\n").contains("Location: https://[fe80::1]/\r\n"));
    // It leads nobody anywhere else, does nothing itself, and says nothing about the code.
    for bad in ["GET /1/ HTTP/1.1\r\nHost: evil.example\r\n\r\n", "GET //evil.example/ HTTP/1.1\r\nHost: 192.168.1.50\r\n\r\n", "GET /1/ HTTP/1.1\r\n\r\n", "GET http://evil.example/ HTTP/1.1\r\nHost: 192.168.1.50\r\n\r\n"] {
        assert!(says(bad).starts_with("HTTP/1.1 403"), "{bad}");
    }
    assert_eq!(hub.next_input(), None);
    stop.store(true, Relaxed);
    t.join().unwrap();
}

#[test]
fn guessing_the_code_ends_the_page() {
    let (_, at, _, t) = start("654321");
    assert!(ask(&at, "GET /favicon.ico").starts_with(b"HTTP/1.1 404"));
    for _ in 0..3 {
        ask(&at, "GET /111111/screen");
    }
    // All at once, as someone guessing would.
    let guesses: Vec<_> = (0..WRONG_LIMIT).map(|i| { let at = at.clone(); thread::spawn(move || { let _ = TcpStream::connect(&at).and_then(|mut s| s.write_all(format!("GET /{i:06}/ HTTP/1.1\r\n\r\n").as_bytes())); }) }).collect();
    guesses.into_iter().for_each(|g| g.join().unwrap());
    t.join().unwrap();
    assert!(TcpStream::connect(&at).is_err());
}
