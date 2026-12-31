//! Converts online map tiles (Mapbox Vector Tiles) into ours: those of the tile server, with the OpenMapTiles layers,
//! and those of Geofabrik's packages for whole regions, with the Shortbread layers. No name of a layer is in both.
//!
//! The online tiles use the same grid and the same 4096 steps per tile as our format, so this only has
//! to pick what a cyclist needs, thin the lines, and write it down.
use crate::build::{Thin, TileOut};
use crate::bytes::Reader;
use crate::geo::Pt;
use crate::map::{flag, Class};
use crate::memory::{room, NoRoom};
use crate::both_ways::stretches;
use crate::extras::Extra;
use alloc::{boxed::Box, collections::BTreeMap, format, string::String, vec::Vec};
use miniz_oxide::inflate::{core::{decompress, inflate_flags::TINFL_FLAG_USING_NON_WRAPPING_OUTPUT_BUF, DecompressorOxide}, TINFLStatus};

/// More than any real tile unpacks to; a guard against nonsense.
const MAX_UNPACKED: usize = 3 << 20;

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum BadTile {
    /// Not a map tile, or a damaged one.
    Damaged,
    /// There was no piece of memory large enough. The same tile can be tried again.
    NoRoom,
}
use BadTile::Damaged;
impl From<NoRoom> for BadTile {
    fn from(_: NoRoom) -> Self {
        BadTile::NoRoom
    }
}

/// What a converter may keep from one tile to the next, in bytes. A city needs more; that is given back, for the fields around
/// it do not.
pub const KEEP: usize = 256 << 10;

/// Converts tiles one after the other in the same memory. Asking the unit's slow external memory for tens of
/// thousands of small pieces took more time than the work itself.
#[derive(Default)]
pub struct Converter {
    /// Another way to unpack, if the hardware has one: from the packed data into a block of just the right size.
    pub unpacker: Option<Box<dyn FnMut(&[u8], &mut [u8]) -> bool>>,
    /// Counts microseconds, for `spent`: on unpacking; on the rest; and of that on lines and areas, on joining and
    /// thinning lines, and on putting the tile together.
    pub clock: Option<fn() -> u32>,
    pub spent: [u32; 5],
    inflate: Option<Box<DecompressorOxide>>,
    raw: Vec<u8>,
    work: Work,
}
#[derive(Default)]
struct Work {
    /// The points of one feature, or of all lines of a layer.
    pts: Vec<Pt>,
    starts: Vec<usize>,
    /// Pieces of lines: whose, and where they are in `pts`.
    parts: Vec<(u32, u32, u32)>,
    joiner: Joiner,
    thin: Thin,
    out: Vec<Pt>,
    ends: Vec<usize>,
    clock: Option<fn() -> u32>,
    spent: [u32; 3],
}
impl Work {
    fn held(&self) -> usize {
        fn of<T>(v: &Vec<T>) -> usize {
            v.capacity() * core::mem::size_of::<T>()
        }
        let j = &self.joiner;
        of(&self.pts) + of(&self.starts) + of(&self.parts) + of(&self.out) + of(&self.ends) + self.thin.held() + of(&j.ends) + of(&j.used) + of(&j.chain)
    }
    fn now(&self) -> u32 {
        self.clock.map_or(0, |c| c())
    }
    fn count(&mut self, what: usize, since: u32) {
        self.spent[what] += self.now().wrapping_sub(since);
    }
}

impl Converter {
    /// `data` as received: gzip or plain. The result is our tile, empty if there is nothing to show.
    pub fn convert(&mut self, data: &[u8], zoom: u8) -> Result<Vec<u8>, BadTile> {
        self.convert_with(data, zoom, &Extra::default())
    }
    /// The same with what is not in the tile itself.
    pub fn convert_with(&mut self, data: &[u8], zoom: u8, extra: &Extra) -> Result<Vec<u8>, BadTile> {
        if !data.starts_with(&[0x1f, 0x8b]) {
            return tile(data, zoom, &mut self.work, extra);
        }
        let clock = self.clock;
        let now = || clock.map_or(0, |c| c());
        (self.work.clock, self.work.spent) = (clock, [0; 3]);
        let start = now();
        let r = self.unpack(data);
        let between = now();
        let r = r.and_then(|_| tile(&self.raw, zoom, &mut self.work, extra));
        let [lines, joining, writing] = self.work.spent;
        self.spent = [between.wrapping_sub(start), now().wrapping_sub(between), lines, joining, writing];
        if r == Err(BadTile::NoRoom) || self.raw.capacity() + self.work.held() > KEEP {
            (self.raw, self.work) = Default::default();
        }
        r
    }
    /// Only the sea, the lakes and the wide rivers of a tile: areas, each with its rings, in 4096ths of the tile. For the
    /// coasts of a country from far away, see `regions::Outline`.
    pub fn water(&mut self, data: &[u8]) -> Result<Vec<Vec<Vec<Pt>>>, BadTile> {
        if data.starts_with(&[0x1f, 0x8b]) {
            self.unpack(data)?;
        }
        let d = if data.starts_with(&[0x1f, 0x8b]) { &self.raw[..] } else { data };
        let mut out = Vec::new();
        let mut r = Reader::new(d);
        while !r.is_empty() {
            let (3, Field::Bytes(b)) = field(&mut r).ok_or(Damaged)? else { continue };
            let Some(l) = layer(b)?.filter(|l| matches!(l.name, "water" | "ocean" | "water_polygons")) else { continue };
            let mut r = Reader::new(l.data);
            while !r.is_empty() {
                let (2, Field::Bytes(d)) = field(&mut r).ok_or(Damaged)? else { continue };
                let f = Feature::new(&l, d).ok_or(Damaged)?;
                if f.kind != 3 || area(l.name, &f) != Some(Class::Water) {
                    continue;
                }
                self.work.pts.clear();
                f.parts(&mut self.work.pts, &mut self.work.starts)?;
                let rings = self.work.starts.windows(2).map(|s| &self.work.pts[s[0]..s[1]]).filter(|r| r.len() > 3);
                out.push(rings.map(<[Pt]>::to_vec).collect());
            }
        }
        Ok(out)
    }
    /// Into one block of the size that the end of the file tells. Growing it bit by bit would need three times
    /// as much; and where there is no room, the tile is lost and not the whole program.
    fn unpack(&mut self, data: &[u8]) -> Result<(), BadTile> {
        let (body, len) = gzip_body(data).zip(unpacked_len(data)).ok_or(Damaged)?;
        self.raw.clear();
        if self.raw.capacity() < len {
            // Not both the old one and the new one.
            self.raw = Vec::new();
            crate::memory::exactly(&mut self.raw, len).map_err(|_| NoRoom)?;
        }
        self.raw.resize(len, 0);
        if let Some(u) = &mut self.unpacker {
            return u(body, &mut self.raw).then_some(()).ok_or(Damaged);
        }
        let inflate = self.inflate.get_or_insert_default();
        inflate.init();
        let (status, _, n) = decompress(inflate, body, &mut self.raw, 0, TINFL_FLAG_USING_NON_WRAPPING_OUTPUT_BUF);
        (status == TINFLStatus::Done && n == len).then_some(()).ok_or(Damaged)
    }
}
pub fn convert(data: &[u8], zoom: u8) -> Result<Vec<u8>, BadTile> {
    Converter::default().convert(data, zoom)
}

