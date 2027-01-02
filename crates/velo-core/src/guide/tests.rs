use super::*;
use crate::net::NetEvent;
use crate::route::Cue;
use alloc::vec;

pub(crate) fn at(e: f32, n: f32) -> Pt {
    let o = Pt::from_lat_lon(45.0, 6.0);
    let k = o.metres_per_unit();
    Pt::new(o.x + (e / k) as i32, o.y - (n / k) as i32)
}
/// Straight east for 6 km, a turn every kilometre.
fn app() -> App<'static> {
    let pts = (0..=300).map(|i| at(i as f32 * 20.0, 0.0)).collect();
    let cues = (1..6).map(|k| Cue { point: k * 50, turn: Turn::Left, exit: 0, road: "X".into() }).collect();
    by_itself(App::new(vec![], Some(Route::new("R".into(), pts, vec![], cues))))
}
/// The ride begins by itself, so nobody asks for it.
pub(crate) fn by_itself(mut a: App) -> App {
    a.set_opt(crate::setup::Opt::Record, 1);
    a
}
fn fix(e: f32, n: f32, course: f32) -> Fix {
    Fix { pos: Some(at(e, n)), speed_mps: 6.0, course: Some(course), ..Fix::default() }
}
fn asked(a: &mut App) -> Vec<(u32, Goal)> {
    core::iter::from_fn(|| a.next_request()).filter_map(|r| if let Request::FindWay(i, _, g, _) = r { Some((i, g)) } else { None }).collect()
}

#[test]
fn a_search_without_memory_is_tried_once_more() {
    let mut a = app();
    a.on_fix(fix(0.0, 300.0, 90.0), 1000);
    a.seek(Aim::Back, 1000);
    let first = asked(&mut a);
    a.on_way(first[0].0, Err(crate::roads::TOO_LITTLE.into()), 2000);
    let second = asked(&mut a);
    assert!(second.len() == 1 && second[0].0 != first[0].0 && a.message.is_none());
    a.on_way(second[0].0, Err(crate::roads::TOO_LITTLE.into()), 3000);
    assert!(asked(&mut a).is_empty() && a.message.as_ref().is_some_and(|m| m.0.contains("memory")));
    // Other reasons do not get better by trying again.
    a.seek(Aim::Back, 4000);
    let third = asked(&mut a);
    a.on_way(third[0].0, Err(crate::roads::LOST.into()), 5000);
    assert!(asked(&mut a).is_empty());
}

#[test]
fn an_off_course_search_waits_for_its_result_or_for_a_manual_request() {
    for mode in [0, 1] {
        let mut a = app();
        a.set_opt(crate::setup::Opt::Reroute, mode);
        for i in 0..60 {
            a.on_fix(fix(i as f32 * 6.0, 0.0, 90.0), i * 1000);
        }
        for i in 0..100 {
            a.on_fix(fix(354.0, i as f32 * 6.0, 0.0), (60 + i) * 1000);
        }
        assert_eq!(a.status().unwrap().state, State::Off);
        assert_eq!(asked(&mut a).len(), usize::from(mode == 0));
        if mode == 1 {
            a.seek_by_hand(Aim::Back, 160_000);
            assert_eq!(asked(&mut a).len(), 1);
        }
        for i in 0..10 {
            a.on_fix(fix(354.0 + i as f32 * 6.0, 0.0, 90.0), (161 + i) * 1000);
        }
        assert!(a.finder.search.is_none());
    }
}

#[test]
fn a_way_back_is_found_followed_and_forgotten() {
    let mut a = app();
    let mut t = 0;
    let mut go = |a: &mut App, e: f32, n: f32, c: f32| {
        t += 1000;
        a.on_fix(fix(e, n, c), t);
        t
    };
    (0..60).for_each(|i| { go(&mut a, i as f32 * 6.0, 0.0, 90.0); });
    assert!(asked(&mut a).is_empty());
    let mut now = 0;
    (0..15).for_each(|i| { now = go(&mut a, 354.0, i as f32 * 12.0, 0.0); });
    let q = asked(&mut a);
    let [(id, Goal::Rejoin { ahead, skip, start: false })] = &q[..] else { panic!("{q:?}") };
    assert!(*skip == 0.0 && (330..370).contains(&ahead.len()), "{}", ahead.len());
    assert!((ahead[0].0.units_to(at(354.0, 0.0)) * at(0.0, 0.0).metres_per_unit()) < 20.0, "it starts where the route was left");
    assert!(a.finder.search.is_some());
    // An answer to an older question does not count.
    a.on_net(NetEvent::Way(99, Err("no".into())), now);
    assert!(a.finder.search.is_some());
    let way = Route::new("".into(), vec![at(354.0, 168.0), at(800.0, 168.0), at(800.0, 0.0)], vec![], vec![Cue { point: 1, turn: Turn::Right, exit: 0, road: "Back".into() }, Cue { point: 2, turn: Turn::Arrive, exit: 0, road: "".into() }]);
    a.on_net(NetEvent::Way(*id, Ok(Box::new(way))), now);
    assert!(a.on_a_way() && matches!(a.notice(), Notice::None), "{:?}", a.notice());
    assert!((a.to_go().unwrap() - (446.0 + 168.0 + 5200.0)).abs() < 25.0, "{:?}", a.to_go());
    (0..70).for_each(|i| { go(&mut a, 360.0 + i as f32 * 6.0, 168.0, 90.0); });
    assert!(matches!(a.notice(), Notice::Turn(0, d) if d < 40.0));
    (0..30).for_each(|i| { go(&mut a, 800.0, 168.0 - i as f32 * 6.0, 180.0); });
    assert!(!a.on_a_way() && a.status().unwrap().state == State::On);
    assert!(asked(&mut a).is_empty());
}

