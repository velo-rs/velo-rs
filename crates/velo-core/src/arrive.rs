//! When navigation is over: at the end of the way, and with the recording.
//!
//! The end is seldom exactly where the unit takes it to be. The map and the satellites may each be some metres off, a place is
//! the middle of its house or car park, and a recorded route ends behind somebody's garden gate. So near is near enough, and
//! whoever stays about there has arrived.
use crate::faces::STRIP_ROOM;
use crate::geo::Pt;
use crate::guide::{Aim, Passing, Way};
use crate::icons::Icon;
use crate::nav::State;
use crate::record::MIN_SAVE_M;
use crate::route::Turn;
use crate::sound::Sound;
use crate::ui::App;
use crate::units::passed;

/// So near to the end the rider is there, if no turn is left before it.
pub(crate) const NEAR_M: f32 = 40.0;
/// So near if they stay there, or have left the road there.
pub(crate) const ABOUT_M: f32 = 80.0;
/// With more of the way left, the end may be on the other side of a river or a railway.
const LEFT_M: f32 = 150.0;
/// Whoever is not faster has stopped, or walks the last metres.
const SLOW_MPS: f32 = 2.0;
/// One second that is faster is the receiver, two of them are the rider.
const BLINK_MS: u32 = 1_500;
const STOPS_MS: u32 = 10_000;
/// Longer than a traffic light.
pub(crate) const STAYS_MS: u32 = 60_000;
/// Longer than a railway crossing is closed, or somebody rests before the next round.
pub(crate) const RESTS_MS: u32 = 180_000;
/// Nobody who is so far from the end of a loop rides another round.
const GONE_M: f32 = 150.0;

/// How things stand with the end of what the rider follows.
struct End {
    /// Metres in a straight line, and along the way.
    near: f32,
    left: f32,
    turns: bool,
    /// Some of the way has been ridden. Whoever still stands where they chose it has not arrived there.
    ridden: bool,
    place: bool,
    /// They come there by another road.
    home: bool,
    there: bool,
    /// It was reached before, and only another round could follow.
    over: bool,
}

impl End {
    /// Whether somebody here may as well be there.
    fn about(&self) -> bool {
        self.ridden && !self.over && self.near < ABOUT_M && self.left < LEFT_M
    }
    /// How long somebody has to stay here for it to be the end.
    fn stay(&self) -> Option<u32> {
        match self.about() {
            true if self.near < NEAR_M && !self.turns => Some(STOPS_MS),
            true => Some(STAYS_MS),
            false if self.home && self.near < ABOUT_M => Some(STAYS_MS),
            // A route may pass its own end long before. The way to a place does not.
            false if self.over || self.place && self.ridden && self.near < ABOUT_M => Some(RESTS_MS),
            false => None,
        }
    }
}