/// How much memory a tile may need while it is converted: as much again as it has unpacked, measured with `sim lean`.
pub fn needs(data: &[u8]) -> usize {
    2 * unpacked_len(data).unwrap_or(data.len()) + (208 << 10)
}
pub fn unpacked_len(data: &[u8]) -> Option<usize> {
    let n = data.len().checked_sub(4)?;
    Some(u32::from_le_bytes(data[n..].try_into().ok()?) as usize).filter(|n| *n <= MAX_UNPACKED)
}

fn gzip_body(d: &[u8]) -> Option<&[u8]> {
    let mut r = Reader::new(d);
    let head = r.take(10)?;
    let flags = head[3];
    if flags & 4 != 0 {
        let n = r.u16()? as usize;
        r.take(n)?;
    }
    for f in [8, 16] {
        if flags & f != 0 {
            while r.u8()? != 0 {}
        }
    }
    if flags & 2 != 0 {
        r.take(2)?;
    }
    d.get(r.pos()..d.len().checked_sub(8)?)
}

enum Field<'a> {
    Num(u32),
    Bytes(&'a [u8]),
    Fixed(&'a [u8]),
}

/// The next field of a protobuf message: its number and content.
fn field<'a>(r: &mut Reader<'a>) -> Option<(u32, Field<'a>)> {
    let key = num(r)?;
    let v = match key & 7 {
        2 => {
            let n = num(r)? as usize;
            Field::Bytes(r.take(n)?)
        }
        0 => Field::Num(num(r)?),
        1 => Field::Fixed(r.take(8)?),
        5 => Field::Fixed(r.take(4)?),
        _ => return None,
    };
    Some((key >> 3, v))
}
/// A number of up to ten bytes, of which the lower 32 bits count: all that is asked for here fits, and the chip
/// has no 64-bit registers. `long` is for the others.
#[inline]
fn num(r: &mut Reader) -> Option<u32> {
    let b = r.u8()? as u32;
    if b < 0x80 {
        return Some(b);
    }
    let mut v = b & 0x7f;
    for shift in (7..70).step_by(7) {
        let b = r.u8()? as u32;
        if shift < 32 {
            v |= (b & 0x7f) << shift;
        }
        if b < 0x80 {
            return Some(v);
        }
    }
    None
}
fn long(r: &mut Reader) -> Option<u64> {
    let mut v = 0u64;
    for shift in (0..70).step_by(7) {
        let b = r.u8()?;
        v |= ((b & 0x7f) as u64).checked_shl(shift).unwrap_or(0);
        if b & 0x80 == 0 {
            return Some(v);
        }
    }
    None
}

#[derive(Clone, Copy)]
enum Value<'a> {
    Text(&'a str),
    Num(f64),
}
fn value(b: &[u8]) -> Option<Value<'_>> {
    let mut v = Value::Num(0.0);
    let mut r = Reader::new(b);
    while !r.is_empty() {
        let mut n = r;
        let key = num(&mut n)?;
        if key & 7 == 0 {
            r = n;
            let n = long(&mut r)?;
            v = match key >> 3 {
                4 | 5 | 7 => Value::Num(n as i64 as f64),
                6 => Value::Num(((n >> 1) as i64 ^ -((n & 1) as i64)) as f64),
                _ => v,
            };
            continue;
        }
        v = match field(&mut r)? {
            (1, Field::Bytes(b)) => Value::Text(text(b)),
            (2, Field::Fixed(b)) => Value::Num(f32::from_le_bytes(b.try_into().ok()?) as f64),
            (3, Field::Fixed(b)) => Value::Num(f64::from_le_bytes(b.try_into().ok()?)),
            _ => v,
        };
    }
    Some(v)
}
fn text(b: &[u8]) -> &str {
    core::str::from_utf8(b).unwrap_or("")
}

/// The properties that matter here. A place has dozens more, mostly its name in other languages.
#[derive(Clone, Copy, PartialEq)]
enum Key {
    Class,
    Subclass,
    Service,
    Bicycle,
    Intermittent,
    Brunnel,
    Surface,
    Access,
    Oneway,
    Ref,
    Name,
    NameInt,
    NameLatin,
    NameEn,
    Ele,
    Rank,
    // Only in the packages, where `Kind` is what `Class` is here.
    Kind,
    Tunnel,
    Bridge,
    Amenity,
    Shop,
    Population,
    OnewayReverse,
}
/// As they are called in a tile, in the same order.
const KEYS: [&str; 23] = [
    "class", "subclass", "service", "bicycle", "intermittent", "brunnel", "surface", "access", "oneway", "ref", "name", "name_int", "name:latin", "name_en", "ele", "rank",
    "kind", "tunnel", "bridge", "amenity", "shop", "population", "oneway_reverse",
];
const OTHER: u8 = KEYS.len() as u8;
/// The layers that have something for the map. The others, buildings above all, are most of a tile.
const LAYERS: [&str; 18] = [
    "water", "landcover", "landuse", "transportation", "transportation_name", "waterway", "place", "mountain_peak", "poi", //
    "ocean", "water_polygons", "land", "streets", "street_labels", "water_lines", "place_labels", "pois", "public_transport",
];

