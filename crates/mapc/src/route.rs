//! GPX to route: snaps the track to the OpenStreetMap road network and works out the turn cues.
//!
//! Snapping looks at the whole track at once (a hidden Markov model): each point may belong to any road
//! nearby, and the chosen chain of roads is the one that is both close to the track and connected.
//! A cue is given where the rider has to decide something, not wherever the road bends.
use crate::osm::{Osm, Way};
use std::cmp::Ordering;
use std::collections::{BinaryHeap, HashMap};
use velo_core::build::simplify;
use velo_core::geo::{bearing, closest_on_segment, turn, Pt};
use velo_core::map::Class;
use velo_core::route::{Cue, Route, Turn};

pub struct Track {
    pub name: String,
    pub pts: Vec<Pt>,
    /// Metres; as long as `pts`, or empty.
    pub ele: Vec<f32>,
}

pub fn read_gpx(text: &str) -> Result<Track, String> {
    let doc = roxmltree::Document::parse(text).map_err(|e| format!("not a GPX file: {e}"))?;
    let named = |tag: &'static str| doc.descendants().filter(move |n| n.has_tag_name_any(tag));
    let mut pts: Vec<roxmltree::Node> = named("trkpt").collect();
    if pts.len() < 2 {
        pts = named("rtept").collect();
    }
    let mut out = Track { name: String::new(), pts: vec![], ele: vec![] };
    for n in pts {
        let num = |a: &str| n.attribute(a).and_then(|v| v.trim().parse::<f64>().ok());
        let (Some(lat), Some(lon)) = (num("lat"), num("lon")) else { continue };
        let p = Pt::from_lat_lon(lat, lon);
        if out.pts.last() == Some(&p) {
            continue;
        }
        out.pts.push(p);
        if let Some(e) = n.children().find(|c| c.has_tag_name_any("ele")).and_then(|e| e.text()).and_then(|t| t.trim().parse().ok()) {
            out.ele.push(e);
        }
    }
    if out.pts.len() < 2 {
        return Err("the GPX file has no track or route points".into());
    }
    if out.ele.len() != out.pts.len() {
        out.ele.clear();
    }
    let name = ["trk", "rte", "metadata"].iter().find_map(|t| {
        named(t).next()?.children().find(|c| c.has_tag_name_any("name"))?.text().map(|s| s.trim().to_string())
    });
    out.name = name.filter(|n| !n.is_empty()).unwrap_or_else(|| "Route".into());
    Ok(out)
}

/// GPX files disagree about namespaces, so only the local name counts.
trait AnyNs {
    fn has_tag_name_any(&self, n: &str) -> bool;
}
impl AnyNs for roxmltree::Node<'_, '_> {
    fn has_tag_name_any(&self, n: &str) -> bool {
        self.is_element() && self.tag_name().name() == n
    }
}

/// A stretch of road between two junctions.
struct Edge {
    a: i64,
    b: i64,
    pts: Vec<Pt>,
    /// Metres from `a` to each point.
    at: Vec<f32>,
    way: usize,
}
impl Edge {
    fn len(&self) -> f32 {
        self.at[self.at.len() - 1]
    }
    fn point(&self, m: f32) -> Pt {
        let i = self.at.partition_point(|&x| x <= m).clamp(1, self.at.len() - 1);
        let span = self.at[i] - self.at[i - 1];
        self.pts[i - 1].lerp(self.pts[i], if span > 0.0 { ((m - self.at[i - 1]) / span).clamp(0.0, 1.0) } else { 0.0 })
    }
    /// The geometry from `from` to `to` metres, in that direction.
    fn part(&self, from: f32, to: f32, out: &mut Vec<Pt>) {
        out.push(self.point(from));
        let inner = |i: &usize| self.at[*i] > from.min(to) && self.at[*i] < from.max(to);
        if from <= to {
            out.extend((0..self.at.len()).filter(inner).map(|i| self.pts[i]));
        } else {
            out.extend((0..self.at.len()).rev().filter(inner).map(|i| self.pts[i]));
        }
        out.push(self.point(to));
    }
}

struct Graph<'a> {
    ways: &'a [Way],
    edges: Vec<Edge>,
    /// Edges that end at each junction.
    at: HashMap<i64, Vec<usize>>,
    cells: HashMap<(i32, i32), Vec<usize>>,
    mpu: f32,
}
const CELL_BITS: i32 = 11; // about 54 m at 45 degrees

