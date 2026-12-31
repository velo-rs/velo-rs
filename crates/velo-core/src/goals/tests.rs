use super::*;
use crate::map::Class;
use crate::nav::State;
use crate::net::{Config, NetEvent};
use crate::nmea::Fix;
use crate::raster::Canvas;
use crate::{SCREEN_H, SCREEN_W};
use crate::route::Turn;
use crate::setup::Opt;
use crate::net::Request as R;

fn at(e: f32, n: f32) -> Pt {
    let o = Pt::from_lat_lon(45.0, 6.0);
    let k = o.metres_per_unit();
    Pt::new(o.x + (e / k) as i32, o.y - (n / k) as i32)
}
fn way(mix: f32) -> Box<Route> {
    Box::new(Route { mix: [mix, 200.0, 0.0, 30.0, 1.0], ..Route::new(String::new(), vec![at(0.0, 0.0), at(0.0, 900.0), at(800.0, 900.0)], vec![], vec![]) })
}
fn found(name: &str, class: Class, town: &str) -> Found {
    Found::sample(name, class, at(800.0, 900.0), town)
}
/// All that may be on these pages, for the tests that draw everything.
pub(crate) fn fill(a: &mut App, step: usize) {
    let list = vec![found("Rue de la Gare", Class::Minor, "Annecy"), found("Water", Class::WaterPoint, ""), found("Lyon", Class::City, "")];
    a.goals.hunt = (!step.is_multiple_of(5)).then(|| Hunt { id: 0, label: "gare".into(), list: if step % 5 > 2 { list } else { vec![] }, done: step.is_multiple_of(2), cut: !step.is_multiple_of(2), cramped: step % 4 == 2, what: What::Name("gare".into()) });
    let ways = [Some(Ok(way(step as f32 * 10.0))), (!step.is_multiple_of(3)).then(|| Err(crate::sketch::GAP.into())), None];
    a.goals.choice = (!step.is_multiple_of(4)).then(|| Choice { name: "Rue de la Gare".into(), about: "Street, Annecy".into(), at: at(800.0, 900.0), from: a.here().map(|p| (p, None)), paved: false, picture: None, ascent: [None; 3], missing: [None; 3], ways, parts: Parts { more: (0..step % MOST).map(|i| (at(i as f32 * 700.0, -900.0), format!("Village {i}"))).collect(), legs: core::array::from_fn(|_| (0..step % MOST).map(|_| Leg::of(&way(300.0))).collect()), ..Parts::default() }, asked: (step.is_multiple_of(2)).then(|| Pending { id: 7, index: 2, part: 0, owner: alloc::sync::Arc::new(()) }), chosen: step % 3 });
    a.goals.recent = vec![(at(10.0, 5000.0), "Lac".into()); step % (LATELY + 1)];
    if let Some(s) = a.storage.as_mut() {
        s.places = (!step.is_multiple_of(4)).then(|| (0..step % (crate::saved::MOST + 1)).map(|i| (at(i as f32 * 900.0, 900.0), format!("My {i}. place"))).collect());
    }
}
fn app() -> App<'static> {
    let mut a = App::new(vec![], None);
    a.set_opt(Opt::Record, 1);
    ride(&mut a, 0.0, 0.0, 0);
    asked(&mut a);
    a
}
fn ride(a: &mut App, e: f32, n: f32, now: u32) {
    a.on_fix(Fix { pos: Some(at(e, n)), speed_mps: 6.0, course: Some(0.0), ..Fix::default() }, now);
    a.tick(now);
}
fn asked(a: &mut App) -> Vec<R> {
    core::iter::from_fn(|| a.next_request()).filter(|r| !matches!(r, R::Save(_))).collect()
}
fn tap(a: &mut App, name: &str, now: u32) {
    let i = a.pages.last().map(|o| a.rows(&o.page)).unwrap().into_iter().position(|r| r.label == name).unwrap_or_else(|| panic!("no {name}"));
    let r = a.rows(&a.pages.last().unwrap().page).remove(i);
    a.perform(r, now);
}

