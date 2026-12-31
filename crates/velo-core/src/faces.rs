//! The pages one rides with. Each is a grid of cells: figures, graphs, the map, the climb, the route from the
//! side, the laps, each in any size. Above them is the status bar; the next turn comes in as a small card over
//! whatever is there. What is on the pages is up to the rider (see `cells` and `setup`).
use crate::lang::{num, sense, tr};
use crate::units::passed;
use crate::bar::Inks;
use crate::cells::{Cell, Cells};
use crate::climbs::{steepness, Profile};
use crate::dev::{self, Setting};
use crate::figures::{Figure, Value};
use crate::font::Fonts;
use crate::geo::sin_cos_deg;
use crate::guide::{Aim, Notice};
use crate::icons::{self, Icon, Size};
use crate::nav::State;
use crate::map_controls::{self, Controls, GUTTER};
use crate::pages::Page;
use crate::raster::{mix, Canvas, Color, P};
use crate::ride::Lap;
use crate::render::{draw_pin, draw_rider, draw_route, draw_stops, draw_story, draw_thin, keep_clear, draw_trail, Extras, Line};
use crate::ride::Stage;
use crate::route::Turn;
use crate::setup::{DataPage, Opt};
use crate::theme::{Theme, DAY, NIGHT};
use crate::ui::{App, STATUS_H};
use crate::units::span;
use alloc::{format, string::String, vec::Vec};

const STALE_MS: u32 = 4_000;
/// Away from the map the card with the next turn covers figures, so it only stays for so long.
const CARD_MS: u32 = 7_000;
/// How much of the route is seen from the side, in metres; 0 for all of it.
pub(crate) const RANGES: [f32; 4] = [2_000.0, 5_000.0, 10_000.0, 0.0];

/// The least height in which a reading and its name can be read.
const LEAST_H: i32 = 46;

/// A place on the screen: left, top, width, height.
pub(crate) type Box4 = (i32, i32, i32, i32);
pub(crate) fn inside(b: Box4, p: P) -> bool {
    (b.0 as f32..(b.0 + b.2) as f32).contains(&p.x) && (b.1 as f32..(b.1 + b.3) as f32).contains(&p.y)
}

/// Where a cell is on a page this large, below `top`.
pub(crate) fn place_in(c: &Cell, top: i32, w: i32, h: i32) -> Box4 {
    let at = |v: u8, all: i32| v as i32 * all / 6;
    let (x, y) = (at(c.x, w), at(c.y, h));
    (x, top + y, at(c.x + c.w, w) - x, at(c.y + c.h, h) - y)
}

/// The ground of a cell: flat, with a fine line to the cells on the right and below.
fn plain(c: &mut Canvas, th: &Theme, (x, y, w, h): Box4, bg: Color) {
    let (right, below) = ((x + w < 240) as i32, (y + h < 320) as i32);
    c.rect(x, y, w - right, h - below, bg);
    c.rect(x + w - 1, y, right, h, th.gap);
    c.rect(x, y + h - 1, w, below, th.gap);
}

/// The next turn, or what else there is to know about the way, on a card of its own.
pub(crate) struct Card {
    pub at: Box4,
    pub on_map: bool,
    big: String,
    small: String,
    bg: Color,
    /// Two turns close together: the second one as well.
    then: Option<Turn>,
}

impl<'a> App<'a> {
    // ---- which page ----

