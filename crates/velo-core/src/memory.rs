//! Shares out the large memory. The system underneath shares out the processors, by priority, but whoever asks for memory
//! first gets it, and whoever comes last gets nothing. So everyone who needs a lot says here how much it may become and
//! how much it has already; what the others were promised is not free for anybody else.
use alloc::{collections::{BinaryHeap, VecDeque}, format, string::String, vec::Vec};
use core::mem::size_of;
use core::sync::atomic::{AtomicUsize, Ordering::Relaxed};

/// In order of importance. A way comes before all that goes on in the background: somebody waits for it at the side of
/// the road.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum User {
    /// A new version of the program. Nothing else matters while it arrives.
    Update,
    /// Looking for a way.
    Way,
    /// Looking for a place by its name.
    Find,
    /// Tiles from the network, and turning them into a map.
    Download,
    /// The map on the screen.
    Map,
}
const USERS: usize = 5;
impl User {
    const ALL: [User; USERS] = [User::Update, User::Way, User::Find, User::Download, User::Map];
    fn name(self) -> &'static str {
        ["update", "way", "place", "download", "map"][self as usize]
    }
}

/// What everybody has asked for, and what they have already.
struct Shares {
    claims: [AtomicUsize; USERS],
    holds: [AtomicUsize; USERS],
}
impl Shares {
    const fn new() -> Self {
        Self { claims: [const { AtomicUsize::new(0) }; USERS], holds: [const { AtomicUsize::new(0) }; USERS] }
    }
}
static SHARES: Shares = Shares::new();

/// The most that a way has ever needed: 80 km through a large city.
pub const FOR_A_WAY: usize = 1400 << 10;
/// One tile at a time.
pub const FOR_A_PLACE: usize = 400 << 10;
/// Enough for one picture, and to read the largest tile.
pub const FOR_THE_MAP: usize = 650 << 10;
/// For whatever is not in the list: rides, routes, pages, messages.
const OTHERS: usize = 250 << 10;

/// There is no piece of memory of the size that was asked for.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct NoRoom;
/// What people are told then.
pub const NO_ROOM: &str = "There is not enough memory";

/// Pieces that somebody is asking for just now who can do without them: whose stack that is on, and how many bytes. All
/// others end the program when they are refused, so the last of the memory is kept for those: see `heap.rs` of the firmware.
static TRYING: [(AtomicUsize, AtomicUsize); 8] = [const { (AtomicUsize::new(0), AtomicUsize::new(0)) }; 8];
/// Of smaller pieces there is always enough.
const SMALL: usize = 2 << 10;
/// So close together on the stack are the one who asks and the one who hands it out. Two tasks never are.
const NEAR: usize = 2 << 10;
/// Where the stack is just now.
#[inline(never)]
fn here() -> usize {
    let x = 0u8;
    core::hint::black_box(&x) as *const u8 as usize
}
/// For as long as this lives, a piece of this many bytes may be refused to this task.
struct Trying(usize);
fn trying(bytes: usize) -> Trying {
    if bytes < SMALL {
        return Trying(TRYING.len());
    }
    let me = here();
    let i = TRYING.iter().position(|t| t.0.compare_exchange(0, me, Relaxed, Relaxed).is_ok()).unwrap_or(TRYING.len());
    if let Some(t) = TRYING.get(i) {
        t.1.store(bytes, Relaxed);
    }
    Trying(i)
}
impl Drop for Trying {
    fn drop(&mut self) {
        if let Some(t) = TRYING.get(self.0) {
            t.1.store(0, Relaxed);
            t.0.store(0, Relaxed);
        }
    }
}
/// Whether whoever asks for a piece of this size just now can do without it.
pub fn may_refuse(bytes: usize) -> bool {
    bytes >= SMALL && {
        let me = here();
        TRYING.iter().any(|t| t.1.load(Relaxed) == bytes && t.0.load(Relaxed).abs_diff(me) < NEAR)
    }
}

