//! The web page of the unit: its live screen in a browser on the same network, with the mouse or a finger standing in for
//! touch. It began as a page for debugging, and the code still calls it that.
//!
//! It shows what the unit shows, the rider's position too. So it runs only while it is switched on at the unit;
//! every address contains a code shown on the unit's screen; a page opened elsewhere cannot guess it; and
//! after a number of wrong guesses the page stops. On the unit all of it is encrypted (`link.rs`). The Wi-Fi password never comes near it. The log, the figures and the
//! other tools for developers are there in the developer build only.
//!
//! It manages the maps and routes on the storage chip, by country and region too: everything it can write or delete there is in our own folder,
//! and of the stock firmware's files it shows only how much room each folder takes. Its country maps are the
//! exception: they can be deleted.
//!
//! The pages, buttons and options of the unit can be arranged here as well, and kept as a file.
//!
//! Signed offers for firmware and web page uploads need permission on the unit. Installing a verified
//! firmware image requires a second local confirmation.
mod link;
pub use link::{Cipher, Door, Link, Lock};
use std::collections::VecDeque;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
use library::{Kind, Library};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};
use velo_core::zones::split;
use velo_core::arrange::{Item, AREAS};
use velo_core::figures::{Figure, Group};
use velo_core::geo::Pt;
use velo_core::fit;
use velo_core::nrf::Button;
use velo_core::online::square_bounds;
use velo_core::regions::{Outline, Region};
use velo_core::update::{self, Image, MAX_IMAGE, MAX_IN_MEMORY, MAX_PART};
use velo_core::cells::{LEAST, MAX_CELLS};
use velo_core::setup::{self, Action, DataPage, Opt, Options, Setup};
use velo_core::{SCREEN_H, SCREEN_W};

/// The page, compressed: see `build.rs`. On the unit it is a file on the storage chip, which `ota` brings there, and
/// not part of the program: that would have it in memory all the time, page or no page.
#[cfg(all(feature = "page-inside", not(test)))]
const PAGE: Option<&[u8]> = Some(include_bytes!(concat!(env!("OUT_DIR"), "/page.html.gz")));
#[cfg(any(not(feature = "page-inside"), test))]
const PAGE: Option<&[u8]> = None;
/// What there is to see without it.
const BARE: &str = include_str!("bare.html");
/// Below that, in the developer build: the standard one keeps no log to show.
const LOG_LINK: &str = "<p><a href=\"log\">Log of the unit</a></p>\n";
/// The name of the page among the parts of the program.
const PART: &str = "page";
const LOG_LINES: usize = 200;
const WRONG_LIMIT: usize = 20;
/// A request has to be here by then. One visitor at a time is served, so a slow one would keep all others out.
const HEAD_MS: u64 = 6_000;
/// How long the rider is given to say yes to an update, with something to spare.
const DECIDE_MS: u64 = velo_core::consent::ASK_MS as u64 + 30_000;
/// Goes with every answer. The address holds the code: it must not travel on to other sites (no-referrer), no other site may
/// show this page inside its own or read from it, and the page itself loads nothing from elsewhere.
const GUARD: &str = "Cache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nX-Frame-Options: DENY\r\nReferrer-Policy: no-referrer\r\nCross-Origin-Resource-Policy: same-origin\r\nContent-Security-Policy: default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; img-src 'self' data: blob:; connect-src 'self'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'\r\n";
/// A setup has some hundred bytes.
const MAX_SETUP: usize = 16 << 10;

#[derive(Clone, Debug, PartialEq)]
pub enum Input {
    Touch(Vec<(i32, i32)>),
    Button(Button),
    /// The same, held down.
    Hold(Button),
    /// Pages, buttons and options, all at once.
    Setup(Box<Setup>),
    /// Follow this route; "<" before the name: backwards.
    Ride(String),
    GetSquare((u32, u32)),
    StopDownload,
    /// All of a region, or what is newer; and how much that would be.
    Whole(String, bool),
    WholeSize(String),
    /// Copy the rides of the stock firmware; and open the page of a ride on the unit.
    TakeRides,
    ShowRide(String),
    /// The list of regions, or the outline of one, is missing on the storage chip.
    Regions,
    Outline(String),
    ForgetRegion(String),
    /// Its maps too.
    DeleteRegions(Vec<String>),
    /// Newer maps for every region; the heights for every square without.
    UpdateAll,
    Heights,
    /// Something on the storage chip has changed.
    StorageChanged,
    /// Time the drawing and write the results to the log.
    Bench,
    /// One of the buzzer's tones, to try them out.
    Tone(u8),
    /// The made-up ride on or off.
    Demo(bool),
    /// Look for a place; the answers are on the unit's screen.
    Find(String),
    /// A route has a new name: from, to.
    Renamed(String, String),
    /// Somebody new has used the right address: from this one.
    Visitor(String),
    /// A line for the log.
    Note(String),
}

/// Shared between the screen loop and the web server.
#[derive(Default)]
pub struct Hub {
    log: Mutex<(VecDeque<String>, u32)>,
    figures: Mutex<String>,
    input: Mutex<VecDeque<Input>>,
    frame: Mutex<(Vec<u8>, u32)>,
    ready: Condvar,
    wanted: AtomicBool,
    version: Mutex<String>,
    /// How the downloads are going, as JSON.
    state: Mutex<String>,
    /// The setup as a file.
    setup: Mutex<Vec<u8>>,
    /// Percent of an update received so far; 0 when there is none.
    receiving: AtomicU32,
    permission: Mutex<Option<Permission>>,
    update: Mutex<Option<Upload>>,
    /// An update was accepted and is being installed: its file must stay as it is.
    installing: AtomicBool,
    /// The version of this program, and the key that everything belonging to it is signed with.
    program: Mutex<(String, [u8; 32])>,
    /// The outline that was asked for last, and when.
    outline: Mutex<Option<(String, Instant)>>,
    /// The page, once someone has asked for it.
    page: Mutex<Option<Vec<u8>>>,
    verdict: Mutex<Option<Result<String, String>>>,
    decided: Condvar,
    library: OnceLock<Arc<Library>>,
    /// Connections for a download, to try out what a network bears; 0 for the usual number.
    pub lines: AtomicU32,
    /// Of the maps that a computer is sending: kilobytes so far, and all. Nothing arrives if the second is 0.
    arriving: [AtomicU32; 2],
    /// What the rider was told about it last, and when.
    told: Mutex<Option<((u32, u32), Instant)>>,
    /// Makes the unit as fast as it can be, for as long as what this returns is there.
    pub fast: OnceLock<fn() -> Box<dyn std::any::Any>>,
    /// Takes a profile of the processor, where that is possible.
    pub profile: OnceLock<fn(&str) -> Vec<u8>>,
}

