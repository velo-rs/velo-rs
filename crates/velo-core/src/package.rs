//! Reads the map tiles of a whole region out of the file they come in, while it is still arriving.
//!
//! Geofabrik offers a package for most regions: an SQLite database with one table of tiles. The unit has no room for
//! such a file and could not search in it quickly, but it does not have to: the pages of the table follow each
//! other in the order in which the tiles were written, so reading from the front to the end is enough. A tile that
//! does not fit into its page continues on others, which only ever point forwards; those of the first tile of a page
//! come before the page itself, and sometimes even those of the page after it. Anything that is not like that is refused, never guessed at.
use crate::memory::{patient, Wait, NO_ROOM};
use alloc::{collections::VecDeque, vec::Vec};

/// The only size of page these files have.
pub const PAGE: usize = 4096;
/// A larger tile is left out. The largest of any city has half of this.
const MAX_TILE: usize = 1 << 20;
/// So many tiles may come before their own pages. In the packages there are two at most.
const EARLY: usize = 4;
/// A page of the table. The others: 0 is the middle of a tile, 5 an inner page of the table, 2 and 10 its index.
const LEAF: u8 = 0x0d;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// Not a package of map tiles at all.
    NotOne,
    /// One, but not written the way this reads them.
    Unlike,
    /// There was no memory for a tile. Without it the map would have a hole that nobody knows about.
    NoRoom,
}
impl Error {
    pub fn text(self) -> &'static str {
        match self {
            Error::NotOne => "This is not a map package",
            Error::Unlike => "This map package is of an unknown kind",
            Error::NoRoom => NO_ROOM,
        }
    }
}

/// A tile of the package, with y counted from the north as everywhere else.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct At {
    pub z: u8,
    pub x: u32,
    pub y: u32,
}

/// Something that goes on over several pages.
#[derive(Default)]
struct Chain {
    /// The page it goes on with; 0 when it is complete.
    next: u32,
    data: Vec<u8>,
    /// Followed, but not kept.
    skip: bool,
}
impl Chain {
    /// Adds a page to it.
    fn add(&mut self, number: u32, p: &[u8], wait: Wait) -> Result<(), Error> {
        self.next = u32::from_be_bytes([p[0], p[1], p[2], p[3]]);
        if self.next != 0 && self.next <= number {
            return Err(Error::Unlike);
        }
        let d = &p[4..];
        if self.skip || self.data.len() + d.len() > MAX_TILE + 2 * PAGE {
            self.skip = true;
            self.data = Vec::new();
            return Ok(());
        }
        patient(wait, || crate::memory::room(&mut self.data, d.len()).is_ok()).map_err(|_| Error::NoRoom)?;
        self.data.extend_from_slice(d);
        Ok(())
    }
}

/// A row of the table: a tile, wanted or not.
struct Row {
    at: Option<At>,
    /// The first page that has something of it.
    start: u32,
    len: usize,
    rest: Chain,
}

pub struct Package {
    page: Vec<u8>,
    /// Number of the page that is being filled, from 1.
    number: u32,
    /// What came before its own page, and the page it began on.
    early: VecDeque<(u32, Chain)>,
    /// In the order of the table. The first may still be incomplete while others are ready.
    rows: VecDeque<Row>,
    /// Pages of the table read since the beginning, up to `EARLY`: something of theirs may have been before it.
    leaves: usize,
    /// Tiles seen so far, wanted or not. None at the end means that it was some other database.
    pub seen: u32,
    /// What to do when there is no memory for a tile.
    pub wait: Wait,
}

impl Default for Package {
    fn default() -> Self {
        Self::resume(1)
    }
}

impl Package {
    /// Begins at a page, 1 or one that came with a tile earlier. That tile and all after it follow.
    pub fn resume(page: u32) -> Self {
        Self { page: Vec::with_capacity(PAGE), number: page.max(1), early: VecDeque::new(), rows: VecDeque::new(), leaves: 0, seen: 0, wait: None }
    }
    /// The first byte of the file it needs next.
    pub fn position(&self) -> u64 {
        (self.number as u64 - 1) * PAGE as u64 + self.page.len() as u64
    }

    /// Whether nothing is missing of any tile that is needed.
    pub fn complete(&self) -> bool {
        self.rows.iter().all(|r| r.at.is_none() || r.rest.skip)
    }