#[test]
fn whoever_rides_on_is_not_sent_back_again_and_again() {
    let mut a = app();
    let mut t = along(&mut a, &[(0.0, 0.0), (600.0, 0.0)], 0);
    // They ride along another road, 250 m beside it. Each way back that they are shown leads to where they left it.
    let mut asks = vec![];
    for m in 0..500 {
        let here = (600.0 + (m * 6) as f32 - 250.0f32.min((m * 6) as f32), 250.0f32.min((m * 6) as f32));
        t += 1000;
        a.on_fix(fix(here.0, here.1, if m < 42 { 0.0 } else { 90.0 }), t);
        let q: Vec<_> = core::iter::from_fn(|| a.next_request()).filter_map(|r| if let Request::FindWay(i, who, Goal::Rejoin { ahead, .. }, _) = r { Some((i, who, ahead)) } else { None }).collect();
        for (i, who, ahead) in q {
            asks.push((who.taste.passed_up, metres(ahead[0].0, at(here.0, 0.0))));
            a.on_net(NetEvent::Way(i, Ok(Box::new(Route::new("".into(), vec![at(here.0, here.1), at(600.0, 250.0), at(600.0, 0.0)], vec![], vec![])))), t);
        }
    }
    assert!(asks.len() > 3 && asks.iter().enumerate().all(|(i, q)| q.0 as usize == i), "{asks:?}");
    assert!(asks.iter().all(|q| q.1 < 130.0), "from the place beside them on: {asks:?}");
    // Back on the route all of that is forgotten.
    along(&mut a, &[(3350.0, 240.0), (3350.0, 0.0), (3700.0, 0.0), (3700.0, 120.0)], t + 1000);
    let last = core::iter::from_fn(|| a.next_request()).filter_map(|r| if let Request::FindWay(_, who, ..) = r { Some(who.taste.passed_up) } else { None }).last();
    assert_eq!(last, Some(0));
}

/// A big loop that ends 600 m beside its start; its last kilometres run past the rider's home.
pub(crate) const LOOP: [(f32, f32); 5] = [(0.0, 0.0), (0.0, 6000.0), (7000.0, 6000.0), (7000.0, -600.0), (0.0, -600.0)];
pub(crate) fn drawn(p: &[(f32, f32)]) -> Route {
    let mut pts = vec![];
    for w in p.windows(2) {
        let n = (libm::hypotf(w[1].0 - w[0].0, w[1].1 - w[0].1) / 20.0) as usize;
        pts.extend((0..n).map(|i| i as f32 / n as f32).map(|t| at(w[0].0 + (w[1].0 - w[0].0) * t, w[0].1 + (w[1].1 - w[0].1) * t)));
    }
    pts.push(at(p[p.len() - 1].0, p[p.len() - 1].1));
    let last = pts.len() as u32 - 1;
    Route::new("R".into(), pts, vec![], vec![Cue { point: last, turn: Turn::Arrive, exit: 0, road: "".into() }])
}
/// Rides along the corners, a fix each second, and answers no question. Returns the time.
pub(crate) fn along(a: &mut App, p: &[(f32, f32)], mut t: u32) -> u32 {
    for w in p.windows(2) {
        let (dx, dy) = (w[1].0 - w[0].0, w[1].1 - w[0].1);
        let l = libm::hypotf(dx, dy);
        for i in 0..(l / 6.0) as u32 {
            let k = i as f32 * 6.0 / l;
            a.on_fix(fix(w[0].0 + dx * k, w[0].1 + dy * k, crate::geo::bearing_of(dx, -dy)), t);
            a.tick(t + 500);
            t += 1000;
        }
    }
    t
}
fn metres(p: Pt, q: Pt) -> f32 {
    p.units_to(q) * p.metres_per_unit()
}

#[test]
fn a_loop_not_begun_yet_is_begun_at_its_start() {
    for gap in [-600.0, -40.0] {
        let mut p = LOOP;
        (p[3].1, p[4].1) = (gap, gap);
        let mut a = by_itself(App::new(vec![], Some(drawn(&p))));
        // Home is 300 m from the last kilometres of it, and 2.5 km from its start.
        let home = (2500.0, gap - 300.0);
        let t = along(&mut a, &[home, (2500.0, gap - 200.0)], 0);
        assert!(!matches!(a.status().unwrap().state, State::On | State::Finished));
        let q = asked(&mut a);
        let (id, ahead) = match &q[..] {
            [(id, Goal::Rejoin { ahead, start: true, .. })] => (*id, ahead),
            q => panic!("gap {gap}: {q:?}"),
        };
        assert!(ahead.iter().all(|(p, d)| *d < 1500.0 && metres(*p, at(0.0, *d)) < 30.0), "only its first part");
        // The way crosses its last part and leads along it for a while.
        let way = [(2500.0, gap - 200.0), (2500.0, gap), (0.0, gap), (0.0, 0.0)];
        a.on_net(NetEvent::Way(id, Ok(Box::new(drawn(&way)))), t);
        assert!(matches!(a.finder.way.as_ref().unwrap().aim, Aim::Start));
        let t = along(&mut a, &way[..3], t);
        assert!(a.on_a_way() && !a.status().unwrap().arrived, "gap {gap}: the end of it is not the end of the ride");
        let t = along(&mut a, &[(0.0, gap), (0.0, 0.0), (0.0, 400.0)], t);
        let s = a.status().unwrap();
        assert!(!a.on_a_way() && s.state == State::On && s.along < 600.0 && !a.nav.as_ref().unwrap().seeks_start(), "gap {gap}: {s:?}");
        // From there on it is a route like any other, to its end.
        let t = along(&mut a, &[(0.0, 400.0), p[1], p[2], p[3]], t);
        let s = a.status().unwrap();
        assert!(s.state == State::On && !s.arrived && (s.remaining - 7000.0).abs() < 100.0, "gap {gap}: {s:?}");
        along(&mut a, &[p[3], p[4]], t);
        // Only where it ends at its start may another round follow.
        assert!(a.nav.is_some() == (gap == -40.0) && a.round_over() == a.nav.is_some(), "gap {gap}");
        let all: Vec<Request> = core::iter::from_fn(|| a.next_request()).collect();
        assert!(all.contains(&Request::Play(Sound::Arrived)) && !all.iter().any(|r| matches!(r, Request::FindWay(..))), "gap {gap}");
    }
}

