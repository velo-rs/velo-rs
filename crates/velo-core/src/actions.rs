//! What happens when a button is pressed or a tile is tapped, and what the unit does by itself during a ride:
//! laps, reminders, warnings, turning the pages, saving the light. All of it as the rider has set it up.
use crate::lang::{said, tr};
use crate::music::Key;
use crate::units::passed;
use crate::dev::Setting;
use crate::faces::{inside, Alert, Box4, ASK_YES};
use crate::figures::Figure;
use crate::hanzi::Hanzi;
use crate::icons::Icon;
use crate::net::{Request, Wifi};
use crate::nrf::{Button, Press};
use crate::pages::{For, Page};
use crate::phone::MESSAGE_MS;
use crate::raster::P;
use crate::ride::{Lap, Stage, MOVING_MPS, RIDING_MPS};
use crate::sound::Sound;
use crate::setup::{cut, Action, Opt, Setup, MAX_PROFILES};
use crate::ui::{Ask, App};
use crate::units::span;
use alloc::{format, string::String, vec::Vec};
use core::mem::take;

const ALERT_MS: u32 = 6_000;
/// One that asks something waits longer for an answer.
const ASK_MS: u32 = 20_000;
/// Whoever rides for so long without having started the ride has forgotten it.
const FORGOTTEN_MS: u32 = 60_000;

/// What the unit keeps in mind for its reminders.
#[derive(Default)]
pub(crate) struct Watch {
    /// Riding time in minutes when the last reminder came.
    pub(crate) remind: u32,
    /// Since when it is moving without a ride; and whether that has been mentioned.
    pub(crate) moving: Option<u32>,
    pub(crate) asked: bool,
    /// Whether Wi-Fi has made room for the sensors on this ride.
    radio: bool,
}

/// So soon after a page has opened, nobody has read it.
const HASTY_MS: u32 = 300;
/// Two minutes without anything moving are a break and no traffic light. Then the light is low, but not below so many thousandths.
const REST_MS: u32 = 120_000;
const REST_LEAST: u16 = 80;
/// What someone needs to know who touches the locked glass.
pub(crate) const UNLOCK: &str = "Hold lower right to unlock";

impl<'a> App<'a> {
    pub fn opt(&self, o: Opt) -> u8 {
        if o.mine() { self.setup.profile().options.get(o) } else { self.setup.options.get(o) }
    }
    pub fn set_opt(&mut self, o: Opt, v: u8) {
        let was = self.opt(Opt::Record);
        if o.mine() { self.setup.profile_mut().options.set(o, v) } else { self.setup.options.set(o, v) }
        if o == Opt::Colours && v < 2 {
            self.settings.set(Setting::Night, v == 1);
        }
        if o == Opt::Language {
            self.speak_chosen();
        }
        self.record_changed(was);
        self.dirty = true;
    }
    /// Speaks the language that is set. One whose characters are not here yet has to wait: until then nothing changes.
    fn speak_chosen(&mut self) {
        let n = self.opt(Opt::Language);
        if !crate::lang::needs_hanzi(n) {
            self.fonts.write_chinese(None);
            self.chinese_next = false;
        }
        if !crate::lang::needs_hanzi(n) || self.fonts.writes_chinese() { crate::lang::speak(n) } else { self.send(Request::Hanzi) }
    }
    /// The rider has chosen this one. Chinese is set once its characters are here: the page for that says what is missing.
    pub(crate) fn choose_language(&mut self, n: u8) {
        if !crate::lang::needs_hanzi(n) || self.fonts.writes_chinese() {
            self.set_opt(Opt::Language, n);
            return self.back(false);
        }
        self.chinese_next = self.letters_here()[0] || self.auxiliary == Some(crate::downloads::Auxiliary::Letters);
        self.open_page(Page::Letters(For::Screens));
        self.ask_for_hanzi();
    }
    /// This language, with boxes for the characters that the program does not have.
    #[cfg(test)]
    pub(crate) fn speaks(&mut self, n: u8) {
        self.fonts.write_chinese(Hanzi::boxes());
        self.set_opt(Opt::Language, n);
        assert_eq!(crate::lang::code(), crate::lang::LANGUAGES[n as usize]);
    }
    pub(crate) fn ask_for_hanzi(&mut self) {
        let wanted = self.chinese_next || crate::lang::needs_hanzi(self.opt(Opt::Language));
        if wanted && self.letters_here()[0] && !self.fonts.writes_chinese() {
            self.send(Request::Hanzi);
        }
    }
    pub(crate) fn on_hanzi(&mut self, h: Option<Hanzi>, now: u32) {
        let (new, now_set) = (take(&mut self.chinese_next), self.opt(Opt::Language));
        // Another language was chosen meanwhile, or it was asked for twice.
        if !new && !crate::lang::needs_hanzi(now_set) || self.fonts.writes_chinese() {
            return;
        }
        if h.is_none() {
            // At the start the chip may have no such file any more. Then it goes on in English.
            if new {
                self.say("The letters cannot be read", now);
            }
            return;
        }
        self.fonts.write_chinese(h);
        let chinese = (0..crate::lang::LANGUAGES.len() as u8).find(|n| crate::lang::needs_hanzi(*n));
        self.set_opt(Opt::Language, chinese.unwrap_or(0));
        if new {
            self.save_soon();
        }
        // Back to where the language was chosen.
        for done in [|p: &Page| matches!(p, Page::Letters(For::Screens)), |p: &Page| matches!(p, Page::Choice(Opt::Language))] {
            if self.pages.last().is_some_and(|o| done(&o.page)) {
                self.back(false);
            }
        }
        self.dirty = true;
    }
    /// How rides begin was changed: one that has not begun yet follows.
    fn record_changed(&mut self, was: u8) {
        if self.opt(Opt::Record) != was {
            self.fresh_ride();
        }
    }

