//! The roads that somebody has ridden, as thin lines on the map. For every square of the map there is one small file, to which
//! each ride is added once. A road that is in it already is not added again, in whichever direction it was ridden: so the file
//! grows with the roads and not with the rides.
//!
//! ```text
//! "VRDN" u8 version (1), u8[3] zero, u32 x, u32 y (the square)
//! 2 x { u32 lines, u32 points }: first those for a map that is zoomed out, then the exact ones
//! 2 x { lines x u16 points of the line, points x { u16 x, u16 y } }: 65536 steps along each side of the square
//! ```
use crate::build::simplify;
use crate::geo::{closest_on_segment, Pt, Rect, WORLD_BITS};
use crate::map::ReadAt;
use crate::memory::{self, NoRoom};
use crate::online::{square_at, square_bounds, SQUARE_ZOOM};
use crate::raster::{Canvas, P};
use crate::render::View;
use crate::theme::Theme;
use crate::dev::Setting;
use crate::net::Request;
use crate::ui::App;
use alloc::{boxed::Box, vec, vec::Vec};

const HEAD: usize = 32;
/// World units in a step.
const STEP_BITS: u32 = WORLD_BITS - SQUARE_ZOOM as u32 - 16;
/// More points than this are not kept of a square: some 5000 km of roads.
const MOST: usize = 60_000;
/// A line is cut after so many points, so that those far from the screen are passed over quickly.
const LONG: usize = 64;

/// How far a recording may be off the same road recorded before. Two roads as close as this look like one on the map.
const SAME_M: f32 = 20.0;
/// Between two places of a ride that are looked at.
const EVERY_M: f32 = 12.0;
/// A ride is looked at in stretches of this length: a later one finds what an earlier one has added, where somebody turns back.
const STRETCH_M: f32 = 600.0;
/// Away from every known road for less than this: a poor position, and no new road.
const LEAST_NEW_M: f32 = 60.0;
/// On a known road for less than this: it was only crossed.
const LEAST_KNOWN_M: f32 = 80.0;
/// Two points farther apart have nothing between them: a tunnel, a ferry, or a recording that was switched off.
const GAP_M: f32 = 400.0;
/// How exact the lines are, and those for a map that is zoomed out.
const EXACT_M: f32 = 5.0;
const ROUGH_M: f32 = 24.0;
/// From here on the rough ones do: they are off by about a pixel.
const ROUGH_FROM: f32 = 20.0;

type At = [u16; 2];

/// Many lines, one after the other.
#[derive(Default, Clone, PartialEq, Debug)]
struct Lines {
    counts: Vec<u16>,
    pts: Vec<At>,
}
impl Lines {
    fn each(&self) -> impl Iterator<Item = &[At]> {
        let mut at = 0;
        self.counts.iter().map(move |n| {
            at += *n as usize;
            &self.pts[at - *n as usize..at]
        })
    }
    fn push(&mut self, line: &[At]) -> Result<(), NoRoom> {
        memory::push(&mut self.counts, line.len() as u16)?;
        memory::room(&mut self.pts, line.len())?;
        self.pts.extend_from_slice(line);
        Ok(())
    }
    fn write<E>(&self, put: &mut impl FnMut(&[u8]) -> Result<(), E>) -> Result<(), E> {
        let mut b = Vec::with_capacity(4 << 10);
        for v in self.counts.iter().chain(self.pts.iter().flatten()) {
            b.extend(v.to_le_bytes());
            if b.len() >= 4 << 10 {
                put(&b)?;
                b.clear();
            }
        }
        put(&b)
    }
    fn size(&self) -> usize {
        2 * self.counts.len() + 4 * self.pts.len()
    }
}

