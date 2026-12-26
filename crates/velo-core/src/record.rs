//! Keeps the ride on the storage chip while it goes on: a line a second, written there every few seconds. Only what the
//! receiver really measured: neither the demo nor a preview is ever written down.
//!
//! After any restart the ride goes on where it was, however long it is. One that the rider has started ends only when the
//! rider ends it: a night's rest is a part of a long ride.
use crate::units::passed;
use crate::log::{self, Point, Unfinished};
use crate::net::Request;
use crate::pages::Page;
use crate::icons::Icon;
use crate::ride::{Ride, Stage};
use crate::setup::Opt;
use crate::ui::App;
use crate::units::span;
use alloc::{boxed::Box, format, string::String, vec::Vec};

/// How often the chip is written to. An accidental restart costs no more than this.
pub(crate) const EVERY_MS: u32 = 5_000;
/// After this long, what comes is another ride, if rides begin by themselves.
const ANOTHER_S: u32 = 6 * 3600;
/// A receiver that has just been switched on can be years off. The clock has to go on evenly for so many seconds before such
/// a jump is believed.
const SURE: u8 = 10;
/// Before it has seen a satellite the receiver tells times from before this one, in 2023.
const TRUE_FROM: u32 = 1_700_000_000;

#[derive(Default)]
pub(crate) struct Recorder {
    lines: Vec<u8>,
    /// The totals as they were at the last line. What is ridden while nothing is recorded is not in the file.
    sums: Option<[u8; log::LINE]>,
    /// For the local time of the file name, even if summer time changes on the way.
    first: Option<u32>,
    /// Unix time of the last line, and when lines were last handed over.
    last: Option<u32>,
    sent: u32,
    /// Whether the chip has been asked for a ride that a restart has interrupted, and has answered. Before that,
    /// two rides would get mixed up.
    asked: bool,
    answered: bool,
    /// A time far from the last one: when it was told, and how often it has gone on evenly since.
    far: Option<(u32, u32, u8)>,
    /// Laps that are in the log already.
    laps: usize,
    /// Whether anything of this ride is on the chip or on its way there.
    begun: bool,
}

impl<'a> App<'a> {
    /// A ride is going on, or paused, and there is a chip to keep it on.
    pub(crate) fn recording(&self) -> bool {
        self.ride.stage != Stage::Waiting && self.storage.is_some()
    }
    /// The rider says when a ride begins; else it begins with the first movement.
    pub(crate) fn by_hand(&self) -> bool {
        self.opt(Opt::Record) == 0
    }
    /// A ride from zero.
    pub(crate) fn new_ride(&self) -> Ride {
        let mut r = Ride::default();
        r.stage = if self.by_hand() { Stage::Waiting } else { Stage::Going };
        r
    }

