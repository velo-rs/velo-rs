//! Answers what the screens ask for and what takes longer than they can wait: reading routes, looking for ways
//! over the roads, the list of regions, deleting. The unit and the simulator run it on their network thread.
use crate::{Kind, Library};
use std::sync::atomic::Ordering::Relaxed;
use std::sync::Arc;
use velo_core::fake::DEMO_MAP;
use velo_core::heights::Heights;
use velo_core::letters::{Drawn, Signs, FACES};
use velo_core::log::Unfinished;
use velo_core::map::Atlas;
use velo_core::net::{NetEvent, Request};
use velo_core::online::{read_source, SOURCE};
use velo_core::regions::{parse_index, Outline, Region, INDEX};
use velo_core::roads::{self, Room};
use velo_core::search::{search, WANTED};
use velo_core::sketch::Effort;
use velo_core::zones;
use velo_core::route::{Route, Turn};

/// Enough to draw the way of a ride on this screen.
const STORY_POINTS: usize = 1500;

pub struct Desk {
    library: Option<Arc<Library>>,
    /// How much memory looking for a way may take, and looking for a place, which needs little.
    pub room: Room,
    pub small: Room,
    /// What the last search took, and the clock for it, in microseconds.
    pub effort: Effort,
    pub clock: Option<fn() -> u32>,
}

/// Fetches a file from the internet.
pub type Fetch<'f> = &'f mut dyn FnMut(&str) -> Result<Vec<u8>, String>;

const NO_CHIP: &str = "The storage chip is not available";

impl Desk {
    pub fn new(library: Option<Arc<Library>>) -> Self {
        Self { library, room: || usize::MAX, small: || usize::MAX, effort: Effort::default(), clock: None }
    }

    /// Whether this is one of the things done here.
    pub fn takes(r: &Request) -> bool {
        use Request::*;
        matches!(r, LookAtStorage | DeleteMaps(_) | DeleteRoute(_) | RenameRoute(..) | DeleteStockMap(_) | OpenRoute(_) | Demo | Regions | Outline(_) | ForgetRegion(_) | FindWay(..) | Search(..) | Log(_) | EndRide { .. } | Unfinished | DeleteRide(_) | RideAgain(_) | TakeRides(_) | Story(_) | DeleteRegions(_) | Battery(_) | Zone(_) | Letters(_) | DeleteLetters)
    }

