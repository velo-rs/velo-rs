//! Tests of a ride: begun, paused, recorded, finished, and followed along a route.
use super::*;

#[test]
fn the_preview_starts_from_its_page_and_setting_off_ends_it() {
    let mut a = app();
    a.open_page(Page::Route);
    choose(&mut a, "Preview route", 1000);
    assert!(a.previewing() && a.pages.is_empty());
    for t in 20..80 {
        a.tick(t * 1000 + 100);
    }
    assert!(a.status().unwrap().along > 250.0 && a.ride.metres == 0.0, "a preview is not a ride");
    a.on_fix(Fix::default(), 81_000);
    assert!(a.previewing(), "still no satellites");
    let real = |mps| Fix { pos: Some(Pt::from_lat_lon(45.0, 6.0)), speed_mps: mps, ..Fix::default() };
    (82..90).for_each(|t| a.on_fix(real(if t == 85 { 3.0 } else { 0.2 }), t * 1000));
    assert!(a.previewing() && a.status().unwrap().along > 250.0, "satellites at home do not end it");
    (90..95).for_each(|t| a.on_fix(real(5.0), t * 1000));
    assert!(!a.previewing() && a.status().unwrap().along < 20.0);
    // On the move it does not start, at a stop it does.
    a.open_page(Page::Route);
    choose(&mut a, "Preview route", 100_000);
    assert!(!a.previewing());
    a.on_fix(real(0.0), 101_000);
    choose(&mut a, "Preview route", 102_000);
    assert!(a.previewing());
}

#[test]
fn the_demo_route_can_be_ridden_like_any_other() {
    let mut a = riding();
    a.on_net(NetEvent::Storage(Some(stored())), 0);
    let demo = || Box::new(Route::new("Up".into(), (0..200).map(|i| Pt::from_lat_lon(45.06 + i as f64 * 1e-4, 6.04)).collect(), vec![], vec![]));
    // With the demo off it is in the list, after the rider's own, and works like them.
    let labels = |a: &App| a.rows(&Page::Routes).into_iter().filter(|r| matches!(r.act, Act::Open(_))).map(|r| r.label).collect::<Vec<_>>();
    assert_eq!(labels(&a), ["Loop", DEMO_MAP]);
    requests(&mut a);
    a.open_page(Page::Routes);
    choose(&mut a, DEMO_MAP, 1000);
    choose(&mut a, "Start route", 2000);
    assert_eq!(requests(&mut a), [Request::LookAtRoute(DEMO_MAP.into()), Request::OpenRoute(DEMO_MAP.into())]);
    a.on_net(NetEvent::Route(DEMO_MAP.into(), Ok(demo())), 3000);
    assert!(a.nav.as_ref().unwrap().route.name == "Up" && a.route_name == DEMO_MAP);
    if !crate::dev::ENABLED {
        return;
    }
    // The demo comes and goes; the route stays the one in use.
    a.toggle(Setting::Demo);
    a.on_net(NetEvent::Demo(Some(demo())), 4000);
    assert!(a.in_use(DEMO_MAP));
    a.toggle(Setting::Demo);
    assert!(a.nav.as_ref().unwrap().route.name == "Up" && a.route_name == DEMO_MAP);
    a.drop_route();
    assert!(a.nav.is_none() && !a.in_use(DEMO_MAP));
    // Chosen while the page is open, the demo begins again with it, and it is still there afterwards.
    a.toggle(Setting::Demo);
    a.on_net(NetEvent::Demo(Some(demo())), 5000);
    (5..60).for_each(|t| a.tick(t * 1000));
    let along = a.status().unwrap().along;
    let back = Box::new(demo().reversed());
    let start = back.pts[0];
    a.on_net(NetEvent::Route(format!("<{DEMO_MAP}"), Ok(back)), 60_000);
    (60..64).for_each(|t| a.tick(t * 1000 + 500));
    assert!(along > 200.0 && a.status().unwrap().along < 60.0 && a.pos.unwrap().units_to(start) * start.metres_per_unit() < 60.0);
    a.toggle(Setting::Demo);
    assert!(a.nav.as_ref().unwrap().route.pts[0] == start && a.in_use(DEMO_MAP) && a.pos.is_none());
    // Without the file it says so.
    a.toggle(Setting::Demo);
    a.on_net(NetEvent::Demo(None), 70_000);
    assert!(a.message.as_ref().unwrap().0.contains("no demo route"));
}

#[test]
fn a_tunnel_on_the_route() {
    let mut a = riding();
    let r = a.nav.as_ref().unwrap().route.clone();
    let (o, k) = (r.pts[0], 1.0 / r.pts[0].metres_per_unit());
    let c = crate::geo::bearing(r.pts[0], r.pts[1]);
    let (s, co) = crate::geo::sin_cos_deg(c);
    let at = |m: f32| Pt::new(o.x + (s * m * k) as i32, o.y - (co * m * k) as i32);
    let fix = |m: f32, i: u32| Fix { pos: Some(at(m)), speed_mps: 8.0, course: Some(c), sats: 12, hdop: 1.0, day: Some(20_600), time_s: Some(36_000 + i), ..Fix::default() };
    for i in 0..6 {
        a.on_fix(fix(i as f32 * 8.0, i), 1000 + i * 1000);
    }
    let (before, ridden) = (a.status().unwrap().along, a.ride.metres);
    assert_eq!(a.status().unwrap().state, State::On);
    a.dirty = false;
    // The receiver goes on saying that it has no position.
    for i in 0..200u32 {
        if i % 10 == 0 {
            a.on_fix(Fix { pos: None, ..Fix::default() }, 6_100 + i * 100);
        }
        a.step_by_itself(6_100 + i * 100);
    }
    let s = a.status().unwrap();
    assert!(a.reckon.active() && s.state == State::On && (130.0..175.0).contains(&(s.along - before)), "{} {:?}", s.along - before, s.state);
    assert!((130.0..175.0).contains(&(a.ride.metres - ridden)));
    // Light again.
    a.on_fix(fix(s.along + 10.0, 27), 27_000);
    assert!(!a.reckon.active() && a.status().unwrap().state == State::On);
}

