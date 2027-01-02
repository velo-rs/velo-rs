//! Tests of the pages, the menus and the control centre, by touch and by buttons.
use super::*;

#[test]
fn no_figure_is_there_twice() {
    // Whatever is missing, on every page that comes with the unit and on pages full of what is not there.
    let empty = App::new(vec![], None);
    let mut b = riding();
    b.on_fix(Fix { pos: b.pos, speed_mps: 6.0, alt_m: Some(640.0), time_s: Some(50_000), ..Fix::default() }, 1000);
    for a in [empty, app(), riding(), b] {
        let mut pages: Vec<Vec<Figure>> = (0..crate::setup::PROFILE_IDEAS.len()).flat_map(|i| crate::setup::profile_idea(i).pages).map(|p| p.cells.figures()).collect();
        pages.extend(Figure::ALL.windows(6).map(|w| w.into()));
        for p in pages {
            let v = a.values(&p);
            assert_eq!(v.len(), p.len());
            for (i, x) in v.iter().enumerate() {
                assert!(!v[..i].iter().any(|y| y.0 == x.0) || p[..i].contains(&p[i]), "{p:?} -> {:?}", v.iter().map(|x| x.0).collect::<Vec<_>>());
            }
        }
    }
}

#[test]
fn the_faces_by_button_and_by_finger() {
    let mut a = riding();
    a.setup.keys = [Action::Farther, Action::Menu, Action::Closer, Action::Lock, Action::NextPage];
    a.on_button(Button::Power, Press::Click, 0);
    assert!(!on_map(&a));
    let n = a.cells().len();
    a.on_button(Button::Right, Press::Click, 10);
    assert_eq!(a.cells().len(), 4, "closer: fewer and larger");
    a.on_button(Button::Left, Press::Click, 20);
    assert_eq!(a.cells().len(), n);
    // Two fingers apart: the same.
    a.on_touch(&[(100, 170), (140, 170)], 100);
    a.on_touch(&[(70, 170), (170, 170)], 120);
    a.on_touch(&[], 140);
    assert_eq!(a.cells().len(), 4);
    (0..3).for_each(|i| a.on_button(Button::Right, Press::Click, 200 + i * 10));
    assert_eq!((a.cells().len(), a.page().cells.len()), (1, n));
    swipe(&mut a, (200, 200), (60, 205), 1000);
    assert!(on_map(&a), "no climb page without heights");
    swipe(&mut a, (60, 45), (200, 45), 2000);
    assert!(!on_map(&a) && a.cells().len() == n, "whole again");
    // Holding a figure lets one choose another in its place.
    let first = a.page().cells.all()[0].shows;
    a.on_touch(&[(120, 110)], 3000);
    a.tick(3000 + HOLD_MS + 50);
    a.on_touch(&[], 3000 + HOLD_MS + 100);
    assert!(matches!(a.pages.last().unwrap().page, Page::PickFigure(_, 0, None)));
    choose(&mut a, "Altitude", 4500);
    choose(&mut a, "Gradient", 5000);
    assert_eq!((a.page().cells.all()[0].shows, a.page().has(first), a.pages.len()), (Figure::Grade, true, 0));
    assert!(matches!(&later(&mut a)[..], [Request::Save(c)] if c.setup.profile().pages[1].cells.all()[0].shows == Figure::Grade));
    // A tap on the top edge is the menu, everywhere.
    tap(&mut a, 10, 8, 9000);
    assert!(matches!(a.pages.last().unwrap().page, Page::Menu));
    a.on_button(Button::Power, Press::Click, 9500);
    assert!(a.pages.is_empty());
    a.on_button(Button::Left, Press::Held, 10_000);
    assert!(!a.pages.is_empty());
}

