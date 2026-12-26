//! Which roads of the map a track goes along, although whoever recorded it was some metres beside them.
//!
//! No single point of it tells: near a junction the next road may be the nearer one, and beside a road there often is a path.
//! But roads hang together, and nobody jumps from one to the other. So all of the track is looked at. Of all chains of
//! connected roads it is the one that stays near to the track and is about as long (a hidden Markov model, as Newson and
//! Krumm have described it). Where nothing fits, the rider was where the map has no road.
use crate::geo::{bearing, closest_on_segment, turn, Pt};
use crate::map::{flag, Class};
use crate::roads::{more, on, part, push, Roads, NONE};
use crate::route::{Cue, Route, Turn};
use alloc::{string::String, vec::Vec};

/// Metres from one place on the track to the next one that is looked at.
const STEP: f32 = 12.0;
/// A road farther from the track is not the one.
const FAR: f32 = 35.0;
/// Receivers, maps and the side of the road one rides on: so far off is nothing, and mostly it is not twice as much.
const NOTHING: f32 = 6.0;
const OFF: f32 = 6.0;
/// The same for the direction, in degrees.
const TURNED: f32 = 20.0;
/// Beside a road there often is a path or a drive. Where both would do it is the road: its turns are right for both. To change
/// from the one to the other costs something, too.
const PATH: f32 = 1.0;
const CHANGE: f32 = 3.0;
/// What it costs that a step on the roads is so many metres longer or shorter than on the track.
const PER_M: f32 = 1.0 / 4.0;
/// What it costs to be on no road, for each step, and to leave the roads or come back to them.
const NOWHERE: f32 = 6.0;
const LEAVE: f32 = 12.0;
/// Against the arrows, for each metre.
const AGAINST: f32 = 0.1;
/// So many roads are kept for each place.
const MOST: usize = 12;
/// A way there and back that is not longer is the wandering of the receiver, or a shop.
const WANDER: f32 = 40.0;

/// Where the rider may have been: how far along which road, what the best chain that leads there costs, and which of the
/// places before it that comes from.
#[derive(Clone, Copy)]
struct Spot {
    edge: u32,
    at: f32,
    cost: f32,
    from: u8,
}

/// A stretch of a road, from so many metres along it to so many. `edge` is `NONE` where there was no road.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Leg {
    pub edge: u32,
    pub from: f32,
    pub to: f32,
    /// Metres along the track at which it begins.
    pub along: f32,
}

/// A junction near a place: the metres to it, against the arrows also those, and how one gets there: over which road, from
/// which one before.
#[derive(Clone, Copy)]
struct Near {
    node: u32,
    metres: f32,
    price: f32,
    edge: u32,
    before: u8,
    done: bool,
}

impl Roads {
    fn is_path(&self, edge: u32) -> bool {
        self.edges[edge as usize].class <= Class::Cycleway
    }
    fn price(&self, edge: u32, metres: f32, onward: bool) -> f32 {
        if !onward && self.edges[edge as usize].flags & flag::ONEWAY != 0 { metres * AGAINST } else { 0.0 }
    }
    /// The junctions that can be reached from a place on a road within so many metres.
    fn around(&self, s: &Spot, limit: f32, out: &mut Vec<Near>) -> Option<()> {
        out.clear();
        let e = &self.edges[s.edge as usize];
        push(out, Near { node: e.a, metres: s.at, price: self.price(s.edge, s.at, false), edge: s.edge, before: u8::MAX, done: s.at > limit })?;
        push(out, Near { node: e.b, metres: e.metres - s.at, price: 0.0, edge: s.edge, before: u8::MAX, done: e.metres - s.at > limit })?;
        loop {
            let next = (0..out.len()).filter(|i| !out[*i].done).min_by(|i, j| out[*i].metres.total_cmp(&out[*j].metres));
            let Some(i) = next else { return Some(()) };
            out[i].done = true;
            let n = out[i];
            for &edge in self.arms(n.node) {
                let x = &self.edges[edge as usize];
                let (node, onward) = if x.a == n.node { (x.b, true) } else { (x.a, false) };
                let (metres, price) = (n.metres + x.metres, n.price + self.price(edge, x.metres, onward));
                if metres > limit || out.len() >= u8::MAX as usize {
                    continue;
                }
                match out.iter().position(|o| o.node == node) {
                    Some(j) if out[j].metres <= metres => {}
                    // The ends of the first road stay in their places.
                    Some(j) if j > 1 => out[j] = Near { node, metres, price, edge, before: i as u8, done: false },
                    _ => push(out, Near { node, metres, price, edge, before: i as u8, done: false })?,
                }
            }
        }
    }
    /// The best way from the place that `near` belongs to on to this one: its metres, its price, and over which junction.
    fn onto(&self, a: &Spot, near: &[Near], b: &Spot) -> Option<(f32, f32, Option<usize>)> {
        let e = &self.edges[b.edge as usize];
        let direct = (a.edge == b.edge).then(|| ((a.at - b.at).abs(), self.price(a.edge, (a.at - b.at).abs(), b.at >= a.at), None));
        let over = near.iter().enumerate().flat_map(|(i, n)| {
            let one = (n.node == e.a).then_some((n.metres + b.at, n.price, Some(i)));
            let other = (n.node == e.b).then(|| (n.metres + e.metres - b.at, n.price + self.price(b.edge, e.metres - b.at, false), Some(i)));
            one.into_iter().chain(other)
        });
        direct.into_iter().chain(over).min_by(|x, y| x.0.total_cmp(&y.0))
    }