#[test]
fn back_to_the_start_the_same_way() {
    let mut a = free();
    for i in 0..100 {
        a.on_fix(Fix { pos: Some(Pt::from_lat_lon(45.0 + i as f64 * 1e-4, 6.0)), speed_mps: 10.0, course: Some(0.0), ..Fix::default() }, i * 1000);
    }
    a.open_page(Page::Ride);
    choose(&mut a, "Retrace ride", 200_000);
    let n = a.nav.as_ref().unwrap();
    assert!(n.route.pts[n.route.pts.len() - 1].units_to(Pt::from_lat_lon(45.0, 6.0)) < 1000.0 && n.route.length() > 1000.0);
}

#[test]
#[cfg_attr(not(feature = "developer"), ignore = "for the developer build")]
fn the_demo_never_shows_the_real_position() {
    let real = Pt::from_lat_lon(45.01, 6.3);
    let fix = |c| Fix { pos: Some(real), speed_mps: 6.0, course: Some(c), sats: 7, alt_m: Some(1234.0), ..Fix::default() };
    let far = |a: &App| [Some(a.view().centre), a.pos, a.status().map(|s| s.snapped)].into_iter().flatten().all(|p| p.units_to(real) * p.metres_per_unit() > 5000.0);
    let mine = || Box::new(Route::new("mine".into(), vec![real, Pt::new(real.x + 90_000, real.y)], vec![], vec![]));
    let mut a = app();
    a.on_weather(90_000.0, 20.0);
    a.on_fix(fix(10.0), 0);
    a.on_fix(fix(10.0), 1000);
    a.on_touch(&[(100, 150)], 1010);
    a.on_touch(&[(150, 190)], 1020);
    a.on_touch(&[], 1030);
    a.open_page(Page::Place(real));
    assert!(a.look.is_some() && !far(&a) && a.ride.metres > 0.0 && !a.ride.trail.is_empty());
    let rode = a.ride.metres;
    a.toggle(Setting::Demo);
    assert!(far(&a) && a.fix.alt_m.is_none() && a.status().is_none() && a.pages.is_empty(), "gone at once, before the first picture");
    assert!(a.ride.metres == 0.0 && a.ride.trail.is_empty() && a.ride.height.is_none());
    for t in 1..200u32 {
        a.on_fix(fix(t as f32), t * 1000);
        a.on_weather(80_000.0, 20.0);
        a.tick(t * 1000 + 1);
        assert!(far(&a) && a.pos.is_some() && a.fix.alt_m != Some(1234.0), "second {t}");
        assert!(a.nav.is_none() && a.ride.height.unwrap() < 700.0, "nor the rider's own route or height");
        if t == 50 {
            // A route chosen meanwhile waits until the demo is over.
            a.on_net(NetEvent::Route("Other".into(), Ok(mine())), t * 1000);
        }
    }
    let far_away = Pt::from_lat_lon(46.6, 10.6);
    let demo = (0..300).map(|i| Pt::new(far_away.x + i * 2000, far_away.y)).collect();
    // An uploaded demo is noticed.
    requests(&mut a);
    a.on_net(NetEvent::Storage(Some(stored())), 200_000);
    assert_eq!(requests(&mut a), [Request::Unfinished, Request::OpenMaps, Request::Demo]);
    a.on_net(NetEvent::Demo(Some(Box::new(Route::new("Demo".into(), demo, vec![], vec![])))), 200_000);
    (200..300u32).for_each(|t| a.tick(t * 1000));
    assert!(a.status().unwrap().state == State::On && far(&a), "the made-up ride follows the demo");
    // Afterwards the made-up position is gone as well, until the receiver speaks again.
    a.toggle(Setting::Demo);
    assert!(a.pos.is_none() && a.status().is_none() && a.ride.metres == rode);
    assert_eq!((a.nav.as_ref().unwrap().route.name.as_str(), a.route_name.as_str()), ("mine", "Other"));
    a.on_net(NetEvent::Demo(None), 300_000);
    assert!(a.nav.is_some(), "a demo that arrives too late is ignored");
    a.tick(300_000);
    assert!(a.pos.is_none());
    a.on_fix(fix(0.0), 301_000);
    assert_eq!(a.pos, Some(real));
}

#[test]
#[cfg_attr(not(feature = "developer"), ignore = "for the developer build")]
fn a_wrong_turn_in_the_demo_starts_a_search() {
    let mut a = app();
    a.toggle(Setting::Demo);
    let o = Pt::from_lat_lon(46.6, 10.6);
    let line = (0..500).map(|i| Pt::new(o.x + i * 2000, o.y)).collect();
    a.on_net(NetEvent::Demo(Some(Box::new(Route::new("Demo".into(), line, vec![], vec![])))), 0);
    (0..60u32).for_each(|t| a.tick(t * 1000));
    requests(&mut a);
    a.open_page(Page::Developer);
    choose(&mut a, "Take a wrong turn", 60_000);
    (70..110u32).for_each(|t| a.tick(t * 1000));
    let r = requests(&mut a);
    let Some(Request::FindWay(id, who, _, _)) = r.iter().find(|r| matches!(r, Request::FindWay(..))) else { panic!("{r:?}") };
    let joins = Pt::new(o.x + 25 * 2000, o.y);
    a.on_net(NetEvent::Way(*id, Ok(Box::new(Route::new("".into(), vec![who.at, Pt::new(joins.x, who.at.y), joins], vec![], vec![Turn::Arrive].into_iter().map(|t| crate::route::Cue { point: 2, turn: t, exit: 0, road: "".into() }).collect())))), 110_000);
    assert!(a.on_a_way());
    let mut back = 0;
    for t in 111..800u32 {
        a.tick(t * 1000);
        if !a.on_a_way() && back == 0 {
            back = t;
        }
    }
    assert!(back > 0 && a.status().unwrap().state != State::Off, "{back}");
}