/// Reads so many numbers from a place in a file; false if they are not there.
fn numbers(file: &dyn ReadAt, mut at: u32, mut n: usize, mut each: impl FnMut(u16)) -> bool {
    let mut b = [0u8; 1024];
    while n > 0 {
        let b = &mut b[..(2 * n).min(1024)];
        if !file.read_at(at, b) {
            return false;
        }
        b.as_chunks::<2>().0.iter().for_each(|v| each(u16::from_le_bytes(*v)));
        at += b.len() as u32;
        n -= b.len() / 2;
    }
    true
}

/// Where the rough and the exact lines are in a file, how many there are, and how many points.
#[derive(Clone, Copy)]
struct Table([(u32, usize, usize); 2]);
impl Table {
    /// `None` if this is no such file, or not that of this square.
    fn read(file: &dyn ReadAt, square: (u32, u32)) -> Option<Self> {
        let mut h = [0u8; HEAD];
        if !file.read_at(0, &mut h) {
            return None;
        }
        let n = |i: usize| u32::from_le_bytes([h[i], h[i + 1], h[i + 2], h[i + 3]]);
        let [a, b] = [16, 24].map(|i| (n(i) as usize, n(i + 4) as usize));
        let good = h.starts_with(b"VRDN\x01") && (n(8), n(12)) == square && [a, b].iter().all(|k| k.0 <= k.1 && k.1 <= 2 * MOST);
        good.then(|| Self([(HEAD as u32, a.0, a.1), ((HEAD + 2 * a.0 + 4 * a.1) as u32, b.0, b.1)]))
    }
    /// `None` if the file is damaged.
    fn lines(&self, file: &dyn ReadAt, which: usize) -> Result<Option<Lines>, NoRoom> {
        let (at, lines, points) = self.0[which];
        let mut l = Lines::default();
        memory::exactly(&mut l.counts, lines)?;
        memory::exactly(&mut l.pts, points)?;
        let mut x = None;
        let there = numbers(file, at, lines, |n| l.counts.push(n))
            && numbers(file, at + 2 * lines as u32, 2 * points, |v| match x.take() {
                Some(x) => l.pts.push([x, v]),
                None => x = Some(v),
            });
        let sum: usize = l.counts.iter().map(|n| *n as usize).sum();
        Ok((there && sum == points).then_some(l))
    }
}

/// Which pieces of lines are near a place: for each of 64 x 64 fields the last one of them, and for each piece the one before.
struct Near {
    last: Vec<u32>,
    pieces: Vec<(u32, u32)>,
}
const FIELD_BITS: u32 = 10;
const FIELDS: usize = 1 << (16 - FIELD_BITS);
const NONE: u32 = u32::MAX;
impl Near {
    fn fields(a: At, b: At) -> impl Iterator<Item = usize> {
        let of = |v: u16| (v >> FIELD_BITS) as usize;
        let (x0, x1, y0, y1) = (of(a[0].min(b[0])), of(a[0].max(b[0])), of(a[1].min(b[1])), of(a[1].max(b[1])));
        (y0..=y1).flat_map(move |y| (x0..=x1).map(move |x| y * FIELDS + x))
    }
    /// The piece that begins with this point.
    fn add(&mut self, point: usize, a: At, b: At) -> Result<(), NoRoom> {
        for f in Self::fields(a, b) {
            memory::push(&mut self.pieces, (point as u32, self.last[f]))?;
            self.last[f] = self.pieces.len() as u32 - 1;
        }
        Ok(())
    }
}

/// All roads of a square, while a ride is added.
pub struct Square {
    square: (u32, u32),
    corner: Pt,
    metres_per_unit: f32,
    lines: Lines,
    near: Near,
}