    // ---- profiles ----

    /// Takes the switches of the present profile back into it, before it is saved or left.
    pub(crate) fn kept_setup(&self) -> Setup {
        let mut s = self.setup.clone();
        s.profile_mut().switches = self.settings.profile();
        s
    }
    pub fn use_profile(&mut self, i: usize) {
        if i < self.setup.profiles.len() && i != self.setup.used {
            self.setup.profile_mut().switches = self.settings.profile();
            self.setup.used = i;
            self.setup_changed();
        }
    }
    /// After another profile, or another setup, was chosen.
    pub(crate) fn setup_changed(&mut self) {
        self.speak_chosen();
        self.settings.take_profile(self.setup.profile().switches);
        let first = self.shown_pages().first().copied().unwrap_or(0);
        self.go_to(first);
        self.before_climb = None;
        self.dirty = true;
    }
    pub fn set_setup(&mut self, s: Setup) {
        let was = self.opt(Opt::Record);
        self.setup = s;
        self.setup_changed();
        self.record_changed(was);
        if self.opt(Opt::Colours) < 2 {
            self.settings.set(Setting::Night, self.opt(Opt::Colours) == 1);
        }
        self.save_settings();
    }
    /// A setup from the browser. What is open on the screen may be about something that is gone now.
    pub fn take_setup(&mut self, mut s: Setup) {
        let (used, at) = (self.setup.used, self.at);
        self.back(true);
        self.control = false;
        // Chinese has to wait for its characters.
        let (was, new) = (self.opt(Opt::Language), s.options.get(Opt::Language));
        let waits = new != was && crate::lang::needs_hanzi(new);
        if waits {
            s.options.set(Opt::Language, was);
        }
        self.set_setup(s);
        if waits {
            self.choose_language(new);
        }
        // Whoever arranges a page wants to go on looking at it.
        if self.setup.used == used && self.setup.profile().pages.get(at).is_some_and(|p| p.on) {
            self.go_to(at);
        }
    }
    /// The setup as a file, for the web page.
    pub fn setup_file(&self) -> alloc::vec::Vec<u8> {
        self.kept_setup().to_file()
    }
    pub(crate) fn add_profile(&mut self, mut p: crate::setup::Profile) {
        if self.setup.profiles.len() >= MAX_PROFILES {
            return;
        }
        // Two of the same name could not be told apart.
        let base = p.name.clone();
        let mut n = 2;
        while self.setup.profiles.iter().any(|q| q.name == p.name) {
            let end = format!(" {n}");
            let mut room = crate::setup::MAX_NAME - end.len();
            while !base.is_char_boundary(room.min(base.len())) {
                room -= 1;
            }
            p.name = cut(&base[..room.min(base.len())]) + &end;
            n += 1;
        }
        self.setup.profiles.push(p);
        self.use_profile(self.setup.profiles.len() - 1);
    }

