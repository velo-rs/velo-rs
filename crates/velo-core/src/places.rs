//! Finds out where in a package the map squares are, so that only those that are needed have to be fetched.
//!
//! The package is an SQLite database. At its end is an index that names the row of every tile, about a thousandth of the
//! whole; and the inner pages of the table tell on which page a row is. Whatever is not exactly as expected leads to `None`,
//! and then the package is read from the front to the end, which always works.
use crate::online::TileId;
use crate::package::{first, number, PAGE};
use alloc::{collections::BTreeMap, collections::BTreeSet, vec::Vec};

/// Gets so many bytes from a place in the package.
pub type Read<'r> = &'r mut dyn FnMut(u64, usize) -> Option<Vec<u8>>;

/// The index is read in pieces of so many pages.
const PIECE: u32 = 32;
/// Stretches with less than this between them are read as one: asking again takes longer.
const GAP: u32 = 48;
/// The parts of a tile can be before its own page, and even before the one before that.
const AROUND: u32 = 2;

/// The first and the last page of each stretch that has to be read for these squares, in the order of the file.
pub fn places(size: u64, squares: &BTreeSet<(u32, u32)>, read: Read) -> Option<Vec<(u32, u32)>> {
    let last = u32::try_from(size / PAGE as u64).ok()?;
    let head = read(0, PAGE).filter(|p| p.len() == PAGE && first(p).is_ok())?;
    let (table, index) = roots(&head).filter(|r| r.0 < r.1 && r.1 <= last)?;
    let rows = rows(index, last, squares, read)?;
    let mut tree = Tree { root: table, depth: 0, pages: Vec::new(), end: index, read };
    tree.measure()?;
    let mut out: Vec<(u32, u32)> = Vec::new();
    let mut order: Vec<(u64, u64)> = rows.into_values().collect();
    order.sort_unstable();
    for (a, z) in order {
        let (mut from, mut below, _) = tree.find(a)?;
        for _ in 0..AROUND {
            if below == 0 {
                from = 1;
                break;
            }
            let (p, b, _) = tree.find(below)?;
            (from, below) = (from.min(p), b);
        }
        let (mut to, _, mut high) = tree.find(z)?;
        for _ in 0..AROUND {
            if high == u64::MAX {
                to = index - 1;
                break;
            }
            let (p, _, h) = tree.find(high + 1)?;
            (to, high) = (to.max(p), h);
        }
        match out.last_mut() {
            Some(l) if from <= l.1.saturating_add(GAP) => *l = (l.0.min(from), l.1.max(to)),
            _ => out.push((from, to)),
        }
    }
    Some(out)
}

/// The cells of a page: `head` is how long its head is.
fn cells(p: &[u8], head: usize) -> impl Iterator<Item = Option<&[u8]>> {
    let count = u16::from_be_bytes([p[head - 5], p[head - 4]]) as usize;
    (0..count).map(move |i| {
        let start = if head > 100 { head } else { head + (p[0] < 8) as usize * 4 };
        let at = p.get(start + 2 * i..start + 2 * i + 2)?;
        p.get(u16::from_be_bytes([at[0], at[1]]) as usize..)
    })
}

/// The kinds of the columns of a record, and where the first one begins.
fn kinds<const N: usize>(b: &[u8]) -> Option<([u64; N], usize)> {
    let (head, mut i) = number(b)?;
    let mut out = [0; N];
    for k in &mut out {
        let (v, n) = number(b.get(i..)?)?;
        (*k, i) = (v, i + n);
    }
    (head == i as u64).then_some((out, i))
}
/// A whole number, and how many bytes it took.
fn whole(b: &[u8], kind: u64) -> Option<(u64, usize)> {
    let n = match kind {
        0..=4 => kind as usize,
        5 => 6,
        6 => 8,
        8 | 9 => return Some((kind - 8, 0)),
        _ => return None,
    };
    Some((b.get(..n)?.iter().fold(0, |a, b| a << 8 | *b as u64), n))
}