    /// Starts the ride, pauses it, lets it go on: whichever comes next.
    pub(crate) fn start_or_pause(&mut self, now: u32) {
        self.dirty = true;
        let begins = self.ride.stage == Stage::Waiting;
        match self.ride.stage {
            Stage::Waiting => {
                self.watch = Default::default();
                self.say("Recording started", now);
                self.ride.stage = Stage::Going;
                self.mark_begun(now);
            }
            Stage::Going => {
                self.say("Recording paused", now);
                // It may be the last thing for a while: what there is should be safe.
                self.flush(now);
                // Whoever forgets to go on is asked.
                (self.watch.moving, self.watch.asked) = (None, false);
                self.ride.stage = Stage::Paused;
            }
            Stage::Paused => {
                self.say("Recording resumed", now);
                self.ride.resume();
            }
        }
        self.play(if begins { crate::sound::Sound::Go } else { crate::sound::Sound::Tap });
    }
    /// Once the rider has started it, a restart does not end the ride, not even before the first metre.
    fn mark_begun(&mut self, now: u32) {
        if self.own_ride() && self.by_hand() && self.recording() && self.rec.answered && !self.rec.begun {
            (self.rec.begun, self.rec.sent) = (true, now);
            self.send(Request::Log(log::totals(self.fix.unix().unwrap_or(0), &self.ride).into()));
        }
    }
    /// Who opens the control centre has mostly stopped: the ride is paused, so that it can be finished at once.
    pub(crate) fn hold_ride(&mut self, now: u32) {
        // One that begins by itself has nothing to pause yet.
        if (self.by_hand() || self.ride.metres > 0.0) && self.ride.hold() {
            self.flush(now);
        }
    }
    /// It goes on by itself once the control centre is closed, and the question whether to finish it.
    pub(crate) fn let_ride_go_on(&mut self, now: u32) {
        let asks = matches!(self.pages.last().map(|o| &o.page), Some(Page::EndRide | Page::DiscardRide));
        if self.ride.aside.is_some() && !self.control && !asks {
            self.ride.resume();
            self.dirty = true;
            if self.pages.is_empty() {
                self.say("Recording resumed", now);
            }
        }
    }
    /// Finishes the ride and saves it, and says what it came to.
    pub(crate) fn finish(&mut self, now: u32) {
        if self.ride.stage == Stage::Waiting {
            return self.say("Start a ride first", now);
        }
        let (u, r) = (self.units(), &self.ride);
        let line = format!("{} in {}", u.length(r.metres), span(r.moving_ms));
        let enough = r.metres >= MIN_SAVE_M;
        self.end_all(true, now);
        self.message = None;
        // The storage worker reports whether a FIT file could actually be saved.
        self.tell(Icon::Finish, "Ride finished", if enough { line } else { String::from("Ride too short to save") }, crate::sound::Sound::Done, now);
    }
    /// What is shown is the rider's own ride, not the demo's.
    pub(crate) fn own_ride(&self) -> bool {
        !self.in_demo()
    }

    /// Once for every fix of the receiver.
    pub(crate) fn record(&mut self, now: u32) {
        // An estimate is not where they have been. The distance counts all the same.
        if self.reckon.active() {
            return;
        }
        let (Some(at), Some(pos)) = (self.fix.unix(), self.fix.pos) else { return };
        if at < TRUE_FROM {
            return;
        }
        if let Some(l) = self.rec.last {
            let far = at.abs_diff(l) > ANOTHER_S;
            if !far {
                self.rec.far = None;
            } else if !self.sure(at, now) {
                return;
            }
            if far && (at < l || !self.by_hand()) {
                if self.ride.metres > 0.0 {
                    // The ride of another day, still open since then; or the clock was wrong until now, and a file
                    // cannot go back in time.
                    let on = self.ride.on();
                    self.end_ride(true, now);
                    if on {
                        self.ride.stage = Stage::Going;
                    }
                    let (f, slowest) = (self.fix, self.slowest());
                    self.ride.on_fix(&f, now, slowest);
                }
                self.rec.last = None;
            } else if at <= l {
                return;
            }
        }
        if !self.recording() || !self.rec.answered || self.ride.stage != Stage::Going || self.ride.standing || self.ride.metres <= 0.0 {
            return;
        }
        if !self.rec.begun {
            self.rec.begun = true;
            self.rec.sent = now;
        }
        self.rec.first.get_or_insert(at);
        self.rec.last = Some(at);
        for l in self.ride.laps.iter().skip(self.rec.laps) {
            self.rec.lines.extend(log::lap(at, *l));
        }
        self.rec.laps = self.ride.laps.len();
        let p = Point { at, pos, mps: self.fix.speed_mps, height: self.ride.height, celsius: self.celsius.map(|c| c.clamp(-99.0, 99.0) as i8), metres: self.ride.metres, body: self.ride.body };
        self.rec.lines.extend(log::body(at, &p.body).into_iter().flatten());
        self.rec.lines.extend(log::point(&p));
        self.rec.sums = Some(log::totals(at, &self.ride));
        if passed(now, self.rec.sent) >= EVERY_MS {
            self.flush(now);
        }
    }
    /// Whether a time far from the last one has gone on evenly for long enough to be believed.
    fn sure(&mut self, at: u32, now: u32) -> bool {
        let n = match self.rec.far {
            Some((a, t, n)) if at >= a && (at - a).abs_diff(passed(now, t) / 1000) <= 2 => n.saturating_add(1),
            _ => 0,
        };
        self.rec.far = Some((at, now, n));
        n >= SURE
    }
    /// Hands over what has been collected.
    fn flush(&mut self, now: u32) {
        self.rec.sent = now;
        if let (Some(s), false) = (self.rec.sums, self.rec.lines.is_empty()) {
            self.rec.lines.extend(s);
            let lines = core::mem::take(&mut self.rec.lines);
            self.send(Request::Log(lines));
        }
    }
    /// The ride is over: it becomes a file, or is forgotten, and the next one begins at zero.
    pub(crate) fn end_ride(&mut self, keep: bool, now: u32) {
        if !self.own_ride() {
            // Only the demo's. The rider's own waits until the demo is over.
            self.ride = self.new_ride();
            return;
        }
        self.flush(now);
        if self.rec.begun {
            let ahead = self.rec.first.map_or(0, |t| self.zone.ahead(t));
            self.send(Request::EndRide { keep, ahead });
        }
        if !self.by_hand() {
            self.say("Ride reset", now);
        }
        self.rec = Recorder { asked: true, answered: true, ..Recorder::default() };
        self.watch = Default::default();
        let height = self.ride.height;
        self.ride = self.new_ride();
        self.ride.height = height;
    }
    /// Before the power goes or the unit starts anew: hands over what is not on the chip yet.
    pub fn save_ride(&mut self) {
        let now = self.rec.sent;
        self.flush(now);
    }

