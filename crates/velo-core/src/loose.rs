//! Streets that lead nowhere, on the overview.
//!
//! The overview of a town leaves out pedestrian and traffic-calmed streets, so that others end in the middle of nothing: the
//! map looks broken. Dead ends look the same from far away. What is shown there are the streets that lead somewhere; all of
//! them are on the map as soon as one zooms in.
use crate::map::{flag, Class, Tile};
use crate::memory::room;
use alloc::vec::Vec;

/// Steps of a tile: another street within this is one that it meets. Both were thinned, each by itself.
const MEETS: i32 = 6;
/// A loose end longer than this stays: a road into a valley that ends there.
const LONGEST: f32 = 170.0;
/// Streets that hang together, but on nothing else, and are no longer than this: they hang in the air.
const ISLAND: f32 = 700.0;
/// How far apart a street is asked whether it meets another.
const STEP: f32 = 8.0;
/// How many times: a street may have led only to one that is no longer there.
const ROUNDS: usize = 3;
const CELLS: i32 = 64;
const CELL: i32 = 4096 / CELLS;
/// What holds an end of a street, unless it is another one: not looked at yet, the edge of the tile, nothing.
const UNKNOWN: u32 = u32::MAX;
const EDGE: u32 = u32::MAX - 1;
const NOTHING: u32 = u32::MAX - 2;

type P = (i16, i16);

struct Streets<'t> {
    pts: &'t mut [P],
    /// What is shown of each: from its first to after its last point.
    lines: Vec<(u32, u32)>,
    /// Where each one started, to tell whose a piece is.
    starts: Vec<u32>,
    /// The pieces near each cell, one cell after the other, as their first points; and where the cells end.
    pieces: Vec<u32>,
    cells: Vec<u32>,
    /// What holds the first and the last end of each. To look for it is what takes the time.
    held: Vec<[u32; 2]>,
    /// Which ones are shorter than they were: they may hold nothing any more.
    cut: Vec<bool>,
}

fn cell(v: i32) -> i32 {
    (v / CELL).clamp(0, CELLS - 1)
}

