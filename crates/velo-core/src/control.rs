//! The control centre: pulled down from the top of the screen, over whatever is there. The ride first, with its time
//! and what can be done with it: start, go on, finish and save. It is paused as long as this is open. Then Wi-Fi and the
//! sensors with how they are, four switches and the brightness. All of it works by touch and by the buttons, and it goes
//! away by itself once one rides.
use crate::dev::Setting;
use crate::faces::Box4;
use crate::icons::{self, Icon, Size};
use crate::net::Wifi;
use crate::pages::Page;
use crate::raster::{mix, Canvas, P};
use crate::ride::{Stage, RIDING_MPS};
use crate::setup::Action;
use crate::theme::Theme;
use crate::ui::App;
use crate::units::{passed, span};
use alloc::{format, string::String, vec::Vec};

pub const HEIGHT: i32 = 308;
const RIDE: Box4 = (8, 32, 224, 66);
/// One of the two buttons in the card of the ride: all of its height, and as wide as a thumb.
const ACTION_W: i32 = 65;
const SLIDER: Box4 = (8, 216, 174, 36);
pub const DARKEST: u8 = 5;
/// Forgotten for so long, it gives the screen back.
const FORGOTTEN_MS: u32 = 20_000;

/// What can be tapped.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Item {
    /// Something for the ride.
    Ride(Action),
    Tools,
    Wifi,
    Sensors,
    Dark,
    Sound,
    /// Do not disturb, for the iPhone.
    Quiet,
    Menu,
    /// The brightness by itself.
    Auto,
    Brightness,
    Summary,
}
/// What follows the ride's buttons.
const REST: [Item; 10] = [
    Item::Tools, Item::Wifi, Item::Sensors, Item::Dark, Item::Sound, Item::Quiet, Item::Menu, Item::Brightness, Item::Auto, Item::Summary,
];

