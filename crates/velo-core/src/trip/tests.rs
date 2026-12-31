use alloc::format;
use super::*;
use crate::guide::tests::{along, at, by_itself, drawn};
use crate::net::{Config, NetEvent};
use crate::nmea::Fix;
use crate::nrf::{Button, Press};
use crate::pages::Kind;
use crate::roads::Lean;
use crate::ui::Ask;

type P = (f32, f32);
fn near(p: Pt) -> P {
    let (o, k) = (at(0.0, 0.0), at(0.0, 0.0).metres_per_unit());
    ((p.x - o.x) as f32 * k, (o.y - p.y) as f32 * k)
}
/// A town with streets to the east and to the north: ways go east or west first, but not out of the dead end at 1000, 300.
fn street(from: Pt, to: Pt) -> Box<Route> {
    let (a, b) = (near(from), near(to));
    let corner = if (a.0 - 1000.0).abs() < 30.0 && a.1 > 5.0 && a.1 < 310.0 { (a.0, b.1) } else { (b.0, a.1) };
    let mut l = vec![a, corner, b];
    l.dedup_by(|a, b| (a.0 - b.0).abs() + (a.1 - b.1).abs() < 1.0);
    Box::new(Route { mix: [100.0, 0.0, 0.0, 0.0, 0.0], ..drawn(&l) })
}
/// Answers all searches, and tells from where to where they were, and how often somebody was told that they are there.
#[derive(Default)]
struct Desk {
    ways: Vec<(P, P)>,
    reached: usize,
    config: Option<Config>,
}
impl Desk {
    fn work(&mut self, a: &mut App, now: u32) {
        while let Some(r) = a.next_request() {
            match r {
                Request::FindWay(id, who, Goal::To(p), ticket) if ticket.wanted() => {
                    let round = |p: P| (libm::roundf(p.0 / 10.0) * 10.0, libm::roundf(p.1 / 10.0) * 10.0);
                    self.ways.push((round(near(who.at)), round(near(p))));
                    a.on_net(NetEvent::Way(id, Ok(street(who.at, p))), now);
                }
                Request::Play(Sound::Arrived) => self.reached += 1,
                Request::Save(c) => self.config = Some(*c),
                _ => {}
            }
        }
    }
    /// Rides there in straight lines at 5 m/s, and answers on the way.
    fn ride(&mut self, a: &mut App, way: &[P], mut now: u32) -> u32 {
        for w in way.windows(2) {
            let long = libm::hypotf(w[1].0 - w[0].0, w[1].1 - w[0].1);
            let n = libm::ceilf(long / 50.0).max(1.0);
            for i in 0..n as usize {
                let on = |k: f32| (w[0].0 + (w[1].0 - w[0].0) * k / n, w[0].1 + (w[1].1 - w[0].1) * k / n);
                now = along(a, &[on(i as f32), on(i as f32 + 1.0)], now);
                self.work(a, now);
            }
        }
        now
    }
}
fn app() -> App<'static> {
    let mut a = by_itself(App::new(vec![], None));
    a.on_fix(Fix { pos: Some(at(0.0, 0.0)), ..Fix::default() }, 0);
    a
}
fn choose(a: &mut App, label: &str, now: u32) {
    let rows = a.rows(&a.pages.last().unwrap().page);
    let r = rows.into_iter().find(|r| r.label == label).unwrap_or_else(|| panic!("no {label}"));
    a.perform(r, now);
}
fn labels(a: &App) -> Vec<String> {
    a.rows(&a.pages.last().unwrap().page).into_iter().map(|r| r.label).collect()
}
/// Off to these places.
fn off_to(places: &[P]) -> (App<'static>, Desk) {
    let (mut a, mut d) = (app(), Desk::default());
    for (i, p) in places.iter().enumerate() {
        if i > 0 {
            choose(&mut a, "Add stop", 0);
        }
        a.perform(crate::pages::row("", "", Kind::Go, Act::WayTo(at(p.0, p.1), format!("Place {}", i + 1), String::new())), 0);
        d.work(&mut a, 0);
    }
    choose(&mut a, "Go", 0);
    assert!(a.on_a_way() && a.finder.trip.ahead.len() == places.len() - 1);
    d.ways.clear();
    (a, d)
}

