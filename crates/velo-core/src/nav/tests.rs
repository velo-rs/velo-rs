use super::*;
use crate::route::Cue;
use alloc::{string::String, vec, vec::Vec};

/// Points given in metres east and north of a fixed place.
fn at(e: f32, n: f32) -> Pt {
    let o = Pt::from_lat_lon(45.0, 6.0);
    let k = o.metres_per_unit();
    Pt::new(o.x + (e / k) as i32, o.y - (n / k) as i32)
}
fn route(p: &[(f32, f32)], cues: &[(u32, Turn)]) -> Route {
    // Points every ~20 m, like a real track.
    let mut pts = Vec::new();
    let mut index = Vec::new();
    for w in p.windows(2) {
        index.push(pts.len() as u32);
        let n = (libm::hypotf(w[1].0 - w[0].0, w[1].1 - w[0].1) / 20.0).max(1.0) as usize;
        for i in 0..n {
            let t = i as f32 / n as f32;
            pts.push(at(w[0].0 + (w[1].0 - w[0].0) * t, w[0].1 + (w[1].1 - w[0].1) * t));
        }
    }
    index.push(pts.len() as u32);
    pts.push(at(p[p.len() - 1].0, p[p.len() - 1].1));
    let cues = cues.iter().map(|&(i, turn)| Cue { point: index[i as usize], turn, exit: 0, road: String::new() }).collect();
    Route::new("t".into(), pts, vec![], cues)
}
/// Rides the corners at 6 m/s with one fix a second and returns every status.
fn ride(n: &mut Navigator, p: &[(f32, f32)]) -> Vec<Status> {
    let mut out = vec![];
    for w in p.windows(2) {
        let (dx, dy) = (w[1].0 - w[0].0, w[1].1 - w[0].1);
        let len = libm::hypotf(dx, dy);
        let course = crate::geo::bearing_of(dx, -dy);
        let mut d = 0.0;
        while d < len {
            // A few metres of repeatable GPS wander.
            let j = libm::sinf((out.len() as f32) * 1.7) * 4.0;
            out.push(n.update(at(w[0].0 + dx * d / len + j, w[0].1 + dy * d / len - j), Some(course), 6.0));
            d += 6.0;
        }
    }
    out
}

/// Seconds in which the rider was not on the route.
fn lost(s: &[Status]) -> usize {
    s.iter().filter(|s| matches!(s.state, State::Off | State::Joining)).count()
}

/// Somebody who waits: the position wanders about, with a speed and a direction now and then.
fn wait(n: &mut Navigator, at_: (f32, f32), seconds: u32) -> Vec<Status> {
    (0..seconds)
        .map(|i| {
            let (s, c) = crate::geo::sin_cos_deg(i as f32 * 77.0);
            n.update(at(at_.0 + s * 7.0, at_.1 + c * 6.0), Some((i * 131 % 360) as f32), if i % 4 < 2 { 2.0 } else { 0.4 })
        })
        .collect()
}

/// Somebody who rides round and round in the car park until the others are there.
fn circle(n: &mut Navigator, at_: (f32, f32), across: f32, seconds: u32) -> Vec<Status> {
    let v = 3.0;
    (0..seconds)
        .map(|i| {
            let a = v * i as f32 / (across / 2.0) * 57.3;
            let (s, c) = crate::geo::sin_cos_deg(a);
            n.update(at(at_.0 - c * across / 2.0, at_.1 + s * across / 2.0), Some(crate::geo::norm360(a)), v)
        })
        .collect()
}

#[test]
fn nothing_of_a_loop_is_over_before_somebody_sets_off() {
    // As rides are recorded: the end is some metres from the start, or the record goes on past the door.
    for (side, gap) in [(120.0, 0.0), (120.0, 25.0), (400.0, 12.0), (400.0, -30.0), (2000.0, 25.0), (2000.0, -30.0), (2000.0, 90.0)] {
        let ring = [(0.0, 0.0), (0.0, side), (side, side), (side, 0.0), (gap, 0.0)];
        let r = route(&ring, &[(1, Turn::Right), (2, Turn::Right), (3, Turn::Right), (4, Turn::Arrive)]);
        let total = r.length();
        for home in [(0.0, 0.0), (gap, 0.0), (40.0, 8.0), (-25.0, -45.0), (60.0, 0.0)] {
            let mut n = Navigator::new(r.clone());
            let mut s = wait(&mut n, home, 150);
            // To the start, which may be along the last metres of the loop.
            s.extend(ride(&mut n, &[home, (0.0, 0.0)]));
            for s in &s {
                let last = s.next.is_some_and(|(i, _)| i == 3);
                assert!(s.state != State::Finished && !s.arrived && !last && s.remaining > total * 0.95 && s.along < 80.0, "{side}, {gap}, from {home:?}: {s:?}");
            }
            // Then all of it, and at the end of it that is said once.
            let s = ride(&mut n, &ring);
            let ends = s.windows(2).filter(|w| w[1].arrived && !w[0].arrived).count();
            // One that was begun a little before its start ends there, and what is left is the next round.
            let over = s.last().unwrap().arrived && n.rounds == 0 || home.0 > 30.0 && n.route.pts[0] != r.pts[0];
            assert!(over && ends == 1, "{side}, {gap}, from {home:?}: {ends} ends, {} rounds, {:?}", n.rounds, s.last());
            assert!(s[..s.len() / 2].iter().all(|s| !s.arrived), "{side}, {gap}, from {home:?}");
        }
    }
}

