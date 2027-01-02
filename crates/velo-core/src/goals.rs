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
use crate::saved::{place_name, same, Place, BEGAN};
use crate::search::{Found, What, STOPS, WANTED};
use crate::trip::{arrives, Leg, Parts, Stop, MOST};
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
    /// To the first place, or from there to the second and so on.
    part: usize,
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
    /// The places after this one.
    pub parts: Parts,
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
        (self.parts.legs, self.parts.broken) = Default::default();
    }

    /// All places, in the order in which they are ridden to.
    pub(crate) fn places(&self) -> Vec<Place> {
        core::iter::once((self.at, self.name.clone())).chain(self.parts.more.iter().cloned()).collect()
    }
    /// Changes them. The ways between those that stay as they were at the beginning are still good.
    pub(crate) fn change(&mut self, how: impl FnOnce(&mut Vec<Place>)) {
        let was = self.places();
        let mut l = was.clone();
        how(&mut l);
        let same = l.iter().zip(&was).take_while(|(a, b)| a.0 == b.0).count();
        if same == 0 {
            self.invalidate();
        }
        self.parts.legs.iter_mut().for_each(|v| v.truncate(same.saturating_sub(1)));
        self.parts.broken = Default::default();
        self.asked = self.asked.take().filter(|a| a.part < same);
        self.picture = None;
        (self.at, self.name) = l.remove(0);
        self.parts.more = l;
    }
    /// The part of this kind of way that is to be looked for next.
    fn wants(&self, i: usize) -> Option<usize> {
        let p = &self.parts;
        match &self.ways[i] {
            None => Some(0),
            Some(Ok(_)) if p.broken[i].is_none() && p.legs[i].len() < p.more.len() => Some(p.legs[i].len() + 1),
            _ => None,
        }
    }
    /// From where, and in which direction.
    fn begins(&self, i: usize, part: usize) -> Option<(Pt, Option<f32>)> {
        let way = self.ways[i].as_ref()?.as_ref().ok()?;
        Some(match part {
            0 => return None,
            1 => (self.at, arrives(way)),
            n => (self.parts.more[n - 2].0, self.parts.legs[i][n - 2].course),
        })
    }
    /// All of it, once every part is known; or why there is none.
    pub(crate) fn total(&self, i: usize) -> Option<Result<Leg, &String>> {
        let first = match self.ways[i].as_ref()? {
            Ok(r) => Leg { metres: r.length(), up: self.ascent[i], mix: r.mix, limited: r.coverage_limited, ..Leg::default() },
            Err(e) => return Some(Err(e)),
        };
        if let Some(e) = &self.parts.broken[i] {
            return Some(Err(e));
        }
        let all = &self.parts.legs[i];
        (all.len() == self.parts.more.len()).then(|| Ok(all.iter().fold(first, |mut a, l| { a.add(l); a })))
    }
}

