//! What the manual says and what the unit does: the tables and the paths of the manual are read here and tried, so that neither
//! of the two can change alone.
use crate::arrange::AREAS;
use crate::climbs::{steepness, Climb};
use crate::control::Item;
use crate::sensors::{Sensor, SensorEvent, HEART};
use crate::dev::{Setting, LAYER_SETS};
use crate::faces::RANGES;
use crate::figures::{Figure, Group};
use crate::geo::Pt;
use crate::iphone::Pretend;
use crate::net::{NetEvent, Request, Wifi};
use crate::nmea::Fix;
use crate::nrf::{Button, Press};
use crate::pages::Page;
use crate::raster::Canvas;
use crate::ride::{Ride, Stage};
use crate::setup::{key_set, page_idea, Action, Opt, KEY_SETS, PAGE_IDEAS, PROFILE_IDEAS, SLOTS};
use crate::sound::Sound;
use crate::ui::tests::{choose, requests, some_regions, stored, swipe, tile};
use crate::ui::{App, Ask};
use crate::{SCREEN_H, SCREEN_W};
use alloc::{format, string::String, vec, vec::Vec};

const MANUAL: &str = include_str!("../../../docs/MANUAL.md");

/// The text below a heading, up to the next one.
fn chapter(name: &str) -> &'static str {
    let head = format!("\n### {name}\n");
    let from = MANUAL.find(&head).unwrap_or_else(|| panic!("no chapter {name}")) + head.len();
    let rest = &MANUAL[from..];
    let end = ["\n### ", "\n## "].iter().filter_map(|h| rest.find(h)).min();
    &rest[..end.unwrap_or(rest.len())]
}
/// The cells of the tables in a text, without what stands above them.
fn rows(text: &str) -> Vec<Vec<&str>> {
    let mut v: Vec<Vec<&str>> = vec![];
    for l in text.lines().filter(|l| l.starts_with('|')) {
        if l.starts_with("| ---") {
            v.pop();
        } else {
            v.push(l.trim_matches('|').split('|').map(str::trim).collect());
        }
    }
    v
}
/// What is printed in bold.
fn bold(text: &str) -> Vec<&str> {
    text.lines().flat_map(|l| l.split("**").skip(1).step_by(2)).collect()
}
fn first(text: &str) -> Vec<&str> {
    rows(text).iter().flat_map(|r| bold(r[0])).collect()
}

/// When the presses and taps begin.
const NOW: u32 = 100_000;

/// On the way along a route, with everything there is: maps, rides, sensors, and an iPhone that plays music, if it is paired.
fn ready(paired: bool) -> App<'static> {
    let r = crate::climbs::tests::hills(&[(2000.0, 0.0), (3000.0, 6.0), (2000.0, -4.0)]);
    let (start, k) = (r.pts[0], r.pts[0].metres_per_unit());
    let mut a = App::new(vec![], Some(r));
    a.set_opt(Opt::Record, 1);
    a.on_net(NetEvent::Storage(Some(stored())), 0);
    a.on_net(NetEvent::Unfinished(None), 0);
    a.regions = some_regions();
    if paired {
        a.trust_phone(Pretend::known());
    }
    let mut phone = Pretend::default();
    for t in 0..80 {
        let pos = Some(Pt::new(start.x + (t as f32 * 6.0 / k) as i32, start.y));
        a.on_fix(Fix { pos, speed_mps: 6.0, course: Some(90.0), time_s: Some(36_000 + t), day: Some(20_600), ..Fix::default() }, t * 1000);
        for e in phone.step(&a.wanted_phone()) {
            a.on_phone(e, t * 1000);
        }
        a.tick(t * 1000);
        requests(&mut a);
    }
    a.alert = None;
    a
}

#[test]
fn every_data_field_is_in_it() {
    let mut groups = chapter("Data fields").split("\n**").skip(1);
    for g in Group::ALL {
        let (name, text) = groups.next().unwrap().split_once("**").unwrap();
        let ours: Vec<&str> = Figure::ALL.iter().filter(|f| f.group() == g).map(|f| f.name()).collect();
        assert_eq!((name, rows(text).iter().map(|r| r[0]).collect::<Vec<_>>()), (g.name(), ours));
        // Its label is the one that stands above it, or one that is explained beside it.
        for (r, f) in rows(text).iter().zip(Figure::ALL.iter().filter(|f| f.group() == g)).filter(|(r, _)| r.len() == 3) {
            for a in crate::figures::tests::states(false) {
                let Some((_, label)) = a.known(*f) else { continue };
                let named = r[1] == label || r[1].split(", ").any(|x| x == label) || bold(r[2]).contains(&label);
                // Of the directions, two stand for all.
                assert!(named || *f == Figure::Heading, "{}: {label} is not in {r:?}", f.name());
            }
        }
    }
    assert!(groups.next().is_none());
}