impl Square {
    /// Takes over what is in the file, if there is one. One that is damaged is as good as none.
    pub fn open(square: (u32, u32), file: Option<&dyn ReadAt>) -> Result<Self, NoRoom> {
        let b = square_bounds(square);
        let table = file.and_then(|f| Some((f, Table::read(f, square)?)));
        let lines = table.map_or(Ok(None), |(f, t)| t.lines(f, 1))?.unwrap_or_default();
        let near = Near { last: vec![NONE; FIELDS * FIELDS], pieces: Vec::new() };
        Ok(Self { square, corner: Pt::new(b.x0, b.y0), metres_per_unit: Pt::new((b.x0 + b.x1) / 2, (b.y0 + b.y1) / 2).metres_per_unit(), lines, near })
    }
    fn step(&self, p: Pt) -> At {
        [p.x - self.corner.x, p.y - self.corner.y].map(|v| (v >> STEP_BITS).clamp(0, 0xffff) as u16)
    }
    fn point(&self, a: At) -> Pt {
        at(self.corner, a)
    }

    /// Adds the part of a ride that is in this square, as far as its roads are new.
    pub fn add(&mut self, ride: &[Pt]) -> Result<(), NoRoom> {
        let b = square_bounds(self.square);
        // Only what is near this ride can be the same road.
        let mut around = Rect::EMPTY;
        ride.iter().filter(|p| b.contains(**p)).for_each(|p| around.add(*p));
        if around == Rect::EMPTY {
            return Ok(());
        }
        let far = (GAP_M / self.metres_per_unit) as i32;
        let around = Rect { x0: around.x0 - far, y0: around.y0 - far, x1: around.x1 + far, y1: around.y1 + far };
        let mut from = 0;
        for i in 0..self.lines.counts.len() {
            let to = from + self.lines.counts[i] as usize;
            for k in from..to.saturating_sub(1) {
                let (a, b) = (self.lines.pts[k], self.lines.pts[k + 1]);
                let (mut r, p, q) = (Rect::EMPTY, self.point(a), self.point(b));
                r.add(p);
                r.add(q);
                if r.intersects(&around) {
                    self.near.add(k, a, b)?;
                }
            }
            from = to;
        }

        let (every, gap) = (EVERY_M / self.metres_per_unit, GAP_M / self.metres_per_unit);
        let mut stretch: Vec<Pt> = Vec::new();
        // Whether its first place is on a new road, if that is decided already.
        let mut begins = None;
        for w in ride.windows(2) {
            let piece = if w[0].units_to(w[1]) > gap { None } else { within(&b, w[0], w[1]) };
            let Some((p, q)) = piece else {
                self.stretch(&stretch, begins.take(), true)?;
                stretch.clear();
                continue;
            };
            let last = *stretch.last().unwrap_or(&p);
            if stretch.is_empty() {
                stretch.push(p);
            }
            let steps = last.units_to(q) / every;
            // It ends at the edge of the square, and the next file goes on from there.
            if steps < 1.0 && b.contains(w[1]) {
                continue;
            }
            let n = libm::ceilf(steps).max(1.0);
            stretch.extend((1..=n as usize).map(|i| last.lerp(q, i as f32 / n)));
            if stretch.len() as f32 > STRETCH_M / EVERY_M {
                let (from, new) = self.stretch(&stretch, begins, false)?;
                begins = Some(new);
                stretch.drain(..from);
            }
        }
        self.stretch(&stretch, begins, true).map(drop)
    }

    fn is_known(&self, p: Pt) -> bool {
        let near = SAME_M / self.metres_per_unit;
        let n = near as i32;
        let (a, b) = (self.step(Pt::new(p.x - n, p.y - n)), self.step(Pt::new(p.x + n, p.y + n)));
        Near::fields(a, b).any(|f| {
            let mut i = self.near.last[f];
            while let Some((k, before)) = self.near.pieces.get(i as usize) {
                let k = *k as usize;
                if closest_on_segment(p, self.point(self.lines.pts[k]), self.point(self.lines.pts[k + 1])).1 < near {
                    return true;
                }
                i = *before;
            }
            false
        })
    }