/// One reply channel per connection. A late answer cannot authorize the next upload.
pub struct Permission {
    pub page: bool,
    pub bytes: usize,
    pub from: String,
    answer: library::post::SyncSender<Result<(), &'static str>>,
}
impl Permission {
    pub fn decide(self, result: Result<(), &'static str>) {
        let _ = self.answer.try_send(result);
    }
}

/// A firmware image as it arrived; nothing about it has been checked.
pub struct Upload {
    pub image: Box<dyn Image + Send>,
    pub signature: Vec<u8>,
    /// The address of the computer that sent it.
    pub from: String,
}

/// An image on the storage chip.
struct Stored(File, usize);
impl Image for Stored {
    fn size(&self) -> usize {
        self.1
    }
    fn read(&mut self, at: usize, b: &mut [u8]) -> Result<(), &'static str> {
        self.0.seek(SeekFrom::Start(at as u64)).and_then(|_| self.0.read_exact(b)).map_err(|_| "it cannot be read from the storage chip")
    }
}

impl Hub {
    pub fn log(&self, line: &str) {
        let mut l = self.log.lock().unwrap();
        l.0.push_back(line.into());
        l.1 += 1;
        while l.0.len() > LOG_LINES {
            l.0.pop_front();
        }
    }
    /// The figures to show, one per line.
    pub fn figures(&self, text: String) {
        *self.figures.lock().unwrap() = text;
    }
    pub fn state(&self, json: String) {
        *self.state.lock().unwrap() = json;
    }
    /// How the unit is set up now.
    pub fn setup(&self, file: Vec<u8>) {
        *self.setup.lock().unwrap() = file;
    }
    /// Whether someone is waiting for a picture. Making one costs time, so it is made only then.
    pub fn wanted(&self) -> bool {
        self.wanted.load(Relaxed)
    }
    pub fn publish(&self, px: &[u16]) {
        let mut f = self.frame.lock().unwrap();
        // Without the memory for it, the one before stays.
        if pack(px, &mut f.0).is_ok() {
            f.1 += 1;
        }
        self.wanted.store(false, Relaxed);
        self.ready.notify_all();
    }
    /// Lets the page manage what is on the storage chip.
    pub fn set_library(&self, l: Arc<Library>) {
        let _ = self.library.set(l);
    }
    fn tell(&self, i: Input) {
        self.input.lock().unwrap().push_back(i);
    }
    /// What answers when someone asks which firmware is running.
    pub fn version(&self, text: String) {
        *self.version.lock().unwrap() = text;
    }
    pub fn arriving(&self) -> Option<(u32, u32)> {
        let [done, all] = [0, 1].map(|i| self.arriving[i].load(Relaxed));
        (all > 0).then_some((done, all))
    }
    /// So many bytes are here, of so many.
    fn arrived(&self, done: u64, all: u64) {
        self.arriving[0].store((done / 1000) as u32, Relaxed);
        self.arriving[1].store((all / 1000) as u32, Relaxed);
    }
    /// What there is to tell the rider about it. Once a second: every time the screen is drawn. Complete is what is told with
    /// both numbers equal, before the `None` that ends it.
    pub fn arriving_news(&self) -> Option<Option<(u32, u32)>> {
        let now = self.arriving();
        let mut told = self.told.lock().unwrap_or_else(|e| e.into_inner());
        let news = match (now, *told) {
            (None, None) => return None,
            (Some(a), Some((b, t))) if a == b => {
                // Whoever wants to go on after a break has done so by then.
                if a.0 < a.1 && t.elapsed() < Duration::from_secs(30) {
                    return None;
                }
                self.arrived(0, 0);
                None
            }
            (Some(a), Some((_, t))) if a.0 < a.1 && t.elapsed() < Duration::from_secs(1) => return None,
            _ => now,
        };
        *told = news.map(|a| (a, Instant::now()));
        Some(news)
    }
    fn hurry(&self) -> Option<Box<dyn std::any::Any>> {
        self.fast.get().map(|f| f())
    }
    pub fn receiving(&self) -> Option<u8> {
        Some(self.receiving.load(Relaxed) as u8).filter(|p| *p > 0)
    }
    pub fn take_permission(&self) -> Option<Permission> {
        self.permission.lock().unwrap().take()
    }
    /// An update that has arrived. It waits for `decide`.
    pub fn take_update(&self) -> Option<Upload> {
        self.update.lock().unwrap().take()
    }
    /// Tells the sender whether the update is accepted. If it is, no other one is taken until `not_installed`.
    pub fn decide(&self, r: Result<String, String>) {
        self.installing.store(r.is_ok(), Relaxed);
        *self.verdict.lock().unwrap() = Some(r);
        self.decided.notify_all();
    }
    /// The update that was accepted did not get installed.
    pub fn not_installed(&self) {
        self.installing.store(false, Relaxed);
    }
    /// Which program this is, for the parts of it that are not in it.
    pub fn program(&self, version: &str, key: [u8; 32]) {
        *self.program.lock().unwrap() = (version.into(), key);
    }
    /// The page from the storage chip, if it is there and belongs to this program.
    fn load_page(&self) -> bool {
        let mut page = self.page.lock().unwrap();
        if page.is_none() {
            let (version, key) = &*self.program.lock().unwrap();
            let d = self.library.get().and_then(|l| l.program_part(PART));
            *page = d.and_then(|d| Some(split(update::part(&d, PART, version, key).ok()?).1.to_vec()));
        }
        page.is_some()
    }
    /// Keeps a part of the program that has arrived. Without a storage chip it is there until the page closes.
    fn take_part(&self, d: &[u8]) -> Result<String, String> {
        let (version, key) = &*self.program.lock().unwrap();
        let content = update::part(d, PART, version, key)?;
        *self.page.lock().unwrap() = Some(split(content).1.to_vec());
        match self.library.get() {
            Some(l) => l.save_program_part(PART, d).map(|_| format!("the page of {version} is stored")),
            None => Ok("the page is there until it is closed: the storage chip is not available".into()),
        }
    }
    pub fn next_input(&self) -> Option<Input> {
        self.input.lock().unwrap().pop_front()
    }
}

/// Runs of equal pixels: one byte for the length, two for the colour. Maps have large plain areas, so
/// this makes a screen three to six times smaller and costs next to nothing.
fn pack(px: &[u16], to: &mut Vec<u8>) -> Result<(), velo_core::memory::NoRoom> {
    let mut out = Vec::new();
    velo_core::memory::exactly(&mut out, to.len().max(8 << 10) + 1024)?;
    let mut i = 0;
    while i < px.len() {
        let c = px[i];
        let n = px[i..].iter().take(255).take_while(|p| **p == c).count();
        velo_core::memory::room(&mut out, 3)?;
        out.push(n as u8);
        out.extend_from_slice(&c.to_le_bytes());
        i += n;
    }
    *to = out;
    Ok(())
}