#[test]
fn going_round_in_circles_until_the_others_are_there_is_no_ride() {
    // A loop, a small one, and a road out and back.
    let (loops, back) = ([400.0, 2000.0].map(|s| vec![(0.0, 0.0), (0.0, s), (s, s), (s, 0.0), (0.0, 0.0)]), vec![(0.0, 0.0), (0.0, 3000.0), (8.0, 3000.0), (8.0, 0.0)]);
    for line in loops.into_iter().chain([back]) {
        let r = route(&line, &[(line.len() as u32 - 1, Turn::Arrive)]);
        let total = r.length();
        for (home, across) in [(0.0, 0.0), (20.0, 5.0), (30.0, -10.0), (-10.0, 20.0)].into_iter().flat_map(|h| [10.0, 25.0, 60.0].map(|d| (h, d))) {
            let mut n = Navigator::new(r.clone());
            for (i, s) in circle(&mut n, home, across, 600).iter().enumerate() {
                assert!(s.state != State::Finished && !s.arrived && s.remaining > total - 130.0, "{total}: {across} m across at {home:?}, {i} s: {s:?}");
            }
            assert!(!n.begun() || across > 20.0 || n.round.is_none(), "{total}: {across} m across at {home:?}");
            let s = ride(&mut n, &line);
            let half = &s[s.len() / 2];
            assert!((half.remaining - total / 2.0).abs() < 130.0 && !half.arrived, "{total}, {across}, {home:?}: {half:?}");
            assert!(s[s.len() - 25..].iter().any(|s| s.arrived), "{total}, {across}, {home:?}: {:?}", s.last());
        }
    }
}

#[test]
fn whoever_waits_where_the_record_went_to_and_fro_has_not_set_off() {
    // It ends with a round through the yard, so near to each other that the unit cannot tell where in it they are.
    for (deep, wide) in [(26.0, 0.0), (26.0, 6.0), (45.0, 9.0), (12.0, 12.0)] {
        let ring = [(0.0, 0.0), (0.0, 2000.0), (2000.0, 2000.0), (2000.0, 0.0), (0.0, 0.0), (-deep, 0.0), (-deep, -wide), (0.0, -wide)];
        for home in [(0.0, 0.0), (-10.0, -3.0), (-20.0, -5.0), (6.0, -8.0)] {
            let mut n = Navigator::new(route(&ring, &[]));
            let total = n.route.length();
            let s = wait(&mut n, home, 400);
            assert!(s.iter().all(|s| s.state != State::Finished && s.remaining > total - 1.0) && !n.begun(), "{deep}, {wide}, {home:?}: {:?}", s.last());
        }
    }
}

#[test]
fn whoever_joins_the_route_further_on_need_not_go_to_its_start() {
    // Twenty kilometres, which are begun in the first part or behind it.
    let line = [(0.0, 0.0), (0.0, 20_000.0)];
    for (from, within) in [(600.0, 160.0), (1800.0, 420.0)] {
        // Nobody leads them there, or somebody did until they came onto the route. Or they have been there before.
        for (guided, before) in [(false, false), (true, false), (false, true)] {
            let mut n = Navigator::new(route(&line, &[]));
            if before {
                ride(&mut n, &[(-300.0, 0.0), (0.0, 0.0)]);
                n.at_start();
            }
            n.to_start = true;
            n.guided = guided;
            ride(&mut n, &[(-900.0, from), (0.0, from)]);
            assert!(n.to_start);
            n.guided = false;
            let mut on = None;
            for y in (0..1000).step_by(6) {
                let y = y as f32;
                let s = n.update(at(0.0, from + y), Some(0.0), 6.0);
                let it_is = !n.to_start && s.state == State::On && !n.seeks_start() && (s.along - from - y).abs() < 30.0;
                on = if it_is { on.or(Some(y)) } else { None };
            }
            assert!(on.is_some_and(|on| on < within), "{from}, {guided}, {before}: after {on:?} m");
        }
        // Whoever goes to the start along the route itself, as they are told, does want to go there.
        let mut n = Navigator::new(route(&line, &[]));
        (n.to_start, n.guided) = (true, true);
        ride(&mut n, &[(0.0, from + 900.0), (0.0, from)]);
        assert!(n.to_start, "{from}");
    }
}