    /// Adds what is new of a stretch. Returns where the next one has to begin, and whether that is on a new road.
    fn stretch(&mut self, way: &[Pt], begins: Option<bool>, last: bool) -> Result<(usize, bool), NoRoom> {
        if way.len() < 2 {
            return Ok((0, begins.unwrap_or(true)));
        }
        let mut new: Vec<bool> = way.iter().map(|p| !self.is_known(*p)).collect();
        new[0] = begins.unwrap_or(new[0]);
        settle(&mut new, true, LEAST_NEW_M / EVERY_M);
        settle(&mut new, false, LEAST_KNOWN_M / EVERY_M);
        // What has only just begun at the end is decided with the next stretch.
        let end = new.iter().rposition(|n| *n != new[new.len() - 1]).map_or(0, |i| i + 1);
        let decided = if !last && end > 0 && ((new.len() - end) as f32) < LEAST_KNOWN_M / EVERY_M { end } else { new.len() };
        for (from, to) in runs(&new[..decided], true) {
            // From the road that is known already, and up to it.
            let to = if to == decided && !last { to } else { (to + 1).min(way.len()) };
            let line = simplify(&way[from.saturating_sub(1)..to], EXACT_M / self.metres_per_unit);
            let line: Vec<At> = line.into_iter().map(|p| self.step(p)).collect();
            self.put(&line)?;
        }
        Ok((decided - 1, new[decided - 1]))
    }

    fn put(&mut self, line: &[At]) -> Result<(), NoRoom> {
        if line.len() < 2 || self.lines.pts.len() + line.len() > MOST {
            return Ok(());
        }
        let goes_on = self.lines.pts.last() == line.first() && self.lines.counts.last().is_some_and(|n| *n as usize + line.len() <= LONG);
        let from = self.lines.pts.len() - goes_on as usize;
        if goes_on {
            memory::room(&mut self.lines.pts, line.len())?;
            self.lines.pts.extend_from_slice(&line[1..]);
            *self.lines.counts.last_mut().unwrap() += line.len() as u16 - 1;
        } else {
            self.lines.push(line)?;
        }
        line.windows(2).enumerate().try_for_each(|(i, w)| self.near.add(from + i, w[0], w[1]))
    }

    fn rough(&self) -> Result<Lines, NoRoom> {
        let mut out = Lines::default();
        for l in self.lines.each() {
            let l: Vec<Pt> = l.iter().map(|a| self.point(*a)).collect();
            let l: Vec<At> = simplify(&l, ROUGH_M / self.metres_per_unit).into_iter().map(|p| self.step(p)).collect();
            out.push(&l)?;
        }
        Ok(out)
    }

    /// The new file, piece by piece.
    pub fn write<E>(&self, mut put: impl FnMut(&[u8]) -> Result<(), E>) -> Result<Result<(), E>, NoRoom> {
        let rough = self.rough()?;
        let mut h = vec![b'V', b'R', b'D', b'N', 1, 0, 0, 0];
        let of = |l: &Lines| [l.counts.len() as u32, l.pts.len() as u32];
        [[self.square.0, self.square.1], of(&rough), of(&self.lines)].iter().flatten().for_each(|v| h.extend(v.to_le_bytes()));
        Ok(put(&h).and_then(|_| [&rough, &self.lines].into_iter().try_for_each(|l| l.write(&mut put))))
    }
    pub fn size(&self) -> usize {
        HEAD + 2 * self.lines.size()
    }
    pub fn is_empty(&self) -> bool {
        self.lines.pts.is_empty()
    }
}

fn at(corner: Pt, a: At) -> Pt {
    let [x, y] = a.map(|v| (v as i32) << STEP_BITS | 1 << (STEP_BITS - 1));
    Pt::new(corner.x + x, corner.y + y)
}

