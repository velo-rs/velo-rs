//! The first step of finding a way: from which junction to which, and through which tiles of the map. The second
//! one, `trace`, then needs only those tiles, with everything that is in them.
//!
//! A tile is read when the search gets to its border, and not before. What is kept of it is small: the junctions
//! and what it costs to ride from one to the next. Dead ends and the many places where a line merely goes on are
//! left out, and so is where a road runs exactly.
use crate::memory::{exactly, holds, list, push, push_heap, User};
use core::mem::size_of;
use crate::geo::{bearing, turn, Pt};
use crate::roads::{can_meet, met, overlaps, portion, Crossing};
use crate::roads::{filled, part, price, split, tile_at, Goal, Metres, Mix, Need, Rider, Roads, LOST, NONE, SIZE, SNAP, SPARE, Taste, TOO_LITTLE, TOO_MANY, UNIT};
use crate::shelf::Shelf;
use alloc::{
    collections::{BTreeMap, BTreeSet, BinaryHeap, VecDeque},
    rc::Rc,
    vec,
    vec::Vec,
};
use core::cmp::Reverse;

/// More would take too long. Usually the memory decides, long before.
const MOST_TILES: usize = 4000;
/// From so many on, or with so little memory left, it hurries: straight for the goal, over the larger roads.
const MANY_TILES: usize = 220;
const LITTLE: usize = 900 << 10;
const HURRY: Plan = Plan { all: 1.0, proper: 2.5, eager: 2.0, ends: Need::All };
/// With so many junctions at hand, footpaths and drives no longer matter, except around both ends.
const CITY: usize = 15_000;
/// So near to the border of a tile, a place may belong to the next one as well.
const RIM: i32 = 6 * UNIT;
/// A link between two positions of the same crossing. It belongs to neither tile.
const SEAM: u16 = u16::MAX;
/// Cost per metre to reach a road. Small connecting roads can be missing on the
/// overview, but a distant road may be across a valley with no connection at all.
const OFF: [f32; 2] = [20.0, 5.0];
const REACH: f32 = 6000.0;
/// A piece of the network that ends within so many junctions, or tiles around it, leads nowhere.
const SMALL: usize = 500;
const AROUND: usize = 5;
pub(crate) const ALONE: &str = "No road on the map leads there";
pub(crate) const GAP: &str = "There is no map for a part of the way";
pub(crate) const NO_MAP: &str = "There is no map of this area";

/// A list that grows without ever being copied: that would take twice the memory for a moment.
struct Pile<T>(Vec<Vec<T>>);
const PIECE: usize = 1024;
impl<T> Pile<T> {
    fn len(&self) -> usize {
        self.0.last().map_or(0, |l| (self.0.len() - 1) * PIECE + l.len())
    }
    fn push(&mut self, t: T) -> Option<u32> {
        if self.0.last().is_none_or(|l| l.len() == PIECE) {
            let mut v = Vec::new();
            exactly(&mut v, PIECE).ok()?;
            self.0.push(v);
        }
        self.0.last_mut()?.push(t);
        Some(self.len() as u32 - 1)
    }
    fn at(&self, i: u32) -> &T {
        &self.0[i as usize / PIECE][i as usize % PIECE]
    }
    fn at_mut(&mut self, i: u32) -> &mut T {
        &mut self.0[i as usize / PIECE][i as usize % PIECE]
    }
}

struct Node {
    at: Pt,
    /// Its first link; the others follow from there.
    arm: u32,
    cost: f32,
    /// The link over which one gets here.
    via: u32,
}

struct Link {
    a: u32,
    b: u32,
    next: [u32; 2],
    /// From `a` to `b`, and the other way round, in metres as they feel.
    there: u16,
    back: u16,
    tile: u16,
    levels: [u8; 2],
}

const BLOCKED: u16 = u16::MAX;
fn short(cost: f32) -> u16 {
    if cost.is_finite() { ((cost + 0.5) as u16).min(BLOCKED - 1) } else { BLOCKED }
}

/// Where one gets onto a piece of the network: on its nearest road, so many metres along it. What it costs to get
/// there, what a metre of that road feels like in the order of its points and against it, and what kind it is.
struct Gate {
    tile: (u32, u32),
    need: Need,
    edge: u32,
    into: f32,
    off: f32,
    feels: [f32; 2],
    sort: usize,
    doors: [Door; 2],
}

/// A place where a way can begin or end: the junction at one end of that road, by its number in the tile, what it
/// costs between there and the rider or the goal, and the road between them, from the rider or the goal on.
struct Door {
    node: u32,
    cost: f32,
    metres: f32,
    line: Vec<Pt>,
}

/// The first or the last piece of a way.
struct End {
    tile: (u32, u32),
    need: Need,
    edge: u32,
    node: u32,
    sort: usize,
    metres: f32,
    line: Vec<Pt>,
}
impl End {
    fn new(g: &mut Gate, i: usize) -> End {
        let d = &mut g.doors[i];
        End { tile: g.tile, need: g.need, edge: g.edge, node: d.node, sort: g.sort, metres: d.metres, line: core::mem::take(&mut d.line) }
    }
}

/// A piece of the way: from one junction to the next, within a tile.
struct Step {
    tile: (u32, u32),
    need: Need,
    from: Pt,
    to: Pt,
    levels: [u8; 2],
}