/// Waiting, going, paused, finished: all from the control centre.
#[test]
fn a_ride_is_started_paused_and_finished_by_hand() {
    let mut a = App::new(vec![], None);
    a.on_net(NetEvent::Storage(Some(stored())), 0);
    a.on_net(NetEvent::Unfinished(None), 0);
    requests(&mut a);
    // On the way without having started: nothing counts, and after a minute it asks, once.
    ride_on(&mut a, 0, 50, 5.0);
    assert!(a.ride.metres == 0.0 && a.alert.is_none() && !a.recording());
    ride_on(&mut a, 50, 20, 5.0);
    assert_eq!(a.alert.as_ref().map(|x| x.title.as_str()), Some("Start ride?"));
    a.check().unwrap();
    tap(&mut a, 216, 295, 70_000); // No
    ride_on(&mut a, 71, 200, 5.0);
    assert!(a.alert.is_none() && a.ride.stage == Stage::Waiting && a.ride.metres == 0.0);
    assert!(!requests(&mut a).iter().any(|r| matches!(r, Request::Log(_) | Request::EndRide { .. })));
    let open = |a: &mut App, now| swipe(a, (120, 10), (120, 120), now);
    open(&mut a, 271_000);
    assert_eq!(a.items()[..3], [Item::Ride(Action::Pause), Item::Tools, Item::Menu]);
    tile(&mut a, Item::Ride(Action::Pause), 272_000);
    assert!(a.ride.stage == Stage::Going && !a.control);
    ride_on(&mut a, 273, 100, 5.0);
    let m = a.ride.metres;
    assert!((m - 500.0).abs() < 15.0, "{m}");
    // Paused by a button, and riding off without going on: nothing counts, and it asks sooner than at the start, once
    // for each pause.
    a.act(Action::Pause, 374_000);
    assert!(a.ride.stage == Stage::Paused && a.ride.aside.is_none());
    ride_on(&mut a, 375, 15, 5.0);
    assert!(a.alert.is_none());
    ride_on(&mut a, 390, 10, 5.0);
    assert_eq!(a.alert.as_ref().map(|x| (x.title.as_str(), x.ask)), Some(("Resume?", Some(Ask::GoOn))));
    a.check().unwrap();
    tap(&mut a, 216, 295, 400_000); // No
    ride_on(&mut a, 401, 74, 5.0);
    assert!(a.ride.metres == m && a.alert.is_none() && a.ride.stage == Stage::Paused);
    a.act(Action::Pause, 474_000);
    a.act(Action::Pause, 474_100);
    ride_on(&mut a, 475, 25, 5.0);
    a.answer(a.alert.as_ref().unwrap().ask.unwrap(), 499_000);
    assert_eq!(a.ride.stage, Stage::Going);
    a.answer(Ask::GoOn, 499_100);
    assert_eq!(a.ride.stage, Stage::Going, "a second yes does not pause it");
    (a.alert, a.ride.stage) = (None, Stage::Paused);
    a.ride.metres = m;
    // What was paused by hand is not started by the control centre. There it goes on, or is finished.
    open(&mut a, 499_200);
    a.close_control();
    a.tick(499_500);
    assert_eq!(a.ride.stage, Stage::Paused);
    open(&mut a, 500_000);
    assert_eq!(a.items()[..2], [Item::Ride(Action::Pause), Item::Ride(Action::Finish)]);
    tile(&mut a, Item::Ride(Action::Pause), 501_000);
    assert!(a.ride.stage == Stage::Going && !a.control);
    ride_on(&mut a, 502, 60, 5.0);
    assert!((a.ride.metres - m - 300.0).abs() < 20.0);
    // The same by buttons: down to the second one, and chosen.
    a.act(Action::Pause, 570_000);
    a.on_button(Button::Power, Press::Click, 570_100);
    requests(&mut a);
    a.on_button(Button::Left, Press::Click, 570_500);
    a.on_button(Button::Right, Press::Click, 570_800);
    assert!(a.ride.stage == Stage::Paused && matches!(a.pages.last().unwrap().page, Page::EndRide));
    assert!(!requests(&mut a).iter().any(|r| matches!(r, Request::EndRide { .. })));
    // Pressed twice in a hurry it asks nevertheless. What it opens on is to save it.
    a.on_button(Button::Right, Press::Click, 570_950);
    assert!(!requests(&mut a).iter().any(|r| matches!(r, Request::EndRide { .. })));
    a.on_button(Button::Right, Press::Click, 571_600);
    assert!(a.ride.stage == Stage::Waiting && a.ride.metres == 0.0 && !a.control);
    assert_eq!(a.alert.as_ref().map(|x| (x.title.as_str(), x.line.starts_with("0.8 km"))), Some(("Ride finished", true)));
    assert!(requests(&mut a).iter().any(|r| matches!(r, Request::EndRide { keep: true, .. })));
    ride_on(&mut a, 580, 30, 5.0);
    assert_eq!(a.ride.metres, 0.0);
    // Yes to the question, with the right button.
    ride_on(&mut a, 610, 45, 5.0);
    assert!(a.alert.as_ref().is_some_and(|x| x.ask.is_some()));
    a.on_button(Button::Right, Press::Click, 656_000);
    assert_eq!(a.ride.stage, Stage::Going);
}

