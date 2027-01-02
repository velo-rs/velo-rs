use super::*;
use crate::guide::tests::{along, at, by_itself, drawn, LOOP};
use crate::nav::Navigator;
use crate::net::Request;
use crate::nmea::Fix;
use crate::route::{Cue, Route};
use alloc::{vec, vec::Vec};

/// With a cue at every corner.
fn turning(p: &[(f32, f32)]) -> Route {
    let r = drawn(p);
    let corner = |c: &(f32, f32)| r.pts.iter().position(|q| *q == at(c.0, c.1)).unwrap() as u32;
    let mut cues: Vec<Cue> = p[1..p.len() - 1].iter().map(|c| Cue { point: corner(c), turn: Turn::Left, exit: 0, road: "X".into() }).collect();
    cues.extend(r.cues.iter().cloned());
    Route::new("R".into(), r.pts, vec![], cues)
}
/// On the way to a place, which need not be where the way ends.
fn going(way: &[(f32, f32)], place: (f32, f32)) -> App<'static> {
    let mut a = by_itself(App::new(vec![], None));
    set_off(&mut a, way, place);
    a
}
fn set_off(a: &mut App, way: &[(f32, f32)], place: (f32, f32)) {
    let mut nav = Navigator::new(turning(way));
    (0..2).for_each(|_| { nav.update(at(way[0].0, way[0].1), None, 0.0); });
    a.finder.way = Some(Way { nav, aim: Aim::Place(at(place.0, place.1), "The lake".into()), joins: 0.0, began: 0.0 });
}
fn following(route: Route) -> App<'static> {
    let mut a = by_itself(App::new(vec![], Some(route)));
    a.route_name = "R".into();
    a
}
/// How often it was said that they are there, and how many ways were looked for.
fn heard(a: &mut App) -> (usize, usize) {
    let all: Vec<Request> = core::iter::from_fn(|| a.next_request()).collect();
    (all.iter().filter(|r| **r == Request::Play(Sound::Arrived)).count(), all.iter().filter(|r| matches!(r, Request::FindWay(..))).count())
}
/// What was written last, for the next start.
fn kept(a: &mut App) -> crate::net::Config {
    core::iter::from_fn(|| a.next_request()).filter_map(|r| if let Request::Save(c) = r { Some(*c) } else { None }).last().unwrap()
}
/// Stands still for so many seconds, or has no signal there.
fn stand(a: &mut App, pos: Option<Pt>, seconds: u32, t: u32) -> u32 {
    for i in 0..seconds {
        a.on_fix(Fix { pos, ..Fix::default() }, t + i * 1000);
        (0..5).for_each(|k| a.tick(t + i * 1000 + k * 200));
    }
    t + seconds * 1000
}
/// Until when the way goes on for somebody who stays here, if it ends within ten minutes.
fn stays(a: &mut App, pos: Option<Pt>, t: u32) -> Option<u32> {
    (0..600).find(|i| { stand(a, pos, 1, t + i * 1000); a.guide().is_none() })
}

#[test]
fn near_enough_is_there() {
    // The place is the middle of a house, 30 m from the road.
    let mut a = going(&[(0.0, 0.0), (1000.0, 0.0)], (1000.0, 30.0));
    let t = along(&mut a, &[(0.0, 0.0), (955.0, 0.0)], 0);
    assert!(a.on_a_way() && a.alert.is_none() && heard(&mut a) == (0, 0));
    let t = along(&mut a, &[(955.0, 0.0), (980.0, 0.0)], t);
    let card = a.alert.clone().unwrap();
    assert!(!a.on_a_way() && (&*card.title, &*card.line) == ("Arrived", "The lake"));
    // Whoever rides on afterwards does so in peace, and it is not gone on with after a restart.
    along(&mut a, &[(980.0, 0.0), (3000.0, 0.0)], t);
    assert_eq!(heard(&mut a), (1, 0));
    assert_eq!(a.still_to_come(), 0);
}