#[test]
fn a_choice_ends_the_search() {
    let mut a = app();
    a.look_for("gare");
    let id = WANTED.load(Relaxed);
    a.on_found(id, vec![found("Gare", Class::Village, "")], false);
    a.choose_way(at(800.0, 900.0), "Gare".into(), String::new(), 0);
    assert!(WANTED.load(Relaxed) != id, "the chip is free for the way");
    // What still comes from it does not change the list under the finger.
    a.on_found(id, vec![], true);
    a.pages.pop();
    let rows = a.goal_rows(&Page::Found);
    assert!(a.goals.hunt.as_ref().is_some_and(|h| h.list.len() == 1 && h.done), "{}", rows.len());
    assert!(rows.iter().any(|r| r.label == "Search farther"));
}
#[test]
fn the_way_to_a_place_counts_as_a_route() {
    let mut a = app();
    a.look_for("col");
    let q = asked(&mut a);
    let [R::Search(id, ..)] = &q[..] else { panic!("{q:?}") };
    a.on_net(NetEvent::Found(*id, vec![found("Col de Test", Class::Pass, "")], true), 0);
    tap(&mut a, "Col de Test", 100);
    // Flat for a kilometre, then up to the pass at eight in a hundred.
    let pts: Vec<Pt> = (0..=40).map(|i| at(0.0, i as f32 * 100.0)).collect();
    let ele: Vec<i32> = (0..=40).map(|i| 5000 + (i - 10i32).max(0) * 80).collect();
    for _ in Lean::ALL {
        let q = asked(&mut a);
        let [R::FindWay(id, ..)] = &q[..] else { panic!("{q:?}") };
        let way = Route { mix: [4000.0, 0.0, 0.0, 0.0, 1.0], ..Route::new(String::new(), pts.clone(), ele.clone(), vec![]) };
        a.on_net(NetEvent::Way(*id, Ok(Box::new(way))), 200);
    }
    a.prepare_story(&a.theme().paper());
    let rows = a.rows(&Page::Plan);
    assert!(rows.iter().any(|r| r.label == "Climbing" && r.value == a.units().height(240.0)));
    assert!(rows.iter().any(|r| matches!(r.kind, Kind::Picture(_))));
    assert!(a.goals.choice.as_ref().unwrap().picture.is_some());
    a.pick_way(1);
    assert!(a.goals.choice.as_ref().unwrap().picture.is_none());
    tap(&mut a, "Go", 400);
    (0..=300).for_each(|i| ride(&mut a, 0.0, i as f32 * 5.0, 1000 + i * 1000));
    assert!(a.nav.is_none() && a.destination().as_deref() == Some("Col de Test"));
    assert!(a.followed().is_some_and(|n| n.profile.as_ref().is_some_and(|p| p.climbs.len() == 1)));
    assert!(a.climb_shown().is_some(), "they are on the climb");
    let rows = a.rows(&Page::Route);
    let has = |l: &str| rows.iter().any(|r| r.label == l);
    assert!(has("Col de Test") && has("Climbing left") && has("Turns") && has("Stop navigation"), "{:?}", rows.iter().map(|r| r.label.clone()).collect::<Vec<_>>());
    a.open_page(Page::Route);
    tap(&mut a, "Stop navigation", 400_000);
    assert!(a.destination().is_none() && a.followed().is_none());
}
#[test]
fn changing_the_paving_preference_invalidates_route_choices() {
    let mut a = app();
    let to = at(800.0, 900.0);
    let before = a.taste().paved;
    a.choose_way(to, "Test".into(), "".into(), 5);
    for k in 0..3 {
        let q = asked(&mut a);
        let [R::FindWay(id, who, _, _)] = &q[..] else { panic!("{k}: {q:?}") };
        assert_eq!(who.taste.paved, before);
        a.on_net(NetEvent::Way(*id, Ok(way(500.0))), 200 + k);
    }
    a.back(true);
    a.set(crate::dev::Setting::Paved, !before);
    assert_ne!(a.taste().paved, before);
    a.choose_way(to, "Test".into(), "".into(), 400);
    let q = asked(&mut a);
    assert!(q.iter().any(|r| matches!(r, R::FindWay(_, who, _, _) if who.taste.paved != before)), "no fresh route requested");
}