struct Layer<'a> {
    name: &'a str,
    /// For each of its keys which of `KEYS` it is.
    keys: Vec<u8>,
    /// Not looked into before one is needed.
    values: Vec<&'a [u8]>,
    extent: u32,
    data: &'a [u8],
}

/// Reads all but the features, which may come before what they refer to. `None` for a layer that is not needed.
fn layer(d: &[u8]) -> Result<Option<Layer<'_>>, BadTile> {
    let mut l = Layer { name: "", keys: Vec::new(), values: Vec::new(), extent: 4096, data: d };
    let mut r = Reader::new(d);
    while !r.is_empty() {
        // Features are most of it, and are not looked at yet.
        let mut n = r;
        if n.var() == Some(0x12) {
            num(&mut n).and_then(|len| n.take(len as usize)).ok_or(Damaged)?;
            r = n;
            continue;
        }
        match field(&mut r).ok_or(Damaged)? {
            (1, Field::Bytes(b)) => {
                l.name = text(b);
                if !LAYERS.contains(&l.name) {
                    return Ok(None);
                }
            }
            (3, Field::Bytes(b)) => {
                room(&mut l.keys, 1)?;
                l.keys.push(KEYS.iter().position(|k| k.as_bytes() == b).map_or(OTHER, |i| i as u8));
            }
            (4, Field::Bytes(b)) => {
                room(&mut l.values, 1)?;
                l.values.push(b);
            }
            (5, Field::Num(n)) => l.extent = n,
            _ => {}
        }
    }
    if l.extent > 0 { Ok(Some(l)) } else { Err(Damaged) }
}

struct Feature<'a, 'l> {
    layer: &'l Layer<'a>,
    /// Which value each of `KEYS` has here, plus one; 0 for none.
    has: [u32; KEYS.len()],
    kind: u32,
    geometry: &'a [u8],
}

impl<'a, 'l> Feature<'a, 'l> {
    fn new(layer: &'l Layer<'a>, d: &'a [u8]) -> Option<Self> {
        let mut f = Feature { layer, has: [0; KEYS.len()], kind: 0, geometry: &[] };
        let mut r = Reader::new(d);
        while !r.is_empty() {
            match field(&mut r)? {
                (2, Field::Bytes(b)) => {
                    let mut t = Reader::new(b);
                    while !t.is_empty() {
                        let (k, v) = (num(&mut t)? as usize, num(&mut t)?);
                        // The first one counts, should there be two.
                        if let Some(h) = layer.keys.get(k).and_then(|k| f.has.get_mut(*k as usize)).filter(|h| **h == 0) {
                            *h = v.saturating_add(1);
                        }
                    }
                }
                (3, Field::Num(n)) => f.kind = n,
                (4, Field::Bytes(b)) => f.geometry = b,
                _ => {}
            }
        }
        Some(f)
    }
    fn value(&self, key: Key) -> Option<Value<'a>> {
        let i = self.has[key as usize].checked_sub(1)?;
        value(self.layer.values.get(i as usize)?)
    }
    /// One of the fixed words, as it is in the tile. Empty if there is none.
    #[inline]
    fn word(&self, key: Key) -> &'a [u8] {
        let Some(i) = self.has[key as usize].checked_sub(1) else { return b"" };
        match self.layer.values.get(i as usize) {
            // Nearly always it is one short text and nothing else.
            Some([0x0a, n, s @ ..]) if *n as usize == s.len() && *n < 0x80 => s,
            _ => self.text(key).as_bytes(),
        }
    }
    fn text(&self, key: Key) -> &'a str {
        match self.value(key) {
            Some(Value::Text(t)) => t,
            _ => "",
        }
    }
    fn yes(&self, key: Key) -> bool {
        self.number(key).is_some_and(|n| n != 0.0)
    }
    fn number(&self, key: Key) -> Option<f64> {
        match self.value(key)? {
            Value::Num(n) => Some(n),
            Value::Text(t) => t.parse().ok(),
        }
    }
    /// The local name, or a Latin one where the unit's fonts cannot show the local one.
    fn name(&self) -> &'a str {
        let shown = |s: &str| !s.is_empty() && s.chars().all(|c| (c as u32) < 0x180 || matches!(c, '’' | '‘' | '–' | '—'));
        // Where a place has names in two languages, a package has them on two lines.
        let first = |k| self.text(k).split('\n').next().unwrap_or("").trim();
        [Key::Name, Key::NameInt, Key::NameLatin, Key::NameEn].into_iter().map(first).find(|s| shown(s)).unwrap_or("")
    }
    /// Adds the parts of the geometry to `pts`, in tile units. Rings come closed. `starts` gets where each part
    /// starts, and the end of the last one.
    fn parts(&self, pts: &mut Vec<Pt>, starts: &mut Vec<usize>) -> Result<(), BadTile> {
        starts.clear();
        let mut r = Reader::new(self.geometry);
        let (mut x, mut y) = (0i32, 0i32);
        let extent = self.layer.extent;
        let scale = |v: i32| if extent == 4096 { v.clamp(-8192, 12288) } else { (v as i64 * 4096 / extent as i64).clamp(-8192, 12288) as i32 };
        while !r.is_empty() {
            let c = r.var().ok_or(Damaged)?;
            match c & 7 {
                k @ (1 | 2) => {
                    let n = (c >> 3) as usize;
                    // Every point has two bytes at least.
                    if k == 2 && starts.is_empty() && n > 0 || n > r.left() / 2 {
                        return Err(Damaged);
                    }
                    room(pts, n)?;
                    if k == 1 {
                        room(starts, n)?;
                    }
                    for _ in 0..n {
                        x = x.wrapping_add(r.svar().ok_or(Damaged)?);
                        y = y.wrapping_add(r.svar().ok_or(Damaged)?);
                        if k == 1 {
                            starts.push(pts.len());
                        }
                        pts.push(Pt::new(scale(x), scale(y)));
                    }
                }
                7 => {
                    let first = pts[*starts.last().ok_or(Damaged)?];
                    room(pts, 1)?;
                    pts.push(first);
                }
                _ => return Err(Damaged),
            }
        }
        room(starts, 1)?;
        starts.push(pts.len());
        Ok(())
    }
}

