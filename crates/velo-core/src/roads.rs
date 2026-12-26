//! Finds a way over the roads in the map, on the unit itself: back to the route, to a place, or to the start. It
//! also works out the turns of a route that came without any.
//!
//! The map is made for drawing: its roads are lines that do not say where they meet. So the junctions are found
//! again from the drawing. Lines that touch or cross are joined there, unless one is on a bridge or in a tunnel
//! and the other is not. Coordinates are those of the finest tiles, about 40 cm a step.
use crate::memory::{self, User};
use crate::geo::{bearing, closest_on_segment, turn, Pt, WORLD_BITS};
use crate::map::{flag, Atlas, Class, Feature, Tile, EXTENT_BITS, NO_STRING, ZOOMS};
use crate::route::{bend, Cue, Route, Turn};
use alloc::{
    collections::{BTreeMap, BTreeSet, BinaryHeap},
    format,
    string::String,
    vec,
    vec::Vec,
};
use core::cmp::{Ordering, Reverse};
use core::mem::size_of;
use crate::shelf::{Shelf, ROUGH};
use crate::sketch::{Corridor, Effort, Joint, Lead, Plan, Sketch, Traced};

pub(crate) const ZOOM: u8 = ZOOMS[0];
pub(crate) const SIZE: i32 = 1 << (WORLD_BITS - ZOOM as u32);
pub(crate) const UNIT: i32 = SIZE >> EXTENT_BITS;
const EXTENT: f32 = (1 << EXTENT_BITS) as f32;
/// Lines this close, in tile units, touch.
pub(crate) const SNAP: f32 = 5.0;
/// As the crow flies. More than a day's ride needs a proper plan.
pub(crate) const FARTHEST_KM: f32 = 100.0;
/// So many are read together for the turns of a route. A junction may lie between two.
const TOGETHER: usize = 4;

/// Which roads of a tile count: all of them near both ends of a long way, then the proper ones, and in the middle
/// only those that lead somewhere.
#[derive(Clone, Copy, PartialEq, PartialOrd, Debug)]
pub(crate) enum Need {
    All,
    Proper,
    Through,
}
impl Need {
    pub(crate) fn has(self, c: Class) -> bool {
        match self {
            Need::All => true,
            Need::Proper => c > Class::Service,
            Need::Through => c > Class::Service && c != Class::Minor,
        }
    }
}
pub(crate) const NONE: u32 = u32::MAX;
pub(crate) const LOST: &str = "No way was found";
pub(crate) const TOO_MANY: &str = "There are too many roads in between";
pub(crate) const THERE: &str = "You are there already";
/// Said only when a second try, with the map's own tiles out of the way, has not helped either.
pub(crate) const TOO_LITTLE: &str = "Not enough memory to find a way";

pub(crate) struct Edge {
    pub a: u32,
    pub b: u32,
    pub metres: f32,
    pts: u32,
    len: u16,
    tile: u16,
    name: u16,
    pub class: Class,
    pub flags: u8,
}

impl Edge {
    pub(crate) fn sort(&self) -> usize {
        sort_of(self.class, self.flags)
    }
    pub(crate) fn add_to(&self, mix: &mut Mix) {
        mix[self.sort()] += self.metres;
    }
}

struct Name {
    text: u16,
    tile: u16,
    pts: u32,
    len: u16,
}

/// The parts of a tile that a route goes through, in cells of 64 tile units or some 25 m, with two more around.
pub(crate) struct Beside([u64; 64]);
impl Beside {
    fn new(t: (u32, u32), pts: &[Pt]) -> Beside {
        let mut m = [0u64; 64];
        let o = Pt::new(t.0 as i32 * SIZE, t.1 as i32 * SIZE);
        let cell = SIZE / 64;
        let far = cell * 3;
        let inside = |v: i32, o: i32| v > o - far && v < o + SIZE + far;
        for w in pts.windows(2) {
            let (a, b) = (w[0], w[1]);
            if !(inside(a.x, o.x) && inside(a.y, o.y) || inside(b.x, o.x) && inside(b.y, o.y)) {
                continue;
            }
            let n = (a.units_to(b) / cell as f32) as i32 + 1;
            for i in 0..=n {
                let p = a.lerp(b, i as f32 / n as f32);
                let (x, y) = ((p.x - o.x).div_euclid(cell), (p.y - o.y).div_euclid(cell));
                for y in (y - 2).max(0)..=(y + 2).min(63) {
                    for x in (x - 2).max(0)..=(x + 2).min(63) {
                        m[y as usize] |= 1 << x;
                    }
                }
            }
        }
        Beside(m)
    }
    /// Whether a line comes near. Its pieces are taken for the boxes around them.
    fn has(&self, l: &[(i16, i16)]) -> bool {
        l.windows(2).any(|w| {
            let c = |a: i16, b: i16| ((a.min(b) as i32 / 64).clamp(0, 63), (a.max(b) as i32 / 64).clamp(0, 63));
            let ((x0, x1), (y0, y1)) = (c(w[0].0, w[1].0), c(w[0].1, w[1].1));
            let row = (u64::MAX >> (63 - (x1 - x0))) << x0;
            self.0[y0 as usize..=y1 as usize].iter().any(|r| r & row != 0)
        })
    }
}

/// How much memory may still be taken. Asked again and again while the roads are being read.
pub type Room = fn() -> usize;
/// What is needed besides: a tile being read, and what the tables grow by.
pub(crate) const SPARE: usize = 200 << 10;

#[derive(Default)]
pub struct Roads {
    pub(crate) nodes: Vec<Pt>,
    /// Grade and whether clipping created the endpoint, indexed like nodes.
    pub(crate) levels: Vec<u8>,
    pub(crate) edges: Vec<Edge>,
    pts: Vec<(i16, i16)>,
    pub(crate) tiles: Vec<(u32, u32)>,
    texts: Vec<String>,
    names: Vec<Name>,
    /// Nodes by where they are, to find those near a place: the last one of each group of cells, and for each
    /// node the one before it in its group.
    grid: Vec<u32>,
    next: Vec<u32>,
    /// Edges at each node: `arms[first[n]..first[n + 1]]`.
    first: Vec<u32>,
    arms: Vec<u32>,
    /// Metres for a step of the world around here.
    scale: f32,
    /// See `Shelf::rough`.
    pub(crate) rough: bool,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Rider {
    pub at: Pt,
    /// Direction of travel, if moving.
    pub course: Option<f32>,
    pub taste: Taste,
}

/// What a way should be like.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Lean {
    #[default]
    Balanced,
    /// Cycleways and quiet streets, even if it takes longer.
    Quiet,
    /// The shortest that makes sense, also along larger roads.
    Direct,
}
impl Lean {
    pub const ALL: [Lean; 3] = [Lean::Balanced, Lean::Quiet, Lean::Direct];
    pub fn name(self) -> &'static str {
        ["Balanced", "Quiet", "Direct"][self as usize]
    }
}
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Taste {
    pub lean: Lean,
    /// Prefer paved roads, still allowing unpaved links.
    pub paved: bool,
}

/// Metres of a way by what it goes on: cycleways, quiet streets, roads, busy roads, and paths, tracks or known unpaved sections.
pub type Mix = [f32; 5];
pub const MIX_NAMES: [&str; 5] = ["Cycleway", "Quiet street", "Road", "Busy road", "Paths / unpaved"];
pub(crate) fn sort_of(class: Class, flags: u8) -> usize {
    match class {
        _ if flags & flag::UNPAVED != 0 => 4,
        Class::Track | Class::Path => 4,
        Class::Cycleway => 0,
        Class::Minor | Class::Service => 1,
        Class::Tertiary | Class::Secondary => 2,
        _ => 3,
    }
}

#[derive(Clone, PartialEq, Debug)]
pub enum Goal {
    To(Pt),
    /// Back to a route: points of it and how far ahead each is. With `skip`, the first so many metres are
    /// closed and must not be ridden. With `start` it is to be ridden from the first of them, as far as that goes.
    Rejoin { ahead: Vec<(Pt, f32)>, skip: f32, start: bool },
}

/// What it costs to come onto a route so many metres on. Usually half of what lies behind counts for a point
/// further on: rather onwards than back, but without leaving out half of the route. When it is to be begun, each
/// metre left out costs as much as one that is ridden for nothing.
pub(crate) fn price(ahead: f32, start: bool) -> f32 {
    if start { ahead } else { 1500.0 - ahead.min(3000.0) * 0.5 }
}

/// How much longer a metre feels on this kind of road. Never less than one: the search relies on it.
fn weight(class: Class, flags: u8, taste: Taste) -> f32 {
    let i = match class {
        Class::Cycleway => 0,
        Class::Minor => 1,
        Class::Tertiary => 2,
        Class::Secondary => 3,
        Class::Primary => 4,
        Class::Trunk => 5,
        Class::Service => 6,
        Class::Track => 7,
        Class::Path => 8,
        _ => 9,
    };
    let w = match taste.lean {
        Lean::Balanced => [1.0, 1.0, 1.0, 1.15, 1.6, 5.0, 1.3, 2.2, 3.5, 8.0],
        Lean::Quiet => [1.0, 1.15, 1.6, 2.6, 4.5, 12.0, 1.4, 2.0, 3.0, 16.0],
        // Never more than one of the others, or it would not be the shortest.
        Lean::Direct => [1.0, 1.0, 1.0, 1.0, 1.1, 3.5, 1.1, 1.7, 2.6, 8.0],
    }[i];
    // Keep an unpaved link available when going around would be much longer.
    let rough = flags & flag::UNPAVED != 0 || class == Class::Track;
    w * if rough && taste.paved { 5.0 } else if flags & flag::UNPAVED != 0 { 1.5 } else { 1.0 }
}

/// A rider already at a junction can leave on another road, even at the end of a one-way street.
pub(crate) fn portion(metres: f32, rate: f32) -> f32 {
    if metres <= 0.0 { 0.0 } else { metres * rate }
}

/// Check the actual length in common, including on an edge much longer than the
/// closure. Merely touching its end or crossing it at a junction is allowed.
pub(crate) fn overlaps(mut line: impl Iterator<Item = Pt>, closed: &[(Pt, Pt)], k: f32) -> bool {
    let Some(mut a) = line.next() else { return false };
    let near = 4.0 / k;
    for b in line {
        let (dx, dy) = ((b.x - a.x) as f32, (b.y - a.y) as f32);
        let len2 = dx * dx + dy * dy;
        if len2 > 0.0 && closed.iter().any(|&(p, q)| {
            let (px, py) = ((p.x - a.x) as f32, (p.y - a.y) as f32);
            let (ux, uy) = ((q.x - p.x) as f32, (q.y - p.y) as f32);
            let d = dx * ux + dy * uy;
            if d * d < 0.75 * len2 * (ux * ux + uy * uy) { return false }
            let start = dx * px + dy * py;
            let end = start + d;
            let lo = start.min(end).max(0.0);
            let hi = start.max(end).min(len2);
            if hi <= lo { return false }
            let t = ((lo + hi) * 0.5 - start) / d;
            let cross = dx * (py + t * uy) - dy * (px + t * ux);
            cross * cross <= near * near * len2
        }) {
            return true;
        }
        a = b;
    }
    false
}

/// A point of a line, in units of the tile.
type Spot = (i16, i16);
type Place = (f32, f32);
fn place(s: Spot) -> Place {
    (s.0 as f32, s.1 as f32)
}
fn spot(p: Place) -> Spot {
    (libm::roundf(p.0) as i16, libm::roundf(p.1) as i16)
}
/// A line of a tile: `from..to` of the list with all their points.
struct Line {
    from: u32,
    to: u32,
    class: Class,
    flags: u8,
    name: u16,
    clipped: [bool; 2],
}
/// Where a line is cut: the line, its piece and how far along that, in one number that puts them in their order; and
/// the place.
#[derive(Clone, Copy, PartialEq)]
struct Cut {
    key: u64,
    p: Place,
}
impl Cut {
    fn new(line: u16, piece: u16, along: f32, p: Place) -> Cut {
        // Between 0 and 1 the bits of a number are in the order of the numbers.
        Cut { key: (line as u64) << 48 | (piece as u64) << 32 | (along + 0.0).to_bits() as u64, p }
    }
    fn line(&self) -> usize {
        (self.key >> 48) as usize
    }
    fn piece(&self) -> usize {
        (self.key >> 32) as usize & 0xffff
    }
}

/// How far a place is from a piece of a line, squared, and how far along it.
fn near(p: Place, a: Place, b: Place) -> (f32, f32) {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let l = dx * dx + dy * dy;
    let t = if l == 0.0 { 0.0 } else { (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / l).clamp(0.0, 1.0) };
    let (x, y) = (p.0 - a.0 - dx * t, p.1 - a.1 - dy * t);
    (x * x + y * y, t)
}

/// Cuts a line to the tile itself; what sticks out belongs to the neighbour, which has it too. Adds the points of
/// what is left to `out`, two for each step at the most, and tells for each piece where it starts and ends there.
fn clip(pts: &[Spot], out: &mut Vec<Spot>, mut piece: impl FnMut(u32, u32)) {
    const END: i16 = EXTENT as i16;
    let inside = |p: Spot| (0..=END).contains(&p.0) && (0..=END).contains(&p.1);
    let mut open = None;
    for w in pts.windows(2) {
        // Inside all the way, as nearly always.
        if inside(w[0]) && inside(w[1]) {
            if open.is_none() {
                open = Some(out.len() as u32);
                out.push(w[0]);
            }
            out.push(w[1]);
            continue;
        }
        let (a, b) = (place(w[0]), place(w[1]));
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let (mut t0, mut t1) = (0.0f32, 1.0f32);
        for (p, q) in [(-dx, a.0), (dx, EXTENT - a.0), (-dy, a.1), (dy, EXTENT - a.1)] {
            if q >= 0.0 && p <= q {
                continue;
            }
            if p == 0.0 {
                t1 = -1.0;
            } else if p < 0.0 {
                t0 = t0.max(q / p);
            } else {
                t1 = t1.min(q / p);
            }
        }
        if t0 >= t1 {
            if let Some(from) = open.take() {
                piece(from, out.len() as u32);
            }
            continue;
        }
        let at = |t: f32| spot((a.0 + dx * t, a.1 + dy * t));
        if t0 > 0.0 {
            if let Some(from) = open.take() {
                piece(from, out.len() as u32);
            }
        }
        if open.is_none() {
            open = Some(out.len() as u32);
            out.push(at(t0));
        }
        out.push(at(t1));
        if t1 < 1.0 {
            piece(open.take().unwrap_or(0), out.len() as u32);
        }
    }
    if let Some(from) = open {
        piece(from, out.len() as u32);
    }
}

/// Makes room for `n` more.
pub(crate) fn more<T>(v: &mut Vec<T>, n: usize) -> Option<()> {
    crate::memory::room(v, n).ok()
}

