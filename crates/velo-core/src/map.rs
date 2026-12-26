//! Our map format, made from OpenStreetMap data: by the unit itself, or on a computer by `maps` and `mapc`.
//!
//! The map holds the same area at three levels of detail. Each level is a grid of square tiles; a tile
//! is a list of features (areas, lines, places) with coordinates stored as small differences inside the
//! tile, so a zoomed-in view reads only the few tiles it needs.
//!
//! ```text
//! "VMAP" u16 version u16 levels  i32 x0 y0 x1 y1 (world)  u32 data date (Unix time)
//! u32 tiles fetched, if the download was not completed; the region's number, if it is only that region's share of
//! a square; else zero
//! levels x { u8 zoom, u8[3] zero, u32 tx0 ty0 columns rows, u32 offset of the tile index }
//! tile index: columns*rows x { u32 offset, u32 length }; length 0 is a tile that is empty or missing
//! tile: varint string count, strings, then features until the end of the tile
//! feature: u8 class, u8 flags, [varint name], [varint reference], geometry
//!   geometry of a line:  varint n, n x (svar dx, svar dy)
//!   geometry of an area: varint rings, then each ring as a line
//!   geometry of a place: svar x, svar y
//! ```
use crate::bytes::{put_var, Reader};
use crate::geo::{closest_on_segment, Pt, Rect, WORLD_BITS};
use crate::memory::push;
use crate::online::SQUARE_ZOOM;
use alloc::{borrow::Cow, boxed::Box, string::String, sync::Arc, vec::Vec};

/// Coordinates inside a tile run 0..4096, with a small overlap outside.
pub const EXTENT_BITS: u32 = 12;
pub const VERSION: u16 = 4;
/// A middle-scale level still using the source tiles when it could not be rebuilt from detail.
pub(crate) const RAW_OVERVIEW: u32 = 1 << 8;
pub const HEADER_LEN: usize = 32;
pub const LEVEL_LEN: usize = 24;
/// The levels all our maps have, finest first.
pub const ZOOMS: [u8; 3] = [14, 12, 9];

/// What a feature is. The numeric order is the drawing order.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, Hash)]
#[repr(u8)]
pub enum Class {
    Urban = 1,
    Grass,
    Forest,
    Rock,
    Glacier,
    Water,
    Building,
    Stream = 16,
    River,
    Rail,
    Path = 32,
    Track,
    Service,
    Cycleway,
    Minor,
    Tertiary,
    Secondary,
    Primary,
    Trunk,
    Motorway,
    City = 64,
    Town,
    Village,
    Hamlet,
    Pass,
    Peak,
    WaterPoint,
    BikeShop,
    Food,
    Toilets,
    Station,
}

impl Class {
    pub const ALL: [Class; 31] = {
        use Class::*;
        [
            Urban, Grass, Forest, Rock, Glacier, Water, Building, Stream, River, Rail, Path, Track, Service,
            Cycleway, Minor, Tertiary, Secondary, Primary, Trunk, Motorway, City, Town, Village, Hamlet, Pass,
            Peak, WaterPoint, BikeShop, Food, Toilets, Station,
        ]
    };
    pub fn from_u8(v: u8) -> Option<Class> {
        Self::ALL.iter().copied().find(|&c| c as u8 == v)
    }
    pub fn is_area(self) -> bool {
        (self as u8) < 16
    }
    pub fn is_road(self) -> bool {
        (32..64).contains(&(self as u8))
    }
    pub fn is_place(self) -> bool {
        self as u8 >= 64
    }
    /// Something a cyclist may want to stop at. Drawn as a sign, without a name.
    pub fn is_stop(self) -> bool {
        self >= Class::WaterPoint
    }
}

pub mod flag {
    pub const NAME: u8 = 1;
    pub const REF: u8 = 2;
    pub const BRIDGE: u8 = 4;
    pub const TUNNEL: u8 = 8;
    pub const UNPAVED: u8 = 16;
    /// Only carries a name for the road below it; not drawn itself.
    pub const LABEL: u8 = 32;
    /// May be ridden only in the order of its points.
    pub const ONEWAY: u8 = 64;
    /// On the overview, which way it goes does not matter; this says that a lane or cycleway is a long one there.
    pub const MAIN: u8 = ONEWAY;
    /// Closed to bicycles, or private.
    pub const NO_BIKES: u8 = 128;
    /// For a pass: a road goes over it. Not in the files; see `Tile::find_road_passes`.
    pub const ROAD: u8 = 16;
    /// For a cycleway, track, drive or path: a few metres between two roads or in a small park, nothing from farther away. See
    /// `Tile::hide_scraps`.
    pub const SHORT: u8 = ROAD;
}

#[derive(Clone, Copy, Debug)]
pub struct Level {
    pub zoom: u8,
    pub tx0: u32,
    pub ty0: u32,
    pub cols: u32,
    pub rows: u32,
    index: usize,
}

impl Level {
    pub fn tile_size(&self) -> i32 {
        1 << (WORLD_BITS - self.zoom as u32)
    }
    /// World units per unit of tile coordinate.
    pub fn unit(&self) -> i32 {
        self.tile_size() >> EXTENT_BITS
    }
    pub fn origin(&self, tx: u32, ty: u32) -> Pt {
        Pt::new(tx as i32 * self.tile_size(), ty as i32 * self.tile_size())
    }
}

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub struct BadMap;

/// Something that can be read at any place: a file on the storage chip.
pub trait ReadAt: Send + Sync {
    /// Fills `buf` from `at`; false if that is not possible.
    fn read_at(&self, at: u32, buf: &mut [u8]) -> bool;
}

/// Where a map comes from. In memory (or flash) its tiles are used in place; from a file, each is read when
/// it is needed, so a map may be far larger than the memory.
enum Source<'a> {
    Memory(&'a [u8]),
    /// The file, and where in it the map starts.
    File(Box<dyn ReadAt + 'a>, u32),
}

impl<'a> Source<'a> {
    fn get(&self, at: usize, len: usize) -> Option<Cow<'a, [u8]>> {
        match self {
            Source::Memory(d) => d.get(at..at.checked_add(len)?).map(Cow::Borrowed),
            Source::File(f, base) => {
                let mut b = Vec::new();
                if crate::memory::exactly(&mut b, len).is_err() {
                    crate::memory::MISSED.fetch_add(1, core::sync::atomic::Ordering::Relaxed);
                    return None;
                }
                b.resize(len, 0);
                f.read_at(base.checked_add(u32::try_from(at).ok()?)?, &mut b).then_some(Cow::Owned(b))
            }
        }
    }
}

/// What `Map::part` says of a square at the border of a region: it has only what is in that region, which is
/// given by a number made of its id. The neighbour's share of the same square is another file.
pub fn share(region: &str) -> u32 {
    crate::bytes::crc32_update(0, region.as_bytes()) | SHARE
}
const SHARE: u32 = 1 << 31;

/// No tile is this large; a guard against a damaged index asking for all the memory.
const MAX_TILE: usize = 4 << 20;

pub struct Map<'a> {
    data: Source<'a>,
    /// What it is called on the storage chip.
    pub name: String,
    /// Length of the map in bytes.
    pub len: usize,
    pub bounds: Rect,
    pub date: u32,
    /// How many tiles of its plan are in it, if that is not all; or `share`.
    pub part: u32,
    raw_overview: bool,
    pub levels: Vec<Level>,
}

