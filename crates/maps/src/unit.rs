//! Brings the maps of a folder to the unit: over Wi-Fi to its web page, or into its drive when it is connected by USB.
use library::parcel::{self, What};
use library::{Kind, Library};
use serde_json::Value;
use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::time::{Duration, Instant};
use velo_core::storage::MapFile;

/// Where the maps go.
pub trait Place {
    fn maps(&mut self) -> Result<Vec<MapFile>, String>;
    fn heights(&mut self) -> Result<Vec<(u32, u32)>, String>;
    /// Bytes.
    fn free(&mut self) -> Result<u64, String>;
    /// All of it, one file after the other. `before` bytes went on earlier tries. `tell` hears how many it are with those.
    fn bring(&mut self, library: &Library, load: &Load, before: u64, tell: &mut dyn FnMut(u64)) -> Result<(), String>;
    /// Whether it may work if one tries again, after an error. Then what is there has to be asked anew.
    fn again(&mut self) -> bool {
        false
    }
}

/// Everything missing from `place` or available with a newer map date. A square at the
/// border of a region that is there with all of its area is not replaced by the region's share of it.
pub fn missing<'m>(ours: &'m [MapFile], theirs: &[MapFile]) -> Vec<&'m MapFile> {
    let mut there: HashMap<((u32, u32), u32), u32> = HashMap::new();
    for m in theirs.iter().filter(|m| m.part == 0) {
        if let Some(q) = m.square {
            let d = there.entry((q, m.share)).or_default();
            *d = (*d).max(m.date);
        }
    }
    let new = |m: &&MapFile| {
        // Another kind of map, such as one of a route, goes by its name.
        let Some(q) = m.square else { return !theirs.iter().any(|t| (&t.name, t.bytes) == (&m.name, m.bytes)) };
        if m.part > 0 {
            return false;
        }
        there.get(&(q, m.share)).is_none_or(|d| *d < m.date) && (m.share == 0 || !there.contains_key(&(q, 0)))
    };
    ours.iter().filter(new).collect()
}

/// The folder of a drive.
pub struct Drive(pub Library);
impl Place for Drive {
    fn maps(&mut self) -> Result<Vec<MapFile>, String> {
        Ok(self.0.list())
    }
    fn heights(&mut self) -> Result<Vec<(u32, u32)>, String> {
        Ok(self.0.height_squares())
    }
    fn free(&mut self) -> Result<u64, String> {
        Ok(self.0.room())
    }
    fn bring(&mut self, library: &Library, load: &Load, before: u64, tell: &mut dyn FnMut(u64)) -> Result<(), String> {
        let items = load.items(library)?;
        let len = items.iter().map(|i| i.1).sum();
        self.0.take_parcel(&mut Files::new(library, &items), len, &mut |n| tell(before + n)).map(drop)
    }
}