struct Border {
    level: u8,
    crossing: Option<Crossing>,
}

/// What the search comes to.
pub(crate) struct Lead {
    steps: Vec<Step>,
    /// From the rider to the first junction, and from the last one to the goal. If both are on the same road, the
    /// first one may be all there is.
    first: End,
    last: Option<End>,
    closed: Vec<(Pt, Pt)>,
}

/// Where a way goes from one edge to the next.
pub(crate) enum Joint {
    /// Both are in the same tile: the tile, the junction, and both edges.
    Known((u32, u32), u32, u32, u32),
    /// At the border of a tile, where others may meet them in the next one.
    Seam,
}

/// The way as a line.
pub(crate) struct Traced {
    pub pts: Vec<Pt>,
    pub mix: Mix,
    /// The junctions on it, with the number of the point; if not all of the roads were looked at, there are none.
    pub joints: Option<Vec<(usize, Joint)>>,
}

/// How much is looked at.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Plan {
    /// So many tiles around both ends all roads count, and so many the proper ones do.
    pub all: f32,
    pub proper: f32,
    /// Which roads the way may begin and end on. Where there is no memory for all the footpaths of a city, the nearest street will do.
    pub ends: Need,
    /// How much more the straight line to the goal counts than it should: the search spreads less, and may miss
    /// a slightly better way.
    pub eager: f32,
}

/// All the tiles that a place may be in.
pub(crate) fn tiles_of(p: Pt) -> impl Iterator<Item = (u32, u32)> {
    let t = tile_at(p);
    let side = |v: i32| if v < RIM { -1 } else if v >= SIZE - RIM { 1 } else { 0 };
    let (dx, dy) = (side(p.x.max(0) % SIZE), side(p.y.max(0) % SIZE));
    [(0, 0), (dx, 0), (0, dy), (dx, dy)].into_iter().enumerate().filter(move |(i, d)| *i == 0 || *d != (0, 0) && !(*i == 3 && (dx == 0 || dy == 0))).filter_map(move |(_, d)| Some((t.0.checked_add_signed(d.0)?, t.1.checked_add_signed(d.1)?)))
}

/// Where a long way leads by the roads of the overview: the tiles along it, and the way itself.
pub(crate) struct Corridor {
    pub tiles: BTreeSet<(u32, u32)>,
    pub line: Vec<Pt>,
}

impl Corridor {
    /// The pieces of its line that this way does not follow: something is closed there.
    pub(crate) fn unused(&self, by: &Lead) -> Vec<(Pt, Pt)> {
        // About 400 metres.
        let cell = |p: Pt| (p.x / (SIZE / 4), p.y / (SIZE / 4));
        let mut on = BTreeSet::new();
        for s in &by.steps {
            let n = (s.from.units_to(s.to) / (SIZE / 4) as f32) as i32 + 1;
            on.extend((0..=n).map(|i| cell(s.from.lerp(s.to, i as f32 / n as f32))));
        }
        let near = |p: Pt| (-1..=1).any(|x| (-1..=1).any(|y| on.contains(&(cell(p).0 + x, cell(p).1 + y))));
        self.line.windows(2).filter(|w| !near(w[0]) && !near(w[1])).map(|w| (w[0], w[1])).collect()
    }
}

pub(crate) struct Sketch<'s, 'm, 'a> {
    shelf: &'s mut Shelf<'m, 'a>,
    /// How much memory there was before the last tile.
    left: usize,
    plan: Plan,
    within: Option<&'s Corridor>,
    who: Rider,
    /// Metres for a step of the world, around here.
    scale: f32,
    /// Both ends of the way: near them more roads count.
    ends: [Pt; 2],
    /// Points of the route to which the way may lead, and the pieces of it that are closed.
    onto: Vec<(Pt, f32)>,
    closed: Vec<(Pt, Pt)>,
    /// These have the doors in them.
    whole: BTreeSet<(u32, u32)>,
    /// The junctions at those doors: the tile, the number there, and the one here.
    known: Vec<((u32, u32), u32, u32)>,

    nodes: Pile<Node>,
    links: Pile<Link>,
    tiles: Vec<((u32, u32), Need)>,
    have: BTreeSet<(u32, u32)>,
    /// The nodes at the borders of the tiles, by where they are.
    rim: BTreeMap<(i32, i32, u32), Border>,
    goals: BTreeMap<u32, f32>,
    nodes_at_start: Vec<u32>,
    gap: bool,
}

/// What it took, for the measurements.
#[derive(Clone, Copy, Debug)]
pub struct Effort {
    pub tiles: usize,
    /// A missing map square the rider can inspect after a gap or a large detour.
    pub missing: Option<(u32, u32)>,
    pub junctions: usize,
    /// How much memory there was for it.
    pub room: usize,
    pub links: usize,
    /// It had to hurry.
    pub hurried: bool,
    /// The length of the way as it feels.
    pub cost: f32,
    /// Another eagerness than usual.
    pub eager: Option<f32>,
    /// From so many kilometres on it looks at the overview first, and then so many tiles to each side of the way found there.
    pub rough: f32,
    pub wide: u32,
    /// The tiles of the overview it took, and what the way costs there.
    pub first: usize,
    pub first_cost: f32,
    /// How often there was no way along that one, and after which of its points.
    pub off: u32,
    pub end: Option<usize>,
    /// Only the line: the turns are worked out later.
    pub plain: bool,
    /// Microseconds, for whoever wants to know how long the steps took: the search, the line, the turns.
    pub clock: Option<fn() -> u32>,
    pub took: [u32; 3],
}

