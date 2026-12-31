//! The map seen from farther away, made from the roads of the detailed one.
//!
//! The ready-made tiles for these scales leave out cycleways, traffic-calmed streets and links, so that roads end in the
//! middle of nothing. Here every road is known. All of them would be a grey carpet, so they are chosen as a cartographer
//! does it: a road is followed across its junctions as long as it goes straight on, and the longer it is, the farther away
//! it can be seen from. In a city that is still too much: of streets side by side only some stay. Cycleways wind, so they
//! count with all they are connected to. Where a road would then end in the air though it goes on, what links it to the next
//! one stays too.
//!
//! The view from farthest away is made of the one before in the same way.
use crate::build::{Grid, Thin, TileOut};
use crate::geo::Pt;
use crate::map::{flag, others, Class, Tile, EXTENT_BITS};
use crate::memory::{room, NoRoom};
use crate::mvt::Joiner;
use crate::roads::Crossing;
use alloc::collections::{BTreeMap, BinaryHeap};
use alloc::vec::Vec;
use core::cmp::Reverse;

const TILE: i32 = 1 << EXTENT_BITS;
const CELL: i32 = 256;

/// What is chosen for one level. Lengths are in metres, unless they are said to be in steps.
struct Rules {
    /// Two to the power of this: how many of the finer tiles are along one side of a tile.
    shift: u32,
    /// From this class on, all roads stay; those of the class below are chosen, and smaller ones are only links.
    all: Class,
    chosen: Class,
    /// How long a road has to be to be seen on the overview at all, and to be one of the `flag::MAIN` ones.
    long: [f32; 2],
    /// The same for all cycleways that are connected with each other.
    reach: [f32; 2],
    /// Streets side by side in the same direction are not closer than about this, for both. In finer steps.
    apart: [i32; 2],
    /// How long the link may be that keeps a road from ending in the air: close up, on the overview, and from farther away.
    link: [f32; 3],
    /// Ends of roads closer than this belong together: both were thinned, each by itself. In finer steps.
    meets: i32,
    /// How far a line may be moved to save points, in steps of the overview.
    tolerance: f32,
}
const MANY: f32 = f32::MAX;
const NEAR: Rules = Rules { shift: 2, all: Class::Tertiary, chosen: Class::Minor, long: [250.0, 1400.0], reach: [800.0, 3000.0], apart: [240, 520], link: [400.0, 700.0, 1800.0], meets: 6, tolerance: 5.0 };
const FAR: Rules = Rules { shift: 3, all: Class::Secondary, chosen: Class::Tertiary, long: [MANY, 4000.0], reach: [MANY; 2], apart: [0, 900], link: [0.0, 0.0, 6000.0], meets: 10, tolerance: 3.5 };
/// Slip roads are motorways too, but not this long. At the crossing of two they are a knot.
const SLIP: f32 = 2500.0;
/// A path across a street or between two cycleways, which does not divide them.
const GAP: f32 = 60.0;
/// A piece of a footpath or track longer than this is no link.
const SHORT: i32 = 800;
/// Longer than any: it goes on beyond what is known.
const ENDLESS: f32 = 1e9;

struct Line {
    class: Class,
    flags: u8,
    from: u32,
    to: u32,
    /// Which tile of the overview it is in.
    tile: u32,
    /// From how far away it is seen: 0 not at all, 1 close up, 2 on the overview, 3 as `flag::MAIN`.
    rank: u8,
}
/// Where the end of a line (0 the first, 1 the last) touches another one: at one of its ends, or somewhere (2).
#[derive(Clone, Copy)]
struct Touch {
    line: u32,
    end: u8,
    other: u32,
    at: u8,
}

/// Some tiles of the overview side by side, and all roads in them.
pub struct Overview {
    rules: &'static Rules,
    /// Tiles of the overview along each side.
    side: u32,
    /// Metres of one step.
    metres: f32,
    pts: Vec<Pt>,
    lines: Vec<Line>,
}

impl Overview {
    /// `metres`: of one step of the detailed tiles.
    fn new(rules: &'static Rules, side: u32, metres: f32) -> Self {
        Self { rules, side, metres, pts: Vec::new(), lines: Vec::new() }
    }

    /// Finer tiles along each side.
    fn finer(&self) -> u32 {
        self.side << self.rules.shift
    }
    /// Takes the roads of the detailed tile in this column and row, from this class on.
    fn add(&mut self, col: u32, row: u32, from: Class, data: &[u8]) -> Result<(), NoRoom> {
        let t = Tile::decode_only(data, |c, f| c.is_road() && c >= from && f & flag::LABEL == 0);
        if t.cramped {
            return Err(NoRoom);
        }
        let tile = (row >> self.rules.shift) * self.side + (col >> self.rules.shift);
        let o = Pt::new(col as i32 * TILE, row as i32 * TILE);
        for f in &t.features {
            let b = f.bbox;
            if matches!(f.class, Class::Path | Class::Track) && (b.2 as i32 - b.0 as i32).max(b.3 as i32 - b.1 as i32) > SHORT {
                continue;
            }
            let p = t.ring(f.rings.0);
            room(&mut self.lines, p.len().min(8))?;
            // Every second piece may begin anew at the edge of the tile.
            room(&mut self.pts, 2 * p.len())?;
            let mut from = self.pts.len();
            let flags = f.flags & (flag::TUNNEL | flag::NO_BIKES);
            let mut end = |pts: &mut Vec<Pt>, from: &mut usize| {
                if pts.len() - *from < 2 { pts.truncate(*from) } else {
                    self.lines.push(Line { class: f.class, flags, from: *from as u32, to: pts.len() as u32, tile, rank: 0 });
                }
                *from = pts.len();
            };
            for w in p.windows(2) {
                let [a, b] = [w[0], w[1]].map(|q| Pt::new(q.0 as i32, q.1 as i32));
                let Some((c, d)) = within(a, b) else {
                    end(&mut self.pts, &mut from);
                    continue;
                };
                let [c, d] = [c, d].map(|q| Pt::new(q.x + o.x, q.y + o.y));
                if self.pts.len() > from && self.pts[self.pts.len() - 1] != c {
                    end(&mut self.pts, &mut from);
                }
                if self.pts.len() == from {
                    self.pts.push(c);
                }
                if d != c {
                    self.pts.push(d);
                }
            }
            end(&mut self.pts, &mut from);
        }
        Ok(())
    }

