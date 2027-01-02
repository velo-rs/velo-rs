//! FIT files, as every training site and program takes them: writes a ride, and reads the way and the totals of
//! any other. Written from the published description of the format.
use crate::geo::Pt;
use crate::log::{Log, Point};
use crate::memory;
use crate::ride::{halve, Lap};
use crate::sensors::Effort;
use crate::training::{Study, Training};
use alloc::{boxed::Box, vec, vec::Vec};
use miniz_oxide::inflate::core::{decompress, inflate_flags::*, DecompressorOxide};
use miniz_oxide::inflate::TINFLStatus;

/// FIT counts from 31 December 1989.
const EPOCH: u32 = 631_065_600;
/// Without a point for longer than this, the clock of the ride stood still.
pub(crate) const PAUSE_S: u32 = 12;
/// More points than this are not needed to follow a way.
const MAX_POINTS: usize = crate::gpx::MOST_POINTS;

pub fn crc(d: &[u8]) -> u16 {
    crc_on(0, d)
}
fn crc_on(before: u16, d: &[u8]) -> u16 {
    const T: [u16; 16] = [0x0000, 0xCC01, 0xD801, 0x1400, 0xF001, 0x3C00, 0x2800, 0xE401, 0xA001, 0x6C00, 0x7800, 0xB401, 0x5000, 0x9C01, 0x8801, 0x4400];
    d.iter().fold(before, |mut c, b| {
        for n in [b & 15, b >> 4] {
            c = (c >> 4) ^ T[(c & 15) as usize] ^ T[n as usize];
        }
        c
    })
}

// Basic types: their code, with the size known from it.
const ENUM: u8 = 0x00;
const I8: u8 = 0x01;
const U8: u8 = 0x02;
const U16: u8 = 0x84;
const I32: u8 = 0x85;
const U32: u8 = 0x86;
const U32Z: u8 = 0x8c;
fn size_of(t: u8) -> usize {
    match t {
        U16 | 0x83 => 2,
        I32 | U32 | U32Z | 0x88 => 4,
        0x89 | 0x8e | 0x8f | 0x90 => 8,
        0x8b => 2,
        _ => 1,
    }
}