impl<'a> Map<'a> {
    pub fn open(data: &'a [u8]) -> Result<Self, BadMap> {
        Self::parse(Source::Memory(data), data.len()).ok_or(BadMap)
    }
    /// A map that starts at `base` in a file and is `len` bytes long.
    pub fn open_file(file: Box<dyn ReadAt + 'a>, base: u32, len: u32) -> Result<Self, BadMap> {
        Self::parse(Source::File(file, base), len as usize).ok_or(BadMap)
    }
    /// The same without a look at the file: `head` is what `head` gave for it before.
    pub fn open_known(file: Box<dyn ReadAt + 'a>, base: u32, len: u32, head: &[u8]) -> Result<Self, BadMap> {
        Self::read_head(Source::File(file, base), len as usize, head).ok_or(BadMap)
    }
    /// The beginning of the map, which tells what is in it.
    pub fn head(&self) -> Option<Cow<'a, [u8]>> {
        self.data.get(0, HEADER_LEN + self.levels.len() * LEVEL_LEN)
    }
    fn parse(data: Source<'a>, len: usize) -> Option<Self> {
        let count = data.get(6, 2)?;
        let count = u16::from_le_bytes([count[0], count[1]]) as usize;
        if count == 0 || count > 8 {
            return None;
        }
        let head = data.get(0, HEADER_LEN + count * LEVEL_LEN)?;
        Self::read_head(data, len, &head)
    }
    fn read_head(data: Source<'a>, len: usize, head: &[u8]) -> Option<Self> {
        let mut r = Reader::new(head);
        if r.take(4)? != b"VMAP" {
            return None;
        }
        if r.u16()? != VERSION {
            return None;
        }
        let n = r.u16()?;
        let bounds = Rect { x0: r.i32()?, y0: r.i32()?, x1: r.i32()?, y1: r.i32()? };
        // The world begins at 0, and nothing ends before it begins.
        if bounds.x0 < 0 || bounds.y0 < 0 || bounds.x1 < bounds.x0 || bounds.y1 < bounds.y0 {
            return None;
        }
        let (date, part) = (r.u32()?, r.u32()?);
        let mut levels = Vec::new();
        let mut raw_overview = false;
        for _ in 0..n {
            let zoom_and_flags = r.u32()?;
            let zoom = (zoom_and_flags & !RAW_OVERVIEW).try_into().ok()?;
            if zoom == ZOOMS[1] {
                raw_overview = zoom_and_flags & RAW_OVERVIEW != 0;
            }
            let l = Level { zoom, tx0: r.u32()?, ty0: r.u32()?, cols: r.u32()?, rows: r.u32()?, index: r.u32()? as usize };
            let entries = (l.cols as usize).checked_mul(l.rows as usize)?;
            if l.index.checked_add(entries.checked_mul(8)?)? > len {
                return None;
            }
            if zoom as u32 + EXTENT_BITS > WORLD_BITS {
                return None;
            }
            levels.push(l);
        }
        Some(Self { data, name: String::new(), len, bounds, date, part, raw_overview, levels })
    }

    /// Which region's share of a square this is, or 0.
    pub fn share(&self) -> u32 {
        if self.part & SHARE != 0 { self.part } else { 0 }
    }
    pub fn is_share(&self) -> bool {
        self.share() != 0
    }
    /// How far the download got, if it is to be continued.
    pub fn unfinished(&self) -> u32 {
        if self.is_share() { 0 } else { self.part }
    }

    /// Where a tile is: offset and length.
    fn entry(&self, level: usize, tx: u32, ty: u32) -> Option<(usize, usize)> {
        let l = self.levels.get(level)?;
        let (c, r) = (tx.checked_sub(l.tx0)?, ty.checked_sub(l.ty0)?);
        if c >= l.cols || r >= l.rows {
            return None;
        }
        let entry = self.data.get(l.index + (r as usize * l.cols as usize + c as usize) * 8, 8)?;
        let mut rd = Reader::new(&entry);
        let (at, len) = (rd.u32()? as usize, rd.u32()? as usize);
        (len > 0 && len <= MAX_TILE && at.checked_add(len)? <= self.len).then_some((at, len))
    }
    pub fn tile_bytes(&self, level: usize, tx: u32, ty: u32) -> Option<Cow<'a, [u8]>> {
        let (at, len) = self.entry(level, tx, ty)?;
        self.data.get(at, len)
    }

    /// The square of the storage that all of it lies in.
    fn square(&self) -> Option<(u32, u32)> {
        let mut squares = self.levels.iter().map(|l| {
            let d = l.zoom.checked_sub(SQUARE_ZOOM)?;
            let last = |from: u32, n: u32| Some(from.checked_add(n.checked_sub(1)?)? >> d);
            let s = (l.tx0 >> d, l.ty0 >> d);
            (last(l.tx0, l.cols)? == s.0 && last(l.ty0, l.rows)? == s.1).then_some(s)
        });
        let first = squares.next()??;
        squares.all(|s| s == Some(first)).then_some(first)
    }
    /// Width and height on the ground, in kilometres.
    pub fn size_km(&self) -> (f32, f32) {
        let k = self.middle().metres_per_unit() / 1000.0;
        ((self.bounds.x1 - self.bounds.x0) as f32 * k, (self.bounds.y1 - self.bounds.y0) as f32 * k)
    }
    pub fn middle(&self) -> Pt {
        let b = self.bounds;
        Pt::new(b.x0 + (b.x1 - b.x0) / 2, b.y0 + (b.y1 - b.y0) / 2)
    }

    /// The most fitting place name, to call the map by: a city anywhere in it, a town, or a village in the
    /// middle.
    pub fn place(&self) -> Option<String> {
        let mid = self.middle();
        let near = |zoom: i32| self.levels.iter().position(|l| l.zoom as i32 == zoom);
        let half = (self.bounds.x1 - self.bounds.x0) as f32 / 2.0;
        let mut best: Option<(f32, String)> = None;
        let mut look = |level: usize, tx: i32, ty: i32| {
            let l = &self.levels[level];
            let Some(b) = self.tile_bytes(level, tx as u32, ty as u32).filter(|_| tx >= 0 && ty >= 0) else { return };
            let t = Tile::decode(&b);
            for f in &t.features {
                // A city counts as nearer than it is, a village as farther.
                let (far, more) = match f.class {
                    Class::City => (0.15, 0.0),
                    Class::Town => (0.6, 0.1),
                    Class::Village => (1.0, 1.0),
                    _ => continue,
                };
                let (Some(name), Some(&(x, y))) = (t.text(f.name), t.ring(f.rings.0).first()) else { continue };
                let o = l.origin(tx as u32, ty as u32);
                let at = Pt::new(o.x + x as i32 * l.unit(), o.y + y as i32 * l.unit());
                let d = mid.units_to(at) * far + half * more;
                if self.bounds.contains(at) && best.as_ref().is_none_or(|b| d < b.0) {
                    best = Some((d, name.into()));
                }
            }
        };
        // The overview has the cities and towns of the whole map in a few tiles.
        if let Some(level) = near(9) {
            let size = self.levels[level].tile_size();
            for ty in self.bounds.y0 / size..=self.bounds.y1 / size {
                (self.bounds.x0 / size..=self.bounds.x1 / size).take(4).for_each(|tx| look(level, tx, ty));
            }
        }
        if let Some(level) = near(12) {
            let size = self.levels[level].tile_size();
            for (dx, dy) in [(0, 0), (-1, 0), (1, 0), (0, -1), (0, 1), (-1, -1), (1, 1), (-1, 1), (1, -1)] {
                look(level, mid.x / size + dx, mid.y / size + dy);
            }
        }
        best.map(|b| b.1)
    }
}

/// A tile as it is in the maps.
pub struct Found<'a> {
    data: Cow<'a, [u8]>,
    pub raw_overview: bool,
}
impl core::ops::Deref for Found<'_> {
    type Target = [u8];
    fn deref(&self) -> &[u8] {
        &self.data
    }
}