#[test]
fn a_plan_has_its_stops_in_order_and_keeps_what_is_known() {
    let (mut a, mut d) = (app(), Desk::default());
    a.choose_way(at(1000.0, 0.0), "Bakery".into(), "Food".into(), 0);
    d.work(&mut a, 0);
    assert_eq!(d.ways, [((0.0, 0.0), (1000.0, 0.0)); 3], "one for each kind of way");
    choose(&mut a, "Add stop", 0);
    a.perform(crate::pages::row("", "", Kind::Go, Act::WayTo(at(1000.0, 2000.0), "Lake".into(), String::new())), 0);
    d.work(&mut a, 0);
    assert_eq!(d.ways[3..], [((1000.0, 0.0), (1000.0, 2000.0)); 3], "only what is new is looked for");
    let rows = a.rows(&Page::Plan);
    assert!(a.title(&Page::Plan) == "2 stops" && rows[0].value.starts_with(&a.units().distance(3000.0)), "{}", rows[0].value);
    let l = labels(&a);
    let i = l.iter().position(|l| l == "Stops").unwrap();
    assert_eq!(l[i..i + 4], ["Stops", "1  Bakery", "2  Lake", "Add stop"]);
    // The same place twice is a slip of the finger. The start is ridden to last, whatever comes in between.
    choose(&mut a, "Add stop", 0);
    a.add_stop(at(1010.0, 2000.0), "Lake again".into(), 10);
    assert!(a.goals.choice.as_ref().unwrap().parts.more.len() == 1 && a.message.is_some());
    choose(&mut a, "Add stop", 0);
    choose(&mut a, "Back here", 0);
    d.work(&mut a, 0);
    assert_eq!(a.goals.choice.as_ref().unwrap().places().iter().map(|p| p.1.as_str()).collect::<Vec<_>>(), ["Bakery", "Lake", "Start"]);
    // Earlier: then nothing of it is known any more. Removed: what comes before it stays.
    d.ways.clear();
    a.open_page(Page::Stop(1));
    assert_eq!(a.title(&Page::Stop(1)), "Lake");
    choose(&mut a, "Ride to it earlier", 0);
    d.work(&mut a, 0);
    assert_eq!((d.ways.len(), d.ways[0], d.ways[1], d.ways[2]), (9, ((0.0, 0.0), (1000.0, 2000.0)), ((1000.0, 2000.0), (1000.0, 0.0)), ((1000.0, 0.0), (0.0, 0.0))));
    d.ways.clear();
    a.open_page(Page::Stop(2));
    choose(&mut a, "Remove stop", 0);
    d.work(&mut a, 0);
    assert!(d.ways.is_empty() && a.title(&Page::Plan) == "2 stops");
    a.open_page(Page::Stop(1));
    choose(&mut a, "Remove stop", 0);
    assert!(a.title(&Page::Plan) == "Lake" && !labels(&a).contains(&"Stops".into()));
    // Six are the most.
    for i in 1..MOST {
        a.open_page(Page::AddStop);
        a.add_stop(at(3000.0, i as f32 * 500.0), format!("{i}"), 0);
    }
    assert!(a.rows(&Page::Plan).iter().any(|r| r.label == "Add stop" && matches!(r.kind, Kind::Button(false))));
}

/// Held with a finger, or put under the cross with the buttons: from the page of the plan, a point on the map becomes a stop.
#[test]
fn a_point_on_the_map_becomes_a_stop() {
    for by_button in [false, true] {
        let (mut a, mut d) = (app(), Desk::default());
        a.choose_way(at(1000.0, 0.0), "Bakery".into(), String::new(), 0);
        d.work(&mut a, 0);
        choose(&mut a, "Add stop", 0);
        choose(&mut a, "Point on the map", 0);
        assert!(a.browsing());
        if by_button {
            for (key, times) in [(Button::Left, crate::buttons::CURSOR.iter().position(|c| c.0 == "Choose point").unwrap()), (Button::Right, 1)] {
                (0..times).for_each(|i| a.on_button(key, Press::Click, 1000 + 500 * i as u32));
            }
        } else {
            a.on_touch(&[(150, 90)], 1000);
            a.on_touch(&[(150, 90)], 2000);
            a.on_touch(&[], 2100);
        }
        let Some(Page::Place(there)) = a.pages.last().map(|o| o.page.clone()) else { panic!("by button: {by_button}") };
        choose(&mut a, "Add stop", 3000);
        let plan = a.goals.choice.as_ref().unwrap();
        assert!(matches!(a.pages.last().unwrap().page, Page::Plan) && plan.places().len() == 2 && same(plan.places()[1].0, there), "by button: {by_button}");
    }
}

