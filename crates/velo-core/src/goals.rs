//! "Where to?": looking for a place and choosing a way there. The searching itself is done elsewhere
//! (`search`, `roads`) by the thread that has the time for it; here is what the rider sees of it.
use crate::geo::Pt;
use crate::guide::{Aim, Way};
use crate::icons::Icon;
use crate::keyboard::Keyboard;
use crate::nav::Navigator;
use crate::net::{Request, WayTicket};
use crate::pages::{button, go, head, info, main, row, text, Act, Kind, Mark, Page, Row};
use crate::roads::{Goal, Lean, Rider, Taste, MIX_NAMES};
use crate::route::Route;
use crate::search::{Found, What, STOPS, WANTED};
use crate::ui::App;
use crate::units::about;
use alloc::{boxed::Box, format, string::String, vec, vec::Vec};
use core::sync::atomic::Ordering::Relaxed;

/// So many places that one has been to are kept.
pub const LATELY: usize = 6;
/// Their names may be this long, to fit into the settings.
const NAME: usize = 40;
struct Pending {
    id: u32,
    index: usize,
    owner: alloc::sync::Arc<()>,
}

/// What is being looked for, and what was found.
pub(crate) struct Hunt {
    id: u32,
    pub label: String,
    list: Vec<Found>,
    done: bool,
    /// Stopped before the end, because a place was chosen.
    cut: bool,
    /// Not everything was looked at: there was too little memory.
    cramped: bool,
    what: What,
}
/// A place to go to, and the ways there.
pub(crate) struct Choice {
    pub name: String,
    about: String,
    pub at: Pt,
    // Compare the three choices from the same fix, even while the rider moves.
    from: Option<(Pt, Option<f32>)>,
    paved: bool,
    ascent: [Option<f32>; 3],
    missing: [Option<(u32, u32)>; 3],
    pub picture: Option<crate::story::Picture>,
    pub(crate) ways: [Option<Result<Box<Route>, String>>; 3],
    asked: Option<Pending>,
    pub chosen: usize,
}

impl Choice {
    pub(crate) fn leave(&mut self) {
        self.asked = None;
        self.picture = None;
    }

    pub(crate) fn invalidate(&mut self) {
        self.leave();
        self.from = None;
        self.ways = [None, None, None];
        self.ascent = [None; 3];
        self.missing = [None; 3];
    }
}

#[derive(Default)]
pub(crate) struct Goals {
    pub hunt: Option<Hunt>,
    pub choice: Option<Choice>,
    /// The last places somebody went to, the newest first.
    pub recent: Vec<(Pt, String)>,
    /// The way to the newest of them was not at its end when the unit went off, and the ride goes on.
    pub waiting: bool,
    pub go_on: bool,
}

impl<'a> App<'a> {
    /// Where ways begin: at the rider, or without a position in the middle of what the map shows.
    fn here(&self) -> Option<Pt> {
        self.pos.or_else(|| self.centre())
    }
    fn question(&mut self) -> u32 {
        self.finder.last_id += 1;
        self.finder.last_id
    }

    // ---- looking for a place ----

    /// Looks for something by its name.
    pub fn look_for(&mut self, name: &str) {
        let name = name.trim();
        if !name.is_empty() {
            self.hunt(What::Name(name.into()), name.into());
        }
    }
    pub(crate) fn hunt(&mut self, what: What, label: String) {
        let Some(from) = self.here() else { return };
        let id = self.question();
        WANTED.store(id, Relaxed);
        self.goals.hunt = Some(Hunt { id, label, list: vec![], done: false, cut: false, cramped: false, what: what.clone() });
        self.send(Request::Search(id, from, what));
        self.pages.retain(|o| !matches!(o.page, Page::Found | Page::Find(_)));
        self.open_page(Page::Found);
    }
    pub(crate) fn on_found(&mut self, id: u32, list: Vec<Found>, done: bool) {
        if let Some(h) = self.goals.hunt.as_mut().filter(|h| h.id == id) {
            // What is found after the choice changes nothing any more.
            if !h.cut {
                (h.list, h.done) = (list, done);
            }
        }
    }

    pub(crate) fn on_cramped(&mut self, id: u32) {
        if let Some(h) = self.goals.hunt.as_mut().filter(|h| h.id == id) {
            h.cramped = true;
            // For the next try.
            self.save_memory();
        }
    }

    // ---- choosing a way ----

