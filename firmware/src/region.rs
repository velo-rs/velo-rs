//! All maps of a country or region in one go, out of the packages that Geofabrik makes of the OpenStreetMap data for
//! this purpose: one file, read while it arrives. The servers for single tiles do not want to be asked for that many.
use crate::http::{Head, Stream};
use crate::net::Worker;
use crate::tiles::{self, clock, Belt, Item, Times};
use library::whole::{Keeper, Record, Sorter};
use library::Library;
use std::io::Write;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
use std::sync::Arc;
use std::time::Duration;
use velo_core::net::{NetEvent, Whole};
use velo_core::package::PAGE;
use velo_core::regions::{packages, Outline, Region, HOST};
use velo_core::tops;

const NO_ANSWER: &str = "The map server does not answer";
const GONE: &str = "The map server does not have this file now";
/// So often is a server asked again before it is given up, with a pause that grows. Some of those behind the
/// name do not have every file.
const TRIES: u32 = 10;

/// Asks until a server answers with the file. An address is looked up anew each time.
fn open(url: &str, from: u64, to: Option<u64>, edition: &str, stopped: impl Fn() -> bool) -> Result<Stream, String> {
    let mut why = String::new();
    let (mut url, mut gone) = (String::from(url), 0);
    for i in 0..TRIES {
        if stopped() {
            return Err("Stopped".into());
        }
        if i > 0 {
            Stream::other_server();
            std::thread::sleep(Duration::from_millis(500 * i.min(8) as u64));
        }
        match Stream::open(&url, from, to, edition, None) {
            Ok(s) if matches!(s.head.status, 200 | 206) => return Ok(s),
            Ok(s) if matches!(s.head.status, 301 | 302 | 307 | 308) && s.head.moved.starts_with(HOST) => url = s.head.moved.clone(),
            // Some of the servers never have it; but when three say so, it is true.
            Ok(s) if s.head.status == 404 && gone == 2 => return Err(GONE.into()),
            Ok(s) => {
                gone += (s.head.status == 404) as u32;
                why = format!("answer {}", s.head.status);
            }
            Err(e) => why = e,
        }
    }
    log!("region: {why}");
    Err(NO_ANSWER.into())
}

impl Worker {
    fn parts(&mut self, id: &str) -> Result<Vec<Region>, String> {
        let l = self.library.clone().ok_or("The storage chip is not available")?;
        let list = match l.region_list() {
            Some(v) => v,
            None => self.desk.regions(&mut crate::net::fetch)?,
        };
        let mut v: Vec<Region> = packages(&list, id).into_iter().cloned().collect();
        // A country of two parts, small enough for a rehearsal.
        if cfg!(feature = "emulator") && id == "corse" && l.outline("monaco").is_some() {
            v = ["liechtenstein", "monaco"].iter().flat_map(|i| packages(&list, i)).cloned().collect();
        }
        if v.is_empty() { Err("Only square by square".into()) } else { Ok(v) }
    }

    /// The server rearranges its files now and then. Its list tells where they are.
    fn new_list(&mut self) -> Result<(), String> {
        log!("region: the files have moved, asking for the list");
        self.desk.new_regions(&mut crate::net::fetch).map(drop)
    }

    pub fn whole_size(&mut self, id: &str) -> Result<u64, String> {
        match self.size_of_all(id) {
            Err(e) if e == GONE => self.new_list().and_then(|_| self.size_of_all(id)),
            r => r,
        }
    }
    fn size_of_all(&mut self, id: &str) -> Result<u64, String> {
        let parts = self.parts(id)?;
        // For a country of many parts it would take too long to ask for each.
        if parts.len() > 12 {
            return Err(format!("It comes in {} parts", parts.len()));
        }
        let library = self.library.clone().ok_or("The storage chip is not available")?;
        let mut all = 0;
        for r in &parts {
            let mut line = open(&r.package_url(), 0, Some(PAGE as u64), "", || false)?;
            line.all(PAGE)?;
            let size = line.head.size;
            // Only what is missing is fetched. How much that is, is only looked up where it does not take long.
            let o = library.outline(&r.id).filter(|_| parts.len() < 4);
            let missing = o.as_ref().map(|o| library.missing(o, 0));
            all += match (o, missing) {
                (Some(o), Some(m)) if !m.is_empty() && m.len() < o.squares.len() => {
                    let mut s = Sorter::new(library.clone(), &r.id, m.keys().copied(), 1, size);
                    look_up(&mut line, &mut s);
                    s.progress().1
                }
                _ => size,
            };
        }
        Ok(all)
    }

