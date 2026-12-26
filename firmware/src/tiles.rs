//! Fetching and converting map tiles, several at a time, within a limit of memory.
//!
//! One thread fetches, either tile by tile on up to four connections (`collect`) or many out of one file
//! (`region.rs`); two convert, one on each core; the caller stores the results in order. A tile of a city centre takes two
//! megabytes while it is converted, and with everything else there are five: so whoever needs a lot of memory first asks for
//! its share, and waits until it is there. What is free may still be in small pieces. Then the tile is tried again while
//! nobody else converts, and if that does not help either, the download ends where it is: a map must not get a hole that
//! nobody knows about.
use velo_core::memory::{claim, holds, left, waits, User, NO_ROOM};
use crate::http::Http;
use crate::journal::thread_outside;
use crate::HUB;
use esp_idf_svc::hal::cpu::Core;
use esp_idf_svc::sys::*;
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
use library::post::{channel, sync_channel, Receiver, RecvTimeoutError, Sender, SyncSender};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;
use velo_core::memory::NoRoom;
use velo_core::mvt::{self, BadTile};
use velo_core::online::TileId;
use velo_core::tops::Tops;

/// Requests on their way at the same time. The server's terms allow four.
const LINES: usize = 4;
/// For tiles as they arrived, waiting to be converted.
const PACKED: usize = 800 << 10;
const CONVERTERS: [Core; 2] = [Core::Core0, Core::Core1];
/// What the converters keep between two tiles.
const KEPT: usize = CONVERTERS.len() * mvt::KEEP;
/// So often a tile is tried again, half a second apart.
const TRIES: u32 = 40;
/// What stays free for a way that is looked for meanwhile.
const REST: usize = 600 << 10;
/// In external memory, so there can be plenty: unpacking alone puts 11 KB of tables on it.
const STACK: usize = 32 << 10;

/// Microseconds since the start.
pub fn clock() -> i64 {
    // SAFETY: a clock.
    unsafe { esp_timer_get_time() }
}

/// Between two tries to get memory: a moment in which others give some back. False when it has been long enough.
pub fn wait_for_room(tried: u32) -> bool {
    if tried % 16 == 0 {
        crate::heap::press(1);
    }
    std::thread::sleep(Duration::from_millis(500));
    tried < TRIES
}

/// Memory that is shared out.
pub struct Share {
    free: Mutex<usize>,
    /// Someone wants all of it, and comes before the others.
    whole: AtomicBool,
    all: usize,
    changed: Condvar,
}
pub struct Part<'a>(&'a Share, usize);
impl Share {
    fn taken(&self) -> usize {
        self.all - *self.free.lock().unwrap()
    }
    fn new(all: usize) -> Self {
        Self { free: Mutex::new(all), whole: AtomicBool::new(false), all, changed: Condvar::new() }
    }
    /// Waits for `n` bytes. More than there are at all is given to whoever is alone. Nothing is given while a way is
    /// being looked for: that takes seconds, and a download minutes.
    fn take(&self, n: usize) -> Part<'_> {
        let n = n.min(self.all);
        let mut f = self.free.lock().unwrap();
        while *f < n || waits(User::Download) || self.whole.load(Relaxed) {
            f = self.changed.wait_timeout(f, Duration::from_millis(100)).unwrap().0;
        }
        *f -= n;
        Part(self, n)
    }
    /// All of it, as soon as the others have finished what they are at.
    fn everything(&self) -> Part<'_> {
        while self.whole.swap(true, Relaxed) {
            std::thread::sleep(Duration::from_millis(100));
        }
        let mut f = self.free.lock().unwrap();
        while *f < self.all || waits(User::Download) {
            f = self.changed.wait_timeout(f, Duration::from_millis(100)).unwrap().0;
        }
        *f = 0;
        self.whole.store(false, Relaxed);
        Part(self, self.all)
    }
}
impl Drop for Part<'_> {
    fn drop(&mut self) {
        *self.0.free.lock().unwrap() += self.1;
        self.0.changed.notify_all();
    }
}

/// Which tile it is.
pub struct Item {
    pub id: TileId,
    /// In a package: the page to begin with to get it again.
    pub page: u32,
    /// Peaks and passes that are not in the tile.
    pub tops: Arc<Tops>,
}
/// A tile as it arrived, with its share of the memory; without content where there is nothing.
type Raw<'a> = (usize, Item, Option<(Vec<u8>, Part<'a>)>);
/// The length it had and what it became; an error if there was no memory for it.
type Ready<'a> = (usize, Item, Result<Option<(usize, Vec<u8>, Part<'a>)>, NoRoom>);

