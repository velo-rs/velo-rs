//! A ride that is over, to look at: its way on the map, its figures, its heights, its laps, in this order. The rides are FIT
//! files, of this firmware or of any other. A saved route looks the same before one rides it, and the map of either can be
//! moved and zoomed like the one on the way.
use crate::dev::Settings;
use crate::faces::chart;
use crate::fit::{Both, Story};
use crate::geo::{Pt, Rect};
use crate::net::Request;
use crate::pages::{head, row, Act, Kind, Open, Page, Row};
use crate::raster::{Canvas, Color, P};
use crate::render::{draw_story, Extras, View};
use crate::route::Route;
use crate::theme::Theme;
use crate::ui::{App, Look};
use crate::units::{span, Units};
use alloc::{format, string::String, vec, vec::Vec};

/// Farther out than this the map has nothing to show.
pub(crate) const WIDEST: f32 = 420.0;

pub(crate) type Picture = ((i32, bool, u32), Vec<Color>);

pub(crate) struct Told {
    pub name: String,
    pub what: Result<alloc::boxed::Box<Story>, String>,
    profile: Option<crate::climbs::Profile>,
    length: f32,
    /// The picture of it, once drawn: how high it is, whether for the night, which maps were there, and its pixels.
    /// The page can be moved up and down without drawing the map each time.
    picture: Option<Picture>,
}