fn all_pages() -> Vec<Page> {
    let s = DEMO_MAP.to_string();
    use alloc::string::ToString;
    use crate::{keyboard::Keyboard, pages::For, training::Number};
    vec![Page::Totals, Page::Number(Number::Heart), Page::Number(Number::Power), Page::Enter(Number::Power, Box::new(Keyboard::number("24", Number::Power))), Page::Tools, Page::Browse, Page::WhereTo, Page::AddStop, Page::Stop(0), Page::Stop(1), Page::Find(Box::new(crate::keyboard::Keyboard::search())), Page::Nearby, Page::Found, Page::Plan, Page::LayerSets, Page::Web, Page::AddMaps, Page::RouteMaps, Page::Menu, Page::Ride, Page::Route, Page::Turns, Page::Routes, Page::RouteFile("Loop".into()), Page::DeleteRoute(s.clone()), Page::Maps, Page::Regions("".into()), Page::Regions("europe".into()), Page::Region("corse".into()), Page::RegionMore("corse".into()), Page::PickRegions("".into()), Page::PickRegions("corse".into()), Page::DeleteRegions(vec!["corse".into(), "".into()]), Page::Whole("corse".into()), Page::Square((264, 181)), Page::DeleteSquare((264, 181)), Page::AllMaps, Page::Map(s.clone()), Page::DeleteMap(s.clone()), Page::Download, Page::Storage, Page::Cable, Page::StockMaps, Page::DeleteStockMap(s), Page::Place(Pt::from_lat_lon(45.0, 6.0)), Page::Saved(Pt::from_lat_lon(45.0, 6.0)), Page::DeletePlace(Pt::from_lat_lon(45.0, 6.0)), Page::NamePlace(Pt::from_lat_lon(45.0, 6.0), Box::new(crate::keyboard::Keyboard::place("Home"))), Page::Wifi, Page::Password(Default::default()), Page::EndRide, Page::DiscardRide, Page::Rides, Page::RideFile("2026-07-14 09.31".into()), Page::WayMap, Page::DeleteRide("x".into()), Page::Settings, Page::Area(0), Page::Area(1), Page::Area(2), Page::Choice(Opt::AutoLap), Page::Zones, Page::Profiles, Page::NewProfile, Page::DeleteProfile, Page::Name(Box::new(crate::keyboard::Keyboard::name("Road"))), Page::RenameRoute("Loop".into(), Box::new(crate::keyboard::Keyboard::route("Loop"))), Page::DataPages, Page::DataPage(0), Page::DataPage(9), Page::AddPage, Page::Arrange(0), Page::Arrange(1), Page::Arrange(9), Page::Layout(0, 0), Page::Layout(9, 99), Page::PickFigure(1, 0, None), Page::PickFigure(1, 3, Some(crate::figures::Group::Climb)), Page::PickFigure(9, 99, None), Page::Buttons, Page::ButtonSets, Page::PickAction(4), Page::StartOver, Page::Sensors, Page::Phone, Page::PairPhone, Page::ForgetPhone, Page::Music, Page::Letters(For::Messages), Page::Letters(For::Screens), Page::Battery, Page::Sensor([1; 6]), Page::Developer, Page::About]
}