    /// The roads along which a part of a track goes, from so many metres along it to so many. `None` if there is no memory.
    pub(crate) fn snap(&self, r: &Route, from: f32, to: f32) -> Option<Vec<Leg>> {
        let k = self.scale();
        let far = FAR / k;
        let mut boxes: Vec<[i32; 4]> = Vec::new();
        more(&mut boxes, self.edges.len())?;
        for e in 0..self.edges.len() as u32 {
            let b = self.line(e).fold([i32::MAX, i32::MIN, i32::MAX, i32::MIN], |b, p| [b[0].min(p.x), b[1].max(p.x), b[2].min(p.y), b[3].max(p.y)]);
            let f = far as i32 + 1;
            boxes.push([b[0] - f, b[1] + f, b[2] - f, b[3] + f]);
        }
        let steps = ((to - from) / STEP) as usize + 1;
        let step = (to - from) / steps as f32;
        // On the roads it can be farther than on the track, which cuts the corners.
        let reach = 2.0 * step;
        // The places of each step one after the other; the first one of each is on no road.
        let mut spots: Vec<Spot> = Vec::new();
        let mut rows: Vec<u32> = Vec::new();
        more(&mut rows, steps + 2)?;
        let (mut near, mut all): (Vec<Near>, Vec<Spot>) = Default::default();
        for i in 0..=steps {
            let d = from + step * i as f32;
            let p = on(r, d);
            let way = bearing(on(r, d - STEP), on(r, d + STEP));
            all.clear();
            for (e, _) in boxes.iter().enumerate().filter(|(_, b)| p.x >= b[0] && p.x <= b[1] && p.y >= b[2] && p.y <= b[3]) {
                self.beside(e as u32, p, way, &mut all)?;
            }
            all.sort_unstable_by(|a, b| a.cost.total_cmp(&b.cost));
            all.truncate(MOST);
            let before = rows.last().map(|a| *a as usize..spots.len());
            push(&mut rows, spots.len() as u32)?;
            let first = spots.len();
            push(&mut spots, Spot { edge: NONE, at: 0.0, cost: NOWHERE, from: 0 })?;
            for s in &all {
                push(&mut spots, *s)?;
            }
            let Some(before) = before else { continue };
            let best: Vec<(f32, u8)> = {
                let mut v = Vec::new();
                more(&mut v, spots.len() - first)?;
                v.resize(spots.len() - first, (f32::MAX, 0));
                v
            };
            let mut best = best;
            for (j, a) in spots[before].iter().enumerate() {
                if a.edge != NONE {
                    self.around(a, reach, &mut near)?;
                }
                for (b, c) in spots[first..].iter().zip(&mut best) {
                    let cost = match (a.edge, b.edge) {
                        (NONE, NONE) => 0.0,
                        (NONE, _) | (_, NONE) => LEAVE,
                        _ => match self.onto(a, &near, b) {
                            Some((m, price, _)) => (m - step).abs() * PER_M + price + if self.is_path(a.edge) != self.is_path(b.edge) { CHANGE } else { 0.0 },
                            None => continue,
                        },
                    };
                    if a.cost + cost < c.0 {
                        *c = (a.cost + cost, j as u8);
                    }
                }
            }
            for (s, b) in spots[first..].iter_mut().zip(&best) {
                (s.cost, s.from) = (s.cost + b.0, b.1);
            }
        }
        // Back along the cheapest chain.
        let mut chain: Vec<Spot> = Vec::new();
        more(&mut chain, steps + 1)?;
        let last = rows[steps] as usize;
        let mut at = (last..spots.len()).min_by(|a, b| spots[*a].cost.total_cmp(&spots[*b].cost))?;
        for i in (0..=steps).rev() {
            chain.push(spots[at]);
            if i > 0 {
                at = rows[i - 1] as usize + spots[at].from as usize;
            }
        }
        chain.reverse();
        drop((spots, rows, boxes));
        let mut legs: Vec<Leg> = Vec::new();
        for (i, w) in chain.windows(2).enumerate() {
            let along = from + step * i as f32;
            let (a, b) = (&w[0], &w[1]);
            if a.edge == NONE || b.edge == NONE {
                push(&mut legs, Leg { edge: NONE, from: 0.0, to: 0.0, along })?;
                continue;
            }
            self.around(a, reach, &mut near)?;
            let Some((metres, _, over)) = self.onto(a, &near, b) else { continue };
            let Some(over) = over else {
                push(&mut legs, Leg { edge: a.edge, from: a.at, to: b.at, along })?;
                continue;
            };
            // From the last junction back to the first one.
            let n = &near[over];
            let e = &self.edges[b.edge as usize];
            let along_at = |m: f32| along + step * (m / metres.max(0.01)).min(1.0);
            let end = if e.a == n.node && n.metres + b.at <= metres + 0.01 { 0.0 } else { e.metres };
            let start = legs.len();
            push(&mut legs, Leg { edge: b.edge, from: end, to: b.at, along: along_at(n.metres) })?;
            let mut j = over;
            while near[j].before != u8::MAX {
                let n = near[j];
                let x = &self.edges[n.edge as usize];
                let b = near[n.before as usize];
                let (from, to) = if x.a == b.node && x.b == n.node { (0.0, x.metres) } else { (x.metres, 0.0) };
                push(&mut legs, Leg { edge: n.edge, from, to, along: along_at(b.metres) })?;
                j = n.before as usize;
            }
            let to = if j == 0 { 0.0 } else { self.edges[a.edge as usize].metres };
            push(&mut legs, Leg { edge: a.edge, from: a.at, to, along })?;
            legs[start..].reverse();
        }
        Some(glued(glued(legs, 0.0), WANDER))
    }

