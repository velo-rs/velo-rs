//! What the pages of the navigation, of saved routes and of a place say.
use crate::lang::{sense, tr};
use super::*;

impl App<'_> {
    /// The road to turn into. The sign beside it says which way; only a road without a name needs that in words.
    fn turn_text(n: &Navigator, i: usize) -> String {
        let c = &n.route.cues[i];
        let t = match c.turn {
            Turn::Straight => "Straight on",
            Turn::SlightLeft => "Slightly left",
            Turn::Left => "Left",
            Turn::SharpLeft => "Sharp left",
            Turn::SlightRight => "Slightly right",
            Turn::Right => "Right",
            Turn::SharpRight => "Sharp right",
            Turn::UTurn => "Turn round",
            Turn::Roundabout => return say!("Exit {}  {}", c.exit, c.road).trim_end().into(),
            Turn::Arrive => return sense("Finish", "place").into(),
        };
        if c.road.is_empty() { tr(t).into() } else { c.road.clone() }
    }
    pub(super) fn navigation_page(&self) -> Vec<Row> {
        let u = self.units();
        if self.guide().is_none() {
            return self.goal_rows(&Page::WhereTo);
        }
        let mut v = vec![go("Where to?", String::new(), Page::WhereTo).with(Mark::Icon(Icon::Navigate))];
        let turns = |n: &Navigator| go("Turns", format!("{}", n.route.cues.iter().filter(|c| c.turn != Turn::Arrive).count()), Page::Turns);
        if let Some(w) = &self.finder.way {
            let (what, stop) = match &w.aim {
                Aim::Back => (tr("Back to the route"), "End detour"),
                Aim::Start => (tr("To the route start"), "End detour"),
                Aim::Around(_) => (tr("Detour"), "End detour"),
                Aim::Place(_, name) => (place_name(name), "Stop navigation"),
            };
            v.push(line(what.into()));
            v.push(turns(&w.nav));
            v.push(go("Whole route", String::new(), Page::WayMap));
            if matches!(w.aim, Aim::Place(..)) && !self.in_demo() {
                v.push(self.stops_row());
            }
            if !self.finder.trip.ahead.is_empty() {
                v.push(button("Skip stop", true, Act::SkipStop));
            }
            v.push(button(stop, true, Act::DropWay));
            let left = w.nav.status().map_or(w.nav.route.length(), |s| s.remaining);
            v.push(info("Distance left", u.distance(left)));
            if let Some(m) = self.to_last().filter(|_| !self.finder.trip.ahead.is_empty()) {
                v.push(info("To the last stop", u.distance(m)));
            }
            if let Some(t) = self.arrival().filter(|_| matches!(w.aim, Aim::Place(..))) {
                v.push(info("Arrival", t));
            }
            if let Some(up) = w.nav.status().map_or(w.nav.climbing(), |s| s.climb_left) {
                v.push(info("Climbing left", u.height(up)));
            }
            if w.nav.route.coverage_limited {
                self.paragraph(&mut v, "Long detour. Check nearby maps for gaps.");
            }
            if matches!(w.aim, Aim::Place(..)) && w.nav.status().is_some_and(|s| s.state == State::Off) {
                v.push(button("Recalculate", self.finder.search.is_none(), Act::Seek(w.aim.clone())));
            }
        }
        let Some(n) = &self.nav else { return v };
        let r = &n.route;
        v.push(line(r.name.clone()));
        let state = n.status().map(|s| s.state);
        if self.pos.is_some() && !self.on_a_way() {
            match state {
                Some(State::On) => v.push(button("Avoid closed road", true, Act::Seek(Aim::Around(CLOSED_M)))),
                Some(State::Off | State::Joining) if self.not_begun() => {
                    let idle = self.finder.search.is_none();
                    v.push(button("Route to start", idle, Act::Seek(Aim::Start)));
                    v.push(button("Join nearest point", idle, Act::Seek(Aim::Back)));
                }
                Some(State::Off | State::Joining) => v.push(button("Rejoin route", self.finder.search.is_none(), Act::Seek(Aim::Back))),
                _ => {}
            }
        }
        if !self.on_a_way() {
            v.push(turns(n));
            v.push(go("Whole route", String::new(), Page::WayMap));
        }
        v.push(button("Stop navigation", true, Act::DropRoute));
        v.push(info("Length", u.length(r.length())));
        if let Some(up) = n.climbing() {
            v.push(info("Climbing", u.height(up)));
        }
        if n.round.is_some() {
            v.push(info("Loop ends", if n.renewed > n.rounds { "Where you began" } else { "At its start" }.into()));
            if n.renewed > n.rounds {
                v.push(button("End at route start", true, Act::AsDrawn));
            }
        }
        v.push(button("Restart route", true, Act::Restart));
        let mine = self.route_name.trim_start_matches('<');
        if !mine.is_empty() {
            v.push(button("Reverse route", true, Act::Ride(mine.into(), mine == self.route_name)));
        }
        let (ok, why) = (self.previewing() || self.can_preview(), if self.in_demo() { "" } else { "Riding" });
        v.push(row(if self.previewing() { "Stop preview" } else { "Preview route" }, if ok { "" } else { why }, Kind::Button(ok), Act::Preview));
        let missing = self.route_squares().len();
        v.push(go("Route maps", if missing == 0 { "Downloaded".into() } else { say!("{} missing", missing) }, Page::RouteMaps));
        v
    }
    pub(super) fn turns_page(&self) -> Vec<Row> {
        let u = self.units();
        let Some(n) = self.guide() else { return vec![] };
        let along = n.status().map_or(0.0, |s| s.along);
        (0..n.route.cues.len())
            .map(|i| (i, n.route.dist[n.route.cues[i].point as usize] - along))
            .filter(|x| x.1 >= 0.0)
            .map(|(i, d)| row(&Self::turn_text(n, i), u.distance(d), Kind::Info, Act::ShowTurn(i)).with(Mark::Icon(n.route.cues[i].turn.into())))
            .collect()
    }
    pub(super) fn routes_page(&self) -> Vec<Row> {
        let u = self.units();
        let Some(s) = &self.storage else { return vec![text("Storage unavailable.")] };
        let mut v = Vec::new();
        if s.routes.is_empty() {
            v.push(text("No saved routes."));
        }
        // The rider's own come first.
        let demo = |r: &&crate::storage::RouteFile| r.name == DEMO_MAP;
        for r in s.routes.iter().filter(|r| !demo(r)).chain(s.routes.iter().filter(demo)) {
            // Short, so that there is room for the name; the climbing is on the next page.
            let t = if self.in_use(&r.name) { "In use".into() } else if r.km < 10.0 { u.length(r.km * 1000.0) } else { u.distance(r.km * 1000.0) };
            v.push(go("", t, Page::RouteFile(r.name.clone())).named(&r.name));
        }
        if self.nav.is_some() {
            v.push(button("Stop navigation", true, Act::DropRoute));
        }
        self.paragraph(&mut v, "To add GPX or FIT files, open Settings > Web page.");
        v
    }
    pub(super) fn route_file_page(&self, name: &str) -> Vec<Row> {
        let u = self.units();
        let Some(r) = self.storage.iter().flat_map(|s| &s.routes).find(|r| r.name == *name) else {
            return vec![text("Route unavailable.")];
        };
        let used = self.in_use(name);
        let mut v = vec![line(name.into()), main("Start route", true, Act::Ride(name.into(), false))];
        self.picture_row(&mut v);
        let mut facts = vec![("Length", u.length(r.km * 1000.0))];
        // A file without heights gets them from the terrain when it is read.
        let read = self.story.as_ref().filter(|s| s.name == *name).and_then(|s| s.what.as_ref().ok()).map(|s| s.ridden.climbed).filter(|c| *c > 0.0);
        facts.extend(r.climb.or(read).map(|c| ("Climbing", u.height(c))));
        v.extend(crate::story::grid(&[facts]));
        self.heights_row(&mut v);
        v.push(button("Ride in reverse", true, Act::Ride(name.into(), true)));
        // The demo is found by its name.
        if name != DEMO_MAP {
            v.push(go("Rename", String::new(), Page::RenameRoute(name.into(), Box::new(Keyboard::route(name)))));
        }
        v.push(row("Delete route", if used { "In use" } else { "" }, Kind::Button(!used), Act::Open(Page::DeleteRoute(name.into()))));
        v
    }
    pub(super) fn delete_route_page(&self, name: &str) -> Vec<Row> {
        let mut v = vec![line(name.into())];
        answers(&mut v, "Cancel", "Delete route", true, Act::DeleteRoute(name.into()));
        v
    }
    pub(super) fn place_page(&self, p: Pt) -> Vec<Row> {
        let u = self.units();
        let away = self.pos.map(|q| q.units_to(p) * q.metres_per_unit());
        let name = if self.pin == Some(p) && !self.in_demo() { "Marked place" } else { "Place on the map" };
        let mut v = vec![];
        if let Some(d) = away {
            v.push(info("From here", u.distance(d)));
        }
        let choose = if self.adding_stop() { "Add stop" } else { "Navigate here" };
        v.push(row(choose, "", Kind::Main(true), Act::WayTo(p, name.into(), String::new())));
        if !self.in_demo() {
            v.push(button("Mark location", self.pin != Some(p), Act::Mark(Some(p))));
            if let Some(q) = self.pin.filter(|q| *q != p) {
                v.push(go("Marked place", self.pos.map_or(String::new(), |x| u.distance(x.units_to(q) * x.metres_per_unit())), Page::Place(q)));
            }
            if self.pin.is_some() {
                v.push(button("Remove marker", true, Act::Mark(None)));
            }
        }
        v.extend(self.save_row(p, ""));
        let s = square_at(p);
        v.push(go("Map here", if self.map.maps.covers(p) { "Downloaded".into() } else { "Missing".into() }, Page::Square(s)));
        v
    }

    /// What has to do with a route, a way or a place.
    pub(super) fn perform_route(&mut self, a: Act, now: u32) {
        match a {
            Act::Preview => {
                if self.previewing() {
                    self.stop_preview();
                } else {
                    self.start_preview();
                    self.back(true);
                }
            }
            Act::Restart => {
                self.restart_route();
                self.back(true);
            }
            Act::ShowTurn(i) => {
                if let Some(n) = self.guide() {
                    let p = n.route.pts[n.route.cues[i].point as usize];
                    self.show_place(p, now);
                    self.back(true);
                }
            }
            Act::Ride(name, backwards) => {
                self.request_route(&if backwards { format!("<{name}") } else { name });
                self.back(true);
            }
            Act::DropRoute => {
                self.drop_route();
                self.back(true);
            }
            Act::Seek(aim) => {
                self.seek_by_hand(aim, now);
                self.say("Looking for a way…", now);
                self.follow_rider();
                self.back(true);
            }
            Act::DropWay => {
                self.drop_way();
                self.back(true);
            }
            Act::Retrace => {
                self.retrace(now);
                self.back(true);
            }
            Act::Mark(p) => {
                self.pin = p;
                self.back(true);
            }
            Act::Astray => {
                self.go_astray();
                self.back(true);
            }
            Act::DeleteRoute(n) => {
                self.send(Request::DeleteRoute(n));
                self.back(false);
                self.back(false);
            }
            Act::Look(w, label) => self.hunt(w, label),
            Act::WayTo(p, name, _) if self.adding_stop() => self.add_stop(p, name, now),
            Act::WayTo(p, name, about) => self.choose_way(p, name, about, now),
            Act::Stops(add) => self.open_stops(add, now),
            Act::MoveStop(i) => self.change_stops(i, true, now),
            Act::DropStop(i) => self.change_stops(i, false, now),
            Act::SkipStop => {
                self.back(true);
                self.skip_stop(now);
            }
            Act::PickWay(i) => self.pick_way(i),
            Act::StartWay => self.start_way(now),
            Act::ShowPlace(p) => {
                self.back(true);
                self.show_place(p, now);
            }
            Act::ForgetPlaces => {
                self.goals.recent.clear();
                self.save_soon();
            }
            Act::DeletePlace(p) => {
                self.keep_place(p, None);
                self.back(false);
                self.back(false);
            }
            Act::AsDrawn => {
                self.as_drawn(now);
                self.back(true);
            }
            other => self.perform_maps(other, now),
        }
    }
}