    /// Takes the next bytes. `want` says whether a tile is needed, and `each` gets those that are complete, in the
    /// order of the file, with the page to begin at to get them again.
    pub fn feed(&mut self, mut d: &[u8], want: &mut dyn FnMut(At) -> bool, each: &mut dyn FnMut(At, u32, Vec<u8>)) -> Result<(), Error> {
        while !d.is_empty() {
            let n = (PAGE - self.page.len()).min(d.len());
            self.page.extend_from_slice(&d[..n]);
            d = &d[n..];
            if self.page.len() < PAGE {
                break;
            }
            let page = core::mem::take(&mut self.page);
            let r = self.read(&page, want);
            self.page = page;
            self.page.clear();
            self.number = self.number.checked_add(1).ok_or(Error::Unlike)?;
            r?;
            while self.rows.front().is_some_and(|r| r.rest.next == 0) {
                let Some(mut r) = self.rows.pop_front() else { break };
                // The last page is filled up with whatever was there before.
                if let Some(at) = r.at.filter(|_| !r.rest.skip && r.rest.data.len() >= r.len) {
                    r.rest.data.truncate(r.len);
                    each(at, r.start, r.rest.data);
                }
            }
        }
        Ok(())
    }

    fn read(&mut self, p: &[u8], want: &mut dyn FnMut(At) -> bool) -> Result<(), Error> {
        let n = self.number;
        if n == 1 {
            return first(p);
        }
        if let Some(r) = self.rows.iter_mut().find(|r| r.rest.next == n) {
            return r.rest.add(n, p, self.wait);
        }
        if let Some((_, c)) = self.early.iter_mut().find(|e| e.1.next == n) {
            return c.add(n, p, self.wait);
        }
        match p[0] {
            // It begins with the number of the page after it, which is below 16 million.
            0 => {
                let mut c = Chain::default();
                c.add(n, p, self.wait)?;
                // One that nobody asks for is the end of something before the place where this began.
                if self.early.len() >= EARLY {
                    self.early.pop_front();
                }
                self.early.push_back((n, c));
                Ok(())
            }
            LEAF => {
                let count = u16::from_be_bytes([p[3], p[4]]) as usize;
                // Each cell needs a two-byte pointer and at least four bytes of its own.
                // A damaged count must never turn the pointer table into rows.
                let first = 8 + 2 * count;
                if first + 4 * count > PAGE {
                    return Err(Error::Unlike);
                }
                patient(self.wait, || crate::memory::queue(&mut self.rows, count).is_ok()).map_err(|_| Error::NoRoom)?;
                for i in 0..count {
                    let at = u16::from_be_bytes([p[8 + 2 * i], p[9 + 2 * i]]) as usize;
                    if at < first {
                        return Err(Error::Unlike);
                    }
                    let row = p.get(at..).and_then(|c| self.row(c, want));
                    self.rows.push_back(row.ok_or(Error::Unlike)??);
                }
                self.leaves = (self.leaves + 1).min(EARLY);
                Ok(())
            }
            0x05 | 0x02 | 0x0a => Ok(()),
            _ => Err(Error::Unlike),
        }
    }

