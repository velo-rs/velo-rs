//! The network side, on its own thread: Wi-Fi, map downloads and the web page. The radio is off unless
//! someone asked for it. The same thread does what would hold up the screen: see `library::desk`.
use crate::clocks::{Hurry, Table};
use crate::http::{Http, Stream};
use crate::tiles::{self, clock, Times};
use crate::journal::thread_outside;
use crate::{Event, HUB};
use esp_idf_svc::eventloop::EspSystemEventLoop;
use esp_idf_svc::hal::cpu::Core;
use esp_idf_svc::sys::*;
use library::desk::Desk;
use library::letters::Arriving;
use library::Library;
use std::collections::VecDeque;
use std::net::{Ipv4Addr, TcpListener};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use library::post::{channel, sync_channel, Receiver, RecvTimeoutError, Sender, SyncSender};
use std::sync::Arc;
use std::time::{Duration, Instant};
use velo_core::letters::{Face, FACES};
use velo_core::memory::{self, User};
use velo_core::net::{NetEvent, Request, Secret};
use velo_core::release::Release;
use velo_core::say;
use velo_core::storage::Job;
use velo_core::phone::Task;
use velo_core::online::{read_source, Download, Plan, SOURCE};

#[cfg(feature = "emulator")]
use crate::emulator::Radio;
#[cfg(not(feature = "emulator"))]
use crate::radio::Radio;
#[cfg(any(not(feature = "emulator"), feature = "bluetooth"))]
pub use crate::ble::Bluetooth;
#[cfg(all(feature = "emulator", not(feature = "bluetooth")))]
pub use crate::emulator::Bluetooth;

/// How much of the fast memory is free, in bytes.
#[cfg_attr(feature = "emulator", allow(dead_code))]
pub fn fast_memory() -> usize {
    // SAFETY: only reads a number.
    unsafe { heap_caps_get_free_size(MALLOC_CAP_INTERNAL | MALLOC_CAP_8BIT) }
}

pub enum Cmd {
    Scan,
    Join(String, Secret),
    Off,
    /// What the Bluetooth radio should do.
    Bluetooth(Task),
    Download(Box<Plan>),
    /// All of a region, or only what is newer.
    Whole(String, bool),
    /// How much that would be.
    WholeSize(String),
    /// The heights of the ground, for every square without.
    Heights,
    /// The first so many of the files with more letters.
    Letters(usize),
    /// Which release is the newest.
    Newest,
    /// The files of this one.
    Release(Box<Release>),
    /// The code to use, 0 for a new one; `None` closes the page.
    WebPage(Option<u32>),
    /// Something for `Desk`.
    Desk(Request),
    /// Answers once everything before it is done, so that the power can go.
    Settle(SyncSender<()>),
}

pub struct Net {
    tx: Sender<Cmd>,
    stop: Arc<AtomicBool>,
}

impl Net {
    pub fn start(events: Sender<Event>, sysloop: EspSystemEventLoop, library: Option<Arc<Library>>, secret: Option<[u8; 32]>) -> Self {
        let (tx, rx) = channel();
        let stop = Arc::new(AtomicBool::new(false));
        let cancel = stop.clone();
        let run = move || {
            let mut desk = Desk::new(library.clone());
            (desk.room, desk.small) = (crate::chip::room, crate::chip::small_room);
            desk.clock = Some(|| clock() as u32);
            let bluetooth = Bluetooth::new(events.clone());
            let mut w = Worker { events, bluetooth, wanted: Task::default(), rx, later: VecDeque::new(), radio: Radio::new(sysloop), online: None, web: None, page: None, secret, library, desk, lines: vec![], lacks: false, used: 0, source: None };
            #[cfg(feature = "bluetooth")]
            w.rehearse();
            loop {
                let next = w.later.pop_front().map_or_else(|| w.rx.recv_timeout(Duration::from_secs(2)), Ok);
                match next {
                    Ok(c) => w.command(c, &cancel),
                    Err(RecvTimeoutError::Timeout) => w.check(),
                    Err(RecvTimeoutError::Disconnected) => return,
                }
                crate::tell_stack("net");
            }
        };
        // On the first core: the screen has the second one (see sdkconfig.defaults). Its stack and those of the
        // page and the sensors are outside: the fast memory they would take is what lets both radios be on.
        const STACK: usize = 32 << 10;
        let _set = thread_outside(c"net", STACK, 5, Some(Core::Core0));
        if let Err(e) = std::thread::Builder::new().stack_size(STACK).spawn(run) {
            log!("net: {e}");
        }
        Self { tx, stop }
    }
    pub fn send(&self, c: Cmd) {
        if let Cmd::Download(_) | Cmd::Whole(..) | Cmd::Heights | Cmd::Letters(_) | Cmd::Release(_) = c {
            self.stop.store(false, Relaxed);
        }
        let _ = self.tx.send(c);
    }
    /// Hears something when all that was asked for so far is on the storage chip.
    pub fn settle(&self) -> Receiver<()> {
        let (tx, rx) = sync_channel(1);
        self.send(Cmd::Settle(tx));
        rx
    }
    pub fn stop_download(&self) {
        self.stop.store(true, Relaxed);
    }
}