/// Several maps used as one. In an overlap, each tile comes from the map with the largest coverage.
/// The shares of neighbouring regions are put together instead. Cloning the atlas shares its maps.
#[derive(Clone, Default)]
pub struct Atlas<'a>(Arc<Shelves<'a>>);
#[derive(Default)]
struct Shelves<'a> {
    /// Only `new` sets them, together with the lists below.
    maps: Vec<Map<'a>>,
    /// The maps of each square, in the order of the squares. A few countries are more than a thousand maps, and looking
    /// through all of them for every tile takes the unit longer than reading it.
    squares: Vec<((u32, u32), u32)>,
    /// Those that do not keep to one square.
    others: Vec<u32>,
}
impl<'a> From<Vec<Map<'a>>> for Atlas<'a> {
    fn from(maps: Vec<Map<'a>>) -> Self {
        Atlas::new(maps)
    }
}
impl<'a> Atlas<'a> {
    pub fn new(maps: Vec<Map<'a>>) -> Self {
        let (mut squares, mut others) = (Vec::with_capacity(maps.len()), Vec::new());
        for (i, m) in maps.iter().enumerate() {
            match m.square() {
                Some(s) => squares.push((s, i as u32)),
                None => others.push(i as u32),
            }
        }
        squares.sort_unstable();
        Atlas(Arc::new(Shelves { maps, squares, others }))
    }
    pub fn maps(&self) -> &[Map<'a>] {
        &self.0.maps
    }
    /// The maps that may have something of this tile.
    pub(crate) fn near(&self, zoom: u8, tx: u32, ty: u32) -> impl Iterator<Item = &Map<'a>> {
        let here = match zoom.checked_sub(SQUARE_ZOOM) {
            Some(d) => {
                let s = (tx >> d, ty >> d);
                let from = self.0.squares.partition_point(|q| q.0 < s);
                let n = self.0.squares[from..].iter().take_while(|q| q.0 == s).count();
                &self.0.squares[from..from + n]
            }
            None => &self.0.squares[..],
        };
        here.iter().map(|q| q.1).chain(self.0.others.iter().copied()).map(|i| &self.0.maps[i as usize])
    }
    pub fn tile(&self, zoom: u8, tx: u32, ty: u32) -> Option<Found<'a>> {
        let (at, len, m) = self.place_of(zoom, tx, ty)?;
        let mut tile = m.data.get(at, len)?;
        for (at, len, o) in self.shares(m, zoom, tx, ty) {
            // Without the memory for both, the larger one is better than nothing.
            if let Some(both) = o.data.get(at, len).and_then(|b| merge(&tile, &b)) {
                tile = Cow::Owned(both);
            }
        }
        Some(Found { data: tile, raw_overview: m.raw_overview })
    }
    /// Whether a tile has a name that is wanted. The names come first in it, so there is no need to read the rest.
    pub fn names(&self, zoom: u8, tx: u32, ty: u32, wanted: impl Fn(&str) -> bool) -> bool {
        let Some(best) = self.place_of(zoom, tx, ty) else { return false };
        core::iter::once(best).chain(self.shares(best.2, zoom, tx, ty)).any(|(at, len, m)| {
            let mut first = len.min(1024);
            loop {
                let Some(b) = m.data.get(at, first) else { return false };
                if first == len || texts_end(&b).is_some() {
                    return texts(&b).any(&wanted);
                }
                first = (first * 4).min(len);
            }
        })
    }
    fn all_of<'s>(&'s self, zoom: u8, tx: u32, ty: u32) -> impl Iterator<Item = (usize, usize, &'s Map<'a>)> {
        self.near(zoom, tx, ty).filter_map(move |m| {
            let level = m.levels.iter().position(|l| l.zoom == zoom)?;
            let (at, len) = m.entry(level, tx, ty)?;
            Some((at, len, m))
        })
    }
    fn place_of(&self, zoom: u8, tx: u32, ty: u32) -> Option<(usize, usize, &Map<'a>)> {
        let mut best: Option<(usize, usize, &Map<'a>)> = None;
        for t in self.all_of(zoom, tx, ty) {
            if best.as_ref().is_none_or(|b| t.1 > b.1) {
                best = Some(t);
            }
        }
        best
    }
    /// If the best one is only a region's share, those of the others.
    fn shares<'s>(&'s self, best: &'s Map<'a>, zoom: u8, tx: u32, ty: u32) -> impl Iterator<Item = (usize, usize, &'s Map<'a>)> {
        let any = best.is_share();
        self.all_of(zoom, tx, ty).filter(move |t| any && t.2.is_share() && !core::ptr::eq(t.2, best))
    }
    /// Whether any map has this place in it.
    pub fn covers(&self, p: Pt) -> bool {
        let d = WORLD_BITS - SQUARE_ZOOM as u32;
        self.near(SQUARE_ZOOM, (p.x.max(0) >> d) as u32, (p.y.max(0) >> d) as u32).any(|m| m.bounds.contains(p))
    }
}

/// Which fields of a tile have something in them: one bit for each, so that asking costs next to nothing.
struct Fields(Vec<u32>);
impl Fields {
    /// Three metres across in the finest tiles.
    const BITS: u32 = 3;
    const SIDE: usize = 1 << (EXTENT_BITS - Self::BITS);
    const ROW: usize = Self::SIDE / 32;

    fn new() -> Option<Self> {
        let mut v = Vec::new();
        crate::memory::exactly(&mut v, Self::SIDE * Self::ROW).ok()?;
        v.resize(Self::SIDE * Self::ROW, 0);
        Some(Self(v))
    }
    fn at(x: i32, y: i32) -> Option<(usize, u32)> {
        let (x, y) = ((x >> Self::BITS) as usize, (y >> Self::BITS) as usize);
        (x < Self::SIDE && y < Self::SIDE).then(|| (y * Self::ROW + x / 32, 1 << (x % 32)))
    }
    fn set(&mut self, x: i32, y: i32) {
        if let Some((i, bit)) = Self::at(x, y) {
            self.0[i] |= bit;
        }
    }
    fn get(&self, x: i32, y: i32) -> bool {
        Self::at(x, y).is_some_and(|(i, bit)| self.0[i] & bit != 0)
    }
    /// Everything grows by `by` fields to all sides.
    fn widen(&mut self, by: u32) {
        for _ in 0..by {
            for row in self.0.as_chunks_mut::<{ Self::ROW }>().0 {
                let mut before = 0;
                for i in 0..row.len() {
                    let (v, next) = (row[i], row.get(i + 1).copied().unwrap_or(0));
                    row[i] = v | v << 1 | v >> 1 | before >> 31 | next << 31;
                    before = v;
                }
            }
            let mut before = [0; Self::ROW];
            for y in 0..Self::SIDE {
                for (x, before) in before.iter_mut().enumerate() {
                    let i = y * Self::ROW + x;
                    let (v, next) = (self.0[i], self.0.get(i + Self::ROW).copied().unwrap_or(0));
                    self.0[i] = v | *before | next;
                    *before = v;
                }
            }
        }
    }
}
/// Goes along a line of a tile in steps of one field.
fn walk(line: &[(i16, i16)], mut step: impl FnMut(i32, i32)) {
    // What lies far outside costs nothing, whatever a damaged file says.
    let at = |p: (i16, i16)| [p.0, p.1].map(|v| (v as i32).clamp(-64, (1 << EXTENT_BITS) + 64));
    for w in line.windows(2) {
        let ([x0, y0], [x1, y1]) = (at(w[0]), at(w[1]));
        let n = ((x1 - x0).abs().max((y1 - y0).abs()) >> Fields::BITS) + 1;
        // In parts of a unit: no division for each step.
        let (dx, dy) = (((x1 - x0) << 12) / n, ((y1 - y0) << 12) / n);
        for k in 0..n {
            step(x0 + ((dx * k + (dx >> 1)) >> 12), y0 + ((dy * k + (dy >> 1)) >> 12));
        }
    }
}