/// The part of a line that is in here; only whether one of its ends is.
fn within(b: &Rect, p: Pt, q: Pt) -> Option<(Pt, Pt)> {
    let to_edge = |p: Pt, q: Pt| {
        let (dx, dy) = p.delta(q);
        let part = |v: i32, d: f32, low: i32, high: i32| if d > 0.0 { (high - v) as f32 / d } else if d < 0.0 { (low - v) as f32 / d } else { 1.0 };
        let r = p.lerp(q, part(p.x, dx, b.x0, b.x1).min(part(p.y, dy, b.y0, b.y1)).clamp(0.0, 1.0));
        Pt::new(r.x.clamp(b.x0, b.x1), r.y.clamp(b.y0, b.y1))
    };
    match (b.contains(p), b.contains(q)) {
        (true, true) => Some((p, q)),
        (true, false) => Some((p, to_edge(p, q))),
        (false, true) => Some((to_edge(q, p), q)),
        (false, false) => None,
    }
}

/// Where such a run begins, and where the next one of the other kind does.
fn runs(v: &[bool], which: bool) -> Vec<(usize, usize)> {
    let mut out: Vec<(usize, usize)> = Vec::new();
    for i in (0..v.len()).filter(|i| v[*i] == which) {
        match out.last_mut().filter(|r| r.1 == i) {
            Some(r) => r.1 += 1,
            None => out.push((i, i + 1)),
        }
    }
    out
}
/// Runs shorter than this are taken for the other kind. Those at an end may go on beyond it.
fn settle(v: &mut [bool], which: bool, least: f32) {
    for (a, b) in runs(v, which) {
        if a > 0 && b < v.len() && ((b - a) as f32) < least {
            v[a..b].fill(!which);
        }
    }
}

/// The squares that a ride goes through.
pub fn squares_of(ride: &[Pt]) -> Vec<(u32, u32)> {
    let mut out = Vec::new();
    for s in ride.iter().map(|p| square_at(*p)) {
        if out.last() != Some(&s) && !out.contains(&s) {
            out.push(s);
        }
    }
    out
}

/// Lines ready to be drawn, each with the corner it does not go beyond at the upper left and at the lower right.
struct Ready {
    lines: Lines,
    bounds: Vec<(At, At)>,
}

/// The file of a square, of which that is read what is needed.
pub struct Sheet<'a> {
    square: (u32, u32),
    file: Box<dyn ReadAt + 'a>,
    /// A damaged one is not tried again and again.
    table: Option<Option<Table>>,
    ready: [Option<Ready>; 2],
    used: u32,
}
impl<'a> Sheet<'a> {
    pub fn new(square: (u32, u32), file: Box<dyn ReadAt + 'a>) -> Self {
        Self { square, file, table: None, ready: [None, None], used: 0 }
    }
    fn lines(&mut self, which: usize) -> Option<&Ready> {
        if self.ready[which].is_none() {
            let table = (*self.table.get_or_insert_with(|| Table::read(&*self.file, self.square)))?;
            // Without memory for it now there may be some for the next picture.
            let Some(lines) = table.lines(&*self.file, which).ok()? else {
                self.table = Some(None);
                return None;
            };
            let around = |l: &[At]| l.iter().fold(([u16::MAX; 2], [0; 2]), |(a, b), p| ([a[0].min(p[0]), a[1].min(p[1])], [b[0].max(p[0]), b[1].max(p[1])]));
            let mut bounds = Vec::new();
            memory::exactly(&mut bounds, lines.counts.len()).ok()?;
            bounds.extend(lines.each().map(around));
            self.ready[which] = Some(Ready { lines, bounds });
        }
        self.ready[which].as_ref()
    }
}

/// All roads that were ridden, for the map on the screen.
#[derive(Default)]
pub struct Ridden<'a> {
    sheets: Vec<Sheet<'a>>,
    clock: u32,
}
impl<'a> Ridden<'a> {
    pub fn new(sheets: Vec<Sheet<'a>>) -> Self {
        Self { sheets, clock: 0 }
    }
    /// Lets go of what it has read.
    pub fn forget(&mut self) {
        self.sheets.iter_mut().for_each(|s| s.ready = [None, None]);
    }
    /// How many points it has in memory.
    pub fn points(&self) -> usize {
        self.sheets.iter().flat_map(|s| s.ready.iter().flatten()).map(|r| r.lines.pts.len()).sum()
    }

