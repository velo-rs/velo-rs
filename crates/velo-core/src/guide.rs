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
use crate::roads::{on, Goal, Rider, Taste};
use crate::route::{Route, Turn};
use crate::figures::Figure;
use crate::trip::Trip;
use crate::ui::App;
use alloc::{boxed::Box, string::String, vec::Vec};

/// So long off the route before a way back is looked for: long enough for a car park or a wrong lane.
const PATIENCE_MS: u32 = 8_000;
/// After a search that found nothing.
pub(crate) const RETRY_MS: u32 = 30_000;
/// Whoever has gone so far without coming onto the way they were shown does not go there.
const JOINS_M: f32 = 150.0;
/// Whoever has ridden so much of a way has taken it.
const TAKEN_M: f32 = 300.0;
/// How far they go on from where the last way began before there is another one, after so many that they did not take.
const WAITS_M: [f32; 6] = [0.0, 0.0, 0.0, 500.0, 1000.0, 2000.0];
/// How far ahead on the route a way back may lead, for somebody close to where they left it. For every metre that they have
/// gone away from there it is two more, as long as they are not farther than this.
const AHEAD_M: f32 = 4_000.0;
const AWAY_M: f32 = 3_000.0;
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
    pub(crate) failed: Option<u32>,
    /// The rider wants no way now. That holds until they are on the route again or ask for one.
    declined: bool,
    /// Since when the rider has been hardly moving near the end, and when that was last seen.
    pub stays: Option<(u32, u32)>,
    /// Where on the route the rider last was; `None` if they never were.
    pub left_at: Option<f32>,
    /// The round of a loop at whose end the rider was told that it is over.
    pub told: Option<u32>,
    /// Where the rider was when the present way was found, and how many ways one after the other they have not taken.
    pub(crate) set_off: Option<Pt>,
    pub(crate) unused: u8,
    /// How many ways back they have been shown since they left the route.
    shown: u8,
    /// The rider has been away from the place they head for, and then right beside it.
    pub(crate) passing: Passing,
    /// The stops after that place.
    pub(crate) trip: Trip,
}