/// Serves until `stop` is set or too many wrong codes were tried. One question at a time is plenty; `after` is called
/// after each. A browser keeps its connection for the next one: with a new agreement on the encryption for each picture,
/// the screen would hardly move.
pub fn serve(door: impl Into<Door>, code: &str, hub: Arc<Hub>, stop: Arc<AtomicBool>, after: impl Fn()) -> std::io::Result<()> {
    let Door { listener, lock, old } = door.into();
    listener.set_nonblocking(true)?;
    if let Some(o) = &old {
        o.set_nonblocking(true)?;
    }
    let mut guests: Vec<Link> = Vec::with_capacity(link::GUESTS + 1);
    // The wrong codes so far. An old browser tab that asks again and again with last week's code is one
    // wrong code, not many; someone guessing has to try different ones.
    let (mut wrong, mut known): (Vec<String>, Vec<std::net::IpAddr>) = Default::default();
    while !stop.load(Relaxed) && wrong.len() < WRONG_LIMIT {
        let mut quiet = true;
        match listener.accept() {
            Ok((s, _)) => {
                quiet = false;
                // Whoever has been silent for longest makes room.
                let longest = (0..guests.len()).min_by_key(|i| guests[*i].since).filter(|_| guests.len() >= link::GUESTS);
                longest.map(|i| guests.remove(i));
                guests.extend(Link::new(s).ok());
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {}
            Err(_) => std::thread::sleep(Duration::from_millis(200)),
        }
        if let Some(Ok((s, _))) = old.as_ref().map(|o| o.accept()) {
            let _ = link::forward(s, |head| allowed(head, "http://"));
        }
        // Everyone in turn, and only who has said something. A visitor who hangs up is no reason to stop.
        guests.retain_mut(|g| match g.ready() {
            Ok(false) => true,
            Ok(true) => {
                quiet = false;
                let stays = g.wait(true).and_then(|_| {
                    // The question may come a moment after the agreement: until then it is the turn of others.
                    if g.agree(lock.as_ref())? { return Ok(true); }
                    g.keep = false;
                    answer(g, code, &hub, &mut wrong, &mut known, &stop)?;
                    Ok(g.keep)
                });
                g.since = Instant::now();
                after();
                stays.unwrap_or(false) && g.wait(false).is_ok()
            }
            Err(_) => false,
        });
        if quiet {
            std::thread::sleep(Duration::from_millis(if guests.is_empty() { 15 } else { 5 }));
        }
    }
    *hub.page.lock().unwrap() = None;
    Ok(())
}

fn answer(s: &mut Link, code: &str, hub: &Hub, wrong: &mut Vec<String>, known: &mut Vec<std::net::IpAddr>, stop: &AtomicBool) -> std::io::Result<()> {
    let mut buf = Vec::new();
    let mut part = [0u8; 512];
    let began = Instant::now();
    let end = loop {
        if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break i + 4;
        }
        let n = s.read(&mut part)?;
        if n == 0 || buf.len() > 4096 || began.elapsed() > Duration::from_millis(HEAD_MS) {
            return Ok(());
        }
        buf.extend_from_slice(&part[..n]);
    };
    let early = buf.split_off(end);
    let head = String::from_utf8_lossy(&buf);
    let mut words = head.split(' ');
    let (method, path) = (words.next().unwrap_or(""), words.next().unwrap_or(""));
    let (given, rest) = path.trim_start_matches('/').split_once('/').unwrap_or((path.trim_start_matches('/'), "-"));
    if !allowed(&head, if s.secure() { "https://" } else { "http://" }) {
        return reply(s, "403 Forbidden", "text/plain", b"");
    }
    if !same(given, code) {
        // Browsers ask for an icon by themselves; that is not a guess.
        if given != "favicon.ico" {
            let given: String = given.chars().take(12).collect();
            if !wrong.contains(&given) {
                wrong.push(given);
            }
            std::thread::sleep(Duration::from_millis(300));
        }
        return reply(s, "404 Not Found", "text/plain", b"");
    }
    // The rider hears once of everyone who has the address, whatever they do with it.
    if let Some(a) = s.peer_addr().ok().map(|a| a.ip()).filter(|a| !known.contains(a) && known.len() < 16) {
        known.push(a);
        hub.tell(Input::Visitor(a.to_string()));
    }
    // Whoever asks for it stays connected, unless there is more to read than the question.
    s.keep = header(&head, "connection").is_some_and(|c| c.eq_ignore_ascii_case("keep-alive")) && early.is_empty()
        && header(&head, "content-length").is_none_or(|n| n == "0") && header(&head, "transfer-encoding").is_none();
    let (what, query) = rest.split_once('?').unwrap_or((rest, ""));
    match (method, what) {
        ("GET", "-") => {
            let to = format!("HTTP/1.1 302 Found\r\nLocation: /{code}/\r\nContent-Length: 0\r\n{}{GUARD}\r\n", after_this(s));
            s.write_all(to.as_bytes())
        }
        ("GET", "") => {
            const KIND: &str = "text/html; charset=utf-8\r\nContent-Encoding: gzip";
            if let Some(p) = PAGE {
                return reply(s, "200 OK", KIND, p);
            }
            hub.load_page();
            match &*hub.page.lock().unwrap() {
                Some(p) => reply(s, "200 OK", KIND, p),
                None => {
                    let t = [BARE, if velo_core::dev::ENABLED { LOG_LINK } else { "" }].concat();
                    reply(s, "200 OK", "text/html; charset=utf-8", t.as_bytes())
                }
            }
        }
        // What of the program is not in it, and whether it is there.
        ("GET", "parts") => {
            let there = if PAGE.is_some() || hub.load_page() { "there" } else { "missing" };
            let t = format!("{PART} {} {there}\n", hub.program.lock().unwrap().0);
            reply(s, "200 OK", "text/plain; charset=utf-8", t.as_bytes())
        }
        ("POST", "part" | "update") => {
            let (len, signature) = match authorize(s, what, &head, &early, hub, stop) {
                Ok(offer) => offer,
                Err(why) => return reply(s, "422 Unprocessable Content", "text/plain", why.as_bytes()),
            };
            s.write_all(b"HTTP/1.1 100 Continue\r\n\r\n")?;
            let r = if what == "part" {
                take(s, &head, early, MAX_PART).and_then(|d| {
                    if !d.ends_with(&signature) {
                        return Err("the page differs from the offer".into());
                    }
                    hub.take_part(&d)
                })
            } else {
                let result = receive(s, len, signature, hub);
                hub.receiving.store(0, Relaxed);
                result?
            };
            let (status, text) = match r {
                Ok(t) => ("200 OK", t),
                Err(t) => ("422 Unprocessable Content", t),
            };
            reply(s, status, "text/plain; charset=utf-8", text.as_bytes())
        }
        ("GET", "screen") => {
            hub.wanted.store(true, Relaxed);
            let f = hub.frame.lock().unwrap();
            let seen = f.1;
            let (f, _) = hub.ready.wait_timeout_while(f, Duration::from_millis(1500), |f| f.1 == seen).unwrap();
            let bytes = f.0.clone();
            drop(f);
            reply(s, "200 OK", "application/octet-stream", &bytes)
        }
        ("GET", "text") if velo_core::dev::ENABLED => {
            // The log lines after the one the page already has, then the figures.
            let from: u32 = query.parse().unwrap_or(0);
            let l = hub.log.lock().unwrap();
            let new = l.1.saturating_sub(from).min(l.0.len() as u32) as usize;
            let mut t = format!("{}\n{}\n", l.1, new);
            l.0.iter().skip(l.0.len() - new).for_each(|x| {
                t.push_str(&x.replace('\n', " "));
                t.push('\n');
            });
            drop(l);
            t.push_str(&hub.figures.lock().unwrap());
            reply(s, "200 OK", "text/plain; charset=utf-8", t.as_bytes())
        }
        // The log as a file, with what happened before the last restarts.
        ("GET", "log") if velo_core::dev::ENABLED => {
            let v = hub.library.get().map_or(vec![], |l| l.journal());
            s.keep = false;
            s.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n{GUARD}\r\n", v.iter().map(|f| f.1).sum::<u64>()).as_bytes())?;
            // It may grow while it is sent; only what was announced goes out.
            v.into_iter().try_for_each(|(f, n)| std::io::copy(&mut f.take(n), s).map(drop))
        }
        // What the battery has done: a table, for the page's picture of it and for others.
        ("GET", "battery") => match hub.library.get().and_then(|l| l.battery_file()) {
            Some(f) => {
                let n = f.metadata()?.len();
                s.keep = false;
                s.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: text/csv; charset=utf-8\r\nContent-Length: {n}\r\nConnection: close\r\n{GUARD}\r\n").as_bytes())?;
                std::io::copy(&mut f.take(n), s).map(drop)
            }
            None => reply(s, "404 Not Found", "text/plain", b"nothing yet"),
        },
        ("POST", "delete-log") if velo_core::dev::ENABLED => {
            if let Some(l) = hub.library.get() {
                l.delete_journal();
            }
            reply(s, "200 OK", "text/plain", b"")
        }
        ("GET", "storage") => {
            let v = hub.library.get().map(|l| l.storage());
            write_out(s, "application/json", |o| match v {
                Some(v) => describe(o, &v),
                None => o.write_str("null"),
            })
        }
        ("GET", "state") => {
            let t = hub.state.lock().unwrap().clone();
            reply(s, "200 OK", "application/json", (if t.is_empty() { "null" } else { &t }).as_bytes())
        }
        // Both answer "null" until the unit has fetched it.
        ("GET", "regions") => {
            let v = hub.library.get().and_then(|l| l.region_list());
            if v.is_none() {
                hub.tell(Input::Regions);
            }
            write_out(s, "application/json", |o| match v {
                Some(v) => regions_json(o, &v),
                None => o.write_str("null"),
            })
        }
        ("GET", "outline") => {
            let id = unescape(query);
            let o = hub.library.get().and_then(|l| l.outline(&id));
            // Asked for once a minute at most: the page comes back for it, and for the coasts.
            let again = |t: &(String, Instant)| t.0 != id || t.1.elapsed().as_secs() > 60;
            if o.as_ref().is_none_or(|o| o.water.is_none()) {
                let mut last = hub.outline.lock().unwrap_or_else(|e| e.into_inner());
                if last.as_ref().is_none_or(again) {
                    *last = Some((id.clone(), Instant::now()));
                    hub.tell(Input::Outline(id));
                }
            }
            write_out(s, "application/json", |out| match o {
                Some(o) => outline_json(out, &o),
                None => out.write_str("null"),
            })
        }
        ("POST", "square") => {
            let xy = query.split_once(',').and_then(|(x, y)| Some((x.parse().ok()?, y.parse().ok()?))).filter(|q: &(u32, u32)| q.0 < 512 && q.1 < 512);
            if let Some(q) = xy {
                hub.tell(Input::GetSquare(q));
            }
            reply(s, if xy.is_some() { "200 OK" } else { "404 Not Found" }, "text/plain", b"")
        }
        ("POST", "whole" | "update-whole" | "whole-size") => {
            let id = unescape(query);
            hub.tell(if what == "whole-size" { Input::WholeSize(id) } else { Input::Whole(id, what == "update-whole") });
            reply(s, "200 OK", "text/plain", b"")
        }
        ("POST", "profile") if velo_core::dev::ENABLED => {
            let v = hub.profile.get().map_or(vec![], |f| f(query));
            reply(s, "200 OK", "application/octet-stream", &v)
        }
        ("POST", "lines") if velo_core::dev::ENABLED => {
            hub.lines.store(query.parse().unwrap_or(0), Relaxed);
            reply(s, "200 OK", "text/plain", b"")
        }
        ("POST", "stop") => {
            hub.tell(Input::StopDownload);
            reply(s, "200 OK", "text/plain", b"")
        }
        ("POST", "find") => {
            let t: String = unescape(query).chars().filter(|c| !c.is_control()).take(48).collect();
            let ok = !t.trim().is_empty();
            if ok {
                hub.tell(Input::Find(t));
            }
            let (code, said): (_, &[u8]) = if ok { ("200 OK", b"look at the screen of the unit") } else { ("422 Unprocessable Content", b"type a name first") };
            reply(s, code, "text/plain", said)
        }
        ("POST", "forget-region") => {
            hub.tell(Input::ForgetRegion(unescape(query)));
            reply(s, "200 OK", "text/plain", b"Off the list.")
        }
        // One id in each line. An empty one stands for the maps that belong to no region.
        ("POST", "delete-regions") => {
            let ids = take(s, &head, early, 32 << 10).map(|b| String::from_utf8_lossy(&b).split('\n').map(|l| l.trim().to_string()).collect::<Vec<_>>());
            if let Ok(ids) = &ids {
                hub.tell(Input::DeleteRegions(ids.clone()));
            }
            reply(s, if ids.is_ok() { "200 OK" } else { "422 Unprocessable Content" }, "text/plain", if ids.is_ok() { "Deleting…".as_bytes() } else { b"it did not arrive" })
        }
        ("POST", "copy-rides") => {
            hub.tell(Input::TakeRides);
            reply(s, "200 OK", "text/plain", b"")
        }
        ("POST", "update-all" | "heights") => {
            hub.tell(if what == "heights" { Input::Heights } else { Input::UpdateAll });
            reply(s, "200 OK", "text/plain", b"")
        }
        ("GET", "map") | ("POST", "maps") | (_, "route" | "ride" | "activity" | "story" | "show-ride" | "again" | "delete" | "delete-route" | "rename-route" | "delete-ride" | "delete-stock") => {
            let Some(l) = hub.library.get() else {
                return reply(s, "422 Unprocessable Content", "text/plain", b"the storage chip is not available");
            };
            let name = unescape(query);
            let r = match (method, what) {
                ("GET", "map") => return send_file(s, l, Kind::Map, &name),
                ("GET", "activity") => return send_file(s, l, Kind::Ride, &name),
                ("GET", "story") => {
                    let story = l.story(&name, 1200);
                    return match story {
                        Ok(t) => reply(s, "200 OK", "application/json; charset=utf-8", story_json(&t).as_bytes()),
                        Err(e) => reply(s, "404 Not Found", "text/plain; charset=utf-8", e.as_bytes()),
                    };
                }
                ("POST", "show-ride") if l.has(Kind::Ride, &name) => {
                    hub.tell(Input::ShowRide(name));
                    Ok("look at the screen of the unit".into())
                }
                ("POST", "activity") => take_ride(s, &head, early, l),
                ("POST", "again") => l.ride_as_route(&name).map(|n| format!("{n} is saved as a route")),
                ("POST", "delete-ride") => l.delete(Kind::Ride, &name).map(|_| "deleted".into()),
                ("POST", "maps") => {
                    let r = take_maps(s, &head, &early, hub, l);
                    if r.is_err() {
                        // Let what is already on its way arrive, or the sender never gets to read the answer.
                        s.set_read_timeout(Some(Duration::from_millis(300)))?;
                        let _ = std::io::copy(&mut (&mut *s).take(512 * 1024), &mut std::io::sink());
                    }
                    r
                }
                ("GET", "route") => return send_route(s, l, &name),
                ("POST", "route") => take_route(s, &head, early, l, &name),
                ("POST", "ride") if l.has(Kind::Route, name.trim_start_matches('<')) => {
                    hub.tell(Input::Ride(name));
                    Ok("the route starts on the unit, or as soon as the demo is off".into())
                }
                ("POST", "delete") => l.delete(Kind::Map, &name).map(|_| "deleted".into()),
                // The new name comes as the content.
                ("POST", "rename-route") => take(s, &head, early, 400).and_then(|b| String::from_utf8(b).map_err(|e| e.to_string())).and_then(|to| l.rename_route(&name, &to)).map(|to| {
                    hub.tell(Input::Renamed(name.clone(), to.clone()));
                    format!("the route is now called {to}")
                }),
                ("POST", "delete-route") => l.delete(Kind::Route, &name).map(|_| "deleted".into()),
                ("POST", "delete-stock") => l.delete_stock_map(&name).map(|_| "deleted".into()),
                _ => Err("there is no such file".into()),
            };
            // Who sends many files says so: looking through all of them after each one takes time.
            if header(&head, "x-more").is_none() {
                hub.tell(Input::StorageChanged);
            }
            let (status, t) = match &r {
                Ok(t) => ("200 OK", t),
                Err(t) => ("422 Unprocessable Content", t),
            };
            reply(s, status, "text/plain; charset=utf-8", t.as_bytes())
        }
        // The names of everything that can be arranged, and how it is arranged now. Nothing secret is in either.
        ("GET", "words") => reply(s, "200 OK", "application/json", words_json().as_bytes()),
        ("GET", "setup") => {
            let f = hub.setup.lock().unwrap().clone();
            reply(s, "200 OK", "application/octet-stream", &f)
        }
        ("POST", "setup") => {
            let r = take(s, &head, early, MAX_SETUP).and_then(|b| Setup::from_file(&b).ok_or("this is not a setup, or it is damaged".into()));
            match r {
                Ok(n) => {
                    hub.tell(Input::Setup(Box::new(n)));
                    reply(s, "200 OK", "text/plain", b"")
                }
                Err(t) => reply(s, "422 Unprocessable Content", "text/plain; charset=utf-8", t.as_bytes()),
            }
        }
        ("GET", "version") => {
            let v = hub.version.lock().unwrap().clone();
            reply(s, "200 OK", "text/plain; charset=utf-8", v.as_bytes())
        }
        // Changing something takes a POST, so no link or picture elsewhere can do it.
        ("POST", "input") => {
            let Some(i) = input(query) else {
                return reply(s, "422 Unprocessable Content", "text/plain", b"Unsupported input");
            };
            let mut q = hub.input.lock().unwrap();
            if q.len() < 64 {
                q.push_back(i);
            }
            drop(q);
            reply(s, "200 OK", "text/plain", b"")
        }
        _ => reply(s, "404 Not Found", "text/plain", b""),
    }
}

