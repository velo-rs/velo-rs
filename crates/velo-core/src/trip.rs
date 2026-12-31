//! A route through several places: which ones, the ways from each to the next, and going on at a stop.
//!
//! What is ridden is the way to the next stop. Of the ways after it only the length and a thin line are kept. The way onwards is
//! looked for shortly before a stop, from there and in the direction in which one arrives, so that whoever only passes has
//! it at once. A stop has been reached when one was near it: nobody is sent back for the last metres.
use crate::build::simplify;
use crate::geo::{bearing, Pt};
use crate::goals::{Goals, LATELY};
use crate::guide::{Aim, Finder, Passing, Way, RETRY_MS};
use crate::icons::Icon;
use crate::nav::State;
use crate::net::{Request, WayTicket};
use crate::pages::{button, Act, Open, Page, Row};
use crate::roads::{Goal, Mix, Rider};
use crate::route::Route;
use crate::saved::{same, Place};
use crate::sound::Sound;
use crate::ui::App;
use crate::units::passed;
use alloc::{boxed::Box, string::String, sync::Arc, vec, vec::Vec};

/// So many places in all. They have to fit among the last ones, which is where they survive a restart.
pub const MOST: usize = LATELY;
/// So long before a stop the way onwards is looked for.
const EARLY_M: f32 = 1_500.0;
/// So near to a stop the way goes on, or once the stop is this much farther away again.
const AT_M: f32 = 15.0;
/// Whoever is so near to the stop can take the way that begins there.
const HERE_M: f32 = 100.0;
/// After so many ways to a stop that were not taken, the rider is asked whether they still want to go there.
const IGNORED: u8 = 3;
/// How far the thin line may be from the road, and so many points it has at most.
const LINE_M: f32 = 12.0;
const LINE: usize = 400;

/// What is known of the way to a stop from the one before it.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Leg {
    pub metres: f32,
    pub up: Option<f32>,
    pub mix: Mix,
    /// There may be a shorter one on a map that is missing.
    pub limited: bool,
    pub line: Vec<Pt>,
    /// The direction in which one arrives.
    pub course: Option<f32>,
}
impl Leg {
    pub fn of(r: &Route) -> Leg {
        let mut line = r.pts.clone();
        let mut close = LINE_M / r.pts[0].metres_per_unit();
        while line.len() > LINE {
            line = simplify(&line, close);
            close *= 2.0;
        }
        Leg { metres: r.length(), up: r.has_heights().then(|| r.climbing()), mix: r.mix, limited: r.coverage_limited, line, course: arrives(r) }
    }
    pub fn add(&mut self, l: &Leg) {
        self.metres += l.metres;
        self.up = self.up.zip(l.up).map(|(a, b)| a + b);
        self.mix.iter_mut().zip(l.mix).for_each(|(a, b)| *a += b);
        self.limited |= l.limited;
    }
}
/// The direction of the last metres.
pub(crate) fn arrives(r: &Route) -> Option<f32> {
    let end = *r.pts.last()?;
    let far = |p: &&Pt| p.units_to(end) * end.metres_per_unit() > 5.0;
    r.pts.iter().rev().find(far).map(|p| bearing(*p, end))
}

pub(crate) struct Stop {
    pub at: Pt,
    pub name: String,
    /// Not known any more after a restart.
    pub leg: Option<Leg>,
}
/// The way onwards from the next stop, looked for in good time.
struct Early {
    id: u32,
    to: Pt,
    _owner: Arc<()>,
    way: Option<Result<Box<Route>, String>>,
}
/// The stops after the one that the way leads to.
#[derive(Default)]
pub(crate) struct Trip {
    pub ahead: Vec<Stop>,
    /// The next stop, as long as there is no way to it.
    pub next: Option<Place>,
    early: Option<Early>,
    /// The rider was as good as at the next stop, and how near they have been.
    pub near: bool,
    least: Option<f32>,
    asked: bool,
}
impl Trip {
    /// Whether to wait a little before the way onwards is shown: it often begins with turning round.
    pub fn not_yet(&mut self, near: f32, left: f32) -> bool {
        let least = self.least.get_or_insert(near);
        *least = least.min(near);
        !self.ahead.is_empty() && left > AT_M && near < *least + AT_M
    }
}