/// Takes the tiles from the one who fetches.
pub struct Belt<'a> {
    to: SyncSender<Raw<'a>>,
    packed: &'a Share,
    stop: &'a AtomicBool,
    over: &'a AtomicBool,
    pub times: &'a Times,
    next: usize,
}
impl<'a> Belt<'a> {
    pub fn stopped(&self) -> bool {
        self.stop.load(Relaxed) || self.over.load(Relaxed)
    }
    /// Waits until there is memory for a tile of so many bytes.
    pub fn room(&self, n: usize) -> Part<'a> {
        self.packed.take(n)
    }
    /// False when nobody wants any more.
    pub fn put(&mut self, item: Item, tile: Option<(Vec<u8>, Part<'a>)>) -> bool {
        self.next += 1;
        self.to.send((self.next - 1, item, tile)).is_ok()
    }
}

/// What took how long, in microseconds, and the least that was left of the stacks.
pub struct Times {
    pub waiting: AtomicU32,
    converting: AtomicU32,
    /// Of that: unpacking, lines and areas, joining lines, writing the tile down; in microseconds, over all tiles.
    of_it: [AtomicU32; 4],
    /// How large the tiles were unpacked, in bytes.
    bytes: AtomicU32,
    storing: AtomicU32,
    /// Of the waiting: sending the questions, the first line of the answers, the rest of them; and besides, until the
    /// converters took what was there. Microseconds.
    net: [AtomicU32; 4],
    /// What the processor really did for it, in microseconds: fetching, converting.
    cpu: [AtomicU32; 2],
    lost: AtomicU32,
    pub stacks: [AtomicU32; 2],
}
impl Default for Times {
    fn default() -> Self {
        let zero = || AtomicU32::new(0);
        Self { waiting: zero(), converting: zero(), of_it: [zero(), zero(), zero(), zero()], bytes: zero(), storing: zero(), net: [zero(), zero(), zero(), zero()], cpu: [zero(), zero()], lost: zero(), stacks: [AtomicU32::new(u32::MAX), zero()] }
    }
}
impl std::fmt::Display for Times {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        let s = |v: &AtomicU32| v.load(Relaxed) as f32 / 1000.0;
        let us = |i: usize| self.of_it[i].load(Relaxed) as f32 / 1e6;
        let of = |v: &AtomicU32| v.load(Relaxed) as f32 / 1e6;
        write!(f, "asking {:.1}, first {:.1}, rest {:.1}, handing on {:.1}; processor: fetching {:.1}, converting {:.1}; ", of(&self.net[0]), of(&self.net[1]), of(&self.net[2]), of(&self.net[3]), of(&self.cpu[0]), of(&self.cpu[1]))?;
        write!(f, "waiting {:.1}, converting {:.1} ({:.1} MB: unpacking {:.1}, shapes {:.1}, joining {:.1}, output {:.1}), writing {:.1}; stacks left {} and {}", s(&self.waiting), s(&self.converting), self.bytes.load(Relaxed) as f32 / 1e6, us(0), us(1), us(2), us(3), s(&self.storing), self.stacks[0].load(Relaxed), self.stacks[1].load(Relaxed))
    }
}