/// The kinds of messages we write: number, and its fields with their types.
type Kind = (u16, &'static [(u8, u8)]);
const FILE_ID: Kind = (0, &[(0, ENUM), (1, U16), (2, U16), (3, U32Z), (4, U32)]);
const EVENT: Kind = (21, &[(253, U32), (0, ENUM), (1, ENUM)]);
const RECORD: Kind = (20, &[(253, U32), (0, I32), (1, I32), (2, U16), (5, U32), (6, U16), (13, I8), (3, U8), (4, U8), (7, U16)]);
const LAP: Kind = (19, &[(253, U32), (254, U16), (0, ENUM), (1, ENUM), (2, U32), (7, U32), (8, U32), (9, U32), (13, U16), (14, U16), (21, U16), (15, U8), (16, U8), (17, U8), (18, U8), (19, U16), (20, U16)]);
const SESSION: Kind = (18, &[(253, U32), (254, U16), (0, ENUM), (1, ENUM), (2, U32), (5, ENUM), (6, ENUM), (7, U32), (8, U32), (9, U32), (14, U16), (15, U16), (22, U16), (23, U16), (25, U16), (26, U16), (16, U8), (17, U8), (18, U8), (19, U8), (20, U16), (21, U16), (34, U16), (48, U32), (11, U16)]);
/// It ended here before there was anything to say about training.
const SESSION_1: usize = length(&SESSION) - 8;
const ACTIVITY: Kind = (34, &[(253, U32), (0, U32), (1, U16), (2, ENUM), (3, ENUM), (4, ENUM)]);
const KINDS: [Kind; 6] = [FILE_ID, EVENT, RECORD, LAP, SESSION, ACTIVITY];

/// Makes the file piece by piece: `begin`, every point of the log, `end`. Whenever `ready` has grown, `flush`
/// hands it over.
pub struct Writer {
    ready: Vec<u8>,
    crc: u16,
    before: u32,
}
impl Writer {
    fn define(&mut self, local: u8, k: &Kind) {
        self.ready.extend_from_slice(&[0x40 | local, 0, 0]);
        self.ready.extend_from_slice(&k.0.to_le_bytes());
        self.ready.push(k.1.len() as u8);
        k.1.iter().for_each(|(n, t)| self.ready.extend_from_slice(&[*n, size_of(*t) as u8, *t]));
    }
    fn message(&mut self, local: u8, values: &[u32]) {
        let k = KINDS[local as usize].1;
        debug_assert_eq!(k.len(), values.len());
        self.ready.push(local);
        for (v, (_, t)) in values.iter().zip(k) {
            self.ready.extend_from_slice(&v.to_le_bytes()[..size_of(*t)]);
        }
    }
}

fn semicircles(p: Pt) -> (u32, u32) {
    let (lat, lon) = p.to_lat_lon();
    let k = 2147483648.0 / 180.0;
    (libm::round(lat * k) as i32 as u32, libm::round(lon * k) as i32 as u32)
}

fn time(t: u32) -> u32 {
    t.saturating_sub(EPOCH)
}
fn speed(v: f32) -> u32 {
    (v * 1000.0).clamp(0.0, 65534.0) as u32
}
/// Heart, cadence and power: the mean and the most of each. All ones is how FIT says that there is none.
fn body(e: &Effort) -> [u32; 6] {
    let two = |v: Option<(u16, u16)>, none: u32| v.map_or([none; 2], |(a, b)| [(a as u32).min(none - 1), (b as u32).min(none - 1)]);
    let (h, c, w) = (two(e.heart(), 0xff), two(e.cadence(), 0xff), two(e.watts(), 0xffff));
    [h[0], h[1], c[0], c[1], w[0], w[1]]
}
/// The laps with the time of their end. The one that was going on at the end is one like the others.
fn laps(l: &Log) -> Vec<(u32, Lap)> {
    let sum = |f: fn(&Lap) -> f32| l.laps.iter().map(|t| f(&t.lap)).sum::<f32>();
    let whole = &l.totals.lap;
    let mut v: Vec<(u32, Lap)> = l.laps.iter().map(|t| (t.at, t.lap)).collect();
    let rest = Lap {
        metres: (whole.metres - sum(|l| l.metres)).max(0.0),
        moving_ms: whole.moving_ms.saturating_sub(l.laps.iter().fold(0, |s, t| s.saturating_add(t.lap.moving_ms))),
        climbed: (whole.climbed - sum(|l| l.climbed)).max(0.0),
        fastest: l.fastest,
    };
    if rest.metres > 1.0 || v.is_empty() {
        v.push((l.last.map_or(0, |p| p.at), rest));
    }
    v
}

/// Use the same distance as Finish. A fast rider can reach it in just a few fixes.
pub fn size(l: &Log) -> Option<usize> {
    l.last.filter(|p| p.metres >= crate::record::MIN_SAVE_M)?;
    let kinds: usize = KINDS.iter().map(|k| 6 + 3 * k.1.len()).sum();
    let events = 2 + 2 * l.pauses as usize;
    Some(14 + kinds + length(&FILE_ID) + events * length(&EVENT) + l.points as usize * length(&RECORD) + laps(l).len() * length(&LAP) + TAIL)
}

impl Writer {
    pub fn begin(l: &Log) -> Option<Self> {
        let (size, at) = (size(l)?, l.first?.at);
        let mut w = Writer { ready: vec![14, 0x20, 0x54, 0x08], crc: 0, before: at };
        w.ready.extend_from_slice(&((size - 16) as u32).to_le_bytes());
        w.ready.extend_from_slice(b".FIT");
        let head = crc(&w.ready);
        w.ready.extend_from_slice(&head.to_le_bytes());
        for (i, k) in KINDS.iter().enumerate() {
            w.define(i as u8, k);
        }
        // An activity; maker 255 is for those who have no number of their own.
        w.message(0, &[4, 255, 1, at, time(at)]);
        w.message(1, &[time(at), 0, 0]);
        Some(w)
    }
    pub fn point(&mut self, p: &Point) {
        if p.at - self.before > PAUSE_S {
            self.message(1, &[time(self.before), 0, 4]);
            self.message(1, &[time(p.at), 0, 0]);
        }
        self.before = p.at;
        let (lat, lon) = semicircles(p.pos);
        let h = p.height.map_or(0xffff, |h| ((h + 500.0) * 5.0).clamp(0.0, 65534.0) as u32);
        self.message(2, &[time(p.at), lat, lon, h, (p.metres * 100.0) as u32, speed(p.mps), p.celsius.map_or(0x7f, |c| c as u8 as u32), p.body.heart.map_or(0xff, u32::from), p.body.cadence.map_or(0xff, u32::from), p.body.watts.map_or(0xffff, u32::from)]);
    }
    /// What is there so far, if it is at least this much.
    pub fn flush(&mut self, least: usize) -> Option<Vec<u8>> {
        (self.ready.len() >= least).then(|| {
            self.crc = crc_on(self.crc, &self.ready);
            core::mem::replace(&mut self.ready, Vec::with_capacity(least + 64))
        })
    }
    /// The rest of the file.
    pub fn end(mut self, l: &Log) -> Vec<u8> {
        let (first, last, laps) = (l.first.map_or(0, |p| p.at), l.last.map_or(0, |p| p.at), laps(l));
        self.message(1, &[time(last), 0, 4]);
        let mut began = first;
        for (i, (end, x)) in laps.iter().enumerate() {
            let gone = end.saturating_sub(began).saturating_mul(1000);
            let [a, b, c, d, e, f] = body(l.efforts.get(i).unwrap_or(&l.effort));
            self.message(3, &[time(*end), i as u32, 9, 1, time(began), gone.max(x.moving_ms), x.moving_ms, (x.metres * 100.0) as u32, speed(x.average()), speed(x.fastest), x.climbed as u32, a, b, c, d, e, f]);
            began = *end;
        }
        let whole = &l.totals.lap;
        let gone = (last - first).saturating_mul(1000);
        let [a, b, c, d, e, f] = body(&l.whole_effort());
        let even = l.weighted.watts().map_or(0xffff, u32::from);
        let (joules, kcal) = l.weighted.kilojoules().map_or((u32::MAX, 0xffff), |k| (k.saturating_mul(1000), k.min(0xfffe)));
        self.message(4, &[time(last), 0, 8, 1, time(first), 2, 0, gone.max(whole.moving_ms), whole.moving_ms, (whole.metres * 100.0) as u32, speed(whole.average()), speed(whole.fastest), whole.climbed as u32, l.totals.descended as u32, 0, laps.len() as u32, a, b, c, d, e, f, even, joules, kcal]);
        self.message(5, &[time(last), whole.moving_ms, 1, 0, 26, 1]);
        let all = crc_on(self.crc, &self.ready);
        self.ready.extend_from_slice(&all.to_le_bytes());
        self.ready
    }
}
/// The ride as a FIT file, all at once.
pub fn write((l, points): &(Log, Vec<Point>)) -> Option<Vec<u8>> {
    if l.points as usize != points.len() {
        return None;
    }
    let mut w = Writer::begin(l)?;
    let mut o = Vec::new();
    for p in points {
        w.point(p);
        o.extend(w.flush(4096).unwrap_or_default());
    }
    o.extend(w.end(l));
    debug_assert_eq!(Some(o.len()), size(l));
    Some(o)
}

const fn length(k: &Kind) -> usize {
    let (mut n, mut i) = (1, 0);
    while i < k.1.len() {
        n += match k.1[i].1 {
            U16 => 2,
            I32 | U32 | U32Z => 4,
            _ => 1,
        };
        i += 1;
    }
    n
}
/// So many bytes at the end of a file of ours tell the totals, without reading all the rest.
pub const TAIL: usize = length(&SESSION) + length(&ACTIVITY) + 2;
/// The totals from the last `TAIL` bytes; `None` if some other program has written the file.
pub fn totals(tail: &[u8]) -> Option<Ridden> {
    // The rides from before the training figures end the same way, only shorter.
    [0, length(&SESSION) - SESSION_1].into_iter().find_map(|from| session(tail, from))
}
fn session(tail: &[u8], from: usize) -> Option<Ridden> {
    let m = tail.get(from..length(&SESSION)).filter(|_| tail.len() == TAIL)?;
    if m[0] != 4 || tail[length(&SESSION)] != 5 {
        return None;
    }
    let field = |n: u8| {
        let mut at = 1;
        for (k, t) in SESSION.1 {
            let s = size_of(*t);
            if *k == n && at + s <= m.len() {
                return m[at..at + s].iter().rev().fold(0u32, |v, b| v << 8 | *b as u32);
            }
            at += s;
        }
        0
    };
    // An event of its own kind, a stop, cycling: enough to tell it from chance.
    (field(0) == 8 && field(1) == 1 && field(5) == 2).then(|| Ridden { start: field(2).saturating_add(EPOCH), metres: field(9) as f32 / 100.0, moving_ms: field(8), climbed: field(22) as f32, laps: field(26), ..Ridden::default() })
}

/// What a FIT file tells about a ride.
#[derive(Clone, Default, PartialEq, Debug)]
pub struct Ridden {
    /// Unix time.
    pub start: u32,
    pub metres: f32,
    pub moving_ms: u32,
    pub climbed: f32,
    pub laps: u32,
    pub pts: Vec<Pt>,
    /// Decimetres; empty unless nearly every point has one.
    pub ele: Vec<i32>,
}

/// Reads any FIT file with a ride or a course in it. With `points` off, only the totals.
pub fn read(d: &[u8], points: bool) -> Result<Ridden, &'static str> {
    let mut r = Reader::new(if points { MAX_POINTS } else { 0 });
    r.feed(d)?;
    Ok(r.end()?.ridden)
}

