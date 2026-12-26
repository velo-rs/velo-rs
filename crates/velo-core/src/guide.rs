//! What happens as the rider moves: following the route, finding a way back to it, telling of turns in time,
//! and keeping the map at a useful scale.
use crate::units::passed;
use crate::dev::Setting;
use crate::fake::{demo_place, FakeGps};
use crate::geo::{norm360, turn, Pt};
use crate::nav::{Entry, Navigator, State, Status};
use crate::sound::Sound;
use crate::net::Request;
use crate::nmea::Fix;
use crate::render::View;
use crate::icons::Icon;
use crate::roads::{Goal, Rider, Taste};
use crate::route::{Route, Turn};
use crate::figures::Figure;
use crate::ui::App;
use alloc::{boxed::Box, string::String, vec::Vec};

/// So long off the route before a way back is looked for: long enough for a car park or a wrong lane.
const PATIENCE_MS: u32 = 8_000;
/// After a search that found nothing.
const RETRY_MS: u32 = 30_000;
/// How far ahead on the route a way back may lead.
const AHEAD_M: f32 = 4_000.0;
/// After zooming by hand the scale stays for this long.
const HANDS_OFF_MS: u32 = 60_000;
/// Leaving the route is beeped for once in this time.
const LOST_AGAIN_MS: u32 = 30_000;
/// A way back that is longer than this has climbs of its own to tell of.
const LONG_BACK_M: f32 = 2_000.0;

/// Where a way that was looked for leads.
#[derive(Clone, PartialEq, Debug)]
pub enum Aim {
    /// Back to the route.
    Back,
    /// To its start, not to whatever part of it is nearest.
    Start,
    /// Off it and back on, past a closed stretch of so many metres.
    Around(f32),
    Place(Pt, String),
}

pub(crate) struct Way {
    pub nav: Navigator,
    pub aim: Aim,
    /// How far along the route it comes back.
    pub joins: f32,
    /// Metres of the route ridden when it began.
    pub(crate) began: f32,
}

/// A search that the other thread is busy with.
pub(crate) struct Search {
    pub id: u32,
    pub aim: Aim,
    _owner: alloc::sync::Arc<()>,
    /// The first try had too little memory.
    again: bool,
}

/// Everything about finding the way, apart from the route itself.
#[derive(Default)]
pub(crate) struct Finder {
    pub way: Option<Way>,
    pub search: Option<Search>,
    pub(crate) last_id: u32,
    /// Since when the rider has been neither on the route nor on a way to it.
    pub(crate) lost: Option<u32>,
    /// When a search last found nothing; the next one waits a little.
    failed: Option<u32>,
    /// The rider wants no way now. That holds until they are on the route again or ask for one.
    declined: bool,
    /// Since when the rider has been hardly moving near the end, and when that was last seen.
    pub stays: Option<(u32, u32)>,
    /// Where on the route the rider last was; `None` if they never were.
    pub left_at: Option<f32>,
    /// The round of a loop at whose end the rider was told that it is over.
    pub told: Option<u32>,
}

impl Finder {
    /// Nothing is followed or looked for any more. Questions go on being counted, or a late answer to an old one would pass
    /// for that to a new one.
    pub fn forget(&mut self) {
        *self = Finder { last_id: self.last_id, ..Finder::default() };
    }
    fn aims_at_start(&self) -> bool {
        self.way.as_ref().is_some_and(|w| w.aim == Aim::Start) || self.search.as_ref().is_some_and(|s| s.aim == Aim::Start)
    }
    /// The way has served.
    pub fn end_way(&mut self) {
        (self.way, self.search, self.lost, self.stays) = (None, None, None, None);
    }
}

/// The scale the map moves to by itself.
#[derive(Default)]
pub(crate) struct AutoZoom {
    goal: Option<f32>,
    since: u32,
    near: bool,
    /// Zoomed by hand at this time.
    pub held: Option<u32>,
    speed: f32,
}

/// What to tell the rider about the way, above everything else.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Notice {
    None,
    /// The cue, and the metres to it.
    Turn(usize, f32),
    /// Not on the route: the metres to it, and its direction. `true` if the rider was on it before.
    Off(f32, f32, bool),
    /// On the route, but against its direction.
    WrongWay,
    /// Too fast for a bend: see `App::bend`.
    Bend(bool),
}
/// What a card is about, to know the same one again.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Hint {
    Turn,
    Off,
    WrongWay,
    Bend,
}

impl<'a> App<'a> {
    /// What leads the rider now: a way that was looked for, else the route.
    pub(crate) fn guide(&self) -> Option<&Navigator> {
        self.finder.way.as_ref().map(|w| &w.nav).or(self.nav.as_ref())
    }
    /// The line that climbs, heights and turns are told of. A way to a place, or a long one, counts like a route; during
    /// a short way back to the route, that goes on being what the ride is about.
    pub(crate) fn followed(&self) -> Option<&Navigator> {
        let back = |w: &&Way| self.nav.is_none() || match w.aim {
            Aim::Place(..) | Aim::Start => true,
            Aim::Back | Aim::Around(_) => w.nav.route.length() > LONG_BACK_M && w.nav.profile.is_some(),
        };
        self.finder.way.as_ref().filter(back).map(|w| &w.nav).or(self.nav.as_ref())
    }
    pub(crate) fn status(&self) -> Option<&Status> {
        self.guide().and_then(|n| n.status())
    }
    pub fn on_a_way(&self) -> bool {
        self.finder.way.is_some()
    }
    /// What the rider is on the way to: the place, or the name of the route.
    pub(crate) fn destination(&self) -> Option<String> {
        match self.finder.way.as_ref().map(|w| &w.aim) {
            Some(Aim::Place(_, name)) => Some(name.clone()),
            _ => self.nav.as_ref().map(|n| n.route.name.clone()),
        }
    }
    /// The time of day at the end, as it is shown.
    pub(crate) fn arrival(&self) -> Option<String> {
        Some(self.units().clock(self.local_time_in(self.seconds_to_go()? as u32)?))
    }
    /// Metres left to the end, over the way back if there is one.
    pub(crate) fn to_go(&self) -> Option<f32> {
        match (&self.finder.way, &self.nav) {
            (Some(w), n) => {
                let rest = n.as_ref().filter(|_| !matches!(w.aim, Aim::Place(..))).map_or(0.0, |n| n.route.length() - w.joins);
                Some(w.nav.status().map_or(w.nav.route.length(), |s| s.remaining) + rest.max(0.0))
            }
            (None, Some(n)) => Some(n.status().map_or(n.route.length(), |s| s.remaining)),
            _ => None,
        }
    }

    /// Learns how fast the rider is, and looks every ten seconds what that means for the rest of the route.
    fn watch_pace(&mut self, now: u32) {
        if self.fix.speed_mps >= 1.2 {
            let on = |n: &&Navigator| n.status().is_some_and(|s| s.state == State::On && !s.backwards);
            let g = self.followed().filter(on).and_then(|n| Some(n.profile.as_ref()?.grade(n.status()?.along)));
            self.pace.learn(self.fix.speed_mps, g);
        }
        let Some(m) = self.to_go() else { return self.pace.forget_route() };
        if self.paced.is_some_and(|(t, d)| passed(now, t) < 10_000 && (d - m).abs() < 500.0) {
            return;
        }
        self.paced = Some((now, m));
        let rest = |n: &'_ Navigator, left: f32| (n.route.length() - left, n.route.length());
        let mut parts: Vec<(Option<&crate::climbs::Profile>, f32, f32)> = Vec::new();
        if let Some(w) = &self.finder.way {
            let (from, to) = rest(&w.nav, w.nav.status().map_or(w.nav.route.length(), |s| s.remaining));
            parts.push((w.nav.profile.as_ref(), from, to));
            if let Some(n) = self.nav.as_ref().filter(|_| !matches!(w.aim, Aim::Place(..))) {
                parts.push((n.profile.as_ref(), w.joins, n.route.length()));
            }
        } else if let Some(n) = &self.nav {
            let (from, to) = rest(n, m);
            parts.push((n.profile.as_ref(), from, to));
        }
        self.pace.look_ahead(&parts);
    }

    /// So many metres before a turn the card that shows it comes in.
    pub(crate) fn notice_from(&self) -> f32 {
        (self.fix.speed_mps * 25.0).max(200.0)
    }
    pub(crate) fn notice(&self) -> Notice {
        let Some(s) = self.status() else { return Notice::None };
        match s.state {
            // See `arrive`.
            State::Finished => Notice::None,
            State::On if s.arrived && s.backwards => Notice::None,
            // Asked whether to turn the route instead: that is enough for now.
            State::On if s.backwards && self.alert.as_ref().is_some_and(|a| a.ask == Some(crate::ui::Ask::TurnRoute)) => Notice::None,
            State::On if s.backwards => Notice::WrongWay,
            // On it already; the next fixes will tell in which direction.
            State::Joining if s.off_by < 30.0 && self.finder.lost.zip(self.fix_at).is_none_or(|(a, b)| passed(b, a) < 6_000) => Notice::None,
            State::Off | State::Joining => Notice::Off(s.off_by, s.way_back, self.finder.left_at.is_some()),
            State::On if !self.on_a_way() && self.nav.as_ref().is_some_and(|n| n.facing_away()) => Notice::None,
            // Of a turn and a bend, the one that comes first.
            State::On => match (s.next, &self.bend) {
                (next, Some(b)) if next.is_none_or(|n| b.ahead < n.1) => Notice::Bend(b.late),
                (Some((i, d)), _) if d < self.notice_from() => Notice::Turn(i, d),
                _ => Notice::None,
            },
        }
    }