    /// The ride that was going on before the restart.
    pub(crate) fn on_unfinished(&mut self, u: Unfinished) {
        let ride = self.own.as_mut().map_or(&mut self.ride, |o| &mut o.ride);
        // What has been ridden since the start of the unit comes on top.
        let new = ride.total();
        let mut whole = u.total.lap;
        whole.metres += new.metres;
        whole.moving_ms += new.moving_ms;
        whole.climbed += new.climbed;
        whole.fastest = whole.fastest.max(new.fastest);
        let mut trail = u.trail;
        trail.append(&mut ride.trail);
        let (laps, elapsed, down) = (u.laps.len(), u.total.elapsed_ms + ride.elapsed_ms, u.total.descended + ride.descended);
        ride.highest = u.highest.map_or(ride.highest, |h| Some(ride.highest.map_or(h, |o| o.max(h))));
        ride.go_on(whole, down, elapsed, u.laps, trail, u.apart);
        ride.effort = u.effort.and(ride.effort);
        // It was started before the restart. Even if it was paused then: riding on unrecorded would be worse.
        if ride.aside.is_none() {
            ride.stage = Stage::Going;
        }
        // The reminders go on from here, too.
        self.watch.remind = whole.moving_ms / 60_000;
        (self.rec.begun, self.rec.laps, self.rec.first) = (true, laps, u.start);
        // Started before the time was known, it does not say when that was.
        self.rec.last = self.rec.last.max(Some(u.at).filter(|at| *at >= TRUE_FROM));
        self.dirty = true;
    }
}

pub(crate) const MIN_SAVE_M: f32 = 50.0;

impl<'a> App<'a> {
    /// The storage chip is there: is there a ride on it that has not ended?
    pub(crate) fn ask_for_unfinished(&mut self) {
        if !core::mem::replace(&mut self.rec.asked, true) {
            self.send(Request::Unfinished);
        }
    }
    /// The event carries it in a box.
    pub(crate) fn unfinished(&mut self, u: Option<Box<Unfinished>>, now: u32) {
        if core::mem::replace(&mut self.rec.answered, true) {
            return;
        }
        self.rec.sent = now;
        if let Some(u) = u {
            self.on_unfinished(*u);
            self.reliving.1 = true;
            self.goals.go_on = true;
            self.relive();
        } else {
            // That ride is over, and with it the way it was on. The next one may have been started already.
            self.goals.waiting = false;
            self.mark_begun(now);
            if core::mem::take(&mut self.welcome) {
                self.greet();
            }
        }
    }
}