#[test]
fn a_ride_is_paused_while_the_control_centre_is_open() {
    let mut a = App::new(vec![], None);
    a.on_net(NetEvent::Storage(Some(stored())), 0);
    a.on_net(NetEvent::Unfinished(None), 0);
    let open = |a: &mut App, now| swipe(a, (120, 10), (120, 120), now);
    // Nothing to pause yet, and nothing that goes on by itself.
    open(&mut a, 500);
    assert!(a.control && a.ride.stage == Stage::Waiting);
    a.close_control();
    a.tick(1000);
    assert_eq!(a.ride.stage, Stage::Waiting);
    a.act(Action::Pause, 2_000);
    ride_on(&mut a, 3, 96, 5.0);
    let m = a.ride.metres;
    requests(&mut a);

    // What can be done with a ride that is paused is there at once, and what has been ridden is safe.
    open(&mut a, 101_000);
    assert!(a.control && a.ride.stage == Stage::Paused && a.ride.on());
    assert_eq!(a.items()[..2], [Item::Ride(Action::Pause), Item::Ride(Action::Finish)]);
    assert!(requests(&mut a).iter().any(|r| matches!(r, Request::Log(_))));
    // As long as the rider stands there it stays open, and paused.
    ride_on(&mut a, 102, 600, 0.0);
    assert!(a.control && a.ride.stage == Stage::Paused && a.ride.metres == m);
    // Pushing the bike does not count, and does not keep it open.
    ride_on(&mut a, 702, 10, 1.4);
    assert!(a.ride.metres == m && a.ride.stage == Stage::Paused);
    a.close_control();
    a.tick(712_600);
    assert!(a.ride.stage == Stage::Going && a.ride.metres == m && a.ride.aside.is_none());
    assert_eq!(a.message.as_ref().map(|m| m.0.as_str()), Some("Recording resumed"));

    // Rain on the screen opens it on the way: it closes by itself, and not a metre is missing.
    ride_on(&mut a, 713, 20, 5.0);
    let (m, t) = (a.ride.metres, a.ride.moving_ms);
    open(&mut a, 733_000);
    assert_eq!(a.ride.stage, Stage::Paused);
    ride_on(&mut a, 733, 40, 5.0);
    assert!(!a.control && a.ride.stage == Stage::Going);
    assert!((a.ride.metres - m - 200.0).abs() < 1.0 && a.ride.moving_ms - t == 40_000, "{} {}", a.ride.metres - m, a.ride.moving_ms - t);

    // It waits for the answer whether to finish; "Cancel" lets it go on.
    open(&mut a, 780_000);
    tile(&mut a, Item::Ride(Action::Finish), 781_000);
    ride_on(&mut a, 782, 30, 0.0);
    assert!(!a.control && a.ride.stage == Stage::Paused && matches!(a.pages.last().unwrap().page, Page::EndRide));
    choose(&mut a, "Cancel", 813_000);
    a.tick(814_000);
    assert!(a.ride.stage == Stage::Going && a.pages.is_empty());
    // So does "Resume", and any page that is opened from here.
    open(&mut a, 820_000);
    tile(&mut a, Item::Ride(Action::Pause), 821_000);
    assert!(a.ride.stage == Stage::Going && !a.control);
    open(&mut a, 822_000);
    tile(&mut a, Item::Tools, 823_000);
    a.tick(823_500);
    assert!(a.ride.stage == Stage::Going && matches!(a.pages.last().unwrap().page, Page::Tools));
    // The lap is there now.
    ride_on(&mut a, 824, 20, 5.0);
    let laps = a.ride.laps.len();
    choose(&mut a, "New lap", 845_000);
    assert!(a.ride.laps.len() == laps + 1 && a.ride.stage == Stage::Going);
    // The same by buttons: open, and closed again.
    a.pages.clear();
    a.act(Action::Control, 850_000);
    assert_eq!(a.ride.stage, Stage::Paused);
    a.on_button(Button::Power, Press::Click, 851_000);
    a.tick(851_500);
    assert!(!a.control && a.ride.stage == Stage::Going);
}

#[test]
fn a_ride_that_begins_by_itself_is_paused_only_once_it_has_begun() {
    let mut a = free();
    a.on_net(NetEvent::Storage(Some(stored())), 0);
    a.on_net(NetEvent::Unfinished(None), 0);
    a.open_control(100);
    assert!(a.ride.stage == Stage::Going && a.ride.metres == 0.0);
    a.close_control();
    ride_on(&mut a, 1, 60, 5.0);
    a.open_control(61_000);
    assert_eq!(a.ride.stage, Stage::Paused);
    a.close_control();
    a.tick(61_500);
    assert_eq!(a.ride.stage, Stage::Going);
}

#[test]
fn finish_and_discard_allow_a_change_of_mind() {
    let mut a = App::new(vec![], None);
    a.on_net(NetEvent::Storage(Some(stored())), 0);
    a.on_net(NetEvent::Unfinished(None), 0);
    a.act(Action::Pause, 50);
    ride_on(&mut a, 1, 45, 5.0);
    a.act(Action::Pause, 47_000);
    let distance = a.ride.metres;
    assert!(distance > crate::record::MIN_SAVE_M);
    a.open_control(48_000);
    tile(&mut a, Item::Ride(Action::Finish), 49_000);
    choose(&mut a, "Discard ride", 50_000);
    choose(&mut a, "Keep ride", 51_000);
    choose(&mut a, "Cancel", 52_000);
    assert!(a.pages.is_empty() && a.ride.stage == Stage::Paused && a.ride.metres == distance);
    assert!(!requests(&mut a).iter().any(|r| matches!(r, Request::EndRide { .. })));
    a.open_control(53_000);
    tile(&mut a, Item::Ride(Action::Finish), 54_000);
    choose(&mut a, "Discard ride", 55_000);
    assert!(matches!(a.pages.last().unwrap().page, Page::DiscardRide));
    choose(&mut a, "Discard ride", 56_000);
    assert_eq!(a.ride.stage, Stage::Waiting);
    assert!(requests(&mut a).iter().any(|r| matches!(r, Request::EndRide { keep: false, .. })));
}

