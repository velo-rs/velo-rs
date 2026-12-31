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
//! sim effort FOLDER [--from N] [--n N] [--save OUT.fit]     the training figures of recorded rides, to compare with those of another program
//! sim ridden RIDES FOLDER [--n N]          the roads of recorded rides, as on the unit
//! sim bench DATA.vpak                      how long frames take here, per scale
mod again;
mod along;
mod args;
mod bench;
mod effort;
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
mod stops;
mod mapmem;
mod ground;
mod lean;
mod memory;
mod monkey;
mod pictures;
mod real;
mod ridden;
mod shot;
mod store;
mod there;
mod turns;
mod ways;
mod whole;

use args::{fix, read, Args, Unit, USAGE};
use pictures::save;
use std::time::Instant;
use velo_core::dev::Setting;
use velo_core::geo::{bearing, Pt};
use velo_core::map::{Atlas, Map};
use velo_core::net::Request;
use velo_core::nmea::Fix;
use velo_core::pages::Page;
use velo_core::raster::Canvas;
use velo_core::route::Route;
use velo_core::ui::App;
use velo_core::{pack, SCREEN_H, SCREEN_W};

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

/// How many beeps the unit was asked for since the last call.
fn beeps(app: &mut App) -> u32 {
    std::iter::from_fn(|| app.next_request()).filter(|r| matches!(r, Request::Play(_))).count() as u32
}

fn at(r: &Route, m: f32) -> (Pt, f32) {
    let i = r.dist.partition_point(|&d| d <= m).clamp(1, r.pts.len() - 1);
    let span = (r.dist[i] - r.dist[i - 1]).max(0.01);
    (r.pts[i - 1].lerp(r.pts[i], ((m - r.dist[i - 1]) / span).clamp(0.0, 1.0)), bearing(r.pts[i - 1], r.pts[i]))
}