    fn line(&self, k: usize) -> &[Pt] {
        &self.pts[self.lines[k].from as usize..self.lines[k].to as usize]
    }
    fn end(&self, k: usize, last: u8) -> Pt {
        self.pts[if last == 1 { self.lines[k].to - 1 } else { self.lines[k].from } as usize]
    }
    /// Which way it leads away from one of its ends.
    fn heading(&self, k: usize, last: u8) -> (f32, f32) {
        let l = self.line(k);
        let at = self.end(k, last);
        let far = |p: &&Pt| (p.x - at.x).abs() + (p.y - at.y).abs() > 40;
        let q = if last == 1 { l.iter().rev().find(far).or(l.first()) } else { l.iter().find(far).or(l.last()) };
        let q = q.copied().unwrap_or(at);
        let (x, y) = ((q.x - at.x) as f32, (q.y - at.y) as f32);
        let n = libm::sqrtf(x * x + y * y).max(1.0);
        (x / n, y / n)
    }

    /// What every end of every line touches, in the order of the lines.
    fn touches(&self) -> Result<Vec<Touch>, NoRoom> {
        let (cells, meets) = (self.finer() as i32 * TILE / CELL, self.rules.meets);
        let cell = |v: i32| (v / CELL).clamp(0, cells - 1);
        // The pieces near each cell, one cell after the other.
        let mut starts: Vec<u32> = Vec::new();
        room(&mut starts, (cells * cells) as usize + 1)?;
        starts.resize((cells * cells) as usize + 1, 0);
        let near = |a: Pt, b: Pt, f: &mut dyn FnMut(usize)| {
            for y in cell(a.y.min(b.y) - meets)..=cell(a.y.max(b.y) + meets) {
                (cell(a.x.min(b.x) - meets)..=cell(a.x.max(b.x) + meets)).for_each(|x| f((y * cells + x) as usize));
            }
        };
        let each = |f: &mut dyn FnMut(usize, u32)| {
            for l in &self.lines {
                (l.from..l.to - 1).for_each(|i| near(self.pts[i as usize], self.pts[i as usize + 1], &mut |c| f(c, i)));
            }
        };
        each(&mut |c, _| starts[c + 1] += 1);
        let mut sum = 0;
        starts.iter_mut().for_each(|c| { sum += *c; *c = sum });
        let mut pieces: Vec<u32> = Vec::new();
        room(&mut pieces, sum as usize)?;
        pieces.resize(sum as usize, 0);
        each(&mut |c, i| { pieces[starts[c] as usize] = i; starts[c] += 1 });
        // The lines lie one behind the other.
        let line_of = |i: u32| self.lines.partition_point(|l| l.to <= i) as u32;
        // Each one is now where the next one starts.
        let mut out: Vec<Touch> = Vec::new();
        for k in 0..self.lines.len() {
            for end in 0..2 {
                let p = self.end(k, end);
                let c = (cell(p.y) * cells + cell(p.x)) as usize;
                let first = out.len();
                for &i in &pieces[c.checked_sub(1).map_or(0, |c| starts[c]) as usize..starts[c] as usize] {
                    if !touches(p, self.pts[i as usize], self.pts[i as usize + 1], meets) {
                        continue;
                    }
                    let j = line_of(i);
                    if j as usize == k || out[first..].iter().any(|t| t.other == j) {
                        continue;
                    }
                    let close = |q: Pt| (q.x - p.x).abs() <= meets && (q.y - p.y).abs() <= meets;
                    let at = if close(self.end(j as usize, 0)) { 0 } else if close(self.end(j as usize, 1)) { 1 } else { 2 };
                    room(&mut out, 1)?;
                    out.push(Touch { line: k as u32, end, other: j, at });
                }
            }
        }
        Ok(out)
    }

    /// A road that goes over the edge of a finer tile at a flat angle is cut off at two different places there, as each tile
    /// has its own drawing of it. Finds the other half for ends that touch no other end.
    fn halves(&self, touches: &mut Vec<Touch>) -> Result<(), NoRoom> {
        let border = self.finer() as i32 * TILE;
        // Which edge, where on it, and what goes over it there.
        let mut ends: Vec<(i32, i32, Crossing, u32, u8)> = Vec::new();
        let mut known = touches.iter().peekable();
        for (k, end) in (0..self.lines.len() as u32).flat_map(|k| [(k, 0), (k, 1)]) {
            // Where the halves lie beside each other for a while, each ends somewhere on the other one.
            let mut alone = true;
            while let Some(t) = known.next_if(|t| (t.line, t.end) == (k, end)) {
                alone &= t.at == 2;
            }
            let p = self.end(k as usize, end);
            let (sideways, up) = (p.x % TILE == 0, p.y % TILE == 0);
            if !alone || sideways == up || p.x <= 0 || p.y <= 0 || p.x >= border || p.y >= border {
                continue;
            }
            let (l, near) = (self.line(k as usize), |q: &&Pt| (q.x - p.x).abs() + (q.y - p.y).abs() > 10);
            let q = if end == 0 { l.iter().find(near).or(l.last()) } else { l.iter().rev().find(near).or(l.first()) };
            let Some(c) = q.and_then(|q| Crossing::new(self.lines[k as usize].class, 0, (q.x - p.x, q.y - p.y), sideways)) else { continue };
            room(&mut ends, 1)?;
            ends.push(if sideways { (p.x, p.y, c, k, end) } else { (-p.y, p.x, c, k, end) });
        }
        ends.sort_unstable_by_key(|e| (e.0, e.1, e.3, e.4));
        // The nearest ones first.
        let mut pairs: Vec<(i32, u32, u32)> = Vec::new();
        for (i, a) in ends.iter().enumerate() {
            for (j, b) in ends.iter().enumerate().skip(i + 1).take_while(|(_, b)| b.0 == a.0 && b.1 - a.1 <= a.2.reach) {
                if a.2.goes_on(&b.2, (b.1 - a.1) as f32) {
                    room(&mut pairs, 1)?;
                    pairs.push((b.1 - a.1, i as u32, j as u32));
                }
            }
        }
        pairs.sort_unstable();
        let sorted = touches.len();
        for (_, i, j) in pairs {
            let (a, b) = (ends[i as usize], ends[j as usize]);
            // An edge of 0 says that it is taken: there is none, as nothing on the outermost ones is here.
            if a.0 == 0 || b.0 == 0 {
                continue;
            }
            (ends[i as usize].0, ends[j as usize].0) = (0, 0);
            for (a, b) in [(a, b), (b, a)] {
                let from = touches[..sorted].partition_point(|t| (t.line, t.end) < (a.3, a.4));
                let mut its = touches[from..sorted].iter_mut().take_while(|t| (t.line, t.end) == (a.3, a.4));
                match its.find(|t| t.other == b.3) {
                    Some(t) => t.at = b.4,
                    None => {
                        room(touches, 1)?;
                        touches.push(Touch { line: a.3, end: a.4, other: b.3, at: b.4 });
                    }
                }
            }
        }
        touches.sort_unstable_by_key(|t| (t.line, t.end));
        Ok(())
    }