    // ---- buttons ----

    pub fn on_button(&mut self, b: Button, p: Press, now: u32) {
        self.dirty = true;
        self.stood = Some(now);
        self.by_button = true;
        let opened = self.opened.take();
        // The unit reports a held button again and again; most things count it once.
        let again = self.held.is_some_and(|(h, t)| h == b && passed(now, t) < 1000);
        self.held = (p == Press::Held).then_some((b, now));
        self.hide_logo();
        // To hold a button is no accident, and shows at once what it does.
        if self.wakes(now) && p == Press::Click {
            return;
        }
        if self.consent_button(b, p, now) || self.compare_button(b, p, now) || self.leaving_button(b, p, again, now) {
            return;
        }
        self.keep_looking(now);
        if p == Press::Held {
            return self.on_held(b, again, now);
        }
        if p != Press::Click {
            return;
        }
        // Answer a question without also triggering a riding shortcut.
        if self.alert_shown() {
            if self.call_button(b, now) {
                return;
            }
            let a = self.alert.take();
            // The same goes for a call or a message: whoever wants it gone does not want another page.
            if a.as_ref().is_some_and(|a| a.phone.is_some()) {
                return self.phone_alert_closed();
            }
            if let Some(x) = a.and_then(|a| a.ask) {
                if b == Button::Right {
                    self.answer(x, now);
                }
                return;
            }
        }
        if self.control {
            return self.control_button(b, now);
        }
        if !self.pages.is_empty() {
            return match b {
                Button::Left => self.select_next(1),
                // The first thing on a new page is marked already. Pressed twice in a hurry, a button does not choose it.
                Button::Right if opened.is_some_and(|t| passed(now, t) < HASTY_MS) => {}
                Button::Right => self.choose_selected(now),
                Button::Power if self.pages.last_mut().and_then(|o| o.page.keyboard()).is_some_and(|k| k.leave_row()) => {}
                Button::Power => self.back(false),
            };
        }
        let slot = match b {
            Button::Left => 0,
            Button::Right => 2,
            Button::Power => 4,
        };
        self.act(self.setup.keys[slot], now);
    }

    fn on_held(&mut self, b: Button, again: bool, now: u32) {
        if b == Button::Right && self.gives_touch_back(again, now) {
            return;
        }
        if b == Button::Left {
            // The hold that opens the menu does not also run through it while the button stays down.
            if !again {
                self.going_back = self.control || !self.pages.is_empty();
            }
            // A press goes to the next one, a hold to the one before. It is the one thing that repeats.
            if self.going_back {
                return self.mark_previous(now);
            }
        }
        if again {
            return;
        }
        match b {
            // See `curtain`.
            Button::Power => {}
            // On a riding page it can be set up to do something else, here it is always the lock.
            Button::Right if self.control || !self.pages.is_empty() => self.act(Action::Lock, now),
            // Even a custom setup with both entry points unassigned needs a way into Settings.
            Button::Left if !self.setup.keys.iter().any(|k| matches!(k, Action::Menu | Action::Control)) => self.act(Action::Menu, now),
            Button::Left => self.act(self.setup.keys[1], now),
            Button::Right => self.act(self.setup.keys[3], now),
        }
    }

    /// The one before what the buttons are on, in the control centre or on a page.
    fn mark_previous(&mut self, now: u32) {
        if !self.control {
            return self.select_next(-1);
        }
        let n = self.items().len();
        self.control_at = now;
        self.mark_item((self.tile.unwrap_or(0) + n - 1) % n);
    }

    /// Whether holding the right button is about the lock. Whatever that button does otherwise, it always unlocks, and
    /// no other one does: the left one still opens the menu.
    fn gives_touch_back(&mut self, again: bool, now: u32) -> bool {
        if !again {
            self.unlocking = self.locked;
            if self.locked {
                self.act(Action::Lock, now);
            }
        }
        // Locked by this very hold, or unlocked by it.
        self.unlocking || self.locked
    }

