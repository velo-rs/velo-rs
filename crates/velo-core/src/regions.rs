//! Countries and regions, for choosing maps by them. The list and the outlines come from Geofabrik, who cut the
//! OpenStreetMap data into these areas; nothing of them is in the firmware. The unit fetches them when they are
//! first asked for and keeps them on the storage chip.
use crate::build::simplify_ring;
use crate::bytes::{put_string, put_svar, put_var, Reader};
use crate::geo::{Pt, Rect, WORLD_BITS};
use crate::online::SQUARE_ZOOM;
use alloc::{collections::BTreeSet, format, string::String, vec::Vec};

pub const INDEX: &str = "https://download.geofabrik.de/index-v1-nogeom.json";
pub const HOST: &str = "https://download.geofabrik.de/";
pub const CREDIT: &str = "Regions: Geofabrik";
/// What the name of a package ends in.
const PACKAGE: &str = "-shortbread-1.0.mbtiles";

/// What to fetch for all of a country or region: itself, or where that has no package, its parts. Those without one
/// are left out.
pub fn packages<'r>(list: &'r [Region], id: &str) -> Vec<&'r Region> {
    fn add<'r>(list: &'r [Region], r: &'r Region, depth: u32, out: &mut Vec<&'r Region>) {
        if r.package {
            out.push(r);
        } else if depth < 4 {
            list.iter().filter(|p| p.parent == r.id && p.id != r.id).for_each(|p| add(list, p, depth + 1, out));
        }
    }
    let mut out = Vec::new();
    if let Some(r) = list.iter().find(|r| r.id == id) {
        add(list, r, 0, &mut out);
    }
    out
}

/// Everything that lies in a region, with what lies in that, and so on. The region itself is not among them.
pub fn inside<'r>(list: &'r [Region], id: &str) -> Vec<&'r Region> {
    let mut out: Vec<&Region> = Vec::new();
    let mut next = 0;
    let mut of = id;
    loop {
        // The list is from a server: one that says it lies in itself must not lead round in a circle.
        let new: Vec<&Region> = list.iter().filter(|p| p.parent == of && p.id != id && !out.iter().any(|o| o.id == p.id)).collect();
        out.extend(new);
        let Some(r) = out.get(next) else { return out };
        (of, next) = (&r.id, next + 1);
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Region {
    pub id: String,
    pub name: String,
    /// `id` of what it is part of; empty for a continent.
    pub parent: String,
    /// Where its outline is, below the server's name.
    path: String,
    /// There is a package with all its map tiles.
    pub package: bool,
}
impl Region {
    /// Whether it says where its files are.
    pub fn has_files(&self) -> bool {
        !self.path.is_empty()
    }
    /// One of which only the id is known, because its outline is on the storage chip.
    pub fn known(id: String) -> Region {
        Region { id, name: String::new(), parent: String::new(), path: String::new(), package: false }
    }
    pub fn outline_url(&self) -> String {
        format!("{HOST}{}", self.path)
    }
    /// Everything of it in one file, see `package.rs`.
    pub fn package_url(&self) -> String {
        format!("{HOST}{}{PACKAGE}", self.path.trim_end_matches(".poly"))
    }
}

/// Reads the server's list. It is JSON of a simple, fixed shape, so this looks only for what it needs.
pub fn parse_index(json: &str) -> Vec<Region> {
    let field = |o: &str, k: &str| -> String {
        let Some(at) = o.find(&format!("\"{k}\":")) else { return String::new() };
        let mut out = String::new();
        let mut c = o[at + k.len() + 3..].trim_start().chars();
        if c.next() != Some('"') {
            return out;
        }
        while let Some(x) = c.next() {
            match x {
                '"' => break,
                '\\' => match c.next() {
                    Some('u') => {
                        let h: String = c.by_ref().take(4).collect();
                        out.extend(u32::from_str_radix(&h, 16).ok().and_then(char::from_u32));
                    }
                    Some(x) => out.push(x),
                    None => break,
                },
                x => out.push(x),
            }
        }
        out
    };
    let mut v: Vec<Region> = json
        .split("\"properties\"")
        .skip(1)
        .filter_map(|o| {
            let path = field(o, "poly");
            // Nothing from any other server.
            let path = path.strip_prefix(HOST).filter(|p| p.ends_with(".poly") && !p.contains(".."))?.into();
            let mut r = Region { id: field(o, "id"), name: field(o, "name"), parent: field(o, "parent"), path, package: false };
            r.package = field(o, "mbtiles") == r.package_url();
            Some(r)
        })
        .filter(|r| !r.id.is_empty() && !r.name.is_empty())
        .collect();
    v.sort_by(|a, b| a.name.cmp(&b.name));
    v
}

const INDEX_HEAD: [u8; 5] = *b"VRGI\x03";
pub fn encode_index(v: &[Region]) -> Vec<u8> {
    let mut o = Vec::from(INDEX_HEAD);
    put_var(&mut o, v.len() as u32);
    for r in v {
        o.push(r.package as u8);
        [&r.id, &r.name, &r.parent, &r.path].into_iter().for_each(|s| put_string(&mut o, s));
    }
    o
}
pub fn decode_index(d: &[u8]) -> Option<Vec<Region>> {
    let mut r = Reader::new(d);
    if r.take(5)? != INDEX_HEAD {
        return None;
    }
    let n = r.var()?;
    // A region has five bytes at least, so a silly number cannot ask for silly memory.
    let mut v = Vec::with_capacity((n as usize).min(d.len() / 5));
    for _ in 0..n {
        let package = r.u8()? != 0;
        let mut s = || r.string().map(String::from);
        v.push(Region { id: s()?, name: s()?, parent: s()?, path: s()?, package });
    }
    Some(v)
}

/// Where a region is, and the map squares it needs.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Outline {
    pub id: String,
    pub name: String,
    pub rings: Vec<Vec<Pt>>,
    pub squares: Vec<(u32, u32)>,
    /// The sea and the lakes around it: areas, each with the rings around it and around its islands. `None` until they are
    /// known. The server's outline goes across the sea in straight lines, so without them a country has no coast.
    pub water: Option<Vec<Vec<Vec<Pt>>>>,
}