    /// Decides what is seen from where. `close`: also which footpaths and the like link roads close up.
    fn choose(&mut self, close: bool) -> Result<(), NoRoom> {
        let (n, rules) = (self.lines.len(), self.rules);
        let mut touches = self.touches()?;
        self.halves(&mut touches)?;
        // Ends that belong together get the same place, so that the pieces can be joined.
        for t in touches.iter().filter(|t| t.at < 2 && t.other < t.line) {
            let p = self.end(t.other as usize, t.at);
            let l = &self.lines[t.line as usize];
            let i = if t.end == 1 { l.to - 1 } else { l.from } as usize;
            self.pts[i] = p;
        }
        let mut long: Vec<f32> = Vec::new();
        room(&mut long, n)?;
        let border = self.finer() as i32 * TILE;
        let out = |p: Pt| p.x <= 0 || p.y <= 0 || p.x >= border || p.y >= border;
        long.extend((0..n).map(|k| {
            self.line(k).windows(2).map(|w| libm::hypotf((w[1].x - w[0].x) as f32, (w[1].y - w[0].y) as f32)).sum::<f32>() * self.metres
        }));

        // The straightest way on across each junction, first come first served.
        let small = |c: Class| c == Class::Cycleway || c == rules.chosen;
        let mut pairs: Vec<(i32, u32, u32)> = Vec::new();
        for t in touches.iter().filter(|t| t.at < 2 && t.other < t.line) {
            let (a, b) = (self.lines[t.line as usize].class, self.lines[t.other as usize].class);
            if a != b || !(small(a) || a == Class::Motorway) {
                continue;
            }
            let (p, q) = (self.heading(t.line as usize, t.end), self.heading(t.other as usize, t.at));
            let straight = -(p.0 * q.0 + p.1 * q.1);
            if straight > 0.6 {
                room(&mut pairs, 1)?;
                pairs.push(((-1000.0 * straight) as i32, t.line * 2 + t.end as u32, t.other * 2 + t.at as u32));
            }
        }
        pairs.sort_unstable();
        let (mut taken, mut of) = (Vec::new(), Vec::new());
        room(&mut taken, 2 * n)?;
        taken.resize(2 * n, false);
        room(&mut of, n)?;
        of.extend(0..n as u32);
        fn last(of: &mut [u32], mut i: usize) -> usize {
            while of[i] as usize != i {
                of[i] = of[of[i] as usize];
                i = of[i] as usize;
            }
            i
        }
        let mut whole: Vec<f32> = Vec::new();
        room(&mut whole, n)?;
        whole.extend((0..n).map(|k| if out(self.end(k, 0)) || out(self.end(k, 1)) { ENDLESS } else { long[k] }));
        for (_, a, b) in pairs {
            if taken[a as usize] || taken[b as usize] {
                continue;
            }
            (taken[a as usize], taken[b as usize]) = (true, true);
            let (x, y) = (last(&mut of, a as usize / 2), last(&mut of, b as usize / 2));
            if x != y {
                of[x] = y as u32;
                whole[y] += whole[x];
            }
        }
        let rank = |l: f32, of: &[f32; 2]| if l >= of[1] { 3 } else if l >= of[0] { 2 } else { 1 };
        for k in 0..n {
            let l = whole[last(&mut of, k)];
            of[k] = last(&mut of, k) as u32;
            self.lines[k].rank = match self.lines[k].class {
                Class::Motorway if l < SLIP => 1,
                c if c >= rules.all => 3,
                c if c == rules.chosen => rank(l, &rules.long),
                _ => (small(self.lines[k].class)) as u8,
            };
        }
        for i in (0..2).rev().filter(|i| rules.long[*i] < MANY) {
            self.space(&of, &whole, i as u8 + 2, rules.apart[i], if rules.long[0] < MANY { i as u8 + 1 } else { 1 })?;
        }

        // Cycleways, by all that is connected.
        whole.clear();
        of.clear();
        of.extend(0..n as u32);
        whole.extend((0..n).map(|k| if self.lines[k].class != Class::Cycleway { 0.0 } else if out(self.end(k, 0)) || out(self.end(k, 1)) { ENDLESS } else { long[k] }));
        let joins = |l: &Line, k: u32| l.class == Class::Cycleway || l.class < Class::Cycleway && long[k as usize] < GAP && l.flags & flag::NO_BIKES == 0;
        for t in &touches {
            let (a, b) = (&self.lines[t.line as usize], &self.lines[t.other as usize]);
            if (a.class == Class::Cycleway || b.class == Class::Cycleway) && joins(a, t.line) && joins(b, t.other) {
                let (x, y) = (last(&mut of, t.line as usize), last(&mut of, t.other as usize));
                if x != y {
                    of[x] = y as u32;
                    whole[y] += whole[x];
                }
            }
        }
        for k in 0..n {
            if self.lines[k].class == Class::Cycleway {
                self.lines[k].rank = rank(whole[last(&mut of, k)], &rules.reach);
            }
        }

        // Who touches whom, both ways.
        let mut starts: Vec<u32> = Vec::new();
        room(&mut starts, n + 1)?;
        starts.resize(n + 1, 0);
        for t in &touches {
            starts[t.line as usize + 1] += 1;
            starts[t.other as usize + 1] += 1;
        }
        let mut sum = 0;
        starts.iter_mut().for_each(|s| { sum += *s; *s = sum });
        let mut beside: Vec<u32> = Vec::new();
        room(&mut beside, sum as usize)?;
        beside.resize(sum as usize, 0);
        for t in &touches {
            for (a, b) in [(t.line, t.other), (t.other, t.line)] {
                beside[starts[a as usize] as usize] = b;
                starts[a as usize] += 1;
            }
        }
        let around = |k: u32| &beside[(k as usize).checked_sub(1).map_or(0, |i| starts[i]) as usize..starts[k as usize] as usize];

        for rank in (2 - close as u8..=3).rev() {
            let limit = rules.link[rank as usize - 1];
            if limit == 0.0 {
                continue;
            }
            let cost = |s: &Self, k: u32| {
                let l = &s.lines[k as usize];
                // Where one has to walk, the road does end.
                if l.class < Class::Cycleway && l.flags & flag::NO_BIKES != 0 {
                    return u32::MAX / 2;
                }
                let w = match l.class { Class::Minor | Class::Cycleway => 1.0, Class::Service => 1.5, _ => 2.5 };
                (long[k as usize] * w * 8.0) as u32
            };
            let mut at = 0;
            while at < touches.len() {
                // All that one end touches.
                let (k, end) = (touches[at].line, touches[at].end);
                let to = at + touches[at..].iter().take_while(|t| (t.line, t.end) == (k, end)).count();
                let here = &touches[at..to];
                at = to;
                let shown = |s: &Self, i: u32| s.lines[i as usize].rank >= rank;
                if !shown(self, k) || here.iter().any(|t| shown(self, t.other)) {
                    continue;
                }
                // The shortest way to something that is seen.
                let mut from: BTreeMap<u32, (u32, u32)> = BTreeMap::new();
                let mut next = BinaryHeap::new();
                here.iter().for_each(|t| {
                    let c = cost(self, t.other);
                    from.insert(t.other, (c, k));
                    next.push(Reverse((c, t.other)));
                });
                while let Some(Reverse((c, i))) = next.pop().filter(|n| n.0 .0 <= (limit * 8.0) as u32 && from.len() < 300) {
                    if from[&i].0 < c {
                        continue;
                    }
                    if around(i).iter().any(|j| *j != k && shown(self, *j)) {
                        let mut i = i;
                        while i != k {
                            self.lines[i as usize].rank = rank;
                            i = from[&i].1;
                        }
                        break;
                    }
                    for &j in around(i) {
                        let c = c + cost(self, j);
                        if j != k && from.get(&j).is_none_or(|f| f.0 > c) {
                            from.insert(j, (c, i));
                            next.push(Reverse((c, j)));
                        }
                    }
                }
            }
        }
        Ok(())
    }

