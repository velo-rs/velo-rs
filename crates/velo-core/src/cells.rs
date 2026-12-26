//! A page is a grid of six columns and six rows, and every cell of it shows one thing: a figure, a graph, the map,
//! the climb. The cells always cover the whole page without gaps, however they are pushed around.
use crate::figures::Figure;
use alloc::{vec, vec::Vec};

pub const COLS: u8 = 6;
pub const ROWS: u8 = 6;
/// The least a cell needs, in columns and rows: 80 by 50 pixels.
pub const LEAST: (u8, u8) = (2, 1);
pub const MAX_CELLS: usize = 12;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Cell {
    pub x: u8,
    pub y: u8,
    pub w: u8,
    pub h: u8,
    pub shows: Figure,
}
impl Cell {
    pub const fn new(x: u8, y: u8, w: u8, h: u8, shows: Figure) -> Self {
        Self { x, y, w, h, shows }
    }
    fn has(&self, x: u8, y: u8) -> bool {
        (self.x..self.x + self.w).contains(&x) && (self.y..self.y + self.h).contains(&y)
    }
    fn area(&self) -> u8 {
        self.w * self.h
    }
}

/// A border between cells that can be moved: along x or y, where it is, and from where to where it goes.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Border {
    /// It stands upright, and moves to the left and right.
    pub upright: bool,
    pub at: u8,
    pub from: u8,
    pub to: u8,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Cells(Vec<Cell>);

impl Cells {
    /// Only if they cover the page exactly.
    pub fn new(v: Vec<Cell>) -> Option<Self> {
        let whole = v.iter().all(|c| c.w >= LEAST.0 && c.h >= LEAST.1 && c.x + c.w <= COLS && c.y + c.h <= ROWS);
        let covered = || (0..ROWS).all(|y| (0..COLS).all(|x| v.iter().filter(|c| c.has(x, y)).count() == 1));
        (whole && v.len() <= MAX_CELLS && covered()).then_some(Self(v))
    }
    /// Rows from the top: how tall each is, and what is beside each other in it.
    pub fn rows(rows: &[(u8, &[Figure])]) -> Self {
        let (mut v, mut y) = (Vec::new(), 0);
        for (h, f) in rows {
            let w = COLS / f.len().max(1) as u8;
            v.extend(f.iter().enumerate().map(|(i, f)| Cell::new(i as u8 * w, y, w, *h, *f)));
            y += h;
        }
        debug_assert!(Self::new(v.clone()).is_some());
        Self::new(v).unwrap_or_else(|| Self(vec![Cell::new(0, 0, COLS, ROWS, Figure::Clock)]))
    }
    pub fn all(&self) -> &[Cell] {
        &self.0
    }
    pub fn len(&self) -> usize {
        self.0.len()
    }
    pub fn is_empty(&self) -> bool {
        false
    }
    pub fn at(&self, x: u8, y: u8) -> Option<usize> {
        self.0.iter().position(|c| c.has(x, y))
    }
    pub fn find(&self, f: Figure) -> Option<usize> {
        self.0.iter().position(|c| c.shows == f)
    }
    /// Whether this cell can be cut in two.
    pub fn can_split(&self, i: usize) -> bool {
        self.0.get(i).is_some_and(|c| self.0.len() < MAX_CELLS && (c.w >= 2 * LEAST.0 || c.h >= 2 * LEAST.1))
    }
    /// Something that is not on the page yet, for a new cell.
    pub fn spare(&self) -> Figure {
        Figure::USUAL.into_iter().find(|f| self.find(*f).is_none()).unwrap_or(Figure::Clock)
    }
    pub fn figures(&self) -> Vec<Figure> {
        self.0.iter().map(|c| c.shows).collect()
    }

    /// Puts something into a cell. If it is on the page already, the two change places.
    pub fn put(&mut self, i: usize, f: Figure) {
        if i >= self.0.len() {
            return;
        }
        if let Some(j) = self.find(f) {
            self.0[j].shows = self.0[i].shows;
        }
        self.0[i].shows = f;
    }
    pub fn swap(&mut self, i: usize, j: usize) {
        if i < self.0.len() && j < self.0.len() {
            (self.0[i].shows, self.0[j].shows) = (self.0[j].shows, self.0[i].shows);
        }
    }

