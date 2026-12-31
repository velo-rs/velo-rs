//! The control centre: what one needs while riding, and nothing else; what is done while standing is in the menu. It is pulled
//! up from the bottom of the screen. So the upper part of the page stays in view, no hand covers it, and the ride goes on.
//! Four buttons in a row, each with its name under the sign, and the brightness, which needs none. Pulled up once more, it fills
//! the screen and has what is needed less often; only the bar with the time stays. The main button alone is red, and a red line
//! at the bottom of a button says that it is on.
//! All of it works by touch and by the buttons, and it goes away by itself.
use crate::dev::Setting;
use crate::faces::Box4;
use crate::home::ground;
use crate::icons::{self, Icon, Size};
use crate::lang::{sense, tr};
use crate::pages::Page;
use crate::raster::{mix, Canvas, P};
use crate::ride::Stage;
use crate::setup::Action;
use crate::theme::Theme;
use crate::ui::{App, STATUS_H};
use crate::units::passed;

/// Where it begins. Above it is the page that one rides with.
pub(crate) const TOP: i32 = 186;
/// The row of buttons: from where, and how high.
const ROW: (i32, i32) = (200, 64);
/// Four columns, from where to where. A wide button takes two of them.
const COLUMNS: [(i32, i32); 4] = [(8, 60), (65, 117), (122, 174), (180, 232)];
/// In a button: the middle of the sign, and the top of its name.
const SIGN: i32 = 24;
const NAME: i32 = 43;
/// The bar of the brightness, and where a finger is on it rather than on the row above.
const BAR: (i32, i32) = (272, 38);
const BELOW: i32 = 268;
/// The brightness: from where to where. Before it is the sun, a button of its own.
const TRACK: (i32, i32) = (56, 228);
const SUN_W: i32 = 52;
/// On the full screen, two more rows begin here, and from here on a finger is on them. The first one there is wide.
const MORE: [(i32, i32); 2] = [(162, 156), (234, 230)];
/// How many there are before those rows.
const FIRST: usize = 6;
/// How thick the line is under what is on.
const LINE: i32 = 4;
pub const DARKEST: u8 = 5;
/// Forgotten for so long, it gives the screen back.
const FORGOTTEN_MS: u32 = 20_000;
/// So far a finger moves it from one size to the next: gone, a part of the screen, all of it.
const AWAY: f32 = 34.0;

/// What can be tapped.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Item {
    /// Starts the ride, pauses it, or lets it go on.
    Main,
    Lap,
    /// In the place of the lap once the ride is paused, so that nobody ends it by mistake on the road.
    Finish,
    Dark,
    /// Do not disturb. Without an iPhone, the way to pair one.
    Quiet,
    Brightness,
    /// The brightness by itself.
    Auto,
    // On the full screen: the map,
    Browse,
    WholeRoute,
    // and what else there is.
    Sound,
    Music,
    /// Remembers this place.
    Mark,
    /// All else for the ride, the map and the page.
    Tools,
    /// The home screen, with everything else.
    Menu,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Hit {
    Item(usize),
    /// On the bar, at this brightness.
    Brightness(u8),
    /// On the page behind it.
    Away,
}

/// Brightness for a finger at `x` on the bar.
pub fn level(x: f32) -> u8 {
    let (from, to) = (TRACK.0 as f32, TRACK.1 as f32);
    let t = ((x - from) / (to - from)).clamp(0.0, 1.0);
    DARKEST + (t * (100 - DARKEST) as f32) as u8
}

impl<'a> App<'a> {
    pub(crate) fn open_control(&mut self, now: u32) {
        // With a button, what comes first is marked at once.
        (self.control, self.control_full, self.tile, self.control_at) = (true, false, self.by_button.then_some(0), now);
        // What it asks can be done right here.
        if self.alert.as_ref().is_some_and(|a| matches!(a.ask, Some(crate::ui::Ask::StartRide | crate::ui::Ask::GoOn))) {
            self.alert = None;
        }
        self.dirty = true;
    }
    pub(crate) fn step_control(&mut self, now: u32) {
        if self.control && self.gesture.is_none() && passed(now, self.control_at) > FORGOTTEN_MS {
            self.close_control();
        }
    }

