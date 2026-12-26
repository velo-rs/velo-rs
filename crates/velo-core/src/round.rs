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
mod tests {
    use super::*;
    use crate::nav::{Navigator, State};
    use alloc::vec;

    fn at(e: f32, n: f32) -> Pt {
        let o = Pt::from_lat_lon(45.0, 6.0);
        let k = o.metres_per_unit();
        Pt::new(o.x + (e / k) as i32, o.y - (n / k) as i32)
    }
    /// Corners with a point every 20 m between them, and a turn at each corner.
    fn drawn(p: &[(f32, f32)]) -> Route {
        let (mut pts, mut cues) = (vec![], vec![]);
        for (k, w) in p.windows(2).enumerate() {
            if k > 0 {
                cues.push(Cue { point: pts.len() as u32, turn: Turn::Right, exit: 0, road: alloc::format!("Road {k}") });
            }
            let n = (libm::hypotf(w[1].0 - w[0].0, w[1].1 - w[0].1) / 20.0).max(1.0) as usize;
            pts.extend((0..n).map(|i| i as f32 / n as f32).map(|t| at(w[0].0 + (w[1].0 - w[0].0) * t, w[0].1 + (w[1].1 - w[0].1) * t)));
        }
        let l = p[p.len() - 1];
        pts.push(at(l.0, l.1));
        cues.push(Cue { point: pts.len() as u32 - 1, turn: Turn::Arrive, exit: 0, road: String::new() });
        let ele = (0..pts.len()).map(|i| 1000 + (i as i32 % 90) * 7).collect();
        Route::new("L".into(), pts, ele, cues)
    }
    fn square() -> Route {
        drawn(&[(0.0, 0.0), (0.0, 1000.0), (1500.0, 1000.0), (1500.0, 0.0), (0.0, 0.0)])
    }
    /// A kilometre from home to the loop.
    fn with_a_way_to_it() -> Route {
        drawn(&[(0.0, -1000.0), (0.0, 0.0), (0.0, 1000.0), (1500.0, 1000.0), (1500.0, 0.0), (6.0, 0.0), (6.0, -1000.0)])
    }
    fn rides(n: &mut Navigator, r: &Route, from: f32, metres: f32) -> Vec<crate::nav::Status> {
        let (mut v, mut d) = (vec![], 0.0);
        while d <= metres {
            let m = libm::fmodf(from + d + r.length(), r.length());
            let (a, b) = (place(r, m), place(r, (m + 4.0).min(r.length())));
            let j = libm::sinf(d) * 4.0;
            let p = Pt::new(a.x + (j / a.metres_per_unit()) as i32, a.y);
            v.push(n.update(p, Some(crate::geo::bearing(a, b)), 6.0));
            d += 6.0;
        }
        v
    }

    #[test]
    fn drift_onto_a_parallel_road_does_not_move_the_start_of_a_loop() {
        // The last 320 m run north beside the first road, then round the block.
        let r = drawn(&[(0.0, 0.0), (0.0, 1000.0), (-1000.0, 1000.0), (-1000.0, -500.0),
            (10.0, -500.0), (10.0, 100.0), (110.0, 100.0), (110.0, 0.0), (0.0, 0.0)]);
        let mut n = Navigator::new(r);
        for _ in 0..5 {
            n.update(at(0.0, 0.0), None, 0.0);
        }
        for y in (5..=100).step_by(5) {
            let drift = if (30..=85).contains(&y) { 9.0 } else { 0.0 };
            let s = n.update(at(drift, y as f32), Some(0.0), 5.0);
            assert!((s.along - y as f32).abs() < 15.0, "after {y} m: {s:?}");
        }
        assert_eq!(n.renewed, 0);
    }

    #[test]
    fn loops_are_told_from_other_routes() {
        assert_eq!(round(&square()), Some(Round { from: 0.0, to: square().length() }));
        let r = with_a_way_to_it();
        let o = round(&r).unwrap();
        assert!((o.from - 1000.0).abs() < 60.0 && (r.length() - o.to - 1000.0).abs() < 60.0, "{o:?} of {}", r.length());
        // There and back on one road, and from one place to another.
        assert_eq!(round(&drawn(&[(0.0, 0.0), (3000.0, 0.0), (0.0, 8.0)])), None);
        assert!(closed(&drawn(&[(0.0, 0.0), (3000.0, 0.0), (0.0, 8.0)])) && !closed(&drawn(&[(0.0, 0.0), (3000.0, 0.0)])));
        assert_eq!(round(&drawn(&[(0.0, 0.0), (3000.0, 0.0)])), None);
        // Round the block with the children, as recorded: it ends some metres from where it began. A longer gap is a part of it.
        let block = |gap: f32| drawn(&[(0.0, 0.0), (0.0, 120.0), (120.0, 120.0), (120.0, 0.0), (gap, 0.0)]);
        assert!(closed(&block(0.0)) && closed(&block(26.0)) && !closed(&block(34.0)));
    }

