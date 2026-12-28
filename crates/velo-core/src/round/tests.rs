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
