use super::*;
use velo_core::geo::Pt;
use velo_core::online::{Download, Plan};
use velo_core::storage::SquareState;

#[test]
fn wifi_keys_survive_restarts_and_are_not_program_parts() {
    let c = Chip::new("wifi-key");
    assert!(c.library().wifi_key(&[1; 32]).unwrap() == [1; 32]);
    let l = c.library();
    l.tidy();
    assert!(l.wifi_key(&[2; 32]).unwrap() == [1; 32]);
    assert!(l.program_part("wifi").is_none());
    fs::write(l.path(Program, "wifi", "key").unwrap(), [0; 8]).unwrap();
    assert!(l.wifi_key(&[3; 32]).is_err());
}

#[test]
fn its_speed_leaves_nothing_behind() {
    let c = Chip::new("speed");
    let (write, read) = c.library().speed().unwrap();
    assert!(write > 0.0 && read > 0.0);
    assert!(!c.0.join(OURS).join("speed.part").exists());
}

struct Chip(PathBuf);
impl Chip {
    /// A chip as the stock firmware leaves it.
    fn new(tag: &str) -> Self {
        let p = std::env::temp_dir().join(format!("velo-library-{}-{tag}", std::process::id()));
        let _ = fs::remove_dir_all(&p);
        fs::create_dir_all(p.join("FITS/FIT")).unwrap();
        fs::create_dir_all(p.join("MAP")).unwrap();
        fs::write(p.join("FITS/FIT/1.fit"), [1; 1000]).unwrap();
        fs::write(p.join("MAP/a.map"), [2; 5000]).unwrap();
        Chip(p)
    }
    fn library(&self) -> Library {
        Library::new(&self.0, |_| Some((4 << 30, 3 << 30)))
    }
    /// Every file outside our folder, with its content.
    fn stock(&self) -> Vec<(PathBuf, Vec<u8>)> {
        fn walk(p: &Path, out: &mut Vec<(PathBuf, Vec<u8>)>) {
            for e in fs::read_dir(p).unwrap().flatten() {
                if e.file_name() == OURS {
                    continue;
                }
                if e.path().is_dir() { walk(&e.path(), out) } else { out.push((e.path(), fs::read(e.path()).unwrap())) }
            }
        }
        let mut v = Vec::new();
        walk(&self.0, &mut v);
        v.sort();
        v
    }
}
impl Drop for Chip {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn fill(d: &mut Draft) {
    let plan = Plan::around(Pt::from_lat_lon(47.0, 11.0), 6.0);
    let route = RouteData::new("r".into(), vec![Pt::new(0, 0), Pt::new(900_000, 0)], vec![], vec![]).encode();
    let mut x = Download::new(d, plan.clone(), route, 1_797_724_800).unwrap();
    for t in &plan.tiles {
        x.put(*t, Some(&[])).unwrap();
    }
    x.finish().unwrap();
}

#[test]
fn a_map_is_made_listed_used_and_deleted_and_the_stock_files_stay() {
    let c = Chip::new("life");
    let (l, before) = (c.library(), c.stock());
    assert!(l.list().is_empty() && l.open_all().is_empty() && !c.0.join(OURS).exists(), "looking writes nothing");
    let mut d = l.create("new").unwrap();
    fill(&mut d);
    assert!(l.list().is_empty(), "not there before it is complete");
    assert_eq!(d.finish(None), Ok("Map 6 km".into()));
    let m = &l.list()[0];
    assert!((m.km.0 - 6.0).abs() < 0.1 && m.square.is_none() && m.date == 1_797_724_800, "{m:?}");
    assert_eq!(l.routes()[0].name, "Map 6 km", "a route that comes with a map gets a file of its own");
    let open = l.open_all();
    assert_eq!(open[0].name, "Map 6 km");
    let s = l.storage();
    assert_eq!(s.stock.iter().map(|f| (f.name.as_str(), f.bytes, f.files)).collect::<Vec<_>>(), [("MAP", 5000, 1), ("FITS", 1000, 1)]);
    l.delete(Map, "Map 6 km").unwrap();
    l.delete(Route, "Map 6 km").unwrap();
    assert!(l.list().is_empty() && l.routes().is_empty() && c.stock() == before);
}

#[test]
fn simultaneous_transfers_with_the_same_name_keep_separate_drafts() {
    let c = Chip::new("upload-drafts");
    let l = c.library();
    let name = "Town";
    let mut map = l.create(name).unwrap();
    fill(&mut map);
    let mut interrupted = l.create(name).unwrap();
    interrupted.write_all(b"a second upload").unwrap();
    let route = RouteData::new(name.into(), vec![Pt::new(0, 0), Pt::new(0, 900_000)], vec![], vec![]);
    l.save_route(name, &route).unwrap();
    drop(interrupted);
    assert_eq!(l.route(name).unwrap().pts, route.pts);
    assert_eq!(map.finish(Some(name)), Ok(name.into()));
    assert!(l.open(name).is_ok());
    assert_eq!(l.route(name).unwrap().pts, [Pt::new(0, 0), Pt::new(900_000, 0)]);
    assert!(fs::read_dir(c.0.join(OURS)).unwrap().flatten().all(|e| e.path().extension().is_none_or(|ext| ext != PART)));
}

#[test]
fn a_missing_draft_does_not_remove_the_previous_file() {
    let c = Chip::new("missing-draft");
    let destination = c.0.join("saved");
    fs::write(&destination, b"complete").unwrap();
    assert!(Library::place(&c.0.join("missing"), &destination).is_err());
    assert_eq!(fs::read(destination).unwrap(), b"complete");
}

#[test]
fn finishing_a_ride_keeps_an_unreadable_log_for_recovery() {
    let c = Chip::new("finish-read-failed");
    let l = c.library();
    fs::create_dir_all(l.folder(Ride)).unwrap();
    let path = l.path(Ride, LOG.0, LOG.1).unwrap();
    // What was only just begun when the power went is no ride.
    fs::write(&path, &log::HEAD[..2]).unwrap();
    assert_eq!(l.end_log(true, 0), Ok(None));
    assert!(!path.exists());
    assert_eq!(l.end_log(true, 0), Ok(None));
    // One that cannot be read for the moment is kept, even if the next ride comes to an end meanwhile.
    for n in 1..3 {
        fs::write(&path, [log::HEAD, &[n; 300][..]].concat()).unwrap();
        disk::hard_to_read(true);
        assert!(l.end_log(true, 0).unwrap_err().starts_with("Could not read the ride log"));
        assert_eq!(l.save_ended(), 0);
        disk::hard_to_read(false);
        assert_eq!(fs::read(l.path(Ride, &format!("{ENDED} 0 {n}"), LOG.1).unwrap()).unwrap()[8..], [n; 300]);
        assert!(!path.exists());
    }
    fs::write(&path, log::HEAD).unwrap();
    assert_eq!(l.end_log(false, 0), Ok(None));
    assert!(!path.exists());
}

pub fn map_of(plan: Plan, tile: &[u8], l: &Library, name: Option<&str>) -> String {
    let mut d = l.create("new").unwrap();
    let mut x = Download::new(&mut d, plan.clone(), vec![0; 4], 1).unwrap();
    for t in &plan.tiles {
        x.put(*t, Some(tile)).unwrap();
    }
    x.finish().unwrap();
    d.finish(name).unwrap()
}

#[test]
fn many_maps_are_open_at_once_and_can_be_replaced_or_deleted_meanwhile() {
    let c = Chip::new("many");
    let l = c.library();
    for i in 0..7 {
        map_of(Plan::around(Pt::from_lat_lon(47.0, 11.0 + i as f64), 3.0), &[], &l, Some(&format!("m{i}")));
    }
    let maps = l.open_all();
    assert_eq!(maps.len(), 7);
    let files: Vec<FileAt> = (0..7).map(|i| FileAt::known(&l.files, l.path(Map, &format!("m{i}"), "vpak").unwrap())).collect();
    let read = |i: usize| files[i].read_at(0, &mut [0; 4]);
    assert!((0..7).chain(0..7).all(read));
    assert!(l.files.open_now() <= OPEN_FILES);
    l.delete(Map, "m3").unwrap();
    map_of(Plan::around(Pt::from_lat_lon(47.0, 20.0), 3.0), &[], &l, Some("m4"));
    // Both have changed since they were first put there.
    assert!(!read(3) && !read(4) && read(5));
    assert!(l.open("m4").is_ok() && l.open("m3").is_err());
}

#[test]
fn a_square_keeps_its_place_in_the_grid_and_is_there_once() {
    let c = Chip::new("square");
    let l = c.library();
    let s = square_at(Pt::from_lat_lon(46.5, 10.4));
    let n = map_of(Plan::square(s), &[], &l, Some("whatever"));
    assert_eq!((n.clone(), l.list()[0].square, l.list()[0].title().to_string()), (square_name("Map", s, 0), Some(s), "Map".to_string()));
    // Renamed on a computer: afterwards the unit starts anew.
    let rename = |l: Library, from: &str, to: &str| {
        std::fs::rename(l.path(Map, &square_name(from, s, 0), "vpak").unwrap(), l.path(Map, &square_name(to, s, 0), "vpak").unwrap()).unwrap();
        c.library()
    };
    let l = rename(l, "Map", "Old name");
    map_of(Plan::square(s), &[], &l, None);
    assert_eq!(l.list().len(), 1);
    assert_eq!(l.storage().square_state(s), SquareState::Here);
    // Stopped after ten tiles, then continued in a second file, then fetched anew.
    let get = |l: &Library, plan: Plan, stop: usize, piece: u8| {
        let mut d = l.create("new").unwrap();
        let mut x = Download::new(&mut d, plan.clone(), vec![0; 4], 1).unwrap();
        plan.tiles.iter().take(stop).for_each(|t| { x.put(*t, None).unwrap(); });
        x.finish().unwrap();
        d.finish_piece(None, piece).unwrap()
    };
    get(&l, Plan::square(s), 10, 0);
    assert_eq!(l.storage().square_state(s), SquareState::Part(10));
    let l = rename(l, "Map", "New Town");
    let n = get(&l, Plan::square(s).rest(10), 5, 1);
    assert_eq!((l.storage().square_state(s), n), (SquareState::Part(15), square_name("New Town", s, 1)));
    get(&l, Plan::square(s).rest(15), 9999, 2);
    assert_eq!((l.storage().square_state(s), l.list().len()), (SquareState::Here, 3));
    get(&l, Plan::square(s), 9999, 0);
    assert_eq!(l.list().len(), 1, "a new one replaces all pieces");
}

/// Whole countries go at once, with their heights, and leave what a neighbour needs.
#[test]
fn several_regions_are_deleted_at_once() {
    let c = Chip::new("several");
    let l = c.library();
    let stock = c.stock();
    let one = |id: &str, parent: &str, package: bool| {
        let at = format!("https://download.geofabrik.de/{id}/{id}");
        let p = if package { format!(r#", "mbtiles": "{at}-shortbread-1.0.mbtiles""#) } else { String::new() };
        format!(r#"{{"properties": {{"id": "{id}", "name": "{id}", "parent": "{parent}", "urls": {{"poly": "{at}.poly"{p}}}}}}}"#)
    };
    l.save_region_list(&regions::parse_index(&[one("land", "", false), one("north", "land", true), one("south", "land", true), one("east", "", true)].join(",\n"))).unwrap();
    let outline = |id: &str, w: (f32, f32), a: f32, b: f32| Outline::parse(id, id, &format!("x\n1\n {0} {a}\n {1} {a}\n {1} {b}\n {0} {b}\nEND\nEND\n", w.0, w.1)).unwrap();
    let coast = vec![vec![vec![Pt::new(1, 1), Pt::new(9, 1), Pt::new(9, 9)]]];
    for (id, w, a, b) in [("land", (6.1, 7.5), 45.0, 46.9), ("north", (6.1, 7.5), 46.0, 46.9), ("south", (6.1, 7.5), 45.0, 46.0), ("east", (7.3, 8.5), 45.0, 45.4)] {
        let mut o = outline(id, w, a, b);
        o.water = Some(coast.clone());
        l.save_outline(&o).unwrap();
    }
    // An outline from a computer that does not know the coasts leaves those that are here.
    l.take_region(&outline("land", (6.1, 7.5), 45.0, 46.9).encode(), 0, "").unwrap();
    assert_eq!(l.whole_outline("land").unwrap().water, Some(coast));
    l.take_region(&outline("land", (6.1, 7.4), 45.0, 46.9).encode(), 0, "").unwrap();
    assert_eq!(l.whole_outline("land").unwrap().water, None, "another outline has other coasts");
    let all: BTreeSet<(u32, u32)> = l.storage().regions.iter().flat_map(|r| r.squares.clone()).collect();
    for q in &all {
        map_of(Plan::square(*q), &[], &l, None);
        l.save_heights(*q, 1, &[None, None, None, None]).unwrap();
    }
    let single = map_of(Plan::square((300, 200)), &[], &l, None);
    let s = l.storage();
    let of = |s: &Storage, id: &str| s.regions.iter().find(|r| r.id == id).cloned();
    assert_eq!((s.maps.len(), s.heights.len(), s.single().count(), s.sums.len()), (all.len() + 1, all.len(), 1, 4));
    assert!(s.sum("land").unwrap().complete && s.sum("land").unwrap().goes > s.sum("north").unwrap().goes && s.sum("north").unwrap().goes > 0);
    let east: BTreeSet<(u32, u32)> = of(&s, "east").unwrap().squares.into_iter().collect();
    let theirs = all.iter().filter(|q| !east.contains(q)).count();
    assert!(theirs > 0 && of(&s, "land").unwrap().squares.iter().any(|q| east.contains(q)));
    let (before, mut heard) = (l.version(), vec![]);
    assert_eq!(l.delete_regions(&["land".into()], &mut |n, all| heard.push((n, all))), Ok(theirs));
    assert_eq!(heard, (1..=theirs).map(|n| (n, theirs)).collect::<Vec<_>>());
    let s = l.storage();
    assert!(l.version() != before && s.regions.len() == 1 && of(&s, "east").is_some());
    assert_eq!(s.maps.iter().filter_map(|m| m.square).filter(|q| *q != (300, 200)).collect::<BTreeSet<_>>(), east);
    assert_eq!(s.heights.iter().copied().collect::<BTreeSet<_>>(), east);
    // After a restart it is the same, and the catalogue still fits.
    let again = Library::new(&c.0, |_| Some((1 << 30, 1 << 30)));
    assert_eq!(again.list(), s.maps);
    // One that is gone already is no reason to stop; the rest goes too.
    std::fs::remove_file(l.path(Map, &single, "vpak").unwrap()).unwrap();
    assert!(l.delete_regions(&["east".into(), "".into()], &mut |_, _| {}).is_ok());
    let s = l.storage();
    assert!(s.maps.is_empty() && s.regions.is_empty() && s.heights.is_empty() && c.stock() == stock);
    assert!(l.delete_maps(&["../../MAP/a".into()], &mut |_| {}).is_err() && c.stock() == stock);
    // All there is: also heights that never had a map, and the piece of a region that is not on the list.
    l.save_outline(&outline("east", (7.3, 8.5), 45.0, 45.4)).unwrap();
    map_of(Plan::square((300, 200)), &[], &l, None);
    l.save_heights((301, 200), 1, &[None, None, None, None]).unwrap();
    l.delete_regions(&["east".into(), "".into()], &mut |_, _| {}).unwrap();
    let s = l.storage();
    assert!(s.maps.is_empty() && s.regions.is_empty() && s.heights.is_empty() && c.stock() == stock);
}

/// A country that comes region by region has what its regions have.
#[test]
fn a_country_is_made_of_its_regions() {
    let c = Chip::new("country");
    let l = c.library();
    let one = |id: &str, parent: &str, package: bool| {
        let at = format!("https://download.geofabrik.de/{id}/{id}");
        let p = if package { format!(r#", "mbtiles": "{at}-shortbread-1.0.mbtiles""#) } else { String::new() };
        format!(r#"{{"properties": {{"id": "{id}", "name": "{id}", "parent": "{parent}", "urls": {{"poly": "{at}.poly"{p}}}}}}}"#)
    };
    let json = [one("land", "", false), one("north", "land", true), one("south", "land", true), one("town", "south", true), one("loop", "loop", false)].join(",\n");
    let list = regions::parse_index(&json);
    assert_eq!((list.len(), regions::packages(&list, "land").len(), regions::inside(&list, "land").len(), regions::inside(&list, "loop").len()), (5, 2, 3, 0));
    l.save_region_list(&list).unwrap();
    let outline = |id: &str, a: f32, b: f32| Outline::parse(id, id, &format!("x\n1\n 6.1 {a}\n 6.5 {a}\n 6.5 {b}\n 6.1 {b}\nEND\nEND\n")).unwrap();
    for (id, a, b) in [("land", 45.0, 46.9), ("north", 46.0, 46.9), ("south", 45.0, 46.0)] {
        l.save_outline(&outline(id, a, b)).unwrap();
    }
    let of = |s: &Storage, id: &str| s.regions.iter().find(|r| r.id == id).cloned().unwrap();
    let s = l.storage();
    assert_eq!((of(&s, "land").parts, of(&s, "north").parts, of(&s, "land").within.len(), of(&s, "north").within.len()), ((0, 2), (0, 0), 3, 0));
    let north = of(&s, "north").squares;
    for q in &north {
        map_of(Plan::square(*q), &[], &l, None);
    }
    let s = l.storage();
    let land = of(&s, "land");
    assert_eq!((land.parts, s.here("land", &land.squares).len()), ((1, 2), north.len()));
    assert!(s.complete("north", &north) && !s.complete("land", &land.squares) && land.squares.len() > north.len());
    // Once every region is here as it was downloaded, the country is without the squares that none of them has.
    let mut south = l.outline("south").unwrap();
    let sea = south.squares.iter().copied().find(|q| !north.contains(q)).unwrap();
    south.squares.retain(|q| *q != sea);
    l.save_outline(&south).unwrap();
    let (now, whole) = (of(&l.storage(), "land").squares, l.outline("land").unwrap());
    assert!(land.squares.contains(&sea) && !now.contains(&sea) && now == whole.squares && now.len() + 1 == land.squares.len());
    assert!(!whole.rings.is_empty());
    // A region nobody has the outline of cannot be complete.
    l.forget_region("north").unwrap();
    assert_eq!(of(&l.storage(), "land").parts, (0, 2));
}

#[test]
fn regions_are_kept_and_forgotten() {
    let c = Chip::new("regions");
    let l = c.library();
    assert!(l.region_list().is_none() && l.outline("us/x").is_none());
    let o = Outline::parse("us/x", "X", "x\n1\n 5 45\n 6 45\n 6 46\nEND\nEND\n").unwrap();
    l.save_outline(&o).unwrap();
    l.save_region_list(&[]).unwrap();
    assert_eq!((l.outline("us/x").unwrap().squares, l.region_list().unwrap().len()), (o.squares.clone(), 0));
    assert_eq!(l.storage().regions, [RegionFile { id: "us/x".into(), name: "X".into(), squares: o.squares, ..RegionFile::default() }]);
    l.forget_region("us/x").unwrap();
    assert!(l.storage().regions.is_empty() && l.region_list().is_some());
    assert!(l.outline("../../x").is_none() && l.forget_region("../x").is_err());
}

#[test]
fn a_route_gets_another_name() {
    let c = Chip::new("rename");
    let l = c.library();
    let p = |x: i32| velo_core::geo::Pt::from_lat_lon(47.0 + x as f64 * 0.01, 11.0);
    let r = RouteData::new("Track 1".into(), vec![p(0), p(1), p(2)], vec![], vec![]);
    for n in ["Loop", "Other", DEMO_MAP] {
        l.save_route(n, &r).unwrap();
    }
    assert_eq!(l.rename_route("Loop", " Um den See: 40 km? "), Ok("Um den See 40 km".into()));
    assert!(!l.has(Route, "Loop") && l.routes().len() == 3);
    let new = l.route("Um den See 40 km").unwrap();
    assert!(new.name == "Um den See 40 km" && new.pts == r.pts && new.cues == r.cues);
    // Only the way it is written: one file before and after, also where small and large letters are the same.
    assert_eq!(l.rename_route("Other", "OTHER"), Ok("OTHER".into()));
    assert!(l.route("OTHER").unwrap().name == "OTHER" && l.routes().len() == 3);
    assert_eq!(l.rename_route("OTHER", "OTHER"), Ok("OTHER".into()));
    // Nothing is written over, and the demo keeps its name.
    for (from, to) in [("OTHER", "um den see 40 KM"), ("OTHER", DEMO_MAP), (DEMO_MAP, "Mine"), ("gone", "x"), ("../WIFI/x", "y")] {
        assert!(l.rename_route(from, to).is_err(), "{from} to {to}");
    }
    assert_eq!(l.rename_route("OTHER", "../../x"), Ok("x".into()));
    assert_eq!(l.rename_route("x", " . "), Ok("Route".into()));
    assert!(l.routes().len() == 3 && l.has(Route, DEMO_MAP));
}

#[test]
fn a_route_is_saved_under_a_good_name() {
    let c = Chip::new("routes");
    let l = c.library();
    let r = RouteData::new("x".into(), vec![Pt::new(0, 0), Pt::new(900_000, 0)], vec![], vec![]);
    assert_eq!(l.save_route("../My: ride?", &r), Ok("My ride".into()));
    assert_eq!(l.route("My ride").unwrap().pts, r.pts);
}

#[test]
fn no_name_leads_out_of_our_folder() {
    let c = Chip::new("names");
    let (l, before) = (c.library(), c.stock());
    for n in ["../../MAP/a", "..", "", "/etc/passwd", "a/b", "a\\b", "C:x", ".hidden", "x.", " x", "a\0b", "a\nb", &"x".repeat(81)] {
        assert!(!good_name(n) && l.create(n).is_err() && l.open(n).is_err() && l.route(n).is_err(), "{n:?}");
        assert!(Kind::ALL.iter().all(|k| l.delete(*k, n).is_err() && l.read(*k, n).is_err()), "{n:?}");
    }
    assert!(good_name("Übersee 25 km (2)") && l.free_name(Map, "../a:b") == "ab");
    assert_eq!(c.stock(), before);
}

#[test]
fn of_the_stock_files_only_its_maps_can_be_deleted() {
    let c = Chip::new("stock");
    fs::write(c.0.join("MAP/map.trans"), b"names").unwrap();
    fs::create_dir_all(c.0.join("MAP/sub.map")).unwrap();
    fs::write(c.0.join("MAP/sub.map/x.map"), b"x").unwrap();
    fs::write(c.0.join("FITS/b.map"), b"x").unwrap();
    let l = c.library();
    assert_eq!(l.storage().stock_maps, [("a.map".to_string(), 5000)]);
    for n in ["map.trans", "sub.map", "sub.map/x.map", "../FITS/b.map", "../FITS/FIT/1.fit", "b.map", "", "A.MAP/../a.map"] {
        assert!(l.delete_stock_map(n).is_err(), "{n:?}");
    }
    assert_eq!(c.stock().len(), 5);
    l.delete_stock_map("a.map").unwrap();
    assert!(l.storage().stock_maps.is_empty() && c.stock().len() == 4 && !c.0.join("MAP/a.map").exists());
}

#[test]
fn uploads_are_checked_and_leave_nothing_when_they_fail() {
    let c = Chip::new("upload");
    let l = c.library();
    let mut d = l.create("a").unwrap();
    fill(&mut d);
    let good = { d.finish(Some("a")).unwrap(); fs::read(c.0.join("VELO/MAPS/a.vpak")).unwrap() };
    let send = |b: &[u8]| { let mut d = l.create("b").unwrap(); io::Write::write_all(&mut d, b).unwrap(); d.finish(Some("b")) };
    assert_eq!(send(&good), Ok("b".into()));
    assert_eq!(send(&good), Ok("b".into()), "a new version replaces the old");
    l.delete(Map, "b").unwrap();
    let mut bad = good.clone();
    *bad.last_mut().unwrap() ^= 1;
    assert_eq!(send(&bad), Err("the file is damaged".into()));
    assert_eq!(send(&good[..good.len() - 20]), Err("the file is not complete".into()));
    assert!(send(b"hello").is_err());
    assert_eq!(fs::read_dir(c.0.join("VELO/MAPS")).unwrap().count(), 1, "only the first map is there");
    // What a power cut leaves goes at the next start.
    fs::write(c.0.join("VELO/MAPS/c.part"), b"half").unwrap();
    l.tidy();
    assert_eq!(fs::read_dir(c.0.join("VELO/MAPS")).unwrap().count(), 1);
}

#[test]
fn room_is_left_for_the_stock_firmware() {
    let c = Chip::new("room");
    let l = Library::new(&c.0, |_| Some((4 << 30, KEEP_FREE + 10)));
    let mut d = l.create("x").unwrap();
    assert!(io::Write::write_all(&mut d, &[0; 11]).is_err());
    assert_eq!(Library::new(&c.0, |_| None).room(), 0);
}

#[test]
fn the_catalogue_knows_every_change() {
    let c = Chip::new("catalogue");
    let new = || Library::new(&c.0, |_| Some((4 << 30, 3 << 30)));
    let l = new();
    let put = |l: &Library, name: &str, at: (u32, u32), n: u32| {
        let mut d = l.create("x").unwrap();
        let plan = Plan::square(at);
        // The number is its date.
        let mut x = Download::new(&mut d, plan.clone(), vec![0; 4], n).unwrap();
        plan.tiles.iter().for_each(|t| assert!(x.put(*t, None).unwrap()));
        x.finish().unwrap();
        d.finish(Some(name)).unwrap()
    };
    let see = |l: &Library| l.list().into_iter().map(|m| (m.name, m.bytes, m.date)).collect::<Vec<_>>();
    let a = put(&l, "a", (270, 181), 1);
    put(&l, "b", (271, 181), 1);
    let before = see(&l);
    assert_eq!(before.len(), 2);
    let file = c.0.join(OURS).join(CATALOGUE);
    assert!(file.exists());
    // After a restart nothing is opened: even with the files gone bad, the list is the same.
    assert_eq!((see(&new()), new().open_all().len()), (before.clone(), 2));
    // Replaced by another one of the same name, also by somebody who never looked at the catalogue.
    drop(l);
    let l = new();
    put(&l, "a", (270, 181), 50);
    let after = see(&l);
    assert!(after.len() == 2 && after != before && see(&new()) == after);
    drop(l);
    let l = new();
    l.delete(Map, &a).unwrap();
    assert_eq!((see(&l).len(), see(&new()).len()), (1, 1));
    // A damaged catalogue is made again, and so is one that knows too much or too little.
    for bad in [&b"VIDX\x01rubbish"[..], b"", &fs::read(&file).unwrap()[..20]] {
        fs::write(&file, bad).unwrap();
        assert_eq!(see(&new()), see(&l));
    }
    let old = fs::read(&file).unwrap();
    put(&l, "c", (272, 181), 1);
    let two = see(&l);
    fs::write(&file, old).unwrap();
    assert_eq!(see(&new()), two);
}

/// A file as another program writes it, with the totals of a ride of ours.
fn foreign() -> Vec<u8> {
    let mut d = log::HEAD.to_vec();
    for i in 0..900u32 {
        let pos = Pt::from_lat_lon(47.2 + i as f64 * 0.00006, 11.4);
        d.extend(log::point(&log::Point { at: 1_752_480_000 + i, pos, mps: 6.5, height: Some(600.0 + i as f32 * 0.3), metres: i as f32 * 6.5, ..Default::default() }));
    }
    let mut r = velo_core::ride::Ride::default();
    (r.metres, r.moving_ms, r.elapsed_ms, r.climbed) = (5843.0, 899_000, 899_000, 269.0);
    d.extend(log::totals(1_752_480_899, &r));
    fit::write(&log::Log::decode(&d).unwrap()).unwrap()
}

#[test]
fn rides_of_the_stock_firmware_are_copied_once() {
    let c = Chip::new("stockrides");
    let l = c.library();
    let there = c.0.join(STOCK_RIDES);
    fs::remove_file(there.join("1.fit")).unwrap();
    assert!(l.take_rides(|_, _| ()).unwrap() == (0, 0) && l.rides().is_empty());
    let (plain, packed) = (foreign(), fit::pack_as_stock(&foreign()));
    let mut bad = packed.clone();
    bad[900] ^= 1;
    for (n, d) in [("1752480000.fit", &packed), ("1752490000.fit", &bad), ("1752490001.FIT", &packed[..700].to_vec()), ("notes.txt", &packed)] {
        fs::write(there.join(n), d).unwrap();
    }
    l.zone.store(7200, Relaxed);
    assert_eq!(l.stock_rides().len(), 3);
    let mut said = vec![];
    assert_eq!(l.take_rides(|i, n| said.push((i, n))).unwrap(), (1, 2));
    assert_eq!(said, [(1, 3), (2, 3), (3, 3)]);
    let r = l.rides();
    assert_eq!(r.iter().map(|r| (r.name.as_str(), r.metres, r.moving_ms, r.climbed, r.bytes)).collect::<Vec<_>>(), [("2025-07-14 10.00", 5843.0, 899_000, 269.0, plain.len() as u64)]);
    assert!(fs::read(l.path(Ride, &r[0].name, "fit").unwrap()).unwrap() == plain, "a plain file, byte for byte");
    assert!(fs::read(there.join("1752480000.fit")).unwrap() == packed, "the original stays as it is");
    let s = l.story(&r[0].name, 200).unwrap();
    assert!(s.ridden.pts.len() > 100 && s.ridden.pts.len() <= 200 && s.ridden.pts.len() == s.ridden.ele.len());
    assert!(l.stock_rides().is_empty() && l.storage().stock_rides == 0);
    // Deleted here, it does not come back; and nothing half done stays behind.
    l.delete(Ride, &r[0].name).unwrap();
    assert!(l.take_rides(|_, _| ()).unwrap() == (0, 0) && l.rides().is_empty());
    assert!(fs::read_dir(l.folder(Ride)).unwrap().flatten().all(|f| !f.file_name().to_str().unwrap().ends_with(PART)));
    // The same ride sent by hand is there once, however often it comes and however it is packed.
    for d in [&plain, &packed, &plain] {
        assert_eq!(l.add_ride(&mut d.as_slice(), d.len() as u64).unwrap(), "2025-07-14 10.00");
    }
    assert_eq!(l.rides().len(), 1);
    assert!(l.add_ride(&mut &b"GPX"[..], 3).is_err() && l.rides().len() == 1);
}

/// The files another program writes tell their totals only when read in full: that is done once.
#[test]
fn totals_of_foreign_rides_are_remembered() {
    let c = Chip::new("foreignrides");
    let l = c.library();
    let mut d = foreign();
    // Another file behind it, so that the end is not where ours has its totals.
    d.extend([0; 40]);
    fs::create_dir_all(l.folder(Ride)).unwrap();
    fs::write(l.path(Ride, "from elsewhere", "fit").unwrap(), &d).unwrap();
    let first = l.rides();
    assert_eq!((first.len(), first[0].metres), (1, 5843.0));
    let index = c.0.join(OURS).join(RIDE_INDEX);
    let t = fs::read_to_string(&index).unwrap();
    fs::write(&index, t.replace("5843", "7777")).unwrap();
    assert_eq!(l.rides()[0].metres, 7777.0, "from the list, not from the file");
    fs::write(&index, "nonsense|||\n").unwrap();
    assert_eq!(l.rides()[0].metres, 5843.0);
}

#[test]
fn the_battery_file_is_kept_short_and_read_back() {
    let t = Chip::new("battery");
    let l = Library::new(&t.0, |_| Some((4 << 30, 1 << 30)));
    assert!(l.battery(10_000).is_empty() && l.battery_file().is_none());
    let piece = |i: u32| power::Piece { at: 1_798_000_000 + i * 300, secs: 300, from: 80, to: 79, millivolts: 3900, charging: i.is_multiple_of(9), light: 55, wifi: 100, bluetooth: 0, busy: 14 };
    (0..5).for_each(|i| l.append_battery(&piece(i).line()).unwrap());
    assert_eq!(l.battery(10_000), (0..5).map(piece).collect::<Vec<_>>());
    // Only the end of it: the line that is cut does not count.
    assert_eq!(l.battery(100), [piece(3), piece(4)]);
    // A line that a restart cut off, and one with nonsense, are passed over.
    fs::write(l.battery_path(), format!("{}{}1798,300,8\n\u{fffd}\n{}", power::HEAD, piece(1).line(), piece(2).line())).unwrap();
    assert_eq!(l.battery(10_000), [piece(1), piece(2)]);
    // A long one loses its older half, and keeps its first line.
    fs::write(l.battery_path(), power::HEAD.to_string() + &(0..14_000).map(|i| piece(i).line()).collect::<String>()).unwrap();
    l.append_battery(&piece(14_000).line()).unwrap();
    let (file, all) = (fs::read_to_string(l.battery_path()).unwrap(), l.battery(1 << 20));
    assert!(file.starts_with(power::HEAD) && file.len() < 300_000, "{}", file.len());
    assert!(all.len() > 5000 && all.windows(2).all(|w| w[1].at == w[0].at + 300) && all.last() == Some(&piece(14_000)));
    l.tidy();
    assert_eq!(l.battery(1 << 20).len(), all.len());
    // Nothing more is written when the chip is full.
    assert!(Library::new(&t.0, |_| Some((4 << 30, 0))).append_battery(&piece(1).line()).is_err());
}

#[test]
fn gpx_files_copied_by_usb_become_routes() {
    let t = Chip::new("copied");
    let l = t.library();
    let dir = l.folder(Kind::Route);
    fs::create_dir_all(&dir).unwrap();
    let gpx = |n: usize| format!("<gpx><trk><trkseg>{}</trkseg></trk></gpx>", (0..n).map(|i| format!("<trkpt lat=\"{:.4}\" lon=\"6.1\"><ele>500</ele></trkpt>", 45.0 + i as f64 * 1e-3)).collect::<String>());
    fs::write(dir.join("Sunday Loop.gpx"), gpx(60)).unwrap();
    fs::write(dir.join("SHORT.GPX"), gpx(30)).unwrap();
    fs::write(dir.join("broken.gpx"), "no route at all").unwrap();
    fs::write(dir.join("._Sunday Loop.gpx"), "what a Mac leaves everywhere").unwrap();
    fs::write(dir.join("notes.txt"), "hello").unwrap();
    assert_eq!(l.take_route_files(), 2);
    assert!(l.has(Kind::Route, "Sunday Loop") && l.has(Kind::Route, "SHORT"));
    assert!(l.route("Sunday Loop").unwrap().pts.len() >= 2);
    // What was understood is gone, what was not stays under another name and is not tried again.
    assert!(!dir.join("Sunday Loop.gpx").exists() && dir.join("broken.gpx.unreadable").exists() && dir.join("notes.txt").exists());
    assert_eq!(l.take_route_files(), 0);
    // The same file once more does not replace the first.
    fs::write(dir.join("Sunday Loop.gpx"), gpx(60)).unwrap();
    assert_eq!(l.take_route_files(), 1);
    assert_eq!(l.names(Kind::Route).len(), 3);
}

/// The files in `samples/` were written by the first release, with invented contents. What riders have on their units looks like
/// that: it has to open for ever, and nothing may get lost when it is written again.
#[test]
fn what_the_first_release_has_written_still_opens() {
    use velo_core::net::Config;
    use velo_core::setup::{Action, Opt, Setup};
    let settings = include_bytes!("../samples/settings.sample");
    let (c, sealed) = Config::decode_sealed(settings).unwrap();
    assert_eq!((c.settings, c.brightness, c.code, c.route.as_str(), c.lean, c.heading, c.wifi), (0x0001_2345, 70, 123_456, "Tour du lac", 1, 1, true));
    assert_eq!((c.pin, c.recent.len(), c.recent[0].1.as_str(), c.clock), (Some(Pt::from_lat_lon(45.9, 6.13)), 1, "Café du port", Some((7200, 1_784_000_000))));
    assert_eq!((c.sensors.len(), c.sensors[0].wheel_mm, c.sensors[0].name.as_str(), sealed.network, sealed.phone), (1, 2105, "Strap", &b"sealed network"[..], &b"sealed phone"[..]));
    assert!(c.encode_sealed(sealed) == settings);
    let file = include_bytes!("../samples/setup.sample");
    let s = Setup::from_file(file).unwrap();
    assert_eq!((s.profiles.len(), s.profile().name.as_str(), s.keys[2], s.options.get(Opt::AutoLap)), (2, "Évian loop", Action::Lap, 3));
    assert!(s == c.setup && s.to_file() == file);

    let chip = Chip::new("first-release");
    let l = chip.library();
    let route = include_bytes!("../samples/route.sample");
    fs::create_dir_all(l.folder(Route)).unwrap();
    fs::create_dir_all(l.folder(Ride)).unwrap();
    fs::write(l.path(Route, "Tour du lac", "vrte").unwrap(), route).unwrap();
    fs::write(l.path(Ride, "2026-07-14 09.33", "fit").unwrap(), include_bytes!("../samples/ride.sample")).unwrap();
    fs::write(l.path(Ride, LOG.0, LOG.1).unwrap(), include_bytes!("../samples/unfinished.sample")).unwrap();
    let r = l.route("Tour du lac").unwrap();
    assert_eq!((r.pts.len(), r.cues.len(), r.cues[0].road.as_str(), r.climbing() as u32), (60, 2, "Rue de l’Église", 118));
    assert!(r.encode() == route);
    // The ride that was going on when the unit was switched off goes on, with all it had.
    let log = l.unfinished().unwrap();
    assert_eq!((log.points, log.totals.lap.metres, log.totals.lap.moving_ms), (90, 667.5, 89_000));
    let rides = l.rides();
    assert_eq!((rides.len(), rides[0].name.as_str(), rides[0].metres), (1, "2026-07-14 09.33", 2992.5));
    let s = l.story("2026-07-14 09.33", 1000).unwrap();
    assert_eq!((s.ridden.laps, s.ridden.climbed as u32, s.ridden.moving_ms), (2, 99, 399_000));
    assert!(l.ride_as_route("2026-07-14 09.33").is_ok());
}

/// A ride of some kilometres to the north from here.
fn ride_from(l: &Library, start: u32, lon: f64) -> String {
    let mut d = velo_core::log::HEAD.to_vec();
    let mut o = velo_core::ride::Ride::default();
    for i in 0..600u32 {
        o.metres = i as f32 * 8.0;
        d.extend(velo_core::log::point(&velo_core::log::Point { at: start + i, pos: Pt::from_lat_lon(45.9 + i as f64 * 72e-6, lon), mps: 8.0, height: None, celsius: None, metres: o.metres, body: Default::default() }));
    }
    o.moving_ms = 600_000;
    d.extend(velo_core::log::totals(start + 600, &o));
    l.append_log([&d[velo_core::log::HEAD.len()..]]).unwrap();
    l.end_log(true, 0).unwrap().unwrap()
}

#[test]
fn ridden_roads_follow_the_rides_on_the_storage() {
    let t = Chip::new("ridden");
    let l = t.library();
    assert_eq!(l.add_ridden(), Ok((0, false)));
    let size = |l: &Library| l.names(Ridden).iter().map(|n| fs::metadata(l.path(Ridden, n, "vrdn").unwrap()).unwrap().len()).sum::<u64>();
    let rides = [(1_784_000_000, 6.1), (1_784_100_000, 6.1), (1_784_200_000, 6.2)].map(|(at, lon)| ride_from(&l, at, lon));
    // The latest first; the one on the road of another one brings nothing new.
    assert_eq!([0; 4].map(|_| l.add_ridden().unwrap()), [(2, true), (1, true), (0, false), (0, false)]);
    let both = size(&l);
    assert_eq!(l.ridden().len(), 1);
    // The road stays as long as one of its rides does.
    l.delete(Ride, &rides[0]).unwrap();
    assert!(l.ridden().is_empty(), "nothing shows where it went");
    while l.add_ridden().unwrap().0 > 0 {}
    assert_eq!(size(&l), both);
    // With a computer, without a word to us.
    fs::remove_file(l.path(Ride, &rides[2], "fit").unwrap()).unwrap();
    assert_eq!(l.add_ridden(), Ok((0, true)));
    assert!(size(&l) < both);
    // A ride that is not in them yet leaves them alone.
    let late = ride_from(&l, 1_784_300_000, 6.3);
    let one = size(&l);
    l.delete(Ride, &late).unwrap();
    assert_eq!(size(&l), one);
    // The power went before the list was written: the same ride once more changes nothing.
    fs::remove_file(l.root.join(OURS).join("ridden.txt")).unwrap();
    assert_eq!((l.add_ridden(), size(&l)), (Ok((0, true)), one));
    // One that is damaged is passed over.
    fs::write(l.path(Ride, "2026-08-01 10.00", "fit").unwrap(), b"no ride").unwrap();
    assert_eq!((l.add_ridden(), l.add_ridden()), (Ok((0, false)), Ok((0, false))));
}