    /// One row of a page. `None` if it does not make sense.
    fn row(&mut self, c: &[u8], want: &mut dyn FnMut(At) -> bool) -> Option<Result<Row, Error>> {
        let (len, n) = number(c)?;
        let (_, m) = number(&c[n..])?;
        let c = &c[n + m..];
        let len = usize::try_from(len).ok()?;
        // How much of it is in this page, by the rules of the format.
        const MOST: usize = PAGE - 35;
        const LEAST: usize = (PAGE - 12) * 32 / 255 - 23;
        let here = match len {
            0..=MOST => len,
            _ => Some(LEAST + (len - LEAST) % (PAGE - 4)).filter(|k| *k <= MOST).unwrap_or(LEAST),
        };
        let body = c.get(..here)?;
        let next = if here < len { u32::from_be_bytes(c.get(here..here + 4)?.try_into().ok()?) } else { 0 };
        let tile = columns(body);
        self.seen = self.seen.saturating_add(tile.is_some() as u32);
        let tile = tile.filter(|t| t.2 <= MAX_TILE && want(t.0));
        let mut row = Row { at: None, start: self.number, len: 0, rest: Chain { next, data: Vec::new(), skip: true } };
        let mut before = Vec::new();
        if next != 0 && next <= self.number {
            match self.early.iter().position(|e| e.0 == next).and_then(|i| self.early.remove(i)) {
                Some((start, c)) => {
                    row.start = start;
                    (row.rest, before) = (Chain { next: c.next, data: Vec::new(), skip: c.skip }, c.data);
                }
                // This began in the middle of the file, and the tile was before it. On the first page that is one that is
                // here already; later it must not be one that is needed.
                None if self.leaves == 0 || (self.leaves < EARLY && tile.is_none()) => {
                    row.rest.next = 0;
                    return Some(Ok(row));
                }
                None => return None,
            }
        } else {
            row.rest.skip = false;
        }
        let Some((at, first, size)) = tile else {
            // Something else, such as the notes about the package, or a tile nobody needs.
            row.rest.skip = true;
            return Some(Ok(row));
        };
        (row.at, row.len) = (Some(at), size);
        if !row.rest.skip {
            let first = body.get(first..)?;
            let n = size.max(first.len() + before.len()) + PAGE;
            if patient(self.wait, || crate::memory::exactly(&mut row.rest.data, n).is_ok()).is_err() {
                return Some(Err(Error::NoRoom));
            }
            row.rest.data.extend_from_slice(first);
            row.rest.data.extend_from_slice(&before);
        }
        Some(Ok(row))
    }
}

/// The first page says what kind of file it is.
pub(crate) fn first(p: &[u8]) -> Result<(), Error> {
    if !p.starts_with(b"SQLite format 3\0") {
        return Err(Error::NotOne);
    }
    // The size of a page, what is reserved at its end, unused pages, and whether pages were moved around.
    let odd = p[20] != 0 || p[36..40] != [0; 4] || p[52..56] != [0; 4];
    if u16::from_be_bytes([p[16], p[17]]) as usize != PAGE || odd { Err(Error::Unlike) } else { Ok(()) }
}

/// Zoom, column and row, where the tile begins, and how long it is. `None` if this is not a tile.
fn columns(b: &[u8]) -> Option<(At, usize, usize)> {
    let (head, mut i) = number(b)?;
    let head = usize::try_from(head).ok()?;
    let mut kinds = [0; 4];
    for k in &mut kinds {
        let (v, n) = number(b.get(i..)?)?;
        (*k, i) = (v, i + n);
    }
    if i != head || kinds[3] < 12 || kinds[3] % 2 != 0 {
        return None;
    }
    let mut v = [0u32; 3];
    for (v, k) in v.iter_mut().zip(&kinds) {
        let n = match k {
            0..=4 => *k as usize,
            8 | 9 => 0,
            _ => return None,
        };
        *v = if *k == 9 { 1 } else { b.get(i..i + n)?.iter().fold(0, |a, b| a << 8 | *b as u32) };
        i += n;
    }
    let [z, x, y] = v;
    (z < 25 && x < 1 << z && y < 1 << z).then(|| (At { z: z as u8, x, y: (1 << z) - 1 - y }, i, (kinds[3] as usize - 12) / 2))
}

/// A number of one to nine bytes, the highest first, and how many bytes it takes.
pub(crate) fn number(d: &[u8]) -> Option<(u64, usize)> {
    let mut v = 0u64;
    for i in 0..8 {
        let b = *d.get(i)?;
        v = v << 7 | (b & 0x7f) as u64;
        if b < 0x80 {
            return Some((v, i + 1));
        }
    }
    Some((v << 8 | *d.get(8)? as u64, 9))
}

/// "Wed, 23 Dec 2026 03:49:01 GMT" as Unix time: how a server tells the date of a file.
pub fn date(s: &str) -> Option<u32> {
    let mut w = s.split_whitespace().skip(1);
    let day: u32 = w.next()?.parse().ok().filter(|d| (1..=31).contains(d))?;
    const MONTHS: &str = "JanFebMarAprMayJunJulAugSepOctNovDec";
    let month = w.next().filter(|m| m.len() == 3)?;
    let month = MONTHS.find(month).filter(|i| i % 3 == 0)? as u32 / 3;
    let year: u32 = w.next()?.parse().ok().filter(|y| (2020..2100).contains(y))?;
    let mut t = w.next()?.split(':').map_while(|p| p.parse::<u32>().ok().filter(|v| *v < 60));
    let secs = t.next()? * 3600 + t.next()? * 60 + t.next()?;
    let leap = |y: u32| (y.is_multiple_of(4) && !y.is_multiple_of(100)) || y.is_multiple_of(400);
    let before = [0, 31, 59, 90, 120, 151, 181, 212, 243, 273, 304, 334][month as usize] + (month > 1 && leap(year)) as u32;
    let years: u32 = (1970..year).map(|y| 365 + leap(y) as u32).sum();
    Some((years + before + day - 1) * 86_400 + secs)
}