#[test]
fn the_last_turn_comes_first() {
    let way = [(0.0, 0.0), (1000.0, 0.0), (1000.0, 35.0)];
    let mut a = going(&way, way[2]);
    let t = along(&mut a, &[way[0], (995.0, 0.0)], 0);
    assert!(a.on_a_way(), "36 m from it, but round the corner");
    along(&mut a, &[way[1], (1000.0, 20.0)], t);
    assert!(!a.on_a_way() && heard(&mut a) == (1, 0));
    // Whoever waits at a traffic light there is not there yet, and whoever stays longer is.
    let mut a = going(&way, way[2]);
    let t = along(&mut a, &[way[0], (985.0, 0.0)], 0);
    assert_eq!(stays(&mut a, Some(at(985.0, 0.0)), t), Some(60));
}

#[test]
fn a_zigzag_before_the_end_has_to_be_ridden() {
    // The line of the map lies 30 m south of the road, so its last leg is the nearest one to whoever rides the first.
    let way = [(0.0, 0.0), (1000.0, 0.0), (950.0, 35.0), (1020.0, 35.0)];
    let road = way.map(|p| (p.0, p.1 + 30.0));
    let mut a = going(&way, way[3]);
    let t = along(&mut a, &road[..3], 0);
    assert!(a.on_a_way() && heard(&mut a).0 == 0);
    along(&mut a, &road[2..], t);
    assert!(!a.on_a_way() && heard(&mut a).0 == 1);
    // Whoever cuts it short and stops there has arrived as well.
    let mut a = going(&way, way[3]);
    let t = along(&mut a, &[road[0], (995.0, 30.0)], 0);
    assert!(a.on_a_way());
    assert!(stays(&mut a, Some(at(995.0, 30.0)), t).is_some_and(|s| s <= 15));
}

#[test]
fn one_fast_second_is_the_receiver_and_two_are_the_rider() {
    let way = [(0.0, 0.0), (1000.0, 0.0)];
    for (fast, want) in [(1, Some(60)), (2, None)] {
        let mut a = following(drawn(&way));
        let t = along(&mut a, &[way[0], (940.0, 0.0)], 0);
        // Every twenty seconds it says that somebody who stands there rides.
        let there = (0..180).find(|i| {
            let speed_mps = if i % 20 < fast && *i > 0 { 3.0 } else { 0.3 };
            a.on_fix(Fix { pos: Some(at(940.0, 0.0)), speed_mps, ..Fix::default() }, t + i * 1000);
            (0..5).for_each(|k| a.tick(t + i * 1000 + k * 200));
            a.guide().is_none()
        });
        // Not in that second itself.
        assert_eq!(there.map(|s| s - s % 5), want, "{fast}");
    }
}

#[test]
fn whoever_stops_short_of_it_has_arrived() {
    let way = [(0.0, 0.0), (1000.0, 0.0)];
    // Metres before the end, and how long it takes. With no signal, as in a garage, it is the same.
    for (short, want) in [(60.0, Some(60)), (110.0, None)] {
        for signal in [true, false] {
            for route in [true, false] {
                let mut a = if route { following(drawn(&way)) } else { going(&way, way[1]) };
                let t = along(&mut a, &[way[0], (1000.0 - short, 0.0)], 0);
                let here = Some(at(1000.0 - short, 0.0));
                let t = stand(&mut a, here, 5, t);
                assert_eq!(stays(&mut a, here.filter(|_| signal), t), want.map(|s| s - 5), "{short} m, signal {signal}, route {route}");
                assert_eq!(heard(&mut a), (want.is_some() as usize, 0));
            }
        }
    }
    // Not where they chose it.
    let mut a = going(&[(0.0, 0.0), (70.0, 0.0)], (70.0, 0.0));
    assert_eq!(stays(&mut a, Some(at(0.0, 0.0)), 0), None);
}

#[test]
fn the_other_bank_of_the_river_is_not_it() {
    let way = [(-1000.0, 0.0), (500.0, 0.0), (500.0, 60.0), (0.0, 60.0)];
    let mut a = going(&way, way[3]);
    let t = along(&mut a, &[way[0], (0.0, 0.0)], 0);
    let t = stand(&mut a, Some(at(0.0, 0.0)), 120, t);
    assert!(a.on_a_way(), "a closed railway crossing takes that long");
    let t = along(&mut a, &[(0.0, 0.0), way[1], way[2], (100.0, 60.0)], t);
    assert!(a.on_a_way() && heard(&mut a) == (0, 0));
    along(&mut a, &[(100.0, 60.0), (20.0, 60.0)], t);
    assert_eq!(heard(&mut a), (1, 0));
    // It was this bank after all.
    let mut a = going(&way, way[3]);
    let t = along(&mut a, &[way[0], (0.0, 0.0)], 0);
    assert_eq!(stays(&mut a, Some(at(0.0, 0.0)), t), Some(180));
    // A route may pass its own end long before it: nobody who has lunch there has arrived.
    let mut a = following(drawn(&way));
    let t = along(&mut a, &[way[0], (0.0, 0.0)], 0);
    assert_eq!(stays(&mut a, Some(at(0.0, 0.0)), t), None);
}

