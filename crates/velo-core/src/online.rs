//! Downloading a map on the unit: which tiles an area needs, and writing them to the storage chip as they come.
//!
//! The source is OpenFreeMap, whose terms allow saving areas for offline use up to 3,000 tiles and 50 MB
//! per download, with at most four requests at a time and a User-Agent that names the app.
//!
//! The file header goes in last, after everything has been read back and checked. If the power goes
//! during a download, what there is of it goes at the next start: there is never a broken map.
use crate::build::{map_head, map_head_len, Grid};
use crate::bytes::crc32_update;
use crate::geo::{Pt, Rect, WORLD_BITS};
use crate::map::ZOOMS;
use crate::mvt;
use crate::pack;
use alloc::{collections::{BTreeMap, BTreeSet}, vec, vec::Vec};

pub const MAX_TILES: usize = 3000;
pub const MAX_BYTES: usize = 50_000_000;
pub const SOURCE: &str = "https://tiles.openfreemap.org/planet";
pub const USER_AGENT: &str = concat!("velo-rs/", env!("CARGO_PKG_VERSION"), " (offline map for a bike computer)");
/// Shown wherever the map's origin is.
pub const CREDIT: [&str; 2] = ["Map: OpenFreeMap", "© OpenMapTiles © OpenStreetMap"];

/// Countries and regions are fetched in squares: one tile of the coarsest level and everything below it. They are
/// the same for everyone, so neighbouring regions share them and they fit together without gaps.
pub const SQUARE_ZOOM: u8 = 9;
pub const SECTOR: usize = 4096;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TileId {
    pub level: usize,
    pub z: u8,
    pub x: u32,
    pub y: u32,
}