#[test]
fn all_choices_share_one_start_and_stale_work_stops() {
    let mut a = app();
    a.choose_way(at(800.0, 900.0), "Test".into(), "".into(), 10);
    let q = asked(&mut a);
    let [R::FindWay(id, first, _, active)] = &q[..] else { panic!() };
    assert!(active.wanted());
    ride(&mut a, 30.0, 0.0, 5000);
    let mut r = way(200.0);
    r.coverage_limited = true;
    a.on_net(NetEvent::Way(*id, Ok(r)), 5001);
    let q = asked(&mut a);
    let [R::FindWay(old, next, _, second)] = &q[..] else { panic!() };
    assert_eq!((next.at, next.course), (first.at, first.course));
    assert!(a.rows(&Page::Plan).iter().any(|r| r.label.contains("Long detour")));
    assert!(second.wanted());
    a.set_heights(vec![]);
    assert!(!second.wanted());
    a.on_net(NetEvent::Way(*old, Ok(way(200.0))), 5002);
    assert!(!a.rows(&Page::Plan).iter().any(|r| r.label == "Go"));
    a.step_goals(5003);
    let q = asked(&mut a);
    let [R::FindWay(_, _, _, third)] = &q[..] else { panic!() };
    assert!(third.wanted());
    a.back(true);
    assert!(!third.wanted());
}

#[test]
fn a_missing_map_is_offered_only_for_the_matching_choice() {
    let mut a = app();
    a.choose_way(at(800.0, 900.0), "Test".into(), "".into(), 10);
    for i in 0..2 {
        let q = asked(&mut a);
        let [R::FindWay(id, ..)] = &q[..] else { panic!() };
        let square = (200 + i, 150);
        a.on_net(NetEvent::MapGap(*id, square), 11);
        a.on_net(NetEvent::MapGap(*id + 9, (100, 100)), 12);
        let mut r = way(200.0);
        r.coverage_limited = true;
        a.on_net(NetEvent::Way(*id, if i == 0 { Err(crate::sketch::GAP.into()) } else { Ok(r) }), 13);
        a.pick_way(i as usize);
        let rows = a.goal_rows(&Page::Plan);
        assert!(rows.iter().any(|r| matches!(r.act, Act::Open(Page::Square(s)) if s == square)));
        assert_eq!(rows.iter().any(|r| r.label == "Go"), i == 1);
    }
    a.pick_way(0);
    tap(&mut a, "Check missing map", 20);
    assert!(matches!(a.pages.last().unwrap().page, Page::Square((200, 150))));
    assert!(!asked(&mut a).iter().any(|r| matches!(r, R::Download(_))));
}

#[test]
fn a_slow_request_may_still_return_a_valid_way() {
    let mut a = app();
    a.choose_way(at(800.0, 900.0), "Test".into(), "".into(), 10);
    let q = asked(&mut a);
    let [R::FindWay(first, ..)] = &q[..] else { panic!() };
    a.step_goals(120_011);
    let q = asked(&mut a);
    assert!(q.is_empty(), "repeated a pending search");
    a.on_net(NetEvent::Way(*first, Ok(way(500.0))), 120_012);
    assert!(a.rows(&Page::Plan).iter().any(|r| r.label == "Go"), "late result discarded, new requests = {q:?}");
}