    pub(crate) fn choose_way(&mut self, at: Pt, name: String, about: String, now: u32) {
        let paved = self.taste().paved;
        let mut choice = Choice { name, about, at, paved, from: None, ways: [None, None, None], ascent: [None; 3], missing: [None; 3], picture: None, asked: None, chosen: self.lean as usize };
        if let Some(c) = self.goals.choice.take().filter(|c| c.at == at && c.paved == paved && c.from.zip(self.here()).is_some_and(|((a, _), b)| a.units_to(b) * a.metres_per_unit() < 50.0)) {
            choice.ways = c.ways.map(|w| w.filter(|w| w.is_ok()));
            if choice.ways.iter().any(Option::is_some) {
                choice.from = c.from;
                choice.ascent = c.ascent;
                choice.missing = c.missing;
            }
        }
        // The chip is needed for the way now.
        if self.goals.hunt.as_ref().is_some_and(|h| !h.done) {
            WANTED.store(self.question(), Relaxed);
            self.goals.hunt.as_mut().into_iter().for_each(|h| (h.done, h.cut) = (true, true));
        }
        self.goals.choice = Some(choice);
        self.open_page(Page::Plan);
        self.step_goals(now);
    }
    /// The ways are looked for one after the other, the chosen one first, for as long as somebody looks at them.
    pub(crate) fn step_goals(&mut self, now: u32) {
        if self.goals.waiting && self.goals.go_on && self.pos.is_some() && !self.in_demo() {
            self.goals.waiting = false;
            if let Some((p, name)) = self.goals.recent.first().cloned() {
                self.seek(Aim::Place(p, name), now);
            }
        }
        // Whoever has left the page does not need the answer.
        let looking = self.pages.iter().any(|o| matches!(o.page, Page::Found | Page::Plan));
        if !looking && WANTED.load(Relaxed) != 0 && self.goals.hunt.is_some() {
            WANTED.store(0, Relaxed);
            self.goals.hunt = None;
        }
        if !self.pages.iter().any(|o| matches!(o.page, Page::Plan)) {
            if let Some(c) = &mut self.goals.choice {
                c.leave();
            }
            return;
        }
        let (here, paved, course) = (self.here(), self.taste().paved, self.course.filter(|_| self.fix.speed_mps > 1.5));
        let Some(c) = self.goals.choice.as_mut() else { return };
        if c.paved != paved {
            c.invalidate();
            c.paved = paved;
        }
        let (None, Some(at)) = (&c.asked, here) else { return };
        let Some(i) = [c.chosen, 0, 1, 2].into_iter().find(|i| c.ways[*i].is_none()) else { return };
        let (at, course) = *c.from.get_or_insert((at, course));
        let goal = Goal::To(c.at);
        self.finder.last_id += 1;
        let id = self.finder.last_id;
        let pending = Pending { id, index: i, owner: alloc::sync::Arc::new(()) };
        let ticket = WayTicket::new(&pending.owner);
        c.missing[i] = None;
        c.asked = Some(pending);
        self.send(Request::FindWay(id, Rider { at, course, taste: Taste { lean: Lean::ALL[i], paved } }, goal, ticket));
    }
    pub(crate) fn on_map_gap(&mut self, id: u32, square: (u32, u32)) {
        let Some(c) = &mut self.goals.choice else { return };
        if let Some(p) = c.asked.as_ref().filter(|p| p.id == id) {
            c.missing[p.index] = Some(square);
        }
    }
    /// Whether the answer was for this page. If not it comes back.
    pub(crate) fn on_way_there(&mut self, id: u32, found: Result<Box<Route>, String>, now: u32) -> Option<Result<Box<Route>, String>> {
        let Some(c) = self.goals.choice.as_mut().filter(|c| c.asked.as_ref().is_some_and(|a| a.id == id)) else { return Some(found) };
        let i = c.asked.take()?.index;
        c.ascent[i] = found.as_ref().ok().filter(|r| r.has_heights()).map(|r| r.climbing());
        c.ways[i] = Some(found);
        self.step_goals(now);
        None
    }
    pub(crate) fn pick_way(&mut self, i: usize) {
        if let Some(c) = self.goals.choice.as_mut() {
            c.picture = None;
            c.chosen = i.min(2);
        }
    }
    /// Sets off on the way that was chosen.
    pub(crate) fn start_way(&mut self, now: u32) {
        let paved = self.taste().paved;
        let Some(c) = self.goals.choice.as_mut().filter(|c| c.paved == paved) else { return };
        let i = c.chosen;
        let Some(Ok(r)) = c.ways[i].take() else { return };
        let (at, name) = (c.at, c.name.clone());
        self.goals.choice = None;
        self.lean = Lean::ALL[i];
        let mut nav = Navigator::new(*r);
        if let Some(p) = self.pos {
            nav.update(p, None, 0.0);
            nav.update(p, None, 0.0);
        }
        self.stop_preview();
        self.drop_round();
        let left_at = self.finder.left_at;
        self.finder.forget();
        self.finder.left_at = left_at;
        self.finder.way = Some(Way { nav, aim: Aim::Place(at, name.clone()), joins: 0.0, began: 0.0 });
        (self.beeped, self.hint) = (None, None);
        if let Some(f) = self.fake.as_mut() {
            f.way = Default::default();
        }
        if !self.in_demo() {
            self.remember(at, &name);
        }
        self.back(true);
        self.overview(now);
        self.say(&name, now);
        self.save_settings();
    }
    /// Keeps a place in the list of the last ones.
    fn remember(&mut self, at: Pt, name: &str) {
        let k = at.metres_per_unit();
        self.goals.recent.retain(|r| r.0.units_to(at) * k > 30.0);
        let mut n = String::new();
        name.chars().take_while(|c| n.len() + c.len_utf8() <= NAME && { n.push(*c); true }).for_each(drop);
        self.goals.recent.insert(0, (at, n));
        self.goals.recent.truncate(LATELY);
    }
    /// Whether a way to a place is under way, to go on with after a restart.
    pub(crate) fn heading_somewhere(&self) -> bool {
        self.goals.waiting || !self.in_demo() && matches!(&self.finder.way, Some(Way { aim: Aim::Place(p, _), .. }) if self.goals.recent.first().is_some_and(|r| r.0 == *p))
    }

