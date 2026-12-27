//! Draws the unit's screen on the PC with the same code that runs on the unit.
//!
//! sim live [MAP.vpak] [--gps] [--port N] [--storage FOLDER]     the unit in a browser window
//! sim shot DATA.vpak OUT.png [options]     one screen
//! sim ride DATA.vpak OUT_DIR [--every S]   rides the route and saves a screen every S seconds
//! sim replay DATA.vpak TRACK.gpx           feeds recorded GPS points, one a second, and checks the navigation
//! sim selftest DATA.vpak                   checksums to compare with the emulated unit
//! sim way DATA.vpak OUT.png --pos LAT,LON --to LAT,LON [--paved] [--gpx OUT.gpx]    looks for a way over the roads
//! sim cues DATA.vpak                       the turns worked out from the map alone
//! sim shifted DATA.vpak [--seed N] [--n N] rides on a map that is some metres off, and how the navigation copes with it
//! sim monkey DATA.vpak [--seed N] [--steps N] [--storage FOLDER]    uses it at random and looks for faults
//! sim fuzz DATA.vpak [--seed N] [--steps N] [--samples FOLDER]    hands damaged files to all that reads files
//! sim bench DATA.vpak                      how long frames take here, per scale
mod again;
mod climb;
mod far;
mod hard;
mod find;
mod fuzz;
mod gaps;
mod live;
mod loops;
mod shifted;
mod starts;
mod mapmem;
mod ground;
mod lean;
mod memory;
mod monkey;
mod real;
mod turns;
mod whole;

use std::fs::File;
use std::io::BufWriter;
use std::time::Instant;
use velo_core::dev::{FrameTimes, Setting};
use velo_core::geo::{bearing, Pt};
use velo_core::net::Request;
use velo_core::nmea::Fix;
use velo_core::pages::Page;
use velo_core::phone::PhoneEvent;
use velo_core::ancs::News;
use velo_core::raster::Canvas;
use velo_core::route::Route;
use velo_core::cells::Cells;
use velo_core::figures::Figure;
use velo_core::setup::{page_idea, DataPage};
use velo_core::ui::App;
use velo_core::{map::Map, pack, SCREEN_H, SCREEN_W};

/// The same road with three made-up climbs, to see how a route with several of them looks and behaves.
pub fn three_climbs(r: Route) -> Route {
    let part = r.length() / 15_200.0;
    let grade = |d: f32| [(1000.0, 0.01), (4200.0, 0.071), (6200.0, -0.05), (9800.0, 0.052), (11_300.0, -0.06), (14_200.0, 0.089)].into_iter().find(|g| d < g.0 * part).map_or(-0.02, |g| g.1);
    let mut h = 700.0f32;
    let ele = r.dist.iter().enumerate().map(|(i, d)| {
        h += if i > 0 { (d - r.dist[i - 1]) * (grade(*d) + 0.02 * (d / 170.0).sin()) } else { 0.0 };
        (h * 10.0) as i32
    });
    let ele = ele.collect();
    Route::new(r.name, r.pts, ele, r.cues)
}
fn save(path: &str, px: &[u16]) -> Result<(), String> {
    save_as(path, px, SCREEN_W, SCREEN_H)
}
fn save_as(path: &str, px: &[u16], w: usize, h: usize) -> Result<(), String> {
    let mut e = png::Encoder::new(BufWriter::new(File::create(path).map_err(|e| format!("{path}: {e}"))?), w as u32, h as u32);
    e.set_color(png::ColorType::Rgb);
    let rgb: Vec<u8> = px
        .iter()
        .flat_map(|&p| {
            let (r, g, b) = ((p >> 11) as u32, (p >> 5 & 63) as u32, (p & 31) as u32);
            [(r * 255 / 31) as u8, (g * 255 / 63) as u8, (b * 255 / 31) as u8]
        })
        .collect();
    e.write_header().and_then(|mut w| w.write_image_data(&rgb)).map_err(|e| e.to_string())
}

/// All icons with their names, at the sizes they are used in: `sim icons OUT.png [--night]`.
fn icons(path: &str, night: bool) -> Result<(), String> {
    use velo_core::icons::{draw, Icon, Size};
    use velo_core::route::Turn;
    const COLS: usize = 8;
    const WIDE: usize = 76;
    let f = velo_core::font::Fonts::load();
    let th = if night { &velo_core::theme::NIGHT } else { &velo_core::theme::DAY };
    let list = th.paper();
    // The turns come first.
    let turns = Turn::ALL.map(Icon::from);
    let large: Vec<Icon> = turns.into_iter().chain(Icon::ALL.iter().copied().filter(|i| Size::Large.has(*i) && !turns.contains(i))).collect();
    let small: Vec<Icon> = Icon::ALL.iter().copied().filter(|i| Size::Small.has(*i)).collect();
    let (rows, big) = (Icon::ALL.len().div_ceil(COLS), large.len().div_ceil(COLS));
    let (w, h) = (COLS * WIDE, rows * 48 + big * 54 + 34);
    let mut px = vec![list.panel; w * h];
    let mut c = Canvas::new(&mut px, w, h);
    for (n, i) in Icon::ALL.iter().enumerate() {
        let (x, y) = ((n % COLS * WIDE + WIDE / 2) as i32, (n / COLS * 48) as i32);
        draw(&mut c, *i, Size::Normal, x, y + 16, list.panel_text);
        f.small.draw_centred(&mut c, x, y + 29, &format!("{i:?}"), list.panel_dim);
    }
    for (n, i) in large.iter().enumerate() {
        let (x, y) = ((n % COLS * WIDE + WIDE / 2) as i32, (rows * 48 + n / COLS * 54) as i32);
        c.rect(x - 22, y + 4, 44, 46, th.alert);
        draw(&mut c, *i, Size::Large, x, y + 27, th.panel_text);
    }
    for (n, i) in small.iter().enumerate() {
        draw(&mut c, *i, Size::Small, n as i32 * 40 + WIDE as i32 / 2, h as i32 - 17, list.panel_text);
    }
    save_as(path, &px, w, h)
}

/// Two jobs at once, as on the unit's two processors.
fn both(a: &mut (dyn FnMut() + Send), b: &mut (dyn FnMut() + Send)) {
    std::thread::scope(|s| {
        s.spawn(a);
        b();
    });
}

fn frame(app: &mut App, px: &mut [u16], now: u32) -> u32 {
    let t = Instant::now();
    app.draw(&mut Canvas::new(px, SCREEN_W, SCREEN_H), now);
    t.elapsed().as_micros() as u32
}

/// Fetches the files with more letters. `each` hears how many kilobytes are here, of how many, and says whether to go on.
fn letters(l: &library::Library, each: &dyn Fn(usize, usize) -> bool) -> Result<(), String> {
    use library::letters::{fetch, Arriving};
    use velo_core::letters::FACES;
    struct Pieces(Vec<u8>, usize);
    impl Arriving for Pieces {
        fn next(&mut self) -> Result<&[u8], String> {
            let from = self.1;
            self.1 = (from + (64 << 10)).min(self.0.len());
            Ok(&self.0[from..self.1])
        }
    }
    let all = FACES.iter().filter(|f| !l.has_letters(f)).map(|f| f.bytes as usize).sum::<usize>() / 1000;
    let mut open = |url: &str, from: u32| {
        let d = maps::curl(&["-r", &format!("{from}-"), url]).ok_or("The server for the letters does not answer")?;
        Ok((from, Box::new(Pieces(d, 0)) as Box<dyn Arriving>))
    };
    fetch(l, &FACES, &mut open, &mut |n| each(n as usize / 1000, all), &mut |_| ())
}

/// How many beeps the unit was asked for since the last call.
fn beeps(app: &mut App) -> u32 {
    std::iter::from_fn(|| app.next_request()).filter(|r| matches!(r, Request::Play(_))).count() as u32
}