impl Streets<'_> {
    fn each_cell(a: P, b: P, mut f: impl FnMut(usize)) {
        let span = |a: i16, b: i16| cell(a.min(b) as i32 - MEETS)..=cell(a.max(b) as i32 + MEETS);
        for y in span(a.1, b.1) {
            span(a.0, b.0).for_each(|x| f((y * CELLS + x) as usize));
        }
    }
    fn index(&mut self) -> Option<()> {
        room(&mut self.cells, (CELLS * CELLS) as usize + 1).ok()?;
        self.cells.resize((CELLS * CELLS) as usize + 1, 0);
        for &(a, b) in &self.lines {
            for i in a..b - 1 {
                Self::each_cell(self.pts[i as usize], self.pts[i as usize + 1], |c| self.cells[c + 1] += 1);
            }
        }
        let mut sum = 0;
        self.cells.iter_mut().for_each(|c| { sum += *c; *c = sum });
        room(&mut self.pieces, sum as usize).ok()?;
        self.pieces.resize(sum as usize, 0);
        for &(a, b) in &self.lines {
            for i in a..b - 1 {
                Self::each_cell(self.pts[i as usize], self.pts[i as usize + 1], |c| { self.pieces[self.cells[c] as usize] = i; self.cells[c] += 1 });
            }
        }
        // Each one is now where the next one starts.
        self.cells.pop();
        Some(())
    }
    /// What holds an end of a street now.
    fn holds(&mut self, k: usize, last: bool) -> u32 {
        let h = self.held[k][last as usize];
        if h == NOTHING || h == EDGE || h != UNKNOWN && !self.cut[h as usize] {
            return h;
        }
        let (a, b) = self.lines[k];
        let p = self.pts[if last { b - 1 } else { a } as usize];
        // Beyond the edge it goes on in the next tile.
        let h = if Self::at_the_edge(p) { EDGE } else { self.met((p.0 as i32, p.1 as i32), k).map_or(UNKNOWN, |o| o as u32) };
        self.held[k][last as usize] = h;
        h
    }
    /// Another street than `mine` that goes by here.
    fn met(&self, p: (i32, i32), mine: usize) -> Option<usize> {
        let c = (cell(p.1) * CELLS + cell(p.0)) as usize;
        let from = c.checked_sub(1).map_or(0, |c| self.cells[c]) as usize;
        // Its own pieces are the nearest ones, and to find out whose a piece is takes longer than all the rest.
        let own = self.starts[mine]..self.starts.get(mine + 1).map_or(u32::MAX, |s| *s);
        self.pieces[from..self.cells[c] as usize].iter().find_map(|&i| {
            if own.contains(&i) {
                return None;
            }
            let [a, b] = [i, i + 1].map(|i| { let q = self.pts[i as usize]; (q.0 as i32, q.1 as i32) });
            // Most of them are not even close.
            if p.0 + MEETS < a.0.min(b.0) || p.0 - MEETS > a.0.max(b.0) || p.1 + MEETS < a.1.min(b.1) || p.1 - MEETS > a.1.max(b.1) {
                return None;
            }
            let (dx, dy, x, y) = (b.0 - a.0, b.1 - a.1, p.0 - a.0, p.1 - a.1);
            let (along, len2) = (x * dx + y * dy, dx * dx + dy * dy);
            let near = if along <= 0 {
                x * x + y * y <= MEETS * MEETS
            } else if along >= len2 {
                (x - dx) * (x - dx) + (y - dy) * (y - dy) <= MEETS * MEETS
            } else {
                let away = (x * dy - y * dx) as f32;
                away * away <= (MEETS * MEETS) as f32 * len2 as f32
            };
            if !near {
                return None;
            }
            let line = self.starts.partition_point(|s| *s <= i) - 1;
            let (a, b) = self.lines[line];
            (i >= a && i + 1 < b).then_some(line)
        })
    }
    fn at_the_edge(p: P) -> bool {
        !(1..4095).contains(&p.0) || !(1..4095).contains(&p.1)
    }
    fn length(&self, k: usize) -> f32 {
        let (a, b) = self.lines[k];
        self.pts[a as usize..b as usize].windows(2).map(|w| { let (x, y) = ((w[1].0 - w[0].0) as f32, (w[1].1 - w[0].1) as f32); libm::sqrtf(x * x + y * y) }).sum()
    }
    /// Takes away the streets that hang together only with each other. `minor`: which ones may go.
    fn islands(&mut self, minor: &[usize]) -> Option<()> {
        let n = self.lines.len();
        // To which other street each one belongs, and for the last one of each chain how long all of them are.
        let (mut of, mut long) = (Vec::new(), Vec::new());
        room(&mut of, n).ok()?;
        room(&mut long, n).ok()?;
        of.extend(0..n as u32);
        long.resize(n, f32::INFINITY);
        fn last(of: &mut [u32], mut i: usize) -> usize {
            while of[i] as usize != i {
                of[i] = of[of[i] as usize];
                i = of[i] as usize;
            }
            i
        }
        for &k in minor {
            let (a, b) = self.lines[k];
            let ends = (b > a + 1).then(|| [a, b - 1].map(|i| self.pts[i as usize]));
            long[k] = ends.map_or(0.0, |e| if e.iter().any(|p| Self::at_the_edge(*p)) { f32::INFINITY } else { self.length(k) });
        }
        for &k in minor {
            let (a, b) = self.lines[k];
            if b < a + 2 {
                continue;
            }
            for (i, last_end) in [(a, false), (b - 1, true)] {
                let p = self.pts[i as usize];
                let o = match self.holds(k, last_end) {
                    EDGE => self.met((p.0 as i32, p.1 as i32), k),
                    UNKNOWN | NOTHING => None,
                    o => Some(o as usize),
                };
                if let Some(o) = o {
                    let (x, y) = (last(&mut of, k), last(&mut of, o));
                    if x != y {
                        of[x] = y as u32;
                        long[y] += long[x];
                    }
                }
            }
        }
        for &k in minor {
            if long[last(&mut of, k)] < ISLAND {
                self.lines[k].1 = self.lines[k].0;
            }
        }
        Some(())
    }
    /// Takes back one end of a street to where it meets another. Whether anything changed.
    fn trim(&mut self, k: usize, last: bool) -> bool {
        let (a, b) = self.lines[k];
        if b < a + 2 {
            return false;
        }
        if self.holds(k, last) != UNKNOWN {
            return false;
        }
        let at = |n: u32| if last { b - 1 - n } else { a + n };
        let (mut walked, mut next) = (0.0, STEP);
        for n in 0..b - a - 1 {
            let [p, q] = [n, n + 1].map(|n| self.pts[at(n) as usize]);
            let (dx, dy) = ((q.0 - p.0) as f32, (q.1 - p.1) as f32);
            let len = libm::sqrtf(dx * dx + dy * dy);
            while next <= walked + len {
                if next > LONGEST {
                    self.held[k][last as usize] = NOTHING;
                    return false;
                }
                let t = (next - walked) / len;
                let here = (p.0 as i32 + (dx * t) as i32, p.1 as i32 + (dy * t) as i32);
                if let Some(o) = self.met(here, k) {
                    self.held[k][last as usize] = o as u32;
                    self.cut[k] = true;
                    self.pts[at(n) as usize] = (here.0 as i16, here.1 as i16);
                    self.lines[k] = if last { (a, b - n) } else { (a + n, b) };
                    // Only the stump is left of it: two of them would hold each other.
                    if self.length(k) <= 2.0 * MEETS as f32 {
                        self.lines[k] = (a, a);
                    }
                    return true;
                }
                next += STEP;
            }
            walked += len;
        }
        // Short, and nothing on the way: it hangs in the air, or on what its other end meets.
        self.lines[k] = (a, a);
        self.cut[k] = true;
        true
    }
}