    /// What the rider has to be told on a part of a track, from so many metres along it to so many, and how far along that is.
    /// The corners are those of the roads: the track only comes near to them, and cuts them.
    pub(crate) fn told(&self, r: &Route, from: f32, to: f32) -> Option<Vec<(f32, Cue)>> {
        let legs = self.snap(r, from, to)?;
        let mut out = Vec::new();
        for legs in legs.split(|l| l.edge == NONE).filter(|p| p.len() > 1) {
            let mut pts: Vec<Pt> = Vec::new();
            // Where each road begins on that line.
            let mut begins: Vec<usize> = Vec::new();
            for l in legs {
                let line: Vec<Pt> = self.line(l.edge).collect();
                let mut p = part(&line, l.from.min(l.to), l.from.max(l.to).min(self.edges[l.edge as usize].metres), self.scale());
                if l.to < l.from {
                    p.reverse();
                }
                push(&mut begins, pts.len().saturating_sub(1))?;
                more(&mut pts, p.len())?;
                let same = pts.last() == p.first();
                pts.extend(p.into_iter().skip(same as usize));
            }
            let way = Route::new(String::new(), pts, Vec::new(), Vec::new());
            for (w, &i) in legs.windows(2).zip(&begins[1..]) {
                let (a, b) = (&w[0], &w[1]);
                let e = &self.edges[a.edge as usize];
                let n = if a.to < e.metres / 2.0 { e.a } else { e.b };
                let point = nearest_to(r, way.pts[i], b.along);
                if a.edge == b.edge {
                    push(&mut out, (b.along, Cue { point, turn: Turn::UTurn, exit: 0, road: String::new() }))?;
                } else if self.arms(n).len() > 2 && i > 0 && i + 1 < way.pts.len() {
                    if let Some(c) = self.cue_at(n, &way, i, true, Some((a.edge, b.edge))) {
                        push(&mut out, (b.along, Cue { point, ..c }))?;
                    }
                }
            }
        }
        Some(out)
    }

    /// The places on a road that are near to one of the track: where it is nearest, each time it comes by.
    fn beside(&self, e: u32, p: Pt, way: f32, out: &mut Vec<Spot>) -> Option<()> {
        let k = self.scale();
        let x = &self.edges[e as usize];
        let (path, slack) = if self.is_path(e) { (PATH, 0.0) } else { (0.0, NOTHING) };
        let (mut m, mut last, mut best): (f32, Option<Pt>, Option<Spot>) = (0.0, None, None);
        for q in self.line(e) {
            let Some(l) = last.replace(q) else { continue };
            let long = l.units_to(q) * k;
            let (t, d) = closest_on_segment(p, l, q);
            let (d, at) = (d * k, (m + long * t).min(x.metres));
            m += long;
            if d > FAR {
                continue;
            }
            let across = turn(way, bearing(l, q)).abs();
            let across = across.min(180.0 - across) / TURNED;
            let off = (d - slack).max(0.0) / OFF;
            let s = Spot { edge: e, at, cost: (off * off + across * across) / 2.0 + path, from: 0 };
            match &mut best {
                Some(b) if at - b.at > FAR => push(out, core::mem::replace(b, s))?,
                Some(b) if b.cost <= s.cost => {}
                b => *b = Some(s),
            }
        }
        if let Some(b) = best {
            push(out, b)?;
        }
        Some(())
    }
}