/// The first pages of the table with the tiles and of its index: the list of contents is on the first page of the file.
fn roots(p: &[u8]) -> Option<(u32, u32)> {
    let (mut table, mut index) = (None, None);
    if p[100] != 0x0d {
        return None;
    }
    for c in cells(p, 108) {
        let c = c?;
        let (_, n) = number(c)?;
        let (_, m) = number(c.get(n..)?)?;
        let b = c.get(n + m..)?;
        let (k, mut at) = kinds::<5>(b)?;
        // The letters may have one byte or two; the names are all plain ones.
        let plain = |t: &[u8]| -> Vec<u8> { t.iter().copied().filter(|b| *b != 0).collect() };
        let mut text = |k: u64| {
            let n = k.checked_sub(13).filter(|n| n % 2 == 0 && *n < 2 * PAGE as u64)? as usize / 2;
            at += n;
            b.get(at - n..at).map(plain)
        };
        let (kind, _, of) = (text(k[0])?, text(k[1])?, text(k[2])?);
        let (page, n) = whole(b.get(at..)?, k[3])?;
        at += n;
        let sql = plain(b.get(at..at + k[4].checked_sub(13).filter(|n| *n < 2 * PAGE as u64)? as usize / 2)?);
        let page = u32::try_from(page).ok()?;
        match &kind[..] {
            b"table" if of == b"tiles" => table = Some(page),
            b"index" if of == b"tiles" && sql.ends_with(b"(zoom_level, tile_column, tile_row)") => index = Some(page),
            _ => {}
        }
    }
    table.zip(index)
}

/// The first and the last row of each square.
fn rows(index: u32, last: u32, squares: &BTreeSet<(u32, u32)>, read: Read) -> Option<BTreeMap<(u32, u32), (u64, u64)>> {
    let mut out: BTreeMap<(u32, u32), (u64, u64)> = BTreeMap::new();
    // Every page but the first is named by another one: so it can be seen whether these are all of them, and no others.
    let (mut pages, mut named, mut next) = (0u32, 1u32, index);
    while next <= last {
        let n = (last - next + 1).min(PIECE);
        let d = read((next as u64 - 1) * PAGE as u64, n as usize * PAGE).filter(|d| d.len() == n as usize * PAGE)?;
        for p in d.as_chunks::<PAGE>().0.iter().filter(|p| matches!(p[0], 0x02 | 0x0a)) {
            let inner = p[0] == 2;
            pages += 1;
            named += inner as u32;
            for c in cells(p, 8) {
                let c = c?.get(if inner { 4 } else { 0 }..)?;
                named += inner as u32;
                let (_, n) = number(c)?;
                let b = c.get(n..)?;
                let (k, mut at) = kinds::<4>(b)?;
                let mut v = [0; 4];
                for (v, k) in v.iter_mut().zip(k) {
                    let (x, n) = whole(b.get(at..)?, k)?;
                    (*v, at) = (x, at + n);
                }
                let [z, x, y, row] = v;
                if z > 14 || x >> z != 0 || y >> z != 0 {
                    return None;
                }
                let Some(s) = TileId::at(z as u8, x as u32, (1 << z) - 1 - y as u32).map(|t| t.square()).filter(|s| squares.contains(s)) else { continue };
                let r = out.entry(s).or_insert((row, row));
                *r = (r.0.min(row), r.1.max(row));
            }
        }
        next += n;
    }
    (pages == named).then_some(out)
}