    /// What there is, from left to right and then down, as the buttons go through it.
    pub(crate) fn items(&self) -> [Item; 13] {
        let second = if self.ride.stage == Stage::Paused { Item::Finish } else { Item::Lap };
        [
            Item::Main, second, Item::Dark, Item::Quiet, Item::Brightness, Item::Auto,
            Item::Browse, Item::WholeRoute, Item::Sound, Item::Music, Item::Mark, Item::Tools, Item::Menu,
        ]
    }
    /// Where it begins now.
    fn control_top(&self) -> i32 {
        if self.control_full { STATUS_H } else { TOP }
    }
    /// Marks one for the buttons. Past the last one of the small one it fills the screen, and stays so whatever is marked next.
    pub(crate) fn mark_item(&mut self, i: usize) {
        self.control_full |= i >= FIRST;
        (self.tile, self.dirty) = (Some(i), true);
    }
    /// The button that has opened it pulls it up as a finger does, marks what is new there, and closes it at last.
    pub(crate) fn pull_control(&mut self) {
        if self.control_full { self.close_control() } else { self.mark_item(FIRST) }
    }
    /// Where a finger finds the i-th of them. Between two there is no gap.
    fn area(&self, i: usize) -> Box4 {
        let (top, bar) = (self.control_top(), BELOW + self.control_top() - TOP);
        let end = if self.control_full { MORE[0].1 } else { 320 };
        match i {
            0..=3 => (i as i32 * 60, top, 60, bar - top),
            4 => (SUN_W, bar, 240 - SUN_W, end - bar),
            5 => (0, bar, SUN_W, end - bar),
            // Below the screen until it is pulled up.
            _ if !self.control_full => (0, 320, 0, 0),
            6 => (0, end, 120, MORE[1].1 - end),
            7 | 8 => ((i as i32 - 5) * 60, end, 60, MORE[1].1 - end),
            _ => ((i as i32 - 9) * 60, MORE[1].1, 60, 320 - MORE[1].1),
        }
    }
    /// Where the i-th of them is drawn, if it is a button and there now.
    fn button(&self, i: usize) -> Option<Box4> {
        let (from, to, y) = match i {
            0..=3 => (i, i, ROW.0 + self.control_top() - TOP),
            6 if self.control_full => (0, 1, MORE[0].0),
            7 | 8 if self.control_full => (i - 5, i - 5, MORE[0].0),
            9.. if self.control_full => (i - 9, i - 9, MORE[1].0),
            _ => return None,
        };
        let (x, end) = (COLUMNS.get(from)?.0, COLUMNS.get(to)?.1);
        Some((x, y, end - x, ROW.1))
    }
    pub(crate) fn hit_control(&self, p: P) -> Hit {
        let (x, y) = (p.x as i32, p.y as i32);
        let on = |b: Box4| (b.0..b.0 + b.2).contains(&x) && (b.1..b.1 + b.3).contains(&y);
        match (0..self.items().len()).find(|i| on(self.area(*i))) {
            Some(4) => Hit::Brightness(level(p.x)),
            Some(i) => Hit::Item(i),
            None => Hit::Away,
        }
    }

