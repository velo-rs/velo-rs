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
use velo_core::say;
use velo_core::search::{search, WANTED};
use velo_core::sketch::Effort;
use velo_core::zones;
use velo_core::route::{Route, Turn};

/// Enough to draw the way of a ride on this screen.
const STORY_POINTS: usize = 4000;

pub struct Desk {
    library: Option<Arc<Library>>,
    /// How much memory looking for a way may take, and looking for a place, which needs little.
    pub room: Room,
    pub small: Room,
    /// What the last search took, and the clock for it, in microseconds.
    pub effort: Effort,
    pub clock: Option<fn() -> u32>,
    /// What of the ride could not be written yet, and how often in a row that has failed.
    unwritten: (Vec<Vec<u8>>, u32),
}
/// So much of a ride waits in memory at most: about half an hour.
const MOST_UNWRITTEN: usize = 64 << 10;

/// Fetches a file from the internet.
pub type Fetch<'f> = &'f mut dyn FnMut(&str) -> Result<Vec<u8>, String>;

const NO_CHIP: &str = "The storage chip is not available";
const SAVED: &str = "The ride is saved";

impl Desk {
    pub fn new(library: Option<Arc<Library>>) -> Self {
        Self { library, room: || usize::MAX, small: || usize::MAX, effort: Effort::default(), clock: None, unwritten: Default::default() }
    }

    /// Whether this is one of the things done here.
    pub fn takes(r: &Request) -> bool {
        use Request::*;
        matches!(r, LookAtStorage | DeleteMaps(_) | DeleteRoute(_) | RenameRoute(..) | KeepPlace(..) | DeleteStockMap(_) | OpenRoute(_) | LookAtRoute(_) | Demo | Regions | Outline(_) | ForgetRegion(_) | FindWay(..) | Search(..) | Log(_) | EndRide { .. } | Unfinished | DeleteRide(_) | RideAgain(_) | TakeRides(_) | Story(_) | DeleteRegions(_) | Battery(_) | Zone(_) | Letters(_) | DeleteLetters | Hanzi | Ridden)
    }

