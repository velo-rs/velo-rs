//! Tests of the map under the rider's fingers and buttons.
use super::*;

#[test]
fn a_chosen_route_is_shown_as_a_whole_first() {
    let mut a = riding();
    a.set_scale(2.6);
    // It begins 40 km from here.
    let r = || Box::new(Route::new("Far".into(), (0..100).map(|i| Pt::from_lat_lon(45.4 + i as f64 * 1e-3, 6.1)).collect(), vec![], vec![]));
    a.on_net(NetEvent::Route("Far".into(), Ok(r())), 1000);
    let (v, n) = (a.view(), a.nav.as_ref().unwrap());
    for p in [n.route.pts[0], n.route.pts[99]] {
        let q = v.to_screen(p);
        assert!(inside(a.map_area(), q), "{q:?}");
    }
    assert!(a.scale() > 20.0);
    // Under way the rider comes back by itself, standing still with the button. The scale comes back as well.
    let mut b = App::new(vec![], None);
    b.set_scale(2.6);
    b.on_net(NetEvent::Route("Far".into(), Ok(r())), 1000);
    b.tick(60_000);
    assert!(b.look.is_some());
    let (x, y) = map_target(&b, MapButton::Locate);
    tap(&mut b, x, y, 61_000);
    assert!(b.look.is_none() && b.scale() == 2.6);
    a.set(Setting::AutoZoom, false);
    (2..16).for_each(|t| {
        a.on_fix(Fix { pos: a.pos, speed_mps: 6.0, course: Some(40.0), ..Fix::default() }, t * 1000);
        a.tick(t * 1000 + 100);
    });
    assert!(a.look.is_none() && a.scale() == 2.6, "{}", a.scale());
    // After a restart the route in use comes back without any of that.
    let mut c = App::new(vec![], None);
    c.restore(Config { route: "Far".into(), ..Config::default() });
    c.on_net(NetEvent::Route("Far".into(), Ok(r())), 500);
    assert!(c.look.is_none() && c.nav.is_some());
}

#[test]
fn what_is_under_the_finger_stays_under_it() {
    let mut a = riding();
    let held = a.view().to_world(P::new(100.0, 150.0));
    a.on_touch(&[(100, 150)], 0);
    for (i, p) in [(104, 152), (112, 160), (130, 170), (150, 200)].into_iter().enumerate() {
        a.on_touch(&[p], 20 * i as u32);
    }
    let p = a.view().to_screen(held);
    assert!((p.x - 150.0).abs() < 1.0 && (p.y - 200.0).abs() < 1.0, "{p:?}");
    a.on_touch(&[], 100);
    // It stays put while the rider turns, then comes back by itself.
    let up = a.view().up;
    a.on_fix(Fix { pos: Some(Pt::from_lat_lon(45.01, 6.0)), speed_mps: 6.0, course: Some(200.0), ..Fix::default() }, 1000);
    assert_eq!(a.view().up, up);
    a.tick(15_000 + 200);
    assert!(a.look.is_none());
}

#[test]
fn a_map_moved_while_standing_still_waits_for_the_locate_button() {
    let mut a = riding();
    a.on_fix(Fix { pos: a.pos, speed_mps: 0.0, ..Fix::default() }, 100);
    a.on_touch(&[(100, 150)], 200);
    a.on_touch(&[(140, 190)], 220);
    a.on_touch(&[], 240);
    a.tick(10 * 15_000);
    assert!(a.look.is_some());
    let (x, y) = map_target(&a, MapButton::Locate);
    tap(&mut a, x, y, 11 * 15_000);
    assert!(a.look.is_none());
}

#[test]
fn pinching_zooms_around_the_fingers() {
    let mut a = riding();
    // Move the map first, so it no longer follows the rider.
    a.on_touch(&[(100, 150)], 0);
    a.on_touch(&[(60, 130)], 20);
    a.on_touch(&[], 40);
    let (mpp, held) = (a.scale(), a.view().to_world(P::new(120.0, 170.0)));
    a.on_touch(&[(100, 170)], 100);
    a.on_touch(&[(100, 170), (140, 170)], 110);
    for d in 1..=20 {
        a.on_touch(&[(100 - d, 170), (140 + d, 170)], 110 + d as u32 * 10);
    }
    assert!((a.scale() - mpp / 2.0).abs() < 0.02, "{}", a.scale());
    let p = a.view().to_screen(held);
    assert!((p.x - 120.0).abs() < 1.5 && (p.y - 170.0).abs() < 1.5, "{p:?}");
    // Lifting one finger must not make the map jump.
    let before = a.view().centre;
    a.on_touch(&[(160, 170)], 400);
    assert_eq!(a.view().centre, before);
    a.on_touch(&[], 420);
    assert!(a.last_tap.is_none());
}

#[test]
fn pinching_while_following_keeps_following() {
    let mut a = riding();
    a.on_touch(&[(100, 170), (140, 170)], 0);
    a.on_touch(&[(110, 170), (130, 170)], 10);
    assert!((a.scale() - DEFAULT_SCALE * 2.0).abs() < 0.01 && a.look.is_none());
    for i in 0..200 {
        a.on_touch(&[(100, 170), (if i % 2 == 0 { 101 } else { 239 }, 170)], 20 + i);
    }
    assert!((CLOSEST..=WIDEST).contains(&a.scale()));
}