    // ---- what is on the pages ----

    /// Where this ride began, if one can be led back there.
    pub(crate) fn set_off_from(&self) -> Option<Pt> {
        self.ride.trail.first().copied().filter(|_| self.ride.trail.len() > 3 && self.pos.is_some())
    }
    fn no_gps(&self, v: &mut Vec<Row>) {
        if self.pos.is_none() && self.here().is_some() {
            self.paragraph(v, "No GPS. Using the map centre.");
        }
    }
    pub(crate) fn goal_rows(&self, p: &Page) -> Vec<Row> {
        let u = self.units();
        let away = |p: Pt| self.here().map_or(String::new(), |q| u.distance(q.units_to(p) * q.metres_per_unit()));
        let place = |name: &str, about: &str, at: Pt| Row { kind: Kind::Two(about.into()), ..row(name, away(at), Kind::Go, Act::WayTo(at, name.into(), about.into())) };
        match p {
            Page::WhereTo => {
                let ok = self.here().is_some();
                let mut v = vec![
                    row("Find a place", "", Kind::Go, Act::Open(Page::Find(Box::new(Keyboard::search())))).with(Mark::Icon(Icon::Search)),
                    go("Nearby", String::new(), Page::Nearby).with(Mark::Icon(Icon::Near)),
                    go("Routes", String::new(), Page::Routes).with(Mark::Icon(Icon::Route)),
                ];
                if !ok {
                    v = vec![go("Routes", String::new(), Page::Routes).with(Mark::Icon(Icon::Route))];
                    self.paragraph(&mut v, "Wait for GPS or add a map to search for places.");
                    v.push(go("Maps", String::new(), Page::Maps).with(Mark::Icon(Icon::Map)));
                    return v;
                }
                if let Some(p) = self.set_off_from() {
                    v.push(row("Back to start", away(p), Kind::Go, Act::Seek(Aim::Place(p, "Start".into()))).with(Mark::Icon(Icon::Navigate)));
                }
                if !self.in_demo() {
                    if let Some(p) = self.pin {
                        v.push(row("Marked place", away(p), Kind::Go, Act::WayTo(p, "Marked place".into(), String::new())).with(Mark::Icon(Icon::Pin)));
                    }
                    if !self.goals.recent.is_empty() {
                        v.push(head("Recent"));
                        v.extend(self.goals.recent.iter().map(|(p, n)| row(n, away(*p), Kind::Go, Act::WayTo(*p, n.clone(), String::new()))));
                        v.push(button("Clear recent places", true, Act::ForgetPlaces));
                    }
                }
                self.paragraph(&mut v, "Or press and hold on the map.");
                v
            }
            Page::Nearby => STOPS.iter().map(|(c, n)| row(n, "", Kind::Go, Act::Look(What::Stop(*c), (*n).into())).with(Mark::Icon((*c).into()))).collect(),
            Page::Found => {
                let Some(h) = &self.goals.hunt else { return vec![text("No search yet.")] };
                let mut v: Vec<Row> = vec![];
                if h.list.is_empty() {
                    if h.done {
                        if h.cramped {
                            self.paragraph(&mut v, "There was too little memory to look everywhere. Try again, or when nothing is being downloaded.");
                            v.push(button("Try again", true, Act::Look(h.what.clone(), h.label.clone())));
                            return v;
                        }
                        self.paragraph(&mut v, &format!("\"{}\" is not on the maps here. Only maps on the unit are searched.", h.label));
                        v.push(row("Search again", "", Kind::Go, Act::Open(Page::Find(Box::new(Keyboard::search())))));
                        v.push(go("Add maps", String::new(), Page::AddMaps));
                    } else {
                        v.push(text("Searching…"));
                    }
                    return v;
                }
                v.extend(h.list.iter().map(|f| place(&f.name, &f.about(), f.at)));
                if !h.done {
                    v.push(text("Searching farther…"));
                } else if h.cut {
                    v.push(row("Search farther", "", Kind::Button(true), Act::Look(h.what.clone(), h.label.clone())));
                }
                v
            }
            Page::Plan => {
                let Some(c) = &self.goals.choice else { return vec![text("No place selected.")] };
                let mut v = vec![];
                if !c.about.is_empty() {
                    v.push(text(c.about.clone()));
                }
                self.no_gps(&mut v);
                for (i, l) in Lean::ALL.iter().enumerate() {
                    let on = c.chosen == i;
                    let (value, mix) = match &c.ways[i] {
                        Some(Ok(r)) => (format!("{}, {}", u.distance(r.length()), about(self.pace.flat(r.length()))), r.mix),
                        Some(Err(_)) => ("None".into(), Default::default()),
                        None if c.asked.as_ref().is_some_and(|a| a.index == i) => ("Searching…".into(), Default::default()),
                        None => ("…".into(), Default::default()),
                    };
                    v.push(row(l.name(), value, Kind::Way(on, mix), Act::PickWay(i)));
                }
                let check_map = |v: &mut Vec<Row>| {
                    if let Some(s) = c.missing[c.chosen].filter(|s| !self.in_demo() && self.square_state(*s) != crate::storage::SquareState::Here) {
                        v.push(go("Check missing map", String::new(), Page::Square(s)));
                    }
                };
                match &c.ways[c.chosen] {
                    Some(Ok(r)) => {
                        if r.coverage_limited {
                            self.paragraph(&mut v, "Long detour. Check nearby maps for gaps.");
                            check_map(&mut v);
                        }
                        if let Some(up) = c.ascent[c.chosen] {
                            v.push(info("Climbing", u.height(up)));
                        }
                        v.push(main("Go", true, Act::StartWay));
                        if c.picture.is_some() {
                            v.push(row("Map", "", Kind::Picture(crate::pages::PICTURE_H), Act::Open(Page::WayMap)));
                        }
                        let all = r.mix.iter().sum::<f32>().max(1.0);
                        for (i, m) in r.mix.iter().enumerate().filter(|(i, m)| **m / all > 0.02 || c.paved && *i == 4 && **m > 0.0) {
                            v.push(row(MIX_NAMES[i], u.distance(*m), Kind::Key(i), Act::None));
                        }
                        v.push(text("Times are for flat roads."));
                        if c.paved {
                            self.paragraph(&mut v, "Paved roads preferred. Some stretches may be unpaved.");
                        }
                    }
                    Some(Err(e)) => {
                        self.paragraph(&mut v, e);
                        check_map(&mut v);
                    }
                    None => {}
                }
                v.push(info("Direct distance", away(c.at)));
                v.push(row("Show destination", "", Kind::Button(true), Act::ShowPlace(c.at)));
                if !self.in_demo() {
                    v.push(button("Mark location", self.pin != Some(c.at), Act::Mark(Some(c.at))));
                }
                v
            }
            _ => vec![],
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::map::Class;
    use crate::nav::State;
    use crate::net::{Config, NetEvent};
    use crate::nmea::Fix;
    use crate::raster::Canvas;
    use crate::{SCREEN_H, SCREEN_W};
    use crate::route::Turn;
    use crate::setup::Opt;
    use crate::net::Request as R;

    fn at(e: f32, n: f32) -> Pt {
        let o = Pt::from_lat_lon(45.0, 6.0);
        let k = o.metres_per_unit();
        Pt::new(o.x + (e / k) as i32, o.y - (n / k) as i32)
    }
    fn way(mix: f32) -> Box<Route> {
        Box::new(Route { mix: [mix, 200.0, 0.0, 30.0, 1.0], ..Route::new(String::new(), vec![at(0.0, 0.0), at(0.0, 900.0), at(800.0, 900.0)], vec![], vec![]) })
    }
    fn found(name: &str, class: Class, town: &str) -> Found {
        Found::sample(name, class, at(800.0, 900.0), town)
    }
    /// All that may be on these pages, for the tests that draw everything.
    pub(crate) fn fill(a: &mut App, step: usize) {
        let list = vec![found("Rue de la Gare", Class::Minor, "Annecy"), found("Water", Class::WaterPoint, ""), found("Lyon", Class::City, "")];
        a.goals.hunt = (!step.is_multiple_of(5)).then(|| Hunt { id: 0, label: "gare".into(), list: if step % 5 > 2 { list } else { vec![] }, done: step.is_multiple_of(2), cut: !step.is_multiple_of(2), cramped: step % 4 == 2, what: What::Name("gare".into()) });
        let ways = [Some(Ok(way(step as f32 * 10.0))), (!step.is_multiple_of(3)).then(|| Err(crate::sketch::GAP.into())), None];
        a.goals.choice = (!step.is_multiple_of(4)).then(|| Choice { name: "Rue de la Gare".into(), about: "Street, Annecy".into(), at: at(800.0, 900.0), from: a.here().map(|p| (p, None)), paved: false, picture: None, ascent: [None; 3], missing: [None; 3], ways, asked: (step.is_multiple_of(2)).then(|| Pending { id: 7, index: 2, owner: alloc::sync::Arc::new(()) }), chosen: step % 3 });
        a.goals.recent = vec![(at(10.0, 5000.0), "Lac".into()); step % (LATELY + 1)];
    }
    fn app() -> App<'static> {
        let mut a = App::new(vec![], None);
        a.set_opt(Opt::Record, 1);
        ride(&mut a, 0.0, 0.0, 0);
        asked(&mut a);
        a
    }
    fn ride(a: &mut App, e: f32, n: f32, now: u32) {
        a.on_fix(Fix { pos: Some(at(e, n)), speed_mps: 6.0, course: Some(0.0), ..Fix::default() }, now);
        a.tick(now);
    }
    fn asked(a: &mut App) -> Vec<R> {
        core::iter::from_fn(|| a.next_request()).filter(|r| !matches!(r, R::Save(_))).collect()
    }
    fn tap(a: &mut App, name: &str, now: u32) {
        let i = a.pages.last().map(|o| a.rows(&o.page)).unwrap().into_iter().position(|r| r.label == name).unwrap_or_else(|| panic!("no {name}"));
        let r = a.rows(&a.pages.last().unwrap().page).remove(i);
        a.perform(r, now);
    }

    #[test]
    fn a_choice_ends_the_search() {
        let mut a = app();
        a.look_for("gare");
        let id = WANTED.load(Relaxed);
        a.on_found(id, vec![found("Gare", Class::Village, "")], false);
        a.choose_way(at(800.0, 900.0), "Gare".into(), String::new(), 0);
        assert!(WANTED.load(Relaxed) != id, "the chip is free for the way");
        // What still comes from it does not change the list under the finger.
        a.on_found(id, vec![], true);
        a.pages.pop();
        let rows = a.goal_rows(&Page::Found);
        assert!(a.goals.hunt.as_ref().is_some_and(|h| h.list.len() == 1 && h.done), "{}", rows.len());
        assert!(rows.iter().any(|r| r.label == "Search farther"));
    }
    #[test]
    fn the_way_to_a_place_counts_as_a_route() {
        let mut a = app();
        a.look_for("col");
        let q = asked(&mut a);
        let [R::Search(id, ..)] = &q[..] else { panic!("{q:?}") };
        a.on_net(NetEvent::Found(*id, vec![found("Col de Test", Class::Pass, "")], true), 0);
        tap(&mut a, "Col de Test", 100);
        // Flat for a kilometre, then up to the pass at eight in a hundred.
        let pts: Vec<Pt> = (0..=40).map(|i| at(0.0, i as f32 * 100.0)).collect();
        let ele: Vec<i32> = (0..=40).map(|i| 5000 + (i - 10i32).max(0) * 80).collect();
        for _ in Lean::ALL {
            let q = asked(&mut a);
            let [R::FindWay(id, ..)] = &q[..] else { panic!("{q:?}") };
            let way = Route { mix: [4000.0, 0.0, 0.0, 0.0, 1.0], ..Route::new(String::new(), pts.clone(), ele.clone(), vec![]) };
            a.on_net(NetEvent::Way(*id, Ok(Box::new(way))), 200);
        }
        a.prepare_story(&a.theme().paper());
        let rows = a.rows(&Page::Plan);
        assert!(rows.iter().any(|r| r.label == "Climbing" && r.value == a.units().height(240.0)));
        assert!(rows.iter().any(|r| matches!(r.kind, Kind::Picture(_))));
        assert!(a.goals.choice.as_ref().unwrap().picture.is_some());
        a.pick_way(1);
        assert!(a.goals.choice.as_ref().unwrap().picture.is_none());
        tap(&mut a, "Go", 400);
        (0..=300).for_each(|i| ride(&mut a, 0.0, i as f32 * 5.0, 1000 + i * 1000));
        assert!(a.nav.is_none() && a.destination().as_deref() == Some("Col de Test"));
        assert!(a.followed().is_some_and(|n| n.profile.as_ref().is_some_and(|p| p.climbs.len() == 1)));
        assert!(a.climb_shown().is_some(), "they are on the climb");
        let rows = a.rows(&Page::Route);
        let has = |l: &str| rows.iter().any(|r| r.label == l);
        assert!(has("Col de Test") && has("Climbing left") && has("Turns") && has("Stop navigation"), "{:?}", rows.iter().map(|r| r.label.clone()).collect::<Vec<_>>());
        a.open_page(Page::Route);
        tap(&mut a, "Stop navigation", 400_000);
        assert!(a.destination().is_none() && a.followed().is_none());
    }
    #[test]
    fn changing_the_paving_preference_invalidates_route_choices() {
        let mut a = app();
        let to = at(800.0, 900.0);
        let before = a.taste().paved;
        a.choose_way(to, "Test".into(), "".into(), 5);
        for k in 0..3 {
            let q = asked(&mut a);
            let [R::FindWay(id, who, _, _)] = &q[..] else { panic!("{k}: {q:?}") };
            assert_eq!(who.taste.paved, before);
            a.on_net(NetEvent::Way(*id, Ok(way(500.0))), 200 + k);
        }
        a.back(true);
        a.set(crate::dev::Setting::Paved, !before);
        assert_ne!(a.taste().paved, before);
        a.choose_way(to, "Test".into(), "".into(), 400);
        let q = asked(&mut a);
        assert!(q.iter().any(|r| matches!(r, R::FindWay(_, who, _, _) if who.taste.paved != before)), "no fresh route requested");
    }

    #[test]
    fn all_choices_share_one_start_and_stale_work_stops() {
        let mut a = app();
        a.choose_way(at(800.0, 900.0), "Test".into(), "".into(), 10);
        let q = asked(&mut a);
        let [R::FindWay(id, first, _, active)] = &q[..] else { panic!() };
        assert!(active.wanted());
        ride(&mut a, 30.0, 0.0, 5000);
        let mut r = way(200.0);
        r.coverage_limited = true;
        a.on_net(NetEvent::Way(*id, Ok(r)), 5001);
        let q = asked(&mut a);
        let [R::FindWay(old, next, _, second)] = &q[..] else { panic!() };
        assert_eq!((next.at, next.course), (first.at, first.course));
        assert!(a.rows(&Page::Plan).iter().any(|r| r.label.contains("Long detour")));
        assert!(second.wanted());
        a.set_heights(vec![]);
        assert!(!second.wanted());
        a.on_net(NetEvent::Way(*old, Ok(way(200.0))), 5002);
        assert!(!a.rows(&Page::Plan).iter().any(|r| r.label == "Go"));
        a.step_goals(5003);
        let q = asked(&mut a);
        let [R::FindWay(_, _, _, third)] = &q[..] else { panic!() };
        assert!(third.wanted());
        a.back(true);
        assert!(!third.wanted());
    }

    #[test]
    fn a_missing_map_is_offered_only_for_the_matching_choice() {
        let mut a = app();
        a.choose_way(at(800.0, 900.0), "Test".into(), "".into(), 10);
        for i in 0..2 {
            let q = asked(&mut a);
            let [R::FindWay(id, ..)] = &q[..] else { panic!() };
            let square = (200 + i, 150);
            a.on_net(NetEvent::MapGap(*id, square), 11);
            a.on_net(NetEvent::MapGap(*id + 9, (100, 100)), 12);
            let mut r = way(200.0);
            r.coverage_limited = true;
            a.on_net(NetEvent::Way(*id, if i == 0 { Err(crate::sketch::GAP.into()) } else { Ok(r) }), 13);
            a.pick_way(i as usize);
            let rows = a.goal_rows(&Page::Plan);
            assert!(rows.iter().any(|r| matches!(r.act, Act::Open(Page::Square(s)) if s == square)));
            assert_eq!(rows.iter().any(|r| r.label == "Go"), i == 1);
        }
        a.pick_way(0);
        tap(&mut a, "Check missing map", 20);
        assert!(matches!(a.pages.last().unwrap().page, Page::Square((200, 150))));
        assert!(!asked(&mut a).iter().any(|r| matches!(r, R::Download(_))));
    }

    #[test]
    fn a_slow_request_may_still_return_a_valid_way() {
        let mut a = app();
        a.choose_way(at(800.0, 900.0), "Test".into(), "".into(), 10);
        let q = asked(&mut a);
        let [R::FindWay(first, ..)] = &q[..] else { panic!() };
        a.step_goals(120_011);
        let q = asked(&mut a);
        assert!(q.is_empty(), "repeated a pending search");
        a.on_net(NetEvent::Way(*first, Ok(way(500.0))), 120_012);
        assert!(a.rows(&Page::Plan).iter().any(|r| r.label == "Go"), "late result discarded, new requests = {q:?}");
    }

    #[test]
    fn a_place_is_looked_for_chosen_and_reached() {
        let mut a = app();
        a.look_for("  gare ");
        let q = asked(&mut a);
        let [R::Search(id, from, What::Name(n))] = &q[..] else { panic!("{q:?}") };
        assert!(n == "gare" && *from == at(0.0, 0.0) && WANTED.load(Relaxed) >= *id);
        a.on_net(NetEvent::Found(id + 9, vec![found("Wrong", Class::Town, "")], true), 0);
        a.on_net(NetEvent::Found(*id, vec![found("Rue de la Gare", Class::Minor, "Annecy")], false), 0);
        tap(&mut a, "Rue de la Gare", 100);
        // One way after the other, the usual one first.
        for (k, lean) in Lean::ALL.into_iter().enumerate() {
            let q = asked(&mut a);
            let [R::FindWay(id, who, Goal::To(p), _)] = &q[..] else { panic!("{k}: {q:?}") };
            assert!(who.taste.lean == lean && *p == at(800.0, 900.0));
            a.on_net(NetEvent::Way(*id, if k == 1 { Err("No way was found".into()) } else { Ok(way(500.0)) }), 200);
        }
        assert!(asked(&mut a).is_empty());
        tap(&mut a, "Quiet", 300);
        assert!(!a.rows(&Page::Plan).iter().any(|r| r.label == "Go"), "there is no such way");
        tap(&mut a, "Direct", 300);
        tap(&mut a, "Go", 400);
        assert!(a.pages.is_empty() && a.on_a_way() && a.lean == Lean::Direct && a.whole.is_some());
        assert!((a.to_go().unwrap() - 1700.0).abs() < 20.0);
        // It is remembered, over a restart too.
        let c = a.config();
        assert!(c.heading && c.lean == 2 && c.recent == [(at(800.0, 900.0), "Rue de la Gare".into())], "{:?}", c.recent);
        (0..=150).for_each(|i| ride(&mut a, 0.0, i as f32 * 6.0, 1000 + i * 1000));
        for i in 0..=133 {
            a.on_fix(Fix { pos: Some(at(i as f32 * 6.0, 900.0)), speed_mps: 6.0, course: Some(90.0), ..Fix::default() }, 160_000 + i * 1000);
        }
        assert!(!a.on_a_way() && !a.config().heading && a.config().recent.len() == 1);
    }

    #[test]
    fn after_a_restart_the_way_goes_on_only_with_its_ride() {
        let c = Config { heading: true, recent: vec![(at(0.0, 5000.0), "Lac".into())], ..Config::default() };
        for goes_on in [true, false] {
            let mut a = App::new(vec![], None);
            a.restore(c.clone());
            a.goals.go_on = goes_on;
            a.goals.waiting &= goes_on;
            ride(&mut a, 0.0, 0.0, 1000);
            let n = asked(&mut a).iter().filter(|r| matches!(r, R::FindWay(..))).count();
            assert_eq!(n, usize::from(goes_on));
            assert!(a.config().heading == goes_on || a.finder.search.is_some());
        }
    }

    #[test]
    fn the_last_places_are_few_and_fit_the_settings() {
        let mut a = app();
        for i in 0..20 {
            a.remember(at(i as f32 * 500.0, 0.0), &"é".repeat(i * 5));
        }
        a.remember(at(9000.0, 3.0), "Again");
        assert!(a.goals.recent.len() == LATELY && a.goals.recent[0].1 == "Again" && a.goals.recent[1].1.len() <= NAME);
        assert!(!a.goals.recent[1..].iter().any(|r| r.0 == at(9000.0, 0.0)), "the same place is there once");
        a.open_page(Page::WhereTo);
        tap(&mut a, "Clear recent places", 0);
        assert!(a.goals.recent.is_empty());
    }

    /// A square of 4 km with a turn in each corner, begun in the middle of its first side.
    fn square() -> Box<Route> {
        let c = [(0.0, 0.0), (0.0, 1000.0), (1000.0, 1000.0), (1000.0, 0.0), (0.0, 0.0)];
        let mut pts = vec![];
        for s in c.windows(2) {
            pts.extend((0..20).map(|i| at(s[0].0 + (s[1].0 - s[0].0) * i as f32 / 20.0, s[0].1 + (s[1].1 - s[0].1) * i as f32 / 20.0)));
        }
        pts.push(at(0.0, 0.0));
        let cues = (1..4).map(|i| crate::route::Cue { point: i * 20, turn: Turn::Right, exit: 0, road: String::new() }).collect();
        Box::new(Route::new("Square".into(), pts, vec![], cues))
    }
    /// Goes along the square, so many metres from its start; negative speeds the other way round.
    fn round(a: &mut App, from: f32, metres: f32, now: u32) -> u32 {
        let n = (metres.abs() / 6.0) as u32;
        for i in 0..n {
            let d = libm::fmodf(from + i as f32 * 6.0 * metres.signum() + 8000.0, 4000.0);
            let (s, r) = ((d / 1000.0) as usize, libm::fmodf(d, 1000.0));
            let (e, n) = [(0.0, r), (r, 1000.0), (1000.0, 1000.0 - r), (1000.0 - r, 0.0)][s.min(3)];
            let c = s as f32 * 90.0 + if metres < 0.0 { 180.0 } else { 0.0 };
            a.on_fix(Fix { pos: Some(at(e, n)), speed_mps: 6.0, course: Some(crate::geo::norm360(c)), ..Fix::default() }, now + i * 1000);
            a.tick(now + i * 1000);
        }
        now + n * 1000
    }

    #[test]
    fn a_loop_ends_where_it_was_begun_unless_told_otherwise() {
        let mut a = App::new(vec![], None);
        a.set_opt(Opt::Record, 1);
        a.on_net(NetEvent::Route("Square".into(), Ok(square())), 0);
        let now = round(&mut a, 1500.0, 1200.0, 0);
        assert!((a.to_go().unwrap() - 2800.0).abs() < 60.0, "{:?}", a.to_go());
        a.open_page(Page::Route);
        assert!(a.rows(&Page::Route).iter().any(|r| r.label == "Loop ends" && r.value == "Where you began"));
        asked(&mut a);
        tap(&mut a, "End at route start", now);
        assert_eq!(asked(&mut a), [R::OpenRoute("Square".into())]);
        a.on_net(NetEvent::Route("Square".into(), Ok(square())), now);
        let now = round(&mut a, 2700.0, 300.0, now);
        assert!((a.to_go().unwrap() - 1000.0).abs() < 60.0, "{:?}", a.to_go());
        assert!(!a.rows(&Page::Route).iter().any(|r| r.label == "End at route start"));
        // On past the end is the next round.
        round(&mut a, 3000.0, 1300.0, now);
        assert!((a.to_go().unwrap() - 3700.0).abs() < 60.0 && a.nav.as_ref().unwrap().rounds == 1, "{:?}", a.to_go());
    }

    #[test]
    fn a_loop_the_other_way_round_is_offered_once() {
        for yes in [true, false] {
            let mut a = App::new(vec![], None);
            a.set_opt(Opt::Record, 1);
            a.on_net(NetEvent::Route("Square".into(), Ok(square())), 0);
            // The question stays for some seconds only.
            let (mut now, mut asks) = (0, vec![]);
            for i in 0..14 {
                now = round(&mut a, i as f32 * -30.0, -30.0, now);
                if a.alert.is_some() {
                    a.check().unwrap();
                    assert!(matches!(a.notice(), crate::guide::Notice::None), "one thing at a time: {:?}", a.notice());
                }
                assert!(!matches!(a.notice(), crate::guide::Notice::Turn(..) | crate::guide::Notice::Bend(_)), "{i}: {:?}", a.notice());
                asks.extend(a.alert.take().and_then(|x| x.ask));
            }
            assert_eq!(asks, [crate::ui::Ask::TurnRoute], "{:?}", a.status());
            if yes {
                a.answer(crate::ui::Ask::TurnRoute, now);
                assert!(a.route_in_use() == "<Square");
            }
            round(&mut a, 3600.0, -600.0, now);
            assert!(a.alert.as_ref().is_none_or(|x| x.ask.is_none()), "it is asked only once");
            let s = a.status().unwrap();
            assert!(s.state == State::On && s.backwards != yes);
            if yes {
                assert!((a.to_go().unwrap() - 3000.0).abs() < 60.0, "{:?}", a.to_go());
            }
        }
    }

    #[test]
    fn it_draws_with_all_of_it() {
        let mut px = vec![0u16; SCREEN_W * SCREEN_H];
        let mut a = app();
        for i in 0..60 {
            fill(&mut a, i);
            for p in [Page::WhereTo, Page::Nearby, Page::Found, Page::Plan] {
                a.open_page(p);
                a.draw(&mut Canvas::new(&mut px, SCREEN_W, SCREEN_H), 0);
                a.back(true);
            }
        }
    }
}