impl App<'_> {
    /// Asks for what the open page needs.
    pub(crate) fn look_at_ride(&mut self, p: &Page) {
        let (n, ask) = match p {
            Page::RideFile(n) => (n, Request::Story(n.clone())),
            Page::RouteFile(n) => (n, Request::LookAtRoute(n.clone())),
            _ => return,
        };
        if !self.story.as_ref().is_some_and(|s| s.name == *n) {
            self.story = None;
            self.send(ask);
        }
    }
    pub(crate) fn on_story(&mut self, name: String, what: Result<alloc::boxed::Box<Story>, String>) {
        let route = what.as_ref().ok().filter(|s| s.ridden.pts.len() > 1).map(|s| Route::new(String::new(), s.ridden.pts.clone(), s.ridden.ele.clone(), vec![]));
        let (profile, length) = route.map_or((None, 0.0), |r| (crate::climbs::Profile::new(&r), r.length()));
        self.story = Some(Told { name, what, profile, length, picture: None });
        self.mark_anew();
        self.dirty = true;
    }

    /// Copies what the stock firmware has recorded.
    pub fn take_rides(&mut self) {
        self.send(Request::TakeRides(self.ahead()));
    }

    /// Opens the page of a ride, from anywhere.
    pub fn show_ride(&mut self, name: String) {
        self.back(true);
        self.open_page(Page::Rides);
        self.open_page(Page::RideFile(name));
    }

    /// The page of a ride: its way, its figures, its laps. What it is mostly opened for fits on the first screen.
    pub(crate) fn story_rows(&self, v: &mut Vec<Row>, s: &Story, again: Row) {
        let u = self.units();
        self.picture_row(v);
        let all = figures(s, &u);
        let (first, rest) = all.split_at(2.min(all.len()));
        v.extend(grid(first));
        self.heights_row(v);
        v.push(again);
        v.extend(grid(rest));
        if s.laps.len() > 1 {
            v.push(head("Laps"));
            v.push(row("Lap", "", Kind::Lap(lap_heads(&u)), Act::None));
            v.extend(laps(s, &u).into_iter().take(60).map(|[n, more @ ..]| row(&n, "", Kind::Lap(more), Act::None)));
        }
    }
    /// The way on the map; it opens a larger one.
    pub(crate) fn picture_row(&self, v: &mut Vec<Row>) {
        if self.story.as_ref().and_then(|t| t.what.as_ref().ok()).is_some_and(|s| s.ridden.pts.len() > 1) {
            v.push(row("Map", "", Kind::Picture(crate::pages::PICTURE_H), Act::Open(Page::WayMap)));
        }
    }
    pub(crate) fn heights_row(&self, v: &mut Vec<Row>) {
        if self.story.as_ref().is_some_and(|t| t.profile.is_some()) {
            v.push(row("", "", Kind::Heights, Act::None));
        }
    }

    // ---- the map of a way ----

    /// All of the way that the open map is about, or of the one that is being followed. The scale to go back to is the one before.
    pub(crate) fn see_way(&mut self) {
        let (_, _, w, h) = self.map_area();
        let Some((centre, mpp)) = self.whole_way().map(|p| fit(p, (w - 30).max(40), (h - 40).max(40))) else { return };
        self.whole = Some(self.whole.unwrap_or(self.mpp));
        self.set_scale(mpp);
        self.look = Some(Look { centre, up: 0.0, touched: self.now, whole: true });
    }
    fn whole_way(&self) -> Option<&[Pt]> {
        subject(&self.pages, &self.story, &self.goals).or_else(|| self.followed().map(|n| &n.route.pts[..]))
    }
    /// A map can be zoomed out until all of the way is on it.
    pub(crate) fn widest(&self) -> f32 {
        let all = self.whole.and_then(|_| self.whole_way()).map(|p| fit(p, 200, 200).1);
        all.unwrap_or(0.0).max(crate::ui::WIDEST)
    }
    pub(crate) fn on_way_map(&self) -> bool {
        self.pages.last().is_some_and(|o| matches!(o.page, Page::WayMap))
    }
    pub(crate) fn way_map_open(&self) -> bool {
        self.pages.iter().any(|o| matches!(o.page, Page::WayMap))
    }

    /// Draws the way of the ride on the map, for `draw_way`. Before the page, as the map has to be free for it.
    pub(crate) fn prepare_story(&mut self, th: &Theme) {
        let Some(o) = self.pages.last() else { return };
        let (w, h) = match &o.page {
            Page::Plan | Page::RideFile(_) | Page::RouteFile(_) => (228, crate::pages::PICTURE_H),
            _ => return,
        };
        let night = self.settings.on(crate::dev::Setting::Night);
        let key = (h, night, self.maps_of);
        let (picture, pts) = if matches!(o.page, Page::Plan) {
            let Some(choice) = &mut self.goals.choice else { return };
            let Some(Ok(r)) = &choice.ways[choice.chosen] else { return };
            (&mut choice.picture, &r.pts)
        } else {
            let Some(t) = &mut self.story else { return };
            let Some(s) = t.what.as_ref().ok() else { return };
            (&mut t.picture, &s.ridden.pts)
        };
        if pts.len() < 2 || picture.as_ref().is_some_and(|p| p.0 == key) {
            return;
        }
        let mut px = Vec::new();
        *picture = None;
        if crate::memory::exactly(&mut px, (w * h) as usize).is_err() {
            return;
        }
        px.resize((w * h) as usize, th.land);
        let v = whole(pts, w, h);
        {
            let mut c = Canvas::new(&mut px, w as usize, h as usize);
            let extras = Extras { labels: true, on: Settings::none() };
            let line = |c: &mut Canvas| draw_story(c, &v, th, pts);
            let mut avoid = Vec::new();
            clear_of(&v, pts, &mut avoid);
            if v.mpp < WIDEST { self.map.draw(&mut c, &v, th, &self.fonts, &avoid, extras, line) } else { line(&mut c) }
        }
        *picture = Some((key, px));
    }
    pub(crate) fn draw_way(&self, c: &mut Canvas, th: &Theme, (y, h): (i32, i32), selected: bool) {
        let picture = if self.pages.last().is_some_and(|o| matches!(o.page, Page::Plan)) {
            self.goals.choice.as_ref().and_then(|c| c.picture.as_ref())
        } else {
            self.story.as_ref().and_then(|s| s.picture.as_ref())
        };
        let Some((_, px)) = picture.filter(|p| p.0 .0 == h) else { return };
        let w = px.len() as i32 / h;
        let x = (240 - w) / 2;
        for i in 0..h {
            let to = c.row(y + i, x, x + w);
            let from = (i * w) as usize;
            to.copy_from_slice(&px[from..from + to.len()]);
        }
        if selected {
            c.rect(x + 12, y + h - 3, w - 24, 3, th.accent);
        }
    }
    pub(crate) fn draw_heights(&self, c: &mut Canvas, th: &Theme, (x, y, w, h): (i32, i32, i32, i32)) {
        c.rect(x, y, w, h, th.panel);
        let Some(t) = &self.story else { return };
        if let Some(p) = &t.profile {
            let mut paint = th.clone();
            (paint.card, paint.card_dim, paint.card_text) = (th.panel, th.panel_dim, th.panel_text);
            chart(c, &paint, p, (x + 9, y + 8, w - 18, h - 16), 0.0, t.length, None);
        }
    }
}