    #[test]
    fn nearly_a_loop_is_none_but_is_ridden_from_its_start() {
        let km = |p: &[(f32, f32)]| drawn(&p.iter().map(|p| (p.0 * 1000.0, p.1 * 1000.0)).collect::<Vec<_>>());
        assert!(nearly(&km(&[(0.0, 0.0), (0.0, 5.0), (5.0, 5.0), (5.0, -1.0), (0.5, -1.0)])));
        assert!(!nearly(&square()), "this is one");
        assert!(!nearly(&km(&[(0.0, 0.0), (0.0, 5.0), (5.0, 5.0)])), "somewhere else");
        assert!(nearly(&km(&[(0.0, 0.0), (0.0, 0.6), (0.2, 0.6), (0.2, 0.0)])), "round a few blocks it is the same");
        assert!(!nearly(&km(&[(0.0, 0.0), (0.0, 0.1), (0.1, 0.1)])), "round a corner is no round");
    }
    #[test]
    fn it_can_begin_anywhere() {
        let r = square();
        let b = begun_at(&r, round(&r).unwrap(), 1700.0).unwrap();
        assert!((b.length() - r.length()).abs() < 2.0 && b.ele.len() == b.pts.len());
        assert!(b.pts[0].units_to(*b.pts.last().unwrap()) < 5.0);
        // The corners in the order in which they come now, with the old start between them.
        let c: Vec<(Turn, &str)> = b.cues.iter().map(|c| (c.turn, c.road.as_str())).collect();
        assert_eq!(c, [(Turn::Right, "Road 2"), (Turn::Right, "Road 3"), (Turn::Right, ""), (Turn::Right, "Road 1"), (Turn::Arrive, "")]);
        assert!((b.dist[b.cues[2].point as usize] - 3300.0).abs() < 2.0, "the old start: {}", b.dist[b.cues[2].point as usize]);
        // Without the way to it: straight on where that branches off.
        let r = with_a_way_to_it();
        let b = begun_at(&r, round(&r).unwrap(), 3000.0).unwrap();
        assert!((b.length() - 5000.0).abs() < 130.0, "{}", b.length());
        assert_eq!(b.cues.len(), 5, "{:?}", b.cues);
        for d in [0.0, 1000.0, 4990.0] {
            assert!(begun_at(&square(), Round { from: 0.0, to: 5000.0 }, d).unwrap().length() > 4990.0);
        }
    }

    #[test]
    fn joined_halfway_it_goes_all_the_way_round() {
        let r = square();
        for from in [600.0, 1700.0, 4200.0, 4880.0] {
            let mut n = Navigator::new(r.clone());
            let s = rides(&mut n, &r, from, 5000.0);
            assert!((s[30].remaining - 4820.0).abs() < 40.0, "from {from}: {} to go", s[30].remaining);
            let end = s.iter().position(|s| s.state == State::Finished).unwrap_or(0) as f32 * 6.0;
            assert!((4940.0..=5000.0).contains(&end), "from {from}: over after {end}");
            assert!(s.iter().skip(3).all(|s| s.state != State::Off && !s.backwards));
            assert!(s.iter().skip(12).collect::<Vec<_>>().windows(2).all(|w| w[1].remaining - w[0].remaining < 12.0), "from {from}");
        }
    }

    /// From where a loop comes past its own start again, some take the first part of it and some the later one.
    #[test]
    fn a_loop_that_passes_its_start_halfway_is_ridden_whole_either_way() {
        // Across the road at the start, and 70 m from it.
        let eight = drawn(&[(0.0, 0.0), (0.0, 1000.0), (-1000.0, 1000.0), (-1000.0, -70.0), (1000.0, -70.0), (1000.0, -1000.0), (0.0, -1000.0), (0.0, 0.0)]);
        // For 200 m on the same road, in the same direction. Only then do they part.
        let shared = drawn(&[(0.0, 0.0), (0.0, 1000.0), (1000.0, 1000.0), (1000.0, -500.0), (12.0, -500.0), (12.0, 200.0), (-1000.0, 200.0), (-1000.0, -1000.0), (0.0, -1000.0), (0.0, 0.0)]);
        for (r, halfway) in [(eight, 4070.0), (shared, 4988.0)] {
            let l = r.length();
            for from in [0.0, halfway] {
                let mut n = Navigator::new(r.clone());
                let s = rides(&mut n, &r, from, l + 200.0);
                let (left, end) = (s[80].remaining, s.iter().position(|s| s.state == State::Finished).unwrap_or(0) as f32 * 6.0);
                assert!((left - (l - 480.0)).abs() < 60.0, "from {from} of {l}: {left} to go after 480 m");
                assert!((end - l).abs() < 60.0, "from {from} of {l}: over after {end}");
                assert!(s.iter().filter(|s| s.state == State::Off || s.backwards).count() < 4, "from {from} of {l}");
            }
        }
    }