#[test]
fn a_corner_where_two_parts_of_a_loop_part_does_not_settle_which_it_is() {
    // It comes twice through the same street, sixty metres long, and turns left at its end first and right later.
    let ring = [
        (0.0, 0.0), (0.0, 1500.0), (60.0, 1500.0), (60.0, 3000.0), (-1500.0, 3000.0), (-1500.0, 1500.0), (0.0, 1500.0), (60.0, 1500.0), (60.0, 0.0), (0.0, 0.0),
    ];
    // The receiver is some metres off just at the corner, on the side of the wrong one.
    for (side, way) in [(-1.0, [(60.0, 1500.0), (60.0, 2500.0)]), (1.0, [(60.0, 1500.0), (60.0, 500.0)])] {
        for off in [0.0, 6.0, 10.0] {
            let mut n = Navigator::new(route(&ring, &[]));
            let total = n.route.length();
            for x in (5..=54).step_by(7) {
                n.update(at(x as f32, 1500.0 + side * off * x as f32 / 54.0), Some(90.0), 6.5);
            }
            n.update(at(60.0, 1500.0 + side * off), Some(90.0), 6.5);
            let s = ride(&mut n, &way);
            assert!(s.iter().all(|s| s.state == State::On), "{side}, {off}: {:?}", s.iter().find(|s| s.state != State::On));
            assert!(n.begun() && (s.last().unwrap().remaining - total + 1000.0).abs() < 90.0, "{side}, {off}: {:?} of {total}", s.last());
        }
    }
}

#[test]
fn a_kink_in_a_street_ridden_both_ways_does_not_make_a_loop_shorter() {
    // From far away along a street with a kink, round a village, and back on the same street.
    let kink = [(6.0, -5.0), (-4.0, 3.0), (-8.0, 9.0), (-10.0, -14.0), (-20.0, -110.0)];
    let village = [(-20.0, -1500.0), (-1500.0, -1500.0), (-1500.0, -4000.0), (1500.0, -4000.0), (1500.0, -1500.0), (-20.0, -1500.0)];
    let back = [(1500.0, 0.0), (5000.0, 0.0), (5000.0, 3000.0)];
    let ring: Vec<_> = [(5000.0, 3000.0), (1500.0, 3000.0), (1500.0, 0.0)].into_iter().chain(kink).chain(village).chain(kink.into_iter().rev()).chain(back).collect();
    let r = route(&ring, &[]);
    // They set off shortly before the kink. Behind it, the way back fits a position that is some metres off better for a moment.
    for (before, e, n_) in (30..=62).step_by(4).flat_map(|b| [9.0, 12.0].map(|e| (b, e))).flat_map(|(b, e)| [-4.0, 0.0, 4.0].map(|n| (b as f32, e, n))) {
        let mut n = Navigator::new(r.clone());
        for i in 0..70 {
            let (m, off) = (i as f32 * 6.5, (i as f32 / 5.0).min(1.0));
            let seg = r.dist.partition_point(|d| *d <= 7994.0 - before + m) - 1;
            let (a, b, part) = (r.pts[seg], r.pts[seg + 1], (7994.0 - before + m - r.dist[seg]) / (r.dist[seg + 1] - r.dist[seg]));
            let (p, k) = (a.lerp(b, part), a.metres_per_unit());
            let s = n.update(Pt::new(p.x + (e * off / k) as i32, p.y - (n_ * off / k) as i32), Some(bearing(a, b)), 6.5);
            assert!(i < 2 || s.remaining > r.length() - m - 130.0 && s.state == State::On, "{before} m before, {e} and {n_} off, after {m} m: {s:?}");
        }
        assert!(n.begun());
    }
}

#[test]
fn a_route_is_always_somewhere() {
    // Out and back. On the way back the rider leaves it for a road beside it, and goes the other way there for a while.
    let line = [(0.0, 0.0), (0.0, 5000.0), (15.0, 5000.0), (15.0, 0.0)];
    let mut n = Navigator::new(route(&line, &[]));
    let mut s = ride(&mut n, &[(0.0, 0.0), (0.0, 5000.0), (15.0, 5000.0), (15.0, 3000.0), (300.0, 3000.0)]);
    s.extend(ride(&mut n, &[(300.0, 3000.0), (300.0, 4200.0), (300.0, 1000.0), (15.0, 1000.0), (15.0, 0.0)]));
    let most = s.iter().map(|s| s.off_by).fold(0.0, f32::max);
    assert!(most < 400.0, "{most} m off");
    assert!(s.last().unwrap().arrived);
    // Also while only its first part counts, for somebody who is far from that.
    let mut n = Navigator::new(route(&[(0.0, 0.0), (0.0, 9000.0), (9000.0, 9000.0), (9000.0, 200.0), (300.0, 200.0)], &[]));
    n.to_start = true;
    let s = ride(&mut n, &[(9000.0, 9000.0), (9000.0, 7000.0), (8000.0, 7000.0)]);
    assert!(s.iter().all(|s| s.off_by < 20_000.0));
}

#[test]
fn the_same_road_ridden_three_times_is_found_again() {
    // North on one road, round a block and north on it again, and once more. The rider leaves out the first round.
    let block = [(0.0, 0.0), (0.0, 1500.0), (800.0, 1500.0), (800.0, 0.0)];
    let mut line: Vec<(f32, f32)> = (0..3).flat_map(|_| block).collect();
    line.extend([(0.0, 0.0), (0.0, 4000.0)]);
    let mut n = Navigator::new(route(&line, &[]));
    ride(&mut n, &[(0.0, 0.0), (0.0, 1200.0), (-300.0, 1200.0), (-300.0, -400.0), (0.0, -400.0)]);
    assert_eq!(n.status().unwrap().state, State::Off);
    // Whichever of the times it is: after a few hundred metres it is this road.
    let s = ride(&mut n, &[(0.0, -400.0), (0.0, 1500.0)]);
    let on = s.iter().position(|s| s.state == State::On).expect("on it") as f32 * 6.0 - 400.0;
    assert!(on < 260.0, "after {on} m");
    assert!(s[(400 + 260) / 6..].iter().all(|s| s.state == State::On && !s.backwards));
}