#[test]
fn the_card_with_the_turn_is_small_and_can_be_sent_away() {
    let mut pts: Vec<Pt> = (0..100).map(|i| Pt::from_lat_lon(45.0 + i as f64 * 1e-4, 6.0)).collect();
    pts.extend((1..100).map(|i| Pt::from_lat_lon(45.0099, 6.0 + i as f64 * 1e-4)));
    let cue = |point, turn, road: &str| crate::route::Cue { point, turn, exit: 0, road: road.into() };
    let r = Route::new("R".into(), pts.clone(), vec![], vec![cue(99, Turn::Right, "Avenue of the very long name"), cue(198, Turn::Arrive, "")]);
    let mut a = App::new(vec![], Some(r));
    a.set_opt(Opt::Record, 1);
    let ride = |a: &mut App, from: usize, to: usize| {
        for i in from..to {
            a.on_fix(Fix { pos: Some(pts[i]), speed_mps: 11.0, course: Some(0.0), ..Fix::default() }, i as u32 * 1000);
            a.tick(i as u32 * 1000 + 100);
        }
    };
    ride(&mut a, 0, 40);
    assert!(a.card(40_000).is_none(), "far away");
    ride(&mut a, 40, 80);
    let k = a.card(80_000).unwrap().at;
    // The entire prompt, including the old compass position, opens the turns.
    let map = a.map_area();
    assert_eq!((k.0, k.1, k.2), (map.0, map.1, map.2));
    assert!(k.3 <= 54);
    let north = a.settings.on(Setting::NorthUp);
    tap(&mut a, k.0 + k.2 - 22, k.1 + 22, 80_000);
    assert!(matches!(a.pages.last().unwrap().page, Page::Turns | Page::Route));
    assert_eq!(a.settings.on(Setting::NorthUp), north);
    a.back(true);
    // Even a single row of map must still be visible and tappable during a turn.
    let original = a.at;
    a.try_page(crate::setup::DataPage::new(crate::cells::Cells::rows(&[(1, &[Figure::Map]), (5, &[Figure::Speed])])));
    let strip = a.card(80_000).unwrap().at;
    assert_eq!(strip.1, STATUS_H + 50);
    tap(&mut a, 120, STATUS_H + 25, 80_000);
    assert!(a.map_expanded);
    let full = a.card(80_100).unwrap().at;
    assert!(full.1 < strip.1 && full.0 == 0 && full.2 == 240);
    a.go_to(original);
    assert!(!a.map_expanded);
    // Pushed up: gone until something changes.
    swipe(&mut a, (k.0 + 30, k.1 + 20), (k.0 + 30, 2), 80_000);
    assert!(a.card(81_000).is_none() && a.look.is_none() && !a.control);
    ride(&mut a, 82, 95);
    assert!(a.card(95_000).is_none());
    // On a page of figures it comes when there is news, stays for a while, and leads to the turns.
    a.hushed = None;
    a.go_to(1);
    assert!(!on_map(&a));
    ride(&mut a, 60, 72);
    assert!(a.card(72_000).is_none(), "seen long enough");
    ride(&mut a, 72, 97);
    let k = a.card(97_000).unwrap().at;
    let cells = a.cells();
    let speed = a.cell_box(&cells, &cells.all()[cells.find(Figure::Speed).unwrap()]);
    assert_eq!((k.0, k.1, k.2), (0, speed.1 + speed.3, 240));
    tap(&mut a, k.0 + 20, k.1 + 10, 97_500);
    assert!(matches!(a.pages.last().unwrap().page, Page::Turns | Page::Route));
}

/// Slower than the rider has chosen, nothing counts.
#[test]
fn it_pauses_below_the_chosen_speed() {
    let ridden = |choice: u8, kmh: f32| {
        let mut a = free();
        a.set_opt(Opt::AutoPause, choice);
        ride_on(&mut a, 0, 100, 5.0);
        let before = (a.ride.metres, a.ride.moving_ms);
        ride_on(&mut a, 100, 100, kmh / 3.6);
        assert_eq!(a.ride.elapsed_ms / 10_000, 19);
        (a.ride.metres > before.0 + 1.0, a.ride.moving_ms > before.1 + 50_000, a.ride.standing)
    };
    for (choice, kmh, rides) in [(2, 3.3, true), (2, 2.7, false), (1, 2.7, true), (1, 2.2, true), (1, 1.7, false), (0, 1.7, true), (3, 4.3, true), (3, 3.7, false), (4, 5.3, true), (4, 4.7, false)] {
        assert_eq!(ridden(choice, kmh), (rides, rides, !rides), "choice {choice} at {kmh} km/h");
    }
    assert_eq!(crate::setup::Options::default().get(Opt::AutoPause), 2);
}

