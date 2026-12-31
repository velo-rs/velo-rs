//! Tests of what the rider arranges, and of what is kept of it.
use super::*;

#[test]
fn the_time_zone_is_where_the_rider_is_or_as_they_chose() {
    use crate::zones::Choice;
    let mut a = app();
    let asked = |a: &mut App| core::iter::from_fn(|| a.next_request()).filter(|r| matches!(r, Request::Zone(_))).count();
    let ride = |a: &mut App, p: Pt, from: u32| (0..5).for_each(|i| a.on_fix(Fix { pos: Some(p), ..Fix::default() }, from + i * 1000));
    let (here, there) = (Pt::from_lat_lon(45.9, 6.1), Pt::from_lat_lon(45.95, 6.9));
    ride(&mut a, here, 1000);
    assert_eq!(asked(&mut a), 1, "once");
    a.on_net(NetEvent::Zone(Choice::named(false, "Paris").zone.unwrap()), 7000);
    assert!(a.zone.name() == "Paris" && matches!(&later(&mut a)[..], [Request::Save(c)] if c.zone == a.zone));
    ride(&mut a, here, 8000);
    assert_eq!(asked(&mut a), 0);
    ride(&mut a, there, 20_000);
    assert_eq!(asked(&mut a), 1, "somewhere else");
    // Chosen by hand it stays, wherever they go, until they want it by GPS again.
    let tokyo = Choice::named(true, "Tokyo");
    a.open_page(Page::Zones);
    a.perform(crate::pages::radio("", false, Act::Zone(tokyo.zone)), 30_000);
    a.on_net(NetEvent::Zone(0), 30_100);
    ride(&mut a, here, 31_000);
    assert_eq!((a.zone, asked(&mut a)), (tokyo, 0));
    a.perform(crate::pages::radio("", false, Act::Zone(None)), 40_000);
    ride(&mut a, here, 41_000);
    assert!(!a.zone.by_hand && asked(&mut a) == 1);
}

#[test]
fn the_largest_settings_fit_where_the_unit_keeps_them() {
    let mut a = App::new(vec![], None);
    let small = a.config().encode_sealed(Default::default()).len();
    while a.setup.profiles.len() < crate::setup::MAX_PROFILES {
        a.add_profile(crate::setup::profile_idea(a.setup.profiles.len()));
    }
    for p in &mut a.setup.profiles {
        p.name = crate::setup::cut("ÄÄÄÄÄÄÄÄÄÄÄÄÄÄÄÄÄÄÄÄÄÄÄÄÄ");
        while p.pages.len() < crate::setup::MAX_PAGES {
            p.pages.push(page_idea(0));
        }
        for g in &mut p.pages {
            g.cells = crate::cells::Cells::rows(&[(1, &[Figure::Speed; 2][..]); 6]);
        }
    }
    a.known = Some(("W".repeat(32), Secret("p".repeat(64))));
    a.route_name = format!("<{}", "é".repeat(80));
    a.goals.recent = vec![(Pt::new(1 << 29, 1 << 29), "é".repeat(20)); crate::goals::LATELY];
    let app = crate::phone::PhoneApp { app: 1, on: true, name: "é".repeat(20) };
    a.trust_phone(crate::phone::Known { bond: crate::iphone::Pretend::bond(), apps: vec![app; crate::phone::MOST_APPS] });
    // What sealing adds: a nonce and a tag.
    let phone = vec![0; a.config().phone.unwrap().encode().len() + 12 + 16];
    let n = a.config().encode_sealed(crate::net::Sealed { network: &[0; 32 + 64 + 2 + 12 + 16], phone: &phone }).len();
    assert!(n > 2 * small && n <= crate::net::CONFIG_ROOM - 16, "{small} {n}");
}