#[test]
fn every_state_draws_without_a_map() {
    let mut px = vec![0u16; SCREEN_W * SCREEN_H];
    let pages = all_pages();
    for heights in [false, true] {
        let mut a = if heights { App::new(vec![], Some(crate::climbs::tests::hills(&[(500.0, 0.0), (2000.0, 7.0), (900.0, -5.0)]))) } else { app() };
        for step in 0..700u32 {
            a.on_button([Button::Left, Button::Right, Button::Power][step as usize % 3], Press::Click, step * 1000);
            if step % 4 == 1 {
                a.on_fix(Fix { pos: Some(Pt::from_lat_lon(45.0 + step as f64 * 1e-4, 6.0 + (step / 60) as f64 * 0.01)), speed_mps: 5.0, course: Some(step as f32 * 30.0), time_s: Some(step * 300), ..Fix::default() }, step * 1000);
            }
            a.on_battery(step as u8, step % 2 == 0);
            a.toggle([Setting::NonStop, Setting::Details, Setting::FrameRate][step as usize % 3]);
            a.on_frame(FrameTimes { draw_us: 30_000 + step, send_us: 9_000, free: Some((100, 7000)) }, step * 90);
            a.pages = pages.get(step as usize % (pages.len() + 12)).cloned().map(Open::new).into_iter().collect();
            let mut p = page_idea(step as usize / 3 % PAGE_IDEAS.len());
            // Cells cut in two until there is no room, showing one thing after the other.
            for i in 0..step as usize % 7 {
                let all = p.cells.len();
                p.cells.split(i * 3 % all, Figure::ALL[(step as usize * 7 + i) % Figure::ALL.len()]);
            }
            p.cells.put(step as usize % p.cells.len(), Figure::ALL[step as usize % Figure::ALL.len()]);
            a.try_page(p);
            a.fewer = (step % 5 == 0).then_some(1 + step as usize % 4);
            a.ride.stage = [Stage::Waiting, Stage::Going, Stage::Paused][step as usize / 2 % 3];
            for o in Opt::ALL {
                a.set_opt(*o, ((step as usize / 7 + *o as usize) % o.choices().len()) as u8);
            }
            a.range = step as usize % RANGES.len();
            a.control = step % 11 == 3;
            a.storage = (step % 3 > 0).then(stored);
            a.outline = (step % 5 > 0).then(corsica);
            a.square = a.outline.as_ref().map(|o| o.squares[step as usize % o.squares.len()]);
            a.progress = (step % 7 == 2).then_some((3, 10, 5000));
            a.fetching = a.square;
            crate::goals::tests::fill(&mut a, step as usize);
            crate::power::tests::fill(&mut a, step as usize);
            a.regions = if step % 2 == 0 { some_regions() } else { vec![] };
            a.wifi = [Wifi::Off, Wifi::Scanning, Wifi::Failed("Wrong password".into()), Wifi::Online("Net".into())][step as usize / 3 % 4].clone();
            a.networks = vec![Network { name: "A very long network name indeed".into(), bars: (step % 5) as u8, locked: true }; step as usize % 12];
            a.draw(&mut Canvas::new(&mut px, SCREEN_W, SCREEN_H), step * 1000);
        }
        a.pages.clear();
        a.on_button(Button::Power, Press::Held, 5_000_000);
        a.draw(&mut Canvas::new(&mut px, SCREEN_W, SCREEN_H), 5_000_100);
        assert!(!requests(&mut a).contains(&Request::SwitchOff));
        a.on_button(Button::Right, Press::Click, 5_001_000);
        assert!(requests(&mut a).contains(&Request::SwitchOff));
        a.draw(&mut Canvas::new(&mut px, SCREEN_W, SCREEN_H), 5_001_100);
    }
}

/// Whatever the unit itself says fits its line. Names given by others may be cut.
#[test]
fn no_name_on_any_page_is_cut_off() {
    let all: Vec<_> = (0..crate::lang::LANGUAGES.len() as u8).map(names_in).collect();
    let bad: Vec<_> = all.iter().flat_map(|a| &a.0).collect();
    assert!(bad.is_empty(), "{bad:#?}");
    // Two things under one heading that have a name each in English have one each in the other languages, too.
    let same: Vec<_> = all.iter().flat_map(|a| a.1.iter().zip(&all[0].1).filter(|(n, english)| n.len() > english.len()).map(|(n, _)| n)).collect();
    assert!(same.is_empty(), "twice on one page: {same:#?}");
}