fn header<'a>(head: &'a str, name: &str) -> Option<&'a str> {
    head.lines().find_map(|l| l.split_once(':').filter(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.trim()))
}

/// Whether two codes are the same, without telling by the time it takes how much of a guess was right.
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0, |d, (x, y)| d | (x ^ y)) == 0
}

/// A browser says which address it was told to open, and which page asks. This unit has no name, only a number: with a name
/// there, some other site has made its own name point here. And only this page may change anything here.
fn allowed(head: &str, scheme: &str) -> bool {
    let Some(host) = header(head, "host") else { return header(head, "origin").is_none() };
    let name = host.rsplit_once(':').filter(|(_, port)| port.bytes().all(|b| b.is_ascii_digit())).map_or(host, |(n, _)| n);
    let number = name == "localhost" || name.trim_matches(['[', ']']).parse::<std::net::IpAddr>().is_ok();
    number && header(head, "origin").is_none_or(|o| o.strip_prefix(scheme) == Some(host))
}

/// Undoes the %XX of an address.
fn unescape(q: &str) -> String {
    let (b, mut out, mut i) = (q.as_bytes(), Vec::new(), 0);
    while i < b.len() {
        let hex = (b[i] == b'%').then(|| q.get(i + 1..i + 3).and_then(|h| u8::from_str_radix(h, 16).ok())).flatten();
        out.push(hex.unwrap_or(b[i]));
        i += if hex.is_some() { 3 } else { 1 };
    }
    String::from_utf8(out).unwrap_or_default()
}