/// The figures of a ride, those that belong together side by side: first what it was, then how, then the rider.
pub fn figures(s: &Story, u: &Units) -> Vec<Vec<(&'static str, String)>> {
    let r = &s.ridden;
    let some = |name, on: bool, t: String| on.then_some((name, t));
    let high = s.heights.map(|h| h.1);
    let both = |v: Both, unit: &str, names: [&'static str; 2]| {
        let (a, b) = v.unzip();
        [a.map(|a| (names[0], format!("{a:.0} {unit}"))), b.map(|b| (names[1], format!("{b:.0} {unit}")))]
    };
    let warm = s.celsius.map(|(a, b)| {
        let (a, b) = (u.degrees(a as f32), u.degrees(b as f32));
        ("Temperature", if a == b { format!("{a:.0}°") } else { format!("{a:.0}° to {b:.0}°") })
    });
    let all = [
        [Some(("Distance", u.length(r.metres))), Some(("Riding time", span(r.moving_ms)))],
        [Some(("Average speed", u.speed(r.metres / seconds(r.moving_ms)))), Some(("Climbed", u.height(r.climbed)))],
        [some("Max speed", s.fastest > 0.0, u.speed(s.fastest)), some("Elapsed time", s.elapsed_ms > r.moving_ms.saturating_add(60_000), span(s.elapsed_ms))],
        [high.map(|h| ("Highest point", u.height(h))), some("Descended", s.descended > 0.0, u.height(s.descended))],
        both(s.heart, "bpm", ["Heart rate", "Max heart rate"]),
        both(s.watts, "W", ["Power", "Max power"]),
        both(s.cadence, "rpm", ["Cadence", "Max cadence"]),
        [some("Energy", s.kcal > 0, format!("{} kcal", s.kcal)), warm],
    ];
    all.into_iter().map(|g| g.into_iter().flatten().collect::<Vec<_>>()).filter(|g| !g.is_empty()).collect()
}
/// The same as rows of a page, two in each.
pub(crate) fn grid(all: &[Vec<(&'static str, String)>]) -> Vec<Row> {
    let pair = |g: &Vec<(&'static str, String)>| {
        let (n, t) = g.first().cloned().unwrap_or_default();
        let (more, value) = g.get(1).cloned().unwrap_or_default();
        row(n, t, Kind::Pair(more, value), Act::None)
    };
    all.iter().map(pair).collect()
}
/// What the columns of the laps mean: how far, how long, how fast, and how much uphill.
pub fn lap_heads(u: &Units) -> [String; 4] {
    let (far, up) = if u.miles { ("mi", "ft") } else { ("km", "m") };
    [far.into(), "Time".into(), u.kmh().into(), format!("Up {up}")]
}
/// The laps: the number of each, and these four.
pub fn laps(s: &Story, u: &Units) -> Vec<[String; 5]> {
    let bare = |t: String| t.split(' ').next().unwrap_or_default().into();
    let far = |m: f32| format!("{:.1}", m / if u.miles { 1609.344 } else { 1000.0 });
    s.laps.iter().enumerate().map(|(i, l)| [format!("{}", i + 1), far(l.metres), span(l.moving_ms), bare(u.speed(l.metres / seconds(l.moving_ms))), bare(u.height(l.climbed))]).collect()
}
fn seconds(ms: u32) -> f32 {
    (ms as f32 / 1000.0).max(1.0)
}

/// The way that the open map is about, unless it is the one that is being followed: that of a ride or of a saved route, or one
/// that was looked for.
pub(crate) fn subject<'a>(pages: &[Open], story: &'a Option<Told>, goals: &'a crate::goals::Goals) -> Option<&'a [Pt]> {
    let [.., below, Open { page: Page::WayMap, .. }] = pages else { return None };
    let pts = match below.page {
        Page::Plan => goals.choice.as_ref().and_then(|c| c.ways[c.chosen].as_ref()?.as_ref().ok()).map(|r| &r.pts)?,
        Page::RideFile(_) | Page::RouteFile(_) => &story.as_ref()?.what.as_ref().ok()?.ridden.pts,
        _ => return None,
    };
    (pts.len() > 1).then_some(pts)
}
/// The middle of these points, and the scale at which all of them have room.
pub(crate) fn fit(pts: &[Pt], w: i32, h: i32) -> (Pt, f32) {
    let mut r = Rect::EMPTY;
    pts.iter().for_each(|p| r.add(*p));
    let centre = Pt::new(((r.x0 as i64 + r.x1 as i64) / 2) as i32, ((r.y0 as i64 + r.y1 as i64) / 2) as i32);
    let k = centre.metres_per_unit();
    (centre, ((r.x1 as f32 - r.x0 as f32) * k / w as f32).max((r.y1 as f32 - r.y0 as f32) * k / h as f32).max(1.5))
}
/// All of the way, with some room around it.
fn whole(pts: &[Pt], w: i32, h: i32) -> View {
    let (centre, mpp) = fit(pts, w - 36, h - 36);
    View { centre, mpp, up: 0.0, anchor: P::new(w as f32 / 2.0, h as f32 / 2.0) }
}
/// No names on the way itself.
pub(crate) fn clear_of(v: &View, pts: &[Pt], avoid: &mut Vec<(f32, f32, f32, f32)>) {
    let step = (pts.len() / 90).max(1);
    avoid.extend(pts.iter().step_by(step).map(|p| v.to_screen(*p)).map(|p| (p.x - 4.0, p.y - 4.0, p.x + 4.0, p.y + 4.0)));
}

/// "14 July 2026, 9:31" of "2026-07-14 09.31"; other names stay as they are.
pub fn day_of(name: &str) -> String {
    let b = name.as_bytes();
    let n = |a: usize, z: usize| name.get(a..z).and_then(|s| s.parse::<u32>().ok());
    if b.len() < 16 || b[4] != b'-' || b[7] != b'-' || b[13] != b'.' {
        return name.into();
    }
    let (Some(y), Some(m @ 1..=12), Some(d @ 1..=31), Some(h), Some(min)) = (n(0, 4), n(5, 7), n(8, 10), n(11, 13), n(14, 16)) else { return name.into() };
    format!("{d} {} {y}, {h}:{min:02}{}", crate::pages::MONTHS[m as usize - 1], &name[16..])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::net::NetEvent;
    use crate::nrf::{Button, Press};
    use crate::ui::tests::{requests, riding};

    /// A way of so many kilometres to the north and as many to the east, all of it far from the rider.
    fn told(km: f64) -> Story {
        let pts: Vec<Pt> = (0..400).map(|i| Pt::from_lat_lon(47.0 + (i.min(200) as f64) / 200.0 * km / 111.2, 9.0 + (i.max(200) - 200) as f64 / 200.0 * km / 75.8)).collect();
        let lap = crate::ride::Lap { metres: 5000.0, moving_ms: 720_000, climbed: 41.0, fastest: 12.0 };
        Story { ridden: crate::fit::Ridden { metres: 24_000.0, moving_ms: 3_600_000, climbed: 512.0, pts, ..Default::default() }, elapsed_ms: 4_000_000, fastest: 12.0, heart: Some((142.0, 171.0)), laps: vec![lap; 3], ..Story::default() }
    }
    fn looking(km: f64) -> App<'static> {
        let mut a = riding();
        a.on_net(NetEvent::Storage(Some(crate::ui::tests::stored())), 0);
        a.open_page(Page::Rides);
        a.open_page(Page::RideFile("2026-07-14 09.31".into()));
        a.on_net(NetEvent::Story("2026-07-14 09.31".into(), Ok(alloc::boxed::Box::new(told(km)))), 0);
        requests(&mut a);
        a
    }
    fn all_seen(a: &App) -> bool {
        let (v, b) = (a.view(), a.map_area());
        subject(&a.pages, &a.story, &a.goals).unwrap().iter().all(|p| crate::faces::inside(b, v.to_screen(*p)))
    }
    fn swipe(a: &mut App, from: (i32, i32), to: (i32, i32), at: u32) {
        for i in 0..=6 {
            a.on_touch(&[(from.0 + (to.0 - from.0) * i / 6, from.1 + (to.1 - from.1) * i / 6)], at + i as u32 * 15);
        }
        a.on_touch(&[], at + 110);
    }
    fn tap(a: &mut App, (x, y): (i32, i32), at: u32) {
        a.on_touch(&[(x, y)], at);
        a.on_touch(&[], at + 50);
    }

    /// The map of a ride is moved and zoomed with the finger, comes back to all of it, and leaves the one on the way as it was.
    #[test]
    fn the_map_of_a_ride_can_be_moved_and_zoomed() {
        // The last one is wider than the map can be zoomed out on the way.
        for km in [3.0, 20.0, 90.0] {
            let mut a = looking(km);
            let before = (a.scale(), a.look.is_some());
            let y = crate::pages::TITLE_H + 60;
            tap(&mut a, (120, y), 1000);
            assert_eq!(a.where_now(), "WayMap");
            assert!(all_seen(&a) && a.other_way() && a.card(1000).is_none(), "{km}");
            let (all, middle) = (a.scale(), a.view().centre);
            swipe(&mut a, (120, 150), (60, 200), 2000);
            let moved = a.view().centre;
            assert!(a.scale() == all && moved.x > middle.x && moved.y < middle.y);
            a.on_touch(&[(100, 150), (140, 150)], 3000);
            a.on_touch(&[(60, 150), (180, 150)], 3020);
            a.on_touch(&[], 3040);
            assert!((all / a.scale() - 3.0).abs() < 0.1 && !all_seen(&a), "{km}: {all} {}", a.scale());
            // Riding on does not take it away, however long somebody looks at it.
            crate::ui::tests::ride_on(&mut a, 4, 60, 5.0);
            assert!(a.on_way_map() && !all_seen(&a) && a.scale() < all);
            // The plus and the minus, and the button for all of it.
            let key = |a: &App, b| a.map_controls(a.map_area()).targets().find(|t| t.0 == b).map(|t| (t.1 .0 + t.1 .2 / 2, t.1 .1 + t.1 .3 / 2));
            use crate::map_controls::Button as B;
            let (at, now) = (key(&a, B::Closer).unwrap(), a.scale());
            tap(&mut a, at, 70_000);
            assert!(a.scale() < now);
            assert!(key(&a, B::Locate).is_none());
            let at = key(&a, B::Whole).unwrap();
            tap(&mut a, at, 71_000);
            assert!(all_seen(&a) && a.scale() == all && key(&a, B::Whole).is_none());
            a.check().unwrap();
            // From here one gets as far as all of it, and not much farther.
            (0..12).for_each(|i| a.zoom_step(false, 72_000 + i));
            assert!(a.scale() <= (all * 1.4).max(crate::ui::WIDEST), "{km}: {}", a.scale());
            let at = key(&a, B::Back).unwrap();
            tap(&mut a, at, 73_000);
            assert_eq!((a.where_now().as_str(), a.scale(), a.look.is_some()), ("RideFile", before.0, before.1));
        }
    }
    /// The same with the buttons alone, and by closing everything at once.
    #[test]
    fn the_map_of_a_ride_needs_no_touch() {
        let mut a = looking(20.0);
        let before = a.scale();
        assert_eq!(a.marked().as_deref(), Some("Map"), "marked as soon as the ride has been read");
        a.on_button(Button::Right, Press::Click, 2000);
        let all = a.scale();
        a.on_button(Button::Right, Press::Click, 3000);
        assert!(a.on_way_map() && a.scale() < all, "the first thing it does is to zoom in");
        (0..3).for_each(|i| a.on_button(Button::Left, Press::Click, 4000 + i * 500));
        let was = a.view().centre;
        a.on_button(Button::Right, Press::Click, 6000);
        assert!(a.view().centre.x > was.x, "to the right");
        a.act(crate::setup::Action::Menu, 7000);
        assert!(a.look.is_none() && a.scale() == before);
    }
    /// A saved route is looked at without riding it, and a way to somewhere before setting off. The one that is followed keeps its marks.
    #[test]
    fn routes_and_ways_have_the_same_map() {
        let mut a = looking(20.0);
        a.back(true);
        a.open_page(Page::Routes);
        a.open_page(Page::RouteFile("Loop".into()));
        assert_eq!(requests(&mut a), [Request::LookAtRoute("Loop".into())]);
        assert!(!a.rows(&Page::RouteFile("Loop".into())).iter().any(|r| matches!(r.kind, Kind::Picture(_))));
        let r = Route::new("Loop".into(), told(8.0).ridden.pts, vec![], vec![]);
        a.on_net(NetEvent::Story("Loop".into(), Ok(alloc::boxed::Box::new(Story::of(r, 1000)))), 0);
        assert!(a.rows(&Page::RouteFile("Loop".into())).iter().any(|r| matches!(r.kind, Kind::Picture(_)) && matches!(r.act, Act::Open(Page::WayMap))));
        a.open_page(Page::WayMap);
        assert!(all_seen(&a) && a.other_way());
        a.back(true);
        assert!(a.story.is_none() && a.look.is_none());
        a.open_page(Page::Route);
        if a.followed().is_some() {
            a.open_page(Page::WayMap);
            assert!(!a.other_way() && a.look.is_some());
        }
    }
    /// What it is about comes first, the laps last, and nothing is cut off in either kind of units.
    #[test]
    fn a_ride_is_told_in_order() {
        let mut a = looking(20.0);
        for miles in [0, 1] {
            a.set_opt(crate::setup::Opt::Units, miles);
            let rows = a.rows(&Page::RideFile("2026-07-14 09.31".into()));
            let at = |f: fn(&Row) -> bool| rows.iter().position(f).unwrap();
            let (map, first, again, lap) = (at(|r| matches!(r.kind, Kind::Picture(_))), at(|r| r.label == "Distance"), at(|r| r.label == "Repeat ride"), at(|r| matches!(r.kind, Kind::Lap(_))));
            assert!(map < first && first + 1 < again && again < lap);
            assert_eq!(rows.iter().filter(|r| matches!(r.kind, Kind::Lap(_))).count(), 4, "three laps and what the columns are");
            // The map and the four figures below it are on the first screen.
            let top: i32 = rows[..first + 2].iter().map(crate::pages::height).sum();
            assert!(crate::pages::TITLE_H + crate::pages::LIST_TOP + top <= 320, "{top}");
            for r in &rows {
                if let Kind::Pair(name, value) = &r.kind {
                    for t in [r.label.as_str(), name, &r.value, value] {
                        assert!(a.fonts.small.width(t) <= 102, "{t}");
                    }
                }
                if let Kind::Lap(c) = &r.kind {
                    // Each in its column, with some room to the one before.
                    for (t, room) in c.iter().zip([34, 52, 44, 44]) {
                        assert!(a.fonts.small.width(t) <= room, "{t}");
                    }
                }
            }
        }
    }
    #[test]
    fn a_long_route_is_thinned_for_the_picture() {
        let r = || Route::new("Long".into(), told(60.0).ridden.pts, (0..400).map(|i| i * 10).collect(), vec![]);
        let (all, few) = (Story::of(r(), 1000), Story::of(r(), 100));
        assert_eq!((all.ridden.pts.len(), all.ridden.ele.len()), (400, 400));
        assert!(few.ridden.pts.len() <= 100 && few.ridden.ele.len() == few.ridden.pts.len());
        assert!(few.ridden.pts[0] == all.ridden.pts[0] && few.ridden.pts.last() == all.ridden.pts.last());
        assert!((few.ridden.metres - 120_000.0).abs() < 1500.0 && few.ridden.climbed > 300.0);
    }
}