const LEVEL: u8 = flag::BRIDGE | flag::TUNNEL;
const CLIPPED: u8 = 1;

/// An actual bridge end can meet a ramp. An artificial end where a tile cut the
/// bridge in two must only meet the rest of the bridge.
pub(crate) fn can_meet(a: u8, b: u8) -> bool {
    (a | b) & CLIPPED == 0 || (a ^ b) & LEVEL == 0
}

/// A list of `n` times the same.
pub(crate) fn filled<T: Clone>(t: T, n: usize) -> Option<Vec<T>> {
    let mut v = Vec::new();
    more(&mut v, n)?;
    v.resize(n, t);
    Some(v)
}
pub(crate) fn push<T>(v: &mut Vec<T>, t: T) -> Option<()> {
    crate::memory::push(v, t).ok()
}

/// The order along a line. Without the place, equal ones would come in any order.
fn before(a: &Cut, b: &Cut) -> Ordering {
    a.key.cmp(&b.key).then_with(|| a.p.0.total_cmp(&b.p.0)).then_with(|| a.p.1.total_cmp(&b.p.1))
}

/// A piece of a line that goes through a cell: the box around it, which line and which piece of it, and its level.
struct Seg {
    x: (i16, i16),
    y: (i16, i16),
    line: u16,
    piece: u16,
    level: u8,
    /// Both ends, and whether they are ends of the line.
    ends: [(Spot, bool); 2],
}

/// Finds where the lines of a tile meet, other than at both their ends. In the centre of a large city these are tens of
/// thousands, so the tile is done in strips, and what is found twice is kept once.
fn cut(lines: &[Line], spots: &[Spot]) -> Option<Vec<Cut>> {
    const CELL: f32 = 256.0;
    /// From the top of the tile to its lower edge, and a little more.
    const ROWS: i32 = EXTENT as i32 / CELL as i32 + 1;
    const STRIP: usize = 8000;
    let strips = (spots.len() / STRIP + 1).min(8) as i32;
    let high = (ROWS + strips - 1) / strips;
    let c = |v: f32| (v / CELL) as i32;
    let mut found: Vec<Cut> = Vec::new();
    more(&mut found, lines.len() * 2)?;
    // Which pieces are in which cell, in the order of the cells: cell, line, piece.
    let mut cells: Vec<u64> = Vec::new();
    more(&mut cells, spots.len() * 3 / 2 / strips as usize + 64)?;
    let mut segs: Vec<Seg> = Vec::new();
    for strip in 0..strips {
        let (first, last) = (strip * high, strip * high + high - 1);
        cells.clear();
        for (l, line) in lines.iter().enumerate() {
            for (s, w) in spots[line.from as usize..line.to as usize].windows(2).enumerate() {
                let (a, b) = (place(w[0]), place(w[1]));
                if strips > 1 && (c(a.1.max(b.1) + SNAP) < first || c(a.1.min(b.1) - SNAP) > last) {
                    continue;
                }
                let d = (b.0 - a.0, b.1 - a.1);
                for x in c(a.0.min(b.0) - SNAP)..=c(a.0.max(b.0) + SNAP) {
                    // Only where it goes through this column.
                    let (y0, y1) = if libm::fabsf(d.0) < 1.0 {
                        (a.1, b.1)
                    } else {
                        let y = |x: f32| a.1 + d.1 * ((x - a.0) / d.0).clamp(0.0, 1.0);
                        (y(x as f32 * CELL - SNAP), y((x + 1) as f32 * CELL + SNAP))
                    };
                    for y in c(y0.min(y1) - SNAP).max(first)..=c(y0.max(y1) + SNAP).min(last) {
                        push(&mut cells, (x as u64 & 0xffff) << 48 | (y as u64 & 0xffff) << 32 | (l as u64) << 16 | s as u64)?;
                    }
                }
            }
        }
        cells.sort_unstable();
        for v in cells.chunk_by(|a, b| a >> 32 == b >> 32) {
            // Where they meet in another cell, they are found there.
            let here = |p: Place| c(p.0) == (v[0] >> 48) as i32 && c(p.1) == (v[0] >> 32 & 0xffff) as i32;
            let begin = found.len();
            segs.clear();
            for &one in v {
                let (line, piece) = ((one >> 16) as u16, one as u16);
                let l = &lines[line as usize];
                let i = l.from + piece as u32;
                let (a, b) = (spots[i as usize], spots[i as usize + 1]);
                push(&mut segs, Seg { x: (a.0.min(b.0), a.0.max(b.0)), y: (a.1.min(b.1), a.1.max(b.1)), line, piece, level: l.flags & LEVEL, ends: [(a, piece == 0), (b, i + 2 == l.to)] })?;
            }
            segs.sort_unstable_by_key(|s| s.x.0);
            for (i, one) in segs.iter().enumerate() {
                const NEAR: i16 = SNAP as i16;
                for two in segs[i + 1..].iter().take_while(|t| t.x.0 <= one.x.1.saturating_add(NEAR)) {
                    let apart = one.y.0 > two.y.1.saturating_add(NEAR) || two.y.0 > one.y.1.saturating_add(NEAR);
                    if apart || one.level != two.level || one.line == two.line && one.piece.abs_diff(two.piece) < 2 {
                        continue;
                    }
                    let [a, b] = one.ends.map(|e| place(e.0));
                    let [c, d] = two.ends.map(|e| place(e.0));
                    // An end of one on the other.
                    let mut done = false;
                    for (is, on, p, q) in [(one.ends[0].1, two, a, (c, d)), (one.ends[1].1, two, b, (c, d)), (two.ends[0].1, one, c, (a, b)), (two.ends[1].1, one, d, (a, b))] {
                        if !is {
                            continue;
                        }
                        let (dist2, at) = near(p, q.0, q.1);
                        if dist2 < SNAP * SNAP {
                            done = true;
                            // Both ends of a line are cuts anyway.
                            let end = at == 0.0 && on.ends[0].1 || at == 1.0 && on.ends[1].1;
                            if !end && here(p) {
                                push(&mut found, Cut::new(on.line, on.piece, at, p))?;
                            }
                        }
                    }
                    if done {
                        continue;
                    }
                    // Or a crossing.
                    let (r, q) = ((b.0 - a.0, b.1 - a.1), (d.0 - c.0, d.1 - c.1));
                    let k = r.0 * q.1 - r.1 * q.0;
                    if k == 0.0 {
                        continue;
                    }
                    let u = ((c.0 - a.0) * q.1 - (c.1 - a.1) * q.0) / k;
                    let w = ((c.0 - a.0) * r.1 - (c.1 - a.1) * r.0) / k;
                    if (-0.001..=1.001).contains(&u) && (-0.001..=1.001).contains(&w) {
                        let p = (a.0 + r.0 * u, a.1 + r.1 * u);
                        if here(p) {
                            push(&mut found, Cut::new(one.line, one.piece, u.clamp(0.0, 1.0), p))?;
                            push(&mut found, Cut::new(two.line, two.piece, w.clamp(0.0, 1.0), p))?;
                        }
                    }
                }
            }
            // At a junction each road is met by every other one.
            if found.len() > begin + 1 {
                found[begin..].sort_unstable_by(before);
                let mut to = begin + 1;
                for i in begin + 1..found.len() {
                    if found[i] != found[to - 1] {
                        found[to] = found[i];
                        to += 1;
                    }
                }
                found.truncate(to);
            }
        }
    }
    Some(found)
}