    #[inline(never)]
    pub fn draw(&mut self, c: &mut Canvas, v: &View, th: &Theme) {
        self.clock = self.clock.wrapping_add(1);
        let (t, b, which) = (v.transform(), v.bounds(c.w, c.h, 6.0), (v.mpp < ROUGH_FROM) as usize);
        let width = (7.0 / v.mpp).clamp(1.2, 2.6);
        for s in self.sheets.iter_mut().filter(|s| square_bounds(s.square).intersects(&b)) {
            s.used = self.clock;
            // The other ones would only take memory.
            s.ready[1 - which] = None;
            let corner = square_bounds(s.square);
            let corner = Pt::new(corner.x0, corner.y0);
            let Some(r) = s.lines(which) else { continue };
            for (l, (low, high)) in r.lines.each().zip(&r.bounds) {
                let (p, q) = (at(corner, *low), at(corner, *high));
                if !b.intersects(&Rect { x0: p.x, y0: p.y, x1: q.x, y1: q.y }) {
                    continue;
                }
                let (mut last, n) = (None::<P>, l.len());
                let line = l.iter().enumerate().filter_map(|(i, a)| {
                    let p = t.pt(at(corner, *a));
                    if last.is_some_and(|l| (l.x - p.x).abs() + (l.y - p.y).abs() < 1.5) && i + 1 < n {
                        return None;
                    }
                    last = Some(p);
                    Some(Some(p))
                });
                c.path(line, width, th.ridden, 32);
            }
        }
        // What this picture did not need may be needed again soon, but not at any price.
        const KEEP: usize = 30_000;
        while self.points() > KEEP {
            let clock = self.clock;
            let old = self.sheets.iter_mut().filter(|s| s.used != clock && s.ready.iter().any(Option::is_some)).min_by_key(|s| s.used);
            let Some(s) = old else { break };
            s.ready = [None, None];
        }
    }
}

/// The rides are added one after the other, and between two of them the unit does whatever else there is to do.
#[derive(Default)]
pub(crate) struct Adding {
    asked: bool,
    open: bool,
    /// The rider has just switched it on, and waits for it.
    told: bool,
}

