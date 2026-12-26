//! Cuts the map into tiles at three levels of detail and writes our map format.
use crate::osm::{Osm, Way};
use std::collections::{BTreeMap, HashMap};
use velo_core::build::{self, map_head, map_head_len, simplify, simplify_ring, TileOut};
use velo_core::geo::{Pt, Rect, WORLD_BITS};
use velo_core::map::{flag, Class, EXTENT_BITS};
use velo_core::overview::improve;

struct Spec {
    zoom: u32,
    /// How far, in metres, a line may be moved to save points.
    tolerance: f32,
    /// Smallest area kept, in square metres.
    area: f32,
    keep: fn(Class) -> bool,
}

/// Finest first, which is the order the renderer expects.
const LEVELS: [Spec; 3] = [
    Spec { zoom: 14, tolerance: 1.2, area: 400.0, keep: |c| c != Class::Building },
    Spec {
        zoom: 12,
        tolerance: 6.0,
        area: 12_000.0,
        keep: |c| !matches!(c, Class::Building | Class::Path | Class::Track | Class::Service | Class::Hamlet | Class::Stream) && !c.is_stop(),
    },
    Spec {
        zoom: 9,
        tolerance: 32.0,
        area: 400_000.0,
        keep: |c| {
            matches!(c, Class::Forest | Class::Water | Class::Glacier | Class::Urban | Class::River | Class::City | Class::Town | Class::Pass)
                || (Class::Secondary..=Class::Motorway).contains(&c)
        },
    },
];

/// Joins ways of the same road end to end. Fewer, longer lines are smaller to store and leave room for
/// a street name.
fn merge(ways: &[&Way]) -> Vec<(usize, Vec<i64>)> {
    type Key<'a> = (Class, u8, &'a str, &'a str);
    let key = |w: &'_ Way| -> Option<Class> { w.class };
    let mut ends: HashMap<(Key, i64), Vec<usize>> = HashMap::new();
    let k = |i: usize| -> Key { (key(ways[i]).unwrap(), ways[i].flags, &ways[i].name, &ways[i].reference) };
    for i in 0..ways.len() {
        let n = &ways[i].nodes;
        if n.len() >= 2 && n[0] != n[n.len() - 1] {
            ends.entry((k(i), n[0])).or_default().push(i);
            ends.entry((k(i), n[n.len() - 1])).or_default().push(i);
        }
    }
    let mut used = vec![false; ways.len()];
    let mut out = Vec::new();
    for i in 0..ways.len() {
        if used[i] || ways[i].nodes.len() < 2 {
            continue;
        }
        used[i] = true;
        let mut chain = ways[i].nodes.clone();
        // A one-way street keeps its direction, so it grows only at its end.
        let directed = ways[i].flags & flag::ONEWAY != 0;
        for _ in 0..if directed { 1 } else { 2 } {
            // Forwards, then turned round and forwards again. 250 nodes is plenty for one line.
            while chain[0] != chain[chain.len() - 1] && chain.len() < 250 {
                let end = chain[chain.len() - 1];
                let Some(at) = ends.get(&(k(i), end)) else { break };
                // Only where exactly two pieces of this road meet, so a fork stays a fork.
                let Some(&j) = (at.len() == 2).then(|| at.iter().find(|&&j| !used[j] && !(directed && ways[j].nodes[0] != end))).flatten() else { break };
                used[j] = true;
                let n = &ways[j].nodes;
                if n[0] == end {
                    chain.extend(&n[1..]);
                } else {
                    chain.extend(n.iter().rev().skip(1));
                }
            }
            if !directed {
                chain.reverse();
            }
        }
        out.push((i, chain));
    }
    out
}