impl Default for Effort {
    fn default() -> Self {
        Effort { tiles: 0, missing: None, junctions: 0, room: 0, links: 0, hurried: false, cost: 0.0, eager: None, rough: 15.0, wide: 1, first: 0, first_cost: 0.0, off: 0, end: None, plain: false, clock: None, took: [0; 3] }
    }
}

impl<'s, 'm, 'a> Sketch<'s, 'm, 'a> {
    /// Finds out where a way leads through. `within`: only through its tiles. `closed`: not along these.
    pub(crate) fn way(shelf: &'s mut Shelf<'m, 'a>, who: Rider, goal: &Goal, to: Pt, plan: Plan, within: Option<&'s Corridor>, closed: Vec<(Pt, Pt)>, effort: &mut Effort) -> Result<Lead, &'static str> {
        let k = shelf.scale(who.at);
        let (mut start, near) = gates(shelf, who, who.at, plan.ends, 250.0, true)?;
        if start.is_empty() {
            return Err("There is no road here");
        }
        let mut s = Sketch {
            shelf, plan, who, within,
            scale: k,
            left: usize::MAX,
            ends: [who.at, to],
            onto: vec![],
            closed,
            whole: start.iter().map(|g| g.tile).collect(),
            known: start.iter().flat_map(|g| g.doors.iter().map(|d| (g.tile, d.node, NONE))).collect(),
            nodes: Pile(vec![]),
            links: Pile(vec![]),
            tiles: vec![],
            have: BTreeSet::new(),
            rim: BTreeMap::new(),
            goals: BTreeMap::new(),
            nodes_at_start: vec![],
            gap: false,
        };
        let mut there: Vec<Gate> = vec![];
        let mut samples: Vec<Pt> = vec![to];
        let mut slack = 0.0;
        // The place may be on the very same road: what that costs, and which one it is.
        let mut direct: Option<(f32, usize, usize)> = None;
        match goal {
            Goal::To(p) => {
                let (g, t) = gates(s.shelf, Rider { course: None, ..who }, *p, plan.ends, 400.0, false)?;
                there = g;
                if there.is_empty() {
                    return Err("There is no road there");
                }
                for (i, a) in start.iter().enumerate() {
                    for (j, b) in there.iter().enumerate().filter(|(_, b)| b.tile == a.tile && b.edge == a.edge) {
                        let c = a.off + b.off + portion(libm::fabsf(a.into - b.into), a.feels[(b.into < a.into) as usize]);
                        if c.is_finite() && direct.is_none_or(|d| c < d.0) {
                            direct = Some((c, i, j));
                        }
                    }
                }
                s.whole.extend(there.iter().map(|g| g.tile));
                s.known.extend(there.iter().flat_map(|g| g.doors.iter().map(|d| (g.tile, d.node, NONE))));
                near.iter().chain(&t).try_for_each(|t| s.load(*t))?;
                s.nodes_at_start = start.iter().flat_map(|g| g.doors.iter().filter_map(|d| s.id(g.tile, d.node))).collect();
                for (g, d) in there.iter().flat_map(|g| g.doors.iter().map(move |d| (g, d))) {
                    if !d.cost.is_finite() { continue }
                    if let Some(n) = s.id(g.tile, d.node) {
                        let e = s.goals.entry(n).or_insert(f32::MAX);
                        *e = e.min(d.cost);
                    }
                }
                match s.leads_there() {
                    Err(e) if direct.is_none() || e == TOO_LITTLE => return Err(e),
                    _ => {}
                }
            }
            Goal::Rejoin { ahead, skip, start: begin } => {
                s.closed = ahead.windows(2).filter(|w| w[0].1 < *skip).map(|w| (w[0].0, w[1].0)).collect();
                if !s.closed.is_empty() {
                    for d in start.iter_mut().flat_map(|g| &mut g.doors) {
                        if overlaps(d.line.iter().copied(), &s.closed, k) {
                            d.cost = f32::INFINITY;
                        }
                    }
                }
                s.onto = ahead.iter().filter(|a| a.1 >= *skip).map(|a| (a.0, price(a.1, *begin))).collect();
                let every = s.onto.len() / 24 + 1;
                samples = s.onto.iter().step_by(every).map(|a| a.0).collect();
                slack = samples.windows(2).map(|w| w[0].units_to(w[1]) * k).fold(0.0, f32::max);
                near.iter().try_for_each(|t| s.load(*t))?;
            }
        }
        let guess = |p: Pt, eager: f32| {
            let d = samples.iter().map(|q| q.units_to(p)).fold(f32::MAX, f32::min) * k;
            (d - slack).max(0.0) * 0.95 * eager
        };
        let mut heap: BinaryHeap<Reverse<(Metres, u32)>> = BinaryHeap::new();
        for (g, d) in start.iter().flat_map(|g| g.doors.iter().map(move |d| (g, d))) {
            let Some(n) = s.id(g.tile, d.node) else { continue };
            let o = s.nodes.at_mut(n);
            if d.cost < o.cost {
                o.cost = d.cost;
                heap.push(Reverse((Metres(d.cost + guess(o.at, s.plan.eager)), n)));
            }
        }
        let mut best: Option<(f32, u32)> = None;
        loop {
            if !effort.hurried && (s.within.is_none() && !s.shelf.rough && s.tiles.len() > MANY_TILES || s.left < LITTLE) {
                effort.hurried = true;
                s.plan = Plan { ends: s.plan.ends, ..HURRY };
                let mut all = heap.into_vec();
                for Reverse((c, n)) in &mut all {
                    let o = s.nodes.at(*n);
                    *c = Metres(o.cost + guess(o.at, HURRY.eager));
                }
                heap = all.into();
            }
            let Some(Reverse((Metres(c), n))) = heap.pop() else { break };
            if best.is_some_and(|b| c >= b.0) || direct.is_some_and(|d| c >= d.0) {
                break;
            }
            let (at, here) = (s.nodes.at(n).at, s.nodes.at(n).cost);
            if c > here + guess(at, s.plan.eager) + 0.01 {
                continue;
            }
            for t in tiles_of(at) {
                if !s.have.contains(&t) {
                    s.load(t)?;
                }
            }
            if let Some(e) = s.goals.get(&n).filter(|e| best.is_none_or(|b| here + **e < b.0)) {
                best = Some((here + e, n));
            }
            let mut arm = s.nodes.at(n).arm;
            while arm != NONE {
                let l = s.links.at(arm);
                let (m, c) = if l.a == n { (l.b, l.there) } else { (l.a, l.back) };
                let next = if l.a == n { l.next[0] } else { l.next[1] };
                if c == BLOCKED {
                    arm = next;
                    continue;
                }
                let c = here + c as f32;
                let o = s.nodes.at_mut(m);
                if c < o.cost {
                    (o.cost, o.via) = (c, arm);
                    let f = c + guess(o.at, s.plan.eager);
                    push_heap(&mut heap, Reverse((Metres(f), m))).map_err(|_| TOO_LITTLE)?;
                }
                arm = next;
            }
        }
        (effort.junctions, effort.links) = (s.nodes.len(), s.links.len());
        if let Some((cost, i, j)) = direct.filter(|d| best.is_none_or(|b| d.0 <= b.0)) {
            effort.cost = cost;
            let (a, b) = (&start[i], &there[j]);
            let r = s.shelf.get(a.tile, a.need)?.ok_or(LOST)?;
            let line: Vec<Pt> = r.line(a.edge).collect();
            let mut line = part(&line, a.into.min(b.into), a.into.max(b.into), k);
            if b.into < a.into {
                line.reverse();
            }
            let first = End { tile: a.tile, need: a.need, edge: a.edge, node: NONE, sort: a.sort, metres: libm::fabsf(a.into - b.into), line };
            return Ok(Lead { steps: vec![], first, last: None, closed: vec![] });
        }
        if let (None, Some(w)) = (&best, s.within) {
            // How far it got along the overview's way: there a road goes on that is none.
            let seen = |p: &Pt| s.nodes.0.iter().flatten().any(|n| n.cost < f32::MAX && n.at.units_to(*p) * k < 250.0);
            effort.end = w.line.iter().rposition(seen);
        }
        let (cost, mut n) = best.ok_or(if s.gap { GAP } else { LOST })?;
        effort.cost = cost;
        // Of the doors at this junction the one with the least cost.
        let end = |gates: &mut Vec<Gate>, n: u32| {
            let all = gates.iter().enumerate().flat_map(|(i, g)| g.doors.iter().enumerate().map(move |(j, d)| (i, j, g.tile, d)));
            let best = all.filter(|(_, _, t, d)| s.id(*t, d.node) == Some(n)).min_by(|a, b| a.3.cost.total_cmp(&b.3.cost)).map(|b| (b.0, b.1));
            best.map(|(i, j)| End::new(&mut gates[i], j))
        };
        let last = end(&mut there, n);
        // Back along the links, and the tiles they are in.
        let mut steps: Vec<Step> = Vec::new();
        for _ in 0..=s.links.len() {
            let via = s.nodes.at(n).via;
            if via == NONE {
                break;
            }
            let l = s.links.at(via);
            let o = if l.a == n { l.b } else { l.a };
            if l.tile != SEAM {
                let (tile, need) = s.tiles[l.tile as usize];
                let [a, b] = l.levels;
                let levels = if o == l.a { [a, b] } else { [b, a] };
                push(&mut steps, Step { tile, need, from: s.nodes.at(o).at, to: s.nodes.at(n).at, levels }).map_err(|_| TOO_LITTLE)?;
            }
            n = o;
        }
        steps.reverse();
        let first = end(&mut start, n).ok_or(LOST)?;
        Ok(Lead { steps, first, last, closed: s.closed })
    }

    /// Looks around the goal first: if the roads there lead nowhere, the search would go everywhere to find that out.
    fn leads_there(&mut self) -> Result<(), &'static str> {
        let mut alive = false;
        for g in self.goals.keys().copied().collect::<Vec<_>>() {
            // The nearest first.
            let (mut seen, mut todo, most) = (BTreeSet::from([g]), VecDeque::from([g]), self.have.len() + AROUND);
            let mut large = false;
            while let Some(n) = todo.pop_front() {
                large = seen.len() > SMALL || self.have.len() > most;
                if large {
                    break;
                }
                for t in tiles_of(self.nodes.at(n).at) {
                    self.load(t)?;
                }
                let mut arm = self.nodes.at(n).arm;
                while arm != NONE {
                    let l = self.links.at(arm);
                    let (m, next) = if l.a == n { (l.b, l.next[0]) } else { (l.a, l.next[1]) };
                    if seen.insert(m) {
                        todo.push_back(m);
                    }
                    arm = next;
                }
            }
            // The rider may be on the same small piece.
            if large || self.nodes_at_start.iter().any(|n| seen.contains(n)) {
                alive = true;
            } else {
                self.goals.remove(&g);
            }
        }
        if alive { Ok(()) } else { Err(if self.gap { GAP } else { ALONE }) }
    }

    /// The junction at a door.
    fn id(&self, tile: (u32, u32), node: u32) -> Option<u32> {
        self.known.iter().find(|k| k.0 == tile && k.1 == node).map(|k| k.2).filter(|n| *n != NONE)
    }

    fn node(&mut self, r: &Roads, j: u32) -> Option<u32> {
        let at = r.nodes[j as usize];
        let level = r.levels[j as usize];
        let rim = tiles_of(at).nth(1).is_some();
        let (x, y) = (at.x / (UNIT * 8), at.y / (UNIT * 8));
        if rim {
            let close = |n: &u32| self.nodes.at(*n).at.units_to(at);
            let near = (x - 1..=x + 1).flat_map(|x| self.rim.range((x, y - 1, 0)..=(x, y + 1, NONE)));
            let mut near: Vec<_> = near.filter(|(k, b)| can_meet(level, b.level) && close(&k.2) <= SNAP * UNIT as f32).map(|(key, _)| *key).collect();
            near.sort_by(|a, b| close(&a.2).total_cmp(&close(&b.2)));
            if let Some((&(_, _, n), others)) = near.split_first() {
                for key in &near {
                    let b = self.rim.get_mut(key)?;
                    (b.crossing, b.level) = (None, met(b.level, level));
                }
                // Several roads may end beside each other in the next tile. From here one gets to all of them.
                for &(_, _, m) in others {
                    self.join(n, m, 0, 0, SEAM, [0; 2])?;
                }
                return Some(n);
            }
        }
        let n = self.nodes.push(Node { at, arm: NONE, cost: f32::MAX, via: NONE })?;
        if rim {
            // Not at the same place, but perhaps its other half all the same. Both tiles keep their own end, to trace the way.
            let mut crossing = r.crossing(j);
            if let Some((c, k)) = crossing.and_then(|c| Some((c, self.other_half(level, &c, at)?))) {
                let p = self.nodes.at(k.2).at;
                let apart = p.units_to(at);
                // Something else here may go there, even when it is not in the sketch yet.
                let better = |i: u32, q: Pt| i != j && (q.units_to(p) <= SNAP * UNIT as f32 || q.units_to(p) <= apart && r.crossing(i).is_some_and(|o| o.is_like(&c)));
                if !(0..).zip(&r.nodes).any(|(i, q)| better(i, *q)) {
                    self.join(n, k.2, 0, 0, SEAM, [0; 2])?;
                    self.rim.get_mut(&k)?.crossing = None;
                    crossing = None;
                }
            }
            self.rim.insert((x, y, n), Border { level, crossing });
        }
        Some(n)
    }

    /// The end in a tile beside this one at which a road that is cut off here goes on. `None` if it is not clear which.
    fn other_half(&self, level: u8, c: &Crossing, at: Pt) -> Option<(i32, i32, u32)> {
        let (x, y, far) = (at.x / (UNIT * 8), at.y / (UNIT * 8), c.reach / (UNIT * 8) + 1);
        let (dx, dy) = if c.sideways() { (1, far) } else { (far, 1) };
        let ends = (x - dx..=x + dx).flat_map(|x| self.rim.range((x, y - dy, 0)..=(x, y + dy, NONE)));
        let (mut best, mut next) = ((f32::MAX, None), f32::MAX);
        for (k, b) in ends.filter(|(_, b)| can_meet(level, b.level)) {
            let apart = self.nodes.at(k.2).at.units_to(at);
            if !b.crossing.is_some_and(|o| c.goes_on(&o, apart)) {
                continue;
            }
            if apart < best.0 {
                (next, best) = (best.0, (apart, Some(*k)));
            } else {
                next = next.min(apart);
            }
        }
        best.1.filter(|_| next > 2.0 * best.0)
    }

    fn join(&mut self, a: u32, b: u32, there: u16, back: u16, tile: u16, levels: [u8; 2]) -> Option<()> {
        let next = [self.nodes.at(a).arm, self.nodes.at(b).arm];
        let l = self.links.push(Link { a, b, next, there, back, tile, levels })?;
        self.nodes.at_mut(a).arm = l;
        self.nodes.at_mut(b).arm = l;
        Some(())
    }

    fn need(&self, t: (u32, u32)) -> Need {
        let mid = Pt::new(t.0 as i32 * SIZE + SIZE / 2, t.1 as i32 * SIZE + SIZE / 2);
        let d = self.ends.iter().map(|e| e.units_to(mid)).fold(f32::MAX, f32::min) / SIZE as f32;
        // In a large city there is a proper street everywhere, and paths beside each of them.
        let all = d < self.plan.all && self.nodes.len() < CITY && self.plan.ends == Need::All;
        if self.whole.contains(&t) { self.plan.ends } else if all { Need::All } else if d < self.plan.proper { Need::Proper } else { Need::Through }
    }

    /// About how much memory it has taken so far.
    fn bytes(&self) -> usize {
        let small = self.have.len() + self.rim.len() + self.goals.len() + self.tiles.len();
        self.nodes.len() * (size_of::<Node>() + size_of::<(Metres, u32)>()) + self.links.len() * size_of::<Link>() + small * 24
    }

    fn load(&mut self, t: (u32, u32)) -> Result<(), &'static str> {
        if !self.have.insert(t) || self.within.as_ref().is_some_and(|w| !w.tiles.contains(&t)) {
            return Ok(());
        }
        let mut need = self.need(t);
        let mut r = self.shelf.get(t, need);
        if need == Need::All && r.as_ref().is_err_and(|e| *e == TOO_LITTLE) && !self.whole.contains(&t) {
            // Better without the footpaths there than no way at all.
            need = Need::Proper;
            r = self.shelf.get(t, need);
        }
        let Some(r) = r? else {
            self.gap |= self.shelf.missing(t, self.ends);
            return Ok(());
        };
        self.shelf.visited += 1;
        let kept = self.shelf.bytes();
        holds(User::Way, self.bytes() + kept);
        // What is on the shelf can be given back.
        self.left = (self.shelf.room)().saturating_add(kept);
        if self.have.len() > MOST_TILES {
            return Err(TOO_MANY);
        }
        if self.left <= SPARE {
            return Err(TOO_LITTLE);
        }
        self.tiles.push((t, need));
        self.take(&r, self.tiles.len() as u16 - 1).ok_or(TOO_LITTLE)
    }

    /// Adds a tile, without what does not matter for a way through it.
    fn take(&mut self, r: &Roads, tile: u16) -> Option<()> {
        let reach = 14.0 / self.scale;
        let (x, y) = (r.tiles[0].0 as i32 * SIZE, r.tiles[0].1 as i32 * SIZE);
        let inside = |p: Pt| (x - RIM * 8..x + SIZE + RIM * 8).contains(&p.x) && (y - RIM * 8..y + SIZE + RIM * 8).contains(&p.y);
        let onto: Vec<(Pt, f32)> = self.onto.iter().filter(|a| inside(a.0)).copied().collect();
        // A sparse track may cross the tile without having a point inside it.
        let reaches = |a: i32, b: i32, base| a.max(b) >= base - RIM * 8 && a.min(b) <= base + SIZE + RIM * 8;
        let closed: Vec<(Pt, Pt)> = self.closed.iter().filter(|(a, b)| reaches(a.x, b.x, x) && reaches(a.y, b.y, y)).copied().collect();
        // What it costs to get onto the route here.
        let goal = |p: Pt| onto.iter().filter(|a| a.0.units_to(p) < reach).map(|a| a.1).min_by(f32::total_cmp);
        let n = r.nodes.len();
        let goals: Vec<Option<f32>> = list(r.nodes.iter().map(|p| if onto.is_empty() { None } else { goal(*p) })).ok()?;
        let mut keep: Vec<bool> = list((0..n).map(|i| goals[i].is_some() || tiles_of(r.nodes[i]).nth(1).is_some())).ok()?;
        // Where the way begins or ends, whatever kind of place that is.
        self.known.iter().filter(|k| k.0 == r.tiles[0]).for_each(|k| keep[k.1 as usize] = true);
        let mut arms: Vec<u16> = list((0..n as u32).map(|i| r.arms(i).len() as u16)).ok()?;
        let mut gone: Vec<bool> = list(r.edges.iter().map(|e| e.a == e.b)).ok()?;
        for e in r.edges.iter().filter(|e| e.a == e.b) {
            arms[e.a as usize] -= 2;
        }
        // Dead ends, from their tips.
        for i in 0..n as u32 {
            let mut i = i;
            while arms[i as usize] == 1 && !keep[i as usize] {
                let Some(&e) = r.arms(i).iter().find(|e| !gone[**e as usize]) else { break };
                gone[e as usize] = true;
                arms[i as usize] = 0;
                let e = &r.edges[e as usize];
                i = if e.a == i { e.b } else { e.a };
                arms[i as usize] -= 1;
            }
        }
        let taste = self.who.taste;
        let real = |i: u32| keep[i as usize] || arms[i as usize] > 2;
        let mut id = filled(NONE, n)?;
        for i in (0..n as u32).filter(|i| real(*i)) {
            for &first in r.arms(i) {
                // Along the road until the next junction.
                let (mut e, mut at) = (first, i);
                let (mut there, mut back, mut any) = (0.0, 0.0, false);
                while !gone[e as usize] {
                    (gone[e as usize], any) = (true, true);
                    let x = &r.edges[e as usize];
                    let to = if x.a == at { x.b } else { x.a };
                    let factor = r.closure_factor(e, &closed);
                    there += r.cost(x, at, taste) * factor;
                    back += r.cost(x, to, taste) * factor;
                    at = to;
                    if real(at) {
                        break;
                    }
                    let Some(&next) = r.arms(at).iter().find(|e| !gone[**e as usize]) else { break };
                    e = next;
                }
                if !any || at == i || !real(at) {
                    continue;
                }
                for j in [i, at] {
                    if id[j as usize] == NONE {
                        id[j as usize] = self.node(r, j)?;
                    }
                }
                let (a, b) = (id[i as usize], id[at as usize]);
                if a == b {
                    continue;
                }
                self.join(a, b, short(there), short(back), tile, [r.levels[i as usize], r.levels[at as usize]])?;
            }
        }
        self.known.iter_mut().filter(|k| k.0 == r.tiles[0]).for_each(|k| k.2 = id[k.1 as usize]);
        for (i, g) in goals.iter().enumerate().filter_map(|(i, g)| Some((i, (*g)?))) {
            if id[i] != NONE {
                let e = self.goals.entry(id[i]).or_insert(f32::MAX);
                *e = e.min(g);
            }
        }
        Some(())
    }
}