#[test]
fn without_a_way_to_its_start_a_loop_can_be_begun_all_the_same() {
    let mut p = LOOP;
    (p[3].1, p[4].1) = (0.0, 0.0);
    // There is no map, or no way on it: each search says so.
    let ride = |a: &mut App, p: &[(f32, f32)], mut t: u32| {
        let mut searches = 0;
        for w in p.windows(2) {
            let n = (libm::hypotf(w[1].0 - w[0].0, w[1].1 - w[0].1) / 60.0) as u32;
            let at = |i: u32| (w[0].0 + (w[1].0 - w[0].0) * i as f32 / n as f32, w[0].1 + (w[1].1 - w[0].1) * i as f32 / n as f32);
            for i in 0..n {
                t = along(a, &[at(i), at(i + 1)], t);
                for (id, goal) in asked(a) {
                    searches += u32::from(matches!(goal, Goal::Rejoin { start: true, .. }));
                    a.on_way(id, Err(crate::roads::LOST.into()), t);
                }
            }
        }
        (t, searches)
    };
    // Home is beside its last side. From there to its start, or to the middle of its third side.
    let home = (2500.0, -300.0);
    for (to, there) in [((0.0, 0.0), (0.0, 900.0)), ((7000.0, 2000.0), (7000.0, 1000.0)), ((7000.0, 2000.0), (7000.0, 1850.0))] {
        let mut a = by_itself(App::new(vec![], Some(drawn(&p))));
        let (t, searches) = ride(&mut a, &[home, (2500.0, -200.0), (to.0, -200.0), to], 0);
        assert!(searches > 1 && !a.status().unwrap().arrived, "{to:?}: {searches}");
        ride(&mut a, &[to, there], t);
        let s = a.status().unwrap();
        assert!(s.state == State::On && !s.arrived && s.remaining > 7000.0, "{to:?}: {s:?}");
    }
}

/// Two kilometres of the first road of a loop lie between the rider's home and its start.
fn on_its_first_road() -> (App<'static>, u32, u32) {
    let mut p = LOOP;
    (p[3].1, p[4].1) = (0.0, 0.0);
    let mut a = by_itself(App::new(vec![], Some(drawn(&p))));
    let t = along(&mut a, &[(-350.0, 2500.0), (-250.0, 2500.0)], 0);
    let q = asked(&mut a);
    let [(id, Goal::Rejoin { start: true, .. })] = &q[..] else { panic!("{q:?}") };
    (a, *id, t)
}

#[test]
fn whoever_goes_the_other_way_than_to_its_start_is_not_led_there() {
    let (mut a, id, t) = on_its_first_road();
    a.on_way(id, Ok(Box::new(drawn(&[(-250.0, 2500.0), (0.0, 2500.0), (0.0, 0.0)]))), t);
    let t = along(&mut a, &[(-250.0, 2500.0), (0.0, 2500.0), (0.0, 1500.0)], t);
    assert!(a.on_a_way() && a.nav.as_ref().unwrap().seeks_start(), "it is the way there");
    // They turn round, and ride the loop from here on.
    along(&mut a, &[(0.0, 1500.0), (0.0, 2050.0)], t);
    let s = *a.status().unwrap();
    assert!(!a.on_a_way() && s.state == State::On && !s.backwards && asked(&mut a).is_empty(), "way {}, {s:?}", a.on_a_way());
}

#[test]
fn the_way_to_the_start_may_come_too_late() {
    let (mut a, id, t) = on_its_first_road();
    let t = along(&mut a, &[(-250.0, 2500.0), (-250.0, 0.0), (0.0, 0.0), (0.0, 100.0)], t);
    // They have found it themselves.
    a.on_way(id, Ok(Box::new(drawn(&[(-250.0, 2500.0), (0.0, 2500.0), (0.0, 0.0)]))), t);
    assert!(!a.on_a_way() && a.finder.search.is_none());
    along(&mut a, &[(0.0, 100.0), (0.0, 700.0)], t);
    let s = *a.status().unwrap();
    assert!(s.state == State::On && (s.along - 700.0).abs() < 30.0 && asked(&mut a).is_empty(), "{s:?}");
}

#[test]
fn a_tunnel_before_the_start_of_a_loop_does_not_end_there() {
    let mut p = LOOP;
    (p[3].1, p[4].1) = (0.0, 0.0);
    let mut a = by_itself(App::new(vec![], Some(drawn(&p))));
    // They come onto its last kilometre. Where it begins for them is not clear yet when there is no signal for some seconds.
    let t = along(&mut a, &[(930.0, 0.0), (900.0, 0.0)], 0);
    assert!(a.status().unwrap().along == 0.0 && a.status().unwrap().state == State::On);
    for i in 0..100 {
        a.tick(t + i * 100);
        let on = metres(a.pos.unwrap(), at(900.0 - i as f32 * 0.6, 0.0));
        assert!(on < 25.0, "after {i} tenths of a second {on} m from the road");
    }
    assert!(a.reckon.active());
}