    /// Left and right go through what is in it and choose, power pulls it up and then closes it.
    fn control_button(&mut self, b: Button, now: u32) {
        self.control_at = now;
        match b {
            Button::Left => self.mark_item(self.tile.map_or(0, |t| (t + 1) % self.items().len())),
            Button::Right => match self.tile {
                Some(t) => self.tap_item(t, now),
                None => self.mark_item(0),
            },
            Button::Power => self.pull_control(),
        }
    }

    #[inline(never)]
    pub fn act(&mut self, a: Action, now: u32) {
        self.dirty = true;
        match a {
            Action::Nothing => {}
            Action::NextPage => self.turn_page(1),
            Action::LastPage => self.turn_page(-1),
            Action::Closer | Action::Farther => self.zoom_round(a == Action::Closer, now),
            Action::Menu => {
                self.control = false;
                self.back(true);
                self.open_page(Page::Menu);
            }
            Action::Control => self.open_control(now),
            Action::Lap if self.ride.stage == Stage::Waiting => self.say("Start a ride first", now),
            Action::Lap => match self.ride.end_lap() {
                Some(l) => self.show_lap(l, now),
                None => self.say("Lap too short", now),
            },
            Action::Pause => self.start_or_pause(now),
            Action::Finish => self.finish(now),
            Action::Lock => {
                self.locked = !self.locked;
                self.drop_gesture();
                self.say(if self.locked { UNLOCK } else { "Touch unlocked" }, now);
            }
            Action::Night => {
                let dark = !self.settings.on(Setting::Night);
                self.set_opt(Opt::Colours, dark as u8);
            }
            Action::NorthUp => {
                self.toggle(Setting::NorthUp);
                self.follow_rider();
            }
            Action::MapPage if self.map_expanded => self.map_expanded = false,
            Action::MapPage => match (self.live_map().is_some(), self.before_map.take()) {
                (true, Some(i)) if self.shown_pages().contains(&i) => self.go_to(i),
                (true, _) => self.turn_page(1),
                _ => {
                    self.before_map = Some(self.at);
                    self.show_map();
                }
            },
            Action::Mark => match self.pos {
                Some(p) if !self.in_demo() => {
                    self.pin = Some(p);
                    self.save_settings();
                    self.say("Location marked", now);
                }
                Some(_) => self.say("Unavailable in demo", now),
                None => self.say("Waiting for GPS", now),
            },
            Action::Home => match self.ride.trail.first().copied().filter(|_| self.ride.trail.len() > 3) {
                Some(start) => {
                    self.follow_rider();
                    self.show_map();
                    self.say("Finding the way back…", now);
                    self.seek_only(start, crate::saved::BEGAN.into(), now);
                }
                None => self.say("Already at start", now),
            },
            Action::WholeRoute => self.show_whole_route(now),
            Action::Wifi => self.wifi_switch(),
            Action::Quiet => self.toggle_quiet(now),
            Action::Music => self.open_music(now),
            Action::PlayMusic => self.play_key(Key::Play, now),
            Action::NextTrack => self.play_key(Key::Next, now),
        }
    }

    /// Looks at all of the route from above; the same again, or some time, brings the map back to the rider.
    fn show_whole_route(&mut self, now: u32) {
        if self.followed().is_none() {
            self.say("No route selected", now);
        } else if self.whole.is_some() && self.look.is_some() {
            self.follow_rider();
        } else {
            self.overview(now);
        }
    }
    /// Lets the map go back to the rider, at the scale it had.
    pub(crate) fn follow_rider(&mut self) {
        self.look = None;
        self.zoom.held = None;
        if let Some(m) = self.whole.take() {
            self.set_scale(m);
        }
    }
    /// What the button on the map does that brings it back: to the rider, or to all of the way it is about.
    pub(crate) fn recentre(&mut self) {
        if self.on_way_map() { self.see_way() } else { self.follow_rider() }
    }
    /// All of the route on the map.
    pub(crate) fn overview(&mut self, now: u32) {
        if self.followed().is_some() {
            self.now = now;
            self.show_map();
            self.see_way();
        }
    }

    // ---- what it does by itself ----

