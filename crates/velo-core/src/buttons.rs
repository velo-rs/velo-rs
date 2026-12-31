//! Ride controls that would otherwise need a tap, pinch or drag.
//! The cursor lives on its own page, leaving the normal riding shortcuts alone.
use crate::dev::Setting;
use crate::faces::RANGES;
use crate::figures::Figure;
use crate::lang::tr;
use crate::online::square_at;
use crate::pages::{button, go, head, Act, Page, Row};
use crate::raster::{Canvas, P};
use crate::setup::Action;
use crate::theme::Theme;
use crate::ui::App;
use alloc::{string::String, vec, vec::Vec};

pub(crate) const BAR: i32 = 272;

#[derive(Clone, Copy)]
pub enum Tool {
    Expand,
    Centre,
    Dismiss,
    Fields(bool),
    Climb(i32),
    Range,
}

#[derive(Clone, Copy)]
pub(crate) enum Cursor {
    Zoom(bool),
    Pan(i32, i32),
    Place,
    Square,
    Centre,
}

pub(crate) const CURSOR: [(&str, Cursor); 9] = [
    ("Zoom in", Cursor::Zoom(true)),
    ("Zoom out", Cursor::Zoom(false)),
    ("Move up", Cursor::Pan(0, -1)),
    ("Move right", Cursor::Pan(1, 0)),
    ("Move down", Cursor::Pan(0, 1)),
    ("Move left", Cursor::Pan(-1, 0)),
    ("Choose point", Cursor::Place),
    ("Map download", Cursor::Square),
    ("Recentre", Cursor::Centre),
];