#[test]
fn every_button_function_is_in_it_and_works_on_every_button() {
    let sorted = |mut v: Vec<&'static str>| {
        v.sort_unstable();
        v
    };
    assert_eq!(sorted(first(chapter("Button functions"))), sorted(Action::ALL.iter().map(|a| a.name()).collect()));
    for (slot, on) in SLOTS.iter().enumerate() {
        for x in Action::ALL {
            let mut a = ready(true);
            a.setup.keys[slot] = x;
            // A page of figures; those for the map begin on the map.
            let map = matches!(x, Action::Closer | Action::Farther | Action::NorthUp | Action::WholeRoute);
            a.go_to(if map { 0 } else { 1 });
            let press = |a: &mut App, now: u32| {
                let (b, held) = [(Button::Left, false), (Button::Left, true), (Button::Right, false), (Button::Right, true), (Button::Power, false)][slot];
                a.on_button(b, if held { Press::Held } else { Press::Click }, now);
                if held {
                    a.on_button(b, Press::Released, now + 300);
                }
            };
            let was = |a: &App| (a.at, a.scale(), a.settings, a.locked, a.pages.len(), a.control, a.ride.laps.len(), a.ride.stage, a.pin, a.whole.is_some(), a.wifi != Wifi::Off);
            let before = was(&a);
            press(&mut a, NOW);
            let asked = requests(&mut a);
            let open = |a: &App, p: fn(&Page) -> bool| a.pages.last().is_some_and(|o| p(&o.page));
            let switched = |a: &App, s: Setting| a.settings.on(s) != before.2.on(s);
            let done = match x {
                Action::Nothing => was(&a) == before && asked.is_empty(),
                Action::NextPage => a.at == 2,
                Action::LastPage => a.at == 0,
                Action::Closer => a.scale() < before.1,
                Action::Farther => a.scale() > before.1,
                Action::Menu => open(&a, |p| matches!(p, Page::Menu)),
                Action::Control => a.control,
                Action::Lap => a.ride.laps.len() == 1,
                Action::Pause => a.ride.stage == Stage::Paused,
                Action::Lock => a.locked,
                Action::Night => switched(&a, Setting::Night),
                Action::NorthUp => switched(&a, Setting::NorthUp),
                Action::MapPage => a.page().has(Figure::Map),
                Action::WholeRoute => a.whole.is_some(),
                Action::Mark => a.pin.is_some() && a.pin == a.pos,
                Action::Home => a.page().has(Figure::Map) && asked.iter().any(|r| matches!(r, Request::FindWay(..))),
                Action::Wifi => a.wifi != Wifi::Off,
                Action::Finish => asked.iter().any(|r| matches!(r, Request::EndRide { keep: true, .. })),
                Action::Quiet => switched(&a, Setting::Quiet),
                Action::Music => open(&a, |p| matches!(p, Page::Music)),
                Action::PlayMusic => asked.contains(&Request::PhoneKey(crate::music::Key::Play)),
                Action::NextTrack => asked.contains(&Request::PhoneKey(crate::music::Key::Next)),
            };
            assert!(done, "{} on {on}", x.name());
            // What it switches it switches back, and a pause ends. In the control centre the other buttons have their own work.
            let power = x == Action::Control && slot == 4;
            if power || matches!(x, Action::Pause | Action::Lock | Action::Night | Action::NorthUp | Action::MapPage | Action::WholeRoute | Action::Wifi | Action::Quiet) {
                press(&mut a, NOW + 3000);
                if power {
                    // In between it fills the screen.
                    assert!(a.control && a.control_full);
                    press(&mut a, NOW + 3050);
                }
                a.tick(NOW + 3100);
                let now = was(&a);
                assert!(now.0 == before.0 && now.2 == before.2 && now.3 == before.3 && now.5 == before.5 && now.7 == before.7 && now.9 == before.9 && now.10 == before.10, "{} twice on {on}", x.name());
            }
        }
    }
}

#[test]
fn the_presets_and_profiles_are_in_it() {
    let presets = bold(chapter("Changing the buttons"));
    assert!(KEY_SETS.iter().all(|k| presets.contains(&format!("{}:", k.0).as_str())), "{presets:?}");
    assert!(key_set(0) != key_set(1) && key_set(1) != key_set(2));
    assert_eq!(first(chapter("Profiles")), PROFILE_IDEAS.map(|p| p.0));
    assert_eq!(first(chapter("Choosing what the map shows")), LAYER_SETS.map(|s| s.0));
}

#[test]
fn every_option_is_in_it_where_it_is_on_the_unit() {
    use crate::arrange::Item as Row;
    for area in AREAS.iter().filter(|a| a.name != "Map layers") {
        let ours: Vec<&str> = area
            .items
            .iter()
            .filter_map(|i| match i {
                Row::Opt(o, _) => Some(o.name()),
                Row::Switch(n, ..) => Some(*n),
                Row::Zone => Some("Time zone"),
                Row::Number(n, _) => Some(n.name()),
                Row::Head(_) | Row::Sets => None,
            })
            .collect();
        assert_eq!(first(chapter(area.name)), ours, "{}", area.name);
    }
    // Where the choices are listed, all of them are.
    for (o, name) in [(Opt::AutoPause, "Using auto-pause"), (Opt::AutoLap, "Marking laps"), (Opt::Remind, "Getting reminders to eat and drink"), (Opt::Colours, "Riding in the dark")] {
        let text = bold(chapter(name));
        let missing: Vec<_> = o.choices().iter().filter(|c| **c != "Off" && !text.contains(c)).collect();
        assert!(missing.is_empty(), "{name}: {missing:?} not in {text:?}");
    }
}