/// Small offline packages for the tests and the simulator.
#[cfg(not(target_os = "espidf"))]
pub mod sample {
    use super::*;
    use alloc::vec;

    fn put(o: &mut Vec<u8>, v: u64) {
        let mut b = vec![(v & 0x7f) as u8];
        let mut v = v >> 7;
        while v > 0 {
            b.push((v & 0x7f) as u8 | 0x80);
            v >>= 7;
        }
        o.extend(b.iter().rev());
    }
    /// Writes a package the way the tool behind them does: one page after the other, and the pages of a page's
    /// first tile before it.
    /// The table has one inner page, and the index is at the end.
    pub fn package(tiles: &[(At, Vec<u8>)]) -> Vec<u8> {
        let mut pages: Vec<Vec<u8>> = vec![vec![0; PAGE], vec![0; PAGE]];
        pages[0][..16].copy_from_slice(b"SQLite format 3\0");
        pages[0][16] = 0x10;
        pages[1][0] = 5;
        let chain = |pages: &mut Vec<Vec<u8>>, d: &[u8]| -> u32 {
            let first = pages.len() as u32 + 1;
            let n = d.len().div_ceil(PAGE - 4);
            for (i, c) in d.chunks(PAGE - 4).enumerate() {
                let mut p = if i + 1 == n { 0 } else { first + i as u32 + 1 }.to_be_bytes().to_vec();
                p.extend_from_slice(c);
                p.resize(PAGE, 0xee);
                pages.push(p);
            }
            first
        };
        // A page that is open: its number once it has one, and its rows.
        let (mut cells, mut own): (Vec<Vec<u8>>, Option<usize>) = (Vec::new(), None);
        let mut leaves: Vec<(u32, u64)> = Vec::new();
        let mut close = |pages: &mut Vec<Vec<u8>>, cells: &mut Vec<Vec<u8>>, own: Option<usize>, last: u64| {
            leaves.push((own.unwrap_or(pages.len()) as u32 + 1, last));
            let mut p = vec![0; PAGE];
            p[0] = LEAF;
            p[3..5].copy_from_slice(&(cells.len() as u16).to_be_bytes());
            let mut end = PAGE;
            for (i, c) in cells.iter().enumerate() {
                end -= c.len();
                p[end..end + c.len()].copy_from_slice(c);
                p[8 + 2 * i..10 + 2 * i].copy_from_slice(&(end as u16).to_be_bytes());
            }
            cells.clear();
            match own { Some(n) => pages[n] = p, None => pages.push(p) }
        };
        for (i, (at, d)) in tiles.iter().enumerate() {
            let mut body = vec![5, 1, 3, 3];
            put(&mut body, d.len() as u64 * 2 + 12);
            body[0] = body.len() as u8;
            body.push(at.z);
            body.extend_from_slice(&at.x.to_be_bytes()[1..]);
            body.extend_from_slice(&((1u32 << at.z) - 1 - at.y).to_be_bytes()[1..]);
            body.extend_from_slice(d);
            let mut cell = Vec::new();
            put(&mut cell, body.len() as u64);
            put(&mut cell, i as u64 + 1);
            let k = 489 + (body.len() - 489.min(body.len())) % (PAGE - 4);
            let here = if body.len() <= PAGE - 35 { body.len() } else if k <= PAGE - 35 { k } else { 489 };
            let need = cell.len() + here + 6;
            let used: usize = cells.iter().map(|c| c.len() + 2).sum::<usize>() + 8;
            if used + need > PAGE {
                close(&mut pages, &mut cells, own.take(), i as u64);
            }
            cell.extend_from_slice(&body[..here]);
            if here < body.len() {
                if !cells.is_empty() && own.is_none() {
                    // From its second row on a page has its place.
                    own = Some(pages.len());
                    pages.push(Vec::new());
                }
                let n = chain(&mut pages, &body[here..]);
                cell.extend_from_slice(&n.to_be_bytes());
            }
            cells.push(cell);
        }
        close(&mut pages, &mut cells, own, tiles.len() as u64);
        // Other pages of a tree: their kind, the last page they lead to, and their cells.
        let tree = |kind: u8, right: u32, cells: &[Vec<u8>], at: usize| {
            let mut p = vec![0; PAGE];
            p[at] = kind;
            p[at + 3..at + 5].copy_from_slice(&(cells.len() as u16).to_be_bytes());
            let head = at + if kind < 8 { 12 } else { 8 };
            if kind < 8 {
                p[at + 8..at + 12].copy_from_slice(&right.to_be_bytes());
            }
            let mut end = PAGE;
            for (i, c) in cells.iter().enumerate() {
                end -= c.len();
                p[end..end + c.len()].copy_from_slice(c);
                p[head + 2 * i..head + 2 * i + 2].copy_from_slice(&(end as u16).to_be_bytes());
            }
            assert!(end >= head + 2 * cells.len());
            p
        };
        let (right, inner) = leaves.split_last().unwrap();
        let inner: Vec<Vec<u8>> = inner
            .iter()
            .map(|(page, last)| {
                let mut c = page.to_be_bytes().to_vec();
                put(&mut c, *last);
                c
            })
            .collect();
        pages[1] = tree(5, right.0, &inner, 0);
        let index = pages.len() as u32 + 1;
        let mut entries: Vec<(At, u16)> = tiles.iter().enumerate().map(|(i, t)| (t.0, i as u16 + 1)).collect();
        entries.sort_by_key(|(a, _)| (a.z, a.x, u32::MAX - a.y));
        let entry = |(a, row): &(At, u16)| {
            let mut c = vec![0, 5, 1, 3, 3, 2, a.z];
            c.extend_from_slice(&a.x.to_be_bytes()[1..]);
            c.extend_from_slice(&((1u32 << a.z) - 1 - a.y).to_be_bytes()[1..]);
            c.extend_from_slice(&row.to_be_bytes());
            c[0] = c.len() as u8 - 1;
            c
        };
        // Every 101st is on the inner page.
        let parts: Vec<_> = entries.chunks(101).collect();
        let up: Vec<Vec<u8>> = parts[..parts.len() - 1].iter().enumerate().map(|(i, p)| [(index + 1 + i as u32).to_be_bytes().to_vec(), entry(&p[100])].concat()).collect();
        pages.push(tree(2, index + parts.len() as u32, &up, 0));
        for (i, p) in parts.iter().enumerate() {
            let own = if i + 1 < parts.len() { &p[..100] } else { p };
            pages.push(tree(0x0a, 0, &own.iter().map(entry).collect::<Vec<_>>(), 0));
        }
        // The list of contents.
        let row = |kind: &str, name: &str, page: u32, sql: &str| {
            // As in the real ones, a letter has two bytes.
            let wide = |t: &str| t.bytes().flat_map(|b| [b, 0]).collect::<Vec<u8>>();
            let mut b = vec![0];
            [kind, name, "tiles"].iter().for_each(|t| put(&mut b, t.len() as u64 * 4 + 13));
            b.push(4);
            put(&mut b, sql.len() as u64 * 4 + 13);
            b[0] = b.len() as u8;
            [kind, name, "tiles"].iter().for_each(|t| b.extend(wide(t)));
            b.extend_from_slice(&page.to_be_bytes());
            b.extend(wide(sql));
            let mut c = Vec::new();
            put(&mut c, b.len() as u64);
            c.push(1);
            [c, b].concat()
        };
        let list = [row("table", "tiles", 2, "CREATE TABLE tiles (tile_data blob)"), row("index", "tile_index", index, "CREATE UNIQUE INDEX tile_index on tiles (zoom_level, tile_column, tile_row)")];
        let p = tree(LEAF, 0, &list, 100);
        pages[0][100..].copy_from_slice(&p[100..]);
        pages.concat()
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    pub use super::sample::package as sample;
    use alloc::vec;

    pub fn at(z: u8, x: u32, y: u32) -> At {
        At { z, x, y }
    }
    fn tiles() -> Vec<(At, Vec<u8>)> {
        // All around the sizes at which a tile gets another page.
        let sizes = [10, 4040, 4041, 4042, 4043, 4044, 4045, 4060, 70_000, 5, 600, 9000, 480, 490, 500, 4550, 4580, 4600, 8650, 300_000, 0, 77, 20_000, 20_001];
        sizes.iter().enumerate().map(|(i, n)| (at(14, 8000 + i as u32, 5000), (0..*n).map(|k: usize| (k * 31 + i) as u8).collect())).collect()
    }
    fn read(d: &[u8], piece: usize, from: u32) -> Result<Vec<(At, u32, Vec<u8>)>, Error> {
        let mut p = Package::resume(from);
        let mut out = Vec::new();
        for c in d[(from as usize - 1) * PAGE..].chunks(piece) {
            p.feed(c, &mut |_| true, &mut |a, s, d| out.push((a, s, d)))?;
        }
        Ok(out)
    }

    #[test]
    fn a_bad_row_count_cannot_turn_the_page_header_into_thousands_of_rows() {
        let mut page = [0; PAGE];
        page[0] = LEAF;
        page[3..5].copy_from_slice(&2044u16.to_be_bytes());
        let mut p = Package::resume(2);
        assert_eq!(p.feed(&page, &mut |_| true, &mut |_, _, _| panic!()), Err(Error::Unlike));
        assert!(p.rows.is_empty());
    }

    #[test]
    fn every_tile_comes_out_in_order() {
        let (t, d) = (tiles(), sample(&tiles()));
        for piece in [1000, 4096, 5000, d.len()] {
            let r = read(&d, piece, 1).unwrap();
            assert_eq!(r.iter().map(|r| r.0).collect::<Vec<_>>(), t.iter().map(|t| t.0).collect::<Vec<_>>());
            assert!(r.iter().zip(&t).all(|(r, t)| r.2 == t.1));
        }
        // Begun again at any of them, that one and all later ones come.
        for (i, (_, from, _)) in read(&d, 4096, 1).unwrap().iter().enumerate() {
            let r = read(&d, 3000, *from).unwrap();
            let n = t.len() - i;
            assert!(r.len() >= n && r[r.len() - n..].iter().zip(&t[i..]).all(|(r, t)| r.0 == t.0 && r.2 == t.1), "from tile {i}");
        }
    }

    #[test]
    fn only_what_is_wanted_is_kept() {
        let d = sample(&tiles());
        let (mut p, mut out) = (Package::default(), Vec::new());
        p.feed(&d, &mut |a| a.x == 8019, &mut |a, _, d| out.push((a.x, d.len()))).unwrap();
        assert_eq!(out, [(8019, 300_000)]);
        assert_eq!((p.position(), p.seen), (d.len() as u64, tiles().len() as u32));
    }

    #[test]
    fn other_files_are_refused_and_damage_does_no_harm() {
        let d = sample(&tiles());
        assert_eq!(read(&vec![7; PAGE], PAGE, 1).unwrap_err(), Error::NotOne);
        assert_eq!(read(b"<html>".repeat(2000).as_slice(), 4096, 1).unwrap_err(), Error::NotOne);
        let mut odd = d.clone();
        odd[36 + 3] = 9;
        assert_eq!(read(&odd, 4096, 1).unwrap_err(), Error::Unlike);
        for i in 0..3000 {
            let mut x = d.clone();
            let at = (i * 7919) % x.len();
            x[at] ^= (i % 255) as u8 + 1;
            let _ = read(&x, 4096, 1);
        }
        for i in 0..PAGE {
            // The heads of the pages, where it hurts most.
            let mut x = d.clone();
            let at = (i / 16 % (x.len() / PAGE)) * PAGE + i % 16;
            x[at] = x[at].wrapping_add(1 + (i / 16 % 250) as u8);
            let _ = read(&x, 4096, 1);
        }
    }

    #[test]
    fn dates_of_files() {
        assert_eq!(date("Wed, 23 Dec 2026 03:49:01 GMT"), Some(1_797_997_741));
        assert_eq!(date("Tue, 29 Feb 2028 00:00:00 GMT"), Some(1_835_395_200));
        for bad in ["", "yesterday", "Wed, 41 Dec 2026 03:49:01 GMT", "Wed, 23 anF 2026 03:49:01 GMT", "Wed, 23 Dec 2026"] {
            assert_eq!(date(bad), None, "{bad}");
        }
    }
}