impl Roads {
    /// Several tiles in one, to compare with.
    #[cfg(test)]
    fn load(maps: &Atlas, tiles: &[((u32, u32), Need)], room: Room) -> Result<Roads, &'static str> {
        let mut r = Roads::default();
        let mut any = false;
        for &(t, need) in tiles {
            let Some(b) = maps.tile(ZOOM, t.0, t.1) else { continue };
            any = true;
            r.add(t, Tile::decode_roads(&b), need, None).ok_or(TOO_LITTLE)?;
            // The search itself takes 24 bytes for each edge and for each node.
            if room() < (r.edges.len() + r.nodes.len()) * 24 + SPARE {
                return Err(TOO_LITTLE);
            }
        }
        if !any {
            return Err(crate::sketch::NO_MAP);
        }
        r.link().ok_or(TOO_LITTLE)?;
        Ok(r)
    }

    /// `None` if there is no memory for it.
    pub(crate) fn add(&mut self, at: (u32, u32), t: Tile, need: Need, beside: Option<&Beside>) -> Option<()> {
        let tile = self.tiles.len() as u16;
        self.tiles.push(at);
        let mut texts: BTreeMap<u16, u16> = BTreeMap::new();
        // Once for the tile: this is slow on the chip of the unit, which cannot do such numbers by itself.
        let k = crate::shelf::scale(world(at, (2048, 2048)), self.rough) * UNIT as f32;
        self.scale = k / UNIT as f32;
        if t.cramped {
            return None;
        }
        let some = |f: &&Feature| f.class.is_road() && need.has(f.class) && f.flags & flag::NO_BIKES == 0 && f.class != Class::Motorway && beside.is_none_or(|b| b.has(t.ring(f.rings.0)));
        let (mut lines, mut spots): (Vec<Line>, Vec<Spot>) = Default::default();
        let (mut n, mut points) = (0, 0);
        for f in t.features.iter().filter(some).filter(|f| f.flags & flag::LABEL == 0) {
            (n, points) = (n + 1, points + t.ring(f.rings.0).len());
        }
        more(&mut lines, n)?;
        more(&mut spots, points + 64)?;
        for f in t.features.iter().filter(some) {
            let name = match t.text(f.name) {
                Some(n) => *texts.entry(f.name).or_insert_with(|| {
                    self.texts.push(n.into());
                    (self.texts.len() - 1) as u16
                }),
                None => NO_STRING,
            };
            let line = t.ring(f.rings.0);
            if f.flags & flag::LABEL != 0 {
                more(&mut self.pts, line.len())?;
                push(&mut self.names, Name { text: name, tile, pts: self.pts.len() as u32, len: line.len() as u16 })?;
                self.pts.extend_from_slice(line);
                continue;
            }
            // One that goes over the edge again and again has more than there are now.
            if spots.capacity() - spots.len() < line.len() * 2 {
                more(&mut spots, line.len() * 2)?;
            }
            let mut good = Some(());
            let before = lines.len();
            clip(line, &mut spots, |from, to| good = good.and(push(&mut lines, Line { from, to, class: f.class, flags: f.flags, name, clipped: [false; 2] })));
            good?;
            for l in &mut lines[before..] {
                l.clipped = [spots[l.from as usize] != line[0], spots[l.to as usize - 1] != line[line.len() - 1]];
            }
        }
        drop(t);
        let mut all = cut(&lines, &spots)?;
        more(&mut all, lines.len() * 2)?;
        for (i, l) in lines.iter().enumerate() {
            let last = l.to as usize - 1;
            all.push(Cut::new(i as u16, 0, 0.0, place(spots[l.from as usize])));
            all.push(Cut::new(i as u16, (last - l.from as usize - 1) as u16, 1.0, place(spots[last])));
        }
        // The end of one piece and the start of the next are the same place, but not the same cut.
        all.sort_unstable_by(before);
        // Every cut but the first of a line makes a piece, with a point more at each end.
        let pieces = all.len() - lines.len();
        more(&mut self.pts, spots.len() + 2 * pieces)?;
        more(&mut self.edges, pieces)?;
        // At least two of them meet at a junction.
        more(&mut self.nodes, all.len() / 2)?;
        more(&mut self.next, all.len() / 2)?;
        for cuts in all.chunk_by(|a, b| a.line() == b.line()) {
            let l = &lines[cuts[0].line()];
            let pts = &spots[l.from as usize..l.to as usize];
            let last = pts.len() - 1;
            let end = Cut::new(0, last as u16 - 1, 1.0, (0.0, 0.0)).key;
            let level = |c: Cut| {
                let key = c.key << 16;
                let clipped = key == 0 && l.clipped[0] || key == end << 16 && l.clipped[1];
                (l.flags & LEVEL) | if clipped { CLIPPED } else { 0 }
            };
            let mut from = (self.node(world_f(at, cuts[0].p), level(cuts[0]))?, cuts[0]);
            for c in &cuts[1..] {
                let n = self.node(world_f(at, c.p), level(*c))?;
                if n == from.0 && c.key << 16 != end << 16 {
                    continue;
                }
                let start = self.pts.len();
                self.pts.push(spot(from.1.p));
                self.pts.extend_from_slice(&pts[from.1.piece() + 1..=c.piece()]);
                self.pts.push(spot(c.p));
                let mut metres = 0.0;
                for w in self.pts[start..].windows(2) {
                    let (dx, dy) = ((w[1].0 - w[0].0) as f32, (w[1].1 - w[0].1) as f32);
                    metres += libm::sqrtf(dx * dx + dy * dy) * k;
                }
                if n == from.0 && metres < 20.0 {
                    self.pts.truncate(start);
                    continue;
                }
                self.edges.push(Edge { a: from.0, b: n, metres, pts: start as u32, len: (self.pts.len() - start) as u16, tile, name: l.name, class: l.class, flags: l.flags });
                from = (n, *c);
            }
        }
        Some(())
    }

    fn cell(p: Pt) -> (i32, i32) {
        (p.x / (UNIT * 8), p.y / (UNIT * 8))
    }
    /// The nodes within some tile units (up to 8 times `reach`) of a place.
    #[cfg(test)]
    fn nodes_near(&self, p: Pt, reach: i32) -> impl Iterator<Item = u32> + '_ {
        let (x, y) = Self::cell(p);
        (-reach..=reach).flat_map(move |i| (-reach..=reach).map(move |j| (x + i, y + j))).flat_map(move |c| self.nodes_in(c))
    }
    fn nodes_in(&self, c: (i32, i32)) -> impl Iterator<Item = u32> + '_ {
        let some = |n: u32| (n != NONE).then_some(n);
        let first = if self.grid.is_empty() { None } else { some(self.grid[self.group(c)]) };
        // Other cells may be in the same group.
        core::iter::successors(first, move |n| some(self.next[*n as usize])).filter(move |n| Self::cell(self.nodes[*n as usize]) == c)
    }
    fn node(&mut self, p: Pt, level: u8) -> Option<u32> {
        let close = |n: &u32| self.nodes[*n as usize].units_to(p);
        // Only the cells that are near enough: usually four.
        const NEAR: i32 = SNAP as i32 * UNIT;
        let ((x0, y0), (x1, y1)) = (Self::cell(Pt::new(p.x - NEAR, p.y - NEAR)), Self::cell(Pt::new(p.x + NEAR, p.y + NEAR)));
        let near = (x0..=x1).flat_map(|x| (y0..=y1).map(move |y| (x, y))).flat_map(|c| self.nodes_in(c));
        let best = near.filter(|n| can_meet(level, self.levels[*n as usize])).map(|n| (close(&n), n)).filter(|n| n.0 <= SNAP * UNIT as f32).min_by(|a, b| a.0.total_cmp(&b.0));
        if let Some((_, n)) = best {
            self.levels[n as usize] |= level & CLIPPED;
            return Some(n);
        }
        let n = self.nodes.len() as u32;
        push(&mut self.nodes, p)?;
        push(&mut self.levels, level)?;
        more(&mut self.next, 1)?;
        if self.nodes.len() > self.grid.len() {
            // Room for four times as many, and all of them again.
            self.grid = filled(NONE, (self.grid.len() * 4).max(1024))?;
            self.next.clear();
            for i in 0..self.nodes.len() {
                self.enter(i as u32);
            }
        } else {
            self.enter(n);
        }
        Some(n)
    }
    fn group(&self, c: (i32, i32)) -> usize {
        ((c.0 as u32).wrapping_mul(0x9E37_79B1) ^ (c.1 as u32).wrapping_mul(0x85EB_CA77)).wrapping_mul(0xC2B2_AE3D) as usize >> 7 & (self.grid.len() - 1)
    }
    fn enter(&mut self, n: u32) {
        let g = self.group(Self::cell(self.nodes[n as usize]));
        self.next.push(core::mem::replace(&mut self.grid[g], n));
    }

    /// Which edges are at which node. `None` if there is no memory for it.
    pub(crate) fn link(&mut self) -> Option<()> {
        let mut count = filled(0u32, self.nodes.len() + 1)?;
        for e in &self.edges {
            count[e.a as usize + 1] += 1;
            count[e.b as usize + 1] += 1;
        }
        for i in 1..count.len() {
            count[i] += count[i - 1];
        }
        self.arms = filled(0, self.edges.len() * 2)?;
        for (i, e) in self.edges.iter().enumerate() {
            for n in [e.a, e.b] {
                self.arms[count[n as usize] as usize] = i as u32;
                count[n as usize] += 1;
            }
        }
        // By now each one is where the next one began.
        count.rotate_right(1);
        count[0] = 0;
        self.first = count;
        Some(())
    }
    /// Gives back what was only taken to be on the safe side, and what is needed no longer.
    pub(crate) fn trim(&mut self) {
        (self.grid, self.next) = Default::default();
        self.nodes.shrink_to_fit();
        self.levels.shrink_to_fit();
        self.edges.shrink_to_fit();
        self.pts.shrink_to_fit();
    }
    pub(crate) fn bytes(&self) -> usize {
        self.nodes.capacity() * 8 + self.levels.capacity() + self.edges.capacity() * size_of::<Edge>() + self.pts.capacity() * 4 + (self.first.len() + self.arms.len() + self.grid.len() + self.next.capacity()) * 4 + self.names.capacity() * size_of::<Name>() + self.texts.len() * 32
    }
    pub(crate) fn arms(&self, n: u32) -> &[u32] {
        &self.arms[self.first[n as usize] as usize..self.first[n as usize + 1] as usize]
    }
    /// A road almost parallel to the tile edge can be clipped several steps further along it
    /// in the next map. Only consider a single, two-way road ending exactly on that edge.
    /// The signs point into this tile, across the border (1 for x, 2 for y) and along it.
    pub(crate) fn crossing(&self, n: u32) -> Option<(Class, i8, i8)> {
        let &[e] = self.arms(n) else { return None };
        let road = &self.edges[e as usize];
        if self.rough || road.class < Class::Tertiary || road.flags & (flag::BRIDGE | flag::TUNNEL | flag::ONEWAY) != 0 {
            return None;
        }
        let p = self.nodes[n as usize];
        let q = self.ridden(e, n).find(|q| *q != p)?;
        let (dx, dy) = (q.x - p.x, q.y - p.y);
        let (across, along, axis) = match (p.x % SIZE, p.y % SIZE) {
            (0, 0) => return None,
            (0, _) => (dx, dy, 1),
            (_, 0) => (dy, dx, 2),
            _ => return None,
        };
        (across != 0 && across.abs() < along.abs()).then_some((road.class, axis * across.signum() as i8, along.signum() as i8))
    }
    pub(crate) fn line(&self, e: u32) -> impl DoubleEndedIterator<Item = Pt> + '_ {
        let e = &self.edges[e as usize];
        let t = self.tiles[e.tile as usize];
        self.pts[e.pts as usize..e.pts as usize + e.len as usize].iter().map(move |p| world(t, *p))
    }
    /// The nodes at a place that is known to be one. Where two tiles meet, several ends of roads may count as the same.
    fn nodes_at(&self, p: Pt) -> impl Iterator<Item = u32> + '_ {
        self.nodes.iter().enumerate().filter(move |(_, q)| q.units_to(p) <= SNAP * UNIT as f32).map(|(i, _)| i as u32)
    }
    /// The best way from one place to the other, both known to be nodes.
    pub(crate) fn joining(&self, a: Pt, b: Pt, levels: [u8; 2], taste: Taste, closed: &[(Pt, Pt)]) -> Option<Vec<(u32, u32)>> {
        let at = |p, level| self.nodes_at(p).filter(move |n| self.levels[*n as usize] == level);
        let ways = at(a, levels[0]).flat_map(|a| at(b, levels[1]).filter_map(move |b| self.between(a, b, taste, closed)));
        let long = |w: &Vec<(u32, u32)>| w.iter().map(|e| self.edges[e.0 as usize].metres).sum::<f32>();
        ways.min_by(|a, b| long(a).total_cmp(&long(b)))
    }
    /// The best way from one node to another: edges, and the node each one starts from. They are never far apart.
    pub(crate) fn between(&self, a: u32, b: u32, taste: Taste, closed: &[(Pt, Pt)]) -> Option<Vec<(u32, u32)>> {
        let mut cost: BTreeMap<u32, (f32, u32)> = BTreeMap::new();
        let mut heap = BinaryHeap::new();
        cost.insert(a, (0.0, NONE));
        heap.push(Reverse((Metres(0.0), a)));
        while let Some(Reverse((Metres(c), n))) = heap.pop() {
            if n == b {
                break;
            }
            if cost.get(&n).is_some_and(|b| c > b.0) {
                continue;
            }
            for &e in self.arms(n) {
                let x = &self.edges[e as usize];
                let m = if x.a == n { x.b } else { x.a };
                let c = c + self.cost(x, n, taste) * self.closure_factor(e, closed);
                if !c.is_finite() { continue; }
                if cost.get(&m).is_none_or(|b| c < b.0) {
                    cost.insert(m, (c, e));
                    heap.push(Reverse((Metres(c), m)));
                }
            }
        }
        let (mut out, mut n) = (Vec::new(), b);
        while n != a {
            let e = cost.get(&n)?.1;
            let x = self.edges.get(e as usize)?;
            n = if x.a == n { x.b } else { x.a };
            out.push((e, n));
        }
        out.reverse();
        Some(out)
    }
    /// The line of an edge as ridden from node `n`.
    pub(crate) fn ridden(&self, e: u32, n: u32) -> impl Iterator<Item = Pt> + '_ {
        let (on, mut l) = (self.edges[e as usize].a == n, self.line(e));
        core::iter::from_fn(move || if on { l.next() } else { l.next_back() })
    }
    fn from(&self, e: u32, n: u32) -> Vec<Pt> {
        self.ridden(e, n).collect()
    }

    /// Which roads hang together: a number for each node, the same for all that can be reached from it.
    pub(crate) fn networks(&self) -> Option<Vec<u32>> {
        let mut of = filled(NONE, self.nodes.len())?;
        let mut todo = Vec::new();
        for n in 0..self.nodes.len() as u32 {
            if of[n as usize] != NONE {
                continue;
            }
            of[n as usize] = n;
            push(&mut todo, n)?;
            while let Some(m) = todo.pop() {
                for &e in self.arms(m) {
                    let x = &self.edges[e as usize];
                    let o = if x.a == m { x.b } else { x.a };
                    if of[o as usize] == NONE {
                        of[o as usize] = n;
                        push(&mut todo, o)?;
                    }
                }
            }
        }
        Some(of)
    }

    /// The nearest road of each network within reach: the road, how far it is, and how far along it.
    pub(crate) fn nearest(&self, p: Pt, max: f32, of: &[u32]) -> BTreeMap<u32, (u32, f32, f32)> {
        let k = self.scale;
        let far = max / k;
        let mut best: BTreeMap<u32, (u32, f32, f32)> = BTreeMap::new();
        for i in 0..self.edges.len() as u32 {
            let e = &self.edges[i as usize];
            // Cheap test first: the edge cannot reach further from its end than it is long.
            let a = self.nodes[e.a as usize];
            if (a.x - p.x).abs().max((a.y - p.y).abs()) as f32 * k > e.metres + max {
                continue;
            }
            let net = of[e.a as usize];
            let mut along = 0.0;
            let mut last: Option<Pt> = None;
            for q in self.line(i) {
                if let Some(l) = last {
                    let (t, d) = closest_on_segment(p, l, q);
                    let len = l.units_to(q) * k;
                    // Footpaths next to the road are not where one is.
                    let d = d + if e.class <= Class::Track { 6.0 / k } else { 0.0 };
                    if d < best.get(&net).map_or(far, |b| b.1) {
                        best.insert(net, (i, d, along + t * len));
                    }
                    along += len;
                }
                last = Some(q);
            }
        }
        best.values_mut().for_each(|b| *b = (b.0, b.1 * k, b.2.min(self.edges[b.0 as usize].metres)));
        best
    }

    pub(crate) fn scale(&self) -> f32 {
        self.scale
    }
    pub(crate) fn cost(&self, e: &Edge, from: u32, taste: Taste) -> f32 {
        if e.flags & flag::ONEWAY != 0 && e.a != from { return f32::INFINITY }
        e.metres * weight(e.class, e.flags, taste)
    }

    /// On the overview we are steering a second search away from an unhelpful corridor.
    /// In the detailed search these are stretches the rider has explicitly closed.
    pub(crate) fn closure_factor(&self, e: u32, closed: &[(Pt, Pt)]) -> f32 {
        if closed.is_empty() { return 1.0 }
        if self.rough {
            if self.runs_along(e, closed) { 30.0 } else { 1.0 }
        } else if overlaps(self.line(e), closed, self.scale) {
            f32::INFINITY
        } else {
            1.0
        }
    }

    /// Whether a road runs along this line for a good part, and does not merely cross it.
    pub(crate) fn runs_along(&self, e: u32, line: &[(Pt, Pt)]) -> bool {
        let l: Vec<Pt> = self.line(e).collect();
        let k = self.scale;
        let on = |t: f32| {
            let p = along(&l, self.edges[e as usize].metres * t, k);
            line.iter().any(|(a, b)| closest_on_segment(p, *a, *b).1 * k < 8.0)
        };
        [0.1, 0.3, 0.5, 0.7, 0.9].into_iter().filter(|t| on(*t)).count() >= 2
    }

    /// The way as a route with its turns, with all roads at once: what the search tile by tile is compared with.
    #[cfg(test)]
    fn way(&self, who: Rider, goal: &Goal) -> Result<Route, &'static str> {
        // The nearest line may be a piece that leads nowhere, such as a path at a ski lift. What counts is the
        // nearest road from which one gets there.
        let of = self.networks().ok_or(TOO_LITTLE)?;
        let here = self.nearest(who.at, 250.0, &of);
        if here.is_empty() {
            return Err("There is no road here");
        }
        let (start, to) = match goal {
            Goal::To(p) => {
                let there = self.nearest(*p, 400.0, &of);
                if there.is_empty() {
                    return Err("There is no road there");
                }
                let both = here.iter().filter_map(|(n, a)| Some((a, there.get(n)?)));
                let (a, b) = both.min_by(|x, y| (x.0 .1 + x.1 .1).total_cmp(&(y.0 .1 + y.1 .1))).ok_or(LOST)?;
                (*a, Some((*p, *b)))
            }
            Goal::Rejoin { ahead, .. } => {
                let mut nets: Vec<u32> = ahead.iter().flat_map(|a| self.nodes_near(a.0, 5)).map(|n| of[n as usize]).collect();
                nets.sort_unstable();
                let good = here.iter().filter(|h| nets.binary_search(h.0).is_ok()).map(|h| h.1);
                (*good.min_by(|a, b| a.1.total_cmp(&b.1)).ok_or(LOST)?, None)
            }
        };
        let (start, _, into) = start;
        let s = &self.edges[start as usize];
        let mut cost = vec![f32::MAX; self.nodes.len()];
        let mut via = vec![NONE; self.nodes.len()];
        let mut heap: BinaryHeap<Reverse<(Metres, u32)>> = BinaryHeap::new();
        // Straight ahead can never cost less than this.
        let scale = who.at.metres_per_unit();
        let guess = |n: u32| to.map_or(0.0, |t| self.nodes[n as usize].units_to(t.0) * scale * 0.95);
        // What it costs to finish at a node.
        let mut ends: BTreeMap<u32, f32> = BTreeMap::new();
        let mut end = |n: u32, c: f32| {
            if !c.is_finite() { return }
            let e = ends.entry(n).or_insert(f32::MAX);
            *e = e.min(c);
        };
        let mut closed: Vec<(Pt, Pt)> = Vec::new();
        match goal {
            Goal::To(_) => {
                let (e, _, at) = to.unwrap().1;
                let x = &self.edges[e as usize];
                let [with, against] = [x.a, x.b].map(|n| self.cost(x, n, who.taste) / x.metres);
                end(x.a, portion(at, with));
                end(x.b, portion(x.metres - at, against));
            }
            Goal::Rejoin { ahead, skip, start } => {
                let reach = 14.0 / who.at.metres_per_unit();
                closed = ahead.windows(2).filter(|w| w[0].1 < *skip).map(|w| (w[0].0, w[1].0)).collect();
                for &(p, d) in ahead.iter().filter(|a| a.1 >= *skip) {
                    for n in self.nodes_near(p, 5).filter(|n| self.nodes[*n as usize].units_to(p) < reach) {
                        end(n, price(d, *start));
                    }
                }
            }
        }
        // Riding off against the direction of travel means turning round first.
        let back = |p: Pt| who.course.map_or(0.0, |c| if turn(c, bearing(who.at, p)).abs() > 110.0 { 250.0 } else { 0.0 });
        let [with, against] = [s.a, s.b].map(|n| self.cost(s, n, who.taste) / s.metres);
        let line: Vec<Pt> = self.line(start).collect();
        let (i, _) = split(&line, into, who.at.metres_per_unit());
        for (n, c, p) in [(s.a, portion(into, against), line[i]), (s.b, portion(s.metres - into, with), line[i + 1])] {
            if !closed.is_empty() {
                let (lo, hi) = if n == s.a { (0.0, into) } else { (into, s.metres) };
                if overlaps(part(&line, lo, hi, scale).into_iter(), &closed, scale) { continue }
            }
            let c = c + back(p);
            if c < cost[n as usize] {
                cost[n as usize] = c;
                heap.push(Reverse((Metres(c + guess(n)), n)));
            }
        }
        let mut best: Option<(f32, u32)> = None;
        // The place may be on the very same road.
        let direct = to.filter(|t| t.1 .0 == start).map(|t| portion((t.1 .2 - into).abs(), if t.1 .2 < into { against } else { with })).filter(|c| c.is_finite());
        while let Some(Reverse((Metres(c), n))) = heap.pop() {
            if best.is_some_and(|b| c >= b.0) {
                break;
            }
            let here = cost[n as usize];
            if c > here + guess(n) + 0.01 {
                continue;
            }
            if let Some(e) = ends.get(&n) {
                if best.is_none_or(|b| here + e < b.0) {
                    best = Some((here + e, n));
                }
            }
            for &e in self.arms(n) {
                let x = &self.edges[e as usize];
                let m = if x.a == n { x.b } else { x.a };
                let c = here + self.cost(x, n, who.taste) * self.closure_factor(e, &closed);
                if c < cost[m as usize] {
                    cost[m as usize] = c;
                    via[m as usize] = e;
                    heap.push(Reverse((Metres(c + guess(m)), m)));
                }
            }
        }
        let finish = to.map(|t| t.1);
        if direct.is_some_and(|d| best.is_none_or(|b| d <= b.0)) {
            let at = finish.map_or(0.0, |f| f.2);
            let mut pts = part(&line, into.min(at), into.max(at), who.at.metres_per_unit());
            if at < into {
                pts.reverse();
            }
            let mut mix = Mix::default();
            mix[sort_of(s.class, s.flags)] = libm::fabsf(into - at);
            return Ok(Route { mix, ..done(pts, vec![]) });
        }
        let (_, mut n) = best.ok_or(LOST)?;
        let last = n;
        let mut steps: Vec<(u32, u32)> = Vec::new(); // edge, node it starts from
        while via[n as usize] != NONE {
            let e = via[n as usize];
            let x = &self.edges[e as usize];
            n = if x.a == n { x.b } else { x.a };
            steps.push((e, n));
            if steps.len() > self.edges.len() {
                return Err(LOST);
            }
        }
        steps.reverse();
        let k = who.at.metres_per_unit();
        // The first piece: from the rider to the node where the way begins.
        let mut mix = Mix::default();
        mix[sort_of(s.class, s.flags)] += if n == s.b { s.metres - into } else { into };
        let mut pts = if n == s.b { part(&line, into, s.metres, k) } else { part(&line, 0.0, into, k) };
        if n != s.b {
            pts.reverse();
        }
        let mut joints: Vec<(usize, u32, u32, u32)> = Vec::new(); // point, node, edge in, edge out
        let mut before = start;
        for &(e, n) in &steps {
            self.edges[e as usize].add_to(&mut mix);
            joints.push((pts.len() - 1, n, before, e));
            pts.extend(self.from(e, n).into_iter().skip(1));
            before = e;
        }
        if let Some((e, _, at)) = finish {
            let x = &self.edges[e as usize];
            let l: Vec<Pt> = self.line(e).collect();
            let mut p = if last == x.a { part(&l, 0.0, at, k) } else { part(&l, at, x.metres, k) };
            if last != x.a {
                p.reverse();
            }
            if p.len() > 1 {
                mix[sort_of(x.class, x.flags)] += if last == x.a { at } else { x.metres - at };
                joints.push((pts.len() - 1, last, before, e));
                pts.extend(p.into_iter().skip(1));
            }
        }
        if pts.len() < 2 {
            return Err(THERE);
        }
        let r = Route::new(String::new(), pts, vec![], vec![]);
        let mut cues = Vec::new();
        for (i, n, a, b) in joints {
            cues.extend(self.cue_at(n, &r, i, true, Some((a, b))));
        }
        Ok(Route { mix, ..done(r.pts, cues) })
    }

    /// What the rider has to be told at a junction, if anything. `exact`: the route runs on the very lines of the map.
    /// `known`: the road one comes from and the one one takes.
    pub(crate) fn cue_at(&self, n: u32, r: &Route, i: usize, exact: bool, known: Option<(u32, u32)>) -> Option<Cue> {
        let a = bend(&r.pts, &r.dist, i, 18.0);
        let k = self.scale;
        let back = 18.0f32.min(r.dist[i]);
        let heading = bearing(on(r, r.dist[i] - back), r.pts[i]);
        let arms: Vec<(u32, f32)> = self
            .arms(n)
            .iter()
            .map(|&e| {
                let l = self.from(e, n);
                (e, turn(heading, bearing(l[0], along(&l, 18.0f32.min(self.edges[e as usize].metres), k))))
            })
            .collect();
        // The road one comes from and the one one takes: known, or those that lie best.
        let (from, to) = known.unwrap_or_else(|| {
            let best = |not: u32, off: &dyn Fn(f32) -> f32| arms.iter().filter(|x| x.0 != not && off(x.1) < 60.0).min_by(|x, y| off(x.1).total_cmp(&off(y.1))).map_or(NONE, |x| x.0);
            let from = best(NONE, &|t| 180.0 - t.abs());
            (from, best(from, &|t| turn(t, a).abs()))
        });
        let class = |e: u32| self.edges.get(e as usize).map(|e| e.class);
        let name = |e: u32| self.edges.get(e as usize).map(|e| e.name).filter(|n| *n != NO_STRING);
        // Where all are roads, a path that leaves them is no choice; on a path it is.
        let minor = match (class(from), class(to)) {
            (Some(a), Some(b)) if exact => a.min(b),
            _ => arms.iter().filter_map(|a| class(a.0)).max().unwrap_or(Class::Minor),
        };
        let renamed = name(from).is_some() && name(to).is_some() && name(from) != name(to);
        let rest = || arms.iter().filter(|x| x.0 != from && x.0 != to);
        let turns = a.abs() >= 42.0;
        // On a proper road a cycleway or a drive that goes straight on is no fork.
        let proper = |e: u32| class(e) > Some(Class::Cycleway);
        let proper = proper(from) && proper(to);
        let ahead = rest().any(|x| x.1.abs() < 40.0 && class(x.0) > Some(if proper { Class::Cycleway } else { Class::Service }));
        let edge = |e: u32| (e != NONE).then_some(e);
        // The main road bends, and only lesser ones leave it: a hairpin is no turn, unless it leads onto another road.
        if !ahead && class(from) == class(to) && class(from) > Some(Class::Path) && rest().all(|x| class(x.0) < class(from)) {
            if !turns {
                return None;
            }
            let (a, b) = (self.name_beside(r, i, edge(from), -1.0), self.name_beside(r, i, edge(to), 1.0));
            if a.is_empty() || b.is_empty() || a == b {
                return None;
            }
        }
        // The other ways one could go. Paths do not count on a road. Nor does a street one may not ride into, unless
        // one has to turn: it is there to be seen all the same, and looks like the way to go.
        let others: Vec<f32> = rest()
            .filter(|x| {
                let e = &self.edges[x.0 as usize];
                let open = e.flags & flag::ONEWAY == 0 || e.a == n || turns && e.class > Class::Service;
                let counts = e.class >= minor.min(Class::Service) && (turns || !proper || e.class > Class::Cycleway);
                counts && open && x.1.abs() < 150.0 && turn(x.1, a).abs() > 14.0
            })
            .map(|x| x.1)
            .collect();
        if others.is_empty() {
            return None;
        }
        let straighter = others.iter().any(|t| t.abs() + 8.0 < a.abs());
        // Going straight on needs no words, unless another road goes on about as straight.
        let fork = others.iter().find(|t| t.abs() < 28.0 && t.abs() < a.abs() + 8.0);
        let turn = match a.abs() {
            m if m >= 42.0 => Some(Turn::from_angle(a)),
            m if m >= 20.0 && (straighter || renamed) => Some(Turn::from_angle(a)),
            _ => fork.map(|t| if *t > a { Turn::SlightLeft } else { Turn::SlightRight }),
        };
        // Whoever stays on the same road need not be told, unless a proper one goes straight on.
        let turn = turn.filter(|_| ahead || !self.stays(r, i, edge(from), edge(to)))?;
        Some(Cue { point: i as u32, turn, exit: 0, road: self.name_beside(r, i, edge(to), 1.0) })
    }

    /// Whether the route stays on one road at this point.
    fn stays(&self, r: &Route, i: usize, before: Option<u32>, after: Option<u32>) -> bool {
        let n = self.name_beside(r, i, before, -1.0);
        !n.is_empty() && n == self.name_beside(r, i, after, 1.0)
    }
    /// The name of the road a route is on before (-1) or after (1) a point.
    fn name_beside(&self, r: &Route, i: usize, edge: Option<u32>, side: f32) -> String {
        let text = |t: u16| self.texts.get(t as usize).cloned().unwrap_or_default();
        if let Some(e) = edge.map(|e| &self.edges[e as usize]).filter(|e| e.name != NO_STRING) {
            return text(e.name);
        }
        let k = self.scale;
        let at = |m: f32| on(r, r.dist[i] + m * side);
        // Not right at the corner, where the other road's name is as near.
        let (p, q) = (at(20.0), at(34.0));
        let way = bearing(p, q);
        let mut best = (7.0 / k, NO_STRING);
        // Names of the neighbours reach a little into each tile, so one is enough.
        let here = self.tiles.iter().position(|t| *t == tile_at(q)).unwrap_or(0);
        for n in self.names.iter().filter(|n| n.tile as usize == here) {
            for w in self.pts[n.pts as usize..][..n.len as usize].windows(2) {
                let (a, b) = (world(self.tiles[n.tile as usize], w[0]), world(self.tiles[n.tile as usize], w[1]));
                let t = turn(way, bearing(a, b)).abs();
                if t < 28.0 || t > 152.0 {
                    let (_, d) = closest_on_segment(q, a, b);
                    if d < best.0 {
                        best = (d, n.text);
                    }
                }
            }
        }
        text(best.1)
    }
}