#[test]
fn every_path_in_it_leads_there() {
    let mut tried = 0;
    // Those of the iPhone itself are its own.
    for path in bold(MANUAL).into_iter().filter(|b| b.contains(" > ") && !b.contains("Bluetooth")) {
        let mut a = ready(!path.ends_with("Pair iPhone"));
        a.goals.recent = vec![(Pt::from_lat_lon(45.02, 6.0), "Somewhere".into())];
        let steps: Vec<&str> = path.split(" > ").collect();
        // On the way somewhere, that is there instead.
        if steps[0] == "Where to?" {
            a.drop_route();
        }
        let from_control = steps[0] == "Browse map";
        if from_control {
            a.act(Action::Control, NOW);
            tile(&mut a, Item::Browse, NOW + 1000);
        } else {
            a.open_page(Page::Menu);
        }
        for (i, s) in steps.iter().enumerate().skip(from_control as usize) {
            if *s == "Developer" && !crate::dev::ENABLED {
                assert!(a.place_of(s).is_none());
                break;
            }
            if a.browsing() {
                // There the left button goes from one to the next.
                let found = (0..12).any(|k| {
                    a.on_button(Button::Left, Press::Click, NOW + 40_000 + k * 500);
                    crate::buttons::CURSOR[a.cursor()].0 == *s
                });
                assert!(found, "{path}: no {s}");
                continue;
            }
            if i + 1 == steps.len() && a.place_of(s).is_some() {
                continue;
            }
            // It says so itself if there is no such row.
            choose(&mut a, s, NOW + 2000 + i as u32 * 8000);
        }
        tried += 1;
    }
    assert!(tried >= 40, "{tried}");
}

#[test]
fn the_presses_in_it_do_what_it_says() {
    // On a riding page the unit has been left alone for a while; the home screen is open where the text begins there.
    for r in rows(chapter("Using the three buttons")) {
        let mut a = ready(true);
        if r[0].contains("home screen") && r[0].contains("Start") {
            a.ride = Ride::default();
            a.ride.stage = Stage::Waiting;
            a.open_page(Page::Menu);
        }
        if r[0].contains("paused") {
            a.ride.stage = Stage::Paused;
        }
        requests(&mut a);
        let mut now = NOW;
        // What to do when it is paused already is another sentence.
        let keys = r[1].split(". ").next().unwrap();
        for k in bold(keys) {
            let b = match k {
                "left" => Button::Left,
                "right" => Button::Right,
                "power" => Button::Power,
                x => panic!("no button {x}"),
            };
            a.on_button(b, if keys.starts_with("Hold") { Press::Held } else { Press::Click }, now);
            a.on_button(b, Press::Released, now + 50);
            now += 900;
        }
        let asked = requests(&mut a);
        let done = match r[0] {
            "Start a ride from the home screen" => a.ride.stage == Stage::Going && a.pages.is_empty(),
            "Pause a ride" => a.ride.stage == Stage::Paused && a.control,
            "Go on with a paused ride" => a.ride.stage == Stage::Going && !a.control,
            "Finish and save a ride" => asked.iter().any(|r| matches!(r, Request::EndRide { keep: true, .. })),
            "Mark a lap" => a.ride.laps.len() == 1,
            "Browse the map" => matches!(a.pages.last().map(|o| &o.page), Some(Page::Browse)),
            "Open the home screen" => matches!(a.pages.last().map(|o| &o.page), Some(Page::Menu)),
            x => panic!("{x} is new: how can one see that it works?"),
        };
        assert!(done, "{r:?}");
    }
}

#[test]
fn the_brightness_and_the_heights_ahead_go_round_as_it_says() {
    // On the sun of the control centre, with the buttons.
    let text = chapter("Using the three buttons");
    assert!(text.contains("move to the bar with the sun. Every press of the right button makes the screen brighter. After 100 % it starts again at 5 %."));
    let mut a = ready(true);
    a.on_button(Button::Power, Press::Click, NOW);
    let sun = a.items().iter().position(|i| *i == Item::Brightness).unwrap();
    (0..sun as u32).for_each(|i| a.on_button(Button::Left, Press::Click, NOW + 500 * (i + 1)));
    let levels: Vec<u8> = (0..14).map(|i| {
        a.on_button(Button::Right, Press::Click, NOW + 8000 + 500 * i);
        a.brightness
    }).collect();
    let again = levels.windows(2).position(|w| w[1] <= w[0]).unwrap();
    assert_eq!((levels[again], levels[again + 1]), (100, 5), "{levels:?}");
    assert!(levels[again + 1..].windows(2).all(|w| w[1] > w[0]), "{levels:?}");
    // The strip with the heights ahead, tapped again and again.
    let row = rows(chapter("Riding pages")).into_iter().find(|r| r[1] == "Heights ahead").unwrap();
    assert_eq!(row[2], "The next 5 km of the route, and the metres to climb. Tap it to see 2 km, 10 km or all of the route.");
    let mut a = ready(true);
    a.go_to(0);
    let cells = a.page().cells.clone();
    let b = a.cell_box(&cells, &cells.all()[cells.find(Figure::RouteGraph).unwrap()]);
    let mut seen = vec![RANGES[a.range]];
    for i in 0..4 {
        crate::ui::tests::tap(&mut a, b.0 + b.2 / 2, b.1 + b.3 / 2, NOW + 2000 * i);
        seen.push(RANGES[a.range]);
    }
    // The 0 stands for all of it.
    assert_eq!(seen, [5000.0, 10_000.0, 0.0, 2000.0, 5000.0]);
}

