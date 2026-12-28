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
mod tests;