#[test]
fn a_car_park_before_it_needs_no_way_back() {
    let way = [(0.0, 0.0), (1000.0, 0.0)];
    for route in [true, false] {
        // Whether a way back is looked for by itself or not.
        for reroute in [0, 1] {
            let mut a = if route { following(drawn(&way)) } else { going(&way, way[1]) };
            a.set_opt(crate::setup::Opt::Reroute, reroute);
            let t = along(&mut a, &[way[0], (940.0, 0.0)], 0);
            along(&mut a, &[(940.0, 0.0), (950.0, 60.0), (1040.0, 60.0), (950.0, 60.0)], t);
            assert!(a.guide().is_none() && heard(&mut a) == (1, 0), "route {route}, {reroute}");
        }
    }
    // Farther away it is a detour.
    let mut a = going(&way, way[1]);
    let t = along(&mut a, &[way[0], (700.0, 0.0)], 0);
    along(&mut a, &[(700.0, 0.0), (700.0, 120.0)], t);
    assert!(a.on_a_way() && heard(&mut a) == (0, 1));
}

#[test]
fn a_new_search_may_say_so_too() {
    let mut a = going(&[(0.0, 0.0), (1000.0, 0.0)], (1000.0, 0.0));
    let t = along(&mut a, &[(0.0, 0.0), (900.0, 0.0), (900.0, 150.0)], 0);
    assert!(heard(&mut a) == (0, 1));
    let id = a.finder.search.as_ref().unwrap().id;
    a.on_way(id, Err(crate::roads::THERE.into()), t);
    assert!(!a.on_a_way() && a.alert.as_ref().unwrap().title == "Arrived");
}

#[test]
fn a_route_ends_and_does_not_come_back() {
    let mut a = following(drawn(&[(0.0, 0.0), (1000.0, 0.0)]));
    let t = along(&mut a, &[(0.0, 0.0), (950.0, 0.0)], 0);
    a.save_settings();
    assert_eq!(kept(&mut a).route, "R");
    let t = along(&mut a, &[(950.0, 0.0), (970.0, 0.0)], t);
    assert!(a.nav.is_none() && a.alert.as_ref().unwrap().line == "R");
    assert_eq!(kept(&mut a).route, "");
    along(&mut a, &[(970.0, 0.0), (1000.0, 0.0), (1000.0, 800.0)], t);
    assert_eq!(heard(&mut a), (0, 0));
}

#[test]
fn a_route_goes_on_after_a_stop_at_a_place() {
    let mut a = following(drawn(&[(0.0, 0.0), (3000.0, 0.0)]));
    let t = along(&mut a, &[(0.0, 0.0), (1000.0, 0.0)], 0);
    let way = [(1000.0, 0.0), (1000.0, 500.0)];
    set_off(&mut a, &way, way[1]);
    let t = along(&mut a, &way, t);
    assert!(!a.on_a_way() && a.nav.is_some() && heard(&mut a) == (1, 0));
    // Riding on from there, the way back to it is looked for.
    along(&mut a, &[way[1], (1200.0, 500.0)], t);
    assert_eq!(heard(&mut a), (0, 1));
}