/// Text as a JSON string.
fn quoted(t: &str) -> String {
    let mut o = String::from('"');
    for c in t.chars() {
        match c {
            '"' | '\\' => o.extend(['\\', c]),
            c if c < ' ' => o.push_str(&format!("\\u{:04x}", c as u32)),
            c => o.push(c),
        }
    }
    o.push('"');
    o
}

/// A long answer goes out as it is written, a few kilobytes at a time: with hundreds of maps it would need more memory in one
/// piece than there may be. Its length is not known before, so it ends where the connection does.
struct Sheet<'a>(&'a mut Link, Vec<u8>, std::io::Result<()>);
impl std::fmt::Write for Sheet<'_> {
    fn write_str(&mut self, t: &str) -> std::fmt::Result {
        for t in t.as_bytes().chunks(4 << 10) {
            if self.1.len() + t.len() > 4 << 10 {
                self.send()?;
            }
            self.1.extend_from_slice(t);
        }
        Ok(())
    }
}
impl Sheet<'_> {
    fn send(&mut self) -> std::fmt::Result {
        self.2 = self.0.write_all(&self.1);
        self.1.clear();
        self.2.as_ref().map(drop).map_err(|_| std::fmt::Error)
    }
}
type Out<'a> = &'a mut dyn std::fmt::Write;
fn write_out(s: &mut Link, kind: &str, f: impl FnOnce(Out) -> std::fmt::Result) -> std::io::Result<()> {
    s.keep = false;
    s.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: {kind}\r\nConnection: close\r\n{GUARD}\r\n").as_bytes())?;
    let mut o = Sheet(s, Vec::with_capacity(4 << 10), Ok(()));
    let _ = f(&mut o).and_then(|_| o.send());
    o.2
}
/// What JSON calls a list.
fn list<T>(o: Out, v: impl IntoIterator<Item = T>, mut f: impl FnMut(Out, T) -> std::fmt::Result) -> std::fmt::Result {
    o.write_char('[')?;
    for (i, x) in v.into_iter().enumerate() {
        if i > 0 {
            o.write_char(',')?;
        }
        f(o, x)?;
    }
    o.write_char(']')
}