/// Whoever goes past a place on another road than the one that the way leads to has been there.
#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub(crate) enum Passing {
    #[default]
    Near,
    Away,
    Past,
}
impl Passing {
    /// At so many metres from the place. If there is `more` to come after it, it need not be as near: they ride on anyway, and
    /// the last stop may have been close to it.
    pub(crate) fn step(&mut self, metres: f32, more: bool) {
        let (away, past) = if more { (60.0, 50.0) } else { (100.0, 25.0) };
        *self = match *self {
            Passing::Near if metres > away => Passing::Away,
            Passing::Away if metres < past => Passing::Past,
            // Much farther on they may have changed their mind.
            Passing::Past if metres > 500.0 => Passing::Away,
            p => p,
        };
    }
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
        (self.unused, self.shown, self.passing) = (0, 0, Passing::Near);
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
            Some(Aim::Place(_, name)) => Some(crate::saved::place_name(name).into()),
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
            if self.finder.way.take_if(|w| w.aim == Aim::Start).is_some() {
                self.finder.unused = 0;
            }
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
            (self.finder.declined, self.finder.shown) = (false, 0);
        }
        if let Some(w) = self.finder.way.as_mut() {
            w.nav.update(pos, f.course, f.speed_mps);
        }
        self.watch_end(was_over, now);
        self.watch_stops();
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
            Some(n) => self.say(&say!("Round {}", n), now),
            None => self.say("The loop ends here", now),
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
        self.say("The route ends at its start", now);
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
        Taste { lean: self.lean, paved: self.settings.on(Setting::Paved), ..Taste::default() }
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
        if way.is_some_and(|s| s.state == State::On && !s.backwards) && self.finder.way.as_ref().is_some_and(|w| w.nav.taken() > TAKEN_M) {
            self.finder.unused = 0;
        }
        // Whoever rides somewhere else each time knows a way of their own. They are not told of a new one at every crossing.
        let gone = self.finder.set_off.zip(self.pos).map_or(f32::MAX, |(a, b)| a.units_to(b) * a.metres_per_unit());
        let waits = self.finder.way.is_some() && gone < WAITS_M[(self.finder.unused as usize).min(WAITS_M.len() - 1)];
        let lost = match (way, route) {
            // They may never have come onto it.
            (Some(s), _) if s.state == State::Joining => gone > JOINS_M && !waits || self.finder.passing == Passing::Past,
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
        // Nobody is sent back to a stop that they have been near.
        if self.about_there() || self.finder.passing == Passing::Past || self.finder.trip.near && !self.finder.trip.ahead.is_empty() {
            return self.arrive(now);
        }
        if waits {
            return;
        }
        let idle = self.finder.search.is_none() && !self.nav.as_ref().is_some_and(|n| n.on_another_part()) && self.opt(crate::setup::Opt::Reroute) == 0;
        if idle && !self.finder.declined && self.finder.failed.is_none_or(|t| passed(now, t) >= RETRY_MS) {
            let next = self.finder.trip.next.clone().map(|(p, n)| Aim::Place(p, n));
            let aim = self.finder.way.as_ref().map(|w| w.aim.clone()).or(next).unwrap_or_else(|| self.way_to_it());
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
        match aim {
            Aim::Place(at, name) if self.finder.way.as_ref().is_none_or(|w| !matches!(w.aim, Aim::Place(p, _) if p == at)) => self.seek_only(at, name, now),
            _ => self.seek(aim, now),
        }
    }
    pub(crate) fn drop_way(&mut self) {
        (self.finder.way, self.finder.search, self.finder.trip) = (None, None, Trip::default());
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
                let (from, reach) = if aim == Aim::Back && self.finder.left_at.is_some() { onwards(&n.route, from, at) } else { (from, AHEAD_M) };
                Goal::Rejoin { ahead: samples(&n.route, from, skip + reach), skip, start: false }
            }
        };
        if let Some(n) = self.nav.as_mut().filter(|_| !matches!(aim, Aim::Place(..))) {
            n.to_start = aim == Aim::Start;
        }
        // To a place, a way that they have ridden for a while counts as taken.
        let passed_up = if matches!(aim, Aim::Place(..)) { self.finder.unused } else { self.finder.shown };
        let who = Rider { at, course: self.course.filter(|_| self.fix.speed_mps > 1.5), taste: Taste { passed_up, ..self.taste() } };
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
        // Heard only by those who are waiting for it.
        if self.fix.speed_mps > 1.0 && self.fake.is_none() {
            self.play(Sound::Found);
        }
        self.take_way(r, s.aim);
        self.offer_skipping(now);
    }
    /// From now on this way is followed.
    pub(crate) fn take_way(&mut self, r: Route, aim: Aim) {
        let end = r.pts[r.pts.len() - 1];
        let began = self.finder.left_at.unwrap_or(0.0);
        let last = |n: &Navigator| if aim == Aim::Start { n.first_part() } else { f32::MAX };
        let began = if aim == Aim::Start { 0.0 } else { began };
        let joins = self.nav.as_ref().map_or(0.0, |n| nearest_along(&n.route, end, began, last(n)));
        let mut nav = Navigator::new(r);
        if let Some(p) = self.pos {
            nav.begin_here(p);
        }
        // Without a way they are as `end_way` or `pass_stop` have left them.
        if self.finder.way.as_ref().is_some_and(|w| w.aim != aim) {
            (self.finder.unused, self.finder.shown, self.finder.passing) = (0, 0, Passing::Near);
        }
        self.finder.way = Some(Way { nav, aim, joins, began });
        self.finder.trip.next = None;
        self.finder.set_off = self.pos;
        self.finder.unused = self.finder.unused.saturating_add(1);
        self.finder.shown = self.finder.shown.saturating_add(1);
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
    pub(crate) fn stage_of(&self, d: f32, v: f32) -> u8 {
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
        self.saver.said |= now.is_some();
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

/// Where a way back may lead for somebody who is `here` and was on the route last at `left`: from which place on, and over how
/// many metres. Never back past the place that they are beside.
fn onwards(r: &Route, left: f32, here: Pt) -> (f32, f32) {
    let metres = |p: Pt| p.units_to(here) * here.metres_per_unit();
    let reach = AHEAD_M + 2.0 * metres(on(r, left)).min(AWAY_M);
    // A place much farther on has to be much nearer: it may be on another leg, which only comes past here.
    let cost = |s: &(Pt, f32)| metres(s.0) + 0.3 * s.1;
    let beside = samples(r, left, reach).into_iter().min_by(|a, b| cost(a).total_cmp(&cost(b))).map_or(0.0, |s| s.1);
    (left + beside, (reach - beside).max(AHEAD_M))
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
pub(crate) mod tests;