#[test]
fn a_place_is_looked_for_chosen_and_reached() {
    let mut a = app();
    a.look_for("  gare ");
    let q = asked(&mut a);
    let [R::Search(id, from, What::Name(n))] = &q[..] else { panic!("{q:?}") };
    assert!(n == "gare" && *from == at(0.0, 0.0) && WANTED.load(Relaxed) >= *id);
    a.on_net(NetEvent::Found(id + 9, vec![found("Wrong", Class::Town, "")], true), 0);
    a.on_net(NetEvent::Found(*id, vec![found("Rue de la Gare", Class::Minor, "Annecy")], false), 0);
    tap(&mut a, "Rue de la Gare", 100);
    // One way after the other, the usual one first.
    for (k, lean) in Lean::ALL.into_iter().enumerate() {
        let q = asked(&mut a);
        let [R::FindWay(id, who, Goal::To(p), _)] = &q[..] else { panic!("{k}: {q:?}") };
        assert!(who.taste.lean == lean && *p == at(800.0, 900.0));
        a.on_net(NetEvent::Way(*id, if k == 1 { Err("No way was found".into()) } else { Ok(way(500.0)) }), 200);
    }
    assert!(asked(&mut a).is_empty());
    tap(&mut a, "Quiet", 300);
    assert!(!a.rows(&Page::Plan).iter().any(|r| r.label == "Go"), "there is no such way");
    tap(&mut a, "Direct", 300);
    tap(&mut a, "Go", 400);
    assert!(a.pages.is_empty() && a.on_a_way() && a.lean == Lean::Direct && a.whole.is_some());
    assert!((a.to_go().unwrap() - 1700.0).abs() < 20.0);
    // It is remembered, over a restart too.
    let c = a.config();
    assert!(c.heading == 1 && c.lean == 2 && c.recent == [(at(800.0, 900.0), "Rue de la Gare".into())], "{:?}", c.recent);
    (0..=150).for_each(|i| ride(&mut a, 0.0, i as f32 * 6.0, 1000 + i * 1000));
    for i in 0..=133 {
        a.on_fix(Fix { pos: Some(at(i as f32 * 6.0, 900.0)), speed_mps: 6.0, course: Some(90.0), ..Fix::default() }, 160_000 + i * 1000);
    }
    assert!(!a.on_a_way() && a.config().heading == 0 && a.config().recent.len() == 1);
}

#[test]
fn after_a_restart_the_way_goes_on_only_with_its_ride() {
    let c = Config { heading: 1, recent: vec![(at(0.0, 5000.0), "Lac".into())], ..Config::default() };
    for goes_on in [true, false] {
        let mut a = App::new(vec![], None);
        a.restore(c.clone());
        a.goals.go_on = goes_on;
        a.goals.waiting *= goes_on as u8;
        ride(&mut a, 0.0, 0.0, 1000);
        let n = asked(&mut a).iter().filter(|r| matches!(r, R::FindWay(..))).count();
        assert_eq!(n, usize::from(goes_on));
        assert!(a.config().heading == goes_on as u8 || a.finder.search.is_some());
    }
}

#[test]
fn the_last_places_are_few_and_fit_the_settings() {
    let mut a = app();
    for i in 0..20 {
        a.remember(at(i as f32 * 500.0, 0.0), &"é".repeat(i * 5));
    }
    a.remember(at(9000.0, 3.0), "Again");
    assert!(a.goals.recent.len() == LATELY && a.goals.recent[0].1 == "Again" && a.goals.recent[1].1.len() <= NAME);
    assert!(!a.goals.recent[1..].iter().any(|r| r.0 == at(9000.0, 0.0)), "the same place is there once");
    a.open_page(Page::WhereTo);
    tap(&mut a, "Clear recent places", 0);
    assert!(a.goals.recent.is_empty());
}