#[cfg(test)]
fn done(pts: Vec<Pt>, cues: Vec<Cue>) -> Route {
    let end = pts.len() as u32 - 1;
    let r = Route::new(String::new(), pts, vec![], vec![]);
    let mut cues = tidy(cues.into_iter().map(|c| (r.dist[c.point as usize], c)).collect());
    cues.push(Cue { point: end, turn: Turn::Arrive, exit: 0, road: String::new() });
    Route { cues, ..r }
}

/// The place so many metres along a route.
pub(crate) fn on(r: &Route, d: f32) -> Pt {
    let d = d.clamp(0.0, r.length());
    let j = r.dist.partition_point(|x| *x < d).clamp(1, r.pts.len() - 1);
    r.pts[j - 1].lerp(r.pts[j], ((d - r.dist[j - 1]) / (r.dist[j] - r.dist[j - 1]).max(0.01)).clamp(0.0, 1.0))
}

/// Of several turns within a few metres the sharpest is the one to announce. With each of them comes how far along it is: the
/// points of a track are too far apart to tell.
fn tidy(cues: Vec<(f32, Cue)>) -> Vec<Cue> {
    let sharp = |t: Turn| match t {
        Turn::Straight => 0,
        Turn::SlightLeft | Turn::SlightRight => 1,
        Turn::Left | Turn::Right => 2,
        _ => 3,
    };
    let mut out: Vec<Cue> = Vec::new();
    let (mut road, mut last) = (String::new(), f32::MIN);
    for (along, c) in cues {
        // The same road goes on, just not quite straight.
        if sharp(c.turn) < 2 && !c.road.is_empty() && c.road == road {
            continue;
        }
        road.clone_from(&c.road);
        match out.last_mut() {
            Some(l) if along - last < 14.0 => {
                if sharp(c.turn) > sharp(l.turn) {
                    let road = if c.road.is_empty() { core::mem::take(&mut l.road) } else { c.road };
                    (*l, last) = (Cue { road, ..c }, along);
                } else if !c.road.is_empty() {
                    l.road = c.road;
                }
            }
            _ => {
                out.push(c);
                last = along;
            }
        }
    }
    out
}

fn world(t: (u32, u32), p: (i16, i16)) -> Pt {
    Pt::new(t.0 as i32 * SIZE + p.0 as i32 * UNIT, t.1 as i32 * SIZE + p.1 as i32 * UNIT)
}
fn world_f(t: (u32, u32), p: (f32, f32)) -> Pt {
    Pt::new(t.0 as i32 * SIZE + (p.0 * UNIT as f32) as i32, t.1 as i32 * SIZE + (p.1 * UNIT as f32) as i32)
}

/// The piece of a line in which `m` metres are reached, and how far into it.
pub(crate) fn split(l: &[Pt], m: f32, k: f32) -> (usize, f32) {
    let mut left = m;
    for i in 0..l.len() - 1 {
        let d = l[i].units_to(l[i + 1]) * k;
        if left <= d || i + 2 == l.len() {
            return (i, (left / d.max(0.01)).clamp(0.0, 1.0));
        }
        left -= d;
    }
    (0, 0.0)
}
fn along(l: &[Pt], m: f32, k: f32) -> Pt {
    let (i, t) = split(l, m, k);
    l[i].lerp(l[i + 1], t)
}
/// The part of a line between two distances from its start.
pub(crate) fn part(l: &[Pt], from: f32, to: f32, k: f32) -> Vec<Pt> {
    let ((i, _), (j, _)) = (split(l, from, k), split(l, to, k));
    let mut out = vec![along(l, from, k)];
    out.extend_from_slice(&l[i + 1..=j.max(i)]);
    out.push(along(l, to, k));
    out.dedup();
    out
}

#[derive(PartialEq)]
pub(crate) struct Metres(pub f32);
impl Eq for Metres {}
impl PartialOrd for Metres {
    fn partial_cmp(&self, o: &Self) -> Option<Ordering> {
        Some(self.cmp(o))
    }
}
impl Ord for Metres {
    fn cmp(&self, o: &Self) -> Ordering {
        self.0.total_cmp(&o.0)
    }
}

pub(crate) fn tile_at(p: Pt) -> (u32, u32) {
    ((p.x.max(0) / SIZE) as u32, (p.y.max(0) / SIZE) as u32)
}

/// Finds a way for the rider. It can take some seconds on the unit.
/// `room` tells how much memory it may take; it makes do with fewer roads rather than take more.
pub fn find(maps: &Atlas, who: Rider, goal: &Goal, room: Room) -> Result<Route, String> {
    find_and_tell(maps, who, goal, room, &mut Effort::default())
}
/// The same, and what it took.
pub fn find_and_tell(maps: &Atlas, who: Rider, goal: &Goal, room: Room, effort: &mut Effort) -> Result<Route, String> {
    find_while_wanted(maps, who, goal, room, effort, Default::default())
}