#[test]
fn the_way_out_beside_the_way_back_is_not_the_wrong_way() {
    // Two lines of a road, 25 m from each other. The rider goes out on the one that it comes back on.
    let line = [(0.0, 0.0), (0.0, 3000.0), (25.0, 3000.0), (25.0, 0.0)];
    let mut n = Navigator::new(route(&line, &[]));
    let s = ride(&mut n, &[(0.0, 0.0), (0.0, 300.0), (24.0, 330.0), (24.0, 2900.0)]);
    let wrong = s.iter().filter(|s| s.backwards).count();
    assert!(wrong < 14, "{wrong} s");
    assert!(!s.last().unwrap().backwards && (s.last().unwrap().along - 2900.0).abs() < 60.0, "{:?}", s.last());
    // Farther from each other, and the rider comes onto the wrong one first.
    for (apart, beside) in [(35.0, 40.0), (40.0, 45.0), (45.0, 45.0)] {
        let line = [(0.0, 0.0), (0.0, 3000.0), (apart, 3000.0), (apart, 0.0)];
        let mut n = Navigator::new(route(&line, &[]));
        ride(&mut n, &[(300.0, 600.0), (beside, 600.0)]);
        let s = ride(&mut n, &[(beside, 600.0), (beside, 2900.0)]);
        let wrong = s.iter().filter(|s| s.backwards || s.state != State::On).count();
        assert!(wrong < 14, "{apart} m apart: {wrong} s");
    }
}

/// Who comes to the start of a road out and back over its last metres has not been round it, also if there is a loop at
/// the end of that road.
#[test]
fn over_the_end_to_the_start_is_no_round() {
    let back = vec![(0.0, 0.0), (0.0, 3000.0), (8.0, 3000.0), (8.0, 0.0)];
    let and_round = vec![(0.0, 0.0), (0.0, 1000.0), (0.0, 2000.0), (1500.0, 2000.0), (1500.0, 1000.0), (8.0, 1000.0), (8.0, 0.0)];
    for (line, from) in [&back, &and_round].into_iter().flat_map(|l| [60.0, 250.0, 420.0, 500.0].map(|f| (l, f))) {
        let r = route(line, &[]);
        let total = r.length();
        let mut n = Navigator::new(r);
        let s = ride(&mut n, &[(8.0, from), (8.0, 0.0), (0.0, 0.0), (0.0, 700.0), (400.0, 700.0)]);
        assert!(s.iter().all(|s| s.state != State::Finished && !s.arrived && s.remaining > total - 720.0), "{total}, {from}");
        assert!(n.rounds == 0 && s.last().unwrap().state == State::Off, "{total}, {from}: {:?}", s.last());
    }
}

#[test]
fn home_over_the_first_road_is_no_new_beginning() {
    // Most of a loop, and then a short cut to the road that it began with, and home on that.
    for (long, wide, across) in [(8000.0, 1500.0, 400.0), (8000.0, 1500.0, 900.0), (3000.0, 3000.0, 400.0)] {
        let ring = [(0.0, 0.0), (0.0, long), (wide, long), (wide, 0.0), (0.0, 0.0)];
        let mut n = Navigator::new(route(&ring, &[]));
        ride(&mut n, &[(0.0, 0.0), (0.0, long), (wide, long), (wide, across)]);
        assert!(!n.comes_home(), "still on it");
        let s = ride(&mut n, &[(wide, across), (0.0, across), (0.0, 60.0)]);
        assert!(s[10..].iter().all(|s| s.state == State::Off && !s.arrived && !s.backwards), "{long}: {:?}", s.last());
        assert!(n.comes_home());
        // Whoever goes the other way there, and goes on, does begin it once more. Behind its first part that is clear.
        let mut n = Navigator::new(route(&ring, &[]));
        ride(&mut n, &[(0.0, 0.0), (0.0, long), (wide, long), (wide, 400.0), (0.0, 400.0)]);
        let s = ride(&mut n, &[(0.0, 400.0), (0.0, 1400.0)]);
        let on = s.iter().position(|s| s.state == State::On).expect("on it") as f32 * 6.0;
        assert!((180.0..600.0).contains(&on) && s.last().unwrap().along < 1500.0, "{long}, after {on} m: {:?}", s.last());
    }
}