const NOT: &str = "this is not a FIT file";
const CUT: &str = "this file is damaged";
const NO_HEIGHT: i32 = i32::MIN;
const SHORT: &str = "this file is not complete";

/// The stock firmware packs its rides: a mark, the 14 bytes at the head of a FIT file, then its content in pieces of
/// about a kilobyte, each compressed for itself with its length before it, and the two bytes of the checksum.
const PACKED: &[u8] = b".ZIP";

/// Makes a plain FIT file of a packed one, piece by piece; one that is plain already passes as it is.
#[derive(Default)]
pub struct Unpacker {
    /// What unpacking needs, and what comes out of a block: 11 KB and a few more, for all blocks of a file.
    inflate: Option<Box<DecompressorOxide>>,
    raw: Vec<u8>,
    buf: Vec<u8>,
    /// Whether it is packed, once that is known.
    packed: Option<bool>,
    /// Bytes of the content that are still to come.
    left: usize,
}
impl Unpacker {
    pub fn feed(&mut self, d: &[u8], out: &mut Vec<u8>) -> Result<(), &'static str> {
        if self.packed == Some(false) {
            out.extend_from_slice(d);
            return Ok(());
        }
        self.buf.extend_from_slice(d);
        if self.packed.is_none() {
            if self.buf.len() < 18 {
                return Ok(());
            }
            if !self.buf.starts_with(PACKED) {
                self.packed = Some(false);
                out.append(&mut self.buf);
                return Ok(());
            }
            let h = &self.buf[4..18];
            if h[0] != 14 || h[8..12] != *b".FIT" {
                return Err(NOT);
            }
            (self.packed, self.left) = (Some(true), u32::from_le_bytes([h[4], h[5], h[6], h[7]]) as usize);
            out.extend_from_slice(h);
            self.buf.drain(..18);
        }
        let mut at = 0;
        while self.left > 0 && self.buf.len() >= at + 2 {
            let n = u16::from_le_bytes([self.buf[at], self.buf[at + 1]]) as usize;
            let Some(b) = self.buf.get(at + 2..at + 2 + n) else { break };
            let inflate = self.inflate.get_or_insert_with(room);
            let len = loop {
                inflate.init();
                let how = TINFL_FLAG_PARSE_ZLIB_HEADER | TINFL_FLAG_USING_NON_WRAPPING_OUTPUT_BUF;
                match decompress(inflate, b, &mut self.raw, 0, how) {
                    (TINFLStatus::Done, _, len) => break len,
                    // Nobody knows beforehand how long a block is; 64 KB is the most.
                    (TINFLStatus::HasMoreOutput, ..) if self.raw.len() < 64 << 10 => self.raw.resize((self.raw.len() * 2).max(8 << 10), 0),
                    _ => return Err(CUT),
                }
            };
            if len == 0 || len > self.left {
                return Err(CUT);
            }
            self.left -= len;
            out.extend_from_slice(&self.raw[..len]);
            at += 2 + n;
        }
        self.buf.drain(..at);
        if self.left == 0 {
            out.append(&mut self.buf);
        }
        Ok(())
    }
    /// What is left of a file too short to be one.
    fn rest(&mut self) -> Vec<u8> {
        if self.packed.is_none() { core::mem::take(&mut self.buf) } else { Vec::new() }
    }
}