#[test]
fn whoever_follows_another_part_of_it_needs_no_way_back() {
    // Up and down a valley on two roads. The rider crosses over half-way up.
    let p = [(0.0, 0.0), (0.0, 8000.0), (600.0, 8000.0), (600.0, 0.0)];
    let mut a = by_itself(App::new(vec![], Some(drawn(&p))));
    let t = along(&mut a, &[p[0], (0.0, 2000.0), (540.0, 2000.0)], 0);
    let q = asked(&mut a);
    assert_eq!(q.len(), 1);
    a.on_way(q[0].0, Err(crate::roads::LOST.into()), t);
    // Down the other road. The next search would be due before it is clear that they stay on it.
    let t = along(&mut a, &[(540.0, 2000.0), (600.0, 2000.0), (600.0, 1865.0)], t);
    assert!(a.nav.as_ref().unwrap().on_another_part() && asked(&mut a).is_empty());
    along(&mut a, &[(600.0, 1865.0), (600.0, 1500.0)], t);
    let s = *a.status().unwrap();
    assert!(s.state == State::On && (s.remaining - 1500.0).abs() < 30.0 && asked(&mut a).is_empty(), "{s:?}");
}

#[test]
fn a_route_turned_round_gets_the_turns_of_that_direction() {
    let mut a = app();
    a.route_name = "R".into();
    along(&mut a, &[(0.0, 0.0), (2500.0, 0.0)], 0);
    let asks = |a: &mut App| core::iter::from_fn(|| a.next_request()).filter_map(|r| if let Request::OpenRoute(n) = r { Some(n) } else { None }).collect::<Vec<_>>();
    assert!(asks(&mut a).is_empty());
    a.turn_route();
    assert_eq!((asks(&mut a), a.route_name.as_str()), (vec![String::from("<R")], "<R"));
    // It can be ridden at once, and goes on when they come.
    let t = along(&mut a, &[(2500.0, 0.0), (2000.0, 0.0)], 500_000);
    let before = a.status().unwrap().remaining;
    let mut r = drawn(&[(6000.0, 0.0), (0.0, 0.0)]);
    r.cues.insert(0, Cue { point: 250, turn: Turn::Right, exit: 0, road: "New".into() });
    a.on_net(NetEvent::Route("<R".into(), Ok(Box::new(r))), t);
    along(&mut a, &[(2000.0, 0.0), (1940.0, 0.0)], t);
    let s = *a.status().unwrap();
    assert!(s.state == State::On && !s.backwards && (before - s.remaining - 54.0).abs() < 12.0, "{before}: {s:?}");
    assert_eq!(a.nav.as_ref().unwrap().route.cues[s.next.unwrap().0].road, "New");
    // And back again.
    a.turn_route();
    assert_eq!((asks(&mut a), a.route_name.as_str()), (vec![String::from("R")], "R"));
    // One that was only looked for has no file.
    a.route_name.clear();
    a.turn_route();
    assert!(asks(&mut a).is_empty());
}

#[test]
fn the_way_to_a_loop_leads_to_its_start_wherever_it_comes_nearest() {
    // Beside the first, the second, the third and the last side of it.
    for (home, near) in [((-300.0, 3000.0), 0.0), ((3500.0, 6300.0), 0.0), ((7300.0, 3000.0), 0.0), ((3500.0, -300.0), 0.0)] {
        let mut p = LOOP;
        (p[3].1, p[4].1) = (near, near);
        let mut a = by_itself(App::new(vec![], Some(drawn(&p))));
        along(&mut a, &[(home.0, home.1 - 100.0), home], 0);
        let q = asked(&mut a);
        assert!(matches!(&q[..], [(_, Goal::Rejoin { ahead, start: true, .. })] if metres(ahead[0].0, at(0.0, 0.0)) < 40.0), "{home:?}: {q:?}");
    }
}

#[test]
fn the_first_road_may_be_the_last_one_too() {
    // Out over a road, round, and back over the same road. Home is beside that road.
    let p = [(0.0, 0.0), (0.0, 2000.0), (3000.0, 2000.0), (3000.0, 5000.0), (0.0, 5000.0), (0.0, 2000.0), (0.0, 0.0)];
    let mut a = by_itself(App::new(vec![], Some(drawn(&p))));
    let t = along(&mut a, &[(800.0, 900.0), (700.0, 900.0)], 0);
    let q = asked(&mut a);
    let [(id, Goal::Rejoin { start: true, .. })] = &q[..] else { panic!("{q:?}") };
    let way = [(700.0, 900.0), (0.0, 900.0), (0.0, 0.0)];
    a.on_net(NetEvent::Way(*id, Ok(Box::new(drawn(&way)))), t);
    let mut t = along(&mut a, &way, t);
    for w in p.windows(2) {
        t = along(&mut a, w, t);
        let s = a.status().unwrap();
        assert!(!s.backwards && s.arrived == (w[1] == (0.0, 0.0)), "at {:?}: {s:?}", w[1]);
    }
}