#[test]
fn a_line_beside_the_road_is_still_the_road() {
    let line = [(0.0, 0.0), (0.0, 2000.0), (2000.0, 2000.0)];
    for by in [-40.0, -30.0, 30.0, 40.0] {
        // They are beside it all the way, on either side.
        let mut n = Navigator::new(route(&line, &[(1, Turn::Right)]));
        let s = ride(&mut n, &[(by, 0.0), (by, 2000.0 - by), (2000.0, 2000.0 - by)]);
        // Coming onto it from so far away takes longer; that it was begun is clear by then.
        assert!(lost(&s) <= if by.abs() < 35.0 { 6 } else { s.len() }, "{by}: {}", lost(&s));
        // Or get there little by little.
        let mut n = Navigator::new(route(&line, &[(1, Turn::Right)]));
        let s = ride(&mut n, &[(0.0, 0.0), (by, 600.0), (by, 1960.0)]);
        assert!(lost(&s) <= 1, "{by}: {}", lost(&s));
        assert!(s.last().unwrap().next.is_some_and(|(i, d)| i == 0 && d < 60.0), "the turn is told");
    }
    // Another round of a loop is begun beside it, too.
    let ring = [(0.0, 0.0), (0.0, 1500.0), (1500.0, 1500.0), (1500.0, 0.0), (0.0, 0.0)];
    let mut n = Navigator::new(route(&ring, &[]));
    ride(&mut n, &[(0.0, 0.0), (0.0, 1500.0), (1500.0, 1500.0), (1500.0, 0.0), (0.0, 0.0), (-28.0, 50.0), (-28.0, 300.0)]);
    assert_eq!(n.rounds, 1);
}

#[test]
fn a_wrong_road_is_noticed_wherever_it_leads() {
    let line = [(0.0, 0.0), (0.0, 3000.0)];
    // At a fork the way apart is short, and long where the roads hardly part.
    for (degrees, within) in [(90.0, 60.0), (45.0, 60.0), (20.0, 70.0), (10.0, 80.0), (5.0, 80.0)] {
        let (e, n) = crate::geo::sin_cos_deg(degrees);
        let mut nav = Navigator::new(route(&line, &[]));
        ride(&mut nav, &[(0.0, 0.0), (0.0, 1000.0)]);
        let s = ride(&mut nav, &[(0.0, 1000.0), (e * 1500.0, 1000.0 + n * 1500.0)]);
        let i = s.iter().position(|s| s.state == State::Off).unwrap();
        assert!(s[i].off_by < within, "{degrees} degrees: {} m", s[i].off_by);
    }
    // The next street, which runs beside it: noticed on the way there, and not taken for it afterwards.
    let mut nav = Navigator::new(route(&line, &[]));
    ride(&mut nav, &[(0.0, 0.0), (0.0, 1000.0)]);
    let s = ride(&mut nav, &[(0.0, 1000.0), (60.0, 1000.0), (60.0, 1800.0)]);
    assert!(s[14..].iter().all(|s| s.state == State::Off));
}

#[test]
fn whoever_only_begins_beside_the_end_has_not_ridden_it() {
    // The start of a loop is also its end, and the first position is a little before it.
    let ring = [(0.0, 0.0), (0.0, 1500.0), (1500.0, 1500.0), (1500.0, 0.0), (0.0, 0.0)];
    let mut n = Navigator::new(route(&ring, &[]));
    ride(&mut n, &[(25.0, 0.0), (0.0, 0.0), (0.0, 900.0)]);
    assert!(n.ridden() && !n.status().unwrap().arrived);
    let s = ride(&mut n, &[(0.0, 900.0), (0.0, 1500.0), (1500.0, 1500.0), (1500.0, 0.0), (0.0, 0.0)]);
    assert!(s.last().unwrap().arrived);
    // A route from one place to another that is met at its end.
    let mut n = Navigator::new(route(&[(0.0, 0.0), (0.0, 3000.0)], &[]));
    let s = ride(&mut n, &[(0.0, 2950.0), (0.0, 3000.0), (0.0, 3100.0)]);
    assert!(!n.ridden() && s.iter().all(|s| !s.arrived));
}

#[test]
fn counts_down_to_the_turn_then_moves_on() {
    let line = [(0.0, 0.0), (0.0, 600.0), (500.0, 600.0)];
    let mut n = Navigator::new(route(&line, &[(1, Turn::Right), (2, Turn::Arrive)]));
    let s = ride(&mut n, &line);
    assert!(s[5..].iter().all(|s| s.state == State::On || s.state == State::Finished));
    let (i, d) = s[50].next.unwrap();
    assert!(i == 0 && (d - 300.0).abs() < 10.0, "{i} {d}");
    assert_eq!(s[110].next.unwrap().0, 1);
    assert_eq!(s.last().unwrap().state, State::Finished);
    assert!(s.windows(2).all(|w| w[1].along > w[0].along - 10.0));
}

#[test]
fn out_and_back_stays_on_the_right_leg() {
    let line = [(0.0, 0.0), (0.0, 1000.0), (4.0, 1000.0), (4.0, 0.0)];
    let mut n = Navigator::new(route(&line, &[(3, Turn::Arrive)]));
    let s = ride(&mut n, &line);
    for (k, st) in s.iter().enumerate().skip(4) {
        assert!((st.along - k as f32 * 6.0).abs() < 40.0, "fix {k}: {}", st.along);
    }
}

#[test]
fn crossing_itself_does_not_jump() {
    let line = [(0.0, 0.0), (800.0, 0.0), (800.0, 400.0), (400.0, 400.0), (400.0, -400.0)];
    let mut n = Navigator::new(route(&line, &[]));
    let s = ride(&mut n, &line);
    for (k, st) in s.iter().enumerate().skip(4) {
        assert!((st.along - k as f32 * 6.0).abs() < 40.0, "fix {k}: {}", st.along);
    }
}