fn describe(o: Out, s: &velo_core::storage::Storage) -> std::fmt::Result {
    write!(o, "{{\"total\":{},\"free\":{},\"mapVersion\":{},\"maps\":", s.total, s.free, velo_core::map::VERSION)?;
    list(o, &s.maps, |o, m| {
        let square = m.square.map_or("null".into(), |q| format!("[{},{}]", q.0, q.1));
        write!(o, "{{\"name\":{},\"title\":{},\"bytes\":{},\"km\":[{:.0},{:.0}],\"date\":{},\"square\":{square},\"part\":{},\"share\":{}}}", quoted(&m.name), quoted(m.title()), m.bytes, m.km.0, m.km.1, m.date, m.part, m.share)
    })?;
    o.write_str(",\"routes\":")?;
    list(o, &s.routes, |o, r| write!(o, "{{\"name\":{},\"km\":{:.1},\"climb\":{}}}", quoted(&r.name), r.km, r.climb.map_or("null".into(), |c| format!("{c:.0}"))))?;
    o.write_str(",\"rides\":")?;
    list(o, &s.rides, |o, r| write!(o, "{{\"name\":{},\"bytes\":{},\"km\":{:.1},\"seconds\":{},\"climb\":{:.0}}}", quoted(&r.name), r.bytes, r.metres / 1000.0, r.moving_ms / 1000, r.climbed))?;
    o.write_str(",\"regions\":")?;
    list(o, &s.regions, |o, r| {
        let goes = s.sum(&r.id).map_or(0, |x| x.goes);
        write!(o, "{{\"id\":{},\"name\":{},\"share\":{},\"within\":{:?},\"parts\":[{},{}],\"goes\":{goes},\"squares\":", quoted(&r.id), quoted(&r.name), velo_core::map::share(&r.id), r.within, r.parts.0, r.parts.1)?;
        squares_json(o, &r.squares)?;
        o.write_char('}')
    })?;
    o.write_str(",\"stock\":")?;
    list(o, &s.stock, |o, f| write!(o, "{{\"name\":{},\"bytes\":{},\"files\":{}}}", quoted(&f.name), f.bytes, f.files))?;
    o.write_str(",\"stockMaps\":")?;
    list(o, &s.stock_maps, |o, (n, b)| write!(o, "{{\"name\":{},\"bytes\":{b}}}", quoted(n)))?;
    write!(o, ",\"bare\":{},\"stockRides\":{},\"heights\":", s.bare, s.stock_rides)?;
    squares_json(o, &s.heights)?;
    o.write_char('}')
}

/// What can be chosen, for the page to build its lists from. A page or an option in here has the same numbers
/// as in the setup file.
fn words_json() -> String {
    // A few kilobytes, whatever is on the chip.
    fn list<T>(v: impl IntoIterator<Item = T>, f: impl Fn(T) -> String) -> String {
        format!("[{}]", v.into_iter().map(f).collect::<Vec<_>>().join(","))
    }
    let opts = |o: &Options| list(Opt::ALL, |k| o.get(*k).to_string());
    let page = |p: DataPage| format!("{{\"on\":{},\"cells\":{}}}", p.on, list(p.cells.all(), |c| format!("[{},{},{},{},{}]", c.x, c.y, c.w, c.h, c.shows as u8)));
    let keys = |k: setup::Keys| list(k, |a| (a as u8).to_string());
    let areas = list(&AREAS, |a| {
        let items = a.items.iter().filter_map(|i| match i {
            Item::Head(n) => Some(format!("{{\"head\":{}}}", quoted(n))),
            Item::Opt(o, ..) => Some(format!("{{\"opt\":{}}}", *o as u8)),
            Item::Switch(n, s, ..) => velo_core::dev::PROFILE.contains(s).then(|| format!("{{\"name\":{},\"bit\":{}}}", quoted(n), *s as u8)),
            _ => None,
        });
        format!("{{\"name\":{},\"items\":{}}}", quoted(a.name), list(items, |i| i))
    });
    format!(
        "{{\"tones\":{},\"options\":{},\"areas\":{areas},\"mine\":{},\"actions\":{},\"slots\":{},\"keySets\":{},\"map\":{},\"usual\":{},\"least\":[{},{}],\"figures\":{},\"groups\":{},\"pages\":{},\"profiles\":{},\"most\":[{},{},{},{MAX_CELLS}]}}",
        list(0..TONES, |t| quoted(velo_core::sound::Sound::of(t).unwrap_or(""))),
        list(Opt::ALL, |o| format!("{{\"name\":{},\"choices\":{},\"help\":{},\"mine\":{}}}", quoted(o.name()), list(o.choices(), |c| quoted(c)), quoted(o.help()), o.mine())),
        velo_core::arrange::MINE,
        list(Action::ALL, |a| quoted(a.name())),
        list(setup::SLOTS, quoted),
        list(setup::KEY_SETS.iter().enumerate(), |(i, k)| format!("{{\"name\":{},\"help\":{},\"keys\":{}}}", quoted(k.0), quoted(k.1), keys(setup::key_set(i)))),
        Figure::Map as u8,
        list(Figure::USUAL, |f| (f as u8).to_string()),
        LEAST.0,
        LEAST.1,
        list(Figure::ALL, |f| format!("[{},{},{}]", quoted(f.name()), f.group() as u8, f.is_view() as u8)),
        list(Group::ALL, |g| quoted(g.name())),
        list(setup::PAGE_IDEAS.iter().enumerate(), |(i, n)| format!("{{\"name\":{},\"page\":{}}}", quoted(n), page(setup::page_idea(i)))),
        list(setup::PROFILE_IDEAS.iter().enumerate(), |(i, n)| {
            let p = setup::profile_idea(i);
            format!("{{\"name\":{},\"help\":{},\"switches\":{},\"options\":{},\"pages\":{}}}", quoted(n.0), quoted(n.1), p.switches, opts(&p.options), list(p.pages, page))
        }),
        setup::MAX_PROFILES,
        setup::MAX_PAGES,
        setup::MAX_NAME
    )
}

