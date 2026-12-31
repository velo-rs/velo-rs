//! The home screen. Drawing, touch and button focus all use the same targets: seven, and eight while the ride is paused, when
//! one can finish it here, too.
use crate::faces::Box4;
use crate::font::Fonts;
use crate::icons::{self, Icon};
use crate::lang::tr;
use crate::pages::{button, go, Act, Mark, Page, Row};
use crate::raster::{Canvas, Color, P};
use crate::ride::Stage;
use crate::setup::Action;
use crate::theme::Theme;
use crate::ui::App;
use crate::units::{passed, span};
use alloc::{format, string::String, vec, vec::Vec};

/// In the order in which the buttons go through them, which is also the order in which one reads. The recording action is
/// first, so it is one button step away, even with touch locked.
const TARGETS: [Box4; 7] = [
    (8, 46, 109, 70), (123, 46, 109, 70),
    (8, 122, 224, 60),
    (8, 188, 109, 60), (123, 188, 109, 60),
    (8, 254, 109, 60), (123, 254, 109, 60),
];
/// The second one is then for finishing. What was there moves down and shares a row with the way. All else stays put.
const PAUSED: [Box4; 8] = [
    (8, 46, 109, 70), (123, 46, 109, 70),
    (8, 122, 109, 60), (123, 122, 109, 60),
    (8, 188, 109, 60), (123, 188, 109, 60),
    (8, 254, 109, 60), (123, 254, 109, 60),
];
/// From the edge of a tile to what stands in it.
const INSET: i32 = 10;
const AWAY_MS: u32 = 3_000;

impl<'a> App<'a> {
    fn home_targets(&self) -> &'static [Box4] {
        if self.ride.stage == Stage::Paused { &PAUSED } else { &TARGETS }
    }
    /// Where the i-th row of it is.
    pub(crate) fn place_at_home(&self, i: usize) -> Box4 {
        self.home_targets().get(i).copied().unwrap_or_default()
    }
    pub(crate) fn record_label(&self) -> &'static str {
        match self.ride.stage {
            Stage::Waiting => "Start",
            Stage::Going => "Pause",
            Stage::Paused => "Resume",
        }
    }

    pub(crate) fn record_icon(&self) -> Icon {
        if self.ride.stage == Stage::Going { Icon::Pause } else { Icon::Play }
    }

    pub(crate) fn menu_rows(&self) -> Vec<Row> {
        let ride = if self.ride.stage == Stage::Waiting {
            go("Profile", String::new(), Page::Profiles).reads(crate::setup::profile_name(&self.setup.profile().name))
        } else {
            go("This ride", self.units().length(self.ride.metres), Page::Ride)
        };
        let route = if self.guide().is_some() {
            go("Navigation", self.to_go().map_or(String::new(), |m| self.units().distance(m)), Page::Route)
        } else {
            go("Where to?", String::new(), Page::WhereTo)
        };
        let map = match self.coming() {
            Some(p) => crate::units::percent(p),
            None if self.pos.is_some_and(|p| !self.map.maps.covers(p)) => "No map".into(),
            None => String::new(),
        };
        let finish = if self.own_ride() {
            go("Finish", String::new(), Page::EndRide)
        } else {
            button("Finish", true, Act::Do(Action::Finish))
        };
        let known = self.sensors.known.len();
        let sensors = if known == 0 { String::new() } else {
            format!("{}/{known}", self.sensors.count())
        };
        let mut v = vec![
            button(self.record_label(), true, Act::Do(Action::Pause)),
            ride,
            route,
            go("Rides", String::new(), Page::Rides).with(Mark::Icon(Icon::Rides)),
            go("Maps", map, Page::Maps).with(Mark::Icon(Icon::Map)),
            go("Sensors", sensors, Page::Sensors).with(Mark::Icon(Icon::Sensors)),
            go("Settings", String::new(), Page::Settings).with(Mark::Icon(Icon::Settings)),
        ];
        // A ride ends while one stands still, and only one that is paused already: so nobody ends it by mistake.
        if self.ride.stage == Stage::Paused {
            v.insert(1, finish.with(Mark::Icon(Icon::Stop)));
        }
        v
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
        self.draw_top(c, th);
        let paused = self.ride.stage == Stage::Paused;
        let (time, goal) = (span(self.ride.moving_ms), self.destination());
        for (i, r) in rows.iter().enumerate() {
            let (at, marked) = (self.place_at_home(i), selected == Some(i));
            // The sign at the top left, the name at the bottom left, and at the top right how it is.
            let (icon, name, value) = match (if paused && i > 1 { i - 1 } else { i }, &r.mark) {
                (0, _) => (self.record_icon(), &r.label, &r.value),
                (_, Mark::Icon(icon)) => (*icon, &r.label, &r.value),
                // Who is going to ride, or how far and how long it has been.
                (1, _) if self.ride.stage == Stage::Waiting => (Icon::Rider, &r.value, &r.label),
                (1, _) => (Icon::Time, &r.value, &time),
                (2, _) if paused => (Icon::Navigate, goal.as_ref().unwrap_or(&r.label), &r.value),
                (2, _) => {
                    self.draw_goal(c, f, th, at, r, marked);
                    continue;
                }
                _ => continue,
            };
            let (x, y, w, h) = at;
            ground(c, th, at, if i == 0 { th.accent } else { th.tile() }, marked);
            let (ink, dim) = if i == 0 { (th.panel, th.panel) } else { (th.panel_text, th.panel_dim) };
            icons::draw_flush(c, icon, x + INSET, y + 19, ink);
            f.small.draw_right(c, x + w - INSET, y + 11, &f.small.fit(value, w - 44), dim);
            let room = w - INSET - 4;
            // Resume is a little too long for the largest letters, and what is beside it must not look more important.
            let font = [&f.title, &f.text, &f.small].into_iter().skip((h < TARGETS[0].3 || paused) as usize).find(|l| l.width(name) <= room).unwrap_or(&f.small);
            font.draw(c, x + INSET, y + h - 18 - font.height / 2, &font.fit(name, room), ink);
        }
    }

    /// Where to, or how far it still is. The only one with two lines.
    fn draw_goal(&self, c: &mut Canvas, f: &Fonts, th: &Theme, at: Box4, r: &Row, marked: bool) {
        ground(c, th, at, th.tile(), marked);
        let (x, y, w, h) = at;
        let cy = y + h / 2;
        let (name, more) = if let Some(name) = self.destination() {
            let more = match (r.value.is_empty(), self.arrival()) {
                (false, Some(t)) => say!("{}, arrival {}", r.value, t),
                (false, None) => say!("{} left", r.value),
                (true, _) => tr("Route details").into(),
            };
            (name, more)
        } else {
            (r.label.clone(), "Places and saved routes".into())
        };
        icons::draw_flush(c, Icon::Navigate, x + INSET, cy, th.panel_text);
        let t = if f.title.width(&name) <= w - 66 { &f.title } else { &f.text };
        t.draw(c, x + 44, cy - 10 - t.height / 2, &t.fit(&name, w - 66), th.panel_text);
        f.small.draw(c, x + 44, cy + 8, &f.small.fit(&more, w - 66), th.panel_dim);
        let (a, b) = ((x + w - 16) as f32, cy as f32);
        c.line(P::new(a, b - 5.0), P::new(a + 5.0, b), 2.0, th.panel_dim, 32);
        c.line(P::new(a + 5.0, b), P::new(a, b + 5.0), 2.0, th.panel_dim, 32);
    }
}