#[test]
fn a_stop_without_a_way_says_so_and_can_be_removed() {
    let mut a = app();
    a.choose_way(at(1000.0, 0.0), "Bakery".into(), String::new(), 0);
    a.open_page(Page::AddStop);
    a.add_stop(at(1000.0, 9000.0), "Island".into(), 0);
    let mut parts = 0;
    while let Some(r) = a.next_request() {
        if let Request::FindWay(id, who, Goal::To(p), t) = r {
            if t.wanted() {
                parts += 1;
                a.on_net(NetEvent::Way(id, if near(p).1 > 5000.0 { Err("No way found".into()) } else { Ok(street(who.at, p)) }), 0);
            }
        }
    }
    assert_eq!(parts, 6);
    let l = labels(&a);
    assert!(!l.contains(&"Go".into()) && l.iter().any(|l| l.contains("Island: No way")) && l.contains(&"2  Island".into()), "{l:?}");
    a.open_page(Page::Stop(1));
    choose(&mut a, "Remove stop", 0);
    assert!(labels(&a).contains(&"Go".into()));
}

#[test]
fn from_stop_to_stop_it_goes_on_by_itself() {
    let (mut a, mut d) = off_to(&[(1000.0, 0.0), (2000.0, 0.0), (2000.0, 1000.0)]);
    assert_eq!(a.config().heading, 3);
    assert_eq!(a.config().recent.iter().map(|r| r.1.as_str()).collect::<Vec<_>>(), ["Place 1", "Place 2", "Place 3"]);
    assert!((a.to_last().unwrap() - 3000.0).abs() < 20.0 && (a.to_go().unwrap() - 1000.0).abs() < 20.0);
    let t = d.ride(&mut a, &[(0.0, 0.0), (900.0, 0.0)], 0);
    // It is known before they are there, and they do not have to stop.
    assert_eq!((d.ways.len(), d.reached), (1, 0));
    let t = d.ride(&mut a, &[(900.0, 0.0), (1000.0, 0.0)], t);
    let card = a.alert.clone().unwrap();
    let t = d.ride(&mut a, &[(1000.0, 0.0), (1050.0, 0.0)], t);
    assert_eq!((d.ways.clone(), d.reached), (vec![((1000.0, 0.0), (2000.0, 0.0)), ((2000.0, 0.0), (2000.0, 1000.0))], 1));
    assert_eq!((&*card.title, &*card.line, a.destination().as_deref()), ("Stop reached", "Place 1", Some("Place 2")));
    assert!(a.status().is_some_and(|s| s.state == State::On));
    assert_eq!((a.config().heading, a.config().recent[0].1.as_str(), a.config().recent[2].1.as_str()), (2, "Place 2", "Place 1"));
    let t = d.ride(&mut a, &[(1050.0, 0.0), (2000.0, 0.0), (2000.0, 900.0)], t);
    assert_eq!((d.reached, a.destination().as_deref(), a.finder.trip.ahead.len()), (2, Some("Place 3"), 0));
    d.ride(&mut a, &[(2000.0, 900.0), (2000.0, 1000.0)], t);
    assert_eq!((d.ways.len(), d.reached, a.on_a_way(), a.config().heading), (2, 3, false, 0));
    assert_eq!(a.alert.as_ref().unwrap().title, "Arrived");
}

#[test]
fn the_way_back_out_of_a_dead_end_is_shown_at_its_end() {
    let (mut a, mut d) = off_to(&[(1000.0, 300.0), (2000.0, 0.0)]);
    let t = d.ride(&mut a, &[(0.0, 0.0), (1000.0, 0.0), (1000.0, 280.0)], 0);
    assert_eq!((d.reached, a.destination().as_deref()), (0, Some("Place 1")), "20 m are left");
    let t = d.ride(&mut a, &[(1000.0, 280.0), (1000.0, 298.0)], t);
    assert_eq!((d.reached, a.destination().as_deref()), (1, Some("Place 2")));
    let before = d.ways.len();
    d.ride(&mut a, &[(1000.0, 298.0), (1000.0, 0.0), (1900.0, 0.0)], t);
    assert!(a.status().is_some_and(|s| s.state == State::On && s.remaining < 1300.0), "{:?}", a.status());
    assert!(d.ways.len() == before && d.reached == 1, "{:?}", d.ways);
}

#[test]
fn nobody_is_sent_back_to_a_stop_they_were_near() {
    // The bakery is on the corner of the next street; they see it and turn off before.
    let (mut a, mut d) = off_to(&[(1000.0, 50.0), (3000.0, 2000.0)]);
    let t = d.ride(&mut a, &[(0.0, 0.0), (980.0, 0.0), (980.0, -400.0)], 0);
    assert_eq!((d.reached, a.destination().as_deref()), (1, Some("Place 2")));
    assert!(d.ways.iter().skip(1).all(|w| w.1 == (3000.0, 2000.0)), "{:?}", d.ways);
    // Somebody who was never near it goes there still.
    let (mut b, mut d) = off_to(&[(1000.0, 50.0), (3000.0, 2000.0)]);
    d.ride(&mut b, &[(0.0, 0.0), (500.0, 0.0), (500.0, -300.0)], t);
    assert_eq!((d.reached, b.destination().as_deref()), (0, Some("Place 1")));
    assert!(d.ways.iter().any(|w| w.1 == (1000.0, 50.0)));
}