/// As above, checking between tiles whether the rider still wants the answer.
pub fn find_while_wanted(maps: &Atlas, who: Rider, goal: &Goal, room: Room, effort: &mut Effort, ticket: crate::net::WayTicket) -> Result<Route, String> {
    let _claim = memory::claim(User::Way, memory::FOR_A_WAY);
    effort.room = room();
    effort.took = [0; 3];
    effort.missing = None;
    let mut shelf = Shelf::new(maps, room);
    shelf.ticket = ticket;
    let found = seek(&mut shelf, who, goal, effort);
    let (Goal::Rejoin { ahead, skip, start }, Err(why)) = (goal, &found) else { return found };
    // At the edge of a map it is told as a gap in it.
    if why != LOST && why != crate::sketch::GAP || *skip > 0.0 {
        return found;
    }
    // A way ends on a route at a crossing. On a mountain road there may be none for as long as it could be joined: then it
    // goes to its start, or to the nearest place on it.
    let near = ahead.iter().min_by(|a, b| a.0.units_to(who.at).total_cmp(&b.0.units_to(who.at)));
    match if *start { ahead.first() } else { near } {
        Some(p) => seek(&mut shelf, who, &Goal::To(p.0), effort),
        None => found,
    }
}
fn seek(shelf: &mut Shelf, who: Rider, goal: &Goal, effort: &mut Effort) -> Result<Route, String> {
    let to = match goal {
        Goal::To(p) => *p,
        Goal::Rejoin { ahead, .. } => ahead.iter().min_by(|a, b| a.0.units_to(who.at).total_cmp(&b.0.units_to(who.at))).ok_or("There is no route")?.0,
    };
    let km = who.at.units_to(to) * who.at.metres_per_unit() / 1000.0;
    if km.is_nan() || km > FARTHEST_KM {
        return Err(format!("{km:.0} km is too far to find a way"));
    }
    let eager = effort.eager.unwrap_or(1.2 + ((km - 5.0) / 75.0).clamp(0.0, 0.3));
    let clock = effort.clock.unwrap_or(|| 0);
    let mut t = clock();
    let mut step = |e: &mut Effort, i: usize| {
        let now = clock();
        e.took[i] = e.took[i].wrapping_add(now.wrapping_sub(t));
        t = now;
    };
    let plan = Plan { all: 1.5, proper: f32::MAX, eager };
    let told = effort.hurried;
    let (mut best, mut closed, mut last): (Option<(f32, Lead)>, _, _) = (None, vec![], vec![]);
    while matches!(goal, Goal::To(_)) && km > effort.rough && effort.off < 4 {
        // Compare with the original estimate, before penalising unused roads on the overview.
        let widen = !effort.hurried && best.as_ref().is_none_or(|b| b.0 > effort.first_cost * 1.10);
        let Some(w) = rough(shelf, who, to, &closed, &last, widen, effort) else { break };
        effort.end = None;
        let lead = Sketch::way(shelf, who, goal, to, Plan { eager: effort.eager.unwrap_or(1.1), ..plan }, Some(&w), vec![], effort);
        // The overview does not know everything that is closed to bicycles. The next one leads around that: when there is no
        // way along this one, and once when it is clearly longer than it looked.
        let before = closed.len();
        if let Ok(l) = lead {
            let again = best.is_none() && !effort.hurried && effort.cost > effort.first_cost * 1.03;
            if again {
                closed.extend(w.unused(&l));
            }
            if best.as_ref().is_none_or(|b| effort.cost < b.0) {
                best = Some((effort.cost, l));
            }
        } else if w.line == last {
            break;
        } else if let (None, Some(i)) = (&best, effort.end) {
            let far = |j: usize| w.line[j].units_to(w.line[i]) * who.at.metres_per_unit() < 2500.0;
            closed.extend((i.saturating_sub(1)..w.line.len() - 1).take_while(|j| far(*j)).map(|j| (w.line[j], w.line[j + 1])));
        }
        if closed.len() == before {
            break;
        }
        effort.off += 1;
        last = w.line;
    }
    let lead = match best {
        Some((cost, l)) => {
            effort.cost = cost;
            Ok(l)
        }
        // Everything counts, as for a short way. It may hurry too, whatever became of those along the overview.
        None => {
            effort.hurried = told;
            Sketch::way(shelf, who, goal, to, plan, None, vec![], effort)
        }
    };
    effort.tiles = shelf.visited;
    step(effort, 0);
    // The roads of a map may end before the map does, and then it looks as if there were none.
    let maps = shelf.maps;
    let boundary = shelf.gap;
    let missing = || {
        (0..=32).map(|i| who.at.lerp(to, i as f32 / 32.0)).find(|p| !maps.covers(*p))
            .or_else(|| boundary.map(|g| g.1)).map(crate::online::square_at)
    };
    let lead = lead.map_err(|e| {
        if matches!(goal, Goal::To(_)) && matches!(e, LOST | crate::sketch::GAP | crate::sketch::NO_MAP) {
            effort.missing = missing();
            if e == LOST && effort.missing.is_some() {
                return crate::sketch::GAP;
            }
        }
        e
    })?;
    let Traced { mut pts, mix, joints } = lead.trace(shelf, who.taste)?;
    step(effort, 1);
    let joints = joints.map(|j| tidied(&mut pts, j));
    pts.dedup();
    if pts.len() < 2 {
        return Err(THERE.into());
    }
    let r = Route::from_search(pts).map_err(|_| TOO_LITTLE)?;
    if matches!(goal, Goal::To(_)) && r.length() < 15.0 {
        return Err(THERE.into());
    }
    let cues = match joints {
        _ if effort.plain => vec![],
        // Everything around is known, and which roads the way takes.
        Some(j) => {
            let mut cues = Vec::new();
            for (i, j) in j.into_iter().filter(|j| j.0 > 0 && j.0 + 1 < r.pts.len()) {
                cues.extend(match j {
                    Joint::Known(t, n, a, b) => shelf.get(t, Need::All)?.and_then(|roads| roads.cue_at(n, &r, i, true, Some((a, b)))),
                    Joint::Seam => cue_between(shelf, &r, i)?,
                });
            }
            let mut cues = tidy(cues.into_iter().map(|c| (r.dist[c.point as usize], c)).collect());
            cues.push(Cue { point: r.pts.len() as u32 - 1, turn: Turn::Arrive, exit: 0, road: String::new() });
            cues
        }
        // A long one gets them bit by bit.
        None => cues_while_wanted(maps, &r, shelf.room, &shelf.ticket).ok_or(TOO_LITTLE)?,
    };
    step(effort, 2);
    // A long mountain road can be perfectly normal. Warn only with evidence of a map gap.
    if matches!(goal, Goal::To(_)) && km >= 5.0 && r.length() > 2500.0 * km {
        effort.missing = missing();
    }
    let coverage_limited = effort.missing.is_some();
    Ok(Route { cues, mix, coverage_limited, ..r })
}

/// The tiles along which a long way leads, by the roads of the overview: with those the best of all ways is soon found, while
/// between mountains the straight line to the goal says little. `None` if there is none that way.
fn rough(shelf: &mut Shelf, who: Rider, to: Pt, closed: &[(Pt, Pt)], last: &[Pt], widen: bool, effort: &mut Effort) -> Option<Corridor> {
    let small = |p: Pt| Pt::new(p.x >> ROUGH, p.y >> ROUGH);
    // The tile of a place in the small world, and those around it.
    let around = |p: Pt, wide: i32| {
        let (x, y) = ((p.x << ROUGH) / SIZE, (p.y << ROUGH) / SIZE);
        (-wide..=wide).flat_map(move |i| (-wide..=wide).map(move |j| ((x + i) as u32, (y + j) as u32)))
    };
    let mut s = Shelf::rough(shelf.maps, shelf.room);
    s.ticket = shelf.ticket.clone();
    s.gap = shelf.gap;
    let who = Rider { at: small(who.at), course: None, ..who };
    let closed: Vec<_> = closed.iter().map(|c| (small(c.0), small(c.1))).collect();
    let mut look = |larger: bool| {
        let mut e = Effort::default();
        s.larger = larger;
        let plan = Plan { all: 0.0, proper: if larger { 1.0 } else { f32::MAX }, eager: 1.05 };
        let lead = Sketch::way(&mut s, who, &Goal::To(small(to)), small(to), plan, None, closed.clone(), &mut e);
        effort.first_cost = e.cost;
        lead?.trace(&mut s, who.taste)
    };
    // If there is not enough memory for all of its roads, the larger ones may do, except around both ends.
    let traced = look(false).or_else(|e| if e == TOO_LITTLE { look(true) } else { Err(e) });
    shelf.gap = s.gap;
    effort.first += s.visited;
    let pts = traced.ok()?.pts;
    let line: Vec<_> = pts.iter().map(|p| Pt::new(p.x << ROUGH, p.y << ROUGH)).collect();
    // The overview may only know one way. If it was blocked or expensive,
    // look one tile farther to either side for a connection the overview missed.
    let wide = match (line == last, widen) {
        (true, false) => return None,
        (true, true) => effort.wide as i32 + 1,
        _ => effort.wide as i32,
    };
    // Around both ends small roads lead to it, not always straight, and the first one of the overview may be far away.
    let ends = [(who.at, pts.first()?), (small(to), pts.last()?)];
    let far = |p: Pt, q: &Pt| (p.units_to(*q) * (1 << ROUGH) as f32 / SIZE as f32) as i32;
    let mut tiles: BTreeSet<(u32, u32)> = ends.into_iter().flat_map(|(p, q)| around(p, wide + 2 + far(p, q))).collect();
    for w in pts.windows(2) {
        // In steps of half a tile.
        let n = (w[0].units_to(w[1]) * (2 << ROUGH) as f32 / SIZE as f32) as i32 + 1;
        (0..=n).for_each(|i| tiles.extend(around(w[0].lerp(w[1], i as f32 / n as f32), wide)));
    }
    Some(Corridor { tiles, line })
}

/// Takes out points that are there twice, and moves the junctions accordingly.
fn tidied(pts: &mut Vec<Pt>, joints: Vec<(usize, Joint)>) -> Vec<(usize, Joint)> {
    let mut joints = joints;
    let (mut to, mut next) = (0, 0);
    for i in 0..pts.len() {
        if i > 0 && pts[i] != pts[to - 1] || i == 0 {
            pts[to] = pts[i];
            to += 1;
        }
        while next < joints.len() && joints[next].0 == i {
            joints[next].0 = to - 1;
            next += 1;
        }
    }
    pts.truncate(to);
    joints
}

/// What the rider has to be told where the way goes from one tile into the next, with the roads of both around there.
fn cue_between(shelf: &Shelf, r: &Route, i: usize) -> Result<Option<Cue>, &'static str> {
    let at = |d: f32| r.dist.partition_point(|x| *x < d);
    let (from, to) = (at(r.dist[i] - 60.0).saturating_sub(1), at(r.dist[i] + 60.0).min(r.pts.len() - 1));
    let mut roads = Roads::default();
    for t in crate::sketch::tiles_of(r.pts[i]) {
        if let Some(b) = shelf.maps.tile(ZOOM, t.0, t.1) {
            roads.add(t, Tile::decode_roads(&b), Need::All, Some(&Beside::new(t, &r.pts[from..=to]))).ok_or(TOO_LITTLE)?;
        }
    }
    roads.link().ok_or(TOO_LITTLE)?;
    let n = roads.nodes_at(r.pts[i]).find(|n| roads.arms(*n).len() > 2);
    Ok(n.and_then(|n| roads.cue_at(n, r, i, true, None)))
}

/// So much of a track is looked at together, wherever it goes: many rounds in one town would need too much memory.
const PART_M: f32 = 8_000.0;
/// So many metres are looked at twice, where one part ends and the next one begins.
const AGAIN_M: f32 = 120.0;
/// Works out the turns of a route that has none, as when it comes from a GPX file. `None` if there is no map of
/// any of it, or no memory for it: half of the turns would be worse than none.
pub fn cues(maps: &Atlas, r: &Route, room: Room) -> Option<Vec<Cue>> {
    cues_while_wanted(maps, r, room, &Default::default())
}