fn road(f: &Feature) -> Option<Class> {
    let sub = f.word(Key::Subclass);
    Some(match f.word(Key::Class) {
        b"motorway" => Class::Motorway,
        b"trunk" => Class::Trunk,
        b"primary" => Class::Primary,
        b"secondary" => Class::Secondary,
        b"tertiary" => Class::Tertiary,
        b"minor" => Class::Minor,
        b"service" if matches!(f.word(Key::Service), b"parking_aisle" | b"driveway" | b"drive-through") => return None,
        b"service" => Class::Service,
        b"track" => Class::Track,
        b"path" => match sub {
            b"platform" | b"corridor" => return None,
            b"cycleway" => Class::Cycleway,
            b"pedestrian" => Class::Service,
            _ if f.word(Key::Bicycle) == b"designated" => Class::Cycleway,
            _ => Class::Path,
        },
        _ => return None,
    })
}

/// A road in a package. Those on rails are in the same layer.
fn street(kind: &[u8], f: &Feature) -> Option<Class> {
    // Where lanes lead from one road to another, the name has it at the end, but only in some layers.
    Some(match kind.strip_suffix(b"_link").unwrap_or(kind) {
        b"motorway" => Class::Motorway,
        b"trunk" => Class::Trunk,
        b"primary" => Class::Primary,
        b"secondary" => Class::Secondary,
        b"tertiary" => Class::Tertiary,
        b"unclassified" | b"residential" | b"living_street" | b"road" => Class::Minor,
        b"service" if matches!(f.word(Key::Service), b"parking_aisle" | b"driveway" | b"drive-through") => return None,
        b"service" | b"pedestrian" => Class::Service,
        b"track" => Class::Track,
        b"cycleway" => Class::Cycleway,
        b"path" | b"footway" | b"steps" | b"bridleway" if f.word(Key::Bicycle) == b"designated" => Class::Cycleway,
        b"path" | b"footway" | b"steps" | b"bridleway" => Class::Path,
        b"rail" | b"narrow_gauge" | b"funicular" if f.word(Key::Service).is_empty() => Class::Rail,
        _ => return None,
    })
}

fn area(layer: &str, f: &Feature) -> Option<Class> {
    let class = f.word(Key::Class);
    match layer {
        "ocean" => Some(Class::Water),
        "water_polygons" => (f.word(Key::Kind) != b"swimming_pool").then_some(Class::Water),
        "land" => match f.word(Key::Kind) {
            b"forest" => Some(Class::Forest),
            b"glacier" => Some(Class::Glacier),
            b"bare_rock" | b"scree" | b"shingle" => Some(Class::Rock),
            b"grassland" | b"meadow" | b"heath" | b"scrub" | b"park" | b"golf_course" | b"village_green" | b"recreation_ground" => Some(Class::Grass),
            b"residential" | b"commercial" | b"industrial" | b"retail" => Some(Class::Urban),
            _ => None,
        },
        "water" if class != b"swimming_pool" && f.number(Key::Intermittent) != Some(1.0) => Some(Class::Water),
        "landcover" => match (class, f.word(Key::Subclass)) {
            (b"wood", _) => Some(Class::Forest),
            (b"ice", _) => Some(Class::Glacier),
            (b"rock", _) => Some(Class::Rock),
            (b"grass", b"grass" | b"flowerbed" | b"shrubbery" | b"allotments" | b"garden") => None,
            (b"grass", _) => Some(Class::Grass),
            _ => None,
        },
        "landuse" => matches!(class, b"residential" | b"suburb" | b"quarter" | b"neighbourhood" | b"commercial" | b"industrial" | b"retail").then_some(Class::Urban),
        _ => None,
    }
}

/// What each level keeps, matching the PC tool.
fn keep(c: Class, zoom: u8) -> bool {
    if c.is_stop() {
        return zoom >= 13;
    }
    match zoom {
        13.. => true,
        11..=12 => !matches!(c, Class::Path | Class::Track | Class::Service | Class::Hamlet | Class::Stream),
        _ => {
            matches!(c, Class::Forest | Class::Water | Class::Glacier | Class::Urban | Class::River | Class::City | Class::Town | Class::Pass)
                || (Class::Secondary..=Class::Motorway).contains(&c)
        }
    }
}

/// Places worth stopping at. The names are OpenStreetMap's, which the online tiles pass on.
pub fn stop(class: &str, sub: &str) -> Option<Class> {
    stop_word(class.as_bytes(), sub.as_bytes())
}
fn stop_word(class: &[u8], sub: &[u8]) -> Option<Class> {
    Some(match (class, sub) {
        (b"drinking_water", _) | (_, b"drinking_water") => Class::WaterPoint,
        (b"bicycle", _) | (_, b"bicycle") => Class::BikeShop,
        (b"toilets", _) | (_, b"toilets") => Class::Toilets,
        (b"cafe" | b"bakery", _) | (_, b"cafe" | b"bakery" | b"supermarket" | b"convenience") => Class::Food,
        (b"railway", b"station" | b"halt") => Class::Station,
        _ => return None,
    })
}

type LineKey<'a> = (Class, u8, &'a str, String);