/// Joins pieces of the same road. A few metres there and back are cancelled: a longer way back is somebody who turned round.
fn glued(legs: Vec<Leg>, wander: f32) -> Vec<Leg> {
    let mut out: Vec<Leg> = legs;
    let mut n = 0;
    for i in 0..out.len() {
        let l = out[i];
        if n > 0 {
            let o = &mut out[n - 1];
            if o.edge == l.edge && (l.edge == NONE || (o.to - l.from).abs() < 0.5) {
                let (was, is) = (o.to - o.from, l.to - l.from);
                if l.edge == NONE || was * is >= 0.0 || is.abs() < wander || was.abs() < wander {
                    o.to = l.to;
                    // Nothing is left of a way there and back.
                    if wander > 0.0 && l.edge != NONE && (o.to - o.from).abs() < 0.05 {
                        n -= 1;
                    }
                    continue;
                }
            }
        }
        if l.edge == NONE || (l.to - l.from).abs() >= 0.05 {
            out[n] = l;
            n += 1;
        }
    }
    out.truncate(n);
    out
}

/// The point of a track that is nearest to a place about so many metres along it.
fn nearest_to(r: &Route, p: Pt, along: f32) -> u32 {
    let (a, b) = (r.dist.partition_point(|d| *d < along - 30.0), r.dist.partition_point(|d| *d <= along + 30.0));
    let near = (a..b).min_by(|i, j| r.pts[*i].units_to(p).total_cmp(&r.pts[*j].units_to(p)));
    // Between two that are far apart it is the nearer one.
    let i = near.unwrap_or_else(|| if a > 0 && along - r.dist[a - 1] < r.dist[a.min(r.pts.len() - 1)] - along { a - 1 } else { a });
    // Nobody turns at the very start or end of a route.
    i.clamp(1, r.pts.len().max(3) - 2) as u32
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geo::sin_cos_deg;
    use crate::map::{Atlas, Map};
    use crate::roads::cues;
    use crate::roads::tests::{at, town, Road};
    use alloc::vec;

    /// A line as a receiver records it, a place every so many metres: for a while it is off to one side, then to another one.
    fn recorded(line: &[(i32, i32)], off: f32, each: f32, seed: u32) -> Route {
        let exact = Route::new("".into(), line.iter().map(|p| at(p.0, p.1)).collect(), vec![], vec![]);
        let k = exact.pts[0].metres_per_unit();
        let wave = |d: f32, n: u32| {
            let turned = |long: f32, n: u32| sin_cos_deg(d / long * 360.0 + (seed * 97 + n * 131) as f32).0;
            (turned(410.0, n) * 0.7 + turned(90.0, n + 1) * 0.3) * off / k
        };
        let mut pts = vec![];
        let mut d = 0.0;
        while d < exact.length() {
            let p = on(&exact, d);
            pts.push(Pt::new(p.x + wave(d, 1) as i32, p.y + wave(d, 5) as i32));
            d += each;
        }
        Route::new("".into(), pts, vec![], vec![])
    }
    /// The turns of a track, and how many metres along it they are.
    fn told(roads: &[Road], r: &Route) -> Vec<(Turn, String, i32)> {
        let m = town(roads);
        let c = cues(&Atlas::new(vec![Map::open(&m).unwrap()]), r, || usize::MAX).unwrap();
        assert!(matches!(c.last(), Some(c) if c.turn == Turn::Arrive) && c.windows(2).all(|w| w[0].point <= w[1].point), "{c:?}");
        c[..c.len() - 1].iter().map(|c| (c.turn, c.road.clone(), r.dist[c.point as usize] as i32)).collect()
    }
    fn kinds(t: &[(Turn, String, i32)]) -> Vec<(Turn, &str)> {
        t.iter().map(|t| (t.0, t.1.as_str())).collect()
    }
    /// Streets with names, 125 metres from one to the next.
    fn blocks() -> Vec<(Class, u8, &'static str, Vec<(i32, i32)>)> {
        let mut v = vec![];
        for (i, (a, b)) in [("A", "One"), ("B", "Two"), ("C", "Three"), ("D", "Four"), ("E", "Five"), ("F", "Six")].into_iter().enumerate() {
            let k = 600 + 300 * i as i32;
            for (name, line) in [(a, vec![(300, k), (2400, k)]), (b, vec![(k, 300), (k, 2400)])] {
                v.push((Class::Minor, 0, "", line.clone()));
                v.push((Class::Minor, flag::LABEL, name, line));
            }
        }
        v
    }

    #[test]
    fn a_shaky_track_gets_the_turns_of_the_streets() {
        let v = blocks();
        let streets: Vec<Road> = v.iter().map(|r| (r.0, r.1, r.2, &r.3[..])).collect();
        let line = [(400, 600), (900, 600), (900, 1200), (1800, 1200), (1800, 900), (2100, 900), (2100, 2300)];
        let want = [(Turn::Right, "Two"), (Turn::Left, "C"), (Turn::Left, "Five"), (Turn::Right, "B"), (Turn::Right, "Six")];
        for seed in 0..12 {
            for (off, each) in [(0.0, 8.0), (4.0, 5.0), (8.0, 8.0), (12.0, 6.0), (6.0, 40.0)] {
                let r = recorded(&line, off, each, seed);
                let t = told(&streets, &r);
                assert_eq!(kinds(&t), want, "{off} m off, every {each} m, seed {seed}");
                // And where they are: at the corners.
                for (c, d) in t.iter().zip([207, 456, 830, 954, 1079]) {
                    assert!((c.2 - d).abs() < 25 + each as i32 / 2 + d / 12, "{:?}, {d}", c);
                }
            }
        }
    }

    #[test]
    fn the_path_beside_a_road_is_not_the_road() {
        // Eight metres beside it all the way, and joined with it at each crossing.
        let roads: [Road; 7] = [
            (Class::Tertiary, 0, "", &[(100, 2000), (3000, 2000), (7000, 2000)]),
            (Class::Tertiary, flag::LABEL, "Main", &[(100, 2000), (7000, 2000)]),
            (Class::Cycleway, 0, "", &[(100, 2020), (3000, 2020), (7000, 2020)]),
            (Class::Minor, 0, "", &[(1500, 1000), (1500, 2000), (1500, 2020), (1500, 3000)]),
            (Class::Minor, 0, "", &[(3000, 1000), (3000, 2000), (3000, 2020), (3000, 3000)]),
            (Class::Minor, 0, "", &[(5000, 1000), (5000, 2000), (5000, 2020), (5000, 3000)]),
            (Class::Minor, flag::LABEL, "Cross", &[(5000, 1000), (5000, 3000)]),
        ];
        for seed in 0..12 {
            // On the road, on the path, and in between.
            for y in [2000, 2010, 2020] {
                let t = told(&roads, &recorded(&[(300, y), (5000, y), (5000, 1100)], 5.0, 7.0, seed));
                assert_eq!(kinds(&t), [(Turn::Left, "Cross")], "at {y}, seed {seed}");
            }
        }
    }

    #[test]
    fn a_path_that_goes_straight_on_is_no_fork_of_the_road() {
        // The road bends a little to the right, and the path does not.
        let roads: [Road; 4] = [
            (Class::Tertiary, 0, "", &[(100, 2000), (3000, 2000), (6500, 3000)]),
            (Class::Tertiary, flag::LABEL, "Main", &[(100, 2000), (3000, 2000), (6500, 3000)]),
            (Class::Cycleway, 0, "", &[(3000, 2000), (6500, 2000)]),
            (Class::Cycleway, flag::LABEL, "Greenway", &[(3000, 2000), (6500, 2000)]),
        ];
        assert_eq!(kinds(&told(&roads, &recorded(&[(300, 2000), (3000, 2000), (6000, 2857)], 0.0, 8.0, 0))), []);
        // If that is a road as well, it is one.
        let two: Vec<Road> = roads.iter().map(|r| (Class::Tertiary, r.1, r.2, r.3)).collect();
        assert_eq!(kinds(&told(&two, &recorded(&[(300, 2000), (3000, 2000), (6000, 2857)], 0.0, 8.0, 0))), [(Turn::SlightRight, "Main")]);
        // Whoever leaves the road for the path has to know.
        let off: [Road; 3] = [
            (Class::Tertiary, 0, "", &[(100, 2000), (3000, 2000), (6500, 2000)]),
            (Class::Cycleway, 0, "", &[(3000, 2000), (6500, 3000)]),
            (Class::Cycleway, flag::LABEL, "Greenway", &[(3000, 2000), (6500, 3000)]),
        ];
        assert_eq!(kinds(&told(&off, &recorded(&[(300, 2000), (3000, 2000), (6000, 2857)], 0.0, 8.0, 0))), [(Turn::SlightRight, "Greenway")]);
    }

    #[test]
    fn of_two_carriageways_it_is_the_one_with_the_right_direction() {
        let roads: [Road; 5] = [
            (Class::Primary, flag::ONEWAY, "", &[(100, 2000), (3000, 2000), (7000, 2000)]),
            (Class::Primary, flag::ONEWAY, "", &[(7000, 1970), (3000, 1970), (100, 1970)]),
            (Class::Primary, flag::LABEL, "Main", &[(100, 1985), (7000, 1985)]),
            (Class::Minor, 0, "", &[(3000, 1000), (3000, 1970), (3000, 2000), (3000, 3000)]),
            (Class::Minor, flag::LABEL, "Side", &[(3000, 1000), (3000, 3000)]),
        ];
        for seed in 0..12 {
            // Even right on the other one there is no turning round, and the turn off it is one turn.
            for y in [2000, 1985, 1970] {
                assert_eq!(kinds(&told(&roads, &recorded(&[(300, y), (6500, y)], 5.0, 7.0, seed))), [], "at {y}, seed {seed}");
                let t = told(&roads, &recorded(&[(300, y), (3000, y), (3000, 1100)], 5.0, 7.0, seed));
                assert_eq!(kinds(&t), [(Turn::Left, "Side")], "at {y}, seed {seed}");
            }
        }
    }

    #[test]
    fn who_turns_round_is_told_so_and_who_stops_at_a_shop_is_not() {
        let v = blocks();
        let streets: Vec<Road> = v.iter().map(|r| (r.0, r.1, r.2, &r.3[..])).collect();
        for seed in 0..12 {
            let t = told(&streets, &recorded(&[(400, 600), (1650, 600), (400, 600)], 4.0, 6.0, seed));
            assert_eq!(kinds(&t), [(Turn::UTurn, "")], "seed {seed}");
            assert!((t[0].2 - 518).abs() < 40, "{t:?}");
            // Twelve metres into a side street and back again.
            let t = told(&streets, &recorded(&[(400, 600), (1200, 600), (1200, 630), (1200, 600), (2300, 600)], 3.0, 6.0, seed));
            assert_eq!(kinds(&t), [], "seed {seed}");
        }
    }

    #[test]
    fn where_the_map_has_no_road_there_is_nothing_to_tell_and_then_it_goes_on() {
        let v = blocks();
        let streets: Vec<Road> = v.iter().map(|r| (r.0, r.1, r.2, &r.3[..])).collect();
        for seed in 0..12 {
            // Out of the streets across a field of half a kilometre, with a bend in it, and in again somewhere else.
            let line = [(400, 600), (1200, 600), (1200, 2400), (1200, 3000), (2100, 3000), (2100, 2400), (2100, 1500), (300, 1500)];
            let t = told(&streets, &recorded(&line, 4.0, 6.0, seed));
            assert_eq!(kinds(&t), [(Turn::Right, "Three"), (Turn::Left, "D")], "seed {seed}");
        }
    }

    #[test]
    fn each_of_many_rounds_has_the_same_turns() {
        // Twelve kilometres in one town: more than is looked at together.
        let v = blocks();
        let streets: Vec<Road> = v.iter().map(|r| (r.0, r.1, r.2, &r.3[..])).collect();
        let round = [(1000, 600), (2100, 600), (2100, 2100), (600, 2100), (600, 600)];
        for seed in 0..3 {
            let line: Vec<(i32, i32)> = (0..16).flat_map(|_| round).chain([(1000, 600)]).collect();
            let r = recorded(&line, 5.0, 8.0, seed);
            assert!(r.length() > 1.4 * 8000.0);
            let one = [(Turn::Right, "Six"), (Turn::Right, "F"), (Turn::Right, "One"), (Turn::Right, "A")];
            assert_eq!(kinds(&told(&streets, &r)), one.repeat(16), "seed {seed}");
        }
    }

    #[test]
    fn a_track_of_a_few_points_has_its_turns_at_them() {
        let v = blocks();
        let streets: Vec<Road> = v.iter().map(|r| (r.0, r.1, r.2, &r.3[..])).collect();
        // As somebody draws it: a point at each corner and nowhere else.
        let r = Route::new("".into(), [(400, 600), (1200, 600), (1200, 1500), (2300, 1500)].iter().map(|p| at(p.0, p.1)).collect(), vec![], vec![]);
        let m = town(&streets);
        let c = cues(&Atlas::new(vec![Map::open(&m).unwrap()]), &r, || usize::MAX).unwrap();
        assert_eq!(c.iter().map(|c| (c.point, c.turn, c.road.as_str())).collect::<Vec<_>>(), [(1, Turn::Right, "Three"), (2, Turn::Left, "D"), (3, Turn::Arrive, "")]);
    }

    /// How many turns such a line has, each time a little different.
    fn counts(roads: &[Road], line: &[(i32, i32)], off: f32) -> Vec<usize> {
        (0..12).map(|seed| told(roads, &recorded(line, off, 7.0, seed)).len()).collect()
    }

    #[test]
    fn what_runs_beside_the_road_forks_for_itself() {
        for (class, y, rides, turns) in [
            // Twelve metres beside it there is a path or a drive: on the road, on the other one and in between it is the road.
            (Class::Cycleway, 2030, &[2000, 2010, 2024, 2030][..], 0),
            (Class::Service, 2030, &[2000, 2010, 2024, 2030], 0),
            // Twice as far away it is not.
            (Class::Cycleway, 2060, &[2060], 1),
        ] {
            let (before, after, other) = ([(100, y), (3000, y)], [(3000, y), (3060, y - 11), (3120, y), (7000, y)], [(3000, y), (3060, y + 11), (3300, y + 370)]);
            let roads: [Road; 4] = [(Class::Tertiary, 0, "", &[(100, 2000), (7000, 2000)]), (class, 0, "", &before), (class, 0, "", &after), (class, 0, "", &other)];
            for &at in rides {
                assert_eq!(counts(&roads, &[(300, at), (6500, at)], 3.0), [turns; 12], "{class:?} at {y}, ridden at {at}");
            }
        }
    }

    #[test]
    fn drifting_over_to_the_path_for_a_moment_is_no_change_to_it() {
        // Side streets join the road with the path beside it.
        let across = [1500, 3000, 3200, 3400, 3600, 5000].map(|x| [(x, 1000), (x, 2000), (x, 2040), (x, 3000)]);
        let [road, path] = [2000, 2040].map(|y| [100, 1500, 3000, 3200, 3400, 3600, 5000, 7000].map(|x| (x, y)));
        let mut roads: Vec<Road> = vec![(Class::Tertiary, 0, "", &road), (Class::Cycleway, 0, "", &path)];
        roads.extend(across.iter().map(|l| (Class::Minor, 0, "", &l[..])));
        let drift = |long: i32| [(300, 2000), (3000, 2000), (3060, 2050), (3060 + long, 2050), (3120 + long, 2000), (6500, 2000)];
        assert_eq!(counts(&roads, &drift(200), 2.0), [0; 12]);
        // Whoever stays there for a quarter of a kilometre has changed to it, and back again.
        assert!(counts(&roads, &drift(600), 2.0).iter().all(|n| *n >= 2));
    }

    #[test]
    fn nobody_rides_against_the_arrows_where_another_road_will_do() {
        // A road leaves only the other carriageway, at an angle that has to be told.
        let roads: [Road; 4] = [
            (Class::Primary, flag::ONEWAY, "", &[(100, 2000), (7000, 2000)]),
            (Class::Primary, flag::ONEWAY, "", &[(7000, 1970), (3120, 1970), (3060, 1981), (3000, 1970)]),
            (Class::Primary, flag::ONEWAY, "", &[(3000, 1970), (100, 1970)]),
            (Class::Primary, 0, "", &[(3000, 1970), (3060, 1959), (3300, 1600)]),
        ];
        for y in [2000, 1985, 1980, 1970] {
            assert_eq!(counts(&roads, &[(300, y), (6500, y)], 3.0), [0; 12], "at {y}");
        }
        // Without the right one it can only have been the wrong one.
        assert_eq!(counts(&roads[1..], &[(300, 1970), (6500, 1970)], 3.0), [1; 12]);
    }

    #[test]
    fn a_line_between_two_streets_is_on_neither_of_them() {
        let roads: [Road; 3] = [
            (Class::Minor, 0, "", &[(100, 2000), (3000, 2000), (3000, 2160), (6500, 2160)]),
            (Class::Minor, 0, "", &[(3000, 1000), (3000, 2000)]),
            (Class::Minor, 0, "", &[(3000, 2160), (3000, 3000)]),
        ];
        // Some thirty metres from both.
        for y in [2070, 2080, 2090] {
            assert_eq!(counts(&roads, &[(300, y), (6300, y)], 2.0), [0; 12], "at {y}");
        }
        assert_eq!(counts(&roads, &[(300, 2000), (3000, 2000), (3000, 2160), (6300, 2160)], 2.0), [2; 12]);
    }

    #[test]
    fn the_other_side_of_a_hairpin_is_far_away() {
        // Twelve metres apart, and the receiver is off by nearly as much.
        let bend = [(100, 2000), (2000, 2000), (4000, 2000), (4015, 2015), (4000, 2030), (100, 2030)];
        let roads: [Road; 2] = [(Class::Minor, 0, "", &bend), (Class::Minor, 0, "", &[(2000, 2000), (2000, 1000)])];
        for seed in 0..12 {
            let r = recorded(&[(500, 2030), (4000, 2030), (4015, 2015), (4000, 2000), (2000, 2000), (2000, 1200)], 9.0, 6.0, seed);
            let t = told(&roads, &r);
            assert_eq!(kinds(&t), [(Turn::Right, "")], "seed {seed}");
            let near = r.pts.iter().map(|p| p.units_to(at(2000, 2000))).fold(f32::MAX, f32::min) * at(0, 0).metres_per_unit();
            assert!(near < 15.0 && (r.length() - t[0].2 as f32 - 332.0).abs() < 40.0, "seed {seed}: {t:?} of {}", r.length());
        }
    }

    #[test]
    fn a_corner_that_is_cut_is_one_however_short_the_pieces_of_road_are() {
        // Every seven metres a path leaves one of the two streets.
        let (x, y) = ([1, 2, 3, 4, 5, 6, 7].map(|i| 3000 - 16 * i), [1, 2, 3, 4, 5, 6, 7].map(|i| 2000 + 16 * i));
        let a: Vec<(i32, i32)> = [100].into_iter().chain(x.into_iter().rev()).chain([3000, 6000]).map(|x| (x, 2000)).collect();
        let b: Vec<(i32, i32)> = [1000, 2000].into_iter().chain(y).chain([3900]).map(|y| (3000, y)).collect();
        let paths: Vec<[(i32, i32); 2]> = x.map(|x| [(x, 2000), (x, 1800)]).into_iter().chain(y.map(|y| [(3000, y), (3200, y)])).collect();
        let mut roads: Vec<Road> = vec![(Class::Minor, 0, "", &a), (Class::Minor, 0, "", &b)];
        roads.extend(paths.iter().map(|p| (Class::Path, 0, "", &p[..])));
        for cut in [20, 40, 60, 80] {
            assert_eq!(counts(&roads, &[(300, 2000), (3000 - cut, 2000), (3000, 2000 + cut), (3000, 3600)], 3.0), [1; 12], "cut by {cut}");
        }
    }

    #[test]
    fn a_corner_with_a_drive_beside_it_is_told_once() {
        // Both junctions are part of the same bend, eight metres apart. The points of the track are farther apart than that.
        let roads: [Road; 3] = [
            (Class::Minor, 0, "", &[(100, 2000), (2980, 2000), (3000, 2000), (6000, 2000)]),
            (Class::Minor, 0, "", &[(3000, 1000), (3000, 2000), (3000, 3900)]),
            (Class::Minor, 0, "", &[(2980, 2000), (2980, 1800)]),
        ];
        for each in [8.0, 15.0, 20.0, 30.0] {
            for seed in 0..12 {
                let t = told(&roads, &recorded(&[(300, 2000), (3000, 2000), (3000, 3600)], 2.0, each, seed));
                assert_eq!(kinds(&t), [(Turn::Right, "")], "every {each} m, seed {seed}");
            }
        }
    }

    #[test]
    fn a_turn_lies_between_the_ends_of_the_track_and_at_the_nearer_point() {
        let v = blocks();
        let streets: Vec<Road> = v.iter().map(|r| (r.0, r.1, r.2, &r.3[..])).collect();
        let fork: [Road; 2] = [(Class::Minor, 0, "", &[(100, 2000), (3000, 2000), (7000, 2000)]), (Class::Minor, 0, "", &[(3000, 2000), (7000, 3865)])];
        for (roads, line, turn, point) in [
            // The corner is nearest to where the track begins, or to where it ends.
            (&streets[..], &[(520, 600), (600, 700), (600, 1000)][..], Turn::Right, 1),
            (&streets[..], &[(600, 1000), (600, 700), (520, 600)][..], Turn::Left, 1),
            // Few points, and none of them near the fork: forty metres before it and sixty after, and the other way round.
            (&fork[..], &[(300, 2000), (2904, 2000), (3131, 2061), (6000, 3399)][..], Turn::SlightRight, 1),
            (&fork[..], &[(300, 2000), (2855, 2000), (3087, 2041), (6000, 3399)][..], Turn::SlightRight, 2),
        ] {
            let m = town(roads);
            let r = Route::new("".into(), line.iter().map(|p| at(p.0, p.1)).collect(), vec![], vec![]);
            let c = cues(&Atlas::new(vec![Map::open(&m).unwrap()]), &r, || usize::MAX).unwrap();
            assert_eq!(c.iter().map(|c| (c.turn, c.point as usize)).collect::<Vec<_>>(), [(turn, point), (Turn::Arrive, line.len() - 1)], "{line:?}");
        }
    }

    #[test]
    fn two_turns_where_one_part_ends_and_the_next_begins_stay_two() {
        // Once around a ring of eight kilometres, off it and soon off that road as well.
        let roads: [Road; 4] = [
            (Class::Minor, 0, "", &[(2000, 500), (7500, 500), (7500, 3500), (500, 3500), (500, 500), (2000, 500)]),
            (Class::Minor, 0, "", &[(2000, 500), (2000, 620)]),
            (Class::Minor, 0, "", &[(2000, 620), (2000, 1500)]),
            (Class::Minor, 0, "", &[(2000, 620), (2300, 1200)]),
        ];
        let mut seen = vec![];
        for from in (2700..3500).step_by(50) {
            let line = [(from, 500), (7500, 500), (7500, 3500), (500, 3500), (500, 500), (2000, 500), (2000, 620), (2300, 1200)];
            let t = told(&roads, &recorded(&line, 0.0, 8.0, 0));
            assert_eq!(kinds(&t), [(Turn::Right, ""), (Turn::SlightLeft, "")], "from {from}");
            seen.push(t[0].2);
        }
        // The part that is looked at twice is among them.
        assert!(seen.iter().any(|d| (7760..7830).contains(d)), "{seen:?}");
    }
}