    /// What the pressure sensor measures: pascals, and its temperature.
    pub fn on_weather(&mut self, pascals: f32, celsius: f32) {
        // Warmed a little by the unit itself, and slow to follow.
        self.celsius = Some(self.celsius.map_or(celsius, |o| o + (celsius - o) * 0.1));
        if !self.in_demo() {
            self.ride.on_pressure(pascals);
        }
    }

    pub fn on_fix(&mut self, mut f: Fix, now: u32) {
        self.compare_clocks(&f, now);
        if self.in_demo() {
            return;
        }
        self.wheel_speed(&mut f, now);
        if self.previewing() {
            // Whoever sits at home may watch it although there are satellites. Whoever sets off needs the real thing.
            let Some(k) = self.fake.as_mut() else { return };
            k.setting_off = if f.pos.is_some() && f.speed_mps > 2.0 { k.setting_off + 1 } else { 0 };
            if k.setting_off < 5 {
                return;
            }
            self.stop_preview();
        }
        match self.reckon.on_fix(f, now) {
            Some(f) => self.apply(f, now),
            // The estimate goes on in its place.
            None if self.reckon.active() => {}
            None => self.apply(f, now),
        }
    }
    /// How much the unit was shaken in the last second.
    pub fn on_shake(&mut self, x: f32, now: u32) {
        self.reckon.on_shake(x, now);
    }
    /// Several times a second: goes on without the satellites.
    pub(crate) fn reckon(&mut self, now: u32) {
        if self.in_demo() || self.previewing() {
            return;
        }
        let on = |n: &'_ Navigator| n.status().is_some_and(|s| s.state == State::On && !s.backwards);
        let way = self.finder.way.as_ref();
        let line = way.map(|w| &w.nav).filter(|n| on(n)).or(self.nav.as_ref().filter(|n| on(n)));
        let line = line.map(|n| (&n.route, n.place()));
        // At the end of a way to the route that is what comes next, though it takes a moment until they are on it.
        let ends = way.filter(|w| !matches!(w.aim, Aim::Place(..)) && w.nav.status().is_some_and(|s| s.state == State::Finished));
        let line = line.or_else(|| Some((&self.nav.as_ref()?.route, ends?.joins)));
        let was = self.reckon.active();
        if let Some(f) = self.reckon.step(now, self.sensors.speed(now), line) {
            self.apply(f, now);
        }
        if was != self.reckon.active() {
            self.dirty = true;
        }
    }

    fn apply(&mut self, f: Fix, now: u32) {
        if let Some(s) = self.move_to(f, now) {
            self.play(s);
        }
        self.watch_ride(now);
        if !self.in_demo() && !self.previewing() {
            self.record(now);
        }
    }

    /// Returns what should be heard about it.
    #[inline(never)]
    fn move_to(&mut self, f: Fix, now: u32) -> Option<Sound> {
        self.dirty = true;
        self.fix = f;
        if !self.previewing() {
            let slowest = self.slowest();
            self.ride.on_fix(&f, now, slowest);
        }
        let Some(pos) = f.pos else {
            self.waited |= self.pos.is_none();
            return None;
        };
        // Whoever has waited for the satellites is told; nobody else.
        let first = core::mem::take(&mut self.waited) && !self.in_demo() && !self.previewing();
        self.fix_at = Some(now);
        self.pos = Some(pos);
        if f.speed_mps >= 1.2 {
            if let Some(c) = f.course {
                // Turned a little at a time, so the map does not twitch with the GPS.
                self.course = Some(self.course.map_or(c, |o| norm360(o + turn(o, c) * if turn(o, c).abs() > 60.0 { 1.0 } else { 0.6 })));
            }
        }
        self.zoom.speed += (f.speed_mps - self.zoom.speed) * 0.2;
        let renewed = self.nav.as_ref().map(|n| (n.renewed, n.rounds));
        let was_over = self.round_over();
        let guided = self.finder.way.as_ref().and_then(|w| w.nav.status()).is_some_and(|s| s.state == State::On && !s.backwards);
        // Without a way to its start, and none being looked for, the rider finds it alone, or begins somewhere else.
        let to_start = self.finder.aims_at_start();
        let route = self.nav.as_mut().map(|n| {
            n.guided = guided;
            n.to_start &= to_start;
            n.update(pos, f.course, f.speed_mps)
        });
        if self.nav.as_ref().is_some_and(|n| n.entry == Entry::Nearest && !n.to_start) {
            // They ride along its middle: then its start is no longer looked for.
            self.finder.way.take_if(|w| w.aim == Aim::Start);
            self.finder.search.take_if(|s| s.aim == Aim::Start);
        }
        if let (Some(old), Some(n)) = (renewed, &self.nav) {
            if old.0 != n.renewed {
                let round = (old.1 != n.rounds).then_some(n.rounds + 1);
                self.counted_anew(round, now);
            }
        }
        self.offer_other_way(now);
        if let Some(s) = route.filter(|s| matches!(s.state, State::On | State::Finished)) {
            // Its start still has to come if that is where the rider is going.
            if !self.nav.as_ref().is_some_and(|n| n.seeks_start()) {
                self.finder.left_at = Some(s.along);
                self.finder.search.take_if(|pending| pending.aim == Aim::Back);
            }
            self.finder.declined = false;
        }
        if let Some(w) = self.finder.way.as_mut() {
            w.nav.update(pos, f.course, f.speed_mps);
        }
        self.watch_end(was_over, now);
        self.follow_way(now);
        self.watch_pace(now);
        let bend = self.watch_bends();
        let beep = self.warn(now);
        self.watch_climbs(now);
        // Of two things at once, the more urgent one.
        beep.max(bend).max(first.then_some(Sound::Fix))
    }

    /// The loop begins somewhere else now, or a new round has begun: the numbers of turns, bends and climbs are
    /// new, and nothing that was said about the old ones counts.
    fn counted_anew(&mut self, round: Option<u32>, now: u32) {
        (self.beeped, self.hint, self.hushed, self.paced) = (None, None, None, None);
        (self.bend, self.bend_said) = (None, None);
        (self.peek, self.climbing) = (None, None);
        match round {
            Some(n) => self.say(&alloc::format!("Round {n}"), now),
            None => self.say("A loop: it ends here", now),
        }
    }
    /// A loop can be ridden both ways round. Whoever does so from the beginning is asked once, not sent back.
    fn offer_other_way(&mut self, now: u32) {
        let other = self.nav.as_ref().is_some_and(|n| n.other_way_round()) && !self.on_a_way();
        if !other {
            self.asked_way = self.asked_way && self.nav.as_ref().is_some_and(|n| n.status().is_some_and(|s| s.state != State::On || s.backwards));
        } else if !self.asked_way && self.alert.is_none() {
            self.asked_way = true;
            self.tell(Icon::UTurn, "Reverse?", "Riding opposite".into(), Sound::Note, now);
            if let Some(a) = self.alert.as_mut() {
                a.ask = Some(crate::ui::Ask::TurnRoute);
            }
        }
    }
    /// The loop ends where it was drawn to end, although the rider began somewhere else.
    pub(crate) fn as_drawn(&mut self, now: u32) {
        self.keep_drawn = true;
        let name = self.route_name.clone();
        self.request_route(&name);
        self.say("It ends at its own start", now);
    }
    /// The route in the other direction, from where the rider is.
    pub(crate) fn turn_route(&mut self) {
        let Some(n) = self.nav.take() else { return };
        self.route_name = match self.route_name.strip_prefix('<') {
            Some(n) => n.into(),
            None if self.route_name.is_empty() => String::new(),
            None => alloc::format!("<{}", self.route_name),
        };
        let mut n = Navigator::new(n.route.reversed());
        if let Some(h) = self.ride.trail.first() {
            n.set_off(*h);
        }
        self.nav = Some(n);
        // Its turns in this direction come in a moment, from the map.
        if !self.route_name.is_empty() {
            self.request_route(&self.route_name.clone());
        }
        self.finder.forget();
        (self.beeped, self.hint, self.hushed, self.paced) = (None, None, None, None);
        (self.bend, self.bend_said, self.peek, self.climbing) = (None, None, None, None);
        (self.was_off, self.lost_said) = (false, None);
        self.dirty = true;
        self.save_settings();
    }
    /// After a restart in the middle of a ride: goes along the way ridden so far once more, so that a loop ends
    /// where it would have, and the right leg of the route is known.
    pub(crate) fn relive(&mut self) {
        if !self.reliving.0 || !self.reliving.1 || self.in_demo() {
            return;
        }
        self.reliving = (false, false);
        let Some(n) = self.nav.as_mut() else { return };
        let t = &self.ride.trail;
        let (mut i, mut lost) = (1, 0);
        while i < t.len() {
            let course = crate::geo::bearing(t[i - 1], t[i]);
            let s = n.update(t[i], Some(course), 5.0);
            // Away from the route all of it is searched each time, which takes long.
            let on = matches!(s.state, State::On | State::Finished);
            lost = if on { 0 } else { lost + 1 };
            i += 1 + lost / 4;
        }
        self.finder.left_at = n.status().filter(|s| s.state != State::Joining && !n.seeks_start()).map(|s| s.along);
        (self.beeped, self.hint) = (None, None);
        self.dirty = true;
    }
    pub(crate) fn taste(&self) -> Taste {
        Taste { lean: self.lean, paved: self.settings.on(Setting::Paved) }
    }