#[test]
fn a_sensor_arriving_in_the_field_picker_cannot_replace_the_map() {
    let mut a = riding();
    let page = a.at;
    let field = a.page().cells.find(Figure::RouteGraph).unwrap();
    let map = a.page().cells.find(Figure::Map).unwrap();
    a.open_page(Page::PickFigure(page, field, None));
    assert!(a.setup.profile_mut().show(&[Figure::Heart]));
    assert!(a.setup.profile_mut().show(&[Figure::Power]));
    a.arrange(Act::Put(page, field, Figure::Sunset), 1000);
    assert_eq!(a.page().cells.find(Figure::Sunset), Some(field));
    assert_eq!(a.page().cells.find(Figure::Map), Some(map));
    a.arrange(Act::Put(page, map, Figure::Grade), 2000);
    a.check().unwrap();
}

#[test]
fn many_changes_are_written_once() {
    let mut a = riding();
    requests(&mut a);
    let saves = |a: &mut App| requests(a).iter().filter(|r| matches!(r, Request::Save(_))).count();
    for i in 0..8 {
        a.open_page(Page::Settings);
        a.set_opt(Opt::AutoLap, i % 3);
        a.back(true);
        (0..10).for_each(|k| a.tick(10_000 + i as u32 * 1000 + k * 100));
    }
    assert_eq!(saves(&mut a), 0);
    (0..40).for_each(|k| a.tick(18_000 + k * 100));
    assert_eq!(saves(&mut a), 1);
    // Nothing is lost when it is switched off before that.
    a.open_page(Page::Settings);
    a.set_opt(Opt::AutoLap, 3);
    a.back(true);
    a.switch_off(23_000);
    assert_eq!(saves(&mut a), 1);
}

#[test]
fn developer_options_follow_the_build() {
    let mut a = app();
    let enabled = crate::dev::ENABLED;
    assert_eq!(a.rows(&Page::Settings).iter().any(|r| r.label == "Developer"), enabled);
    assert_eq!(!a.rows(&Page::Developer).is_empty(), enabled);
    a.open_page(Page::Developer);
    assert_eq!(a.pages.last().is_some_and(|p| matches!(p.page, Page::Developer)), enabled);
    for setting in [Setting::Demo, Setting::Details, Setting::FrameRate, Setting::NonStop] {
        a.set(setting, true);
        assert_eq!(a.settings.on(setting), enabled);
    }
}

#[test]
fn profiles_have_their_own_pages_and_switches() {
    let mut a = riding();
    assert!(!a.settings.on(Setting::Paved));
    a.open_page(Page::Profiles);
    choose(&mut a, "Commute", 0);
    assert!(a.settings.on(Setting::Paved) && !a.settings.on(Setting::Food) && a.settings.on(Setting::Water) && a.shown_pages().len() == 2);
    a.set(Setting::Bends, false);
    choose(&mut a, "Road", 1000);
    assert!(!a.settings.on(Setting::Paved) && a.settings.on(Setting::Bends));
    choose(&mut a, "Commute", 2000);
    assert!(!a.settings.on(Setting::Bends));
    // A copy, renamed, and away again.
    choose(&mut a, "Add profile", 3000);
    choose(&mut a, "Copy Commute", 5000);
    assert_eq!((a.setup.profiles.len(), a.setup.profile().name.as_str()), (4, "Commute 2"));
    choose(&mut a, "Name", 8000);
    tap(&mut a, 12, 150, 9000); // q
    tap(&mut a, 200, 297, 9500); // Save
    assert_eq!(a.setup.profile().name, "Commute 2q");
    choose(&mut a, "Delete profile", 12_000);
    choose(&mut a, "Delete profile", 15_000);
    assert!(a.setup.profiles.len() == 3 && a.setup.used == 2);
    // All of it is there after a restart.
    a.back(true);
    let r = later(&mut a);
    let Some(Request::Save(c)) = r.iter().rev().find(|r| matches!(r, Request::Save(_))) else { panic!() };
    let mut b = App::new(vec![], None);
    b.restore(*c.clone());
    assert!(b.setup.profile().name == "Commute" && !b.settings.on(Setting::Bends) && b.settings.on(Setting::Paved));
    // Off to the file and back, on another unit.
    let mut d = riding();
    d.set_setup(Setup::from_file(&b.setup_file()).unwrap());
    assert_eq!(d.setup, b.setup);
}