#[test]
fn the_rider_may_want_the_nearest_point_after_all() {
    let home = [(2500.0, -900.0), (2500.0, -800.0)];
    // By asking for it.
    let mut a = by_itself(App::new(vec![], Some(drawn(&LOOP))));
    let t = along(&mut a, &home[..1].repeat(2), 0) + 1000;
    a.on_fix(fix(2500.0, -900.0, 0.0), t);
    a.seek_by_hand(Aim::Back, t);
    let q = asked(&mut a);
    let [(_, Goal::Rejoin { ahead, start: false, .. })] = &q[..] else { panic!("{q:?}") };
    assert!(metres(ahead[0].0, at(2500.0, -600.0)) < 60.0, "from the nearest point on");
    // By turning the way down: nobody searches for another one until the rider has been on the route.
    let mut a = by_itself(App::new(vec![], Some(drawn(&LOOP))));
    let t = along(&mut a, &home, 0);
    assert_eq!(asked(&mut a).len(), 1);
    a.drop_way();
    let t = along(&mut a, &[(2500.0, -800.0), (2500.0, -700.0), (1500.0, -700.0)], t);
    assert!(asked(&mut a).is_empty() && !a.on_a_way());
    // By simply riding along its middle.
    let mut a = by_itself(App::new(vec![], Some(drawn(&LOOP))));
    let _ = t;
    along(&mut a, &[(7000.0, 5500.0), (7000.0, 3000.0)], 0);
    let s = a.status().unwrap();
    assert!(s.state == State::On && (s.along - 16_000.0).abs() < 200.0, "{s:?}");
}

#[test]
fn whoever_has_ridden_part_of_a_loop_goes_back_to_that_part() {
    let mut a = by_itself(App::new(vec![], Some(drawn(&LOOP))));
    let t = along(&mut a, &[(0.0, 0.0), (0.0, 6000.0), (7000.0, 6000.0), (7000.0, 0.0)], 0);
    assert!(asked(&mut a).is_empty());
    // Off it, close to its start.
    along(&mut a, &[(7000.0, 0.0), (6800.0, 0.0)], t);
    let q = asked(&mut a);
    let [(_, Goal::Rejoin { ahead, start: false, .. })] = &q[..] else { panic!("{q:?}") };
    assert!(metres(ahead[0].0, at(7000.0, 0.0)) < 40.0);
}

#[test]
fn a_route_from_one_place_to_another_is_joined_where_it_is_near() {
    let mut a = app();
    along(&mut a, &[(4000.0, 400.0), (4000.0, 300.0)], 0);
    let q = asked(&mut a);
    let [(_, Goal::Rejoin { ahead, start: false, .. })] = &q[..] else { panic!("{q:?}") };
    assert!(metres(ahead[0].0, at(4000.0, 0.0)) < 40.0);
    // Unless the rider wants all of it.
    a.seek_by_hand(Aim::Start, 100_000);
    let q = asked(&mut a);
    assert!(matches!(&q[..], [(_, Goal::Rejoin { ahead, start: true, .. })] if metres(ahead[0].0, at(0.0, 0.0)) < 40.0), "{q:?}");
}

#[test]
fn when_nothing_is_found_it_waits_before_asking_again() {
    let mut a = app();
    (0..30).for_each(|i| a.on_fix(fix(i as f32 * 6.0, 0.0, 90.0), i * 1000));
    let mut asks = 0;
    for i in 30..130u32 {
        a.on_fix(fix(180.0, (i - 30) as f32 * 6.0, 0.0), i * 1000);
        for (id, _) in asked(&mut a) {
            asks += 1;
            a.on_net(NetEvent::Way(id, Err("No way was found".into())), i * 1000);
        }
    }
    assert!((2..=4).contains(&asks), "{asks}");
}

#[test]
fn around_a_closed_road() {
    let mut a = app();
    (0..20).for_each(|i| a.on_fix(fix(i as f32 * 6.0, 0.0, 90.0), i * 1000));
    a.seek(Aim::Around(500.0), 20_000);
    let q = asked(&mut a);
    let [(id, Goal::Rejoin { skip, .. })] = &q[..] else { panic!() };
    assert_eq!(*skip, 500.0);
    let way = Route::new("".into(), vec![at(114.0, 0.0), at(200.0, 0.0), at(200.0, 100.0), at(900.0, 100.0), at(900.0, 0.0)], vec![], vec![]);
    a.on_net(NetEvent::Way(*id, Ok(Box::new(way))), 20_000);
    (20..34).for_each(|i| a.on_fix(fix(i as f32 * 6.0, 0.0, 90.0), i * 1000));
    assert!(a.on_a_way(), "still on the route, but the way counts");
    for (i, (e, n)) in (0..115).map(|i| (200.0 + i as f32 * 6.0, 100.0)).chain((0..17).map(|i| (900.0, 100.0 - i as f32 * 6.0))).chain((0..5).map(|i| (900.0 + i as f32 * 6.0, 0.0))).enumerate() {
        a.on_fix(fix(e, n, 90.0), 40_000 + i as u32 * 1000);
    }
    assert!(!a.on_a_way() && asked(&mut a).is_empty());
}