fn squares_json(o: Out, v: &[(u32, u32)]) -> std::fmt::Result {
    list(o, v, |o, q| write!(o, "[{},{}]", q.0, q.1))
}
fn regions_json(o: Out, v: &[Region]) -> std::fmt::Result {
    list(o, v, |o, r| write!(o, "[{},{},{}]", quoted(&r.id), quoted(&r.name), quoted(&r.parent)))
}
/// The outline in units of squares, which is what the page draws in.
fn outline_json(o: Out, x: &Outline) -> std::fmt::Result {
    let size = (square_bounds((1, 0)).x0 - square_bounds((0, 0)).x0) as f64;
    // Ready for an SVG path, which is a third shorter than lists of numbers and nothing the page has to put together.
    let path = |o: Out, rings: &[Vec<Pt>]| {
        o.write_char('"')?;
        for r in rings {
            for (i, p) in r.iter().enumerate() {
                write!(o, "{}{:.3} {:.3}", if i == 0 { 'M' } else { 'L' }, p.x as f64 / size, p.y as f64 / size)?;
            }
            o.write_char('Z')?;
        }
        o.write_char('"')
    };
    write!(o, "{{\"id\":{},\"name\":{},\"share\":{},\"land\":", quoted(&x.id), quoted(&x.name), velo_core::map::share(&x.id))?;
    path(o, &x.rings)?;
    o.write_str(",\"water\":")?;
    match &x.water {
        Some(w) => list(o, w, |o, a| path(o, a))?,
        None => o.write_str("null")?,
    }
    o.write_str(",\"squares\":")?;
    squares_json(o, &x.squares)?;
    o.write_char('}')
}

fn escape_xml(t: &str) -> String {
    t.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}
/// A route as a GPX file, so that it can be used anywhere.
fn send_route(s: &mut Link, l: &Library, name: &str) -> std::io::Result<()> {
    let r = match l.route(name) {
        Ok(r) => r,
        Err(e) => return reply(s, "404 Not Found", "text/plain; charset=utf-8", e.as_bytes()),
    };
    write_out(s, "application/gpx+xml; charset=utf-8", |o| {
        write!(o, "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<gpx version=\"1.1\" creator=\"velo-rs\" xmlns=\"http://www.topografix.com/GPX/1/1\">\n<trk><name>{}</name><trkseg>\n", escape_xml(&r.name))?;
        for (i, p) in r.pts.iter().enumerate() {
            let (lat, lon) = p.to_lat_lon();
            write!(o, "<trkpt lat=\"{lat:.6}\" lon=\"{lon:.6}\">")?;
            if let Some(e) = r.ele.get(i) {
                write!(o, "<ele>{:.1}</ele>", *e as f32 / 10.0)?;
            }
            o.write_str("</trkpt>\n")?;
        }
        o.write_str("</trkseg></trk>\n</gpx>\n")
    })
}

/// The whole of what is being sent, if it is not more than `most`.
fn take(s: &mut Link, head: &str, early: Vec<u8>, most: usize) -> Result<Vec<u8>, String> {
    let len: usize = header(head, "content-length").and_then(|v| v.parse().ok()).ok_or("the size is missing")?;
    if len > most {
        return Err("this file is too large".into());
    }
    s.set_read_timeout(Some(Duration::from_secs(20))).map_err(|e| e.to_string())?;
    let mut b = early;
    let more = len.saturating_sub(b.len());
    velo_core::memory::exactly(&mut b, more).map_err(|_| "there is not enough memory for this file")?;
    let mut part = vec![0u8; 8192];
    while b.len() < len {
        let n = s.read(&mut part).ok().filter(|n| *n > 0).ok_or("it did not arrive completely")?;
        b.extend_from_slice(&part[..n.min(len - b.len())]);
    }
    Ok(b)
}

/// Stores an uploaded FIT file as a ride.
fn take_ride(s: &mut Link, head: &str, early: Vec<u8>, l: &Library) -> Result<String, String> {
    let len: u64 = header(head, "content-length").and_then(|v| v.parse().ok()).ok_or("the size is missing")?;
    s.set_read_timeout(Some(Duration::from_secs(20))).map_err(|e| e.to_string())?;
    let r = l.add_ride(&mut early.as_slice().chain(&mut *s).take(len), len);
    if r.is_err() {
        // Let the rest arrive, or the sender never gets to read the answer.
        let _ = s.set_read_timeout(Some(Duration::from_millis(300)));
        let _ = std::io::copy(&mut s.take(512 * 1024), &mut std::io::sink());
    }
    r
}

/// All about a ride. Its way is drawn as a line on nothing: no map comes from anywhere, and no place goes there.
fn story_json(t: &fit::Story) -> String {
    let u = velo_core::units::Units::default();
    let list = |v: &[String]| format!("[{}]", v.iter().map(|t| quoted(t)).collect::<Vec<_>>().join(","));
    let all: Vec<String> = velo_core::story::figures(t, &u).into_iter().flatten().map(|(n, t)| list(&[n.into(), t])).collect();
    // What the columns are, then a line for each.
    let [far, time, fast, up] = velo_core::story::lap_heads(&u);
    let laps: Vec<String> = core::iter::once(["Lap".into(), far, time, fast, up]).chain(velo_core::story::laps(t, &u)).map(|l| list(&l)).collect();
    let p = &t.ridden.pts;
    let (x0, y0) = (p.iter().map(|p| p.x).min().unwrap_or(0), p.iter().map(|p| p.y).min().unwrap_or(0));
    let k = p.first().map_or(1.0, |p| p.metres_per_unit());
    let way: Vec<String> = p.iter().map(|p| format!("{:.0},{:.0}", (p.x - x0) as f32 * k, (p.y - y0) as f32 * k)).collect();
    let heights: Vec<String> = t.ridden.ele.iter().map(|e| format!("{}", e / 10)).collect();
    format!("{{\"figures\":[{}],\"laps\":[{}],\"way\":[{}],\"heights\":[{}]}}", all.join(","), laps.join(","), way.join(","), heights.join(","))
}