#[test]
fn a_page_is_arranged_by_touch_and_by_buttons() {
    let mut a = riding();
    a.open_page(Page::Menu);
    choose(&mut a, "Settings", 0);
    choose(&mut a, "Pages", 0);
    let n = a.setup.profile().pages.len();
    choose(&mut a, "Add page", 1000);
    choose(&mut a, "Figures", 5000);
    assert_eq!((a.setup.profile().pages.len(), a.arranging()), (n + 1, Some(n)));
    // Speed is across the top, distance and time below it. One carried onto another: they change places.
    let shows = |a: &App, i: usize| a.setup.profile().pages[n].cells.all()[i].shows;
    let count = |a: &App| a.setup.profile().pages[n].cells.len();
    let was = page_idea(0).cells.figures();
    swipe(&mut a, (120, 60), (60, 150), 10_000);
    assert_eq!((shows(&a, 0), shows(&a, 1), count(&a)), (was[1], was[0], 5));
    // Chosen, and tapped again: something else in its place.
    tap(&mut a, 120, 60, 12_000);
    tap(&mut a, 120, 60, 13_000);
    choose(&mut a, "Graphs", 14_000);
    choose(&mut a, "Graph: route ahead", 15_000);
    assert_eq!((shows(&a, 0), a.arranging()), (Figure::RouteGraph, Some(n)));
    // The line below it follows the finger, a step at a time.
    swipe(&mut a, (120, EDIT.0 + EDIT.1 / 3), (120, EDIT.0 + EDIT.1 / 2 + 4), 16_000);
    let c = a.setup.profile().pages[n].cells.clone();
    assert_eq!((c.all()[0].h, c.all()[1].y, c.all()[1].h), (3, 3, 1));
    // Cut in two, and one of them away again.
    tap(&mut a, 120, 60, 17_000);
    tap(&mut a, 40, 296, 18_000);
    assert_eq!((count(&a), a.pages.last().unwrap().selected), (6, Some(1)));
    tap(&mut a, 120, 296, 19_000);
    assert_eq!((count(&a), a.pages.last().unwrap().selected), (5, None));
    assert_eq!(a.setup.profile().pages[n].cells, c);
    a.on_button(Button::Left, Press::Click, 21_000);
    a.on_button(Button::Left, Press::Click, 21_100);
    assert_eq!(a.pages.last().unwrap().selected, Some(1));
    a.on_button(Button::Right, Press::Click, 21_200);
    assert!(matches!(a.pages.last().unwrap().page, Page::PickFigure(_, 1, None)));
    a.on_button(Button::Power, Press::Click, 21_300);
    tap(&mut a, 204, 296, 22_000);
    assert_eq!(a.arranging(), None);
    // Off, moved and taken away; the last map stays.
    choose(&mut a, "Show this page", 23_000);
    assert!(!a.shown_pages().contains(&n));
    choose(&mut a, "Move up", 26_000);
    assert!(!a.setup.profile().pages[n - 1].on);
    choose(&mut a, "Remove page", 29_000);
    assert_eq!(a.setup.profile().pages.len(), n);
    a.back(true);
    // Nor can the last map be taken off its page.
    a.open_page(Page::Arrange(0));
    for i in 1..a.setup.profile().pages.len() {
        a.setup.profile_mut().pages[i].on = false;
    }
    tap(&mut a, 120, 140, 35_000);
    tap(&mut a, 120, 296, 35_500);
    assert!(on_map(&a));
    tap(&mut a, 120, 140, 36_000);
    assert!(matches!(a.pages.last().unwrap().page, Page::PickFigure(..)));
    let i = a.pages[0].selected.unwrap();
    assert!(a.rows(&Page::PickFigure(0, i, None)).iter().all(|r| matches!(r.act, Act::None | Act::Open(Page::Layout(..)))));
    assert!(a.rows(&Page::Layout(0, i)).iter().any(|r| r.label == "Remove field" && matches!(r.kind, crate::pages::Kind::Button(false))));
    a.back(true);
    a.open_page(Page::DataPage(0));
    choose(&mut a, "Remove page", 40_000);
    choose(&mut a, "Show this page", 41_000);
    assert!(a.setup.profile().pages.len() == n && a.shown_pages().contains(&0));
}