/// What is cut off in this language, and for each page the names that are on it more than once.
fn names_in(language: u8) -> (Vec<String>, Vec<Vec<String>>) {
    let mut a = App::new(vec![], Some(crate::climbs::tests::hills(&[(500.0, 0.0), (2000.0, 7.0), (900.0, -5.0)])));
    a.speaks(language);
    a.on_net(NetEvent::Storage(Some(stored())), 0);
    a.on_fix(Fix { pos: Some(Pt::from_lat_lon(45.01, 6.0)), speed_mps: 6.0, time_s: Some(50_000), day: Some(20_649), ..Fix::default() }, 0);
    a.set(Setting::Demo, true);
    let mut pages = all_pages();
    pages.extend((0..crate::arrange::AREAS.len()).map(Page::Area));
    pages.extend(Opt::ALL.iter().map(|o| Page::Choice(*o)));
    pages.extend(crate::figures::Group::ALL.map(|g| Page::PickFigure(1, 0, Some(g))));
    pages.extend((0..5).map(Page::DataPage));
    let (mut bad, mut twice) = (vec![], vec![]);
    // The demo, riding, standing, a preview, a way to somewhere, a download, no route, no position, no chip.
    for state in 0..18 {
        let miles = state % 2;
        a.set_opt(Opt::Units, miles);
        a.set_opt(Opt::Hours, miles);
        a.zone = crate::zones::Choice { by_hand: miles == 1, zone: Some(crate::zones::ZONES.iter().position(|z| z.1.contains("45")).unwrap_or(0) as u8) };
        match state {
            2 => a.set(Setting::Demo, false),
            4 => a.on_fix(Fix { pos: Some(Pt::from_lat_lon(45.01, 6.0)), ..Fix::default() }, 5000),
            6 => a.start_preview(),
            8 => {
                a.stop_preview();
                a.on_fix(Fix { pos: Some(Pt::from_lat_lon(45.01, 6.0)), speed_mps: 6.0, ..Fix::default() }, 9000);
                a.seek(crate::guide::Aim::Place(Pt::from_lat_lon(45.1, 6.0), "Marked place".into()), 9000);
                let way = Route::new("W".into(), vec![Pt::from_lat_lon(45.01, 6.0), Pt::from_lat_lon(45.1, 6.0)], vec![], vec![]);
                a.on_way(a.finder.last_id, Ok(Box::new(way)), 9000);
            }
            10 => {
                a.wifi = Wifi::Online("Home".into());
                a.progress = Some((1234, 3000, 48_000_000));
                (a.fetching, a.queue) = (Some((269, 189)), [(270, 189), (268, 189)].into());
            }
            12 => a.drop_route(),
            14 => (a.pos, a.wifi) = (None, Wifi::Failed("Wrong password".into())),
            16 => a.storage = None,
            _ => {}
        }
        a.ride.trail = vec![Pt::from_lat_lon(45.0, 6.0); 5];
        crate::goals::tests::fill(&mut a, state as usize);
        crate::power::tests::fill(&mut a, state as usize);
        for p in &pages {
            let rows = a.rows(p);
            // Under each heading, which counts as well.
            let parts = rows.chunk_by(|_, next| !matches!(next.kind, crate::pages::Kind::Head));
            twice.push(parts.flat_map(|part| {
                let mut names: Vec<&str> = part.iter().filter(|r| !r.label.is_empty() && !matches!(r.kind, crate::pages::Kind::Text)).map(|r| r.label.as_str()).collect();
                names.sort_unstable();
                names.windows(2).filter(|w| w[0] == w[1]).map(|w| format!("{} {}: {}", crate::lang::code(), a.title(p), w[0])).collect::<Vec<_>>()
            }).collect());
            for r in rows {
                let (label, value) = crate::pages::fitted(&a.fonts, &r);
                let (small, text) = (&a.fonts.small, &a.fonts.text);
                if let crate::pages::Kind::Pair(name, _) = &r.kind {
                    let wide = [r.label.as_str(), crate::lang::tr(name)].into_iter().filter(|n| small.width(n) > 104);
                    bad.extend(wide.map(|n| format!("{} beside another figure: {n}, {} wide", crate::lang::code(), small.width(n))));
                }
                if matches!(r.kind, crate::pages::Kind::Button(_) | crate::pages::Kind::Main(_)) && text.width(&r.label) > 208 {
                    bad.push(format!("{} button: {}", crate::lang::code(), r.label));
                }
                // Some words are the English name of something else, such as the French "Route".
                let ours = |s: &str| crate::lang::all().any(|(_, o)| o == s);
                for s in [&r.label, &r.value].into_iter().filter(|s| crate::lang::tr(s) != s.as_str() && !ours(s)) {
                    bad.push(format!("{} {}: still English: {s}", crate::lang::code(), a.title(p)));
                }
                if label != r.label || value != r.value {
                    bad.push(format!("{} {}: {} | {} -> {label} | {value}", crate::lang::code(), a.title(p), r.label, r.value));
                }
            }
        }
    }
    bad.sort();
    bad.dedup();
    // The names over the figures, in the narrowest place.
    let labels = include_str!("../../figures.rs").split('"').skip(1).step_by(2).filter(|l| l.chars().any(|c| c.is_ascii_uppercase()) && !l.chars().any(|c| c.is_ascii_lowercase()));
    // The graphs need a wide place anyway.
    let wide = labels.filter(|l| !l.contains("20 MIN")).map(crate::lang::tr).filter(|l| a.fonts.small.width(l) > 72);
    bad.extend(wide.map(|l| format!("{} over a figure: {l}, {} wide", crate::lang::code(), a.fonts.small.width(l))));
    // The keys and buttons with a word on them.
    let keys = [("Find", 70), ("Save", 70), ("Join", 70), ("Split", 68), ("Remove", 68), ("Done", 68)].map(|(k, w)| (crate::lang::tr(k), w));
    bad.extend(keys.iter().filter(|(k, w)| a.fonts.text.width(k) > *w).map(|(k, _)| format!("{} key: {k}", crate::lang::code())));
    (bad, twice)
}