    /// Cuts a cell in two, across its longer side. The new half gets `f`.
    pub fn split(&mut self, i: usize, f: Figure) -> bool {
        let Some(c) = self.0.get(i).copied().filter(|_| self.0.len() < MAX_CELLS) else { return false };
        // A cell is 40 pixels wide and 50 tall.
        let (across, down) = (c.w >= 2 * LEAST.0, c.h >= 2 * LEAST.1);
        let (mut a, mut b) = (c, c);
        b.shows = f;
        if across && (c.w * 4 >= c.h * 5 || !down) {
            a.w = c.w / 2;
            (b.x, b.w) = (c.x + a.w, c.w - a.w);
        } else if down {
            a.h = c.h / 2;
            (b.y, b.h) = (c.y + a.h, c.h - a.h);
        } else {
            return false;
        }
        self.0[i] = a;
        self.0.insert(i + 1, b);
        true
    }
    /// Takes a cell away; those beside it take its room.
    pub fn remove(&mut self, i: usize) -> bool {
        let Some(c) = self.0.get(i).copied().filter(|_| self.0.len() > 1) else { return false };
        // A side where the neighbours end exactly where it does. The one with the fewest of them, so that most
        // cells keep their size.
        let side = |n: &Cell, s: u8| match s {
            0 => n.y + n.h == c.y && n.x >= c.x && n.x + n.w <= c.x + c.w,
            1 => n.y == c.y + c.h && n.x >= c.x && n.x + n.w <= c.x + c.w,
            2 => n.x + n.w == c.x && n.y >= c.y && n.y + n.h <= c.y + c.h,
            _ => n.x == c.x + c.w && n.y >= c.y && n.y + n.h <= c.y + c.h,
        };
        let span = |s: u8| -> u8 { self.0.iter().filter(|n| side(n, s)).map(|n| if s < 2 { n.w } else { n.h }).sum() };
        let Some(s) = (0..4u8).filter(|s| span(*s) == if *s < 2 { c.w } else { c.h }).min_by_key(|s| {
            // Of two that are equal, the one of the same size: it is what a cut has left behind.
            let mine = || self.0.iter().filter(|n| side(n, *s));
            (mine().count(), !mine().all(|n| (n.w, n.h) == (c.w, c.h)))
        }) else { return false };
        for n in self.0.iter_mut().filter(|n| side(n, s)) {
            match s {
                0 => n.h += c.h,
                1 => (n.y, n.h) = (c.y, n.h + c.h),
                2 => n.w += c.w,
                _ => (n.x, n.w) = (c.x, n.w + c.w),
            }
        }
        self.0.remove(i);
        true
    }