fn at(r: &Route, m: f32) -> (Pt, f32) {
    let i = r.dist.partition_point(|&d| d <= m).clamp(1, r.pts.len() - 1);
    let span = (r.dist[i] - r.dist[i - 1]).max(0.01);
    (r.pts[i - 1].lerp(r.pts[i], ((m - r.dist[i - 1]) / span).clamp(0.0, 1.0)), bearing(r.pts[i - 1], r.pts[i]))
}

/// How good the time to go is on a ride that was really ridden: one point a second, and its own way as the route.
fn pace(file: &str) -> Result<(), String> {
    let text = std::fs::read(file).map_err(|e| e.to_string())?;
    let t = velo_core::gpx::read(&String::from_utf8_lossy(&text))?;
    let r = Route::new(t.name, t.pts, t.ele, vec![]);
    let p = velo_core::climbs::Profile::new(&r).ok_or("no heights in it")?;
    let end = r.length();
    let value = |l: &str, k: &str| l.split_once(k).and_then(|x| x.1.split('"').next()?.parse::<f64>().ok());
    let text = String::from_utf8_lossy(&text);
    let pts: Vec<Pt> = text.split("<trkpt").skip(1).filter_map(|l| Some(Pt::from_lat_lon(value(l, "lat=\"")?, value(l, "lon=\"")?))).collect();
    let (mut new, mut old, mut d) = (velo_core::pace::Pace::default(), 5.0f32, 0.0f32);
    // Only seconds of riding count, as nobody knows how long the coffee takes.
    let v: Vec<f32> = pts.windows(2).map(|w| w[0].units_to(w[1]) * w[1].metres_per_unit()).collect();
    let riding = v.iter().filter(|v| **v >= 1.2).count();
    let total: f32 = v.iter().sum();
    let (mut gone, mut sums, mut worst, mut n) = (0, [0.0f32; 2], [0.0f32; 2], 0);
    for v in v.into_iter().filter(|v| *v < 40.0) {
        d += v * end / total;
        if v < 1.2 {
            continue;
        }
        gone += 1;
        old += (v - old) * 0.02;
        new.learn(v, Some(p.grade(d)));
        let left = (riding - gone) as f32;
        if gone % 10 == 0 && gone > 600 && left > 300.0 {
            new.look_ahead(&[(Some(&p), d, end)]);
            for (i, t) in [(end - d) / old.max(1.5), new.seconds(end - d)].into_iter().enumerate() {
                let e = (t / left - 1.0).abs() * 100.0;
                sums[i] += e;
                worst[i] = worst[i].max(e);
            }
            n += 1;
        }
    }
    println!("{:.0} km, {:.0} m up, {} min: off by {:.0} % on average and {:.0} % at worst before; {:.0} % and {:.0} % now", end / 1000.0, r.climbing(), riding / 60, sums[0] / n as f32, worst[0], sums[1] / n as f32, worst[1]);
    Ok(())
}