/// The texts in quotation marks between a call and the end of its line.
fn texts_of(call: &str) -> Vec<String> {
    let line = call.split("Sound::").next().unwrap_or("").lines().next().unwrap_or("");
    line.split('"').skip(1).step_by(2).filter(|t| t.chars().any(char::is_alphabetic)).map(|t| crate::lang::tr(t).replace("{}", "88")).collect()
}

/// What the unit says over the ride has one line, in every language.
#[test]
fn no_message_is_cut_off() {
    extern crate std;
    let mut a = App::new(vec![], None);
    let folder = concat!(env!("CARGO_MANIFEST_DIR"), "/src");
    let pages = std::fs::read_dir(std::format!("{folder}/pages")).unwrap();
    let files = std::fs::read_dir(folder).unwrap().chain(pages).map(|f| f.unwrap().path()).filter(|p| p.extension().is_some_and(|e| e == "rs") && !p.ends_with("selftest.rs"));
    let files: Vec<String> = files.map(|p| std::fs::read_to_string(p).unwrap().split("mod tests").next().unwrap().into()).collect();
    let (mut bad, mut seen) = (vec![], 0);
    for language in 0..crate::lang::LANGUAGES.len() as u8 {
        a.speaks(language);
        let mut look = |t: &str, wide: i32, room: i32| {
            seen += 1;
            if wide > room {
                bad.push(format!("{} {t}: {wide} of {room}", crate::lang::code()));
            }
        };
        for f in &files {
            for call in f.split(".tell(").skip(1).filter(|c| c.starts_with("Icon") || c.starts_with("crate::icons")) {
                // Beside an answer there is less room.
                let room = if call.lines().take(4).any(|l| l.contains("ask = ")) { crate::faces::ASK_ROOM } else { crate::faces::STRIP_ROOM };
                let titled = call.split_once(", ").is_some_and(|c| c.1.starts_with('"') || c.1.starts_with("&say!(")) as usize;
                for (i, t) in texts_of(call).iter().enumerate() {
                    look(t, if i < titled { a.fonts.mixed().width(t) } else { a.fonts.small.width(t) }, room);
                }
            }
            f.split(".say(").skip(1).flat_map(texts_of).for_each(|t| look(&t, a.fonts.small.width(&t), 222));
            // Questions beside an answer whose words are chosen first.
            for t in f.lines().filter(|l| l.contains("Ask::") && l.contains("let ")).flat_map(texts_of) {
                look(&t, if t.ends_with('?') { a.fonts.mixed().width(&t) } else { a.fonts.small.width(&t) }, crate::faces::ASK_ROOM);
            }
            // Lines of a page that are never broken in two, and its headings and buttons.
            for (what, room, small) in [("(text(\"", 211, true), ("(head(\"", 211, true), ("(main(\"", 208, false), ("(button(\"", 208, false)] {
                for t in f.split(what).skip(1).filter_map(|t| t.split('"').next()).map(crate::lang::tr) {
                    look(t, if small { a.fonts.small.width(t) } else { a.fonts.text.width(t) }, room);
                }
            }
        }
    }
    assert!(seen > 200, "{seen}");
    assert!(bad.is_empty(), "{bad:#?}");
}