#[test]
fn laps_and_reminders_come_by_themselves() {
    let mut a = free();
    a.set_opt(Opt::AutoLap, 1);
    a.set_opt(Opt::Remind, 1);
    ride_on(&mut a, 0, 330, 6.5);
    assert_eq!((a.ride.laps.len(), a.ride.laps[0].metres as i32 / 10), (2, 100));
    // The next kilometre is full after 462 seconds; by then the word about this one is long gone.
    ride_on(&mut a, 330, 100, 6.5);
    assert!(a.alert.is_none());
    a.set_opt(Opt::AutoLap, 0);
    ride_on(&mut a, 430, 475, 6.5);
    assert_eq!(a.alert.as_ref().map(|x| x.title.as_str()), Some("Time to refuel"));
    a.check().unwrap();
    ride_on(&mut a, 905, 10, 6.5);
    assert!(a.alert.is_none());
    // By hand, and paused: nothing is counted.
    let (n, m) = (a.ride.laps.len(), a.ride.metres);
    a.act(Action::Lap, 924_000);
    assert_eq!(a.ride.laps.len(), n + 1);
    a.act(Action::Pause, 924_100);
    ride_on(&mut a, 925, 30, 6.5);
    assert_eq!(a.ride.metres, m);
    a.act(Action::Pause, 955_000);
    ride_on(&mut a, 955, 30, 6.5);
    assert!((a.ride.metres - m - 195.0).abs() < 30.0, "{}", a.ride.metres - m);
}

#[test]
fn a_ride_is_recorded_and_goes_on_after_a_restart() {
    use crate::log::{Log, Unfinished, HEAD};
    let mut a = free();
    a.on_net(NetEvent::Storage(Some(stored())), 0);
    // Also without any saved settings. Until the answer is there, nothing is written.
    assert!(requests(&mut a).contains(&Request::Unfinished));
    ride_on(&mut a, 0, 50, 5.0);
    assert!(requests(&mut a).is_empty());
    a.ride = a.new_ride();
    a.on_net(NetEvent::Unfinished(None), 0);
    a.on_net(NetEvent::Storage(Some(stored())), 0);
    assert!(!requests(&mut a).contains(&Request::Unfinished), "once is enough");
    ride_on(&mut a, 0, 100, 5.0);
    a.act(Action::Lap, 100_000);
    ride_on(&mut a, 101, 60, 5.0);
    a.open_page(Page::Menu);
    choose(&mut a, "Settings", 169_000);
    choose(&mut a, "Turn off", 170_000);
    assert!(a.leaving.is_some());
    a.on_button(Button::Right, Press::Click, 170_500);
    let r = requests(&mut a);
    assert_eq!(r.last(), Some(&Request::SwitchOff));
    let mut file = HEAD.to_vec();
    r.iter().for_each(|r| if let Request::Log(l) = r { file.extend(l) });
    let (log, _) = Log::decode(&file).unwrap();
    assert!(log.points > 150 && log.laps.len() == 1 && (log.totals.lap.metres - a.ride.metres).abs() < 1.0);
    let u = Unfinished::new(log).unwrap();

    // An hour later it goes on.
    let mut b = free();
    b.on_net(NetEvent::Storage(Some(stored())), 0);
    requests(&mut b);
    // It has gone a few metres before it hears of the old ride.
    ride_on(&mut b, 3590, 10, 5.0);
    b.on_net(NetEvent::Unfinished(Some(Box::new(u.clone()))), 0);
    ride_on(&mut b, 3600, 40, 5.0);
    assert!((b.ride.metres - a.ride.metres - 245.0).abs() < 12.0 && b.ride.laps.len() == 1);
    assert!(!requests(&mut b).iter().any(|r| matches!(r, Request::EndRide { .. })));
    b.open_page(Page::Ride);
    choose(&mut b, "Finish", 3_700_000);
    choose(&mut b, "Save ride", 3_701_000);
    let r = requests(&mut b);
    assert!(matches!(&r[..], [Request::Log(_), Request::EndRide { keep: true, .. }, ..]), "{r:?}");
    assert!(b.ride.metres == 0.0 && b.pages.is_empty());

    // The next day it is another ride.
    let mut c = free();
    c.on_net(NetEvent::Storage(Some(stored())), 0);
    c.on_net(NetEvent::Unfinished(Some(Box::new(u))), 0);
    requests(&mut c);
    ride_on(&mut c, 40_000, 40, 5.0);
    let r = requests(&mut c);
    assert!(matches!(&r[..], [Request::EndRide { keep: true, .. }, rest @ ..] if !rest.is_empty() && rest.iter().all(|r| matches!(r, Request::Log(_)))), "{r:?}");
    assert!(c.ride.metres > 100.0 && c.ride.metres < 250.0, "{}", c.ride.metres);

    // Neither the demo nor a ride that has not been started leaves anything behind.
    if crate::dev::ENABLED {
        c.toggle(Setting::Demo);
        requests(&mut c);
        (0..200u32).for_each(|t| c.tick(41_000_000 + t * 1000));
        ride_on(&mut c, 41_300, 60, 5.0);
        assert!(!requests(&mut c).iter().any(|r| matches!(r, Request::Log(_) | Request::EndRide { .. })));
        c.toggle(Setting::Demo);
    }
    c.act(Action::Finish, 41_390_000);
    c.set_opt(Opt::Record, 0);
    requests(&mut c);
    ride_on(&mut c, 41_400, 60, 5.0);
    assert!(!requests(&mut c).iter().any(|r| matches!(r, Request::Log(_))));
}

/// The storage chip's side of a ride. What is written there stays, whatever becomes of the unit.
#[derive(Default)]
struct Chip {
    log: Vec<u8>,
    rides: Vec<Vec<u8>>,
}

impl Chip {
    /// Does what the unit asks for, in the same way as `library` does. Says whether something was written.
    fn serve(&mut self, a: &mut App) -> bool {
        let before = self.log.len();
        for r in requests(a) {
            match r {
                Request::Log(l) => {
                    if self.log.is_empty() {
                        self.log = crate::log::HEAD.to_vec();
                    }
                    // A line that was cut short is filled up.
                    let over = (self.log.len() - crate::log::HEAD.len()) % crate::log::LINE;
                    self.log.resize(self.log.len() + (crate::log::LINE - over) % crate::log::LINE, 0);
                    self.log.extend(l);
                }
                Request::EndRide { keep, .. } => {
                    let l = core::mem::take(&mut self.log);
                    if keep {
                        self.rides.push(l);
                    }
                }
                _ => {}
            }
        }
        self.log.len() != before
    }
    /// The unit starts, whatever it did before, and finds what is on the chip. Rides are started by hand.
    fn start(&self) -> App<'static> {
        use crate::log::{Log, Unfinished};
        let mut a = App::new(vec![], None);
        a.on_net(NetEvent::Storage(Some(stored())), 0);
        assert!(requests(&mut a).contains(&Request::Unfinished));
        a.on_net(NetEvent::Unfinished(Log::decode(&self.log).and_then(|(l, _)| Unfinished::new(l)).map(Box::new)), 0);
        a
    }
}