/// What does as the unit does, for as long as one likes. All that they take from the memory is looked at.
const TESTS: [&str; 18] = ["monkey", "again", "real", "turns", "fuzz", "loops", "starts", "far", "ways", "gaps", "shifted", "hard", "climb", "ride", "rode", "bends", "long", "lean"];
fn main() -> Result<(), String> {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let above = std::env::var("PLAIN").ok().and_then(|k| k.parse::<usize>().ok()).map(|k| k << 10);
    if above.is_none() && !a.first().is_some_and(|x| TESTS.contains(&x.as_str())) {
        return run(a);
    }
    memory::watch(above.unwrap_or(memory::PLAIN));
    if let Some(n) = std::env::var("REFUSE").ok().and_then(|n| n.parse().ok()) {
        memory::EVERY.store(n, std::sync::atomic::Ordering::Relaxed);
    }
    run(a).and(memory::seen())
}
fn run(a: Vec<String>) -> Result<(), String> {
    if a.first().is_some_and(|x| x == "pace") {
        return pace(a.get(1).ok_or("sim pace TRACK.gpx")?);
    }
    if a.first().is_some_and(|x| x == "whole") {
        let stop = a.iter().position(|x| x == "--stop").and_then(|i| a.get(i + 1)?.parse().ok());
        return whole::run(&a[1..7.min(a.len())], stop, !a.iter().any(|x| x == "--no-index"));
    }
    if a.first().is_some_and(|x| x == "lean") {
        return lean::run(a.get(1).ok_or("sim lean PACKAGE.mbtiles [N]")?, a.get(2).and_then(|n| n.parse().ok()).unwrap_or(60));
    }
    if a.first().is_some_and(|x| x == "again") {
        let num = |k: &str| a.iter().position(|x| x == k).and_then(|i| a.get(i + 1)?.parse().ok());
        return again::run(num("--seed").unwrap_or(1), num("--n").unwrap_or(40) as u32, num("--only").map(|n| n as u32));
    }
    if a.first().is_some_and(|x| x == "turns") {
        return turns::run(&a);
    }
    if a.first().is_some_and(|x| x == "real") {
        let num = |k: &str| a.iter().position(|x| x == k).and_then(|i| a.get(i + 1)?.parse().ok());
        let usage = "sim real RIDES STORE [--from 0] [--n 1000]";
        return real::run(a.get(1).ok_or(usage)?, a.get(2).ok_or(usage)?, num("--from").unwrap_or(0), num("--n").unwrap_or(1000));
    }
    if a.first().is_some_and(|x| x == "long") {
        return fuzz::long(a.get(1).and_then(|h| h.parse().ok()).unwrap_or(72));
    }
    if a.first().is_some_and(|x| x == "icons") {
        return icons(a.get(1).ok_or("sim icons OUT.png [--night]")?, a.iter().any(|x| x == "--night"));
    }
    let usage = "sim live|shot|climb|bends|ride|replay|selftest|bench DATA.vpak [OUT] [--at KM | --pos LAT,LON] [--course DEG] [--speed KMH] [--mpp M] [--north] [--night] [--dev] [--page NAME] [--press left,right,power,hold-left,hold-right] [--idea N] [--grid 2:Speed/4:Map] [--body] [--waiting] [--set Option=N,...] [--profile N] [--act Action,...] [--ridden KM] [--with MORE.vpak] [--control] [--online] [--gps] [--port N] [--off M] [--down] [--every S]";
    let Some(command) = a.first() else { return Err(usage.into()) };
    // takerides STORE: copies the rides of the stock firmware, and says how long that takes and whether all can be read.
    if command == "takerides" {
        let l = library::Library::new(a.get(1).ok_or(usage)?, |_| Some((3_827_957_760, 2_830_000_000)));
        let t = std::time::Instant::now();
        println!("copied and not readable: {:?} in {:?}", l.take_rides(|_, _| ())?, t.elapsed());
        for (i, r) in l.rides().iter().enumerate() {
            let s = l.story(&r.name, 1500)?;
            println!("{i}: {} KB, {:.1} km, {} s, {:.0} m up, {} points, {} heights, {} laps", r.bytes / 1024, r.metres / 1000.0, r.moving_ms / 1000, r.climbed, s.ridden.pts.len(), s.ridden.ele.len(), s.laps.len());
        }
        return Ok(());
    }
    // The heights of the squares without, or of one: `sim heights STORE [X,Y]`.
    if command == "heights" {
        let l = library::Library::new(a.get(1).ok_or(usage)?, |_| Some((4 << 30, 3 << 30)));
        let one = a.get(2).and_then(|s| s.split_once(',')).and_then(|(x, y)| Some((x.parse().ok()?, y.parse().ok()?)));
        let n = ground::fetch(&l, &one.map_or(l.without_heights(), |s| vec![s]), &mut |n, of| {
            println!("{n} of {of}");
            true
        })?;
        println!("Elevation added: {n} squares");
        return Ok(());
    }
    let get = |k: &str| a.iter().position(|v| v == k).and_then(|i| a.get(i + 1)).map(|s| s.as_str());
    let num = |k: &str| get(k).and_then(|v| v.parse::<f32>().ok());
    let has = |k: &str| a.iter().any(|v| v == k);
    let lean = || velo_core::roads::Lean::ALL[num("--lean").unwrap_or(0.0) as usize % 3];
    // The data lives as long as the program, as it does on the unit.
    let read = |p: &str| -> Result<&'static [u8], String> { Ok(Box::leak(std::fs::read(p).map_err(|e| format!("{p}: {e}"))?.into_boxed_slice())) };
    let name = a.get(1).filter(|n| !n.starts_with("--"));
    if name.is_none() && command != "live" {
        return Err(usage.into());
    }
    let (mut maps, mut route) = (vec![], None);
    for p in name.map(|s| s.as_str()).into_iter().chain(get("--with")) {
        let pack = pack::Pack::open(read(p)?).map_err(|e| format!("{p}: {e:?}"))?;
        maps.extend(pack.part(pack::MAP).and_then(|m| Map::open(m).ok()));
        route = route.or(pack.part(pack::ROUTE).and_then(Route::decode));
    }
    if let Some(f) = get("--route") {
        route = Route::decode(read(f)?);
    }
    // Down again what the route goes up.
    if has("--down") {
        route = route.map(|r| r.reversed());
    }
    if a[0] == "bends" {
        let r = route.ok_or("a map with a route is needed")?;
        let v = velo_core::bends::bends(&r, 0.0, r.length());
        for b in &v {
            println!("{:6.2} km {:5.0} degrees, radius {:4.1} m, {:2.0} km/h", b.apex / 1000.0, b.degrees, b.radius, b.speed() * 3.6);
        }
        println!("{} bends in {:.1} km", v.len(), r.length() / 1000.0);
        // A rider who slows down when told to, and speeds up again afterwards.
        let top = num("--speed").unwrap_or(45.0) / 3.6;
        let mut app = App::new(vec![], Some(r.clone()));
        let (mut m, mut v, mut now, mut told, mut shown, mut hot) = (0.0f32, 5.0f32, 0u32, 0, 0, 0);
        while m < r.length() - 50.0 {
            now += 1000;
            let (p, c) = at(&r, m);
            app.on_fix(Fix { pos: Some(p), course: Some(c), speed_mps: v, sats: 14, hdop: 0.8, ..Fix::default() }, now);
            told += std::iter::from_fn(|| app.next_request()).filter(|q| matches!(q, Request::Play(_))).count();
            let card = app.bend_card();
            shown += card.is_some() as u32;
            hot += card.is_some_and(|c| c.1) as u32;
            v = match card {
                Some((slow, _)) => (v - 2.5).max(slow * 0.98),
                None => (v + 0.8).min(top),
            };
            m += v;
        }
        println!("at up to {:.0} km/h: {told} beeps (turns too), the card on for {shown} of {} s, red for {hot} s", top * 3.6, now / 1000);
        return Ok(());
    }
    let seed = num("--seed").unwrap_or(1.0) as u64;
    if a[0] == "fuzz" {
        return fuzz::run(read(&a[1])?, route.ok_or("a map with a route is needed")?, get("--samples"), seed, num("--steps").unwrap_or(20_000.0) as u32);
    }
    if a[0] == "climb" {
        let rider = climb::Rider { watts: num("--watts").unwrap_or(230.0), kg: num("--kg").unwrap_or(85.0) };
        return climb::run(maps, route.ok_or("a map with a route is needed")?, a.get(2).ok_or(usage)?, rider);
    }
    if a[0] == "monkey" {
        let folder = std::path::PathBuf::from(get("--storage").map_or(format!("out/monkey-{seed}"), |s| format!("{s}/monkey-{seed}")));
        return monkey::run(&a[1], folder, get("--samples"), seed, num("--steps").unwrap_or(20_000.0) as u32);
    }
    let mut px = vec![0u16; SCREEN_W * SCREEN_H];
    let route = route.map(|r| if has("--climbs") { three_climbs(r) } else { r });
    let mut app = App::new(maps, route.clone());
    let ground = get("--heights").map(|f| library::Library::new(f, |_| Some((4 << 30, 3 << 30))));
    if let Some(l) = &ground {
        app.set_heights(l.heights());
    }
    // All the maps of a folder, as on the unit.
    if let Some(l) = get("--maps").map(|f| library::Library::new(f, |_| Some((4 << 30, 3 << 30)))) {
        app.set_maps(l.atlas(), l.heights());
    }
    if let Some(m) = num("--mpp") {
        app.set_scale(m);
    }
    app.set(Setting::NorthUp, has("--north"));
    app.set(Setting::Night, has("--night"));
    if has("--dev") {
        for s in [Setting::FrameRate, Setting::Details] {
            app.set(s, true);
        }
    }
    let speed = num("--speed").unwrap_or(24.0) / 3.6;
    if let Some(n) = num("--profile") {
        app.use_profile(n as usize);
    }
    for (o, v) in get("--set").unwrap_or("").split(',').filter_map(|x| x.split_once('=')) {
        if let Some(s) = velo_core::dev::PROFILE.into_iter().find(|s| format!("{s:?}") == o) {
            app.set(s, v != "0");
            continue;
        }
        let o = velo_core::setup::Opt::ALL.iter().find(|x| format!("{x:?}") == o).ok_or(format!("no option {o}"))?;
        app.set_opt(*o, v.parse().map_err(|_| usage)?);
    }
    let fix = |pos: Pt, course: f32| Fix { pos: Some(pos), speed_mps: speed, course: Some(course), sats: 14, hdop: 0.8, alt_m: Some(640.0), time_s: Some(36_000), day: Some(20_649) };
    match a[0].as_str() {
        "live" => {
            let r = route.clone().filter(|_| has("--gps"));
            let port = get("--port").and_then(|p| p.parse().ok()).unwrap_or(8123);
            let folder = get("--storage").unwrap_or("out/storage").to_string();
            live::run(name.map(|s| s.as_str()), has("--online"), port, &folder, move |s| {
                let r = r.as_ref()?;
                let (p, c) = at(r, (s as f32 * speed) % r.length());
                // The clock of the computer. If it stood still, nothing of the ride would be recorded.
                let t = std::time::SystemTime::UNIX_EPOCH.elapsed().map_or(0, |d| d.as_secs() as u32);
                Some(Fix { time_s: Some(t % 86_400), day: Some(t / 86_400), ..fix(p, c) })
            })
        }
        "shot" => {
            let out = a.get(2).ok_or(usage)?;
            let mut now = 0;
            let (mut pretend, mut air) = (velo_core::sensors::Pretend::default(), velo_core::ant::Air::default());
            // A radar and electronic gears.
            if has("--radar") {
                for (kind, gives, name) in [(velo_core::ant::RADAR_KIND, velo_core::sensors::RADAR, "Radar 6018"), (velo_core::ant::SHIFTING, velo_core::sensors::GEARS, "Shifting 512")] {
                    let addr = velo_core::ant::Device { kind, number: if kind == velo_core::ant::SHIFTING { 512 } else { 6018 }, trans: 1 }.address();
                    app.trust(velo_core::sensors::Sensor { addr, kind: velo_core::ant::KIND, gives, wheel_mm: 0, name: name.into() });
                }
            }
            if has("--body") {
                for (addr, gives, name) in velo_core::sensors::Pretend::ALL.into_iter().take(3) {
                    app.trust(velo_core::sensors::Sensor { addr, kind: 1, gives, wheel_mm: 0, name: name.into() });
                }
            }
            if !has("--waiting") {
                app.act(velo_core::setup::Action::Pause, 0);
                app.tick(20_000);
            }
            if let (Some(km), Some(r)) = (num("--at"), &if has("--against") { route.clone().map(|r| r.reversed()) } else { route.clone() }) {
                // Ride the last 400 m, so the arrow, the progress and the turns are as they would be.
                let start = (km * 1000.0 - num("--ridden").map_or(400.0, |k| k * 1000.0)).max(0.0);
                let mut m = start;
                while m <= km * 1000.0 {
                    let (p, c) = at(r, m);
                    now += 1000;
                    let h = r.height_at(m);
                    let wave = 1.0 + 0.25 * (m / 170.0).sin() + 0.1 * (m / 37.0).sin();
                    for e in pretend.step(&app.wanted_sensors(), speed) {
                        app.on_sensor(e, now);
                    }
                    for e in air.step(app.wanted_ant(), now) {
                        app.on_sensor(e, now);
                    }
                    app.on_fix(Fix { alt_m: h.or(Some(640.0)), speed_mps: speed * wave, time_s: Some(36_000 + now / 1000), ..fix(p, c) }, now);
                    app.tick(now);
                    m += (speed * wave).max(2.0);
                }
                // So many seconds without a word from the satellites, still riding; and so many paused, but still riding.
                for _ in 0..num("--tunnel").unwrap_or(0.0) as u32 * 5 {
                    now += 200;
                    app.tick(now);
                }
                if let Some(n) = num("--forgot") {
                    app.act(velo_core::setup::Action::Pause, now);
                    for i in 1..=n as u32 {
                        now += 1000;
                        let (p, c) = at(r, m + i as f32 * speed);
                        app.on_fix(Fix { time_s: Some(36_000 + now / 1000), ..fix(p, c) }, now);
                        app.tick(now);
                    }
                }
                if let Some(off) = num("--off") {
                    let (p, c) = at(r, km * 1000.0);
                    let k = p.metres_per_unit();
                    let (s, q) = velo_core::geo::sin_cos_deg(c + 90.0);
                    for i in 1..=8 {
                        let d = off * i as f32 / 8.0 / k;
                        now += 1000;
                        app.on_fix(fix(Pt::new(p.x + (d * s) as i32, p.y - (d * q) as i32), c + 90.0), now);
                    }
                }
            } else if let Some((la, lo)) = get("--pos").and_then(|p| p.split_once(',')) {
                let p = Pt::from_lat_lon(la.parse().map_err(|_| usage)?, lo.parse().map_err(|_| usage)?);
                now = 1000;
                app.on_fix(fix(p, num("--course").unwrap_or(0.0)), now);
            }
            let page = match get("--page") {
                Some("menu") => Some(Page::Menu),
                Some("tools") => Some(Page::Tools),
                Some("browse") => Some(Page::Browse),
                Some("ride") => Some(Page::Ride),
                Some("finish") => Some(Page::EndRide),
                Some("discard") => Some(Page::DiscardRide),
                Some("zones") => Some(Page::Zones),
                Some("routes") => Some(Page::Routes),
                Some("continents") => Some(Page::Regions(String::new())),
                Some("whole") => Some(Page::Whole(get("--region").unwrap_or("corse").into())),
                Some("regionmore") => Some(Page::RegionMore(get("--region").unwrap_or("corse").into())),
                Some("deleteregion") => Some(Page::DeleteRegions(get("--region").unwrap_or("corse").split(',').map(String::from).collect())),
                Some("pickregions") => Some(Page::PickRegions(get("--region").unwrap_or("").into())),
                Some("routemaps") => Some(Page::RouteMaps),
                Some("region") => Some(Page::Region(get("--region").unwrap_or("corse").into())),
                Some("square") => Some(Page::Square((264, 181))),
                Some("allmaps") => Some(Page::AllMaps),
                Some("download") => Some(Page::Download),
                Some("storage") => Some(Page::Storage),
                Some("usb") => Some(Page::Cable),
                Some("stock") => Some(Page::StockMaps),
                Some("pick") => Some(Page::PickFigure(1, 0, None)),
                Some("group") => Some(Page::PickFigure(1, 0, Some(velo_core::figures::Group::ALL[num("--n").unwrap_or(0.0) as usize % velo_core::figures::Group::ALL.len()]))),
                Some("arrange") => Some(Page::Arrange(num("--n").unwrap_or(1.0) as usize)),
                Some("pages") => Some(Page::DataPages),
                Some("datapage") => Some(Page::DataPage(num("--n").unwrap_or(1.0) as usize)),
                Some("addpage") => Some(Page::AddPage),
                Some("profiles") => Some(Page::Profiles),
                Some("newprofile") => Some(Page::NewProfile),
                Some("area") => Some(Page::Area(num("--n").unwrap_or(0.0) as usize)),
                Some("choice") => Some(Page::Choice(velo_core::setup::Opt::ALL[num("--n").unwrap_or(0.0) as usize])),
                Some("buttons") => Some(Page::Buttons),
                Some("buttonsets") => Some(Page::ButtonSets),
                Some("layersets") => Some(Page::LayerSets),
                Some("action") => Some(Page::PickAction(1)),
                Some("sensors") => Some(Page::Sensors),
                Some("battery") => Some(Page::Battery),
                Some("phone") => Some(Page::Phone),
                Some("forgetphone") => Some(Page::ForgetPhone),
                Some("music") => Some(Page::Music),
                Some("letters") => Some(Page::Letters),
                Some("sensor") => Some(Page::Sensor(velo_core::sensors::Pretend::ALL[0].0)),
                // The first of its kind on the storage chip.
                Some("ridefile") => get("--storage").and_then(|f| library::Library::new(f, |_| None).rides().first().map(|r| Page::RideFile(r.name.clone()))),
                Some("ridemap" | "routemap") => Some(Page::WayMap),
                Some("routefile") => get("--storage").and_then(|f| library::Library::new(f, |_| None).routes().iter().max_by_key(|r| r.name != velo_core::fake::DEMO_MAP).map(|r| Page::RouteFile(r.name.clone()))),
                Some("renameroute") => Some(Page::RenameRoute("Sunday loop".into(), Box::new(velo_core::keyboard::Keyboard::route("Sunday loop")))),
                Some("cell") => Some(Page::PickFigure(1, 0, None)),
                Some("startover") => Some(Page::StartOver),
                Some("name") => Some(Page::Name(Box::new(velo_core::keyboard::Keyboard::name("Road")))),
                Some("rides") => Some(Page::Rides),
                Some("endride") => Some(Page::EndRide),
                Some("place") => app.shown_place().map(Page::Place),
                Some("route") => Some(Page::Route),
                Some("whereto") => Some(Page::WhereTo),
                Some("nearby") => Some(Page::Nearby),
                Some("find") => {
                    let mut k = velo_core::keyboard::Keyboard::search();
                    k.text = get("--n").unwrap_or("").into();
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
                Some("password") => Some(Page::Password(Box::new(velo_core::keyboard::Keyboard::new("Home")))),
                _ => None,
            };
            if has("--online") {
                use velo_core::net::{NetEvent, Network};
                app.wifi_demo();
                let n = |name: &str, bars, locked| Network { name: name.into(), bars, locked };
                app.on_net(NetEvent::Networks(vec![n("Home", 4, true), n("Café Central", 3, false), n("Neighbour 5G", 1, true)]), now);
                app.on_net(NetEvent::Online { name: "Home".into() }, now);
            }
            if let Some(a) = get("--web") {
                app.set(velo_core::dev::Setting::DebugPage, true);
                app.on_net(velo_core::net::NetEvent::DebugPage(Some(a.into())), now);
            }
            // Maps that a computer is sending: kilobytes so far, and all.
            if let Some((a, b)) = get("--arriving").and_then(|v| v.split_once(',')) {
                let b = b.parse().map_err(|_| usage)?;
                app.on_net(velo_core::net::NetEvent::Arriving(Some((0, b))), now);
                app.on_net(velo_core::net::NetEvent::Arriving(Some((a.parse().map_err(|_| usage)?, b))), now + 300_000);
            }
            if let Some(n) = num("--idea") {
                app.try_page(page_idea(n as usize));
            }
            // Rows from the top, each with its height: "2:Speed/4:Map".
            if let Some(t) = get("--grid") {
                let figure = |n: &str| Figure::ALL.iter().copied().find(|f| format!("{f:?}") == n).ok_or(format!("no figure {n}"));
                let rows: Vec<(u8, Vec<Figure>)> = t.split('/').map(|r| {
                    let (h, f) = r.split_once(':').ok_or(usage)?;
                    Ok::<_, String>((h.parse().map_err(|_| usage)?, f.split(',').map(figure).collect::<Result<_, _>>()?))
                }).collect::<Result<_, _>>()?;
                app.try_page(DataPage::new(Cells::rows(&rows.iter().map(|(h, f)| (*h, &f[..])).collect::<Vec<_>>())));
            }
            // The rider's iPhone: paired, or being paired; and what it says: "--message Anna|Hello", from the app
            // "--app net.whatsapp.WhatsApp", "--call Mum". What it plays: "--music Title|Artist",
            // with "--still" if it is paused.
            if has("--phone") {
                app.trust_phone(velo_core::iphone::Pretend::known());
                app.on_phone(PhoneEvent::Up, now);
                if let Some((title, artist)) = get("--music").and_then(|m| m.split_once('|')) {
                    app.on_phone(PhoneEvent::Music(Some(Box::new(velo_core::music::Music { title: title.into(), artist: artist.into(), playing: !has("--still"), place: 83_000, rate: 0, length: Some(214_000), volume: Some(63), keys: None }))), now);
                }
            }
            if has("--quiet") {
                app.set(velo_core::dev::Setting::Quiet, true);
            }
            for name in get("--act").unwrap_or("").split(',') {
                if let Some(x) = velo_core::setup::Action::ALL.into_iter().find(|x| format!("{x:?}") == name) {
                    app.act(x, now);
                }
            }
            app.on_battery(82, false);
            app.on_millivolts(3940);
            // Six hours on the battery: a ride, and an hour with Wi-Fi.
            if has("--used") {
                let piece = |i: u8| velo_core::power::Piece { at: 0, secs: 600, from: 100 - i / 2, to: 100 - i.div_ceil(2), millivolts: 4000, charging: false, light: 55, wifi: if i < 6 { 100 } else { 0 }, bluetooth: 0, busy: 14 };
                app.power.history = (0..36).map(piece).collect();
                app.power.history[..6].iter_mut().for_each(|p| p.to = p.from.saturating_sub(1));
            }
            if let Some(f) = get("--storage") {
                // What a real storage folder holds.
                let l = std::sync::Arc::new(library::Library::new(f, |_| Some((3_827_957_760, 2_830_000_000))));
                let mut desk = library::desk::Desk::new(Some(l));
                let mut answers = vec![];
                for r in [Request::LookAtStorage, Request::Regions, Request::Outline(velo_core::regions::Region::known(get("--region").unwrap_or("corse").into()))] {
                    // Files that were fetched earlier can stand in for the internet.
                    let mut fetch = |u: &str| std::fs::read(format!("{}/{}", get("--geo").unwrap_or("."), u.rsplit('/').next().unwrap_or(""))).map_err(|e| e.to_string());
                    desk.answer(r, &mut fetch, |e| answers.push(e));
                }
                answers.into_iter().for_each(|e| app.on_net(e, now));
            }
            // Opened by touch: nothing is marked before a button is pressed.
            app.by_button = false;
            if let Some(p) = page {
                // The map of a ride or a route is opened from its page.
                let first = |ride: bool| {
                    let l = library::Library::new(get("--storage")?, |_| None);
                    if ride { l.rides().first().map(|r| Page::RideFile(r.name.clone())) } else { l.routes().first().map(|r| Page::RouteFile(r.name.clone())) }
                };
                let below = if let Page::WayMap = p { first(get("--page") == Some("ridemap")) } else { None };
                let from = below.clone().unwrap_or_else(|| p.clone());
                app.open_page(from.clone());
                let ask = match from {
                    Page::RideFile(n) => Some(velo_core::net::Request::Story(n)),
                    Page::RouteFile(n) => Some(velo_core::net::Request::LookAtRoute(n)),
                    _ => None,
                };
                if let (Some(r), Some(f)) = (ask, get("--storage")) {
                    let mut desk = library::desk::Desk::new(Some(std::sync::Arc::new(library::Library::new(f, |_| None))));
                    let mut answers = Vec::new();
                    desk.answer(r, &mut |_| Err(String::new()), |e| answers.push(e));
                    answers.into_iter().for_each(|e| app.on_net(e, now));
                }
                if below.is_some() {
                    app.open_page(Page::WayMap);
                }
                app.scroll_to(num("--scroll").unwrap_or(0.0));
            }
            // Looks for a place, or taps the rows with these names one after the other; the answers are real ones.
            if let Some(f) = get("--storage").filter(|_| has("--find") || has("--pick")) {
                let mut desk = library::desk::Desk::new(Some(std::sync::Arc::new(library::Library::new(f, |_| Some((3_827_957_760, 2_830_000_000))))));
                if let Some(w) = get("--find") {
                    app.look_for(w);
                }
                for name in core::iter::once("").chain(get("--pick").unwrap_or("").split(';')) {
                    if !name.is_empty() {
                        for _ in 0..20 {
                            if let Some((x, y)) = app.place_of(name) {
                                app.on_touch(&[(x, y)], now);
                                app.on_touch(&[], now + 60);
                                break;
                            }
                            (0..9).for_each(|i| app.on_touch(&[(100, 280 - i * 12)], now + i as u32 * 15));
                            app.on_touch(&[], now + 140);
                            now += 1000;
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
            // A download that is half done.
            if has("--progress") {
                app.get_square((265, 183), now);
                app.on_net(velo_core::net::NetEvent::Progress { done: 512, total: 1089, bytes: 2_940_000 }, now);
                app.open_page(Page::Download);
            }
            // A finger on the screen, and off again: "120,200".
            // "x,y" is a tap, "x,y,x,y" draws a finger from one place to the other.
            for p in get("--tap").unwrap_or("").split(';').filter(|p| !p.is_empty()) {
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
            if has("--search") {
                for s in 1..=3 {
                    let bluetooth = pretend.step(&app.wanted_sensors(), 0.0);
                    for e in bluetooth.into_iter().chain(air.step(app.wanted_ant(), now + s * 6000)) {
                        app.on_sensor(e, now + s * 1000);
                    }
                }
            }
            for _ in 0..num("--peek").unwrap_or(0.0) as u32 {
                app.on_touch(&[(200, 220)], now);
                app.on_touch(&[], now + 5);
            }
            if has("--locked") {
                app.act(velo_core::setup::Action::Lock, now - 5000);
                if has("--menu") {
                    app.on_button(velo_core::nrf::Button::Left, velo_core::nrf::Press::Held, now);
                    app.on_button(velo_core::nrf::Button::Left, velo_core::nrf::Press::Released, now + 1);
                    app.on_button(velo_core::nrf::Button::Left, velo_core::nrf::Press::Click, now + 2);
                }
            }
            // An update has arrived: "--update 1.0.0".
            if let Some(v) = get("--update") {
                app.on_net(velo_core::net::NetEvent::Update(Some(99)), now);
                app.ask_consent(v, "192.168.1.20", now.wrapping_sub(12_000));
            }
            if let Some(kind) = get("--upload") {
                app.ask_upload(kind == "page", 128 * 1024, "192.168.1.20", now.wrapping_sub(12_000));
            }
            if has("--visitor") {
                app.on_visitor("192.168.1.20", now);
            }
            if has("--held") {
                app.on_button(velo_core::nrf::Button::Power, velo_core::nrf::Press::Held, now);
                app.on_button(velo_core::nrf::Button::Power, velo_core::nrf::Press::Released, now + 1);
            }
            if has("--control") {
                (0..8).for_each(|i| app.on_touch(&[(120, 5 + i * 15)], now + i as u32));
                app.on_touch(&[], now + 9);
                for i in 0..num("--tile").map_or(0, |n| n as u32 + 1) {
                    app.on_button(velo_core::nrf::Button::Left, velo_core::nrf::Press::Click, now + 10 + i);
                }
            }
            for key in get("--press").unwrap_or("").split(',').filter(|k| !k.is_empty()) {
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
            if has("--pair") {
                app.pair_phone(now);
                if let Some(n) = num("--pair") {
                    app.on_phone(PhoneEvent::Near, now);
                    app.on_phone(PhoneEvent::Compare(n as u32), now.wrapping_sub(9_000));
                }
            }
            let news = |app: &mut App, n| app.on_phone(PhoneEvent::News(n), now);
            if let Some((from, text)) = get("--message").and_then(|m| m.split_once('|')) {
                let id = get("--app").map_or(0, velo_core::ancs::app_number);
                news(&mut app, News::Message { uid: 1, app: id, from: from.into(), text: text.into(), quiet: false });
            }
            if let Some(who) = get("--call") {
                news(&mut app, News::Ring { uid: 2, who: who.into(), acts: true });
            }
            if let Some(who) = get("--missed") {
                news(&mut app, News::Missed { uid: 3, who: who.into() });
            }
            // Letters that the program does not have, from the files in VELO/LETTERS of that folder.
            if let Some(f) = get("--storage") {
                let mut desk = library::desk::Desk::new(Some(std::sync::Arc::new(library::Library::new(f, |_| None))));
                let asked: Vec<Request> = std::iter::from_fn(|| app.next_request()).filter(|r| matches!(r, Request::Letters(_))).collect();
                for r in asked {
                    desk.answer(r, &mut |_| Err("no network".into()), |e| app.on_net(e, now));
                }
            }
            for _ in 0..3 {
                let t = frame(&mut app, &mut px, now);
                app.on_frame(FrameTimes { draw_us: t, send_us: 0, free: None }, now);
            }
            // Switched off, on the charger: "--charge 82"; with "--full" it has ended.
            if let Some(p) = num("--charge") {
                app.on_battery(p as u8, !has("--full"));
                app.show_charge(now);
                app.draw_charge(&mut Canvas::new(&mut px, SCREEN_W, SCREEN_H), now);
            }
            save(out, &px)
        }
        "ride" => {
            let dir = a.get(2).ok_or(usage)?;
            let r = route.as_ref().ok_or("this file has no route")?;
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
            let every = num("--every").unwrap_or(30.0) as u32;
            let (mut m, mut s, mut n_beeps, mut n) = (0.0, 0u32, 0, 0);
            while m < r.length() {
                let (p, c) = at(r, m);
                app.on_fix(fix(p, c), s * 1000);
                n_beeps += beeps(&mut app);
                if s % every == 0 {
                    frame(&mut app, &mut px, s * 1000);
                    save(&format!("{dir}/{n:05}.png"), &px)?;
                    n += 1;
                }
                m += speed;
                s += 1;
            }
            println!("{n} screens, {n_beeps} beeps, {} cues", r.cues.len());
            Ok(())
        }
        // A made-up ride along the route, saved on the storage chip like any other.
        "rode" => {
            use velo_core::log::{body, lap, point, totals, Point};
            let (l, r) = (library::Library::new(a.get(2).ok_or(usage)?, |_| Some((4 << 30, 3 << 30))), route.as_ref().ok_or("this file has no route")?);
            let (start, mut t, mut o) = (1_784_010_900, 0u32, velo_core::ride::Ride::default());
            let up = |a: f32| r.height_at(a.min(r.length() - 1.0)).unwrap_or(0.0);
            while o.metres < r.length() {
                let mut v = vec![];
                for _ in 0..30 {
                    let m = o.metres;
                    let (steep, (wave, _)) = ((up(m + 60.0) - up(m)) / 60.0, velo_core::geo::sin_cos_deg(t as f32 * 1.7));
                    let (mps, hill) = ((8.0 - 62.0 * steep + 0.5 * wave).clamp(2.6, 11.5), steep.max(0.0));
                    (o.climbed, o.fastest, o.metres, t) = (o.climbed + (up(m + mps) - up(m)).max(0.0), o.fastest.max(mps), m + mps, t + 1);
                    v.extend(body(start + t, &velo_core::sensors::Body { heart: Some((128.0 + 260.0 * hill + 4.0 * wave) as u8), cadence: Some((86.0 - 90.0 * hill + 3.0 * wave) as u8), watts: Some((205.0 + 25.0 * wave) as u16) }).into_iter().flatten());
                    v.extend(point(&Point { at: start + t, pos: at(r, m.min(r.length() - 1.0)).0, mps, height: Some(up(m)), celsius: Some(19), metres: o.metres, ..Default::default() }));
                }
                (o.moving_ms, o.elapsed_ms) = (t * 1000, t * 1000 + 412_000);
                if o.metres >= 5000.0 * (o.laps.len() + 1) as f32 {
                    v.extend(o.end_lap().map(|l| lap(start + t, l)).into_iter().flatten());
                }
                v.extend(totals(start + t, &o));
                l.append_log([&v])?;
            }
            println!("{:?}", l.end_log(true, 7200)?);
            Ok(())
        }
        "selftest" => {
            velo_core::selftest::run(&mut app, &mut px, |n, crc| println!("screen {n:2} {crc:08x}"));
            Ok(())
        }
        "replay" => {
            let r = route.as_ref().ok_or("this file has no route")?;
            let text = std::fs::read_to_string(a.get(2).ok_or(usage)?).map_err(|e| e.to_string())?;
            let value = |l: &str, k: &str| l.split_once(k).and_then(|x| x.1.split('"').next()?.parse::<f64>().ok());
            let mut pts: Vec<Pt> = text.split("<trkpt").skip(1).filter_map(|l| Some(Pt::from_lat_lon(value(l, "lat=\"")?, value(l, "lon=\"")?))).collect();
            if has("--reverse") {
                pts.reverse();
            }
            let (mut wrong, mut alarms) = (0, 0);
            let mut nav = velo_core::nav::Navigator::new(r.clone());
            let (mut left, mut off_s, mut worst_jump, mut n_beeps, mut last) = (0, 0, 0.0f32, 0, None::<velo_core::nav::Status>);
            for (i, w) in pts.windows(2).enumerate() {
                let v = w[0].units_to(w[1]) * w[1].metres_per_unit();
                let s = nav.update(w[1], Some(bearing(w[0], w[1])), v);
                app.on_fix(Fix { speed_mps: v, ..fix(w[1], bearing(w[0], w[1])) }, i as u32 * 1000);
                n_beeps += beeps(&mut app);
                if let Some(l) = last {
                    use velo_core::nav::State::*;
                    left += (l.state == On && s.state == Off) as u32;
                    off_s += (s.state == Off) as u32;
                    let bad = |s: &velo_core::nav::Status| s.state == On && s.backwards && !s.arrived;
                    wrong += bad(&s) as u32;
                    alarms += (bad(&s) && !bad(&l)) as u32;
                    if l.state == On && s.state == On && (s.along - l.along).abs() - v > worst_jump {
                        worst_jump = (s.along - l.along).abs() - v;
                    }
                }
                last = Some(s);
            }
            let s = last.ok_or("the track is empty")?;
            println!(
                "{} fixes: left the route {left} time(s), {off_s} s off it, {alarms} time(s) the wrong way for {wrong} s, largest jump {worst_jump:.0} m, {n_beeps} beeps for {} turns, ended {:?} with {:.0} m left",
                pts.len(), r.cues.len() - 1, s.state, s.remaining
            );
            Ok(())
        }
        "mapmem" => {
            let data = read(&a[1])?;
            let open = || pack::Pack::open(data).ok().and_then(|p| p.part(pack::MAP)).and_then(|m| Map::open(m).ok()).expect("a map");
            mapmem::run(open, num("--seed").unwrap_or(1.0) as u64, num("--n").unwrap_or(150.0) as u32);
            Ok(())
        }
        // The unit while it is a USB drive.
        "cable" => {
            use velo_core::cable::{Cable, Traffic};
            let mut k = Cable::new(has("--changes"), 0);
            (k.battery, k.charging) = (Some(87), Some(true));
            let kb = num("--mb").map_or(0, |m| (m * 1024.0) as u32);
            k.step(Traffic { read: kb, written: 0, errors: 0, quiet_ms: if kb > 0 { 0 } else { 9_999 }, mounted: !has("--alone"), asleep: false, ejected: false }, 0);
            if has("--ejected") {
                k.step(Traffic { read: kb, mounted: true, ejected: true, ..Default::default() }, 100);
            }
            let mut px = vec![0; SCREEN_W * SCREEN_H];
            k.draw(&mut Canvas::new(&mut px, SCREEN_W, SCREEN_H), &velo_core::font::Fonts::load(), if has("--night") { &velo_core::theme::NIGHT } else { &velo_core::theme::DAY }, 420);
            save(a.get(2).ok_or(usage)?, &px)
        }
        "logo" => {
            let mut app = App::new(vec![], None);
            app.set_version(env!("CARGO_PKG_VERSION"));
            app.show_logo();
            let ms = num("--ms").unwrap_or(1000.0) as u32;
            [0, ms].into_iter().for_each(|t| app.draw(&mut Canvas::new(&mut px, SCREEN_W, SCREEN_H), 10 + t));
            save(&a[2], &px)
        }
        // Random ways over the whole map: none may crash, take long, or need more memory than the unit has.
        "find" => {
            let files = a[1..].iter().take_while(|f| f.ends_with(".vpak"));
            let mut maps = vec![];
            for f in files.clone() {
                let m = pack::Pack::open(read(f)?).ok().and_then(|p| p.part(pack::MAP)).ok_or("no map")?;
                maps.push(Map::open_file(Box::new(find::Counted(m)), 0, m.len() as u32).map_err(|_| "no map")?);
            }
            let maps = velo_core::map::Atlas::new(maps);
            let at = get("--pos").and_then(|p| p.split_once(',')).and_then(|(a, b)| Some(Pt::from_lat_lon(a.parse().ok()?, b.parse().ok()?))).ok_or("a place")?;
            a[files.count() + 3..].iter().for_each(|w| find::find(&maps, at, w));
            Ok(())
        }
        "loops" => {
            let mut maps = vec![];
            for f in a[1..].iter().take_while(|f| !f.starts_with("--")) {
                maps.push(pack::Pack::open(read(f)?).ok().and_then(|p| p.part(pack::MAP)).and_then(|m| Map::open(m).ok()).ok_or("no map")?);
            }
            loops::run(velo_core::map::Atlas::new(maps), num("--seed").unwrap_or(1.0) as u64, num("--n").unwrap_or(8.0) as u32)
        }
        "starts" => {
            let m = pack::Pack::open(read(&a[1])?).ok().and_then(|p| p.part(pack::MAP)).and_then(|m| Map::open(m).ok()).ok_or("no map")?;
            starts::run(velo_core::map::Atlas::new(vec![m]), num("--seed").unwrap_or(1.0) as u64, num("--n").unwrap_or(8.0) as u32)
        }
        "gaps" => {
            let m = pack::Pack::open(read(&a[1])?).ok().and_then(|p| p.part(pack::MAP)).and_then(|m| Map::open(m).ok()).ok_or("no map")?;
            gaps::run(velo_core::map::Atlas::new(vec![m]), seed, num("--n").unwrap_or(8.0) as u32)
        }
        "shifted" => {
            let m = pack::Pack::open(read(&a[1])?).ok().and_then(|p| p.part(pack::MAP)).and_then(|m| Map::open(m).ok()).ok_or("no map")?;
            shifted::run(velo_core::map::Atlas::new(vec![m]), seed, num("--n").unwrap_or(8.0) as u32)
        }
        "hard" => {
            let mut maps = vec![];
            for f in a[1..].iter().take_while(|f| !f.starts_with("--")) {
                maps.push(pack::Pack::open(read(f)?).ok().and_then(|p| p.part(pack::MAP)).and_then(|m| Map::open(m).ok()).ok_or("no map")?);
            }
            hard::run(velo_core::map::Atlas::new(maps), num("--seed").unwrap_or(1.0) as u64, num("--n").unwrap_or(6.0) as u32)
        }
        "far" => {
            num("--free").inspect(|kb| memory::FREE.store((*kb as usize) << 10, std::sync::atomic::Ordering::Relaxed));
            let mut maps = vec![];
            for f in a[1..].iter().take_while(|f| !f.starts_with("--")) {
                maps.push(pack::Pack::open(read(f)?).ok().and_then(|p| p.part(pack::MAP)).and_then(|m| Map::open(m).ok()).ok_or("no map")?);
            }
            far::run(velo_core::map::Atlas::new(maps), seed, num("--n").unwrap_or(8.0) as u32, has("--back"),
                (num("--only"), num("--eager")), has("--best"), (num("--rough").unwrap_or(15.0), num("--wide").unwrap_or(1.0) as u32), lean())
        }
        "ways" => {
            num("--free").inspect(|kb| memory::FREE.store((*kb as usize) << 10, std::sync::atomic::Ordering::Relaxed));
            let m = pack::Pack::open(read(&a[1])?).ok().and_then(|p| p.part(pack::MAP)).and_then(|m| Map::open(m).ok()).ok_or("no map")?;
            let b = m.bounds;
            let atlas = velo_core::map::Atlas::new(vec![m]);
            let mut dice = fuzz::Dice((num("--seed").unwrap_or(1.0) as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
            let mut said: std::collections::BTreeMap<String, u32> = Default::default();
            let (mut most, mut slowest) = (0, 0.0f32);
            for _ in 0..num("--n").unwrap_or(100.0) as u32 {
                let mut place = |near: Option<Pt>| {
                    let k = 1000 >> dice.roll(6);
                    let (w, h) = ((b.x1 - b.x0) / 1000 * k, (b.y1 - b.y0) / 1000 * k);
                    let from = near.unwrap_or(Pt::new((b.x0 + b.x1) / 2, (b.y0 + b.y1) / 2));
                    Pt::new((from.x + dice.roll(w as u32) as i32 - w / 2).clamp(b.x0, b.x1), (from.y + dice.roll(h as u32) as i32 - h / 2).clamp(b.y0, b.y1))
                };
                let from = place(None);
                let to = place(Some(from));
                let who = velo_core::roads::Rider { at: from, course: (dice.roll(2) == 0).then(|| dice.roll(360) as f32), taste: velo_core::roads::Taste { paved: dice.roll(2) == 0, lean: velo_core::roads::Lean::ALL[dice.roll(3) as usize] } };
                let goal = if dice.roll(3) == 0 {
                    let line: Vec<(Pt, f32)> = (0..300).map(|i| (to.lerp(from, i as f32 / 400.0), i as f32 * 20.0)).collect();
                    velo_core::roads::Goal::Rejoin { ahead: line, skip: [0.0, 500.0][dice.roll(2) as usize], start: dice.roll(2) == 0 }
                } else {
                    velo_core::roads::Goal::To(to)
                };
                memory::start();
                let t = Instant::now();
                let r = velo_core::roads::find(&atlas, who, &goal, memory::room);
                (most, slowest) = (most.max(memory::peak()), slowest.max(t.elapsed().as_secs_f32()));
                *said.entry(r.map_or_else(|e| e, |_| "found".into())).or_default() += 1;
            }
            println!("at most {} KB, {:.0} ms; {said:?}", most >> 10, slowest * 1000.0);
            if has("--only") {
                return Ok(());
            }
            // The same with someone who looks around on the map meanwhile, at every scale: both share the memory.
            let screen = pack::Pack::open(read(&a[1])?).ok().and_then(|p| p.part(pack::MAP)).and_then(|m| Map::open(m).ok()).ok_or("no map")?;
            memory::start();
            let mut app = App::new(vec![screen], None);
            app.set_both(both);
            app.set_memory(memory::free);
            let (mut drawn, mut holes, mut less) = (0, 0, 0);
            let mut atlas = Some(atlas);
            memory::peak();
            most = 0;
            for i in 0..num("--n").unwrap_or(100.0) as u32 {
                let mut place = || Pt::new(b.x0 + dice.roll((b.x1 - b.x0) as u32) as i32, b.y0 + dice.roll((b.y1 - b.y0) as u32) as i32);
                let who = velo_core::roads::Rider { at: place(), course: None, taste: Default::default() };
                let to = velo_core::roads::Goal::To(place());
                // As `seek` does it.
                app.set_free(0);
                std::thread::scope(|s| {
                    let theirs = atlas.take().expect("it comes back each time");
                    let search = s.spawn(move || (velo_core::roads::find(&theirs, who, &to, memory::room), theirs));
                    while !search.is_finished() {
                        app.set_scale([1.5, 2.5, 4.0, 7.0, 7.9, 13.0, 24.0, 39.0, 48.0, 95.0][dice.roll(10) as usize]);
                        let p = Pt::new(b.x0 + dice.roll((b.x1 - b.x0) as u32) as i32, b.y0 + dice.roll((b.y1 - b.y0) as u32) as i32);
                        app.on_fix(fix(p, dice.roll(360) as f32), i * 1000);
                        frame(&mut app, &mut px, i * 1000);
                        drawn += 1;
                        holes += app.has_holes() as u32;
                    }
                    let (r, theirs) = search.join().expect("no search may crash");
                    atlas = Some(theirs);
                    less += r.is_err_and(|e| e.contains("memory")) as u32;
                });
                app.set_free(memory::free());
                most = most.max(memory::peak());
            }
            println!("with {drawn} pictures of the map meanwhile, {holes} of them with tiles missing for a moment: {less} searches without memory, at most {} KB together", most >> 10);
            if most > memory::FREE.load(std::sync::atomic::Ordering::Relaxed) { Err("too much memory".into()) } else { Ok(()) }
        }
        "way" => {
            let place = |k: &str| get(k).and_then(|p| p.split_once(',')).and_then(|(a, b)| Some(Pt::from_lat_lon(a.parse().ok()?, b.parse().ok()?))).ok_or(usage);
            let (from, to) = (place("--pos")?, place("--to")?);
            let atlas = velo_core::map::Atlas::new(vec![pack::Pack::open(read(&a[1])?).ok().and_then(|p| p.part(pack::MAP)).and_then(|m| Map::open(m).ok()).ok_or("no map")?]);
            let t = Instant::now();
            memory::start();
            let mut effort = velo_core::sketch::Effort { eager: num("--eager"), ..Default::default() };
            let r = velo_core::roads::find_and_tell(&atlas, velo_core::roads::Rider { at: from, course: num("--course"), taste: velo_core::roads::Taste { paved: has("--paved"), lean: lean() } }, &velo_core::roads::Goal::To(to), memory::room, &mut effort);
            println!("{} detail tiles, {} overview tiles, {} junctions, {} links, hurried {}, costs {:.0}", effort.tiles, effort.first, effort.junctions, effort.links, effort.hurried, effort.cost);
            let r = r?;
            println!("on {}", (0..5).map(|i| format!("{} {:.1} km", velo_core::roads::MIX_NAMES[i], r.mix[i] / 1000.0)).collect::<Vec<_>>().join(", "));
            let direct = from.units_to(to) * from.metres_per_unit() / 1000.0;
            println!("at most {} KB of memory", memory::peak() >> 10);
            println!("{:.1} km ({direct:.1} km as the crow flies), {} turns, {} points, {:.0} ms", r.length() / 1000.0, r.cues.len(), r.pts.len(), t.elapsed().as_secs_f32() * 1000.0);
            for c in r.cues.iter().take(if has("--all") { usize::MAX } else { 12 }) {
                println!("  {:6.2} km {:?} {}", r.dist[c.point as usize] / 1000.0, c.turn, c.road);
            }
            if let Some(p) = get("--gpx") {
                let pts: String = r.pts.iter().map(|p| p.to_lat_lon()).map(|(a, b)| format!("<trkpt lat=\"{a:.6}\" lon=\"{b:.6}\"></trkpt>\n")).collect();
                std::fs::write(p, format!("<gpx version=\"1.1\"><trk><trkseg>\n{pts}</trkseg></trk></gpx>\n")).map_err(|e| e.to_string())?;
            }
            let mut app = App::new(atlas, Some(r));
            app.set(Setting::NorthUp, true);
            app.set_scale(num("--mpp").unwrap_or(24.0));
            app.on_fix(fix(from, 0.0), 1000);
            frame(&mut app, &mut px, 1000);
            save(a.get(2).ok_or(usage)?, &px)
        }
        "cues" => {
            let r = route.as_ref().ok_or("this file has no route")?;
            let atlas = velo_core::map::Atlas::new(vec![pack::Pack::open(read(&a[1])?).ok().and_then(|p| p.part(pack::MAP)).and_then(|m| Map::open(m).ok()).ok_or("no map")?]);
            let t = Instant::now();
            let c = velo_core::roads::cues(&atlas, r, memory::room).ok_or("no roads there")?;
            println!("{} turns for {:.1} km in {:.0} ms; the file itself has {}", c.len(), r.length() / 1000.0, t.elapsed().as_secs_f32() * 1000.0, r.cues.len());
            c.iter().for_each(|c| println!("  {:6.2} km {:?} {}", r.dist[c.point as usize] / 1000.0, c.turn, c.road));
            Ok(())
        }
        // The same places at every scale, or only at that of --mpp, as the rider goes slowly round in a small circle.
        "bench" if get("--places").is_some() => {
            static T0: std::sync::LazyLock<Instant> = std::sync::LazyLock::new(Instant::now);
            app.set_clock(|| T0.elapsed().as_nanos() as u32);
            println!("{:28} in us: median of all, then collect, areas,    hills, roads, route, names", "place, m/px");
            for place in get("--places").unwrap_or_default().split(';') {
                let v: Vec<f64> = place.split(',').filter_map(|x| x.trim().parse().ok()).collect();
                let [la, lo] = v[..] else { return Err(usage.into()) };
                let centre = Pt::from_lat_lon(la, lo);
                for mpp in [1.5, 2.5, 4.0, 7.0, 13.0, 24.0, 48.0, 95.0].into_iter().filter(|m| num("--mpp").is_none_or(|only| only == *m)) {
                    app.set_scale(mpp);
                    let mut all: Vec<[f32; 7]> = Vec::new();
                    for i in 0..50u32 {
                        let (sin, cos) = (i as f32 / 8.0).sin_cos();
                        let k = 20.0 * mpp / centre.metres_per_unit();
                        app.on_fix(fix(Pt::new(centre.x + (sin * k) as i32, centre.y + (cos * k) as i32), i as f32 * 7.0), i * 1000);
                        let t = frame(&mut app, &mut px, i * 1000) as f32;
                        let words = app.stages().replace(',', " ");
                        let mut n = words.split_whitespace().filter_map(|w| w.parse::<f32>().ok());
                        // The first pictures read the tiles.
                        if i >= 10 {
                            all.push([t, n.next().unwrap_or(0.0), n.next().unwrap_or(0.0), n.next().unwrap_or(0.0), n.next().unwrap_or(0.0), n.next().unwrap_or(0.0), n.next().unwrap_or(0.0)]);
                        }
                    }
                    let mid = |k: usize| {
                        let mut v: Vec<f32> = all.iter().map(|a| a[k]).collect();
                        v.sort_by(f32::total_cmp);
                        v[v.len() / 2]
                    };
                    if let Some(f) = get("--last") {
                        save(f, &px)?;
                    }
                    println!("{:28} {:7.0} | {} | {}", format!("{place} {mpp}"), mid(0), (1..7).map(|k| format!("{:6.0}", mid(k))).collect::<String>(), app.drawn());
                }
            }
            Ok(())
        }
        "bench" => {
            let r = route.as_ref().ok_or("this file has no route")?;
            println!("  m/px   median ms   worst ms");
            static T0: std::sync::LazyLock<Instant> = std::sync::LazyLock::new(Instant::now);
            app.set_clock(|| T0.elapsed().as_nanos() as u32);
            for mpp in [1.5, 2.5, 4.0, 7.0, 13.0, 24.0, 48.0, 95.0] {
                app.set_scale(mpp);
                let mut t: Vec<u32> = (0..60)
                    .map(|i| {
                        let (p, c) = at(r, r.length() * i as f32 / 60.0);
                        app.on_fix(fix(p, c), i * 1000);
                        frame(&mut app, &mut px, i * 1000)
                    })
                    .collect();
                t.sort_unstable();
                println!("{mpp:6.1} {:10.2} {:10.2}   last, in us: {}", t[30] as f32 / 1000.0, t[59] as f32 / 1000.0, app.stages().replace(" ms", ""));
            }
            Ok(())
        }
        _ => Err(usage.into()),
    }
}