/// Stores an uploaded GPX file as a route. Its turns are worked out when it is first ridden.
fn take_route(s: &mut Link, head: &str, early: Vec<u8>, l: &Library, name: &str) -> Result<String, String> {
    let b = take(s, head, early, library::MAX_GPX)?;
    l.route_of(name, b)
}

fn send_file(s: &mut Link, l: &Library, kind: Kind, name: &str) -> std::io::Result<()> {
    s.keep = false;
    let (mut f, len) = match l.read(kind, name) {
        Ok(f) => f,
        Err(e) => return reply(s, "404 Not Found", "text/plain; charset=utf-8", e.as_bytes()),
    };
    s.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: {len}\r\nConnection: close\r\n{GUARD}\r\n").as_bytes())?;
    let mut buf = vec![0u8; 16 * 1024];
    loop {
        match f.read(&mut buf)? {
            0 => return Ok(()),
            n => s.write_all(&buf[..n])?,
        }
    }
}

/// What a visitor sends: first what has come along with the question. Counts how long nothing was there.
struct Body<'a> {
    early: &'a [u8],
    s: &'a mut Link,
    waited: Duration,
}
impl Read for Body<'_> {
    fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> {
        if !self.early.is_empty() {
            return Read::read(&mut self.early, b);
        }
        let t = Instant::now();
        let r = self.s.read(b);
        self.waited += t.elapsed();
        r
    }
}

/// Stores all files of a parcel. A sender with several parcels says how much went before this
/// one and how much it is altogether, so that the rider sees one progress and not many.
fn take_maps(s: &mut Link, head: &str, early: &[u8], hub: &Hub, l: &Library) -> Result<String, String> {
    let number = |k: &str| header(head, k).and_then(|v| v.parse::<u64>().ok());
    let len = number("content-length").ok_or("the size is missing")?;
    if len > l.room() {
        return Err("there is not enough room".into());
    }
    s.set_read_timeout(Some(Duration::from_secs(20))).map_err(|e| e.to_string())?;
    let (before, all) = (number("x-before").unwrap_or(0), number("x-all").unwrap_or(len).max(len));
    let _fast = hub.hurry();
    // Not complete before it is stored.
    let show = |n: u64| hub.arrived((before + n).min(all.saturating_sub(1000)), all);
    show(0);
    let (began, mut body) = (Instant::now(), Body { early, s, waited: Duration::ZERO });
    let r = l.take_parcel(&mut body, len, &mut |n| show(n));
    let (took, waited) = (began.elapsed().as_secs_f32(), body.waited.as_secs_f32());
    match &r {
        Ok(_) if before + len >= all => hub.arrived(all, all),
        // More is to come, or whoever sends goes on after the break.
        Ok(_) => {}
        Err(e) if e == library::parcel::BROKEN => {}
        Err(_) => hub.arrived(0, 0),
    }
    let files = r?;
    let mb = len as f32 / 1e6;
    hub.tell(Input::Note(format!("maps: {files} from a computer, {mb:.1} MB in {took:.1} s: {:.2} MB/s; waiting for it {waited:.1}, storing {:.1}", mb / took.max(0.01), took - waited)));
    Ok(format!("{files} files"))
}

/// Lets what is on its way arrive, or the sender never gets to read why it was refused.
fn drain(s: &mut Link, len: usize) -> std::io::Result<()> {
    s.set_read_timeout(Some(Duration::from_millis(500)))?;
    let _ = std::io::copy(&mut s.take(len as u64), &mut std::io::sink());
    Ok(())
}

/// Read only a signed offer. No allocation for the file, storage writes or body reads before a local yes.
fn authorize(s: &Link, path: &str, head: &str, early: &[u8], hub: &Hub, stop: &AtomicBool) -> Result<(usize, Vec<u8>), &'static str> {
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
    let signature = |name| -> Option<Vec<u8>> {
        let hex = header(head, name)?.as_bytes();
        if hex.len() != 128 || !hex.iter().all(u8::is_ascii_hexdigit) {
            return None;
        }
        hex.as_chunks::<2>().0.iter().map(|h| u8::from_str_radix(std::str::from_utf8(h).ok()?, 16).ok()).collect()
    };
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
fn receive(s: &mut Link, len: usize, signature: Vec<u8>, hub: &Hub) -> std::io::Result<Result<String, String>> {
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
    *hub.update.lock().unwrap() = Some(Upload { image, signature, from });
    let v = hub.verdict.lock().unwrap();
    let (mut v, _) = hub.decided.wait_timeout_while(v, Duration::from_millis(DECIDE_MS), |v| v.is_none()).unwrap();
    Ok(v.take().unwrap_or(Err("the unit did not decide in time".into())))
}

/// So many the buzzer has.
const TONES: u8 = 28;

fn input(q: &str) -> Option<Input> {
    match q {
        "left" => return Some(Input::Button(Button::Left)),
        "right" => return Some(Input::Button(Button::Right)),
        "power" => return Some(Input::Button(Button::Power)),
        "hold-left" => return Some(Input::Hold(Button::Left)),
        "hold-right" => return Some(Input::Hold(Button::Right)),
        "bench" if velo_core::dev::ENABLED => return Some(Input::Bench),
        "demo=1" if velo_core::dev::ENABLED => return Some(Input::Demo(true)),
        "demo=0" if velo_core::dev::ENABLED => return Some(Input::Demo(false)),
        _ => {}
    }
    if let Some(t) = q.strip_prefix("tone=") {
        return t.parse().ok().filter(|t| velo_core::dev::ENABLED && *t < TONES).map(Input::Tone);
    }
    let list = q.strip_prefix("touch=")?;
    let mut out = Vec::new();
    for p in list.split(';').filter(|p| !p.is_empty()).take(2) {
        let (x, y) = p.split_once(',')?;
        let (x, y): (i32, i32) = (x.parse().ok()?, y.parse().ok()?);
        out.push((x.clamp(0, SCREEN_W as i32 - 1), y.clamp(0, SCREEN_H as i32 - 1)));
    }
    Some(Input::Touch(out))
}

/// What becomes of the connection after this answer.
fn after_this(s: &Link) -> &'static str {
    if s.keep { "Connection: keep-alive\r\n" } else { "Connection: close\r\n" }
}
fn reply(s: &mut Link, status: &str, kind: &str, body: &[u8]) -> std::io::Result<()> {
    let head = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\n{}{GUARD}\r\n",
        body.len(),
        after_this(s)
    );
    s.write_all(head.as_bytes())?;
    s.write_all(body)
}

#[cfg(test)]
mod tests {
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
        assert_eq!(w.matches("\"help\"").count(), Opt::ALL.len() + setup::KEY_SETS.len() + setup::PROFILE_IDEAS.len());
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
}