#[test]
fn a_place_is_saved_renamed_and_deleted() {
    let labels = |a: &App, p: &Page| a.rows(p).into_iter().map(|r| r.label).collect::<Vec<_>>();
    let type_name = |a: &mut App, name: &str| {
        let Some(Page::NamePlace(_, k)) = a.pages.last_mut().map(|o| &mut o.page) else { panic!("no keyboard") };
        let before = core::mem::replace(&mut k.text, name.into());
        a.finish_key(crate::keyboard::Typed::Join);
        before
    };
    let mut a = app();
    let (lac, home) = (at(10.0, 5000.0), at(800.0, 900.0));
    a.remember(lac, "Lac");
    // Before the chip has been read, nobody knows whether there is room.
    a.open_page(Page::Place(lac));
    assert!(!labels(&a, &Page::Place(lac)).iter().any(|l| l.starts_with("Save")));
    a.storage = Some(crate::storage::Storage { places: Some(vec![]), ..Default::default() });
    tap(&mut a, "Save place", 0);
    assert_eq!(type_name(&mut a, " Lake "), "", "a place on the map has no name");
    assert_eq!(asked(&mut a), [R::KeepPlace(lac, Some("Lake".into()))]);
    assert!(matches!(a.pages.last().map(|o| &o.page), Some(Page::Place(_))) && labels(&a, &Page::Place(lac)).contains(&"Saved place".into()));
    // It comes first, and is not among the last ones as well.
    let l = labels(&a, &Page::WhereTo);
    assert!(l[..2] == ["Saved", "Lake"] && !l.iter().any(|l| l == "Lac" || l == "Recent"), "{l:?}");
    // One that was found has a name already.
    a.back(true);
    a.choose_way(home, "Rue de la Gare".into(), "Street".into(), 0);
    asked(&mut a);
    tap(&mut a, "Save place", 0);
    assert_eq!(type_name(&mut a, "LAKE"), "Rue de la Gare");
    assert!(asked(&mut a).is_empty() && a.message.as_ref().is_some_and(|m| m.0 == "Name already used"));
    type_name(&mut a, "Home");
    assert_eq!(asked(&mut a), [R::KeepPlace(home, Some("Home".into()))]);
    assert_eq!(a.goals.choice.as_ref().unwrap().name, "Home");
    // What the chip says counts.
    a.on_net(NetEvent::Places(vec![(lac, "Lake".into()), (home, "Home".into())]), 0);
    tap(&mut a, "Saved place", 0);
    tap(&mut a, "Rename", 0);
    assert_eq!(type_name(&mut a, "Work"), "Home");
    tap(&mut a, "Delete place", 0);
    assert_eq!(asked(&mut a), [R::KeepPlace(home, Some("Work".into()))]);
    tap(&mut a, "Delete place", 0);
    assert_eq!(asked(&mut a), [R::KeepPlace(home, None)]);
    assert!(matches!(a.pages.last().map(|o| &o.page), Some(Page::Plan)) && labels(&a, &Page::Plan).contains(&"Save place".into()));
    // No more than there is room for, and none of them in the demo.
    a.storage.as_mut().unwrap().places = Some((0..crate::saved::MOST).map(|i| (at(i as f32 * 100.0, 0.0), format!("{i}"))).collect());
    assert!(a.rows(&Page::Place(lac)).iter().any(|r| r.label == "Save place" && r.value == "8 of 8" && matches!(r.kind, Kind::Button(false))));
    if crate::dev::ENABLED {
        a.set(crate::dev::Setting::Demo, true);
        a.keep_place(lac, None);
        assert!(a.saved().is_none() && a.save_row(lac, "").is_none() && !asked(&mut a).iter().any(|r| matches!(r, R::KeepPlace(..))));
    }
}

/// A square of 4 km with a turn in each corner, begun in the middle of its first side.
fn square() -> Box<Route> {
    let c = [(0.0, 0.0), (0.0, 1000.0), (1000.0, 1000.0), (1000.0, 0.0), (0.0, 0.0)];
    let mut pts = vec![];
    for s in c.windows(2) {
        pts.extend((0..20).map(|i| at(s[0].0 + (s[1].0 - s[0].0) * i as f32 / 20.0, s[0].1 + (s[1].1 - s[0].1) * i as f32 / 20.0)));
    }
    pts.push(at(0.0, 0.0));
    let cues = (1..4).map(|i| crate::route::Cue { point: i * 20, turn: Turn::Right, exit: 0, road: String::new() }).collect();
    Box::new(Route::new("Square".into(), pts, vec![], cues))
}
/// Goes along the square, so many metres from its start; negative speeds the other way round.
fn round(a: &mut App, from: f32, metres: f32, now: u32) -> u32 {
    let n = (metres.abs() / 6.0) as u32;
    for i in 0..n {
        let d = libm::fmodf(from + i as f32 * 6.0 * metres.signum() + 8000.0, 4000.0);
        let (s, r) = ((d / 1000.0) as usize, libm::fmodf(d, 1000.0));
        let (e, n) = [(0.0, r), (r, 1000.0), (1000.0, 1000.0 - r), (1000.0 - r, 0.0)][s.min(3)];
        let c = s as f32 * 90.0 + if metres < 0.0 { 180.0 } else { 0.0 };
        a.on_fix(Fix { pos: Some(at(e, n)), speed_mps: 6.0, course: Some(crate::geo::norm360(c)), ..Fix::default() }, now + i * 1000);
        a.tick(now + i * 1000);
    }
    now + n * 1000
}