    /// Shows these too, beside each other in a row, for which the tallest row gives up some room: the map, if there
    /// is one. Returns false if there is nothing to add, or no room.
    pub fn add_row(&mut self, f: &[Figure]) -> bool {
        let new: Vec<Figure> = f.iter().copied().filter(|f| self.find(*f).is_none()).collect();
        if new.is_empty() || self.0.len() + new.len() > MAX_CELLS {
            return false;
        }
        // The rows that go across the whole page: from where, and how tall.
        let ends: Vec<u8> = (0..=ROWS).filter(|y| !self.0.iter().any(|c| c.y < *y && c.y + c.h > *y)).collect();
        let bands: Vec<(u8, u8)> = ends.windows(2).map(|e| (e[0], e[1] - e[0])).collect();
        let within = |b: (u8, u8)| self.0.iter().filter(move |c| c.y >= b.0 && c.y < b.0 + b.1);
        let row = |f: &[Figure], y: u8, h: u8| -> Vec<Cell> {
            let w = COLS / f.len() as u8;
            f.iter().enumerate().map(|(i, f)| Cell::new(i as u8 * w, y, w, h, *f)).collect()
        };
        let own = |c: &Cell| c.shows.of_a_sensor();
        let most = (COLS / LEAST.0) as usize;
        // An open field picker or editor holds cell indices. Keep them stable
        // when a sensor adds a row, even if it is above the selected cell.
        let mut v = self.0.clone();
        if let Some(b) = bands.iter().copied().find(|b| within(*b).all(|c| own(c) && c.h == b.1) && within(*b).count() + new.len() <= most) {
            // Resize the existing sensor fields in place, then append the new ones.
            let count = within(b).count();
            let w = COLS / (count + new.len()) as u8;
            for c in v.iter_mut().filter(|c| c.y == b.0) {
                c.x = within(b).filter(|old| old.x < c.x).count() as u8 * w;
                c.w = w;
            }
            v.extend(new.iter().enumerate().map(|(i, f)| Cell::new((count + i) as u8 * w, b.0, w, b.1, *f)));
        } else {
            let tall = bands.iter().copied().filter(|b| b.1 > 1 && within(*b).all(|c| c.h == b.1)).max_by_key(|b| b.1);
            let Some(b) = tall.filter(|_| new.len() <= most) else { return false };
            // Above a map, below figures.
            let above = within(b).any(|c| c.shows.is_view());
            for c in v.iter_mut().filter(|c| c.y == b.0) {
                (c.y, c.h) = (c.y + above as u8, c.h - 1);
            }
            v.extend(row(&new, if above { b.0 } else { b.0 + b.1 - 1 }, 1));
        }
        Self::new(v).map(|n| *self = n).is_some()
    }

    /// The border that is nearest to a place, given in columns and rows, if it is within `reach` of it.
    pub fn border(&self, x: f32, y: f32, reach: f32) -> Option<Border> {
        let mut best: Option<(f32, Border)> = None;
        for c in &self.0 {
            // Its right and its lower side; the other two belong to its neighbours.
            for upright in [true, false] {
                let (edge, end, along, from, to) = if upright { (c.x + c.w, COLS, y, c.y, c.y + c.h) } else { (c.y + c.h, ROWS, x, c.x, c.x + c.w) };
                let far = (if upright { x } else { y } - edge as f32).abs();
                if edge < end && far <= reach && along >= from as f32 && along < to as f32 && best.is_none_or(|b| far < b.0) {
                    let (from, to) = self.reach_of(upright, edge, from, to);
                    best = Some((far, Border { upright, at: edge, from, to }));
                }
            }
        }
        best.map(|b| b.1)
    }
    /// All of them, for the handles in the editor.
    pub fn borders(&self) -> Vec<Border> {
        let mut v: Vec<Border> = Vec::new();
        for c in &self.0 {
            for (upright, at, end, from, to) in [(true, c.x + c.w, COLS, c.y, c.y + c.h), (false, c.y + c.h, ROWS, c.x, c.x + c.w)] {
                if at < end {
                    let (from, to) = self.reach_of(upright, at, from, to);
                    let b = Border { upright, at, from, to };
                    if !v.contains(&b) {
                        v.push(b);
                    }
                }
            }
        }
        v
    }
    /// How far a border goes on: every cell that ends at it has to end within it too.
    fn reach_of(&self, upright: bool, at: u8, mut from: u8, mut to: u8) -> (u8, u8) {
        loop {
            let before = (from, to);
            for c in &self.0 {
                let (a, b, l, h) = if upright { (c.x, c.x + c.w, c.y, c.y + c.h) } else { (c.y, c.y + c.h, c.x, c.x + c.w) };
                if (a == at || b == at) && l < to && h > from {
                    (from, to) = (from.min(l), to.max(h));
                }
            }
            if (from, to) == before {
                return before;
            }
        }
    }
    /// Moves a border as far towards `to` as the cells on either side allow. Returns where it is then.
    pub fn shift(&mut self, b: Border, to: u8) -> Border {
        let least = if b.upright { LEAST.0 } else { LEAST.1 };
        let part = |c: &Cell| if b.upright { (c.x, c.w, c.y, c.y + c.h) } else { (c.y, c.h, c.x, c.x + c.w) };
        let mine = |c: &Cell, end: bool| {
            let (a, n, l, h) = part(c);
            l >= b.from && h <= b.to && if end { a + n == b.at } else { a == b.at }
        };
        let low = self.0.iter().filter(|c| mine(c, true)).map(|c| part(c).0 + least).max().unwrap_or(b.at);
        let high = self.0.iter().filter(|c| mine(c, false)).map(|c| part(c).0 + part(c).1 - least).min().unwrap_or(b.at);
        let to = to.clamp(low.min(b.at), high.max(b.at));
        let v: Vec<Cell> = self
            .0
            .iter()
            .map(|c| {
                let mut n = *c;
                if mine(c, true) {
                    if b.upright { n.w = to - c.x } else { n.h = to - c.y }
                } else if mine(c, false) {
                    if b.upright { (n.x, n.w) = (to, c.x + c.w - to) } else { (n.y, n.h) = (to, c.y + c.h - to) }
                }
                n
            })
            .collect();
        match Self::new(v) {
            Some(n) => {
                *self = n;
                Border { at: to, ..b }
            }
            None => b,
        }
    }