/// A box in a tile, rounded to sixteenths of it, four bits for each side.
fn cells(of: [i32; 4]) -> u16 {
    of.into_iter().fold(0, |k, v| k << 4 | (v.clamp(0, (1 << EXTENT_BITS) - 1) >> (EXTENT_BITS - 4)) as u16)
}

/// A feature after decoding. `rings` indexes `Tile::rings`, which indexes `Tile::pts`.
#[derive(Clone, Copy, Debug)]
pub struct Feature {
    pub class: Class,
    pub flags: u8,
    pub name: u16,
    pub reference: u16,
    pub rings: (u32, u32),
    /// Bounding box in tile units, to skip what is off the screen.
    pub bbox: (i16, i16, i16, i16),
}
pub const NO_STRING: u16 = u16::MAX;

fn texts_end(data: &[u8]) -> Option<()> {
    let mut r = Reader::new(data);
    (0..r.var()?).try_for_each(|_| r.string().map(drop))
}
/// All texts of a tile, without reading the rest of it.
pub fn texts(data: &[u8]) -> impl Iterator<Item = &str> {
    let mut r = Reader::new(data);
    let n = r.var().unwrap_or(0);
    (0..n).map_while(move |_| r.string())
}

/// A feature as it is written: its class and flags, its two texts, and where its shape is.
type One = (u8, u8, [Option<u32>; 2], (usize, usize));
fn next(r: &mut Reader) -> Option<One> {
    let class = Class::from_u8(r.u8()?)?;
    let flags = r.u8()?;
    let name = if flags & flag::NAME != 0 { Some(r.var()?) } else { None };
    let reference = if flags & flag::REF != 0 { Some(r.var()?) } else { None };
    let from = r.pos();
    for _ in 0..if class.is_area() { r.var()? } else { 1 } {
        let n = if class.is_place() { 1 } else { r.var()? as usize };
        r.skip_vars(n.checked_mul(2)?)?;
    }
    Some((class as u8, flags, [name, reference], (from, r.pos())))
}
/// A tile without its roads. Their names and numbers stay.
pub fn others(t: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    crate::memory::exactly(&mut out, t.len().max(1)).ok()?;
    if t.is_empty() {
        out.push(0);
        return Some(out);
    }
    let mut r = Reader::new(t);
    (0..r.var()?).try_for_each(|_| r.string().map(drop))?;
    out.extend_from_slice(&t[..r.pos()]);
    while !r.is_empty() {
        let from = r.pos();
        let f = next(&mut r)?;
        let road = f.0 & 0xe0 == Class::Path as u8;
        if !road || f.1 & (flag::LABEL | flag::REF) != 0 {
            let at = out.len();
            out.extend_from_slice(&t[from..r.pos()]);
            out[at + 1] |= road as u8 * flag::LABEL;
        }
    }
    Some(out)
}

/// Two halves of a tile as one: those are the shares of two regions. What both have, such as the roads that cross the
/// border, is taken once. `None` if one of them is damaged or the memory is short.
pub fn merge(a: &[u8], b: &[u8]) -> Option<Vec<u8>> {
    let count = |t: &[u8]| Reader::new(t).var();
    let (na, nb) = (count(a)?, count(b)?);
    let mut out: Vec<u8> = Vec::new();
    crate::memory::exactly(&mut out, a.len() + b.len() + b.len() / 8 + 16).ok()?;
    put_var(&mut out, na.checked_add(nb).filter(|n| *n < NO_STRING as u32)?);
    let start = |t: &[u8], n: u32| {
        let mut r = Reader::new(t);
        r.var()?;
        let first = r.pos();
        (0..n).try_for_each(|_| r.string().map(drop))?;
        Some((first, r.pos()))
    };
    let (ta, tb) = (start(a, na)?, start(b, nb)?);
    out.extend_from_slice(&a[ta.0..ta.1]);
    out.extend_from_slice(&b[tb.0..tb.1]);
    out.extend_from_slice(&a[ta.1..]);
    let texts = |t: &'_ [u8], n: u32| -> Vec<(usize, usize)> {
        let mut r = Reader::new(t);
        r.var();
        (0..n)
            .map_while(|_| {
                let len = r.var()? as usize;
                let at = r.pos();
                r.take(len).map(|_| (at, len))
            })
            .collect()
    };
    let (xa, xb) = (texts(a, na), texts(b, nb));
    // What the first one has, by its shape.
    let mut have: Vec<(u32, One)> = Vec::new();
    let mut r = Reader::new(a);
    r.take(ta.1)?;
    while !r.is_empty() {
        let f = next(&mut r)?;
        crate::memory::room(&mut have, 1).ok()?;
        have.push((crate::bytes::crc32_update(0, &a[f.3 .0..f.3 .1]), f));
    }
    have.sort_unstable_by_key(|h| h.0);
    let text = |t: &'_ [u8], x: &[(usize, usize)], i: Option<u32>| -> Vec<u8> { i.and_then(|i| x.get(i as usize)).map_or(Vec::new(), |(at, n)| t[*at..at + n].to_vec()) };
    let mut r = Reader::new(b);
    r.take(tb.1)?;
    while !r.is_empty() {
        let f = next(&mut r)?;
        let shape = &b[f.3 .0..f.3 .1];
        let key = crate::bytes::crc32_update(0, shape);
        let from = have.partition_point(|h| h.0 < key);
        let same = have[from..].iter().take_while(|h| h.0 == key).any(|(_, h)| {
            (h.0, h.1) == (f.0, f.1) && a[h.3 .0..h.3 .1] == *shape && (0..2).all(|k| text(a, &xa, h.2[k]) == text(b, &xb, f.2[k]))
        });
        if !same {
            out.extend_from_slice(&[f.0, f.1]);
            for i in f.2.iter().flatten() {
                put_var(&mut out, if *i < nb { i + na } else { return None });
            }
            out.extend_from_slice(shape);
        }
    }
    Some(out)
}

/// No name is longer than this many bytes. In a damaged tile one can seem to go on over all the others, and drawing that would
/// take more memory than the unit has.
const LONGEST: usize = 255;
fn shorter(s: &str) -> &str {
    let mut n = s.len().min(LONGEST);
    while !s.is_char_boundary(n) {
        n -= 1;
    }
    &s[..n]
}

#[derive(Default)]
pub struct Tile {
    pub features: Vec<Feature>,
    /// Where the features of each class start, after `sort`.
    groups: Vec<(Class, u32)>,
    /// Which sixteenths of the tile each feature lies in: its box, with four bits for each side. To read all of a feature
    /// from external memory takes ten times as long, and most of them are off the screen.
    cells: Vec<u16>,
    pub rings: Vec<(u32, u32)>,
    pub pts: Vec<(i16, i16)>,
    /// All texts one after the other, and where each one ends.
    texts: String,
    ends: Vec<u32>,
    /// There was no memory for the rest of it.
    pub cramped: bool,
}