#[test]
fn whoever_never_takes_the_way_is_asked_once() {
    let (mut a, mut d) = off_to(&[(3000.0, 0.0), (0.0, 9000.0)]);
    let (mut t, mut asked) = (0, 0);
    let mut at_ = 0.0;
    while at_ < 6000.0 {
        t = d.ride(&mut a, &[(0.0, at_), (0.0, at_ + 100.0)], t);
        at_ += 100.0;
        if a.alert.as_ref().is_some_and(|x| x.ask == Some(Ask::SkipStop)) {
            asked += 1;
            assert_eq!((&*a.alert.as_ref().unwrap().title, &*a.alert.as_ref().unwrap().line), ("Skip stop?", "Place 1"));
            a.alert = None;
        }
    }
    assert_eq!((asked, a.destination().as_deref()), (1, Some("Place 1")));
    a.answer(Ask::SkipStop, t);
    d.work(&mut a, t);
    d.ride(&mut a, &[(0.0, at_), (0.0, at_ + 100.0)], t);
    assert!(a.destination().as_deref() == Some("Place 2") && a.status().unwrap().state == State::On && d.reached == 0);
}

#[test]
fn after_a_restart_all_stops_are_still_to_come() {
    let (mut a, mut d) = off_to(&[(1000.0, 0.0), (2000.0, 0.0), (3000.0, 0.0)]);
    d.ride(&mut a, &[(0.0, 0.0), (1100.0, 0.0)], 0);
    let c = a.config();
    let mut b = by_itself(App::new(vec![], None));
    b.restore(c);
    b.goals.go_on = true;
    b.goals.waiting = 2;
    let mut d = Desk::default();
    let t = d.ride(&mut b, &[(1100.0, 0.0), (1200.0, 0.0)], 1000);
    assert_eq!((b.destination().as_deref(), b.finder.trip.ahead.len(), b.to_last()), (Some("Place 2"), 1, b.to_last()));
    let t = d.ride(&mut b, &[(1200.0, 0.0), (2100.0, 0.0)], t);
    assert_eq!((d.reached, b.destination().as_deref()), (1, Some("Place 3")));
    // The unit goes off right at a stop: that one is over.
    let (mut a, mut d) = off_to(&[(1000.0, 0.0), (2000.0, 0.0)]);
    d.ride(&mut a, &[(0.0, 0.0), (970.0, 0.0)], t);
    a.drop_rest();
    assert_eq!((a.config().heading, a.config().recent[0].1.as_str()), (1, "Place 2"));
}

#[test]
fn a_new_goal_ends_all_stops() {
    for how in 0..4 {
        let (mut a, mut d) = off_to(&[(1000.0, 0.0), (2000.0, 0.0)]);
        let t = d.ride(&mut a, &[(0.0, 0.0), (300.0, 0.0)], 0);
        match how {
            0 => a.set_off_to(at(0.0, 900.0), "Home", t),
            1 => a.seek_by_hand(Aim::Place(at(0.0, 900.0), "Home".into()), t),
            2 => a.drop_way(),
            _ => a.drop_route(),
        }
        d.work(&mut a, t);
        assert!(a.finder.trip.ahead.is_empty() && a.config().heading <= 1, "{how}");
        assert_eq!(a.destination().as_deref(), (how < 2).then_some("Home"));
        d.ride(&mut a, &[(300.0, 0.0), (600.0, 0.0)], t);
        assert_eq!(a.destination().as_deref(), (how < 2).then_some("Home"));
    }
    // Asking for the same way again changes nothing.
    let (mut a, mut d) = off_to(&[(1000.0, 0.0), (2000.0, 0.0)]);
    let aim = a.finder.way.as_ref().unwrap().aim.clone();
    a.seek_by_hand(aim, 0);
    d.work(&mut a, 0);
    assert_eq!(a.finder.trip.ahead.len(), 1);
}