#[test]
fn every_bend_is_announced_once() {
    // Ten hairpins of 10 m radius with 250 m between them, going up the slope from side to side.
    let mut m = vec![];
    for k in 0..11 {
        let (north, east) = (k as f32 * 20.0, k % 2 == 0);
        m.extend((0..=24).map(|i| i as f32 * 10.0 + 5.0).map(|e| (if east { e } else { 250.0 - e }, north)));
        if k < 10 {
            m.extend((1..9).map(|i| crate::geo::sin_cos_deg(i as f32 * 20.0)).map(|(s, c)| (if east { 245.0 + s * 10.0 } else { 5.0 - s * 10.0 }, north + 10.0 - c * 10.0)));
        }
    }
    let pts: Vec<Pt> = m.iter().map(|&(e, n)| at(e, n)).collect();
    for (kmh, want) in [(15.0, 0), (36.0, 10), (45.0, 10), (60.0, 10)] {
        let r = Route::new("H".into(), pts.clone(), vec![], vec![]);
        let (total, v) = (r.length(), kmh / 3.6);
        let mut a = by_itself(App::new(vec![], Some(r.clone())));
        let (mut d, mut t, mut said) = (0.0, 0, vec![]);
        while d < total {
            let i = r.dist.partition_point(|x| *x <= d).clamp(1, r.dist.len() - 1);
            let p = r.pts[i - 1].lerp(r.pts[i], (d - r.dist[i - 1]) / (r.dist[i] - r.dist[i - 1]));
            a.on_fix(Fix { pos: Some(p), speed_mps: v, course: Some(crate::geo::bearing(r.pts[i - 1], r.pts[i])), ..Fix::default() }, t);
            said.extend(core::iter::from_fn(|| a.next_request()).filter(|r| matches!(r, Request::Play(Sound::Bend | Sound::BendNow))).map(|_| d as u32));
            d += v;
            t += 1000;
        }
        assert_eq!(said.len(), want, "at {kmh} km/h: {said:?}");
    }
}

#[test]
fn whoever_waits_for_the_satellites_hears_it() {
    let mut a = App::new(vec![], None);
    let here = Fix { pos: Some(Pt::from_lat_lon(45.0, 6.0)), ..Fix::default() };
    let mut n = 0;
    for f in [Fix::default(), Fix::default(), here, here, Fix::default(), here] {
        n += 1;
        a.on_fix(f, n * 1000);
        let heard = core::iter::from_fn(|| a.next_request()).any(|r| r == Request::Play(Sound::Fix));
        assert_eq!(heard, n == 3, "{n}");
    }
}

/// Rides along these places at 6 m/s and tells what is heard, and where.
fn heard(a: &mut App, places: &[Pt]) -> Vec<(f32, Sound)> {
    let (mut o, mut t, mut m) = (Vec::new(), 0, 0.0);
    for w in places.windows(2) {
        let (len, k) = (w[0].units_to(w[1]) * w[0].metres_per_unit(), 6.0);
        let n = (len / k) as i32;
        for i in 0..n {
            let at = |a: i32, b: i32| a + ((b - a) as f32 * i as f32 / n as f32) as i32;
            t += 1000;
            m += k;
            a.on_fix(Fix { pos: Some(Pt::new(at(w[0].x, w[1].x), at(w[0].y, w[1].y))), speed_mps: 6.0, course: Some(crate::geo::bearing(w[0], w[1])), ..Fix::default() }, t);
            while let Some(r) = a.next_request() {
                if let Request::Play(s) = r {
                    o.push((m, s));
                }
            }
        }
    }
    o
}

#[test]
fn arriving_is_heard_once_and_leaving_the_route_not_all_the_time() {
    let p = |n: f64, e: f64| Pt::from_lat_lon(45.0 + n / 111_200.0, 6.0 + e / 78_700.0);
    let route = || Route::new("x".into(), (0..=40).map(|i| p(0.0, i as f64 * 50.0)).collect(), vec![], vec![]);
    let mut a = App::new(vec![], Some(route()));
    a.settings.on(Setting::Sound).then_some(()).expect("the sound is on");
    // To its end, and a little back and forth there.
    let h = heard(&mut a, &[p(0.0, 0.0), p(0.0, 2000.0), p(0.0, 2020.0), p(0.0, 1990.0)]);
    assert_eq!(h.iter().filter(|h| h.1 == Sound::Arrived).count(), 1, "{h:?}");
    assert!(!h.iter().any(|h| h.1 == Sound::Lost), "{h:?}");
    // Off it and on again every hundred metres, along a path beside it.
    let mut a = App::new(vec![], Some(route()));
    let zigzag: Vec<Pt> = (0..16).map(|i| p(if i % 4 < 2 { 0.0 } else { 130.0 }, i as f64 * 60.0)).collect();
    let h: Vec<f32> = heard(&mut a, &zigzag).iter().filter(|h| h.1 == Sound::Lost).map(|h| h.0).collect();
    assert!(!h.is_empty() && h.windows(2).all(|w| w[1] - w[0] >= 180.0), "{h:?}");
}

#[test]
fn two_hints_before_each_turn() {
    let mut a = app();
    a.set(Setting::AutoZoom, false);
    let mut beeps = vec![];
    for i in 0..400 {
        let e = i as f32 * 6.0;
        a.on_fix(fix(e, 0.0, 90.0), i * 1000);
        beeps.extend(core::iter::from_fn(|| a.next_request()).filter_map(|r| if let Request::Play(s) = r { Some((e, s)) } else { None }));
    }
    assert_eq!(beeps.len(), 4, "{beeps:?}");
    assert!((880.0..900.0).contains(&beeps[0].0) && (970.0..1000.0).contains(&beeps[1].0), "{beeps:?}");
    assert!(beeps.iter().map(|b| b.1).eq([Sound::Turn, Sound::TurnNow, Sound::Turn, Sound::TurnNow]), "{beeps:?}");
    // Switching the sound on can be heard, and nothing can once it is off.
    a.toggle(Setting::Sound);
    a.act(crate::setup::Action::Lap, 400_000);
    assert!(core::iter::from_fn(|| a.next_request()).all(|r| !matches!(r, Request::Play(_))));
    a.toggle(Setting::Sound);
    assert!(core::iter::from_fn(|| a.next_request()).any(|r| r == Request::Play(Sound::Tap)));
}