    pub(crate) fn tell(&mut self, icon: Icon, title: &str, line: String, sound: Sound, now: u32) {
        self.alert = Some(Alert { icon, title: tr(title).into(), line: said(line), lines: Vec::new(), lap: None, number: 0, ask: None, phone: None, acts: false, since: now });
        self.play(sound);
        self.dirty = true;
    }
    pub(crate) fn show_lap(&mut self, l: Lap, now: u32) {
        let number = self.ride.laps.len();
        self.tell(Icon::Lap, &say!("Lap {}", number), String::new(), Sound::Note, now);
        if let Some(a) = self.alert.as_mut() {
            (a.lap, a.number) = (Some(l), number);
        }
    }
    /// The speed below which it does not count as riding.
    pub(crate) fn slowest(&self) -> f32 {
        [0.0, 2.0 / 3.6, MOVING_MPS, 4.0 / 3.6, 5.0 / 3.6][self.opt(Opt::AutoPause) as usize % 5]
    }

    /// On the road nobody needs a network that is not there, and searching for it costs a lot. As only one
    /// of the radios is on at a time, the sensors and the iPhone come first in any case. Whoever switches it on again has it.
    fn make_room(&mut self, now: u32) {
        let leaving = self.own_ride() && self.fix.speed_mps > RIDING_MPS;
        let needed = self.need_bluetooth();
        if !self.watch.radio && leaving && self.wifi != Wifi::Off && self.progress.is_none() && (needed || !matches!(self.wifi, Wifi::Online(_))) {
            self.wifi_off();
            self.say(if needed { self.wifi_gave_way() } else { "Wi-Fi off" }, now);
            self.watch.radio = true;
        }
        self.watch.radio |= leaving && self.wifi == Wifi::Off;
    }