impl Lead {
    /// The way itself, one tile after the other.
    pub(crate) fn trace(self, shelf: &mut Shelf, taste: Taste) -> Result<Traced, &'static str> {
        let mut mix = Mix::default();
        mix[self.first.sort] += self.first.metres;
        let mut pts = self.first.line;
        // With all the roads there are, the junctions are known.
        let all = self.first.need == Need::All && self.steps.iter().all(|s| s.need == Need::All);
        let mut joints = all.then(Vec::new);
        if self.steps.is_empty() && self.last.is_none() {
            return Ok(Traced { pts, mix, joints });
        }
        let first = shelf.get(self.first.tile, self.first.need)?.ok_or(LOST)?;
        // The tile, the edge one comes along, and the junction at its end.
        let mut before = (first, self.first.edge, self.first.node);
        let mut join = |before: &(Rc<Roads>, u32, u32), r: &Rc<Roads>, e: u32, n: u32, point: usize| -> Result<(), &'static str> {
            let Some(j) = &mut joints else { return Ok(()) };
            let same = before.0.tiles == r.tiles;
            let rim = tiles_of(r.nodes[n as usize]).nth(1).is_some();
            if same && !rim {
                if r.arms(n).len() > 2 {
                    push(j, (point, Joint::Known(r.tiles[0], n, before.1, e))).map_err(|_| TOO_LITTLE)?;
                }
            } else if same || before.0.arms(before.2).len() + r.arms(n).len() > 2 {
                push(j, (point, Joint::Seam)).map_err(|_| TOO_LITTLE)?;
            }
            Ok(())
        };
        for s in &self.steps {
            let r = if before.0.tiles[0] == s.tile && s.need == Need::All { before.0.clone() } else { shelf.get(s.tile, s.need)?.ok_or(LOST)? };
            for (e, n) in r.joining(s.from, s.to, s.levels, taste, &self.closed).ok_or(LOST)? {
                join(&before, &r, e, n, pts.len() - 1)?;
                let x = &r.edges[e as usize];
                x.add_to(&mut mix);
                let end = if x.a == n { x.b } else { x.a };
                crate::memory::room(&mut pts, r.line(e).count().saturating_sub(1)).map_err(|_| TOO_LITTLE)?;
                go_on(&mut pts, r.ridden(e, n));
                before = (r.clone(), e, end);
            }
        }
        if let Some(l) = self.last {
            let r = shelf.get(l.tile, l.need)?.ok_or(LOST)?;
            if l.metres > 0.0 {
                join(&before, &r, l.edge, l.node, pts.len() - 1)?;
                mix[l.sort] += l.metres;
                crate::memory::room(&mut pts, l.line.len().saturating_sub(1)).map_err(|_| TOO_LITTLE)?;
                go_on(&mut pts, l.line.into_iter().rev());
            }
        }
        Ok(Traced { pts, mix, joints })
    }
}