impl TileId {
    /// `None` for a zoom that our maps do not have.
    pub fn at(z: u8, x: u32, y: u32) -> Option<TileId> {
        Some(TileId { level: ZOOMS.iter().position(|q| *q == z)?, z, x, y })
    }
    /// The square of the world's grid that it is in.
    pub fn square(&self) -> (u32, u32) {
        let s = self.z.saturating_sub(SQUARE_ZOOM);
        (self.x >> s, self.y >> s)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Plan {
    pub bounds: Rect,
    grids: Vec<Grid>,
    /// Set if this is a square of the grid.
    pub square: Option<(u32, u32)>,
    /// Tiles left out at the front, because an earlier download has them.
    pub skipped: usize,
    /// In download order: the overview first, then the detail from the middle outwards, so that whatever
    /// does not fit or is not waited for is at the edge.
    pub tiles: Vec<TileId>,
}

impl Plan {
    /// A square `km` wide.
    pub fn around(centre: Pt, km: f32) -> Plan {
        let u = (km * 500.0 / centre.metres_per_unit()) as i32;
        let b = Rect { x0: centre.x - u, y0: centre.y - u, x1: centre.x + u, y1: centre.y + u };
        Self::make(b, centre, |_, _| true)
    }

    /// One square of the world's grid.
    pub fn square(s: (u32, u32)) -> Plan {
        let b = square_bounds(s);
        let mid = Pt::new(b.x0 + (b.x1 - b.x0) / 2, b.y0 + (b.y1 - b.y0) / 2);
        Plan { square: Some(s), ..Self::make(b, mid, |_, _| true) }
    }
    /// What an earlier download that got this far has left.
    pub fn rest(mut self, done: usize) -> Plan {
        let n = done.min(self.tiles.len());
        self.tiles.drain(..n);
        self.skipped += n;
        self
    }

    /// Everything within `km` of a route.
    pub fn along(route: &[Pt], km: f32) -> Plan {
        let first = route.first().copied().unwrap_or_default();
        let u = (km * 1000.0 / first.metres_per_unit()) as i32;
        let mut b = Rect::EMPTY;
        let mut near: BTreeSet<(u32, u32)> = BTreeSet::new();
        let shift = WORLD_BITS - ZOOMS[0] as u32;
        let size = 1 << shift;
        for s in route.windows(2) {
            b.add(s[0]);
            b.add(s[1]);
            // Steps shorter than a tile, so that no tile is stepped over.
            let n = (s[0].units_to(s[1]) / (size / 2) as f32) as i32 + 1;
            for i in 0..=n {
                let p = s[0].lerp(s[1], i as f32 / n as f32);
                for x in (p.x - u).max(0) >> shift..=(p.x + u) >> shift {
                    for y in (p.y - u).max(0) >> shift..=(p.y + u) >> shift {
                        near.insert((x as u32, y as u32));
                    }
                }
            }
        }
        let b = Rect { x0: b.x0 - u, y0: b.y0 - u, x1: b.x1 + u, y1: b.y1 + u };
        Self::make(b, first, |x, y| near.contains(&(x, y)))
    }

    fn make(b: Rect, centre: Pt, wanted: impl Fn(u32, u32) -> bool) -> Plan {
        let end = (1 << WORLD_BITS) - 1;
        let b = Rect { x0: b.x0.clamp(0, end), y0: b.y0.clamp(0, end), x1: b.x1.clamp(0, end), y1: b.y1.clamp(0, end) };
        let mut grids = Vec::new();
        let mut tiles = Vec::new();
        for (level, &z) in ZOOMS.iter().enumerate() {
            let s = WORLD_BITS - z as u32;
            let (x0, y0) = ((b.x0 >> s) as u32, (b.y0 >> s) as u32);
            let g = Grid { zoom: z, x0, y0, cols: (b.x1 >> s) as u32 - x0 + 1, rows: (b.y1 >> s) as u32 - y0 + 1 };
            let mut own: Vec<TileId> = Vec::new();
            for y in y0..y0 + g.rows {
                for x in x0..x0 + g.cols {
                    if level > 0 || wanted(x, y) {
                        own.push(TileId { level, z, x, y });
                    }
                }
            }
            let half = 1 << (s - 1);
            own.sort_by_key(|t| {
                let (dx, dy) = ((((t.x as i32) << s) + half - centre.x) as i64, (((t.y as i32) << s) + half - centre.y) as i64);
                dx * dx + dy * dy
            });
            grids.push(g);
            own.extend(tiles);
            tiles = own;
        }
        Plan { bounds: b, grids, square: None, skipped: 0, tiles }
    }

    /// What to ask about for its detailed tiles: all of it, or along a route the parts that it goes through.
    pub fn areas(&self) -> Vec<Rect> {
        let shift = |z: u8| WORLD_BITS - z as u32;
        let detailed = || self.tiles.iter().filter(|t| t.level == 0);
        let mut parts: BTreeMap<(u32, u32), Rect> = BTreeMap::new();
        for t in detailed() {
            let s = shift(t.z);
            let (x, y) = ((t.x << s) as i32, (t.y << s) as i32);
            let b = parts.entry((t.x >> 4, t.y >> 4)).or_insert(Rect::EMPTY);
            b.add(Pt::new(x, y));
            b.add(Pt::new(x + (1 << s) - 1, y + (1 << s) - 1));
        }
        let mut all = Rect::EMPTY;
        parts.values().for_each(|b| [Pt::new(b.x0, b.y0), Pt::new(b.x1, b.y1)].iter().for_each(|p| all.add(*p)));
        let wide = |a: i32, b: i32| ((b as i64 - a as i64) >> shift(ZOOMS[0])) as usize + 1;
        // More than half of the whole box: then one question is the simplest.
        if !parts.is_empty() && 2 * detailed().count() > wide(all.x0, all.x1) * wide(all.y0, all.y1) {
            return alloc::vec![all];
        }
        parts.into_values().collect()
    }

    pub fn too_large(&self) -> bool {
        self.tiles.len() > MAX_TILES
    }
}

pub fn square_bounds((x, y): (u32, u32)) -> Rect {
    let s = WORLD_BITS - SQUARE_ZOOM as u32;
    let (x0, y0) = ((x as i32) << s, (y as i32) << s);
    Rect { x0, y0, x1: x0 + (1 << s) - 1, y1: y0 + (1 << s) - 1 }
}
/// The square a place is in.
pub fn square_at(p: Pt) -> (u32, u32) {
    let s = WORLD_BITS - SQUARE_ZOOM as u32;
    ((p.x >> s) as u32, (p.y >> s) as u32)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StoreError;

/// The part of flash that belongs to us. Writing needs erased sectors, as flash does.
pub trait Store {
    fn size(&self) -> usize;
    /// `at` and `len` are whole sectors.
    fn erase(&mut self, at: usize, len: usize) -> Result<(), StoreError>;
    fn write(&mut self, at: usize, data: &[u8]) -> Result<(), StoreError>;
    fn read(&mut self, at: usize, data: &mut [u8]) -> Result<(), StoreError>;
}

/// Where the map starts in the file: after the file header and two table entries.
const MAP_AT: usize = 48;

/// One unreadable tile leaves a gap in the map; it does not spoil the rest.
pub fn convert(data: &[u8], id: TileId) -> Vec<u8> {
    mvt::convert(data, id.z).unwrap_or_default()
}

pub struct Download<S: Store> {
    store: S,
    plan: Plan,
    /// Tiles handed in so far.
    count: usize,
    route: Vec<u8>,
    date: u32,
    entries: Vec<(u32, u32)>,
    /// First entry of each level.
    first: Vec<usize>,
    /// Next free byte, the bytes waiting to be written there, and the end of the erased part.
    at: usize,
    buffer: Vec<u8>,
    erased: usize,
    pub received: usize,
    pub stored: usize,
    /// The detail tiles stored, to tell whether the map is worth keeping.
    pub detail: usize,
    pub full: bool,
    /// There is memory for much of the map at once, as on a computer: the overview becomes better, and the file smaller.
    pub roomy: bool,
    /// Then: the tiles that may change until all are there, by their entries.
    held: BTreeMap<usize, Vec<u8>>,
    /// What `Map::part` will say, if that is not the number of tiles.
    pub part: Option<u32>,
}

impl<S: Store> Download<S> {
    pub fn new(mut store: S, plan: Plan, route: Vec<u8>, date: u32) -> Result<Self, StoreError> {
        let mut first = Vec::new();
        let mut n = 0;
        for g in &plan.grids {
            first.push(n);
            n += g.len();
        }
        let head = (MAP_AT + map_head_len(&plan.grids)).next_multiple_of(SECTOR);
        if head + route.len() + SECTOR > store.size() {
            return Err(StoreError);
        }
        // This also makes the old file invalid, before any of it is overwritten.
        store.erase(0, head)?;
        Ok(Self { store, plan, count: 0, route, date, entries: vec![(0, 0); n], first, at: head, buffer: Vec::new(), erased: head, received: 0, stored: 0, detail: 0, full: false, roomy: false, held: BTreeMap::new(), part: None })
    }

    /// Hands in a tile as received; `None` if the server has nothing there. Returns false when there is no
    /// point in fetching more.
    pub fn put(&mut self, id: TileId, data: Option<&[u8]>) -> Result<bool, StoreError> {
        self.put_converted(id, data.map(|d| (d.len(), convert(d, id))))
    }

    /// The last tiles of a resumed square may all be empty, for example along a coast.
    /// Their replies still complete the map that is already on the chip.
    pub fn worth_keeping(&self) -> bool {
        self.detail > 0 || self.plan.skipped > 0 && self.count == self.plan.tiles.len()
    }
    /// Progress of the entire map, including the tiles already saved before a stop.
    pub fn progress(&self) -> crate::net::NetEvent {
        let skipped = self.plan.skipped;
        crate::net::NetEvent::Progress { done: skipped + self.count, total: skipped + self.plan.tiles.len(), bytes: self.received }
    }

    /// Tiles handed in so far.
    pub fn count(&self) -> usize {
        self.count
    }

    /// The same with the length it arrived in and what `convert` made of it, which can be done elsewhere.
    pub fn put_converted(&mut self, id: TileId, tile: Option<(usize, Vec<u8>)>) -> Result<bool, StoreError> {
        let Some((len, tile)) = tile else {
            self.count += 1;
            return Ok(true);
        };
        self.received += len;
        let end = self.at + self.buffer.len();
        if end + tile.len() + self.route.len() + 16 > self.store.size() {
            self.full = true;
            return Ok(false);
        }
        self.count += 1;
        let g = &self.plan.grids[id.level];
        let (col, row) = (id.x.wrapping_sub(g.x0), id.y.wrapping_sub(g.y0));
        if col >= g.cols || row >= g.rows {
            // Not of this map.
            return Ok(true);
        }
        let i = self.first[id.level] + (row * g.cols + col) as usize;
        if !tile.is_empty() {
            self.stored += tile.len();
            self.detail += (id.level == 0) as usize;
            if self.roomy {
                self.held.insert(i, tile);
            } else {
                self.entries[i] = ((end - MAP_AT) as u32, tile.len() as u32);
                self.buffer.extend_from_slice(&tile);
            }
        }
        if self.buffer.len() >= 8 * SECTOR {
            self.flush()?;
        }
        Ok(self.received < MAX_BYTES)
    }

    /// Makes the overview out of the detailed tiles, now that all of them are here. False if that was not possible.
    fn overview(&mut self) -> Result<bool, StoreError> {
        // Only a map that has all of itself, not the second half of one.
        let done = self.part.is_some() || self.count >= self.plan.tiles.len() && self.plan.skipped == 0;
        // In a square or a region's share of one, what is not here does not exist.
        let whole = self.part.is_some() || self.plan.square.is_some();
        self.flush()?;
        if self.plan.grids.len() < 2 || !done {
            self.let_go()?;
            return Ok(false);
        }
        let (grids, first, roomy) = (self.plan.grids.clone(), self.first.clone(), self.roomy);
        let entry = |level: usize, x: u32, y: u32| {
            let g = grids[level];
            let (c, r) = (x.wrapping_sub(g.x0), y.wrapping_sub(g.y0));
            (c < g.cols && r < g.rows).then(|| first[level] + (r * g.cols + c) as usize)
        };
        // Both sides need the file, one after the other.
        let me = core::cell::RefCell::new((&mut *self, Ok(())));
        // Then the one from still farther away, out of that one. The unit has no memory for a whole square.
        for from in 0..if roomy && whole { grids.len() - 1 } else { 1 } {
            let g = [grids[from], grids[from + 1]];
            let side = if roomy && whole { g[1].cols.max(g[1].rows).min(16) } else { 1 };
            crate::overview::improve(g, side, (whole, roomy && from == 0), &mut |level, x, y| {
                let i = entry(from + level, x, y)?;
                let mut me = me.borrow_mut();
                if let Some(t) = me.0.held.get(&i) {
                    return Some(t.clone());
                }
                let (at, len) = me.0.entries[i];
                let mut b = Vec::new();
                if len == 0 || crate::memory::exactly(&mut b, len as usize).is_err() {
                    return None;
                }
                b.resize(len as usize, 0);
                me.0.store.read(MAP_AT + at as usize, &mut b).ok().map(|_| b)
            }, &mut |level, x, y, t| {
                let mut me = me.borrow_mut();
                let Some(i) = entry(from + level, x, y) else { return };
                if roomy {
                    me.0.held.insert(i, t);
                } else if me.1.is_ok() {
                    me.1 = me.0.append(i, &t);
                }
            });
        }
        me.into_inner().1?;
        self.let_go()?;
        Ok(true)
    }
    /// Writes what was held back.
    fn let_go(&mut self) -> Result<(), StoreError> {
        core::mem::take(&mut self.held).into_iter().try_for_each(|(i, t)| self.append(i, &t))
    }
    /// Writes a tile to the end of the file.
    fn append(&mut self, entry: usize, tile: &[u8]) -> Result<(), StoreError> {
        let end = self.at + self.buffer.len();
        if end + tile.len() + self.route.len() + 16 > self.store.size() {
            return Ok(());
        }
        self.entries[entry] = if tile.is_empty() { (0, 0) } else { ((end - MAP_AT) as u32, tile.len() as u32) };
        self.buffer.extend_from_slice(tile);
        if self.buffer.len() >= 8 * SECTOR { self.flush() } else { Ok(()) }
    }

    fn flush(&mut self) -> Result<(), StoreError> {
        let end = self.at + self.buffer.len();
        if end > self.erased {
            let to = end.next_multiple_of(SECTOR);
            self.store.erase(self.erased, to - self.erased)?;
            self.erased = to;
        }
        self.store.write(self.at, &self.buffer)?;
        self.at = end;
        self.buffer.clear();
        Ok(())
    }

    /// Completes the file with whatever has arrived. Returns its length.
    pub fn finish(self) -> Result<usize, StoreError> {
        self.finish_with().map(|r| r.0)
    }
    /// The same, and gives back where it was written.
    pub fn finish_with(mut self) -> Result<(usize, S), StoreError> {
        let rebuilt = self.overview()?;
        let map_len = self.at + self.buffer.len() - MAP_AT;
        while !(self.at + self.buffer.len()).is_multiple_of(16) {
            self.buffer.push(0);
        }
        let route_at = self.at + self.buffer.len();
        let route = core::mem::take(&mut self.route);
        self.buffer.extend_from_slice(&route);
        self.flush()?;
        let total = self.at;
        let mut head = map_head(self.plan.bounds, self.date, &self.plan.grids, &self.entries);
        if !rebuilt {
            use crate::map::{HEADER_LEN, LEVEL_LEN, RAW_OVERVIEW, ZOOMS};
            if let Some(level) = self.plan.grids.iter().position(|g| g.zoom == ZOOMS[1]) {
                let at = HEADER_LEN + level * LEVEL_LEN;
                let zoom_and_flags = ZOOMS[1] as u32 | RAW_OVERVIEW;
                head[at..at + 4].copy_from_slice(&zoom_and_flags.to_le_bytes());
            }
        }
        let short = (self.count < self.plan.tiles.len()).then_some((self.plan.skipped + self.count) as u32);
        if let Some(n) = self.part.or(short) {
            // The last field of the header says how far it got, so that it can be continued.
            head[28..32].copy_from_slice(&n.to_le_bytes());
        }
        // Up to the first tile; otherwise whatever was on the storage chip before would be in the file.
        head.resize((MAP_AT + head.len()).next_multiple_of(SECTOR) - MAP_AT, 0);
        self.store.write(MAP_AT, &head)?;
        let mut toc = Vec::new();
        let parts = [(pack::MAP, MAP_AT, map_len), (pack::ROUTE, route_at, route.len())];
        for (kind, at, len) in parts {
            toc.extend_from_slice(&kind);
            toc.extend_from_slice(&(at as u32).to_le_bytes());
            toc.extend_from_slice(&(len as u32).to_le_bytes());
            toc.extend_from_slice(&[0; 4]);
        }
        self.store.write(16, &toc)?;
        // The checksum is of what the flash really holds.
        let mut crc = 0;
        let mut buf = vec![0; 4 * SECTOR];
        let mut at = 16;
        while at < total {
            // Whole sectors from the second piece on.
            let n = (buf.len() - at % buf.len()).min(total - at);
            self.store.read(at, &mut buf[..n])?;
            crc = crc32_update(crc, &buf[..n]);
            at += n;
        }
        let mut head = Vec::from(*b"VPAK");
        head.extend_from_slice(&1u16.to_le_bytes());
        head.extend_from_slice(&2u16.to_le_bytes());
        head.extend_from_slice(&(total as u32).to_le_bytes());
        head.extend_from_slice(&crc.to_le_bytes());
        self.store.write(0, &head)?;
        Ok((total, self.store))
    }
}

/// The address pattern and the date of the data, from the server's description of itself.
pub fn read_source(json: &str) -> Option<(&str, u32)> {
    let url = json.split_once("\"tiles\"")?.1.split_once('[')?.1.split('"').nth(1)?;
    if !(url.starts_with("https://") && url.contains("{z}/{x}/{y}")) {
        return None;
    }
    // ".../planet/20261220_080001_pt/{z}/..."
    let day = url.split('/').find(|p| p.len() > 9 && p.as_bytes()[8] == b'_' && p[..8].bytes().all(|b| b.is_ascii_digit()));
    let date = day.and_then(|d| Some((d[..4].parse().ok()?, d[4..6].parse().ok()?, d[6..8].parse().ok()?))).map_or(0, |(y, m, d)| unix_day(y, m, d) * 86_400);
    Some((url, date))
}

/// Days since 1970 of a calendar date.
fn unix_day(y: u32, m: u32, d: u32) -> u32 {
    let (y, m) = if m > 2 { (y, m - 3) } else { (y - 1, m + 9) };
    365 * y + y / 4 - y / 100 + y / 400 + (153 * m + 2) / 5 + d - 1 - 719_468
}

/// Day, month and year of a Unix time.
pub fn calendar(t: u32) -> (u32, u32, u32) {
    let z = t / 86_400 + 719_468;
    let era = z / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (doy - (153 * mp + 2) / 5 + 1, m, yoe + era * 400 + (m <= 2) as u32)
}

/// Memory that behaves like flash, for tests and for the PC tool.
pub struct MemoryStore(pub Vec<u8>);
impl Store for &mut MemoryStore {
    fn size(&self) -> usize {
        self.0.len()
    }
    fn erase(&mut self, at: usize, len: usize) -> Result<(), StoreError> {
        if !at.is_multiple_of(SECTOR) || !len.is_multiple_of(SECTOR) {
            return Err(StoreError);
        }
        self.0.get_mut(at..at + len).ok_or(StoreError)?.fill(0xff);
        Ok(())
    }
    fn write(&mut self, at: usize, data: &[u8]) -> Result<(), StoreError> {
        let to = self.0.get_mut(at..at + data.len()).ok_or(StoreError)?;
        // Writing where something already is would corrupt it on real flash.
        if to.iter().any(|b| *b != 0xff) {
            return Err(StoreError);
        }
        to.copy_from_slice(data);
        Ok(())
    }
    fn read(&mut self, at: usize, data: &mut [u8]) -> Result<(), StoreError> {
        data.copy_from_slice(self.0.get(at..at + data.len()).ok_or(StoreError)?);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::map::{Map, Tile};
    use crate::pack::Pack;

    fn tile() -> Vec<u8> {
        mvt::sample::tile(&[("transportation", &[(2, &[("class", "primary")], &[(0, 1000), (1000, 1500), (4000, 1000)])])])
    }
    fn place() -> Pt {
        Pt::from_lat_lon(47.27, 11.4)
    }

    #[test]
    fn plans_stay_within_the_terms() {
        for (km, most) in [(15.0, 130), (25.0, 320), (40.0, 780)] {
            let p = Plan::around(place(), km);
            assert!(p.tiles.len() <= most && !p.too_large(), "{km} km: {}", p.tiles.len());
            assert_eq!(p.tiles.iter().map(|t| (t.z, t.x, t.y)).collect::<BTreeSet<_>>().len(), p.tiles.len());
            assert_eq!(p.tiles[0].z, 9);
        }
        assert!(Plan::around(place(), 150.0).too_large());
    }

    #[test]
    fn what_to_ask_about_covers_every_detailed_tile_and_little_more() {
        let p = place();
        let along: Vec<Pt> = (0..40).map(|i| Pt::new(p.x + i * 100_000, p.y + i * 70_000)).collect();
        for (plan, areas) in [(Plan::around(p, 20.0), 1..2), (Plan::square(square_at(p)), 1..2), (Plan::along(&along, 2.0), 5..20)] {
            let v = plan.areas();
            assert!(areas.contains(&v.len()), "{v:?}");
            let wide = |b: &Rect| ((b.x1 - b.x0) as i64 >> 16) * ((b.y1 - b.y0) as i64 >> 16);
            let (mut n, half) = (0, 1 << 15);
            for t in plan.tiles.iter().filter(|t| t.level == 0) {
                assert!(v.iter().any(|b| b.contains(Pt::new(((t.x << 16) + half) as i32, ((t.y << 16) + half) as i32))));
                n += 1;
            }
            assert!(v.iter().map(wide).sum::<i64>() < 4 * n, "{} for {n}", v.iter().map(wide).sum::<i64>());
        }
        assert!(Plan::around(p, 20.0).rest(100_000).areas().is_empty());
    }

    #[test]
    fn squares_fit_together_and_stay_within_the_terms() {
        let s = square_at(place());
        let (a, b) = (Plan::square(s), Plan::square((s.0 + 1, s.1)));
        assert_eq!((a.tiles.len(), a.square), (1024 + 64 + 1, Some(s)));
        assert!(!a.too_large() && a.bounds.contains(place()));
        assert_eq!(a.bounds.x1 + 1, b.bounds.x0);
        assert!(b.tiles.iter().all(|t| !a.tiles.contains(t)));
        assert_eq!(a.tiles[0].z, 9);
    }

    #[test]
    fn along_a_route_is_a_corridor() {
        let r = [Pt::from_lat_lon(47.0, 11.0), Pt::from_lat_lon(47.3, 11.5)];
        let c = Plan::along(&r, 1.5);
        let whole = c.grids[0].len();
        let fine = c.tiles.iter().filter(|t| t.z == 14).count();
        assert!(fine * 2 < whole && fine > 40, "{fine} of {whole}");
        // Every point of the route is covered.
        for i in 0..=200 {
            let p = r[0].lerp(r[1], i as f32 / 200.0);
            assert!(c.tiles.iter().any(|t| t.z == 14 && t.x == (p.x >> 16) as u32 && t.y == (p.y >> 16) as u32));
        }
    }

    #[test]
    fn a_download_becomes_a_map_the_unit_opens() {
        let mut m = MemoryStore(vec![0xaa; 1 << 20]);
        let plan = Plan::around(place(), 15.0);
        let mut d = Download::new(&mut m, plan.clone(), b"route bytes".to_vec(), 1_797_724_800).unwrap();
        for t in &plan.tiles {
            // The server has nothing for one tile, and another arrives damaged.
            let bytes = tile();
            let data = if t.x % 7 == 0 { None } else if t.x % 7 == 1 { Some(&b"oops"[..]) } else { Some(&bytes[..]) };
            assert_eq!(d.put(*t, data), Ok(true));
        }
        let len = d.finish().unwrap();
        let p = Pack::open(&m.0).unwrap();
        assert!(len <= m.0.len());
        assert_eq!(p.part(pack::ROUTE), Some(&b"route bytes"[..]));
        let bytes = p.part(pack::MAP).unwrap();
        let map = Map::open(bytes).unwrap();
        assert!(map.bounds.contains(place()) && map.date == 1_797_724_800);
        let mut incompatible = bytes.to_vec();
        incompatible[4..6].copy_from_slice(&(crate::map::VERSION - 1).to_le_bytes());
        assert!(Map::open(&incompatible).is_err());
        for t in &plan.tiles {
            let got = map.tile_bytes(t.level, t.x, t.y).map(|b| Tile::decode(&b).features.len());
            assert_eq!(got, if t.x % 7 < 2 { None } else { Some(1) });
        }
    }

    #[test]
    fn stops_when_full_and_an_interrupted_one_is_no_map() {
        let mut m = MemoryStore(vec![0; 6 * SECTOR]);
        let plan = Plan::around(place(), 25.0);
        let mut d = Download::new(&mut m, plan.clone(), vec![7; 500], 0).unwrap();
        // A tile of real size: many separate roads.
        let pts: Vec<Vec<(i32, i32)>> = (0..60).map(|i| vec![(i * 9, 0), (4000 - i * 31, 4000)]).collect();
        let f: Vec<_> = pts.iter().map(|p| (2, &[("class", "minor")][..], &p[..])).collect();
        let big = mvt::sample::tile(&[("transportation", &f)]);
        let n = plan.tiles.iter().take_while(|t| d.put(**t, Some(&big)).unwrap()).count();
        assert!(d.full && n > 10 && n < plan.tiles.len());
        d.finish().unwrap();
        let p = Pack::open(&m.0).unwrap();
        assert_eq!(p.part(pack::ROUTE).unwrap().len(), 500);
        let bytes = p.part(pack::MAP).unwrap();
        let level = Map::open(bytes).unwrap().levels.iter().position(|l| l.zoom == crate::map::ZOOMS[1]).unwrap();
        let at = crate::map::HEADER_LEN + level * crate::map::LEVEL_LEN;
        let zoom_and_flags = u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
        assert_ne!(zoom_and_flags & crate::map::RAW_OVERVIEW, 0);
        let mut d = Download::new(&mut m, plan.clone(), vec![], 0).unwrap();
        plan.tiles.iter().take(9).for_each(|t| {
            d.put(*t, Some(&big)).unwrap();
        });
        drop(d);
        assert!(Pack::open(&m.0).is_err());
    }

    #[test]
    fn reads_the_server_description() {
        let j = r#"{"tilejson":"3.0.0","tiles":["https://tiles.openfreemap.org/planet/20261220_080001_pt/{z}/{x}/{y}.pbf"],"a":1}"#;
        let (u, d) = read_source(j).unwrap();
        assert!(u.ends_with("{z}/{x}/{y}.pbf"));
        assert_eq!(calendar(d), (20, 12, 2026));
        assert_eq!(calendar(951_782_400), (29, 2, 2000));
        assert!(read_source("<html>").is_none() && read_source(r#"{"tiles":["http://x/{z}/{x}/{y}"]}"#).is_none());
    }
}