    fn library(&self) -> Result<Arc<Library>, String> {
        self.library.clone().ok_or_else(|| NO_CHIP.into())
    }
    fn maps(&self) -> Atlas<'static> {
        self.library.as_ref().map(|l| l.atlas()).unwrap_or_default()
    }
    /// What there is on the storage. If a ride could not be saved, this is the time to try it again.
    fn storage(&self, tell: &mut impl FnMut(NetEvent)) {
        match self.library.as_ref().map_or(0, |l| l.save_ended()) {
            0 => {}
            1 => tell(NetEvent::Say(SAVED.into())),
            n => tell(NetEvent::Say(say!("{} rides are saved", n))),
        }
        tell(NetEvent::Storage(self.library.as_ref().map(|l| l.storage())));
    }
    /// Writes down the next seconds of the ride, and before them those that could not be written.
    fn write_down(&mut self, lines: Vec<u8>) -> Result<(), String> {
        // Each piece stays as it is: there may be no memory for all of them in one.
        if self.unwritten.0.iter().map(Vec::len).sum::<usize>() < MOST_UNWRITTEN {
            self.unwritten.0.push(lines);
        }
        self.unwritten.1 += 1;
        self.library().and_then(|l| l.append_log(&self.unwritten.0))?;
        self.unwritten = Default::default();
        Ok(())
    }

    /// Does it, and hands over what came of it.
    pub fn answer(&mut self, r: Request, fetch: Fetch, mut tell: impl FnMut(NetEvent)) {
        match r {
            Request::DeleteMaps(names) => {
                let mut each = told_now_and_then(&mut tell);
                let r = self.library().and_then(|l| l.delete_maps(&names, &mut |n| each(n, names.len())));
                drop(each);
                tell(NetEvent::Say(r.map_or_else(|e| e, |_| "Deleted".into())));
                self.storage(&mut tell);
            }
            Request::DeleteRoute(n) => self.delete(Kind::Route, &n, tell),
            Request::RenameRoute(from, to) => {
                match self.library().and_then(|l| l.rename_route(&from, &to)) {
                    Ok(to) => tell(NetEvent::Renamed(from, to)),
                    Err(e) => tell(NetEvent::Say(e)),
                }
                self.storage(&mut tell);
            }
            Request::KeepPlace(at, name) => match self.library().and_then(|l| l.keep_place(at, name.as_deref())) {
                Ok(l) => tell(NetEvent::Places(l)),
                // What was shown already is not so.
                Err(e) => {
                    tell(NetEvent::Say(e));
                    self.storage(&mut tell);
                }
            },
            Request::DeleteRide(n) => self.delete(Kind::Ride, &n, tell),
            Request::Log(lines) => match self.write_down(lines) {
                // It is tried again with the next seconds, and mostly that is all.
                Err(e) if self.unwritten.1 > 2 => tell(NetEvent::Say(e)),
                _ => {}
            },
            // Not worth a word on the screen.
            Request::Battery(line) => drop(self.library().and_then(|l| l.append_battery(&line))),
            Request::EndRide { keep, ahead } => {
                if !self.unwritten.0.is_empty() {
                    let _ = self.write_down(vec![]);
                    self.unwritten = Default::default();
                }
                let r = self.library().and_then(|l| l.end_log(keep, ahead));
                tell(NetEvent::Say(match r {
                    Ok(Some(_)) => SAVED.into(),
                    Ok(None) if keep => "Too short to save".into(),
                    Ok(None) => "The next ride starts from zero".into(),
                    Err(e) if keep => say!("The ride is saved later: {}", e),
                    Err(e) => e,
                }));
                self.storage(&mut tell);
            }
            Request::Unfinished => {
                let u = self.library.as_ref().and_then(|l| l.unfinished()).and_then(Unfinished::new);
                tell(NetEvent::Unfinished(u.map(Box::new)));
            }
            Request::RideAgain(name) => match self.library().and_then(|l| l.ride_as_route(&name)) {
                Ok(n) => {
                    let r = self.route(&n);
                    tell(NetEvent::Route(n, r.map(Box::new)));
                    self.storage(&mut tell);
                }
                Err(e) => tell(NetEvent::Say(e)),
            },
            Request::TakeRides(ahead) => {
                if let Ok(l) = self.library() {
                    l.zone.store(ahead, std::sync::atomic::Ordering::Relaxed);
                }
                let r = self.library().and_then(|l| l.take_rides(|i, n| tell(NetEvent::Say(say!("Copying ride {} of {}", i, n)))));
                tell(NetEvent::Say(match r {
                    Ok((n, 0)) => say!("{} rides copied", n),
                    Ok((n, bad)) => say!("{} rides copied, {} not readable", n, bad),
                    Err(e) => e,
                }));
                self.storage(&mut tell);
            }
            Request::Ridden => {
                // It is tried again when something on the storage changes.
                let (left, new) = self.library().and_then(|l| l.add_ridden()).unwrap_or_default();
                tell(NetEvent::Ridden { left, new });
            }
            Request::Story(name) => {
                let r = self.library().and_then(|l| l.story(&name, STORY_POINTS));
                tell(NetEvent::Story(name, r.map(Box::new)));
            }
            Request::LookAtRoute(name) => {
                let r = self.route(&name).map(|r| velo_core::fit::Story::of(r, STORY_POINTS));
                tell(NetEvent::Story(name, r.map(Box::new)));
            }
            Request::DeleteStockMap(n) => {
                let r = self.library().and_then(|l| l.delete_stock_map(&n));
                tell(NetEvent::Say(r.map_or_else(|e| e, |_| "Deleted".into())));
                self.storage(&mut tell);
            }
            Request::LookAtStorage => {
                match self.library.as_ref().map_or(0, |l| l.take_route_files()) {
                    0 => {}
                    1 => tell(NetEvent::Say("1 new route".into())),
                    n => tell(NetEvent::Say(say!("{} new routes", n))),
                }
                self.storage(&mut tell)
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
                self.storage(&mut tell);
            }
            Request::DeleteRegions(ids) => {
                let r = self.library().and_then(|l| l.delete_regions(&ids, &mut told_now_and_then(&mut tell)));
                tell(NetEvent::Say(r.map_or_else(|e| e, |n| if n == 1 { "One map deleted".into() } else { say!("{} maps deleted", n) })));
                self.storage(&mut tell);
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
            Request::Hanzi => tell(NetEvent::Hanzi(self.library.as_ref().and_then(|l| l.hanzi(&FACES[0])))),
            Request::DeleteLetters => {
                let r = self.library().and_then(|l| l.delete_letters(&FACES));
                tell(NetEvent::Say(r.map_or_else(|e| e, |_| "Deleted".into())));
                self.storage(&mut tell);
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
        self.storage(&mut tell);
    }

    /// Reads a route, and finds its turns on the map.
    fn route(&mut self, name: &str) -> Result<Route, String> {
        let l = self.library()?;
        let (bare, backwards) = name.strip_prefix('<').map_or((name, false), |n| (n, true));
        let mut r = l.route(bare)?;
        if backwards {
            r = r.reversed();
        }
        let maps = self.maps();
        // Where a part of the map is missing, the turns that it has already are better. So are those of the PC, which knows
        // roundabouts.
        let whole = r.pts.iter().all(|p| maps.covers(*p));
        let none = r.cues.iter().all(|c| c.turn == Turn::Arrive);
        let given = !backwards && r.cues.iter().any(|c| c.turn == Turn::Roundabout);
        if !r.settled && (none || whole && !given) {
            if let Some(cues) = roads::cues(&maps, &r, self.room) {
                (r.cues, r.settled) = (cues, whole);
                // Kept, so that it takes the time only once. With more of the map there are more turns.
                if whole && !backwards {
                    let _ = l.save_route(bare, &r);
                }
            }
        }
        Ok(self.with_heights(r))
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
            tell(NetEvent::Say(say!("Deleting {} of {}", n, all)));
        }
    }
}

#[cfg(test)]
mod tests;