fn tile(d: &[u8], zoom: u8, w: &mut Work, extra: &Extra) -> Result<Vec<u8>, BadTile> {
    // In tile units. One unit is 0.4 m on the finest level and 13 m on the coarsest.
    let (tolerance, smallest) = if zoom >= 13 { (2.6, 1600.0) } else { (3.2, 5000.0) };
    let mut out = TileOut::default();
    let mut r = Reader::new(d);
    while !r.is_empty() {
        let (3, Field::Bytes(b)) = field(&mut r).ok_or(Damaged)? else { continue };
        let Some(l) = layer(b)? else { continue };
        // Pieces of the same road are collected and joined before they are written.
        let mut lines: BTreeMap<LineKey, u32> = BTreeMap::new();
        w.pts.clear();
        w.parts.clear();
        let mut r = Reader::new(l.data);
        while !r.is_empty() {
            let (2, Field::Bytes(d)) = field(&mut r).ok_or(Damaged)? else { continue };
            let f = Feature::new(&l, d).ok_or(Damaged)?;
            match (l.name, f.kind) {
                ("water" | "landcover" | "landuse" | "ocean" | "water_polygons" | "land", 3) => {
                    let Some(c) = area(l.name, &f).filter(|c| keep(*c, zoom)) else { continue };
                    let t = w.now();
                    w.pts.clear();
                    w.out.clear();
                    w.ends.clear();
                    f.parts(&mut w.pts, &mut w.starts)?;
                    for r in w.starts.windows(2).map(|s| &w.pts[s[0]..s[1]]).filter(|r| ring_area(r) >= smallest) {
                        let from = w.out.len();
                        room(&mut w.out, r.len())?;
                        room(&mut w.ends, 1)?;
                        w.thin.room(r.len())?;
                        w.thin.tile_ring(r, tolerance, &mut w.out);
                        if w.out.len() - from > 2 { w.ends.push(w.out.len()) } else { w.out.truncate(from) }
                    }
                    out.rings(c, &w.out, &w.ends);
                    w.count(0, t);
                }
                ("transportation", 2) => {
                    let class = if f.word(Key::Class) == b"rail" && f.word(Key::Service).is_empty() { Some(Class::Rail) } else { road(&f) };
                    let Some(c) = class.filter(|c| keep(*c, zoom)) else { continue };
                    let mut flags = match f.word(Key::Brunnel) {
                        b"bridge" => flag::BRIDGE,
                        b"tunnel" => flag::TUNNEL,
                        _ => 0,
                    };
                    if f.word(Key::Surface) == b"unpaved" {
                        flags |= flag::UNPAVED;
                    }
                    // What it says about bicycles counts more than what it says about everybody.
                    let closed = match f.word(Key::Bicycle) {
                        b"" => matches!(f.word(Key::Access), b"no" | b"private"),
                        b => matches!(b, b"no" | b"use_sidepath"),
                    };
                    if closed {
                        flags |= flag::NO_BIKES;
                    }
                    let one = f.number(Key::Oneway).unwrap_or(0.0);
                    if one != 0.0 {
                        flags |= flag::ONEWAY;
                    }
                    w.collect_road(&f, &mut lines, (c, flags), one < 0.0, &extra.both_ways)?;
                }
                ("streets", 2) => {
                    let Some(c) = street(f.word(Key::Kind), &f).filter(|c| keep(*c, zoom)) else { continue };
                    // The package schema does not distinguish paved and unpaved roads reliably.
                    let mut flags = if f.yes(Key::Tunnel) { flag::TUNNEL } else if f.yes(Key::Bridge) { flag::BRIDGE } else { 0 };
                    if f.word(Key::Bicycle) == b"no" {
                        flags |= flag::NO_BIKES;
                    }
                    let back = f.yes(Key::OnewayReverse);
                    if back || f.yes(Key::Oneway) {
                        flags |= flag::ONEWAY;
                    }
                    w.collect_road(&f, &mut lines, (c, flags), back, &extra.both_ways)?;
                }
                ("street_labels", 2) => {
                    let Some(c) = street(f.word(Key::Kind), &f).filter(|c| *c != Class::Rail && keep(*c, zoom)) else { continue };
                    let name = if zoom >= 13 { f.name() } else { "" };
                    let reference = if c >= Class::Tertiary { short(f.text(Key::Ref)) } else { String::new() };
                    if !name.is_empty() || !reference.is_empty() {
                        w.collect(&f, &mut lines, (c, flag::LABEL, name, reference), false)?;
                    }
                }
                ("water_lines", 2) => {
                    let c = match f.word(Key::Kind) {
                        b"river" | b"canal" => Class::River,
                        b"stream" => Class::Stream,
                        _ => continue,
                    };
                    if keep(c, zoom) && !f.yes(Key::Tunnel) {
                        w.collect(&f, &mut lines, (c, 0, "", String::new()), false)?;
                    }
                }
                ("place_labels" | "pois" | "public_transport", 1) => {
                    let c = match (l.name, f.word(Key::Kind)) {
                        ("place_labels", b"city" | b"capital" | b"state_capital") => Class::City,
                        ("place_labels", b"town") => Class::Town,
                        ("place_labels", b"village" | b"suburb") => Class::Village,
                        ("place_labels", b"hamlet" | b"quarter" | b"neighbourhood") => Class::Hamlet,
                        ("public_transport", b"station" | b"halt") => Class::Station,
                        ("pois", _) => match stop_word(f.word(Key::Amenity), f.word(Key::Shop)) {
                            Some(c) => c,
                            None => continue,
                        },
                        _ => continue,
                    };
                    let name = if matches!(c, Class::WaterPoint | Class::Toilets) { "" } else { f.name() };
                    if !keep(c, zoom) || (name.is_empty() && !c.is_stop()) {
                        continue;
                    }
                    let weight = f.number(Key::Population).unwrap_or(0.0).clamp(0.0, 1e8) as u32;
                    w.pts.clear();
                    f.parts(&mut w.pts, &mut w.starts)?;
                    if let Some(p) = w.pts.first().filter(|p| (0..4096).contains(&p.x) && (0..4096).contains(&p.y)) {
                        out.place(c, name, "", weight, (p.x, p.y));
                    }
                }
                ("transportation_name", 2) => {
                    let Some(c) = road(&f).filter(|c| keep(*c, zoom)) else { continue };
                    let name = if zoom >= 13 { f.name() } else { "" };
                    let reference = if c >= Class::Tertiary { short(f.text(Key::Ref)) } else { String::new() };
                    if !name.is_empty() || !reference.is_empty() {
                        w.collect(&f, &mut lines, (c, flag::LABEL, name, reference), false)?;
                    }
                }
                ("waterway", 2) if f.number(Key::Intermittent) != Some(1.0) => {
                    let c = match f.word(Key::Class) {
                        b"river" | b"canal" => Class::River,
                        b"stream" => Class::Stream,
                        _ => continue,
                    };
                    if keep(c, zoom) && f.word(Key::Brunnel) != b"tunnel" {
                        w.collect(&f, &mut lines, (c, 0, "", String::new()), false)?;
                    }
                }
                ("place" | "mountain_peak" | "poi", 1) => {
                    let c = match (l.name, f.word(Key::Class)) {
                        ("place", b"city") => Class::City,
                        ("place", b"town") => Class::Town,
                        ("place", b"village" | b"suburb") => Class::Village,
                        ("place", b"hamlet" | b"quarter" | b"neighbourhood") => Class::Hamlet,
                        ("mountain_peak", b"peak" | b"volcano") => Class::Peak,
                        ("mountain_peak", b"saddle") => Class::Pass,
                        ("poi", _) => match stop_word(f.word(Key::Class), f.word(Key::Subclass)) {
                            Some(c) => c,
                            None => continue,
                        },
                        _ => continue,
                    };
                    let name = if matches!(c, Class::WaterPoint | Class::Toilets) { "" } else { f.name() };
                    if !keep(c, zoom) || (name.is_empty() && !c.is_stop()) {
                        continue;
                    }
                    let ele = f.number(Key::Ele);
                    let extra = match ele {
                        Some(e) if matches!(c, Class::Peak | Class::Pass) => format!("{e:.0} m"),
                        _ => String::new(),
                    };
                    // Higher and lower-ranked places come first.
                    let weight = ele.map_or(1000 - (f.number(Key::Rank).unwrap_or(99.0) as u32).min(999), |e| e.max(0.0) as u32);
                    w.pts.clear();
                    f.parts(&mut w.pts, &mut w.starts)?;
                    // A place in the overlap belongs to the neighbour, which draws it too.
                    if let Some(p) = w.pts.first().filter(|p| (0..4096).contains(&p.x) && (0..4096).contains(&p.y)) {
                        out.place(c, name, &extra, weight, (p.x, p.y));
                    }
                }
                _ => {}
            }
        }
        let t = w.now();
        // In the order of the keys; pieces with the same one stay in the order they came in.
        let mut rank = Vec::new();
        room(&mut rank, lines.len())?;
        rank.resize(lines.len(), 0u32);
        lines.values().enumerate().for_each(|(n, id)| rank[*id as usize] = n as u32);
        w.parts.iter_mut().for_each(|p| p.0 = rank[p.0 as usize]);
        w.parts.sort_unstable();
        let mut rest = &w.parts[..];
        for (n, (class, flags, name, reference)) in lines.keys().enumerate() {
            let (mine, others) = rest.split_at(rest.partition_point(|p| p.0 <= n as u32));
            rest = others;
            w.joiner.join(&w.pts, mine, flags & flag::ONEWAY != 0, |line| {
                w.out.clear();
                room(&mut w.out, line.len())?;
                w.thin.room(line.len())?;
                w.thin.tile_line(line, tolerance, &mut w.out);
                out.way(*class, *flags, name, reference, &w.out);
                Ok(())
            })?;
        }
        w.count(1, t);
    }
    let t = w.now();
    for (t, at) in &extra.tops {
        if keep(t.class, zoom) {
            let height = t.ele.map_or(String::new(), |e| format!("{e} m"));
            out.place(t.class, &t.name, &height, t.ele.unwrap_or(0).max(0) as u32, *at);
        }
    }
    let done = out.finish()?;
    w.count(2, t);
    Ok(done)
}
/// The number of a road as it is on its signs: the first one, without blanks.
fn short(reference: &str) -> String {
    reference.split([';', '\n']).next().unwrap_or("").chars().filter(|c| *c != ' ').take(8).collect()
}