#[test]
#[cfg_attr(not(feature = "developer"), ignore = "for the developer build")]
fn menus_by_touch_and_by_buttons() {
    let mut a = riding();
    tap(&mut a, 60, 10, 0);
    choose(&mut a, "Settings", 900);
    choose(&mut a, "Developer", 1000);
    choose(&mut a, "Frame rate", 2000);
    assert!(a.settings.on(Setting::FrameRate));
    // Dragging on a page must not move the map behind it.
    swipe(&mut a, (100, 100), (100, 200), 3000);
    assert!(a.look.is_none());
    for i in 0..3 {
        a.on_button(Button::Power, Press::Click, 4000 + i * 100);
    }
    assert!(a.pages.is_empty());
    // The same with the buttons only.
    a.on_button(Button::Left, Press::Held, 5000);
    a.on_button(Button::Left, Press::Released, 5050);
    // Backwards from the first: settings, then about and developer.
    for (i, n) in [1, 2].into_iter().enumerate() {
        let t = 5100 + i as u32 * 200;
        (0..n).for_each(|k| a.on_button(Button::Left, Press::Held, t + k * 10));
        a.on_button(Button::Left, Press::Released, t + 100);
        a.on_button(Button::Right, Press::Click, t + 150);
    }
    assert!(matches!(a.pages.last().unwrap().page, Page::Developer));
    a.on_button(Button::Right, Press::Click, 5900);
    assert!(!a.settings.on(Setting::FrameRate));
}

#[test]
fn the_control_centre_comes_up_and_goes_away() {
    let mut a = riding();
    swipe(&mut a, (120, 312), (120, 200), 0);
    assert!(a.control && a.look.is_none());
    let _ = requests(&mut a);
    tile(&mut a, Item::Dark, 1000);
    assert!(a.settings.on(Setting::Night));
    a.on_touch(&[(60, 290)], 2000);
    a.on_touch(&[(230, 290)], 2020);
    a.on_touch(&[], 2040);
    a.on_light(10, 2050);
    assert_eq!((a.brightness, a.backlight()), (100, 1000));
    tile(&mut a, Item::Auto, 3000);
    assert_eq!(a.backlight(), 100);
    swipe(&mut a, (120, 230), (124, 300), 4000);
    assert!(!a.control);
    assert!(matches!(&requests(&mut a)[..], [Request::Save(c)] if c.brightness == 100));
    // Do not disturb: a switch once an iPhone is paired, and the way there before.
    swipe(&mut a, (120, 312), (120, 200), 5000);
    tile(&mut a, Item::Quiet, 5200);
    assert!(!a.control && !a.settings.on(Setting::Quiet) && matches!(a.pages.last().unwrap().page, Page::Phone));
    a.on_button(Button::Power, Press::Click, 5400);
    a.trust_phone(crate::iphone::Pretend::known());
    swipe(&mut a, (120, 312), (120, 200), 5500);
    tile(&mut a, Item::Quiet, 5700);
    assert!(a.control && a.settings.on(Setting::Quiet));
    // Once more is all of it, and then it closes.
    a.on_button(Button::Power, Press::Click, 5800);
    assert!(a.control);
    a.on_button(Button::Power, Press::Click, 5900);
    // Lock: touch does nothing until the right button is held again. All others still do what they always do.
    a.on_button(Button::Right, Press::Held, 6000);
    a.on_button(Button::Right, Press::Released, 6100);
    assert!(a.locked && !a.control);
    swipe(&mut a, (120, 200), (60, 150), 7000);
    assert!(a.look.is_none());
    a.on_button(Button::Left, Press::Click, 8000);
    assert!(a.locked && a.scale() < DEFAULT_SCALE);
    a.on_button(Button::Right, Press::Held, 9000);
    assert!(!a.locked);
}