pub struct Worker {
    pub events: Sender<Event>,
    rx: Receiver<Cmd>,
    /// What came during a download and has to wait for its end.
    later: VecDeque<Cmd>,
    pub radio: Radio,
    pub bluetooth: Bluetooth,
    /// What the sensors and the iPhone want of it.
    pub wanted: Task,
    /// Name of the network and our address on it.
    online: Option<(String, String)>,
    /// What the web page's key is made from. It comes from the storage chip.
    secret: Option<[u8; 32]>,
    web: Option<u32>,
    /// Tells the running web page to stop.
    page: Option<Arc<AtomicBool>>,
    pub library: Option<Arc<Library>>,
    pub desk: Desk,
    /// The connections of the last download, and when it was over: the next square can go on with them.
    pub lines: Vec<Http>,
    /// The last region had to do without its peaks or its open one-way roads.
    pub lacks: bool,
    used: i64,
    /// Where the tiles are and how old the map is, and when that was asked.
    source: Option<(String, u32, i64)>,
}

/// A file from the internet.
pub fn fetch(url: &str) -> Result<Vec<u8>, String> {
    let mut http = Http::new(url)?;
    match http.get(url, false) {
        Ok((200, b)) => Ok(b.to_vec()),
        r => {
            log!("net: {:?}", r.map(|x| x.0));
            Err("The server does not answer".into())
        }
    }
}

impl Worker {
    pub fn tell(&self, e: NetEvent) {
        let _ = self.events.send(Event::Net(e));
    }

    /// The Wi-Fi radio, on its way to be used. Only one of the radios is on at a time.
    fn wifi(&mut self) -> &mut Radio {
        self.bluetooth.off();
        &mut self.radio
    }
    /// The sensors and the iPhone have Bluetooth whenever Wi-Fi is off.
    fn sensors(&mut self) {
        if !self.radio.is_on() {
            self.bluetooth.set(self.wanted.clone());
        }
    }

    /// For the rehearsal of Bluetooth: the page is open, and the app does not know. On the unit the radios take turns.
    #[cfg(feature = "bluetooth")]
    fn rehearse(&mut self) {
        match self.radio.join("", &Secret::default()) {
            Ok(ip) => (self.online, self.web) = (Some((crate::emulator::NAME.into(), ip)), Some(100_001)),
            Err(e) => log!("net: {e}"),
        }
        self.open_page();
    }