#[test]
fn a_loop_ends_where_it_was_begun_unless_told_otherwise() {
    let mut a = App::new(vec![], None);
    a.set_opt(Opt::Record, 1);
    a.on_net(NetEvent::Route("Square".into(), Ok(square())), 0);
    let now = round(&mut a, 1500.0, 1200.0, 0);
    assert!((a.to_go().unwrap() - 2800.0).abs() < 60.0, "{:?}", a.to_go());
    a.open_page(Page::Route);
    assert!(a.rows(&Page::Route).iter().any(|r| r.label == "Loop ends" && r.value == "Where you began"));
    asked(&mut a);
    tap(&mut a, "End at route start", now);
    assert_eq!(asked(&mut a), [R::OpenRoute("Square".into())]);
    a.on_net(NetEvent::Route("Square".into(), Ok(square())), now);
    let now = round(&mut a, 2700.0, 300.0, now);
    assert!((a.to_go().unwrap() - 1000.0).abs() < 60.0, "{:?}", a.to_go());
    assert!(!a.rows(&Page::Route).iter().any(|r| r.label == "End at route start"));
    // On past the end is the next round.
    round(&mut a, 3000.0, 1300.0, now);
    assert!((a.to_go().unwrap() - 3700.0).abs() < 60.0 && a.nav.as_ref().unwrap().rounds == 1, "{:?}", a.to_go());
}

#[test]
fn a_loop_the_other_way_round_is_offered_once() {
    for yes in [true, false] {
        let mut a = App::new(vec![], None);
        a.set_opt(Opt::Record, 1);
        a.on_net(NetEvent::Route("Square".into(), Ok(square())), 0);
        // The question stays for some seconds only.
        let (mut now, mut asks) = (0, vec![]);
        for i in 0..14 {
            now = round(&mut a, i as f32 * -30.0, -30.0, now);
            if a.alert.is_some() {
                a.check().unwrap();
                assert!(matches!(a.notice(), crate::guide::Notice::None), "one thing at a time: {:?}", a.notice());
            }
            assert!(!matches!(a.notice(), crate::guide::Notice::Turn(..) | crate::guide::Notice::Bend(_)), "{i}: {:?}", a.notice());
            asks.extend(a.alert.take().and_then(|x| x.ask));
        }
        assert_eq!(asks, [crate::ui::Ask::TurnRoute], "{:?}", a.status());
        if yes {
            a.answer(crate::ui::Ask::TurnRoute, now);
            assert!(a.route_in_use() == "<Square");
        }
        round(&mut a, 3600.0, -600.0, now);
        assert!(a.alert.as_ref().is_none_or(|x| x.ask.is_none()), "it is asked only once");
        let s = a.status().unwrap();
        assert!(s.state == State::On && s.backwards != yes);
        if yes {
            assert!((a.to_go().unwrap() - 3000.0).abs() < 60.0, "{:?}", a.to_go());
        }
    }
}

#[test]
fn it_draws_with_all_of_it() {
    let mut px = vec![0u16; SCREEN_W * SCREEN_H];
    let mut a = app();
    a.storage = Some(Default::default());
    for i in 0..60 {
        fill(&mut a, i);
        for p in [Page::WhereTo, Page::Nearby, Page::Found, Page::Plan, Page::Saved(at(0.0, 900.0)), Page::DeletePlace(at(0.0, 900.0))] {
            a.open_page(p);
            a.draw(&mut Canvas::new(&mut px, SCREEN_W, SCREEN_H), 0);
            a.back(true);
        }
    }
}
