//! Writing map tiles. Shared by the PC tool and by the unit, which makes its own from online data.
use crate::bytes::{put_string, put_svar, put_var};
use crate::geo::Pt;
use crate::map::{flag, Class, LEVEL_LEN, VERSION};
use crate::memory::{room, NoRoom};
use alloc::{collections::BTreeMap, string::String, vec::Vec};

/// Thins lines (Douglas-Peucker, without recursion). It keeps its memory for the next line.
#[derive(Default)]
pub struct Thin {
    keep: Vec<bool>,
    todo: Vec<(usize, usize)>,
}
impl Thin {
    /// Makes sure that a line of `n` points can be thinned.
    pub fn room(&mut self, n: usize) -> Result<(), NoRoom> {
        self.keep.clear();
        room(&mut self.keep, n)
    }
    pub fn held(&self) -> usize {
        self.keep.capacity()
    }
    /// Adds the thinned line to `out`.
    pub fn line(&mut self, p: &[Pt], tol: f32, out: &mut Vec<Pt>) {
        if p.len() < 3 {
            return out.extend_from_slice(p);
        }
        let tol = tol * tol;
        self.keep.clear();
        self.keep.resize(p.len(), false);
        (self.keep[0], self.keep[p.len() - 1]) = (true, true);
        self.todo.push((0, p.len() - 1));
        while let Some((a, b)) = self.todo.pop() {
            // As `geo::closest_on_segment`, but squared, and with what is the same for all points done once.
            let (dx, dy) = p[a].delta(p[b]);
            let len2 = dx * dx + dy * dy;
            let per = if len2 > 0.0 { 1.0 / len2 } else { 0.0 };
            let mut far = (tol, 0);
            for (i, q) in p.iter().enumerate().take(b).skip(a + 1) {
                let (x, y) = p[a].delta(*q);
                let t = ((x * dx + y * dy) * per).clamp(0.0, 1.0);
                let (ex, ey) = (x - dx * t, y - dy * t);
                let d = ex * ex + ey * ey;
                if d > far.0 {
                    far = (d, i);
                }
            }
            if far.1 > 0 {
                self.keep[far.1] = true;
                self.todo.push((a, far.1));
                self.todo.push((far.1, b));
            }
        }
        out.extend(p.iter().zip(&self.keep).filter(|k| *k.1).map(|k| *k.0));
    }
    /// As `line`, for points of one tile. No two of them are more than 23,000 apart, so whole numbers hold the
    /// products, and the chip is quicker with those.
    pub fn tile_line(&mut self, p: &[Pt], tol: f32, out: &mut Vec<Pt>) {
        if p.len() < 3 {
            return out.extend_from_slice(p);
        }
        self.keep.clear();
        self.keep.resize(p.len(), false);
        (self.keep[0], self.keep[p.len() - 1]) = (true, true);
        self.todo.push((0, p.len() - 1));
        while let Some((a, b)) = self.todo.pop() {
            let (from, dx, dy) = (p[a], p[b].x - p[a].x, p[b].y - p[a].y);
            let len2 = dx * dx + dy * dy;
            // The farthest beside the line, as twice the area of the triangle; and beyond its ends, squared.
            let (mut beside, mut beyond) = ((0, 0), (0, 0));
            for (i, q) in p[a + 1..b].iter().enumerate() {
                let (x, y) = (q.x - from.x, q.y - from.y);
                let along = x * dx + y * dy;
                if along > 0 && along < len2 {
                    let d = (x * dy - y * dx).abs();
                    if d > beside.0 {
                        beside = (d, i);
                    }
                } else {
                    let (x, y) = if along <= 0 { (x, y) } else { (x - dx, y - dy) };
                    let d = x * x + y * y;
                    if d > beyond.0 {
                        beyond = (d, i);
                    }
                }
            }
            let (s, t) = (beside.0 as f32 * beside.0 as f32 / len2.max(1) as f32, beyond.0 as f32);
            if s.max(t) > tol * tol {
                let far = a + 1 + if s >= t { beside.1 } else { beyond.1 };
                self.keep[far] = true;
                if far - a > 1 {
                    self.todo.push((a, far));
                }
                if b - far > 1 {
                    self.todo.push((far, b));
                }
            }
        }
        out.extend(p.iter().zip(&self.keep).filter(|k| *k.1).map(|k| *k.0));
    }
    /// As `ring`, for points of one tile.
    pub fn tile_ring(&mut self, r: &[Pt], tol: f32, out: &mut Vec<Pt>) {
        if r.len() < 4 {
            return;
        }
        let away = |p: &Pt| (p.x - r[0].x) * (p.x - r[0].x) + (p.y - r[0].y) * (p.y - r[0].y);
        let far = (0..r.len()).max_by_key(|&i| away(&r[i])).unwrap_or(0);
        self.tile_line(&r[..=far], tol, out);
        out.pop();
        self.tile_line(&r[far..], tol, out);
        out.pop();
    }
    /// The same for a closed ring (first point repeated at the end). What is added is not closed.
    pub fn ring(&mut self, r: &[Pt], tol: f32, out: &mut Vec<Pt>) {
        if r.len() < 4 {
            return;
        }
        // Split the ring at the point farthest from the start, so that both halves have two fixed ends.
        let far = (0..r.len()).max_by_key(|&i| r[0].units_to(r[i]) as i64).unwrap_or(0);
        self.line(&r[..=far], tol, out);
        out.pop();
        self.line(&r[far..], tol, out);
        out.pop();
    }
}