/// The places of a plan, and the ways between them.
#[derive(Default)]
pub(crate) struct Parts {
    /// The places after the first.
    pub more: Vec<Place>,
    /// To each of them, for each of the three kinds of ways.
    pub legs: [Vec<Leg>; 3],
    /// Why there is no way to the next of them.
    pub broken: [Option<String>; 3],
    /// Changed on the way, and not before setting off.
    pub under_way: bool,
}

/// What the map shows besides the way to the next stop: the thin lines of the others, and all stops in their order.
pub(crate) fn shown<'a>(pages: &[Open], goals: &'a Goals, finder: &'a Finder) -> (Vec<&'a [Pt]>, Vec<Pt>) {
    let about = match pages {
        [.., below, Open { page: Page::WayMap, .. }] => Some(&below.page),
        [.., o] => Some(&o.page),
        [] => None,
    };
    match (about, &goals.choice) {
        (Some(Page::Plan), Some(c)) if !c.parts.more.is_empty() => {
            (c.parts.legs[c.chosen].iter().map(|l| &l.line[..]).collect(), core::iter::once(c.at).chain(c.parts.more.iter().map(|p| p.0)).collect())
        }
        (Some(Page::Plan | Page::RideFile(_) | Page::RouteFile(_)), _) => Default::default(),
        _ => on_the_way(finder),
    }
}
fn on_the_way(f: &Finder) -> (Vec<&[Pt]>, Vec<Pt>) {
    let to = match &f.way {
        Some(Way { aim: Aim::Place(p, _), .. }) if !f.trip.ahead.is_empty() => *p,
        _ => return Default::default(),
    };
    let l = &f.trip.ahead;
    (l.iter().filter_map(|s| Some(&s.leg.as_ref()?.line[..])).collect(), core::iter::once(to).chain(l.iter().map(|s| s.at)).collect())
}