impl<'a> Graph<'a> {
    fn new(osm: &'a Osm) -> Self {
        let road = |w: &&Way| w.class.is_some_and(|c| c.is_road());
        let mut uses: HashMap<i64, u32> = HashMap::new();
        for w in osm.ways.iter().filter(road) {
            for (i, n) in w.nodes.iter().enumerate() {
                // An end counts twice: every end of a way is a place where edges stop.
                *uses.entry(*n).or_default() += if i == 0 || i + 1 == w.nodes.len() { 2 } else { 1 };
            }
        }
        let mpu = osm.nodes.values().next().map_or(0.026, |p| p.metres_per_unit());
        let mut g = Graph { ways: &osm.ways, edges: vec![], at: HashMap::new(), cells: HashMap::new(), mpu };
        for (wi, w) in osm.ways.iter().enumerate().filter(|w| road(&w.1)) {
            let mut start: Option<i64> = None;
            let mut pts = vec![];
            for n in &w.nodes {
                let Some(p) = osm.nodes.get(n) else {
                    // The way leaves the area; what is inside so far still ends somewhere.
                    pts.clear();
                    start = None;
                    continue;
                };
                pts.push(*p);
                match start {
                    None => start = Some(*n),
                    Some(a) if uses[n] > 1 => {
                        g.add(a, *n, std::mem::replace(&mut pts, vec![*p]), wi);
                        start = Some(*n);
                    }
                    _ => {}
                }
            }
        }
        g
    }
    fn add(&mut self, a: i64, b: i64, pts: Vec<Pt>, way: usize) {
        let mut at = vec![0.0];
        for s in pts.windows(2) {
            at.push(at[at.len() - 1] + s[0].units_to(s[1]) * self.mpu);
        }
        let i = self.edges.len();
        for s in pts.windows(2) {
            for cx in s[0].x.min(s[1].x) >> CELL_BITS..=s[0].x.max(s[1].x) >> CELL_BITS {
                for cy in s[0].y.min(s[1].y) >> CELL_BITS..=s[0].y.max(s[1].y) >> CELL_BITS {
                    let c = self.cells.entry((cx, cy)).or_default();
                    if c.last() != Some(&i) {
                        c.push(i);
                    }
                }
            }
        }
        self.at.entry(a).or_default().push(i);
        if a != b {
            self.at.entry(b).or_default().push(i);
        }
        self.edges.push(Edge { a, b, pts, at, way });
    }

    /// The nearest point on each edge within `reach` metres: (edge, metres along it, metres away).
    fn near(&self, p: Pt, reach: f32) -> Vec<(usize, f32, f32)> {
        let mut ids: Vec<usize> = Vec::new();
        for dx in -1..=1 {
            for dy in -1..=1 {
                ids.extend(self.cells.get(&((p.x >> CELL_BITS) + dx, (p.y >> CELL_BITS) + dy)).into_iter().flatten());
            }
        }
        ids.sort_unstable();
        ids.dedup();
        let mut out: Vec<(usize, f32, f32)> = ids
            .into_iter()
            .map(|i| {
                let e = &self.edges[i];
                let (d, m) = e
                    .pts
                    .windows(2)
                    .enumerate()
                    .map(|(k, s)| {
                        let (t, u) = closest_on_segment(p, s[0], s[1]);
                        (u * self.mpu, e.at[k] + (e.at[k + 1] - e.at[k]) * t)
                    })
                    .min_by(|a, b| a.0.total_cmp(&b.0))
                    .unwrap();
                (i, m, d)
            })
            .filter(|c| c.2 <= reach)
            .collect();
        out.sort_by(|a, b| a.2.total_cmp(&b.2));
        out.truncate(8);
        out
    }

    /// Shortest ways over the network from one place on an edge, no further than `limit` metres.
    /// Gives, for each junction reached, the metres and the edge it was reached by.
    fn reach(&self, edge: usize, along: f32, limit: f32) -> HashMap<i64, (f32, Option<(i64, usize)>)> {
        let mut best: HashMap<i64, (f32, Option<(i64, usize)>)> = HashMap::new();
        let mut heap = BinaryHeap::new();
        let e = &self.edges[edge];
        for (n, d) in [(e.a, along), (e.b, e.len() - along)] {
            if d <= limit && best.get(&n).is_none_or(|b| d < b.0) {
                best.insert(n, (d, None));
                heap.push(Step(d, n));
            }
        }
        while let Some(Step(d, n)) = heap.pop() {
            if d > best[&n].0 {
                continue;
            }
            for &i in &self.at[&n] {
                let e = &self.edges[i];
                let m = if e.a == n { e.b } else { e.a };
                let q = d + e.len();
                if q <= limit && best.get(&m).is_none_or(|b| q < b.0) {
                    best.insert(m, (q, Some((n, i))));
                    heap.push(Step(q, m));
                }
            }
        }
        best
    }
}