/// No more map tiles than this are read for the coasts of a region, and no more points of them kept.
const COAST_TILES: u32 = 9;
const COAST_POINTS: usize = 6000;

impl Outline {
    /// The map tiles that show its coasts: zoom, column and row. The finest that a few of them are enough for.
    pub fn coast_tiles(&self) -> Vec<(u8, u32, u32)> {
        let b = self.bounds();
        if b.x1 < b.x0 {
            return Vec::new();
        }
        let span = |z: u8| {
            let s = WORLD_BITS - z as u32;
            let at = |v: i32| (v.max(0) >> s) as u32;
            (at(b.x0), at(b.y0), at(b.x1), at(b.y1))
        };
        let z = (0..=SQUARE_ZOOM).rev().find(|&z| { let (x0, y0, x1, y1) = span(z); (x1 - x0 + 1) * (y1 - y0 + 1) <= COAST_TILES }).unwrap_or(0);
        let (x0, y0, x1, y1) = span(z);
        (y0..=y1).flat_map(|y| (x0..=x1).map(move |x| (z, x, y))).collect()
    }
    /// Takes over the water of these tiles, as `mvt::Converter::water` gives it, as fine as a picture of the region needs.
    pub fn set_water<'a>(&mut self, tiles: impl Iterator<Item = ((u8, u32, u32), &'a Vec<Vec<Vec<Pt>>>)> + Clone) {
        let b = self.bounds();
        let side = (b.x1 - b.x0).max(b.y1 - b.y0).max(1) as f32;
        let mut tolerance = side / 1600.0;
        loop {
            let least = (tolerance * 3.0) * (tolerance * 3.0);
            let mut out: Vec<Vec<Vec<Pt>>> = Vec::new();
            for ((z, x, y), areas) in tiles.clone() {
                let s = WORLD_BITS - z as u32;
                let world = |p: &Pt| { let at = |t: u32, v: i32| (((t as i64) << s) + ((v as i64) << s) / 4096).clamp(0, (1 << WORLD_BITS) - 1) as i32; Pt::new(at(x, p.x), at(y, p.y)) };
                for a in areas {
                    let ring = |r: &Vec<Pt>| simplify_ring(&r.iter().map(world).collect::<Vec<_>>(), tolerance);
                    let rings: Vec<Vec<Pt>> = a.iter().map(ring).filter(|r| r.len() > 2 && area_of(r) >= least).collect();
                    let mut of = Rect::EMPTY;
                    rings.iter().flatten().for_each(|p| of.add(*p));
                    if !rings.is_empty() && of.intersects(&b) {
                        out.push(rings);
                    }
                }
            }
            if out.iter().flatten().map(Vec::len).sum::<usize>() <= COAST_POINTS {
                self.water = Some(out);
                return;
            }
            tolerance *= 1.5;
        }
    }

    /// From the server's `.poly` file.
    pub fn parse(id: &str, name: &str, poly: &str) -> Option<Outline> {
        let mut rings: Vec<Vec<Pt>> = Vec::new();
        let mut ring: Option<Vec<Pt>> = None;
        for l in poly.lines().skip(1) {
            let mut w = l.split_whitespace();
            match (w.next(), w.next()) {
                (Some(x), Some(y)) => {
                    let (lon, lat) = (x.parse::<f64>().ok()?, y.parse::<f64>().ok()?);
                    // The projection ends at 85 degrees; an outline may go all the way to the pole.
                    ring.as_mut()?.push(Pt::from_lat_lon(lat.clamp(-85.0, 85.0), lon.clamp(-180.0, 179.999)));
                }
                (Some("END"), _) => rings.extend(ring.take().filter(|r| r.len() > 2)),
                // A hole belongs to a neighbour, whose squares are mostly the same: leave it in.
                (Some(w), _) => ring = (!w.starts_with('!')).then(Vec::new),
                _ => {}
            }
        }
        if rings.is_empty() {
            return None;
        }
        let squares = squares(&rings);
        let tidy = |r: &Vec<Pt>| {
            let mut c = r.clone();
            c.push(r[0]);
            // Half a kilometre or so; this is for a picture a few centimetres wide.
            simplify_ring(&c, 14_000.0)
        };
        let small: Vec<Vec<Pt>> = rings.iter().map(tidy).filter(|r| r.len() > 2).collect();
        Some(Outline { id: id.into(), name: name.into(), rings: if small.is_empty() { rings } else { small }, squares, water: None })
    }

    /// Those of its squares that are only partly in it, or nearly so.
    pub fn border(&self) -> BTreeSet<(u32, u32)> {
        // The outline kept here is off by half a kilometre at most.
        const NEAR: i32 = 30_000;
        let s = WORLD_BITS - SQUARE_ZOOM as u32;
        let mut out = BTreeSet::new();
        for r in &self.rings {
            for (i, a) in r.iter().enumerate() {
                let e = r[(i + 1) % r.len()];
                let n = (a.units_to(e) / NEAR as f32) as i32 + 1;
                for k in 0..n {
                    let p = a.lerp(e, k as f32 / n as f32);
                    for (dx, dy) in [(-NEAR, -NEAR), (NEAR, -NEAR), (-NEAR, NEAR), (NEAR, NEAR)] {
                        out.insert((((p.x + dx).max(0) >> s) as u32, ((p.y + dy).max(0) >> s) as u32));
                    }
                }
            }
        }
        out
    }

    pub fn bounds(&self) -> Rect {
        let mut b = Rect::EMPTY;
        self.rings.iter().flatten().for_each(|p| b.add(*p));
        b
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut o = Vec::from(*b"VRGO\x01");
        put_string(&mut o, &self.id);
        put_string(&mut o, &self.name);
        put_var(&mut o, self.squares.len() as u32);
        for s in &self.squares {
            put_var(&mut o, s.0);
            put_var(&mut o, s.1);
        }
        put_rings(&mut o, &self.rings);
        if let Some(w) = &self.water {
            put_var(&mut o, w.len() as u32);
            w.iter().for_each(|a| put_rings(&mut o, a));
        }
        o
    }
    pub fn decode(d: &[u8]) -> Option<Outline> {
        let mut o = Self::decode_head(d)?;
        let mut r = Reader::new(d.get(o.1..)?);
        o.0.rings = read_rings(&mut r)?;
        if !r.is_empty() {
            // Damaged ones are fetched once more: the rest is good without them.
            o.0.water = r.var().and_then(|n| (0..n).map(|_| read_rings(&mut r)).collect());
        }
        Some(o.0)
    }
    /// Without the outline itself, and where that begins.
    pub fn decode_head(d: &[u8]) -> Option<(Outline, usize)> {
        let mut r = Reader::new(d);
        if r.take(5)? != b"VRGO\x01" {
            return None;
        }
        let (id, name) = (r.string()?.into(), r.string()?.into());
        let mut squares = Vec::new();
        for _ in 0..r.var()? {
            squares.push((r.var()?, r.var()?));
        }
        Some((Outline { id, name, rings: Vec::new(), squares, water: None }, r.pos()))
    }
}