    /// Every few kilometres, whether the rider has come to another time zone.
    fn watch_zone(&mut self, now: u32) {
        let asked = self.outbox.iter().any(|r| matches!(r, crate::net::Request::Zone(_)));
        let Some(p) = self.pos.filter(|_| !asked && !self.zone.by_hand && self.own_ride() && !self.previewing()) else { return };
        let near = |q: crate::geo::Pt| q.units_to(p) * p.metres_per_unit() < 5_000.0;
        if self.zone_from.is_some_and(|(q, t)| near(q) && (self.zone.zone.is_some() || passed(now, t) < 300_000)) {
            return;
        }
        self.zone_from = Some((p, now));
        self.send(crate::net::Request::Zone(p));
    }
    /// Once for every fix: whatever depends on how far, how long and how fast.
    #[inline(never)]
    pub(crate) fn watch_ride(&mut self, now: u32) {
        self.make_room(now);
        self.watch_zone(now);
        if self.previewing() || self.ride.stage != Stage::Going {
            return self.watch_start(now);
        }
        let long = self.units().long();
        let every = [0.0, 1.0, 5.0, 10.0, 0.0][self.opt(Opt::AutoLap) as usize % 5] * long;
        if every > 0.0 && self.ride.lap().metres >= every {
            if let Some(l) = self.ride.end_lap() {
                return self.show_lap(l, now);
            }
        }
        let minutes = self.ride.moving_ms / 60_000;
        // A new ride starts counting anew.
        if minutes < self.watch.remind {
            self.watch = Watch::default();
        }
        let every = [0, 15, 20, 30][self.opt(Opt::Remind) as usize & 3];
        if every > 0 && minutes / every > self.watch.remind / every {
            self.watch.remind = minutes;
            let t = say!("{} on the road", span(self.ride.moving_ms));
            self.tell(Icon::Bottle, "Time to refuel", t, Sound::Note, now)
        }
    }
    /// A ride that nobody has started is not kept. Whoever rides on for a while is asked, once.
    fn watch_start(&mut self, now: u32) {
        let paused = self.ride.stage == Stage::Paused;
        let forgotten = self.ride.stage != Stage::Going && self.own_ride() && !self.previewing() && self.fix.speed_mps > RIDING_MPS;
        if !forgotten {
            self.watch.moving = None;
        } else if passed(now, *self.watch.moving.get_or_insert(now)) > if paused { FORGOTTEN_MS / 3 } else { FORGOTTEN_MS } && !self.watch.asked && self.alert.is_none() {
            self.watch.asked = true;
            let (title, line, ask) = if paused { ("Resume?", "Still paused", Ask::GoOn) } else { ("Start ride?", "Not recording", Ask::StartRide) };
            self.tell(Icon::Play, title, line.into(), Sound::Note, now);
            if let Some(a) = self.alert.as_mut() {
                a.ask = Some(ask);
            }
        }
    }
    /// Behind a menu it waits, and is out of reach. A call or a message comes over everything but a keyboard.
    pub(crate) fn alert_shown(&self) -> bool {
        let free = self.pages.is_empty() && !self.control;
        self.update.is_none() && self.alert.as_ref().is_some_and(|a| free || a.phone.is_some() && !self.typing())
    }
    /// The page has a keyboard.
    pub(crate) fn typing(&self) -> bool {
        matches!(self.pages.last().map(|o| &o.page), Some(Page::Password(_) | Page::Name(_) | Page::RenameRoute(..) | Page::NamePlace(..) | Page::Enter(..) | Page::Find(_)))
    }
    /// For the simulated riders: what the unit says at the bottom of the screen, and whether a call can be answered there.
    pub fn says(&self) -> Option<(String, bool)> {
        let a = self.alert.as_ref().filter(|_| self.alert_shown())?;
        let words = [&a.title, &a.line].into_iter().chain(&a.lines).filter(|t| !t.is_empty());
        Some((words.map(String::as_str).collect::<Vec<_>>().join(" "), a.acts))
    }
    /// Where it is, while it is on the screen.
    pub(crate) fn strip(&self) -> Option<Box4> {
        self.alert.as_ref().filter(|_| self.alert_shown()).map(|a| a.at())
    }
    pub(crate) fn on_alert(&self, at: P) -> bool {
        self.strip().is_some_and(|s| inside(s, at))
    }
    /// A finger on what the unit has to say closes it, or answers it.
    pub(crate) fn touch_alert(&mut self, at: P, now: u32) {
        if self.call_touch(at, now) {
            return;
        }
        if let Some(a) = self.alert.take() {
            if a.phone.is_some() {
                self.phone_alert_closed();
            }
            if let Some(x) = a.ask.filter(|_| inside(ASK_YES, at)) {
                self.answer(x, now);
            }
        }
        self.dirty = true;
    }
    pub(crate) fn answer(&mut self, a: Ask, now: u32) {
        match a {
            // Started or gone on with some other way meanwhile, it must not be paused by this.
            Ask::StartRide | Ask::GoOn if self.ride.stage == Stage::Going => {}
            Ask::StartRide | Ask::GoOn => self.act(Action::Pause, now),
            Ask::TurnRoute => self.turn_route(),
            Ask::SkipStop => self.skip_stop(now),
            Ask::Saver => {
                self.set(Setting::Saver, true);
                self.save_soon();
            }
            Ask::Wifi | Ask::Web => {
                self.wifi_on();
                if a == Ask::Web {
                    self.set(Setting::WebPage, true);
                }
                self.watch.radio = true;
                self.save_soon();
            }
        }
    }

    /// The zoom of the buttons goes round: after the widest view comes the closest one, so that one button does for all.
    fn zoom_round(&mut self, closer: bool, now: u32) {
        let last = |s: &Self| (s.mpp, s.range, s.fewer);
        let before = last(self);
        self.zoom_by(closer, now);
        if last(self) == before {
            // At the end: from the other one on.
            if self.live_map().is_some() {
                self.set_scale(if closer { f32::MAX } else { 0.0 });
            } else if self.cells().find(Figure::RouteView).is_some() {
                self.range = if closer { 3 } else { 0 };
            } else {
                self.fewer = if closer { None } else { Some(1) };
            }
            self.dirty = true;
        }
    }
    /// One step closer or farther, as far as it goes: the map, the stretch of the route, or how many figures there are.
    pub(crate) fn zoom_by(&mut self, closer: bool, now: u32) {
        if self.live_map().is_some() {
            self.zoom_step(closer, now);
        } else if self.cells().find(Figure::RouteView).is_some() {
            self.range = if closer { self.range.saturating_sub(1) } else { (self.range + 1).min(3) };
            self.dirty = true;
        } else {
            self.step_cells(closer);
        }
    }

