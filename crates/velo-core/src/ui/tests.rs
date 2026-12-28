//! What the tests of the app have in common. The tests themselves are in files by subject.
use crate::net::Whole;
use crate::storage::SquareState;
use super::*;
use crate::setup::Action;
use crate::control::Item;
use crate::figures::Figure;
use crate::nav::State;
use crate::nrf::Press;
use crate::regions::Outline;
use crate::route::Turn;
use crate::pages::Act;
use crate::setup::{key_set, page_idea, Opt, PAGE_IDEAS};
use crate::storage::{Folder, MapFile, RegionFile, RideFile, RouteFile};
use crate::{SCREEN_H, SCREEN_W};
use alloc::vec;

mod map;
mod network;
mod ride;
mod screens;
mod setup;

fn app() -> App<'static> {
    let pts = (0..200).map(|i| Pt::from_lat_lon(45.0 + i as f64 * 1e-4, 6.0)).collect();
    let mut a = App::new(vec![], Some(Route::new("R".into(), pts, vec![], vec![])));
    a.set_opt(Opt::Record, 1);
    a.saved = a.config();
    a
}

/// Without a route; the ride begins by itself.
pub(crate) fn free() -> App<'static> {
    let mut a = App::new(vec![], None);
    a.set_opt(Opt::Record, 1);
    a.saved = a.config();
    a
}

/// Taps this button in the open control centre.
pub(crate) fn tile(a: &mut App, x: Item, now: u32) {
    if a.middle_of(x).is_none() {
        swipe(a, (120, 310), (120, 200), now - 200);
    }
    let (x, y) = a.middle_of(x).unwrap();
    tap(a, x, y, now);
}

fn on_map(a: &App) -> bool {
    a.page().has(Figure::Map)
}

fn map_target(a: &App, which: MapButton) -> (i32, i32) {
    let (_, (x, y, w, h)) = a.map_controls(a.map_area()).targets().find(|(b, _)| *b == which).unwrap();
    (x + w / 2, y + h / 2)
}

pub(crate) fn tap(a: &mut App, x: i32, y: i32, now: u32) {
    a.on_touch(&[(x, y)], now);
    a.on_touch(&[], now + 60);
}

pub(crate) fn riding() -> App<'static> {
    let mut a = app();
    a.on_fix(Fix { pos: Some(Pt::from_lat_lon(45.01, 6.0)), speed_mps: 6.0, course: Some(40.0), ..Fix::default() }, 0);
    a
}

pub(crate) fn swipe(a: &mut App, from: (i32, i32), to: (i32, i32), now: u32) {
    for i in 0..=8 {
        a.on_touch(&[(from.0 + (to.0 - from.0) * i / 8, from.1 + (to.1 - from.1) * i / 8)], now + i as u32 * 15);
    }
    a.on_touch(&[], now + 140);
}

/// Taps the row with this name on the open page, scrolling to it if need be.
pub(crate) fn choose(a: &mut App, name: &str, now: u32) {
    for step in 0..30 {
        if let Some((x, y)) = a.place_of(name) {
            return tap(a, x, y, now + step * 200);
        }
        swipe(a, (100, 280), (100, 180), now + step * 200);
    }
    panic!("no row {name}");
}

pub(crate) fn requests(a: &mut App) -> Vec<Request> {
    core::iter::from_fn(|| a.next_request()).filter(|r| !matches!(r, Request::Zone(_))).collect()
}

/// The same once things have calmed down, when the settings are written.
fn later(a: &mut App) -> Vec<Request> {
    if a.unsaved.is_some() {
        a.save_settings();
    }
    requests(a)
}

pub(crate) fn some_regions() -> Vec<Region> {
    crate::regions::parse_index(r#"{"features":[{"properties":{"id":"europe","name":"Europe","urls":{"poly":"https://download.geofabrik.de/europe.poly"}}},{"properties":{"id":"france","parent":"europe","name":"France","urls":{"poly":"https://download.geofabrik.de/europe/france.poly"}}},{"properties":{"id":"corse","parent":"france","name":"Corse","urls":{"poly":"https://download.geofabrik.de/europe/france/corse.poly"}}}]}"#)
}

fn corsica() -> Outline {
    Outline::parse("corse", "Corse", "none\n1\n   8.5 41.3\n   9.6 41.3\n   9.6 43.1\n   8.5 43.1\nEND\nEND\n").unwrap()
}

pub(crate) fn stored() -> Storage {
    let m = |name: &str| MapFile { share: 0, name: name.into(), bytes: 5_400_000, km: (25.0, 25.0), date: 1_797_724_800, square: crate::storage::square_of(name).map(|s| s.0), part: 0 };
    let r = |name: &str| RouteFile { name: name.into(), km: 24.2, climb: Some(1840.0) };
    Storage {
        total: 3_800_000_000,
        free: 2_800_000_000,
        maps: vec![m("Innsbruck 25 km"), m(DEMO_MAP), m("Bastia 9-269-189")],
        routes: vec![r("Loop"), r(DEMO_MAP)],
        rides: vec![RideFile { name: "2026-07-14 09.31".into(), bytes: 90_000, start: 1_784_000_000, metres: 43_200.0, moving_ms: 6_000_000, climbed: 512.0 }],
        regions: vec![RegionFile { id: "corse".into(), name: "Corse".into(), squares: corsica().squares, ..RegionFile::default() }],
        stock: vec![Folder { name: "MAP".into(), bytes: 892_000_000, files: 4 }],
        stock_maps: vec![("mars_italy.map".into(), 299_000_000)],
        version: 7,
        ..Storage::default()
    }
}

pub(crate) fn ride_on(a: &mut App, from: u32, seconds: u32, mps: f32) {
    for t in from..from + seconds {
        let f = Fix { pos: Some(Pt::from_lat_lon(45.0 + t as f64 * mps as f64 / 111_200.0, 6.5)), speed_mps: mps, course: Some(0.0), time_s: Some(36_000 + t), day: Some(20_649), ..Fix::default() };
        a.on_fix(f, t * 1000);
        a.tick(t * 1000 + 500);
    }
}

/// On the way north: so many metres from the start, at this time.
pub(crate) fn north(metres: f64, at: u32, mps: f32) -> Fix {
    Fix { pos: Some(Pt::from_lat_lon(45.0 + metres / 111_200.0, 6.5)), speed_mps: mps, course: Some(0.0), time_s: Some(at % 86_400), day: Some(at / 86_400), ..Fix::default() }
}