const MORNING: u32 = 1_784_000_000;

#[test]
fn a_ride_that_has_not_moved_yet_goes_on_as_well() {
    let mut chip = Chip::default();
    let mut a = chip.start();
    a.tick(100);
    a.act(Action::Pause, 1_000);
    assert!(chip.serve(&mut a), "that it has been started is written at once");
    // Off and on again before the first metre: the rider does not have to start it a second time.
    let mut b = chip.start();
    assert!(b.ride.stage == Stage::Going && b.ride.metres == 0.0);
    ride_on(&mut b, 0, 60, 5.0);
    chip.serve(&mut b);
    assert!((b.ride.metres - 295.0).abs() < 6.0 && b.alert.is_none());
    let c = chip.start();
    assert!((c.ride.metres - b.ride.metres).abs() <= 25.0, "{} {}", c.ride.metres, b.ride.metres);
    // Discarded, nothing comes back.
    b.end_ride(false, 61_000);
    chip.serve(&mut b);
    assert!(chip.start().ride.stage == Stage::Waiting && chip.rides.is_empty());
    // Started at once, before the chip has answered.
    let mut d = App::new(vec![], None);
    d.act(Action::Pause, 200);
    d.on_net(NetEvent::Storage(Some(stored())), 500);
    d.act(Action::Pause, 600);
    d.act(Action::Pause, 700);
    d.on_net(NetEvent::Unfinished(None), 900);
    assert!(chip.serve(&mut d) && chip.start().ride.stage == Stage::Going);
}

/// Started under a roof and restarted there: the unit does not know when that was. Not a second of the way may be missing
/// for it.
#[test]
fn a_ride_started_before_the_time_was_known_misses_nothing() {
    for told in [None, Some(MORNING - 3000 * 86_400)] {
        let mut chip = Chip::default();
        let mut a = chip.start();
        if let Some(at) = told {
            // The receiver tells a time before it has seen a satellite, but a wrong one.
            a.on_fix(Fix { time_s: Some(at % 86_400), day: Some(at / 86_400), ..Fix::default() }, 500);
        }
        a.act(Action::Pause, 1_000);
        chip.serve(&mut a);
        let mut b = chip.start();
        for t in 0..60 {
            b.on_fix(north(t as f64 * 5.0, MORNING + t, 5.0), t * 1000);
            b.tick(t * 1000 + 100);
            chip.serve(&mut b);
        }
        b.save_ride();
        chip.serve(&mut b);
        let l = crate::log::Log::decode(&chip.log).unwrap().0;
        let first = l.first.unwrap();
        assert!(first.at <= MORNING + 3 && l.points >= 57, "{told:?}: the first after {} s, {} points", first.at - MORNING, l.points);
        assert!((55_000..=60_000).contains(&l.totals.lap.moving_ms), "{told:?}: {}", l.totals.lap.moving_ms);
    }
}

/// The clock of the unit begins again after 49 days, and after half of that what has never been counts as still to come.
#[test]
fn a_ride_is_written_down_however_long_the_unit_has_been_on() {
    for (on, by_hand) in [100, u32::MAX / 2 + 5_000, u32::MAX - 20_000].into_iter().flat_map(|on| [(on, true), (on, false)]) {
        let mut chip = Chip::default();
        let mut a = chip.start();
        a.set_opt(Opt::Record, !by_hand as u8);
        if by_hand {
            a.act(Action::Pause, on);
        }
        for t in 1..60 {
            let now = on.wrapping_add(t * 1000);
            a.on_fix(north(t as f64 * 5.0, MORNING + t, 5.0), now);
            a.tick(now.wrapping_add(100));
            chip.serve(&mut a);
            let there = crate::log::Log::decode(&chip.log).map_or(0, |l| l.0.points);
            assert!(there + 8 >= t, "on for {on} ms, by hand: {by_hand}: after {t} s {there} points are safe");
        }
    }
}

#[test]
fn a_wrong_clock_does_not_tear_a_ride_apart() {
    let mut chip = Chip::default();
    let mut a = chip.start();
    a.act(Action::Pause, 0);
    let (mut metres, mut now) = (0.0, 0);
    let mut ride = |a: &mut App, chip: &mut Chip, from: u32, seconds: u32| {
        for t in 0..seconds {
            (metres, now) = (metres + 5.0, now + 1000);
            a.on_fix(north(metres, from + t, 5.0), now);
            a.tick(now + 100);
            chip.serve(a);
        }
    };
    ride(&mut a, &mut chip, MORNING, 100);
    // Years off for a few seconds, as after a cold start: nobody believes that.
    for wrong in [946_684_800 + 1_000_000_000, MORNING - 600 * 86_400, MORNING + 7 * 86_400] {
        ride(&mut a, &mut chip, wrong, 8);
    }
    ride(&mut a, &mut chip, MORNING + 124, 100);
    assert!(chip.rides.is_empty() && (a.ride.metres - 1115.0).abs() < 10.0, "{}", a.ride.metres);
    let l = crate::log::Log::decode(&chip.log).unwrap().0;
    assert!(l.points >= 190 && l.last.unwrap().at < MORNING + 224 && l.first.unwrap().at < MORNING + 5);
    // A night: the ride has been started by hand, so it goes on.
    ride(&mut a, &mut chip, MORNING + 10 * 3600, 100);
    assert!(chip.rides.is_empty() && (a.ride.metres - 1615.0).abs() < 10.0, "{}", a.ride.metres);
    // The clock was wrong until now: a file cannot go back in time, so what comes is another ride. Nothing is lost.
    ride(&mut a, &mut chip, MORNING - 86_400, 100);
    assert!(chip.rides.len() == 1 && a.ride.stage == Stage::Going, "{}", chip.rides.len());
    let first = crate::log::Log::decode(&chip.rides[0]).unwrap().0;
    assert!((first.totals.lap.metres - 1615.0).abs() < 10.0 && (a.ride.metres - 450.0).abs() < 10.0, "{} {}", first.totals.lap.metres, a.ride.metres);
}