#[test]
fn every_kind_of_page_can_be_added_as_it_says() {
    assert!(chapter("Changing the pages").contains("To add a page, select **Add page** and what it should show."));
    for (i, name) in PAGE_IDEAS.iter().enumerate() {
        let mut a = ready(true);
        let had = a.setup.profile().pages.len();
        a.open_page(Page::DataPages);
        for (k, x) in ["Add page", name].into_iter().enumerate() {
            choose(&mut a, x, NOW + 1000 * k as u32);
        }
        let pages = &a.setup.profile().pages;
        assert_eq!((pages.len(), &pages[had].cells), (had + 1, &page_idea(i).cells), "{name}");
        // It is there while riding, with a value or something useful in each field.
        a.pages.clear();
        a.go_to(had);
        assert_eq!(a.page().cells, page_idea(i).cells, "{name}");
    }
}

#[test]
fn the_places_nearby_are_those_in_it() {
    let text = chapter("Finding something nearby");
    let kinds = text.lines().find(|l| l.starts_with("2.")).unwrap();
    assert_eq!(bold(kinds), crate::search::STOPS.map(|s| s.1));
}

#[test]
fn the_messages_about_ways_are_those_in_it() {
    use crate::map::{Atlas, Class, Map};
    use crate::roads::{find, tests::{at, town}, Goal, Rider, Room, Taste, LOST, TOO_MANY};
    // A road, a piece of another one that nothing leads to, and nothing at all around the middle of the map.
    let m = town(&[(Class::Tertiary, 0, "", &[(300, 300), (7700, 300)]), (Class::Minor, 0, "", &[(2000, 3800), (2300, 3800)])]);
    let maps = Atlas::new(vec![Map::open(&m).unwrap()]);
    let (road, nowhere) = (at(500, 300), at(5000, 2400));
    let ask = |from: Pt, to: Pt, room: Room| find(&maps, Rider { at: from, course: None, taste: Taste::default() }, &Goal::To(to), room).unwrap_err();
    let far = ask(road, Pt::new(road.x, road.y - (120_000.0 / road.metres_per_unit()) as i32), || usize::MAX);
    let mut said = vec![
        ask(nowhere, road, || usize::MAX),
        ask(road, nowhere, || usize::MAX),
        ask(road, at(2100, 3800), || usize::MAX),
        ask(road, at(7000, 300), || 0),
        find(&Atlas::default(), Rider { at: road, course: None, taste: Taste::default() }, &Goal::To(nowhere), || usize::MAX).unwrap_err(),
        format!("… {}", far.split_once(" km ").unwrap().1),
    ];
    said.extend([crate::sketch::GAP, LOST, TOO_MANY].map(String::from));
    said.sort();
    let mut all = first(chapter("No way is found"));
    all.sort_unstable();
    assert_eq!(all, said);
}

#[test]
fn the_symbols_of_the_status_bar_are_those_in_it() {
    // What stands in the strip at the top, with its red, green and blue parts.
    let strip = |a: &mut App, now: u32| -> Vec<(i32, i32, i32)> {
        let mut px = vec![0u16; SCREEN_W * SCREEN_H];
        a.draw(&mut Canvas::new(&mut px, SCREEN_W, SCREEN_H), now);
        px[..SCREEN_W * 19].iter().map(|c| ((c >> 11) as i32 * 255 / 31, (c >> 5 & 63) as i32 * 255 / 63, (c & 31) as i32 * 255 / 31)).collect()
    };
    let word = |a: &App| a.instead_of_the_time().unwrap_or_default();
    // A heart rate strap that connects, or drops out.
    let heart = |a: &mut App, up: bool| {
        let addr = [1; 6];
        a.sensors.known = vec![Sensor { addr, kind: 0, gives: HEART, wheel_mm: 0, name: "Strap".into() }];
        a.sensors.on(if up { SensorEvent::Up(addr) } else { SensorEvent::Down(addr) }, NOW);
        a.step_sensors(NOW);
    };
    for r in rows(chapter("Symbols in the status bar")) {
        // On the way, with the ride being recorded by hand; what the symbol stands for is the only difference.
        let (mut off, mut on) = (ready(true), ready(true));
        for a in [&mut off, &mut on] {
            a.battery = Some((80, false));
            if r[0].ends_with("clock") || r[0].starts_with("**P") {
                a.set_opt(Opt::Record, 0);
            }
        }
        let (mut now, name) = (NOW, r[0].replace("**", ""));
        let mut seen = String::new();
        match name.as_str() {
            "Red dot beside the clock" => off.ride.stage = Stage::Waiting,
            "Two amber bars beside the clock" => on.ride.standing = true,
            "AUTO-PAUSE" => {
                (off.ride.standing, on.ride.standing, on.control) = (true, true, true);
                seen = word(&on);
            }
            "PAUSED" => {
                on.ride.stage = Stage::Paused;
                seen = word(&on);
            }
            "Map 43%" => {
                on.progress = Some((43, 100, 0));
                seen = word(&on);
            }
            "PREVIEW" => {
                on.start_preview();
                seen = word(&on);
            }
            // The position is a second old, a minute, or there is none.
            "Black arrow" => {
                now = 80_000;
                off.pos = None;
            }
            "Amber arrow" => {
                now = 80_000;
                on.fix_at = Some(10_000);
            }
            "Dim arrow" => {
                now = 80_000;
                on.pos = None;
            }
            "Heart with a number" => heart(&mut on, true),
            "Red heart" => {
                heart(&mut off, true);
                heart(&mut on, true);
                heart(&mut on, false);
            }
            "Lock" => on.locked = true,
            "Circle with a bar" => on.settings.set(Setting::Quiet, true),
            "Waves" => on.wifi = Wifi::Online("192.168.1.50".into()),
            "Red battery" => (off.battery, on.battery) = (Some((21, false)), Some((20, false))),
            "Green battery" => on.battery = Some((80, true)),
            x => panic!("{x} is new: when is it shown?"),
        }
        assert_eq!(seen, if name.chars().nth(1).is_some_and(char::is_uppercase) || name.contains('%') { name.as_str() } else { "" });
        let (off, on) = (strip(&mut off, now), strip(&mut on, now));
        let new: Vec<_> = on.iter().zip(&off).filter(|(a, b)| a != b).map(|p| *p.0).collect();
        let some = |f: fn(&(i32, i32, i32)) -> bool| new.iter().filter(|c| f(c)).count() > 3;
        let right = match name.split(' ').next().unwrap() {
            "Red" => some(|c| c.0 > 150 && c.1 < 100 && c.2 < 100),
            "Two" | "Amber" => some(|c| c.0 > 120 && (60..220).contains(&c.1) && c.0 > c.1 + 40 && c.2 < 90),
            "Green" => some(|c| c.1 > c.0 + 40 && c.1 > c.2 + 20),
            "Black" => some(|c| c.0 < 70 && c.1 < 70 && c.2 < 70),
            "Dim" => some(|c| (90..230).contains(&c.0) && (c.0 - c.1).abs() < 40 && (c.1 - c.2).abs() < 40),
            _ => new.len() > 10,
        };
        assert!(right, "{name}: {} new, {:?}", new.len(), new.iter().take(12).collect::<Vec<_>>());
    }
}

