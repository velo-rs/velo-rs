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
use crate::saved::same;
use crate::search::{Found, What, STOPS, WANTED};
use crate::ui::App;
use crate::units::about;
use alloc::{boxed::Box, format, string::String, vec, vec::Vec};
use core::sync::atomic::Ordering::Relaxed;

/// So many places that one has been to are kept.
pub const LATELY: usize = 6;
/// The names of places may be so many bytes long: the last ones have to fit into the settings.
pub(crate) const NAME: usize = 40;
pub(crate) fn short(name: &str) -> String {
    let end = name.char_indices().map(|(i, c)| i + c.len_utf8()).take_while(|e| *e <= NAME).last();
    name[..end.unwrap_or(0)].into()
}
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
    pub(crate) fn here(&self) -> Option<Pt> {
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
        self.goals.recent.retain(|r| !same(r.0, at));
        self.goals.recent.insert(0, (at, short(name)));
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
                let known = |(p, n): &(Pt, String)| row(n, away(*p), Kind::Go, Act::WayTo(*p, n.clone(), String::new()));
                let mut v: Vec<Row> = vec![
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
                if let Some(l) = self.saved().filter(|l| !l.is_empty()) {
                    v.splice(..0, core::iter::once(head("Saved")).chain(l.iter().map(known)).chain([head("Elsewhere")]));
                }
                if let Some(p) = self.set_off_from() {
                    v.push(row("Back to start", away(p), Kind::Go, Act::Seek(Aim::Place(p, "Start".into()))).with(Mark::Icon(Icon::Navigate)));
                }
                if !self.in_demo() {
                    if let Some(p) = self.pin {
                        v.push(row("Marked place", away(p), Kind::Go, Act::WayTo(p, "Marked place".into(), String::new())).with(Mark::Icon(Icon::Pin)));
                    }
                    let recent: Vec<_> = self.goals.recent.iter().filter(|r| self.saved_at(r.0).is_none()).map(known).collect();
                    if !recent.is_empty() {
                        v.push(head("Recent"));
                        v.extend(recent);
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
                    v.extend(self.save_row(c.at, &c.name));
                }
                v
            }
            _ => vec![],
        }
    }
}

#[cfg(test)]
pub(crate) mod tests;
