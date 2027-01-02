//! One screen as a picture: `sim shot DATA.vpak OUT.png [options]`. The options bring the unit to where it shows that screen.
use crate::*;
use velo_core::training::Number;
use velo_core::{ancs::News, ant::Air, cells::Cells, dev::FrameTimes, figures::Figure, phone::PhoneEvent, sensors::Pretend, setup::{page_idea, DataPage}};

/// Sensors that are not there: those of Bluetooth and those of ANT+.
type Sensors = (Pretend, Air);

pub fn shot(a: &Args, u: &mut Unit) -> Result<(), String> {
    let out = a.word(2)?;
    let mut air = Sensors::default();
    sensors(a, &mut u.app);
    let now = ride_there(a, u, &mut air)?;
    let app = &mut u.app;
    let page = page_named(a, app);
    connections(a, app, now)?;
    fields(a, app)?;
    // In another language: "--language 1" is German, 2 French, 3 Italian, 4 Chinese. That needs the letters in the storage folder.
    if let Some(n) = a.num("--language") {
        app.set_opt(velo_core::setup::Opt::Language, n as u8);
        letters(a, app, now);
    }
    state(a, app, now);
    open(a, app, page, now);
    let now = pick(a, app, now);
    fingers(a, app, now, &mut air);
    let now = press(a, app, now)?;
    phone(a, app, now);
    letters(a, app, now);
    release(a, app, now);
    for _ in 0..3 {
        let t = frame(&mut u.app, &mut u.px, now);
        u.app.on_frame(FrameTimes { draw_us: t, send_us: 0, free: None }, now);
    }
    // Switched off, on the charger: "--charge 82"; with "--full" it has ended.
    if let Some(p) = a.num("--charge") {
        u.app.on_battery(p as u8, !a.has("--full"));
        u.app.show_charge(now);
        u.app.draw_charge(&mut Canvas::new(&mut u.px, SCREEN_W, SCREEN_H), now);
    }
    save(out, &u.px)
}