/// Adds the next piece of a way, which begins where the last one ended. At the edge of a tile it may begin a little farther
/// back, and nobody turns round there.
fn go_on(pts: &mut Vec<Pt>, mut piece: impl Iterator<Item = Pt>) {
    let (Some(from), Some(&last)) = (piece.next(), pts.last()) else { return };
    let (dx, dy) = from.delta(last);
    let over = dx * dx + dy * dy;
    let again = |q: &Pt| {
        let (x, y) = from.delta(*q);
        over > (SNAP * SNAP) * (UNIT * UNIT) as f32 && (0.0..over).contains(&(x * dx + y * dy))
    };
    pts.extend(piece.skip_while(again));
}

/// Roads so near to a place lead there or away from it, even if another one is nearer; and no more of them than this.
const BESIDE_M: f32 = 25.0;
const MOST_BESIDE: usize = 6;
/// Cost per metre from such a road to the place.
const ACROSS: f32 = 10.0;

/// Where one can get onto the roads near a place: the nearest road of each piece of the network around. And the tiles
/// that were looked at. Which of the pieces hang together shows only later. `leaving`: whether the way begins here.
fn gates(shelf: &mut Shelf, who: Rider, p: Pt, need: Need, max: f32, leaving: bool) -> Result<(Vec<Gate>, Vec<(u32, u32)>), &'static str> {
    let k = shelf.scale(p);
    let max = if shelf.rough { REACH } else { max };
    let d = (max / k) as i32;
    let (a, b) = (tile_at(Pt::new(p.x.saturating_sub(d), p.y.saturating_sub(d))), tile_at(Pt::new(p.x.saturating_add(d), p.y.saturating_add(d))));
    let tiles: Vec<(u32, u32)> = (a.0..=b.0).flat_map(|x| (a.1..=b.1).map(move |y| (x, y))).collect();
    // One tile after the other: the pieces of its network, numbered through, the nearest road of each, and what goes on
    // in the next tile.
    let mut found: Vec<(u32, f32, Gate)> = Vec::new();
    // Whoever comes along the other side of the street, or round the corner, is there as well. And the nearest road may be
    // a slip road that only leads away.
    let mut beside: Vec<(f32, Gate)> = Vec::new();
    let mut rim: Vec<(Pt, u32, u8)> = Vec::new();
    let mut first: Option<u32> = None;
    for t in &tiles {
        let Some(r) = shelf.get(*t, need)? else { continue };
        let mut of = r.networks().ok_or(TOO_LITTLE)?;
        let least = *first.get_or_insert(0);
        for ((n, at), level) in of.iter_mut().zip(&r.nodes).zip(&r.levels) {
            *n += least;
            if tiles.len() > 1 && tiles_of(*at).nth(1).is_some() {
                rim.push((*at, *n, *level));
            }
        }
        first = Some(least + of.len() as u32);
        let near = r.nearest(p, max, &of);
        if !shelf.rough {
            let others = r.all_near(p, BESIDE_M).into_iter().filter(|b| !near.values().any(|n| n.0 == b.0));
            beside.extend(others.map(|b| (b.1, gate(&r, need, who, p, b, leaving))));
        }
        found.extend(near.into_iter().map(|(n, b)| (n, b.1, gate(&r, need, who, p, b, leaving))));
    }
    if first.is_none() {
        return Err(NO_MAP);
    }
    let mut same: BTreeMap<u32, u32> = BTreeMap::new();
    let root = |same: &BTreeMap<u32, u32>, mut n: u32| {
        while let Some(m) = same.get(&n) {
            n = *m;
        }
        n
    };
    let far = (SNAP * UNIT as f32) as i32;
    rim.sort_unstable_by_key(|r| r.0.x);
    for (i, a) in rim.iter().enumerate() {
        for b in rim[i + 1..].iter().take_while(|b| b.0.x - a.0.x <= far).filter(|b| (b.0.y - a.0.y).abs() <= far) {
            let (x, y) = (root(&same, a.1), root(&same, b.1));
            if x != y && can_meet(a.2, b.2) {
                same.insert(x.max(y), x.min(y));
            }
        }
    }
    let mut best: BTreeMap<u32, (f32, Gate)> = BTreeMap::new();
    for (n, off, g) in found {
        let n = root(&same, n);
        if best.get(&n).is_none_or(|b| off < b.0) {
            best.insert(n, (off, g));
        }
    }
    beside.sort_by(|a, b| a.0.total_cmp(&b.0));
    Ok((best.into_values().map(|b| b.1).chain(beside.into_iter().take(MOST_BESIDE).map(|b| b.1)).collect(), tiles))
}