#[test]
fn the_tones_are_those_in_it() {
    // A click, single tones, and those that beep two and three times by themselves.
    let beeps = |s: Sound| s.tones().iter().map(|t| match t { 5 | 15 => 3, 11 | 12 => 2, _ => 1 }).sum::<usize>();
    let text = rows(chapter("Tones"));
    let mut left: Vec<Sound> = Sound::ALL.into();
    for (what, sounds, words, n) in [
        ("You pause or go on", &[Sound::Tap][..], "A click", 1),
        ("A lap, a reminder, a question or a message", &[Sound::Note], "One quiet tone", 1),
        ("A turn is near", &[Sound::Turn], "One tone", 1),
        ("Turn now", &[Sound::TurnNow], "The same tone twice", 2),
        ("A sharp bend ahead", &[Sound::Bend], "Two quick beeps", 2),
        ("Too fast for the bend", &[Sound::BendNow], "Three quick beeps", 3),
        ("Off the route, or in the wrong direction", &[Sound::Lost], "One tone of its own", 1),
        ("A vehicle behind you (radar)", &[Sound::Car], "Two beeps", 2),
        ("A fast vehicle behind you (radar)", &[Sound::CarFast], "Three beeps", 3),
        (
            "The position is found, a way is found, the ride begins, the ride is saved, you have arrived, a call, turning off",
            &[Sound::Fix, Sound::Found, Sound::Go, Sound::Done, Sound::Arrived, Sound::Ring, Sound::Off],
            "Each has its own tone",
            1,
        ),
    ] {
        assert!(text.contains(&vec![what, words]), "{what}");
        for s in sounds {
            assert_eq!(beeps(*s), n, "{}", s.name());
            assert!(left.contains(s));
            left.retain(|l| l != s);
        }
    }
    assert!(left.is_empty() && Sound::TurnNow.tones() == [Sound::Turn.tones()[0]; 2]);
}

#[test]
fn the_zones_are_those_in_it() {
    use crate::training::Number;
    let mut all = rows(chapter("Setting your zones")).into_iter();
    for n in Number::ALL {
        for (i, name) in n.zones().iter().enumerate() {
            let r = all.next().unwrap();
            assert_eq!(r[0], format!("{} {name}", i + 1));
            // Just inside and just outside, in thousandths of the number.
            let edge = r[1].chars().filter(char::is_ascii_digit).collect::<String>().parse::<u16>().unwrap() * 10;
            let (inside, outside) = match r[1].split(' ').next().unwrap() {
                "Below" => (edge - 1, edge),
                "From" => (edge, edge - 1),
                "Up" => (edge, edge + 1),
                "Above" => (edge + 1, edge),
                other => panic!("{other}"),
            };
            assert_eq!((n.zone(1000, inside).0, n.zone(1000, outside).0 == i), (i, false), "{r:?}");
        }
    }
    assert!(all.next().is_none());
}