/// The page in the editor: where it begins, and how tall it is.
const EDIT: (i32, i32) = (26, 246);

#[test]
fn a_strap_is_found_added_shown_and_kept() {
    use crate::sensors::{SensorEvent, HEART, HEART_DATA};
    let mut a = free();
    let addr = [1, 2, 3, 4, 5, 6];
    a.wifi = Wifi::Online("Home".into());
    a.open_page(Page::Sensors);
    choose(&mut a, "Pair sensor", 1000);
    assert_eq!(requests(&mut a), [Request::WifiOff], "only one of the radios is on at a time");
    a.tick(1200);
    assert!(a.wanted_sensors().search);
    a.on_sensor(SensorEvent::Found { addr, kind: 1, gives: HEART, name: "Strap".into(), rssi: -50 }, 2000);
    choose(&mut a, "Strap", 3000);
    let r = requests(&mut a);
    assert!(matches!(&r[..], [Request::Save(c)] if c.sensors.len() == 1), "{r:?}");
    assert_eq!(a.wanted_sensors().connect, [(addr, 1)]);
    a.on_sensor(SensorEvent::Up(addr), 4000);
    a.on_sensor(SensorEvent::Data(addr, HEART_DATA, vec![0, 131]), 4500);
    a.tick(4600);
    a.back(true);
    assert_eq!(a.ride.body.heart, Some(131));
    assert_eq!(a.values(&[Figure::Heart])[0].1 .0, "131");
    ride_on(&mut a, 5, 4, 5.0);
    a.on_sensor(SensorEvent::Data(addr, HEART_DATA, vec![0, 141]), 9000);
    ride_on(&mut a, 9, 4, 5.0);
    assert!(a.ride.effort.heart().is_some_and(|(mean, most)| (131..141).contains(&mean) && most == 141));
    // Wi-Fi would silence it: on a ride that is recorded, the unit asks first.
    assert_eq!(a.ride.stage, Stage::Going);
    requests(&mut a);
    a.toggle(Setting::WebPage);
    a.check().unwrap();
    assert_eq!(a.alert.take().and_then(|x| x.ask), Some(Ask::Web));
    assert!(a.wifi == Wifi::Off && !a.web_page_on());
    assert!(!requests(&mut a).iter().any(|r| matches!(r, Request::Scan | Request::WebPage(_))));
    a.wifi_switch();
    assert!(a.wifi == Wifi::Off && a.alert.as_ref().is_some_and(|x| x.ask == Some(Ask::Wifi)));
    a.answer(Ask::Wifi, 9100);
    assert!(a.wifi != Wifi::Off && !a.wanted_sensors().on() && !a.web_page_on());
    a.wifi_off();
    a.toggle(Setting::WebPage);
    a.answer(Ask::Web, 9200);
    assert!(a.wifi != Wifi::Off && a.web_page_on());
    a.wifi_off();
    a.alert = None;
    // The demo has a heart of its own, and shows nothing of this one.
    if crate::dev::ENABLED {
        a.toggle(Setting::Demo);
        a.tick(14_000);
        assert!(!a.wanted_sensors().on() && a.rows(&Page::Sensors).iter().all(|r| !r.label.contains("Strap")));
        a.toggle(Setting::Demo);
    }
    a.wifi = Wifi::Off;
    let mut b = App::new(vec![], None);
    b.restore(a.config());
    assert_eq!(b.wanted_sensors().connect, [(addr, 1)]);
    b.open_page(Page::Sensors);
    choose(&mut b, "Strap", 16_000);
    choose(&mut b, "Forget sensor", 17_000);
    assert!(!b.wanted_sensors().on());
}

