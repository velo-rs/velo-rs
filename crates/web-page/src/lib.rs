//! The web page of the unit: its live screen in a browser on the same network, with the mouse or a finger standing in for
//! touch.
//!
//! It shows what the unit shows, the rider's position too. So it runs only while it is switched on at the unit;
//! every address contains a code shown on the unit's screen; a page opened elsewhere cannot guess it; and
//! after a number of wrong guesses the page stops. On the unit all of it is encrypted (`link.rs`). The Wi-Fi password never
//! comes near it. The log, the figures and the other tools for developers are there in the developer build only.
//!
//! It manages the maps and routes on the storage chip, by country and region too: everything it can write or delete there is in our own folder,
//! and of the stock firmware's files it shows only how much room each folder takes. Its country maps are the
//! exception: they can be deleted.
//!
//! The pages, buttons and options of the unit can be arranged here as well, and kept as a file.
//!
//! Signed offers for firmware and web page uploads need permission on the unit. Installing a verified
//! firmware image requires a second local confirmation.
mod files;
mod link;
mod lists;
mod updates;
pub use link::{Cipher, Door, Link, Lock};
use files::{files, take};
use lists::*;
use updates::{authorize, receive};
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
    /// The rider has said yes already, before it was fetched.
    pub agreed: bool,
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

/// What a visitor asks for: `GET /<code>/<what>?<query>`.
struct Question<'a> {
    method: &'a str,
    what: &'a str,
    query: &'a str,
    /// All lines before the content.
    head: &'a str,
    code: &'a str,
    /// What of the content has come with them.
    early: Vec<u8>,
}

/// Reads a question to the end of its head, and what came with it; `None` if that does not come in time.
fn read_head(s: &mut Link) -> std::io::Result<Option<(Vec<u8>, Vec<u8>)>> {
    let mut buf = Vec::new();
    let mut part = [0u8; 512];
    let began = Instant::now();
    let end = loop {
        if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break i + 4;
        }
        let n = s.read(&mut part)?;
        if n == 0 || buf.len() > 4096 || began.elapsed() > Duration::from_millis(HEAD_MS) {
            return Ok(None);
        }
        buf.extend_from_slice(&part[..n]);
    };
    let early = buf.split_off(end);
    Ok(Some((buf, early)))
}
fn answer(s: &mut Link, code: &str, hub: &Hub, wrong: &mut Vec<String>, known: &mut Vec<std::net::IpAddr>, stop: &AtomicBool) -> std::io::Result<()> {
    let Some((buf, early)) = read_head(s)? else { return Ok(()) };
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
    let q = Question { method, what, query, head: &head, code, early };
    match (method, what) {
        ("GET", "-" | "" | "parts" | "version") | ("POST", "part" | "update") => program(s, q, hub, stop),
        ("GET", "text" | "log") | ("POST", "delete-log" | "profile" | "lines") if velo_core::dev::ENABLED => developer(s, q, hub),
        ("GET", "map") | ("POST", "maps") | (_, "route" | "ride" | "activity" | "story" | "show-ride" | "again" | "delete" | "delete-route" | "rename-route" | "delete-ride" | "delete-stock") => files(s, q, hub),
        ("GET", _) => look(s, q, hub),
        // Changing something takes a POST, so no link or picture elsewhere can do it.
        ("POST", _) => wish(s, q, hub),
        _ => nothing(s),
    }
}
/// The answer to everything that there is not.
fn nothing(s: &mut Link) -> std::io::Result<()> {
    reply(s, "404 Not Found", "text/plain", b"")
}