/// It is made on the stack, 11 KB of it, before it gets to its place: by itself, so that nothing else has to carry that.
#[inline(never)]
pub(crate) fn room() -> Box<DecompressorOxide> {
    Box::default()
}

/// The mean and the most of something.
pub type Both = Option<(f32, f32)>;

/// All that a file tells about a ride.
#[derive(Clone, Default, PartialEq, Debug)]
pub struct Story {
    pub ridden: Ridden,
    /// With all stops.
    pub elapsed_ms: u32,
    pub descended: f32,
    /// Metres a second.
    pub fastest: f32,
    pub heart: Both,
    pub cadence: Both,
    pub watts: Both,
    pub kcal: u32,
    /// The coldest and the warmest.
    pub celsius: Option<(i8, i8)>,
    /// The lowest and the highest place, in metres.
    pub heights: Option<(f32, f32)>,
    pub laps: Vec<Lap>,
    /// Mean heart rate, power and cadence of each of them, 0 without a sensor.
    pub bodies: Vec<[u16; 3]>,
    pub training: Training,
    /// How far the clock on the wall was ahead of UTC, in seconds, if the file tells.
    pub ahead: Option<i32>,
}

impl Story {
    /// What there is to see of a route that has not been ridden, with at most so many points.
    pub fn of(r: crate::route::Route, most: usize) -> Self {
        let (metres, climbed) = (r.length(), if r.has_heights() { r.climbing() } else { 0.0 });
        let crate::route::Route { mut pts, mut ele, .. } = r;
        while pts.len() > most.max(2) {
            crate::gpx::thin(&mut pts, &mut ele);
        }
        Story { ridden: Ridden { metres, climbed, pts, ele, ..Ridden::default() }, ..Story::default() }
    }
}