type F = (f64, f64);
/// Clips to `lo..=hi` on one axis. For a line this can give several pieces.
fn clip_line(p: &[F], y_axis: bool, lo: f64, hi: f64) -> Vec<Vec<F>> {
    let v = |q: F| if y_axis { q.1 } else { q.0 };
    let mut out: Vec<Vec<F>> = Vec::new();
    let mut open = false;
    for s in p.windows(2) {
        let (a, b) = (v(s[0]), v(s[1]));
        let (mut t0, mut t1) = (0.0f64, 1.0f64);
        let d = b - a;
        if d == 0.0 {
            if a < lo || a > hi {
                open = false;
                continue;
            }
        } else {
            let (x, y) = ((lo - a) / d, (hi - a) / d);
            t0 = t0.max(x.min(y));
            t1 = t1.min(x.max(y));
            if t0 >= t1 {
                open = false;
                continue;
            }
        }
        let at = |t: f64| (s[0].0 + (s[1].0 - s[0].0) * t, s[0].1 + (s[1].1 - s[0].1) * t);
        if !open || t0 > 0.0 {
            out.push(vec![at(t0)]);
        }
        out.last_mut().unwrap().push(at(t1));
        open = t1 >= 1.0;
    }
    out
}
fn clip_ring(p: &[F], y_axis: bool, lo: f64, hi: f64) -> Vec<F> {
    let mut cur = p.to_vec();
    for (edge, sign) in [(lo, 1.0), (hi, -1.0)] {
        let side = |q: F| (if y_axis { q.1 } else { q.0 } - edge) * sign;
        let mut out = Vec::with_capacity(cur.len() + 4);
        for i in 0..cur.len() {
            let (a, b) = (cur[i], cur[(i + 1) % cur.len()]);
            let (sa, sb) = (side(a), side(b));
            if sa >= 0.0 {
                out.push(a);
            }
            if (sa >= 0.0) != (sb >= 0.0) {
                let t = sa / (sa - sb);
                out.push((a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t));
            }
        }
        cur = out;
    }
    cur
}

struct Grid {
    shift: u32,
    unit: f64,
    tx: (i32, i32),
    ty: (i32, i32),
    tiles: BTreeMap<(i32, i32), TileOut>,
}
/// Overlap round each tile, in tile units, so strokes meet cleanly at the borders.
const PAD: f64 = 48.0;

impl Grid {
    /// The tiles a set of points spans, cut to the grid.
    fn span(&self, p: &[Pt]) -> ((i32, i32), (i32, i32)) {
        let mut r = Rect::EMPTY;
        p.iter().for_each(|q| r.add(*q));
        let pad = (PAD * self.unit) as i32;
        (
            (((r.x0 - pad) >> self.shift).max(self.tx.0), (r.x1.saturating_add(pad) >> self.shift).min(self.tx.1)),
            (((r.y0 - pad) >> self.shift).max(self.ty.0), (r.y1.saturating_add(pad) >> self.shift).min(self.ty.1)),
        )
    }
    fn range(&self, t: i32) -> (f64, f64) {
        let size = (1i64 << self.shift) as f64;
        (t as f64 * size - PAD * self.unit, (t + 1) as f64 * size + PAD * self.unit)
    }
    fn local(&self, p: &[F], tx: i32, ty: i32) -> Vec<(i32, i32)> {
        let (ox, oy) = (((tx as i64) << self.shift) as f64, ((ty as i64) << self.shift) as f64);
        let mut v: Vec<(i32, i32)> = p.iter().map(|q| (((q.0 - ox) / self.unit).round() as i32, ((q.1 - oy) / self.unit).round() as i32)).collect();
        v.dedup();
        v
    }
}
fn floats(p: &[Pt]) -> Vec<F> {
    p.iter().map(|q| (q.x as f64, q.y as f64)).collect()
}
fn ring_area(p: &[Pt]) -> f64 {
    let o = p[0];
    let s: f64 = p.windows(2).map(|w| (w[0].x - o.x) as f64 * (w[1].y - o.y) as f64 - (w[1].x - o.x) as f64 * (w[0].y - o.y) as f64).sum();
    (s / 2.0).abs()
}

