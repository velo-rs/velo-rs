use super::*;
use velo_core::geo::Pt;
use velo_core::route::Cue;

#[test]
fn a_ride_from_its_log_to_a_route() {
    use velo_core::log::{lap, point, totals, Point};
    use velo_core::ride::{Lap, Ride};
    let dir = std::env::temp_dir().join(format!("velo-rides-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let l = Arc::new(Library::new(&dir, |_| Some((4 << 30, 3 << 30))));
    let mut d = Desk::new(Some(l.clone()));
    let mut ask = |r: Request| {
        assert!(Desk::takes(&r));
        let mut out = vec![];
        d.answer(r, &mut |_| Err("offline".into()), |e| out.push(e));
        out
    };
    assert!(matches!(ask(Request::Unfinished)[..], [NetEvent::Unfinished(None)]));
    // 14 July 2026, 07:33 UTC. Every half minute a piece, as the unit sends it.
    let start = 1_784_014_380;
    let mut ride = Ride::default();
    for part in 0..20u32 {
        let mut lines = vec![];
        for i in part * 30..(part + 1) * 30 {
            (ride.metres, ride.moving_ms, ride.elapsed_ms, ride.climbed) = (i as f32 * 8.0, i * 1000, i * 1000, i as f32 * 0.3);
            lines.extend(point(&Point { at: start + i, pos: Pt::from_lat_lon(46.0 + i as f64 * 7e-5, 7.0), mps: 8.0, height: Some(500.0 + i as f32 * 0.3), celsius: None, metres: ride.metres, ..Default::default() }));
        }
        if part == 10 {
            lines.extend(lap(start + 330, Lap { metres: 2400.0, moving_ms: 300_000, climbed: 90.0, fastest: 8.0 }));
        }
        lines.extend(totals(start + part * 30 + 29, &ride));
        assert!(ask(Request::Log(lines)).is_empty());
        if part == 15 {
            // The chip was full for a moment: part of a line.
            let mut f = std::fs::File::options().append(true).open(dir.join("VELO/RIDES/now.log")).unwrap();
            std::io::Write::write_all(&mut f, &[1, 20, 7, 7, 7]).unwrap();
        }
    }
    let u = ask(Request::Unfinished);
    assert!(matches!(&u[..], [NetEvent::Unfinished(Some(u))] if u.at == start + 599 && u.laps.len() == 1 && u.total.lap.metres == 4792.0));
    assert!(l.rides().is_empty(), "not over yet");
    l.tidy();
    let e = ask(Request::EndRide { keep: true, ahead: 7200 });
    assert!(matches!(&e[..], [NetEvent::Say(t), NetEvent::Storage(Some(s))] if t == "The ride is saved" && s.rides.len() == 1), "{e:?}");
    let r = &l.rides()[0];
    assert_eq!((r.name.as_str(), r.start, r.metres, r.moving_ms, r.climbed), ("2026-07-14 09.33", start, 4792.0, 599_000, 179.0));
    assert!(matches!(ask(Request::Unfinished)[..], [NetEvent::Unfinished(None)]));
    // Again as a route, with its heights.
    let e = ask(Request::RideAgain(r.name.clone()));
    assert!(matches!(&e[0], NetEvent::Route(n, Ok(x)) if *n == r.name && (x.length() - 4670.0).abs() < 60.0 && x.has_heights()), "{:?}", e.len());
    // One that hardly began, and one that is not wanted.
    ask(Request::Log(point(&Point { at: start, pos: Pt::from_lat_lon(46.0, 7.0), mps: 8.0, height: None, celsius: None, metres: 3.0, ..Default::default() }).to_vec()));
    assert!(matches!(&ask(Request::EndRide { keep: true, ahead: 0 })[0], NetEvent::Say(t) if t == "Too short to save"));
    assert!(matches!(&ask(Request::EndRide { keep: false, ahead: 0 })[1], NetEvent::Storage(Some(s)) if s.rides.len() == 1));
    ask(Request::DeleteRide(r.name.clone()));
    assert!(l.rides().is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_power_cut_at_any_moment_costs_no_ride() {
    use velo_core::log::{point, totals, Point, HEAD, LINE};
    let dir = std::env::temp_dir().join(format!("velo-cut-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("VELO/RIDES")).unwrap();
    let l = Library::new(&dir, |_| Some((4 << 30, 3 << 30)));
    let log = dir.join("VELO/RIDES/now.log");
    let piece = |from: u32, n: u32| {
        let mut ride = velo_core::ride::Ride::default();
        let mut v = vec![];
        for i in from..from + n {
            (ride.metres, ride.moving_ms, ride.elapsed_ms) = (i as f32 * 8.0, i * 1000, i * 1000);
            v.extend(point(&Point { at: 1_784_014_380 + i, pos: Pt::from_lat_lon(46.0 + i as f64 * 7e-5, 7.0), mps: 8.0, height: None, celsius: None, metres: ride.metres, ..Default::default() }));
        }
        v.extend(totals(1_784_014_380 + from + n - 1, &ride));
        v
    };
    let whole = [&HEAD[..], &piece(0, 30)].concat();
    // Cut while a piece was written, once at every byte. Some file systems leave the rest full of zeros.
    for cut in 0..=whole.len() {
        for zeros in [0, 7, 300] {
            std::fs::write(&log, [&whole[..cut], &vec![0; zeros][..]].concat()).unwrap();
            let before = cut.saturating_sub(HEAD.len()) / LINE;
            if let Some(u) = l.unfinished() {
                assert_eq!(u.points as usize, before.min(30));
            }
            l.append_log([piece(100, 20)]).unwrap();
            let name = l.end_log(true, 0).unwrap().expect("a ride");
            let r = velo_core::fit::read(&std::fs::read(dir.join(format!("VELO/RIDES/{name}.fit"))).unwrap(), true).unwrap();
            // Nothing but the line that was being written is missing.
            assert!(r.pts.len() >= 20 + if cut < HEAD.len() { 0 } else { before.min(30) }, "cut at {cut}, {zeros} zeros: {}", r.pts.len());
            assert!(!log.exists());
            l.delete(crate::Kind::Ride, &name).unwrap();
        }
    }
    // Cut between saving the ride and removing its log: one ride, not two.
    std::fs::write(&log, &whole).unwrap();
    l.end_log(true, 0).unwrap();
    std::fs::write(&log, &whole).unwrap();
    assert!(l.unfinished().is_none() && !log.exists() && l.rides().len() == 1);
    // Cut while the ride was being saved.
    std::fs::write(&log, [&whole[..], &piece(100, 20)].concat()).unwrap();
    std::fs::write(dir.join("VELO/RIDES/half.part"), &whole).unwrap();
    l.tidy();
    assert!(!dir.join("VELO/RIDES/half.part").exists() && l.unfinished().is_some_and(|u| u.points == 50));
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn regions_are_fetched_once_and_routes_come_back_reversed() {
    let dir = std::env::temp_dir().join(format!("velo-desk-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let l = Arc::new(Library::new(&dir, |_| Some((4 << 30, 3 << 30))));
    let mut d = Desk::new(Some(l.clone()));
    let mut asked = vec![];
    let list: String = (0..120).map(|i| format!(r#"{{"properties": {{"id": "r{i}", "name": "R {i}", "parent": "europe", "urls": {{"poly": "https://download.geofabrik.de/europe/r{i}.poly"}}}}}},"#)).collect();
    let mut fetch = |u: &str| -> Result<Vec<u8>, String> {
        asked.push(u.to_string());
        if u.ends_with(".json") { Ok(list.clone().into_bytes()) } else if u.contains("r7.") { Ok(b"x\n1\n 8.5 41.3\n 9.6 41.3\n 9.6 43.1\nEND\nEND\n".to_vec()) } else if u == SOURCE { Ok(br#"{"tiles":["https://tiles.example/{z}/{x}/{y}.pbf"]}"#.to_vec()) } else if u.starts_with("https://tiles.example/") { Ok(vec![]) } else { Err("offline".into()) }
    };
    let mut out = vec![];
    for r in [Request::Regions, Request::Regions, Request::Outline(Region::known("r7".into())), Request::Outline(Region::known("r7".into())), Request::Outline(Region::known("r8".into())), Request::LookAtStorage, Request::ForgetRegion("r7".into())] {
        assert!(Desk::takes(&r));
        d.answer(r, &mut fetch, |e| out.push(e));
    }
    // The coasts come from a few tiles of the map, once.
    let tiles = asked.iter().filter(|u| u.starts_with("https://tiles.example/")).count();
    assert!((1..=9).contains(&tiles));
    asked.retain(|u| !u.starts_with("https://tiles.example/"));
    assert_eq!(asked, [INDEX, "https://download.geofabrik.de/europe/r7.poly", SOURCE, "https://download.geofabrik.de/europe/r8.poly"]);
    assert!(matches!(&out[1], NetEvent::Regions(Ok(v)) if v.len() == 120));
    // It can be used at once, and the coasts follow; the next time they are there.
    let region = |e: &NetEvent, water: bool| matches!(e, NetEvent::Outline(Ok(o)) if o.name == "R 7" && !o.squares.is_empty() && o.water.is_some() == water);
    assert!(region(&out[2], false) && region(&out[3], true) && region(&out[4], true), "{:?}", &out[2..5]);
    assert!(matches!(&out[5], NetEvent::Outline(Err(e)) if e == "offline"));
    assert!(matches!(&out[6], NetEvent::Storage(Some(s)) if s.regions.len() == 1));
    assert!(matches!(&out[7], NetEvent::Storage(Some(s)) if s.regions.is_empty()));
    let r = Route::new("Loop".into(), vec![Pt::from_lat_lon(46.0, 7.0), Pt::from_lat_lon(46.1, 7.0)], vec![], vec![]);
    l.save_route("Loop", &r).unwrap();
    let mut got = vec![];
    for n in ["Loop", "<Loop", "None"] {
        d.answer(Request::OpenRoute(n.into()), &mut |_| Err("no".into()), |e| got.push(e));
    }
    assert!(matches!(&got[0], NetEvent::Route(n, Ok(x)) if n == "Loop" && x.pts == r.pts));
    assert!(matches!(&got[1], NetEvent::Route(n, Ok(x)) if n == "<Loop" && x.pts[0] == r.pts[1]));
    assert!(matches!(&got[2], NetEvent::Route(_, Err(_))));
    let _ = std::fs::remove_dir_all(&dir);
}

/// A chip of its own for a test, and what is asked of it.
fn asked(tag: &str) -> (std::path::PathBuf, Arc<Library>, impl FnMut(Request) -> Vec<NetEvent>) {
    let dir = std::env::temp_dir().join(format!("velo-asked-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let l = Arc::new(Library::new(&dir, |_| Some((4 << 30, 3 << 30))));
    let mut d = Desk::new(Some(l.clone()));
    (dir, l, move |r| {
        assert!(Desk::takes(&r), "{r:?}");
        let mut out = vec![];
        d.answer(r, &mut |_| Err("offline".into()), |e| out.push(e));
        out
    })
}
/// What is said of it on the screen, and in the end the storage as it is afterwards.
fn said(e: &[NetEvent]) -> (Vec<&str>, &velo_core::storage::Storage) {
    let Some((NetEvent::Storage(Some(s)), says)) = e.split_last() else { panic!("{e:?}") };
    (says.iter().map(|e| if let NetEvent::Say(t) = e { t.as_str() } else { panic!("{e:?}") }).collect(), s)
}
fn way(name: &str) -> Route {
    Route::new(name.into(), (0..30).map(|i| Pt::from_lat_lon(46.0, 7.0 + i as f64 * 0.001)).collect(), vec![], vec![])
}

const ROW: u32 = 5800;
/// A map of some tiles beside each other, brought as a file: the street "Long" goes through all of them, and in the middle
/// of each one a street "Cross" with its number.
fn streets(l: &Library, name: &str, tiles: std::ops::Range<u32>) {
    use velo_core::build::{map_head, map_head_len, Grid, TileOut};
    use velo_core::geo::{Rect, WORLD_BITS};
    use velo_core::map::{flag, Class};
    let size = 1 << (WORLD_BITS - 14);
    let g = [Grid { zoom: 14, x0: tiles.start, y0: ROW, cols: tiles.len() as u32, rows: 1 }];
    let (mut entries, mut body) = (vec![], vec![]);
    for x in tiles.clone() {
        let mut t = TileOut::default();
        for (name, line) in [("Long".into(), [(-60, 2048), (4156, 2048)]), (format!("Cross {x}"), [(2048, -60), (2048, 4156)])] {
            t.line(Class::Minor, 0, "", "", &line);
            t.line(Class::Minor, flag::LABEL, &name, "", &line);
        }
        let b = t.finish().unwrap();
        entries.push(((map_head_len(&g) + body.len()) as u32, b.len() as u32));
        body.extend(b);
    }
    let mut m = map_head(Rect { x0: tiles.start as i32 * size, y0: ROW as i32 * size, x1: tiles.end as i32 * size, y1: (ROW as i32 + 1) * size }, 0, &g, &entries);
    m.extend(body);
    let pack = velo_core::pack::build(&[(velo_core::pack::MAP, &m)]);
    let mut all = crate::parcel::head(crate::parcel::What::Map, name, pack.len() as u32);
    all.extend(pack);
    assert_eq!(l.take_parcel(&mut &all[..], all.len() as u64, &mut |_| {}), Ok(1));
}
/// A track over these places, in 4096ths of a tile, recorded a few metres beside the streets.
fn track(name: &str, line: &[(i32, i32)]) -> Route {
    let unit = 1 << (velo_core::geo::WORLD_BITS - 26);
    let mut pts = vec![];
    for w in line.windows(2) {
        let n = (w[1].0 - w[0].0).abs().max((w[1].1 - w[0].1).abs()) / 20;
        for i in 0..n {
            let at = |a: i32, b: i32, off: i32| a + (b - a) * i / n + off;
            let off = if i % 40 < 20 { 12 } else { -9 };
            pts.push(Pt::new(at(w[0].0, w[1].0, off) * unit, (ROW as i32 * 4096 + at(w[0].1, w[1].1, -off)) * unit));
        }
    }
    Route::new(name.into(), pts, vec![], vec![])
}

#[test]
fn the_turns_of_a_route_come_from_the_map_and_for_each_direction() {
    let (dir, l, mut ask) = asked("turns");
    let x = |tile: i32| tile * 4096 + 2048;
    // Along the street, up the second one that crosses it, and along that until the map of the next tiles.
    let r = track("Tour", &[(x(8500) - 1500, 2048), (x(8501), 2048), (x(8501), 700)]);
    let far = track("Far", &[(x(8500), 700), (x(8500), 2048), (x(8503), 2048), (x(8503), 3500)]);
    for r in [&r, &far] {
        l.save_route(&r.name, r).unwrap();
    }
    let mut open = |name: &str| match ask(Request::OpenRoute(name.into())).remove(0) {
        NetEvent::Route(_, Ok(r)) => r.cues.iter().map(|c| (c.turn, c.road.clone())).collect::<Vec<_>>(),
        e => panic!("{e:?}"),
    };
    let kept = |name: &str| l.route(name).map(|r| (r.settled, r.cues.len())).unwrap();
    let (left, right, end) = (|n: &str| (Turn::Left, n.to_string()), |n: &str| (Turn::Right, n.to_string()), (Turn::Arrive, String::new()));
    // Without a map there is nothing to tell.
    assert!(open("Tour").is_empty() && kept("Tour") == (false, 0));
    streets(&l, "West", 8500..8502);
    assert_eq!(open("Tour"), [left("Cross 8501"), end.clone()]);
    assert_eq!(kept("Tour"), (true, 2));
    // The other way round it is another turn into another street, and what is kept stays.
    assert_eq!(open("<Tour"), [right("Long"), end.clone()]);
    assert_eq!(kept("Tour"), (true, 2));
    // Half of the map is there: half of the turns are better than none, but that is not the last word.
    assert_eq!(open("Far"), [left("Long"), end.clone()]);
    assert_eq!(kept("Far"), (false, 0));
    streets(&l, "East", 8502..8505);
    assert_eq!(open("<Far"), [left("Long"), right("Cross 8500"), end.clone()]);
    assert_eq!(kept("Far"), (false, 0));
    assert_eq!(open("Far"), [left("Long"), right("Cross 8503"), end.clone()]);
    assert_eq!(kept("Far"), (true, 3));
    // What an earlier program has found is looked for again, what the PC says of a roundabout is not.
    let cue = |turn| Cue { point: 9, turn, exit: 2, road: "Old".into() };
    l.save_route("Tour", &Route { cues: vec![cue(Turn::Right)], ..r.clone() }).unwrap();
    assert_eq!(open("Tour"), [left("Cross 8501"), end.clone()]);
    l.save_route("Tour", &Route { cues: vec![cue(Turn::Roundabout)], ..r.clone() }).unwrap();
    assert_eq!(open("Tour"), [(Turn::Roundabout, "Old".into())]);
    assert_eq!(open("<Tour"), [right("Long"), end.clone()]);
    // Where a part of the map is missing now, those of an earlier program stay as well.
    l.delete(crate::Kind::Map, "East").unwrap();
    l.save_route("Far", &Route { cues: vec![cue(Turn::Right)], ..far.clone() }).unwrap();
    assert_eq!(open("Far"), [right("Old")]);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_route_may_be_a_fit_file_or_have_old_letters_in_it_or_an_endless_name() {
    use velo_core::log::{point, totals, Point};
    let (dir, l, mut ask) = asked("kinds");
    let routes = dir.join("VELO/ROUTES");
    std::fs::create_dir_all(&routes).unwrap();
    // The file of a ride, as another program would hand it on.
    let at = |i: u32| Point { at: 1_784_014_380 + i, pos: Pt::from_lat_lon(46.0 + i as f64 * 7e-5, 7.0), mps: 8.0, height: Some(500.0), metres: i as f32 * 8.0, ..Default::default() };
    let mut ride = velo_core::ride::Ride::default();
    (ride.metres, ride.moving_ms, ride.elapsed_ms) = (800.0, 100_000, 100_000);
    ask(Request::Log((0..100).flat_map(|i| point(&at(i))).chain(totals(at(99).at, &ride)).collect()));
    assert_eq!(said(&ask(Request::EndRide { keep: true, ahead: 0 })).0, [SAVED]);
    std::fs::copy(dir.join(format!("VELO/RIDES/{}.fit", l.rides()[0].name)), routes.join("Round the lake.FIT")).unwrap();
    // Not in UTF-8, with a name that is too long for the unit, and larger than its memory.
    let way = |name: &[u8]| {
        let points: String = (0..40).map(|i| format!("<trkpt lat=\"46.{i:03}\" lon=\"7.0\"/>")).collect();
        [b"<gpx><trk><name>", name, b"</name><trkseg>", points.as_bytes(), b"</trkseg></trk></gpx>"].concat()
    };
    std::fs::write(routes.join("Coffee.gpx"), way(b"Caf\xe9 \xe0 la gare\xc3")).unwrap();
    std::fs::write(routes.join(format!("{}.gpx", "Long ".repeat(40).trim())), way(b"long")).unwrap();
    std::fs::File::create(routes.join("Huge.gpx")).unwrap().set_len(crate::MAX_GPX as u64 + 1).unwrap();
    let e = ask(Request::LookAtStorage);
    let (says, s) = said(&e);
    let names: Vec<&str> = s.routes.iter().map(|r| r.name.as_str()).collect();
    assert_eq!((says, names.len(), names[0], names[2]), (vec!["3 new routes"], 3, "Coffee", "Round the lake"));
    assert!(names[1].starts_with("Long Long") && (50..=70).contains(&names[1].len()), "{names:?}");
    assert!(routes.join("Huge.gpx.unreadable").exists() && !routes.join("Round the lake.FIT").exists());
    for (name, points) in names.iter().zip([40, 40, 90]) {
        let e = ask(Request::OpenRoute(name.to_string()));
        let Some(NetEvent::Route(_, Ok(r))) = e.first() else { panic!("{name}: {e:?}") };
        let (start, k) = (Pt::from_lat_lon(46.0, 7.0), r.pts[0].metres_per_unit());
        assert!(r.pts.len() <= points + 10 && r.pts[0].units_to(start) * k < 20.0 && r.length() > 700.0, "{name}: {} points, {} m", r.pts.len(), r.length());
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn routes_and_rides_are_brought_renamed_opened_and_deleted() {
    use velo_core::log::{point, totals, Point};
    let (dir, l, mut ask) = asked("routes");
    // Copied there by USB, once one and once two; and something that is no route.
    let gpx = |n: usize| format!("<gpx><trk><trkseg>{}</trkseg></trk></gpx>", (0..n).map(|i| format!("<trkpt lat=\"46.{i:03}\" lon=\"7.0\"><ele>{}</ele></trkpt>", 400 + i)).collect::<String>());
    let routes = dir.join("VELO/ROUTES");
    std::fs::create_dir_all(&routes).unwrap();
    std::fs::write(routes.join("One.gpx"), gpx(50)).unwrap();
    assert_eq!(said(&ask(Request::LookAtStorage)).0, ["1 new route"]);
    for n in ["Two.GPX", "Three.gpx"] {
        std::fs::write(routes.join(n), gpx(60)).unwrap();
    }
    std::fs::write(routes.join("Bad.gpx"), "nothing").unwrap();
    let e = ask(Request::LookAtStorage);
    let (says, s) = said(&e);
    assert_eq!((says, s.routes.iter().map(|r| r.name.as_str()).collect::<Vec<_>>()), (vec!["2 new routes"], vec!["One", "Three", "Two"]));
    assert!(routes.join("Bad.gpx.unreadable").exists());
    assert!(said(&ask(Request::LookAtStorage)).0.is_empty());
    // Another name; one that is taken; and one that is not there.
    let e = ask(Request::RenameRoute("One".into(), "First/Loop".into()));
    assert!(matches!(&e[..], [NetEvent::Renamed(from, to), NetEvent::Storage(Some(_))] if from == "One" && to == "First-Loop"), "{e:?}");
    assert_eq!(said(&ask(Request::RenameRoute("Two".into(), "three".into()))).0, ["there is a route of that name already"]);
    assert_eq!(said(&ask(Request::RenameRoute("Nine".into(), "Ten".into()))).0.len(), 1);
    // Opened as it is, backwards, and one that is gone.
    let of = |e: Vec<NetEvent>| match e.into_iter().next() { Some(NetEvent::Route(n, r)) => (n, r.map(|r| r.pts)), e => panic!("{e:?}") };
    let (_, there) = of(ask(Request::OpenRoute("First-Loop".into())));
    let (name, back) = of(ask(Request::OpenRoute("<First-Loop".into())));
    assert_eq!((name.as_str(), back.unwrap().into_iter().rev().collect::<Vec<_>>()), ("<First-Loop", there.unwrap()));
    assert!(of(ask(Request::OpenRoute("One".into()))).1.is_err());
    // Only looked at: it comes back as something to look at, and nothing is ridden.
    let seen = ask(Request::LookAtRoute("First-Loop".into()));
    assert!(matches!(&seen[..], [NetEvent::Story(n, Ok(s))] if n == "First-Loop" && s.ridden.pts.len() > 20 && s.ridden.metres > 100.0), "{seen:?}");
    assert!(matches!(&ask(Request::LookAtRoute("One".into()))[..], [NetEvent::Story(_, Err(_))]));
    let e = ask(Request::DeleteRoute("Two".into()));
    assert_eq!((said(&e).0, said(&e).1.routes.len()), (vec!["Deleted"], 2));
    assert_ne!(said(&ask(Request::DeleteRoute("Two".into()))).0, ["Deleted"]);
    // The demo shows its own route, if it is there.
    assert!(matches!(ask(Request::Demo)[..], [NetEvent::Demo(None)]));
    l.save_route(DEMO_MAP, &way("Demo")).unwrap();
    assert!(matches!(&ask(Request::Demo)[..], [NetEvent::Demo(Some(r))] if r.pts.len() == 30));

    // Rides of the stock firmware: two good ones, and one that is damaged.
    let start = 1_784_014_380;
    let stock = dir.join(crate::STOCK_RIDES);
    std::fs::create_dir_all(&stock).unwrap();
    for day in 0..2 {
        let at = |i: u32| Point { at: start + day * 86_400 + i, pos: Pt::from_lat_lon(46.0 + i as f64 * 7e-5, 7.0), mps: 8.0, height: Some(500.0), metres: i as f32 * 8.0, ..Default::default() };
        let mut ride = velo_core::ride::Ride::default();
        (ride.metres, ride.moving_ms, ride.elapsed_ms) = (800.0, 100_000, 100_000);
        ask(Request::Log((0..100).flat_map(|i| point(&at(i))).chain(totals(at(99).at, &ride)).collect()));
        assert_eq!(said(&ask(Request::EndRide { keep: true, ahead: 0 })).0, [SAVED]);
        let name = l.rides()[0].name.clone();
        let d = std::fs::read(dir.join(format!("VELO/RIDES/{name}.fit"))).unwrap();
        std::fs::write(stock.join(format!("{day}.fit")), velo_core::fit::pack_as_stock(&d)).unwrap();
        assert_eq!(said(&ask(Request::DeleteRide(name))).0, ["Deleted"]);
    }
    let e = ask(Request::TakeRides(3600));
    assert_eq!((said(&e).0, said(&e).1.rides.len()), (vec!["Copying ride 1 of 2", "Copying ride 2 of 2", "2 rides copied"], 2));
    assert_eq!(said(&e).1.rides[0].name, "2026-07-15 08.33", "the time where the rider is");
    std::fs::write(stock.join("9.fit"), [7; 900]).unwrap();
    assert_eq!(said(&ask(Request::TakeRides(3600))).0, ["Copying ride 1 of 1", "0 rides copied, 1 not readable"]);
    // All about one of them, and of one that is not there.
    let name = l.rides()[0].name.clone();
    assert!(matches!(&ask(Request::Story(name.clone()))[..], [NetEvent::Story(n, Ok(s))] if *n == name && s.ridden.pts.len() > 50));
    assert!(matches!(&ask(Request::Story("none".into()))[..], [NetEvent::Story(_, Err(_))]));
    assert!(matches!(&ask(Request::RideAgain("none".into()))[..], [NetEvent::Say(_)]));
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn maps_regions_and_the_rest_are_deleted_and_the_rider_hears_of_it() {
    use velo_core::online::{square_bounds, Plan};
    let (dir, l, mut ask) = asked("maps");
    let square = |name: &str, x: u32| crate::tests::map_of(Plan::square((x, 181)), &[], &l, Some(name));
    let names: Vec<String> = (264..270).map(|x| square("Map", x)).collect();
    // Two regions beside each other.
    let outline = |id: &str, squares: &[u32]| {
        let b = square_bounds((squares[0], 181));
        Outline { id: id.into(), name: id.into(), rings: vec![vec![Pt::new(b.x0, b.y0), Pt::new(b.x1, b.y0), Pt::new(b.x1, b.y1)]], squares: squares.iter().map(|x| (*x, 181)).collect(), water: None }
    };
    l.save_outline(&outline("west", &[264, 265])).unwrap();
    l.save_outline(&outline("east", &[266])).unwrap();
    l.save_outline(&outline("north", &[269])).unwrap();
    let e = ask(Request::DeleteRegions(vec!["west".into()]));
    assert_eq!((said(&e).0, said(&e).1.maps.len(), said(&e).1.regions.len()), (vec!["2 maps deleted"], 4, 2));
    assert_eq!(said(&ask(Request::DeleteRegions(vec!["east".into()]))).0, ["One map deleted"]);
    // Off the list, but its map stays.
    let e = ask(Request::ForgetRegion("north".into()));
    assert_eq!((said(&e).0.len(), said(&e).1.maps.len(), said(&e).1.regions.len()), (0, 3, 0));
    assert_eq!(said(&ask(Request::ForgetRegion("north".into()))).0.len(), 1, "it is not there any more");
    let e = ask(Request::DeleteMaps(names[3..5].to_vec()));
    assert_eq!((said(&e).0, said(&e).1.maps.len()), (vec!["Deleted"], 1));
    assert_ne!(said(&ask(Request::DeleteMaps(vec!["../x".into()]))).0, ["Deleted"]);
    // Whoever deletes hundreds hears every second how far it is.
    let mut told = vec![];
    let mut tell = |e: NetEvent| told.push(e);
    let mut each = told_now_and_then(&mut tell);
    each(1, 300);
    std::thread::sleep(std::time::Duration::from_millis(950));
    each(2, 300);
    each(3, 300);
    drop(each);
    assert!(matches!(&told[..], [NetEvent::Say(t)] if t == "Deleting 2 of 300"), "{told:?}");
    // One of the stock firmware's maps, and nothing else of it.
    std::fs::create_dir_all(dir.join(crate::STOCK_MAPS)).unwrap();
    std::fs::write(dir.join(crate::STOCK_MAPS).join("a.map"), [0; 9]).unwrap();
    assert_eq!(said(&ask(Request::DeleteStockMap("a.map".into()))).0, ["Deleted"]);
    assert_eq!(said(&ask(Request::DeleteStockMap("a.map".into()))).0, ["there is no such map"]);
    assert_eq!(said(&ask(Request::DeleteLetters)).0, ["Deleted"]);
    // A line about the battery is not worth a word.
    let piece = velo_core::power::Piece { at: 1_784_014_380, secs: 300, from: 90, to: 89, ..Default::default() };
    assert!(ask(Request::Battery(piece.line())).is_empty() && l.battery(1000) == [piece]);
    // The rider's own places. What is not known is not written over.
    let home = Pt::from_lat_lon(46.0, 7.0);
    let e = ask(Request::KeepPlace(home, Some("Home".into())));
    assert!(matches!(&e[..], [NetEvent::Places(p)] if p.len() == 1 && p[0].1 == "Home"), "{e:?}");
    assert!(matches!(&ask(Request::LookAtStorage)[..], [NetEvent::Storage(Some(s))] if s.places.as_ref().is_some_and(|p| p.len() == 1)));
    let file = dir.join("VELO/places.csv");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "latitude,longitude,name\n46.000000,7.000000,Home\n");
    std::fs::remove_file(&file).unwrap();
    std::fs::create_dir(&file).unwrap();
    let e = ask(Request::KeepPlace(home, Some("Work".into())));
    assert!(matches!(&e[..], [NetEvent::Say(_), NetEvent::Storage(Some(s))] if s.places.is_none()), "{e:?}");
    std::fs::remove_dir(&file).unwrap();
    assert!((0..8).all(|i| matches!(&ask(Request::KeepPlace(Pt::from_lat_lon(40.0 + i as f64, 7.0), Some("x".into())))[..], [NetEvent::Places(_)])));
    let e = ask(Request::KeepPlace(home, None));
    assert!(matches!(&e[..], [NetEvent::Places(p)] if p.len() == 7), "{e:?}");
    // The time zone, from the borders that come with the web page. Without it there is no answer.
    let zurich = Pt::from_lat_lon(47.37, 8.54);
    assert!(ask(Request::Zone(zurich)).is_empty());
    let borders = include_bytes!("../../../../tools/zones.bin");
    l.save_program_part("page", &[&b"name and version"[..], &(borders.len() as u32).to_le_bytes(), borders, b"page"].concat()).unwrap();
    assert!(matches!(&ask(Request::Zone(zurich))[..], [NetEvent::Zone(z)] if zones::ZONES[*z as usize].0 == "Paris"));
    // Letters that nobody has a file for.
    assert!(matches!(&ask(Request::Letters(Signs(vec!["\u{4e00}".into()])))[..], [NetEvent::Letters(d)] if d.0.len() == 1 && d.0[0].1.is_none()));
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn without_a_chip_everything_is_answered_all_the_same() {
    let mut d = Desk::new(None);
    let mut ask = |r: Request| {
        let mut out = vec![];
        d.answer(r, &mut |_| Err("offline".into()), |e| out.push(e));
        out
    };
    let n = || String::from("x");
    let region = || Region::known(n());
    for r in [Request::DeleteMaps(vec![n()]), Request::DeleteRoute(n()), Request::RenameRoute(n(), n()), Request::DeleteStockMap(n()), Request::ForgetRegion(n()), Request::DeleteRegions(vec![n()]),
        Request::DeleteRide(n()), Request::KeepPlace(Pt::default(), Some(n())), Request::TakeRides(0), Request::EndRide { keep: true, ahead: 0 }, Request::DeleteLetters] {
        let e = ask(r.clone());
        assert!(matches!(&e[..], [NetEvent::Say(t), NetEvent::Storage(None)] if t.contains(NO_CHIP)), "{r:?}: {e:?}");
    }
    assert!(matches!(&ask(Request::RideAgain(n()))[..], [NetEvent::Say(_)]));
    assert!(matches!(ask(Request::LookAtStorage)[..], [NetEvent::Storage(None)]));
    assert!(matches!(ask(Request::Unfinished)[..], [NetEvent::Unfinished(None)]));
    assert!(matches!(ask(Request::Demo)[..], [NetEvent::Demo(None)]));
    assert!(matches!(&ask(Request::OpenRoute(n()))[..], [NetEvent::Route(_, Err(_))]));
    assert!(matches!(&ask(Request::Story(n()))[..], [NetEvent::Story(_, Err(_))]));
    assert!(matches!(&ask(Request::Regions)[..], [NetEvent::Regions(Err(_))]));
    assert!(matches!(&ask(Request::Outline(region()))[..], [NetEvent::Outline(Err(_))]));
    assert!(matches!(&ask(Request::Letters(Signs(vec![n()])))[..], [NetEvent::Letters(d)] if d.0[0].1.is_none()));
    assert!(ask(Request::Battery(n())).is_empty() && ask(Request::Zone(Pt::default())).is_empty());
    // What is not done here is left to others.
    assert!(!Desk::takes(&Request::Scan) && ask(Request::Scan).is_empty());
}