struct Def {
    kind: u16,
    big: bool,
    fields: Vec<(u8, u8)>,
    size: usize,
}
#[derive(Default)]
struct Sum(f32, u32, f32);
impl Sum {
    fn add(&mut self, v: Option<f32>) {
        if let Some(v) = v {
            (self.0, self.1, self.2) = (self.0 + v, self.1 + 1, self.2.max(v));
        }
    }
    /// What the file says itself comes first.
    fn both(&self, mean: Option<u32>, most: Option<u32>) -> Both {
        let mine = (self.1 > 0).then(|| (self.0 / self.1 as f32, self.2));
        match (mean, most) {
            (Some(a), Some(b)) if a > 0 && b >= a => Some((a as f32, b as f32)),
            _ => mine.filter(|m| m.1 > 0.0),
        }
    }
}

/// Reads a file of any size while it arrives, packed or plain.
pub struct Reader {
    unpack: Unpacker,
    buf: Vec<u8>,
    most: usize,
    /// The length of the head, 0 before it was read; and what is left of the content.
    head: usize,
    left: usize,
    sum: u16,
    done: bool,
    defs: [Option<Def>; 16],
    story: Story,
    apart: f32,
    near: f32,
    last: Option<Pt>,
    /// Points without a height, which have that of the one before; or this mark, if there is none yet.
    bare: usize,
    session: bool,
    begun: Option<u32>,
    until: u32,
    metres: f32,
    sums: [Sum; 4],
    study: Study,
    /// Weighted power and work by the file's own summary.
    even: (Option<u32>, Option<u32>),
}

impl Reader {
    /// It keeps at most so many points of the way.
    pub fn new(most: usize) -> Self {
        Self { unpack: Unpacker::default(), buf: vec![], most, head: 0, left: 0, sum: 0, done: false, defs: [const { None }; 16], story: Story::default(), apart: 4.0, near: 0.0, last: None, bare: 0, session: false, begun: None, until: 0, metres: 0.0, sums: Default::default(), study: Study::default(), even: (None, None) }
    }