struct Step(f32, i64);
impl PartialEq for Step {
    fn eq(&self, o: &Self) -> bool {
        self.cmp(o) == Ordering::Equal
    }
}
impl Eq for Step {}
impl PartialOrd for Step {
    fn partial_cmp(&self, o: &Self) -> Option<Ordering> {
        Some(self.cmp(o))
    }
}
impl Ord for Step {
    fn cmp(&self, o: &Self) -> Ordering {
        o.0.total_cmp(&self.0).then(o.1.cmp(&self.1))
    }
}

const SPACING: f32 = 15.0;
const REACH: f32 = 30.0;

/// Evenly spaced points along the track: (point, metres from the start).
fn resample(p: &[Pt], mpu: f32) -> Vec<(Pt, f32)> {
    let mut out = vec![(p[0], 0.0)];
    let (mut done, mut next) = (0.0f64, SPACING as f64);
    for s in p.windows(2) {
        let len = (s[0].units_to(s[1]) * mpu) as f64;
        while next <= done + len {
            out.push((s[0].lerp(s[1], ((next - done) / len) as f32), next as f32));
            next += SPACING as f64;
        }
        done += len;
    }
    out.push((p[p.len() - 1], done as f32));
    out
}

/// One stretch of the finished path: on an edge from `from` to `to` metres, or off the network.
enum Leg {
    On { edge: usize, from: f32, to: f32 },
    Off(Vec<Pt>),
}

fn snap(g: &Graph, track: &[(Pt, f32)]) -> Vec<Leg> {
    struct Cand {
        edge: usize,
        along: f32,
        cost: f32,
        from: Option<usize>,
    }
    let mut rows: Vec<Vec<Cand>> = Vec::with_capacity(track.len());
    for (i, (p, m)) in track.iter().enumerate() {
        let near = g.near(*p, REACH);
        let mut row: Vec<Cand> = Vec::with_capacity(near.len());
        let prev = rows.last();
        let gone = if i > 0 { m - track[i - 1].1 } else { 0.0 };
        let reach: Vec<_> = prev.map_or(vec![], |r| r.iter().map(|c| g.reach(c.edge, c.along, gone * 3.0 + 40.0)).collect());
        for (edge, along, d) in near {
            // 6 m is typical GPS error. A tiny preference for real roads settles ties with pavements.
            let class = g.ways[g.edges[edge].way].class.unwrap_or(Class::Path);
            let emit = (d / 6.0) * (d / 6.0) / 2.0 + if class <= Class::Service && class != Class::Track { 0.15 } else { 0.0 };
            let mut c = Cand { edge, along, cost: f32::MAX, from: None };
            match prev.filter(|r| !r.is_empty()) {
                None => c.cost = emit,
                Some(r) => {
                    for (k, q) in r.iter().enumerate() {
                        let e = &g.edges[edge];
                        let mut net = f32::MAX;
                        if q.edge == edge {
                            net = (along - q.along).abs();
                        }
                        for (n, extra) in [(e.a, along), (e.b, e.len() - along)] {
                            if let Some(b) = reach[k].get(&n) {
                                net = net.min(b.0 + extra);
                            }
                        }
                        if net < f32::MAX {
                            let cost = q.cost + emit + (net - gone).abs() / 4.0;
                            if cost < c.cost {
                                (c.cost, c.from) = (cost, Some(k));
                            }
                        }
                    }
                    if c.from.is_none() {
                        // Not connected: allowed, at a price, because the map or the track may have a gap.
                        let (k, q) = r.iter().enumerate().min_by(|a, b| a.1.cost.total_cmp(&b.1.cost)).unwrap();
                        (c.cost, c.from) = (q.cost + emit + 40.0, Some(k));
                    }
                }
            }
            row.push(c);
        }
        rows.push(row);
    }
    // Walk back from the best end of each unbroken run.
    let mut pick: Vec<Option<usize>> = vec![None; rows.len()];
    for i in (0..rows.len()).rev() {
        if rows[i].is_empty() {
            continue;
        }
        let k = match rows.get(i + 1).zip(pick.get(i + 1).copied().flatten()) {
            Some((r, k)) => r[k].from,
            None => (0..rows[i].len()).min_by(|&a, &b| rows[i][a].cost.total_cmp(&rows[i][b].cost)),
        };
        pick[i] = k;
    }
    let mut legs = Vec::new();
    for i in 1..rows.len() {
        let raw = || Leg::Off(vec![track[i - 1].0, track[i].0]);
        let (Some(a), Some(b)) = (pick[i - 1], pick[i]) else {
            legs.push(raw());
            continue;
        };
        let (a, b) = (&rows[i - 1][a], &rows[i][b]);
        let gone = track[i].1 - track[i - 1].1;
        let reach = g.reach(a.edge, a.along, gone * 3.0 + 40.0);
        let e = &g.edges[b.edge];
        let via = [(e.a, b.along, 0.0), (e.b, e.len() - b.along, e.len())]
            .into_iter()
            .filter_map(|(n, x, end)| reach.get(&n).map(|r| (r.0 + x, n, end)))
            .min_by(|p, q| p.0.total_cmp(&q.0));
        let direct = (a.edge == b.edge).then(|| (a.along - b.along).abs());
        match (direct, via) {
            (Some(d), v) if v.is_none_or(|v| d <= v.0) => legs.push(Leg::On { edge: a.edge, from: a.along, to: b.along }),
            (_, Some((_, mut n, end))) => {
                let mut back = vec![Leg::On { edge: b.edge, from: end, to: b.along }];
                while let Some((prev, edge)) = reach[&n].1 {
                    let e = &g.edges[edge];
                    let (from, to) = if e.a == prev && e.b == n { (0.0, e.len()) } else { (e.len(), 0.0) };
                    back.push(Leg::On { edge, from, to });
                    n = prev;
                }
                let first = &g.edges[a.edge];
                back.push(Leg::On { edge: a.edge, from: a.along, to: if first.a == n { 0.0 } else { first.len() } });
                legs.extend(back.into_iter().rev());
            }
            _ => legs.push(raw()),
        }
    }
    glue(legs)
}