fn put_rings(o: &mut Vec<u8>, rings: &[Vec<Pt>]) {
    put_var(o, rings.len() as u32);
    for r in rings {
        put_var(o, r.len() as u32);
        let mut last = Pt::default();
        for p in r {
            put_svar(o, p.x.wrapping_sub(last.x));
            put_svar(o, p.y.wrapping_sub(last.y));
            last = *p;
        }
    }
}
fn read_rings(r: &mut Reader) -> Option<Vec<Vec<Pt>>> {
    let mut rings = Vec::new();
    for _ in 0..r.var()? {
        let mut ring = Vec::new();
        let mut p = Pt::default();
        for _ in 0..r.var()? {
            p = p.step(r.svar()?, r.svar()?)?;
            ring.push(p);
        }
        rings.push(ring);
    }
    Some(rings)
}
/// How large the area inside of a ring is.
fn area_of(r: &[Pt]) -> f32 {
    let o = r[0];
    let next = r.iter().cycle().skip(1);
    let s: f64 = r.iter().zip(next).map(|(a, b)| (a.x - o.x) as f64 * (b.y - o.y) as f64 - (b.x - o.x) as f64 * (a.y - o.y) as f64).sum();
    (s / 2.0).abs() as f32
}

/// The squares of the world's grid that an area touches, row after row.
fn squares(rings: &[Vec<Pt>]) -> Vec<(u32, u32)> {
    let s = WORLD_BITS - SQUARE_ZOOM as u32;
    let size = 1i32 << s;
    let end = 1i32 << SQUARE_ZOOM;
    let mut out: BTreeSet<(u32, u32)> = BTreeSet::new();
    let mut put = |x: i32, y: i32| {
        if (0..end).contains(&x) && (0..end).contains(&y) {
            out.insert((y as u32, x as u32));
        }
    };
    let mut b = Rect::EMPTY;
    rings.iter().flatten().for_each(|p| b.add(*p));
    // Those the border goes through, found by walking along it.
    for r in rings {
        for (i, a) in r.iter().enumerate() {
            let e = r[(i + 1) % r.len()];
            let n = (a.units_to(e) / (size as f32 / 16.0)) as i32 + 1;
            for k in 0..=n {
                let p = a.lerp(e, k as f32 / n as f32);
                put(p.x >> s, p.y >> s);
            }
        }
    }
    // Those inside: along the middle line of each row, between every other crossing.
    for y in b.y0 >> s..=b.y1 >> s {
        let mid = (y << s) + size / 2;
        let mut xs: Vec<f32> = Vec::new();
        for r in rings {
            for (i, a) in r.iter().enumerate() {
                let e = r[(i + 1) % r.len()];
                if (a.y <= mid) != (e.y <= mid) {
                    xs.push(a.x as f32 + (mid - a.y) as f32 * (e.x as f32 - a.x as f32) / (e.y as f32 - a.y as f32));
                }
            }
        }
        xs.sort_by(|a, b| a.total_cmp(b));
        for w in xs.as_chunks::<2>().0 {
            for x in w[0] as i32 >> s..=w[1] as i32 >> s {
                put(x, y);
            }
        }
    }
    out.into_iter().map(|(y, x)| (x, y)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    const LIST: &str = r#"{"type":"FeatureCollection","features":[{"type":"Feature","properties":{"id":"europe","name":"Europe","urls":{"poly":"https://download.geofabrik.de/europe/europe.poly"}}},
      {"type":"Feature","properties":{"id":"reunion","name":"R\u00e9union","parent":"france","iso3166-1:alpha2":["FR"],"urls":{"poly":"https://download.geofabrik.de/europe/france/reunion/reunion.poly","mbtiles":"https://download.geofabrik.de/europe/france/reunion/reunion-shortbread-1.0.mbtiles"}}},
      {"type":"Feature","properties":{"id":"evil","name":"Evil","urls":{"poly":"https://example.com/evil.poly"}}}]}"#;

    #[test]
    fn the_list_is_read_and_kept() {
        let v = parse_index(LIST);
        assert_eq!(v.iter().map(|r| (&*r.id, &*r.name, &*r.parent)).collect::<Vec<_>>(), [("europe", "Europe", ""), ("reunion", "Réunion", "france")]);
        assert_eq!(v[1].outline_url(), "https://download.geofabrik.de/europe/france/reunion/reunion.poly");
        assert_eq!((v[0].package, v[1].package), (false, true));
        assert_eq!(v[1].package_url(), "https://download.geofabrik.de/europe/france/reunion/reunion-shortbread-1.0.mbtiles");
        let mut all = v.clone();
        all.push(Region { parent: "europe".into(), ..Region::known("france".into()) });
        assert_eq!(packages(&all, "europe").iter().map(|r| &*r.id).collect::<Vec<_>>(), ["reunion"], "by way of a country without one");
        assert!(packages(&all, "nowhere").is_empty());
        let b = encode_index(&v);
        assert_eq!(decode_index(&b), Some(v));
        assert!(decode_index(&b[..b.len() - 1]).is_none() && parse_index("<html>").is_empty());
    }

    #[test]
    fn an_outline_gives_its_squares() {
        // About 2 x 2 degrees, plus an island.
        let t = "none\n1\n   5.0E+00  45.0E+00\n 7.0 45.0\n 7.0 47.0\n 5.0 47.0\nEND\nisland\n 9.0 45.0\n 9.1 45.0\n 9.1 45.1\nEND\nEND\n";
        let o = Outline::parse("x", "Somewhere", t).unwrap();
        let at = |la, lo| crate::online::square_at(Pt::from_lat_lon(la, lo));
        for p in [at(46.0, 6.0), at(45.01, 5.01), at(46.99, 6.99), at(45.02, 9.09)] {
            assert!(o.squares.contains(&p), "{p:?}");
        }
        assert!(!o.squares.contains(&at(46.0, 8.4)));
        assert!((16..=26).contains(&o.squares.len()), "{}", o.squares.len());
        let border = o.border();
        assert!(border.contains(&at(45.01, 5.01)) && border.contains(&at(46.99, 6.0)) && !border.contains(&at(46.0, 6.0)));
        assert_eq!(Outline::decode(&o.encode()), Some(o.clone()));
        assert_eq!(Outline::decode_head(&o.encode()).unwrap().0.squares, o.squares);
        assert!(Outline::parse("x", "x", "<html>\n<p> moved").is_none());
    }

    #[test]
    fn the_coasts_come_from_the_water_on_the_map() {
        let mut o = Outline::parse("x", "Island", "x\n1\n 8.5 41.3\n 9.6 41.3\n 9.6 43.1\n 8.5 43.1\nEND\nEND\n").unwrap();
        let without_coast = o.encode();
        let tiles = o.coast_tiles();
        assert!((1..=COAST_TILES as usize).contains(&tiles.len()), "{tiles:?}");
        // The sea is all of the tile but a square in the middle; and a pond that nobody could see.
        let ring = |a: i32, b: i32| vec![Pt::new(a, a), Pt::new(b, a), Pt::new(b, b), Pt::new(a, b), Pt::new(a, a)];
        let sea = vec![vec![ring(0, 4096), ring(1000, 3000)], vec![ring(1500, 1502)]];
        o.set_water(tiles.iter().map(|t| (*t, &sea)));
        let w = o.water.as_ref().unwrap();
        assert!(!w.is_empty() && w.len() <= tiles.len() && w.iter().all(|a| a.len() == 2), "{w:?}");
        let new = o.encode();
        assert_eq!(Outline::decode(&new), Some(o.clone()));
        assert_eq!(Outline::decode_head(&new).unwrap().0.squares, o.squares);
        // The outline is usable while the coast data is being fetched.
        assert_eq!(Outline::decode(&without_coast).unwrap().water, None);
        assert!(new.starts_with(&without_coast));
        // No water anywhere is an answer too.
        o.set_water(tiles.iter().take(0).map(|t| (*t, &sea)));
        assert_eq!(Outline::decode(&o.encode()).unwrap().water, Some(vec![]));
        for n in without_coast.len() + 1..new.len() {
            let d = Outline::decode(&new[..n]).expect("cut off in the coasts");
            assert!(d.squares == o.squares && d.rings == o.rings && d.water.is_none());
        }
        // In the far north a tile's water reaches over the edge of the world.
        let mut north = Outline::parse("n", "North", "x\n1\n 5 58\n 30 58\n 30 84.9\n 5 84.9\nEND\nEND\n").unwrap();
        let sea = vec![vec![ring(-80, 4176)]];
        north.set_water(north.clone().coast_tiles().iter().map(|t| (*t, &sea)));
        assert!(!north.water.as_ref().unwrap().is_empty());
        assert_eq!(Outline::decode(&north.encode()), Some(north));
        // However large it is, it takes a few tiles; and however fine the coast, not too much memory.
        let world = Outline::parse("w", "World", "x\n1\n -179 -80\n 179 -80\n 179 80\n -179 80\nEND\nEND\n").unwrap();
        assert!((1..=COAST_TILES as usize).contains(&world.coast_tiles().len()));
        let jagged: Vec<Pt> = (0..4000).map(|i| Pt::new(i, 1000 + i * 7919 % 900)).chain([Pt::new(4000, 4000), Pt::new(0, 4000)]).collect();
        let many = vec![vec![jagged]; 8];
        o.set_water(tiles.iter().map(|t| (*t, &many)));
        assert!(o.water.unwrap().iter().flatten().map(Vec::len).sum::<usize>() <= COAST_POINTS);
        assert!(Outline::default().coast_tiles().is_empty());
    }
}
