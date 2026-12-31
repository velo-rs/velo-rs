//! One-way roads that bicycles may ride in both directions. Neither the packages nor the map server say which these are, but
//! OpenStreetMap's query service does, as lines. While a detailed tile is made, the stretches of its one-way roads that lie on
//! such a line lose their mark.
use crate::extras::{area, form};
use crate::geo::{Pt, Rect, WORLD_BITS};
use crate::map::EXTENT_BITS;
use crate::memory::{room, NoRoom};
use alloc::{format, string::String, vec::Vec};

/// What to ask for, as the body of a form: what is marked as such, or has a lane or a track against the traffic. Roads that say
/// nothing about bicycles stay as they are, even where a law opens most of them.
pub fn question(areas: &[Rect]) -> String {
    let mut q = String::from("[out:json][timeout:25];(");
    for a in areas {
        let a = area(*a);
        q += &format!("way[highway][oneway=yes][\"oneway:bicycle\"=no]{a};");
        q += &format!("way[highway][oneway=yes][!\"oneway:bicycle\"][~\"^cycleway(:left|:right|:both)?$\"~\"^opposite\"]{a};");
    }
    form(&(q + ");out ids geom;"))
}

/// Takes the answer as it arrives, and gives one road after the other. It is a few megabytes for a region, most of it blanks.
#[derive(Default)]
pub struct Answer {
    /// What there is of the next piece. A piece ends with a brace, and has no more than one point.
    piece: Vec<u8>,
    road: Vec<Pt>,
    depth: i32,
    begun: bool,
    damaged: bool,
}
impl Answer {
    pub fn feed(&mut self, data: &[u8], each: &mut dyn FnMut(&[Pt])) {
        for part in data.split_inclusive(|b| *b == b'}') {
            // Longer ones are not from this server.
            if self.damaged || self.piece.len() + part.len() > 8 << 10 || room(&mut self.piece, part.len()).is_err() {
                self.damaged = true;
                return;
            }
            self.piece.extend_from_slice(part);
            if part.ends_with(b"}") {
                self.take(each);
                self.piece.clear();
            }
        }
    }
    fn take(&mut self, each: &mut dyn FnMut(&[Pt])) {
        let piece = core::mem::take(&mut self.piece);
        let p = &piece[..];
        self.depth += p.iter().filter(|b| **b == b'{').count() as i32 - 1;
        self.begun = true;
        let after = |key: &[u8]| p.windows(key.len()).position(|w| w == key).map(|i| &p[i + key.len()..]);
        let number = |key: &[u8]| {
            let v = after(key)?.trim_ascii_start();
            let n = v.iter().position(|b| !matches!(b, b'0'..=b'9' | b'.' | b'-')).unwrap_or(v.len());
            core::str::from_utf8(&v[..n]).ok()?.parse::<f64>().ok()
        };
        // That is how it says that it gave up in the middle.
        self.damaged |= after(b"\"remark\"").is_some();
        if after(b"\"geometry\"").is_some() {
            self.end_road(each);
        }
        if let (Some(lat), Some(lon)) = (number(b"\"lat\":"), number(b"\"lon\":")) {
            if lat.abs() < 85.0 && lon.abs() < 180.0 && room(&mut self.road, 1).is_ok() {
                self.road.push(Pt::from_lat_lon(lat, lon));
            }
        }
        // Its memory serves the next one.
        self.piece = piece;
    }
    fn end_road(&mut self, each: &mut dyn FnMut(&[Pt])) {
        if self.road.len() > 1 {
            each(&self.road);
        }
        self.road.clear();
    }
    /// The last road. False if the answer was not complete.
    pub fn end(mut self, each: &mut dyn FnMut(&[Pt])) -> bool {
        self.end_road(each);
        self.begun && self.depth == 0 && !self.damaged
    }
}