#[test]
fn a_tiny_map_expands_and_restores_the_original_grid() {
    let mut a = riding();
    a.try_page(crate::setup::DataPage::new(crate::cells::Cells::rows(&[
        (1, &[Figure::Map, Figure::Time, Figure::Distance]), (5, &[Figure::Speed])
    ])));
    let (grid, page) = (a.cells(), a.at);
    assert_eq!(a.map_area(), (0, STATUS_H, 80, 50));
    tap(&mut a, 34, 45, 1000);
    assert_eq!(a.big_map(), Some((0, STATUS_H, 240, 300)));
    let m = a.scale();
    let (x, y) = map_target(&a, MapButton::Closer);
    tap(&mut a, x, y, 1500);
    assert!(a.scale() < m);
    let (x, y) = map_target(&a, MapButton::Restore);
    tap(&mut a, x, y, 2000);
    assert_eq!((a.cells(), a.at), (grid, page));
    tap(&mut a, 66, 34, 2500);
    assert!(a.map_expanded);
    a.act(crate::setup::Action::MapPage, 3000);
    assert!(!a.map_expanded && a.at == page);
}

#[test]
fn layers_are_one_tap_away_while_following_or_panning() {
    let mut a = riding();
    let (x, y) = map_target(&a, MapButton::Layers);
    tap(&mut a, x, y, 1000);
    assert!(matches!(a.pages.last().map(|p| &p.page), Some(Page::Area(crate::arrange::MAP))));
    a.back(true);
    swipe(&mut a, (120, 200), (100, 160), 3000);
    assert!(a.look.is_some());
    tap(&mut a, x, y, 6000);
    assert!(matches!(a.pages.last().map(|p| &p.page), Some(Page::Area(crate::arrange::MAP))));
    choose(&mut a, "Water and toilets", 7000);
    assert!(!a.settings.on(Setting::Water) && a.settings.on(Setting::Food));
}

#[test]
fn buttons_compass_and_double_tap() {
    let mut a = riding();
    let m = a.scale();
    let (x, y) = map_target(&a, MapButton::Closer);
    tap(&mut a, x, y, 0);
    assert!(a.scale() < m);
    let (x, y) = map_target(&a, MapButton::Farther);
    tap(&mut a, x, y, 1000);
    assert_eq!(a.scale(), m);
    tap(&mut a, 100, 200, 2000);
    assert_eq!(a.scale(), m, "one tap does nothing");
    tap(&mut a, 104, 198, 2250);
    assert!(a.scale() < m);
    let (x, y) = map_target(&a, MapButton::North);
    tap(&mut a, x, y, 5000);
    assert!(a.settings.on(Setting::NorthUp));
    assert_eq!(a.view().up, 0.0);
    for _ in 0..20 {
        a.zoom_step(false, 0);
    }
    assert_eq!(a.scale(), WIDEST);
    for _ in 0..20 {
        a.zoom_step(true, 0);
    }
    assert_eq!(a.scale(), CLOSEST);
    // The buttons go round: past one end comes the other.
    a.act(Action::Closer, 0);
    assert_eq!(a.scale(), WIDEST);
    a.act(Action::Farther, 0);
    assert_eq!(a.scale(), CLOSEST);
    let mut seen = vec![];
    for _ in 0..20 {
        a.act(Action::Farther, 0);
        seen.push(a.scale());
    }
    assert!(seen[9] == CLOSEST && seen[8] == WIDEST && seen[..10] == seen[10..], "{seen:?}");
    // The same on a page with nothing but figures: down to one, and all of them again.
    let f = a.shown_pages().into_iter().find(|p| a.cells_of(*p).find(Figure::Map).is_none() && a.cells_of(*p).len() > 4 && a.cells_of(*p).find(Figure::RouteView).is_none()).unwrap();
    a.at = f;
    a.fewer = None;
    let n: Vec<usize> = (0..10).map(|_| { a.act(Action::Closer, 0); a.cells().len() }).collect();
    let all = a.cells_of(f).len();
    assert!(n[..5] == [4, 3, 2, 1, all] && n[5..] == n[..5], "{n:?}");
    a.act(Action::Farther, 0);
    assert_eq!(a.cells().len(), 1);
}

#[test]
fn a_held_finger_opens_the_place_under_it() {
    let mut a = riding();
    let at = a.view().to_world(P::new(80.0, 220.0));
    a.on_touch(&[(80, 220)], 0);
    a.on_touch(&[(81, 221)], 400);
    assert!(a.pages.is_empty());
    a.on_touch(&[(81, 221)], 700);
    a.on_touch(&[], 720);
    let Page::Place(p) = a.pages.last().unwrap().page else { panic!() };
    assert_eq!(p, at);
    choose(&mut a, "Mark location", 1000);
    assert_eq!(a.pin, Some(at));
    assert!(matches!(&later(&mut a)[..], [Request::Save(c)] if c.pin == Some(at)));
    a.open_page(Page::Place(at));
    choose(&mut a, "Navigate here", 2000);
    assert!(matches!(&requests(&mut a)[..], [Request::FindWay(1, _, crate::roads::Goal::To(p), _)] if *p == at));
}

#[test]
fn a_map_is_offered_where_there_is_none() {
    let mut a = riding();
    a.on_fix(Fix { pos: a.pos, speed_mps: 6.0, ..Fix::default() }, 900);
    let y = a.offer_y(1000);
    tap(&mut a, 112, y, 1000);
    assert!(matches!(a.pages.last().unwrap().page, Page::Square(s) if s == square_at(Pt::from_lat_lon(45.01, 6.0))));
}