#[test]
fn the_map_comes_closer_before_a_turn_unless_it_was_set_by_hand() {
    let mut a = app();
    let ride = |a: &mut App, from: u32, to: u32| {
        for i in from..to {
            a.on_fix(fix(i as f32 * 6.0, 0.0, 90.0), i * 1000);
            (0..10).for_each(|k| a.tick(i * 1000 + k * 100));
        }
    };
    ride(&mut a, 0, 90);
    assert!((a.scale() - 3.6).abs() < 0.2, "{}", a.scale());
    ride(&mut a, 90, 163);
    assert!((a.scale() - 1.7).abs() < 0.1, "{}", a.scale());
    ride(&mut a, 163, 180);
    assert!((a.scale() - 3.6).abs() < 0.2, "{}", a.scale());
    a.zoom_step(false, 180_000);
    let s = a.scale();
    ride(&mut a, 180, 235);
    assert_eq!(a.scale(), s);
    ride(&mut a, 235, 250);
    assert!((a.scale() - 3.6).abs() < 0.2, "{}", a.scale());
}

#[test]
fn every_climb_can_be_looked_at_and_then_its_own_comes_back() {
    let r = crate::climbs::tests::hills(&[(1000.0, 0.0), (1500.0, 6.0), (1500.0, -4.0), (1200.0, 8.0), (1500.0, -4.0), (2000.0, 5.0), (800.0, -2.0)]);
    let line = r.clone();
    let mut a = by_itself(App::new(vec![], Some(r)));
    let ride = |a: &mut App, m: u32, now: u32| {
        let i = line.dist.partition_point(|d| *d < m as f32).min(line.pts.len() - 1);
        a.on_fix(Fix { pos: Some(line.pts[i]), speed_mps: 8.0, course: Some(90.0), ..Fix::default() }, now);
    };
    (0..60).for_each(|i| ride(&mut a, i * 8, i * 1000));
    let page = a.find_page(Figure::ClimbView).unwrap();
    a.go_to(page);
    let cells = a.cells();
    let b = a.cell_box(&cells, cells.all().iter().find(|c| c.shows == Figure::ClimbView).unwrap());
    let tap = |a: &mut App, right: bool, now: u32| {
        a.on_touch(&[(if right { b.0 + b.2 - 20 } else { b.0 + 20 }, b.1 + b.3 / 2)], now);
        a.on_touch(&[], now + 60);
    };
    let shown = |a: &App| a.climb_shown().map(|c| c.0);
    let arrows = |a: &App| (a.other_climb(-1).is_some(), a.other_climb(1).is_some());
    assert_eq!((shown(&a), arrows(&a)), (Some(0), (false, true)));
    tap(&mut a, false, 61_000);
    assert_eq!(shown(&a), Some(0), "nothing before the first");
    tap(&mut a, true, 62_000);
    assert_eq!((shown(&a), arrows(&a)), (Some(1), (true, true)));
    // The figures of the page are about the same climb, 3 km ahead.
    let grade = a.climb_shown().unwrap().1.average();
    assert!((7.0..8.6).contains(&grade), "{grade}");
    assert!(a.known(Figure::TopGrade).is_some() && a.known(Figure::TopDistance).unwrap().1 == "FOOT KM");
    tap(&mut a, true, 70_000);
    tap(&mut a, true, 75_000);
    assert_eq!((shown(&a), arrows(&a)), (Some(2), (true, false)), "nothing after the last");
    // Every tap gives it its time again; riding on does not end it, time does.
    for t in 76..90 {
        ride(&mut a, 480 + (t - 76) * 8, t * 1000);
        a.tick(t * 1000 + 50);
        assert_eq!(shown(&a), Some(2), "after {t} s");
    }
    a.dirty = false;
    a.tick(75_000 + 60 + crate::ui::PEEK_MS + 100);
    assert!(a.dirty && shown(&a) == Some(0) && a.peek.is_none());
    // Stepping back to one's own is the end of it as well.
    tap(&mut a, true, 100_000);
    tap(&mut a, false, 101_000);
    assert!(shown(&a) == Some(0) && a.peek.is_none());
    // So is another page, and another route.
    tap(&mut a, true, 102_000);
    a.turn_page(1);
    a.turn_page(-1);
    assert_eq!(shown(&a), Some(0));
    tap(&mut a, true, 103_000);
    a.nav = Some(crate::nav::Navigator::new(crate::climbs::tests::hills(&[(300.0, 0.0), (1500.0, 6.0), (300.0, 0.0), (900.0, -4.0), (1500.0, 7.0)])));
    assert!(a.peek.is_some() && shown(&a) == Some(0), "another route has other climbs");
    a.nav = Some(crate::nav::Navigator::new(line.clone()));
    // The foot of a climb: what matters now is this one.
    (0..60).for_each(|i| ride(&mut a, 300 + i * 8, 110_000 + i * 1000));
    a.go_to(page);
    tap(&mut a, true, 171_000);
    assert_eq!(shown(&a), Some(1));
    (0..30).for_each(|i| ride(&mut a, 780 + i * 8, 172_000 + i * 400));
    assert!(a.climbing == Some(0) && shown(&a) == Some(0));
    // After the last one they can all be looked at, from the last to the first.
    a.climbing = None;
    a.nav = None;
    tap(&mut a, true, 200_000);
    assert!(shown(&a).is_none() && arrows(&a) == (false, false));
    a.nav = Some(crate::nav::Navigator::new(line.clone()));
    (0..60).for_each(|i| ride(&mut a, 8900 + i * 8, 210_000 + i * 1000));
    a.go_to(page);
    assert_eq!((shown(&a), arrows(&a)), (None, (true, false)));
    let mut px = vec![0; 240 * 320];
    for (i, at) in [Some(2), Some(1), Some(0), Some(0)].into_iter().enumerate() {
        tap(&mut a, false, 271_000 + i as u32 * 1000);
        assert_eq!(shown(&a), at);
        assert!(a.known(Figure::TopDistance).unwrap().1 == "CLIMB KM");
        a.draw(&mut crate::raster::Canvas::new(&mut px, 240, 320), 271_500 + i as u32 * 1000);
    }
    (0..3).for_each(|i| tap(&mut a, true, 280_000 + i * 1000));
    assert!(shown(&a).is_none() && a.peek.is_none(), "back to the whole route");
}