/// How a road is kept until its square is made: how many points, and each of them.
pub fn put(out: &mut Vec<u8>, road: &[Pt]) {
    for r in road.chunks(u16::MAX as usize) {
        out.extend_from_slice(&(r.len() as u16).to_le_bytes());
        r.iter().for_each(|p| [p.x, p.y].iter().for_each(|v| out.extend_from_slice(&v.to_le_bytes())));
    }
}
/// The next one of those. `take` fills the piece it gets, or says that there is nothing more.
pub fn get(road: &mut Vec<Pt>, take: &mut dyn FnMut(&mut [u8]) -> bool) -> bool {
    road.clear();
    let (mut n, mut b) = ([0; 2], [0; 8]);
    if !take(&mut n) || room(road, u16::from_le_bytes(n) as usize).is_err() {
        return false;
    }
    (0..u16::from_le_bytes(n)).all(|_| {
        let more = take(&mut b);
        let v = |i: usize| i32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]);
        road.push(Pt::new(v(0), v(4)));
        more
    })
}

/// So many bits less for a point: these steps are those of a detailed tile.
const FINE: u32 = WORLD_BITS - 14 - EXTENT_BITS;
/// Where a road is: the corner of its box, the size of that, and where its points end.
#[derive(Clone, Debug)]
struct Road {
    corner: Pt,
    size: (u16, u16),
    end: u32,
}
/// Those of one map square, or of a download. There may be fifteen thousand in a large city, so they are kept small.
#[derive(Default, Clone, Debug)]
pub struct BothWays {
    /// Each from the corner of its road, in fine steps.
    pts: Vec<(u16, u16)>,
    roads: Vec<Road>,
}
impl BothWays {
    pub fn add(&mut self, road: &[Pt]) -> Result<(), NoRoom> {
        let b = bounds(road);
        let far = |a: i32, b: i32| (b as i64 - a as i64) >> FINE;
        let (Ok(w), Ok(h)) = (u16::try_from(far(b.x0, b.x1)), u16::try_from(far(b.y0, b.y1))) else {
            // Longer than 25 km: in two parts. If that is one straight piece, it is no road.
            let n = road.len() / 2;
            return if road.len() > 2 { self.add(&road[..=n]).and_then(|_| self.add(&road[n..])) } else { Ok(()) };
        };
        room(&mut self.pts, road.len())?;
        room(&mut self.roads, 1)?;
        self.pts.extend(road.iter().map(|p| (((p.x - b.x0) >> FINE) as u16, ((p.y - b.y0) >> FINE) as u16)));
        self.roads.push(Road { corner: Pt::new(b.x0, b.y0), size: (w, h), end: self.pts.len() as u32 });
        Ok(())
    }
    pub fn len(&self) -> usize {
        self.roads.len()
    }
    pub fn is_empty(&self) -> bool {
        self.roads.is_empty()
    }
    /// Their pieces in a detailed tile, in its steps. None on the overviews, which do not say what is one-way.
    pub fn within(&self, z: u8, x: u32, y: u32) -> Vec<[Pt; 2]> {
        let mut out = Vec::new();
        if z != 14 {
            return out;
        }
        let s = WORLD_BITS - 14;
        // Tiles overlap a little.
        let more = 1 << (s - 5);
        let (x0, y0) = ((x << s) as i32, (y << s) as i32);
        let tile = Rect { x0: x0 - more, y0: y0 - more, x1: x0 + (1 << s) + more, y1: y0 + (1 << s) + more };
        let mut first = 0;
        for r in &self.roads {
            let pts = &self.pts[first..r.end as usize];
            first = r.end as usize;
            let at = |p: (u16, u16)| Pt::new(r.corner.x + ((p.0 as i32) << FINE), r.corner.y + ((p.1 as i32) << FINE));
            if !tile.intersects(&bounds(&[r.corner, at(r.size)])) {
                continue;
            }
            for w in pts.windows(2) {
                let w = [at(w[0]), at(w[1])];
                if tile.intersects(&bounds(&w)) && room(&mut out, 1).is_ok() {
                    out.push(w.map(|p| Pt::new((p.x - x0) >> FINE, (p.y - y0) >> FINE)));
                }
            }
        }
        out
    }
}
fn bounds(pts: &[Pt]) -> Rect {
    let mut b = Rect::EMPTY;
    pts.iter().for_each(|p| b.add(*p));
    b
}