    fn library(&self) -> Result<Arc<Library>, String> {
        self.library.clone().ok_or_else(|| NO_CHIP.into())
    }
    fn maps(&self) -> Atlas<'static> {
        self.library.as_ref().map(|l| l.atlas()).unwrap_or_default()
    }
    fn storage(&self) -> NetEvent {
        NetEvent::Storage(self.library.as_ref().map(|l| l.storage()))
    }

    /// Does it, and hands over what came of it.
    pub fn answer(&mut self, r: Request, fetch: Fetch, mut tell: impl FnMut(NetEvent)) {
        match r {
            Request::DeleteMaps(names) => {
                let mut each = told_now_and_then(&mut tell);
                let r = self.library().and_then(|l| l.delete_maps(&names, &mut |n| each(n, names.len())));
                drop(each);
                tell(NetEvent::Say(r.map_or_else(|e| e, |_| "Deleted".into())));
                tell(self.storage());
            }
            Request::DeleteRoute(n) => self.delete(Kind::Route, &n, tell),
            Request::RenameRoute(from, to) => {
                match self.library().and_then(|l| l.rename_route(&from, &to)) {
                    Ok(to) => tell(NetEvent::Renamed(from, to)),
                    Err(e) => tell(NetEvent::Say(e)),
                }
                tell(self.storage());
            }
            Request::DeleteRide(n) => self.delete(Kind::Ride, &n, tell),
            Request::Log(lines) => {
                if let Err(e) = self.library().and_then(|l| l.append_log(&lines)) {
                    tell(NetEvent::Say(e));
                }
            }
            // Not worth a word on the screen.
            Request::Battery(line) => drop(self.library().and_then(|l| l.append_battery(&line))),
            Request::EndRide { keep, ahead } => {
                let r = self.library().and_then(|l| l.end_log(keep, ahead));
                tell(NetEvent::Say(match r {
                    Ok(Some(_)) => "The ride is saved".into(),
                    Ok(None) if keep => "Too short to save".into(),
                    Ok(None) => "The next ride starts from zero".into(),
                    Err(e) => e,
                }));
                tell(self.storage());
            }
            Request::Unfinished => {
                let u = self.library.as_ref().and_then(|l| l.unfinished()).and_then(Unfinished::new);
                tell(NetEvent::Unfinished(u.map(Box::new)));
            }
            Request::RideAgain(name) => match self.library().and_then(|l| l.ride_as_route(&name)) {
                Ok(n) => {
                    let r = self.route(&n);
                    tell(NetEvent::Route(n, r.map(Box::new)));
                    tell(self.storage());
                }
                Err(e) => tell(NetEvent::Say(e)),
            },
            Request::TakeRides(ahead) => {
                if let Ok(l) = self.library() {
                    l.zone.store(ahead, std::sync::atomic::Ordering::Relaxed);
                }
                let r = self.library().and_then(|l| l.take_rides(|i, n| tell(NetEvent::Say(format!("Copying ride {i} of {n}")))));
                tell(NetEvent::Say(match r {
                    Ok((n, 0)) => format!("{n} rides copied"),
                    Ok((n, bad)) => format!("{n} rides copied, {bad} not readable"),
                    Err(e) => e,
                }));
                tell(self.storage());
            }
            Request::Story(name) => {
                let r = self.library().and_then(|l| l.story(&name, STORY_POINTS));
                tell(NetEvent::Story(name, r.map(Box::new)));
            }
            Request::DeleteStockMap(n) => {
                let r = self.library().and_then(|l| l.delete_stock_map(&n));
                tell(NetEvent::Say(r.map_or_else(|e| e, |_| "Deleted".into())));
                tell(self.storage());
            }
            Request::LookAtStorage => {
                match self.library.as_ref().map_or(0, |l| l.take_route_files()) {
                    0 => {}
                    1 => tell(NetEvent::Say("1 new route".into())),
                    n => tell(NetEvent::Say(format!("{n} new routes"))),
                }
                tell(self.storage())
            }
            Request::OpenRoute(name) => {
                let r = self.route(&name);
                tell(NetEvent::Route(name, r.map(Box::new)));
            }
            Request::Demo => {
                let r = self.route(DEMO_MAP).ok();
                tell(NetEvent::Demo(r.map(Box::new)));
            }
            Request::Regions => {
                let r = self.regions(fetch);
                tell(NetEvent::Regions(r));
            }
            Request::Outline(r) => {
                let r = self.outline(&r, fetch);
                let bare = r.as_ref().ok().filter(|o| o.water.is_none()).cloned();
                tell(NetEvent::Outline(r.map(Box::new)));
                // The coasts take longer, and without them it can be used already.
                if let Some(o) = bare.and_then(|o| self.coasts(o, fetch).ok()) {
                    tell(NetEvent::Outline(Ok(Box::new(o))));
                }
            }
            Request::ForgetRegion(id) => {
                if let Err(e) = self.library().and_then(|l| l.forget_region(&id)) {
                    tell(NetEvent::Say(e));
                }
                tell(self.storage());
            }
            Request::DeleteRegions(ids) => {
                let r = self.library().and_then(|l| l.delete_regions(&ids, &mut told_now_and_then(&mut tell)));
                tell(NetEvent::Say(r.map_or_else(|e| e, |n| if n == 1 { "One map deleted".into() } else { format!("{n} maps deleted") })));
                tell(self.storage());
            }
            Request::FindWay(id, who, goal, ticket) => {
                if !ticket.wanted() {
                    return;
                }
                let room = self.room;
                let mut effort = Effort { clock: self.clock, ..Effort::default() };
                let r = roads::find_while_wanted(&self.maps(), who, &goal, room, &mut effort, ticket.clone());
                // Keep the square out of the stored search statistics.
                let missing = effort.missing.take();
                self.effort = effort;
                if ticket.wanted() {
                    let r = r.map(|r| self.with_heights(r));
                    if let Some(square) = missing {
                        tell(NetEvent::MapGap(id, square));
                    }
                    tell(NetEvent::Way(id, r.map(Box::new)));
                }
            }
            Request::Letters(signs) => {
                let none = |s: Signs| Drawn(s.0.into_iter().map(|g| (g, None)).collect());
                tell(NetEvent::Letters(match &self.library {
                    Some(l) => crate::letters::draw(l, &FACES, signs),
                    None => none(signs),
                }));
            }
            Request::DeleteLetters => {
                let r = self.library().and_then(|l| l.delete_letters(&FACES));
                tell(NetEvent::Say(r.map_or_else(|e| e, |_| "Deleted".into())));
                tell(self.storage());
            }
            Request::Zone(p) => {
                // The borders come with the web page, behind the name and the version.
                let find = || {
                    let d = self.library().ok()?.program_part("page")?;
                    let at = d.windows(5).position(|w| w == b"VZON\x01")?.checked_sub(4)?;
                    zones::find(zones::split(&d[at..]).0?, p)
                };
                if let Some(z) = find() {
                    tell(NetEvent::Zone(z));
                }
            }
            Request::Search(id, from, what) => {
                let room = self.small;
                let wanted = || WANTED.load(Relaxed) == id;
                if wanted() {
                    let l = search(&self.maps(), from, &what, room, &wanted, |l| tell(NetEvent::Found(id, l, false)));
                    if wanted() && room() < velo_core::search::ENOUGH {
                        tell(NetEvent::Cramped(id));
                    }
                    tell(NetEvent::Found(id, l, true));
                }
            }
            _ => {}
        }
    }

    fn delete(&mut self, kind: Kind, name: &str, mut tell: impl FnMut(NetEvent)) {
        let r = self.library().and_then(|l| l.delete(kind, name));
        tell(NetEvent::Say(r.map_or_else(|e| e, |_| "Deleted".into())));
        tell(self.storage());
    }

    /// Reads a route. One that has no turns gets them, if there is a map of where it goes.
    fn route(&mut self, name: &str) -> Result<Route, String> {
        let l = self.library()?;
        let (bare, backwards) = name.strip_prefix('<').map_or((name, false), |n| (n, true));
        let mut r = l.route(bare)?;
        if r.cues.iter().all(|c| c.turn == Turn::Arrive) {
            let room = self.room;
            if let Some(cues) = roads::cues(&self.maps(), &r, room) {
                r.cues = cues;
                // Kept, so that it takes the time only once.
                let _ = l.save_route(bare, &r);
            }
        }
        let r = self.with_heights(r);
        Ok(if backwards { r.reversed() } else { r })
    }
    /// A route without heights gets those of the ground, where they are known.
    fn with_heights(&self, mut r: Route) -> Route {
        if let Some(l) = self.library.as_ref().filter(|_| !r.has_heights() && r.pts.len() > 1) {
            let mut h = Heights::new(l.heights_along(&r.pts));
            if let Some(z) = h.along(&r.pts, &r.dist) {
                r.ele = z.iter().map(|z| (z * 10.0) as i32).collect();
            }
        }
        r
    }

    pub fn regions(&mut self, fetch: Fetch) -> Result<Vec<Region>, String> {
        let l = self.library()?;
        if let Some(v) = l.region_list() {
            return Ok(v);
        }
        self.new_regions(fetch)
    }
    /// The list as it is now: the server moves its files now and then.
    pub fn new_regions(&mut self, fetch: Fetch) -> Result<Vec<Region>, String> {
        let l = self.library()?;
        let v = parse_index(&String::from_utf8_lossy(&fetch(INDEX)?));
        if v.len() < 100 {
            return Err("The list was not understood".into());
        }
        l.save_region_list(&v)?;
        Ok(v)
    }

    pub fn outline(&mut self, r: &Region, fetch: Fetch) -> Result<Outline, String> {
        let l = self.library()?;
        if let Some(o) = l.outline(&r.id) {
            return Ok(o);
        }
        let known = if r.has_files() { r.clone() } else { self.regions(fetch)?.into_iter().find(|x| x.id == r.id).ok_or("This region is not in the list")? };
        let t = fetch(&known.outline_url())?;
        let o = Outline::parse(&known.id, &known.name, &String::from_utf8_lossy(&t)).ok_or("The outline was not understood")?;
        l.save_outline(&o)?;
        Ok(o)
    }
    /// The same outline with the sea around it. That is fetched once, from the server of the single map squares.
    pub fn coasts(&mut self, mut o: Outline, fetch: Fetch) -> Result<Outline, String> {
        let l = self.library()?;
        let json = fetch(SOURCE)?;
        let json = String::from_utf8_lossy(&json);
        let (url, _) = read_source(&json).ok_or("The map server's answer was not understood")?;
        let mut c = velo_core::mvt::Converter::default();
        let mut got = Vec::new();
        for t in o.coast_tiles() {
            let d = fetch(&url.replace("{z}", &t.0.to_string()).replace("{x}", &t.1.to_string()).replace("{y}", &t.2.to_string()))?;
            got.push((t, c.water(&d).map_err(|_| "The coasts were not understood")?));
        }
        o.set_water(got.iter().map(|(t, a)| (*t, a)));
        // With all of its squares: those in the sea are left out on reading.
        let mut whole = l.whole_outline(&o.id).ok_or("The outline is gone")?;
        whole.water = o.water.clone();
        l.save_outline(&whole)?;
        Ok(o)
    }
}

/// Says every second how far the deleting of many maps is.
fn told_now_and_then(tell: &mut impl FnMut(NetEvent)) -> impl FnMut(usize, usize) + '_ {
    let mut last = std::time::Instant::now();
    move |n, all| {
        if last.elapsed().as_millis() > 900 {
            last = std::time::Instant::now();
            tell(NetEvent::Say(format!("Deleting {n} of {all}")));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use velo_core::geo::Pt;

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
                l.append_log(&piece(100, 20)).unwrap();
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
}