    /// Fewer and larger: the most important ones, which are those with the most room and then the first.
    pub fn fewer(&self, n: usize) -> Cells {
        let mut order: Vec<usize> = (0..self.0.len()).collect();
        order.sort_by_key(|i| (core::cmp::Reverse(self.0[*i].area()), *i));
        order.truncate(n.max(1));
        order.sort_unstable();
        let f: Vec<Figure> = order.iter().map(|i| self.0[*i].shows).collect();
        match f[..] {
            [a] => Self::rows(&[(6, &[a])]),
            [a, b] => Self::rows(&[(3, &[a]), (3, &[b])]),
            [a, b, c] => Self::rows(&[(2, &[a]), (2, &[b]), (2, &[c])]),
            [a, b, c, d, ..] => Self::rows(&[(3, &[a, b]), (3, &[c, d])]),
            [] => self.clone(),
        }
    }

    /// Two bytes for the place and one for what is in it.
    pub(crate) fn encode(&self, o: &mut Vec<u8>) {
        o.push(self.0.len() as u8);
        for c in &self.0 {
            let v = c.x as u16 | (c.y as u16) << 3 | (c.w as u16) << 6 | (c.h as u16) << 9;
            o.extend_from_slice(&v.to_le_bytes());
            o.push(c.shows as u8);
        }
    }
    /// The outer `None` for the end of the data; the inner one for cells that do not fit together.
    pub(crate) fn decode(r: &mut crate::bytes::Reader) -> Option<Option<Self>> {
        let n = r.u8()? as usize;
        let mut v = Vec::new();
        let mut spare = Figure::USUAL.into_iter();
        for _ in 0..n {
            let (p, f) = (r.u16()?, r.u8()?);
            // What only a newer version knows leaves a place for something else.
            let mut shows = Figure::from(f);
            while shows.is_none_or(|f| v.iter().any(|c: &Cell| c.shows == f)) {
                let Some(f) = spare.next() else { break };
                shows = Some(f);
            }
            if v.len() < MAX_CELLS {
                v.push(Cell::new(p as u8 & 7, (p >> 3) as u8 & 7, (p >> 6) as u8 & 7, (p >> 9) as u8 & 7, shows.unwrap_or(Figure::Clock)));
            }
        }
        Some(Self::new(v))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Figure::*;

    fn whole(c: &Cells) {
        assert!(Cells::new(c.0.clone()).is_some(), "{c:?}");
    }

    #[test]
    fn a_page_is_always_covered_whatever_one_does() {
        let mut seed = 7u32;
        let mut roll = |n: u32| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 8) % n
        };
        let mut c = Cells::rows(&[(6, &[Map])]);
        let (mut most, mut refused) = (0, 0);
        for step in 0..40_000 {
            let i = roll(c.len() as u32) as usize;
            match roll(if c.len() > 8 { 6 } else { 5 }) {
                0 | 1 => {
                    let f = Figure::ALL[roll(Figure::ALL.len() as u32) as usize];
                    if c.find(f).is_none() {
                        c.split(i, f);
                    }
                }
                2 | 3 => {
                    let (x, y) = (roll(600) as f32 / 100.0, roll(600) as f32 / 100.0);
                    if let Some(b) = c.border(x, y, 0.4) {
                        c.shift(b, roll(7) as u8);
                    }
                }
                4 if roll(6) == 0 => {
                    let had = c.figures();
                    if c.add_row(&[Heart, Cadence, Power][roll(3) as usize..]) {
                        assert!(c.figures().starts_with(&had) && c.find(Power).is_some());
                    }
                }
                4 => c.put(i, Figure::ALL[roll(Figure::ALL.len() as u32) as usize]),
                _ => refused += (!c.remove(i)) as u32,
            }
            whole(&c);
            for b in c.borders() {
                let mut d = c.clone();
                let to = d.shift(b, b.at + 1);
                assert!(to.at >= b.at && d.len() == c.len());
                whole(&d);
            }
            most = most.max(c.len());
            for (i, a) in c.0.iter().enumerate() {
                assert!(c.0[i + 1..].iter().all(|b| b.shows != a.shows), "{step}: twice the same");
            }
            let mut o = Vec::new();
            c.encode(&mut o);
            assert_eq!(Cells::decode(&mut crate::bytes::Reader::new(&o)), Some(Some(c.clone())));
            (1..5).for_each(|n| whole(&c.fewer(n)));
        }
        // Only one that four others go round, like the sails of a mill, cannot be given away.
        assert!(most == MAX_CELLS && refused < 20, "{most} {refused}");
    }

    #[test]
    fn borders_move_with_everything_that_touches_them() {
        // Three figures over a map: the border between the second and the third, and the one above the map.
        let mut c = Cells::rows(&[(1, &[Speed, Time, Clock]), (5, &[Map])]);
        let b = c.border(3.0, 1.1, 0.4).unwrap();
        assert_eq!(b, Border { upright: false, at: 1, from: 0, to: 6 });
        assert_eq!(c.shift(b, 2).at, 2);
        assert_eq!((c.0[0].h, c.0[3].y, c.0[3].h), (2, 2, 4));
        assert_eq!(c.shift(Border { at: 2, ..b }, 6).at, 5, "the map keeps a row");
        let b = c.border(2.1, 0.5, 0.4).unwrap();
        assert!(b.upright && b.at == 2);
        assert_eq!(c.shift(b, 5).at, 2, "both are as narrow as they may be");
        assert!(c.border(3.0, 3.0, 0.4).is_none());
        // Two columns, cut at different heights: the upright border goes all the way.
        let mut c = Cells::new(vec![Cell::new(0, 0, 3, 2, Speed), Cell::new(0, 2, 3, 4, Time), Cell::new(3, 0, 3, 3, Clock), Cell::new(3, 3, 3, 3, Grade)]).unwrap();
        assert_eq!(c.border(3.2, 0.5, 0.4), Some(Border { upright: true, at: 3, from: 0, to: 6 }));
        assert_eq!(c.border(1.0, 2.2, 0.4), Some(Border { upright: false, at: 2, from: 0, to: 3 }));
        c.shift(c.border(3.2, 0.5, 0.4).unwrap(), 4);
        assert_eq!((c.0[0].w, c.0[1].w, c.0[2].x, c.0[3].w), (4, 4, 4, 2));
        assert!(c.remove(0) && c.0[0].h == 6);
    }

    #[test]
    fn nonsense_is_not_a_page() {
        assert!(Cells::new(vec![]).is_none());
        assert!(Cells::new(vec![Cell::new(0, 0, 6, 5, Map)]).is_none());
        assert!(Cells::new(vec![Cell::new(0, 0, 6, 6, Map), Cell::new(0, 0, 2, 1, Speed)]).is_none());
        assert_eq!(Cells::decode(&mut crate::bytes::Reader::new(&[1, 0, 0, 200])), Some(None));
        // Something unknown leaves its place to something else.
        let mut o = Vec::new();
        Cells::rows(&[(6, &[Map])]).encode(&mut o);
        o[3] = 250;
        assert_eq!(Cells::decode(&mut crate::bytes::Reader::new(&o)).unwrap().unwrap().0[0].shows, Speed);
    }
}