/// The unit's web page.
pub struct Web {
    host: String,
    code: String,
    state: Option<Value>,
    /// The connection broke, after the unit had answered before.
    broken: bool,
}
/// So much goes in one request. In between, the unit answers others too.
const PARCEL: u64 = 16 << 20;
impl Web {
    pub fn new(address: &str) -> Result<Self, String> {
        let a = address.trim_start_matches("http://").trim_end_matches('/');
        let (host, code) = a.split_once('/').ok_or("The address is the whole one from the unit's screen: http://ADDRESS/CODE")?;
        let host = if host.contains(':') { host.to_string() } else { format!("{host}:80") };
        Ok(Self { host, code: code.into(), state: None, broken: false })
    }
    /// The address, as one types it.
    pub fn address(&self) -> String {
        format!("http://{}/{}", self.host.trim_end_matches(":80"), self.code)
    }
    fn once(&self, method: &str, path: &str, extra: &str, body: &mut dyn Read, len: u64, each: &mut dyn FnMut(u64)) -> Result<(u16, Vec<u8>), String> {
        let e = |e: std::io::Error| format!("no connection to the unit ({e})");
        let to = self.host.to_socket_addrs().map_err(e)?.next().ok_or("this address does not exist")?;
        let mut s = TcpStream::connect_timeout(&to, Duration::from_secs(8)).map_err(e)?;
        s.set_read_timeout(Some(Duration::from_secs(60))).map_err(e)?;
        s.set_write_timeout(Some(Duration::from_secs(30))).map_err(e)?;
        s.set_nodelay(true).map_err(e)?;
        write!(s, "{method} /{}/{path} HTTP/1.1\r\nHost: {}\r\nContent-Length: {len}\r\n{extra}\r\n", self.code, self.host).map_err(e)?;
        let (mut buf, mut done) = (vec![0; 32 << 10], 0);
        while done < len {
            let n = body.read(&mut buf).map_err(|e| e.to_string())?;
            if n == 0 {
                return Err("the file is not complete".into());
            }
            // The unit may have said no already; then its answer is what counts.
            if s.write_all(&buf[..n]).is_err() {
                break;
            }
            done += n as u64;
            each(done);
        }
        let mut r = Vec::new();
        let got = s.read_to_end(&mut r);
        let status = r.get(9..12).and_then(|b| std::str::from_utf8(b).ok()?.parse().ok());
        let Some(status) = status else { return Err(got.err().map_or("no answer from the unit".into(), e)) };
        let at = r.windows(4).position(|w| w == b"\r\n\r\n").map_or(r.len(), |i| i + 4);
        Ok((status, r.split_off(at)))
    }
    /// Tries again when the connection breaks.
    fn ask(&self, path: &str) -> Result<Vec<u8>, String> {
        let mut tries = 0;
        loop {
            let why = match self.once("GET", path, "", &mut std::io::empty(), 0, &mut |_| {}) {
                Ok((200, b)) => return Ok(b),
                Ok((404, _)) => return Err("The unit does not know this address: the code at its end may have changed".into()),
                Ok((_, b)) => return Err(format!("The unit says: {}", String::from_utf8_lossy(&b).trim())),
                Err(e) => e,
            };
            tries += 1;
            if tries >= 4 {
                return Err(why);
            }
            std::thread::sleep(Duration::from_secs(2 * tries));
        }
    }
    /// Many files in one request. One that breaks is not simply sent again: what has arrived is there already.
    fn parcel(&mut self, library: &Library, items: &[(Item, u64)], place: (u64, u64), more: bool, each: &mut dyn FnMut(u64)) -> Result<(), String> {
        let len = items.iter().map(|i| i.1).sum();
        let extra = format!("X-Before: {}\r\nX-All: {}\r\n{}", place.0, place.1, if more { "X-More: 1\r\n" } else { "" });
        let mut body = Files::new(library, items);
        self.broken = true;
        let r = self.once("POST", "maps", &extra, &mut body, len, each);
        self.broken = match &r {
            Ok((200, _)) => false,
            Ok((_, b)) => b.starts_with(parcel::BROKEN.as_bytes()),
            Err(_) => true,
        };
        match r? {
            (200, _) => Ok(()),
            (_, b) => Err(format!("The unit says: {}", String::from_utf8_lossy(&b).trim())),
        }
    }
    fn storage(&mut self) -> Result<&Value, String> {
        if self.state.is_none() {
            let b = self.ask("storage")?;
            self.state = Some(serde_json::from_slice(&b).map_err(|_| "The storage chip of the unit is not ready")?);
        }
        Ok(self.state.as_ref().unwrap())
    }
}
fn square(v: &Value) -> Option<(u32, u32)> {
    Some((v.get(0)?.as_u64()? as u32, v.get(1)?.as_u64()? as u32))
}
impl Place for Web {
    fn maps(&mut self) -> Result<Vec<MapFile>, String> {
        let n = |m: &Value, k: &str| m[k].as_u64().unwrap_or(0);
        let one = |m: &Value| MapFile { name: m["name"].as_str().unwrap_or("").into(), square: square(&m["square"]), share: n(m, "share") as u32, part: n(m, "part") as _, date: n(m, "date") as u32, bytes: n(m, "bytes"), ..MapFile::default() };
        if n(self.storage()?, "mapVersion") != velo_core::map::VERSION as u64 {
            return Err("The unit uses a different map format".into());
        }
        Ok(self.storage()?["maps"].as_array().ok_or("not the unit's answer")?.iter().map(one).collect())
    }
    fn heights(&mut self) -> Result<Vec<(u32, u32)>, String> {
        let v = &self.storage()?["heights"];
        Ok(v.as_array().ok_or("not the unit's answer")?.iter().filter_map(square).collect())
    }
    fn free(&mut self) -> Result<u64, String> {
        self.storage()?["free"].as_u64().ok_or("not the unit's answer".into())
    }
    fn bring(&mut self, library: &Library, load: &Load, mut before: u64, tell: &mut dyn FnMut(u64)) -> Result<(), String> {
        // What it said about its storage is not true any more.
        self.state = None;
        let items = load.items(library)?;
        let all = before + items.iter().map(|i| i.1).sum::<u64>();
        let mut rest = &items[..];
        while !rest.is_empty() {
            let mut n = 0;
            let mut sum = 0;
            while n < rest.len() && (n == 0 || sum + rest[n].1 <= PARCEL) {
                sum += rest[n].1;
                n += 1;
            }
            let (now, later) = rest.split_at(n);
            self.parcel(library, now, (before, all), !later.is_empty(), &mut |n| tell(before + n))?;
            (before, rest) = (before + sum, later);
        }
        Ok(())
    }
    fn again(&mut self) -> bool {
        self.state = None;
        std::mem::take(&mut self.broken)
    }
}