/// Getting onto the road `edge`, which is `off` metres away, `into` metres from its start.
fn gate(r: &Roads, need: Need, who: Rider, p: Pt, (edge, off, into): (u32, f32, f32), leaving: bool) -> Gate {
    let k = r.scale();
    let x = &r.edges[edge as usize];
    let feels = [x.a, x.b].map(|n| r.cost(x, n, who.taste) / x.metres.max(0.01));
    // Towards its first point one rides against the order of the points, and from there with it.
    let (first, last) = if leaving { (feels[1], feels[0]) } else { (feels[0], feels[1]) };
    let line: Vec<Pt> = r.line(edge).collect();
    let (j, _) = split(&line, into, k);
    // Riding off against the direction of travel means turning round first.
    let back = |q: Pt| who.course.map_or(0.0, |c| if turn(c, bearing(p, q)).abs() > 110.0 { 250.0 } else { 0.0 });
    let mut before = part(&line, 0.0, into, k);
    before.reverse();
    // Crossing the street to a door is less than getting onto a road from somewhere.
    let each = if !leaving && !r.rough && off < BESIDE_M { ACROSS } else { OFF[r.rough as usize] };
    let (off, rest) = (off * each, x.metres - into);
    let doors = [
        Door { node: x.a, cost: off + portion(into, first) + back(line[j]), metres: into, line: before },
        Door { node: x.b, cost: off + portion(rest, last) + back(line[j + 1]), metres: rest, line: part(&line, into, x.metres, k) },
    ];
    Gate { tile: r.tiles[0], need, edge, into, off, feels, sort: x.sort(), doors }
}
