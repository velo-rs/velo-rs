//! A fixed series of screens with a checksum each. The PC and the emulated unit must agree on all of
//! them, which shows that drawing and navigation work the same on the unit's processor.
use crate::ancs::{app_number, News};
use crate::cells::Cells;
use crate::figures::Figure;
use crate::setup::{page_idea, Action, DataPage, Opt, PAGE_IDEAS};
use crate::bytes::crc32_update;
use crate::dev::Setting;
use crate::pages::Page;
use crate::geo::bearing;
use crate::icons::Icon;
use crate::iphone::Pretend;
use crate::nmea::Fix;
use crate::nrf::{Button, Press};
use crate::phone::PhoneEvent;
use crate::raster::Canvas;
use crate::sound::Sound;
use crate::ui::App;
use crate::{SCREEN_H, SCREEN_W};
use alloc::boxed::Box;

/// Calls `report(number, checksum)` after each screen.
pub fn run(app: &mut App, px: &mut [u16], mut report: impl FnMut(u32, u32)) {
    let mut n = 0;
    let mut show = |app: &mut App, now: u32, px: &mut [u16]| {
        app.draw(&mut Canvas::new(px, SCREEN_W, SCREEN_H), now);
        report(n, px.iter().fold(0, |c, p| crc32_update(c, &p.to_le_bytes())));
        n += 1;
    };
    show(app, 0, px);
    let line = app.nav.as_ref().map(|n| (n.route.pts.clone(), n.route.length()));
    let Some((pts, _)) = line else { return };
    let mut now = 1000;
    for (i, mpp) in [1.5, 2.5, 4.0, 7.0, 13.0, 24.0, 48.0, 95.0, 4.0, 4.0].into_iter().enumerate() {
        // A few fixes in a row at each place, so the navigator settles as it does on the road.
        let at = pts.len() * (i + 1) / 12;
        for k in at.saturating_sub(4)..=at.min(pts.len() - 2) {
            let course = bearing(pts[k], pts[k + 1]);
            app.on_fix(Fix { pos: Some(pts[k]), speed_mps: 6.0, course: Some(course), sats: 12, ..Fix::default() }, now);
            now += 1000;
        }
        app.set_scale(mpp);
        if i == 8 {
            app.on_button(Button::Right, Press::Click, now);
        }
        show(app, now, px);
    }
    // One finger, then two.
    app.on_touch(&[(120, 160)], now);
    app.on_touch(&[(80, 190)], now + 20);
    show(app, now + 20, px);
    app.on_touch(&[(80, 190), (120, 190)], now + 40);
    app.on_touch(&[(60, 190), (150, 190)], now + 60);
    app.on_touch(&[], now + 80);
    show(app, now + 80, px);
    for s in [Setting::Details, Setting::NorthUp] {
        app.set(s, true);
    }
    show(app, now + 100, px);
    for i in 0..PAGE_IDEAS.len() {
        app.try_page(page_idea(i));
        show(app, now + 110, px);
        app.set(Setting::Night, true);
        show(app, now + 110, px);
        app.set(Setting::Night, false);
    }
    // The radar takes space from the map, with a different shape for a fast approach.
    app.try_page(page_idea(1));
    app.behind.cars = Some(alloc::vec![
        crate::behind::Car { metres: 30.0, mps: 8.0, fast: false },
        crate::behind::Car { metres: 90.0, mps: 18.0, fast: true },
    ]);
    show(app, now + 111, px);
    app.set(Setting::Night, true);
    show(app, now + 111, px);
    app.set(Setting::Night, false);
    app.behind.cars = None;
    // A message below tall readings.
    app.try_page(page_idea(0));
    app.tell(Icon::Bottle, "Time to refuel", "15:00 on the road".into(), Sound::Note, now + 112);
    show(app, now + 112, px);
    app.set(Setting::Night, true);
    show(app, now + 112, px);
    app.set(Setting::Night, false);
    app.alert = None;
    // Everything small, and everything large.
    for v in [Figure::Map, Figure::ClimbView, Figure::RouteView, Figure::LapList, Figure::MusicView, Figure::RouteGraph, Figure::SpeedGraph] {
        app.try_page(DataPage::new(Cells::rows(&[(2, &[v, Figure::Clock]), (4, &[Figure::Speed])])));
        show(app, now + 115, px);
        app.on_button(Button::Left, Press::Click, now);
        show(app, now + 116, px);
    }
    // The climbs one after the other.
    app.try_page(DataPage::new(Cells::rows(&[(2, &[Figure::TopDistance, Figure::TopGrade]), (4, &[Figure::ClimbView])])));
    for (i, x) in [200, 200, 200, 40].into_iter().enumerate() {
        let now = now + 100 + i as u32 * 4;
        app.on_touch(&[(x, 220)], now);
        app.on_touch(&[], now + 2);
        show(app, now + 3, px);
    }
    app.try_page(page_idea(0));
    for (o, v) in [(Opt::Units, 1), (Opt::Colours, 1)] {
        app.set_opt(o, v);
        show(app, now + 117, px);
    }
    for (o, v) in [(Opt::Units, 0), (Opt::Colours, 0)] {
        app.set_opt(o, v);
    }
    app.show_map();
    for p in [Page::Menu, Page::Ride, Page::Route, Page::Turns, Page::Maps, Page::AddMaps, Page::Square((264, 181)), Page::Storage, Page::Wifi, Page::Settings, Page::Area(0), Page::Area(1), Page::Area(2), Page::Tools, Page::Browse, Page::Layout(1, 0), Page::Choice(Opt::AutoLap), Page::Profiles, Page::DataPages, Page::Arrange(1), Page::PickFigure(1, 0, None), Page::Buttons, Page::PickAction(0), Page::Sensors, Page::Developer] {
        app.open_page(p);
        show(app, now + 120, px);
        app.set(Setting::Night, true);
        show(app, now + 120, px);
        app.set(Setting::Night, false);
        app.back(true);
    }
    // The iPhone: being paired, on its pages, and what it says wherever the rider is.
    let news = |app: &mut App, n, at| app.on_phone(PhoneEvent::News(n), at);
    let at = now + 121;
    app.open_page(Page::Phone);
    show(app, at, px);
    app.pair_phone(at);
    app.on_phone(PhoneEvent::Near, at);
    show(app, at, px);
    app.on_phone(PhoneEvent::Compare(123_456), at);
    show(app, at, px);
    app.on_phone(PhoneEvent::Paired(Box::new(Pretend::bond())), at);
    app.trust_phone(Pretend::known());
    app.on_phone(PhoneEvent::Up, at);
    app.on_phone(PhoneEvent::Music(Some(Box::new(crate::music::Music { title: "Morning on the pass".into(), artist: "The Lanterns".into(), playing: true, place: 71_000, rate: 100, length: Some(214_000), volume: Some(50), keys: None }))), at);
    for p in [Page::Phone, Page::ForgetPhone, Page::Music] {
        app.open_page(p);
        show(app, at, px);
    }
    let text = |app: u32, text: &str| News::Message { uid: 1, app, from: "Anna".into(), text: text.into(), quiet: false };
    news(app, text(0, "OK"), at);
    show(app, at, px);
    news(app, News::Gone(1), at);
    app.pages.clear();
    for page in [0, 1, 3] {
        app.try_page(page_idea(page));
        let what = [text(app_number(crate::iphone::WHATSAPP.0), "Coffee at the top? We are sitting outside, by the lake, and have kept a chair for you."), text(1, "OK"), News::Ring { uid: 1, who: "Mum".into(), acts: true }];
        for (i, n) in what.into_iter().enumerate() {
            news(app, n, at);
            app.set(Setting::Night, i == 1);
            show(app, at, px);
            news(app, News::Gone(1), at);
        }
        app.set(Setting::Night, false);
    }
    app.set(Setting::Quiet, true);
    show(app, at, px);
    app.set(Setting::Quiet, false);
    app.forget_phone();
    app.pages.clear();
    app.message = None;
    app.try_page(page_idea(0));
    app.show_map();
    // Row and key focus on the keyboard with the touch locked.
    app.locked = true;
    app.open_page(Page::Name(alloc::boxed::Box::new(crate::keyboard::Keyboard::name("Road"))));
    for b in [Button::Left, Button::Right, Button::Left] {
        app.on_button(b, Press::Click, now + 130);
        show(app, now + 130, px);
    }
    app.back(true);
    app.locked = false;
    // The control centre before the ride, on the way and paused.
    for step in 0..3 {
        let now = now + 200 + step * 1000;
        for i in 0..8 {
            app.on_touch(&[(120, 315 - i * 15)], now + i as u32 * 10);
        }
        app.on_touch(&[], now + 100);
        show(app, now + 100, px);
        app.set(Setting::Night, true);
        show(app, now + 100, px);
        app.set(Setting::Night, false);
        app.act(Action::Pause, now + 110);
        app.close_control();
        show(app, now + 120, px);
    }
    // What covers everything for a moment.
    let now = now + 5000;
    app.show_logo();
    for t in [0, 250, 900] {
        show(app, now + t, px);
    }
    app.hide_logo();
    app.on_button(Button::Power, Press::Held, now + 2000);
    show(app, now + 2300, px);
    app.on_button(Button::Power, Press::Released, now + 2400);
    show(app, now + 2500, px);
    app.on_button(Button::Left, Press::Click, now + 2600);
    show(app, now + 2700, px);
    // Off, on the charger.
    for (i, (percent, charging)) in [(8, true), (57, true), (100, false)].into_iter().enumerate() {
        app.on_battery(percent, charging);
        app.show_charge(now + 3000);
        app.draw_charge(&mut Canvas::new(px, SCREEN_W, SCREEN_H), now + 3000 + i as u32 * 800);
        report(n, px.iter().fold(0, |c, p| crc32_update(c, &p.to_le_bytes())));
        n += 1;
    }
    app.end_charge();
}
