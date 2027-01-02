//! The pages of the menu with which the rider arranges the unit: profiles, pages and their figures, buttons
//! and options. The options themselves are lists in `AREAS`, which the web page shows as well.
use crate::lang::tr;
use crate::zones::{words, Choice, ZONES};
use crate::dev::{Setting, LAYER_SETS};
use crate::cells::{Border, COLS, ROWS};
use crate::faces::{inside, place_in, Box4};
use crate::figures::{Figure, Group};
use crate::icons::{self, Icon, Size};
use crate::keyboard::Keyboard;
use crate::pages::{answers, button, go, head, info, line, main, radio, row, switch, text, Act, Kind, Mark, Page, Row};
use crate::raster::{mix, Canvas, Color, P};
use crate::setup::{key_set, page_idea, profile_idea, Action, DataPage, Opt, KEY_SETS, MAX_PAGES, MAX_PROFILES, PAGE_IDEAS, PROFILE_IDEAS, SLOTS, profile_name, slot_name};
use crate::theme::Theme;
use crate::training::Number;
use crate::ui::{App, Zone};
use alloc::{boxed::Box, format, string::String, vec::Vec};

#[derive(Clone, Copy)]
pub enum Edit {
    Split,
    Remove,
    Swap(usize),
    Move(Border, u8),
}