/// More than a thousand kilometres in four days, with nights, laps, and a unit that is switched off or fails every now
/// and then, also in the middle of writing.
#[test]
fn a_thousand_kilometres_survive_any_number_of_restarts() {
    const MPS: f32 = 20.0;
    let mut dice = 7u32;
    let mut roll = |n: u32| {
        dice = dice.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (dice >> 8) % n
    };
    let mut chip = Chip::default();
    let mut a = chip.start();
    a.act(Action::Pause, 0);
    let (mut metres, mut at, mut starts, mut most_lost) = (0.0f64, MORNING, 0u32, 0.0f32);
    while metres < 1_100_000.0 {
        let whole = roll(3) == 0;
        for t in 1..=600 + roll(4000) {
            (metres, at) = (metres + MPS as f64, at + 1);
            a.on_fix(north(metres, at, MPS), t * 1000);
            a.tick(t * 1000 + 100);
            if metres as u32 % 50_000 < 20 {
                a.act(Action::Lap, t * 1000 + 200);
            }
            chip.serve(&mut a);
        }
        if whole {
            // Switched off as it should be.
            a.save_ride();
            chip.serve(&mut a);
        } else if roll(2) == 0 {
            // The power goes while the last lines are being written.
            let n = chip.log.len();
            chip.log.truncate(n - roll(120) as usize);
        }
        let had = a.ride.metres;
        a = chip.start();
        starts += 1;
        let lost = had - a.ride.metres;
        assert!(a.ride.stage == Stage::Going && lost >= -0.5 && lost <= if whole { 0.5 } else { 11.0 * MPS }, "restart {starts}: {had} {}", a.ride.metres);
        most_lost = most_lost.max(lost);
        // A pause, or a night.
        at += [20, 300, 9 * 3600][roll(3) as usize];
    }
    let r = &a.ride;
    // A second or two at each start does not count: the first fix only says where it is.
    let missing = metres as f32 - r.metres;
    assert!(starts > 15 && (0.0..starts as f32 * 13.0 * MPS).contains(&missing), "{starts} restarts, {} m of {metres} m, at most {most_lost} m at once", r.metres);
    assert!(r.metres > 1_090_000.0 && (r.average() - MPS).abs() < 0.2 && r.laps.len() >= 19, "{} {} {}", r.metres, r.average(), r.laps.len());
    assert!(r.trail.len() <= crate::ride::MAX_TRAIL && r.trail.len() > 5_000);
    a.act(Action::Finish, 100);
    chip.serve(&mut a);
    assert!(chip.rides.len() == 1 && a.ride.stage == Stage::Waiting, "one ride, not several");
    // The file of it says the same.
    let l = crate::log::Log::decode(&chip.rides[0]).unwrap();
    let f = crate::fit::read(&crate::fit::write(&l).unwrap(), false).unwrap();
    assert!((metres as f32 - f.metres - missing).abs() < 1.0 && f.start < MORNING + 10 && f.laps as usize == l.0.laps.len() + 1, "{} {}", f.metres, f.laps);
}

/// Every screen still has room for the figures of a ride of several days.
#[test]
fn the_figures_of_a_very_long_ride_have_room() {
    let mut a = app();
    a.on_net(NetEvent::Storage(Some(stored())), 0);
    a.on_net(NetEvent::Unfinished(None), 0);
    a.goals.go_on = true;
    let laps = vec![crate::ride::Lap { metres: 1_000.0, moving_ms: 150_000, climbed: 12.0, fastest: 9.0 }; crate::ride::MAX_LAPS];
    let whole = crate::ride::Lap { metres: 1_234_567.0, moving_ms: 199 * 3_600_000 + 3_599_000, climbed: 18_765.0, fastest: 22.0 };
    a.ride.go_on(whole, 18_432.0, 299 * 3_600_000 + 3_599_000, laps, vec![], 64.0);
    for miles in [false, true] {
        a.set_opt(Opt::Units, miles as u8);
        // The narrowest place is a third of the screen, with some space beside the figure.
        let d = &a.fonts.digits[0];
        let wide = |v: &crate::figures::Value| d.width(&v.0) + if v.1.is_empty() { 0 } else { d.width(":") + d.width(&v.1) };
        let bad: Vec<_> = Figure::ALL.iter().filter(|f| **f != Figure::Street).filter_map(|f| a.known(*f)).filter(|(v, _)| wide(v) > 74).collect();
        assert!(bad.is_empty(), "{bad:?}");
        for p in [Page::Ride, Page::Tools, Page::Menu, Page::EndRide] {
            for r in a.rows(&p) {
                let (label, value) = crate::pages::fitted(&a.fonts, &r);
                assert_eq!((label, value), (r.label.clone(), r.value.clone()));
            }
        }
    }
    assert_eq!(a.ride.end_lap(), None, "no more laps than the list can hold");
}