/// Converts what `fetch` puts on the belt and hands it to `store` in the same order, until that returns false. `idle`
/// is called now and then.
pub fn run<F>(fetch: F, stop: &AtomicBool, times: &Times, mut store: impl FnMut(Item, Option<(usize, Vec<u8>)>) -> Result<bool, String>, mut idle: impl FnMut()) -> Result<(), String>
where
    F: for<'a> FnOnce(&mut Belt<'a>) -> Result<(), String> + Send,
{
    // SAFETY: a query.
    let free = unsafe { heap_caps_get_free_size(MALLOC_CAP_SPIRAM) } as usize;
    let (packed, work) = (Share::new(PACKED), Share::new(left(User::Download, free).saturating_sub(PACKED + KEPT + REST).max(600 << 10)));
    let _claim = claim(User::Download, packed.all + work.all + KEPT);
    // The one who stores may give up; then nobody fetches any more.
    let over = AtomicBool::new(false);
    std::thread::scope(|s| {
        let (raw, to_convert) = sync_channel::<Raw>(2 * LINES);
        let to_convert = Arc::new(Mutex::new(to_convert));
        let (done, ready) = channel::<Ready>();
        let no_room = |e: std::io::Error| {
            log!("map: {e}");
            NO_ROOM.to_string()
        };
        for core in CONVERTERS {
            let (from, to, work) = (to_convert.clone(), done.clone(), &work);
            // Below the screen, which has the second core, and below everything of the network.
            let _set = thread_outside(c"convert", STACK, 3, Some(core));
            std::thread::Builder::new().stack_size(STACK).spawn_scoped(s, move || convert(&from, &to, work, times)).map_err(no_room)?;
        }
        drop((to_convert, done));
        let fetcher = {
            let mut belt = Belt { to: raw, packed: &packed, stop, over: &over, times, next: 0 };
            let _set = thread_outside(c"fetch", STACK, 4, None);
            std::thread::Builder::new().stack_size(STACK).spawn_scoped(s, move || {
                let r = fetch(&mut belt);
                times.stacks[1].store(crate::stack_left(), Relaxed);
                times.cpu[0].store(crate::clocks::mine(), Relaxed);
                r
            }).map_err(no_room)?
        };
        let r = keep(&ready, &mut store, &mut idle, times, (&packed, &work));
        over.store(true, Relaxed);
        // What is still on its way gives its memory back, so that nobody waits for that for ever.
        while !matches!(ready.recv_timeout(Duration::from_secs(20)), Err(_)) {}
        let f = fetcher.join().map_err(|_| "The download failed".to_string())?;
        r.and(f)
    })
}

/// Stores the results in their order.
fn keep<'a>(ready: &Receiver<Ready<'a>>, store: &mut impl FnMut(Item, Option<(usize, Vec<u8>)>) -> Result<bool, String>, idle: &mut impl FnMut(), times: &Times, (packed, work): (&Share, &Share)) -> Result<(), String> {
    let mut early: BTreeMap<usize, Ready> = BTreeMap::new();
    let mut next = 0;
    loop {
        holds(User::Download, packed.taken() + work.taken() + KEPT);
        idle();
        match ready.recv_timeout(Duration::from_millis(100)) {
            Ok(r) => drop(early.insert(r.0, r)),
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => return Ok(()),
        }
        while let Some((_, item, tile)) = early.remove(&next) {
            let t = clock();
            next += 1;
            let (tile, _share) = tile.map_err(|_| NO_ROOM)?.map_or((None, None), |(n, b, p)| (Some((n, b)), Some(p)));
            let more = store(item, tile)?;
            times.storing.fetch_add(((clock() - t) / 1000) as u32, Relaxed);
            if !more {
                return Ok(());
            }
        }
    }
}

/// Converts one tile, with all the memory there is if it does not work otherwise.
fn one(c: &mut mvt::Converter, b: &[u8], item: &Item, work: &Share, times: &Times) -> Result<Vec<u8>, NoRoom> {
    let id = item.id;
    let needs = mvt::needs(b);
    // A part of it is what the converter keeps anyway.
    let mut share = work.take(needs.saturating_sub(mvt::KEEP));
    let mut tried = 0;
    loop {
        let t = clock();
        let r = c.convert_with(b, id.z, &item.tops.within(id.z, id.x, id.y));
        times.converting.fetch_add(((clock() - t) / 1000) as u32, Relaxed);
        match r {
            Err(BadTile::NoRoom) => {
                if tried == 0 {
                    log!("map: no piece of memory for a tile of {} KB, which needs {}: it waits", b.len() >> 10, needs >> 10);
                    drop(share);
                    share = work.everything();
                }
                if !wait_for_room(tried) {
                    log!("map: still no memory for it");
                    return Err(NoRoom);
                }
                tried += 1;
            }
            r => {
                if tried > 0 {
                    log!("map: now there was, after {tried} more");
                }
                drop(share);
                let [unpacking, _, shapes, joining, output] = c.spent;
                for (t, v) in times.of_it.iter().zip([unpacking, shapes, joining, output]) {
                    t.fetch_add(v, Relaxed);
                }
                times.bytes.fetch_add(mvt::unpacked_len(b).unwrap_or(0) as u32, Relaxed);
                return Ok(r.unwrap_or_else(|_| {
                    times.lost.fetch_add(1, Relaxed);
                    log!("map: a tile of {} KB is damaged", b.len() >> 10);
                    Vec::new()
                }));
            }
        }
    }
}