    pub fn feed(&mut self, d: &[u8]) -> Result<(), &'static str> {
        for d in d.chunks(4096) {
            let mut b = core::mem::take(&mut self.buf);
            self.unpack.feed(d, &mut b)?;
            let used = self.take(&b)?;
            b.drain(..used);
            self.buf = b;
        }
        Ok(())
    }

    /// Reads as much as is there in full, and says how much that was.
    fn take(&mut self, b: &[u8]) -> Result<usize, &'static str> {
        let mut at = 0;
        if self.head == 0 {
            let Some(h) = b.get(..12) else { return Ok(0) };
            if !(12..=14).contains(&h[0]) || h[8..12] != *b".FIT" {
                return Err(NOT);
            }
            if b.len() < h[0] as usize {
                return Ok(0);
            }
            (self.head, self.left) = (h[0] as usize, u32::from_le_bytes([h[4], h[5], h[6], h[7]]) as usize);
            at = self.head;
            self.sum = crc_on(0, &b[..at]);
        }
        while self.left > 0 {
            let whole = b.len() - at >= self.left;
            let end = b.len().min(at + self.left);
            match self.message(&b[at..end])? {
                Some(n) => {
                    self.sum = crc_on(self.sum, &b[at..at + n]);
                    at += n;
                    self.left -= n;
                }
                None if whole => return Err(CUT),
                None => return Ok(at),
            }
        }
        if !self.done {
            let Some(s) = b.get(at..at + 2) else { return Ok(at) };
            if self.sum.to_le_bytes() != *s {
                return Err(CUT);
            }
            self.done = true;
        }
        // Whatever follows is another file.
        Ok(b.len())
    }

    /// One message: its length, or nothing if it is not all here.
    fn message(&mut self, b: &[u8]) -> Result<Option<usize>, &'static str> {
        let Some(&h) = b.first() else { return Ok(None) };
        if h & 0xc0 == 0x40 {
            let Some(f) = b.get(1..6) else { return Ok(None) };
            let big = f[1] == 1;
            let kind = if big { u16::from_be_bytes([f[2], f[3]]) } else { u16::from_le_bytes([f[2], f[3]]) };
            let mut n = 6 + f[4] as usize * 3;
            let Some(list) = b.get(6..n) else { return Ok(None) };
            let fields: Vec<_> = list.as_chunks::<3>().0.iter().map(|c| (c[0], c[1])).collect();
            let mut size: usize = fields.iter().map(|f| f.1 as usize).sum();
            if h & 0x20 != 0 {
                let Some(k) = b.get(n) else { return Ok(None) };
                let k = *k as usize * 3;
                let Some(more) = b.get(n + 1..n + 1 + k) else { return Ok(None) };
                size += more.as_chunks::<3>().0.iter().map(|c| c[1] as usize).sum::<usize>();
                n += 1 + k;
            }
            self.defs[(h & 15) as usize] = Some(Def { kind, big, fields, size });
            return Ok(Some(n));
        }
        let local = if h & 0x80 != 0 { h >> 5 & 3 } else { h & 15 };
        // Out of its place while it is used, so that the rest of `self` is free.
        let f = self.defs[local as usize].take().ok_or(CUT)?;
        let r = b.get(1..1 + f.size).map(|m| {
            self.understand(&f, m);
            1 + f.size
        });
        self.defs[local as usize] = Some(f);
        Ok(r)
    }

    fn understand(&mut self, f: &Def, m: &[u8]) {
        if !matches!(f.kind, 18..=20 | 34) {
            return;
        }
        // The value of a field, unless it is the one that stands for "not known".
        let field = |n: u8| -> Option<u32> {
            let mut i = 0;
            for (k, s) in &f.fields {
                if *k == n && matches!(*s, 1 | 2 | 4) {
                    let mut v = [0u8; 4];
                    let b = &m[i..i + *s as usize];
                    b.iter().enumerate().for_each(|(j, x)| v[if f.big { b.len() - 1 - j } else { j }] = *x);
                    let none = b.iter().all(|x| *x == 0xff);
                    return (!none).then(|| u32::from_le_bytes(v));
                }
                i += *s as usize;
            }
            None
        };
        let thousandth = |v: Option<u32>| v.map_or(0.0, |v| v as f32 / 1000.0);
        match f.kind {
            18 => {
                self.session = true;
                let (s, o) = (&mut self.story, &self.sums);
                s.ridden.start = field(2).map_or(0, |t| t.saturating_add(EPOCH));
                s.ridden.metres = field(9).map_or(0.0, |v| v as f32 / 100.0);
                s.ridden.moving_ms = field(8).unwrap_or(0);
                s.ridden.climbed = field(22).unwrap_or(0) as f32;
                s.ridden.laps = field(26).unwrap_or(1);
                s.elapsed_ms = field(7).unwrap_or(s.ridden.moving_ms);
                s.descended = field(23).unwrap_or(0) as f32;
                s.fastest = thousandth(field(124 + 1).or(field(15)));
                s.kcal = field(11).unwrap_or(0);
                s.heart = o[0].both(field(16), field(17));
                s.cadence = o[1].both(field(18), field(19));
                s.watts = o[2].both(field(20), field(21));
                // As above: what the file says itself comes first.
                self.even = (field(34).filter(|w| *w > 0), field(48).filter(|j| *j > 0).map(|j| (j + 500) / 1000));
            }
            19 if self.story.laps.len() < 200 => {
                let l = Lap { metres: field(9).map_or(0.0, |v| v as f32 / 100.0), moving_ms: field(8).unwrap_or(0), climbed: field(21).unwrap_or(0) as f32, fastest: thousandth(field(111).or(field(14))) };
                self.story.laps.push(l);
                self.story.bodies.push([15, 19, 17].map(|n| field(n).unwrap_or(0) as u16));
            }
            20 => self.record(field),
            34 => {
                // Both are taken a moment apart, and there are zones of half an hour.
                let off = field(5).zip(field(253)).map(|(here, utc)| here as i64 - utc as i64).filter(|o| o.abs() <= 15 * 3600);
                self.story.ahead = off.map(|o| (o + 450).div_euclid(900) as i32 * 900);
            }
            _ => {}
        }
    }

    fn record(&mut self, field: impl Fn(u8) -> Option<u32>) {
        if let Some(t) = field(253) {
            self.begun.get_or_insert(t);
            self.until = t;
        }
        if let Some(d) = field(5) {
            self.metres = d as f32 / 100.0;
        }
        for (s, n) in self.sums.iter_mut().zip([3, 4, 7]) {
            s.add(field(n).filter(|v| *v < 3000).map(|v| v as f32));
        }
        self.sums[3].add(field(73).or(field(6)).map(|v| v as f32 / 1000.0).filter(|v| *v < 45.0));
        if let Some(c) = field(13).map(|c| c as u8 as i8).filter(|c| *c != i8::MAX) {
            let (a, b) = self.story.celsius.unwrap_or((c, c));
            self.story.celsius = Some((a.min(c), b.max(c)));
        }
        // The newer field for heights has more room; both count from 500 m below the sea. Above 20 km it is no height.
        let height = field(78).or(field(2)).filter(|h| *h < 100_000);
        if let Some(h) = height.map(|h| h as f32 / 5.0 - 500.0) {
            let (a, b) = self.story.heights.unwrap_or((h, h));
            self.story.heights = Some((a.min(h), b.max(h)));
        }
        if let Some(t) = field(253).filter(|_| self.most > 0) {
            let beat = |n: u8| field(n).filter(|v| *v < 3000).map(|v| v as u16);
            self.study.point(t, self.metres, height.map(|h| h as f32 / 5.0 - 500.0), beat(3), beat(7));
        }
        let (Some(la), Some(lo)) = (field(0), field(1)) else { return };
        if self.most == 0 || la == 0x7fff_ffff || lo == 0x7fff_ffff {
            return;
        }
        let k = 180.0 / 2147483648.0;
        let (lat, lon) = (la as i32 as f64 * k, lo as i32 as f64 * k);
        if lat.abs() > 85.0 {
            return;
        }
        let o = &mut self.story.ridden;
        let p = Pt::from_lat_lon(lat, lon.min(179.999));
        if o.pts.len() % 64 == 1 || self.near == 0.0 {
            self.near = self.apart / p.metres_per_unit();
        }
        if self.last.is_some_and(|l| l.units_to(p) < self.near) {
            return;
        }
        self.last = Some(p);
        // A day in the saddle, or little memory: every other point still shows the way.
        if o.pts.len() >= self.most || memory::room(&mut o.pts, 1).is_err() || memory::room(&mut o.ele, 1).is_err() {
            self.apart *= 2.0;
            self.near *= 2.0;
            halve(&mut o.pts);
            halve(&mut o.ele);
            self.bare /= 2;
        }
        if o.pts.len() == o.pts.capacity() || o.ele.len() == o.ele.capacity() {
            return;
        }
        o.pts.push(p);
        self.bare += height.is_none() as usize;
        o.ele.push(height.map_or(o.ele.last().copied().unwrap_or(NO_HEIGHT), |h| h as i32 * 2 - 5000));
    }

    /// The file is over.
    pub fn end(mut self) -> Result<Story, &'static str> {
        let rest = self.unpack.rest();
        self.buf.extend(rest);
        if self.head == 0 {
            let b = core::mem::take(&mut self.buf);
            self.take(&b)?;
        }
        if !self.done {
            return Err(if self.head == 0 { NOT } else { SHORT });
        }
        let mut s = self.story;
        // The sensor may have needed a moment. But a tenth without is too much to be made up.
        let e = &mut s.ridden.ele;
        match e.iter().find(|h| **h != NO_HEIGHT).copied() {
            Some(first) if self.bare * 10 <= e.len() => e.iter_mut().take_while(|h| **h == NO_HEIGHT).for_each(|h| *h = first),
            _ => *e = vec![],
        }
        if !self.session {
            // Without a summary of its own, what the points amount to.
            let t = self.until.saturating_sub(self.begun.unwrap_or(0));
            (s.ridden.start, s.ridden.metres, s.elapsed_ms) = (self.begun.map_or(0, |t| t.saturating_add(EPOCH)), self.metres, t.saturating_mul(1000));
            s.ridden.moving_ms = s.elapsed_ms;
            (s.heart, s.cadence, s.watts) = (self.sums[0].both(None, None), self.sums[1].both(None, None), self.sums[2].both(None, None));
        }
        if s.fastest <= 0.0 {
            s.fastest = self.sums[3].2;
        }
        s.training = self.study.end();
        let t = &mut s.training;
        (t.weighted, t.kilojoules) = (self.even.0.or(t.weighted), self.even.1.or(t.kilojoules));
        // The body turns about a quarter of what it uses into work, and a kilocalorie is 4.2 kilojoules: so both are the same number.
        if s.kcal == 0 {
            s.kcal = t.kilojoules.unwrap_or(0);
        }
        Ok(s)
    }
}