fn level(osm: &Osm, bounds: Rect, spec: &Spec) -> Grid {
    let shift = WORLD_BITS - spec.zoom;
    let mut g = Grid {
        shift,
        unit: (1u32 << (shift - EXTENT_BITS)) as f64,
        tx: (bounds.x0 >> shift, bounds.x1 >> shift),
        ty: (bounds.y0 >> shift, bounds.y1 >> shift),
        tiles: BTreeMap::new(),
    };
    let mpu = Pt::new((bounds.x0 + bounds.x1) / 2, (bounds.y0 + bounds.y1) / 2).metres_per_unit();
    let tol = spec.tolerance / mpu;

    for a in osm.areas.iter().filter(|a| (spec.keep)(a.class)) {
        let limit = spec.area as f64 / (mpu as f64 * mpu as f64);
        let rings: Vec<Vec<Pt>> = a
            .rings
            .iter()
            .filter(|r| r.len() > 3 && ring_area(r) >= limit)
            .map(|r| simplify_ring(r, tol))
            .filter(|r| r.len() > 2)
            .collect();
        if rings.is_empty() {
            continue;
        }
        let all: Vec<Pt> = rings.iter().flatten().copied().collect();
        let (xs, ys) = g.span(&all);
        for tx in xs.0..=xs.1 {
            let (lo, hi) = g.range(tx);
            let col: Vec<Vec<F>> = rings.iter().map(|r| clip_ring(&floats(r), false, lo, hi)).filter(|r| r.len() > 2).collect();
            for ty in ys.0..=ys.1 {
                let (lo, hi) = g.range(ty);
                let cut: Vec<Vec<(i32, i32)>> = col.iter().map(|r| g.local(&clip_ring(r, true, lo, hi), tx, ty)).filter(|r| r.len() > 2).collect();
                if !cut.is_empty() {
                    g.tiles.entry((ty, tx)).or_default().area(a.class, &cut);
                }
            }
        }
    }

    let ways: Vec<&Way> = osm.ways.iter().filter(|w| w.class.is_some_and(spec.keep)).collect();
    for (i, chain) in merge(&ways) {
        let w = ways[i];
        let class = w.class.unwrap();
        // Only classes whose names can be shown carry them, and only where they are shown.
        let name = if class.is_road() && spec.zoom == 14 { w.name.as_str() } else { "" };
        let reference = if class >= Class::Tertiary { w.reference.as_str() } else { "" };
        let mut runs: Vec<Vec<Pt>> = vec![vec![]];
        for n in &chain {
            match osm.nodes.get(n) {
                Some(p) => runs.last_mut().unwrap().push(*p),
                None => runs.push(vec![]),
            }
        }
        for run in runs.iter().filter(|r| r.len() > 1) {
            let run = simplify(run, tol);
            let (xs, ys) = g.span(&run);
            for tx in xs.0..=xs.1 {
                let (lo, hi) = g.range(tx);
                let col = clip_line(&floats(&run), false, lo, hi);
                for ty in ys.0..=ys.1 {
                    let (lo, hi) = g.range(ty);
                    for piece in col.iter().flat_map(|c| clip_line(c, true, lo, hi)) {
                        let p = g.local(&piece, tx, ty);
                        if p.len() > 1 {
                            g.tiles.entry((ty, tx)).or_default().line(class, w.flags, name, reference, &p);
                        }
                    }
                }
            }
        }
    }

    for p in osm.places.iter().filter(|p| (spec.keep)(p.class) && bounds.contains(p.at)) {
        // Zoomed out, only cols that a road crosses.
        if p.class == Class::Pass && spec.zoom < 14 && p.weight < 10_000 {
            continue;
        }
        let (tx, ty) = (p.at.x >> shift, p.at.y >> shift);
        let at = g.local(&floats(&[p.at]), tx, ty)[0];
        g.tiles.entry((ty, tx)).or_default().place(p.class, &p.name, &p.extra, p.weight, at);
    }
    g
}