/// The ground of a tile, and around it the mark of the buttons.
pub(crate) fn ground(c: &mut Canvas, th: &Theme, (x, y, w, h): Box4, ink: Color, marked: bool) {
    if marked {
        c.rect(x - 3, y - 3, w + 6, h + 6, th.panel_text);
        c.rect(x - 1, y - 1, w + 2, h + 2, th.page);
    }
    c.rect(x, y, w, h, ink);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn home_targets_fit_without_overlap() {
        let mut app = App::new(vec![], None);
        for stage in [Stage::Waiting, Stage::Going, Stage::Paused] {
            app.ride.stage = stage;
            let all = app.home_targets();
            assert_eq!(app.rows(&Page::Menu).len(), all.len());
            for (i, a) in all.iter().enumerate() {
                assert!(a.0 >= 0 && a.0 + a.2 <= 240 && a.1 >= 44 && a.1 + a.3 <= 320 && a.2 >= 60 && a.3 >= 60, "{a:?}");
                assert!(i == 0 || (all[i - 1].1, all[i - 1].0) < (a.1, a.0), "from left to right and then down");
                for b in &all[..i] {
                    assert!(a.0 >= b.0 + b.2 || b.0 >= a.0 + a.2 || a.1 >= b.1 + b.3 || b.1 >= a.1 + a.3, "{a:?} {b:?}");
                }
            }
        }
    }

    /// Only a ride that the rider has paused can be finished here, and nothing else gets lost.
    #[test]
    fn a_paused_ride_can_be_finished_at_home() {
        let mut a = App::new(vec![], None);
        a.open_page(Page::Menu);
        let names = |a: &App| a.rows(&Page::Menu).into_iter().map(|r| r.label).collect::<Vec<_>>();
        a.ride.stage = Stage::Going;
        let going = names(&a);
        for standing in [false, true] {
            a.ride.standing = standing;
            assert!(a.place_of("Finish").is_none(), "auto-pause is not enough");
        }
        // The pause leaves it open, and the buttons are on what may come next.
        a.pages.last_mut().unwrap().selected = Some(0);
        a.choose_selected(500);
        assert!(a.ride.stage == Stage::Paused && a.marked().as_deref() == Some("Finish"));
        let mut paused = names(&a);
        assert_eq!(paused.remove(1), "Finish");
        assert_eq!((&paused[0][..], &paused[1..]), ("Resume", &going[1..]));
        let (x, y) = a.place_of("Finish").unwrap();
        a.on_touch(&[(x, y)], 1000);
        a.on_touch(&[], 1060);
        assert!(matches!(a.pages.last().unwrap().page, Page::EndRide) && a.ride.stage == Stage::Paused, "it asks first");
        // Going on leads back to the ride.
        a.back(false);
        let (x, y) = a.place_of("Resume").unwrap();
        a.on_touch(&[(x, y)], 2000);
        a.on_touch(&[], 2060);
        assert!(a.pages.is_empty() && a.ride.stage == Stage::Going);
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