/// For the tests: a file as the stock firmware packs it.
pub fn pack_as_stock(fit: &[u8]) -> Vec<u8> {
    let mut v = [PACKED, &fit[..14]].concat();
    for b in fit[14..fit.len() - 2].chunks(1024) {
        let z = miniz_oxide::deflate::compress_to_vec_zlib(b, 6);
        v.extend((z.len() as u16).to_le_bytes());
        v.extend(z);
    }
    v.extend(&fit[fit.len() - 2..]);
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ride() -> (Log, Vec<Point>) {
        let o = Pt::from_lat_lon(45.06, 6.04);
        let mut d = crate::log::HEAD.to_vec();
        for i in 0..600u32 {
            let at = 1_784_000_000 + i + if i > 300 { 500 } else { 0 };
            d.extend(crate::log::point(&Point { at, pos: Pt::new(o.x + i as i32 * 180, o.y - i as i32 * 60), mps: 6.0, height: Some(700.0 + i as f32 * 0.4), celsius: Some(21), metres: i as f32 * 6.0, ..Default::default() }));
            if i == 200 {
                d.extend(crate::log::lap(at, Lap { metres: 1200.0, moving_ms: 200_000, climbed: 80.0, fastest: 6.0 }));
            }
        }
        let mut r = crate::ride::Ride::default();
        (r.metres, r.moving_ms, r.elapsed_ms, r.climbed, r.descended, r.fastest) = (3594.0, 599_000, 1_099_000, 240.0, 3.0, 6.5);
        d.extend(crate::log::totals(1_784_001_099, &r));
        Log::decode(&d).unwrap()
    }

    #[test]
    fn a_ride_comes_back_from_its_file() {
        assert_eq!(crc(b"123456789"), 0xbb3d);
        let mut l = ride();
        assert_eq!((l.0.points, l.0.pauses, l.0.laps.len()), (600, 1, 1));
        let f = write(&l).unwrap();
        assert_eq!(f.len(), size(&l.0).unwrap());
        let r = read(&f, true).unwrap();
        assert_eq!((r.start, r.metres, r.moving_ms, r.climbed, r.laps), (1_784_000_000, 3594.0, 599_000, 240.0, 2));
        assert_eq!((r.pts.len(), r.ele.len(), r.ele[10]), (600, 600, 7040));
        assert!(r.pts.iter().zip(&l.1).all(|(a, b)| a.units_to(b.pos) * a.metres_per_unit() < 0.1));
        assert!(read(&f, false).unwrap().pts.is_empty());
        assert_eq!(totals(&f[f.len() - TAIL..]), Some(read(&f, false).unwrap()));
        assert_eq!((totals(&f[..TAIL]), totals(b"")), (None, None));
        // The end of a file from before the training figures: so much shorter, with the end of its last point in front.
        let (tail, more) = (&f[f.len() - TAIL..], length(&SESSION) - SESSION_1);
        let old = [&f[f.len() - TAIL - more..f.len() - TAIL], &tail[..SESSION_1], &tail[length(&SESSION)..]].concat();
        assert_eq!((old.len(), totals(&old)), (TAIL, totals(tail)));
        for n in 0..f.len() {
            assert!(read(&f[..n], true).is_err());
        }
        let packed = pack_as_stock(&f);
        assert!(packed.len() < f.len() && read(&packed, true).unwrap() == r);
        let (mut u, mut plain) = (Unpacker::default(), vec![]);
        packed.chunks(100).for_each(|b| u.feed(b, &mut plain).unwrap());
        assert!(plain == f, "byte for byte");
        for n in (0..packed.len()).step_by(13) {
            assert!(read(&packed[..n], true).is_err());
            let mut g = packed.clone();
            g[n] ^= 0x55;
            assert!(read(&g, true).is_err(), "{n}");
        }
        // In pieces of any size it is the same.
        let story = |b: &[u8], n| {
            let mut r = Reader::new(100);
            b.chunks(n).for_each(|b| r.feed(b).unwrap());
            r.end().unwrap()
        };
        let s = story(&f, 1);
        assert!(s == story(&packed, 7) && s == story(&packed, 5000));
        assert_eq!((s.elapsed_ms, s.fastest, s.descended, s.laps.len(), s.celsius), (1_099_000, 6.5, 3.0, 2, Some((21, 21))));
        assert!((40..=100).contains(&s.ridden.pts.len()) && s.ridden.pts.len() == s.ridden.ele.len());
        assert_eq!(s.heights, Some((700.0, 939.6)));
        for i in (0..f.len()).step_by(7) {
            let mut g = f.clone();
            g[i] ^= 0x55;
            assert!(read(&g, true).is_err());
        }
        l.0.points = 5;
        assert!(write(&l).is_none(), "point count disagrees with the file header");
    }

    #[test]
    fn the_way_of_a_long_day_is_thinned() {
        let o = Pt::from_lat_lon(45.06, 6.04);
        let mut d = crate::log::HEAD.to_vec();
        for i in 0..100_000u32 {
            d.extend(crate::log::point(&Point { at: 1_784_000_000 + i, pos: Pt::new(o.x + i as i32 * 180, o.y), mps: 5.0, height: Some(700.0), celsius: None, metres: i as f32 * 5.0, ..Default::default() }));
        }
        let l = Log::decode(&d).unwrap();
        let r = read(&write(&l).unwrap(), true).unwrap();
        assert!((10_000..=30_000).contains(&r.pts.len()) && r.ele.len() == r.pts.len(), "{} {}", r.pts.len(), r.ele.len());
        let (a, b) = (r.pts[0], r.pts[r.pts.len() - 1]);
        assert!(a.units_to(l.0.first.unwrap().pos) < 5.0 && b.units_to(l.0.last.unwrap().pos) * b.metres_per_unit() < 60.0);
        assert!(l.0.trail.len() <= 20_000);
    }

    /// With a correct checksum but nonsense inside, as another program might write it.
    #[test]
    fn nonsense_inside_does_no_harm() {
        let f = write(&ride()).unwrap();
        for i in (14..f.len() - 2).step_by(3) {
            for v in [0u8, 0x40, 0x6f, 0xff] {
                let mut g = f.clone();
                g[i] = v;
                let n = g.len() - 2;
                let c = crc(&g[..n]);
                g[n..].copy_from_slice(&c.to_le_bytes());
                let _ = read(&g, true);
            }
        }
    }
}