pub fn simplify(p: &[Pt], tol: f32) -> Vec<Pt> {
    let mut o = Vec::new();
    Thin::default().line(p, tol, &mut o);
    o
}
pub fn simplify_ring(r: &[Pt], tol: f32) -> Vec<Pt> {
    let mut o = Vec::new();
    Thin::default().ring(r, tol, &mut o);
    o
}

/// One tile being put together.
#[derive(Default)]
pub struct TileOut {
    index: BTreeMap<String, u32>,
    /// All features one after the other, and for each its class, its weight and where it is.
    bytes: Vec<u8>,
    features: Vec<(u8, u32, u32, u32)>,
    /// Something had no room; `finish` says so.
    full: bool,
}

impl TileOut {
    /// `points`: how many there are in the body.
    fn add(&mut self, class: Class, flags: u8, texts: [&str; 2], weight: u32, points: usize, body: impl FnOnce(&mut Vec<u8>)) {
        // A point takes six bytes at most, unless it is far outside of the tile.
        if self.full || room(&mut self.bytes, 32 + 6 * points).is_err() || room(&mut self.features, 1).is_err() {
            self.full = true;
            return;
        }
        let start = self.bytes.len() as u32;
        let [name, reference] = texts.map(|t| !t.is_empty());
        self.bytes.push(class as u8);
        self.bytes.push(flags | (name as u8 * flag::NAME) | (reference as u8 * flag::REF));
        for s in texts {
            if s.is_empty() {
                continue;
            }
            let i = match self.index.get(s) {
                Some(&i) => i,
                None => {
                    let i = self.index.len() as u32;
                    self.index.insert(s.into(), i);
                    i
                }
            };
            put_var(&mut self.bytes, i);
        }
        body(&mut self.bytes);
        self.features.push((class as u8, weight, start, self.bytes.len() as u32));
    }
    pub fn line(&mut self, class: Class, flags: u8, name: &str, reference: &str, p: &[(i32, i32)]) {
        if p.len() > 1 {
            self.add(class, flags, [name, reference], 0, p.len(), |b| put_points(b, p.len(), p.iter().copied()));
        }
    }
    pub fn way(&mut self, class: Class, flags: u8, name: &str, reference: &str, p: &[Pt]) {
        if p.len() > 1 {
            self.add(class, flags, [name, reference], 0, p.len(), |b| put_points(b, p.len(), p.iter().map(|p| (p.x, p.y))));
        }
    }
    pub fn area(&mut self, class: Class, rings: &[Vec<(i32, i32)>]) {
        if !rings.is_empty() {
            self.add(class, 0, ["", ""], 0, rings.iter().map(|r| r.len() + 1).sum(), |b| {
                put_var(b, rings.len() as u32);
                rings.iter().for_each(|r| put_points(b, r.len(), r.iter().copied()));
            });
        }
    }
    /// An area whose rings follow each other in `p` and end where `ends` says.
    pub fn rings(&mut self, class: Class, p: &[Pt], ends: &[usize]) {
        if !ends.is_empty() {
            self.add(class, 0, ["", ""], 0, p.len() + ends.len(), |b| {
                put_var(b, ends.len() as u32);
                let mut from = 0;
                for &to in ends {
                    put_points(b, to - from, p[from..to].iter().map(|p| (p.x, p.y)));
                    from = to;
                }
            });
        }
    }
    pub fn place(&mut self, class: Class, name: &str, extra: &str, weight: u32, at: (i32, i32)) {
        self.add(class, 0, [name, extra], weight, 1, |b| {
            put_svar(b, at.0);
            put_svar(b, at.1);
        });
    }
    /// The tile's bytes; empty if it holds nothing.
    pub fn finish(mut self) -> Result<Vec<u8>, NoRoom> {
        if self.full {
            return Err(NoRoom);
        }
        if self.features.is_empty() {
            return Ok(Vec::new());
        }
        let mut texts: Vec<(u32, &str)> = Vec::new();
        room(&mut texts, self.index.len())?;
        texts.extend(self.index.iter().map(|(s, i)| (*i, s.as_str())));
        texts.sort_unstable();
        let mut o = Vec::new();
        crate::memory::exactly(&mut o, self.bytes.len() + texts.iter().map(|t| t.1.len() + 2).sum::<usize>() + 5).map_err(|_| NoRoom)?;
        put_var(&mut o, texts.len() as u32);
        for (_, s) in texts {
            put_string(&mut o, s);
        }
        // Drawing order; within a class, the more important first, and then as they came. (A sort that keeps the order by
        // itself would need memory.)
        self.features.sort_unstable_by_key(|f| (f.0, core::cmp::Reverse(f.1), f.2));
        for f in &self.features {
            o.extend_from_slice(&self.bytes[f.2 as usize..f.3 as usize]);
        }
        Ok(o)
    }
}