/// Joins neighbouring pieces of the same edge. Steps backwards of a few metres are GPS wander and are
/// cancelled; a longer way back is the rider turning round, and stays.
fn glue(legs: Vec<Leg>) -> Vec<Leg> {
    const WANDER: f32 = 25.0;
    // First the pieces that carry on in the same direction, then the short ones against it.
    let same = merge_pass(legs, 0.0);
    let mut out = merge_pass(same, WANDER);
    out.retain(|l| !matches!(l, Leg::On { from, to, .. } if (from - to).abs() < 0.05));
    out
}

fn merge_pass(legs: Vec<Leg>, wander: f32) -> Vec<Leg> {
    let mut out: Vec<Leg> = Vec::new();
    for l in legs {
        match (out.last_mut(), &l) {
            (Some(Leg::On { edge, from, to }), Leg::On { edge: e2, from: f2, to: t2 }) if edge == e2 && (*to - f2).abs() < 0.5 => {
                let (was, is) = (*to - *from, t2 - f2);
                if was * is >= 0.0 || is.abs() < wander || was.abs() < wander {
                    *to = *t2;
                } else {
                    out.push(l);
                }
            }
            (Some(Leg::Off(a)), Leg::Off(b)) => a.extend(&b[1..]),
            _ => out.push(l),
        }
    }
    out
}

/// The point `m` metres along the line.
fn point(line: &[Pt], at: &[f32], m: f32) -> Pt {
    let m = m.clamp(0.0, at[at.len() - 1]);
    let i = at.partition_point(|&x| x <= m).clamp(1, at.len() - 1);
    let s = at[i] - at[i - 1];
    line[i - 1].lerp(line[i], if s > 0.0 { (m - at[i - 1]) / s } else { 0.0 })
}

/// Direction of the line over about `span` metres after (or, if negative, before) `m`.
fn heading(line: &[Pt], at: &[f32], m: f32, span: f32) -> f32 {
    let (a, b) = (point(line, at, m + span.signum() * 2.0), point(line, at, m + span));
    if span > 0.0 { bearing(a, b) } else { bearing(b, a) }
}

pub struct Matched {
    pub route: Route,
    /// Share of the length that lies on the road network.
    pub on_roads: f32,
}