impl<'a> App<'a> {
    pub fn set_ridden(&mut self, sheets: Vec<Sheet<'a>>) {
        self.ridden = Ridden::new(sheets);
        self.dirty = true;
    }
    pub(crate) fn add_ridden(&mut self) {
        if self.settings.on(Setting::Ridden) && self.storage.is_some() && !core::mem::replace(&mut self.adding.asked, true) {
            self.send(Request::Ridden);
        }
    }
    pub(crate) fn on_ridden(&mut self, left: usize, new: bool, now: u32) {
        self.adding.asked = false;
        if !self.settings.on(Setting::Ridden) {
            return;
        }
        if new || !self.adding.open {
            self.adding.open = true;
            self.send(Request::OpenRidden);
        }
        if left > 0 {
            if core::mem::replace(&mut self.adding.told, false) {
                self.say(&if left == 1 { "Reading 1 more ride".into() } else { say!("Reading {} more rides", left) }, now);
            }
            self.add_ridden();
        }
    }
    pub(crate) fn ridden_switched(&mut self) {
        let on = self.settings.on(Setting::Ridden);
        (self.adding.open, self.adding.told) = (false, on);
        self.ridden = Ridden::default();
        self.add_ridden();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::raster::rgb;
    use crate::theme::DAY;

    struct Mem(Vec<u8>);
    impl ReadAt for Mem {
        fn read_at(&self, at: u32, buf: &mut [u8]) -> bool {
            self.0.get(at as usize..at as usize + buf.len()).map(|d| buf.copy_from_slice(d)).is_some()
        }
    }
    const HERE: (u32, u32) = (264, 182);
    /// So many metres east and south of the middle of the square.
    fn place(east: f32, south: f32) -> Pt {
        let b = square_bounds(HERE);
        let m = Pt::new((b.x0 + b.x1) / 2, (b.y0 + b.y1) / 2);
        let k = m.metres_per_unit();
        Pt::new(m.x + (east / k) as i32, m.y + (south / k) as i32)
    }
    /// Along these corners, with a point every seven metres.
    fn ride(corners: &[(f32, f32)]) -> Vec<Pt> {
        let mut v = vec![place(corners[0].0, corners[0].1)];
        for w in corners.windows(2) {
            let (dx, dy) = (w[1].0 - w[0].0, w[1].1 - w[0].1);
            let n = libm::ceilf(libm::hypotf(dx, dy) / 7.0) as usize;
            v.extend((1..=n).map(|i| place(w[0].0 + dx * i as f32 / n as f32, w[0].1 + dy * i as f32 / n as f32)));
        }
        v
    }
    fn after(rides: &[Vec<Pt>]) -> Square {
        let mut s = Square::open(HERE, None).unwrap();
        for r in rides {
            // Each time from the file, as on the unit.
            let old = Mem(file(&s));
            s = Square::open(HERE, Some(&old)).unwrap();
            s.add(r).unwrap();
        }
        s
    }
    fn file(s: &Square) -> Vec<u8> {
        let mut v = Vec::new();
        s.write(|b| { v.extend_from_slice(b); Ok::<_, ()>(()) }).unwrap().unwrap();
        v
    }
    fn metres(s: &Square) -> f32 {
        s.lines.each().map(|l| l.windows(2).map(|w| s.point(w[0]).units_to(s.point(w[1]))).sum::<f32>()).sum::<f32>() * s.metres_per_unit
    }
    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 45.0
    }

    #[test]
    fn a_road_is_kept_once_however_often_it_is_ridden() {
        let there = ride(&[(0.0, 0.0), (3000.0, 0.0), (3000.0, 2000.0)]);
        let once = metres(&after(core::slice::from_ref(&there)));
        assert!(close(once, 5000.0), "{once}");
        // The other way, and a little beside it, as the receiver has it.
        let back: Vec<Pt> = there.iter().rev().map(|p| p.step(250, -250).unwrap()).collect();
        assert_eq!(after(&[there.clone(), back, there.clone()]).lines, after(&[there]).lines);
        // Out and back in one ride, and three laps of a circuit.
        let turned = metres(&after(&[ride(&[(0.0, 0.0), (4000.0, 0.0), (0.0, 6.0)])]));
        assert!((4000.0..4400.0).contains(&turned), "{turned}");
        let lap = [(0.0, 0.0), (1500.0, 0.0), (1500.0, 1500.0), (0.0, 1500.0)];
        let laps = metres(&after(&[ride(&[&lap[..], &lap, &lap, &lap[..1]].concat())]));
        // Corners are cut a little.
        assert!((5900.0..6050.0).contains(&laps), "{laps}");
    }

    #[test]
    fn a_road_that_crosses_another_one_has_no_gap() {
        let s = after(&[ride(&[(0.0, 0.0), (3000.0, 0.0)]), ride(&[(1500.0, -1000.0), (1500.0, 1000.0)])]);
        assert!(close(metres(&s), 5000.0) && s.lines.counts.len() == 2, "{} m, {:?}", metres(&s), s.lines.counts);
        // One that leaves it, and one that comes to it, begin and end on it.
        let s = after(&[ride(&[(0.0, 0.0), (3000.0, 0.0)]), ride(&[(500.0, 0.0), (1500.0, 0.0), (1500.0, 900.0)])]);
        let new = s.lines.each().last().unwrap();
        assert!((s.point(new[0]).units_to(place(1500.0, 0.0)) * s.metres_per_unit) < 25.0);
        // A position that jumps aside for a moment is no new road.
        let jump = ride(&[(0.0, 0.0), (1000.0, 0.0), (1005.0, 30.0), (1020.0, 30.0), (1025.0, 0.0), (3000.0, 0.0)]);
        let road = ride(&[(0.0, 0.0), (3000.0, 0.0)]);
        assert_eq!(after(&[road.clone(), jump]).lines, after(&[road]).lines);
    }