    /// Of the streets with this rank, those that would be too close to another one in the same direction get `less`: the
    /// longest are asked first. `of` says which pieces are one street, and `whole` how long that is.
    fn space(&mut self, of: &[u32], whole: &[f32], rank: u8, apart: i32, less: u8) -> Result<(), NoRoom> {
        let cells = self.finer() as i32 * TILE / apart + 1;
        // For each cell the directions in which something goes there, in eighths of half a turn.
        let mut taken: Vec<u8> = Vec::new();
        room(&mut taken, (cells * cells) as usize)?;
        taken.resize((cells * cells) as usize, 0);
        let mut order: Vec<u32> = Vec::new();
        room(&mut order, self.lines.len())?;
        order.extend((0..self.lines.len() as u32).filter(|k| self.lines[*k as usize].rank >= rank && self.lines[*k as usize].class >= self.rules.chosen));
        // Larger roads and those that are seen from farther away are there anyway.
        let asked = |s: &Self, k: u32| s.lines[k as usize].class == s.rules.chosen && s.lines[k as usize].rank == rank;
        let key = |k: u32| (asked(self, k), Reverse(whole[of[k as usize] as usize] as u32), of[k as usize], k);
        order.sort_unstable_by_key(|k| key(*k));
        // Every bit of the way: where it is, its direction as one of eight bits, and its length.
        let along = |s: &Self, k: u32, f: &mut dyn FnMut(Pt, u8, f32)| {
            for w in s.line(k as usize).windows(2) {
                let (dx, dy) = (w[1].x - w[0].x, w[1].y - w[0].y);
                let n = 2 * dx.abs().max(dy.abs()) / apart + 1;
                let (x, y) = if dy < 0 { (-dx as f32, -dy as f32) } else { (dx as f32, dy as f32) };
                let turn = (libm::atan2f(y, x) * (8.0 / core::f32::consts::PI)) as u32 & 7;
                let len = libm::hypotf(x, y) / n as f32;
                (0..n).for_each(|i| f(Pt::new(w[0].x + dx * (2 * i + 1) / (2 * n), w[0].y + dy * (2 * i + 1) / (2 * n)), 1 << turn, len));
            }
        };
        let at = |x: i32, y: i32| ((y / apart).clamp(0, cells - 1) * cells + (x / apart).clamp(0, cells - 1)) as usize;
        for one in order.chunk_by(|a, b| of[*a as usize] == of[*b as usize]) {
            if asked(self, one[0]) {
                let (mut all, mut beside) = (0.0, 0.0);
                one.iter().for_each(|k| along(self, *k, &mut |p, d, len| {
                    all += len;
                    if taken[at(p.x, p.y)] & (d | d.rotate_left(1) | d.rotate_right(1)) != 0 {
                        beside += len;
                    }
                }));
                if beside > 0.5 * all {
                    one.iter().for_each(|k| self.lines[*k as usize].rank = less);
                    continue;
                }
            }
            let q = apart / 4;
            one.iter().for_each(|k| along(self, *k, &mut |p, d, _| [(-q, -q), (q, -q), (-q, q), (q, q)].iter().for_each(|(x, y)| taken[at(p.x + x, p.y + y)] |= d)));
        }
        Ok(())
    }

