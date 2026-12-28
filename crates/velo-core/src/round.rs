//! Routes that end where they begin. Whoever rides a loop may begin anywhere on it, and then it is over where
//! they came onto it, not where somebody once began to draw it. Often a loop hangs on a stretch that is ridden
//! out and back, from home to where the loop proper begins: that is left out when one begins on the loop.
use crate::memory::exactly;
use crate::geo::Pt;
use crate::route::{bend, Cue, Route, Turn};
use alloc::{string::String, vec::Vec};

/// The ends of a recorded ride are this far apart at most: the receiver needs its time, and some hide their home. On a short
/// round it is less, but never less than the receiver errs.
pub(crate) const GAP_M: f32 = 150.0;
const ERROR_M: f32 = 30.0;
/// Nobody goes round anything shorter.
const SHORT_M: f32 = 300.0;
/// The two lanes of one road.
const SAME_ROAD_M: f32 = 20.0;
/// Out and back may differ for so long, as at a roundabout.
const APART_M: f32 = 90.0;
/// So much of a loop is its beginning, and as much its end.
const BEGIN_M: f32 = 1000.0;
/// What is so near to where somebody sets off is at their door.
const DOOR_M: f32 = 300.0;
/// Turns so near the seam belong to the way that is not ridden.
const SEAM_M: f32 = 25.0;

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Round {
    /// The loop proper, in metres from the start. Before and after it lies the stretch that is ridden twice.
    pub from: f32,
    pub to: f32,
}

/// Whether the end is where the start is.
pub fn closed(r: &Route) -> bool {
    let (Some(a), Some(b)) = (r.pts.first(), r.pts.last()) else { return false };
    let l = r.length();
    l > SHORT_M && a.units_to(*b) * a.metres_per_unit() <= GAP_M.min((l * 0.05).max(ERROR_M))
}

/// Whether it ends not far from where it begins, compared with its length: whoever rides it lives nearer to its end
/// than to most of it, and still wants to ride all of it.
pub fn nearly(r: &Route) -> bool {
    let (Some(a), Some(b)) = (r.pts.first(), r.pts.last()) else { return false };
    let l = r.length();
    l > SHORT_M && !closed(r) && a.units_to(*b) * a.metres_per_unit() <= (l * 0.15).max(SHORT_M.min(l * 0.35)).min(10_000.0)
}

/// `None` for a route that leads somewhere else, or back on the road it came by.
pub fn round(r: &Route) -> Option<Round> {
    if !closed(r) {
        return None;
    }
    let l = r.length();
    let near = SAME_ROAD_M / r.pts[0].metres_per_unit();
    // From both ends towards each other, for as long as it is the same road.
    let (mut out, mut back, mut good) = (0.0f32, 0.0f32, (0.0f32, 0.0f32));
    while out + back < l {
        out += 15.0;
        let p = place(r, out);
        // How far the way back has come by then: about as far, give or take a little each time.
        let mut best = (f32::MAX, back);
        for k in 0..12 {
            let e = back + k as f32 * 5.0;
            let d = place(r, (l - e).max(0.0)).units_to(p);
            if d < best.0 {
                best = (d, e);
            }
        }
        if best.0 <= near {
            back = best.1;
            good = (out, back);
        } else {
            back += 15.0;
            if out - good.0 > APART_M {
                break;
            }
        }
    }
    let o = Round { from: good.0.min(l), to: (l - good.1).max(0.0) };
    // A short piece at the start is the crossing where both ends lie, and no stretch of its own.
    let o = if o.from < 60.0 { Round { from: 0.0, to: l } } else { o };
    (o.to - o.from > (l * 0.4).max(500.0)).then_some(o)
}

pub(crate) fn place(r: &Route, d: f32) -> Pt {
    let (i, t) = piece(r, d);
    r.pts[i - 1].lerp(r.pts[i], t)
}
fn piece(r: &Route, d: f32) -> (usize, f32) {
    let i = r.dist.partition_point(|x| *x <= d).clamp(1, r.dist.len() - 1);
    (i, ((d - r.dist[i - 1]) / (r.dist[i] - r.dist[i - 1]).max(0.01)).clamp(0.0, 1.0))
}