#[test]
fn hairpins_are_not_cut_short() {
    // Two legs 24 m apart, joined 200 m further on, with GPS that wanders towards the other leg.
    let line = [(0.0, 0.0), (0.0, 400.0), (24.0, 400.0), (24.0, 0.0)];
    let mut n = Navigator::new(route(&line, &[]));
    ride(&mut n, &[(0.0, 0.0), (0.0, 280.0)]);
    let before = n.status().unwrap().along;
    for i in 1..6 {
        // No heading, as when crawling uphill.
        let s = n.update(at(15.0, 280.0 + i as f32 * 1.2), None, 1.2);
        assert!(s.along - before < 30.0, "{}", s.along - before);
    }
}

#[test]
fn crossing_the_last_part_of_a_loop_is_not_the_end_of_it() {
    let line = [(0.0, 0.0), (0.0, 2000.0), (2000.0, 2000.0), (2000.0, 1000.0), (300.0, 1000.0), (300.0, -100.0), (0.0, -100.0), (0.0, 0.0)];
    // A wrong turn soon after the start, over the last part, and back.
    let mut n = Navigator::new(route(&line, &[(7, Turn::Arrive)]));
    ride(&mut n, &[(0.0, 0.0), (0.0, 250.0)]);
    let s = ride(&mut n, &[(0.0, 250.0), (700.0, 250.0), (0.0, 250.0), (0.0, 900.0)]);
    assert!(s.iter().all(|s| s.remaining > 7000.0 && !s.arrived && s.state != State::Finished), "{:?}", s.iter().map(|s| s.remaining as i32).min());
    let end = s.last().unwrap();
    assert!(end.state == State::On && (end.along - 900.0).abs() < 20.0, "{end:?}");
    // Somebody else has had enough and rides home along it.
    let mut n = Navigator::new(route(&line, &[(7, Turn::Arrive)]));
    ride(&mut n, &[(0.0, 0.0), (0.0, 250.0), (300.0, 250.0)]);
    let s = ride(&mut n, &[(300.0, 250.0), (300.0, -100.0), (0.0, -100.0), (0.0, 0.0)]);
    let found = s.iter().position(|s| s.state == State::On).unwrap();
    assert!((20..35).contains(&found) && s[found].remaining < 650.0, "{found} {}", s[found].remaining);
    assert_eq!(s.last().unwrap().state, State::Finished);
}

#[test]
fn a_real_short_cut_is_accepted() {
    let line = [(0.0, 0.0), (0.0, 200.0), (150.0, 200.0), (150.0, 0.0), (400.0, 0.0)];
    let mut n = Navigator::new(route(&line, &[]));
    let s = ride(&mut n, &[(0.0, 0.0), (0.0, 60.0), (150.0, 60.0), (150.0, 0.0), (300.0, 0.0)]);
    assert!(s.last().unwrap().state == State::On && s.last().unwrap().along > 650.0, "{:?}", s.last());
}

#[test]
fn the_wrong_way_round_is_noticed() {
    let line = [(0.0, 0.0), (0.0, 1500.0)];
    let mut n = Navigator::new(route(&line, &[(1, Turn::Arrive)]));
    assert!(ride(&mut n, &[(0.0, 300.0), (0.0, 900.0)]).iter().all(|s| !s.backwards));
    let s = ride(&mut n, &[(0.0, 900.0), (0.0, 500.0)]);
    assert!(!s[8].backwards && s[14..].iter().all(|s| s.backwards && s.state == State::On));
    assert!((s.last().unwrap().along - 505.0).abs() < 15.0);
    let s = ride(&mut n, &[(0.0, 500.0), (0.0, 1500.0)]);
    assert!(s[8..].iter().all(|s| !s.backwards), "turned round again");
    // Home by the same road after the end: nothing to say, it was reached.
    assert!(s.last().unwrap().arrived);
    assert!(ride(&mut n, &[(0.0, 1500.0), (0.0, 700.0)]).iter().all(|s| s.arrived));
    // Begun near the end, but not there.
    let mut n = Navigator::new(route(&line, &[(1, Turn::Arrive)]));
    let s = ride(&mut n, &[(0.0, 1200.0), (0.0, 500.0)]);
    assert!(s[40..].iter().all(|s| s.backwards && !s.arrived));
    // Whoever turns round at the end would only be there again: it is the start that they need.
    let mut n = Navigator::new(route(&line, &[(1, Turn::Arrive)]));
    let s = ride(&mut n, &[(0.0, 1500.0), (0.0, 800.0)]);
    assert!(n.seeks_start() && s.iter().all(|s| s.state == State::Joining && !s.backwards && s.remaining > 700.0));
    let s = ride(&mut n, &[(0.0, 800.0), (0.0, 0.0), (0.0, 1500.0)]);
    assert!(s.last().unwrap().arrived && s.iter().filter(|s| s.arrived).count() < 8);
    // Standing about at the start is no direction.
    let mut n = Navigator::new(route(&line, &[]));
    for i in 0..200 {
        let s = n.update(at(0.0, 80.0 * ((i % 7) as f32 / 7.0)), None, 0.4);
        assert!(!s.backwards);
    }
}