/// What does as the unit does, for as long as one likes. All that they take from the memory is looked at.
const TESTS: [&str; 20] = ["monkey", "again", "real", "there", "stops", "turns", "fuzz", "loops", "starts", "far", "ways", "gaps", "shifted", "hard", "climb", "ride", "rode", "bends", "long", "lean"];
fn main() -> Result<(), String> {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let above = std::env::var("PLAIN").ok().and_then(|k| k.parse::<usize>().ok()).map(|k| k << 10);
    if above.is_none() && !a.first().is_some_and(|x| TESTS.contains(&x.as_str())) {
        return run(&Args(a));
    }
    memory::watch(above.unwrap_or(memory::PLAIN));
    if let Some(n) = std::env::var("REFUSE").ok().and_then(|n| n.parse().ok()) {
        memory::EVERY.store(n, std::sync::atomic::Ordering::Relaxed);
    }
    run(&Args(a)).and(memory::seen())
}
/// One command.
fn run(a: &Args) -> Result<(), String> {
    match a.command() {
        "" => Err(USAGE.into()),
        // Without a map.
        "pace" => along::pace(a.word(1)?),
        "whole" => whole::run(&a.0[1..8.min(a.0.len())], a.get("--stop").and_then(|n| n.parse().ok()), !a.has("--no-index")),
        "lean" => lean::run(a.word(1)?, a.0.get(2).and_then(|n| n.parse().ok()).unwrap_or(60)),
        "again" => again::run(a.seed(), a.n(40), a.num("--only").map(|n| n as u32)),
        "turns" => turns::run(&a.0),
        "real" => real::run(a.word(1)?, a.word(2)?, a.num("--from").map_or(0, |n| n as usize), a.n(1000) as usize),
        "ridden" => ridden::run(a.word(1)?, a.word(2)?, a.n(10_000) as usize),
        "effort" => effort::run(a.word(1)?, a.num("--from").map_or(0, |n| n as usize), a.n(10_000) as usize, a.get("--save")),
        "stops" => stops::run(a.word(1)?, a.word(2)?, a.num("--from").map_or(0, |n| n as usize), a.n(1000) as usize),
        "there" => there::run(a.word(1)?, a.word(2)?, a.num("--from").map_or(0, |n| n as usize), a.n(1000) as usize),
        "long" => fuzz::long(a.0.get(1).and_then(|h| h.parse().ok()).unwrap_or(72)),
        "icons" => pictures::icons(a.word(1)?, a.has("--night")),
        "takerides" => store::take_rides(a),
        "heights" => store::heights(a),
        "cable" => pictures::cable(a),
        "logo" => pictures::logo(a),
        // With the maps of all files that are named.
        "find" => ways::find_places(a),
        "loops" => loops::run(a.atlas()?, a.seed(), a.n(8)),
        "hard" => hard::run(a.atlas()?, a.seed(), a.n(6)),
        "far" => {
            a.num("--free").inspect(|kb| memory::FREE.store((*kb as usize) << 10, std::sync::atomic::Ordering::Relaxed));
            far::run(a.atlas()?, a.seed(), a.n(8), a.has("--back"), (a.num("--only"), a.num("--eager")), a.has("--best"), (a.num("--rough").unwrap_or(15.0), a.num("--wide").unwrap_or(1.0) as u32), a.lean())
        }
        // With one map.
        "starts" => starts::run(Atlas::new(vec![a.map()?]), a.seed(), a.n(8)),
        "gaps" => gaps::run(Atlas::new(vec![a.map()?]), a.seed(), a.n(8)),
        "shifted" => shifted::run(Atlas::new(vec![a.map()?]), a.seed(), a.n(8)),
        "mapmem" => {
            let data = read(a.word(1)?)?;
            let open = || pack::Pack::open(data).ok().and_then(|p| p.part(pack::MAP)).and_then(|m| Map::open(m).ok()).expect("a map");
            mapmem::run(open, a.seed(), a.n(150));
            Ok(())
        }
        _ => with_route(a),
    }
}
/// A command that needs the map and the route of a file.
fn with_route(a: &Args) -> Result<(), String> {
    let (maps, route) = a.maps_and_route()?;
    let steps = a.num("--steps").unwrap_or(20_000.0) as u32;
    let needed = |r: Option<Route>| r.ok_or("a map with a route is needed".to_string());
    match a.command() {
        "bends" => return along::bends(a, route),
        "cues" => return along::cues(a, route),
        "rode" => return along::rode(a, route),
        "fuzz" => return fuzz::run(read(a.word(1)?)?, needed(route)?, a.get("--samples"), a.seed(), steps),
        "climb" => return climb::run(maps, needed(route)?, a.word(2)?, climb::Rider { watts: a.num("--watts").unwrap_or(230.0), kg: a.num("--kg").unwrap_or(85.0) }),
        "monkey" => {
            let folder = std::path::PathBuf::from(format!("{}/monkey-{}", a.get("--storage").unwrap_or("out"), a.seed()));
            return monkey::run(a.word(1)?, folder, a.get("--samples"), a.seed(), steps);
        }
        _ => {}
    }
    let u = &mut Unit::new(a, maps, route)?;
    match a.command() {
        "live" => run_live(a, u),
        "shot" => shot::shot(a, u),
        "ride" => along::ride(a, u),
        "replay" => along::replay(a, u),
        "way" => ways::way(a, u),
        "ways" => ways::ways(a, u),
        "bench" if a.has("--places") => bench::places(a, u),
        "bench" => bench::route(u),
        "selftest" => {
            velo_core::selftest::run(&mut u.app, &mut u.px, |n, crc| println!("screen {n:2} {crc:08x}"));
            Ok(())
        }
        _ => Err(USAGE.into()),
    }
}
fn run_live(a: &Args, u: &mut Unit) -> Result<(), String> {
    let (r, speed) = (u.route.take().filter(|_| a.has("--gps")), u.speed);
    let port = a.get("--port").and_then(|p| p.parse().ok()).unwrap_or(8123);
    let folder = a.get("--storage").unwrap_or("out/storage").to_string();
    live::run(a.0.get(1).filter(|n| !n.starts_with("--")).map(|s| s.as_str()), a.has("--online"), port, &folder, move |s| {
        let r = r.as_ref()?;
        let (p, c) = at(r, (s as f32 * speed) % r.length());
        // The clock of the computer. If it stood still, nothing of the ride would be recorded.
        let t = std::time::SystemTime::UNIX_EPOCH.elapsed().map_or(0, |d| d.as_secs() as u32);
        Some(Fix { time_s: Some(t % 86_400), day: Some(t / 86_400), ..fix(p, c, speed) })
    })
}