    /// The tile of the overview in this column and row: `base` is what it was, and keeps all but its roads.
    fn tile(&self, col: u32, row: u32, base: &[u8]) -> Result<Vec<u8>, NoRoom> {
        let mine = row * self.side + col;
        let (shift, half) = (self.rules.shift, 1 << (self.rules.shift - 1));
        let o = Pt::new((col << shift) as i32 * TILE, (row << shift) as i32 * TILE);
        let mut kinds: BTreeMap<(Class, u8), Vec<(u32, u32, u32)>> = BTreeMap::new();
        let mut pts: Vec<Pt> = Vec::new();
        for l in self.lines.iter().filter(|l| l.tile == mine && l.rank > 1) {
            // What links two roads looks like one.
            let class = if l.class < Class::Cycleway || l.class < self.rules.chosen && l.class != Class::Cycleway { self.rules.chosen } else { l.class };
            let k = kinds.entry((class, l.flags | ((l.rank > 2) as u8 * flag::MAIN))).or_default();
            room(&mut pts, (l.to - l.from) as usize)?;
            room(k, 1)?;
            let from = pts.len() as u32;
            for p in &self.pts[l.from as usize..l.to as usize] {
                let q = Pt::new((p.x - o.x + half) >> shift, (p.y - o.y + half) >> shift);
                if pts.len() as u32 == from || pts[pts.len() - 1] != q {
                    pts.push(q);
                }
            }
            if pts.len() as u32 > from + 1 { k.push((0, from, pts.len() as u32)) } else { pts.truncate(from as usize) }
        }
        let (mut out, mut thin, mut joiner, mut line) = (TileOut::default(), Thin::default(), Joiner::default(), Vec::new());
        for ((class, flags), parts) in &kinds {
            joiner.join(&pts, parts, false, |l| {
                line.clear();
                room(&mut line, l.len())?;
                thin.room(l.len())?;
                thin.tile_line(l, self.rules.tolerance, &mut line);
                out.way(*class, *flags, "", "", &line);
                Ok(())
            })?;
        }
        let roads = out.finish()?;
        let mut all = others(base).ok_or(NoRoom)?;
        // It has no texts, which its first byte says.
        let more = roads.get(1..).unwrap_or(&[]);
        room(&mut all, more.len())?;
        all.extend_from_slice(more);
        Ok(if all.len() > 1 { all } else { Vec::new() })
    }
}

/// What links roads close up, for the detailed tiles: which tile, by column and row, and what to add to it. It is written as
/// a name without a name, which nobody else takes for a road.
impl Overview {
    fn links(&self) -> BTreeMap<(u32, u32), Vec<u8>> {
        let mut out: BTreeMap<(u32, u32), Vec<u8>> = BTreeMap::new();
        for (k, l) in self.lines.iter().enumerate().filter(|(_, l)| l.rank > 0 && l.class < Class::Cycleway) {
            let p = self.line(k);
            // Both ends may lie on an edge, but not all of it.
            let m = p[p.len() / 2];
            let q = p[p.len() / 2 - 1];
            let (c, r) = (((m.x + q.x) / 2 / TILE) as u32, ((m.y + q.y) / 2 / TILE) as u32);
            let mut t = TileOut::default();
            let o = Pt::new(c as i32 * TILE, r as i32 * TILE);
            let p: Vec<(i32, i32)> = p.iter().map(|p| (p.x - o.x, p.y - o.y)).collect();
            t.line(l.class, flag::LABEL, "", "", &p);
            if let Ok(b) = t.finish() {
                out.entry((c, r)).or_default().extend_from_slice(&b[1..]);
            }
        }
        out
    }
}

/// Makes the roads of all tiles of the overview anew. `grids`: of the finer tiles, and of those. `side`: how many to look
/// at in one go; the more, the better it is known how long the roads are, and the more memory it takes. `read` gives the
/// tiles of both levels, `write` takes the new ones. With `whole`, a detailed tile that is not there has nothing in it;
/// otherwise it may only be missing, and then the overview stays as it is there. With `close`, the detailed tiles get new
/// ones too, in which the links between roads are marked.
pub fn improve(grids: [Grid; 2], side: u32, (whole, close): (bool, bool), read: &mut dyn FnMut(usize, u32, u32) -> Option<Vec<u8>>, write: &mut dyn FnMut(usize, u32, u32, Vec<u8>)) {
    let [fine, g] = grids;
    let rules = match fine.zoom.checked_sub(g.zoom) {
        Some(2) => &NEAR,
        Some(3) => &FAR,
        _ => return,
    };
    let finer = side << rules.shift;
    if side == 0 {
        return;
    }
    for wy in (g.y0..g.y0 + g.rows).step_by(side as usize) {
        for wx in (g.x0..g.x0 + g.cols).step_by(side as usize) {
            let shift = crate::geo::WORLD_BITS - g.zoom as u32;
            let middle = Pt::new((((wx << 1) + side) << (shift - 1)) as i32, (((wy << 1) + side) << (shift - 1)) as i32);
            let mut o = Overview::new(rules, side, middle.metres_per_unit() * (1 << (shift - rules.shift - EXTENT_BITS)) as f32);
            let mut all = |from: Class| {
                (o.pts, o.lines) = (Vec::new(), Vec::new());
                for row in 0..finer {
                    for col in 0..finer {
                        match read(0, (wx << rules.shift) + col, (wy << rules.shift) + row) {
                            Some(t) => o.add(col, row, from, &t).ok()?,
                            None if whole => {}
                            None => return None,
                        }
                    }
                }
                o.choose(close).ok()
            };
            // In the middle of a large city there may be too little memory for all footpaths.
            let most = if rules.shift == 2 { Class::Path } else { Class::Minor };
            if all(most).is_none() && all(Class::Cycleway.max(most)).is_none() {
                continue;
            }
            for (y, x) in (wy..(wy + side).min(g.y0 + g.rows)).flat_map(|y| (wx..(wx + side).min(g.x0 + g.cols)).map(move |x| (y, x))) {
                let base = read(1, x, y).unwrap_or_default();
                if let Ok(t) = o.tile(x - wx, y - wy, &base) {
                    write(1, x, y, t);
                }
            }
            for ((c, r), more) in if close { o.links() } else { BTreeMap::new() } {
                let (x, y) = ((wx << rules.shift) + c, (wy << rules.shift) + r);
                if let Some(mut t) = read(0, x, y) {
                    t.extend_from_slice(&more);
                    write(0, x, y, t);
                }
            }
        }
    }
}