#[test]
fn turning_back_early_on_a_route_out_and_back_is_the_way_back() {
    let line = [(0.0, 0.0), (0.0, 3000.0), (0.0, 0.0)];
    let mut n = Navigator::new(route(&line, &[(2, Turn::Arrive)]));
    ride(&mut n, &[(0.0, 0.0), (0.0, 1200.0)]);
    let s = ride(&mut n, &[(0.0, 1200.0), (0.0, 0.0)]);
    assert!(s[20..].iter().all(|s| !s.backwards));
    let k = &s[60];
    assert!((k.along - (4800.0 + 360.0)).abs() < 40.0, "{}", k.along);
    assert_eq!(s.last().unwrap().state, State::Finished);
    // And only turned round for a moment: out again.
    let mut n = Navigator::new(route(&line, &[(2, Turn::Arrive)]));
    ride(&mut n, &[(0.0, 0.0), (0.0, 1200.0), (0.0, 1000.0)]);
    let s = ride(&mut n, &[(0.0, 1000.0), (0.0, 2000.0)]);
    assert!((s.last().unwrap().along - 1995.0).abs() < 40.0, "{}", s.last().unwrap().along);
}

#[test]
fn a_loop_starts_at_the_start() {
    let line = [(0.0, 0.0), (500.0, 0.0), (500.0, 500.0), (0.0, 500.0), (0.0, 0.0)];
    let mut n = Navigator::new(route(&line, &[]));
    n.update(at(0.0, 0.0), None, 0.0);
    let s = n.update(at(1.0, 1.0), None, 0.0);
    assert!(s.state == State::On && s.along < 20.0, "{s:?}");
}

#[test]
fn a_loop_joined_just_before_its_start_is_not_taken_for_its_middle() {
    // The road past the start is ridden three times in the same direction: first, in the middle and last.
    let line = [
        (0.0, 0.0), (0.0, 200.0), (2000.0, 200.0), (2000.0, -200.0), (0.0, -200.0), (0.0, 200.0),
        (-600.0, 200.0), (-600.0, -200.0), (0.0, -200.0), (0.0, 0.0),
    ];
    let mut n = Navigator::new(route(&line, &[]));
    for _ in 0..10 {
        n.update(at(1.0, -40.0), None, 0.0);
    }
    let s = ride(&mut n, &[(0.0, -40.0), (0.0, 200.0), (2000.0, 200.0), (2000.0, -200.0)]);
    // Once it is clear where they are, the metres to go only get fewer.
    assert!(s[20..].iter().all(|s| s.state == State::On && !s.backwards), "{:?}", s[20..].iter().find(|s| s.state != State::On));
    assert!(s[20..].windows(2).all(|w| (w[0].remaining - w[1].remaining).abs() < 60.0));
    let left = n.route.length() - 2640.0;
    assert!((s.last().unwrap().remaining - left).abs() < 60.0, "{} of {left}", s.last().unwrap().remaining);
}

#[test]
fn leaving_and_rejoining() {
    let line = [(0.0, 0.0), (0.0, 2000.0)];
    let mut n = Navigator::new(route(&line, &[]));
    ride(&mut n, &[(0.0, 0.0), (0.0, 500.0)]);
    let off = ride(&mut n, &[(0.0, 500.0), (300.0, 500.0)]);
    let last = off.last().unwrap();
    assert_eq!(last.state, State::Off);
    assert!((last.off_by - 295.0).abs() < 15.0, "{}", last.off_by);
    assert!((last.way_back - 270.0).abs() < 5.0, "{}", last.way_back);
    ride(&mut n, &[(300.0, 500.0), (300.0, 900.0), (0.0, 900.0)]);
    let s = ride(&mut n, &[(0.0, 900.0), (0.0, 1100.0)]);
    assert!(s.last().unwrap().state == State::On && s.last().unwrap().along > 1050.0);
}

#[test]
fn one_wild_fix_changes_nothing() {
    let line = [(0.0, 0.0), (0.0, 2000.0)];
    let mut n = Navigator::new(route(&line, &[]));
    let before = *ride(&mut n, &[(0.0, 0.0), (0.0, 600.0)]).last().unwrap();
    let s = n.update(at(180.0, 640.0), Some(0.0), 6.0);
    assert_eq!((s.state, s.along), (State::On, before.along));
}

#[test]
fn climb_left_ignores_small_bumps() {
    let up: Vec<i32> = (0..=100).map(|i| 1000 + i * 10 + (i % 3) * 5).collect();
    let c = climb_after(&up);
    assert!((c[0] - 100.0).abs() < 6.0, "{}", c[0]);
    assert_eq!(c[100], 0.0);
    assert_eq!(climb_after(&[1000, 1020, 1000, 1020, 1000])[0], 0.0);
    let hill: Vec<i32> = [0, 500, 1000, 500, 0, 500, 1000].into();
    assert_eq!(climb_after(&hill)[0], 200.0);
    assert_eq!(climb_after(&hill)[3], 100.0);
}