/// Where the i-th of them is; the first `ride` belong to the ride.
pub fn place(i: usize, ride: usize) -> Box4 {
    let (x, y, w, h) = RIDE;
    if i < ride {
        return if ride == 1 { (x + 115, y, 109, h) } else { (x + w - (ACTION_W + 6) * (ride - i) as i32 + 6, y, ACTION_W, h) };
    }
    match i - ride {
        0 => (8, 258, 224, 40),
        n @ 1..=2 => (8 + (n - 1) as i32 * 115, 104, 109, 46),
        n @ 3..=6 => (8 + (n - 3) as i32 * 57, 156, 53, 54),
        7 => SLIDER,
        8 => (188, SLIDER.1, 44, SLIDER.3),
        _ => (x, y, place(0, ride).0 - x - 6, h),
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Hit {
    Item(usize),
    /// The card of the ride, beside its buttons.
    Ride,
    /// On the slider, at this brightness.
    Brightness(u8),
    Outside,
    Nothing,
}

pub fn hit(p: P, ride: usize) -> Hit {
    let (x, y) = (p.x as i32, p.y as i32);
    if y > HEIGHT {
        return Hit::Outside;
    }
    // Up to halfway to the next one.
    let near = |(bx, by, w, h): Box4| (bx - 3..bx + w + 3).contains(&x) && (by - 3..by + h + 3).contains(&y);
    if near(SLIDER) || (x < SLIDER.0 && (SLIDER.1..SLIDER.1 + SLIDER.3).contains(&y)) {
        return Hit::Brightness(level(p.x));
    }
    if let Some(i) = (0..ride + REST.len()).find(|&i| near(place(i, ride))) {
        return if i + 1 == ride + REST.len() { Hit::Ride } else { Hit::Item(i) };
    }
    Hit::Nothing
}

/// Brightness for a finger at `x` on the slider.
pub fn level(x: f32) -> u8 {
    let (from, to) = ((SLIDER.0 + 12) as f32, (SLIDER.0 + SLIDER.2 - 6) as f32);
    let t = ((x - from) / (to - from)).clamp(0.0, 1.0);
    DARKEST + (t * (100 - DARKEST) as f32) as u8
}

impl<'a> App<'a> {
    pub(crate) fn open_control(&mut self, now: u32) {
        (self.control, self.tile, self.control_at) = (true, None, now);
        self.hold_ride(now);
        self.dirty = true;
    }
    pub(crate) fn step_control(&mut self, now: u32) {
        // As long as the rider stands still, a ride that is paused for it may wait there.
        let waits = self.ride.aside.is_some() && self.fix.speed_mps < RIDING_MPS;
        if self.control && !waits && self.gesture.is_none() && passed(now, self.control_at) > FORGOTTEN_MS {
            self.close_control();
        }
        self.let_ride_go_on(now);
    }

    /// First what can be done with the ride now, then the rest.
    pub(crate) fn items(&self) -> Vec<Item> {
        let ride: &[Action] = match self.ride.stage {
            Stage::Waiting => &[Action::Pause],
            Stage::Going => &[Action::Pause, Action::Lap],
            Stage::Paused => &[Action::Pause, Action::Finish],
        };
        ride.iter().map(|a| Item::Ride(*a)).chain(REST).collect()
    }
    pub(crate) fn ride_items(&self) -> usize {
        if self.ride.stage == Stage::Waiting { 1 } else { 2 }
    }

    pub(crate) fn tap_control(&mut self, at: P, now: u32) {
        self.control_at = now;
        self.tile = None;
        match hit(at, self.ride_items()) {
            Hit::Outside => self.close_control(),
            Hit::Item(i) => self.tap_item(i, now),
            Hit::Ride => self.tap_item(self.ride_items() + REST.len() - 1, now),
            Hit::Brightness(_) => self.slide(at),
            Hit::Nothing => {}
        }
    }
    pub(crate) fn tap_item(&mut self, i: usize, now: u32) {
        let Some(item) = self.items().get(i).copied() else { return };
        // Switches stay in view, and so does a pause: finishing is what may come next. The rest needs the screen.
        let stays = match item {
            Item::Brightness | Item::Wifi | Item::Dark | Item::Sound | Item::Auto => true,
            Item::Ride(Action::Pause) => self.ride.stage == Stage::Going,
            Item::Quiet => self.has_phone(),
            _ => false,
        };
        if !stays {
            self.close_control();
        }
        self.dirty = true;
        match item {
            Item::Ride(Action::Finish) if self.own_ride() => self.open_page(Page::EndRide),
            Item::Ride(a) => self.act(a, now),
            Item::Wifi => self.act(Action::Wifi, now),
            Item::Dark => self.act(Action::Night, now),
            Item::Quiet if self.has_phone() => self.toggle(Setting::Quiet),
            // Nothing to keep quiet yet: there an iPhone is paired.
            Item::Quiet => self.open_page(Page::Phone),
            Item::Tools => self.open_page(Page::Tools),
            Item::Summary => self.open_page(if self.ride.stage == Stage::Waiting { Page::Profiles } else { Page::Ride }),
            Item::Brightness => {
                self.settings.set(Setting::AutoLight, false);
                self.brightness = if self.brightness >= 100 { DARKEST } else { (self.brightness / 10 + 1) * 10 };
            }
            Item::Menu => self.act(Action::Menu, now),
            Item::Sensors => self.open_page(Page::Sensors),
            Item::Sound => self.toggle(Setting::Sound),
            Item::Auto => self.toggle(Setting::AutoLight),
        }
    }

    /// What it is called, how it is, and whether it is lit.
    fn describe(&self, item: Item) -> (&'static str, String, bool) {
        let on = |s| self.settings.on(s);
        match item {
            Item::Ride(Action::Pause) => (self.record_label(), String::new(), false),
            Item::Ride(Action::Finish) => ("Finish", String::new(), false),
            Item::Ride(_) => ("Lap", String::new(), false),
            Item::Wifi => ("Wi-Fi", self.wifi_text(), self.wifi != Wifi::Off),
            Item::Sensors => {
                let all = self.sensors.known.len();
                let here = self.sensors.known.iter().filter(|s| self.sensors.connected(s.addr)).count();
                ("Sensors", if all == 0 { "Pair".into() } else { format!("{here} of {all}") }, here > 0)
            }
            Item::Dark => ("Dark", String::new(), on(Setting::Night)),
            Item::Sound => ("Sound", String::new(), on(Setting::Sound)),
            Item::Quiet => ("DND", String::new(), self.has_phone() && on(Setting::Quiet)),
            Item::Menu => ("Menu", String::new(), false),
            Item::Summary | Item::Brightness => ("", String::new(), false),
            Item::Tools => ("Ride tools", String::new(), false),
            Item::Auto => ("Auto", String::new(), on(Setting::AutoLight)),
        }
    }

    #[inline(never)]
    pub(crate) fn draw_control(&self, c: &mut Canvas, over: &Theme) {
        let (f, th) = (&self.fonts, &over.paper());
        let (lit, on_lit) = (th.accent, th.panel);

        c.clear(th.page);
        c.rect(102, HEIGHT, 36, 3, th.panel_dim);

        self.draw_readiness(c, th, 16, 228);
        let n = self.ride_items();
        let tile = mix(th.panel, th.panel_text, 3);
        self.draw_ride(c, th);
        for (i, item) in self.items().into_iter().enumerate() {
            let b = place(i, n);
            let (x, y, w, h) = b;
            let (name, more, is_on) = self.describe(item);
            let mid = x + w / 2;
            let chosen = self.tile == Some(i);
            if chosen {
                crate::arrange::frame(c, (x - 3, y - 3, w + 6, h + 6), 2, th.panel_text);
            }
            match item {
                Item::Summary | Item::Brightness => continue,
                Item::Tools => {
                    c.rect(x, y, w, h, tile);
                    f.text.draw_centred(c, mid, y + (h - f.text.height) / 2, name, th.panel_text);
                }
                Item::Ride(a) => {
                    let (bg, ink) = match a {
                        Action::Finish => th.strong_tile(),
                        Action::Lap => (tile, th.panel_text),
                        _ => (lit, on_lit),
                    };
                    c.rect(x, y, w, h, bg);
                    let icon = match a {
                        Action::Finish => Icon::Stop,
                        Action::Lap => Icon::Lap,
                        _ if self.ride.stage == Stage::Going => Icon::Pause,
                        _ => Icon::Play,
                    };
                    icons::draw(c, icon, Size::Normal, mid, y + 21, ink);
                    let t = if f.text.width(name) <= w - 2 { &f.text } else { &f.small };
                    t.draw_centred(c, mid, y + 47 - t.height / 2, name, ink);
                }
                Item::Wifi | Item::Sensors => {
                    c.rect(x, y, w, h, tile);
                    let ink = if is_on { lit } else { th.panel_text };
                    icons::draw(c, if item == Item::Wifi { Icon::Wifi } else { Icon::Sensors }, Size::Normal, x + 21, y + h / 2, ink);
                    f.small.draw(c, x + 41, y + 8, name, th.panel_text);
                    f.small.draw(c, x + 41, y + 23, &f.small.fit(&more, w - 45), th.panel_dim);
                }
                _ => {
                    let (bg, ink) = if is_on { th.strong_tile() } else { (tile, th.panel_text) };
                    c.rect(x, y, w, h, bg);
                    if is_on {
                        c.rect(x, y, w, 3, th.accent);
                    }
                    let icon = match item {
                        Item::Dark => Icon::Moon,
                        Item::Sound => if is_on { Icon::Sound } else { Icon::Mute },
                        Item::Quiet => Icon::Quiet,
                        Item::Menu => Icon::Menu,
                        _ => {
                            f.small.draw_centred(c, mid, y + (h - f.small.height) / 2, name, ink);
                            continue;
                        }
                    };
                    icons::draw(c, icon, Size::Normal, mid, y + 21, ink);
                    f.small.draw_centred(c, mid, y + h - 18, name, ink);
                }
            }
        }

        // The brightness: pale while the light sensor sees to it.
        let (x, y, w, h) = SLIDER;
        let level = self.brightness.max(DARKEST) - DARKEST;
        let filled = 34 + (w - 34) * level as i32 / (100 - DARKEST) as i32;
        let fill = if self.settings.on(Setting::AutoLight) { th.panel_dim } else { lit };
        c.rect(x, y, w, h, tile);
        c.rect(x, y, filled, h, fill);
        icons::draw(c, Icon::Sun, Size::Small, x + 18, y + h / 2, on_lit);
        if self.tile.and_then(|i| i.checked_sub(n)).and_then(|i| REST.get(i)) == Some(&Item::Brightness) {
            c.rect(x + w - 61, y, 61, h, th.panel_text);
            f.text.draw_centred(c, x + w - 30, y + (h - f.text.height) / 2, &format!("{}%", self.brightness), th.panel);
        }
    }

    /// Keep a clear space for the close or lock symbol on the home screen.
    pub(crate) fn draw_readiness(&self, c: &mut Canvas, th: &Theme, cy: i32, right: i32) {
        let f = &self.fonts;
        let clock = self.local_time().map_or_else(|| "--:--".into(), |t| self.units().clock(t));
        let d = &f.digits[1];
        d.draw(c, 10, cy - d.height / 2, &clock, th.panel_text);
        let gps = self.has_gps();
        let status = if !gps { "No GPS".into() } else if right > 200 { format!("GPS {}", self.fix.sats) } else { "GPS".into() };
        c.disc(76.0, cy as f32, 3.8, if gps { th.panel_text } else { th.accent });
        let y = cy - f.small.height / 2;
        f.small.draw(c, 85, y, &status, th.panel_text);
        if let Some((p, charging)) = self.battery {
            let t = format!("{p}%");
            f.small.draw_right(c, right, y, &t, if charging { th.positive } else if p <= 20 { th.card_accent } else { th.panel_text });
            battery(c, right - 4 - f.small.width(&t), cy, p, charging, th);
        }
    }

    fn draw_ride(&self, c: &mut Canvas, th: &Theme) {
        let (f, r) = (&self.fonts, &self.ride);
        let (x, y, _, h) = RIDE;
        let w = place(0, self.ride_items()).0 - x - 6;
        let (bg, ink) = th.strong_tile();
        c.rect(x, y, w, h, bg);
        let (big, small) = match r.stage {
            Stage::Waiting => (self.setup.profile().name.clone(), "Profile".into()),
            Stage::Going => (span(r.moving_ms), self.units().length(r.metres)),
            Stage::Paused => (span(r.moving_ms), "Paused".into()),
        };
        let t = if r.stage == Stage::Waiting {
            if f.title.width(&big) <= w - 10 { &f.title } else { &f.text }
        } else {
            f.digits.iter().take(3).rev().find(|t| t.width(&big) <= w - 8).unwrap_or(&f.digits[0])
        };
        t.draw_centred(c, x + w / 2, y + 23 - t.height / 2, &t.fit(&big, w - 8), ink);
        f.small.draw_centred(c, x + w / 2, y + 41, &f.small.fit(&small, w - 6), ink);
    }
}

fn battery(c: &mut Canvas, right: i32, y: i32, percent: u8, charging: bool, th: &Theme) {
    let x = right - 24;
    c.round_rect(x, y - 6, 21, 12, 3, th.panel_dim);
    c.rect(x + 2, y - 4, 17, 8, th.page);
    c.rect(x + 21, y - 2, 2, 5, th.panel_dim);
    let w = (17 * percent.min(100) as i32 + 99) / 100;
    c.rect(x + 2, y - 4, w, 8, if charging { th.positive } else if percent <= 20 { th.card_accent } else { th.panel_text });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn everything_can_be_hit_and_nothing_overlaps() {
        for ride in [1, 2] {
            let all: Vec<Box4> = (0..ride + REST.len()).map(|i| place(i, ride)).collect();
            for (i, a) in all.iter().enumerate() {
                assert!(a.0 >= 8 && a.0 + a.2 <= 232 && a.1 + a.3 <= HEIGHT - 10 && a.2 >= 44 && a.3 >= 36, "{a:?}");
                for b in &all[..i] {
                    assert!(a.0 >= b.0 + b.2 || b.0 >= a.0 + a.2 || a.1 >= b.1 + b.3 || b.1 >= a.1 + a.3, "{a:?} {b:?}");
                }
                let mid = P::new((a.0 + a.2 / 2) as f32, (a.1 + a.3 / 2) as f32);
                match i.checked_sub(ride).and_then(|j| REST.get(j)) {
                    Some(Item::Summary) => assert_eq!(hit(mid, ride), Hit::Ride),
                    Some(Item::Brightness) => assert!(matches!(hit(mid, ride), Hit::Brightness(40..=60))),
                    _ => assert_eq!(hit(mid, ride), Hit::Item(i)),
                }
            }
            assert_eq!(hit(P::new(40.0, 60.0), ride), Hit::Ride);
            assert_eq!(hit(P::new(0.0, 234.0), ride), Hit::Brightness(DARKEST));
            assert_eq!(hit(P::new(182.0, 234.0), ride), Hit::Brightness(100));
            assert_eq!(hit(P::new(100.0, 312.0), ride), Hit::Outside);
            assert_eq!(hit(P::new(100.0, 12.0), ride), Hit::Nothing);
        }
    }

    /// Every word has its room, whatever the ride and the radio are doing.
    #[test]
    fn no_word_is_cut() {
        let mut a = App::new(alloc::vec![], None);
        for stage in [Stage::Waiting, Stage::Going, Stage::Paused] {
            a.ride.stage = stage;
            for (i, item) in a.items().into_iter().enumerate() {
                let (name, more, _) = a.describe(item);
                let w = place(i, a.ride_items()).2;
                assert!(a.fonts.small.width(name) <= w - 6, "{name}");
                assert!(more.is_empty() || a.fonts.small.width(&more) <= w - 45, "{more}");
            }
        }
    }

    #[test]
    fn it_goes_away_when_it_is_forgotten() {
        let mut a = App::new(alloc::vec![], None);
        a.open_control(1000);
        a.step_control(20_900);
        assert!(a.control);
        // A finger or a button begins the time anew.
        a.on_touch(&[(100, 12)], 20_950);
        a.step_control(60_000);
        assert!(a.control, "never under a finger");
        a.on_touch(&[], 60_020);
        a.on_button(crate::nrf::Button::Left, crate::nrf::Press::Click, 70_000);
        a.step_control(89_900);
        assert!(a.control && a.tile == Some(0));
        a.step_control(90_100);
        assert!(!a.control);
    }
}