#[test]
fn on_the_way_a_new_stop_comes_first() {
    let (mut a, mut d) = off_to(&[(3000.0, 0.0), (4000.0, 0.0)]);
    let t = d.ride(&mut a, &[(0.0, 0.0), (500.0, 0.0)], 0);
    a.open_page(Page::Route);
    let l = labels(&a);
    assert!(l.contains(&"Stops".into()) && l.contains(&"Skip stop".into()) && l.contains(&"To the last stop".into()), "{l:?}");
    choose(&mut a, "Stops", t);
    choose(&mut a, "Add stop", t);
    a.perform(crate::pages::row("", "", Kind::Go, Act::WayTo(at(1000.0, 0.0), "Water".into(), String::new())), t);
    d.work(&mut a, t);
    choose(&mut a, "Go", t);
    assert_eq!((a.destination().as_deref(), a.finder.trip.ahead.len(), a.config().heading), (Some("Water"), 2, 3));
    // Skipped from the tools, for whoever does not need it after all.
    a.open_page(Page::Tools);
    choose(&mut a, "Skip stop", t);
    d.work(&mut a, t);
    assert!(a.pages.is_empty() && a.destination().as_deref() == Some("Place 1") && a.config().heading == 2);
    assert_eq!(a.lean, Lean::ALL[a.lean as usize]);
}

#[test]
fn a_stop_without_a_way_at_present_is_tried_again() {
    let (mut a, mut d) = off_to(&[(1000.0, 0.0), (2000.0, 0.0)]);
    let mut t = 0;
    for i in 0..22 {
        t = along(&mut a, &[(i as f32 * 50.0, 0.0), (i as f32 * 50.0 + 50.0, 0.0)], t);
        while let Some(r) = a.next_request() {
            if let Request::FindWay(id, ..) = r {
                a.on_net(NetEvent::Way(id, Err("The map is busy".into())), t);
            }
        }
    }
    assert!(!a.on_a_way() && a.finder.trip.next.is_some() && a.config().heading == 1, "it is not forgotten");
    d.ride(&mut a, &[(1100.0, 0.0), (1400.0, 0.0)], t);
    assert_eq!(a.destination().as_deref(), Some("Place 2"));
    assert!(a.on_a_way() && a.finder.trip.next.is_none());
}

#[test]
fn whoever_comes_past_a_stop_on_another_road_has_been_there() {
    // By a road 40 m beside it, and then they go on somewhere else.
    let (mut a, mut d) = off_to(&[(1000.0, 0.0), (1000.0, 5000.0)]);
    d.ride(&mut a, &[(0.0, 0.0), (300.0, 0.0), (300.0, 400.0), (1040.0, 400.0), (1040.0, -300.0)], 1000);
    assert!(d.reached == 1 && a.finder.trip.ahead.is_empty(), "nobody is sent back for the last metres");
    assert_eq!(a.destination().as_deref(), Some("Place 2"));
    // One right behind the other: they come past the second one as soon as the first one counts.
    let (mut b, mut e) = off_to(&[(1000.0, 0.0), (1000.0, 55.0), (4000.0, 3000.0)]);
    e.ride(&mut b, &[(0.0, 0.0), (300.0, 0.0), (300.0, -400.0), (1000.0, -400.0), (1000.0, 600.0)], 1000);
    assert!(e.reached == 2 && b.destination().as_deref() == Some("Place 3"), "{} {:?}", e.reached, b.destination());
    // A rest at a stop is none at the next one, however near that is.
    let (mut c, mut f) = off_to(&[(1000.0, 0.0), (1000.0, 48.0), (4000.0, 3000.0)]);
    let mut t = f.ride(&mut c, &[(0.0, 0.0), (1000.0, 0.0)], 1000);
    for _ in 0..150 {
        t += 1000;
        c.on_fix(Fix { pos: Some(at(1000.0, 0.0)), ..Fix::default() }, t);
        f.work(&mut c, t);
    }
    assert!(f.reached == 1 && c.destination().as_deref() == Some("Place 2"), "{}", f.reached);
}

#[test]
fn the_way_onwards_begins_where_the_rider_is() {
    // Skipped just before the stop: the way from there is known already, but they are not there.
    let (mut a, mut d) = off_to(&[(1000.0, 0.0), (0.0, 3000.0)]);
    let now = d.ride(&mut a, &[(0.0, 0.0), (500.0, 0.0)], 1000);
    assert_eq!(d.ways, [((1000.0, 0.0), (0.0, 3000.0))], "looked for in advance");
    a.skip_stop(now);
    d.work(&mut a, now);
    assert_eq!(d.ways[1..], [((490.0, 0.0), (0.0, 3000.0))]);
    assert!((near(a.way().unwrap().route.pts[0]).0 - 490.0).abs() < 10.0);
}