impl Work {
    /// Keeps the parts of a line until the whole layer is read.
    fn collect<'a>(&mut self, f: &Feature<'a, '_>, lines: &mut BTreeMap<LineKey<'a>, u32>, key: LineKey<'a>, turned: bool) -> Result<(), BadTile> {
        let t = self.now();
        f.parts(&mut self.pts, &mut self.starts)?;
        let next = lines.len() as u32;
        let id = *lines.entry(key).or_insert(next);
        room(&mut self.parts, self.starts.len())?;
        for s in self.starts.windows(2).filter(|s| s[1] - s[0] > 1) {
            if turned {
                self.pts[s[0]..s[1]].reverse();
            }
            self.parts.push((id, s[0] as u32, s[1] as u32));
        }
        self.count(0, t);
        Ok(())
    }
    /// The same for a road. The stretches of a one-way road that bicycles may ride both ways are roads of their own.
    fn collect_road<'a>(&mut self, f: &Feature<'a, '_>, lines: &mut BTreeMap<LineKey<'a>, u32>, (c, flags): (Class, u8), turned: bool, open: &[[Pt; 2]]) -> Result<(), BadTile> {
        let first = self.parts.len();
        self.collect(f, lines, (c, flags, "", String::new()), turned)?;
        if flags & flag::ONEWAY == 0 || open.is_empty() {
            return Ok(());
        }
        let t = self.now();
        for i in first..self.parts.len() {
            let (id, from, to) = self.parts[i];
            let found = stretches(&self.pts[from as usize..to as usize], open)?;
            if found.is_empty() {
                continue;
            }
            let next = lines.len() as u32;
            let free = *lines.entry((c, flags & !flag::ONEWAY, "", String::new())).or_insert(next);
            // What is open, and what is between that, one after the other. The last of them takes the place of the whole.
            let ends = found.iter().flat_map(|f| [(f.0, id), (f.1, free)]).chain([(f32::MAX, id)]);
            room(&mut self.pts, (to - from) as usize + 4 * found.len() + 2)?;
            room(&mut self.parts, 2 * found.len() + 1)?;
            let (mut j, mut at) = (from as usize, 0.0);
            let mut start = self.pts.len();
            self.pts.push(self.pts[j]);
            for (end, id) in ends {
                while j + 1 < to as usize {
                    let (a, b) = (self.pts[j], self.pts[j + 1]);
                    let l = a.units_to(b);
                    if at + l > end + 0.5 {
                        let p = a.lerp(b, ((end - at) / l).clamp(0.0, 1.0));
                        if self.pts[self.pts.len() - 1] != p {
                            self.pts.push(p);
                        }
                        break;
                    }
                    if self.pts[self.pts.len() - 1] != b {
                        self.pts.push(b);
                    }
                    (j, at) = (j + 1, at + l);
                }
                if self.pts.len() - start > 1 {
                    self.parts.push((id, start as u32, self.pts.len() as u32));
                    let last = self.pts[self.pts.len() - 1];
                    room(&mut self.pts, 1)?;
                    start = self.pts.len();
                    self.pts.push(last);
                }
            }
            if let Some(p) = self.parts.pop() {
                self.parts[i] = p;
            }
        }
        self.count(0, t);
        Ok(())
    }
}