fn convert<'a>(from: &Mutex<Receiver<Raw<'a>>>, to: &Sender<Ready<'a>>, work: &Share, times: &Times) {
    let mut c = mvt::Converter::default();
    c.clock = Some(|| clock() as u32);
    // Half as fast again as the one the library brings.
    c.unpacker = Some(crate::rom::unpacker());
    let mut rested = clock();
    loop {
        let next = from.lock().unwrap().recv();
        let Ok((i, item, raw)) = next else { break };
        let r = raw.map(|(b, part)| one(&mut c, &b, &item, work, times).map(|t| (b.len(), t, part))).transpose();
        if to.send((i, item, r)).is_err() {
            break;
        }
        // The system's housekeeping runs only when nobody else wants to; a few times a second is enough for it.
        if clock() - rested > 200_000 {
            std::thread::sleep(Duration::from_millis(1));
            rested = clock();
        }
    }
    let left = crate::stack_left();
    times.cpu[1].fetch_add(crate::clocks::mine(), Relaxed);
    times.stacks[0].fetch_min(left, Relaxed);
}

/// Fetches the tiles in their order, several at a time: the next ones are asked for before the answer to the
/// first is there.
pub fn collect(url: &str, tiles: &[TileId], lines: &mut Vec<Http>, to: &mut Belt) -> Result<(), String> {
    let none = Arc::<Tops>::default();
    let item = |i: usize| Item { id: tiles[i], page: 0, tops: none.clone() };
    let at = |i: usize| {
        let t = &tiles[i];
        url.replace("{z}", &t.z.to_string()).replace("{x}", &t.x.to_string()).replace("{y}", &t.y.to_string())
    };
    let count = match HUB.lines.load(Relaxed) as usize {
        0 => LINES,
        n => n.min(LINES),
    };
    lines.truncate(count);
    while lines.len() < count {
        lines.push(Http::new(url)?);
    }
    let mut sent = vec![false; count];
    let (mut asked, mut gaps) = (0, 0);
    for i in 0..tiles.len() {
        if to.stopped() {
            break;
        }
        let t = clock();
        while asked < tiles.len().min(i + count) {
            sent[asked % count] = lines[asked % count].ask(&at(asked)).is_ok();
            asked += 1;
        }
        to.times.net[0].fetch_add((clock() - t) as u32, Relaxed);
        let line = &mut lines[i % count];
        let packed = to.packed;
        let room = |n| packed.take(n);
        let mut r = if sent[i % count] { line.answer(room) } else { Err("no connection".into()) };
        for (t, v) in to.times.net[1..3].iter().zip(line.spent) {
            t.fetch_add(v, Relaxed);
        }
        for attempt in 1..3 {
            // 204 and 404: nothing there, such as open sea.
            if matches!(r, Ok((200 | 204 | 404, _))) || to.stopped() {
                break;
            }
            // Longer each time, so a busy server gets a rest.
            std::thread::sleep(Duration::from_millis(400 * attempt * attempt));
            r = line.ask(&at(i)).and_then(|_| line.answer(room));
        }
        to.times.waiting.fetch_add(((clock() - t) / 1000) as u32, Relaxed);
        let tile = match r {
            Ok((200, b)) => Some(b),
            Ok((204 | 404, _)) => None,
            Err(e) if e == NO_ROOM => {
                log!("map: no memory for a tile, keeping what there is");
                return Err(e);
            }
            r => {
                gaps += 1;
                log!("map: gave up on a tile: {:?}", r.map(|x| x.0));
                if gaps >= 5 {
                    log!("map: too many failures, keeping what there is");
                    break;
                }
                continue;
            }
        };
        // A gap counts as done only once the server answers again; otherwise the map is continued there.
        let gone = (i - gaps..i).any(|k| !to.put(item(k), None));
        gaps = 0;
        let t = clock();
        if gone || !to.put(item(i), tile) {
            break;
        }
        to.times.net[3].fetch_add((clock() - t) as u32, Relaxed);
    }
    // An answer nobody has read is in the way of the next question.
    if asked < tiles.len() || to.stopped() || gaps > 0 {
        lines.clear();
    }
    Ok(())
}