impl App<'_> {
    // ---- the plan ----

    /// A place that is chosen now becomes a stop of the plan.
    pub(crate) fn adding_stop(&self) -> bool {
        self.pages.iter().any(|o| matches!(o.page, Page::AddStop))
    }
    /// Where a loop ends: at the start of the ride, or here.
    pub(crate) fn round_ends(&self) -> Option<Pt> {
        self.set_off_from().or_else(|| self.here())
    }
    /// Before setting off it is ridden to last. On the way it is what the rider needs now. The start is always the end.
    pub(crate) fn add_stop(&mut self, at: Pt, name: String, now: u32) {
        while self.pages.len() > 1 && !matches!(self.pages.last().map(|o| &o.page), Some(Page::Plan)) {
            self.back(false);
        }
        let home = self.round_ends().is_some_and(|p| same(p, at));
        let Some(c) = self.goals.choice.as_mut() else { return };
        if c.places().iter().any(|p| same(p.0, at)) {
            return self.say("Already a stop", now);
        }
        let first = c.parts.under_way && !home;
        c.change(|l| if first { l.insert(0, (at, name)) } else { l.push((at, name)) });
        self.dirty = true;
        self.step_goals(now);
    }
    pub(crate) fn change_stops(&mut self, i: usize, up: bool, now: u32) {
        self.back(false);
        let Some(c) = self.goals.choice.as_mut().filter(|c| i <= c.parts.more.len()) else { return };
        c.change(|l| if up && i > 0 { l.swap(i - 1, i) } else if l.len() > 1 { drop(l.remove(i)) });
        self.dirty = true;
        self.step_goals(now);
    }
    /// The page of one of them.
    pub(crate) fn stop_rows(&self, i: usize) -> Vec<Row> {
        let Some(c) = self.goals.choice.as_ref().filter(|c| i <= c.parts.more.len()) else { return vec![] };
        vec![button("Ride to it earlier", i > 0, Act::MoveStop(i)), button("Remove stop", !c.parts.more.is_empty(), Act::DropStop(i))]
    }
    /// The stops that are still to come, to change them on the way.
    pub(crate) fn open_stops(&mut self, add: bool, now: u32) {
        let Some(Way { aim: Aim::Place(at, name), .. }) = &self.finder.way else { return };
        let (at, name) = (*at, name.clone());
        let more = self.finder.trip.ahead.iter().map(|s| (s.at, s.name.clone())).collect();
        self.choose_way(at, name, String::new(), now);
        if let Some(c) = self.goals.choice.as_mut() {
            c.parts = Parts { more, under_way: true, ..Parts::default() };
        }
        if add {
            self.open_page(Page::AddStop);
        }
    }

    /// All of these at once, for the simulated riders; `start_way` sets off once it is `planned`.
    pub fn plan_stops(&mut self, places: &[Place], now: u32) {
        let Some((at, name)) = places.first().cloned() else { return };
        self.choose_way(at, name, String::new(), now);
        places[1..].iter().for_each(|(p, n)| self.add_stop(*p, n.clone(), now));
    }
    /// Metres of the chosen way.
    pub fn planned(&self) -> Option<Result<f32, String>> {
        let c = self.goals.choice.as_ref()?;
        c.total(c.chosen).map(|t| t.map(|l| l.metres).map_err(|e| e.clone()))
    }
    /// How many places are still to come.
    pub fn stops_left(&self) -> usize {
        self.heads_to().map_or(0, |_| 1 + self.finder.trip.ahead.len())
    }

    // ---- on the way ----

    /// The rider wants to go to this place, and to no other.
    pub(crate) fn seek_only(&mut self, at: Pt, name: String, now: u32) {
        (self.finder.trip, self.goals.waiting) = (Trip::default(), 0);
        self.seek(Aim::Place(at, name), now);
    }
    /// The place that is headed for.
    fn heads_to(&self) -> Option<Place> {
        match &self.finder.way {
            Some(Way { aim: Aim::Place(p, n), .. }) => Some((*p, n.clone())),
            _ => self.finder.trip.next.clone(),
        }
    }
    /// Metres to the last stop, if they are known.
    pub(crate) fn to_last(&self) -> Option<f32> {
        let rest = self.finder.trip.ahead.iter().map(|s| Some(s.leg.as_ref()?.metres)).sum::<Option<f32>>()?;
        Some(self.to_go()? + rest)
    }
    /// All that are still to come are among the last places, in their order.
    pub(crate) fn remember_stops(&mut self) {
        if self.in_demo() {
            return;
        }
        let to = self.heads_to();
        for (at, name) in self.finder.trip.ahead.iter().map(|s| (s.at, s.name.clone())).rev().chain(to).collect::<Vec<_>>() {
            self.remember(at, &name);
        }
    }
    /// How many of the last places are still to come, to go on with after a restart.
    pub(crate) fn still_to_come(&self) -> u8 {
        if self.goals.waiting > 0 || self.in_demo() {
            return self.goals.waiting;
        }
        let all = self.heads_to().map(|p| p.0).into_iter().chain(self.finder.trip.ahead.iter().map(|s| s.at));
        all.zip(&self.goals.recent).take_while(|(a, b)| *a == b.0).count() as u8
    }
    /// After a restart.
    pub(crate) fn go_on_to_places(&mut self, now: u32) {
        let n = core::mem::take(&mut self.goals.waiting) as usize;
        let mut l = self.goals.recent.iter().take(n).cloned();
        let Some((at, name)) = l.next() else { return };
        let ahead: Vec<_> = l.map(|(at, name)| Stop { at, name, leg: None }).collect();
        self.finder.trip = Trip { next: (!ahead.is_empty()).then(|| (at, name.clone())), ahead, ..Trip::default() };
        self.seek(Aim::Place(at, name), now);
    }

    /// The rider has been here, or does not want to: the next stop counts.
    pub(crate) fn pass_stop(&mut self) -> Option<Place> {
        if self.finder.trip.ahead.is_empty() {
            return None;
        }
        self.finder.end_way();
        // They are under way. If the next one is right here as well, they do not set off beside it, but come past it.
        self.finder.passing = Passing::Away;
        let t = &mut self.finder.trip;
        let s = t.ahead.remove(0);
        (t.near, t.least, t.asked) = (false, None, false);
        t.next = Some((s.at, s.name));
        self.remember_stops();
        self.save_soon();
        self.finder.trip.next.clone()
    }
    pub(crate) fn next_stop(&mut self, now: u32) {
        let early = self.finder.trip.early.take();
        let Some((at, name)) = self.pass_stop() else { return };
        let aim = Aim::Place(at, name);
        // It begins at the stop, and whoever has skipped that may be far from it.
        let here = |r: &Route| self.pos.is_some_and(|p| p.units_to(r.pts[0]) * p.metres_per_unit() < HERE_M);
        match early.filter(|e| e.to == at).and_then(|e| e.way) {
            Some(Ok(r)) if here(&r) => self.take_way(*r, aim),
            _ => self.seek(aim, now),
        }
        self.dirty = true;
    }
    pub fn skip_stop(&mut self, now: u32) {
        self.next_stop(now);
        if let Some((_, name)) = self.heads_to() {
            self.say(&name, now);
        }
    }
    /// For every position: looks for the way onwards in good time.
    pub(crate) fn watch_stops(&mut self) {
        let Some(to) = self.finder.trip.ahead.first().map(|s| s.at) else { return };
        if self.finder.search.is_some() || self.finder.trip.early.as_ref().is_some_and(|e| e.to == to) {
            return;
        }
        let Some(Way { nav, aim: Aim::Place(..), .. }) = &self.finder.way else { return };
        if !nav.status().is_some_and(|s| s.state == State::On && !s.backwards && s.remaining < EARLY_M) {
            return;
        }
        let who = Rider { at: nav.route.pts[nav.route.pts.len() - 1], course: arrives(&nav.route), taste: self.taste() };
        self.finder.last_id += 1;
        let (id, owner) = (self.finder.last_id, Arc::new(()));
        let ticket = WayTicket::new(&owner);
        self.finder.trip.early = Some(Early { id, to, _owner: owner, way: None });
        self.send(Request::FindWay(id, who, Goal::To(to), ticket));
    }
    /// Whether the answer was for that. If not it comes back.
    pub(crate) fn on_early(&mut self, id: u32, found: Result<Box<Route>, String>) -> Option<Result<Box<Route>, String>> {
        let Some(e) = self.finder.trip.early.as_mut().filter(|e| e.id == id) else { return Some(found) };
        if let (Ok(r), Some(s)) = (&found, self.finder.trip.ahead.first_mut()) {
            // After a restart nobody knows how long it is.
            s.leg.get_or_insert_with(|| Leg::of(r));
        }
        e.way = Some(found);
        None
    }
    /// The next stop has no way yet: it is looked for again and again.
    pub(crate) fn step_stops(&mut self, now: u32) {
        let idle = self.finder.way.is_none() && self.finder.search.is_none() && self.finder.failed.is_none_or(|t| passed(now, t) >= RETRY_MS);
        if let Some((at, name)) = self.finder.trip.next.clone().filter(|_| idle && self.pos.is_some()) {
            self.seek(Aim::Place(at, name), now);
        }
    }
    /// Whoever goes elsewhere each time may not want to go there any more.
    pub(crate) fn offer_skipping(&mut self, now: u32) {
        let t = &self.finder.trip;
        if t.asked || t.ahead.is_empty() || self.finder.unused <= IGNORED || self.alert.is_some() {
            return;
        }
        self.finder.trip.asked = true;
        let name = self.heads_to().map_or(String::new(), |p| p.1);
        self.tell(Icon::Detour, "Skip stop?", self.fonts.small.fit(crate::saved::place_name(&name), crate::faces::ASK_ROOM), Sound::Note, now);
        if let Some(a) = self.alert.as_mut() {
            a.ask = Some(crate::ui::Ask::SkipStop);
        }
    }
    /// On the page of the navigation.
    pub(crate) fn stops_row(&self) -> Row {
        let n = self.finder.trip.ahead.len();
        let (name, value) = if n == 0 { ("Add stop", String::new()) } else { ("Stops", say!("{} more", n)) };
        crate::pages::row(name, value, crate::pages::Kind::Go, Act::Stops(n == 0))
    }
}

#[cfg(test)]
mod tests;