    fn command(&mut self, c: Cmd, stop: &AtomicBool) {
        match c {
            Cmd::Bluetooth(w) => {
                self.wanted = w;
                self.sensors();
            }
            Cmd::Scan => match self.wifi().scan() {
                Ok(n) => {
                    log!("wifi: {} network(s) found", n.len());
                    self.tell(NetEvent::Networks(n));
                }
                Err(e) => {
                    log!("wifi: search failed: {e}");
                    self.tell(NetEvent::Failed("The radio does not start".into()));
                }
            },
            Cmd::Join(name, secret) => {
                self.close_page();
                self.online = None;
                self.lines.clear();
                match self.wifi().join(&name, &secret) {
                    Ok(ip) => {
                        log!("wifi: connected, address {ip}");
                        self.online = Some((name.clone(), ip));
                        self.tell(NetEvent::Online { name });
                        self.open_page();
                    }
                    Err(e) => {
                        log!("wifi: could not join: {e}");
                        self.tell(NetEvent::Failed(e));
                    }
                }
            }
            Cmd::Off => {
                self.close_page();
                self.online = None;
                self.lines.clear();
                self.radio.off();
                log!("wifi: off");
                self.sensors();
            }
            Cmd::Download(plan) => {
                let square = plan.square;
                let r = self.download(*plan, stop);
                match &r {
                    Ok(_) => log!("map: ready"),
                    Err(e) => log!("map: {e}"),
                }
                // It can be used now. The heights come after it, while the screen already opens the map.
                self.tell(NetEvent::Finished(r.clone()));
                if let (Ok(_), Some(l), false) = (&r, self.library.clone(), stop.load(Relaxed)) {
                    let v: Vec<_> = l.without_heights().into_iter().filter(|s| Some(*s) == square).collect();
                    // Without them it is a map all the same.
                    match self.ground(&v, stop, &mut |_| ()) {
                        Ok(0) => {}
                        Ok(_) => self.command(Cmd::Desk(Request::LookAtStorage), stop),
                        Err(e) => log!("heights: {e}"),
                    }
                }
            }
            Cmd::Heights => {
                let v = self.library.as_ref().map_or(vec![], |l| l.without_heights());
                let events = self.events.clone();
                let r = self.ground(&v, stop, &mut |done| drop(events.send(Event::Net(NetEvent::Progress { done, total: v.len(), bytes: done * 560_000 }))));
                self.tell(NetEvent::Finished(r.map(|n| say!("Elevation added: {} squares", n))));
            }
            Cmd::Letters(files) => {
                let r = self.letters(&FACES[..files.min(FACES.len())], stop);
                log!("letters: {}", r.as_ref().map_or_else(|e| e.as_str(), |_| "here"));
                // What the server said is no use to the rider; what is wrong with the file or the chip is.
                let own = |e: &str| e == library::letters::STOPPED || e.starts_with("The ") || e.contains("storage");
                self.tell(NetEvent::Finished(r.map(|_| if files > 1 { "Letters and emoji downloaded" } else { "Letters downloaded" }.into()).map_err(|e| if own(&e) { e } else { "The letter server does not answer".into() })));
            }
            Cmd::Newest => {
                let r = if self.online.is_some() { self.newest() } else { Err("this needs Wi-Fi".into()) };
                self.used = clock();
                self.tell(NetEvent::Release(r));
            }
            Cmd::Release(r) => {
                if let Err(e) = self.release(&r, stop) {
                    self.tell(NetEvent::Finished(Err(e)));
                }
                self.used = clock();
            }
            Cmd::Whole(id, update) => {
                // Should it break off, by a restart for instance, it goes on later by itself; but not for ever.
                let library = self.library.clone();
                let keep = |j: Option<&Job>| library.iter().for_each(|l| l.save_job(j));
                let tries = library.as_ref().and_then(|l| l.job()).filter(|j| j.id == id).map_or(0, |j| j.tries) + 1;
                keep(Some(&Job { id: id.clone(), update, tries }));
                let r = self.whole(&id, update, stop);
                if r.is_ok() || stop.load(Relaxed) {
                    keep(None);
                }
                log!("region: {}", r.as_ref().map_or_else(|e| e.as_str(), |_| "done"));
                self.tell(NetEvent::Finished(r));
            }
            Cmd::WholeSize(id) => {
                let r = self.whole_size(&id);
                self.tell(NetEvent::WholeSize(id, r));
            }
            Cmd::Settle(done) => {
                if let Some(l) = &self.library {
                    crate::journal::flush(l);
                }
                let _ = done.try_send(());
            }
            Cmd::Desk(r) => self.desk(r, if self.online.is_some() { fetch } else { |_| Err("This needs Wi-Fi".into()) }),
            Cmd::WebPage(code) => {
                self.web = code;
                self.close_page();
                self.open_page();
            }
        }
    }