/// The page itself, and a new page or program for the unit.
fn program(s: &mut Link, Question { what, head, code, early, .. }: Question, hub: &Hub, stop: &AtomicBool) -> std::io::Result<()> {
    match what {
        "-" => {
            let to = format!("HTTP/1.1 302 Found\r\nLocation: /{code}/\r\nContent-Length: 0\r\n{}{GUARD}\r\n", after_this(s));
            s.write_all(to.as_bytes())
        }
        "" => {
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
        "parts" => {
            let there = if PAGE.is_some() || hub.load_page() { "there" } else { "missing" };
            let t = format!("{PART} {} {there}\n", hub.program.lock().unwrap().0);
            reply(s, "200 OK", "text/plain; charset=utf-8", t.as_bytes())
        }
        "part" | "update" => {
            let (len, signature) = match authorize(s, what, head, &early, hub, stop) {
                Ok(offer) => offer,
                Err(why) => return reply(s, "422 Unprocessable Content", "text/plain", why.as_bytes()),
            };
            s.write_all(b"HTTP/1.1 100 Continue\r\n\r\n")?;
            let r = if what == "part" {
                take(s, head, early, MAX_PART).and_then(|d| {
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
        "version" => {
            let v = hub.version.lock().unwrap().clone();
            reply(s, "200 OK", "text/plain; charset=utf-8", v.as_bytes())
        }
        _ => nothing(s),
    }
}

/// The tools for developers.
fn developer(s: &mut Link, Question { what, query, .. }: Question, hub: &Hub) -> std::io::Result<()> {
    match what {
        "text" => {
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
        "log" => {
            let v = hub.library.get().map_or(vec![], |l| l.journal());
            s.keep = false;
            s.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n{GUARD}\r\n", v.iter().map(|f| f.1).sum::<u64>()).as_bytes())?;
            // It may grow while it is sent; only what was announced goes out.
            v.into_iter().try_for_each(|(f, n)| std::io::copy(&mut f.take(n), s).map(drop))
        }
        "delete-log" => {
            if let Some(l) = hub.library.get() {
                l.delete_journal();
            }
            reply(s, "200 OK", "text/plain", b"")
        }
        "profile" => {
            let v = hub.profile.get().map_or(vec![], |f| f(query));
            reply(s, "200 OK", "application/octet-stream", &v)
        }
        "lines" => {
            hub.lines.store(query.parse().unwrap_or(0), Relaxed);
            reply(s, "200 OK", "text/plain", b"")
        }
        _ => nothing(s),
    }
}

/// What is only looked at.
fn look(s: &mut Link, Question { what, query, .. }: Question, hub: &Hub) -> std::io::Result<()> {
    match what {
        "screen" => {
            hub.wanted.store(true, Relaxed);
            let f = hub.frame.lock().unwrap();
            let seen = f.1;
            let (f, _) = hub.ready.wait_timeout_while(f, Duration::from_millis(1500), |f| f.1 == seen).unwrap();
            let bytes = f.0.clone();
            drop(f);
            reply(s, "200 OK", "application/octet-stream", &bytes)
        }
        // What the battery has done: a table, for the page's picture of it and for others.
        "battery" => match hub.library.get().and_then(|l| l.battery_file()) {
            Some(f) => {
                let n = f.metadata()?.len();
                s.keep = false;
                s.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: text/csv; charset=utf-8\r\nContent-Length: {n}\r\nConnection: close\r\n{GUARD}\r\n").as_bytes())?;
                std::io::copy(&mut f.take(n), s).map(drop)
            }
            None => reply(s, "404 Not Found", "text/plain", b"nothing yet"),
        },
        "storage" => {
            let v = hub.library.get().map(|l| l.storage());
            write_out(s, "application/json", |o| match v {
                Some(v) => describe(o, &v),
                None => o.write_str("null"),
            })
        }
        "state" => {
            let t = hub.state.lock().unwrap().clone();
            reply(s, "200 OK", "application/json", (if t.is_empty() { "null" } else { &t }).as_bytes())
        }
        // Both answer "null" until the unit has fetched it.
        "regions" => {
            let v = hub.library.get().and_then(|l| l.region_list());
            if v.is_none() {
                hub.tell(Input::Regions);
            }
            write_out(s, "application/json", |o| match v {
                Some(v) => regions_json(o, &v),
                None => o.write_str("null"),
            })
        }
        "outline" => {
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
        // The names of everything that can be arranged, and how it is arranged now. Nothing secret is in either.
        "words" => reply(s, "200 OK", "application/json", words_json().as_bytes()),
        // Every text in the language of the unit, beside the English one that the page has.
        "language" => write_out(s, "application/json", |o| language_json(o)),
        "setup" => {
            let f = hub.setup.lock().unwrap().clone();
            reply(s, "200 OK", "application/octet-stream", &f)
        }
        _ => nothing(s),
    }
}

/// What the unit is asked to do. It decides itself whether and when.
fn wish(s: &mut Link, Question { what, query, head, early, .. }: Question, hub: &Hub) -> std::io::Result<()> {
    match what {
        "square" => {
            let xy = query.split_once(',').and_then(|(x, y)| Some((x.parse().ok()?, y.parse().ok()?))).filter(|q: &(u32, u32)| q.0 < 512 && q.1 < 512);
            if let Some(q) = xy {
                hub.tell(Input::GetSquare(q));
            }
            reply(s, if xy.is_some() { "200 OK" } else { "404 Not Found" }, "text/plain", b"")
        }
        "whole" | "update-whole" | "whole-size" => {
            let id = unescape(query);
            hub.tell(if what == "whole-size" { Input::WholeSize(id) } else { Input::Whole(id, what == "update-whole") });
            reply(s, "200 OK", "text/plain", b"")
        }
        "stop" => {
            hub.tell(Input::StopDownload);
            reply(s, "200 OK", "text/plain", b"")
        }
        "find" => {
            let t: String = unescape(query).chars().filter(|c| !c.is_control()).take(48).collect();
            let ok = !t.trim().is_empty();
            if ok {
                hub.tell(Input::Find(t));
            }
            let (code, said): (_, &[u8]) = if ok { ("200 OK", b"look at the screen of the unit") } else { ("422 Unprocessable Content", b"type a name first") };
            reply(s, code, "text/plain", said)
        }
        "forget-region" => {
            hub.tell(Input::ForgetRegion(unescape(query)));
            reply(s, "200 OK", "text/plain", b"Off the list.")
        }
        // One id in each line. An empty one stands for the maps that belong to no region.
        "delete-regions" => {
            let ids = take(s, head, early, 32 << 10).map(|b| String::from_utf8_lossy(&b).split('\n').map(|l| l.trim().to_string()).collect::<Vec<_>>());
            if let Ok(ids) = &ids {
                hub.tell(Input::DeleteRegions(ids.clone()));
            }
            reply(s, if ids.is_ok() { "200 OK" } else { "422 Unprocessable Content" }, "text/plain", if ids.is_ok() { "Deleting…".as_bytes() } else { b"it did not arrive" })
        }
        "copy-rides" => {
            hub.tell(Input::TakeRides);
            reply(s, "200 OK", "text/plain", b"")
        }
        "update-all" | "heights" => {
            hub.tell(if what == "heights" { Input::Heights } else { Input::UpdateAll });
            reply(s, "200 OK", "text/plain", b"")
        }
        "setup" => {
            let r = take(s, head, early, MAX_SETUP).and_then(|b| Setup::from_file(&b).ok_or("this is not a setup, or it is damaged".into()));
            match r {
                Ok(n) => {
                    hub.tell(Input::Setup(Box::new(n)));
                    reply(s, "200 OK", "text/plain", b"")
                }
                Err(t) => reply(s, "422 Unprocessable Content", "text/plain; charset=utf-8", t.as_bytes()),
            }
        }
        "input" => {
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
        _ => nothing(s),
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

/// Lets what is on its way arrive, or the sender never gets to read why it was refused.
fn drain(s: &mut Link, len: usize) -> std::io::Result<()> {
    s.set_read_timeout(Some(Duration::from_millis(500)))?;
    let _ = std::io::copy(&mut s.take(len as u64), &mut std::io::sink());
    Ok(())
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
mod tests;