    pub fn whole(&mut self, id: &str, update: bool, stop: &AtomicBool) -> Result<String, String> {
        let parts = self.parts(id)?;
        // As for single squares: the whole antenna.
        self.bluetooth.off();
        self.lines.clear();
        self.no_tops = false;
        let fast = crate::clocks::Hurry::now();
        let (mut here, mut all, mut new, mut renewed) = (0, 0, 0, false);
        let mut run = || {
            for (i, r) in parts.iter().enumerate() {
                let w = Whole { id: id.into(), name: r.name.clone(), part: (i as u32 + 1, parts.len() as u32), ..Whole::default() };
                let (h, a, n) = match self.package(r, w.clone(), update, stop) {
                    // What has arrived stays.
                    Err(e) if e.starts_with(GONE) && !renewed => {
                        renewed = true;
                        self.new_list()?;
                        let r = self.parts(&r.id)?.into_iter().find(|p| p.id == r.id).ok_or(GONE)?;
                        self.package(&r, w, update, stop)?
                    }
                    r => r?,
                };
                (here, all, new) = (here + h, all + a, new + n);
                if stop.load(Relaxed) {
                    break;
                }
            }
            Ok::<_, String>(())
        };
        let r = run();
        drop(fast);
        r?;
        let bare = self.bare_squares(&parts);
        let mut low = false;
        if !bare.is_empty() && !stop.load(Relaxed) {
            let events = self.events.clone();
            let w = Whole { id: id.into(), name: parts[0].name.clone(), part: (1, 1), kb: (1, 1), squares: (here, all), ..Whole::default() };
            // Without heights they are maps all the same.
            low = self.ground(&bare, stop, &mut |n| drop(events.send(crate::Event::Net(NetEvent::Whole(Whole { relief: (n as u32, bare.len() as u32), ..w.clone() }))))).is_err();
        }
        Ok(if stop.load(Relaxed) {
            format!("{here} of {all} squares are here")
        } else if low {
            "All here, but not all heights".into()
        } else if new == 0 && bare.is_empty() {
            if update { "There is nothing newer" } else { "It was all here already" }.into()
        } else if self.no_tops {
            "All here, but no names of peaks".into()
        } else {
            "All of it is here".into()
        })
    }

    /// Squares of these regions with a map and without heights.
    fn bare_squares(&self, parts: &[Region]) -> Vec<(u32, u32)> {
        let Some(l) = &self.library else { return vec![] };
        let theirs: std::collections::BTreeSet<_> = parts.iter().filter_map(|r| l.outline(&r.id)).flat_map(|o| o.squares).collect();
        l.without_heights().into_iter().filter(|s| theirs.contains(s)).collect()
    }