fn ring_area(p: &[Pt]) -> f32 {
    let Some(o) = p.first() else { return 0.0 };
    let s: f32 = p.windows(2).map(|w| (w[0].x - o.x) as f32 * (w[1].y - o.y) as f32 - (w[1].x - o.x) as f32 * (w[0].y - o.y) as f32).sum();
    (s / 2.0).abs()
}

/// Joins lines that meet end to end where exactly two of them meet.
#[derive(Default)]
pub(crate) struct Joiner {
    /// Both ends of every piece, sorted, and which piece it is.
    ends: Vec<(i32, i32, u32)>,
    used: Vec<bool>,
    chain: Vec<Pt>,
}
impl Joiner {
    /// With `directed`, none is turned round.
    pub(crate) fn join(&mut self, pts: &[Pt], parts: &[(u32, u32, u32)], directed: bool, mut each: impl FnMut(&[Pt]) -> Result<(), NoRoom>) -> Result<(), NoRoom> {
        let part = |i: usize| &pts[parts[i].1 as usize..parts[i].2 as usize];
        self.ends.clear();
        self.used.clear();
        room(&mut self.used, parts.len())?;
        room(&mut self.ends, 2 * parts.len())?;
        self.used.resize(parts.len(), false);
        for i in 0..parts.len() {
            let p = part(i);
            for e in [p[0], p[p.len() - 1]] {
                self.ends.push((e.x, e.y, i as u32));
            }
        }
        self.ends.sort_unstable();
        for i in 0..parts.len() {
            if core::mem::replace(&mut self.used[i], true) {
                continue;
            }
            self.chain.clear();
            room(&mut self.chain, part(i).len())?;
            self.chain.extend_from_slice(part(i));
            for _ in 0..if directed { 1 } else { 2 } {
                loop {
                    let end = self.chain[self.chain.len() - 1];
                    let from = self.ends.partition_point(|e| (e.0, e.1) < (end.x, end.y));
                    let here = self.ends[from..].iter().take(3).take_while(|e| (e.0, e.1) == (end.x, end.y));
                    if here.clone().count() != 2 {
                        break;
                    }
                    let Some(j) = here.map(|e| e.2 as usize).find(|&j| !self.used[j] && !(directed && part(j)[0] != end)) else { break };
                    self.used[j] = true;
                    let next = part(j);
                    room(&mut self.chain, next.len())?;
                    if next[0] == end {
                        self.chain.extend_from_slice(&next[1..]);
                    } else {
                        self.chain.extend(next[..next.len() - 1].iter().rev());
                    }
                }
                if !directed {
                    self.chain.reverse();
                }
            }
            each(&self.chain)?;
        }
        Ok(())
    }
}

/// Small server tiles for the tests and the simulator.
#[cfg(not(target_os = "espidf"))]
pub mod sample {
    use alloc::vec::Vec;
    use crate::bytes::{put_svar, put_var};