#[test]
fn a_loop_stays_for_another_round_only() {
    let mut p = LOOP;
    (p[3].1, p[4].1) = (0.0, 0.0);
    let mut a = following(drawn(&p));
    // Waiting for the others at its start is no arrival, nor is setting off there.
    let t = stand(&mut a, Some(at(0.0, 0.0)), 300, 0);
    let t = along(&mut a, &[p[0], (0.0, 400.0)], t);
    assert!(!a.round_over() && heard(&mut a) == (0, 0));
    let t = along(&mut a, &[(0.0, 400.0), p[1], p[2], p[3], p[4]], t);
    assert!(a.round_over() && heard(&mut a) == (1, 0));
    // A short rest, and once more.
    let t = stand(&mut a, Some(at(0.0, 0.0)), 170, t);
    let t = along(&mut a, &p[..2], t);
    assert!(!a.round_over() && a.nav.as_ref().unwrap().rounds == 1 && heard(&mut a) == (0, 0));
    let t = along(&mut a, &p[1..], t);
    assert!(a.round_over() && heard(&mut a) == (1, 0));
    // Home by another road.
    along(&mut a, &[p[4], (-140.0, 0.0)], t);
    assert!(a.nav.is_some());
    along(&mut a, &[(-140.0, 0.0), (-160.0, 0.0)], t);
    assert!(a.nav.is_none() && heard(&mut a) == (0, 0));

    // Or it ends with the rest there, with another goal, or when the unit goes off.
    let arrived = || {
        let mut a = following(drawn(&p));
        let t = along(&mut a, &p, 0);
        assert!(a.round_over());
        (a, t)
    };
    let (mut a, t) = arrived();
    assert_eq!(stays(&mut a, Some(at(0.0, 0.0)), t), Some(180));
    let (mut a, t) = arrived();
    a.switch_off(t);
    assert!(a.nav.is_none() && kept(&mut a).route.is_empty());
    let (mut a, _) = arrived();
    a.drop_round();
    assert!(a.nav.is_none());
    // Stopped a little before its end it is the same.
    let mut a = following(drawn(&p));
    let t = along(&mut a, &[p[0], p[1], p[2], p[3], (60.0, 0.0)], 0);
    let t = stand(&mut a, Some(at(60.0, 0.0)), 62, t);
    assert!(a.round_over() && heard(&mut a) == (1, 0));
    along(&mut a, &p[..2], t);
    assert!(!a.round_over() && a.nav.as_ref().unwrap().rounds == 1);
}

#[test]
fn the_door_behind_the_start_is_no_second_arrival() {
    let mut p = LOOP;
    (p[3].1, p[4].1) = (0.0, 0.0);
    let mut a = following(drawn(&p));
    let t = along(&mut a, &p, 0);
    assert_eq!(heard(&mut a), (1, 0));
    // Home is a little way down the first road, and some steps from it. That was no other round.
    let t = along(&mut a, &[p[0], (0.0, 300.0), (-80.0, 300.0)], t);
    stand(&mut a, Some(at(-80.0, 300.0)), 30, t);
    assert!(a.nav.as_ref().is_none_or(|n| n.rounds == 0) && heard(&mut a) == (0, 0));
}

#[test]
fn a_ride_that_is_repeated_is_over_at_its_end_and_not_before_its_start() {
    // A round of the town and one of the country. The record begins at the door and goes on for a little past it, or it ends
    // a little before it.
    for side in [350.0, 3000.0] {
        for past in [100.0, 20.0, -25.0] {
            let ring = [(0.0, 0.0), (0.0, side), (side, side), (side, 0.0), (-past, 0.0)];
            let mut a = following(turning(&ring));
            // Waiting for the satellites and for the others, and pushing the bicycle to the street.
            let t = stand(&mut a, None, 20, 0);
            let t = stand(&mut a, Some(at(12.0, 9.0)), 200, t);
            let t = along(&mut a, &[(12.0, 9.0), (0.0, 0.0)], t);
            assert!(heard(&mut a).0 == 0 && a.nav.is_some() && !a.round_over(), "{side}, {past}: over before it began");
            let t = along(&mut a, &[(0.0, 0.0), (0.0, side), (side, side), (side, 100.0)], t);
            assert!(heard(&mut a) == (0, 0) && !a.round_over(), "{side}, {past}: over on the way");
            // Home, where they stop, or go on to where the record ends.
            let t = along(&mut a, &[(side, 100.0), (side, 0.0), (0.0, 0.0)], t);
            let t = stand(&mut a, Some(at(0.0, 0.0)), 70, t);
            assert_eq!(heard(&mut a), (1, 0), "{side}, {past}: at the door");
            along(&mut a, &[(0.0, 0.0), (-past.max(0.0), 0.0)], t);
            assert_eq!(heard(&mut a), (0, 0), "{side}, {past}: once is enough");
        }
    }
}