pub fn build(osm: &Osm, track: &Track) -> Matched {
    let g = Graph::new(osm);
    let samples = resample(&track.pts, g.mpu);
    let legs = snap(&g, &samples);

    // The line, and where on it each edge begins.
    let mut line: Vec<Pt> = vec![];
    let mut begins: Vec<(usize, usize)> = vec![]; // (leg, first point)
    for (i, l) in legs.iter().enumerate() {
        begins.push((i, line.len().saturating_sub(1)));
        let mut part = vec![];
        match l {
            Leg::On { edge, from, to } => g.edges[*edge].part(*from, *to, &mut part),
            Leg::Off(p) => part.extend(p),
        }
        for p in part {
            if line.last().is_none_or(|q| q.units_to(p) > 4.0) {
                line.push(p);
            }
        }
    }
    let mut at = vec![0.0f32];
    for s in line.windows(2) {
        at.push(at[at.len() - 1] + s[0].units_to(s[1]) * g.mpu);
    }
    let total = at[at.len() - 1];

    let class = |e: usize| g.ways[g.edges[e].way].class.unwrap_or(Class::Path);
    let ring = |e: usize| g.ways[g.edges[e].way].roundabout;
    let label = |e: usize| {
        let w = &g.ways[g.edges[e].way];
        if w.name.is_empty() { w.reference.clone() } else { w.name.clone() }
    };
    // The first name within 60 m, else what kind of road it is.
    let road_after = |from: usize| -> String {
        let mut gone = 0.0;
        for l in &legs[from..] {
            let Leg::On { edge, from, to } = l else { break };
            let n = label(*edge);
            if !n.is_empty() && !ring(*edge) {
                return n;
            }
            gone += (to - from).abs();
            if gone > 60.0 {
                break;
            }
        }
        match legs.get(from) {
            Some(Leg::On { edge, .. }) => match class(*edge) {
                Class::Cycleway => "Cycle path".into(),
                Class::Track => "Track".into(),
                Class::Path => "Path".into(),
                _ => String::new(),
            },
            _ => String::new(),
        }
    };

    struct Raw {
        m: f32,
        turn: Turn,
        exit: u8,
        road: String,
        class: Class,
    }
    let mut raw: Vec<Raw> = vec![];
    let mut ring_entry: Option<(f32, u8)> = None;
    for w in begins.windows(2) {
        let (Leg::On { edge: e0, to, .. }, Leg::On { edge: e1, .. }) = (&legs[w[0].0], &legs[w[1].0]) else {
            ring_entry = None;
            continue;
        };
        let (e0, e1, m) = (*e0, *e1, at[w[1].1]);
        let first = &g.edges[e0];
        let node = if (*to - first.len()).abs() < 0.5 { first.b } else if *to < 0.5 { first.a } else { continue };
        let others: Vec<usize> = g.at[&node].iter().copied().filter(|&e| e != e0 && e != e1).collect();
        if ring(e1) {
            if !ring(e0) {
                ring_entry = Some((m, 0));
            }
            // Roads that lead off the roundabout before ours. One-way roads leading in are not exits.
            if let Some((_, n)) = ring_entry.as_mut() {
                if ring(e0) {
                    *n += others.iter().any(|&e| !ring(e) && class(e) >= Class::Cycleway && !(g.ways[g.edges[e].way].oneway && g.edges[e].b == node)) as u8;
                }
            }
            continue;
        }
        if ring(e0) {
            if let Some((m0, n)) = ring_entry.take() {
                raw.push(Raw { m: m0, turn: Turn::Roundabout, exit: n + 1, road: road_after(w[1].0), class: class(e1) });
            }
            continue;
        }
        if others.is_empty() {
            continue;
        }
        let into = heading(&line, &at, m, -18.0);
        let a = turn(into, heading(&line, &at, m, 18.0));
        let (n0, n1) = (label(e0), label(e1));
        let same = if n0.is_empty() && n1.is_empty() { class(e0) == class(e1) } else { n0 == n1 };
        // How each other road leaves the junction, compared with going straight on.
        let options: Vec<(f32, Class)> = others
            .iter()
            .map(|&e| {
                let e = (&g.edges[e], class(e));
                let l = e.0.len();
                let (p, q) = if e.0.a == node { (0.0, l.min(18.0)) } else { (l, (l - 18.0).max(0.0)) };
                (turn(into, bearing(e.0.point(p), e.0.point(q))), e.1)
            })
            .collect();
        let rival = |c: Class| c >= class(e1).min(Class::Minor) || c >= class(e0);
        let straighter = options.iter().any(|o| rival(o.1) && o.0.abs() < a.abs() - 10.0);
        let fork = options.iter().any(|o| rival(o.1) && turn(a, o.0).abs() < 45.0 && o.0.abs() < 50.0);
        let needed = match a.abs() {
            _ if same && !straighter => a.abs() < 60.0 && fork && a.abs() >= 20.0,
            x if x >= 28.0 => true,
            _ => straighter || (fork && !same),
        };
        if needed {
            let mut t = Turn::from_angle(a);
            if t == Turn::Straight {
                // At a fork "straight on" says nothing; say which side of the other road ours is.
                let other = options.iter().filter(|o| rival(o.1)).min_by(|p, q| turn(a, p.0).abs().total_cmp(&turn(a, q.0).abs()));
                t = match other {
                    Some(o) if turn(a, o.0) > 0.0 => Turn::SlightLeft,
                    Some(_) => Turn::SlightRight,
                    None => continue,
                };
            }
            raw.push(Raw { m, turn: t, exit: 0, road: road_after(w[1].0), class: class(e1) });
        }
    }
    // Turning round on the spot: out and back over the same ground.
    let mut m = 60.0;
    while m < total - 60.0 {
        let back = turn(heading(&line, &at, m, -45.0), heading(&line, &at, m, 45.0)).abs() > 172.0;
        // The way back lies exactly on the way there. The legs of even the tightest hairpin do not.
        let apart = |m: f32, d: f32| point(&line, &at, m - d).units_to(point(&line, &at, m + d)) * g.mpu;
        // First find the very place: a few metres off, the two ways do not line up.
        let turn_at = (-24..=24).map(|k| m + k as f32 * 0.5).min_by(|a, b| apart(*a, 40.0).total_cmp(&apart(*b, 40.0))).unwrap_or(m);
        if back && [25.0, 40.0, 55.0].into_iter().all(|d| apart(turn_at, d) < 4.0) {
            m = turn_at;
            raw.retain(|r| (r.m - m).abs() > 25.0);
            raw.push(Raw { m, turn: Turn::UTurn, exit: 0, road: String::new(), class: Class::Minor });
            m += 80.0;
        }
        m += 10.0;
    }
    raw.sort_by(|a, b| a.m.total_cmp(&b.m));

    // Two decisions within a few metres (a staggered crossing, a road with a central strip) are one.
    let mut cues: Vec<Raw> = vec![];
    for r in raw {
        match cues.last_mut() {
            Some(p) if r.m - p.m < 18.0 && p.turn != Turn::Roundabout && r.turn != Turn::Roundabout && r.turn != Turn::UTurn => {
                let a = turn(heading(&line, &at, p.m, -18.0), heading(&line, &at, r.m, 18.0));
                p.turn = Turn::from_angle(a);
                (p.road, p.class) = (r.road, r.class);
            }
            _ => cues.push(r),
        }
    }
    cues.retain(|c| c.turn != Turn::Straight);

    // Thin the line, keeping a point at every cue.
    let mut pts: Vec<Pt> = vec![];
    let mut kept: Vec<Cue> = vec![];
    let mut from = 0;
    for c in &cues {
        let i = at.partition_point(|&x| x < c.m - 0.01).clamp(from, line.len() - 1);
        let part = simplify(&line[from..=i], 1.0 / g.mpu);
        pts.extend(&part[if pts.is_empty() { 0 } else { 1 }..]);
        from = i;
        kept.push(Cue { point: pts.len() as u32 - 1, turn: c.turn, exit: c.exit, road: c.road.clone() });
    }
    let part = simplify(&line[from..], 1.0 / g.mpu);
    pts.extend(&part[if pts.is_empty() { 0 } else { 1 }..]);
    kept.push(Cue { point: pts.len() as u32 - 1, turn: Turn::Arrive, exit: 0, road: String::new() });

    let off: f32 = legs.iter().map(|l| if let Leg::Off(p) = l { p.windows(2).map(|s| s[0].units_to(s[1]) * g.mpu).sum() } else { 0.0 }).sum();
    let ele = heights(track, &pts, g.mpu);
    Matched { route: Route { settled: true, ..Route::new(track.name.clone(), pts, ele, kept) }, on_roads: 1.0 - off / total.max(1.0) }
}