    pub(crate) fn page(&self) -> &DataPage {
        let p = &self.setup.profile().pages;
        &p[self.at.min(p.len() - 1)]
    }
    /// Whether the route that is followed has heights.
    fn heights(&self) -> bool {
        self.followed().is_some_and(|n| n.profile.is_some())
    }
    /// Why a page about climbs has nothing to show.
    fn no_heights(&self) -> &'static str {
        if self.followed().is_some() { "No elevation for this route" } else { "Choose a route or a place" }
    }
    /// The pages there are now: those that are on, and climbs and heights only for a route that has them.
    pub(crate) fn shown_pages(&self) -> Vec<usize> {
        let heights = self.heights();
        let p = &self.setup.profile().pages;
        (0..p.len()).filter(|&i| p[i].on && (heights || p[i].has(Figure::Map) || !(p[i].has(Figure::ClimbView) || p[i].has(Figure::RouteView)))).collect()
    }
    pub(crate) fn go_to(&mut self, i: usize) {
        self.map_expanded = false;
        if i != self.at {
            self.fewer = None;
        }
        self.at = i;
        self.peek = None;
        self.dirty = true;
    }
    /// The first page that shows this, if there is one.
    pub(crate) fn find_page(&self, f: Figure) -> Option<usize> {
        self.shown_pages().into_iter().find(|i| self.setup.profile().pages[*i].has(f))
    }
    pub(crate) fn turn_page(&mut self, by: i32) {
        let all = self.shown_pages();
        let i = all.iter().position(|i| *i == self.at).unwrap_or(0) as i32;
        self.go_to(all[(i + by).rem_euclid(all.len() as i32) as usize]);
        // Chosen by hand, so nothing turns it back.
        self.before_climb = None;
    }

    // ---- what is where ----

    /// The cells of a page. Where a route has no heights, what is next to them takes their room.
    pub(crate) fn cells_of(&self, i: usize) -> Cells {
        let p = &self.setup.profile().pages[i];
        let mut c = p.cells.clone();
        if !self.heights() && p.has(Figure::Map) {
            for f in [Figure::RouteGraph, Figure::ClimbView, Figure::RouteView] {
                if let Some(i) = c.find(f) {
                    c.remove(i);
                }
            }
        }
        c
    }
    /// The cells that are shown now: fewer and larger ones after zooming in.
    pub(crate) fn cells(&self) -> Cells {
        if self.map_expanded || self.browsing() {
            return Cells::rows(&[(6, &[Figure::Map])]);
        }
        let c = self.cells_of(self.at.min(self.setup.profile().pages.len() - 1));
        match self.fewer {
            Some(n) if n < c.len() => c.fewer(n),
            _ => c,
        }
    }
    /// More and smaller cells, or fewer and larger ones.
    pub(crate) fn step_cells(&mut self, larger: bool) {
        let all = self.cells_of(self.at).len();
        let now = self.fewer.unwrap_or(all).min(all);
        let to = match (larger, now) {
            (true, n) => if n > 4 { 4 } else { n.max(2) - 1 },
            (false, n) => if n >= 4 { all } else { n + 1 },
        };
        self.fewer = (to < all).then_some(to);
        self.dirty = true;
    }
    fn map_in(&self, c: &Cells) -> Option<Box4> {
        c.find(Figure::Map).map(|i| self.cell_box(c, &c.all()[i]))
    }
    /// Where a cell is on the screen. As long as a radar speaks the pages leave room for its lane, also while there is
    /// no car: they should not jump with each one.
    pub(crate) fn cell_box(&self, cells: &Cells, c: &Cell) -> Box4 {
        let lane = if self.behind.cars.is_some() { crate::behind::LANE_W } else { 0 };
        let bottom = if self.browsing() { crate::buttons::BAR } else { 320 };
        let (x, y, w, h) = place_in(c, STATUS_H, 240 - lane, bottom - STATUS_H);
        // Give the readings above a full-width map or profile room for 42 px digits.
        // Adjust shared row boundaries, so touch and drawing still agree on every custom grid.
        let top = cells.all().iter().find(|v| v.w == 6 && v.h >= 4 &&
            matches!(v.shows, Figure::Map | Figure::ClimbView | Figure::RouteView | Figure::MusicView)).map_or(0, |v| v.y);
        let shift = |row: u8| if row <= top { i32::from(row) * 17 } else { 0 };
        (x, y + shift(c.y), w, h + shift(c.y + c.h) - shift(c.y))
    }
    /// Where a cell can be read. A tall one at the bottom ends above what the unit has to say, so no number is cut in
    /// two. The map goes on behind it.
    pub(crate) fn clear_box(&self, cells: &Cells, c: &Cell) -> Box4 {
        let (x, y, w, h) = self.cell_box(cells, c);
        let room = self.strip().map_or(h, |s| s.1 - 2 - y);
        let short = c.shows != Figure::Map && (LEAST_H..h).contains(&room);
        (x, y, w, if short { room } else { h })
    }
    /// The same below the next turn, if that takes the top of its row: the readings keep their columns and touch targets.
    /// `None` if nothing is left.
    pub(crate) fn free_box(&self, cells: &Cells, c: &Cell, card: Option<&Card>) -> Option<Box4> {
        let mut b = self.clear_box(cells, c);
        if let Some(k) = card.filter(|k| !k.on_map && k.at.1 == b.1) {
            b.1 += k.at.3;
            b.3 -= k.at.3;
        }
        (b.3 > 0).then_some(b)
    }
    /// The page with the largest map.
    pub(crate) fn map_page(&self) -> usize {
        let room = |i: &usize| self.map_in(&self.cells_of(*i)).map_or(0, |b| b.2 * b.3);
        self.shown_pages().into_iter().rev().max_by_key(room).unwrap_or(0)
    }
    /// Where the map is: on this page, or else on the one with the largest.
    pub(crate) fn map_area(&self) -> Box4 {
        self.map_in(&self.cells()).or_else(|| self.map_in(&self.cells_of(self.map_page()))).unwrap_or((0, STATUS_H, 240, 300))
    }
    /// The map of this page, if it is large enough for its buttons.
    pub(crate) fn big_map(&self) -> Option<Box4> {
        self.map_in(&self.cells()).filter(|b| Controls::fits(*b))
    }
    /// The map of this page, if it can be moved with a finger. A small one leads to a larger one, if there is one.
    pub(crate) fn live_map(&self) -> Option<Box4> {
        self.big_map().or_else(|| self.map_in(&self.cells()).filter(|_| self.map_page() == self.at))
    }
    pub(crate) fn show_map(&mut self) {
        if self.live_map().is_none() {
            self.go_to(self.map_page());
        }
    }
    pub(crate) fn map_controls(&self, b: Box4) -> Controls {
        let away = self.look.is_some_and(|l| !l.whole || !self.on_way_map());
        Controls::new(b, away, self.map_expanded && !self.browsing(), self.strip().map(|s| s.1)).on_page(self.browsing(), self.on_way_map())
    }

    // ---- how it looks ----

    pub(crate) fn theme(&self) -> Theme {
        if self.settings.on(Setting::Night) { NIGHT } else { DAY }
    }

    #[inline(never)]
    pub(crate) fn draw_face(&mut self, c: &mut Canvas, th: &Theme, now: u32) {
        if !self.shown_pages().contains(&self.at) {
            self.go_to(self.map_page());
            self.dirty = false;
        }
        let stale = self.fix_at.is_none_or(|t| passed(now, t) > STALE_MS);
        let cells = self.cells();
        let values = self.values(&cells.figures());
        let card = self.card(now);
        for (cell, v) in cells.all().iter().zip(values) {
            let Some(b) = self.free_box(&cells, cell, card.as_ref()) else { continue };
            if cell.shows == Figure::Map {
                self.draw_map(c, th, b, stale, card.as_ref());
            } else {
                self.draw_cell(c, th, b, v);
            }
        }
        if self.big_map().is_none() {
            if let Some((m, _)) = &self.message {
                pill(c, &self.fonts, 120, 298, m, th.panel, th.panel_text);
            }
        }
        if let Some(k) = card {
            self.draw_card(c, th, k);
        }
        self.draw_behind(c, th);
        self.draw_status_bar(c, th, stale);
        if self.pages.is_empty() && !self.control {
            self.draw_alert(c, th);
        }
    }

    /// Everything but the map.
    pub(crate) fn draw_cell(&self, c: &mut Canvas, th: &Theme, b: Box4, v: (Figure, Value, &'static str)) {
        if !v.0.is_view() {
            return self.draw_field(c, th, b, v);
        }
        let (x, y, w, h) = b;
        plain(c, th, b, th.card);
        c.window(x + 1, y + 1, w - 2, h - 2, |c| match v.0 {
            Figure::ClimbView => self.draw_climb(c, th),
            Figure::RouteView => self.draw_route_view(c, th),
            Figure::LapList => self.draw_laps(c, th),
            Figure::MusicView => self.draw_player(c, th, self.drawn_at, None),
            _ => self.fonts.small.draw_centred(c, c.w / 2, c.h / 2 - 7, tr("Map"), th.card_dim),
        });
    }

    /// The time stands still because the rider does. It goes on by itself.
    pub(crate) fn auto_paused(&self) -> bool {
        self.ride.stage == Stage::Going && self.ride.standing && self.slowest() > 0.0
    }
    pub(crate) fn instead_of_the_time(&self) -> Option<String> {
        if let Some(p) = self.coming() {
            return Some(say!("Map {}%", p));
        }
        // A pause by hand stays until the rider ends it, one by the unit ends by itself. Beside the control centre, where one
        // chooses what to do about it, that is in words.
        let by_itself = self.control && self.auto_paused();
        let words = [(self.ride.stage == Stage::Paused, crate::bar::PAUSED), (by_itself, "AUTO-PAUSE"), (self.in_demo(), "DEMO"), (self.previewing(), "PREVIEW")];
        words.into_iter().find(|w| w.0).map(|w| tr(w.1).into())
    }

    /// The strip at the top: which page, the state of the ride with the clock, and what is connected.
    fn draw_status_bar(&self, c: &mut Canvas, th: &Theme, stale: bool) {
        let f = &self.fonts;
        c.rect(0, 0, 240, STATUS_H - 1, th.bar);
        c.rect(0, STATUS_H - 1, 240, 1, th.gap);
        for i in 0..3 {
            c.rect(7, 5 + i * 4, 12, 2, th.bar_text);
        }
        // The page one is on is a dash among dots.
        let pages = self.shown_pages();
        let apart = if pages.len() > 5 { 6 } else { 7 };
        let mut left = 27;
        for x in &pages {
            let on = *x == self.at;
            let w = if on { 11 } else { 4 };
            c.round_rect(left, 8, w, 4, 2, if on { th.card_accent } else { mix(th.bar, th.bar_dim, 16) });
            left += w + apart - 4;
        }
        let u = self.units();
        // A red dot while a ride is being kept.
        let mut dot = false;
        let (mid, text): (String, Color) = match self.instead_of_the_time() {
            Some(t) => (t, if self.coming().is_some() { th.card_accent } else { crate::theme::DARK }),
            None => {
                dot = self.by_hand() && self.recording();
                (self.local_time().map_or(String::new(), |t| u.clock(t)), th.bar_text)
            }
        };
        let special = text == crate::theme::DARK;
        let half = f.small.width(&mid) / 2 + if dot || special { 6 } else { 0 };
        let inks = Inks { ground: th.bar, ink: th.bar_text, dim: th.bar_dim };
        let end = self.draw_signs(c, th, inks, (left + 9 + 2 * half, 235), STATUS_H / 2, false, stale) - 5;
        // In the middle, or as near to it as the signs on either side allow. What is not the usual state stands out.
        let at = 120.max(left + 4 + half).min(end - half);
        if special {
            return self.draw_state(c, th, at, STATUS_H / 2, &mid);
        }
        if dot && self.auto_paused() {
            // Paused by itself.
            [0, 5].into_iter().for_each(|x| c.rect(at - half + x, 6, 3, 9, th.primary_ink()));
        } else if dot {
            c.disc((at - half + 4) as f32, 10.0, 3.6, th.card_accent);
        }
        f.small.draw_centred(c, at + if dot { 6 } else { 0 }, (STATUS_H - f.small.height) / 2, &mid, text);
    }

    // ---- the card with the next turn ----

    /// The next turn, or the way back to the route, if there is something to say now.
    pub(crate) fn card(&self, now: u32) -> Option<Card> {
        let th = self.theme();
        let notice = self.notice();
        let map = self.big_map();
        let (key, since) = self.hint?;
        // The next turn has nothing to do with a ride of last week.
        if self.hushed == Some(key.0) || self.other_way() {
            return None;
        }
        let fresh = passed(now, since) < CARD_MS;
        let u = self.units();
        let mut then = None;
        let (big, small, bg) = match notice {
            Notice::None => return None,
            Notice::WrongWay => (tr("Wrong way").into(), tr("Turn round").into(), th.alert),
            Notice::Bend(late) => {
                let b = self.bend.as_ref()?;
                // In round numbers, rather too slow than too fast.
                let v = libm::floorf((u.hourly(b.bend.speed()) + 1.5) / 5.0).max(1.0) * 5.0;
                (if b.ahead < 10.0 { tr("Now").into() } else { u.distance(b.ahead) }, say!("Slow to {} {}", v, u.kmh()), if late { th.alert } else { th.banner })
            }
            // The last stretch before it always counts.
            Notice::Turn(..) if map.is_none() && !fresh && key.1 < 2 => return None,
            Notice::Turn(i, d) => {
                let r = &self.guide()?.route;
                let cue = &r.cues[i];
                let road = match (cue.turn, cue.road.is_empty()) {
                    (Turn::Arrive, _) => match self.finder.way.as_ref().map(|w| &w.aim) {
                        Some(Aim::Place(_, name)) => crate::saved::place_name(name).into(),
                        Some(Aim::Start) => tr("Start of the route").into(),
                        Some(_) => tr("Back on the route").into(),
                        None => sense("Finish", "place").into(),
                    },
                    (Turn::Roundabout, true) => tr("Roundabout").into(),
                    (_, true) => String::new(),
                    _ => cue.road.clone(),
                };
                then = r.cues.get(i + 1).filter(|n| n.turn != Turn::Arrive && r.dist[n.point as usize] - r.dist[cue.point as usize] < 120.0).map(|n| n.turn);
                (u.distance(d), road, if self.on_a_way() { th.detour_banner } else { th.banner })
            }
            Notice::Off(d, _, was_on) => {
                let what = match (&self.finder.search, was_on) {
                    (Some(_), _) => "Looking for a way…",
                    (None, true) => "Off the route",
                    (None, false) if self.nav.as_ref().is_some_and(|n| n.seeks_start()) => "To the start",
                    (None, false) => "To the route",
                };
                (u.distance(d), tr(what).into(), if was_on { th.alert } else { th.panel })
            }
        };
        let f = &self.fonts;
        // A turn takes the full map width, including the compass position.
        // Leave the road visible on shallow maps by omitting the street name.
        let map = map.and_then(|b| self.map_controls(b).cue_area());
        let width = if self.behind.cars.is_some() { 240 - crate::behind::LANE_W } else { 240 };
        let room = map.map_or(width, |b| b.2);
        let compact = map.is_some_and(|b| b.3 < 175 || b.2 < 195);
        if room < 86 + f.text.width(&big) {
            then = None;
        }
        let space = room - 55 - if then.is_some() { 30 } else { 0 };
        let small = if compact && matches!(notice, Notice::Turn(..)) { String::new() } else { small };
        let big = f.small.fit(&big, space);
        let small = f.small.fit(&small, space);
        let h = if small.is_empty() { 44 } else { 54 };
        let at = map.map_or_else(|| self.beside_speed(room, h), |b| (b.0, b.1, room, h));
        let small = if at.3 < h && matches!(notice, Notice::Turn(..)) { String::new() } else { small };
        Some(Card { at, on_map: map.is_some(), big, small, bg, then })
    }

    /// A place for a card on a page of figures: as high up as it goes without covering the speed, or an alert.
    fn beside_speed(&self, w: i32, h: i32) -> Box4 {
        let cells = self.cells();
        let boxes = || cells.all().iter().map(|c| (c.shows, self.clear_box(&cells, c)));
        let end = self.strip().map_or(320, |s| s.1);
        let live_map = self.big_map().is_some();
        // First borrow room from figures, then try taller rows (including speed).
        // Keep enough for each reading, and never shrink a live map.
        for tall in [false, true] {
            for (_, (_, top, _, _)) in boxes() {
                if top + h <= end && boxes().all(|(f, (_, y, _, height))| {
                    y + height <= top || y >= top + h || (y == top && if tall {
                        height >= h + if f.is_view() { 60 } else { 70 } && !(f == Figure::Map && live_map)
                    } else {
                        height >= h + LEAST_H && f != Figure::Speed && !f.is_view()
                    })
                }) {
                    return (0, top, w, h);
                }
            }
        }
        // On very dense pages replace one complete row. Prefer a row
        // without the map or speed, including on irregular custom grids.
        let top = boxes().map(|(_, b)| b.1).filter(|&y| y + 50 <= end)
            .min_by_key(|&y| boxes().filter(|(_, b)| b.1 < y + 50 && b.1 + b.3 > y)
                .map(|(f, _)| match f { Figure::Speed => 100, Figure::Map => 200, _ => 1 }).sum::<i32>())
            .unwrap_or(STATUS_H);
        (0, top, w, 50)
    }

    #[inline(never)]
    fn draw_card(&self, c: &mut Canvas, th: &Theme, k: Card) {
        let f = &self.fonts;
        let ((x, y, w, h), ink) = (k.at, th.panel_text);
        c.rect(x, y, w, h, k.bg);
        c.window(x, y, w, h, |c| {
            let (ix, iy) = (22, h / 2);
            let notice = self.notice();
            let sign = match notice {
                Notice::Turn(..) => th.alert,
                Notice::Bend(false) => th.turn,
                _ => k.bg,
            };
            c.rect(0, 0, 44, h, sign);
            match notice {
                Notice::Turn(i, _) => {
                    let Some(n) = self.guide() else { return };
                    turn_sign(c, n.route.cues[i].turn, n.route.cues[i].exit, ix, iy, ink, f);
                }
                Notice::Bend(urgent) => {
                    let Some(b) = &self.bend else { return };
                    bend_sign(c, &self.bend_shape(&b.bend), ix as f32, iy as f32, 25.0, if urgent { ink } else { crate::theme::DARK });
                }
                Notice::WrongWay => icons::draw(c, Icon::UTurn, Size::Large, ix, iy, ink),
                Notice::Off(_, way, _) => arrow(c, ix as f32, iy as f32, way - self.view().up, ink),
                Notice::None => {}
            }
            let room = w - 55 - if k.then.is_some() { 30 } else { 0 };
            let t = if (h >= 52 || k.small.is_empty()) && f.title.width(&k.big) <= room {
                &f.title
            } else if f.text.width(&k.big) <= room { &f.text } else { &f.small };
            let road = if f.text.width(&k.small) <= room { &f.text } else { &f.small };
            let sub = if k.small.is_empty() { 0 } else { road.height };
            t.draw(c, 50, (h - t.height - sub) / 2, &k.big, ink);
            road.draw(c, 50, h - road.height - 2, &k.small, if matches!(notice, Notice::Bend(false)) { th.turn } else { ink });
            if let Some(t) = k.then {
                c.rect(w - 30, 6, 1, h - 12, mix(k.bg, ink, 15));
                icons::draw(c, t.into(), Size::Normal, w - 15, iy, ink);
            }
        });
    }

    // ---- the map ----

    #[inline(never)]
    fn draw_map(&mut self, c: &mut Canvas, th: &Theme, area: Box4, stale: bool, cue: Option<&Card>) {
        let (x0, y0, w, h) = area;
        let big = Controls::fits(area);
        let v = self.view();
        // Keep the original anchor for a narrow column under a temporary cue.
        let v = crate::render::View { anchor: P::new(v.anchor.x - x0 as f32, v.anchor.y - y0 as f32), ..v };
        let card = cue.filter(|k| k.on_map).map(|k| k.at);
        let controls = self.map_controls(area).with_cue(card.is_some());
        let first = card.map_or(6, |k| k.1 - y0 + k.3 + 6);
        let pills = if big { self.pills(stale) } else { Vec::new() };
        let mut avoid = Vec::new();
        if big {
            for (_, (x, y, w, h)) in controls.targets() {
                avoid.push(((x - x0) as f32, (y - y0) as f32, (x + w - x0) as f32, (y + h - y0) as f32));
            }
            if let Some((x, y, _, h)) = controls.ruler() {
                avoid.push(((x - x0) as f32, (y - y0) as f32, (x - x0 + 82) as f32, (y + h - y0) as f32));
            }
        } else {
            avoid.push(((w - 26) as f32, 0.0, w as f32, 26.0));
        }
        if let Some(k) = card {
            avoid.push(((k.0 - x0 - 2) as f32, 0.0, (k.0 - x0 + k.2 + 2) as f32, (k.1 - y0 + k.3 + 2) as f32));
        }
        if !pills.is_empty() {
            avoid.push((20.0, first as f32 - 2.0, w as f32 - 20.0, first as f32 + 22.0 * pills.len() as f32));
        }
        if let Some(p) = self.pos.map(|p| v.to_screen(p)) {
            avoid.push((p.x - 13.0, p.y - 16.0, p.x + 13.0, p.y + 13.0));
        }
        let moving = self.gesture_moved();
        let extras = Extras { labels: !moving, on: self.settings };
        let (pos, course) = (self.pos, self.course);
        // Another ride or route is shown by itself, without the one that is being followed.
        let about = crate::story::subject(&self.pages, &self.story, &self.goals);
        let (nav, way) = if about.is_some() { (&None, &None) } else { (&self.nav, &self.finder.way) };
        let trail = (!self.in_demo() && !self.previewing() && about.is_none()).then_some(&self.ride.trail[..]);
        let pin = if self.in_demo() || about.is_some() { None } else { self.pin };
        // The route and the way to somewhere, as they are drawn. While on another way, the route begins where that comes back to it.
        let route = nav.as_ref().map(|n| {
            let on = n.status().filter(|s| matches!(s.state, State::On | State::Finished));
            // Nothing of a loop has been ridden before somebody has set off on it.
            let ridden = on.filter(|_| n.begun());
            let along = way.as_ref().filter(|w| !matches!(w.aim, Aim::Place(..))).map_or(ridden.map(|s| s.along), |w| Some(w.joins));
            let (on, ridden) = (on.filter(|_| way.is_none()), ridden.filter(|_| way.is_none()));
            let turn = on.and_then(|s| s.next).filter(|x| n.route.cues[x.0].turn != Turn::Arrive).map(|x| n.route.cues[x.0].point as usize);
            Line { pts: &n.route.pts, dist: &n.route.dist, steep: &n.steep, along, snapped: ridden.map(|s| s.snapped), turn, color: th.route, mark: th.route_mark }
        });
        let other = way.as_ref().map(|w| {
            let s = w.nav.status().filter(|s| matches!(s.state, State::On | State::Finished));
            let turn = s.and_then(|s| s.next).filter(|x| w.nav.route.cues[x.0].turn != Turn::Arrive).map(|x| w.nav.route.cues[x.0].point as usize);
            Line { pts: &w.nav.route.pts, dist: &w.nav.route.dist, steep: &w.nav.steep, along: s.map(|s| s.along), snapped: s.map(|s| s.snapped), turn, color: if nav.is_none() { th.route } else { th.detour }, mark: th.route_mark }
        });
        if let Some(l) = other.as_ref().or(route.as_ref()) {
            keep_clear(&v, l, &mut avoid);
        }
        if let Some(pts) = about {
            crate::story::clear_of(&v, pts, &mut avoid);
        }
        let (thin, stops) = crate::trip::shown(&self.pages, &self.goals, &self.finder);
        let small = &self.fonts.small;
        let ridden = (self.settings.on(Setting::Ridden) && !self.in_demo()).then_some(&mut self.ridden);
        let overlay = |c: &mut Canvas| {
            if let Some(r) = ridden {
                r.draw(c, &v, th);
            }
            if let Some(t) = trail {
                draw_trail(c, &v, th, t, pos);
            }
            thin.iter().for_each(|l| draw_thin(c, &v, th, l));
            for l in [&route, &other].into_iter().flatten() {
                draw_route(c, &v, th, l);
            }
            if let Some(pts) = about {
                draw_story(c, &v, th, pts);
            }
            draw_stops(c, &v, th, small, &stops);
            if let Some(p) = pin {
                draw_pin(c, &v, th, p);
            }
            if let Some(p) = pos {
                draw_rider(c, &v, th, p, course, stale, self.reckon.active());
            }
        };
        let (map, fonts) = (&mut self.map, &self.fonts);
        let tiles = self.settings.on(Setting::Details);
        // A line between it and what is beside or below it.
        let gap = |v: i32| (v > 0) as i32;
        c.window(x0, y0, w, h, |c| {
            if v.mpp < crate::story::WIDEST {
                map.draw(c, &v, th, fonts, &avoid, extras, overlay);
            } else {
                c.clear(th.land);
                overlay(c);
            }
            if tiles {
                map.draw_grid(c, &v, th);
            }
            c.rect(w - 1, 0, gap(240 - x0 - w), h, th.gap);
            c.rect(0, h - 1, w, gap(320 - y0 - h), th.gap);
        });
        self.map.gauge(&mut self.gauges);
        self.gauges.mpp = v.mpp;
        if !big {
            map_controls::expand_mark(c, th, x0 + w - 14, y0 + 14);
            return;
        }
        if let Some((x, y, w, h)) = controls.ruler() {
            c.window(x, y, w, h, |c| self.scale_bar(c, th, h));
        }
        c.window(x0, y0, w, h, |c| {
            for (i, (t, bg, ink)) in pills.iter().enumerate() {
                let pick = |k: &Ink| match k {
                    Ink::Panel => th.panel,
                    Ink::Text => th.panel_text,
                    Ink::Accent => th.accent,
                    Ink::Alert => th.alert,
                };
                let top = first + i as i32 * 22;
                let left = controls.message_left(top, self.fonts.small.height + 4);
                let text = self.fonts.small.fit(t, w - left - GUTTER - 18);
                pill(c, &self.fonts, left + 11 + self.fonts.small.width(&text) / 2, top, &text, pick(bg), pick(ink));
            }
        });
        for (button, b) in controls.targets() {
            map_controls::draw(c, th, &self.fonts, b, button, self.settings.on(Setting::NorthUp), v.up);
        }
        dev::draw_overlay(c, &self.fonts, th, &self.settings, &self.meter, &self.gauges, &self.fix, y0 + first + 24);
    }

    /// Short lines over the map; the last one may be tapped (see `offers_map`).
    fn pills(&self, stale: bool) -> Vec<(String, Ink, Ink)> {
        let mut v = Vec::new();
        if let Some((m, _)) = &self.message {
            v.push((m.clone(), Ink::Panel, Ink::Text));
        } else if self.other_way() {
            // Where the rider is does not matter for it.
        } else if self.pos.is_none() {
            v.push((say!("Searching for GPS  {} satellites", self.fix.sats), Ink::Panel, Ink::Text));
        } else if self.reckon.active() {
            v.push((tr("GPS weak: estimated").into(), Ink::Panel, Ink::Text));
        } else if stale || self.fix.pos.is_none() {
            v.push((tr("GPS lost").into(), Ink::Alert, Ink::Text));
        }
        if self.offers_map() {
            v.push((tr("No map here: tap to get it").into(), Ink::Panel, Ink::Accent));
        }
        v
    }
    /// Whether the open map shows something other than what is being ridden.
    pub(crate) fn other_way(&self) -> bool {
        crate::story::subject(&self.pages, &self.story, &self.goals).is_some()
    }
    pub(crate) fn offers_map(&self) -> bool {
        self.progress.is_none() && (self.pos.is_some() || self.look.is_some()) && !self.map.maps.covers(self.view().centre)
    }
    /// Where the line that offers a map is.
    pub(crate) fn offer_y(&self, now: u32) -> i32 {
        let stale = self.fix_at.is_none_or(|t| passed(now, t) > STALE_MS);
        let first = self.card(now).filter(|k| k.on_map).map_or(self.map_area().1 + 6, |k| k.at.1 + k.at.3 + 6);
        first + 22 * (self.pills(stale).len() as i32 - 1) + 9
    }

    /// The heights ahead, in a cell: under the map, or wherever.
    fn draw_ahead(&self, c: &mut Canvas, th: &Theme) {
        let Some((n, p)) = self.followed().and_then(|n| Some((n, n.profile.as_ref()?))) else { return };
        let u = self.units();
        let along = n.status().map(|s| s.along);
        let (from, to) = self.stretch(n.route.length(), along.unwrap_or(0.0));
        let (w, h, f) = (c.w, c.h, &self.fonts);
        chart(c, th, p, (3, 14, w - 6, h - 17), from, to, along);
        let what = if from == 0.0 && to >= n.route.length() { tr("Total").into() } else { u.distance(to - from) };
        f.small.draw_right(c, w - 5, 1, &what, th.card_dim);
        if let Some(l) = self.climb_left().filter(|_| w > 130) {
            f.small.draw(c, 5, 1, &say!("{} to climb", u.height(l)), th.card_dim);
        }
    }

    fn scale_bar(&self, c: &mut Canvas, th: &Theme, bottom: i32) {
        let mpp = self.mpp;
        let u = self.units();
        // Round numbers in the rider's own units.
        let steps: [(f32, &str); 7] = if u.miles {
            [(60.96, "200 ft"), (152.4, "500 ft"), (402.3, "1/4 mi"), (804.7, "1/2 mi"), (1609.3, "1 mi"), (3218.7, "2 mi"), (8046.7, "5 mi")]
        } else {
            [(50.0, "50 m"), (100.0, "100 m"), (200.0, "200 m"), (500.0, "500 m"), (1000.0, "1 km"), (2000.0, "2 km"), (5000.0, "5 km")]
        };
        let (m, name) = steps.into_iter().find(|s| s.0 / mpp >= 28.0).unwrap_or(steps[6]);
        let (w, y) = ((m / mpp) as i32, bottom - 6);
        for (g, col) in [(1, th.halo), (0, th.label)] {
            c.rect(6 - g, y - g, w + 2 * g, 2 + 2 * g, col);
            c.rect(6 - g, y - 4 - g, 2 + 2 * g, 4 + 2 * g, col);
            c.rect(6 + w - 2 - g, y - 4 - g, 2 + 2 * g, 4 + 2 * g, col);
        }
        let l = self.map.name(&self.fonts, false, name);
        l.draw(c, (6.0 + w as f32 / 2.0).max(l.w as f32 / 2.0 + 2.0), y as f32 - 8.0, (0.0, 1.0), th.label, th.halo);
    }

    // ---- the figures ----

    /// One figure in its place, whatever kind it is.
    #[inline(never)]
    pub(crate) fn draw_field(&self, c: &mut Canvas, th: &Theme, b: Box4, (f, v, label): (Figure, Value, &'static str)) {
        let (x, y, w, h) = b;
        let grade = matches!(f, Figure::Grade | Figure::TopGrade);
        let percent = grade.then(|| format!("{}.{}", v.0, v.1).parse::<f32>().ok()).flatten();
        let step = percent.map_or(0, steepness);
        let (bg, ink, dim) = (th.grade_background(step), th.card_text, th.card_dim);
        plain(c, th, b, bg);
        if step >= 2 {
            c.rect(x, y, 4, h - 1, th.slope(step).0);
        }
        if f == Figure::RouteGraph {
            return c.window(x + 1, y + 1, w - 2, h - 2, |c| self.draw_ahead(c, th));
        }
        let mid = x + w / 2;
        let label_room = w - if f == Figure::Speed { 24 } else if grade { 8 } else { 5 };
        let label = tr(label);
        let text = &self.fonts.text;
        let t = if h >= 66 && text.width(label) <= label_room { text } else { &self.fonts.small };
        let ly = y + if h < 48 { 1 } else { 3 };
        let left = if grade { 6 } else { 6.min(((w - t.width(label)) / 2).max(2)) };
        t.draw(c, x + left, ly, &t.fit(label, label_room), dim);
        self.draw_trend(c, th, f, (x + w - 12, ly + t.height / 2));
        let top = ly + t.height;
        let room = y + h - if h < 48 { 1 } else { 2 } - top;
        if f.is_graph() && h >= 56 {
            return self.draw_graph(c, th, f, &v, (x + 4, top, w - 8, room));
        }
        if f == Figure::Street && v.0 != "--" {
            let t = if self.fonts.title.width(&v.0) <= w - 10 && room >= self.fonts.title.height { &self.fonts.title } else { &self.fonts.text };
            // A long name takes as many lines as there is room for.
            let lines = crate::arrange::wrap(t, &v.0, w - 10);
            let n = (lines.len() as i32).min((room / t.height).max(1));
            for (i, l) in lines.iter().take(n as usize).enumerate() {
                t.draw_centred(c, mid, top + (room - n * t.height) / 2 + i as i32 * t.height, &t.fit(l, w - 6), ink);
            }
            return;
        }
        // Keep the edge clear even when the field is just one third of a row.
        let inset = if grade { 4 } else { 0 };
        self.draw_value(c, (x + inset, top, w - inset, room), &v, ink);
    }

    /// Keep the decimal point (or the final colon in a time) on the same baseline as the reading.
    fn draw_value(&self, c: &mut Canvas, (x, y, w, h): Box4, v: &Value, ink: Color) {
        let digits = &self.fonts.digits;
        let sep = if v.0.contains(':') { ":" } else { crate::lang::point() };
        // In three columns a changing tenths digit must not shrink the whole speed reading.
        let tail_font = |i: usize| &digits[i.saturating_sub(if w <= 80 && i == 3 && v.0.len() > 1 { 2 } else { 1 })];
        let widths = |i: usize| {
            let tail = tail_font(i);
            (digits[i].width(&v.0), if v.1.is_empty() { 0 } else { tail.width(sep) + tail.width(&v.1) })
        };
        let i = (0..digits.len()).rev().find(|&i| digits[i].height <= h && widths(i).0 + widths(i).1 <= w - 6).unwrap_or(0);
        let (a, b) = widths(i);
        let (x, y) = (x + (w - a - b) / 2, y + (h - digits[i].height) / 2);
        digits[i].draw(c, x, y, &v.0, ink);
        if b > 0 {
            let tail = tail_font(i);
            let base = y + digits[i].height - tail.height;
            let gap = tail.draw(c, x + a, base, sep, ink);
            tail.draw(c, x + a + gap, base, &v.1, ink);
        }
    }

    /// Faster or slower than the average so far: a small arrow by the name of the speed.
    fn draw_trend(&self, c: &mut Canvas, th: &Theme, f: Figure, (x, y): (i32, i32)) {
        let r = &self.ride;
        if f != Figure::Speed || r.moving_ms < 60_000 || self.fix.speed_mps < 1.0 {
            return;
        }
        let k = self.fix.speed_mps / r.average().max(0.5);
        let (x, y) = (x as f32, y as f32);
        if k > 1.04 {
            c.shape(&[P::new(x, y - 4.0), P::new(x + 5.0, y + 4.0), P::new(x - 5.0, y + 4.0)], th.positive);
        } else if k < 0.96 {
            c.shape(&[P::new(x, y + 4.0), P::new(x + 5.0, y - 4.0), P::new(x - 5.0, y - 4.0)], th.card_dim);
        }
    }

    #[inline(never)]
    fn draw_graph(&self, c: &mut Canvas, th: &Theme, f: Figure, v: &Value, (x, y, w, h): Box4) {
        let s = &self.ride.samples;
        let one = |i: usize| match f {
            Figure::HeightGraph => s[i].height,
            Figure::HeartGraph => s[i].body.heart.map(f32::from),
            Figure::PowerGraph => s[i].body.watts.map(f32::from),
            _ => Some(s[i].mps),
        };
        // The value now, small, at the right; the curve below and beside it.
        let t = if v.1.is_empty() { v.0.clone() } else { format!("{}{}{}", v.0, crate::lang::point(), v.1) };
        let known = (0..s.len()).filter_map(one);
        let (low, high) = known.fold((f32::MAX, f32::MIN), |a, v| (a.0.min(v), a.1.max(v)));
        let vh = self.fonts.digits[1].height + 3;
        self.fonts.digits[1].draw_right(c, x + w - 2, y, &t, th.card_text);
        let (gy, gh) = (y + if h > 60 { vh } else { 0 }, h - if h > 60 { vh } else { 0 });
        if s.len() < 3 || high < low {
            self.fonts.small.draw(c, x + 2, y + 2, tr("Fills as you ride"), th.card_dim);
            return;
        }
        let (low, span) = match f {
            Figure::HeightGraph => (low, (high - low).max(20.0)),
            // Nobody's heart stands still: from somewhat below the lowest.
            Figure::HeartGraph => (low - 10.0, (high - low + 14.0).max(40.0)),
            Figure::PowerGraph => (0.0, high.max(100.0)),
            _ => (0.0, high.max(3.0)),
        };
        let line = th.card_accent;
        let fill = mix(th.card, line, 9);
        let n = s.len();
        // The newest at the right edge; a short ride does not stretch over the whole width.
        let per = (n.max(60) - 1) as f32 / (w - 1) as f32;
        let mut last: Option<P> = None;
        for i in 0..w {
            let k = n as f32 - 1.0 - (w - 1 - i) as f32 * per;
            if k < 0.0 {
                continue;
            }
            let Some(v) = one(k as usize) else { continue };
            let top = gy as f32 + 2.0 + (gh - 4) as f32 * (1.0 - (v - low) / span);
            c.rect(x + i, top as i32, 1, gy + gh - top as i32, fill);
            let p = P::new((x + i) as f32, top);
            if let Some(q) = last {
                c.line(q, p, 1.8, line, 32);
            }
            last = Some(p);
        }
        if f == Figure::SpeedGraph {
            let a = gy as f32 + 2.0 + (gh - 4) as f32 * (1.0 - self.ride.average() / span);
            (0..w / 6).for_each(|i| c.rect(x + i * 6, a as i32, 3, 1, th.card_dim));
        }
    }

    /// The part of the route that its profile shows.
    fn stretch(&self, total: f32, at: f32) -> (f32, f32) {
        let range = RANGES[self.range];
        if range == 0.0 || range >= total {
            (0.0, total)
        } else {
            let a = (at - range * 0.12).clamp(0.0, total - range);
            (a, a + range)
        }
    }

    // ---- the climb ----

    #[inline(never)]
    fn draw_climb(&self, c: &mut Canvas, th: &Theme) {
        let (f, u) = (&self.fonts, self.units());
        let (w, h) = (c.w, c.h);
        let Some((n, p)) = self.followed().and_then(|n| Some((n, n.profile.as_ref()?))) else {
            return f.small.draw_centred(c, w / 2, h / 2 - 7, &f.small.fit(tr(self.no_heights()), w - 6), th.card_dim);
        };
        let along = n.status().map(|s| s.along);
        let wide = w >= 200;
        let peek = self.peeked().is_some();
        let (title, from, to) = match self.climb_shown() {
            Some((i, x, _, _)) => {
                let cat = x.category();
                let cat = if cat.is_empty() || !wide { String::new() } else { say!(", category {}", cat) };
                (if wide { say!("Climb {} of {}{}", i + 1, p.climbs.len(), cat) } else { say!("Climb {}/{}", i + 1, p.climbs.len()) }, x.from, x.to)
            }
            None if !wide => (tr("No climb").into(), 0.0, n.route.length()),
            None => (if p.climbs.is_empty() { tr("No long climbs on this route").into() } else { tr("No more climbs").into() }, 0.0, n.route.length()),
        };
        let t = if wide && h >= 110 { &f.text } else { &f.small };
        let ink = if peek { th.card_accent } else { th.card_text };
        // Arrows where there are other climbs to look at: a tap on that half of the cell shows them.
        let (before, after) = (self.other_climb(-1).is_some(), self.other_climb(1).is_some());
        if (before || after) && w >= 100 {
            let y = 3.0 + t.height as f32 / 2.0;
            for (on, x, d) in [(before, 8.0, 5.0), (after, w as f32 - 8.0, -5.0)] {
                if on {
                    c.polyline(&[P::new(x + d, y - 5.5), P::new(x, y), P::new(x + d, y + 5.5)], 2.6, th.card_accent, 32);
                }
            }
            t.draw_centred(c, w / 2, 3, &t.fit(&title, w - 40), ink);
        } else {
            t.draw(c, 7, 3, &t.fit(&title, w - 14), ink);
        }
        let (top, foot) = (t.height + 6, if h >= 110 { 18 } else { 2 });
        // One that is only looked at is shown in its colours, also when it is behind.
        chart(c, th, p, (5, top, w - 10, h - top - foot), from, to, along.filter(|_| !peek));
        if foot > 2 {
            f.small.draw(c, 7, h - 17, &u.height(p.height(from)), th.card_dim);
            f.small.draw_right(c, w - 7, h - 17, &u.height(p.height(to)), th.card_dim);
            if wide {
                let at = along.unwrap_or(0.0);
                let long = u.distance(to - from);
                let what = if !peek { long } else if from > at { say!("{}, in {}", long, u.distance(from - at)) } else { say!("{}, done", long) };
                f.small.draw_centred(c, w / 2, h - 17, &f.small.fit(&what, w - 110), if peek { ink } else { th.card_dim });
            }
        }
    }

    // ---- the whole route ----

    #[inline(never)]
    fn draw_route_view(&self, c: &mut Canvas, th: &Theme) {
        let (f, u) = (&self.fonts, self.units());
        let (w, h) = (c.w, c.h);
        let Some((n, p)) = self.followed().and_then(|n| Some((n, n.profile.as_ref()?))) else {
            return f.small.draw_centred(c, w / 2, h / 2 - 7, &f.small.fit(tr(self.no_heights()), w - 6), th.card_dim);
        };
        let at = n.status().map(|s| s.along);
        let ahead: Vec<(usize, &crate::climbs::Climb)> = p.climbs.iter().enumerate().filter(|c| c.1.to > at.unwrap_or(0.0)).collect();
        // The climbs to come below it, if there is room for them.
        let list = if w >= 200 { (ahead.len() as i32).min((h - 100) / 22).max(0) } else { 0 };
        let end = h - if list > 0 { list * 22 + 5 } else { 0 };
        let (from, to) = self.stretch(n.route.length(), at.unwrap_or(0.0));
        let what = if from == 0.0 && to >= n.route.length() { tr("Total").into() } else { u.distance(to - from) };
        let right = f.small.width(&what) + 12;
        f.small.draw_right(c, w - 7, 3, &what, th.card_dim);
        f.small.draw(c, 7, 3, &f.small.fit(&n.route.name, w - 7 - right), th.card_dim);
        let foot = if end >= 90 { 18 } else { 2 };
        chart(c, th, p, (5, 20, w - 10, end - 20 - foot), from, to, at);
        if foot > 2 {
            // The ends in distance, as the heights are plain to see.
            f.small.draw(c, 7, end - 17, &u.length(from), th.card_dim);
            f.small.draw_right(c, w - 7, end - 17, &u.length(to), th.card_dim);
        }
        if list == 0 {
            return;
        }
        c.rect(7, end, w - 14, 1, mix(th.card, th.card_dim, 8));
        for (row, (i, x)) in ahead.iter().take(list as usize).enumerate() {
            let y = end + 3 + row as i32 * 22;
            let (fill, ink) = th.slope(steepness(x.average()).max(1));
            c.disc(16.0, y as f32 + 10.0, 8.0, fill);
            f.small.draw_centred(c, 16, y + 10 - f.small.height / 2, &format!("{}", i + 1), ink);
            f.small.draw(c, 30, y + 2, &format!("{}, {}", u.length(x.length()), crate::units::percent(crate::lang::num(x.average(), 0))), th.card_text);
            let to = x.from - at.unwrap_or(0.0);
            f.small.draw_right(c, w - 7, y + 2, &if to <= 0.0 { tr("now").into() } else { say!("in {}", u.distance(to)) }, th.card_dim);
        }
    }

    // ---- the laps ----

    #[inline(never)]
    fn draw_laps(&self, c: &mut Canvas, th: &Theme) {
        let (f, u) = (&self.fonts, self.units());
        let (w, h) = (c.w, c.h);
        let laps = &self.ride.laps;
        if laps.is_empty() {
            let (a, b) = match self.opt(Opt::AutoLap) {
                _ if w < 200 => ("No laps yet", ""),
                0 => ("New lap is in the control centre.", "Or let them come by themselves."),
                _ => ("The first lap", "is not over yet."),
            };
            f.small.draw_centred(c, w / 2, h / 2 - 16, &f.small.fit(tr(a), w - 6), th.card_dim);
            return f.small.draw_centred(c, w / 2, h / 2 + 2, tr(b), th.card_dim);
        }
        // In a narrow cell the number, the time and, if it fits, the speed.
        let wide = w >= 200;
        let speed = if u.miles { "MPH" } else { "KM/H" };
        let cols: &[(&str, i32)] = if wide {
            &[("LAP", 33), ("TIME", 99), (if u.miles { "MILES" } else { "KM" }, 163), (speed, 229)]
        } else if w >= 110 {
            &[("", 18), ("TIME", 70), (speed, 113)]
        } else {
            &[("", 18), ("TIME", 72)]
        };
        let (row_h, t) = if wide { (24, &f.text) } else { (17, &f.small) };
        cols.iter().for_each(|(t, x)| f.small.draw_right(c, *x, 3, tr(t), th.card_dim));
        let best = laps.iter().map(|l| l.average()).fold(0.0, f32::max);
        for (row, (i, l)) in laps.iter().enumerate().rev().take(((h - 22) / row_h).max(1) as usize).enumerate() {
            let y = 20 + row as i32 * row_h;
            if row > 0 && wide {
                c.rect(7, y, w - 14, 1, mix(th.card, th.card_dim, 8));
            }
            let ink = if l.average() == best && laps.len() > 1 { th.card_accent } else { th.card_text };
            let (time, v) = (span(l.moving_ms), num(u.hourly(l.average()), 1));
            let cells = if wide { alloc::vec![format!("{}", i + 1), time, num(l.metres / u.long(), 1), v] } else { alloc::vec![format!("{}", i + 1), time, v] };
            for (s, (_, x)) in cells.iter().zip(cols) {
                t.draw_right(c, *x, y + 1, s, ink);
            }
        }
    }

    // ---- what the unit has to say ----

    /// One strip over the lowest row of the page: a lap, a reminder, a question. The rest stays in view and in reach.
    pub(crate) fn draw_alert(&self, c: &mut Canvas, th: &Theme) {
        let Some(a) = &self.alert else { return };
        let f = &self.fonts;
        let (x, y, w, h) = a.at();
        let (bg, ink) = (th.banner, th.panel_text);
        let dim = mix(bg, ink, 26);
        c.rect(x - 2, y - 2, w + 4, h + 4, th.halo);
        let (end, on_end) = match a.icon {
            Icon::Bottle => (th.turn, crate::theme::DARK),
            _ => (th.card_accent, th.card),
        };
        c.rect(x, y, w, h, bg);
        if a.ask.is_none() {
            c.rect(x, y, STRIP_END, h, end);
        }
        if let Some(l) = a.lap {
            let u = self.units();
            f.small.draw_centred(c, x + STRIP_END / 2, y + 3, tr("LAP"), on_end);
            self.draw_value(c, (x, y + 17, STRIP_END, h - 19), &Value(format!("{}", a.number), String::new()), on_end);
            let tenth = |v: f32| {
                let v = libm::roundf(v * 10.0) as u32;
                Value(format!("{}", v / 10), format!("{}", v % 10))
            };
            let speed = u.hourly(l.average());
            let cells = [("TIME", Value(span(l.moving_ms), String::new()), 70), (if u.miles { "MILES" } else { "KM" }, tenth(l.metres / u.long()), 54), (if u.miles { "MPH" } else { "KM/H" }, tenth(speed), 62)];
            let mut at = x + STRIP_END + 1;
            for (i, (name, v, wide)) in cells.iter().enumerate() {
                if i > 0 {
                    c.rect(at, y + 8, 1, h - 16, mix(bg, ink, 7));
                }
                f.small.draw_centred(c, at + wide / 2, y + 3, tr(name), dim);
                self.draw_value(c, (at, y + 17, *wide, h - 19), v, ink);
                at += wide;
            }
            // Faster or slower than the lap before.
            if let Some(b) = a.number.checked_sub(2).and_then(|i| self.ride.laps.get(i)) {
                let (k, tx, ty) = (l.average() / b.average().max(0.5), (at - 7) as f32, (y + 10) as f32);
                if k > 1.02 {
                    c.shape(&[P::new(tx, ty - 4.0), P::new(tx + 4.5, ty + 3.5), P::new(tx - 4.5, ty + 3.5)], th.accent);
                } else if k < 0.98 {
                    c.shape(&[P::new(tx, ty + 4.0), P::new(tx + 4.5, ty - 3.5), P::new(tx - 4.5, ty - 3.5)], dim);
                }
            }
            return;
        }
        let left = if a.ask.is_some() { x + 12 } else { x + STRIP_END + 11 };
        if a.phone.is_some() {
            if a.acts {
                for (b, name, fill, ink) in [(DECLINE, "Decline", th.alert, th.panel_text), (ANSWER, "Answer", th.positive, th.card)] {
                    c.rect(b.0, b.1, b.2, b.3, fill);
                    f.text.draw_centred(c, b.0 + b.2 / 2, b.1 + (b.3 - f.text.height) / 2, tr(name), ink);
                }
            }
            let h = if a.acts { STRIP.3 } else { h };
            icons::draw(c, a.icon, Size::Large, x + STRIP_END / 2, y + 23, on_end);
            if a.rings() && f.title.width(&a.title) <= STRIP_ROOM && f.with(&f.title).plain(&a.title) {
                // Who it is: nobody has to read more than that.
                f.title.draw(c, left, y + (h - f.title.height) / 2, &a.title, ink);
                return;
            }
            let lines = a.lines.iter().map(|l| (l, &f.text)).chain((!a.line.is_empty()).then_some((&a.line, &f.small)));
            let all = f.text.height + lines.clone().map(|l| l.1.height).sum::<i32>();
            let mut at = y + (h - all) / 2;
            f.mixed().draw(c, left, at, &a.title, ink);
            at += f.text.height;
            for (l, t) in lines {
                f.with(t).draw(c, left, at, l, dim);
                at += t.height;
            }
            return;
        }
        let top = y + (h - f.text.height - f.small.height - 1) / 2;
        f.text.draw(c, left, top, &a.title, ink);
        f.small.draw(c, left, top + f.text.height + 1, &a.line, dim);
        if a.ask.is_none() {
            return icons::draw(c, a.icon, Size::Large, x + STRIP_END / 2, y + h / 2, on_end);
        }
        let b = ASK_YES;
        // The strip is dark by day and by night.
        c.rect(b.0, y, b.2, h, th.card_accent);
        f.text.draw_centred(c, b.0 + b.2 / 2, y + (h - f.text.height) / 2, tr(a.ask.map_or("", |x| x.yes())), th.card);
        let (cx, cy) = ((b.0 + b.2 + x + w) as f32 / 2.0, (y + h / 2) as f32);
        for k in [-1.0, 1.0] {
            c.line(P::new(cx - 5.0, cy - 5.0 * k), P::new(cx + 5.0, cy + 5.0 * k), 2.0, dim, 32);
        }
    }

    /// What a tap on the card with the next turn leads to.
    pub(crate) fn card_page(&self) -> Page {
        if matches!(self.notice(), Notice::Turn(..)) { Page::Turns } else { Page::Route }
    }
}

/// Something to say for a few seconds: a lap, a reminder, the end of a ride, a question, a message.
#[derive(Clone)]
pub(crate) struct Alert {
    pub icon: Icon,
    pub title: String,
    pub line: String,
    /// What somebody has written, in lines that fit.
    pub lines: Vec<String>,
    /// The lap that is over, and which one it was. It says so in figures instead.
    pub lap: Option<Lap>,
    pub number: usize,
    /// Something that can be done about it at once.
    pub ask: Option<crate::ui::Ask>,
    /// It comes from the iPhone, which knows it by this number.
    pub phone: Option<u32>,
    /// A call that can be answered and declined, with the buttons for that.
    pub acts: bool,
    pub since: u32,
}
impl Alert {
    /// Where it is: over the lowest row of the grid, or two of them, so that nothing else is cut in two.
    pub fn at(&self) -> Box4 {
        let (x, y, w, h) = STRIP;
        if self.lines.len() > 1 || self.acts { (x, y - ROW_H, w, h + ROW_H) } else { STRIP }
    }
    /// Somebody calls just now.
    pub fn rings(&self) -> bool {
        self.phone.is_some() && self.lines.is_empty()
    }
}
/// A row of the grid.
const ROW_H: i32 = 50;
pub(crate) const STRIP: Box4 = (4, 272, 232, 46);
/// Lines of a message, below the name.
pub(crate) const STRIP_LINES: usize = 3;
const STRIP_END: i32 = 45;
/// How long the words in it may be.
pub(crate) const STRIP_ROOM: i32 = STRIP.2 - STRIP_END - 17;
pub(crate) const ASK_YES: Box4 = (127, STRIP.1, 72, STRIP.3);
/// What is left for the words beside an answer.
pub(crate) const ASK_ROOM: i32 = ASK_YES.0 - STRIP.0 - 18;
/// What can be done about a call, each right above its button.
pub(crate) const DECLINE: Box4 = (STRIP.0, STRIP.1, 114, STRIP.3);
pub(crate) const ANSWER: Box4 = (STRIP.0 + 118, STRIP.1, 114, STRIP.3);

enum Ink {
    Panel,
    Text,
    Accent,
    Alert,
}

/// The heights between two places on the route, coloured by gradient; what has been ridden is grey.
pub(crate) fn chart(c: &mut Canvas, th: &Theme, p: &Profile, (x0, y0, w, h): (i32, i32, i32, i32), from: f32, to: f32, along: Option<f32>) {
    let step = (to - from) / w as f32;
    let heights: Vec<f32> = (0..=w).map(|i| p.height(from + step * i as f32)).collect();
    let (low, high) = heights.iter().fold((f32::MAX, f32::MIN), |a, h| (a.0.min(*h), a.1.max(*h)));
    // Small bumps should not look like the Alps.
    let span = (high - low).max((to - from) * 0.012).max(25.0);
    let flat = mix(th.card, th.card_dim, 14);
    let done = mix(th.card, th.card_dim, 24);
    let mut color = flat;
    for i in 0..w {
        let d = from + step * (i as f32 + 0.5);
        let ridden = along.is_some_and(|a| d < a);
        // Pieces a few pixels wide, so that one can tell the colours apart.
        if i % 4 == 0 {
            let s = steepness(p.grade(d + step * 1.5));
            color = if s == 0 { flat } else { th.slope(s).0 };
            if s != 0 {
                color = mix(th.card, color, if th.night { 21 } else { 27 });
            }
        }
        let y = (h - 5) as f32 * (heights[i as usize] - low) / span;
        let top = y0 + h - 4 - y as i32;
        c.rect(x0 + i, top, 1, y0 + h - top, if ridden { done } else { color });
        c.rect(x0 + i, top - 1, 1, 2, if ridden { th.card_dim } else { th.card_text });
    }
    if let Some(a) = along.filter(|a| *a >= from - 1.0 && *a <= to) {
        let i = (((a - from) / step) as i32).clamp(0, w - 1);
        let y = y0 + h - 4 - ((h - 5) as f32 * (heights[i as usize] - low) / span) as i32;
        c.rect(x0 + i, y0, 1, h, th.card_text);
        c.disc((x0 + i) as f32, y as f32, 5.0, th.card);
        c.disc((x0 + i) as f32, y as f32, 3.8, th.card_accent);
    }
}

pub(crate) fn pill(c: &mut Canvas, f: &Fonts, cx: i32, y: i32, s: &str, bg: Color, ink: Color) {
    let s = f.small.fit(s, 196);
    let w = f.small.width(&s);
    c.rect(cx - w / 2 - 7, y, w + 14, f.small.height + 4, bg);
    f.small.draw(c, cx - w / 2, y + 2, &s, ink);
}

/// The arrow straight on, turned to any angle, 0 pointing up. It has the shape of `velo_straight`.
fn arrow(c: &mut Canvas, x: f32, y: f32, angle: f32, ink: Color) {
    let (s, k) = sin_cos_deg(angle);
    let at = |(dx, dy): (f32, f32)| P::new(x + dx * k - dy * s, y + dx * s + dy * k);
    c.shape(&[(-2.5, 17.0), (-2.5, -4.5), (-11.0, -4.5), (0.0, -17.5), (11.0, -4.5), (2.5, -4.5), (2.5, 17.0)].map(at), ink);
}

/// A bend as it is, with an arrowhead where it leads out.
fn bend_sign(c: &mut Canvas, shape: &[P], x: f32, y: f32, size: f32, ink: Color) {
    let at = |p: &P| P::new(x + p.x * size, y + p.y * size);
    let (Some(last), Some(before)) = (shape.last(), shape.len().checked_sub(4).map(|i| &shape[i])) else { return };
    let body = &shape[..shape.len() - 2];
    body.windows(2).for_each(|w| c.line(at(&w[0]), at(&w[1]), 5.0, ink, 32));
    let (dx, dy) = (last.x - before.x, last.y - before.y);
    let l = crate::raster::root(dx * dx + dy * dy).max(1e-3);
    let (dx, dy, tip) = (dx / l, dy / l, at(last));
    let out = |f: f32, side: f32| P::new(tip.x + dx * f - dy * side, tip.y + dy * f + dx * side);
    c.shape(&[out(5.0, 0.0), out(-5.5, 8.0), out(-5.5, -8.0)], ink);
}

/// The sign for a turn. A roundabout says which exit it is.
fn turn_sign(c: &mut Canvas, t: Turn, exit: u8, x: i32, y: i32, ink: Color, f: &Fonts) {
    icons::draw(c, t.into(), Size::Large, x, y, ink);
    if t == Turn::Roundabout && exit > 0 {
        // The middle of its ring lies above that of the sign.
        let t = &f.digits[1];
        t.draw_centred(c, x, y - 3 - t.height / 2, &format!("{exit}"), ink);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::setup::page_idea;

    #[test]
    fn the_cells_fill_the_page() {
        for i in 0..crate::setup::PAGE_IDEAS.len() {
            let c = page_idea(i).cells;
            for (top, h) in [(20, 300), (26, 246), (0, 31)] {
                let b: Vec<Box4> = c.all().iter().map(|c| place_in(c, top, 240, h)).collect();
                assert_eq!(b.iter().map(|b| b.2 * b.3).sum::<i32>(), 240 * h);
            }
        }
    }

    /// Neither what the unit has to say nor the next turn covers a part of a reading: all of it is seen, or nothing.
    #[test]
    fn messages_and_turns_cut_no_reading_in_two() {
        let mut a = App::new(alloc::vec![], None);
        a.pages.clear();
        a.tell(Icon::Bottle, "Time to refuel", String::new(), crate::sound::Sound::Note, 0);
        assert!(a.alert_shown());
        let mut pages: Vec<Cells> = (0..crate::setup::PAGE_IDEAS.len()).map(|i| page_idea(i).cells).collect();
        // Every way to divide six rows, with one to three cells beside each other and a view or a map in turn.
        let shows = [Figure::Speed, Figure::Distance, Figure::Time, Figure::ClimbView, Figure::Grade, Figure::Map, Figure::Climbed, Figure::HeartGraph, Figure::MusicView];
        for cut in 0..32u32 {
            for shift in 0..shows.len() {
                let (mut rows, mut tall, mut n) = (Vec::new(), 1u8, shift);
                for i in 0..6 {
                    if i < 5 && cut >> i & 1 == 0 {
                        tall += 1;
                        continue;
                    }
                    let cells: Vec<Figure> = (0..1 + (n + i) % 3).map(|k| shows[(n + k) % shows.len()]).collect();
                    n += cells.len();
                    rows.push((core::mem::replace(&mut tall, 1), cells));
                }
                pages.push(Cells::rows(&rows.iter().map(|(h, f)| (*h, &f[..])).collect::<Vec<_>>()));
            }
        }
        // The usual strip, and the tall one of a long message.
        let short = a.alert.take().unwrap();
        let long = Alert { icon: Icon::Message, title: "Anna".into(), line: String::new(), lines: alloc::vec!["Hello".into(); STRIP_LINES], lap: None, number: 0, ask: None, phone: Some(1), acts: false, since: 0 };
        let call = Alert { icon: Icon::Call, lines: Vec::new(), acts: true, ..long.clone() };
        for cells in pages {
            a.try_page(DataPage::new(cells));
            let cells = a.cells();
            for message in [&long, &call, &short] {
                a.alert = Some(message.clone());
                let end = a.strip().unwrap().1 - 2;
                for (f, (_, y, _, h)) in cells.all().iter().map(|c| (c.shows, a.clear_box(&cells, c))) {
                    assert!(f == Figure::Map || y + h <= end || y >= end, "{f:?} at {y}, {h} high, over {end}, in {cells:?}");
                }
            }
            let boxes: Vec<_> = cells.all().iter().map(|c| (c.shows, a.clear_box(&cells, c))).collect();
            // On a map the turn has a place of its own.
            if a.big_map().is_some() {
                continue;
            }
            for h in [44, 54] {
                let (_, top, _, h) = a.beside_speed(240, h);
                assert!(top + h <= STRIP.1);
                for (f, (_, y, _, tall)) in &boxes {
                    let rest = y + tall - top - h;
                    assert!(*f == Figure::Map || y + tall <= top || *y >= top + h || *y == top && (rest <= 0 || rest >= LEAST_H), "{f:?} at {y}, {tall} high, under a turn at {top}, in {cells:?}");
                }
            }
        }
    }
}