fn cues_while_wanted(maps: &Atlas, r: &Route, room: Room, ticket: &crate::net::WayTicket) -> Option<Vec<Cue>> {
    let end = r.pts.len().saturating_sub(1);
    let mut out: Vec<(f32, Cue)> = Vec::new();
    let mut any = false;
    // Everything up to here is done.
    let (mut done, mut from) = (0.0f32, 0);
    while from < end {
        // This tile and the next few, as a junction may lie between two.
        let mut tiles = vec![tile_at(r.pts[from])];
        let mut to = from;
        while to < end && r.dist[to + 1] - r.dist[from] <= PART_M {
            let t = tile_at(r.pts[to + 1]);
            if !tiles.contains(&t) {
                if tiles.len() == TOGETHER {
                    break;
                }
                tiles.push(t);
            }
            to += 1;
        }
        // At least one step, wherever the points are.
        let to = to.max(from + 1);
        let mut roads = Roads::default();
        for &t in &tiles {
            if !ticket.wanted() || room() <= SPARE {
                return None;
            }
            if let Some(b) = maps.tile(ZOOM, t.0, t.1) {
                any = true;
                roads.add(t, Tile::decode_roads(&b), Need::All, Some(&Beside::new(t, &r.pts[from..=to])))?;
            }
        }
        roads.link()?;
        // Near the end of this part, the roads beyond may be missing: that is for the next one, which begins a little earlier.
        let until = if to == end { f32::MAX } else { (r.dist[to] - AGAIN_M).max(r.dist[from]) };
        for (along, mut c) in roads.told(r, r.dist[from], r.dist[to])? {
            if along >= done && along < until && end > 1 {
                c.point = c.point.max(out.last().map_or(0, |l| l.1.point));
                push(&mut out, (along, c))?;
            }
        }
        done = until;
        from = if to == end { end } else { r.dist.partition_point(|d| *d < until - AGAIN_M).clamp(from + 1, to) };
    }
    if !any {
        return None;
    }
    let mut out = tidy(out);
    out.push(Cue { point: end as u32, turn: Turn::Arrive, exit: 0, road: String::new() });
    Some(out)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::build::{map_head, map_head_len, Grid, TileOut};
    use crate::geo::Rect;
    use crate::map::Map;
    use core::sync::atomic::{AtomicUsize, Ordering::Relaxed};

    pub(crate) type Road<'a> = (Class, u8, &'a str, &'a [(i32, i32)]);
    const T: (u32, u32) = (8500, 5800);

    /// A map of 2 x 1 fine tiles with these roads, given in tile units from the left tile's corner.
    pub(crate) fn town(roads: &[Road]) -> Vec<u8> {
        town_in(Rect { x0: 0, y0: 0, x1: 1 << 30, y1: 1 << 30 }, roads)
    }
    fn town_in(bounds: Rect, roads: &[Road]) -> Vec<u8> {
        let g = Grid { zoom: ZOOM, x0: T.0, y0: T.1, cols: 2, rows: 1 };
        let head = map_head_len(&[Grid { ..g }]);
        let (mut entries, mut body) = (vec![], vec![]);
        for x in 0..2 {
            let mut t = TileOut::default();
            for (c, f, n, p) in roads {
                let q: Vec<(i32, i32)> = p.iter().map(|p| (p.0 - x * 4096, p.1)).collect();
                if q.iter().any(|p| (-200..4300).contains(&p.0)) {
                    t.line(*c, *f, n, "", &q);
                }
            }
            let b = t.finish().unwrap();
            entries.push(((head + body.len()) as u32, b.len() as u32));
            body.extend(b);
        }
        let mut m = map_head(bounds, 0, &[g], &entries);
        m.extend(body);
        m
    }
    pub(crate) fn at(x: i32, y: i32) -> Pt {
        world(T, (0, 0)).lerp(world(T, (0, 0)), 0.0).lerp(Pt::new(T.0 as i32 * SIZE + x * UNIT, T.1 as i32 * SIZE + y * UNIT), 1.0)
    }
    fn go(m: &[u8], from: (i32, i32), course: Option<f32>, goal: Goal) -> Result<Route, String> {
        find(&Atlas::new(vec![Map::open(m).unwrap()]), Rider { at: at(from.0, from.1), course, taste: Taste::default() }, &goal, || usize::MAX)
    }
    fn turns(r: &Route) -> Vec<(Turn, &str)> {
        r.cues.iter().map(|c| (c.turn, c.road.as_str())).collect()
    }

    #[test]
    fn nothing_is_dearer_on_the_direct_way() {
        for c in [Class::Path, Class::Track, Class::Service, Class::Cycleway, Class::Minor, Class::Tertiary, Class::Secondary, Class::Primary, Class::Trunk, Class::Motorway] {
            for (flags, paved) in [(0, false), (flag::UNPAVED, false), (0, true), (flag::UNPAVED, true)] {
                let w = Lean::ALL.map(|lean| weight(c, flags, Taste { lean, paved }));
                assert!(w[2] <= w[0] && w[2] <= w[1], "{c:?}: {w:?}");
                assert!(w.iter().all(|w| *w >= 1.0), "{c:?}: {w:?}");
            }
        }
    }
    #[test]
    fn a_road_that_is_met_just_at_its_bend() {
        // The side streets end on the bends of the main road: at the end of one piece and the start of the next.
        let main = [(100, 2000), (1000, 2000), (1000, 2600), (1800, 2600), (1800, 2000), (3000, 2000)];
        let mut roads: Vec<Road> = vec![(Class::Tertiary, 0, "Main", &main)];
        let sides = [[(1000, 2000), (700, 900)], [(1000, 2600), (600, 3500)], [(1800, 2600), (2300, 3500)], [(1800, 2003), (1500, 1000)]];
        sides.iter().for_each(|l| roads.push((Class::Minor, 0, "Side", l)));
        let r = go(&town(&roads), (200, 2000), None, Goal::To(at(2800, 2000))).unwrap();
        let k = at(0, 0).metres_per_unit() * UNIT as f32;
        assert!((r.length() - (800 + 600 + 800 + 600 + 1000) as f32 * k).abs() < 30.0 * k, "{} m", r.length());
        for l in &sides {
            assert!(go(&town(&roads), l[1], None, Goal::To(at(200, 2000))).is_ok());
        }
    }

    #[test]
    fn it_makes_do_with_the_memory_there_is() {
        let m = town(&[(Class::Tertiary, 0, "Main", &[(100, 2000), (6000, 2000)]), (Class::Minor, 0, "Side", &[(1000, 1998), (1000, 500)])]);
        let maps = Atlas::new(vec![Map::open(&m).unwrap()]);
        let who = Rider { at: at(200, 2004), course: None, taste: Taste::default() };
        for (room, want) in [((|| 0) as Room, false), (|| SPARE, false), (|| SPARE + 20_000, true)] {
            let r = find(&maps, who, &Goal::To(at(5000, 2000)), room);
            assert!(r.is_ok() == want && (want || r == Err(TOO_LITTLE.into())), "{r:?}");
            assert_eq!(cues(&maps, &Route::new("".into(), vec![at(200, 2000), at(1000, 2000), at(1000, 600)], vec![], vec![]), room).is_some(), want);
        }
        assert_eq!(find(&maps, who, &Goal::To(Pt::new(0, 0)), || usize::MAX).unwrap_err().split_once(' ').unwrap().1, "km is too far to find a way");
    }

    #[test]
    fn turns_at_junctions_that_are_only_drawn() {
        // A main road, a side road ending on the middle of it, and a crossing street with no common point.
        let m = town(&[
            (Class::Tertiary, 0, "Main", &[(100, 2000), (3000, 2003), (6000, 2000)]),
            (Class::Minor, 0, "Side", &[(1000, 1998), (1000, 500)]),
            (Class::Minor, 0, "Cross", &[(4600, 500), (4600, 3500)]),
        ]);
        let r = go(&m, (200, 2004), None, Goal::To(at(1000, 700))).unwrap();
        assert_eq!(turns(&r), [(Turn::Left, "Side"), (Turn::Arrive, "")]);
        // Over the border between two tiles.
        let r = go(&m, (1000, 600), None, Goal::To(at(4600, 3300))).unwrap();
        assert_eq!(turns(&r), [(Turn::Left, "Main"), (Turn::Right, "Cross"), (Turn::Arrive, "")]);
        let k = at(0, 0).metres_per_unit() * UNIT as f32;
        assert!((r.length() - (1400.0 + 3600.0 + 1300.0) * k).abs() < 10.0, "{}", r.length() / k);
        assert!(r.pts.windows(2).all(|w| w[0] != w[1]));
        // To the very place where one is, or nearly: there is no way to show.
        for to in [(200, 2004), (201, 1990), (215, 2000)] {
            assert_eq!(go(&m, (200, 2004), None, Goal::To(at(to.0, to.1))).unwrap_err(), "You are there already");
        }
        // Whatever is asked for at the edges of the world is refused or answered, but harms nothing.
        for p in [Pt::new(0, 0), Pt::new(crate::geo::WORLD - 1, crate::geo::WORLD - 1), Pt::new(0, crate::geo::WORLD - 1)] {
            let maps = Atlas::new(vec![Map::open(&m).unwrap()]);
            assert!(find(&maps, Rider { at: p, course: None, taste: Taste { paved: true, ..Taste::default() } }, &Goal::To(p), || usize::MAX).is_err());
            assert!(find(&maps, Rider { at: p, course: None, taste: Taste { paved: true, ..Taste::default() } }, &Goal::To(at(200, 2004)), || usize::MAX).is_err());
        }
    }

    fn shortcut(flags: u8) -> Vec<u8> {
        town(&[
            (Class::Secondary, 0, "", &[(200, 2000), (1800, 2000)]),
            (Class::Secondary, flags, "", &[(2200, 2000), (1800, 2000)]),
            (Class::Secondary, 0, "", &[(2200, 2000), (3900, 2000)]),
            (Class::Secondary, 0, "", &[(1800, 2000), (1800, 400), (2200, 400), (2200, 2000)]),
        ])
    }

    #[test]
    fn one_way_does_not_allow_a_shortcut_against_the_arrows() {
        let m = shortcut(flag::ONEWAY);
        let with = go(&m, (3700, 2000), None, Goal::To(at(400, 2000))).unwrap();
        assert!(!with.pts.contains(&at(1800, 400)));
        let against = go(&m, (400, 2000), None, Goal::To(at(3700, 2000))).unwrap();
        assert!(against.pts.contains(&at(1800, 400)), "missed the only permitted way around");
    }

    #[test]
    fn two_points_on_a_one_way_road_without_a_detour() {
        let m = town(&[(Class::Secondary, flag::ONEWAY, "", &[(2200, 2000), (1800, 2000)])]);
        assert!(go(&m, (2150, 2000), None, Goal::To(at(1850, 2000))).is_ok());
        assert!(go(&m, (1850, 2000), None, Goal::To(at(2150, 2000))).is_err());
    }

    #[test]
    fn the_closure_begins_partway_along_the_first_road() {
        let road: Road = (Class::Secondary, 0, "", &[(100, 2000), (3700, 2000)]);
        let bypass: Road = (Class::Secondary, 0, "", &[(100, 2000), (100, 450), (3700, 450), (3700, 2000)]);
        let (a, b) = (at(700, 2000), at(3700, 2000));
        let length = a.units_to(b) * a.metres_per_unit();
        let ahead = (0..=libm::ceilf(length / 12.0) as u32).map(|i| {
            let d = (i as f32 * 12.0).min(length);
            (a.lerp(b, d / length), d)
        }).collect();
        let goal = Goal::Rejoin { ahead, skip: 600.0, start: false };
        let r = go(&town(&[road, bypass]), (700, 2000), None, goal.clone()).unwrap();
        assert!(r.pts.contains(&at(100, 450)), "the route enters the closed stretch");
        assert!(go(&town(&[road]), (700, 2000), None, goal).is_err());
    }

    #[test]
    fn crossing_levels_stay_apart_when_clipped_at_the_border() {
        for x in [2100, 4096] {
            for level in [0, flag::BRIDGE, flag::TUNNEL] {
                let m = town(&[
                    (Class::Secondary, 0, "", &[(x - 1700, 2000), (x + 1700, 2000)]),
                    (Class::Secondary, level, "", &[(x - 1700, 300), (x + 1700, 3700)]),
                ]);
                let r = go(&m, (x - 1600, 2000), None, Goal::To(at(x + 1600, 3600)));
                assert_eq!(r.is_ok(), level == 0, "x={x}, level={level}");
            }
        }
    }

    #[test]
    fn a_bridge_can_continue_across_a_border_or_begin_there() {
        for level in [flag::BRIDGE, flag::TUNNEL] {
            for x in [2200, 4096] {
                let m = town(&[
                    (Class::Secondary, 0, "", &[(300, 2000), (x, 2000)]),
                    (Class::Secondary, level, "", &[(x, 2000), (6000, 2000)]),
                    (Class::Secondary, 0, "", &[(6000, 2000), (7700, 2000)]),
                ]);
                for (from, to) in [(400, 7600), (7600, 400)] {
                    let r = go(&m, (from, 2000), None, Goal::To(at(to, 2000))).unwrap();
                    assert!(r.pts.contains(&at(6000, 2000)));
                }
            }
        }
    }

    #[test]
    fn a_crossing_is_not_a_closed_stretch() {
        let closed = [(at(900, 2000), at(3000, 2000))];
        let k = at(900, 2000).metres_per_unit();
        let blocked = |a, b| overlaps([a, b].into_iter(), &closed, k);
        assert!(blocked(at(3000, 2000), at(100, 2000)));
        assert!(!blocked(at(900, 2000), at(100, 2000)));
        assert!(!blocked(at(1800, 400), at(1800, 3700)));
    }

    #[test]
    fn preferring_pavement_still_allows_an_unpaved_link() {
        let route = |m: &[u8], paved| {
            let maps = Atlas::new(vec![Map::open(m).unwrap()]);
            let who = Rider { at: at(400, 2000), course: None, taste: Taste { paved, ..Taste::default() } };
            find(&maps, who, &Goal::To(at(3700, 2000)), || usize::MAX).unwrap()
        };
        let rough: Road = (Class::Secondary, flag::UNPAVED, "", &[(200, 2000), (3900, 2000)]);
        // No other connection, and then one with a very long detour.
        assert!(route(&town(&[rough]), true).mix[4] > 0.0);
        assert!(route(&shortcut(flag::UNPAVED), true).mix[4] > 0.0);
        // A reasonable paved alternative still wins when the preference is on.
        let m = town(&[rough, (Class::Secondary, 0, "", &[(200, 2000), (200, 500), (3900, 500), (3900, 2000)])]);
        let (a, b) = (at(200, 2000), at(3900, 2000));
        for paved in [false, true] {
            let maps = Atlas::new(vec![Map::open(&m).unwrap()]);
            let who = Rider { at: a, course: None, taste: Taste { paved, ..Taste::default() } };
            let r = find(&maps, who, &Goal::To(b), || usize::MAX).unwrap();
            assert_eq!(r.mix[4] == 0.0, paved);
        }
    }

    #[test]
    fn bridges_are_not_crossings_and_one_way_streets_count() {
        let m = town(&[
            (Class::Minor, 0, "Low", &[(100, 2000), (3900, 2000)]),
            (Class::Minor, flag::BRIDGE, "High", &[(2000, 1800), (2000, 2200)]),
            (Class::Minor, 0, "High", &[(2000, 1800), (2000, 200)]),
            (Class::Minor, 0, "High", &[(2000, 2200), (2000, 3900)]),
            (Class::Minor, 0, "Ramp", &[(3000, 2000), (2000, 1000)]),
        ]);
        let r = go(&m, (300, 2000), None, Goal::To(at(2000, 3000))).unwrap();
        assert_eq!(turns(&r), [(Turn::SharpLeft, "Ramp"), (Turn::SlightLeft, "High"), (Turn::Arrive, "")].map(|(t, n)| (if t == Turn::SlightLeft { Turn::SharpLeft } else { t }, n)), "over the ramp, not down from the bridge");
        let m = town(&[
            (Class::Minor, flag::ONEWAY, "Up", &[(1000, 3000), (1000, 1000)]),
            (Class::Minor, 0, "Round", &[(1000, 3000), (2000, 3000), (2000, 1000), (1000, 1000)]),
        ]);
        let up = go(&m, (1000, 2900), None, Goal::To(at(1000, 1100))).unwrap();
        let down = go(&m, (1200, 1000), None, Goal::To(at(1200, 3000))).unwrap();
        assert!(up.length() < 2000.0 * 0.5 && down.length() > 1.5 * up.length(), "{} {}", up.length(), down.length());
    }

    #[test]
    fn back_to_the_route_ahead_rather_than_behind() {
        // The route goes along the top; the rider missed it and is on the parallel road below.
        let m = town(&[
            (Class::Minor, 0, "Top", &[(100, 1000), (6000, 1000)]),
            (Class::Minor, 0, "Bottom", &[(1000, 1000), (1000, 1600), (6000, 1600)]),
            (Class::Minor, 0, "Link", &[(2600, 1000), (2600, 1600)]),
            (Class::Minor, 0, "Late", &[(4400, 1000), (4400, 1600)]),
        ]);
        let k = at(0, 0).metres_per_unit() * UNIT as f32;
        let ahead: Vec<(Pt, f32)> = (0..200).map(|i| (at(1000 + i * 24, 1000), i as f32 * 24.0 * k)).collect();
        let r = go(&m, (1500, 1600), Some(90.0), Goal::Rejoin { ahead: ahead.clone(), skip: 0.0, start: false }).unwrap();
        assert_eq!(turns(&r), [(Turn::Left, "Link"), (Turn::Arrive, "")]);
        // The road above is closed as far as the second link.
        let r = go(&m, (1500, 1600), Some(90.0), Goal::Rejoin { ahead, skip: 2500.0 * k, start: false }).unwrap();
        assert_eq!(turns(&r), [(Turn::Left, "Late"), (Turn::Arrive, "")]);
        assert!(go(&m, (1500, 1600), None, Goal::To(at(1500, 3800))).is_err(), "no road there");
        assert!(go(&m, (1500, 1600), None, Goal::To(Pt::from_lat_lon(0.0, 0.0))).is_err(), "too far");
    }

    #[test]
    fn to_a_route_that_begins_far_from_any_crossing() {
        let m = town(&[(Class::Secondary, 0, "Pass", &[(200, 2000), (4000, 2000)]), (Class::Minor, 0, "Side", &[(200, 2000), (200, 3000)])]);
        let k = at(0, 0).metres_per_unit() * UNIT as f32;
        // It begins on the pass road, and as much of it as counts has no crossing.
        let ahead: Vec<(Pt, f32)> = (0..80).map(|i| (at(1500 + i * 20, 2000), i as f32 * 20.0 * k)).collect();
        let r = go(&m, (200, 2900), None, Goal::Rejoin { ahead: ahead.clone(), skip: 0.0, start: true }).unwrap();
        assert!((r.length() - 2200.0 * k).abs() < 10.0, "{}", r.length() / k);
        // The same where another road leads off the map: that is not what is in the way.
        let (a, b) = (world(T, (0, 0)), world((T.0 + 2, T.1 + 1), (-1, -1)));
        let edge = town_in(Rect { x0: a.x, y0: a.y, x1: b.x, y1: b.y }, &[(Class::Secondary, 0, "Pass", &[(200, 2000), (4000, 2000)]), (Class::Minor, 0, "Side", &[(200, 2000), (200, 3000)]), (Class::Minor, 0, "Away", &[(200, 3000), (200, 4200)])]);
        let r = go(&edge, (200, 2900), None, Goal::Rejoin { ahead: ahead.clone(), skip: 0.0, start: true }).unwrap();
        assert!((r.length() - 2200.0 * k).abs() < 10.0, "{}", r.length() / k);
        // Closed in front, there is nothing to be done.
        assert!(go(&m, (200, 2900), None, Goal::Rejoin { ahead, skip: 500.0 * k, start: false }).is_err());
    }

    #[test]
    fn a_piece_that_leads_nowhere_is_not_where_one_is() {
        // Next to both ends lies a short path without a connection, nearer than the road.
        let m = town(&[
            (Class::Minor, 0, "Road", &[(200, 2000), (3800, 2000)]),
            (Class::Minor, 0, "", &[(380, 1900), (460, 1900)]),
            (Class::Minor, 0, "", &[(3400, 2080), (3480, 2080)]),
        ]);
        let r = go(&m, (420, 1910), None, Goal::To(at(3440, 2075))).unwrap();
        let k = at(0, 0).metres_per_unit() * UNIT as f32;
        assert!((r.length() - 3020.0 * k).abs() < 10.0, "{}", r.length() / k);
        let r = go(&m, (420, 1910), None, Goal::Rejoin { ahead: vec![(at(200, 2000), 0.0), (at(3800, 2000), 900.0)], skip: 0.0, start: false });
        assert!(r.is_ok(), "{r:?}");
        let apart = town(&[(Class::Minor, 0, "", &[(200, 500), (900, 500)]), (Class::Minor, 0, "", &[(3000, 3500), (3800, 3500)])]);
        assert_eq!(go(&apart, (500, 500), None, Goal::To(at(3400, 3500))), Err("No road on the map leads there".into()));
        // Over there the road goes on where the map ends.
        let (a, b) = (world(T, (0, 0)), world((T.0 + 2, T.1 + 1), (-1, -1)));
        let m = town_in(Rect { x0: a.x, y0: a.y, x1: b.x, y1: b.y }, &[(Class::Minor, 0, "", &[(200, 500), (3000, 500)]), (Class::Minor, 0, "", &[(7000, 3500), (8300, 3500)])]);
        assert_eq!(go(&m, (500, 500), None, Goal::To(at(7500, 3500))), Err("There is no map for a part of the way".into()));
    }

    #[test]
    fn a_hairpin_is_no_turn_but_leaving_the_main_road_is() {
        // The pass road doubles back at (3000, 2000), where a path and a farm road leave it; later a street goes
        // straight on where the pass road turns right.
        let m = town(&[
            (Class::Secondary, 0, "Pass", &[(200, 2000), (2960, 2000), (3000, 2010), (3010, 2040), (2990, 2070), (1000, 2300), (1000, 3500)]),
            (Class::Service, 0, "", &[(3005, 2020), (3900, 2000)]),
            (Class::Path, 0, "", &[(3010, 2040), (3500, 2700)]),
            (Class::Minor, 0, "Village", &[(1000, 2300), (300, 2380)]),
            (Class::Secondary, flag::LABEL, "Pass", &[(200, 2000), (2960, 2000), (3000, 2010), (3010, 2040), (2990, 2070), (1000, 2300), (1000, 3500)]),
        ]);
        let line = |p: &[(i32, i32)]| -> Vec<Pt> { p.windows(2).flat_map(|w| (0..20).map(move |i| at(w[0].0 + (w[1].0 - w[0].0) * i / 20, w[0].1 + (w[1].1 - w[0].1) * i / 20))).collect() };
        let atlas = Atlas::new(vec![Map::open(&m).unwrap()]);
        let up = Route::new("t".into(), line(&[(300, 2000), (2960, 2000), (3000, 2010), (3010, 2040), (2990, 2070), (1000, 2300), (1000, 3400)]), vec![], vec![]);
        assert_eq!(turns(&Route { cues: cues(&atlas, &up, || usize::MAX).unwrap(), ..up }), [(Turn::Left, "Pass"), (Turn::Arrive, "")], "only where a street goes straight on");
        let r = go(&m, (300, 2004), Some(90.0), Goal::To(at(1000, 3400))).unwrap();
        assert_eq!(turns(&r), [(Turn::Left, "Pass"), (Turn::Arrive, "")]);
    }

    #[test]
    fn a_long_way_is_as_good_as_a_short_one() {
        // A square of streets over both tiles, with a dead end, a loop and a path; the way is traced from tile to
        // tile, and then looked for with everything in the memory.
        let mut roads: Vec<Road> = vec![(Class::Tertiary, 0, "Long", &[(100, 1000), (4000, 1004), (8000, 1000)]), (Class::Tertiary, 0, "Lower", &[(0, 3000), (8000, 3800)])];
        // One of them right on the border between the tiles. The lower street slants, so that no two ways are equal.
        let low = |x: i32| (x, 3000 + x / 10);
        let ups: Vec<[(i32, i32); 2]> = (1..8).map(|i| [(i * 1024, 1000), low(i * 1024)]).collect();
        let names = ["One", "Two", "Three", "Four", "Five", "Six", "Seven"];
        ups.iter().zip(names).for_each(|(l, n)| roads.push((Class::Minor, 0, n, l)));
        roads.push((Class::Minor, 0, "Nowhere", &[(1500, 1000), (1500, 300)]));
        roads.push((Class::Path, 0, "", &[(2048, 2000), (2600, 2000), (3072, 2000)]));
        let m = town(&roads);
        let maps = Atlas::new(vec![Map::open(&m).unwrap()]);
        for (from, to) in [((200, 1000), low(7900)), ((1500, 320), (4096, 2500)), ((4096, 1500), low(200)), (low(7000), (2300, 2000)), ((3500, 1003), low(3700))] {
            for paved in [false, true] {
                let who = Rider { at: at(from.0, from.1), course: None, taste: Taste { paved, ..Taste::default() } };
                let goal = Goal::To(at(to.0, to.1));
                let a = Roads::load(&maps, &[(T, Need::All), ((T.0 + 1, T.1), Need::All)], || usize::MAX).unwrap().way(who, &goal).unwrap();
                let b = find_and_tell(&maps, who, &goal, || usize::MAX, &mut Effort { eager: Some(1.0), ..Effort::default() }).unwrap();
                assert!((a.length() - b.length()).abs() < 3.0, "{from:?} {to:?}: {} {}", a.length(), b.length());
                assert_eq!(turns(&a), turns(&b), "{from:?} {to:?}");
                assert!(b.pts.windows(2).all(|w| w[0] != w[1]));
            }
        }
        // Back to a route, the first part of which is closed.
        let k = at(0, 0).metres_per_unit() * UNIT as f32;
        let ahead: Vec<(Pt, f32)> = (0..250).map(|i| (at(2048 + i * 20, 1000), i as f32 * 20.0 * k)).collect();
        for skip in [0.0, 1500.0 * k] {
            let who = Rider { at: at(2048, 1500), course: None, taste: Taste::default() };
            let goal = Goal::Rejoin { ahead: ahead.clone(), skip, start: false };
            let a = Roads::load(&maps, &[(T, Need::All), ((T.0 + 1, T.1), Need::All)], || usize::MAX).unwrap().way(who, &goal).unwrap();
            let b = find(&maps, who, &goal, || usize::MAX).unwrap();
            assert!((a.length() - b.length()).abs() < 3.0 && (skip == 0.0 || a.length() > 1500.0 * k), "{skip}: {} {}", a.length(), b.length());
        }
    }

    #[test]
    fn a_road_crossing_at_a_shallow_angle_in_two_different_maps() {
        // A single step across the line moves the clipped end by eight along the border.
        // Each tile needs its own end for the detailed trace, in both directions.
        let west: Road = (Class::Secondary, 0, "", &[(300, 500), (4000, 500), (4094, 1960), (4096, 2000)]);
        for (dy, class, flags, dx, next_y, connects) in [
            (8, Class::Secondary, 0, 2, 2020, true),
            (7, Class::Secondary, 0, 2, 2020, true),
            (9, Class::Secondary, 0, 2, 2020, false),
            (8, Class::Tertiary, 0, 2, 2020, false),
            (8, Class::Secondary, flag::BRIDGE, 2, 2020, false),
            (8, Class::Secondary, flag::TUNNEL, 2, 2020, false),
            (8, Class::Secondary, flag::ONEWAY, 2, 2020, false),
            (8, Class::Secondary, 0, 40, 2020, false),
            (8, Class::Secondary, 0, 2, 1960, false),
        ] {
            let east = [(4096, 2000 - dy), (4096 + dx, next_y), (4300, 3000), (7600, 3000)];
            let m = town(&[west, (class, flags, "", &east)]);
            for (from, to) in [((400, 500), (7400, 3000)), ((7400, 3000), (400, 500))] {
                let r = go(&m, from, None, Goal::To(at(to.0, to.1)));
                assert_eq!(r.is_ok(), connects, "{dy} {class:?} {flags} {dx} {next_y} {from:?}: {r:?}");
            }
        }
    }

    #[test]
    fn two_roads_that_end_side_by_side_at_the_border_of_a_tile() {
        // In the left tile a path ends beside the road. The road goes on in the right one from a place between the two: to the
        // search all three are the same. The way must still be found, on the right one of the two.
        let (up, down): (Road, Road) = ((Class::Minor, 0, "Up", &[(1500, 1000), (1500, 200)]), (Class::Minor, 0, "Down", &[(6000, 1000), (6000, 2000)]));
        for off in [-1, 1] {
            let west: Road = (Class::Tertiary, 0, "Long", &[(300, 1000), (2000, 1000), (4096, 1000)]);
            let (path, east) = ([(2000, 1000 + 400 * off), (4096, 1000 + 6 * off)], [(4096, 1000 + 4 * off), (5000, 1000), (7000, 1000)]);
            let m = town(&[west, (Class::Path, 0, "", &path), (Class::Tertiary, 0, "Long", &east), up, down]);
            for (from, to) in [((6800, 1000), (400, 1000)), ((400, 1000), (6800, 1000))] {
                let r = go(&m, from, None, Goal::To(at(to.0, to.1)));
                assert!(r.as_ref().is_ok_and(|r| (r.length() - 6400.0 * at(0, 0).metres_per_unit() * UNIT as f32).abs() < 20.0), "{off} {from:?}: {r:?}");
            }
        }
    }

    /// A map of 16 x 4 fine tiles, about 27 km long, with these roads, and with others in its overview.
    fn country(fine: &[Road], overview: &[Road]) -> Vec<u8> {
        let levels = [(Grid { zoom: ZOOM, x0: T.0, y0: T.1, cols: 16, rows: 4 }, 1, fine), (Grid { zoom: ZOOM - ROUGH as u8, x0: T.0 >> ROUGH, y0: T.1 >> ROUGH, cols: 4, rows: 1 }, 4, overview)];
        let grids = levels.map(|l| l.0);
        let head = map_head_len(&grids);
        let (mut entries, mut body) = (vec![], vec![]);
        for (g, shrunk, roads) in levels {
            for (x, y) in (0..g.rows as i32).flat_map(|y| (0..g.cols as i32).map(move |x| (x, y))) {
                let mut t = TileOut::default();
                for (c, f, n, p) in roads {
                    let q: Vec<(i32, i32)> = p.iter().map(|p| (p.0 / shrunk - x * 4096, p.1 / shrunk - y * 4096)).collect();
                    for w in q.windows(2).filter(|w| w.iter().any(|p| (-200..4300).contains(&p.0) && (-200..4300).contains(&p.1))) {
                        t.line(*c, *f, n, "", w);
                    }
                }
                let b = t.finish().unwrap_or_default();
                entries.push(((head + body.len()) as u32, b.len() as u32));
                body.extend(b);
            }
        }
        let mut m = map_head(Rect { x0: 0, y0: 0, x1: 1 << 30, y1: 1 << 30 }, 0, &grids, &entries);
        m.extend(body);
        m
    }

    #[test]
    fn missing_maps_are_distinct_from_disconnected_roads() {
        let a = at(500, 300);
        let b = at(3500, 3600);
        let who = Rider { at: a, course: None, taste: Taste::default() };
        let goal = Goal::To(b);
        let mut effort = Effort::default();
        let empty = Atlas::default();
        let found = find_and_tell(&empty, who, &goal, || usize::MAX, &mut effort);
        assert_eq!(found.unwrap_err(), crate::sketch::NO_MAP);
        assert_eq!(effort.missing, Some(crate::online::square_at(a)));
        let m = town(&[
            (Class::Minor, 0, "", &[(100, 300), (3800, 300)]),
            (Class::Minor, 0, "", &[(100, 3600), (3800, 3600)]),
        ]);
        let maps = Atlas::new(vec![Map::open(&m).unwrap()]);
        assert!(find_and_tell(&maps, who, &goal, || usize::MAX, &mut effort).is_err());
        assert!(effort.missing.is_none());
    }

    #[test]
    fn the_overview_prefers_a_connected_road_over_a_distant_shortcut() {
        // A valley road goes around a ridge. The apparently straight shortcut
        // ends more than two kilometres short of the rider, across the ridge.
        let valley: Vec<_> = (3..12).map(|y| (1000, y * 1000))
            .chain((1..64).map(|x| (x * 1000, 12000)))
            .chain((3..=12).rev().map(|y| (64000, y * 1000))).collect();
        let shortcut: Vec<_> = (7..=64).map(|x| (x * 1000, 3000)).collect();
        let roads: [Road; 2] = [(Class::Minor, 0, "", &valley), (Class::Minor, 0, "", &shortcut)];
        let m = country(&roads, &roads);
        let maps = Atlas::new(vec![Map::open(&m).unwrap()]);
        let mut shelf = Shelf::new(&maps, || usize::MAX);
        for (start, end) in [(1000, 64000), (64000, 1000)] {
            let who = Rider { at: at(start, 3000), course: None, taste: Taste::default() };
            let to = at(end, 3000);
            let w = rough(&mut shelf, who, to, &[], &[], false, &mut Effort::default()).unwrap();
            assert!(w.line.first().unwrap().units_to(who.at) < 100.0);
            assert!(w.line.last().unwrap().units_to(to) < 100.0);
        }
    }

    #[test]
    fn when_the_memory_runs_short_the_overview_does_with_its_larger_roads() {
        // The small road leads straight there. The large one goes around, and in its middle over a small one that is marked
        // because it links two others.
        let flat = |from: i32, to: i32, y: i32| (from..=to).step_by(1000).map(|x| (x, y)).collect::<Vec<_>>();
        let steep = |x: i32| (3000..=12000).step_by(1000).map(|y| (x, y)).collect::<Vec<_>>();
        let (straight, west, link, east) = (flat(200, 65200, 3000), flat(200, 35200, 12000), flat(35200, 37200, 12000), flat(37200, 65200, 12000));
        let ups = [200, 65200].map(steep);
        let mut roads: Vec<Road> = [&west, &east, &ups[0], &ups[1]].map(|l| (Class::Secondary, 0, "", &l[..])).to_vec();
        roads.push((Class::Minor, 0, "", &straight));
        let fine: Vec<Road> = roads.iter().copied().chain([(Class::Service, 0, "", &link[..])]).collect();
        roads.push((Class::Service, flag::LABEL, "", &link));
        let m = country(&fine, &roads);
        let maps = Atlas::new(vec![Map::open(&m).unwrap()]);
        // How often it was asked how much memory is left, and the one time when there is none.
        static ASKED: AtomicUsize = AtomicUsize::new(0);
        static SHORT: AtomicUsize = AtomicUsize::new(0);
        let room = || if ASKED.fetch_add(1, Relaxed) == SHORT.load(Relaxed) { 0 } else { usize::MAX / 2 };
        let way = |short: usize| {
            ASKED.store(0, Relaxed);
            SHORT.store(short, Relaxed);
            let who = Rider { at: at(600, 3000), course: None, taste: Taste::default() };
            let w = rough(&mut Shelf::new(&maps, room), who, at(64800, 3000), &[], &[], false, &mut Effort::default());
            (w.map(|w| w.line.iter().any(|p| p.units_to(at(20000, 12000)) < 5000.0 * UNIT as f32)), ASKED.load(Relaxed))
        };
        let (around, asked) = way(usize::MAX);
        assert!(around == Some(false) && asked > 10, "{around:?} {asked}");
        let all: Vec<_> = (0..asked).map(|short| way(short).0).collect();
        assert!(all.iter().all(|a| a.is_some()), "no way: {all:?}");
        assert!(all.contains(&Some(true)), "never over the large road: {all:?}");
    }

    #[test]
    fn with_little_memory_it_keeps_to_the_larger_roads_after_the_overview_led_nowhere_too() {
        // The overview knows one straight road, and that is closed. Far beside it there are a small one and, farther, a large one.
        let flat = |y: i32| (200..=65200).step_by(1000).map(|x| (x, y)).collect::<Vec<_>>();
        let steep = |x: i32| (3000..=16000).step_by(1000).map(|y| (x, y)).collect::<Vec<_>>();
        let (straight, small, large, ups) = (flat(3000), flat(13000), flat(16000), [200, 65200].map(steep));
        let shut: Vec<Road> = straight.windows(2).enumerate().map(|(i, w)| (Class::Secondary, if (20..45).contains(&i) { flag::NO_BIKES } else { 0 }, "", w)).collect();
        let mut fine: Vec<Road> = [&large, &ups[0], &ups[1]].map(|l| (Class::Secondary, 0, "", &l[..])).to_vec();
        fine.push((Class::Minor, 0, "", &small));
        fine.extend(shut);
        let m = country(&fine, &[(Class::Secondary, 0, "", &straight)]);
        let maps = Atlas::new(vec![Map::open(&m).unwrap()]);
        let who = Rider { at: at(600, 3000), course: None, taste: Taste::default() };
        let rooms: [(Room, i32); 2] = [(|| usize::MAX, 13000), (|| 800 << 10, 16000)];
        for (room, y) in rooms {
            let mut e = Effort::default();
            let r = find_and_tell(&maps, who, &Goal::To(at(64800, 3000)), room, &mut e).unwrap();
            assert!(e.first > 0 && e.hurried == (y == 16000), "{e:?}");
            assert!(r.pts.iter().any(|p| p.units_to(at(33200, y)) < 100.0), "{y}: {} m, {e:?}", r.length());
        }
    }

    #[test]
    fn a_long_way_leads_around_what_the_overview_does_not_know_to_be_closed() {
        let flat = |from: i32, to: i32, y: i32| (from..=to).step_by(1000).map(|x| (x, y)).collect::<Vec<_>>();
        let steep = |x: i32| (2000..=12000).step_by(1000).map(|y| (x, y)).collect::<Vec<_>>();
        let (west, shut, east, south) = (flat(1000, 30000, 2000), flat(30000, 31000, 2000), flat(31000, 64000, 2000), flat(1000, 64000, 12000));
        let ups = [1000, 20000, 44000, 64000].map(steep);
        // Beside the closed piece a path goes up and down, still near the straight road and longer than the way around.
        let winding: Vec<(i32, i32)> = [(30000, 2000), (30200, 7800), (30400, 2300), (30600, 7800), (30800, 2300), (30900, 7800), (31000, 2000)]
            .windows(2).flat_map(|w| (0..6).map(|i| (w[0].0 + (w[1].0 - w[0].0) * i / 6, w[0].1 + (w[1].1 - w[0].1) * i / 6))).chain([(31000, 2000)]).collect();
        fn road(l: &[(i32, i32)]) -> Road<'_> {
            (Class::Secondary, 0, "", l)
        }
        let mut open = vec![road(&west[..]), road(&east), road(&south)];
        open.extend(ups.iter().map(|u| road(u)));
        let all: Vec<Road> = open.iter().copied().chain([road(&shut)]).collect();
        let k = at(0, 0).metres_per_unit() * UNIT as f32;
        let path: Road = (Class::Path, 0, "", &winding);
        for (what, extra, tries, units) in [("open", road(&shut), 0, 62000.0), ("closed", (Class::Secondary, flag::NO_BIKES, "", &shut[..]), 1, 82000.0), ("winding", path, 1, 82000.0), ("same overview", path, 1, 82000.0)] {
            let fine: Vec<Road> = open.iter().copied().chain([extra]).collect();
            // Even when the overview repeats itself, one more row of tiles
            // contains the better road. The detailed search must still find it.
            let straight = [road(&west), road(&shut), road(&east)];
            let m = country(&fine, if what == "same overview" { &straight } else { &all });
            let maps = Atlas::new(vec![Map::open(&m).unwrap()]);
            for (from, to) in [(1500, 63500), (63500, 1500)] {
                let who = Rider { at: at(from, 2010), course: None, taste: Taste::default() };
                let goal = Goal::To(at(to, 1990));
                let mut e = Effort::default();
                let r = find_and_tell(&maps, who, &goal, || usize::MAX, &mut e).unwrap();
                let mut plain = Effort { eager: Some(1.0), hurried: true, rough: f32::MAX, ..Effort::default() };
                let best = find_and_tell(&maps, who, &goal, || usize::MAX, &mut plain).unwrap();
                assert!((r.length() - best.length()).abs() < 5.0 && (r.length() / k - units).abs() < 300.0, "{what}: {} m, best {} m, {e:?}", r.length(), best.length());
                assert!(e.off == tries && e.first > 0 && plain.first == 0, "{what}: {e:?}");
            }
        }
    }

    #[test]
    fn in_any_town_the_way_is_the_one_that_a_plain_search_finds() {
        let mut x = 7u32;
        let mut r = |n: i32| { x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223); (x >> 8) as i32 % n };
        let (mut same, mut none) = (0, 0);
        for town_no in 0..60 {
            // Corners that do not quite keep to a grid, with streets between most neighbours.
            const W: i32 = 8;
            const H: i32 = 5;
            let corners: Vec<(i32, i32)> = (0..W * H).map(|i| (i % W * 1000 + 300 + r(500), i / W * 750 + 200 + r(400))).collect();
            let mut lines: Vec<(Class, u8, [(i32, i32); 3])> = vec![];
            for i in 0..W * H {
                for to in [(i % W < W - 1).then_some(i + 1), (i / W < H - 1).then_some(i + W)].into_iter().flatten() {
                    if r(100) < 78 {
                        let (a, b) = (corners[i as usize], corners[to as usize]);
                        let class = [Class::Minor, Class::Minor, Class::Tertiary, Class::Secondary, Class::Path, Class::Track][r(6) as usize];
                        let flags = [0, 0, 0, flag::ONEWAY, flag::BRIDGE][r(5) as usize];
                        let bend = ((a.0 + b.0) / 2 + r(120) - 60, (a.1 + b.1) / 2 + r(120) - 60);
                        lines.push((class, flags, if r(2) == 0 { [a, bend, b] } else { [b, bend, a] }));
                    }
                }
            }
            let roads: Vec<Road> = lines.iter().map(|l| (l.0, l.1, "", &l.2[..])).collect();
            let m = town(&roads);
            let maps = Atlas::new(vec![Map::open(&m).unwrap()]);
            let all = Roads::load(&maps, &[(T, Need::All), ((T.0 + 1, T.1), Need::All)], || usize::MAX).unwrap();
            for _ in 0..12 {
                // Somewhere on a street, and beside it; now and then both on the same one.
                let mut place = |l: usize| { let (l, t) = (&lines[l].2, r(1000)); (l[0].0 + (l[1].0 - l[0].0) * t / 1000 + r(20), l[0].1 + (l[1].1 - l[0].1) * t / 1000 + r(20)) };
                let k = place(0).0 as usize * 31 % lines.len();
                let from = place(k);
                let to = place(if k.is_multiple_of(5) { k } else { (k * 7 + town_no) % lines.len() });
                let who = Rider { at: at(from.0, from.1), course: None, taste: Taste::default() };
                let goal = Goal::To(at(to.0, to.1));
                let a = all.way(who, &goal);
                let b = find_and_tell(&maps, who, &goal, || usize::MAX, &mut Effort { eager: Some(1.0), ..Effort::default() });
                match (a, b) {
                    (Ok(a), Ok(b)) => {
                        assert!((a.length() - b.length()).abs() < 6.0, "town {town_no}, {from:?} {to:?}: {} m, not {} m", b.length(), a.length());
                        same += 1;
                    }
                    (Err(_), Err(_)) => none += 1,
                    (Ok(a), Err(e)) if a.length() < 30.0 && e == "You are there already" => {}
                    (a, b) => panic!("town {town_no}, {from:?} {to:?}: {:?}, not {:?}", b.map(|r| r.length()), a.map(|r| r.length())),
                }
            }
        }
        assert!(same > 500, "{same} ways, {none} without");
    }

    #[test]
    fn a_line_is_cut_at_the_edge_of_its_tile() {
        let cut = |l: &[(i16, i16)]| {
            let (mut out, mut v) = (vec![], vec![]);
            clip(l, &mut out, |a, b| v.push((a, b)));
            v.into_iter().map(|(a, b)| out[a as usize..b as usize].to_vec()).collect::<Vec<_>>()
        };
        assert_eq!(cut(&[(10, 10), (20, 20), (30, 10)]), [vec![(10, 10), (20, 20), (30, 10)]]);
        // Out and in again: two pieces. Nothing of what is outside.
        assert_eq!(cut(&[(100, 100), (-100, 100), (-100, 200), (100, 200)]), [vec![(100, 100), (0, 100)], vec![(0, 200), (100, 200)]]);
        assert_eq!(cut(&[(-50, 100), (4146, 100)]), [vec![(0, 100), (4096, 100)]]);
        assert!(cut(&[(-50, 0), (-50, 4000), (-10, 5000)]).is_empty() && cut(&[]).is_empty() && cut(&[(5, 5)]).is_empty());
    }

    #[test]
    fn a_track_gets_its_turns() {
        let m = town(&[
            (Class::Tertiary, 0, "", &[(100, 2000), (3000, 2003), (6000, 2000)]),
            (Class::Tertiary, flag::LABEL, "Main", &[(100, 2000), (6000, 2000)]),
            (Class::Minor, 0, "", &[(1000, 1998), (1000, 500)]),
            (Class::Minor, 0, "", &[(4600, 500), (4600, 3500)]),
            (Class::Minor, flag::LABEL, "Cross", &[(4600, 500), (4600, 3500)]),
            (Class::Path, 0, "", &[(2000, 2000), (2000, 2600)]),
        ]);
        let mut pts: Vec<Pt> = (0..30).map(|i| at(1003, 700 + i * 43)).collect();
        pts.extend((0..120).map(|i| at(1003 + i * 30, 1997 + i % 3)));
        pts.extend((1..40).map(|i| at(4598, 2000 + i * 30)));
        let r = Route::new("t".into(), pts, vec![], vec![]);
        let atlas = Atlas::new(vec![Map::open(&m).unwrap()]);
        let c = cues(&atlas, &r, || usize::MAX).unwrap();
        assert_eq!(c.iter().map(|c| (c.turn, c.road.as_str())).collect::<Vec<_>>(), [(Turn::Left, "Main"), (Turn::Right, "Cross"), (Turn::Arrive, "")]);
        assert!(cues(&Atlas::default(), &r, || usize::MAX).is_none());
    }
}