#[test]
fn the_unit_switches_itself_off() {
    let mut a = free();
    a.set_opt(Opt::Sleep, 1);
    a.tick(1000);
    ride_on(&mut a, 41, 2400, 5.0);
    requests(&mut a);
    // Half an hour after the last of it, and of a touch.
    for t in 2500..3000 {
        a.tick(t * 1000);
    }
    tap(&mut a, 120, 150, 3_000_000);
    for t in 3001..4790 {
        a.tick(t * 1000);
    }
    assert!(!requests(&mut a).contains(&Request::SwitchOff));
    for t in 4790..4900 {
        a.tick(t * 1000);
    }
    assert_eq!(requests(&mut a).iter().filter(|r| **r == Request::SwitchOff).count(), 1);
}

#[test]
fn the_light_is_low_during_a_break_and_back_at_once() {
    let mut a = free();
    a.settings.set(Setting::AutoLight, false);
    a.brightness = 90;
    ride_on(&mut a, 10, 100, 5.0);
    let (mut now, full) = (112_000, 900);
    let rest = |a: &mut App, now: &mut u32, s: u32| (0..s * 5).for_each(|_| { *now += 200; a.tick(*now); });
    // A traffic light, even a long one.
    rest(&mut a, &mut now, 100);
    assert_eq!(a.backlight(), full);
    rest(&mut a, &mut now, 60);
    assert_eq!(a.backlight(), 300, "a third");
    // A finger, also on the locked glass, or a button.
    a.locked = true;
    a.on_touch(&[(120, 200)], now);
    a.on_touch(&[], now + 50);
    rest(&mut a, &mut now, 1);
    assert_eq!(a.backlight(), full);
    rest(&mut a, &mut now, 150);
    assert_eq!(a.backlight(), 300);
    a.on_button(Button::Left, Press::Click, now);
    rest(&mut a, &mut now, 1);
    assert_eq!(a.backlight(), full);
    // Pushing the bike counts as moving; the noise of a receiver that stands still does not.
    for (mps, light) in [(1.0, full), (0.2, 300)] {
        for s in 0..200 {
            now += 1000;
            a.on_fix(Fix { pos: a.pos, speed_mps: mps, time_s: Some(40_000 + s), ..a.fix }, now);
            a.tick(now);
        }
        assert_eq!(a.backlight(), light, "at {mps} m/s");
    }
    // It never becomes brighter by this, nor too dark to read.
    for (set, low) in [(5, 50), (10, 80), (30, 100)] {
        a.brightness = set;
        assert_eq!(a.backlight(), low);
    }
    // On the charger it stays as it is.
    a.brightness = 90;
    a.on_battery(50, true);
    rest(&mut a, &mut now, 1);
    assert_eq!(a.backlight(), full);
}

#[test]
fn on_a_trainer_the_unit_stays_on_and_bright() {
    let mut a = free();
    a.settings.set(Setting::AutoLight, false);
    a.brightness = 90;
    a.set_opt(Opt::Sleep, 1);
    let mut pretend = crate::sensors::Pretend::default();
    for (addr, gives, name) in crate::sensors::Pretend::ALL.into_iter().take(3) {
        a.trust(crate::sensors::Sensor { addr, kind: 1, gives, wheel_mm: 0, name: name.into() });
    }
    // Three quarters of an hour without a satellite, but the cranks turn.
    for s in 1..2700 {
        for e in pretend.step(&a.wanted_sensors(), 8.0) {
            a.on_sensor(e, s * 1000);
        }
        a.tick(s * 1000);
        assert!(s < 200 || a.backlight() == 900, "after {s} s");
    }
    assert!(!requests(&mut a).contains(&Request::SwitchOff));
}