#[test]
fn the_climb_page_opens_at_the_foot_and_closes_at_the_top() {
    // Flat, then 1.5 km at 6 %, then down.
    let r = crate::climbs::tests::hills(&[(1000.0, 0.0), (1500.0, 6.0), (1500.0, -4.0)]);
    let line = r.clone();
    let mut a = by_itself(App::new(vec![], Some(r)));
    let mut open = vec![];
    for m in (0..3400).step_by(8) {
        let i = line.dist.partition_point(|d| *d < m as f32).min(line.pts.len() - 1);
        let before = a.at;
        a.on_fix(Fix { pos: Some(line.pts[i]), speed_mps: 8.0, course: Some(90.0), ..Fix::default() }, m * 125);
        if a.at != before {
            open.push((a.page().has(Figure::ClimbView), m));
        }
    }
    assert!(matches!(&open[..], [(true, x), (false, y)] if (800..1150).contains(x) && (2350..2650).contains(y)), "{open:?}");
}

/// On the way to a place 3 km north, by a road that begins 400 m east of the rider.
fn to_a_place() -> (App<'static>, u32) {
    let mut a = by_itself(App::new(vec![], None));
    let t = along(&mut a, &[(-60.0, 0.0), (0.0, 0.0)], 0);
    a.set_off_to(at(0.0, 3000.0), "The place", t);
    let q = asked(&mut a);
    assert!(matches!(q[..], [(_, Goal::To(_))]), "{q:?}");
    a.on_way(q[0].0, Ok(Box::new(drawn(&EAST))), t);
    assert!(a.on_a_way());
    (a, t)
}
const EAST: [(f32, f32); 4] = [(0.0, 0.0), (400.0, 0.0), (400.0, 3000.0), (0.0, 3000.0)];

#[test]
fn whoever_never_takes_the_way_gets_another_one_but_not_at_every_crossing() {
    let (mut a, mut t) = to_a_place();
    // They ride west and then north on a road of their own, and each answer leads back to the east.
    let mut found: Vec<f32> = vec![];
    for i in 0..90 {
        let p = |i: u32| (-300.0f32.min(i as f32 * 60.0), (i as f32 * 60.0 - 300.0).max(0.0) * 0.5);
        t = along(&mut a, &[p(i), p(i + 1)], t);
        for (id, _) in asked(&mut a) {
            found.push(i as f32 * 60.0);
            let here = p(i + 1);
            a.on_way(id, Ok(Box::new(drawn(&[here, (here.0 + 30.0, here.1), (400.0, here.1), EAST[2], EAST[3]]))), t);
        }
    }
    assert!(found.first().is_some_and(|m| *m < 400.0), "the first one soon: {found:?}");
    assert!((3..=8).contains(&found.len()), "{found:?}");
    let apart: Vec<f32> = found.windows(2).map(|w| w[1] - w[0]).collect();
    assert!(apart.last().unwrap() > &900.0, "and then more and more seldom: {found:?}");
}

#[test]
fn whoever_goes_past_the_place_on_another_road_has_been_there() {
    // They go straight to it. The map does not know their road, and every answer begins beside it and leads round.
    let (mut a, mut t) = to_a_place();
    let (mut arrived, mut ways) = (None, 0);
    for i in 0..60 {
        let n = i as f32 * 60.0;
        t = along(&mut a, &[(-15.0, n), (-15.0, n + 60.0)], t);
        for (id, _) in asked(&mut a) {
            ways += 1;
            a.on_way(id, Ok(Box::new(drawn(&[(60.0, n), (400.0, n), (400.0, 4000.0), (0.0, 4000.0), (0.0, 3000.0)]))), t);
        }
        if !a.on_a_way() && arrived.is_none() {
            arrived = Some(n + 60.0);
        }
    }
    assert!(ways >= 3 && arrived.is_some_and(|m| (2900.0..3200.0).contains(&m)), "{arrived:?} after {ways} ways");
}

#[test]
fn only_who_comes_from_farther_away_goes_past_a_place() {
    let after = |m: &[f32]| { let mut p = Passing::default(); m.iter().for_each(|m| p.step(*m, false)); p };
    assert_eq!(after(&[20.0, 60.0, 10.0]), Passing::Near, "they set off beside it");
    assert_eq!(after(&[20.0, 160.0, 40.0]), Passing::Away);
    assert_eq!(after(&[160.0, 20.0, 300.0]), Passing::Past);
    assert_eq!(after(&[160.0, 20.0, 600.0]), Passing::Away, "it was not where they wanted to go after all");
    let stop = |m: &[f32]| { let mut p = Passing::default(); m.iter().for_each(|m| p.step(*m, true)); p };
    assert_eq!(stop(&[20.0, 55.0, 10.0]), Passing::Near, "they set off beside it");
    assert_eq!(stop(&[70.0, 40.0, 80.0]), Passing::Past, "two stops may be close together");
}