/// Makes room for exactly `n` more, or says that there is none.
pub fn exactly<T>(v: &mut Vec<T>, n: usize) -> Result<(), NoRoom> {
    if v.capacity() - v.len() >= n {
        return Ok(());
    }
    let _t = trying(v.len().saturating_add(n).saturating_mul(size_of::<T>()));
    v.try_reserve_exact(n).map_err(|_| NoRoom)
}
/// Room for a batch of rows waiting for earlier ones to arrive.
pub(crate) fn queue<T>(v: &mut VecDeque<T>, n: usize) -> Result<(), NoRoom> {
    if v.capacity() - v.len() >= n {
        return Ok(());
    }
    let _t = trying(v.len().saturating_add(n).saturating_mul(size_of::<T>()));
    v.try_reserve_exact(n).map_err(|_| NoRoom)
}
/// The same for a text.
pub fn letters(s: &mut String, n: usize) -> Result<(), NoRoom> {
    if s.capacity() - s.len() >= n {
        return Ok(());
    }
    let _t = trying(s.len().saturating_add(n));
    s.try_reserve_exact(n).map_err(|_| NoRoom)
}
/// Makes room for `n` more. A large one grows by a quarter: doubling needs three times as much for a moment, and that in
/// large pieces, of which there may be none although enough is free.
pub fn room<T>(v: &mut Vec<T>, n: usize) -> Result<(), NoRoom> {
    if v.capacity() - v.len() >= n {
        return Ok(());
    }
    let step = if size_of_val(&v[..]) < 32 << 10 { v.len().max(32) } else { v.len() / 4 };
    exactly(v, n.max(step))
}
/// The same for one more.
pub fn push<T>(v: &mut Vec<T>, t: T) -> Result<(), NoRoom> {
    if v.len() == v.capacity() {
        room(v, 1)?;
    }
    v.push(t);
    Ok(())
}
/// What this gives, in one piece of the right size.
pub fn list<T>(i: impl ExactSizeIterator<Item = T>) -> Result<Vec<T>, NoRoom> {
    let mut v = Vec::new();
    exactly(&mut v, i.len())?;
    v.extend(i);
    Ok(v)
}
/// The same as `push` for a heap.
pub fn push_heap<T: Ord>(h: &mut BinaryHeap<T>, t: T) -> Result<(), NoRoom> {
    if h.len() == h.capacity() {
        let n = (h.len() / 4).max(32);
        let _t = trying((h.len() + n) * size_of::<T>());
        h.try_reserve_exact(n).map_err(|_| NoRoom)?;
    }
    h.push(t);
    Ok(())
}
/// How often a tile could not be read for want of memory. To whoever asks for one it looks as if there were none.
pub static MISSED: AtomicUsize = AtomicUsize::new(0);
/// Asks whether it is worth another try, with the number of those before; it waits a moment, while others give back
/// what they no longer need.
pub type Wait = Option<fn(u32) -> bool>;
/// Tries until it works, or until `wait` says that it does not help.
pub fn patient(wait: Wait, mut take: impl FnMut() -> bool) -> Result<(), NoRoom> {
    let mut n = 0;
    while !take() {
        if !wait.is_some_and(|w| w(n)) {
            return Err(NoRoom);
        }
        n += 1;
    }
    Ok(())
}