    /// Ends a way that has served, and starts a search when one is needed.
    fn follow_way(&mut self, now: u32) {
        let of = |n: Option<&Navigator>| n.and_then(|n| n.status().copied());
        let (route, way) = (of(self.nav.as_ref()), of(self.finder.way.as_ref().map(|w| &w.nav)));
        let on = route.is_some_and(|s| s.state == State::On);
        if on && self.finder.way.is_none() && self.finder.aims_at_start() && route.is_some_and(|r| r.along < 150.0) {
            // They were there before the answer.
            self.finder.end_way();
            self.nav.iter_mut().for_each(|n| n.at_start());
            return;
        }
        if let Some(w) = &self.finder.way {
            let there = match &w.aim {
                // See `watch_end`.
                Aim::Place(..) => false,
                // Any point of the route will do, but after a closed stretch it has to be the far end of it.
                Aim::Back => on,
                // Its other parts may be crossed on the way there.
                Aim::Start => on && route.is_some_and(|r| (r.along - w.joins).abs() < 150.0),
                Aim::Around(skip) => on && route.is_some_and(|r| r.along > (w.joins - 60.0).max(w.began + skip * 0.5)),
            };
            if there {
                let start = w.aim == Aim::Start;
                self.finder.end_way();
                if let Some(n) = self.nav.as_mut().filter(|_| start) {
                    n.at_start();
                }
                return;
            }
        }
        let lost = match (way, route) {
            (Some(s), _) => s.state == State::Off || s.state == State::Finished,
            (None, Some(s)) => matches!(s.state, State::Off | State::Joining),
            _ => false,
        };
        if !lost {
            self.finder.lost = None;
            return;
        }
        let since = *self.finder.lost.get_or_insert(now);
        if passed(now, since) <= PATIENCE_MS || self.fix.speed_mps <= 1.0 {
            return;
        }
        if self.about_there() {
            return self.arrive(now);
        }
        let idle = self.finder.search.is_none() && !self.nav.as_ref().is_some_and(|n| n.on_another_part()) && self.opt(crate::setup::Opt::Reroute) == 0;
        if idle && !self.finder.declined && self.finder.failed.is_none_or(|t| passed(now, t) >= RETRY_MS) {
            let aim = self.finder.way.as_ref().map_or_else(|| self.way_to_it(), |w| w.aim.clone());
            self.seek(aim, now);
        }
    }

    /// Whoever has ridden a part of the route goes back to it, and whoever has not begun it may have to go to its start.
    fn way_to_it(&self) -> Aim {
        let start = self.nav.as_ref().zip(self.pos).is_some_and(|(n, p)| n.seeks_start() || self.finder.left_at.is_none() && n.from_start(p));
        if start { Aim::Start } else { Aim::Back }
    }
    /// From here on the whole route counts again.
    fn all_of_it(&mut self) {
        if let Some(n) = self.nav.as_mut() {
            n.to_start = false;
        }
    }
    /// The route has not been begun: then it can be chosen where.
    pub(crate) fn not_begun(&self) -> bool {
        self.nav.as_ref().is_some_and(|n| n.seeks_start()) || self.finder.left_at.is_none()
    }
    /// The rider has asked for a way themselves.
    pub(crate) fn seek_by_hand(&mut self, aim: Aim, now: u32) {
        self.finder.declined = false;
        if self.not_begun() {
            self.all_of_it();
            if let Some(n) = self.nav.as_mut() {
                match aim {
                    Aim::Start => n.entry = Entry::Start,
                    Aim::Back => n.entry = Entry::Nearest,
                    _ => {}
                }
            }
        }
        self.seek(aim, now);
    }
    pub(crate) fn drop_way(&mut self) {
        (self.finder.way, self.finder.search) = (None, None);
        self.finder.declined = true;
        self.all_of_it();
    }

    /// Looks for a way. The answer comes later, through `on_way`.
    pub(crate) fn seek(&mut self, aim: Aim, now: u32) {
        let Some(at) = self.pos else { return self.say("Waiting for GPS", now) };
        let goal = match (&aim, &self.nav) {
            (Aim::Place(p, _), _) => Goal::To(*p),
            (_, None) => return,
            (Aim::Start, Some(n)) => Goal::Rejoin { ahead: samples(&n.route, 0.0, n.first_part()), skip: 0.0, start: true },
            (_, Some(n)) => {
                // Never been on it: from the start if that is not far from where one is, else from here on.
                let from = self.finder.left_at.unwrap_or_else(|| Some(n.nearest(at)).filter(|a| *a > 1500.0).unwrap_or(0.0));
                let skip = if let Aim::Around(m) = aim { m } else { 0.0 };
                Goal::Rejoin { ahead: samples(&n.route, from, skip + AHEAD_M), skip, start: false }
            }
        };
        if let Some(n) = self.nav.as_mut().filter(|_| !matches!(aim, Aim::Place(..))) {
            n.to_start = aim == Aim::Start;
        }
        let who = Rider { at, course: self.course.filter(|_| self.fix.speed_mps > 1.5), taste: self.taste() };
        self.finder.last_id += 1;
        let id = self.finder.last_id;
        let owner = alloc::sync::Arc::new(());
        let ticket = crate::net::WayTicket::new(&owner);
        self.finder.search = Some(Search { id, aim, _owner: owner, again: false });
        // The search needs the memory more than the map does, which reads its tiles again later.
        self.map.set_free(0);
        self.send(Request::FindWay(id, who, goal, ticket));
        self.dirty = true;
    }

    pub(crate) fn on_way(&mut self, id: u32, found: Result<Box<Route>, String>, now: u32) {
        let Some(s) = self.finder.search.take_if(|s| s.id == id) else { return };
        let r = match found {
            Ok(r) => *r,
            Err(why) if why == crate::roads::TOO_LITTLE && !s.again => {
                self.save_memory();
                self.seek(s.aim, now);
                self.finder.search.iter_mut().for_each(|s| s.again = true);
                return;
            }
            // Looked for anew, a few steps before it.
            Err(why) if why == crate::roads::THERE && matches!(s.aim, Aim::Place(..)) && self.on_a_way() => return self.arrive(now),
            Err(why) => {
                self.finder.failed = Some(now);
                return self.say(&why, now);
            }
        };
        if r.coverage_limited {
            self.say("Long detour. Check maps", now);
        }
        let end = r.pts[r.pts.len() - 1];
        let began = self.finder.left_at.unwrap_or(0.0);
        let last = |n: &Navigator| if s.aim == Aim::Start { n.first_part() } else { f32::MAX };
        let began = if s.aim == Aim::Start { 0.0 } else { began };
        let joins = self.nav.as_ref().map_or(0.0, |n| nearest_along(&n.route, end, began, last(n)));
        let mut nav = Navigator::new(r);
        if let Some(p) = self.pos {
            // It begins where the rider is, so there is no need to wait for two fixes.
            nav.update(p, None, 0.0);
            nav.update(p, None, 0.0);
        }
        // Heard only by those who are waiting for it.
        if self.fix.speed_mps > 1.0 && self.fake.is_none() {
            self.play(Sound::Found);
        }
        self.finder.way = Some(Way { nav, aim: s.aim, joins, began });
        self.finder.lost = None;
        self.beeped = None;
        if let Some(f) = self.fake.as_mut() {
            f.way = FakeGps::default();
            f.gps.come_back();
            // The made-up rider goes on where the way leads back to the route.
            f.gps.along = joins;
        }
        self.dirty = true;
    }

    /// Two hints for each turn: one in time to think, one in time to act. And one when leaving the route.
    fn warn(&mut self, now: u32) -> Option<Sound> {
        let way = self.on_a_way();
        let v = self.fix.speed_mps;
        // Which card it is, and how urgent: when that changes, the card is news again.
        let key = match self.notice() {
            Notice::None => None,
            Notice::Turn(i, d) => Some(((Hint::Turn, i, way), self.stage_of(d, v))),
            Notice::Off(_, _, was_on) => Some(((Hint::Off, was_on as usize, way), 2)),
            Notice::WrongWay => Some(((Hint::WrongWay, 0, way), 2)),
            Notice::Bend(late) => Some(((Hint::Bend, self.bend.map_or(0, |b| b.bend.apex as usize), way), 1 + late as u8)),
        };
        if key != self.hint.map(|h| h.0) {
            self.hint = key.map(|k| (k, now));
        }
        if key.map(|k| k.0) != self.hushed {
            self.hushed = None;
        }
        let off = matches!(self.notice(), Notice::Off(_, _, true) | Notice::WrongWay);
        if off != self.was_off {
            self.was_off = off;
            // Beside the route one is now on it and now off it. The card says so each time, the buzzer does not.
            if off && self.lost_said.is_none_or(|t| passed(now, t) > LOST_AGAIN_MS) {
                self.lost_said = Some(now);
                return Some(Sound::Lost);
            }
        }
        let n = self.guide()?;
        let (i, d) = n.status().filter(|s| s.state == State::On && !s.backwards).and_then(|s| s.next)?;
        if n.route.cues[i].turn == Turn::Arrive {
            return None;
        }
        let stage = self.stage_of(d, v);
        let last = self.beeped.filter(|b| (b.0, b.1) == (way, i)).map_or(0, |b| b.2);
        // The first hint makes no sense a moment before the second.
        if stage == 1 && d - self.near(v) < v * 4.0 {
            return None;
        }
        if stage > last {
            self.beeped = Some((way, i, stage));
            return Some(if stage == 1 { Sound::Turn } else { Sound::TurnNow });
        }
        None
    }