    #[test]
    fn nothing_is_drawn_through_a_tunnel_and_a_line_goes_on_in_the_next_square() {
        let mut r = ride(&[(0.0, 0.0), (1000.0, 0.0)]);
        r.extend(ride(&[(2000.0, 0.0), (3000.0, 0.0)]));
        let s = after(&[r]);
        assert!(close(metres(&s), 2000.0) && s.lines.counts.len() == 2);
        let b = square_bounds(HERE);
        let edge: Vec<Pt> = (-200..200).map(|i| Pt::new(b.x1 + i * 300, place(0.0, 0.0).y)).collect();
        assert_eq!(squares_of(&edge), [HERE, (HERE.0 + 1, HERE.1)]);
        let line = |s: (u32, u32)| {
            let mut q = Square::open(s, None).unwrap();
            q.add(&edge).unwrap();
            q.lines.each().flatten().map(|a| q.point(*a)).collect::<Vec<_>>()
        };
        let (one, two) = (line(HERE), line((HERE.0 + 1, HERE.1)));
        assert!(one.last().unwrap().units_to(two[0]) < 100.0, "{:?} {:?}", one.last(), two[0]);
    }

    #[test]
    fn a_damaged_file_is_as_good_as_none() {
        let good = file(&after(&[ride(&[(0.0, 0.0), (3000.0, 0.0), (3000.0, 2000.0)])]));
        let open = |b: &[u8]| Square::open(HERE, Some(&Mem(b.to_vec()))).unwrap();
        assert_eq!(file(&open(&good)), good);
        assert!(Square::open((1, 2), Some(&Mem(good.clone()))).unwrap().is_empty(), "that of another square");
        for n in 0..good.len() {
            assert!(open(&good[..n]).is_empty(), "cut at {n}");
        }
        // Whatever is in it, nothing breaks.
        for i in 0..good.len() {
            for x in [0, 0x7f, 0xff] {
                let mut b = good.clone();
                b[i] = x;
                let mut s = open(&b);
                s.add(&ride(&[(0.0, 100.0), (500.0, 0.0)])).unwrap();
                let mut px = vec![0u16; 240 * 240];
                let v = View { centre: place(0.0, 0.0), mpp: 30.0, up: 0.0, anchor: P::new(120.0, 120.0) };
                Ridden::new(vec![Sheet::new(HERE, Box::new(Mem(b)))]).draw(&mut Canvas::new(&mut px, 240, 240), &v, &DAY);
            }
        }
    }

    #[test]
    fn the_roads_are_on_the_map_near_and_far() {
        let f = file(&after(&[ride(&[(-60_000.0 / 4.0, 0.0), (15_000.0, 0.0)])]));
        let mut r = Ridden::new(vec![Sheet::new(HERE, Box::new(Mem(f)))]);
        for (mpp, points) in [(2.0, true), (13.0, true), (48.0, false), (200.0, false)] {
            let mut px = vec![rgb(0xFFFFFF); 240 * 240];
            let v = View { centre: place(0.0, 0.0), mpp, up: 0.0, anchor: P::new(120.0, 120.0) };
            r.draw(&mut Canvas::new(&mut px, 240, 240), &v, &DAY);
            let dark = |x: usize, y: usize| px[y * 240 + x] != rgb(0xFFFFFF);
            assert!(dark(120, 120) && (0..240).all(|x| !dark(x, 100) && !dark(x, 140)), "at {mpp}");
            assert_eq!((r.sheets[0].ready[1].is_some(), r.sheets[0].ready[0].is_some()), (points, !points), "only what is needed is kept");
        }
        r.forget();
        assert_eq!(r.points(), 0);
    }
}