#[test]
fn nobody_begins_a_loop_on_the_road_back_from_it() {
    // Two kilometres to a square, round it, and back on the same road.
    let r = || route(&[(0.0, 0.0), (0.0, 2000.0), (1000.0, 2000.0), (1000.0, 3000.0), (0.0, 3000.0), (0.0, 2000.0), (0.0, 0.0)], &[]);
    let l = r().length();
    // From a side road onto it, first the wrong way and then back.
    let mut n = Navigator::new(r());
    let s = ride(&mut n, &[(-300.0, 1200.0), (0.0, 1200.0), (0.0, 1000.0)]);
    assert!(s.iter().all(|s| s.along < 2100.0) && n.facing_away(), "{:?}", s.last());
    let s = ride(&mut n, &[(0.0, 1000.0), (0.0, 2000.0), (1000.0, 2000.0), (1000.0, 3000.0), (0.0, 3000.0), (0.0, 2000.0), (0.0, 300.0)]);
    assert!(s.iter().all(|s| !s.arrived) && s.last().unwrap().remaining < 400.0, "{:?}", s.last());
    let s = ride(&mut n, &[(0.0, 300.0), (0.0, 0.0)]);
    assert!(s.last().unwrap().arrived);
    // Whoever keeps on going that way is on the way home.
    let mut n = Navigator::new(r());
    let s = ride(&mut n, &[(-300.0, 1200.0), (0.0, 1200.0), (0.0, 600.0)]);
    assert!((s.last().unwrap().along - (l - 600.0)).abs() < 40.0, "{:?}", s.last());
}

/// Out to a circuit, five times round it, each time drawn a little beside the last, and home again.
fn circuit() -> Vec<(f32, f32)> {
    let mut p = vec![(0.0, -1500.0)];
    for i in 0..5 {
        let e = [0.0, 6.0, -5.0, 3.0, -7.0][i];
        p.extend([(e, e), (e, 500.0 + e), (400.0 + e, 500.0 + e), (400.0 + e, e)]);
    }
    p.extend([(0.0, 0.0), (0.0, 60.0), (-1500.0, 60.0)]);
    p
}
/// The rider's own laps, all on the same line.
fn rounds(n: usize) -> Vec<(f32, f32)> {
    let mut p = vec![(0.0, -1500.0)];
    (0..n).for_each(|_| p.extend([(0.0, 0.0), (0.0, 500.0), (400.0, 500.0), (400.0, 0.0)]));
    p
}

#[test]
fn laps_of_a_circuit_are_counted() {
    let mut n = Navigator::new(route(&circuit(), &[]));
    let s = ride(&mut n, &rounds(5));
    for (i, s) in s.iter().enumerate().skip(20) {
        assert!((s.along - i as f32 * 6.0).abs() < 150.0, "after {} m at {}", i * 6, s.along);
        assert!(!s.arrived && !s.backwards);
    }
    let s = ride(&mut n, &[(400.0, 0.0), (0.0, 0.0), (0.0, 60.0), (-1500.0, 60.0)]);
    assert!(s.last().unwrap().arrived);
}

#[test]
fn a_break_beside_a_circuit_does_not_cost_a_lap() {
    let mut n = Navigator::new(route(&circuit(), &[]));
    let mut p = rounds(2);
    p.pop();
    p.push((400.0, 250.0));
    ride(&mut n, &p);
    let before = n.place();
    assert!((before - 4450.0).abs() < 150.0, "{before}");
    // To a café about as far away as a lap is long, and back to the same corner.
    let s = ride(&mut n, &[(400.0, 250.0), (1300.0, 250.0), (400.0, 250.0)]);
    assert!(lost(&s) > 60);
    ride(&mut n, &[(400.0, 250.0), (400.0, 100.0)]);
    assert!((n.place() - before - 150.0).abs() < 100.0, "{} after {before}", n.place());
}

#[test]
fn whoever_skips_laps_is_led_home_all_the_same() {
    let mut n = Navigator::new(route(&circuit(), &[]));
    ride(&mut n, &rounds(3));
    let s = ride(&mut n, &[(400.0, 0.0), (0.0, 0.0), (0.0, 60.0), (-1500.0, 60.0)]);
    assert!(s.last().unwrap().arrived);
}

#[test]
fn a_route_that_passes_its_start_again_is_joined_where_the_rider_is() {
    // Round the block first, then along the first street once more and straight on.
    let line = [(0.0, 0.0), (0.0, 150.0), (250.0, 150.0), (250.0, -200.0), (0.0, -200.0), (0.0, 0.0), (0.0, 120.0), (-60.0, 200.0), (-60.0, 5000.0)];
    let mut n = Navigator::new(route(&line, &[]));
    let s = ride(&mut n, &[(0.0, -150.0), (0.0, 120.0), (-60.0, 200.0), (-60.0, 1500.0)]);
    assert!(lost(&s) < 5, "{}", lost(&s));
    assert!((s.last().unwrap().remaining - 3500.0).abs() < 30.0, "{:?}", s.last());
}

#[test]
fn a_way_from_here_begins_at_its_start() {
    // On to where one can turn round, and back past here on the other side of the street.
    let line = [(0.0, 0.0), (400.0, 0.0), (400.0, 12.0), (-3000.0, 12.0)];
    let mut n = Navigator::new(route(&line, &[]));
    n.begin_here(at(0.0, 11.0));
    let s = *n.status().unwrap();
    assert!(s.state == State::On && s.along < 1.0, "{s:?}");
    let s = ride(&mut n, &[(0.0, 4.0), (390.0, 4.0)]);
    assert!(s.iter().all(|s| s.state == State::On && !s.backwards), "nobody has to turn round before that");
}