/// Leaves out the loose ends of the smaller streets in a tile of the overview. Without the memory for it they stay.
pub fn hide(t: &mut Tile) -> Option<()> {
    let street = |f: &crate::map::Feature| f.class.is_road() && f.flags & flag::LABEL == 0;
    let mut s = Streets { pts: &mut t.pts, lines: Vec::new(), starts: Vec::new(), pieces: Vec::new(), cells: Vec::new(), held: Vec::new(), cut: Vec::new() };
    let n = t.features.iter().filter(|f| street(f)).count();
    // Only a damaged tile has points so far away, and whole numbers would not hold the products.
    if t.features.iter().any(|f| street(f) && (f.bbox.0.min(f.bbox.1) < -8192 || f.bbox.2.max(f.bbox.3) > 12_288)) {
        return None;
    }
    room(&mut s.lines, n).ok()?;
    room(&mut s.starts, n).ok()?;
    room(&mut s.held, n).ok()?;
    room(&mut s.cut, n).ok()?;
    s.held.resize(n, [UNKNOWN; 2]);
    s.cut.resize(n, false);
    // In the order of their points, which is the one they were read in.
    for f in t.features.iter().filter(|f| street(f)) {
        let r = t.rings[f.rings.0 as usize];
        if r.1 <= r.0 || s.starts.last().is_some_and(|l| *l >= r.0) {
            return None;
        }
        s.lines.push(r);
        s.starts.push(r.0);
    }
    s.index()?;
    let minor = |t: &[crate::map::Feature]| -> Option<Vec<usize>> {
        let mut v = Vec::new();
        room(&mut v, n).ok()?;
        v.extend(t.iter().filter(|f| street(f)).enumerate().filter(|(_, f)| f.class == Class::Minor).map(|(i, _)| i));
        Some(v)
    };
    let mine = minor(&t.features)?;
    for _ in 0..ROUNDS {
        let mut changed = false;
        for &k in &mine {
            changed |= s.trim(k, false);
            changed |= s.trim(k, true);
        }
        if !changed {
            break;
        }
    }
    let _ = s.islands(&mine);
    for (f, line) in t.features.iter().filter(|f| street(f)).zip(s.lines) {
        t.rings[f.rings.0 as usize] = line;
    }
    let rings = &t.rings;
    t.features.retain(|f| { let r = rings[f.rings.0 as usize]; f.class != Class::Minor || r.1 > r.0 + 1 });
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::build::TileOut;
    use alloc::vec;

    fn after(lines: &[(Class, &[(i32, i32)])]) -> Vec<(Class, Vec<P>)> {
        let mut o = TileOut::default();
        lines.iter().for_each(|l| o.line(l.0, 0, "", "", l.1));
        let mut t = Tile::decode(&o.finish().unwrap());
        hide(&mut t).unwrap();
        t.features.iter().map(|f| (f.class, t.ring(f.rings.0).to_vec())).collect()
    }

    #[test]
    fn a_street_ends_where_it_meets_another() {
        let main: (Class, &[(i32, i32)]) = (Class::Tertiary, &[(-100, 1000), (4200, 1000)]);
        // From the main road past a side street, and then a bit on: only as far as the side street.
        let long: (Class, &[(i32, i32)]) = (Class::Minor, &[(2000, 1000), (2000, 1400), (2000, 1500)]);
        let side: (Class, &[(i32, i32)]) = (Class::Minor, &[(2000, 1400), (3000, 1400), (3000, 1000)]);
        let v = after(&[main, long, side]);
        assert_eq!(v.len(), 3);
        let l = &v.iter().find(|l| l.1[0] == (2000, 1000)).unwrap().1;
        assert!((1394..=1408).contains(&l.last().unwrap().1), "{l:?}");
        assert!(v.iter().any(|l| l.1 == [(2000, 1400), (3000, 1400), (3000, 1000)]));
    }
    #[test]
    fn what_leads_nowhere_is_left_out_unless_it_is_long() {
        let main: (Class, &[(i32, i32)]) = (Class::Primary, &[(-100, 1000), (4200, 1000)]);
        let dead: (Class, &[(i32, i32)]) = (Class::Minor, &[(500, 1000), (500, 1100)]);
        let on_it: (Class, &[(i32, i32)]) = (Class::Minor, &[(500, 1060), (560, 1060)]);
        let in_the_air: (Class, &[(i32, i32)]) = (Class::Minor, &[(900, 2000), (1000, 2030)]);
        let valley: (Class, &[(i32, i32)]) = (Class::Minor, &[(1500, 1000), (1500, 1900)]);
        let v = after(&[main, dead, on_it, in_the_air, valley]);
        let minor: Vec<_> = v.iter().filter(|l| l.0 == Class::Minor).collect();
        assert_eq!(minor.len(), 1, "{minor:?}");
        assert_eq!(minor[0].1, [(1500, 1000), (1500, 1900)]);
        // Four streets around a block, and nothing leads there.
        let block: Vec<(Class, &[(i32, i32)])> = vec![(Class::Minor, &[(500, 500), (600, 500)]), (Class::Minor, &[(600, 500), (600, 600)]), (Class::Minor, &[(600, 600), (500, 600)]), (Class::Minor, &[(500, 600), (500, 500)])];
        assert!(after(&block).is_empty());
        let mut reached = block.clone();
        reached.extend([(Class::Minor, &[(550, 600), (550, 1000)][..]), main]);
        assert_eq!(after(&reached).len(), 6);
        // A larger road stays whatever it does.
        assert_eq!(after(&[(Class::Secondary, &[(100, 100), (150, 100)])]).len(), 1);
    }
    #[test]
    fn any_tile_can_be_tidied() {
        let mut x = 99u32;
        let mut r = |n: i32| { x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223); ((x >> 8) as i32 % n) - 100 };
        for _ in 0..60 {
            let v: Vec<Vec<(i32, i32)>> = (0..r(300) + 101).map(|_| (0..2 + (r(5) + 100)).map(|_| (r(4300), r(4300))).collect()).collect();
            let l: Vec<(Class, &[(i32, i32)])> = v.iter().enumerate().map(|(i, l)| (if i % 5 == 0 { Class::Primary } else { Class::Minor }, &l[..])).collect();
            after(&l);
        }
        // Goes on in the next tile.
        assert_eq!(after(&[(Class::Minor, &[(-60, 3000), (4110, 3000)])]).len(), 1);
    }
}