/// The loop alone, begun and ended `at` so many metres from the start of the route.
/// `None` if there is no memory for another one.
pub fn begun_at(r: &Route, o: Round, at: f32) -> Option<Route> {
    let at = at.clamp(o.from, o.to);
    let heights = r.has_heights();
    let (mut pts, mut ele): (Vec<Pt>, Vec<i32>) = (Vec::new(), Vec::new());
    exactly(&mut pts, r.pts.len() + 4).ok()?;
    exactly(&mut ele, if heights { r.pts.len() + 4 } else { 0 }).ok()?;
    let mut cues: Vec<Cue> = Vec::with_capacity(r.cues.len() + 1);
    let mut seam = None;
    for (k, (from, to)) in [(at, o.to), (o.from, at)].into_iter().enumerate() {
        if to - from < 1.0 {
            continue;
        }
        if k == 1 && !pts.is_empty() {
            seam = Some(pts.len() - 1);
        }
        let mut add = |p: Pt, e: i32| {
            // The same place twice has no direction.
            if pts.last() != Some(&p) {
                pts.push(p);
                if heights {
                    ele.push(e);
                }
            }
            pts.len() - 1
        };
        let end = |d: f32| {
            let (i, t) = piece(r, d);
            (r.pts[i - 1].lerp(r.pts[i], t), if heights { r.ele[i - 1] + ((r.ele[i] - r.ele[i - 1]) as f32 * t) as i32 } else { 0 })
        };
        let (p, e) = end(from);
        add(p, e);
        let (first, last) = (r.dist.partition_point(|x| *x <= from), r.dist.partition_point(|x| *x < to));
        let mut c = r.cues.partition_point(|c| (c.point as usize) < first);
        for i in first..last {
            let n = add(r.pts[i], if heights { r.ele[i] } else { 0 });
            while let Some(q) = r.cues.get(c).filter(|q| q.point as usize <= i) {
                c += 1;
                // Where the stretch to the loop branches off, the way is another one now.
                let cut = o.from > 0.0 && (r.dist[i] < o.from + SEAM_M || r.dist[i] > o.to - SEAM_M);
                if q.turn != Turn::Arrive && !cut {
                    cues.push(Cue { point: n as u32, ..q.clone() });
                }
            }
        }
        let (p, e) = end(to);
        add(p, e);
    }
    let mut n = Route::new(r.name.clone(), pts, ele, cues);
    if let Some(i) = seam.filter(|i| *i > 0 && *i + 1 < n.pts.len()) {
        // The ends of a recorded ride do not meet, and the line between them is no road.
        let gap = place(r, o.to).units_to(place(r, o.from)) * n.pts[i].metres_per_unit();
        let angle = bend(&n.pts, &n.dist, i, 18.0);
        // No map is asked here whether there is a crossing. A clear turn is told, a bend of the road is not.
        if gap < 30.0 && angle.abs() > 45.0 {
            let road = r.cues.iter().find(|c| o.from > 0.0 && (r.dist[c.point as usize] - o.from).abs() < SEAM_M);
            let c = Cue { point: i as u32, turn: Turn::from_angle(angle), exit: 0, road: road.map_or(String::new(), |c| c.road.clone()) };
            let k = n.cues.partition_point(|x| x.point < c.point);
            n.cues.insert(k, c);
        }
    }
    n.cues.push(Cue { point: n.pts.len() as u32 - 1, turn: Turn::Arrive, exit: 0, road: String::new() });
    Some(n)
}

/// Neither the first part of a loop nor the last.
pub fn later(r: &Route, along: f32) -> bool {
    (BEGIN_M..r.length() - BEGIN_M).contains(&along)
}
/// Whether somebody who set off at its start, and seems to be on a later part of it, may as well be on its first one, which is
/// right beside that.
pub fn unclear(r: &Route, home: Option<Pt>, along: f32) -> bool {
    let k = r.pts[0].metres_per_unit();
    let near = |p: Pt, d: f32, m: f32| place(r, d).units_to(p) * k < m;
    later(r, along) && home.is_some_and(|h| near(h, 0.0, DOOR_M)) && (0..=(BEGIN_M / 20.0) as usize).any(|i| near(place(r, along), i as f32 * 20.0, 60.0))
}

/// Where a loop begins for somebody who set off at `home`, came onto it at `joined`, and is on it at `along`.
/// `None` if that is where it was drawn from.
pub fn begins(r: &Route, o: Round, home: Option<Pt>, joined: f32, along: f32) -> Option<f32> {
    // On the stretch that leads to it or back from it.
    if along < o.from || along > o.to {
        return None;
    }
    let l = r.length();
    // Over the start by now: they came onto it just before that.
    let joined = if joined < -15.0 { l + joined } else { joined.max(0.0) };
    let k = r.pts[0].metres_per_unit();
    let far = |p: Pt| home.map_or(f32::MAX, |h| h.units_to(p) * k);
    if far(r.pts[0]) < DOOR_M {
        // Home is where it ends. Unless they have only just begun, a little before the start. Or it passes their door once more,
        // and they ride that part of it first: then there is as much of it left as for everybody else.
        let again = later(r, joined) && far(place(r, joined)) < DOOR_M;
        return (joined > l * 0.5 && l - joined < BEGIN_M || again).then_some(joined);
    }
    // From the next car park.
    if joined < 300.0 {
        return None;
    }
    // The same a little before the start.
    if l - joined < 300.0 {
        return Some(joined.clamp(o.from, o.to));
    }
    // It passes their door: there it ends, though they took another road at first. But not if that leaves out much of it.
    if far(place(r, joined)) < DOOR_M {
        return Some(joined.clamp(o.from, o.to));
    }
    let all = o.to - o.from;
    let door = (0..=(all / 25.0) as usize).map(|i| o.from + i as f32 * 25.0).min_by(|a, b| far(place(r, *a)).total_cmp(&far(place(r, *b))));
    let door = door.filter(|d| far(place(r, *d)) < DOOR_M && libm::fmodf(joined - d + all, all) < all * 0.25);
    Some(door.unwrap_or(joined).clamp(o.from, o.to))
}

#[cfg(test)]
mod tests;