    #[test]
    fn all_of_it_is_ridden_though_it_passes_home_on_the_way() {
        // Four kilometres each side, drawn from a corner, and home beside the middle of it.
        let r = drawn(&[(0.0, 0.0), (4000.0, 0.0), (4000.0, 4000.0), (0.0, 4000.0), (0.0, 0.0)]);
        let (o, l) = (round(&r).unwrap(), r.length());
        let home = Some(at(4000.0, 4100.0));
        // Onto it a little before its start: that is where it ends again.
        assert_eq!(begins(&r, o, home, l - 100.0, l - 20.0), Some(l - 100.0));
        assert_eq!(begins(&r, o, home, -100.0, 20.0), Some(l - 100.0));
        // Onto it far beyond home: the part before that is not to be left out.
        assert_eq!(begins(&r, o, home, l * 0.9, l * 0.91), Some(l * 0.9));
        // A little beyond home it ends there.
        let end = begins(&r, o, home, l * 0.6, l * 0.61).unwrap();
        assert!((end - l * 0.5).abs() < 50.0, "{end}");
        // Home shortly before the start, but led to the start: all of it.
        let home = Some(at(100.0, 2000.0));
        assert_eq!(begins(&r, o, home, l - 100.0, l - 20.0), Some(l - 100.0));
    }

    #[test]
    fn it_ends_at_home_if_it_passes_there() {
        let r = square();
        // They live at 2.0 km, and take another road to 2.6 km.
        let mut n = Navigator::new(r.clone());
        n.set_off(place(&r, 2000.0));
        let s = rides(&mut n, &r, 2600.0, 4400.0);
        assert!((s[30].remaining - 4220.0).abs() < 60.0, "{}", s[30].remaining);
        assert_eq!(s.last().unwrap().state, State::Finished);
        // At the start of the drawing: nothing changes, although they come onto it later.
        let mut n = Navigator::new(r.clone());
        n.set_off(place(&r, 0.0));
        let s = rides(&mut n, &r, 1200.0, 3790.0);
        assert!((s[30].remaining - 3620.0).abs() < 40.0 && s.last().unwrap().state == State::Finished);
        assert_eq!(n.renewed, 0);
    }

    #[test]
    fn another_round_and_then_home() {
        let r = square();
        let mut n = Navigator::new(r.clone());
        let s = rides(&mut n, &r, 0.0, 10_400.0);
        assert_eq!(n.rounds, 2);
        assert!(s.iter().skip(3).all(|s| s.state != State::Off), "nobody is lost at the start of a round");
        assert!((s.last().unwrap().along - 400.0).abs() < 20.0);
        // They turn off soon after: that is no mistake, the ride is over.
        let mut last = *s.last().unwrap();
        for i in 0..60 {
            last = n.update(at(-6.0 * i as f32, 400.0), Some(270.0), 6.0);
            assert!(last.state != State::Off, "after {} m", i * 6);
        }
        assert!(last.state == State::Finished && last.arrived && last.off_by > 150.0);
    }

    #[test]
    fn standing_at_the_start_is_not_the_end() {
        let r = square();
        for (e, n0) in [(-8.0, 3.0), (20.0, -4.0), (3.0, 10.0), (30.0, 5.0)] {
            let mut n = Navigator::new(r.clone());
            for _ in 0..30 {
                assert!(n.update(at(e, n0), None, 0.0).state != State::Finished);
            }
            let s = rides(&mut n, &r, 0.0, 4999.0);
            assert!(s[..800].iter().all(|s| !matches!(s.state, State::Finished | State::Off)), "from {e}, {n0}");
            assert_eq!(s.last().unwrap().state, State::Finished);
        }
    }

    #[test]
    fn home_by_another_road_is_the_end_too() {
        let r = square();
        let mut n = Navigator::new(r.clone());
        rides(&mut n, &r, 0.0, 3200.0);
        // Diagonally across the fields to the start, and a bit past it along the first road.
        let mut s = *n.status().unwrap();
        for i in 0..=250 {
            let t = i as f32 / 250.0;
            s = n.update(at(1500.0 * (1.0 - t), 300.0 * (1.0 - t)), Some(259.0), 6.0);
        }
        assert!(s.state == State::Finished && s.arrived, "{s:?}");
    }
}
