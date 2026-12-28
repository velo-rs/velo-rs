//! The battery saver. The light of the screen takes more than all the rest, so it is on only while there is something to see:
//! a turn that comes, a car behind, a message, or what somebody asks for with a finger or a button. The ride is recorded, and
//! sensors and navigation go on, as always. Dark means that there is nothing to look out for; so whatever the unit would
//! beep for brings the light back, also with the tones off.
use crate::actions::UNLOCK;
use crate::dev::Setting;
use crate::guide::Notice;
use crate::icons::Icon;
use crate::pages::{row, Act, Kind, Row};
use crate::ride::Stage;
use crate::sound::Sound;
use crate::ui::{App, Ask};
use crate::units::passed;
use alloc::{format, vec::Vec};

/// How long it stays light after a finger or a button: time to read a page.
pub(crate) const USED_MS: u32 = 30_000;
/// After a tone, and when what there was to see is over: time to look down once more.
const SAID_MS: u32 = 10_000;
const AFTER_MS: u32 = 5_000;
/// At this charge, in percent, the saver is offered; from that one on it is not needed any more.
pub(crate) const LOW: u8 = 20;
/// Never right after something else, or the button that closes that would answer this.
const QUIET_MS: u32 = 5_000;
pub(crate) const FULL: u8 = 80;

#[derive(Default)]
pub(crate) struct Saver {
    pub dark: bool,
    /// Something has just been announced.
    pub said: bool,
    /// Since when it has been light, and for how long.
    awake: Option<(u32, u32)>,
    offered: bool,
    /// Since when nothing else is on the screen.
    quiet: Option<u32>,
    welcomed: bool,
}

impl App<'_> {
    /// Nothing is to be seen: no light, and no picture needs to be drawn.
    pub fn dark(&self) -> bool {
        self.saver.dark
    }
    /// Light for at least so long.
    pub(crate) fn wake(&mut self, now: u32, ms: u32) {
        if self.saver.awake.is_none_or(|(since, all)| passed(now, since) + ms >= all) {
            self.saver.awake = Some((now, ms));
        }
        self.dirty |= core::mem::take(&mut self.saver.dark);
    }
    /// A finger or a button. In the dark it does nothing else: nobody knows then what is under it.
    pub(crate) fn wakes(&mut self, now: u32) -> bool {
        let dark = self.saver.dark;
        self.wake(now, USED_MS);
        dark
    }

    /// A turn has been announced and not been taken yet, or it is too fast for a bend.
    fn turn_comes(&self) -> bool {
        match self.notice() {
            Notice::Turn(_, d) => self.stage_of(d, self.fix.speed_mps) > 0,
            Notice::Bend(_) => true,
            _ => false,
        }
    }
    fn something_to_see(&self) -> bool {
        let asked = self.consent.is_some() || self.phone.compare.is_some() || self.leaving.is_some() || self.update.is_some();
        // The word on how to unlock the glass comes with every drop of rain.
        let said = self.alert.is_some() || self.message.as_ref().is_some_and(|m| m.0 != UNLOCK);
        let cars = self.behind.cars.as_ref().is_some_and(|c| !c.is_empty());
        let shown = self.logo.is_some() || self.charge.is_some() || self.in_demo() || self.previewing() || self.web_page_on();
        // Whoever takes a break just before a turn does not need to see it all the time.
        self.turn_comes() && !self.resting || asked || said || cars || shown || self.gesture.is_some()
    }
    /// Several times a second.
    pub(crate) fn step_saver(&mut self, now: u32) {
        self.offer_saver(now);
        let on = self.settings.on(Setting::Saver);
        if self.logo.is_none() && !core::mem::replace(&mut self.saver.welcomed, true) && on {
            // Kept over a restart, it could be taken for a fault.
            self.say("Battery saver is on", now);
        }
        if core::mem::take(&mut self.saver.said) {
            self.wake(now, SAID_MS);
        }
        if !on || self.saver.awake.is_none() {
            self.wake(now, USED_MS);
        } else if self.something_to_see() {
            self.wake(now, AFTER_MS);
        }
        self.saver.dark = self.saver.awake.is_some_and(|(since, all)| passed(now, since) >= all);
    }

    /// Once, on a ride, when the battery gets low.
    fn offer_saver(&mut self, now: u32) {
        let Some((percent, charging)) = self.battery else { return };
        if charging || percent > LOW {
            self.saver.offered &= !charging;
            return;
        }
        if self.alert.is_some() || !self.pages.is_empty() || self.control || self.turn_comes() {
            self.saver.quiet = None;
            return;
        }
        let quiet = passed(now, *self.saver.quiet.get_or_insert(now)) >= QUIET_MS;
        if quiet && self.ride.stage == Stage::Going && !self.in_demo() && !self.settings.on(Setting::Saver) && !core::mem::replace(&mut self.saver.offered, true) {
            self.tell(Icon::Battery, &format!("{percent}% left"), "Battery saver?".into(), Sound::Note, now);
            self.alert.iter_mut().for_each(|a| a.ask = Some(Ask::Saver));
        }
    }
    /// The battery was at so many percent, and is being charged: who forgets the switch shall not wonder on the next ride.
    pub(crate) fn charged(&mut self, before: u8, percent: u8) {
        if before < FULL && percent >= FULL && self.settings.on(Setting::Saver) {
            self.set(Setting::Saver, false);
            self.save_soon();
            let now = self.now;
            self.say("Battery saver off", now);
        }
    }
    pub(crate) fn saver_rows(&self, v: &mut Vec<Row>) {
        v.push(row("Battery saver", "", Kind::Switch(self.settings.on(Setting::Saver)), Act::Toggle(Setting::Saver)));
        self.paragraph(v, "The screen goes dark until there is something to see. Tap it or press a button to wake it.");
    }
}

#[cfg(test)]
mod tests;