    /// One package. How many of its squares are here afterwards, how many it has, and how many of them are new.
    fn package(&mut self, r: &Region, mut told: Whole, update: bool, stop: &AtomicBool) -> Result<(u32, u32, u32), String> {
        let library = self.library.clone().ok_or("The storage chip is not available")?;
        let o = self.desk.outline(r, &mut crate::net::fetch)?;
        let all = o.squares.len() as u32;
        let mut record = library.record(&r.id);
        // An update that was not finished, and the rest of a download, are two different things.
        let begun = record.done == 0 && record.page > 1 && (record.since > 0) == update;
        if !begun {
            record = Record { edition: record.edition, page: 1, ..Record::default() };
        }
        let mut missing = library.wanted(&o, update, record.since);
        if missing.is_empty() && !update {
            return Ok((all, all, 0));
        }
        told.squares = if update { (0, missing.len() as u32) } else { (all - missing.len() as u32, all) };
        self.tell(NetEvent::Whole(told.clone()));
        let url = r.package_url();
        let mut line = open(&url, 0, Some(PAGE as u64), "", || stop.load(Relaxed))?;
        line.all(PAGE)?;
        let head = (*line.head).clone();
        if head.edition != record.edition {
            // Another edition by now; what is here of the last one stays.
            (record.edition, record.page) = (head.edition.clone(), 1);
        }
        if update && !begun {
            record.since = head.date;
            // Without the names of its peaks, an update gets everything once more.
            missing = library.wanted(&o, true, if library.has_tops(&r.id) { record.since } else { u32::MAX });
            told.squares = (0, missing.len() as u32);
        }
        if missing.is_empty() {
            return Ok((all, all, 0));
        }
        let (wanted, count) = (missing.len(), all);
        // Of an update only what is here already is counted.
        let (had, all) = if update { (0, wanted as u32) } else { (all - wanted as u32, all) };
        log!("region: {} squares to fetch out of {} MB, from page {}", wanted, head.size >> 20, record.page);
        if !library.has_tops(&r.id) {
            // Behind this server's name there are several, and one that is busy refuses at once: so ask again soon. But the map
            // must not wait long for it. Without the names of its peaks and passes it is still a map.
            told.peaks = true;
            self.tell(NetEvent::Whole(told.clone()));
            let t = clock();
            while let Err(e) = fetch_tops(&library, &o, stop) {
                log!("region: no peaks and passes: {e}");
                if clock() - t > 20_000_000 || stop.load(Relaxed) {
                    self.no_tops = true;
                    break;
                }
                self.meanwhile();
                std::thread::sleep(Duration::from_millis(1500));
            }
            told.peaks = false;
        }
        let mut sorter = Sorter::new(library.clone(), &r.id, missing.keys().copied(), record.page, head.size);
        sorter.wait = Some(tiles::wait_for_room);
        if missing.len() < count as usize {
            look_up(&mut line, &mut sorter);
        }
        let position = Position::new(sorter.progress());
        told.kb = position.get();
        self.tell(NetEvent::Whole(told.clone()));
        let mut keeper = Keeper::new(&library, &o, missing, record, head.date);
        let (began, times, mut shown, mut kept) = (clock(), Times::default(), clock(), 0);
        let whole = std::sync::atomic::AtomicBool::new(false);
        let result = {
            let (sorter, position, whole, events) = (&mut sorter, &position, &whole, self.events.clone());
            // Also while nothing comes that is needed, it has to be seen that it goes on.
            let (told, said) = (std::cell::RefCell::new(told), std::cell::Cell::new(0));
            let tell = |done: Option<usize>| {
                let mut told = told.borrow_mut();
                if let Some(d) = done {
                    told.squares.0 = had + d as u32;
                }
                if clock() - said.get() > 500_000 {
                    said.set(clock());
                    told.kb = position.get();
                    let _ = events.send(crate::Event::Net(NetEvent::Whole(told.clone())));
                }
            };
            let read = |belt: &mut Belt| {
                let end = feed(line, &url, &head, sorter, position, belt)?;
                whole.store(end, Relaxed);
                Ok(())
            };
            let store = |item: Item, tile: Option<(usize, Vec<u8>)>| {
                if let Some(t) = tile {
                    keeper.put(item.id, item.page, t)?;
                }
                tell(Some(keeper.done));
                // The new squares appear on the map, but not each one at once: opening all maps takes a moment.
                if keeper.done > kept && clock() - shown > 30_000_000 {
                    (kept, shown) = (keeper.done, clock());
                    let _ = events.send(crate::Event::Net(NetEvent::Storage(Some(library.storage()))));
                }
                Ok(true)
            };
            let idle = || {
                tell(None);
                self.meanwhile();
            };
            tiles::run(read, stop, &times, store, idle)
        };
        let strays = keeper.strays + sorter.strays;
        let (done, bytes) = if whole.load(Relaxed) && !stop.load(Relaxed) && result.is_ok() { keeper.finish()? } else { (keeper.done, keeper.bytes) };
        let done = done as u32;
        log!("region: {done} squares in {:.0} s, {:.1} MB written, {strays} out of turn, {} MB read; {times}; {} bytes of stack left", (clock() - began) as f32 / 1e6, bytes as f32 / 1e6, sorter.progress().0 >> 20, crate::stack_left());
        if whole.load(Relaxed) && !stop.load(Relaxed) && result.is_ok() {
            return Ok((all, all, done));
        }
        result.map_err(|e| if done > 0 { format!("{e}: {} of {all} squares are here", had + done) } else { e })?;
        Ok((had + done, all, done))
    }
}