pub fn build(osm: &Osm, bounds: Rect) -> Vec<u8> {
    let grids: Vec<Grid> = std::thread::scope(|s| {
        let h: Vec<_> = LEVELS.iter().map(|l| s.spawn(move || level(osm, bounds, l))).collect();
        h.into_iter().map(|h| h.join().expect("tile thread")).collect()
    });
    let shape = |g: &Grid, l: &Spec| build::Grid {
        zoom: l.zoom as u8,
        x0: g.tx.0 as u32,
        y0: g.ty.0 as u32,
        cols: (g.tx.1 - g.tx.0 + 1) as u32,
        rows: (g.ty.1 - g.ty.0 + 1) as u32,
    };
    let shapes: Vec<build::Grid> = grids.iter().zip(&LEVELS).map(|(g, l)| shape(g, l)).collect();
    let head = map_head_len(&shapes);
    let tiles = grids.into_iter().map(|g| g.tiles.into_iter().map(|((y, x), t)| ((x as u32, y as u32), t.finish().expect("memory"))).collect());
    let mut tiles: Vec<BTreeMap<(u32, u32), Vec<u8>>> = tiles.collect();
    // The roads of the overview are chosen as in all other maps.
    for from in 0..shapes.len() - 1 {
        let old = tiles.clone();
        let side = shapes[from + 1].cols.max(shapes[from + 1].rows).min(16);
        improve([shapes[from], shapes[from + 1]], side, (true, from == 0), &mut |l, x, y| old[from + l].get(&(x, y)).cloned(), &mut |l, x, y, t| {
            tiles[from + l].insert((x, y), t);
        });
    }
    let (mut entries, mut body) = (Vec::new(), Vec::new());
    for (mut g, s) in tiles.into_iter().zip(&shapes) {
        let start = body.len();
        for y in 0..s.rows {
            for x in 0..s.cols {
                let t = g.remove(&(s.x0 + x, s.y0 + y)).unwrap_or_default();
                entries.push(((head + body.len()) as u32, t.len() as u32));
                body.extend(t);
            }
        }
        println!("  level {:2}: {:4} x {:<4} tiles, {:6.2} MB", s.zoom, s.cols, s.rows, (body.len() - start) as f64 / 1e6);
    }
    let mut out = map_head(bounds, osm.date / 86_400 * 86_400, &shapes, &entries);
    out.extend(body);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use velo_core::map::{Map, Tile};

    #[test]
    fn a_line_leaving_and_returning_becomes_two() {
        let p = [(0.0, 5.0), (20.0, 5.0), (20.0, 8.0), (0.0, 8.0)];
        let c = clip_line(&p, false, 0.0, 10.0);
        assert_eq!(c, vec![vec![(0.0, 5.0), (10.0, 5.0)], vec![(10.0, 8.0), (0.0, 8.0)]]);
        assert!(clip_line(&p, true, 20.0, 30.0).is_empty());
    }

    #[test]
    fn a_ring_around_the_tile_becomes_the_tile() {
        let c = clip_ring(&[(-50.0, -50.0), (50.0, -50.0), (50.0, 50.0), (-50.0, 50.0)], false, 0.0, 10.0);
        let c = clip_ring(&c, true, 0.0, 10.0);
        assert_eq!(c.len(), 4);
        assert!(c.iter().all(|p| [0.0, 10.0].contains(&p.0) && [0.0, 10.0].contains(&p.1)));
    }

    #[test]
    fn the_unit_can_read_what_we_write() {
        let mut osm = Osm::default();
        for i in 0..100 {
            osm.nodes.insert(i, Pt::from_lat_lon(45.0 + 0.0005 * i as f64, 6.0 + 0.0003 * (i % 7) as f64));
        }
        let w = |a: i64, b: i64| Way { class: Some(Class::Primary), name: "Grande Rue".into(), reference: "D1".into(), nodes: (a..=b).collect(), ..Way::default() };
        osm.ways = vec![w(0, 40), w(40, 99)];
        let at = Pt::from_lat_lon(45.02, 6.001);
        osm.places.push(crate::osm::Place { class: Class::Village, name: "Ville".into(), extra: String::new(), at, weight: 5 });
        let mut b = Rect::EMPTY;
        osm.nodes.values().for_each(|p| b.add(*p));
        let bytes = build(&osm, b);
        let m = Map::open(&bytes).unwrap();
        let l = m.levels[0];
        let mut length = 0.0;
        let mut names = 0;
        for ty in l.ty0..l.ty0 + l.rows {
            for tx in l.tx0..l.tx0 + l.cols {
                let Some(d) = m.tile_bytes(0, tx, ty) else { continue };
                let t = Tile::decode(&d);
                for f in &t.features {
                    names += (t.text(f.name) == Some("Ville")) as i32;
                    if f.class == Class::Primary {
                        assert_eq!((t.text(f.name), t.text(f.reference)), (Some("Grande Rue"), Some("D1")));
                        length += t.ring(f.rings.0).windows(2).map(|w| ((w[1].0 - w[0].0) as f32).hypot((w[1].1 - w[0].1) as f32) * l.unit() as f32).sum::<f32>();
                    }
                }
            }
        }
        assert_eq!(names, 1);
        let want: f32 = (0..99).map(|i| osm.nodes[&i].units_to(osm.nodes[&(i + 1)])).sum();
        // The overlap between tiles adds a little.
        assert!((length / want - 1.0).abs() < 0.05, "{length} {want}");
    }

    #[test]
    fn a_road_in_pieces_is_joined_but_a_fork_is_not() {
        let w = |n: &[i64]| Way { class: Some(Class::Minor), name: "A".into(), nodes: n.to_vec(), ..Way::default() };
        let v = [w(&[3, 4]), w(&[1, 2, 3]), w(&[4, 5])];
        let m = merge(&v.iter().collect::<Vec<_>>());
        assert_eq!(m.len(), 1);
        assert!(m[0].1 == [1, 2, 3, 4, 5] || m[0].1 == [5, 4, 3, 2, 1]);
        let v = [w(&[1, 2]), w(&[2, 3]), w(&[2, 4])];
        assert_eq!(merge(&v.iter().collect::<Vec<_>>()).len(), 3);
    }
}