/// One row of settings and its symbol.
pub enum Item {
    /// The name of the group that begins here.
    Head(&'static str),
    Opt(Opt, Icon),
    Switch(&'static str, Setting, Icon),
    Zone,
    /// What only the rider can know.
    Number(Number, Icon),
    /// Sets of layers for one tap.
    Sets,
}
pub struct Area {
    pub name: &'static str,
    pub icon: Icon,
    pub items: &'static [Item],
}
/// The first `MINE` of them belong to the profile, the others to the unit.
pub const MINE: usize = 2;
/// Where the layers of the map are among them.
pub const MAP: usize = 1;
pub const AREAS: [Area; 3] = {
    use Item::{Head as H, Opt as O, Switch as S};
    use Setting::*;
    [
        Area {
            name: "Ride settings",
            icon: Icon::Speed,
            items: &[
                H("Recording"),
                O(Opt::AutoPause, Icon::Pause),
                O(Opt::AutoLap, Icon::Lap),
                H("Navigation"),
                O(Opt::Reroute, Icon::Detour),
                S("Prefer paved", Paved, Icon::Road),
                H("Alerts"),
                S("Sharp bends", Bends, Icon::Bend),
                O(Opt::Remind, Icon::Bottle),
            ],
        },
        Area {
            name: "Map layers",
            icon: Icon::Layers,
            items: &[
                Item::Sets,
                S("North up", NorthUp, Icon::Compass),
                S("Auto-zoom", AutoZoom, Icon::Fit),
                H("Places"),
                S("Water and toilets", Water, Icon::Water),
                S("Food and drink", Food, Icon::Food),
                S("Shops and trains", BikeShops, Icon::Repair),
                H("Roads"),
                S("Cycleways", Cycleways, Icon::Bicycle),
                S("Road names", Names, Icon::Signpost),
                S("Paths and tracks", Paths, Icon::Trail),
                S("Ridden roads", Ridden, Icon::Rides),
                H("Terrain"),
                S("Passes and peaks", Passes, Icon::Peaks),
                S("Relief, contours", Relief, Icon::Relief),
                S("Woods and fields", Woods, Icon::Tree),
            ],
        },
        Area {
            name: "Preferences",
            icon: Icon::Tune,
            items: &[
                H("Screen and sound"),
                O(Opt::Colours, Icon::Theme),
                S("Auto-brightness", AutoLight, Icon::Sun),
                S("Sound", Sound, Icon::Sound),
                H("Language and units"),
                O(Opt::Language, Icon::Language),
                O(Opt::Units, Icon::Ruler),
                O(Opt::Hours, Icon::Clock),
                Item::Zone,
                H("Recording and power"),
                O(Opt::Record, Icon::Play),
                O(Opt::Sleep, Icon::Power),
                H("Heart and power"),
                Item::Number(Number::Heart, Icon::Sensors),
                Item::Number(Number::Power, Icon::Bolt),
            ],
        },
    ]
};

/// The page editor: its hint at the top, its bar at the bottom.
const EDIT_TOP: i32 = 26;
const EDIT_BAR: i32 = 272;

/// Breaks a text into lines of this width.
pub(crate) fn wrap(f: &crate::font::Font, s: &str, w: i32) -> Vec<String> {
    if s.contains(crate::font::is_sign) {
        return crate::letters::Mixed { font: f, more: &Default::default() }.wrap(s, w);
    }
    let mut out: Vec<String> = Vec::new();
    for word in s.split(' ') {
        match out.last_mut() {
            Some(l) if f.width(l) + f.width(" ") + f.width(word) <= w => {
                l.push(' ');
                l.push_str(word);
            }
            _ => out.push(word.into()),
        }
    }
    out
}

impl<'a> App<'a> {
    pub fn set_number(&mut self, n: Number, v: Option<u16>) {
        self.setup.numbers.set(n, v);
        self.save_soon();
        self.dirty = true;
    }
    /// One of the two numbers: what it is, how to find it, and which zones come from it.
    fn number_rows(&self, v: &mut Vec<Row>, n: Number) {
        let now = self.setup.numbers.get(n);
        let typing = |t: &str| Page::Enter(n, Box::new(Keyboard::number(t, n)));
        match now {
            Some(x) => {
                v.push(go("Change", format!("{x} {}", n.unit()), typing(&format!("{x}"))));
                v.push(button("Turn off", true, Act::DropNumber(n)));
            }
            None => v.push(main("Enter number", true, Act::Open(typing("")))),
        }
        self.paragraph(v, n.help());
        let Some(x) = now else { return self.paragraph(v, "With this number, vélo-rs shows your zones. Without it, everything else still works.") };
        v.push(head("Your zones"));
        for (i, name) in n.zones().iter().enumerate() {
            let mut all = (0..3000).filter(|w| n.zone(x, *w).0 == i);
            let (a, b) = (all.next().unwrap_or(0), all.next_back().unwrap_or(0));
            let from = if i == 0 { say!("up to {}", b) } else if i + 1 == n.zones().len() { say!("from {}", a) } else { say!("{} to {}", a, b) };
            v.push(row(&format!("{} {}", i + 1, tr(name)), format!("{from} {}", n.unit()), Kind::Share(None), Act::None));
        }
    }
    pub(crate) fn paragraph(&self, v: &mut Vec<Row>, s: &str) {
        if !s.is_empty() {
            v.extend(wrap(&self.fonts.small, tr(s), 212).into_iter().map(line));
        }
    }
    fn button_preset(&self) -> &'static str {
        (0..KEY_SETS.len()).find(|i| key_set(*i) == self.setup.keys).map_or("Custom", |i| KEY_SETS[i].0)
    }
    fn item_row(&self, i: &Item) -> Row {
        match i {
            Item::Opt(o, i) => go(o.name(), self.units().choice(o.choices()[self.opt(*o) as usize].trim_start_matches("Below ")), Page::Choice(*o)).with(Mark::Icon(*i)),
            Item::Switch(n, s, i) => switch(n, self.settings.on(*s), Act::Toggle(*s)).with(Mark::Icon(*i)),
            Item::Zone => go("Time zone", if self.zone.by_hand { words(self.ahead()) } else { "auto".into() }, Page::Zones).with(Mark::Icon(Icon::Globe)),
            Item::Number(n, i) => go(n.name(), self.setup.numbers.get(*n).map_or("Off".into(), |v| format!("{v} {}", n.unit())), Page::Number(*n)).with(Mark::Icon(*i)),
            Item::Head(n) => head(n),
            Item::Sets => go("Layer preset", self.settings.layer_set().map_or("Custom", |i| LAYER_SETS[i].0).into(), Page::LayerSets).with(Mark::Icon(Icon::Layers)),
        }
    }
    /// The rows of the pages that arrange something.
    #[inline(never)]
    pub(crate) fn arrange_rows(&self, p: &Page) -> Vec<Row> {
        let mine = self.setup.profile();
        let mut v = Vec::new();
        match p {
            Page::Settings => {
                // Keep all five riding choices together above the fold.
                v.push(head("Riding"));
                v.push(go("Profile", String::new(), Page::Profiles).reads(profile_name(&mine.name)).with(Mark::Icon(Icon::Rider)));
                let area = |i: usize, value| go(AREAS[i].name, value, Page::Area(i)).with(Mark::Icon(AREAS[i].icon));
                v.push(area(0, String::new()));
                v.push(area(MAP, self.settings.layer_set().map_or("Custom", |i| LAYER_SETS[i].0).into()));
                v.push(go("Pages", format!("{}", mine.pages.iter().filter(|p| p.on).count()), Page::DataPages).with(Mark::Icon(Icon::Pages)));
                v.push(go("Buttons", self.button_preset().into(), Page::Buttons).with(Mark::Icon(Icon::Buttons)));
                v.push(head("General"));
                v.push(area(MINE, if self.settings.on(Setting::Night) { "Dark" } else { "Light" }.into()));
                v.push(row("Control centre", "", Kind::Go, Act::Do(Action::Control)).with(Mark::Icon(Icon::Controls)));
                v.push(go("Battery", self.battery.map_or(String::new(), |b| crate::units::percent(b.0)), Page::Battery).with(Mark::Icon(Icon::Battery)));
                v.push(head("Connections"));
                v.push(go("Phone", self.phone_text(), Page::Phone).with(Mark::Icon(Icon::Phone)));
                v.push(go("Wi-Fi", self.wifi_text(), Page::Wifi).with(Mark::Icon(Icon::Wifi)));
                v.push(go("Web page", if self.web_page_on() { "On".into() } else { "Off".into() }, Page::Web).with(Mark::Icon(Icon::Web)));
                v.push(go("USB", String::new(), Page::Cable).with(Mark::Icon(Icon::Usb)));
                v.push(head("System"));
                v.push(button("Turn off", true, Act::SwitchOff).with(Mark::Icon(Icon::Power)));
                if crate::dev::ENABLED {
                    v.push(go("Developer", if self.in_demo() { "Demo".into() } else { String::new() }, Page::Developer).with(Mark::Icon(Icon::Code)));
                }
                v.push(go("About", String::new(), Page::About).with(Mark::Icon(Icon::Info)));
            }
            Page::Area(i) => {
                let Some(a) = AREAS.get(*i) else { return v };
                v.extend(a.items.iter().map(|i| self.item_row(i)));
                if *i == MAP {
                    self.paragraph(&mut v, "Zoom in to see places. Download elevation under Maps to see relief.");
                }
                if *i < MINE {
                    self.paragraph(&mut v, &say!("Applies to {} only.", profile_name(&mine.name)));
                }
            }
            Page::Choice(o) => {
                for (i, c) in o.choices().iter().enumerate() {
                    v.push(radio(&self.units().choice(c), self.opt(*o) as usize == i, Act::Choose(*o, i as u8)));
                }
                self.paragraph(&mut v, o.help());
            }
            Page::Number(n) => self.number_rows(&mut v, *n),
            Page::Zones => {
                let mut r = radio("Where I am", !self.zone.by_hand, Act::Zone(None));
                if !self.zone.by_hand {
                    r.value = words(self.ahead());
                }
                v.push(r);
                self.paragraph(&mut v, "Uses GPS and adjusts for daylight saving time.");
                let now = self.utc().unwrap_or(0);
                for (i, z) in ZONES.iter().enumerate() {
                    let c = Choice { by_hand: true, zone: Some(i as u8) };
                    let mut r = radio(z.0, self.zone == c, Act::Zone(c.zone));
                    r.value = words(c.ahead(now));
                    v.push(r);
                }
            }
            Page::Profiles => {
                for (i, p) in self.setup.profiles.iter().enumerate() {
                    v.push(radio("", i == self.setup.used, Act::UseProfile(i)).named(profile_name(&p.name)).with(Mark::Icon(Icon::Rider)));
                }
                if self.setup.profiles.len() < MAX_PROFILES {
                    v.push(go("Add profile", String::new(), Page::NewProfile));
                }
                v.push(head("").named(profile_name(&mine.name)));
                let name = profile_name(&mine.name);
                v.push(go("Name", String::new(), Page::Name(Box::new(Keyboard::name(profile_name(name))))).reads(profile_name(name)));
                if self.setup.profiles.len() > 1 {
                    v.push(go("Delete profile", String::new(), Page::DeleteProfile));
                }
            }
            Page::NewProfile => {
                v.push(button("", true, Act::CopyProfile).named(&say!("Copy {}", profile_name(&mine.name))));
                for (i, (n, what)) in PROFILE_IDEAS.iter().enumerate() {
                    v.push(button("", true, Act::NewProfile(i)).named(profile_name(n)));
                    self.paragraph(&mut v, what);
                }
            }
            Page::DeleteProfile => {
                v.push(line(profile_name(&mine.name).into()));
                v.push(text("With its pages and settings."));
                answers(&mut v, "Cancel", "Delete profile", self.setup.profiles.len() > 1, Act::DeleteProfile);
            }
            Page::DataPages => {
                for (i, p) in mine.pages.iter().enumerate() {
                    v.push(go(&p.title(), if p.on { String::new() } else { "Off".into() }, Page::DataPage(i)).with(Mark::Thumb(Box::new(p.clone()))));
                }
                v.push(button("Add page", mine.pages.len() < MAX_PAGES, Act::Open(Page::AddPage)));
                self.paragraph(&mut v, "The first page opens at startup. Hold a field to change it.");
            }
            Page::DataPage(i) => {
                let Some(p) = mine.pages.get(*i) else { return v };
                v.push(go("Edit fields", format!("{}", p.cells.len()), Page::Arrange(*i)));
                v.push(Row { kind: if mine.spare(*i) || !p.on { Kind::Switch(p.on) } else { Kind::Info }, ..row("Show this page", if mine.spare(*i) || !p.on { "" } else { "Always" }, Kind::Info, Act::ShowPage(*i)) });
                v.push(button("Preview page", self.shown_pages().contains(i), Act::GoToPage(*i)));
                v.push(button("Move up", *i > 0, Act::MovePage(*i, -1)));
                v.push(button("Move down", *i + 1 < mine.pages.len(), Act::MovePage(*i, 1)));
                v.push(button("Remove page", mine.spare(*i), Act::DropPage(*i)));
                if !mine.spare(*i) {
                    self.paragraph(&mut v, "Keep at least one map visible.");
                } else if !p.has(Figure::Map) && (p.has(Figure::ClimbView) || p.has(Figure::RouteView)) {
                    self.paragraph(&mut v, "Visible on routes with elevation data.");
                }
            }
            Page::AddPage => {
                for (i, n) in PAGE_IDEAS.iter().enumerate() {
                    v.push(button(n, true, Act::AddPage(i)).with(Mark::Thumb(Box::new(page_idea(i)))));
                }
            }
            Page::Layout(page, i) => return self.layout_rows(*page, *i),
            Page::PickFigure(page, i, group) => {
                let Some(p) = mine.pages.get(*page) else { return v };
                let now = p.cells.all().get(*i).map_or(Figure::Speed, |c| c.shows);
                match group {
                    None => {
                        v.push(info(now.name(), self.now_reads(now)));
                        v.push(go("Field layout", String::new(), Page::Layout(*page, *i)));
                        if now == Figure::Map && !mine.spare(*page) {
                            self.paragraph(&mut v, "Keep one map visible. Use Field layout to move it.");
                            return v;
                        }
                        if !self.pages.iter().any(|o| matches!(o.page, Page::Arrange(_))) {
                            v.push(go("Arrange this page", String::new(), Page::Arrange(*page)));
                        }
                        v.push(head("Choose a field"));
                        for g in Group::ALL {
                            let n = Figure::ALL.iter().filter(|f| f.group() == g).count();
                            v.push(go(g.name(), if now.group() == g { "In use".into() } else { format!("{n}") }, Page::PickFigure(*page, *i, Some(g))));
                        }
                    }
                    Some(g) => {
                        let shown = p.cells.figures();
                        for f in Figure::ALL.iter().filter(|f| f.group() == *g) {
                            let mark = if shown.contains(f) && *f != now { tr("Shown") } else { "" };
                            let value = if mark.is_empty() { self.now_reads(*f) } else { mark.into() };
                            v.push(Row { value, ..radio(f.name(), *f == now, Act::Put(*page, *i, *f)) });
                        }
                    }
                }
            }
            Page::Buttons => {
                v.push(go("Button preset", self.button_preset().into(), Page::ButtonSets));
                for (slot, (name, a)) in SLOTS.iter().zip(self.setup.keys).enumerate() {
                    v.push(go("", if a == Action::Nothing { "None" } else { a.name() }.into(), Page::PickAction(slot)).named(slot_name(name)));
                }
                v.push(head("In menus"));
                for (key, action) in [("Left", "Next"), ("Right", "Select"), ("Power", "Back"), ("Hold left", "Previous"), ("Hold right", "Touch lock")] {
                    v.push(info("", action.into()).named(slot_name(key)));
                }
            }
            Page::ButtonSets => {
                for (i, (n, what)) in KEY_SETS.iter().enumerate() {
                    v.push(radio(n, key_set(i) == self.setup.keys, Act::UseKeys(i)));
                    self.paragraph(&mut v, what);
                }
            }
            Page::LayerSets => {
                for (i, (n, what, _)) in LAYER_SETS.iter().enumerate() {
                    v.push(radio(n, self.settings.layer_set() == Some(i), Act::UseLayers(i)));
                    self.paragraph(&mut v, what);
                }
            }
            Page::PickAction(slot) => {
                let Some(now) = self.setup.keys.get(*slot) else { return v };
                for a in Action::ALL {
                    let mut r = radio(a.name(), a == *now, Act::SetAction(*slot, a));
                    if let Some(i) = Icon::of(a) {
                        r = r.with(Mark::Icon(i));
                    }
                    v.push(r);
                }
            }
            Page::StartOver => {
                self.paragraph(&mut v, "Reset profiles, pages, buttons and preferences? Your maps, routes, rides and Wi-Fi password stay on the unit.");
                self.paragraph(&mut v, "To keep a copy, back up your settings on the web page first.");
                answers(&mut v, "Cancel", "Start over", true, Act::StartOver);
            }
            _ => {}
        }
        v
    }

    /// Does what the rows above stand for.
    #[inline(never)]
    pub(crate) fn arrange(&mut self, a: Act, now: u32) {
        match a {
            Act::Edit(page, i, edit) => {
                self.back(false);
                self.back(false);
                self.edit_cell(page, i, edit);
            }
            Act::Choose(Opt::Language, v) => self.choose_language(v),
            Act::Choose(o, v) => {
                self.set_opt(o, v);
                self.back(false);
            }
            Act::DropNumber(n) => {
                self.set_number(n, None);
                self.back(false);
            }
            Act::UseProfile(i) => {
                self.use_profile(i);
                self.save_soon();
            }
            Act::CopyProfile => {
                let p = self.kept_setup().profile().clone();
                self.add_profile(p);
                self.back(false);
            }
            Act::NewProfile(i) => {
                let mut p = profile_idea(i);
                p.show(&crate::sensors::figures_of(self.sensors.measures()));
                self.add_profile(p);
                self.back(false);
            }
            Act::DeleteProfile if self.setup.profiles.len() > 1 => {
                let i = self.setup.used;
                self.setup.profiles.remove(i);
                self.setup.used = i.min(self.setup.profiles.len() - 1);
                self.setup_changed();
                self.back(false);
            }
            Act::ShowPage(i) => {
                let p = self.setup.profile_mut();
                if p.spare(i) || p.pages.get(i).is_some_and(|p| !p.on) {
                    p.pages[i].on ^= true;
                }
            }
            Act::GoToPage(i) => {
                self.go_to(i);
                self.back(true);
            }
            Act::MovePage(i, by) => {
                let j = (i as i32 + by) as usize;
                self.setup.profile_mut().pages.swap(i, j);
                self.at = if self.at == i { j } else if self.at == j { i } else { self.at };
                (self.before_climb, self.before_map) = (None, None);
                // The row stays with the page it is about.
                if let Some(o) = self.pages.last_mut() {
                    o.page = Page::DataPage(j);
                }
            }
            Act::DropPage(i) if self.setup.profile().spare(i) => {
                self.setup.profile_mut().pages.remove(i);
                if self.at >= i && self.at > 0 {
                    self.at -= 1;
                }
                (self.before_climb, self.before_map) = (None, None);
                self.back(false);
            }
            Act::AddPage(i) if self.setup.profile().pages.len() < MAX_PAGES => {
                let p = &mut self.setup.profile_mut().pages;
                p.push(page_idea(i));
                let at = p.len() - 1;
                self.back(false);
                // Straight on to its figures: that is why one adds a page.
                self.open_page(Page::DataPage(at));
                self.open_page(Page::Arrange(at));
            }
            Act::Put(page, i, f) => {
                // Recheck the live layout in case it changed with the picker open.
                let profile = self.setup.profile_mut();
                let spare = profile.spare(page);
                if let Some(p) = profile.pages.get_mut(page) {
                    if spare || p.cells.find(Figure::Map) != Some(i) {
                        p.cells.put(i, f);
                    }
                }
                self.fewer = None;
                self.back(false);
                if matches!(self.pages.last().map(|o| &o.page), Some(Page::PickFigure(..))) {
                    self.back(false);
                }
                if let Some(o) = self.pages.last_mut().filter(|o| matches!(o.page, Page::Arrange(_))) {
                    o.selected = None;
                }
            }
            Act::UseLayers(i) => {
                self.settings.use_layers(i);
                self.save_soon();
                self.back(false);
            }
            Act::UseKeys(i) => {
                self.setup.keys = key_set(i);
                self.back(false);
            }
            Act::SetAction(slot, a) => {
                self.setup.keys[slot] = a;
                self.back(false);
            }
            Act::StartOver => {
                // These preferences live on the device, outside the browser's setup file.
                let defaults = crate::dev::Settings::default();
                for s in [Setting::Sound, Setting::AutoLight] {
                    self.settings.set(s, defaults.on(s));
                }
                if self.zone.by_hand {
                    self.zone = Choice::default();
                    self.zone_from = None;
                }
                self.set_setup(Default::default());
                self.sensors.unplaced = self.sensors.measures();
                self.back(true);
                self.say("Settings are reset", now);
            }
            _ => {}
        }
        self.dirty = true;
    }

    // ---- the page editor ----

    #[inline(never)]
    fn layout_rows(&self, page: usize, i: usize) -> Vec<Row> {
        let mut v = Vec::new();
        let profile = self.setup.profile();
        let Some(cells) = profile.pages.get(page).map(|p| &p.cells) else { return v };
        let Some(c) = cells.all().get(i) else { return v };
        let edit = |a| Act::Edit(page, i, a);
        v.push(head(c.shows.name()));
        v.push(button("Split field", cells.can_split(i), edit(Edit::Split)));
        let spare = c.shows != Figure::Map || profile.spare(page);
        v.push(button("Remove field", spare && cells.clone().remove(i), edit(Edit::Remove)));
        for b in cells.borders() {
            let (start, end, lo, hi) = if b.upright {
                (c.x, c.x + c.w, c.y, c.y + c.h)
            } else {
                (c.y, c.y + c.h, c.x, c.x + c.w)
            };
            if lo < b.from || hi > b.to || (start != b.at && end != b.at) {
                continue;
            }
            let edge = match (b.upright, start == b.at) {
                (true, true) => "Left edge",
                (true, false) => "Right edge",
                (false, true) => "Top edge",
                (false, false) => "Bottom edge",
            };
            for (to, direction) in [(b.at - 1, if b.upright { "left" } else { "up" }), (b.at + 1, if b.upright { "right" } else { "down" })] {
                if cells.clone().shift(b, to) != b {
                    v.push(button(&format!("{edge} {direction}"), true, edit(Edit::Move(b, to))));
                }
            }
        }
        if cells.len() > 1 {
            v.push(head("Swap with"));
            for (j, other) in cells.all().iter().enumerate().filter(|(j, _)| *j != i) {
                v.push(row(other.shows.name(), format!("{}", j + 1), Kind::Button(true), edit(Edit::Swap(j))));
            }
        }
        v
    }

    fn edit_cell(&mut self, page: usize, i: usize, edit: Edit) {
        let profile = self.setup.profile_mut();
        let spare = profile.spare(page);
        let Some(cells) = profile.pages.get_mut(page).map(|p| &mut p.cells) else { return };
        let Some(cell) = cells.all().get(i).copied() else { return };
        let selected = match edit {
            Edit::Split if cells.split(i, cells.spare()) => Some(i + 1),
            Edit::Remove if (spare || cell.shows != Figure::Map) && cells.remove(i) => None,
            Edit::Swap(j) if j < cells.len() => {
                cells.swap(i, j);
                Some(j)
            }
            Edit::Move(b, to) if cells.borders().contains(&b) => {
                cells.shift(b, to);
                Some(i)
            }
            _ => return,
        };
        self.fewer = None;
        if self.arranging() == Some(page) {
            self.select(selected);
        }
        self.dirty = true;
    }

    pub(crate) fn arranging(&self) -> Option<usize> {
        match self.pages.last()?.page {
            Page::Arrange(i) if i < self.setup.profile().pages.len() => Some(i),
            _ => None,
        }
    }
    /// Where a finger is, in columns and rows.
    fn grid_place(at: P) -> (f32, f32) {
        (at.x * COLS as f32 / 240.0, (at.y - EDIT_TOP as f32) * ROWS as f32 / (EDIT_BAR - EDIT_TOP) as f32)
    }
    fn cell_under(&self, i: usize, at: P) -> Option<usize> {
        let on = |c| inside(place_in(c, EDIT_TOP, 240, EDIT_BAR - EDIT_TOP), at);
        self.setup.profile().pages[i].cells.all().iter().position(on)
    }
    /// What a finger that comes down in the editor may do: move a line, or carry a cell.
    pub(crate) fn touch_arrange(&self, at: P) -> Zone {
        let Some(i) = self.arranging().filter(|_| at.y < EDIT_BAR as f32) else { return Zone::Page(0.0) };
        let (x, y) = Self::grid_place(at);
        match (self.setup.profile().pages[i].cells.border(x, y, 0.28), self.cell_under(i, at)) {
            (Some(b), _) => Zone::Border(b),
            (_, Some(n)) => Zone::Cell(n),
            _ => Zone::Page(0.0),
        }
    }
    /// The line follows the finger from one step of the grid to the next.
    pub(crate) fn drag_border(&mut self, b: Border, to: P) {
        let Some(i) = self.arranging() else { return };
        let (x, y) = Self::grid_place(to);
        let to = libm::roundf(if b.upright { x } else { y }).clamp(0.0, ROWS as f32) as u8;
        let now = self.setup.profile_mut().pages[i].cells.shift(b, to);
        self.dirty |= now != b;
        self.set_zone(Zone::Border(now));
    }
    /// A cell let go over another: the two change places.
    pub(crate) fn drop_cell(&mut self, from: usize, at: P) {
        let Some(i) = self.arranging() else { return };
        if let Some(to) = self.cell_under(i, at).filter(|t| *t != from) {
            self.setup.profile_mut().pages[i].cells.swap(from, to);
            self.select(None);
        }
        self.dirty = true;
    }
    fn select(&mut self, n: Option<usize>) {
        if let Some(o) = self.pages.last_mut() {
            o.selected = n;
        }
        self.dirty = true;
    }
    /// The cell that is chosen, whether it can be cut in two, and whether it can go.
    fn chosen_cell(&self, i: usize) -> Option<(usize, bool, bool)> {
        let p = &self.setup.profile().pages[i];
        let n = self.pages.last()?.selected.filter(|n| *n < p.cells.len())?;
        let last_map = p.cells.all()[n].shows == Figure::Map && !self.setup.profile().spare(i);
        Some((n, p.cells.can_split(n), !last_map && p.cells.clone().remove(n)))
    }
    pub(crate) fn tap_arrange(&mut self, i: usize, at: P) {
        self.dirty = true;
        if at.y < EDIT_TOP as f32 {
            return self.back(false);
        }
        if at.y >= EDIT_BAR as f32 {
            let chosen = self.chosen_cell(i);
            match (at.x as i32, chosen) {
                (161.., _) => return self.back(false),
                (..=80, Some((n, true, _))) => self.edit_cell(i, n, Edit::Split),
                (81..=160, Some((n, _, true))) => self.edit_cell(i, n, Edit::Remove),
                _ => {}
            }
            return;
        }
        let hit = self.cell_under(i, at);
        match (hit, self.chosen_cell(i)) {
            (Some(n), Some((m, ..))) if n == m => self.open_page(Page::PickFigure(i, n, None)),
            _ => self.select(hit),
        }
    }

    #[inline(never)]
    pub(crate) fn draw_arrange(&self, c: &mut Canvas, th: &Theme, i: usize) {
        let f = &self.fonts;
        let p = &self.setup.profile().pages[i];
        let paper = th.paper();
        c.clear(th.gap);
        c.rect(0, 0, 240, EDIT_TOP, paper.panel);
        let chosen = self.chosen_cell(i);
        let carried = self.carried_cell();
        let hint = tr(match (chosen, carried) {
            (_, Some(_)) => "Let go where it should be.",
            (Some(_), _) => "Right to edit · Power to finish",
            _ => "Choose a field or drag a divider",
        });
        f.small.draw_centred(c, 120, 5, &f.small.fit(hint, 232), paper.panel_dim);
        let at = |c: &crate::cells::Cell| place_in(c, EDIT_TOP, 240, EDIT_BAR - EDIT_TOP);
        for (n, (cell, v)) in p.cells.all().iter().zip(self.values(&p.cells.figures())).enumerate() {
            let b = at(cell);
            if cell.shows == Figure::Map {
                // Not the map itself: only where it is.
                c.round_rect(b.0 + 1, b.1 + 1, b.2 - 2, b.3 - 2, 5, th.land);
                c.window(b.0 + 1, b.1 + 1, b.2 - 2, b.3 - 2, |c| draw_view(c, Figure::Map, (0, 0, b.2 - 2, b.3 - 2), th.route));
                f.text.draw_centred(c, b.0 + b.2 / 2, b.1 + 5, tr("Map"), th.label);
            } else {
                self.draw_cell(c, th, b, v);
            }
            if chosen.is_some_and(|k| k.0 == n) && carried.is_none() {
                frame(c, b, 3, th.card_accent);
            }
        }
        // What can be taken hold of: a short thick line in the middle of every border.
        for b in p.cells.borders() {
            let (w, h) = (240, EDIT_BAR - EDIT_TOP);
            let mid = (b.from + b.to) as i32;
            let (x, y) = if b.upright { (b.at as i32 * w / 6, EDIT_TOP + mid * h / 12) } else { (mid * w / 12, EDIT_TOP + b.at as i32 * h / 6) };
            let (dx, dy) = if b.upright { (2, 10) } else { (10, 2) };
            c.round_rect(x - dx - 1, y - dy - 1, dx * 2 + 2, dy * 2 + 2, 3, th.card);
            c.round_rect(x - dx, y - dy, dx * 2, dy * 2, 2, th.card_accent);
        }
        if let Some((n, to)) = carried {
            // The cell on its way, and where it would go.
            if let Some(t) = self.cell_under(i, to) {
                frame(c, at(&p.cells.all()[t]), 3, th.card_accent);
            }
            let name = tr(p.cells.all()[n].shows.name());
            let w = f.text.width(name) + 24;
            let (x, y) = ((to.x as i32 - w / 2).clamp(2, 238 - w), (to.y as i32 - 44).max(EDIT_TOP));
            c.rect(x, y, w, 30, th.card_accent);
            f.text.draw_centred(c, x + w / 2, y + 15 - f.text.height / 2, name, th.card);
        }
        c.rect(0, EDIT_BAR, 240, 320 - EDIT_BAR, paper.panel);
        c.rect(0, EDIT_BAR, 240, 1, mix(paper.panel, paper.panel_text, 5));
        let (split, remove) = chosen.map_or((false, false), |k| (k.1, k.2));
        for (n, (name, can)) in [("Split", split), ("Remove", remove), ("Done", true)].into_iter().enumerate() {
            let done = n == 2;
            let bg = if done { paper.accent } else { mix(paper.panel, paper.panel_text, if can { 5 } else { 2 }) };
            let ink = if done { paper.panel } else if can { paper.panel_text } else { mix(paper.panel, paper.panel_dim, 16) };
            let x = 6 + n as i32 * 77;
            c.rect(x, EDIT_BAR + 6, 74, 36, bg);
            f.text.draw_centred(c, x + 37, EDIT_BAR + 24 - f.text.height / 2, tr(name), ink);
        }
    }
}

pub(crate) fn frame(c: &mut Canvas, (x, y, w, h): Box4, t: i32, ink: crate::raster::Color) {
    c.rect(x, y, w, t, ink);
    c.rect(x, y + h - t, w, t, ink);
    c.rect(x, y, t, h, ink);
    c.rect(x + w - t, y, t, h, ink);
}

/// The sign for what takes more than a figure: a way, a hill, the heights, a list.
fn draw_view(c: &mut Canvas, f: Figure, (x, y, w, h): Box4, ink: Color) {
    let p = |a: f32, b: f32| P::new(x as f32 + w as f32 * a, y as f32 + h as f32 * b);
    let t = (w.min(h) as f32 / 8.0).clamp(1.6, 5.0);
    match f {
        Figure::Map => {
            c.line(p(0.2, 0.92), p(0.55, 0.52), t, ink, 32);
            c.line(p(0.55, 0.52), p(0.78, 0.12), t, ink, 32);
        }
        Figure::ClimbView => c.shape(&[p(0.05, 0.95), p(0.95, 0.2), p(0.95, 0.95)], ink),
        Figure::RouteView | Figure::RouteGraph | Figure::HeightGraph => c.shape(&[p(0.05, 0.95), p(0.32, 0.35), p(0.48, 0.6), p(0.7, 0.15), p(0.95, 0.95)], ink),
        // A note: its head, the stem and the flag.
        Figure::MusicView => {
            let (head, r) = (p(0.36, 0.76), t * 1.4);
            let stem = head.x + r - t * 0.4;
            c.disc(head.x, head.y, r, ink);
            c.line(P::new(stem, head.y), P::new(stem, p(0.0, 0.16).y), t * 0.8, ink, 32);
            c.line(P::new(stem, p(0.0, 0.2).y), p(0.82, 0.34), t, ink, 32);
        }
        Figure::LapList => (0..(h / 4).max(1)).for_each(|i| c.rect(x + w / 8, y + 1 + i * 4, w * 3 / 4, 2, ink)),
        _ => {}
    }
}

/// A page in small, for the lists: 24 by 31 pixels.
pub(crate) fn draw_thumb(c: &mut Canvas, th: &Theme, p: &DataPage, x: i32, y: i32) {
    let (w, h) = (24, 31);
    let (edge, ink) = (mix(th.panel, th.panel_text, 12), if p.on { th.accent } else { mix(th.panel, th.panel_text, 10) });
    c.round_rect(x, y, w, h, 3, edge);
    c.round_rect(x + 1, y + 1, w - 2, h - 2, 2, th.panel);
    let soft = mix(th.panel, ink, 13);
    for cell in p.cells.all() {
        let (l, t, w, h) = place_in(cell, 0, w - 3, h - 3);
        let b = (x + 2 + l, y + 2 + t, (w - 1).max(1), (h - 1).max(1));
        c.rect(b.0, b.1, b.2, b.3, if cell.shows.is_view() { mix(th.panel, ink, 6) } else { soft });
        if b.3 > 3 {
            draw_view(c, cell.shows, b, ink);
        }
    }
}

/// The square with a picture at the beginning of a row.
pub(crate) fn draw_mark(c: &mut Canvas, th: &Theme, m: &Mark, y: i32, h: i32, ink: Color) -> i32 {
    match m {
        Mark::None => 15,
        Mark::Icon(i) => {
            icons::draw(c, *i, Size::Normal, 26, y + (h - 1) / 2, ink);
            46
        }
        Mark::Thumb(p) => {
            draw_thumb(c, th, p, 13, y + (h - 32) / 2);
            46
        }
    }
}

/// So that nothing can be chosen twice: every option is in one area, and in only one.
#[cfg(test)]
mod tests {
    use super::*;
    use crate::font::Fonts;

    #[test]
    fn every_option_can_be_reached() {
        for o in Opt::ALL {
            let at: Vec<usize> = (0..AREAS.len()).filter(|i| AREAS[*i].items.iter().any(|x| matches!(x, Item::Opt(y, ..) if y == o))).collect();
            assert_eq!(at.len(), 1, "{o:?}");
            assert_eq!(at[0] < MINE, o.mine(), "{o:?} is in the wrong half");
        }
    }

    #[test]
    fn long_texts_are_broken_between_words() {
        let f = Fonts::load();
        let l = wrap(&f.small, "Everything without touching the glass: held buttons open the menu and find the way back.", 218);
        assert!(l.len() >= 2 && l.iter().all(|l| f.small.width(l) <= 218), "{l:?}");
    }
}