#[test]
fn the_categories_and_colours_of_climbs_are_those_in_it() {
    let number = |s: &str| s.chars().filter(|c| c.is_ascii_digit() || *c == '.').collect::<String>().parse::<f32>().unwrap();
    let of = |metres: f32, percent: f32| Climb { from: 0.0, to: metres, foot: 0.0, top: metres * percent / 100.0 }.category();
    let mut steps = vec![];
    let mut categories = 0;
    for r in rows(chapter("Climb categories")) {
        if let [category, least, example] = r[..] {
            // Ten kilometres long, just steep enough and just not.
            let percent = number(least) / 10_000.0;
            assert_eq!(of(10_000.0, percent + 0.001), category);
            assert_ne!(of(10_000.0, percent - 0.001), category);
            let (long, steep) = example.split_once(" at ").unwrap();
            assert_eq!(of(number(long) * 1000.0, number(steep)), category, "{example}");
            categories += 1;
        } else {
            steps.push(r[0]);
        }
    }
    assert_eq!((categories, steps.len()), (5, 6));
    for (i, s) in steps.iter().enumerate() {
        let from = if s.starts_with("Below") { -5.0 } else { number(s.split(" to ").next().unwrap()) };
        assert_eq!((steepness(from), steepness(from - 0.1)), (i as u8, (i as u8).saturating_sub(1)), "{s}");
    }
}

#[test]
fn the_numbers_in_it_are_those_of_the_unit() {
    let text: Vec<String> = rows(chapter("Specifications")).iter().map(|r| r.join(": ")).collect();
    for line in [
        format!("Screen: {} × {} pixels, touch", crate::SCREEN_W, crate::SCREEN_H),
        format!("Profiles: {}, with up to {} pages each and {} fields on a page", crate::setup::MAX_PROFILES, crate::setup::MAX_PAGES, crate::cells::MAX_CELLS),
        format!("Sensors: {} remembered, {} at a time over Bluetooth", crate::sensors::MAX_SENSORS, crate::sensors::MAX_LINKS),
        format!("Longest way to a place: {} km in a straight line", crate::roads::FARTHEST_KM),
        format!("Needed to save a ride: {} metres", crate::record::MIN_SAVE_M),
    ] {
        assert!(text.contains(&line), "{line}: {text:?}");
    }
    assert!(crate::goals::LATELY == 6 && MANUAL.contains("The last six places are under"));
}

/// Somebody on their way, with a position every second.
struct Rider {
    a: App<'static>,
    now: u32,
    /// Where they go: east and south.
    way: (f32, f32),
    asked: Vec<Request>,
}
impl Rider {
    fn new(a: App<'static>) -> Self {
        Rider { a, now: NOW, way: (1.0, 0.0), asked: vec![] }
    }
    /// Rides on, so many metres a second, until this is so. After how many seconds?
    fn until(&mut self, mps: f32, so: impl Fn(&Self) -> bool) -> f32 {
        let from = self.now;
        while self.now - from < 4_000_000 {
            if self.now.is_multiple_of(1000) {
                let p = self.a.pos.unwrap_or(Pt::from_lat_lon(45.0, 6.0));
                let go = |by: f32| (by * mps / p.metres_per_unit()) as i32;
                let pos = Some(Pt::new(p.x + go(self.way.0), p.y + go(self.way.1)));
                let course = (mps > 0.0).then(|| self.way.1.atan2(self.way.0).to_degrees() + 90.0);
                self.a.on_fix(Fix { pos, speed_mps: mps, course, time_s: Some(36_000 + self.now / 1000), day: Some(20_600), ..Fix::default() }, self.now);
            }
            self.a.tick(self.now);
            self.asked.extend(requests(&mut self.a));
            if so(self) {
                return (self.now - from) as f32 / 1000.0;
            }
            self.now += 200;
        }
        f32::INFINITY
    }
    fn asks(&self, x: Ask) -> bool {
        self.a.alert.as_ref().is_some_and(|a| a.ask == Some(x))
    }
}
/// The manual says so, and it is so: a time or a length, give or take a little.
fn says(sentence: &str, want: f32, about: f32, is: f32) {
    assert!(MANUAL.contains(sentence), "the manual does not say: {sentence}");
    assert!((is - want).abs() <= about, "{sentence} It is {is}.");
}