    /// A finger that has gone `dy` since it came down: up fills the screen, down goes back to a part of it and then away. Says
    /// whether it has.
    pub(crate) fn drag_control(&mut self, dy: f32) -> bool {
        if dy > AWAY && !self.control_full {
            self.close_control();
        } else if dy.abs() > AWAY {
            (self.control_full, self.dirty) = (dy < 0.0, true);
        }
        dy.abs() > AWAY
    }
    pub(crate) fn tap_control(&mut self, at: P, now: u32) {
        self.control_at = now;
        self.tile = None;
        match self.hit_control(at) {
            Hit::Away => self.close_control(),
            Hit::Item(i) => self.tap_item(i, now),
            Hit::Brightness(_) => self.slide(at),
        }
        self.dirty = true;
    }
    pub(crate) fn tap_item(&mut self, i: usize, now: u32) {
        let Some(item) = self.items().get(i).copied() else { return };
        // Switches stay in view, and so does a pause: finishing is what may come next. The rest needs the screen.
        let stays = match item {
            Item::Brightness | Item::Dark | Item::Auto | Item::Sound => true,
            Item::Quiet => self.has_phone(),
            Item::Main => self.ride.stage == Stage::Going,
            Item::Lap | Item::WholeRoute | Item::Mark => !self.possible(item),
            Item::Finish | Item::Browse | Item::Music | Item::Tools | Item::Menu => false,
        };
        if !stays {
            self.close_control();
        }
        self.dirty = true;
        match item {
            Item::Main => {
                self.act(Action::Pause, now);
                // With the buttons, the next press finishes the ride. Whoever goes on later finds the first one marked again.
                if stays && self.tile.is_some() {
                    self.tile = Some(1);
                }
            }
            Item::Finish if self.own_ride() => self.open_page(Page::EndRide),
            Item::Finish => self.act(Action::Finish, now),
            Item::Lap | Item::WholeRoute | Item::Mark if stays => {}
            Item::Lap => self.act(Action::Lap, now),
            Item::Dark => self.act(Action::Night, now),
            Item::Quiet if self.has_phone() => self.toggle(Setting::Quiet),
            // Nothing to keep quiet yet: there an iPhone is paired.
            Item::Quiet => self.open_page(Page::Phone),
            Item::Auto => self.toggle(Setting::AutoLight),
            Item::Sound => self.toggle(Setting::Sound),
            Item::Music if self.has_phone() => self.act(Action::Music, now),
            Item::Music => self.open_page(Page::Phone),
            Item::Browse => self.open_page(Page::Browse),
            Item::WholeRoute => self.act(Action::WholeRoute, now),
            Item::Mark => self.act(Action::Mark, now),
            Item::Tools => self.open_page(Page::Tools),
            Item::Menu => self.act(Action::Menu, now),
            Item::Brightness => {
                let now = self.brightness_now();
                self.settings.set(Setting::AutoLight, false);
                self.brightness = if now >= 100 { DARKEST } else { (now / 10 + 1) * 10 };
            }
        }
    }
    fn possible(&self, item: Item) -> bool {
        match item {
            Item::Lap => self.ride.stage == Stage::Going && self.ride.lap().metres >= 10.0,
            Item::WholeRoute => self.followed().is_some(),
            Item::Mark => self.pos.is_some(),
            _ => true,
        }
    }