#[test]
fn the_numbers_for_the_zones_are_typed_by_touch_and_by_buttons() {
    use crate::training::Number::{Heart, Power};
    let mut a = riding();
    a.open_page(Page::Menu);
    choose(&mut a, "Settings", 0);
    choose(&mut a, "Preferences", 1000);
    choose(&mut a, "Highest heart rate", 2000);
    // Nothing is set, and nothing asks for it.
    assert!(a.setup.numbers == Default::default() && a.place_of("Turn off").is_none());
    choose(&mut a, "Enter number", 5000);
    // 1, 8, and too early to save it; then 7.
    for (i, (x, y)) in [(40, 160), (120, 252), (200, 297)].into_iter().enumerate() {
        tap(&mut a, x, y, 6000 + i as u32 * 300);
    }
    assert!(matches!(a.pages.last().unwrap().page, Page::Enter(Heart, _)) && a.setup.numbers.get(Heart).is_none());
    tap(&mut a, 40, 252, 7000);
    tap(&mut a, 200, 297, 7300);
    assert!(matches!(a.pages.last().unwrap().page, Page::Number(Heart)));
    assert_eq!(a.setup.numbers.get(Heart), Some(187));
    assert!(a.rows(&Page::Number(Heart)).iter().any(|r| r.label == "3 Moderate" && r.value == "131 to 149 bpm"));
    // The other one with the buttons alone: left goes on, right selects.
    a.back(false);
    choose(&mut a, "Threshold power", 9000);
    a.open_page(Page::Enter(Power, Box::new(crate::keyboard::Keyboard::number("", Power))));
    a.locked = true;
    // The row and then the key: 2, 4, 5 and Save.
    let (l, r) = (Button::Left, Button::Right);
    for (i, b) in [l, r, l, r, l, r, r, r, l, r, l, l, r, l, l, r].into_iter().enumerate() {
        a.on_button(b, Press::Click, 20_000 + i as u32 * 300);
    }
    assert_eq!((a.setup.numbers.get(Heart), a.setup.numbers.get(Power)), (Some(187), Some(245)));
    // They go into the setup file, and one can be without them again.
    assert_eq!(Setup::from_file(&a.setup_file()).unwrap().numbers, a.setup.numbers);
    a.locked = false;
    choose(&mut a, "Turn off", 30_000);
    assert_eq!((a.setup.numbers.get(Heart), a.setup.numbers.get(Power)), (Some(187), None));
}

#[test]
fn ridden_roads_are_made_ride_by_ride_while_they_are_switched_on() {
    let mut a = app();
    a.on_net(NetEvent::Storage(Some(stored())), 0);
    assert!(!requests(&mut a).contains(&Request::Ridden), "off at first");
    a.toggle(Setting::Ridden);
    assert_eq!(requests(&mut a).into_iter().filter(|r| *r == Request::Ridden).count(), 1);
    // The storage is looked at again before the answer comes: once is enough.
    a.on_net(NetEvent::Storage(Some(stored())), 100);
    assert_eq!(requests(&mut a), []);
    a.on_net(NetEvent::Ridden { left: 2, new: true }, 200);
    assert_eq!(requests(&mut a), [Request::OpenRidden, Request::Ridden]);
    assert_eq!(a.message.as_ref().map(|m| &m.0[..]), Some("Reading 2 more rides"));
    a.on_net(NetEvent::Ridden { left: 1, new: false }, 300);
    assert_eq!(requests(&mut a), [Request::Ridden], "no new road");
    a.on_net(NetEvent::Ridden { left: 0, new: true }, 400);
    assert_eq!(requests(&mut a), [Request::OpenRidden]);
    // A new ride.
    a.on_net(NetEvent::Storage(Some(stored())), 500);
    assert_eq!(requests(&mut a), [Request::Ridden]);
    // Switched off meanwhile, it goes no further.
    a.toggle(Setting::Ridden);
    a.on_net(NetEvent::Ridden { left: 5, new: true }, 600);
    assert_eq!(later(&mut a).into_iter().filter(|r| matches!(r, Request::Ridden | Request::OpenRidden)).count(), 0);
}
