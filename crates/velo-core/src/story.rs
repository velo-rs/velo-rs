//! A ride that is over, to look at: its way on the map, its heights, its figures. The rides are FIT files, of this
//! firmware or of any other.
use crate::dev::Settings;
use crate::faces::chart;
use crate::fit::{Both, Story};
use crate::geo::{Pt, Rect};
use crate::net::Request;
use crate::pages::{head, info, row, Act, Kind, Page, Row};
use crate::raster::{Canvas, Color, P};
use crate::render::{draw_story, Extras, View};
use crate::route::Route;
use crate::theme::Theme;
use crate::ui::App;
use crate::units::{span, Units};
use alloc::{format, string::String, vec, vec::Vec};

/// Farther out than this the map has nothing to show.
const WIDEST: f32 = 420.0;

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
        if let Page::RideFile(n) = p {
            if !self.story.as_ref().is_some_and(|s| s.name == *n) {
                self.story = None;
                self.send(Request::Story(n.clone()));
            }
        }
    }
    pub(crate) fn on_story(&mut self, name: String, what: Result<alloc::boxed::Box<Story>, String>) {
        let route = what.as_ref().ok().filter(|s| s.ridden.pts.len() > 1).map(|s| Route::new(String::new(), s.ridden.pts.clone(), s.ridden.ele.clone(), vec![]));
        let (profile, length) = route.map_or((None, 0.0), |r| (crate::climbs::Profile::new(&r), r.length()));
        self.story = Some(Told { name, what, profile, length, picture: None });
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

    /// The page of a ride: its way, its figures, its laps.
    pub(crate) fn story_rows(&self, v: &mut Vec<Row>, name: &str, s: &Story) {
        let gap = || row("", "", Kind::Gap, Act::None);
        if s.ridden.pts.len() > 1 {
            v.push(row("", "", Kind::Picture(crate::pages::PICTURE_H), Act::Open(Page::RideMap(name.into()))));
            v.push(gap());
        }
        let [ride, heights, body] = figures(s, &self.units());
        let rows = |f: Vec<(&str, String)>| f.into_iter().map(|(n, t)| info(n, t)).collect::<Vec<Row>>();
        v.extend(rows(ride));
        v.push(gap());
        if self.story.as_ref().is_some_and(|t| t.profile.is_some()) {
            v.push(row("", "", Kind::Heights, Act::None));
            v.push(gap());
        }
        v.extend(rows(heights));
        if !body.is_empty() {
            v.push(gap());
            v.extend(rows(body));
        }
        if s.laps.len() > 1 {
            v.push(head("Laps"));
            v.extend(laps(s, &self.units()).into_iter().take(60).map(|(n, t)| info(&n, t)));
        }
    }

    /// Draws the way of the ride on the map, for `draw_way`. Before the page, as the map has to be free for it.
    pub(crate) fn prepare_story(&mut self, th: &Theme) {
        let Some(o) = self.pages.last() else { return };
        let (w, h) = match &o.page {
            Page::Plan | Page::RideFile(_) => (228, crate::pages::PICTURE_H),
            Page::RideMap(_) => (240, 320 - crate::pages::TITLE_H - crate::pages::LIST_TOP),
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
            // No names on the way itself.
            let step = (pts.len() / 90).max(1);
            let avoid: Vec<_> = pts.iter().step_by(step).map(|p| v.to_screen(*p)).map(|p| (p.x - 4.0, p.y - 4.0, p.x + 4.0, p.y + 4.0)).collect();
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

/// The figures of a ride, the important ones first: the ride itself, the heights, and the rider.
pub fn figures(s: &Story, u: &Units) -> [Vec<(&'static str, String)>; 3] {
    let r = &s.ridden;
    let mut ride = vec![("Distance", u.length(r.metres)), ("Riding time", span(r.moving_ms))];
    if s.elapsed_ms > r.moving_ms.saturating_add(60_000) {
        ride.push(("With all stops", span(s.elapsed_ms)));
    }
    ride.push(("Average", u.speed(r.metres / seconds(r.moving_ms))));
    if s.fastest > 0.0 {
        ride.push(("Fastest", u.speed(s.fastest)));
    }
    let mut heights = vec![("Climbed", u.height(r.climbed))];
    if s.descended > 0.0 {
        heights.push(("Descended", u.height(s.descended)));
    }
    if let Some((_, top)) = s.heights {
        heights.push(("Highest point", u.height(top)));
    }
    let both = |v: Both, unit: &str| v.map(|(a, b)| format!("{a:.0}, up to {b:.0} {unit}"));
    let warm = s.celsius.map(|(a, b)| {
        let (a, b) = (u.degrees(a as f32), u.degrees(b as f32));
        if a == b { format!("{a:.0}°") } else { format!("{a:.0}° to {b:.0}°") }
    });
    let kcal = (s.kcal > 0).then(|| format!("{} kcal", s.kcal));
    let body = [("Heart", both(s.heart, "bpm")), ("Cadence", both(s.cadence, "rpm")), ("Power", both(s.watts, "W")), ("Energy", kcal), ("Air", warm)];
    [ride, heights, body.into_iter().filter_map(|(n, t)| Some((n, t?))).collect()]
}
pub fn laps(s: &Story, u: &Units) -> Vec<(String, String)> {
    s.laps.iter().enumerate().map(|(i, l)| (format!("{}   {}", i + 1, u.length(l.metres)), format!("{}, {}", span(l.moving_ms), u.speed(l.metres / seconds(l.moving_ms))))).collect()
}
fn seconds(ms: u32) -> f32 {
    (ms as f32 / 1000.0).max(1.0)
}

/// All of the way, with some room around it.
fn whole(pts: &[Pt], w: i32, h: i32) -> View {
    let mut r = Rect::EMPTY;
    pts.iter().for_each(|p| r.add(*p));
    let centre = Pt::new(((r.x0 as i64 + r.x1 as i64) / 2) as i32, ((r.y0 as i64 + r.y1 as i64) / 2) as i32);
    let k = centre.metres_per_unit();
    let mpp = ((r.x1 as f32 - r.x0 as f32) * k / (w - 36) as f32).max((r.y1 as f32 - r.y0 as f32) * k / (h - 36) as f32).max(2.5);
    View { centre, mpp, up: 0.0, anchor: P::new(w as f32 / 2.0, h as f32 / 2.0) }
}

/// "14 July 2026, 9:31" of "2026-07-14 09.31"; other names stay as they are.
pub fn day_of(name: &str) -> String {
    let b = name.as_bytes();
    let n = |a: usize, z: usize| name.get(a..z).and_then(|s| s.parse::<u32>().ok());
    if b.len() < 16 || b[4] != b'-' || b[7] != b'-' || b[13] != b'.' {
        return name.into();
    }
    let (Some(y), Some(m @ 1..=12), Some(d @ 1..=31), Some(h), Some(min)) = (n(0, 4), n(5, 7), n(8, 10), n(11, 13), n(14, 16)) else { return name.into() };
    const M: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "June", "July", "Aug", "Sept", "Oct", "Nov", "Dec"];
    format!("{d} {} {y}, {h}:{min:02}{}", M[m as usize - 1], &name[16..])
}