/// How far a line in a tile may be from the road as it was drawn, in steps of the tile: 5 m.
const BESIDE: f32 = 12.0;
/// Shorter gaps are none, and shorter stretches are another road that crosses this one.
const GAP: f32 = 12.0;
const SHORT: f32 = 40.0;

/// Which stretches of a one-way line in a tile lie on one of these roads, in steps from its start. A line may have been put
/// together from several roads, and only one of them be open. Both lead the way the traffic goes, so the other carriageway is
/// never taken for this one.
pub(crate) fn stretches(line: &[Pt], roads: &[[Pt; 2]]) -> Result<Vec<(f32, f32)>, NoRoom> {
    let mut b = bounds(line);
    let m = BESIDE as i32;
    b = Rect { x0: b.x0 - m, y0: b.y0 - m, x1: b.x1 + m, y1: b.y1 + m };
    let mut near: Vec<[Pt; 2]> = Vec::new();
    for r in roads.iter().filter(|r| b.intersects(&bounds(&r[..]))) {
        room(&mut near, 1)?;
        near.push(*r);
    }
    let mut found: Vec<(f32, f32)> = Vec::new();
    let mut at = 0.0;
    for w in line.windows(2) {
        let (dx, dy) = ((w[1].x - w[0].x) as f32, (w[1].y - w[0].y) as f32);
        let l = libm::sqrtf(dx * dx + dy * dy);
        for r in near.iter().filter(|_| l > 0.0) {
            // Along this piece, and to its side.
            let [p, q] = [r[0], r[1]].map(|p| {
                let (x, y) = ((p.x - w[0].x) as f32, (p.y - w[0].y) as f32);
                ((x * dx + y * dy) / l, (y * dx - x * dy) / l)
            });
            let (long, side) = (q.0 - p.0, q.1 - p.1);
            // The same way, give or take 37 degrees.
            if long <= 0.0 || long * long < 1.78 * side * side {
                continue;
            }
            let (from, to) = (p.0.max(0.0), q.0.min(l));
            let off = |t: f32| (p.1 + side * (t - p.0) / long).abs();
            if from < to && off(from) < BESIDE && off(to) < BESIDE {
                room(&mut found, 1)?;
                found.push((at + from, at + to));
            }
        }
        at += l;
    }
    found.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
    let mut n = 0;
    for i in 0..found.len() {
        let f = found[i];
        if n > 0 && f.0 - found[n - 1].1 < GAP {
            found[n - 1].1 = found[n - 1].1.max(f.1);
        } else {
            found[n] = f;
            n += 1;
        }
    }
    found.truncate(n);
    for f in found.iter_mut() {
        *f = (if f.0 < GAP { 0.0 } else { f.0 }, if at - f.1 < GAP { at } else { f.1 });
    }
    found.retain(|f| f.1 - f.0 > SHORT || (f.0 == 0.0 && f.1 == at));
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::extras::{Extra, Extras};
    use crate::map::{flag, Tile};
    use crate::mvt::{sample, Converter};
    use alloc::vec;

    /// As the server writes it.
    fn answer(roads: &[&[(f64, f64)]]) -> String {
        let mut s = String::from("{\n  \"version\": 0.6,\n  \"osm3s\": {\n    \"copyright\": \"ODbL.\"\n  },\n  \"elements\": [\n\n");
        for (i, r) in roads.iter().enumerate() {
            let p: Vec<String> = r.iter().map(|p| format!("    {{ \"lat\": {:.7}, \"lon\": {:.7} }}", p.0, p.1)).collect();
            let comma = if i > 0 { ",\n" } else { "" };
            s += &format!("{comma}{{\n  \"type\": \"way\",\n  \"id\": {i},\n  \"bounds\": {{\n    \"minlat\": 45.5,\n    \"minlon\": 5.6,\n    \"maxlat\": 45.6,\n    \"maxlon\": 5.7\n  }},\n  \"geometry\": [\n{}\n  ]\n}}", p.join(",\n"));
        }
        s + "\n\n  ]\n}\n"
    }
    fn read(text: &str, piece: usize) -> (Vec<Vec<Pt>>, bool) {
        let (mut a, mut v) = (Answer::default(), Vec::new());
        text.as_bytes().chunks(piece).for_each(|b| a.feed(b, &mut |r| v.push(r.to_vec())));
        let whole = a.end(&mut |r| v.push(r.to_vec()));
        (v, whole)
    }

    #[test]
    fn the_answer_is_read_in_pieces_of_any_size() {
        let roads: [&[(f64, f64)]; 3] = [&[(45.9, 6.1), (45.91, 6.12), (45.92, 6.12)], &[(-33.9, -70.5), (-33.8, -70.6)], &[(45.0, 6.0), (45.1, 6.0)]];
        let text = answer(&roads);
        let right: Vec<Vec<Pt>> = roads.iter().map(|r| r.iter().map(|p| Pt::from_lat_lon(p.0, p.1)).collect()).collect();
        for piece in [1, 7, 64, 1000, text.len()] {
            assert_eq!(read(&text, piece), (right.clone(), true), "{piece}");
        }
        // Nothing there is an answer too. One that breaks off, or says that it ran out of time, is none.
        assert_eq!(read(&answer(&[]), 50), (vec![], true));
        for cut in [0, 10, text.len() / 2, text.len() - 4] {
            assert!(!read(&text[..cut], 50).1, "{cut}");
        }
        let late = text.replace("\n\n  ]\n}", "\n\n  ],\n\"remark\": \"runtime error: Query timed out\"\n}");
        assert!(!read(&late, 50).1);
        assert!(!read("<html><body>Too many requests</body></html>", 50).1);
        assert!(!read(&"x".repeat(100_000), 50).1);
    }

    #[test]
    fn roads_are_kept_and_read_again() {
        let roads = [vec![Pt::new(5, 7), Pt::new(-3, 1 << 29)], vec![Pt::new(1, 2); 300]];
        let mut b = Vec::new();
        roads.iter().for_each(|r| put(&mut b, r));
        let (mut at, mut road, mut v) = (&b[..], Vec::new(), Vec::new());
        let mut take = |d: &mut [u8]| {
            let ok = d.len() <= at.len();
            if ok {
                d.copy_from_slice(&at[..d.len()]);
                at = &at[d.len()..];
            }
            ok
        };
        while get(&mut road, &mut take) {
            v.push(road.clone());
        }
        assert_eq!(v, roads);
    }

    const TILE: (u32, u32) = (8466, 5868);
    fn world(p: (i32, i32)) -> Pt {
        Pt::new(((TILE.0 as i32) << 16) + (p.0 << FINE), ((TILE.1 as i32) << 16) + (p.1 << FINE))
    }
    fn kept(roads: &[&[(i32, i32)]]) -> Extras {
        let mut e = Extras::default();
        for r in roads {
            e.both_ways.add(&r.iter().map(|p| world(*p)).collect::<Vec<_>>()).unwrap();
        }
        e
    }

    #[test]
    fn a_tile_gets_what_goes_through_it() {
        let e = kept(&[&[(100, 100), (900, 100), (900, 5000)], &[(9000, 100), (9900, 100)], &[(-50_000, 2000), (50_000, 2000)], &[(-80_000, 300), (-40_000, 300), (100, 300), (200, 300)]]);
        let got = e.both_ways.within(14, TILE.0, TILE.1);
        let p = |x, y| Pt::new(x, y);
        assert_eq!(got, [[p(100, 100), p(900, 100)], [p(900, 100), p(900, 5000)], [p(-40_000, 300), p(100, 300)], [p(100, 300), p(200, 300)]]);
        assert!(e.both_ways.within(12, TILE.0 / 4, TILE.1 / 4).is_empty());
        // The long one is kept in three parts. A straight piece of 40 km is no road.
        assert_eq!(e.both_ways.len(), 5);
    }

    fn points(t: &Tile, f: &crate::map::Feature) -> Vec<Pt> {
        let rings = &t.rings[f.rings.0 as usize..f.rings.1 as usize];
        rings.iter().flat_map(|r| &t.pts[r.0 as usize..r.1 as usize]).map(|p| Pt::new(p.0 as i32, p.1 as i32)).collect()
    }
    /// The roads of a tile with these one-way roads, of which `open` are open: whether each may be ridden both ways, and where.
    fn made(streets: &[&[(i32, i32)]], open: &[&[(i32, i32)]]) -> Vec<(bool, Vec<Pt>)> {
        let tags: &[(&str, &str)] = &[("class", "minor"), ("oneway", "1")];
        let f: Vec<_> = streets.iter().map(|s| (2, tags, *s)).collect();
        let e = kept(open);
        let extra: Extra = e.within(14, TILE.0, TILE.1);
        let t = Converter::default().convert_with(&sample::tile(&[("transportation", &f)]), 14, &extra).unwrap();
        let t = Tile::decode(&t);
        let mut v: Vec<_> = t.features.iter().map(|f| (f.flags & flag::ONEWAY == 0, points(&t, f))).collect();
        v.sort_by_key(|x| (x.1[0].x, x.1[0].y, x.0));
        v
    }
    fn pts(v: &[(i32, i32)]) -> Vec<Pt> {
        v.iter().map(|p| Pt::new(p.0, p.1)).collect()
    }

    #[test]
    fn an_open_road_loses_its_mark_and_no_other_does() {
        let street: &[(i32, i32)] = &[(1000, 1000), (1400, 1000), (1400, 1500)];
        // As it is, drawn a little beside it, and with other points.
        for open in [street, &[(1003, 1005), (1396, 1004), (1395, 1500)], &[(1000, 1000), (1100, 1001), (1200, 999), (1399, 1000), (1400, 1200), (1400, 1500)]] {
            assert_eq!(made(&[street], &[open]), [(true, pts(street))], "{open:?}");
        }
        let others: [(&str, &[(i32, i32)]); 4] = [
            ("the other carriageway", &[(1400, 1500), (1400, 1000), (1000, 1000)]),
            ("one that crosses", &[(1200, 800), (1200, 1200)]),
            ("the next street", &[(1000, 1040), (1400, 1040)]),
            ("one that goes on from its end", &[(1400, 1500), (1400, 1900)]),
        ];
        for (what, open) in others {
            assert_eq!(made(&[street], &[open]), [(false, pts(street))], "{what}");
        }
        assert_eq!(made(&[street], &[]), [(false, pts(street))]);
    }

    #[test]
    fn of_a_long_line_only_the_open_part_is_opened() {
        // The map server joins roads that look alike.
        let v = made(&[&[(1000, 1000), (3000, 1000)]], &[&[(1500, 1000), (2100, 1000)]]);
        assert_eq!(v, [(false, pts(&[(1000, 1000), (1500, 1000)])), (true, pts(&[(1500, 1000), (2100, 1000)])), (false, pts(&[(2100, 1000), (3000, 1000)]))]);
        // Two roads one after the other are one stretch; and the end of the tile cuts nothing off.
        let v = made(&[&[(1000, 1000), (4160, 1000)]], &[&[(990, 1000), (2000, 1001)], &[(2000, 1001), (9000, 1000)]]);
        assert_eq!(v, [(true, pts(&[(1000, 1000), (4160, 1000)]))]);
    }
}