    fn near(&self, v: f32) -> f32 {
        (v * 4.0).max(25.0)
    }
    /// How near a turn is at this speed: 1 in time to think, 2 in time to act.
    fn stage_of(&self, d: f32, v: f32) -> u8 {
        if d < self.near(v) { 2 } else if d < (v * 16.0).max(110.0) { 1 } else { 0 }
    }

    /// Opens the climb page at the foot of a climb and closes it at the top.
    fn watch_climbs(&mut self, now_ms: u32) {
        let now = self.followed().and_then(|n| {
            let along = n.status().filter(|s| s.state == State::On)?.along;
            let (i, c) = n.profile.as_ref()?.next(along)?;
            (along >= c.from - 40.0).then_some(i)
        });
        if now == self.climbing {
            return;
        }
        self.climbing = now;
        // A climb that begins or ends is more important than one that is looked at.
        self.peek = None;
        self.lap_at_climb(now_ms);
        let page = self.find_page(Figure::ClimbView).filter(|_| self.look.is_none());
        if let (Some(_), Some(i), true) = (now, page, !self.page().has(Figure::ClimbView)) {
            self.before_climb = Some(self.at);
            self.go_to(i);
        } else if let (None, Some(i)) = (now, self.before_climb.take()) {
            self.go_to(i);
        }
    }

    /// Whether the route can be watched now: not on the move, where it would take the place of the real ride.
    pub(crate) fn can_preview(&self) -> bool {
        !self.in_demo() && !(self.has_gps() && self.fix.speed_mps > 2.0)
    }
    pub(crate) fn previewing(&self) -> bool {
        self.fake.as_ref().is_some_and(|f| f.preview)
    }
    pub(crate) fn stop_preview(&mut self) {
        if self.previewing() {
            self.fake = None;
            self.pos = None;
            self.course = None;
            self.fix_at = None;
            self.restart_route();
        }
    }
    pub(crate) fn start_preview(&mut self) {
        self.restart_route();
        self.follow_rider();
        self.fake = Some(Fake { preview: true, ..Fake::default() });
    }

    /// The made-up ride, once a second.
    pub(crate) fn step_fake(&mut self, now: u32) {
        let Some(mut k) = self.fake.take() else { return };
        // Nobody wants to watch a ride for as long as it takes.
        let every = if k.preview { 250 } else { 1000 };
        if self.pos.is_some() && passed(now, k.at) < every {
            self.fake = Some(k);
            return;
        }
        k.at = now;
        let (f, again) = match &self.finder.way {
            Some(w) => (k.way.next(Some(&w.nav.route), demo_place()).0, false),
            None => k.gps.next(self.nav.as_ref().map(|n| &n.route), demo_place()),
        };
        self.fake = Some(k);
        if again {
            self.restart_route();
            if self.in_demo() {
                self.ride = Default::default();
            }
        }
        self.apply(f, now);
    }
    /// Sends the made-up rider down a wrong road.
    pub(crate) fn go_astray(&mut self) {
        if let (Some(f), Some(p)) = (self.fake.as_mut(), self.pos) {
            f.gps.go_astray(p, norm360(self.course.unwrap_or(0.0) + 100.0));
        }
    }

    /// The scale for the speed, closer in before a turn.
    fn wanted_scale(&mut self, now: u32) -> Option<f32> {
        if !self.settings.on(Setting::AutoZoom) || self.look.is_some() || self.pos.is_none() || self.fix.speed_mps < 1.5 {
            return None;
        }
        if self.zoom.held.is_some_and(|t| passed(now, t) < HANDS_OFF_MS) {
            return None;
        }
        self.zoom.held = None;
        let v = self.zoom.speed;
        let by_speed = if v < 4.0 { 2.6 } else if v < 8.5 { 3.6 } else if v < 13.0 { 5.0 } else { 7.0 };
        let turn = self.status().filter(|s| s.state == State::On).and_then(|s| s.next).map_or(f32::MAX, |n| n.1);
        let goal = if turn < 110.0 { 1.7 } else if turn < 240.0 { 2.6f32.min(by_speed) } else { by_speed };
        let near = turn < 240.0;
        // Speed changes all the time; the map should not follow each of them.
        let steady = passed(now, self.zoom.since) > 12_000;
        if self.zoom.goal.is_none() || near || near != self.zoom.near || steady {
            if self.zoom.goal != Some(goal) {
                self.zoom.since = now;
            }
            self.zoom.goal = Some(goal);
        }
        self.zoom.near = near;
        self.zoom.goal
    }
    pub(crate) fn step_zoom(&mut self, now: u32) {
        if let Some(g) = self.wanted_scale(now) {
            let ratio = g / self.mpp;
            if !(0.97..1.03).contains(&ratio) {
                let step = if (0.88..1.14).contains(&ratio) { ratio } else { libm::powf(ratio, 0.4) };
                self.set_scale(self.mpp * step);
            }
        }
    }

    /// The place in the middle of the map.
    pub fn shown_place(&self) -> Option<crate::geo::Pt> {
        Some(self.view().centre)
    }
    pub(crate) fn view(&self) -> View {
        let map = self.map_controls(self.map_area());
        let (mpp, middle) = (self.mpp, map.anchor(false));
        if let Some(l) = self.look {
            return View { centre: l.centre, mpp, up: l.up, anchor: middle };
        }
        let north = self.settings.on(Setting::NorthUp);
        match self.pos {
            Some(centre) if north => View { centre, mpp, up: 0.0, anchor: middle },
            // Heading up, the rider sits low on the map: what is ahead matters more.
            Some(centre) => View { centre, mpp, up: self.course.unwrap_or(0.0), anchor: map.anchor(true) },
            None => {
                let start = self.nav.as_ref().map(|n| n.route.pts[0]);
                // The demo must not show where the rider's maps are.
                let map = if self.in_demo() { Some(demo_place()) } else { self.map.middle() };
                View { centre: start.or(map).unwrap_or_else(demo_place), mpp, up: 0.0, anchor: middle }
            }
        }
    }
}

/// A made-up ride: the demo, or a preview of the route.
#[derive(Default)]
pub(crate) struct Fake {
    pub gps: FakeGps,
    /// The ride along a way that was looked for.
    pub way: FakeGps,
    pub preview: bool,
    /// Real fixes in a row that say the unit is on the move.
    setting_off: u8,
    at: u32,
}

/// Points of a route every 12 metres or so, with their distance from the first.
fn samples(r: &Route, from: f32, metres: f32) -> Vec<(Pt, f32)> {
    let mut out = Vec::new();
    let end = (from + metres).min(r.length());
    let mut i = r.dist.partition_point(|d| *d <= from).clamp(1, r.pts.len() - 1);
    let mut d = from;
    loop {
        while i + 1 < r.pts.len() && r.dist[i] < d {
            i += 1;
        }
        let span = (r.dist[i] - r.dist[i - 1]).max(0.01);
        out.push((r.pts[i - 1].lerp(r.pts[i], ((d - r.dist[i - 1]) / span).clamp(0.0, 1.0)), d - from));
        if d >= end {
            return out;
        }
        d = (d + 12.0).min(end);
    }
}