/// The part of a line that is in the tile.
fn within(a: Pt, b: Pt) -> Option<(Pt, Pt)> {
    let inside = |p: Pt| (0..=TILE).contains(&p.x) && (0..=TILE).contains(&p.y);
    if inside(a) && inside(b) {
        return Some((a, b));
    }
    let (dx, dy) = ((b.x - a.x) as f32, (b.y - a.y) as f32);
    let (mut t0, mut t1) = (0f32, 1f32);
    for (d, from) in [(dx, a.x), (dy, a.y)] {
        let (lo, hi) = (-from as f32, (TILE - from) as f32);
        if d == 0.0 {
            if lo > 0.0 || hi < 0.0 {
                return None;
            }
            continue;
        }
        let (u, v) = (lo / d, hi / d);
        (t0, t1) = (t0.max(u.min(v)), t1.min(u.max(v)));
    }
    let on = |t: f32| Pt::new((a.x + libm::roundf(dx * t) as i32).clamp(0, TILE), (a.y + libm::roundf(dy * t) as i32).clamp(0, TILE));
    (t0 < t1).then(|| (if t0 > 0.0 { on(t0) } else { a }, if t1 < 1.0 { on(t1) } else { b }))
}
/// Whether a line passes within `meets` of a point.
fn touches(p: Pt, a: Pt, b: Pt, meets: i32) -> bool {
    if p.x + meets < a.x.min(b.x) || p.x - meets > a.x.max(b.x) || p.y + meets < a.y.min(b.y) || p.y - meets > a.y.max(b.y) {
        return false;
    }
    let (dx, dy, x, y) = (b.x - a.x, b.y - a.y, p.x - a.x, p.y - a.y);
    let (along, len2) = (x * dx + y * dy, dx * dx + dy * dy);
    if along <= 0 {
        x * x + y * y <= meets * meets
    } else if along >= len2 {
        (x - dx) * (x - dx) + (y - dy) * (y - dy) <= meets * meets
    } else {
        let away = (x * dy - y * dx) as f32;
        away * away <= (meets * meets) as f32 * len2 as f32
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::build::Grid;
    use alloc::vec;

    const PATH: Class = Class::Path;
    type Road<'a> = (Class, u8, &'a [(i32, i32)]);

    /// One tile of the overview, about 25 m to a hundred steps of the detailed ones, from roads given in steps of those.
    fn made(roads: &[Road], close: bool) -> (Tile, Vec<Vec<u8>>) {
        drawn(roads, close, |_, _| 0)
    }
    /// The same, with each tile drawing the roads so many steps lower than they are: by its column and its row.
    fn drawn(roads: &[Road], close: bool, lower: impl Fn(i32, i32) -> i32) -> (Tile, Vec<Vec<u8>>) {
        let grids = [Grid { zoom: 14, x0: 8000, y0: 5600, cols: 4, rows: 4 }, Grid { zoom: 12, x0: 2000, y0: 1400, cols: 1, rows: 1 }];
        let mut fine: Vec<Vec<u8>> = (0..16)
            .map(|i| {
                let mut t = TileOut::default();
                for (c, f, p) in roads {
                    // With the overlap that the tiles have.
                    let p: Vec<(i32, i32)> = p.iter().map(|p| (p.0 - i % 4 * TILE, p.1 - i / 4 * TILE + lower(i % 4, i / 4))).collect();
                    for w in p.windows(2) {
                        if let Some((a, b)) = within(Pt::new(w[0].0, w[0].1), Pt::new(w[1].0, w[1].1)) {
                            t.line(*c, *f, "", "", &[(a.x, a.y), (b.x, b.y)]);
                        }
                    }
                }
                t.finish().unwrap()
            })
            .collect();
        let old = fine.clone();
        let mut base = TileOut::default();
        base.area(Class::Water, &[vec![(10, 10), (400, 10), (400, 400)]]);
        base.line(Class::Secondary, flag::LABEL, "Lake Road", "D7", &[(500, 500), (900, 900)]);
        base.line(Class::Secondary, 0, "", "", &[(0, 0), (4000, 4000)]);
        let base = base.finish().unwrap();
        let mut out = Vec::new();
        improve(grids, 1, (true, close), &mut |l, x, y| if l == 1 { Some(base.clone()) } else { Some(old[((y - 5600) * 4 + x - 8000) as usize].clone()).filter(|t| !t.is_empty()) }, &mut |l, x, y, t| {
            if l == 1 { out = t } else { fine[((y - 5600) * 4 + x - 8000) as usize] = t }
        });
        (Tile::decode(&out), fine)
    }
    /// The lines of one class, with whether they are among the long ones.
    fn seen(t: &Tile, c: Class) -> Vec<(bool, (i16, i16), (i16, i16))> {
        t.features.iter().filter(|f| f.class == c).map(|f| (f.flags & flag::MAIN != 0, t.ring(f.rings.0)[0], *t.ring(f.rings.0).last().unwrap())).collect()
    }

    #[test]
    fn a_lane_over_an_edge_at_a_flat_angle_is_one_lane() {
        // 2.5 km, over the edge between two rows of tiles in the middle. One step up or down is fifty along the edge.
        let lane: Road = (Class::Minor, 0, &[(3300, 4036), (9300, 4156)]);
        for lower in [0, 1, -1] {
            let (t, _) = drawn(&[lane], false, |_, row| if row == 1 { lower } else { 0 });
            let v = seen(&t, Class::Minor);
            assert!(v.len() == 1 && v[0].0, "{lower}: {v:?}");
        }
        // Two lanes that end at the edge far from each other stay two, and too short to be seen from far away.
        let (t, _) = made(&[(Class::Minor, 0, &[(3300, 4036), (6100, 4096)]), (Class::Minor, 0, &[(6700, 4096), (9300, 4156)])], false);
        assert!(seen(&t, Class::Minor).iter().all(|s| !s.0));
    }

    #[test]
    fn long_lanes_are_seen_from_farther_away_and_short_ones_not_at_all() {
        // 0.42 m a step: 4 km straight on over three junctions, then streets of 600 m and of 150 m beside it.
        let (t, _) = made(
            &[
                (Class::Minor, 0, &[(3000, 5000), (6000, 5000)]),
                (Class::Minor, 0, &[(6000, 5000), (9000, 5100)]),
                (Class::Minor, 0, &[(9000, 5100), (12500, 5000)]),
                (Class::Minor, 0, &[(6000, 5000), (6000, 6400)]),
                (Class::Minor, 0, &[(9000, 5100), (9000, 5400)]),
                // Two cycleways at a right angle are 4 km together, across a street between them; a third is alone.
                (Class::Cycleway, 0, &[(9000, 9000), (14000, 9000)]),
                (PATH, 0, &[(14000, 9000), (14000, 9060)]),
                (Class::Cycleway, 0, &[(14000, 9060), (14000, 14000)]),
                (Class::Cycleway, 0, &[(2000, 9000), (3500, 9000)]),
            ],
            false,
        );
        let v = seen(&t, Class::Minor);
        assert_eq!(v.iter().filter(|l| l.0 && l.2 .0 - l.1 .0 > 2000).count(), 1, "one long line: {v:?}");
        assert_eq!(v.iter().filter(|l| !l.0).count(), 1, "and one short one: {v:?}");
        let v = seen(&t, Class::Cycleway);
        assert!(v.iter().all(|l| l.0 && l.1 .0 > 2000) && v.len() >= 2, "{v:?}");
        // All but its roads is as it was.
        assert!(t.features.iter().any(|f| f.class == Class::Water) && t.features.iter().any(|f| t.text(f.name) == Some("Lake Road")));
        assert_eq!(seen(&t, Class::Secondary).len(), 1, "only its name");
    }

    #[test]
    fn of_streets_side_by_side_only_some_stay() {
        // Twenty of 2 km, 40 m from each other, with a main road beside the first, and three across them.
        let long: Vec<[(i32, i32); 2]> = (0..20).map(|i| [(3000, 3000 + 100 * i), (8000 + 10 * i, 3000 + 100 * i)]).collect();
        let across: Vec<[(i32, i32); 2]> = (0..3).map(|i| [(4000 + 1500 * i, 1000), (4000 + 1500 * i, 6000)]).collect();
        let mut roads: Vec<Road> = long.iter().chain(&across).map(|l| (Class::Minor, 0, &l[..])).collect();
        roads.push((Class::Tertiary, 0, &[(1000, 2950), (12000, 2950)]));
        let (t, _) = made(&roads, false);
        let v = seen(&t, Class::Minor);
        let flat = |l: &&(bool, (i16, i16), (i16, i16))| (l.1 .1 - l.2 .1).abs() < 20 && (l.1 .0 - l.2 .0).abs() > 600;
        let (near, far) = (v.iter().filter(flat).count(), v.iter().filter(flat).filter(|l| l.0).count());
        assert!((5..=10).contains(&near) && (2..=5).contains(&far), "{near} {far}");
        assert_eq!(v.iter().filter(|l| l.0 && (l.1 .1 - l.2 .1).abs() > 600).count(), 3, "those across are not beside anything: {v:?}");
        assert!(v.iter().filter(flat).filter(|l| l.0).all(|l| l.1 .1 > 780), "none along the main road: {v:?}");
    }

    #[test]
    fn slip_roads_are_no_motorways() {
        let (t, _) = made(
            &[
                (Class::Motorway, 0, &[(0, 8000), (6000, 8000)]),
                (Class::Motorway, 0, &[(6000, 8000), (16384, 8000)]),
                (Class::Motorway, 0, &[(6000, 8000), (6800, 8300), (7000, 8800)]),
                (Class::Secondary, 0, &[(7000, 3000), (7000, 14000)]),
            ],
            true,
        );
        let v = seen(&t, Class::Motorway);
        assert!(!v.is_empty() && v.iter().all(|l| l.1 .1 == l.2 .1), "{v:?}");
    }

    /// The view from farthest away: 64 tiles become one.
    #[test]
    fn a_road_over_a_pass_is_seen_from_farthest_away() {
        let grids = [Grid { zoom: 12, x0: 2112, y0: 1456, cols: 8, rows: 8 }, Grid { zoom: 9, x0: 264, y0: 182, cols: 1, rows: 1 }];
        let mut t = [(); 3].map(|_| TileOut::default());
        // 1.7 m a step. A main road, 10 km over a pass that end 700 m from it, a village street between them, and one of 2 km.
        t[0].line(Class::Secondary, 0, "", "", &[(0, 3000), (4096, 3000)]);
        t[0].line(Class::Minor, 0, "", "", &[(1000, 3000), (1000, 2600)]);
        t[0].line(Class::Tertiary, 0, "", "", &[(1000, 2600), (1000, 0)]);
        t[0].line(Class::Tertiary, 0, "", "", &[(3000, 3000), (3000, 4000)]);
        t[1].line(Class::Tertiary, 0, "", "", &[(1000, 4096), (1000, 0)]);
        t[2].line(Class::Minor, flag::MAIN, "", "", &[(100, 100), (4000, 4000)]);
        let t = t.map(|t| t.finish().unwrap());
        let mut out = Vec::new();
        improve(grids, 1, (true, false), &mut |l, x, y| match (l, x.wrapping_sub(2112), y.wrapping_sub(1456)) {
            (1, ..) => None,
            (_, 3, 4) => Some(t[0].clone()),
            (_, 3, 2 | 3) => Some(t[1].clone()),
            (_, 6, 6) => Some(t[2].clone()),
            _ => None,
        }, &mut |l, x, y, t| {
            assert_eq!((l, x, y), (1, 264, 182));
            out = t;
        });
        let t = Tile::decode(&out);
        let v = seen(&t, Class::Tertiary);
        // The pass and what leads to it, and nothing else.
        assert!(v.iter().all(|l| l.0 && (l.1 .0 - 1661).abs() < 4 && (l.2 .0 - 1661).abs() < 4), "{v:?}");
        let (from, to) = (v.iter().map(|l| l.1 .1.min(l.2 .1)).min().unwrap(), v.iter().map(|l| l.1 .1.max(l.2 .1)).max().unwrap());
        assert_eq!((from, to), (1024, 2048 + 375));
        assert!(seen(&t, Class::Secondary).len() == 1 && seen(&t, Class::Minor).is_empty());
    }

    #[test]
    fn a_road_that_goes_on_does_not_end_in_the_air() {
        // Two main roads with a gap of 200 m, which a street, a path, or a path for walkers closes.
        for (class, flags, linked) in [(Class::Minor, 0, true), (Class::Service, 0, true), (PATH, 0, true), (PATH, flag::NO_BIKES, false)] {
            let roads: [Road; 3] = [
                (Class::Tertiary, 0, &[(1000, 8000), (7000, 8000)]),
                (class, flags, &[(7000, 8000), (7300, 8200), (7500, 8200)]),
                (Class::Tertiary, 0, &[(7500, 8200), (15000, 8200)]),
            ];
            let (t, fine) = made(&roads, true);
            let v = seen(&t, Class::Minor);
            assert_eq!(v.len(), linked as usize, "{class:?}");
            assert!(v.iter().all(|l| l.0), "it is seen as long as the roads are");
            // Close up it is marked, unless it is a street that is shown anyway.
            let marks: usize = fine.iter().map(|t| Tile::decode(t).features.iter().filter(|f| crate::shown::link(f)).count()).sum();
            assert_eq!(marks > 0, linked && class < Class::Cycleway, "{class:?}");
        }
        // A real dead end stays one, and what is 2 km long is no link.
        let (t, _) = made(&[(Class::Tertiary, 0, &[(1000, 8000), (7000, 8000)]), (PATH, 0, &[(7000, 8000), (7300, 8300)])], true);
        assert!(seen(&t, Class::Minor).is_empty());
        let (t, _) = made(&[(Class::Tertiary, 0, &[(1000, 8000), (4000, 8000)]), (Class::Service, 0, &[(4000, 8000), (9500, 8000)]), (Class::Tertiary, 0, &[(9500, 8000), (15000, 8000)])], true);
        assert!(seen(&t, Class::Minor).is_empty());
    }

    #[test]
    fn a_road_across_tiles_is_one_and_may_be_long_beyond_them() {
        // 340 m to the edge of all that is known: nobody knows how long it is.
        let (t, _) = made(&[(Class::Minor, 0, &[(15500, 3000), (4 * TILE, 3000)]), (Class::Minor, 0, &[(2000, 12000), (2000, 13000)])], false);
        let v = seen(&t, Class::Minor);
        assert!(v.iter().any(|l| l.0 && l.2 .0.max(l.1 .0) as i32 == TILE), "{v:?}");
        assert_eq!(v.len(), 2);
    }

    #[test]
    fn what_is_missing_or_damaged_does_no_harm() {
        let grids = [Grid { zoom: 14, x0: 8000, y0: 5600, cols: 4, rows: 4 }, Grid { zoom: 12, x0: 2000, y0: 1400, cols: 1, rows: 1 }];
        let mut n = 0;
        improve(grids, 1, (false, true), &mut |l, _, _| (l == 1).then(Vec::new), &mut |_, _, _, _| n += 1);
        assert_eq!(n, 0, "half a map keeps its overview");
        let mut road = TileOut::default();
        road.line(Class::Minor, 0, "", "", &[(0, 0), (4000, 4000), (0, 4096)]);
        let good = road.finish().unwrap();
        for i in 0..good.len() {
            for v in [0, 1, 127, 255] {
                let mut bad = good.clone();
                bad[i] = v;
                improve(grids, 1, (true, true), &mut |_, _, _| Some(bad.clone()), &mut |_, _, _, t| drop(Tile::decode(&t)));
            }
        }
        // Nothing at all, and levels that do not belong together.
        improve(grids, 1, (true, true), &mut |_, _, _| None, &mut |_, _, _, t| assert!(t.is_empty()));
        improve([grids[1], grids[1]], 1, (true, true), &mut |_, _, _| unreachable!(), &mut |_, _, _, _| unreachable!());
        assert!(within(Pt::new(-10, 5), Pt::new(-10, 50)).is_none() && within(Pt::new(-10, 10), Pt::new(10, 10)) == Some((Pt::new(0, 10), Pt::new(10, 10))));
    }
}