/// Something that goes to the unit.
#[derive(Debug)]
enum Item<'m> {
    Region(&'m str),
    Map(&'m MapFile),
    Heights((u32, u32)),
}
impl Item<'_> {
    /// The file with what stands before it.
    fn open(&self, library: &Library) -> Result<(Vec<u8>, Box<dyn Read>, u64), String> {
        let (what, name, from, len): (_, _, Box<dyn Read>, _) = match self {
            Item::Region(id) => {
                let (o, r) = (library.outline(id).ok_or("an outline is damaged")?.encode(), library.record(id));
                let len = o.len() as u64;
                (What::Region, format!("{}&{}", r.done, r.edition), Box::new(std::io::Cursor::new(o)), len)
            }
            Item::Map(m) => {
                let (f, len) = library.read(Kind::Map, &m.name)?;
                (What::Map, m.name.clone(), Box::new(f), len)
            }
            Item::Heights(q) => {
                let e = |e: std::io::Error| e.to_string();
                let f = std::fs::File::open(library.height_file(*q).ok_or("a file with heights is gone")?).map_err(e)?;
                let len = f.metadata().map_err(e)?.len();
                (What::Heights, String::new(), Box::new(f), len)
            }
        };
        Ok((parcel::head(what, &name, len as u32), from, len))
    }
    fn size(&self, library: &Library) -> Result<u64, String> {
        self.open(library).map(|(h, _, n)| h.len() as u64 + n)
    }
}
/// The content of a parcel. A file is opened when it is its turn.
struct Files<'l, 'i> {
    library: &'l Library,
    items: &'i [(Item<'i>, u64)],
    now: Box<dyn Read>,
}
impl<'l, 'i> Files<'l, 'i> {
    fn new(library: &'l Library, items: &'i [(Item<'i>, u64)]) -> Self {
        Self { library, items, now: Box::new(std::io::empty()) }
    }
}
impl Read for Files<'_, '_> {
    fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> {
        loop {
            let n = self.now.read(b)?;
            if n > 0 || b.is_empty() {
                return Ok(n);
            }
            let Some((next, rest)) = self.items.split_first() else { return Ok(0) };
            let (head, file, len) = next.0.open(self.library).map_err(std::io::Error::other)?;
            self.items = rest;
            self.now = Box::new(std::io::Cursor::new(head).chain(file.take(len)));
        }
    }
}

/// What `bring` has to do.
pub struct Load<'m> {
    pub maps: Vec<&'m MapFile>,
    pub heights: Vec<(u32, u32)>,
    pub regions: Vec<String>,
}
impl<'m> Load<'m> {
    /// Of these regions of the folder, all of them if there are none given.
    pub fn new(library: &Library, ours: &'m [MapFile], ids: &[String], to: &mut dyn Place) -> Result<Self, String> {
        let regions: Vec<_> = library.storage().regions.into_iter().filter(|r| ids.is_empty() || ids.contains(&r.id)).collect();
        let of = |m: &MapFile| regions.iter().any(|r| if m.share == 0 { m.square.is_some_and(|q| r.squares.contains(&q)) } else { m.share == velo_core::map::share(&r.id) || r.within.contains(&m.share) });
        let mut maps = missing(ours, &to.maps()?);
        maps.retain(|m| ids.is_empty() || of(m));
        // One region after the other: whoever has to leave early has some of them complete.
        let whose = |m: &&MapFile| regions.iter().position(|r| m.square.is_some_and(|q| r.squares.contains(&q)) && (m.share == 0 || m.share == velo_core::map::share(&r.id))).unwrap_or(usize::MAX);
        maps.sort_by_cached_key(whose);
        let there = to.heights()?;
        let in_these = |q: &(u32, u32)| ids.is_empty() || regions.iter().any(|r| r.squares.contains(q));
        let mut heights: Vec<_> = library.height_squares().into_iter().filter(|q| in_these(q) && !there.contains(q)).collect();
        heights.sort();
        // The parts of a country come along with it, so that it can tell which of them are complete.
        let within = |id: &str| regions.iter().any(|r| r.within.contains(&velo_core::map::share(id)));
        let regions = library.storage().regions.into_iter().filter(|r| ids.is_empty() || ids.contains(&r.id) || within(&r.id)).map(|r| r.id).collect();
        Ok(Self { maps, heights, regions })
    }
    pub fn bytes(&self, library: &Library) -> Result<u64, String> {
        Ok(self.items(library)?.iter().map(|i| i.1).sum())
    }
    /// Nothing but outlines, which are there already as well.
    pub fn is_empty(&self) -> bool {
        self.maps.is_empty() && self.heights.is_empty()
    }
    /// The outlines first: then what has arrived is in its place on the list if the rest comes later. And how large each is.
    fn items(&self, library: &Library) -> Result<Vec<(Item<'_>, u64)>, String> {
        let all = self.regions.iter().map(|r| Item::Region(r)).chain(self.maps.iter().map(|m| Item::Map(m))).chain(self.heights.iter().map(|q| Item::Heights(*q)));
        all.map(|i| i.size(library).map(|n| (i, n))).collect()
    }
}

/// "43% of 512 MB, 1.2 MB/s, 6 min left", on one line that is written over.
pub struct Progress {
    all: u64,
    from: Option<u64>,
    began: Instant,
    said: Instant,
    what: String,
}
impl Progress {
    pub fn new(what: &str, all: u64) -> Self {
        Self { all, from: None, began: Instant::now(), said: Instant::now(), what: what.into() }
    }
    pub fn all(&mut self, all: u64) {
        self.all = all;
    }
    pub fn tell(&mut self, now: u64) {
        let from = *self.from.get_or_insert(now);
        if self.said.elapsed().as_millis() < 400 && now < self.all {
            return;
        }
        self.said = Instant::now();
        let speed = (now - from) as f64 / self.began.elapsed().as_secs_f64().max(0.1);
        let left = if speed > 1000.0 { ((self.all.saturating_sub(now)) as f64 / speed) as u64 } else { 0 };
        let left = if now >= self.all { String::new() } else if left >= 90 { format!(", {} min left", left.div_ceil(60)) } else { format!(", {left} s left") };
        eprint!("\r  {}: {}% of {}, {:.1} MB/s{left}\x1b[K", self.what, 100 * now / self.all.max(1), size(self.all), speed / 1e6);
    }
    pub fn end(&self) {
        eprint!("\r\x1b[K");
    }
}
pub fn size(n: u64) -> String {
    if n >= 1_000_000_000 { format!("{:.1} GB", n as f64 / 1e9) } else { format!("{} MB", n.div_ceil(1_000_000)) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(square: (u32, u32), share: u32, date: u32) -> MapFile {
        MapFile { name: format!("{}-{} {share}", square.0, square.1), square: Some(square), share, date, bytes: 10, ..MapFile::default() }
    }
    #[test]
    fn only_what_is_missing_or_older_goes_to_the_unit() {
        let (a, b, c) = ((1, 1), (2, 1), (3, 1));
        let ours = [file(a, 0, 100), file(b, 7, 100), file(c, 7, 100), file(c, 8, 100)];
        let names = |theirs: &[MapFile]| missing(&ours, theirs).iter().map(|m| (m.square.unwrap(), m.share)).collect::<Vec<_>>();
        assert_eq!(names(&[]).len(), 4);
        // The same or a newer one stays; an older one is replaced.
        assert_eq!(names(&[file(a, 0, 100), file(b, 7, 101), file(c, 7, 99)]), [(c, 7), (c, 8)]);
        // The whole square is there: no share of it is needed.
        assert_eq!(names(&[file(a, 0, 100), file(b, 0, 1), file(c, 0, 1)]), []);
        // A map without a square is the same one if its name is.
        let loop_map = |name: &str| [MapFile { name: name.into(), bytes: 9, ..MapFile::default() }];
        assert_eq!([missing(&loop_map("a"), &loop_map("b")).len(), missing(&loop_map("a"), &loop_map("a")).len()], [1, 0]);
        // A share there is not the whole square.
        assert_eq!(names(&[file(a, 7, 200), file(b, 7, 100), file(c, 7, 100), file(c, 8, 100)]), [(a, 0)]);
    }
    #[test]
    fn the_address_as_it_stands_on_the_screen() {
        for a in ["http://192.0.2.7/123456", "http://192.0.2.7/123456/", "192.0.2.7/123456"] {
            let w = Web::new(a).unwrap();
            assert_eq!((w.host.as_str(), w.code.as_str()), ("192.0.2.7:80", "123456"));
        }
        assert!(Web::new("http://192.0.2.7").is_err());
        assert_eq!(Web::new("192.0.2.7/123456/").unwrap().address(), "http://192.0.2.7/123456");
    }
    /// A place for files that goes away with the test.
    struct Folder(std::path::PathBuf);
    impl Folder {
        fn new(name: &str) -> Self {
            let p = std::env::temp_dir().join(format!("velo-send-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&p);
            std::fs::create_dir_all(&p).unwrap();
            Self(p)
        }
        fn library(&self) -> Library {
            Library::new(&self.0, |_| Some((4 << 30, 3 << 30)))
        }
        /// Every file with its content.
        fn all(&self) -> std::collections::BTreeMap<String, Vec<u8>> {
            ["MAPS", "HEIGHTS", "REGIONS"]
                .iter()
                .flat_map(|d| std::fs::read_dir(self.0.join("VELO").join(d)).into_iter().flatten().flatten())
                .map(|e| (e.path().strip_prefix(&self.0).unwrap().to_string_lossy().into_owned(), std::fs::read(e.path()).unwrap()))
                .collect()
        }
    }
    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    /// Hands on what comes for `to`, and hangs up after so many bytes; the first of `cuts` is for the first request with content.
    fn bad_line(to: String, mut cuts: Vec<u64>) -> String {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let at = l.local_addr().unwrap().to_string();
        std::thread::spawn(move || {
            for c in l.incoming() {
                let (mut c, mut u) = (c.unwrap(), std::net::TcpStream::connect(&to).unwrap());
                let mut first = [0; 4];
                c.peek(&mut first).unwrap();
                let most = if &first == b"POST" && !cuts.is_empty() { cuts.remove(0) } else { u64::MAX };
                let (mut c2, mut u2) = (c.try_clone().unwrap(), u.try_clone().unwrap());
                let back = std::thread::spawn(move || {
                    let _ = std::io::copy(&mut u2, &mut c2);
                    let _ = c2.shutdown(std::net::Shutdown::Both);
                });
                let _ = std::io::copy(&mut (&mut c).take(most), &mut u);
                if most < u64::MAX {
                    let _ = (c.shutdown(std::net::Shutdown::Both), u.shutdown(std::net::Shutdown::Both));
                }
                let _ = back.join();
            }
        });
        at
    }

    #[test]
    fn everything_arrives_at_the_unit_also_over_a_bad_line() {
        let (here, unit) = (Folder::new("here"), Folder::new("unit"));
        let l = here.library();
        for (i, name) in ["Übersee 9-266-181", "Corse 9-267-190", "Wien 9-279-177"].iter().enumerate() {
            let mut m = velo_core::online::MemoryStore(vec![0; 1 << 16]);
            let plan = velo_core::online::Plan::around(velo_core::geo::Pt::from_lat_lon(47.0 + i as f64, 11.0), 3.0 + i as f32);
            let n = velo_core::online::Download::new(&mut m, plan, vec![], 0).unwrap().finish().unwrap();
            l.take_map(name, &mut &m.0[..n], n as u64).unwrap();
        }
        let o = velo_core::regions::Outline::parse("corse", "Corse", "x\n1\n 8.5 41.3\n 9.6 41.3\n 9.6 43.1\nEND\nEND\n").unwrap();
        l.save_outline(&o).unwrap();
        for q in [(266, 181), (267, 190)] {
            l.save_heights(q, 20_000, &[const { None }; 4]).unwrap();
        }

        let hub = std::sync::Arc::new(debug_page::Hub::default());
        hub.set_library(std::sync::Arc::new(unit.library()));
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let (at, stop) = (listener.local_addr().unwrap().to_string(), std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)));
        let (h, st) = (hub.clone(), stop.clone());
        let server = std::thread::spawn(move || debug_page::serve(listener, "123456", h, st, || {}));

        // Cut in the head of the first file, in the middle of another one, and shortly before the end.
        let ours = l.list();
        let whole = Load::new(&l, &ours, &[], &mut Drive(Folder::new("empty").library())).unwrap().bytes(&l).unwrap();
        let mut web = Web::new(&format!("{}/123456", bad_line(at, vec![200, whole / 2, whole - 40]))).unwrap();
        let (mut cuts, mut sent, mut last) = (0, Vec::new(), 0);
        loop {
            let load = Load::new(&l, &ours, &[], &mut web).unwrap();
            sent.push(load.bytes(&l).unwrap());
            assert!(web.free().unwrap() > 0);
            match web.bring(&l, &load, whole - load.bytes(&l).unwrap(), &mut |n| {
                assert!(n <= whole, "{n} of {whole}");
                last = n;
            }) {
                Ok(()) => break,
                Err(e) => assert!(web.again(), "{e}"),
            }
            cuts += 1;
            assert!(cuts < 4);
        }
        assert!(cuts >= 2 && sent.windows(2).all(|w| w[1] <= w[0]) && sent.last() < sent.first(), "it goes on where it was: {sent:?}");
        // Bit by bit the same, and nothing half is left over.
        assert_eq!(unit.all().keys().collect::<Vec<_>>(), here.all().keys().collect::<Vec<_>>());
        for (name, data) in here.all() {
            assert!(name.ends_with(".idx") || name.contains("REGIONS") || unit.all()[&name] == data, "{name}");
        }
        assert!(Load::new(&l, &ours, &[], &mut web).unwrap().is_empty());
        // What the rider hears: all of it, once, and then no more.
        assert_eq!((last, hub.arriving()), (whole, Some((whole as u32 / 1000, whole as u32 / 1000))));
        assert_eq!([hub.arriving_news(), hub.arriving_news(), hub.arriving_news()], [Some(Some((whole as u32 / 1000, whole as u32 / 1000))), Some(None), None]);
        let notes: Vec<_> = std::iter::from_fn(|| hub.next_input()).filter_map(|i| if let debug_page::Input::Note(t) = i { Some(t) } else { None }).collect();
        assert!(notes.len() == 1 && notes[0].contains(" from a computer, ") && notes[0].contains(" MB/s"), "{notes:?}");
        // The wrong code is not a reason to try again.
        let mut wrong = Web::new(&web.address().replace("123456", "654321")).unwrap();
        assert!(wrong.free().unwrap_err().contains("code") && !wrong.again());
        // The same through the USB drive.
        let stick = Folder::new("stick");
        let mut d = Drive(stick.library());
        Load::new(&l, &ours, &[], &mut d).and_then(|load| d.bring(&l, &load, 0, &mut |_| {})).unwrap();
        assert_eq!(stick.all().len(), here.all().len());
        stop.store(true, std::sync::atomic::Ordering::Relaxed);
        server.join().unwrap().unwrap();
    }
}