    /// The foot and the top of a climb each begin a lap, if the rider wants that.
    pub(crate) fn lap_at_climb(&mut self, now: u32) {
        if self.opt(Opt::AutoLap) == 4 && !self.previewing() && self.ride.stage == Stage::Going {
            if let Some(l) = self.ride.end_lap() {
                self.show_lap(l, now);
            }
        }
    }

    /// Several times a second, whether riding or not.
    pub(crate) fn step_by_itself(&mut self, now: u32) {
        let was = self.brightness_now();
        self.eye.step(now);
        // The bar in the control centre follows it.
        self.dirty |= self.control && self.brightness_now() != was;
        self.reckon(now);
        self.step_curtain(now);
        self.step_consent(now);
        let lasts = |a: &Alert| match a.phone {
            Some(_) if a.rings() => u32::MAX,
            Some(_) => MESSAGE_MS,
            None if a.ask.is_some() => ASK_MS,
            None => ALERT_MS,
        };
        if self.alert.as_ref().is_some_and(|a| passed(now, a.since) > lasts(a)) {
            self.alert = None;
            self.dirty = true;
        }
        self.step_phone(now);
        // The last speed says nothing once the receiver is silent, as it is in a garage.
        let fresh = self.fix_at.is_some_and(|t| passed(now, t) < 10_000);
        let faster = |mps: f32| fresh && self.pos.is_some() && self.fix.speed_mps > mps;
        // On a trainer only the sensors know.
        let body = self.sensors.body(now);
        let pedals = body.cadence.is_some_and(|c| c > 0) || body.watts.is_some_and(|w| w > 0) || self.sensors.speed(now).is_some_and(|v| v > 0.6);
        // Whoever pushes the bike is slower than that.
        if pedals || faster(0.6) {
            self.still = Some(now);
        }
        if faster(1.5) || pedals || self.in_demo() || self.web_page_on() || self.progress.is_some() || self.charge.is_some() || self.battery.is_some_and(|b| b.1) {
            self.stood = Some(now);
        }
        let still = (*self.still.get_or_insert(now)).max(self.stood.unwrap_or(0));
        self.resting = passed(now, still) > REST_MS && self.alert.is_none() && self.message.is_none();
        // Dark colours after sunset.
        if self.opt(Opt::Colours) == 2 {
            if let Some(d) = self.dark_outside().filter(|d| *d != self.settings.on(Setting::Night)) {
                self.settings.set(Setting::Night, d);
                self.dirty = true;
            }
        }
        // Switching off.
        let after = [0, 1_800_000, 3_600_000][self.opt(Opt::Sleep) as usize % 3];
        let stood = passed(now, *self.stood.get_or_insert(now));
        if after > 0 && stood > after {
            self.stood = None;
            self.switch_off(now);
        } else if after > 0 && stood > after - 20_000 && self.message.is_none() {
            self.say("Tap to keep the unit on", now);
        }
    }

    /// Fingers do nothing but show how to unlock it.
    pub fn glass_locked(&self) -> bool {
        self.locked
    }

    /// What the light sensor asks for, in percent.
    pub fn on_light(&mut self, percent: u8, now: u32) {
        self.eye.see(percent, now);
    }
    /// The brightness that the light sensor sees to, in percent, if it does.
    fn by_itself(&self) -> Option<f32> {
        self.eye.level().filter(|_| self.settings.on(Setting::AutoLight))
    }
    /// How bright the screen is now, in percent, whoever sees to it.
    pub(crate) fn brightness_now(&self) -> u8 {
        self.by_itself().map_or(self.brightness, |l| (l + 0.5) as u8).clamp(crate::control::DARKEST, 100)
    }
    /// The backlight to use, in thousandths. It may jump; the display glides there.
    pub fn backlight(&self) -> u16 {
        if self.dark() {
            return 0;
        }
        let level = self.by_itself().map_or(self.brightness as u16 * 10, |l| (l * 10.0) as u16);
        // The light takes more than all the rest. During a break a third of it is enough to find the unit and to read the time;
        // it never goes out, and never below what can be read at night.
        if self.resting { level.min((level / 3).max(REST_LEAST)) } else { level }
    }
}