    fn msg(out: &mut Vec<u8>, f: u32, b: &[u8]) {
        put_var(out, f << 3 | 2);
        put_var(out, b.len() as u32);
        out.extend_from_slice(b);
    }
    type Spec<'a> = (u32, &'a [(&'a str, &'a str)], &'a [(i32, i32)]);
    /// A small online tile, written the way the server writes them.
    pub fn tile(layers: &[(&str, &[Spec])]) -> Vec<u8> {
        let mut t = Vec::new();
        for (name, features) in layers {
            let (mut l, mut keys, mut values) = (Vec::new(), Vec::new(), Vec::new());
            msg(&mut l, 1, name.as_bytes());
            for (kind, tags, pts) in features.iter() {
                let (mut f, mut tg, mut g) = (Vec::new(), Vec::new(), Vec::new());
                for (k, v) in tags.iter() {
                    let id = |v: &mut Vec<Vec<u8>>, b: &str| v.iter().position(|x| x == b.as_bytes()).unwrap_or_else(|| { v.push(b.into()); v.len() - 1 }) as u32;
                    put_var(&mut tg, id(&mut keys, k));
                    put_var(&mut tg, id(&mut values, v));
                }
                msg(&mut f, 2, &tg);
                put_var(&mut f, 3 << 3);
                put_var(&mut f, *kind);
                put_var(&mut g, 1 << 3 | 1);
                put_svar(&mut g, pts[0].0);
                put_svar(&mut g, pts[0].1);
                if pts.len() > 1 {
                    put_var(&mut g, (pts.len() as u32 - 1) << 3 | 2);
                    for w in pts.windows(2) {
                        put_svar(&mut g, w[1].0 - w[0].0);
                        put_svar(&mut g, w[1].1 - w[0].1);
                    }
                }
                if *kind == 3 {
                    put_var(&mut g, 1 << 3 | 7);
                }
                msg(&mut f, 4, &g);
                msg(&mut l, 2, &f);
            }
            keys.iter().for_each(|k| msg(&mut l, 3, k));
            for v in values {
                let mut b = Vec::new();
                msg(&mut b, 1, &v);
                msg(&mut l, 4, &b);
            }
            msg(&mut t, 3, &l);
        }
        t
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::sample::tile as sample;
    use crate::map::Tile;

    fn town() -> Vec<u8> {
        sample(&[
            ("water", &[(3, &[("class", "lake")], &[(0, 0), (500, 0), (500, 500), (0, 500)])]),
            (
                "transportation",
                &[
                    (2, &[("class", "secondary")], &[(0, 1000), (1000, 1000)]),
                    (2, &[("class", "secondary")], &[(2000, 1000), (1000, 1000)]),
                    (2, &[("class", "path"), ("subclass", "cycleway")], &[(0, 0), (0, 900)]),
                    (2, &[("class", "path"), ("subclass", "platform")], &[(0, 0), (0, 90)]),
                ],
            ),
            ("transportation_name", &[(2, &[("class", "secondary"), ("name", "Hauptstraße"), ("ref", "L 12;B1")], &[(0, 1000), (2000, 1000)])]),
            ("place", &[(1, &[("class", "town"), ("name", "Dorf")], &[(50, 60)]), (1, &[("class", "town"), ("name", "Outside")], &[(-5, 60)])]),
            ("mountain_peak", &[(1, &[("class", "saddle"), ("name", "Joch"), ("ele", "2094")], &[(700, 700)])]),
            ("poi", &[(1, &[("class", "drinking_water")], &[(9, 9)]), (1, &[("class", "cafe"), ("name", "Café")], &[(10, 9)])]),
        ])
    }

    #[test]
    fn water_is_read_by_itself() {
        let mut c = Converter::default();
        let w = c.water(&town()).unwrap();
        assert_eq!(w.len(), 1);
        assert!(w[0].len() == 1 && w[0][0].contains(&Pt::new(500, 500)), "{w:?}");
        assert!(c.water(b"").unwrap().is_empty());
        let t = town();
        (1..t.len()).for_each(|n| drop(c.water(&t[..n])));
    }

    #[test]
    fn keeps_what_matters_and_joins_roads() {
        let t = Tile::decode(&convert(&town(), 14).unwrap());
        let of = |c: Class| t.features.iter().filter(|f| f.class == c).collect::<Vec<_>>();
        assert_eq!((t.features.len(), of(Class::Food).len()), (8, 1));
        let roads = of(Class::Secondary);
        assert_eq!(roads.len(), 2);
        let drawn = roads.iter().find(|f| f.flags & flag::LABEL == 0).unwrap();
        assert_eq!(t.ring(drawn.rings.0), &[(0, 1000), (2000, 1000)], "two halves, one line");
        let label = roads.iter().find(|f| f.flags & flag::LABEL != 0).unwrap();
        assert_eq!((t.text(label.name), t.text(label.reference)), (Some("Hauptstraße"), Some("L12")));
        assert_eq!(t.text(of(Class::Pass)[0].reference), Some("2094 m"));
        assert_eq!((of(Class::Water).len(), of(Class::Cycleway).len(), of(Class::WaterPoint).len(), of(Class::Town).len()), (1, 1, 1, 1));
        let coarse = Tile::decode(&convert(&town(), 9).unwrap());
        assert!(coarse.features.iter().all(|f| f.class != Class::Cycleway && f.class != Class::WaterPoint));
    }

    #[test]
    fn what_a_road_says_about_bicycles_counts_more_than_what_it_says_about_everybody() {
        let closed = |tags: &[(&str, &str)]| {
            let tags: Vec<_> = [("class", "minor")].iter().chain(tags).copied().collect();
            let t = Tile::decode(&convert(&sample(&[("transportation", &[(2, &tags, &[(0, 1000), (1000, 1000)])])]), 14).unwrap());
            t.features[0].flags & flag::NO_BIKES != 0
        };
        for (tags, right) in [
            (&[][..], false),
            (&[("access", "no")], true),
            (&[("access", "no"), ("bicycle", "yes")], false),
            (&[("access", "private"), ("bicycle", "designated")], false),
            (&[("bicycle", "no")], true),
            (&[("access", "yes"), ("bicycle", "use_sidepath")], true),
        ] {
            assert_eq!(closed(tags), right, "{tags:?}");
        }
    }

    #[test]
    fn only_the_map_server_knows_surfaces() {
        let line: &[(i32, i32)] = &[(0, 1000), (1000, 1000)];
        let unpaved = |t: Vec<u8>| Tile::decode(&convert(&t, 14).unwrap()).features.iter().map(|f| f.flags & flag::UNPAVED != 0).collect::<Vec<_>>();
        assert_eq!(unpaved(sample(&[("transportation", &[(2, &[("class", "minor"), ("surface", "unpaved")], line)])])), [true]);
        assert_eq!(unpaved(sample(&[("transportation", &[(2, &[("class", "minor"), ("surface", "paved")], line)])])), [false]);
        // In the packages of regions this is what asphalt looks like.
        assert_eq!(unpaved(sample(&[("streets", &[(2, &[("kind", "primary"), ("surface", "unpaved")], line)])])), [false]);
    }

    #[test]
    fn gzip_is_unpacked_and_damage_is_reported() {
        let plain = town();
        let mut z = alloc::vec![0x1f, 0x8b, 8, 8, 0, 0, 0, 0, 0, 3];
        z.extend_from_slice(b"tile.pbf\0");
        z.extend(miniz_oxide::deflate::compress_to_vec(&plain, 6));
        z.extend_from_slice(&[0; 4]);
        z.extend_from_slice(&(plain.len() as u32).to_le_bytes());
        assert_eq!(convert(&z, 14), convert(&plain, 14));
        for n in 0..z.len() {
            let _ = convert(&z[..n], 14);
        }
        for i in 0..plain.len() {
            let mut d = plain.clone();
            d[i] ^= 0xa5;
            let _ = convert(&d, 14);
            let _ = convert(&plain[..i], 14);
        }
        assert_eq!(convert(&[], 14), Ok(Vec::new()));
        assert_eq!(convert(b"<html>not found</html>", 14), Err(Damaged));
    }
}