impl App<'_> {
    /// What the control centre has no button for: that is where this page is opened.
    pub(crate) fn tool_rows(&self) -> Vec<Row> {
        let tool = |label: &str, action| button(label, true, Act::Tool(action));
        let mut v = vec![
            tool(if self.map_expanded { "Restore page" } else { "Full screen map" }, Tool::Expand),
            button(if self.settings.on(Setting::NorthUp) { "Heading up" } else { "North up" }, true, Act::Do(Action::NorthUp)),
            go("Map layers", String::new(), Page::Area(crate::arrange::MAP)),
            tool("Recentre map", Tool::Centre),
            go("Navigation", String::new(), self.card_page()),
            button("Dismiss cue", self.hint.is_some_and(|h| self.hushed != Some(h.0.0)), Act::Tool(Tool::Dismiss)),
            head("This page"),
        ];
        if !self.finder.trip.ahead.is_empty() {
            // Needed at once, when one has ridden past it.
            v.insert(0, button("Skip stop", true, Act::SkipStop));
        }
        let cells = self.cells();
        if cells.find(Figure::ClimbView).is_some() {
            v.push(tool("Previous climb", Tool::Climb(-1)));
            v.push(tool("Next climb", Tool::Climb(1)));
        }
        if cells.find(Figure::RouteGraph).is_some() || cells.find(Figure::RouteView).is_some() {
            v.push(tool("Change graph range", Tool::Range));
        }
        if !self.map_expanded {
            v.push(button("Larger fields", cells.len() > 1, Act::Tool(Tool::Fields(true))));
            v.push(button("More fields", self.fewer.is_some(), Act::Tool(Tool::Fields(false))));
        }
        v.push(go("Edit fields", String::new(), Page::Arrange(self.at)));
        v
    }

    pub(crate) fn use_tool(&mut self, tool: Tool, now: u32) {
        self.back(true);
        match tool {
            Tool::Centre => {
                self.show_map();
                self.follow_rider();
            }
            Tool::Expand => self.map_expanded = !self.map_expanded,
            Tool::Dismiss => self.hushed = self.hint.map(|h| h.0.0),
            Tool::Fields(larger) => self.step_cells(larger),
            Tool::Climb(by) => self.look_at_climb(by, now),
            Tool::Range => self.range = (self.range + 1) % RANGES.len(),
        }
    }

    pub(crate) fn browsing(&self) -> bool {
        self.pages.last().is_some_and(|o| matches!(o.page, Page::Browse | Page::WayMap))
    }

    pub(crate) fn cursor(&self) -> usize {
        self.pages.last().and_then(|o| o.selected).unwrap_or(0) % CURSOR.len()
    }

    /// Choosing the next tool counts as using the map: on the way it returns to the rider only when nobody does.
    pub(crate) fn keep_looking(&mut self, now: u32) {
        if self.browsing() {
            if let Some(l) = &mut self.look {
                l.touched = now;
            }
        }
    }

    pub(crate) fn next_map_tool(&mut self, by: i32) {
        let next = (self.cursor() as i32 + by).rem_euclid(CURSOR.len() as i32);
        if let Some(o) = self.pages.last_mut() {
            o.selected = Some(next as usize);
        }
    }

    pub(crate) fn use_map_tool(&mut self, now: u32) {
        self.dirty = true;
        let v = self.view();
        match CURSOR[self.cursor()].1 {
            Cursor::Zoom(closer) => self.zoom_step(closer, now),
            Cursor::Pan(x, y) => {
                let centre = self.map_controls(self.map_area()).anchor(false);
                let from = P::new(v.anchor.x + 64.0 * x as f32, v.anchor.y + 64.0 * y as f32);
                self.shift(from, centre, 1.0, now);
            }
            Cursor::Place => self.open_page(Page::Place(v.centre)),
            Cursor::Square => self.open_square(square_at(v.centre)),
            Cursor::Centre => self.recentre(),
        }
    }

    fn cursor_name(&self) -> &'static str {
        match CURSOR[self.cursor()] {
            (_, Cursor::Centre) if self.pages.iter().any(|o| matches!(o.page, Page::RideFile(_))) => "Whole ride",
            (_, Cursor::Centre) if self.on_way_map() => "Whole route",
            (name, _) => name,
        }
    }

    pub(crate) fn draw_browser(&self, c: &mut Canvas, th: &Theme) {
        let (bg, ink) = th.strong_tile();
        let p = self.view().anchor;
        // The cross is where a point is chosen with the buttons. A finger does without it, and sees all of the way.
        let cross = !self.on_way_map() || self.by_button;
        for (color, width) in [(0xffff, 5.0), (0, 2.5)].into_iter().filter(|_| cross) {
            for (dx, dy) in [(-1.0, 0.0), (1.0, 0.0), (0.0, -1.0), (0.0, 1.0)] {
                let at = |r: f32| P::new(p.x + r * dx, p.y + r * dy);
                c.line(at(5.0), at(14.0), width, color, 32);
            }
        }
        let f = &self.fonts.text;
        let y = BAR + (320 - BAR - f.height) / 2;
        c.rect(0, BAR, 80, 320 - BAR, th.card);
        c.rect(0, BAR, 80, 1, th.gap);
        c.rect(80, BAR, 160, 320 - BAR, bg);
        f.draw_centred(c, 40, y, tr("Next"), th.card_text);
        f.draw_centred(c, 160, y, tr(self.cursor_name()), ink);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::control::Item;
    use crate::geo::Pt;
    use crate::keyboard::Keyboard;
    use crate::nmea::Fix;
    use crate::nrf::{Button, Press};
    use crate::setup::page_idea;
    use alloc::boxed::Box;
    use Button::{Left, Power, Right};

    fn clicks(a: &mut App, keys: &[Button]) {
        for &b in keys {
            // One after the other, no faster than somebody reads.
            let now = a.stood.unwrap_or(0) + 500;
            a.on_button(b, Press::Click, now);
            a.on_button(b, Press::Released, now + 10);
        }
    }

    fn choose(a: &mut App, label: &str) {
        let page = &a.pages.last().unwrap().page;
        let rows = a.rows(page);
        let index = rows.iter().position(|r| r.label == label).unwrap_or_else(|| panic!("missing {label}"));
        for _ in 0..=rows.len() {
            if a.pages.last().unwrap().selected == Some(index) {
                clicks(a, &[Right]);
                return;
            }
            clicks(a, &[Left]);
        }
        panic!("could not select {label}");
    }

    #[test]
    fn locked_ride_to_map_cursor_and_back() {
        let mut a = App::new(vec![], None);
        a.on_button(Right, Press::Held, 100);
        a.on_button(Right, Press::Released, 150);
        assert!(a.locked);
        // The power button opens the control centre with the screen locked, too, and once more all of it.
        let open = |a: &mut App, item| {
            clicks(a, &[Power, Power]);
            while a.tile.map(|t| a.items()[t]) != Some(item) {
                clicks(a, &[Left]);
            }
            clicks(a, &[Right]);
        };
        open(&mut a, Item::Tools);
        assert!(matches!(a.pages.last().unwrap().page, Page::Tools));
        // Nothing is in both.
        let there = a.items().map(|i| a.name_of(i));
        assert!(a.rows(&Page::Tools).iter().all(|r| !there.contains(&&r.label[..])));
        clicks(&mut a, &[Power]);
        open(&mut a, Item::Browse);
        let (original, scale) = (a.view().centre, a.scale());
        clicks(&mut a, &[Right]);
        assert!(a.scale() < scale);
        clicks(&mut a, &[Left, Left, Right]);
        let moved = a.view().centre;
        assert_ne!(original, moved);
        clicks(&mut a, &[Left, Left, Left, Left, Right]);
        assert!(matches!(a.pages.last().unwrap().page, Page::Place(p) if p == moved));
        clicks(&mut a, &[Power, Power]);
        assert!(a.pages.is_empty());
        open(&mut a, Item::Tools);
        choose(&mut a, "Full screen map");
        assert!(a.map_expanded && a.pages.is_empty());
        open(&mut a, Item::Tools);
        choose(&mut a, "Restore page");
        assert!(a.pages.is_empty() && !a.map_expanded && a.locked);
    }

    #[test]
    fn the_map_stays_put_while_the_buttons_are_used_on_the_way() {
        let mut a = App::new(vec![], None);
        let fix = |a: &mut App, now: u32| {
            let pos = Some(Pt::from_lat_lon(45.0 + now as f64 * 4e-8, 6.0));
            a.on_fix(Fix { pos, speed_mps: 5.0, course: Some(0.0), ..Fix::default() }, now);
            a.tick(now);
        };
        fix(&mut a, 1000);
        a.open_page(Page::Browse);
        a.next_map_tool(3);
        a.on_button(Right, Press::Click, 2000);
        let aim = a.view().centre;
        // One press every ten seconds: a click, a tap on the strip below the map, and a held button. Together that is
        // longer than the map waits by itself.
        for i in 1..=6 {
            let now = 2000 + i * 10_000;
            fix(&mut a, now - 1000);
            match i % 3 {
                0 => a.on_button(Left, Press::Held, now),
                1 => a.on_button(Left, Press::Click, now),
                _ => {
                    a.on_touch(&[(40, 300)], now);
                    a.on_touch(&[], now + 50);
                }
            }
            a.on_button(Left, Press::Released, now + 100);
            assert_eq!(a.view().centre, aim, "moved away before press {i}");
        }
        // Nobody uses it any more: back to the rider.
        fix(&mut a, 80_000);
        assert_ne!(a.view().centre, aim);
    }

    #[test]
    fn control_focus_reaches_every_tile_and_does_not_unlock() {
        let mut a = App::new(vec![], None);
        a.locked = true;
        clicks(&mut a, &[Power]);
        for (i, item) in a.items().iter().enumerate() {
            // It opens on the first one.
            assert_eq!(a.tile, Some(i));
            if *item == Item::Brightness {
                let b = a.brightness;
                clicks(&mut a, &[Right]);
                assert!(!a.settings.on(Setting::AutoLight) && b != a.brightness);
            }
            if i + 1 < a.items().len() {
                clicks(&mut a, &[Left]);
            }
        }
        // And round again, to the fourth.
        clicks(&mut a, &[Left, Left, Left, Left, Right]);
        assert!(a.locked && !a.control && matches!(a.pages.last().unwrap().page, Page::Phone));
    }

    #[test]
    fn keyboard_power_backs_out_of_one_row_and_right_saves() {
        let mut a = App::new(vec![], None);
        a.locked = true;
        a.open_page(Page::Name(Box::new(Keyboard::name(""))));
        clicks(&mut a, &[Left, Right, Power, Left, Right, Right]);
        clicks(&mut a, &[Left, Left, Right, Left, Left, Right]);
        assert_eq!(a.setup.profile().name, "a");
        assert!(a.locked && a.pages.is_empty());
        a.open_page(Page::Password(Box::new(Keyboard::new("test"))));
        clicks(&mut a, &[Left, Left, Left, Left, Right, Left, Left, Right]);
        assert!(matches!(a.pages.last().unwrap().page, Page::Password(_)));
        clicks(&mut a, &[Left, Right]);
        assert!(matches!(&a.pages.last().unwrap().page, Page::Password(k) if k.visible));
        clicks(&mut a, &[Left]);
        for _ in 0..8 {
            clicks(&mut a, &[Right, Right]);
        }
        clicks(&mut a, &[Left, Left, Left, Right, Left, Left, Right]);
        assert!(a.pages.is_empty() && a.locked);
    }

    #[test]
    fn field_layout_is_editable_with_touch_locked() {
        let mut a = App::new(vec![], None);
        a.locked = true;
        a.setup.profile_mut().pages.push(page_idea(0));
        let page = a.setup.profile().pages.len() - 1;
        a.open_page(Page::Arrange(page));
        let layout = |a: &mut App| {
            clicks(a, &[Right]);
            choose(a, "Field layout");
        };
        let before = a.setup.profile().pages[page].cells.clone();
        clicks(&mut a, &[Left]);
        layout(&mut a);
        choose(&mut a, "Split field");
        assert_eq!(a.setup.profile().pages[page].cells.len(), before.len() + 1);
        layout(&mut a);
        choose(&mut a, "Remove field");
        assert_eq!(a.setup.profile().pages[page].cells.figures(), before.figures());
        clicks(&mut a, &[Left]);
        layout(&mut a);
        choose(&mut a, "Bottom edge down");
        assert_eq!(a.setup.profile().pages[page].cells.all()[0].h, before.all()[0].h + 1);
        layout(&mut a);
        choose(&mut a, before.all()[1].shows.name());
        assert_eq!(a.setup.profile().pages[page].cells.all()[0].shows, before.all()[1].shows);
        assert_eq!(a.arranging(), Some(page));
        assert!(a.locked);
    }

    #[test]
    fn settings_can_always_be_reached_and_keep_the_current_choice_in_view() {
        let mut a = App::new(vec![], None);
        a.setup.keys = [Action::Nothing; 5];
        let last = Action::ALL[Action::ALL.len() - 1];
        a.setup.keys[4] = last;
        a.locked = true;
        a.on_button(Left, Press::Held, 100);
        choose(&mut a, "Settings");
        choose(&mut a, "Buttons");
        choose(&mut a, "Power");
        let o = a.pages.last().unwrap();
        assert_eq!(o.selected, Some(Action::ALL.len() - 1));
        assert!(o.scroll > 0.0 && a.place_of(last.name()).is_some());
        // While the screen is locked, the power button leads out.
        clicks(&mut a, &[Power; 4]);
        assert!(a.pages.is_empty() && a.locked);
    }
}