impl Tile {
    /// Decodes what it can. A damaged tile gives the features before the damage, never a panic.
    pub fn decode(data: &[u8]) -> Tile {
        Self::decode_shown(data, true)
    }
    /// The same for a picture. Without `paths` only those that lead from one road to another are in it: see `shown::link`.
    pub fn decode_shown(data: &[u8], paths: bool) -> Tile {
        let mut t = Tile::default();
        let mut r = Reader::new(data);
        // A point takes two bytes at least, so this is enough at once. Without the memory for it, a hole in the map
        // is better than the end of the program.
        if crate::memory::exactly(&mut t.pts, data.len() / 2).is_err() {
            t.cramped = true;
            return t;
        }
        let _ = t.read(&mut r, true, |c, flags| paths || c != Class::Path || flags & flag::LABEL != 0);
        t.pts.shrink_to_fit();
        t.features.shrink_to_fit();
        t.rings.shrink_to_fit();
        t
    }
    /// Only the features that are wanted, without any texts: for who looks at many tiles for a short time.
    pub fn decode_only(data: &[u8], want: impl Fn(Class, u8) -> bool) -> Tile {
        let mut t = Tile::default();
        let _ = t.read(&mut Reader::new(data), false, want);
        t
    }
    /// Marks the passes that a road goes over: between mountains there are many more that only a footpath crosses,
    /// and most of those are higher. `near` is in units of the tile.
    pub fn find_road_passes(&mut self, near: f32) {
        for i in 0..self.features.len() {
            if self.features[i].class != Class::Pass {
                continue;
            }
            let Some(&(x, y)) = self.ring(self.features[i].rings.0).first() else { continue };
            let (p, m) = (Pt::new(x as i32, y as i32), near as i32 + 1);
            let road = self.features.iter().filter(|f| (Class::Minor..=Class::Motorway).contains(&f.class)).any(|f| {
                let b = f.bbox;
                let close = (b.0 as i32 - m..=b.2 as i32 + m).contains(&p.x) && (b.1 as i32 - m..=b.3 as i32 + m).contains(&p.y);
                close && self.ring(f.rings.0).windows(2).any(|w| {
                    let [a, b] = [w[0], w[1]].map(|q| Pt::new(q.0 as i32, q.1 as i32));
                    closest_on_segment(p, a, b).1 <= near
                })
            });
            if road {
                self.features[i].flags |= flag::ROAD;
            }
        }
    }
    /// Trails for mountain bikes are cycleways to the map if a bicycle is on their signs. On a road bicycle nobody wants to be
    /// led there, and dozens of bends down a slope are the loudest thing in the picture, so what winds that much is a track.
    /// `metre`: in units of the tile. `much`: how many right angles in 100 m; in an overview the small ones are gone.
    pub fn find_trails(&mut self, metre: f32, much: f32) {
        for i in 0..self.features.len() {
            if self.features[i].class != Class::Cycleway || self.features[i].flags & flag::LABEL != 0 {
                continue;
            }
            let (x0, y0, x1, y1) = self.features[i].bbox;
            if ((x1 as i32 - x0 as i32).max(y1 as i32 - y0 as i32) as f32) < 40.0 * metre {
                continue;
            }
            // How far it goes, and by how much it turns on the way: the sine is enough, and a full one from a right angle on.
            let (mut long, mut turns) = (0.0f32, 0.0f32);
            let mut last: Option<(f32, f32)> = None;
            for w in self.ring(self.features[i].rings.0).windows(2) {
                let (x, y) = (w[1].0 as f32 - w[0].0 as f32, w[1].1 as f32 - w[0].1 as f32);
                let l = libm::sqrtf(x * x + y * y);
                if l < metre {
                    continue;
                }
                let d = (x / l, y / l);
                if let Some(o) = last {
                    turns += if o.0 * d.0 + o.1 * d.1 < 0.0 { 1.0 } else { (o.0 * d.1 - o.1 * d.0).abs() };
                }
                (last, long) = (Some(d), long + l);
            }
            if long > 250.0 * metre && turns * 100.0 * metre > much * long {
                self.features[i].class = Class::Track;
            }
        }
    }
    /// Takes out the pavements, crossings and platforms: paths that keep within `near` of a road or a railway. In a town there
    /// are more of them than of all the rest, and on the screen they are a dotted line on top of every street. They are not
    /// marked as what they are.
    pub fn drop_pavements(&mut self, near: f32) {
        let road = |f: &Feature| (f.class.is_road() && f.class != Class::Path || f.class == Class::Rail) && f.flags & (flag::LABEL | flag::TUNNEL) == 0;
        let path = |f: &Feature| f.class == Class::Path && f.flags & flag::LABEL == 0;
        if !self.features.iter().any(path) {
            return;
        }
        // Without the room for it they stay: too much on the map is better than none of it.
        let Some(mut roads) = Fields::new() else { return };
        for f in self.features.iter().filter(|f| road(f)) {
            walk(self.ring(f.rings.0), |x, y| roads.set(x, y));
        }
        roads.widen((near / (1 << Fields::BITS) as f32 + 0.5) as u32);
        let (rings, pts) = (&self.rings, &self.pts);
        self.features.retain(|f| {
            let (mut all, mut beside) = (0u32, 0u32);
            if path(f) {
                let (a, b) = rings[f.rings.0 as usize];
                walk(&pts[a as usize..b as usize], |x, y| (all, beside) = (all + 1, beside + roads.get(x, y) as u32));
            }
            all == 0 || beside * 4 < all * 3
        });
    }
    /// Hides scraps of cycleways, tracks and drives: where one only crosses a road or runs along it for a moment, between lanes
    /// that are part of the road and not in the map, and where one leads from nowhere to nowhere, such as what is left of a car
    /// park. A short cut between two streets stays, marked as short. `short`, `alone` for what touches no road, and `near`, the
    /// width of a road, are in units of the tile. `paths`: whether paths are on the map.
    pub fn hide_scraps(&mut self, short: f32, alone: f32, near: f32, paths: bool) {
        let ways: Vec<usize> = (0..self.features.len())
            .filter(|&i| {
                let f = &self.features[i];
                match f.class {
                    Class::Path => paths,
                    Class::Cycleway | Class::Track | Class::Service => f.flags & flag::LABEL == 0,
                    _ => false,
                }
            })
            .collect();
        // What hangs together has one number: the lowest among its pieces.
        let mut group: Vec<usize> = (0..ways.len()).collect();
        let ends: Vec<[(i16, i16); 2]> = ways.iter().map(|&i| self.ring(self.features[i].rings.0)).map(|r| [r.first(), r.last()].map(|p| p.copied().unwrap_or_default())).collect();
        let mut at: Vec<((i16, i16), usize)> = ends.iter().enumerate().flat_map(|(k, e)| e.map(|p| (p, k))).collect();
        at.sort_unstable();
        fn top(group: &mut [usize], mut k: usize) -> usize {
            while group[k] != k {
                group[k] = group[group[k]];
                k = group[k];
            }
            k
        }
        for w in at.windows(2).filter(|w| w[0].0 == w[1].0) {
            let (a, b) = (top(&mut group, w[0].1), top(&mut group, w[1].1));
            group[a.max(b)] = a.min(b);
        }
        let mut long = alloc::vec![0.0f32; ways.len()];
        for (k, &i) in ways.iter().enumerate() {
            let g = top(&mut group, k);
            long[g] += self.ring(self.features[i].rings.0).windows(2).map(|w| ((w[1].0 as f32 - w[0].0 as f32), (w[1].1 as f32 - w[0].1 as f32))).map(|(x, y)| libm::hypotf(x, y)).sum::<f32>();
            // It goes on in the next tile.
            let edge = |v: i16| v <= 0 || v as i32 >= 1 << EXTENT_BITS;
            if ends[k].iter().any(|p| edge(p.0) || edge(p.1)) {
                long[g] = f32::MAX;
            }
        }
        // The roads that come near to each of 16 by 16 fields, so that only a few have to be measured.
        const FIELD: u32 = EXTENT_BITS - 4;
        let m = near as i32 + 1;
        let field = |v: i32| (v >> FIELD).clamp(0, 15) as usize;
        let touched = |t: &Tile, ring: u32| {
            let mut fields = [0u16; 16];
            for w in t.ring(ring).windows(2) {
                let span = |a: i16, b: i16| (field(a.min(b) as i32 - m), field(a.max(b) as i32 + m));
                let ((x0, x1), (y0, y1)) = (span(w[0].0, w[1].0), span(w[0].1, w[1].1));
                let row = ((2u32 << x1) - (1 << x0)) as u16;
                fields[y0..=y1].iter_mut().for_each(|f| *f |= row);
            }
            fields
        };
        let each = |fields: [u16; 16], f: &mut dyn FnMut(usize)| {
            for (y, mut row) in fields.into_iter().enumerate() {
                while row != 0 {
                    f(16 * y + row.trailing_zeros() as usize);
                    row &= row - 1;
                }
            }
        };
        let mut start = [0u32; 257];
        let mut roads: Vec<u32> = Vec::new();
        let is_road = |f: &&Feature| (Class::Service..=Class::Motorway).contains(&f.class) && f.class != Class::Cycleway;
        if long.iter().any(|l| *l <= alone) {
            for f in self.features.iter().filter(is_road) {
                each(touched(self, f.rings.0), &mut |c| start[c] += 1);
            }
            // From how many to where each field ends; filling it moves that to where it begins.
            (1..257).for_each(|c| start[c] += start[c - 1]);
            // Without room for the list they stay: too much on the map is better than none of it.
            if crate::memory::exactly(&mut roads, start[256] as usize).is_err() {
                return;
            }
            roads.resize(start[256] as usize, 0);
            for f in self.features.iter().filter(is_road) {
                each(touched(self, f.rings.0), &mut |c| {
                    start[c] -= 1;
                    roads[start[c] as usize] = f.rings.0;
                });
            }
        }
        // Another road than the one that is asked about.
        let on_road = |t: &Tile, p: Pt, me: u32| {
            let c = field(p.x) + 16 * field(p.y);
            roads[start[c] as usize..start[c + 1] as usize].iter().any(|r| {
                *r != me && t.ring(*r).windows(2).any(|w| {
                    let ([ax, ay], [bx, by]) = ([w[0].0 as i32, w[0].1 as i32], [w[1].0 as i32, w[1].1 as i32]);
                    let close = (ax.min(bx) - m..=ax.max(bx) + m).contains(&p.x) && (ay.min(by) - m..=ay.max(by) + m).contains(&p.y);
                    close && closest_on_segment(p, Pt::new(ax, ay), Pt::new(bx, by)).1 <= near
                })
            })
        };
        let point = |p: (i16, i16)| Pt::new(p.0 as i32, p.1 as i32);
        let mut leads = alloc::vec![false; ways.len()];
        for (k, e) in ends.iter().enumerate() {
            let g = top(&mut group, k);
            if long[g] <= alone && !leads[g] {
                leads[g] = e.iter().any(|&p| on_road(self, point(p), self.features[ways[k]].rings.0));
            }
        }
        for (k, &i) in ways.iter().enumerate() {
            let g = top(&mut group, k);
            let f = self.features[i];
            // The walks of a small park are specks from farther away.
            if f.class == Class::Path && f.flags & flag::LABEL == 0 && long[g] < 2.5 * alone {
                self.features[i].flags |= flag::SHORT;
            }
            if long[g] > alone || leads[g] && (long[g] > short || f.class == Class::Service) || f.class == Class::Path {
                continue;
            }
            let r = self.ring(f.rings.0);
            let (a, b) = (point(r[(r.len() - 1) / 2]), point(r[r.len() / 2]));
            let scrap = !leads[g] || on_road(self, Pt::new((a.x + b.x) / 2, (a.y + b.y) / 2), f.rings.0);
            self.features[i].flags |= if scrap { flag::SHORT | flag::LABEL } else { flag::SHORT };
        }
    }
    /// The roads with their names.
    pub fn decode_roads(data: &[u8]) -> Tile {
        let mut t = Tile::default();
        let _ = t.read(&mut Reader::new(data), true, |c, _| c.is_road());
        t
    }
    /// Towns and villages only.
    pub fn decode_places(data: &[u8]) -> Tile {
        let mut t = Tile::default();
        let _ = t.read(&mut Reader::new(data), true, |c, _| matches!(c, Class::City | Class::Town | Class::Village | Class::Pass | Class::Peak));
        t
    }
    /// What one may look for by name: roads, and everything that is a point.
    pub fn decode_named(data: &[u8]) -> Tile {
        let mut t = Tile::default();
        let _ = t.read(&mut Reader::new(data), true, |c, _| c.is_road() || c.is_place());
        t
    }
    /// Puts features of one kind next to each other, so that a kind that is not shown costs nothing.
    pub fn sort(&mut self) {
        self.features.sort_unstable_by_key(|f| (f.class, f.rings.0));
        self.groups.clear();
        for (i, f) in self.features.iter().enumerate() {
            if self.groups.last().is_none_or(|g| g.0 != f.class) {
                self.groups.push((f.class, i as u32));
            }
        }
        self.cells = Vec::new();
        // Without the memory for them all features are looked at.
        if crate::memory::exactly(&mut self.cells, self.features.len()).is_ok() {
            self.cells.extend(self.features.iter().map(|f| cells([f.bbox.0, f.bbox.1, f.bbox.2, f.bbox.3].map(|v| v as i32))));
        }
    }
    /// After `sort`: those of a group that may touch a box.
    pub fn near(&self, group: core::ops::Range<usize>, of: [i32; 4]) -> impl Iterator<Item = (usize, &Feature)> {
        let k = cells(of);
        let (x0, y0, x1, y1) = (k >> 12, k >> 8 & 15, k >> 4 & 15, k & 15);
        let near = move |k: &u16| k >> 12 <= x1 && k >> 4 & 15 >= x0 && k >> 8 & 15 <= y1 && k & 15 >= y0;
        group.filter(move |&i| self.cells.get(i).is_none_or(near)).map(|i| (i, &self.features[i]))
    }
    /// After `sort`: the kinds in this tile, and which features belong to each.
    pub fn groups(&self) -> impl Iterator<Item = (Class, core::ops::Range<usize>)> + '_ {
        let end = |i: usize| self.groups.get(i + 1).map_or(self.features.len(), |g| g.1 as usize);
        self.groups.iter().enumerate().map(move |(i, g)| (g.0, g.1 as usize..end(i)))
    }
    /// How much memory it takes.
    pub fn bytes(&self) -> usize {
        self.pts.capacity() * 4 + self.cells.capacity() * 2 + self.features.capacity() * size_of::<Feature>() + self.rings.capacity() * 8 + self.texts.capacity() + self.ends.capacity() * 4 + size_of::<Tile>()
    }

    fn read(&mut self, r: &mut Reader, texts: bool, want: impl Fn(Class, u8) -> bool) -> Option<()> {
        for _ in 0..r.var()? {
            if !texts {
                let n = r.var()? as usize;
                r.take(n)?;
                continue;
            }
            let text = shorter(r.string()?);
            if self.texts.capacity() - self.texts.len() < text.len() {
                let more = text.len().max(self.texts.len() / 4).max(256);
                self.enough(|t| crate::memory::letters(&mut t.texts, more).is_ok())?;
            }
            self.texts.push_str(text);
            let end = self.texts.len() as u32;
            self.enough(|t| push(&mut t.ends, end).is_ok())?;
        }
        while !r.is_empty() {
            let class = Class::from_u8(r.u8()?)?;
            let flags = r.u8()?;
            let text = |bit: u8, r: &mut Reader| -> Option<u16> {
                Some(if flags & bit != 0 { r.var()?.min(NO_STRING as u32) as u16 } else { NO_STRING })
            };
            let name = text(flag::NAME, r)?;
            let reference = text(flag::REF, r)?;
            if !want(class, flags) {
                for _ in 0..if class.is_area() { r.var()? } else { 1 } {
                    let n = if class.is_place() { 1 } else { r.var()? as usize };
                    r.skip_vars(n.checked_mul(2)?)?;
                }
                continue;
            }
            let first = self.rings.len() as u32;
            if class.is_place() {
                self.points(r, 1)?;
            } else {
                for _ in 0..if class.is_area() { r.var()? } else { 1 } {
                    let n = r.var()?;
                    self.points(r, n)?;
                }
            }
            let rings = (first, self.rings.len() as u32);
            let (from, to) = (self.rings.get(first as usize)?.0, self.pts.len() as u32);
            let mut b = (i16::MAX, i16::MAX, i16::MIN, i16::MIN);
            for &(x, y) in &self.pts[from as usize..to as usize] {
                b = (b.0.min(x), b.1.min(y), b.2.max(x), b.3.max(y));
            }
            self.enough(|t| push(&mut t.features, Feature { class, flags, name, reference, rings, bbox: b }).is_ok())?;
        }
        Some(())
    }
    /// Notes it if there is no memory for the rest: a tile that is only half there must not pass for a whole one.
    fn enough(&mut self, take: impl FnOnce(&mut Self) -> bool) -> Option<()> {
        let ok = take(self);
        self.cramped |= !ok;
        ok.then_some(())
    }

    fn points(&mut self, r: &mut Reader, n: u32) -> Option<()> {
        let start = self.pts.len() as u32;
        // Two bytes for each at the least.
        let n = n.min(r.left() as u32 / 2 + 1);
        self.enough(|t| crate::memory::room(&mut t.pts, n as usize).is_ok())?;
        let (mut x, mut y) = (0i32, 0i32);
        for _ in 0..n {
            x = x.wrapping_add(r.svar()?);
            y = y.wrapping_add(r.svar()?);
            self.pts.push((i16::try_from(x).ok()?, i16::try_from(y).ok()?));
        }
        let ring = (start, self.pts.len() as u32);
        self.enough(|t| push(&mut t.rings, ring).is_ok())
    }

    pub fn ring(&self, i: u32) -> &[(i16, i16)] {
        let (a, b) = self.rings[i as usize];
        &self.pts[a as usize..b as usize]
    }
    pub fn text(&self, i: u16) -> Option<&str> {
        let i = i as usize;
        let to = *self.ends.get(i)? as usize;
        let from = i.checked_sub(1).map_or(0, |i| self.ends[i] as usize);
        self.texts.get(from..to).filter(|s| !s.is_empty())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bytes::*;
    use alloc::vec;

    fn sample() -> Vec<u8> {
        let mut t = Vec::new();
        put_var(&mut t, 1);
        put_string(&mut t, "Rue de l'Église");
        t.extend([Class::Minor as u8, flag::NAME]);
        put_var(&mut t, 0);
        put_var(&mut t, 2);
        for v in [100, 200, -50, 4000] {
            put_svar(&mut t, v);
        }
        t.extend([Class::Water as u8, 0]);
        put_var(&mut t, 1);
        put_var(&mut t, 3);
        for v in [0, 0, 10, 0, 0, 10] {
            put_svar(&mut t, v);
        }
        t.extend([Class::Peak as u8, 0]);
        put_svar(&mut t, 7);
        put_svar(&mut t, 8);
        t
    }

    #[test]
    fn decodes_lines_areas_and_places() {
        let t = Tile::decode(&sample());
        assert_eq!(t.features.len(), 3);
        assert_eq!(t.text(t.features[0].name), Some("Rue de l'Église"));
        assert_eq!(t.ring(t.features[0].rings.0), &[(100, 200), (50, 4200)]);
        assert_eq!(t.features[0].bbox, (50, 200, 100, 4200));
        assert_eq!(t.ring(t.features[1].rings.0).len(), 3);
        assert_eq!(t.ring(t.features[2].rings.0), &[(7, 8)]);
    }

    #[test]
    fn two_shares_become_one_tile() {
        let mut b = Vec::new();
        put_var(&mut b, 2);
        put_string(&mut b, "Other");
        put_string(&mut b, "Rue de l'Église");
        // The same road, with its name in another place; another road there; and a peak with a name.
        for (n, x) in [(1, 100), (0, 101)] {
            b.extend([Class::Minor as u8, flag::NAME]);
            put_var(&mut b, n);
            put_var(&mut b, 2);
            [x, 200, -50, 4000].iter().for_each(|v| put_svar(&mut b, *v));
        }
        b.extend([Class::Peak as u8, flag::NAME]);
        put_var(&mut b, 0);
        [70, 80].iter().for_each(|v| put_svar(&mut b, *v));
        let t = Tile::decode(&merge(&sample(), &b).unwrap());
        assert_eq!(t.features.len(), 5);
        assert_eq!(t.features[3..].iter().map(|f| (f.class, t.text(f.name).unwrap(), t.ring(f.rings.0)[0])).collect::<Vec<_>>(), [(Class::Minor, "Other", (101, 200)), (Class::Peak, "Other", (70, 80))]);
        // With itself it stays what it was, and damage gives nothing or something, never a crash.
        assert_eq!(merge(&sample(), &sample()).map(|m| Tile::decode(&m).features.len()), Some(3));
        for i in 0..b.len() {
            let mut d = b.clone();
            d[i] ^= 0x55;
            let _ = (merge(&sample(), &d), merge(&d, &sample()), merge(&b[..i], &sample()), merge(&sample(), &b[..i]));
        }
    }

    #[test]
    fn the_list_of_squares_finds_the_same_maps_as_a_look_at_all() {
        // Many small maps on squares next to each other, two on the same one, and a large one across them.
        let level = |zoom: u8, tx0: u32, ty0: u32, cols: u32, rows: u32| Level { zoom, tx0, ty0, cols, rows, index: 0 };
        let map = |levels: Vec<Level>| {
            let l = levels[levels.len() - 1];
            let d = WORLD_BITS - l.zoom as u32;
            let bounds = Rect { x0: (l.tx0 << d) as i32, y0: (l.ty0 << d) as i32, x1: ((l.tx0 + l.cols) << d) as i32, y1: ((l.ty0 + l.rows) << d) as i32 };
            Map { data: Source::Memory(&[]), name: String::new(), len: 0, bounds, date: 0, part: 0, raw_overview: false, levels }
        };
        let square = |x: u32, y: u32| map(vec![level(14, x << 5, y << 5, 32, 32), level(12, x << 3, y << 3, 8, 8), level(9, x, y, 1, 1)]);
        let mut maps: Vec<Map> = (0..40).map(|i| square(270 - i % 8, 180 + i / 8)).collect();
        maps.push(square(265, 181));
        maps.push(map(vec![level(14, (264 << 5) + 7, 181 << 5, 90, 40), level(12, (264 << 3) + 1, 181 << 3, 24, 10), level(9, 264, 181, 3, 2)]));
        let atlas = Atlas::new(maps);
        assert_eq!((atlas.0.squares.len(), atlas.0.others.len()), (41, 1));
        for (zoom, tx, ty) in (260..274).flat_map(|x| (178..188).map(move |y| (x, y))).flat_map(|(x, y)| [(9, x, y), (12, (x << 3) + 5, (y << 3) + 1), (14, (x << 5) + 31, y << 5)]) {
            let has = |m: &&Map| m.levels.iter().any(|l| l.zoom == zoom && (l.tx0..l.tx0 + l.cols).contains(&tx) && (l.ty0..l.ty0 + l.rows).contains(&ty));
            let mut found: Vec<usize> = atlas.near(zoom, tx, ty).filter(has).map(|m| m as *const Map as usize).collect();
            found.sort_unstable();
            let all: Vec<usize> = atlas.maps().iter().filter(has).map(|m| m as *const Map as usize).collect();
            assert_eq!(found, all, "{zoom} {tx} {ty}");
            let d = WORLD_BITS - zoom as u32;
            let p = Pt::new((tx << d) as i32 + 9, (ty << d) as i32 + 9);
            assert_eq!(atlas.covers(p), atlas.maps().iter().any(|m| m.bounds.contains(p)));
        }
        assert!(!Atlas::default().covers(Pt::new(5, 5)));
    }

    #[test]
    fn a_pass_with_a_road_is_told_from_one_without() {
        let mut t = Vec::new();
        put_var(&mut t, 0);
        // A road and a path, both 1,000 units long, and a pass near each of them.
        for (class, y) in [(Class::Tertiary, 100), (Class::Path, 900)] {
            t.extend([class as u8, 0]);
            put_var(&mut t, 2);
            [0, y, 1000, 0].iter().for_each(|v| put_svar(&mut t, *v));
        }
        for (class, y) in [(Class::Pass, 120), (Class::Pass, 910), (Class::Peak, 110), (Class::Pass, 125)] {
            t.extend([class as u8, 0]);
            put_svar(&mut t, 500);
            put_svar(&mut t, y);
        }
        let mut t = Tile::decode(&t);
        assert_eq!(t.features.len(), 6);
        t.find_road_passes(21.0);
        let road: Vec<bool> = t.features.iter().map(|f| f.flags & flag::ROAD != 0).collect();
        assert_eq!(road, [false, false, true, false, false, false], "only the pass that is near enough to the road");
    }

    fn tile_of(lines: &[(Class, u8, [i32; 4])]) -> Vec<u8> {
        let mut t = Vec::new();
        put_var(&mut t, 0);
        for (class, flags, l) in lines {
            t.extend([*class as u8, *flags]);
            put_var(&mut t, 2);
            l.iter().for_each(|v| put_svar(&mut t, *v));
        }
        t
    }
    #[test]
    fn pavements_crossings_and_platforms_are_not_shown_but_paths_are() {
        // Each line is a point and the way to the other one. A road, a railway, and paths in all places.
        let gone = [
            (Class::Path, 0, [200, 1025, 2600, 0]),
            (Class::Path, 0, [200, 975, 40, 0]),
            (Class::Path, 0, [1500, 980, 0, 40]),
            (Class::Path, 0, [1900, 2020, 300, 0]),
            // Along the border of the tile, where the fields end.
            (Class::Path, 0, [4090, 100, 0, 800]),
        ];
        let stay = [
            (Class::Path, 0, [1500, 1000, 0, 400]),
            (Class::Path, 0, [200, 1070, 2600, 0]),
            (Class::Path, 0, [500, 3000, 900, 700]),
            // It joins two roads, so it is one for the eye.
            (Class::Path, flag::LABEL, [600, 1020, 300, 0]),
            (Class::Cycleway, 0, [200, 1020, 2600, 0]),
        ];
        let roads = [(Class::Minor, 0, [100, 1000, 3000, 0]), (Class::Rail, 0, [100, 2000, 3000, 0]), (Class::Tertiary, 0, [4094, 0, 0, 4000])];
        let data = tile_of(&[&roads[..], &gone, &stay].concat());
        let mut t = Tile::decode(&data);
        assert_eq!(t.features.len(), 13);
        t.drop_pavements(30.0);
        let left: Vec<(Class, (i16, i16))> = t.features.iter().map(|f| (f.class, t.ring(f.rings.0)[0])).collect();
        assert_eq!(left, [&roads[..], &stay].concat().iter().map(|l| (l.0, (l.2[0] as i16, l.2[1] as i16))).collect::<Vec<_>>());
        // Without the layer only what joins two roads is read at all.
        let t = Tile::decode_shown(&data, false);
        assert_eq!(t.features.iter().filter(|f| f.class == Class::Path).map(|f| f.flags).collect::<Vec<_>>(), [flag::LABEL]);
        assert_eq!((t.features.len(), t.pts.len()), (5, 10));
    }
    #[test]
    fn fields_grow_to_all_sides_and_not_around_the_border() {
        let mut f = Fields::new().unwrap();
        for (x, y) in [(1000, 1000), (0, 0), (4095, 2000), (-1, 50), (50, 4096)] {
            f.set(x, y);
        }
        f.widen(2);
        let around = |x: i32, y: i32| (-4..=4).flat_map(|j| (-4..=4).map(move |i| (i, j))).filter(|(i, j)| f.get(x + 8 * i, y + 8 * j)).count();
        assert_eq!((around(1000, 1000), around(0, 0), around(4095, 2000), around(0, 2000), around(48, 4080)), (25, 9, 15, 0, 0));
        assert!(f.get(1016, 984) && !f.get(1024, 1000) && !f.get(1000, 975));
    }
    #[test]
    fn the_walks_of_a_small_park_are_short_and_long_paths_are_not() {
        let t = tile_of(&[
            (Class::Minor, 0, [100, 100, 3000, 0]),
            (Class::Path, 0, [500, 1000, 200, 0]),
            (Class::Path, 0, [700, 1000, 0, 200]),
            (Class::Path, 0, [500, 2000, 2000, 0]),
            (Class::Path, flag::LABEL, [500, 3000, 200, 0]),
        ]);
        let mut t = Tile::decode(&t);
        t.hide_scraps(300.0, 300.0, 20.0, true);
        let flags: Vec<u8> = t.features.iter().filter(|f| f.class == Class::Path).map(|f| f.flags).collect();
        assert_eq!(flags, [flag::SHORT, flag::SHORT, 0, flag::LABEL]);
        let hidden = |i: usize, mpp: f32| crate::shown::hidden(&t.features[i], mpp);
        assert!(hidden(1, 7.0) && !hidden(1, 4.0) && !hidden(3, 7.0));
    }

    #[test]
    fn scraps_of_cycleways_are_not_shown_but_short_cuts_are() {
        let mut t = Vec::new();
        put_var(&mut t, 0);
        // Two streets, 200 apart, and cycleways: across one of them, from one to the other, in the open, a long one in the
        // open, and one that goes on in the next tile.
        let lines = [
            (Class::Minor, [100, 1000, 3000, 0]),
            (Class::Minor, [100, 1200, 3000, 0]),
            (Class::Cycleway, [500, 990, 0, 20]),
            (Class::Cycleway, [900, 1000, 0, 200]),
            (Class::Cycleway, [900, 2000, 0, 100]),
            (Class::Cycleway, [900, 2500, 900, 0]),
            (Class::Cycleway, [4050, 3000, 46, 0]),
        ];
        for (class, l) in lines {
            t.extend([class as u8, 0]);
            put_var(&mut t, 2);
            l.iter().for_each(|v| put_svar(&mut t, *v));
        }
        let mut t = Tile::decode(&t);
        assert_eq!(t.features.len(), 7);
        t.hide_scraps(300.0, 300.0, 20.0, true);
        let ways: Vec<u8> = t.features.iter().filter(|f| f.class == Class::Cycleway).map(|f| f.flags).collect();
        let gone = flag::SHORT | flag::LABEL;
        assert_eq!(ways, [gone, flag::SHORT, gone, 0, 0]);
    }

    #[test]
    fn a_name_that_does_not_end_is_cut() {
        let mut t = Vec::new();
        put_var(&mut t, 2);
        put_string(&mut t, &"é".repeat(9000));
        put_string(&mut t, "Rue");
        let t = Tile::decode(&t);
        assert_eq!((t.text(0).unwrap().len(), t.text(1)), (254, Some("Rue")));
    }

    #[test]
    fn any_truncation_or_flipped_byte_is_survived() {
        let s = sample();
        for n in 0..s.len() {
            Tile::decode(&s[..n]);
            for v in [0u8, 0x7f, 0x80, 0xff] {
                let mut d = s.clone();
                d[n] = v;
                Tile::decode(&d);
            }
        }
        assert!(Map::open(&s).is_err());
        assert!(Map::open(b"VMAP\x01\x00\xff\xff").is_err());
    }
}
