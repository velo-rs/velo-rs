//! Counts the memory in use, and pretends that there is only as much as the unit has. The PC would never notice
//! what restarts the unit.
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::sync::Mutex;

/// What the unit has left for maps, routes and searches once everything runs, with Wi-Fi on.
pub const UNIT: usize = 4_500 << 10;

struct Counted;
pub static USED: AtomicUsize = AtomicUsize::new(0);
pub static PEAK: AtomicUsize = AtomicUsize::new(0);
/// What was in use before the program proper began.
static BASE: AtomicUsize = AtomicUsize::new(0);

/// Which of the pieces that may be refused is refused next, counted from 1; 0 for none.
pub static REFUSE: AtomicUsize = AtomicUsize::new(0);
/// How many of them there were.
pub static ASKED: AtomicUsize = AtomicUsize::new(0);
/// Every so manieth is refused; 0 for none.
pub static EVERY: AtomicUsize = AtomicUsize::new(0);
/// Does something as it is, and then again and again, with one piece refused each time, another one in turn. It must come back
/// from all of them. Afterwards it has to be as it was at first. Returns how many refusals there were.
pub fn one_by_one<T: PartialEq>(what: &str, mut f: impl FnMut() -> T) -> Result<usize, String> {
    ASKED.store(0, Relaxed);
    let first = f();
    let all = ASKED.load(Relaxed);
    // All of the first, where most is new, and then some of the others.
    let some = (1..=all).filter(|k| *k < 60 || k % (all / 60 + 1) == 0);
    let mut n = 0;
    for k in some {
        ASKED.store(0, Relaxed);
        REFUSE.store(k, Relaxed);
        drop(f());
        REFUSE.store(0, Relaxed);
        n += 1;
    }
    println!("{what}: {n} refusals of {all} pieces");
    if f() == first { Ok(n) } else { Err(format!("{what}: something else after the refusals")) }
}

/// Pieces larger than this may only be asked for by somebody who can do without them. What the unit keeps back for all others
/// is four times as much, see `heap.rs` of the firmware.
pub const PLAIN: usize = 96 << 10;
/// Above which size it is looked at closely just now; 0 for not at all.
static WATCH: AtomicUsize = AtomicUsize::new(0);
/// The larger pieces that nobody could have refused: how often, how large, and from where.
static SEEN: Mutex<BTreeMap<String, (usize, usize)>> = Mutex::new(BTreeMap::new());
pub fn watch(above: usize) {
    WATCH.store(above, Relaxed);
}
/// Something that only the simulator does, and is not looked at.
pub fn aside<T>(f: impl FnOnce() -> T) -> T {
    let above = WATCH.swap(0, Relaxed);
    let t = f();
    WATCH.store(above, Relaxed);
    t
}
/// What has been seen since `watch`. The program of the unit has no part in what the simulator itself takes.
pub fn seen() -> Result<(), String> {
    let above = WATCH.swap(0, Relaxed);
    let all: Vec<String> = SEEN.lock().unwrap().iter().map(|(at, (n, most))| format!("{} KB, {n} times, by {at}", most >> 10)).collect();
    if all.is_empty() { Ok(()) } else { Err(format!("more than {} KB that the unit cannot refuse without a crash:\n{}", above >> 10, all.join("\n"))) }
}
#[cold]
fn look(n: usize) {
    thread_local!(static BUSY: Cell<bool> = const { Cell::new(false) });
    if BUSY.replace(true) {
        return;
    }
    let t = std::backtrace::Backtrace::force_capture().to_string();
    let ours = |l: &&str| ["velo_core::", "library::", "debug_page::", "sim::"].iter().any(|c| l.contains(c)) && !l.contains("sim::memory") && !l.contains("alloc::");
    let from: Vec<String> = t.lines().filter(ours).take(4).map(|l| l.trim().split_once(": ").map_or(l, |l| l.1).chars().take(110).collect()).collect();
    if from.first().is_some_and(|f| !f.contains("sim::")) {
        let mut s = SEEN.lock().unwrap();
        let at = from.join(" < ");
        if !s.contains_key(&at) {
            eprintln!("no plan B for {} KB: {at}", n >> 10);
        }
        let e = s.entry(at).or_insert((0, 0));
        *e = (e.0 + 1, e.1.max(n));
    }
    BUSY.set(false);
}
fn refused(n: usize) -> bool {
    if !velo_core::memory::may_refuse(n) {
        let above = WATCH.load(Relaxed);
        if above > 0 && n > above {
            look(n);
        }
        return false;
    }
    let (i, every) = (ASKED.fetch_add(1, Relaxed) + 1, EVERY.load(Relaxed));
    i == REFUSE.load(Relaxed) || every > 0 && i % every == 0
}

fn more(n: usize) {
    PEAK.fetch_max(USED.fetch_add(n, Relaxed) + n, Relaxed);
}
// SAFETY: everything is handed on to the system's own.
unsafe impl GlobalAlloc for Counted {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        if refused(l.size()) {
            return std::ptr::null_mut();
        }
        more(l.size());
        System.alloc(l)
    }
    unsafe fn alloc_zeroed(&self, l: Layout) -> *mut u8 {
        if refused(l.size()) {
            return std::ptr::null_mut();
        }
        more(l.size());
        System.alloc_zeroed(l)
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        USED.fetch_sub(l.size(), Relaxed);
        System.dealloc(p, l)
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, n: usize) -> *mut u8 {
        if n > l.size() && refused(n) {
            return std::ptr::null_mut();
        }
        // Both exist for a moment.
        more(n);
        USED.fetch_sub(l.size(), Relaxed);
        System.realloc(p, l, n)
    }
}
#[global_allocator]
static ALL: Counted = Counted;

/// Counts from here on.
pub fn start() {
    BASE.store(USED.load(Relaxed), Relaxed);
    PEAK.store(USED.load(Relaxed), Relaxed);
}
/// The most that was in use at any moment since `start` or the last call.
pub fn peak() -> usize {
    PEAK.swap(USED.load(Relaxed), Relaxed).saturating_sub(BASE.load(Relaxed))
}
/// What is free when a search begins. Of the least that the unit has logged with a long route, a full map cache and both
/// radios, 2.35 MB, that cache is let go first.
pub static FREE: AtomicUsize = AtomicUsize::new(2_700 << 10);
pub fn free() -> usize {
    (FREE.load(Relaxed) + BASE.load(Relaxed)).saturating_sub(USED.load(Relaxed))
}
/// How much a search may take.
pub fn room() -> usize {
    velo_core::memory::left(velo_core::memory::User::Way, free())
}