#[derive(Default)]
pub(crate) struct Goals {
    pub hunt: Option<Hunt>,
    pub choice: Option<Choice>,
    /// The last places somebody went to, the newest first.
    pub recent: Vec<(Pt, String)>,
    /// So many of them were still to come when the unit went off, the newest first, and the ride goes on.
    pub waiting: u8,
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
        let mut choice = Choice { name, about, at, paved, from: None, ways: [None, None, None], ascent: [None; 3], missing: [None; 3], picture: None, parts: Parts::default(), asked: None, chosen: self.lean as usize };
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
        if self.goals.waiting > 0 && self.goals.go_on && self.pos.is_some() && !self.in_demo() {
            self.go_on_to_places(now);
        }
        self.step_stops(now);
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
        let adding = self.adding_stop();
        let (here, paved, course) = (self.here(), self.taste().paved, self.course.filter(|_| self.fix.speed_mps > 1.5));
        let Some(c) = self.goals.choice.as_mut() else { return };
        if c.paved != paved {
            c.invalidate();
            c.paved = paved;
        }
        let (None, Some(at)) = (&c.asked, here) else { return };
        // What is added on the way comes first, so all of it is looked for again.
        if adding && c.parts.under_way {
            return;
        }
        let Some((i, part)) = [c.chosen, 0, 1, 2].into_iter().find_map(|i| Some((i, c.wants(i)?))) else { return };
        let from = *c.from.get_or_insert((at, course));
        let (at, course) = c.begins(i, part).unwrap_or(from);
        let goal = Goal::To(if part == 0 { c.at } else { c.parts.more[part - 1].0 });
        self.finder.last_id += 1;
        let id = self.finder.last_id;
        let pending = Pending { id, index: i, part, owner: alloc::sync::Arc::new(()) };
        let ticket = WayTicket::new(&pending.owner);
        c.missing[i] = None;
        c.asked = Some(pending);
        self.send(Request::FindWay(id, Rider { at, course, taste: Taste { lean: Lean::ALL[i], paved, ..Taste::default() } }, goal, ticket));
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
        let Pending { index: i, part, .. } = c.asked.take()?;
        match found {
            _ if part == 0 => {
                c.ascent[i] = found.as_ref().ok().filter(|r| r.has_heights()).map(|r| r.climbing());
                c.ways[i] = Some(found);
            }
            Ok(r) => c.parts.legs[i].push(Leg::of(&r)),
            // The next stop is across the street.
            Err(e) if e == crate::roads::THERE => c.parts.legs[i].push(Leg { up: Some(0.0), ..Leg::default() }),
            Err(e) => c.parts.broken[i] = Some(format!("{}: {e}", c.parts.more[part - 1].1)),
        }
        if part > 0 {
            c.picture = None;
        }
        self.step_goals(now);
        None
    }
    /// Straight to a place, without the page that shows the ways. For the simulated riders.
    pub fn set_off_to(&mut self, at: Pt, name: &str, now: u32) {
        self.seek_only(at, name.into(), now);
    }
    /// The way that is ridden at present, if it is not the route itself.
    pub fn way(&self) -> Option<&Navigator> {
        self.finder.way.as_ref().map(|w| &w.nav)
    }
    pub(crate) fn pick_way(&mut self, i: usize) {
        if let Some(c) = self.goals.choice.as_mut() {
            c.picture = None;
            c.chosen = i.min(2);
        }
    }
    /// Sets off on the way that was chosen.
    pub fn start_way(&mut self, now: u32) {
        let paved = self.taste().paved;
        let Some(c) = self.goals.choice.as_mut().filter(|c| c.paved == paved) else { return };
        let i = c.chosen;
        if !c.total(i).is_some_and(|t| t.is_ok()) {
            return;
        }
        let Some(Ok(r)) = c.ways[i].take() else { return };
        let legs = core::mem::take(&mut c.parts.legs[i]);
        let ahead = core::mem::take(&mut c.parts.more).into_iter().zip(legs).map(|((at, name), l)| Stop { at, name, leg: Some(l) }).collect();
        let (at, name) = (c.at, c.name.clone());
        self.goals.choice = None;
        self.lean = Lean::ALL[i];
        let mut nav = Navigator::new(*r);
        if let Some(p) = self.pos {
            nav.begin_here(p);
        }
        self.stop_preview();
        self.drop_round();
        let left_at = self.finder.left_at;
        self.finder.forget();
        (self.finder.left_at, self.finder.set_off) = (left_at, self.pos);
        self.finder.way = Some(Way { nav, aim: Aim::Place(at, name.clone()), joins: 0.0, began: 0.0 });
        self.finder.trip.ahead = ahead;
        self.goals.waiting = 0;
        (self.beeped, self.hint) = (None, None);
        if let Some(f) = self.fake.as_mut() {
            f.way = Default::default();
        }
        self.remember_stops();
        self.back(true);
        self.overview(now);
        self.say(&name, now);
        self.save_settings();
    }
    /// Keeps a place in the list of the last ones.
    pub(crate) fn remember(&mut self, at: Pt, name: &str) {
        self.goals.recent.retain(|r| !same(r.0, at));
        self.goals.recent.insert(0, (at, short(name)));
        self.goals.recent.truncate(LATELY);
    }

    // ---- what is on the pages ----

    /// Where this ride began, if one can be led back there.
    pub(crate) fn set_off_from(&self) -> Option<Pt> {
        self.ride.trail.first().copied().filter(|_| self.ride.trail.len() > 3 && self.pos.is_some())
    }
    /// The places of a plan, if there are several, and one more.
    fn stops(&self, v: &mut Vec<Row>, c: &Choice) {
        let all = c.places();
        if all.len() > 1 {
            v.push(head("Stops"));
            // Each with how far it is from the one before.
            let far = |i: usize| if i == 0 { c.ways[c.chosen].as_ref()?.as_ref().ok().map(|r| r.length()) } else { c.parts.legs[c.chosen].get(i - 1).map(|l| l.metres) };
            let u = self.units();
            v.extend(all.iter().enumerate().map(|(i, p)| go(&format!("{}  {}", i + 1, p.1), far(i).map_or(String::new(), |m| u.distance(m)), Page::Stop(i))));
        }
        v.push(row("Add stop", if all.len() < MOST { String::new() } else { say!("{} of {}", MOST, MOST) }, if all.len() < MOST { Kind::Go } else { Kind::Button(false) }, Act::Open(Page::AddStop)));
    }
    fn no_gps(&self, v: &mut Vec<Row>) {
        if self.pos.is_none() && self.here().is_some() {
            self.paragraph(v, "No GPS. Using the map centre.");
        }
    }
    pub(crate) fn goal_rows(&self, p: &Page) -> Vec<Row> {
        let u = self.units();
        let away = |p: Pt| self.here().map_or(String::new(), |q| u.distance(q.units_to(p) * q.metres_per_unit()));
        let place = |name: &str, about: &str, at: Pt| Row { kind: Kind::Two(about.into()), ..row("", away(at), Kind::Go, Act::WayTo(at, name.into(), about.into())).named(place_name(name)) };
        match p {
            Page::WhereTo | Page::AddStop => {
                let adding = matches!(p, Page::AddStop);
                let ok = self.here().is_some();
                let known = |(p, n): &(Pt, String)| row("", away(*p), Kind::Go, Act::WayTo(*p, n.clone(), String::new())).named(place_name(n));
                let mut v: Vec<Row> = vec![
                    row("Find a place", "", Kind::Go, Act::Open(Page::Find(Box::new(Keyboard::search())))).with(Mark::Icon(Icon::Search)),
                    go("Nearby", String::new(), Page::Nearby).with(Mark::Icon(Icon::Near)),
                    if adding { go("Point on the map", String::new(), Page::Browse).with(Mark::Icon(Icon::Map)) } else { go("Routes", String::new(), Page::Routes).with(Mark::Icon(Icon::Route)) },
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
                if let Some(p) = self.round_ends().filter(|_| adding) {
                    let name = if self.set_off_from().is_some() { "Back to start" } else { "Back here" };
                    v.push(row(name, "", Kind::Go, Act::WayTo(p, BEGAN.into(), String::new())).with(Mark::Icon(Icon::Navigate)));
                } else if let Some(p) = self.set_off_from() {
                    v.push(row("Back to start", away(p), Kind::Go, Act::Seek(Aim::Place(p, BEGAN.into()))).with(Mark::Icon(Icon::Navigate)));
                }
                if !self.in_demo() {
                    if let Some(p) = self.pin {
                        v.push(row("Marked place", away(p), Kind::Go, Act::WayTo(p, "Marked place".into(), String::new())).with(Mark::Icon(Icon::Pin)));
                    }
                    let recent: Vec<_> = self.goals.recent.iter().filter(|r| self.saved_at(r.0).is_none()).map(known).collect();
                    if !recent.is_empty() {
                        v.push(head("Recent"));
                        v.extend(recent);
                        if !adding {
                            v.push(button("Clear recent places", true, Act::ForgetPlaces));
                        }
                    }
                }
                if !adding {
                    self.paragraph(&mut v, "Or press and hold on the map.");
                }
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
                        self.paragraph(&mut v, &say!("\"{}\" is not on the maps here. Only maps on the unit are searched.", h.label));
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
                let several = !c.parts.more.is_empty();
                if !c.about.is_empty() && !several {
                    v.push(text(c.about.clone()));
                }
                self.no_gps(&mut v);
                for (i, l) in Lean::ALL.iter().enumerate() {
                    let on = c.chosen == i;
                    let (value, mix) = match c.total(i) {
                        Some(Ok(t)) => (format!("{}, {}", u.distance(t.metres), about(self.pace.flat(t.metres))), t.mix),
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
                match c.total(c.chosen) {
                    Some(Ok(t)) => {
                        if t.limited {
                            self.paragraph(&mut v, "Long detour. Check nearby maps for gaps.");
                            check_map(&mut v);
                        }
                        if let Some(up) = t.up {
                            v.push(info("Climbing", u.height(up)));
                        }
                        v.push(main("Go", true, Act::StartWay));
                        self.stops(&mut v, c);
                        if c.picture.is_some() {
                            v.push(row("Map", "", Kind::Picture(crate::pages::PICTURE_H), Act::Open(Page::WayMap)));
                        }
                        let all = t.mix.iter().sum::<f32>().max(1.0);
                        for (i, m) in t.mix.iter().enumerate().filter(|(i, m)| **m / all > 0.02 || c.paved && *i == 4 && **m > 0.0) {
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
                        if several {
                            self.stops(&mut v, c);
                        }
                    }
                    None if several => self.stops(&mut v, c),
                    None => {}
                }
                if several {
                    return v;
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