fn nearest_along(r: &Route, p: Pt, from: f32, to: f32) -> f32 {
    let i = (0..r.pts.len()).filter(|&i| r.dist[i] + 1.0 >= from && r.dist[i] <= to).min_by(|a, b| r.pts[*a].units_to(p).total_cmp(&r.pts[*b].units_to(p)));
    i.map_or(from, |i| r.dist[i])
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::net::NetEvent;
    use crate::route::Cue;
    use alloc::vec;

    pub(crate) fn at(e: f32, n: f32) -> Pt {
        let o = Pt::from_lat_lon(45.0, 6.0);
        let k = o.metres_per_unit();
        Pt::new(o.x + (e / k) as i32, o.y - (n / k) as i32)
    }
    /// Straight east for 6 km, a turn every kilometre.
    fn app() -> App<'static> {
        let pts = (0..=300).map(|i| at(i as f32 * 20.0, 0.0)).collect();
        let cues = (1..6).map(|k| Cue { point: k * 50, turn: Turn::Left, exit: 0, road: "X".into() }).collect();
        by_itself(App::new(vec![], Some(Route::new("R".into(), pts, vec![], cues))))
    }
    /// The ride begins by itself, so nobody asks for it.
    pub(crate) fn by_itself(mut a: App) -> App {
        a.set_opt(crate::setup::Opt::Record, 1);
        a
    }
    fn fix(e: f32, n: f32, course: f32) -> Fix {
        Fix { pos: Some(at(e, n)), speed_mps: 6.0, course: Some(course), ..Fix::default() }
    }
    fn asked(a: &mut App) -> Vec<(u32, Goal)> {
        core::iter::from_fn(|| a.next_request()).filter_map(|r| if let Request::FindWay(i, _, g, _) = r { Some((i, g)) } else { None }).collect()
    }

    #[test]
    fn a_search_without_memory_is_tried_once_more() {
        let mut a = app();
        a.on_fix(fix(0.0, 300.0, 90.0), 1000);
        a.seek(Aim::Back, 1000);
        let first = asked(&mut a);
        a.on_way(first[0].0, Err(crate::roads::TOO_LITTLE.into()), 2000);
        let second = asked(&mut a);
        assert!(second.len() == 1 && second[0].0 != first[0].0 && a.message.is_none());
        a.on_way(second[0].0, Err(crate::roads::TOO_LITTLE.into()), 3000);
        assert!(asked(&mut a).is_empty() && a.message.as_ref().is_some_and(|m| m.0.contains("memory")));
        // Other reasons do not get better by trying again.
        a.seek(Aim::Back, 4000);
        let third = asked(&mut a);
        a.on_way(third[0].0, Err(crate::roads::LOST.into()), 5000);
        assert!(asked(&mut a).is_empty());
    }

    #[test]
    fn an_off_course_search_waits_for_its_result_or_for_a_manual_request() {
        for mode in [0, 1] {
            let mut a = app();
            a.set_opt(crate::setup::Opt::Reroute, mode);
            for i in 0..60 {
                a.on_fix(fix(i as f32 * 6.0, 0.0, 90.0), i * 1000);
            }
            for i in 0..100 {
                a.on_fix(fix(354.0, i as f32 * 6.0, 0.0), (60 + i) * 1000);
            }
            assert_eq!(a.status().unwrap().state, State::Off);
            assert_eq!(asked(&mut a).len(), usize::from(mode == 0));
            if mode == 1 {
                a.seek_by_hand(Aim::Back, 160_000);
                assert_eq!(asked(&mut a).len(), 1);
            }
            for i in 0..10 {
                a.on_fix(fix(354.0 + i as f32 * 6.0, 0.0, 90.0), (161 + i) * 1000);
            }
            assert!(a.finder.search.is_none());
        }
    }

    #[test]
    fn a_way_back_is_found_followed_and_forgotten() {
        let mut a = app();
        let mut t = 0;
        let mut go = |a: &mut App, e: f32, n: f32, c: f32| {
            t += 1000;
            a.on_fix(fix(e, n, c), t);
            t
        };
        (0..60).for_each(|i| { go(&mut a, i as f32 * 6.0, 0.0, 90.0); });
        assert!(asked(&mut a).is_empty());
        let mut now = 0;
        (0..15).for_each(|i| { now = go(&mut a, 354.0, i as f32 * 12.0, 0.0); });
        let q = asked(&mut a);
        let [(id, Goal::Rejoin { ahead, skip, start: false })] = &q[..] else { panic!("{q:?}") };
        assert!(*skip == 0.0 && (300..350).contains(&ahead.len()));
        assert!((ahead[0].0.units_to(at(354.0, 0.0)) * at(0.0, 0.0).metres_per_unit()) < 20.0, "it starts where the route was left");
        assert!(a.finder.search.is_some());
        // An answer to an older question does not count.
        a.on_net(NetEvent::Way(99, Err("no".into())), now);
        assert!(a.finder.search.is_some());
        let way = Route::new("".into(), vec![at(354.0, 168.0), at(800.0, 168.0), at(800.0, 0.0)], vec![], vec![Cue { point: 1, turn: Turn::Right, exit: 0, road: "Back".into() }, Cue { point: 2, turn: Turn::Arrive, exit: 0, road: "".into() }]);
        a.on_net(NetEvent::Way(*id, Ok(Box::new(way))), now);
        assert!(a.on_a_way() && matches!(a.notice(), Notice::None), "{:?}", a.notice());
        assert!((a.to_go().unwrap() - (446.0 + 168.0 + 5200.0)).abs() < 25.0, "{:?}", a.to_go());
        (0..70).for_each(|i| { go(&mut a, 360.0 + i as f32 * 6.0, 168.0, 90.0); });
        assert!(matches!(a.notice(), Notice::Turn(0, d) if d < 40.0));
        (0..30).for_each(|i| { go(&mut a, 800.0, 168.0 - i as f32 * 6.0, 180.0); });
        assert!(!a.on_a_way() && a.status().unwrap().state == State::On);
        assert!(asked(&mut a).is_empty());
    }

    /// A big loop that ends 600 m beside its start; its last kilometres run past the rider's home.
    pub(crate) const LOOP: [(f32, f32); 5] = [(0.0, 0.0), (0.0, 6000.0), (7000.0, 6000.0), (7000.0, -600.0), (0.0, -600.0)];
    pub(crate) fn drawn(p: &[(f32, f32)]) -> Route {
        let mut pts = vec![];
        for w in p.windows(2) {
            let n = (libm::hypotf(w[1].0 - w[0].0, w[1].1 - w[0].1) / 20.0) as usize;
            pts.extend((0..n).map(|i| i as f32 / n as f32).map(|t| at(w[0].0 + (w[1].0 - w[0].0) * t, w[0].1 + (w[1].1 - w[0].1) * t)));
        }
        pts.push(at(p[p.len() - 1].0, p[p.len() - 1].1));
        let last = pts.len() as u32 - 1;
        Route::new("R".into(), pts, vec![], vec![Cue { point: last, turn: Turn::Arrive, exit: 0, road: "".into() }])
    }
    /// Rides along the corners, a fix each second, and answers no question. Returns the time.
    pub(crate) fn along(a: &mut App, p: &[(f32, f32)], mut t: u32) -> u32 {
        for w in p.windows(2) {
            let (dx, dy) = (w[1].0 - w[0].0, w[1].1 - w[0].1);
            let l = libm::hypotf(dx, dy);
            for i in 0..(l / 6.0) as u32 {
                let k = i as f32 * 6.0 / l;
                a.on_fix(fix(w[0].0 + dx * k, w[0].1 + dy * k, crate::geo::bearing_of(dx, -dy)), t);
                a.tick(t + 500);
                t += 1000;
            }
        }
        t
    }
    fn metres(p: Pt, q: Pt) -> f32 {
        p.units_to(q) * p.metres_per_unit()
    }

    #[test]
    fn a_loop_not_begun_yet_is_begun_at_its_start() {
        for gap in [-600.0, -40.0] {
            let mut p = LOOP;
            (p[3].1, p[4].1) = (gap, gap);
            let mut a = by_itself(App::new(vec![], Some(drawn(&p))));
            // Home is 300 m from the last kilometres of it, and 2.5 km from its start.
            let home = (2500.0, gap - 300.0);
            let t = along(&mut a, &[home, (2500.0, gap - 200.0)], 0);
            assert!(!matches!(a.status().unwrap().state, State::On | State::Finished));
            let q = asked(&mut a);
            let (id, ahead) = match &q[..] {
                [(id, Goal::Rejoin { ahead, start: true, .. })] => (*id, ahead),
                q => panic!("gap {gap}: {q:?}"),
            };
            assert!(ahead.iter().all(|(p, d)| *d < 1500.0 && metres(*p, at(0.0, *d)) < 30.0), "only its first part");
            // The way crosses its last part and leads along it for a while.
            let way = [(2500.0, gap - 200.0), (2500.0, gap), (0.0, gap), (0.0, 0.0)];
            a.on_net(NetEvent::Way(id, Ok(Box::new(drawn(&way)))), t);
            assert!(matches!(a.finder.way.as_ref().unwrap().aim, Aim::Start));
            let t = along(&mut a, &way[..3], t);
            assert!(a.on_a_way() && !a.status().unwrap().arrived, "gap {gap}: the end of it is not the end of the ride");
            let t = along(&mut a, &[(0.0, gap), (0.0, 0.0), (0.0, 400.0)], t);
            let s = a.status().unwrap();
            assert!(!a.on_a_way() && s.state == State::On && s.along < 600.0 && !a.nav.as_ref().unwrap().seeks_start(), "gap {gap}: {s:?}");
            // From there on it is a route like any other, to its end.
            let t = along(&mut a, &[(0.0, 400.0), p[1], p[2], p[3]], t);
            let s = a.status().unwrap();
            assert!(s.state == State::On && !s.arrived && (s.remaining - 7000.0).abs() < 100.0, "gap {gap}: {s:?}");
            along(&mut a, &[p[3], p[4]], t);
            // Only where it ends at its start may another round follow.
            assert!(a.nav.is_some() == (gap == -40.0) && a.round_over() == a.nav.is_some(), "gap {gap}");
            let all: Vec<Request> = core::iter::from_fn(|| a.next_request()).collect();
            assert!(all.contains(&Request::Play(Sound::Arrived)) && !all.iter().any(|r| matches!(r, Request::FindWay(..))), "gap {gap}");
        }
    }

    #[test]
    fn without_a_way_to_its_start_a_loop_can_be_begun_all_the_same() {
        let mut p = LOOP;
        (p[3].1, p[4].1) = (0.0, 0.0);
        // There is no map, or no way on it: each search says so.
        let ride = |a: &mut App, p: &[(f32, f32)], mut t: u32| {
            let mut searches = 0;
            for w in p.windows(2) {
                let n = (libm::hypotf(w[1].0 - w[0].0, w[1].1 - w[0].1) / 60.0) as u32;
                let at = |i: u32| (w[0].0 + (w[1].0 - w[0].0) * i as f32 / n as f32, w[0].1 + (w[1].1 - w[0].1) * i as f32 / n as f32);
                for i in 0..n {
                    t = along(a, &[at(i), at(i + 1)], t);
                    for (id, goal) in asked(a) {
                        searches += u32::from(matches!(goal, Goal::Rejoin { start: true, .. }));
                        a.on_way(id, Err(crate::roads::LOST.into()), t);
                    }
                }
            }
            (t, searches)
        };
        // Home is beside its last side. From there to its start, or to the middle of its third side.
        let home = (2500.0, -300.0);
        for (to, there) in [((0.0, 0.0), (0.0, 900.0)), ((7000.0, 2000.0), (7000.0, 1000.0)), ((7000.0, 2000.0), (7000.0, 1850.0))] {
            let mut a = by_itself(App::new(vec![], Some(drawn(&p))));
            let (t, searches) = ride(&mut a, &[home, (2500.0, -200.0), (to.0, -200.0), to], 0);
            assert!(searches > 1 && !a.status().unwrap().arrived, "{to:?}: {searches}");
            ride(&mut a, &[to, there], t);
            let s = a.status().unwrap();
            assert!(s.state == State::On && !s.arrived && s.remaining > 7000.0, "{to:?}: {s:?}");
        }
    }

    /// Two kilometres of the first road of a loop lie between the rider's home and its start.
    fn on_its_first_road() -> (App<'static>, u32, u32) {
        let mut p = LOOP;
        (p[3].1, p[4].1) = (0.0, 0.0);
        let mut a = by_itself(App::new(vec![], Some(drawn(&p))));
        let t = along(&mut a, &[(-350.0, 2500.0), (-250.0, 2500.0)], 0);
        let q = asked(&mut a);
        let [(id, Goal::Rejoin { start: true, .. })] = &q[..] else { panic!("{q:?}") };
        (a, *id, t)
    }

    #[test]
    fn whoever_goes_the_other_way_than_to_its_start_is_not_led_there() {
        let (mut a, id, t) = on_its_first_road();
        a.on_way(id, Ok(Box::new(drawn(&[(-250.0, 2500.0), (0.0, 2500.0), (0.0, 0.0)]))), t);
        let t = along(&mut a, &[(-250.0, 2500.0), (0.0, 2500.0), (0.0, 1500.0)], t);
        assert!(a.on_a_way() && a.nav.as_ref().unwrap().seeks_start(), "it is the way there");
        // They turn round, and ride the loop from here on.
        along(&mut a, &[(0.0, 1500.0), (0.0, 2050.0)], t);
        let s = *a.status().unwrap();
        assert!(!a.on_a_way() && s.state == State::On && !s.backwards && asked(&mut a).is_empty(), "way {}, {s:?}", a.on_a_way());
    }

    #[test]
    fn the_way_to_the_start_may_come_too_late() {
        let (mut a, id, t) = on_its_first_road();
        let t = along(&mut a, &[(-250.0, 2500.0), (-250.0, 0.0), (0.0, 0.0), (0.0, 100.0)], t);
        // They have found it themselves.
        a.on_way(id, Ok(Box::new(drawn(&[(-250.0, 2500.0), (0.0, 2500.0), (0.0, 0.0)]))), t);
        assert!(!a.on_a_way() && a.finder.search.is_none());
        along(&mut a, &[(0.0, 100.0), (0.0, 700.0)], t);
        let s = *a.status().unwrap();
        assert!(s.state == State::On && (s.along - 700.0).abs() < 30.0 && asked(&mut a).is_empty(), "{s:?}");
    }

    #[test]
    fn a_tunnel_before_the_start_of_a_loop_does_not_end_there() {
        let mut p = LOOP;
        (p[3].1, p[4].1) = (0.0, 0.0);
        let mut a = by_itself(App::new(vec![], Some(drawn(&p))));
        // They come onto its last kilometre. Where it begins for them is not clear yet when there is no signal for some seconds.
        let t = along(&mut a, &[(930.0, 0.0), (900.0, 0.0)], 0);
        assert!(a.status().unwrap().along == 0.0 && a.status().unwrap().state == State::On);
        for i in 0..100 {
            a.tick(t + i * 100);
            let on = metres(a.pos.unwrap(), at(900.0 - i as f32 * 0.6, 0.0));
            assert!(on < 25.0, "after {i} tenths of a second {on} m from the road");
        }
        assert!(a.reckon.active());
    }

    #[test]
    fn whoever_follows_another_part_of_it_needs_no_way_back() {
        // Up and down a valley on two roads. The rider crosses over half-way up.
        let p = [(0.0, 0.0), (0.0, 8000.0), (600.0, 8000.0), (600.0, 0.0)];
        let mut a = by_itself(App::new(vec![], Some(drawn(&p))));
        let t = along(&mut a, &[p[0], (0.0, 2000.0), (540.0, 2000.0)], 0);
        let q = asked(&mut a);
        assert_eq!(q.len(), 1);
        a.on_way(q[0].0, Err(crate::roads::LOST.into()), t);
        // Down the other road. The next search would be due before it is clear that they stay on it.
        let t = along(&mut a, &[(540.0, 2000.0), (600.0, 2000.0), (600.0, 1865.0)], t);
        assert!(a.nav.as_ref().unwrap().on_another_part() && asked(&mut a).is_empty());
        along(&mut a, &[(600.0, 1865.0), (600.0, 1500.0)], t);
        let s = *a.status().unwrap();
        assert!(s.state == State::On && (s.remaining - 1500.0).abs() < 30.0 && asked(&mut a).is_empty(), "{s:?}");
    }

    #[test]
    fn a_route_turned_round_gets_the_turns_of_that_direction() {
        let mut a = app();
        a.route_name = "R".into();
        along(&mut a, &[(0.0, 0.0), (2500.0, 0.0)], 0);
        let asks = |a: &mut App| core::iter::from_fn(|| a.next_request()).filter_map(|r| if let Request::OpenRoute(n) = r { Some(n) } else { None }).collect::<Vec<_>>();
        assert!(asks(&mut a).is_empty());
        a.turn_route();
        assert_eq!((asks(&mut a), a.route_name.as_str()), (vec![String::from("<R")], "<R"));
        // It can be ridden at once, and goes on when they come.
        let t = along(&mut a, &[(2500.0, 0.0), (2000.0, 0.0)], 500_000);
        let before = a.status().unwrap().remaining;
        let mut r = drawn(&[(6000.0, 0.0), (0.0, 0.0)]);
        r.cues.insert(0, Cue { point: 250, turn: Turn::Right, exit: 0, road: "New".into() });
        a.on_net(NetEvent::Route("<R".into(), Ok(Box::new(r))), t);
        along(&mut a, &[(2000.0, 0.0), (1940.0, 0.0)], t);
        let s = *a.status().unwrap();
        assert!(s.state == State::On && !s.backwards && (before - s.remaining - 54.0).abs() < 12.0, "{before}: {s:?}");
        assert_eq!(a.nav.as_ref().unwrap().route.cues[s.next.unwrap().0].road, "New");
        // And back again.
        a.turn_route();
        assert_eq!((asks(&mut a), a.route_name.as_str()), (vec![String::from("R")], "R"));
        // One that was only looked for has no file.
        a.route_name.clear();
        a.turn_route();
        assert!(asks(&mut a).is_empty());
    }

    #[test]
    fn the_way_to_a_loop_leads_to_its_start_wherever_it_comes_nearest() {
        // Beside the first, the second, the third and the last side of it.
        for (home, near) in [((-300.0, 3000.0), 0.0), ((3500.0, 6300.0), 0.0), ((7300.0, 3000.0), 0.0), ((3500.0, -300.0), 0.0)] {
            let mut p = LOOP;
            (p[3].1, p[4].1) = (near, near);
            let mut a = by_itself(App::new(vec![], Some(drawn(&p))));
            along(&mut a, &[(home.0, home.1 - 100.0), home], 0);
            let q = asked(&mut a);
            assert!(matches!(&q[..], [(_, Goal::Rejoin { ahead, start: true, .. })] if metres(ahead[0].0, at(0.0, 0.0)) < 40.0), "{home:?}: {q:?}");
        }
    }

    #[test]
    fn the_first_road_may_be_the_last_one_too() {
        // Out over a road, round, and back over the same road. Home is beside that road.
        let p = [(0.0, 0.0), (0.0, 2000.0), (3000.0, 2000.0), (3000.0, 5000.0), (0.0, 5000.0), (0.0, 2000.0), (0.0, 0.0)];
        let mut a = by_itself(App::new(vec![], Some(drawn(&p))));
        let t = along(&mut a, &[(800.0, 900.0), (700.0, 900.0)], 0);
        let q = asked(&mut a);
        let [(id, Goal::Rejoin { start: true, .. })] = &q[..] else { panic!("{q:?}") };
        let way = [(700.0, 900.0), (0.0, 900.0), (0.0, 0.0)];
        a.on_net(NetEvent::Way(*id, Ok(Box::new(drawn(&way)))), t);
        let mut t = along(&mut a, &way, t);
        for w in p.windows(2) {
            t = along(&mut a, w, t);
            let s = a.status().unwrap();
            assert!(!s.backwards && s.arrived == (w[1] == (0.0, 0.0)), "at {:?}: {s:?}", w[1]);
        }
    }

    #[test]
    fn the_rider_may_want_the_nearest_point_after_all() {
        let home = [(2500.0, -900.0), (2500.0, -800.0)];
        // By asking for it.
        let mut a = by_itself(App::new(vec![], Some(drawn(&LOOP))));
        let t = along(&mut a, &home[..1].repeat(2), 0) + 1000;
        a.on_fix(fix(2500.0, -900.0, 0.0), t);
        a.seek_by_hand(Aim::Back, t);
        let q = asked(&mut a);
        let [(_, Goal::Rejoin { ahead, start: false, .. })] = &q[..] else { panic!("{q:?}") };
        assert!(metres(ahead[0].0, at(2500.0, -600.0)) < 60.0, "from the nearest point on");
        // By turning the way down: nobody searches for another one until the rider has been on the route.
        let mut a = by_itself(App::new(vec![], Some(drawn(&LOOP))));
        let t = along(&mut a, &home, 0);
        assert_eq!(asked(&mut a).len(), 1);
        a.drop_way();
        let t = along(&mut a, &[(2500.0, -800.0), (2500.0, -700.0), (1500.0, -700.0)], t);
        assert!(asked(&mut a).is_empty() && !a.on_a_way());
        // By simply riding along its middle.
        let mut a = by_itself(App::new(vec![], Some(drawn(&LOOP))));
        let _ = t;
        along(&mut a, &[(7000.0, 5500.0), (7000.0, 3000.0)], 0);
        let s = a.status().unwrap();
        assert!(s.state == State::On && (s.along - 16_000.0).abs() < 200.0, "{s:?}");
    }

    #[test]
    fn whoever_has_ridden_part_of_a_loop_goes_back_to_that_part() {
        let mut a = by_itself(App::new(vec![], Some(drawn(&LOOP))));
        let t = along(&mut a, &[(0.0, 0.0), (0.0, 6000.0), (7000.0, 6000.0), (7000.0, 0.0)], 0);
        assert!(asked(&mut a).is_empty());
        // Off it, close to its start.
        along(&mut a, &[(7000.0, 0.0), (6800.0, 0.0)], t);
        let q = asked(&mut a);
        let [(_, Goal::Rejoin { ahead, start: false, .. })] = &q[..] else { panic!("{q:?}") };
        assert!(metres(ahead[0].0, at(7000.0, 0.0)) < 40.0);
    }

    #[test]
    fn a_route_from_one_place_to_another_is_joined_where_it_is_near() {
        let mut a = app();
        along(&mut a, &[(4000.0, 400.0), (4000.0, 300.0)], 0);
        let q = asked(&mut a);
        let [(_, Goal::Rejoin { ahead, start: false, .. })] = &q[..] else { panic!("{q:?}") };
        assert!(metres(ahead[0].0, at(4000.0, 0.0)) < 40.0);
        // Unless the rider wants all of it.
        a.seek_by_hand(Aim::Start, 100_000);
        let q = asked(&mut a);
        assert!(matches!(&q[..], [(_, Goal::Rejoin { ahead, start: true, .. })] if metres(ahead[0].0, at(0.0, 0.0)) < 40.0), "{q:?}");
    }

    #[test]
    fn when_nothing_is_found_it_waits_before_asking_again() {
        let mut a = app();
        (0..30).for_each(|i| a.on_fix(fix(i as f32 * 6.0, 0.0, 90.0), i * 1000));
        let mut asks = 0;
        for i in 30..130u32 {
            a.on_fix(fix(180.0, (i - 30) as f32 * 6.0, 0.0), i * 1000);
            for (id, _) in asked(&mut a) {
                asks += 1;
                a.on_net(NetEvent::Way(id, Err("No way was found".into())), i * 1000);
            }
        }
        assert!((2..=4).contains(&asks), "{asks}");
    }

    #[test]
    fn around_a_closed_road() {
        let mut a = app();
        (0..20).for_each(|i| a.on_fix(fix(i as f32 * 6.0, 0.0, 90.0), i * 1000));
        a.seek(Aim::Around(500.0), 20_000);
        let q = asked(&mut a);
        let [(id, Goal::Rejoin { skip, .. })] = &q[..] else { panic!() };
        assert_eq!(*skip, 500.0);
        let way = Route::new("".into(), vec![at(114.0, 0.0), at(200.0, 0.0), at(200.0, 100.0), at(900.0, 100.0), at(900.0, 0.0)], vec![], vec![]);
        a.on_net(NetEvent::Way(*id, Ok(Box::new(way))), 20_000);
        (20..34).for_each(|i| a.on_fix(fix(i as f32 * 6.0, 0.0, 90.0), i * 1000));
        assert!(a.on_a_way(), "still on the route, but the way counts");
        for (i, (e, n)) in (0..115).map(|i| (200.0 + i as f32 * 6.0, 100.0)).chain((0..17).map(|i| (900.0, 100.0 - i as f32 * 6.0))).chain((0..5).map(|i| (900.0 + i as f32 * 6.0, 0.0))).enumerate() {
            a.on_fix(fix(e, n, 90.0), 40_000 + i as u32 * 1000);
        }
        assert!(!a.on_a_way() && asked(&mut a).is_empty());
    }

    #[test]
    fn every_bend_is_announced_once() {
        // Ten hairpins of 10 m radius with 250 m between them, going up the slope from side to side.
        let mut m = vec![];
        for k in 0..11 {
            let (north, east) = (k as f32 * 20.0, k % 2 == 0);
            m.extend((0..=24).map(|i| i as f32 * 10.0 + 5.0).map(|e| (if east { e } else { 250.0 - e }, north)));
            if k < 10 {
                m.extend((1..9).map(|i| crate::geo::sin_cos_deg(i as f32 * 20.0)).map(|(s, c)| (if east { 245.0 + s * 10.0 } else { 5.0 - s * 10.0 }, north + 10.0 - c * 10.0)));
            }
        }
        let pts: Vec<Pt> = m.iter().map(|&(e, n)| at(e, n)).collect();
        for (kmh, want) in [(15.0, 0), (36.0, 10), (45.0, 10), (60.0, 10)] {
            let r = Route::new("H".into(), pts.clone(), vec![], vec![]);
            let (total, v) = (r.length(), kmh / 3.6);
            let mut a = by_itself(App::new(vec![], Some(r.clone())));
            let (mut d, mut t, mut said) = (0.0, 0, vec![]);
            while d < total {
                let i = r.dist.partition_point(|x| *x <= d).clamp(1, r.dist.len() - 1);
                let p = r.pts[i - 1].lerp(r.pts[i], (d - r.dist[i - 1]) / (r.dist[i] - r.dist[i - 1]));
                a.on_fix(Fix { pos: Some(p), speed_mps: v, course: Some(crate::geo::bearing(r.pts[i - 1], r.pts[i])), ..Fix::default() }, t);
                said.extend(core::iter::from_fn(|| a.next_request()).filter(|r| matches!(r, Request::Play(Sound::Bend | Sound::BendNow))).map(|_| d as u32));
                d += v;
                t += 1000;
            }
            assert_eq!(said.len(), want, "at {kmh} km/h: {said:?}");
        }
    }

    #[test]
    fn whoever_waits_for_the_satellites_hears_it() {
        let mut a = App::new(vec![], None);
        let here = Fix { pos: Some(Pt::from_lat_lon(45.0, 6.0)), ..Fix::default() };
        let mut n = 0;
        for f in [Fix::default(), Fix::default(), here, here, Fix::default(), here] {
            n += 1;
            a.on_fix(f, n * 1000);
            let heard = core::iter::from_fn(|| a.next_request()).any(|r| r == Request::Play(Sound::Fix));
            assert_eq!(heard, n == 3, "{n}");
        }
    }

    /// Rides along these places at 6 m/s and tells what is heard, and where.
    fn heard(a: &mut App, places: &[Pt]) -> Vec<(f32, Sound)> {
        let (mut o, mut t, mut m) = (Vec::new(), 0, 0.0);
        for w in places.windows(2) {
            let (len, k) = (w[0].units_to(w[1]) * w[0].metres_per_unit(), 6.0);
            let n = (len / k) as i32;
            for i in 0..n {
                let at = |a: i32, b: i32| a + ((b - a) as f32 * i as f32 / n as f32) as i32;
                t += 1000;
                m += k;
                a.on_fix(Fix { pos: Some(Pt::new(at(w[0].x, w[1].x), at(w[0].y, w[1].y))), speed_mps: 6.0, course: Some(crate::geo::bearing(w[0], w[1])), ..Fix::default() }, t);
                while let Some(r) = a.next_request() {
                    if let Request::Play(s) = r {
                        o.push((m, s));
                    }
                }
            }
        }
        o
    }

    #[test]
    fn arriving_is_heard_once_and_leaving_the_route_not_all_the_time() {
        let p = |n: f64, e: f64| Pt::from_lat_lon(45.0 + n / 111_200.0, 6.0 + e / 78_700.0);
        let route = || Route::new("x".into(), (0..=40).map(|i| p(0.0, i as f64 * 50.0)).collect(), vec![], vec![]);
        let mut a = App::new(vec![], Some(route()));
        a.settings.on(Setting::Sound).then_some(()).expect("the sound is on");
        // To its end, and a little back and forth there.
        let h = heard(&mut a, &[p(0.0, 0.0), p(0.0, 2000.0), p(0.0, 2020.0), p(0.0, 1990.0)]);
        assert_eq!(h.iter().filter(|h| h.1 == Sound::Arrived).count(), 1, "{h:?}");
        assert!(!h.iter().any(|h| h.1 == Sound::Lost), "{h:?}");
        // Off it and on again every hundred metres, along a path beside it.
        let mut a = App::new(vec![], Some(route()));
        let zigzag: Vec<Pt> = (0..16).map(|i| p(if i % 4 < 2 { 0.0 } else { 130.0 }, i as f64 * 60.0)).collect();
        let h: Vec<f32> = heard(&mut a, &zigzag).iter().filter(|h| h.1 == Sound::Lost).map(|h| h.0).collect();
        assert!(!h.is_empty() && h.windows(2).all(|w| w[1] - w[0] >= 180.0), "{h:?}");
    }

    #[test]
    fn two_hints_before_each_turn() {
        let mut a = app();
        a.set(Setting::AutoZoom, false);
        let mut beeps = vec![];
        for i in 0..400 {
            let e = i as f32 * 6.0;
            a.on_fix(fix(e, 0.0, 90.0), i * 1000);
            beeps.extend(core::iter::from_fn(|| a.next_request()).filter_map(|r| if let Request::Play(s) = r { Some((e, s)) } else { None }));
        }
        assert_eq!(beeps.len(), 4, "{beeps:?}");
        assert!((880.0..900.0).contains(&beeps[0].0) && (970.0..1000.0).contains(&beeps[1].0), "{beeps:?}");
        assert!(beeps.iter().map(|b| b.1).eq([Sound::Turn, Sound::TurnNow, Sound::Turn, Sound::TurnNow]), "{beeps:?}");
        // Switching the sound on can be heard, and nothing can once it is off.
        a.toggle(Setting::Sound);
        a.act(crate::setup::Action::Lap, 400_000);
        assert!(core::iter::from_fn(|| a.next_request()).all(|r| !matches!(r, Request::Play(_))));
        a.toggle(Setting::Sound);
        assert!(core::iter::from_fn(|| a.next_request()).any(|r| r == Request::Play(Sound::Tap)));
    }

    #[test]
    fn the_map_comes_closer_before_a_turn_unless_it_was_set_by_hand() {
        let mut a = app();
        let ride = |a: &mut App, from: u32, to: u32| {
            for i in from..to {
                a.on_fix(fix(i as f32 * 6.0, 0.0, 90.0), i * 1000);
                (0..10).for_each(|k| a.tick(i * 1000 + k * 100));
            }
        };
        ride(&mut a, 0, 90);
        assert!((a.scale() - 3.6).abs() < 0.2, "{}", a.scale());
        ride(&mut a, 90, 163);
        assert!((a.scale() - 1.7).abs() < 0.1, "{}", a.scale());
        ride(&mut a, 163, 180);
        assert!((a.scale() - 3.6).abs() < 0.2, "{}", a.scale());
        a.zoom_step(false, 180_000);
        let s = a.scale();
        ride(&mut a, 180, 235);
        assert_eq!(a.scale(), s);
        ride(&mut a, 235, 250);
        assert!((a.scale() - 3.6).abs() < 0.2, "{}", a.scale());
    }

    #[test]
    fn every_climb_can_be_looked_at_and_then_its_own_comes_back() {
        let r = crate::climbs::tests::hills(&[(1000.0, 0.0), (1500.0, 6.0), (1500.0, -4.0), (1200.0, 8.0), (1500.0, -4.0), (2000.0, 5.0), (800.0, -2.0)]);
        let line = r.clone();
        let mut a = by_itself(App::new(vec![], Some(r)));
        let ride = |a: &mut App, m: u32, now: u32| {
            let i = line.dist.partition_point(|d| *d < m as f32).min(line.pts.len() - 1);
            a.on_fix(Fix { pos: Some(line.pts[i]), speed_mps: 8.0, course: Some(90.0), ..Fix::default() }, now);
        };
        (0..60).for_each(|i| ride(&mut a, i * 8, i * 1000));
        let page = a.find_page(Figure::ClimbView).unwrap();
        a.go_to(page);
        let cells = a.cells();
        let b = a.cell_box(&cells, cells.all().iter().find(|c| c.shows == Figure::ClimbView).unwrap());
        let tap = |a: &mut App, right: bool, now: u32| {
            a.on_touch(&[(if right { b.0 + b.2 - 20 } else { b.0 + 20 }, b.1 + b.3 / 2)], now);
            a.on_touch(&[], now + 60);
        };
        let shown = |a: &App| a.climb_shown().map(|c| c.0);
        let arrows = |a: &App| (a.other_climb(-1).is_some(), a.other_climb(1).is_some());
        assert_eq!((shown(&a), arrows(&a)), (Some(0), (false, true)));
        tap(&mut a, false, 61_000);
        assert_eq!(shown(&a), Some(0), "nothing before the first");
        tap(&mut a, true, 62_000);
        assert_eq!((shown(&a), arrows(&a)), (Some(1), (true, true)));
        // The figures of the page are about the same climb, 3 km ahead.
        let grade = a.climb_shown().unwrap().1.average();
        assert!((7.0..8.6).contains(&grade), "{grade}");
        assert!(a.known(Figure::TopGrade).is_some() && a.known(Figure::TopDistance).unwrap().1 == "FOOT, KM");
        tap(&mut a, true, 70_000);
        tap(&mut a, true, 75_000);
        assert_eq!((shown(&a), arrows(&a)), (Some(2), (true, false)), "nothing after the last");
        // Every tap gives it its time again; riding on does not end it, time does.
        for t in 76..90 {
            ride(&mut a, 480 + (t - 76) * 8, t * 1000);
            a.tick(t * 1000 + 50);
            assert_eq!(shown(&a), Some(2), "after {t} s");
        }
        a.dirty = false;
        a.tick(75_000 + 60 + crate::ui::PEEK_MS + 100);
        assert!(a.dirty && shown(&a) == Some(0) && a.peek.is_none());
        // Stepping back to one's own is the end of it as well.
        tap(&mut a, true, 100_000);
        tap(&mut a, false, 101_000);
        assert!(shown(&a) == Some(0) && a.peek.is_none());
        // So is another page, and another route.
        tap(&mut a, true, 102_000);
        a.turn_page(1);
        a.turn_page(-1);
        assert_eq!(shown(&a), Some(0));
        tap(&mut a, true, 103_000);
        a.nav = Some(crate::nav::Navigator::new(crate::climbs::tests::hills(&[(300.0, 0.0), (1500.0, 6.0), (300.0, 0.0), (900.0, -4.0), (1500.0, 7.0)])));
        assert!(a.peek.is_some() && shown(&a) == Some(0), "another route has other climbs");
        a.nav = Some(crate::nav::Navigator::new(line.clone()));
        // The foot of a climb: what matters now is this one.
        (0..60).for_each(|i| ride(&mut a, 300 + i * 8, 110_000 + i * 1000));
        a.go_to(page);
        tap(&mut a, true, 171_000);
        assert_eq!(shown(&a), Some(1));
        (0..30).for_each(|i| ride(&mut a, 780 + i * 8, 172_000 + i * 400));
        assert!(a.climbing == Some(0) && shown(&a) == Some(0));
        // After the last one they can all be looked at, from the last to the first.
        a.climbing = None;
        a.nav = None;
        tap(&mut a, true, 200_000);
        assert!(shown(&a).is_none() && arrows(&a) == (false, false));
        a.nav = Some(crate::nav::Navigator::new(line.clone()));
        (0..60).for_each(|i| ride(&mut a, 8900 + i * 8, 210_000 + i * 1000));
        a.go_to(page);
        assert_eq!((shown(&a), arrows(&a)), (None, (true, false)));
        let mut px = vec![0; 240 * 320];
        for (i, at) in [Some(2), Some(1), Some(0), Some(0)].into_iter().enumerate() {
            tap(&mut a, false, 271_000 + i as u32 * 1000);
            assert_eq!(shown(&a), at);
            assert!(a.known(Figure::TopDistance).unwrap().1 == "CLIMB, KM");
            a.draw(&mut crate::raster::Canvas::new(&mut px, 240, 320), 271_500 + i as u32 * 1000);
        }
        (0..3).for_each(|i| tap(&mut a, true, 280_000 + i * 1000));
        assert!(shown(&a).is_none() && a.peek.is_none(), "back to the whole route");
    }

    #[test]
    fn the_climb_page_opens_at_the_foot_and_closes_at_the_top() {
        // Flat, then 1.5 km at 6 %, then down.
        let r = crate::climbs::tests::hills(&[(1000.0, 0.0), (1500.0, 6.0), (1500.0, -4.0)]);
        let line = r.clone();
        let mut a = by_itself(App::new(vec![], Some(r)));
        let mut open = vec![];
        for m in (0..3400).step_by(8) {
            let i = line.dist.partition_point(|d| *d < m as f32).min(line.pts.len() - 1);
            let before = a.at;
            a.on_fix(Fix { pos: Some(line.pts[i]), speed_mps: 8.0, course: Some(90.0), ..Fix::default() }, m * 125);
            if a.at != before {
                open.push((a.page().has(Figure::ClimbView), m));
            }
        }
        assert!(matches!(&open[..], [(true, x), (false, y)] if (800..1150).contains(x) && (2350..2650).contains(y)), "{open:?}");
    }
}