#[test]
fn whoever_comes_home_by_another_road_has_arrived() {
    // Up a valley and down again, and at the end once more round a hill. The rider leaves that out and goes home on another
    // street, so soon that they cannot have been round it.
    let ring = [(0.0, 0.0), (0.0, 12_000.0), (1000.0, 12_000.0), (1000.0, 1000.0), (3000.0, 1000.0), (3000.0, 0.0), (0.0, 0.0)];
    let home = (60.0, 50.0);
    let mut a = following(drawn(&ring));
    a.set_opt(crate::setup::Opt::Reroute, 1);
    let t = along(&mut a, &[ring[0], ring[1], ring[2], ring[3], (60.0, 1000.0), home], 0);
    let t = stand(&mut a, Some(at(home.0, home.1)), 50, t);
    assert!(!a.round_over() && heard(&mut a).0 == 0, "at a traffic light");
    let t = stand(&mut a, Some(at(home.0, home.1)), 12, t);
    assert!(a.round_over() && heard(&mut a).0 == 1);
    stand(&mut a, Some(at(home.0, home.1)), 60, t);
    assert_eq!(heard(&mut a).0, 0);
    // Whoever has not ridden most of it only passes there.
    let mut a = following(drawn(&ring));
    a.set_opt(crate::setup::Opt::Reroute, 1);
    let t = along(&mut a, &[ring[0], (0.0, 3000.0), (60.0, 3000.0), home], 0);
    stand(&mut a, Some(at(home.0, home.1)), 100, t);
    assert!(!a.round_over() && heard(&mut a).0 == 0);
}

#[test]
fn switched_off_there_it_is_over() {
    let way = [(0.0, 0.0), (1000.0, 0.0)];
    for (to, over) in [(930.0, true), (800.0, false)] {
        let mut a = following(drawn(&way));
        let t = along(&mut a, &[way[0], (to, 0.0)], 0);
        a.switch_off(t);
        assert!(a.nav.is_none() == over && a.route_name.is_empty() == over, "{to}");
        let mut a = going(&way, way[1]);
        a.goals.recent = vec![(at(1000.0, 0.0), "The lake".into())];
        let t = along(&mut a, &[way[0], (to, 0.0)], 0);
        a.switch_off(t);
        assert_eq!(kept(&mut a).heading, !over as u8, "{to}");
    }
}

#[test]
fn it_ends_with_the_recording() {
    use crate::pages::{button, Act};
    let end = |a: &mut App, keep: bool, t: u32| a.perform(button("", true, Act::EndRide(keep)), t);
    let way = [(0.0, 0.0), (5000.0, 0.0)];
    // Finished with a button, saved or thrown away on the page that asks.
    for how in 0..3 {
        for route in [true, false] {
            for (metres, over) in [(600.0, true), (30.0, false)] {
                let mut a = if route { following(drawn(&way)) } else { going(&way, way[1]) };
                let t = along(&mut a, &[way[0], (metres, 0.0)], 0);
                match how {
                    0 => a.finish(t),
                    k => end(&mut a, k == 1, t),
                }
                assert!(a.ride.metres == 0.0 && a.guide().is_none() == over, "{how}, route {route}, {metres} m");
                assert_eq!(heard(&mut a).0, 0, "nobody has arrived");
            }
        }
    }
}

#[test]
#[cfg_attr(not(feature = "developer"), ignore = "for the developer build")]
fn it_does_not_end_with_the_ride_of_the_demo() {
    use crate::pages::{button, Act};
    let way = [(0.0, 0.0), (5000.0, 0.0)];
    let mut a = following(drawn(&way));
    along(&mut a, &[way[0], (600.0, 0.0)], 0);
    a.toggle(crate::dev::Setting::Demo);
    a.perform(button("", true, Act::EndRide(true)), 200_000);
    a.toggle(crate::dev::Setting::Demo);
    assert!(a.nav.is_some() && a.route_name == "R");
}

#[test]
fn a_made_up_ride_shows_the_end_and_begins_again() {
    let mut a = following(drawn(&[(0.0, 0.0), (600.0, 0.0)]));
    a.start_preview();
    let mut told = 0;
    for t in 0..4000 {
        a.tick(t * 100);
        told += heard(&mut a).0;
        assert!(a.nav.is_some());
    }
    assert!(told > 1, "{told}");
    a.stop_preview();
    assert!(a.nav.is_some() && !a.round_over());
}