/// The table: which page has a row.
struct Tree<'r> {
    root: u32,
    /// Levels, with that of the rows themselves.
    depth: u32,
    /// Inner pages read last. The rows are asked for in order, so a few are enough.
    pages: Vec<(u32, Vec<u8>)>,
    /// The table ends before this page.
    end: u32,
    read: Read<'r>,
}
impl Tree<'_> {
    fn page(&mut self, n: u32) -> Option<&[u8]> {
        if n < 2 || n >= self.end {
            return None;
        }
        let i = match self.pages.iter().position(|p| p.0 == n) {
            Some(i) => i,
            None => {
                let p = (self.read)((n as u64 - 1) * PAGE as u64, PAGE).filter(|p| p.len() == PAGE)?;
                if self.pages.len() > 5 {
                    self.pages.remove(0);
                }
                self.pages.push((n, p));
                self.pages.len() - 1
            }
        };
        Some(&self.pages[i].1)
    }
    fn measure(&mut self) -> Option<()> {
        let mut n = self.root;
        for depth in 1..8 {
            let p = self.page(n)?;
            match p[0] {
                0x0d => {
                    self.depth = depth;
                    return Some(());
                }
                5 => n = u32::from_be_bytes(p[8..12].try_into().ok()?),
                _ => return None,
            }
        }
        None
    }
    /// The page with a row, the last row before that page, and the last row on it (or no limit, if it is the last page).
    fn find(&mut self, row: u64) -> Option<(u32, u64, u64)> {
        let (mut n, mut low, mut high) = (self.root, 0, u64::MAX);
        for _ in 1..self.depth {
            let p = self.page(n).filter(|p| p[0] == 5)?;
            n = u32::from_be_bytes(p[8..12].try_into().ok()?);
            for c in cells(p, 8) {
                let c = c?;
                let (key, _) = number(c.get(4..)?)?;
                if row <= key {
                    n = u32::from_be_bytes(c[..4].try_into().ok()?);
                    high = key;
                    break;
                }
                low = key;
            }
        }
        (n > 1 && n < self.end).then_some((n, low, high))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::package::{tests::*, At, Package};
    use alloc::vec;

    #[test]
    fn the_index_tells_where_the_squares_are() {
        // Three squares, one after the other, with tiles of all sizes.
        let mut t: Vec<(At, Vec<u8>)> = Vec::new();
        for s in 0..3u32 {
            for i in 0..200u32 {
                let n = [10, 700, 9000, 4042, 60_000, 0, 2500][(i * 5 + s) as usize % 7];
                t.push((at(14, (300 + s) * 32 + i % 32, 180 * 32 + i / 32), (0..n).map(|k| (k + i) as u8).collect()));
            }
            t.push((at(12, (300 + s) * 8, 180 * 8), vec![1; 3000]));
        }
        let d = sample(&t);
        for want in 0..8u32 {
            let squares: BTreeSet<_> = (0..3).filter(|s| want >> s & 1 != 0).map(|s| (300 + s, 180)).collect();
            let mut read = 0;
            let v = places(d.len() as u64, &squares, &mut |from, n| {
                read += n;
                d.get(from as usize..)?.get(..n).map(|d| d.to_vec())
            })
            .unwrap();
            let mut got = 0;
            let mut size = 0;
            for (a, z) in &v {
                let mut p = Package::resume(*a);
                let d = &d[(*a as usize - 1) * PAGE..*z as usize * PAGE];
                size += d.len();
                p.feed(d, &mut |a| TileId::at(a.z, a.x, a.y).is_some_and(|t| squares.contains(&t.square())), &mut |at, _, d| {
                    assert!(t.iter().any(|t| t.0 == at && t.1 == d));
                    got += 1;
                })
                .unwrap();
                assert!(p.complete());
            }
            assert_eq!(got, squares.len() * 201, "{want}");
            // A third of the file for each, and little more.
            assert!(size < d.len() * squares.len() / 3 + d.len() / 6 && read < d.len() / 5, "{want}: {size} and {read} of {}", d.len());
        }
        let all: BTreeSet<_> = [(301, 180)].into();
        // Damage never does harm. What it leads to is found out when the tiles are read.
        for i in 0..6000 {
            let mut x = d.clone();
            let page = [0, 1, x.len() / PAGE - 1 - i % 5][i % 3];
            let at = page * PAGE + (i * 7919) % if i % 2 == 0 { PAGE } else { 120 };
            x[at] = x[at].wrapping_add(1 + (i % 254) as u8);
            let _ = places(x.len() as u64, &all, &mut |from, n| x.get(from as usize..)?.get(..n).map(|d| d.to_vec()));
        }
        assert_eq!(places(d.len() as u64, &all, &mut |_, _| None), None);
        assert_eq!(places(d.len() as u64, &all, &mut |_, n| Some(vec![0; n / 2])), None);
    }
}