    fn desk(&mut self, r: Request, mut fetch: fn(&str) -> Result<Vec<u8>, String>) {
        let clock = || clock() / 1000;
        let t = clock();
        let what = match r {
            Request::OpenRoute(_) | Request::LookAtRoute(_) | Request::Demo => "reading a route",
            Request::Regions => "the list of regions",
            Request::Outline(_) => "an outline",
            Request::Search(..) => "looking for a place",
            Request::Letters(_) | Request::Hanzi => "drawing letters",
            _ => "the storage chip",
        };
        let is_way = matches!(r, Request::FindWay(..));
        // The map goes on moving meanwhile.
        if is_way || matches!(r, Request::Search(..)) {
            crate::priority(crate::SEARCH);
        }
        let events = &self.events;
        let mut way = None;
        self.desk.answer(r, &mut fetch, |e| {
            if let NetEvent::Way(_, r) = &e {
                way = Some(r.as_ref().map_or_else(|e| e.clone(), |r| format!("{:.1} km", r.length() / 1000.0)));
            }
            let _ = events.send(Event::Net(e));
        });
        crate::priority(crate::NETWORK);
        if let Some(way) = way {
            // What it took, but not where.
            let e = &self.desk.effort;
            let [a, b, c] = e.took.map(|us| us / 1000);
            log!("way: {way} in {} ms: search {a}, line {b}, turns {c}; {} KB for it, {} tiles, {} overview, {} retries, {} junctions{}; {} bytes of stack left", clock() - t, e.room >> 10, e.tiles, e.first, e.off, e.junctions, if e.hurried { ", in a hurry" } else { "" }, crate::stack_left());
        }
        if !is_way && clock() - t > 300 {
            log!("{what} took {} ms", clock() - t);
        }
    }

    /// Between two tiles: a rider who takes a wrong turn does not want to wait for the end of a download.
    pub fn meanwhile(&mut self) {
        while let Ok(c) = self.rx.try_recv() {
            match c {
                Cmd::Desk(r) => self.desk(r, |_| Err("Wait until the download is done".into())),
                c => self.later.push_back(c),
            }
        }
    }

    /// Now and then: is the connection still there?
    fn check(&mut self) {
        // Each one costs memory, and the server closes them after a while anyway.
        if !self.lines.is_empty() && clock() - self.used > 20_000_000 {
            self.lines.clear();
        }
        if self.online.is_some() && !self.radio.connected() {
            log!("wifi: connection lost");
            self.close_page();
            self.online = None;
            self.tell(NetEvent::Failed("The connection was lost".into()));
        }
    }

    /// Fetches the files with more letters. Each is some megabytes, so it goes to the storage chip as it comes.
    fn letters(&mut self, faces: &[Face], stop: &AtomicBool) -> Result<(), String> {
        struct Line(Stream);
        impl Arriving for Line {
            fn next(&mut self) -> Result<&[u8], String> {
                self.0.read()
            }
        }
        let library = self.library.clone().ok_or("The storage chip is not available")?;
        let total = faces.iter().filter(|f| !library.has_letters(f)).map(|f| f.bytes).sum::<u32>();
        let _claim = memory::claim(User::Download, 200 << 10);
        self.bluetooth.off();
        self.lines.clear();
        let _fast = Hurry::now();
        let (began, mut told) = (clock(), 0);
        let mut open = |url: &str, from: u32| {
            let s = Stream::open(url, from as u64, None, "", None)?;
            let from = match s.head.status {
                206 => from,
                200 => 0,
                n => return Err(format!("answer {n}")),
            };
            Ok((from, Box::new(Line(s)) as Box<dyn Arriving>))
        };
        let mut each = |n: u32| {
            if clock() - told > 1_000_000 {
                told = clock();
                let _ = self.events.send(Event::Net(NetEvent::Progress { done: n as usize / 1000, total: total as usize / 1000, bytes: n as usize }));
                self.meanwhile();
            }
            !stop.load(Relaxed)
        };
        let mut wait = |tries: u32| {
            Stream::other_server();
            std::thread::sleep(Duration::from_millis(500 * tries as u64));
        };
        let r = library::letters::fetch(&library, faces, &mut open, &mut each, &mut wait);
        log!("letters: {} KB in {:.1} s", total / 1000, (clock() - began) as f32 / 1e6);
        self.used = clock();
        r
    }