/// Someone who needs a lot, for as long as this lives.
pub struct Claim(&'static Shares, User);
impl Drop for Claim {
    fn drop(&mut self) {
        self.0.set(self.1, 0, 0);
    }
}
impl Shares {
    fn set(&self, u: User, claim: usize, holds: usize) {
        self.holds[u as usize].store(holds, Relaxed);
        self.claims[u as usize].store(claim, Relaxed);
    }
    fn claim(&'static self, u: User, bytes: usize) -> Claim {
        self.set(u, bytes, 0);
        Claim(self, u)
    }
    /// What someone was promised and has not taken yet.
    fn owed(&self, u: User) -> usize {
        let least = if u == User::Map { FOR_THE_MAP } else { 0 };
        self.claims[u as usize].load(Relaxed).max(least).saturating_sub(self.holds[u as usize].load(Relaxed))
    }
    fn left(&self, u: User, free: usize) -> usize {
        let first = |o: &User| (*o as usize) < u as usize || *o == User::Map && u != User::Map;
        let promised: usize = User::ALL.iter().filter(|o| first(o)).map(|o| self.owed(*o)).sum();
        free.saturating_sub(promised + OTHERS)
    }
    fn waits(&self, u: User) -> bool {
        [User::Way, User::Update].iter().any(|o| (*o as usize) < u as usize && self.claims[*o as usize].load(Relaxed) > 0)
    }
    fn table(&self) -> String {
        let mut o = String::new();
        for u in User::ALL {
            let (c, h) = (self.claims[u as usize].load(Relaxed), self.holds[u as usize].load(Relaxed));
            if c.max(h) > 0 {
                let of = if c > 0 { format!(" of {}", c >> 10) } else { String::new() };
                o += &format!("{}{} {}{of}", if o.is_empty() { "" } else { ", " }, u.name(), h >> 10);
            }
        }
        o
    }
}
#[must_use]
pub fn claim(u: User, bytes: usize) -> Claim {
    SHARES.claim(u, bytes)
}
/// Says how much of its claim someone has taken by now.
pub fn holds(u: User, bytes: usize) {
    SHARES.holds[u as usize].store(bytes, Relaxed);
}
/// How much of the `free` memory someone may still take: not what was promised to those who are more important, and not
/// what the map needs for a single picture.
pub fn left(u: User, free: usize) -> usize {
    SHARES.left(u, free)
}
/// Whether `u` has to wait with whatever can wait: someone more important needs the memory for a moment.
pub fn waits(u: User) -> bool {
    SHARES.waits(u)
}
/// Who has what, for the log and the developer page.
pub fn table() -> String {
    SHARES.table()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn room_is_made_in_small_steps_or_refused() {
        let mut v: Vec<u32> = Vec::new();
        for i in 0..40_000 {
            room(&mut v, 1).unwrap();
            v.push(i);
        }
        assert!(v.capacity() < 40_000 * 5 / 4 + 32);
        assert_eq!(room(&mut v, usize::MAX / 8), Err(NoRoom));
        assert_eq!(v.len(), 40_000);
        let mut left = 3;
        let mut take = || { left -= 1; left == 0 };
        assert_eq!(patient(None, &mut take), Err(NoRoom));
        assert_eq!(patient(Some(|n| n < 5), &mut take), Ok(()));
        assert_eq!(patient(Some(|n| n < 5), || false), Err(NoRoom));
    }

    #[test]
    fn it_is_known_who_can_do_without() {
        // Sizes that no other test asks for at the same time.
        let n = 1_000_003;
        assert!(!may_refuse(n));
        {
            let _a = trying(n);
            let _b = trying(n + 2);
            assert!(may_refuse(n) && may_refuse(n + 2) && !may_refuse(n + 1));
        }
        assert!(!may_refuse(n) && !may_refuse(n + 2));
        let _d = trying(n + 4);
        // Somebody else, whose stack is elsewhere, asks for as much.
        #[inline(never)]
        fn far(n: usize, more: u32) -> bool {
            let x = core::hint::black_box([0u8; 512]);
            (if more == 0 { may_refuse(n) } else { far(n, more - 1) }) || core::hint::black_box(&x)[0] > 0
        }
        assert!(may_refuse(n + 4) && !far(n + 4, 12));
        // Of a small piece there is always enough.
        let _c = trying(SMALL - 1);
        assert!(!may_refuse(SMALL - 1));
        assert_eq!(exactly(&mut alloc::vec![0u64; 3], usize::MAX / 4), Err(NoRoom));
        let mut h = BinaryHeap::new();
        (0..5000).for_each(|i| push_heap(&mut h, i * 7 % 5000).unwrap());
        assert!(h.len() == 5000 && h.pop() == Some(4999) && h.capacity() < 6300);
    }

    #[test]
    fn what_was_promised_is_not_given_to_others() {
        const KB: usize = 1 << 10;
        // A list of its own: other tests look for ways and draw maps at the same time.
        static S: Shares = Shares::new();
        let (left, waits) = (|u, free| S.left(u, free), |u| S.waits(u));
        let holds = |u: User, n| S.holds[u as usize].store(n, Relaxed);
        assert_eq!(left(User::Map, 3000 * KB), 2750 * KB);
        let way = S.claim(User::Way, 1400 * KB);
        assert!(waits(User::Map) && waits(User::Download) && !waits(User::Way));
        // A download does not take from the way, but the way from a download.
        let get = S.claim(User::Download, 1800 * KB);
        assert_eq!(left(User::Way, 3000 * KB), 3000 * KB - OTHERS - FOR_THE_MAP);
        drop(get);
        assert_eq!(left(User::Map, 3000 * KB), 1350 * KB);
        // It has taken a part, which is therefore no longer free either.
        holds(User::Way, 1000 * KB);
        assert_eq!(left(User::Map, 2000 * KB), 1350 * KB);
        // More than it said: then nothing is owed any more.
        holds(User::Way, 1900 * KB);
        assert_eq!(left(User::Map, 1000 * KB), 750 * KB);
        assert_eq!(left(User::Map, 100 * KB), 0);
        assert!(S.table().starts_with("way 1900 of 1400"));
        drop(way);
        assert!(!waits(User::Map) && left(User::Map, 3000 * KB) == 2750 * KB);
    }
}