#[test]
fn only_the_right_button_gives_the_touch_back() {
    let mut a = riding();
    let hold = |a: &mut App, b: Button, from: u32| {
        (0..8).for_each(|i| a.on_button(b, Press::Held, from + i * 300));
        a.on_button(b, Press::Released, from + 2400);
    };
    // The same button locks and unlocks, however long it is held.
    hold(&mut a, Button::Right, 1000);
    assert!(a.locked);
    // The other one opens the menu, where one gets about with the buttons.
    hold(&mut a, Button::Left, 10_000);
    assert!(a.locked && matches!(a.pages.last().map(|o| &o.page), Some(Page::Menu)));
    assert_eq!(a.pages.last().and_then(|o| o.selected), Some(0), "the hold that opens it stays at its first item");
    tap(&mut a, 120, 262, 13_000);
    assert!(a.pages.len() == 1, "it was tapped with the touch locked");
    a.on_button(Button::Left, Press::Click, 14_000);
    let selected = a.pages.last().and_then(|o| o.selected);
    assert_eq!(selected, Some(1));
    let mut px = vec![0; SCREEN_W * SCREEN_H];
    a.draw(&mut Canvas::new(&mut px, SCREEN_W, SCREEN_H), 14_600);
    // The left button goes back in the list, locked or not.
    a.on_button(Button::Left, Press::Held, 15_000);
    a.on_button(Button::Left, Press::Released, 15_200);
    assert!(a.locked && a.pages.last().and_then(|o| o.selected) == Some(0));
    a.on_button(Button::Left, Press::Click, 16_000);
    // Unlocking does not also close the menu, neither at once nor while the button stays down.
    hold(&mut a, Button::Right, 20_000);
    assert!(!a.locked && a.pages.last().and_then(|o| o.selected) == selected);
    // Nor does locking, whatever that button is set up to do on a riding page.
    a.setup.keys[3] = Action::Night;
    let dark = a.settings.on(Setting::Night);
    hold(&mut a, Button::Right, 30_000);
    assert!(a.locked && a.pages.last().and_then(|o| o.selected) == selected);
    a.on_button(Button::Power, Press::Click, 40_000);
    assert!(a.locked && a.pages.is_empty());
    // On a riding page it then unlocks all the same, and does nothing else.
    hold(&mut a, Button::Right, 50_000);
    assert!(!a.locked && a.settings.on(Setting::Night) == dark);
    hold(&mut a, Button::Right, 60_000);
    assert!(!a.locked && a.settings.on(Setting::Night) != dark);
}

/// What can be chosen on a page can be reached with the left button alone, and is in view when it is.
#[test]
fn the_buttons_reach_every_row_of_every_page() {
    use crate::pages::Kind;
    let mut a = riding();
    a.locked = true;
    a.storage = Some(stored());
    a.regions = some_regions();
    let mut pages = all_pages();
    pages.extend(Opt::ALL.iter().map(|o| Page::Choice(*o)));
    pages.extend((0..5).map(Page::PickAction));
    let mut reached = 0;
    for page in pages {
        let rows = a.rows(&page);
        if rows.is_empty() {
            continue;
        }
        a.open_page(page);
        let mut seen = vec![false; rows.len()];
        for _ in 0..rows.len() + 3 {
            a.on_button(Button::Left, Press::Click, 500);
            let open = a.pages.last().unwrap();
            let Some(i) = open.selected.filter(|i| *i < rows.len()) else { continue };
            seen[i] = true;
            let label = &rows[i].label;
            let only = !label.is_empty() && rows.iter().filter(|r| r.label == *label).count() == 1;
            assert!(!only || matches!(rows[i].act, Act::None) || a.place_of(label).is_some(), "{label} is out of view on {:?}", open.page);
        }
        for (r, seen) in rows.iter().zip(seen) {
            if !matches!(r.act, Act::None) && !matches!(r.kind, Kind::Button(false) | Kind::Main(false)) {
                assert!(seen, "{} cannot be reached on {:?}", r.label, a.pages.last().unwrap().page);
                reached += 1;
            }
        }
        assert!(a.locked);
        a.back(true);
    }
    assert!(reached > 200, "{reached}");
}

#[test]
fn buttons_do_what_they_were_told_to() {
    let mut a = riding();
    let first = a.scale();
    // As it comes a click acts at once.
    a.on_button(Button::Left, Press::Click, 0);
    assert!(a.scale() < first);
    a.on_button(Button::Right, Press::Click, 100);
    assert!(!on_map(&a));
    a.at = 0;
    a.open_page(Page::Buttons);
    choose(&mut a, "Button preset", 1000);
    choose(&mut a, "Pages", 2000);
    assert_eq!(a.setup.keys, key_set(1));
    a.back(true);
    a.on_button(Button::Right, Press::Click, 5000);
    assert!(!on_map(&a));
    a.on_button(Button::Left, Press::Click, 5100);
    assert!(on_map(&a));
    // One changed by hand; the others stay.
    a.open_page(Page::Buttons);
    choose(&mut a, "Power", 9000);
    choose(&mut a, "Toggle theme", 10_000);
    assert!(a.setup.keys[4] == Action::Night && a.setup.keys[..4] == key_set(1)[..4]);
    assert!(matches!(a.pages.last().unwrap().page, Page::Buttons));
    a.back(true);
    a.on_button(Button::Power, Press::Click, 11_000);
    assert!(a.settings.on(Setting::Night));
}