/// Gets what the sorter needs of the package, over as many connections as it takes. True if that is all here.
fn feed(first: Stream, url: &str, head: &Head, sorter: &mut Sorter, position: &Position, belt: &mut Belt) -> Result<bool, String> {
    let mut line = Some(first);
    let (mut broken, mut wants) = (0, true);
    while let Some((from, to)) = sorter.stretch() {
        if belt.stopped() || !wants {
            return Ok(false);
        }
        let mut s = match line.take().map(|mut s| s.again(from, to).map(|_| s)) {
            Some(Ok(s)) => s,
            r => {
                if let Some(Err(e)) = r {
                    log!("region: {e}, once more");
                }
                let s = open(url, from, Some(to), &head.edition, || belt.stopped())?;
                if s.head.status != 206 || s.head.edition != head.edition {
                    // The servers have different editions for a while each night. Half of one and half of the other does not work.
                    broken += 1;
                    if broken > TRIES {
                        return Err("The server has a new edition: please start again".into());
                    }
                    Stream::other_server();
                    std::thread::sleep(Duration::from_secs(2));
                    continue;
                }
                s
            }
        };
        let mut at = from;
        let whole = loop {
            let t = clock();
            let got = s.read();
            belt.times.waiting.fetch_add(((clock() - t) / 1000) as u32, Relaxed);
            let d = match got {
                Ok([]) => break at >= to,
                Ok(d) => d,
                Err(e) => {
                    log!("region: {e} after {} MB", (at - from) >> 20);
                    break false;
                }
            };
            at += d.len() as u64;
            let bad = sorter.feed(d, &mut |p| {
                let part = belt.room(p.data.len());
                wants &= belt.put(Item { id: p.id, page: p.page, tops: p.tops }, Some((p.data, part)));
            });
            if let Err(e) = bad {
                let again = e != velo_core::package::Error::NoRoom && sorter.go_back();
                log!("region: {}; all of it instead: {again}", e.text());
                if !again {
                    return Err(e.text().into());
                }
                break false;
            }
            position.set(sorter.progress());
            if belt.stopped() || !wants {
                return Ok(false);
            }
        };
        if whole {
            (line, broken) = (Some(s), 0);
            continue;
        }
        drop(s);
        // As long as something arrives in between, it may break as often as it likes.
        broken = if at > from + (1 << 20) { 0 } else { broken + 1 };
        if broken > TRIES {
            return Err("The connection breaks again and again".into());
        }
        std::thread::sleep(Duration::from_millis(500));
    }
    if sorter.is_package() { Ok(true) } else { Err("This is not a map package".into()) }
}

/// How much has been read of how much, in kilobytes, for whoever tells about it.
struct Position(AtomicU32, AtomicU32);
impl Position {
    fn new(p: (u64, u64)) -> Self {
        Self(AtomicU32::new((p.0 / 1000) as u32), AtomicU32::new((p.1 / 1000) as u32))
    }
    fn set(&self, p: (u64, u64)) {
        self.0.store((p.0 / 1000) as u32, Relaxed);
        self.1.store((p.1 / 1000) as u32, Relaxed);
    }
    fn get(&self) -> (u32, u32) {
        (self.0.load(Relaxed), self.1.load(Relaxed))
    }
}

/// Looks up where the squares are in the package, if not all of it is needed.
fn look_up(line: &mut Stream, sorter: &mut Sorter) {
    let (t, mut asked) = (clock(), 0);
    let mut trouble = None;
    let known = sorter.look_up(&mut |at, n| {
        asked += 1;
        line.again(at, at + n as u64).and_then(|_| line.all(n)).map_err(|e| trouble = Some(e)).ok()
    });
    log!("region: the index is {}, {asked} questions in {} ms{}", if known { "understood" } else { "not understood" }, (clock() - t) / 1000, trouble.map_or(String::new(), |e| format!(": {e}")));
}

/// Peaks and passes with their names and heights, which the packages lack.
fn fetch_tops(library: &Arc<Library>, o: &Outline, stop: &AtomicBool) -> Result<(), String> {
    let t = clock();
    let mut s = Stream::open(tops::SERVER, 0, None, "", Some((&tops::question(o.bounds()), &|| stop.load(Relaxed))))?;
    if s.head.status != 200 {
        return Err(format!("answer {}", s.head.status));
    }
    let mut all = 0;
    library.save_tops_with(&o.id, |f| loop {
        match s.read() {
            Ok([]) => return Ok(()),
            Ok(d) => {
                all += d.len();
                f.write_all(d)?;
            }
            Err(e) => return Err(std::io::Error::other(e)),
        }
    })?;
    log!("region: peaks and passes: {} KB in {} ms", all >> 10, (clock() - t) / 1000);
    Ok(())
}