/// Heights for the new line, from the nearest place on the track, moving forward only.
fn heights(track: &Track, pts: &[Pt], mpu: f32) -> Vec<i32> {
    if track.ele.is_empty() {
        return vec![];
    }
    let mut seg = 0;
    pts.iter()
        .map(|p| {
            let mut best = (f32::MAX, seg, 0.0);
            let mut gone = 0.0;
            for i in seg..track.pts.len() - 1 {
                let (t, u) = closest_on_segment(*p, track.pts[i], track.pts[i + 1]);
                if u < best.0 {
                    best = (u, i, t);
                }
                // The one it is on does not count: a tunnel may be longer than that, without a point in it.
                if i > seg {
                    gone += track.pts[i].units_to(track.pts[i + 1]) * mpu;
                }
                if gone > 400.0 {
                    break;
                }
            }
            seg = best.1;
            let (a, b) = (track.ele[seg], track.ele[seg + 1]);
            ((a + (b - a) * best.2) * 10.0).round() as i32
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn heights_go_on_after_a_long_tunnel() {
        let pts: Vec<Pt> = [0, 100, 900, 1000, 1100].map(|e| at(e as f32, 0.0)).to_vec();
        let t = Track { name: String::new(), ele: vec![500.0, 510.0, 590.0, 600.0, 610.0], pts: pts.clone() };
        assert_eq!(heights(&t, &pts, pts[0].metres_per_unit()), [5000, 5100, 5900, 6000, 6100]);
    }

    /// A small town. Coordinates are metres east and north.
    fn at(e: f32, n: f32) -> Pt {
        let o = Pt::from_lat_lon(45.0, 6.0);
        let k = o.metres_per_unit();
        Pt::new(o.x + (e / k) as i32, o.y - (n / k) as i32)
    }
    fn town(ways: &[(Class, &str, &[(i32, i32)])]) -> Osm {
        let mut o = Osm::default();
        for (class, name, p) in ways {
            let nodes = p
                .iter()
                .map(|&(e, n)| {
                    let id = e as i64 * 100_000 + n as i64;
                    o.nodes.insert(id, at(e as f32, n as f32));
                    id
                })
                .collect();
            let roundabout = *name == "ring";
            let name = if roundabout { "" } else { name };
            o.ways.push(Way { class: Some(*class), name: name.to_string(), nodes, roundabout, oneway: roundabout, ..Way::default() });
        }
        o
    }
    /// A track along the corners with a few metres of wander, one point every 8 m.
    fn track(p: &[(f32, f32)]) -> Track {
        let mut pts = vec![];
        for w in p.windows(2) {
            let l = (w[1].0 - w[0].0).hypot(w[1].1 - w[0].1);
            for i in 0..(l / 8.0) as usize {
                let (t, j) = (i as f32 * 8.0 / l, ((pts.len() * 7 % 11) as f32 - 5.0) * 0.8);
                pts.push(at(w[0].0 + (w[1].0 - w[0].0) * t + j, w[0].1 + (w[1].1 - w[0].1) * t - j));
            }
        }
        pts.push(at(p[p.len() - 1].0, p[p.len() - 1].1));
        Track { name: "t".into(), pts, ele: vec![] }
    }
    fn cues(o: &Osm, t: &Track) -> Vec<(Turn, u8, String)> {
        build(o, t).route.cues.into_iter().map(|c| (c.turn, c.exit, c.road)).collect()
    }
    fn arrive() -> (Turn, u8, String) {
        (Turn::Arrive, 0, String::new())
    }

    #[test]
    fn turning_into_another_street() {
        let o = town(&[(Class::Minor, "A", &[(0, 0), (200, 0), (400, 0)]), (Class::Minor, "B", &[(200, -200), (200, 0), (200, 200)])]);
        let m = build(&o, &track(&[(0.0, 0.0), (200.0, 0.0), (200.0, 200.0)]));
        assert_eq!(m.route.cues.len(), 2);
        assert_eq!((m.route.cues[0].turn, m.route.cues[0].road.as_str()), (Turn::Left, "B"));
        let d = m.route.dist[m.route.cues[0].point as usize];
        assert!((d - 200.0).abs() < 12.0, "{d}");
        assert!(m.on_roads > 0.99 && (m.route.length() - 400.0).abs() < 15.0);
    }

    #[test]
    fn straight_across_and_a_bend_in_the_road_say_nothing() {
        let o = town(&[
            (Class::Secondary, "A", &[(0, 0), (200, 0), (400, 0), (400, 300)]),
            (Class::Minor, "B", &[(200, -200), (200, 0), (200, 200)]),
            // A track leaving on the outside of the bend is no reason to speak either.
            (Class::Track, "", &[(400, 0), (600, 0)]),
        ]);
        assert_eq!(cues(&o, &track(&[(0.0, 0.0), (400.0, 0.0), (400.0, 300.0)])), [arrive()]);
    }

    #[test]
    fn leaving_the_main_road_where_it_goes_straight_on() {
        let o = town(&[(Class::Secondary, "A", &[(0, 0), (300, 0), (600, 0)]), (Class::Minor, "Col", &[(300, 0), (500, 90)])]);
        assert_eq!(cues(&o, &track(&[(0.0, 0.0), (300.0, 0.0), (500.0, 90.0)])), [(Turn::SlightLeft, 0, "Col".into()), arrive()]);
    }

    #[test]
    fn counts_roundabout_exits() {
        // Driven anticlockwise, as in France: in from the west, exits south, east, north.
        let ring: &[(i32, i32)] = &[(-20, 0), (-14, -14), (0, -20), (14, -14), (20, 0), (14, 14), (0, 20), (-14, 14), (-20, 0)];
        let o = town(&[
            (Class::Secondary, "ring", ring),
            (Class::Secondary, "West", &[(-300, 0), (-20, 0)]),
            (Class::Secondary, "South", &[(0, -20), (0, -300)]),
            (Class::Secondary, "East", &[(20, 0), (300, 0)]),
            (Class::Secondary, "North", &[(0, 20), (0, 300)]),
        ]);
        let through = |p: &[(f32, f32)]| cues(&o, &track(p));
        let half = [(-300.0, 0.0), (-20.0, 0.0), (-14.0, -14.0), (0.0, -20.0)];
        let south: Vec<_> = half.iter().copied().chain([(0.0, -300.0)]).collect();
        assert_eq!(through(&south), [(Turn::Roundabout, 1, "South".into()), arrive()]);
        let north: Vec<_> = half.iter().copied().chain([(14.0, -14.0), (20.0, 0.0), (14.0, 14.0), (0.0, 20.0), (0.0, 300.0)]).collect();
        assert_eq!(through(&north), [(Turn::Roundabout, 3, "North".into()), arrive()]);
    }

    #[test]
    fn a_parallel_road_does_not_steal_the_track() {
        let o = town(&[(Class::Primary, "Main", &[(0, 0), (500, 0)]), (Class::Cycleway, "", &[(0, 9), (250, 9), (500, 9)])]);
        let m = build(&o, &track(&[(0.0, 1.0), (500.0, 1.0)]));
        assert_eq!(m.route.cues.len(), 1);
        assert!((m.route.length() - 500.0).abs() < 12.0);
    }

    #[test]
    fn out_and_back_turns_round() {
        let o = town(&[(Class::Minor, "Col", &[(0, 0), (250, 0), (500, 0), (900, 0)])]);
        let c = cues(&o, &track(&[(0.0, 0.0), (500.0, 0.0), (0.0, 0.0)]));
        assert_eq!(c.len(), 2, "{c:?}");
        assert_eq!(c[0].0, Turn::UTurn);
    }

    #[test]
    fn a_tight_hairpin_is_not_turning_round() {
        let o = town(&[(Class::Secondary, "Pass", &[(0, 0), (300, 0), (306, 4), (306, 8), (300, 12), (0, 16)])]);
        assert_eq!(cues(&o, &track(&[(0.0, 0.0), (300.0, 0.0), (306.0, 6.0), (300.0, 12.0), (0.0, 16.0)])), [arrive()]);
    }

    #[test]
    fn off_the_map_the_track_itself_is_kept() {
        let o = town(&[(Class::Minor, "A", &[(0, 0), (200, 0)])]);
        let m = build(&o, &track(&[(0.0, 0.0), (200.0, 0.0), (800.0, 0.0)]));
        assert!((m.route.length() - 800.0).abs() < 25.0, "{}", m.route.length());
        assert!((m.on_roads - 0.29).abs() < 0.06, "{}", m.on_roads);
    }

    #[test]
    fn gpx_with_and_without_heights() {
        let g = r#"<gpx xmlns="http://www.topografix.com/GPX/1/1"><trk><name> Tour </name><trkseg>
            <trkpt lat="45" lon="6"><ele>200.5</ele></trkpt><trkpt lat="45.01" lon="6"><ele>300</ele></trkpt></trkseg></trk></gpx>"#;
        let t = read_gpx(g).unwrap();
        assert_eq!((t.name.as_str(), t.pts.len(), t.ele.len()), ("Tour", 2, 2));
        let t = read_gpx(&g.replace("<ele>300</ele>", "")).unwrap();
        assert_eq!((t.pts.len(), t.ele.len()), (2, 0));
        assert!(read_gpx("<gpx></gpx>").is_err() && read_gpx("nonsense").is_err());
    }
}