#[test]
fn the_times_in_it_are_those_of_the_unit() {
    let waiting = || {
        let mut a = ready(false);
        a.ride = Ride::default();
        a.ride.stage = Stage::Waiting;
        a.set_opt(Opt::Record, 0);
        Rider::new(a)
    };
    for speed in [0.0, 6.0] {
        let mut r = Rider::new(ready(false));
        r.a.open_control(NOW);
        says("It also closes by itself after 20 seconds.", 20.0, 1.0, r.until(speed, |r| !r.a.control));
        assert!(r.a.ride.stage == Stage::Going);
    }

    let mut r = Rider::new(ready(false));
    r.a.go_to(0);
    r.a.act(Action::Closer, NOW);
    let scale = r.a.scale();
    says("After you zoom, your zoom stays for one minute.", 60.0, 5.0, r.until(6.0, |r| (r.a.scale() / scale - 1.0).abs() > 0.01));
    let back = "After you move the map, it returns to you by itself after 15 seconds. While you stand still, it stays where it is.";
    swipe(&mut r.a, (120, 120), (60, 160), r.now);
    assert!(r.a.look.is_some());
    says(back, 15.0, 2.0, r.until(6.0, |r| r.a.look.is_none()));
    swipe(&mut r.a, (120, 120), (60, 160), r.now);
    let from = r.now;
    assert!(r.until(0.0, |r| r.a.look.is_none() || r.now > from + 100_000) > 99.0);
    assert!(r.until(6.0, |r| r.a.look.is_none()) < 3.0, "whoever rides off has seen enough");

    let mut r = Rider::new(ready(false));
    r.a.act(Action::Lap, NOW);
    assert!(r.a.alert.is_some());
    says("After each lap, its time, distance and average speed appear for six seconds", 6.0, 1.0, r.until(6.0, |r| r.a.alert.is_none()));

    let mut r = waiting();
    says("If you forget to start, the unit asks you once, after about a minute of riding: **Start ride?**", 60.0, 5.0, r.until(6.0, |r| r.asks(Ask::StartRide)));
    r.a.alert = None;
    assert!(r.until(6.0, |r| r.asks(Ask::StartRide) || r.now > NOW + 400_000) > 300.0, "once");
    let mut r = Rider::new(ready(false));
    r.a.act(Action::Pause, NOW);
    says("If you ride on without ending your own pause, the unit asks once after 20 seconds: **Resume?**", 20.0, 3.0, r.until(6.0, |r| r.asks(Ask::GoOn)));
    r.a.alert = None;
    assert!(r.until(6.0, |r| r.asks(Ask::GoOn) || r.now > NOW + 400_000) > 300.0, "once");

    let mut r = Rider::new(ready(false));
    r.way = (0.0, 1.0);
    r.until(6.0, |r| r.a.status().is_some_and(|s| s.state == crate::nav::State::Off));
    says("If you ride on, the unit looks for a new way after eight seconds", 8.0, 2.0, r.until(6.0, |r| r.asked.iter().any(|x| matches!(x, Request::FindWay(..)))));

    let mut r = Rider::new(ready(false));
    r.a.peek = Some((0, 0.0, NOW));
    says("Yours is back after 15 seconds.", 15.0, 1.0, r.until(6.0, |r| r.a.peek.is_none()));

    let wifi = "It turns Wi-Fi off after three minutes without use, or after one minute if you have paired Bluetooth devices.";
    for (paired, want) in [(false, 180.0), (true, 60.0)] {
        let mut r = Rider::new(ready(paired));
        r.a.act(Action::Wifi, NOW);
        r.a.on_net(NetEvent::Online { name: "Home".into() }, NOW);
        says(wifi, want, 5.0, r.until(6.0, |r| r.a.wifi == Wifi::Off));
    }
    let mut r = Rider::new(ready(false));
    r.a.open_page(Page::Sensors);
    choose(&mut r.a, "Pair sensor", NOW);
    says("The unit searches for one minute.", 60.0, 2.0, r.until(0.0, |r| !r.a.sensors.searching()));

    for (choice, minutes) in [(1, 30.0), (2, 60.0)] {
        for charging in [false, true] {
            let mut r = Rider::new(ready(false));
            r.a.set_opt(Opt::Sleep, choice);
            r.a.on_battery(80, charging);
            let off = r.until(0.0, |r| r.asked.contains(&Request::SwitchOff) || charging && r.now > NOW + 3_990_000);
            says("Turns the unit off after 30 minutes or one hour without use. It stays on while charging, and while you pedal on a trainer.", if charging { 66.5 } else { minutes }, 0.6, off / 60.0);
        }
    }
}