    /// Fetches the heights of the ground for these squares. Returns how many have them now.
    pub fn ground(&mut self, squares: &[(u32, u32)], stop: &AtomicBool, tell: &mut dyn FnMut(usize)) -> Result<usize, String> {
        let library = self.library.clone().ok_or("The storage chip is not available")?;
        if squares.is_empty() {
            return Ok(0);
        }
        // The four tiles of a square, and the one that is being read.
        let _claim = memory::claim(User::Download, 1200 << 10);
        self.bluetooth.off();
        self.lines.clear();
        let _fast = Hurry::now();
        let t = clock();
        let mut line: Option<Http> = None;
        let mut get = |url: &str| {
            let mut last = String::new();
            for i in 0..4 {
                if stop.load(Relaxed) {
                    return Err("Stopped".into());
                }
                if i > 0 {
                    std::thread::sleep(Duration::from_millis(700 * i));
                }
                let http = match &mut line {
                    Some(h) => h,
                    none => none.insert(Http::new(url)?),
                };
                match http.get(url, false) {
                    Ok((200, b)) => return Ok(Some(b.to_vec())),
                    Ok((403 | 404, _)) => return Ok(None),
                    r => last = format!("{:?}", r.map(|x| x.0)),
                }
                line = None;
            }
            log!("heights: {last}");
            Err("The elevation server does not answer".into())
        };
        let r = library::ground::add(&library, squares, std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as u32), &mut get, &mut |n| {
            tell(n);
            self.meanwhile();
            !stop.load(Relaxed)
        });
        log!("heights: {:?} of {} squares in {:.1} s", r, squares.len(), (clock() - t) as f32 / 1e6);
        r
    }

    fn download(&mut self, plan: Plan, stop: &AtomicBool) -> Result<String, String> {
        // The whole antenna, and Wi-Fi without its pauses, which Bluetooth needs. The sensors come back afterwards.
        self.bluetooth.off();
        const NO_ANSWER: &str = "The map server does not answer";
        let library = self.library.clone().ok_or("The storage chip is not available")?;
        // Asked again after a quarter of an hour; the squares of one region belong together anyway.
        let (url, date) = match &self.source {
            Some((u, d, t)) if clock() - t < 900_000_000 => (u.clone(), *d),
            _ => {
                let json = fetch(SOURCE).map_err(|_| NO_ANSWER)?;
                let json = String::from_utf8_lossy(&json);
                let (u, d) = read_source(&json).ok_or("The map server's answer was not understood")?;
                self.source = Some((u.into(), d, clock()));
                (u.into(), d)
            }
        };
        let total = plan.tiles.len();
        log!("map: fetching {total} tiles");
        // Without that it is a map all the same, with a few detours.
        let areas = plan.areas();
        let known = (0..2).find_map(|i| {
            if i > 0 && !stop.load(Relaxed) {
                std::thread::sleep(Duration::from_millis(1500));
            }
            crate::region::both_ways_in(&areas, stop).inspect_err(|e| log!("map: no open one-way roads: {e}")).ok()
        });
        if known.is_none() && !stop.load(Relaxed) {
            self.tell(NetEvent::Say("Some map details are missing".into()));
        }
        let extras = Arc::new(known.unwrap_or_default());
        let piece = library.next_piece(&plan);
        let mut draft = library.create("new map")?;
        let mut d = Download::new(&mut draft, plan.clone(), vec![], date).map_err(|_| "There is not enough room")?;
        let (began, times, mut told) = (clock(), Times::default(), 0);
        let tiles = &plan.tiles;
        let mut lines = std::mem::take(&mut self.lines);
        let (fast, tasks) = (Hurry::now(), Table::now());
        let events = self.events.clone();
        let r = {
            let d = &mut d;
            let store = |item: tiles::Item, tile| {
                let more = d.put_converted(item.id, tile).map_err(|_| "Writing the map failed")?;
                // Every message makes the screen draw, so not one for each tile.
                if clock() - told > 1_000_000 {
                    told = clock();
                    let _ = events.send(Event::Net(d.progress()));
                }
                if !more {
                    log!("map: {}", if d.full { "the space is full; the edge is left out" } else { "download limit reached" });
                }
                Ok(more)
            };
            let lines = &mut lines;
            tiles::run(|belt: &mut tiles::Belt| tiles::collect(&url, tiles, &extras, lines, belt), stop, &times, store, || self.meanwhile())
        };
        drop(fast);
        // Without memory for the next tile, what is here is kept, and the rest can be fetched later.
        r.or_else(|e| if e == velo_core::memory::NO_ROOM && d.detail > 0 { Ok(()) } else { Err(e) })?;
        (self.lines, self.used) = (lines, clock());
        log!("map: {:.1} s for {}; {times}", (clock() - began) as f32 / 1e6, d.count());
        log!("map: of a core each: {}", tasks.since());
        let (detail, stored) = (d.detail, d.stored);
        if !d.worth_keeping() {
            return Err(if stop.load(Relaxed) { "Stopped: nothing to keep yet" } else { NO_ANSWER }.into());
        }
        // The last periodic report can be a second behind the file.
        let progress = d.progress();
        let len = d.finish().map_err(|_| "Writing the map failed")?;
        log!("map: {detail} detailed tiles, {stored} bytes, file {len}");
        // It has just been read back and compared.
        draft.checked = true;
        let t = clock();
        let name = draft.finish_piece(None, piece);
        let _ = events.send(Event::Net(progress));
        log!("map: in its place after {:.1} s", (clock() - t) as f32 / 1e6);
        name
    }

    fn open_page(&mut self) {
        let (Some((_, ip)), Some(mut code)) = (self.online.clone(), self.web) else { return };
        if code == 0 {
            // SAFETY: the hardware random number generator; the radio is on, so it is a true one.
            code = 100_000 + unsafe { esp_random() } % 900_000;
            self.web = Some(code);
            let _ = self.events.send(Event::Code(code));
        }
        let code = code.to_string();
        // Without the storage chip, a browser warns again after every start.
        let secret = self.secret.unwrap_or_else(|| {
            let mut s = [0; 32];
            // SAFETY: 32 bytes, from the hardware random number generator with the radio on.
            unsafe { esp_fill_random(s.as_mut_ptr().cast(), s.len()) };
            s
        });
        let stop = Arc::new(AtomicBool::new(false));
        self.page = Some(stop.clone());
        let events = self.events.clone();
        let run = move || {
            let door = match door(&secret, &ip, &stop) {
                Ok(d) => d,
                Err(e) => return log!("web page: {e}"),
            };
            if stop.load(Relaxed) {
                return;
            }
            let _ = events.send(Event::Net(NetEvent::WebPage(Some(format!("https://{ip}/{code}")))));
            // The code goes on the screen only; the emulator has no screen to read.
            if cfg!(feature = "emulator") {
                println!("web page code {code}");
            }
            log!("web page: open");
            let _ = web_page::serve(door, &code, HUB.clone(), stop.clone(), || crate::tell_stack("page"));
            if !stop.load(Relaxed) {
                log!("web page: closed after too many wrong codes");
                let _ = events.send(Event::Guessing);
            }
        };
        const STACK: usize = 28 << 10;
        let _set = thread_outside(c"page", STACK, crate::SEARCH as u8, Some(Core::Core0));
        if let Err(e) = std::thread::Builder::new().stack_size(STACK).spawn(run) {
            log!("web page: {e}");
        }
    }
    fn close_page(&mut self) {
        if let Some(s) = self.page.take() {
            s.store(true, Relaxed);
            // Mostly long enough for it to let go of its ports.
            std::thread::sleep(Duration::from_millis(400));
        }
    }
}

/// The ports of the web page and its encryption. The page before may still have to finish an answer.
fn door(secret: &[u8; 32], ip: &str, stop: &Arc<AtomicBool>) -> std::io::Result<web_page::Door> {
    let ip: Ipv4Addr = ip.parse().map_err(std::io::Error::other)?;
    let began = Instant::now();
    let listener = loop {
        match TcpListener::bind("0.0.0.0:443") {
            Err(_) if began.elapsed() < Duration::from_secs(10) && !stop.load(Relaxed) => std::thread::sleep(Duration::from_millis(200)),
            r => break r?,
        }
    };
    Ok(web_page::Door { listener, lock: Some(crate::tls::lock(secret, ip, stop.clone())?), old: TcpListener::bind("0.0.0.0:80").ok() })
}