#[test]
fn every_action_can_be_done_at_any_time() {
    let mut px = vec![0u16; SCREEN_W * SCREEN_H];
    for mut a in [App::new(vec![], None), app(), riding()] {
        for (i, x) in Action::ALL.into_iter().enumerate() {
            let now = i as u32 * 1000;
            a.act(x, now);
            a.draw(&mut Canvas::new(&mut px, SCREEN_W, SCREEN_H), now);
            a.act(x, now + 100);
            a.draw(&mut Canvas::new(&mut px, SCREEN_W, SCREEN_H), now + 100);
            a.tick(now + 200);
        }
    }
}

#[test]
fn ride_readings_and_touch_targets_share_the_grid() {
    let a = App::new(vec![], None);
    for i in [1, 2, 3, 4, 5] {
        let cells = page_idea(i).cells;
        let boxes: Vec<_> = cells.all().iter().map(|c| a.cell_box(&cells, c)).collect();
        for (j, &(x, y, w, h)) in boxes.iter().enumerate() {
            assert!(x >= 0 && y >= STATUS_H && x + w <= 240 && y + h <= 320 && h >= 50);
            for &(xx, yy, ww, hh) in &boxes[..j] {
                assert!(x >= xx + ww || xx >= x + w || y >= yy + hh || yy >= y + h);
            }
        }
        assert_eq!(boxes.iter().map(|b| b.2 * b.3).sum::<i32>(), 240 * (320 - STATUS_H));
        if i == 1 {
            let speed = boxes[cells.find(Figure::Speed).unwrap()];
            assert!(speed.3 >= a.fonts.digits[3].height + a.fonts.text.height + 5);
            assert!(boxes[cells.find(Figure::Map).unwrap()].3 >= 180);
        }
    }
}

/// A message lies over the lowest row of the menu: the icons there have to work all the same.
#[test]
fn the_menu_works_under_a_message() {
    for (demo, x) in [(false, 34), (false, 90), (false, 146), (true, 90)] {
        let mut a = App::new(vec![], None);
        a.set(Setting::Demo, demo);
        a.on_net(NetEvent::Demo(None), 900);
        a.set(Setting::Demo, false);
        a.say("There is no demo route on the unit", 1000);
        a.open_page(Page::Menu);
        a.tick(1100);
        tap(&mut a, x, 285, 1500);
        for t in 0..40 {
            a.tick(1600 + t * 100);
        }
        assert_eq!(a.pages.len(), 2, "{demo} {x}");
    }
}

/// What the unit has to say takes only the touches that are meant for it, and none while a menu hides it.
#[test]
fn a_message_is_in_nobodys_way() {
    let mut a = App::new(vec![], None);
    let lap = |a: &mut App, now| {
        a.show_lap(crate::ride::Lap { metres: 1000.0, moving_ms: 150_000, ..Default::default() }, now);
        a.check().unwrap();
    };
    lap(&mut a, 1000);
    a.open_page(Page::Menu);
    let n = a.pages.len();
    tap(&mut a, 220, 20, 1100); // the cross of the menu
    assert!(n == 1 && a.pages.is_empty() && a.alert.is_some());
    let at = a.at;
    swipe(&mut a, (200, 45), (60, 45), 1500);
    assert!(a.at != at && a.alert.is_some(), "the pages still turn");
    tap(&mut a, 120, 295, 3000);
    assert!(a.alert.is_none());
    lap(&mut a, 4000);
    let before = a.at;
    a.on_button(Button::Right, Press::Click, 4100);
    assert!(a.at != before, "a button does what it always does");
    lap(&mut a, 5000);
    a.step_by_itself(5000 + 5_900);
    assert!(a.alert.is_some());
    a.step_by_itself(5000 + 6_100);
    assert!(a.alert.is_none());
}

#[test]
#[cfg_attr(not(feature = "developer"), ignore = "for the developer build")]
fn non_stop_keeps_asking_for_frames() {
    let mut a = riding();
    a.dirty = false;
    a.on_frame(FrameTimes::default(), 10);
    assert!(!a.dirty);
    a.set(Setting::NonStop, true);
    a.dirty = false;
    a.on_frame(FrameTimes::default(), 20);
    assert!(a.dirty);
}
