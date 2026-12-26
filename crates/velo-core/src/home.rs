//! The home screen. Drawing, touch and button focus all use the same seven targets.
use crate::faces::Box4;
use crate::font::Fonts;
use crate::icons::{self, Icon, Size};
use crate::pages::{button, go, Act, Mark, Page, Row};
use crate::raster::{mix, Canvas, P};
use crate::ride::Stage;
use crate::setup::Action;
use crate::theme::Theme;
use crate::ui::App;
use crate::units::{passed, span};
use alloc::{format, string::String, vec, vec::Vec};

/// The recording action is first so it is one button step away, even with touch locked.
const TARGETS: [Box4; 7] = [
    (123, 46, 109, 70), (8, 46, 109, 70),
    (8, 122, 224, 60),
    (8, 188, 109, 60), (123, 188, 109, 60),
    (8, 254, 109, 60), (123, 254, 109, 60),
];
const AWAY_MS: u32 = 3_000;

pub(crate) fn place(i: usize) -> Box4 {
    TARGETS[i]
}

impl<'a> App<'a> {
    pub(crate) fn record_label(&self) -> &'static str {
        match self.ride.stage {
            Stage::Waiting => "Start",
            Stage::Going => "Pause",
            Stage::Paused => "Resume",
        }
    }

    pub(crate) fn menu_rows(&self) -> Vec<Row> {
        let ride = if self.ride.stage == Stage::Waiting {
            go("Profile", self.setup.profile().name.clone(), Page::Profiles)
        } else {
            go("This ride", self.units().length(self.ride.metres), Page::Ride)
        };
        let route = if self.guide().is_some() {
            go("Navigation", self.to_go().map_or(String::new(), |m| self.units().distance(m)), Page::Route)
        } else {
            go("Where to?", String::new(), Page::WhereTo)
        };
        let map = match self.coming() {
            Some(p) => format!("{p}%"),
            None if self.pos.is_some_and(|p| !self.map.maps.covers(p)) => "No map".into(),
            None => String::new(),
        };
        let known = self.sensors.known.len();
        let sensors = if known == 0 { String::new() } else {
            let on = self.sensors.known.iter().filter(|s| self.sensors.connected(s.addr)).count();
            format!("{on}/{known}")
        };
        vec![
            button(self.record_label(), true, Act::Do(Action::Pause)),
            ride,
            route,
            go("Rides", String::new(), Page::Rides).with(Mark::Icon(Icon::Rides)),
            go("Maps", map, Page::Maps).with(Mark::Icon(Icon::Map)),
            go("Sensors", sensors, Page::Sensors).with(Mark::Icon(Icon::Sensors)),
            go("Settings", String::new(), Page::Settings).with(Mark::Icon(Icon::Settings)),
        ]
    }

    /// After switching on: this page, as soon as it is clear that no ride goes on. It goes away by itself once one rides.
    pub fn welcome(&mut self) {
        self.welcome = true;
    }
    pub(crate) fn greet(&mut self) {
        if self.pages.is_empty() && self.ride.metres == 0.0 {
            self.open_page(Page::Menu);
            self.greeting = Some(None);
        }
    }
    /// Whether it still is what came by itself; any touch or button makes it the rider's.
    pub(crate) fn step_greeting(&mut self, now: u32) {
        let Some(since) = &mut self.greeting else { return };
        if !matches!(self.pages.as_slice(), [o] if matches!(o.page, Page::Menu)) || self.control {
            self.greeting = None;
        } else if self.pos.is_none() || self.fix.speed_mps < 2.0 {
            *since = None;
        } else if passed(now, *since.get_or_insert(now)) > AWAY_MS {
            self.greeting = None;
            self.back(true);
        }
    }

    #[inline(never)]
    pub(crate) fn draw_home(&self, c: &mut Canvas, f: &Fonts, th: &Theme, rows: &[Row], selected: Option<usize>) {
        self.draw_readiness(c, th, 22, 193);
        for (i, r) in rows.iter().enumerate() {
            let (x, y, w, h) = place(i);
            let cy = y + h / 2;
            if selected == Some(i) {
                c.rect(x - 3, y - 3, w + 6, h + 6, th.panel_text);
                c.rect(x - 1, y - 1, w + 2, h + 2, th.panel);
            }
            let tile = mix(th.panel, th.panel_text, 3);
            let (bg, ink) = match i { 0 => (th.accent, th.panel), 1 => th.strong_tile(), _ => (tile, th.panel_text) };
            c.rect(x, y, w, h, bg);
            match i {
                0 => {
                    let icon = if self.ride.stage == Stage::Going { Icon::Pause } else { Icon::Play };
                    icons::draw(c, icon, Size::Normal, x + 21, y + 19, ink);
                    let t = if f.title.width(&r.label) <= w - 12 { &f.title } else { &f.text };
                    t.draw(c, x + 10.min((w - t.width(&r.label)) / 2), y + 48 - t.height / 2, &r.label, ink);
                }
                1 => {
                    let label = match self.ride.stage {
                        Stage::Waiting => "Profile".into(),
                        Stage::Going => span(self.ride.moving_ms),
                        Stage::Paused => "Paused".into(),
                    };
                    let icon = if self.ride.stage == Stage::Waiting { Icon::Rider } else { Icon::Time };
                    icons::draw(c, icon, Size::Normal, x + 21, y + 19, ink);
                    f.small.draw(c, x + 38, y + 12, &f.small.fit(&label, w - 42), ink);
                    let t = if f.title.width(&r.value) <= w - 20 { &f.title } else { &f.text };
                    t.draw(c, x + 10, y + 48 - t.height / 2, &t.fit(&r.value, w - 16), ink);
                }
                2 => {
                    let (name, more) = if let Some(name) = self.destination() {
                        let more = match (r.value.is_empty(), self.arrival()) {
                            (false, Some(t)) => format!("{} left   ETA {t}", r.value),
                            (false, None) => format!("{} left", r.value),
                            (true, _) => "Route details".into(),
                        };
                        (name, more)
                    } else {
                        (r.label.clone(), "Places and saved routes".into())
                    };
                    icons::draw(c, Icon::Navigate, Size::Normal, x + 23, cy, th.panel_text);
                    let t = if f.title.width(&name) <= w - 66 { &f.title } else { &f.text };
                    t.draw(c, x + 44, cy - 10 - t.height / 2, &t.fit(&name, w - 66), th.panel_text);
                    f.small.draw(c, x + 44, cy + 8, &f.small.fit(&more, w - 66), th.panel_dim);
                    let (a, b) = ((x + w - 16) as f32, cy as f32);
                    c.line(P::new(a, b - 5.0), P::new(a + 5.0, b), 2.0, th.panel_dim, 32);
                    c.line(P::new(a + 5.0, b), P::new(a, b + 5.0), 2.0, th.panel_dim, 32);
                }
                _ => {
                    let Mark::Icon(icon) = r.mark else { continue };
                    icons::draw(c, icon, Size::Normal, x + 21, y + 18, th.panel_text);
                    f.small.draw_right(c, x + w - 10, y + 10, &r.value, th.panel_dim);
                    f.text.draw(c, x + 10, y + 33, &r.label, th.panel_text);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn home_targets_fit_without_overlap() {
        let app = App::new(vec![], None);
        assert_eq!(app.rows(&Page::Menu).len(), TARGETS.len());
        for (i, a) in TARGETS.iter().enumerate() {
            assert!(a.0 >= 0 && a.0 + a.2 <= 240 && a.1 >= 44 && a.1 + a.3 <= 320 && a.2 >= 60 && a.3 >= 60, "{a:?}");
            for b in &TARGETS[..i] {
                assert!(a.0 >= b.0 + b.2 || b.0 >= a.0 + a.2 || a.1 >= b.1 + b.3 || b.1 >= a.1 + a.3, "{a:?} {b:?}");
            }
        }
    }

    #[test]
    fn the_recording_target_stays_put_and_routes_work_without_gps() {
        let mut a = App::new(vec![], None);
        a.open_page(Page::Menu);
        let start = a.place_of("Start").unwrap();
        assert!(a.place_of("Where to?").is_some());
        assert!(a.rows(&Page::WhereTo).iter().any(|r| matches!(r.act, Act::Open(Page::Routes))));
        for (stage, name) in [(Stage::Going, "Pause"), (Stage::Paused, "Resume")] {
            a.ride.stage = stage;
            assert_eq!(a.place_of(name), Some(start));
        }
    }
}