#[test]
fn the_limits_of_a_ride_are_those_in_it() {
    let on = |a: App<'static>, choose: &dyn Fn(&mut App)| {
        let mut r = Rider::new(a);
        choose(&mut r.a);
        r
    };
    // Reminders come after so much time in motion. A break in between does not count.
    for (choice, minutes) in Opt::Remind.choices().iter().enumerate().skip(1) {
        let minutes: f32 = minutes.trim_matches(|c: char| !c.is_ascii_digit()).parse().unwrap();
        let mut r = on(crate::ui::tests::free(), &|a| a.set_opt(Opt::Remind, choice as u8));
        let fuel = |r: &Rider| r.a.alert.as_ref().is_some_and(|a| a.title == "Time to refuel");
        r.until(6.0, |r| r.a.ride.moving_ms >= 300_000);
        assert!(r.until(0.0, |r| fuel(r) || r.now > NOW + 2_000_000) > 1000.0);
        r.until(6.0, fuel);
        assert!((r.a.ride.moving_ms as f32 / 60_000.0 - minutes).abs() < 0.1, "{minutes}: {}", r.a.ride.moving_ms);
        r.a.alert = None;
        r.until(6.0, fuel);
        assert!((r.a.ride.moving_ms as f32 / 60_000.0 - 2.0 * minutes).abs() < 0.1, "{minutes} once more: {}", r.a.ride.moving_ms);
    }
    for (choice, km) in Opt::AutoLap.choices().iter().enumerate().skip(1).take(3) {
        let km: f32 = if *km == "Every km" { 1.0 } else { km.trim_matches(|c: char| !c.is_ascii_digit()).parse().unwrap() };
        let mut r = on(crate::ui::tests::free(), &|a| a.set_opt(Opt::AutoLap, choice as u8));
        r.until(6.0, |r| r.a.ride.laps.len() == 2);
        assert!(r.a.ride.laps.iter().all(|l| (l.metres - km * 1000.0).abs() < 10.0), "{km}: {:?}", r.a.ride.laps);
    }
    // Ten metres are a lap, and fifty a ride.
    for (metres, lap, ride) in [(9.9, false, false), (10.1, true, false), (49.9, true, false), (50.1, true, true)] {
        let mut a = ready(false);
        a.ride.metres = metres;
        a.act(Action::Lap, NOW);
        assert_eq!(a.ride.laps.len(), lap as usize, "{metres}");
        a.act(Action::Finish, NOW);
        assert_eq!(a.alert.as_ref().unwrap().line != "Ride too short to save", ride, "{metres}");
    }
    says("The lap needs at least 10 metres.", 0.0, 0.0, 0.0);
    says("It must be at least 50 metres long.", crate::record::MIN_SAVE_M, 0.0, 50.0);
    // Standing still stops the time, and riding off starts it again.
    let mut r = Rider::new(ready(false));
    r.until(0.0, |r| r.a.ride.standing);
    let (stood, ms) = (r.now, r.a.ride.moving_ms);
    r.until(0.0, |r| r.now > stood + 60_000);
    assert_eq!(r.a.ride.moving_ms, ms);
    says("The ride goes on by itself one or two seconds after you ride off.", 1.0, 1.0, r.until(4.0, |r| r.a.ride.moving_ms > ms));
    // Another ride begins after six hours, if rides begin by themselves.
    for (by_hand, seconds, rides) in [(false, 6 * 3600 - 30, 1), (false, 6 * 3600 + 30, 2), (true, 6 * 3600 + 30, 1), (true, 30 * 3600, 1)] {
        let mut r = Rider::new(ready(false));
        if by_hand {
            r.a.set_opt(Opt::Record, 0);
            assert_eq!(r.a.ride.stage, Stage::Going);
        }
        r.until(6.0, |r| r.now > NOW + 30_000);
        r.now += seconds * 1000;
        r.until(6.0, |r| r.now > NOW + seconds * 1000 + 90_000);
        let ended = r.asked.iter().filter(|x| matches!(x, Request::EndRide { keep: true, .. })).count();
        assert_eq!(ended + 1, rides, "after {seconds} s, by hand {by_hand}");
    }
    assert!(MANUAL.contains("a new one begins after a break of more than six hours"));
}

/// How the unit keeps to these is tried where it does.
#[test]
fn its_other_numbers_are_those_of_the_unit() {
    use crate::{arrive, behind, charge, climbs, consent, nav, pages, phone, record, ride, round, saved, saver, sensors};
    let seconds = |ms: u32| ms as f32 / 1000.0;
    for (sentence, want, is) in [
        ("A message appears at the bottom of the page for eight seconds.", 8.0, seconds(phone::MESSAGE_MS)),
        ("Each question waits for 45 seconds", 45.0, seconds(consent::ASK_MS)),
        ("If it is off, the charge appears for ten seconds.", 10.0, seconds(charge::SHOWN_MS)),
        ("The unit writes the ride to its storage every five seconds.", 5.0, seconds(record::EVERY_MS)),
        ("The mean of the last three seconds.", 3.0, seconds(sensors::SMOOTH_MS)),
        ("The last 20 minutes.", 20.0 * 60.0, seconds(ride::SAMPLE_MS) * ride::SAMPLES as f32),
        ("About 40 metres before it is near enough. If you stop within about 80 metres,", 40.0, arrive::NEAR_M),
        ("About 40 metres before it is near enough. If you stop within about 80 metres,", 80.0, arrive::ABOUT_M),
        ("the unit waits for a minute, and then you have arrived too.", 60.0, seconds(arrive::STAYS_MS)),
        ("To end it, ride away or rest there for three minutes.", 180.0, seconds(arrive::RESTS_MS)),
        ("As long as you ride along it, up to about 50 metres away, the unit takes it for your road.", 50.0, nav::BESIDE_M),
        ("or just ride along the loop for 400 metres.", 400.0, nav::JUST_BEGUN_M),
        ("The two ends of a ride you recorded may be up to 150 metres apart.", 150.0, round::GAP_M),
        ("The unit looks for a way around the next 600 metres of the route.", 600.0, pages::CLOSED_M),
        ("a strip at the right edge shows the 150 metres behind you.", 150.0, behind::FAR_M),
        ("You can save eight places. Each has its own name, and they are at least 30 metres apart.", 8.0, saved::MOST as f32),
        ("You can save eight places. Each has its own name, and they are at least 30 metres apart.", 30.0, saved::SAME_M),
        ("When the battery is down to 20 % on a ride, the unit offers it once.", 20.0, saver::LOW as f32),
        ("for 30 seconds when you tap it or press a button.", 30.0, seconds(saver::USED_MS)),
        ("Wi-Fi turns off ten seconds after the last download.", 10.0, seconds(crate::ui::SAVER_IDLE_MS)),
        ("When the unit is charged to 80 %, the battery saver turns itself off.", 80.0, saver::FULL as f32),
        ("A climb is at least 500 metres long and at least 3 % steep on average.", 500.0, climbs::MIN_LENGTH),
        ("A climb is at least 500 metres long and at least 3 % steep on average.", 3.0, climbs::MIN_GRADE),
    ] {
        says(sentence, want, 0.0, is);
    }
}