    /// Its sign, and for a switch whether it is on.
    fn describe(&self, item: Item) -> (Icon, Option<bool>) {
        let on = |s| Some(self.settings.on(s));
        match item {
            Item::Main => (self.record_icon(), None),
            Item::Lap => (Icon::Lap, None),
            Item::Finish => (Icon::Stop, None),
            Item::Dark => (Icon::Moon, on(Setting::Night)),
            Item::Quiet => (Icon::Quiet, Some(self.has_phone() && self.settings.on(Setting::Quiet))),
            Item::Brightness => (Icon::Sun, None),
            Item::Auto => (if self.settings.on(Setting::AutoLight) { Icon::SunAuto } else { Icon::Sun }, on(Setting::AutoLight)),
            Item::Sound => (if self.settings.on(Setting::Sound) { Icon::Sound } else { Icon::Mute }, on(Setting::Sound)),
            Item::Music => (Icon::Music, None),
            Item::Browse => (Icon::Map, None),
            Item::WholeRoute => (Icon::Route, None),
            Item::Mark => (Icon::Pin, None),
            Item::Tools => (Icon::Tools, None),
            Item::Menu => (Icon::Menu, None),
        }
    }
    /// What is written on its button. Some names are too long for one.
    fn label(&self, item: Item) -> &'static str {
        match item {
            Item::Quiet => tr("DND"),
            Item::Mark => sense("Mark", "button"),
            Item::WholeRoute => sense("Route", "button"),
            // Some have a shorter name here than elsewhere.
            _ => sense(self.name_of(item), "button"),
        }
    }
    /// What the manual calls it.
    pub(crate) fn name_of(&self, item: Item) -> &'static str {
        match item {
            Item::Main => self.record_label(),
            Item::Lap => "New lap",
            Item::Finish => "Finish",
            Item::Dark => "Dark",
            Item::Quiet => "Do not disturb",
            Item::Brightness => "Brightness",
            Item::Auto => "Auto-brightness",
            Item::Sound => "Sound",
            Item::Music => "Music",
            Item::Browse => "Browse map",
            Item::WholeRoute => "Whole route",
            Item::Mark => "Mark location",
            Item::Tools => "Tools",
            Item::Menu => "Menu",
        }
    }
    /// Where this one is on the screen; for the tests.
    pub(crate) fn middle_of(&self, item: Item) -> Option<(i32, i32)> {
        let (x, y, w, h) = self.area(self.items().iter().position(|x| *x == item)?);
        (h > 0).then_some((x + w / 2, y + h / 2))
    }
    /// Where to tap for what has this name; for the tests.
    pub fn place_in_control(&self, name: &str) -> Option<(i32, i32)> {
        self.middle_of(self.items().into_iter().find(|i| self.name_of(*i) == name).filter(|_| self.control)?)
    }

    #[inline(never)]
    pub(crate) fn draw_control(&self, c: &mut Canvas, over: &Theme) {
        let th = &over.paper();
        let top = self.control_top();
        c.rect(0, top, 240, 320 - top, th.page);
        c.rect(0, top, 240, 2, th.panel_text);
        // It can be pushed down, or pulled up.
        c.rect(102, top + 6, 36, 4, th.gap);
        for (i, item) in self.items().into_iter().enumerate() {
            let Some(at) = self.button(i) else { continue };
            let (icon, on) = self.describe(item);
            let (paint, ink) = match item {
                Item::Main => (th.accent, th.panel),
                _ if !self.possible(item) => (th.tile(), th.panel_dim),
                _ => (th.tile(), th.panel_text),
            };
            let (x, y, w, h) = at;
            ground(c, th, at, paint, self.tile == Some(i));
            // All signs in one line and all names in another, whether or not there is a line below them.
            icons::draw(c, icon, Size::Large, x + w / 2, y + SIGN, ink);
            self.fonts.small.draw_centred(c, x + w / 2, y + NAME, self.label(item), ink);
            if on == Some(true) {
                c.rect(x, y + h - LINE, w, LINE, th.accent);
            }
        }
        self.draw_brightness(c, th);
    }
    /// The brightness: a bar that is filled as far as the screen is bright now, whoever sees to it. The sun before it is red and has an A while the light
    /// sensor sees to it: a line as under the buttons would look like a part of the bar.
    fn draw_brightness(&self, c: &mut Canvas, th: &Theme) {
        let (y, h) = (BAR.0 + self.control_top() - TOP, BAR.1);
        let filled = mix(th.tile(), th.panel_text, 7);
        ground(c, th, (8, y, 224, h), th.tile(), self.tile == Some(4));
        let (from, to) = TRACK;
        let at = from + (to - from) * (self.brightness_now() - DARKEST) as i32 / (100 - DARKEST) as i32;
        // Over the whole height, and at its brightest over the whole width.
        c.rect(8, y, at - 8, h, filled);
        c.rect(at, y, 4, h, th.panel_text);
        if self.tile == Some(5) {
            ground(c, th, (8, y, SUN_W - 8, h), filled, true);
        }
        let (icon, on) = self.describe(Item::Auto);
        icons::draw(c, icon, Size::Normal, 30, y + h / 2, if on == Some(true) { th.accent } else { th.panel_text });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tap(a: &mut App, item: Item, now: u32) {
        let (x, y) = a.middle_of(item).unwrap();
        a.on_touch(&[(x, y)], now);
        a.on_touch(&[], now + 60);
    }
    fn swipe(a: &mut App, x: i32, from: i32, to: i32, now: u32) {
        (0..=8).for_each(|i| a.on_touch(&[(x, from + (to - from) * i / 8)], now + i as u32 * 10));
        a.on_touch(&[], now + 100);
    }

    #[test]
    fn everything_can_be_hit_and_nothing_overlaps() {
        let mut app = App::new(alloc::vec![], None);
        for (stage, full) in [Stage::Waiting, Stage::Going, Stage::Paused].into_iter().flat_map(|s| [(s, false), (s, true)]) {
            (app.ride.stage, app.control_full) = (stage, full);
            let shown = if full { app.items().len() } else { FIRST };
            assert!(app.items()[shown..].iter().all(|i| app.middle_of(*i).is_none()));
            for (i, item) in app.items().into_iter().enumerate().take(shown) {
                let a = app.area(i);
                // For a glove: the buttons are 11 by 13 mm at least.
                assert!(a.2 >= 52 && a.3 >= if matches!(i, 4 | 5) { 50 } else { 74 }, "{a:?}");
                assert!(a.0 >= 0 && a.0 + a.2 <= 240 && a.1 >= app.control_top() && a.1 + a.3 <= 320);
                for b in (0..i).map(|i| app.area(i)) {
                    assert!(a.0 >= b.0 + b.2 || b.0 >= a.0 + a.2 || a.1 >= b.1 + b.3 || b.1 >= a.1 + a.3, "{a:?} {b:?}");
                }
                let (x, y) = app.middle_of(item).unwrap();
                match app.hit_control(P::new(x as f32, y as f32)) {
                    Hit::Brightness(l) => assert!(item == Item::Brightness && (45..=60).contains(&l), "{l}"),
                    hit => assert_eq!(hit, Hit::Item(i)),
                }
            }
        }
        app.control_full = false;
        assert_eq!(app.hit_control(P::new(53.0, 290.0)), Hit::Brightness(DARKEST));
        assert_eq!(app.hit_control(P::new(239.0, 290.0)), Hit::Brightness(100));
        assert_eq!(app.hit_control(P::new(100.0, TOP as f32 - 1.0)), Hit::Away);
    }

    /// Up from the bottom edge, from whatever is there; down again, or a tap on the page behind it.
    #[test]
    fn it_comes_from_below_and_goes_there() {
        let mut a = App::new(alloc::vec![], None);
        for page in 0..a.setup.profile().pages.len() {
            a.go_to(page);
            let now = 10_000 * (page as u32 + 1);
            swipe(&mut a, 120, 315, 200, now);
            assert!(a.control && a.look.is_none(), "page {page}");
            swipe(&mut a, 90, 230, 300, now + 1000);
            assert!(!a.control);
            // Not from above any more.
            swipe(&mut a, 120, 5, 150, now + 2000);
            assert!(!a.control);
            a.look = None;
            a.open_control(now + 3000);
            a.on_touch(&[(120, 100)], now + 3100);
            a.on_touch(&[], now + 3150);
            assert!(!a.control && a.pages.is_empty() && a.look.is_none(), "the tap does nothing else");
        }
        // Down from the bar, too, and that leaves the brightness alone.
        a.open_control(90_000);
        let light = (a.brightness, a.settings.on(Setting::AutoLight));
        swipe(&mut a, 120, 280, 318, 91_000);
        assert!(!a.control && light == (a.brightness, a.settings.on(Setting::AutoLight)));
        // In a list the same movement scrolls.
        a.open_page(Page::Settings);
        swipe(&mut a, 120, 315, 200, 92_000);
        assert!(!a.control && a.pages.last().unwrap().scroll > 0.0);
    }

    #[test]
    fn every_name_fits_its_button() {
        let mut app = App::new(alloc::vec![], None);
        app.control_full = true;
        let mut bad = alloc::collections::BTreeSet::new();
        for language in 0..crate::lang::LANGUAGES.len() as u8 {
            app.set_opt(crate::setup::Opt::Language, language);
            for stage in [Stage::Waiting, Stage::Going, Stage::Paused] {
                app.ride.stage = stage;
                let mut named = 0;
                for (i, item) in app.items().into_iter().enumerate() {
                    let Some((x, y, w, h)) = app.button(i) else { continue };
                    let name = app.label(item);
                    assert!(Size::Large.has(app.describe(item).0), "{name}");
                    if name.is_empty() || app.fonts.small.width(name) > w - 4 {
                        bad.insert(alloc::format!("{}: {name}, {} of {}", crate::lang::code(), app.fonts.small.width(name), w - 4));
                    }
                    assert!(NAME + app.fonts.small.height <= h - LINE + 2);
                    // The finger finds it where it is drawn.
                    let a = app.area(i);
                    assert!(a.0 <= x && a.1 <= y && x + w <= a.0 + a.2 && y + h <= a.1 + a.3, "{name}");
                    named += 1;
                }
                assert_eq!(named, app.items().len() - 2, "all but the brightness and its sun");
            }
        }
        assert!(bad.is_empty(), "{bad:#?}");
    }

    /// Pulled up again it fills the screen, and goes down in the same two steps.
    #[test]
    fn a_second_pull_fills_the_screen() {
        let mut a = App::new(alloc::vec![], None);
        for from in [315, 230] {
            swipe(&mut a, 120, 315, 200, 1000);
            assert!(a.control && !a.control_full, "one pull is one step");
            swipe(&mut a, 120, from, from - 100, 2000);
            assert!(a.control && a.control_full);
            swipe(&mut a, 120, 200, 100, 3000);
            assert!(a.control && a.control_full, "there is no more");
            swipe(&mut a, 120, 100, 200, 4000);
            assert!(a.control && !a.control_full);
            swipe(&mut a, 120, 220, 300, 5000);
            assert!(!a.control);
        }
        // The next time it begins small again.
        a.open_control(6000);
        swipe(&mut a, 120, 220, 120, 7000);
        a.close_control();
        a.open_control(8000);
        assert!(!a.control_full);
    }

    /// The button that opens it does the same, and so does going past the last thing of the small one.
    #[test]
    fn the_buttons_fill_the_screen_too() {
        use crate::nrf::{Button::*, Press};
        let mut a = App::new(alloc::vec![], None);
        let mut now = 1000;
        let mut press = |a: &mut App, b, how| {
            now += 1000;
            a.on_button(b, how, now);
            a.on_button(b, Press::Released, now + 50);
            (a.control, a.control_full, a.tile)
        };
        assert_eq!(press(&mut a, Power, Press::Click), (true, false, Some(0)));
        assert_eq!(press(&mut a, Power, Press::Click), (true, true, Some(FIRST)));
        assert!(!press(&mut a, Power, Press::Click).0);
        // To the left button there is no end between them.
        press(&mut a, Power, Press::Click);
        for i in 1..FIRST {
            assert_eq!(press(&mut a, Left, Press::Click), (true, false, Some(i)));
        }
        for i in FIRST..a.items().len() {
            assert_eq!(press(&mut a, Left, Press::Click), (true, true, Some(i)));
        }
        // Once it fills the screen it stays so, all the way round and back.
        for i in 0..a.items().len() {
            assert_eq!(press(&mut a, Left, Press::Click), (true, true, Some(i)));
        }
        for i in (0..a.items().len() - 1).rev() {
            assert_eq!(press(&mut a, Left, Press::Held), (true, true, Some(i)));
        }
        assert_eq!(press(&mut a, Left, Press::Held), (true, true, Some(a.items().len() - 1)));
        // The power button closes it, and the next time it is small again.
        assert!(!press(&mut a, Power, Press::Click).0);
        assert_eq!(press(&mut a, Power, Press::Click), (true, false, Some(0)));
        // Holding the right button locks and unlocks the touchscreen, and nothing else.
        for locked in [true, false] {
            assert_eq!(press(&mut a, Right, Press::Held), (true, false, Some(0)));
            assert_eq!(a.locked, locked);
        }
        // Pulled up by a finger, it stays so while the buttons go through its upper part.
        a.open_control(100_000);
        a.tile = None;
        a.drag_control(-50.0);
        a.on_button(Left, Press::Click, 101_000);
        a.on_button(Left, Press::Click, 102_000);
        assert!(a.control_full && a.tile == Some(1));
    }

    /// What lies at the bottom edge of a page works as it does elsewhere.
    #[test]
    fn the_bottom_edge_is_still_a_part_of_the_page() {
        let mut a = App::new(alloc::vec![], None);
        a.go_to(0);
        let at = a.at;
        (0..=8).for_each(|i| a.on_touch(&[(200 - i * 18, 310)], 1000 + i as u32 * 10));
        a.on_touch(&[], 1100);
        assert!(a.at != at && !a.control);
        a.go_to(at);
        a.on_touch(&[(60, 305)], 5000);
        a.on_touch(&[(60, 305)], 6000);
        a.on_touch(&[], 6100);
        assert!(matches!(a.pages.last().unwrap().page, Page::PickFigure(..) | Page::Place(_)));
    }

    #[test]
    fn the_sun_leaves_the_brightness_to_the_unit_and_the_bar_takes_it_back() {
        let mut a = App::new(alloc::vec![], None);
        a.settings.set(Setting::AutoLight, false);
        a.open_control(1000);
        tap(&mut a, Item::Auto, 1100);
        assert!(a.control && a.settings.on(Setting::AutoLight));
        tap(&mut a, Item::Brightness, 1300);
        assert!(a.control && !a.settings.on(Setting::AutoLight));
    }

    /// While the light sensor sees to the brightness, the bar shows what it has chosen, and whatever one does goes on from there.
    #[test]
    fn the_bar_follows_the_light_sensor() {
        let mut a = App::new(alloc::vec![], None);
        a.settings.set(Setting::AutoLight, true);
        a.brightness = 90;
        assert_eq!(a.brightness_now(), 90, "the sensor has said nothing yet");
        a.on_light(30, 1000);
        a.open_control(1000);
        assert_eq!((a.brightness_now(), a.backlight() / 10), (30, 30));
        // Out into the sun: the picture is drawn anew as the light grows.
        let (mut drawn, mut last) = (0, 30);
        for t in 0..200 {
            let now = 1100 + t * 100;
            a.on_light(100, now);
            a.dirty = false;
            a.step_by_itself(now);
            assert_eq!(a.dirty, a.brightness_now() != last, "{t}");
            drawn += a.dirty as u32;
            last = a.brightness_now();
        }
        assert!(last >= 95 && drawn > 5 && a.brightness == 90);
        // Switched off, it stays as bright as it is.
        a.on_light(40, 30_000);
        (0..600).for_each(|t| a.step_by_itself(30_000 + t * 100));
        let light = a.brightness_now();
        assert!((38..=45).contains(&light), "{light}");
        a.toggle(Setting::AutoLight);
        assert_eq!((a.brightness, a.brightness_now()), (light, light));
        // The buttons go on from what is there.
        a.toggle(Setting::AutoLight);
        a.tap_item(4, 100_000);
        assert_eq!((a.brightness, a.settings.on(Setting::AutoLight)), (50, false));
    }

    #[test]
    fn a_lap_is_one_tap_away_and_the_ride_goes_on() {
        let mut a = App::new(alloc::vec![], None);
        let lap = |a: &mut App, now| {
            a.open_control(now);
            tap(a, Item::Lap, now + 100);
        };
        // Neither before a ride nor in its first metres.
        lap(&mut a, 1000);
        assert!(a.control && a.ride.laps.is_empty());
        (a.ride.stage, a.ride.metres) = (Stage::Going, 9.0);
        lap(&mut a, 2000);
        assert!(a.control && a.ride.laps.is_empty());
        a.ride.metres = 500.0;
        lap(&mut a, 3000);
        assert!(!a.control && a.ride.stage == Stage::Going);
        assert_eq!(a.ride.laps.len(), 1);
    }

    #[test]
    fn it_goes_away_when_it_is_forgotten() {
        let mut a = App::new(alloc::vec![], None);
        a.by_button = false;
        a.open_control(1000);
        a.step_control(20_900);
        assert!(a.control);
        // A finger or a button begins the time anew.
        a.on_touch(&[(100, 230)], 20_950);
        a.step_control(60_000);
        assert!(a.control, "never under a finger");
        a.on_touch(&[(150, 230)], 60_010);
        a.on_touch(&[], 60_020);
        a.on_button(crate::nrf::Button::Left, crate::nrf::Press::Click, 70_000);
        a.step_control(89_900);
        assert!(a.control && a.tile == Some(0));
        a.step_control(90_100);
        assert!(!a.control);
    }
}