fn put_points(b: &mut Vec<u8>, n: usize, p: impl Iterator<Item = (i32, i32)>) {
    put_var(b, n as u32);
    let (mut x, mut y) = (0, 0);
    for q in p {
        put_svar(b, q.0 - x);
        put_svar(b, q.1 - y);
        (x, y) = q;
    }
}

/// The grid of one level: tiles `x0..x0 + cols` by `y0..y0 + rows` at `zoom`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Grid {
    pub zoom: u8,
    pub x0: u32,
    pub y0: u32,
    pub cols: u32,
    pub rows: u32,
}
impl Grid {
    pub fn len(&self) -> usize {
        self.cols as usize * self.rows as usize
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// The start of a map: header, levels and tile index. `entries` are (offset from the start of the map,
/// length) for every tile, level after level, row after row.
pub fn map_head(bounds: crate::geo::Rect, date: u32, grids: &[Grid], entries: &[(u32, u32)]) -> Vec<u8> {
    let mut out = Vec::from(*b"VMAP");
    out.extend_from_slice(&VERSION.to_le_bytes());
    out.extend_from_slice(&(grids.len() as u16).to_le_bytes());
    for v in [bounds.x0, bounds.y0, bounds.x1, bounds.y1] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out.extend_from_slice(&date.to_le_bytes());
    out.extend_from_slice(&[0; 4]);
    let mut at = crate::map::HEADER_LEN + grids.len() * LEVEL_LEN;
    for g in grids {
        for v in [g.zoom as u32, g.x0, g.y0, g.cols, g.rows, at as u32] {
            out.extend_from_slice(&v.to_le_bytes());
        }
        at += g.len() * 8;
    }
    for (o, l) in entries {
        out.extend_from_slice(&o.to_le_bytes());
        out.extend_from_slice(&l.to_le_bytes());
    }
    out
}
pub fn map_head_len(grids: &[Grid]) -> usize {
    crate::map::HEADER_LEN + grids.len() * LEVEL_LEN + grids.iter().map(|g| g.len() * 8).sum::<usize>()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What was left out lies on what was kept, and no more is kept than with the exact way.
    #[test]
    fn thinning_in_whole_numbers_keeps_as_close() {
        let mut n = 12345u32;
        let mut roll = |m: i32| {
            n = n.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (n >> 8) as i32 % m
        };
        let (mut thin, mut kept, mut exact) = (Thin::default(), 0usize, 0usize);
        for round in 0..600 {
            let mut at = Pt::new(roll(4096), roll(4096));
            let step = [3, 20, 200, 3000][round % 4];
            let mut p: Vec<Pt> = (0..2 + roll(120))
                .map(|_| {
                    at = Pt::new((at.x + roll(2 * step + 1) - step).clamp(-8192, 12288), (at.y + roll(2 * step + 1) - step).clamp(-8192, 12288));
                    at
                })
                .collect();
            let closed = round % 3 == 0 && p.len() > 3;
            let (mut a, mut b) = (Vec::new(), Vec::new());
            if closed {
                p.push(p[0]);
                thin.tile_ring(&p, 2.6, &mut a);
                thin.ring(&p, 2.6, &mut b);
                a.push(p[0]);
                b.push(p[0]);
            } else {
                thin.tile_line(&p, 2.6, &mut a);
                thin.line(&p, 2.6, &mut b);
                assert_eq!((a[0], a[a.len() - 1]), (p[0], p[p.len() - 1]));
            }
            for q in &p {
                let d = a.windows(2).map(|w| crate::geo::closest_on_segment(*q, w[0], w[1]).1).fold(f32::MAX, f32::min);
                assert!(d < 2.61, "round {round}: a point is {d} away");
            }
            (kept, exact) = (kept + a.len(), exact + b.len());
        }
        assert!(kept.abs_diff(exact) * 100 < exact, "{kept} points and {exact}");
        // As far apart as they can be.
        let far = [Pt::new(-8192, -8192), Pt::new(12288, -8192), Pt::new(-8192, 12288), Pt::new(12288, 12288), Pt::new(-8192, -8192)];
        let mut a = Vec::new();
        thin.tile_line(&far, 2.6, &mut a);
        assert_eq!(a, far);
        a.clear();
        thin.tile_ring(&far, 2.6, &mut a);
        assert_eq!(a.len(), 4);
    }
}