/// The rider's sensors, and whether the ride has begun.
fn sensors(a: &Args, app: &mut App) {
    // A radar and electronic gears.
    if a.has("--radar") {
        for (kind, gives, name) in [(velo_core::ant::RADAR_KIND, velo_core::sensors::RADAR, "Radar 6018"), (velo_core::ant::SHIFTING, velo_core::sensors::GEARS, "Shifting 512")] {
            let addr = velo_core::ant::Device { kind, number: if kind == velo_core::ant::SHIFTING { 512 } else { 6018 }, trans: 1 }.address();
            app.trust(velo_core::sensors::Sensor { addr, kind: velo_core::ant::KIND, gives, wheel_mm: 0, name: name.into() });
        }
    }
    if a.has("--body") {
        for (addr, gives, name) in velo_core::sensors::Pretend::ALL.into_iter().take(3) {
            app.trust(velo_core::sensors::Sensor { addr, kind: 1, gives, wheel_mm: 0, name: name.into() });
        }
    }
    if !a.has("--waiting") {
        app.act(velo_core::setup::Action::Pause, 0);
        app.tick(20_000);
    }
}
/// Rides to where the picture is taken. The answer is the time then.
fn ride_there(a: &Args, u: &mut Unit, air: &mut Sensors) -> Result<u32, String> {
    let (mut now, speed) = (0, u.speed);
    if let (Some(km), Some(r)) = (a.num("--at"), if a.has("--against") { u.route.clone().map(|r| r.reversed()) } else { u.route.clone() }) {
        // Ride the last 400 m, so the arrow, the progress and the turns are as they would be.
        let start = (km * 1000.0 - a.num("--ridden").map_or(400.0, |k| k * 1000.0)).max(0.0);
        let mut m = start;
        while m <= km * 1000.0 {
            let (p, c) = at(&r, m);
            now += 1000;
            let h = r.height_at(m);
            let wave = 1.0 + 0.25 * (m / 170.0).sin() + 0.1 * (m / 37.0).sin();
            for e in air.0.step(&u.app.wanted_sensors(), speed) {
                u.app.on_sensor(e, now);
            }
            for e in air.1.step(u.app.wanted_ant(), now) {
                u.app.on_sensor(e, now);
            }
            u.app.on_fix(Fix { alt_m: h.or(Some(640.0)), speed_mps: speed * wave, time_s: Some(36_000 + now / 1000), ..fix(p, c, speed) }, now);
            u.app.tick(now);
            m += (speed * wave).max(2.0);
        }
        // So many seconds without a word from the satellites, still riding; and so many paused, but still riding.
        for _ in 0..a.num("--tunnel").unwrap_or(0.0) as u32 * 5 {
            now += 200;
            u.app.tick(now);
        }
        if let Some(n) = a.num("--forgot") {
            u.app.act(velo_core::setup::Action::Pause, now);
            for i in 1..=n as u32 {
                now += 1000;
                let (p, c) = at(&r, m + i as f32 * speed);
                u.app.on_fix(Fix { time_s: Some(36_000 + now / 1000), ..fix(p, c, speed) }, now);
                u.app.tick(now);
            }
        }
        if let Some(off) = a.num("--off") {
            let (p, c) = at(&r, km * 1000.0);
            let k = p.metres_per_unit();
            let (s, q) = velo_core::geo::sin_cos_deg(c + 90.0);
            for i in 1..=8 {
                let d = off * i as f32 / 8.0 / k;
                now += 1000;
                u.app.on_fix(fix(Pt::new(p.x + (d * s) as i32, p.y - (d * q) as i32), c + 90.0, speed), now);
            }
        }
    } else if let Some((la, lo)) = a.get("--pos").and_then(|p| p.split_once(',')) {
        let p = Pt::from_lat_lon(la.parse().map_err(|_| USAGE)?, lo.parse().map_err(|_| USAGE)?);
        now = 1000;
        u.app.on_fix(fix(p, a.num("--course").unwrap_or(0.0), speed), now);
    }
    Ok(now)
}
/// The first of the rider's own places on the storage chip.
fn saved(a: &Args) -> Option<velo_core::saved::Place> {
    library::Library::new(a.get("--storage")?, |_| None).places().ok()?.into_iter().next()
}
/// The page to open, by its name for `--page`.
fn page_named(a: &Args, app: &App) -> Option<Page> {
    match a.get("--page") {
        Some("menu") => Some(Page::Menu),
        Some("tools") => Some(Page::Tools),
        Some("browse") => Some(Page::Browse),
        Some("ride") => Some(Page::Ride),
        Some("finish") => Some(Page::EndRide),
        Some("discard") => Some(Page::DiscardRide),
        Some("zones") => Some(Page::Zones),
        Some("routes") => Some(Page::Routes),
        Some("continents") => Some(Page::Regions(String::new())),
        Some("whole") => Some(Page::Whole(a.get("--region").unwrap_or("corse").into())),
        Some("regionmore") => Some(Page::RegionMore(a.get("--region").unwrap_or("corse").into())),
        Some("deleteregion") => Some(Page::DeleteRegions(a.get("--region").unwrap_or("corse").split(',').map(String::from).collect())),
        Some("pickregions") => Some(Page::PickRegions(a.get("--region").unwrap_or("").into())),
        Some("routemaps") => Some(Page::RouteMaps),
        Some("region") => Some(Page::Region(a.get("--region").unwrap_or("corse").into())),
        Some("square") => Some(Page::Square((264, 181))),
        Some("allmaps") => Some(Page::AllMaps),
        Some("download") => Some(Page::Download),
        Some("storage") => Some(Page::Storage),
        Some("usb") => Some(Page::Cable),
        Some("stock") => Some(Page::StockMaps),
        Some("pick") => Some(Page::PickFigure(1, 0, None)),
        Some("group") => Some(Page::PickFigure(1, 0, Some(velo_core::figures::Group::ALL[a.num("--n").unwrap_or(0.0) as usize % velo_core::figures::Group::ALL.len()]))),
        Some("arrange") => Some(Page::Arrange(a.num("--n").unwrap_or(1.0) as usize)),
        Some("pages") => Some(Page::DataPages),
        Some("datapage") => Some(Page::DataPage(a.num("--n").unwrap_or(1.0) as usize)),
        Some("addpage") => Some(Page::AddPage),
        Some("profiles") => Some(Page::Profiles),
        Some("newprofile") => Some(Page::NewProfile),
        Some("area") => Some(Page::Area(a.num("--n").unwrap_or(0.0) as usize)),
        Some("number") => Some(Page::Number(Number::ALL[a.num("--n").unwrap_or(0.0) as usize % 2])),
        Some("enter") => Some(Page::Enter(Number::ALL[a.num("--n").unwrap_or(0.0) as usize % 2], Box::new(velo_core::keyboard::Keyboard::number(a.get("--typed").unwrap_or(""), Number::ALL[a.num("--n").unwrap_or(0.0) as usize % 2])))),
        Some("choice") => Some(Page::Choice(velo_core::setup::Opt::ALL[a.num("--n").unwrap_or(0.0) as usize])),
        Some("buttons") => Some(Page::Buttons),
        Some("buttonsets") => Some(Page::ButtonSets),
        Some("layersets") => Some(Page::LayerSets),
        Some("action") => Some(Page::PickAction(1)),
        Some("sensors") => Some(Page::Sensors),
        Some("battery") => Some(Page::Battery),
        Some("phone") => Some(Page::Phone),
        Some("forgetphone") => Some(Page::ForgetPhone),
        Some("music") => Some(Page::Music),
        Some("letters") => Some(Page::Letters(velo_core::pages::For::Messages)),
        Some("chinese") => Some(Page::Letters(velo_core::pages::For::Screens)),
        Some("sensor") => Some(Page::Sensor(velo_core::sensors::Pretend::ALL[0].0)),
        // The first of its kind on the storage chip.
        Some("ridefile") => a.get("--storage").and_then(|f| library::Library::new(f, |_| None).rides().first().map(|r| Page::RideFile(r.name.clone()))),
        Some("ridemap" | "routemap") => Some(Page::WayMap),
        Some("routefile") => a.get("--storage").and_then(|f| library::Library::new(f, |_| None).routes().iter().max_by_key(|r| r.name != velo_core::fake::DEMO_MAP).map(|r| Page::RouteFile(r.name.clone()))),
        Some("renameroute") => Some(Page::RenameRoute("Sunday loop".into(), Box::new(velo_core::keyboard::Keyboard::route("Sunday loop")))),
        Some("cell") => Some(Page::PickFigure(1, 0, None)),
        Some("startover") => Some(Page::StartOver),
        Some("name") => Some(Page::Name(Box::new(velo_core::keyboard::Keyboard::name("Road")))),
        Some("rides") => Some(Page::Rides),
        Some("totals") => Some(Page::Totals),
        Some("endride") => Some(Page::EndRide),
        Some("place") => app.shown_place().map(Page::Place),
        Some("saved") => saved(a).map(|p| Page::Saved(p.0)),
        Some("deleteplace") => saved(a).map(|p| Page::DeletePlace(p.0)),
        Some("nameplace") => Some(Page::NamePlace(Pt::default(), Box::new(velo_core::keyboard::Keyboard::place("Home")))),
        Some("route") => Some(Page::Route),
        Some("whereto") => Some(Page::WhereTo),
        Some("nearby") => Some(Page::Nearby),
        Some("find") => {
            let mut k = velo_core::keyboard::Keyboard::search();
            k.text = a.get("--n").unwrap_or("").into();
            Some(Page::Find(Box::new(k)))
        }
        Some("turns") => Some(Page::Turns),
        Some("maps") => Some(Page::Maps),
        Some("addmaps") => Some(Page::AddMaps),
        Some("wifi") => Some(Page::Wifi),
        Some("settings") => Some(Page::Settings),
        Some("developer") => Some(Page::Developer),
        Some("web") => Some(Page::Web),
        Some("about") => Some(Page::About),
        Some("update") => Some(Page::Update),
        Some("password") => Some(Page::Password(Box::new(velo_core::keyboard::Keyboard::new("Home")))),
        _ => None,
    }
}
/// The newest release: `--release VERSION` as it is offered, `--release-asks` with the question, `--release-at PERCENT` on its way.
fn release(a: &Args, app: &mut App, now: u32) {
    use velo_core::{net::NetEvent, nrf::{Button, Press}, release::Release};
    let Some(version) = a.get("--release") else { return };
    app.on_net(NetEvent::Release(Ok(Box::new(Release { version: version.into(), image: 3_480_000, signature: [0; 64], page: 210_000 }))), now);
    app.on_fix(velo_core::nmea::Fix::default(), now);
    let at = a.num("--release-at");
    if a.has("--release-asks") || at.is_some() {
        app.want_release(now);
    }
    if let Some(p) = at {
        app.on_button(Button::Right, Press::Click, now + 1000);
        app.tick(now + 1100);
        app.on_net(NetEvent::Progress { done: p as usize * 37, total: 3700, bytes: 0 }, now + 1200);
    }
}
/// Wi-Fi, the web page, and maps that a computer is sending.
fn connections(a: &Args, app: &mut App, now: u32) -> Result<(), String> {
    if a.has("--online") {
        use velo_core::net::{NetEvent, Network};
        app.wifi_demo();
        let n = |name: &str, bars, locked| Network { name: name.into(), bars, locked };
        app.on_net(NetEvent::Networks(vec![n("Home", 4, true), n("Café Central", 3, false), n("Neighbour 5G", 1, true)]), now);
        app.on_net(NetEvent::Online { name: "Home".into() }, now);
    }
    if let Some(a) = a.get("--web") {
        app.set(velo_core::dev::Setting::WebPage, true);
        app.on_net(velo_core::net::NetEvent::WebPage(Some(a.into())), now);
    }
    // Maps that a computer is sending: kilobytes so far, and all.
    if let Some((a, b)) = a.get("--arriving").and_then(|v| v.split_once(',')) {
        let b = b.parse().map_err(|_| USAGE)?;
        app.on_net(velo_core::net::NetEvent::Arriving(Some((0, b))), now);
        app.on_net(velo_core::net::NetEvent::Arriving(Some((a.parse().map_err(|_| USAGE)?, b))), now + 300_000);
    }
    if let Some(n) = a.num("--idea") {
        app.try_page(page_idea(n as usize));
    }
    Ok(())
}
/// A page of fields that is not among those of the profile.
fn fields(a: &Args, app: &mut App) -> Result<(), String> {
    // Rows from the top, each with its height: "2:Speed/4:Map".
    if let Some(t) = a.get("--grid") {
        let figure = |n: &str| Figure::ALL.iter().copied().find(|f| format!("{f:?}") == n).ok_or(format!("no figure {n}"));
        let rows: Vec<(u8, Vec<Figure>)> = t.split('/').map(|r| {
            let (h, f) = r.split_once(':').ok_or(USAGE)?;
            Ok::<_, String>((h.parse().map_err(|_| USAGE)?, f.split(',').map(figure).collect::<Result<_, _>>()?))
        }).collect::<Result<_, _>>()?;
        app.try_page(DataPage::new(Cells::rows(&rows.iter().map(|(h, f)| (*h, &f[..])).collect::<Vec<_>>())));
    }
    Ok(())
}
/// What the unit has heard of so far: the iPhone, the battery, what is on the storage chip.
fn state(a: &Args, app: &mut App, now: u32) {
    // The rider's iPhone: paired, or being paired; and what it says: "--message Anna|Hello", from the app
    // "--app net.whatsapp.WhatsApp", "--call Mum". What it plays: "--music Title|Artist",
    // with "--still" if it is paused.
    if a.has("--phone") {
        app.trust_phone(velo_core::iphone::Pretend::known());
        app.on_phone(PhoneEvent::Up, now);
        if let Some((title, artist)) = a.get("--music").and_then(|m| m.split_once('|')) {
            app.on_phone(PhoneEvent::Music(Some(Box::new(velo_core::music::Music { title: title.into(), artist: artist.into(), playing: !a.has("--still"), place: 83_000, rate: 0, length: Some(214_000), volume: Some(63), keys: None }))), now);
        }
    }
    // The highest heart rate and the threshold power: "--numbers 187,245".
    for (n, v) in Number::ALL.into_iter().zip(a.get("--numbers").unwrap_or("").split(',')) {
        app.set_number(n, v.parse().ok());
    }
    if a.has("--quiet") {
        app.set(velo_core::dev::Setting::Quiet, true);
    }
    for name in a.get("--act").unwrap_or("").split(',') {
        if let Some(x) = velo_core::setup::Action::ALL.into_iter().find(|x| format!("{x:?}") == name) {
            app.act(x, now);
        }
    }
    app.on_battery(a.num("--left").unwrap_or(82.0) as u8, false);
    app.on_millivolts(3940);
    // Six hours on the battery: a ride, and an hour with Wi-Fi.
    if a.has("--used") {
        let piece = |i: u8| velo_core::power::Piece { at: 0, secs: 600, from: 100 - i / 2, to: 100 - i.div_ceil(2), millivolts: 4000, charging: false, light: 55, wifi: if i < 6 { 100 } else { 0 }, bluetooth: 0, busy: 14 };
        app.power.history = (0..36).map(piece).collect();
        app.power.history[..6].iter_mut().for_each(|p| p.to = p.from.saturating_sub(1));
    }
    if let Some(f) = a.get("--storage") {
        // What a real storage folder holds.
        let l = std::sync::Arc::new(library::Library::new(f, |_| Some((3_827_957_760, 2_830_000_000))));
        let mut desk = library::desk::Desk::new(Some(l));
        let mut answers = vec![];
        for r in [Request::LookAtStorage, Request::Regions, Request::Outline(velo_core::regions::Region::known(a.get("--region").unwrap_or("corse").into()))] {
            // Files that were fetched earlier can stand in for the internet.
            let mut fetch = |u: &str| std::fs::read(format!("{}/{}", a.get("--geo").unwrap_or("."), u.rsplit('/').next().unwrap_or(""))).map_err(|e| e.to_string());
            desk.answer(r, &mut fetch, |e| answers.push(e));
        }
        answers.into_iter().for_each(|e| app.on_net(e, now));
    }
}
/// Opens the page, with what is read for it.
fn open(a: &Args, app: &mut App, page: Option<Page>, now: u32) {
    // Opened by touch: nothing is marked before a button is pressed.
    app.by_button = false;
    if let Some(p) = page {
        // The map of a ride or a route is opened from its page.
        let first = |ride: bool| {
            let l = library::Library::new(a.get("--storage")?, |_| None);
            if ride { l.rides().first().map(|r| Page::RideFile(r.name.clone())) } else { l.routes().first().map(|r| Page::RouteFile(r.name.clone())) }
        };
        let below = if let Page::WayMap = p { first(a.get("--page") == Some("ridemap")) } else { None };
        let from = below.clone().unwrap_or_else(|| p.clone());
        app.open_page(from.clone());
        let ask = match from {
            Page::RideFile(n) => Some(velo_core::net::Request::Story(n)),
            Page::RouteFile(n) => Some(velo_core::net::Request::LookAtRoute(n)),
            _ => None,
        };
        if let (Some(r), Some(f)) = (ask, a.get("--storage")) {
            let mut desk = library::desk::Desk::new(Some(std::sync::Arc::new(library::Library::new(f, |_| None))));
            let mut answers = Vec::new();
            desk.answer(r, &mut |_| Err(String::new()), |e| answers.push(e));
            answers.into_iter().for_each(|e| app.on_net(e, now));
        }
        if below.is_some() {
            app.open_page(Page::WayMap);
        }
        app.scroll_to(a.num("--scroll").unwrap_or(0.0));
    }
}
/// Looks for a place, or taps the rows with these names one after the other; the answers are real ones.
fn pick(a: &Args, app: &mut App, mut now: u32) -> u32 {
    if let Some(f) = a.get("--storage").filter(|_| a.has("--find") || a.has("--pick")) {
        let mut desk = library::desk::Desk::new(Some(std::sync::Arc::new(library::Library::new(f, |_| Some((3_827_957_760, 2_830_000_000))))));
        if let Some(w) = a.get("--find") {
            app.look_for(w);
        }
        for name in core::iter::once("").chain(a.get("--pick").unwrap_or("").split(';')) {
            if name == "Map" {
                // The picture that opens it is only there once the page has been drawn.
                app.open_page(Page::WayMap);
            } else if let Some(p) = [("@navigation", Page::Route), ("@tools", Page::Tools)].into_iter().find(|p| p.0 == name) {
                // Pages of a ride, which are opened from elsewhere.
                app.open_page(p.1);
            } else if name == "@ride" {
                // Along the way to the next stop.
                let way = app.way().map_or(vec![], |n| n.route.pts.clone());
                for w in way.windows(2) {
                    let n = (w[0].units_to(w[1]) * w[0].metres_per_unit() / 8.0).max(1.0) as usize;
                    for i in 1..=n {
                        let fix = Fix { pos: Some(w[0].lerp(w[1], i as f32 / n as f32)), speed_mps: 8.0, course: Some(velo_core::geo::bearing(w[0], w[1])), sats: 9, hdop: 1.0, ..Default::default() };
                        now += 1000;
                        app.on_fix(fix, now);
                        app.tick(now + 100);
                        let asked: Vec<Request> = std::iter::from_fn(|| app.next_request()).filter(library::desk::Desk::takes).collect();
                        for r in asked {
                            let mut answers = vec![];
                            desk.answer(r, &mut |_| Err("no network".into()), |e| answers.push(e));
                            answers.into_iter().for_each(|e| app.on_net(e, now));
                        }
                    }
                }
            } else if !name.is_empty() {
                for _ in 0..20 {
                    if let Some((x, y)) = app.place_of(name) {
                        app.on_touch(&[(x, y)], now);
                        app.on_touch(&[], now + 60);
                        break;
                    }
                    (0..9).for_each(|i| app.on_touch(&[(100, 280 - i * 12)], now + i as u32 * 15));
                    app.on_touch(&[], now + 140);
                    // A tap while it still moves would only stop it.
                    (2..20).for_each(|i| app.tick(now + i * 100));
                    now += 2000;
                }
            }
            for _ in 0..6 {
                let asked: Vec<Request> = std::iter::from_fn(|| app.next_request()).filter(library::desk::Desk::takes).collect();
                for r in asked {
                    let mut answers = vec![];
                    desk.answer(r, &mut |_| Err("no network".into()), |e| answers.push(e));
                    answers.into_iter().for_each(|e| app.on_net(e, now));
                }
                now += 100;
                app.tick(now);
            }
        }
    }
    now
}
/// What happens on the screen: fingers, questions, and what comes down from its top.
fn fingers(a: &Args, app: &mut App, now: u32, air: &mut Sensors) {
    // A download that is half done.
    if a.has("--progress") {
        app.get_square((265, 183), now);
        app.on_net(velo_core::net::NetEvent::Progress { done: 512, total: 1089, bytes: 2_940_000 }, now);
        app.open_page(Page::Download);
    }
    // A finger on the screen, and off again: "120,200".
    // "x,y" is a tap, "x,y,x,y" draws a finger from one place to the other.
    for p in a.get("--tap").unwrap_or("").split(';').filter(|p| !p.is_empty()) {
        let v: Vec<i32> = p.split(',').map(|n| n.trim().parse().unwrap_or(0)).collect();
        let (from, to) = ((v[0], *v.get(1).unwrap_or(&0)), (v.len() == 4).then(|| (v[2], v[3])));
        app.on_touch(&[from], now);
        for i in 1..=8 * to.is_some() as i32 {
            let t = to.unwrap_or(from);
            app.on_touch(&[(from.0 + (t.0 - from.0) * i / 8, from.1 + (t.1 - from.1) * i / 8)], now + 20 * i as u32);
        }
        app.on_touch(&[], now + 200);
    }
    // Sensors that are near, but not the rider's yet.
    if a.has("--search") {
        for s in 1..=3 {
            let bluetooth = air.0.step(&app.wanted_sensors(), 0.0);
            for e in bluetooth.into_iter().chain(air.1.step(app.wanted_ant(), now + s * 6000)) {
                app.on_sensor(e, now + s * 1000);
            }
        }
    }
    for _ in 0..a.num("--peek").unwrap_or(0.0) as u32 {
        app.on_touch(&[(200, 220)], now);
        app.on_touch(&[], now + 5);
    }
    if a.has("--locked") {
        app.act(velo_core::setup::Action::Lock, now - 5000);
        if a.has("--menu") {
            app.on_button(velo_core::nrf::Button::Left, velo_core::nrf::Press::Held, now);
            app.on_button(velo_core::nrf::Button::Left, velo_core::nrf::Press::Released, now + 1);
            app.on_button(velo_core::nrf::Button::Left, velo_core::nrf::Press::Click, now + 2);
        }
    }
    // An update has arrived: "--update 1.0.0".
    if let Some(v) = a.get("--update") {
        app.on_net(velo_core::net::NetEvent::Update(Some(99)), now);
        app.ask_consent(v, "192.168.1.20", now.wrapping_sub(12_000));
    }
    if let Some(kind) = a.get("--upload") {
        app.ask_upload(kind == "page", 128 * 1024, "192.168.1.20", now.wrapping_sub(12_000));
    }
    if a.has("--visitor") {
        app.on_visitor("192.168.1.20", now);
    }
    if a.has("--held") {
        app.on_button(velo_core::nrf::Button::Power, velo_core::nrf::Press::Held, now);
        app.on_button(velo_core::nrf::Button::Power, velo_core::nrf::Press::Released, now + 1);
    }
    if a.has("--control") {
        // Up from the bottom, on a riding page; elsewhere with the button.
        app.act(velo_core::setup::Action::Control, now);
        if a.has("--pulled") && a.has("--touched") {
            // By a finger: nothing is marked.
            [260, 220, 180, 150].into_iter().enumerate().for_each(|(i, y)| app.on_touch(&[(120, y)], now + 10 + i as u32 * 10));
            app.on_touch(&[], now + 60);
        } else if a.has("--pulled") {
            app.on_button(velo_core::nrf::Button::Power, velo_core::nrf::Press::Click, now + 10);
        }
        for i in 0..a.num("--tile").map_or(0, |n| n as u32 + 1) {
            app.on_button(velo_core::nrf::Button::Left, velo_core::nrf::Press::Click, now + 20 + i);
        }
    }
}
/// Buttons, one after the other: `--press left,hold-right`.
fn press(a: &Args, app: &mut App, mut now: u32) -> Result<u32, String> {
    for key in a.get("--press").unwrap_or("").split(',').filter(|k| !k.is_empty()) {
        use velo_core::nrf::{Button, Press};
        let button = match key.trim_start_matches("hold-") {
            "left" => Button::Left,
            "right" => Button::Right,
            "power" => Button::Power,
            _ => return Err(format!("unknown button {key}")),
        };
        now += 100;
        app.on_button(button, if key.starts_with("hold-") { Press::Held } else { Press::Click }, now);
        app.on_button(button, Press::Released, now + 1);
    }
    Ok(now)
}
/// What comes from the iPhone meanwhile.
fn phone(a: &Args, app: &mut App, now: u32) {
    if a.has("--pair") {
        app.pair_phone(now);
        if let Some(n) = a.num("--pair") {
            app.on_phone(PhoneEvent::Near, now);
            app.on_phone(PhoneEvent::Compare(n as u32), now.wrapping_sub(9_000));
        }
    }
    let news = |app: &mut App, n| app.on_phone(PhoneEvent::News(n), now);
    if let Some((from, text)) = a.get("--message").and_then(|m| m.split_once('|')) {
        let id = a.get("--app").map_or(0, velo_core::ancs::app_number);
        news(app, News::Message { uid: 1, app: id, from: from.into(), text: text.into(), quiet: false });
    }
    if let Some(who) = a.get("--call") {
        news(app, News::Ring { uid: 2, who: who.into(), acts: true });
    }
    if let Some(who) = a.get("--missed") {
        news(app, News::Missed { uid: 3, who: who.into() });
    }
}
/// Letters that the program does not have, from the files in VELO/LETTERS of that folder.
fn letters(a: &Args, app: &mut App, now: u32) {
    if let Some(f) = a.get("--storage") {
        let mut desk = library::desk::Desk::new(Some(std::sync::Arc::new(library::Library::new(f, |_| None))));
        let asked: Vec<Request> = std::iter::from_fn(|| app.next_request()).filter(|r| matches!(r, Request::Letters(_) | Request::Hanzi)).collect();
        for r in asked {
            desk.answer(r, &mut |_| Err("no network".into()), |e| app.on_net(e, now));
        }
    }
}