impl App<'_> {
    fn end_ahead(&self) -> Option<End> {
        let pos = self.pos?;
        let (n, place) = match &self.finder.way {
            Some(Way { nav, aim: Aim::Place(p, _), .. }) => (nav, Some(*p)),
            _ if self.goes_round() => return None,
            // It may end where it begins, so some of it has to be ridden first.
            _ => (self.nav.as_ref().filter(|n| n.ridden())?, None),
        };
        let s = n.status()?;
        let to = |p: Pt| p.units_to(pos) * pos.metres_per_unit();
        // A recorded loop often goes on for a little after the door where it began.
        let near = place.or(n.door()).map_or(s.to_end, |p| s.to_end.min(to(p)));
        let turns = s.next.is_some_and(|(i, _)| n.route.cues[i].turn != Turn::Arrive);
        let over = place.is_none() && self.round_over();
        let mut e = End { near, left: s.remaining, turns, ridden: n.ridden(), place: place.is_some(), home: place.is_none() && n.comes_home(), there: false, over };
        e.there = !over && match s.state {
            State::Finished => true,
            // Unless it has only just leapt there: then they ride these metres first, or stop.
            State::On => !s.backwards && !turns && near < NEAR_M && s.remaining < 2.0 * NEAR_M && !n.leapt(),
            // The next round of a loop begins near its end, but the line need not lead to where the rider does so.
            State::Off => !e.place && n.is_loop() && e.about(),
            State::Joining => false,
        };
        Some(e)
    }
    /// A made-up rider begins the route again after its end.
    fn goes_round(&self) -> bool {
        self.in_demo() || self.previewing()
    }
    fn heads_for_place(&self) -> bool {
        matches!(self.finder.way, Some(Way { aim: Aim::Place(..), .. }))
    }
    /// The route was ridden to its end, and is still there for another round.
    pub(crate) fn round_over(&self) -> bool {
        self.nav.as_ref().is_some_and(|n| (n.is_loop() || self.goes_round()) && n.status().is_some_and(|s| s.arrived))
    }

    /// Ends the navigation once the rider is where it leads to. For every position, and several times a second: in a garage
    /// there are no more positions. `was_over`: whether a loop was over before.
    pub(crate) fn watch_end(&mut self, was_over: bool, now: u32) {
        // Whoever only rode on to their door had not begun another round, and knows already that this one is over.
        if self.round_over() && !was_over && !self.heads_for_place() && self.finder.told != self.nav.as_ref().map(|n| n.rounds) {
            return self.arrive(now);
        }
        // They may come past a stop while the way to it is still looked for.
        let heads = match &self.finder.way {
            Some(Way { aim: Aim::Place(p, _), .. }) => Some(*p),
            Some(_) => None,
            None => self.finder.trip.next.as_ref().map(|n| n.0),
        };
        if let (Some(p), Some(at)) = (heads, self.pos) {
            self.finder.passing.step(p.units_to(at) * at.metres_per_unit(), !self.finder.trip.ahead.is_empty());
        }
        let Some(e) = self.end_ahead() else { return self.finder.stays = None };
        self.finder.trip.near |= e.place && e.about();
        if e.there && !(e.place && self.finder.trip.not_yet(e.near, e.left)) {
            return self.arrive(now);
        }
        // A rest at the stop before does not count for the next one, however near that is.
        let past = self.finder.passing == Passing::Past && e.near < ABOUT_M && (e.ridden || self.finder.trip.ahead.is_empty());
        let (stay, slow) = (e.stay().into_iter().chain(past.then_some(STAYS_MS)).min(), self.fix.speed_mps < SLOW_MPS);
        let stays = match self.finder.stays {
            Some((since, last)) if slow || passed(now, last) < BLINK_MS => Some((since, if slow { now } else { last })),
            _ => slow.then_some((now, now)),
        };
        self.finder.stays = stays.filter(|_| stay.is_some());
        let stayed = slow && stay.zip(stays).is_some_and(|(ms, (since, _))| passed(now, since) >= ms);
        if e.over && (stayed || e.near > GONE_M) {
            self.drop_route();
        } else if stayed {
            self.arrive(now);
        }
    }

    /// Whoever has left the way here needs no other one: it was the car park, or the entrance is on that side.
    pub(crate) fn about_there(&self) -> bool {
        self.end_ahead().is_some_and(|e| e.about())
    }

    /// The rider is there. A loop stays for another round, everything else is over.
    pub(crate) fn arrive(&mut self, now: u32) {
        let name = self.destination().unwrap_or_default();
        if self.heads_for_place() && !self.finder.trip.ahead.is_empty() {
            self.next_stop(now);
            return self.tell(Icon::Finish, "Stop reached", self.fonts.small.fit(&name, STRIP_ROOM), Sound::Arrived, now);
        }
        let (place, round) = (self.heads_for_place(), self.goes_round());
        match self.nav.as_mut().filter(|n| !place && (round || n.is_loop())) {
            Some(n) => {
                n.arrive();
                let round = n.rounds;
                self.finder.end_way();
                self.finder.told = Some(round);
            }
            None => self.leave_off(),
        }
        self.tell(Icon::Finish, "Arrived", self.fonts.small.fit(&name, STRIP_ROOM), Sound::Arrived, now);
    }
    fn leave_off(&mut self) {
        if self.heads_for_place() && self.pass_stop().is_some() {
            // The next one is still to come.
        } else if self.heads_for_place() {
            // A route that was left for it is still to be ridden.
            self.finder.end_way();
            self.save_soon();
        } else {
            self.drop_route();
        }
    }

    /// The rider ends the recording, and with it the navigation. Not after a false start: then the ride is still to come.
    pub(crate) fn end_all(&mut self, keep: bool, now: u32) {
        let ride = self.own_ride() && self.ride.metres >= MIN_SAVE_M;
        self.end_ride(keep, now);
        if ride {
            self.drop_route();
        }
    }
    /// A loop that is over is not gone on with once the rider wants to go somewhere else.
    pub(crate) fn drop_round(&mut self) {
        if self.round_over() && !self.goes_round() {
            self.drop_route();
        }
    }
    /// The unit goes off. What is as good as over would only be in the way the next time.
    pub(crate) fn drop_rest(&mut self) {
        self.drop_round();
        if self.about_there() {
            self.leave_off();
        }
    }
}

#[cfg(test)]
mod tests;
