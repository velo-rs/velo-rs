//! A country or region on the screen: its outline, divided into the squares that can be downloaded.
use crate::font::Fonts;
use crate::geo::{Pt, Rect};
use crate::lang::{num, tr};
use crate::online::{square_at, square_bounds, SQUARE_ZOOM};
use crate::pages::{Page, TITLE_H};
use crate::raster::{mix, Canvas, P};
use crate::regions::Outline;
use crate::storage::SquareState;
use crate::theme::Theme;
use crate::ui::App;
use alloc::{format, string::String, vec::Vec};

/// The strip that tells about the chosen square, and below it the button for all of them.
pub(crate) const FOOT_Y: i32 = 230;
pub(crate) const ALL_Y: i32 = 276;
/// More than this cannot be told apart on the screen, nor sensibly fetched one by one.
pub(crate) const MOST: usize = 400;

/// How the squares are laid out on the screen.
pub(crate) struct Fit {
    first: (u32, u32),
    cell: f32,
    at: P,
}
impl Fit {
    fn new(o: &Outline) -> Option<Fit> {
        let (x0, x1) = (o.squares.iter().map(|s| s.0).min()?, o.squares.iter().map(|s| s.0).max()?);
        let (y0, y1) = (o.squares.iter().map(|s| s.1).min()?, o.squares.iter().map(|s| s.1).max()?);
        let (w, h) = ((x1 - x0 + 1) as f32, (y1 - y0 + 1) as f32);
        let (sw, sh) = (228.0, (FOOT_Y - TITLE_H - 10) as f32);
        let cell = (sw / w).min(sh / h).min(56.0);
        Some(Fit { first: (x0, y0), cell, at: P::new(120.0 - w * cell / 2.0, TITLE_H as f32 + 5.0 + (sh - h * cell) / 2.0) })
    }
    fn place(&self, p: Pt) -> P {
        let size = (1u32 << (30 - SQUARE_ZOOM as u32)) as f32;
        let r = square_bounds(self.first);
        P::new(self.at.x + (p.x - r.x0) as f32 / size * self.cell, self.at.y + (p.y - r.y0) as f32 / size * self.cell)
    }
    fn corner(&self, s: (u32, u32)) -> P {
        P::new(self.at.x + (s.0 - self.first.0) as f32 * self.cell, self.at.y + (s.1 - self.first.1) as f32 * self.cell)
    }
}

impl<'a> App<'a> {
    pub(crate) fn square_state(&self, s: (u32, u32)) -> SquareState {
        self.storage.as_ref().map_or(SquareState::Missing, |x| x.square_state(s))
    }
    pub(crate) fn loading(&self, s: (u32, u32)) -> bool {
        self.progress.is_some() && self.fetching == Some(s)
    }
    /// "Annecy", or where it is if no map of it is here to tell.
    pub(crate) fn square_title(&self, s: (u32, u32)) -> String {
        if let Some(m) = self.storage.iter().flat_map(|x| x.square(s)).next() {
            return m.title().into();
        }
        let r = square_bounds(s);
        let (lat, lon) = Pt::new((r.x0 + r.x1) / 2, (r.y0 + r.y1) / 2).to_lat_lon();
        format!("{}°{} {}°{}", num(lat.abs(), 1), if lat < 0.0 { "S" } else { "N" }, num(lon.abs(), 1), if lon < 0.0 { "W" } else { "E" })
    }

    /// The open region, once its outline is here.
    pub(crate) fn open_outline(&self) -> Option<&Outline> {
        match &self.pages.last()?.page {
            Page::Region(id) => self.outline.as_ref().filter(|o| o.id == *id),
            _ => None,
        }
    }
    /// The square to start with: where the rider is, else one in the middle.
    pub(crate) fn first_square(&self, o: &Outline) -> Option<(u32, u32)> {
        let here = self.pos.map(square_at).filter(|s| o.squares.contains(s));
        here.or_else(|| {
            let b = o.bounds();
            let mid = square_at(Pt::new(b.x0 / 2 + b.x1 / 2, b.y0 / 2 + b.y1 / 2));
            let far = |s: &(u32, u32)| s.0.abs_diff(mid.0).pow(2) + s.1.abs_diff(mid.1).pow(2);
            o.squares.iter().copied().min_by_key(far)
        })
    }
    /// The finger is on the grid: the nearest square is the chosen one.
    pub(crate) fn touch_grid(&mut self, p: P) {
        let Some(o) = self.open_outline() else { return };
        let Some(f) = Fit::new(o) else { return };
        let far = |s: &&(u32, u32)| {
            let c = f.corner(**s);
            let (x, y) = (c.x + f.cell / 2.0 - p.x, c.y + f.cell / 2.0 - p.y);
            x * x + y * y
        };
        let s = o.squares.iter().min_by(|a, b| far(a).total_cmp(&far(b))).copied();
        let changed = self.pages.last_mut().and_then(|o| o.selected.take()).is_some();
        if s.is_some() && (changed || s != self.square) {
            self.square = s;
            self.dirty = true;
        }
    }
    // With no footer button selected, Right opens the square under the outline.
    // Start the loop at the rider, then offer the two region actions before the other squares.
    pub(crate) fn next_square(&mut self, by: i32) {
        let Some(o) = self.open_outline() else { return };
        let mut v = Vec::new();
        if !o.squares.is_empty() && o.squares.len() <= MOST {
            v.extend_from_slice(&o.squares);
            v.sort_unstable_by_key(|s| (s.1, s.0));
            let first = self.first_square(o);
            // Put the starting square immediately before the two footer buttons.
            let start = v.iter().position(|s| Some(*s) == first).unwrap_or(0);
            v.rotate_left(start + 1);
        }
        let Some(page) = self.pages.last_mut() else { return };
        let current = page.selected.or_else(|| v.iter().position(|s| Some(*s) == self.square).map(|i| i + 2));
        let next = (current.map_or(if by > 0 { -1 } else { 0 }, |i| i as i32) + by).rem_euclid(v.len() as i32 + 2) as usize;
        if next < 2 {
            page.selected = Some(next);
        } else {
            page.selected = None;
            self.square = v.get(next - 2).copied();
        }
        self.dirty = true;
    }

    pub(crate) fn choose_region(&mut self) {
        let Some(o) = self.open_outline() else { return };
        match self.pages.last().and_then(|p| p.selected) {
            Some(1) => self.open_page(Page::RegionMore(o.id.clone())),
            Some(0) => self.open_whole(o.id.clone()),
            _ if o.squares.len() > MOST || self.square.is_none() => self.next_square(1),
            _ => {
                if let Some(s) = self.square {
                    self.open_square(s);
                }
            }
        }
    }

    /// A download can resume after a restart, before the rider opens its outline.
    pub(crate) fn region_squares(&self, id: &str) -> &[(u32, u32)] {
        self.outline.as_ref().filter(|o| o.id == id).map(|o| o.squares.as_slice())
            .or_else(|| self.storage.as_ref()?.regions.iter().find(|r| r.id == id).map(|r| r.squares.as_slice()))
            .unwrap_or_default()
    }

    /// How many of a region's squares are here.
    pub(crate) fn squares_here(&self, id: &str, squares: &[(u32, u32)]) -> usize {
        self.storage.as_ref().map_or(0, |s| s.here(id, squares).len())
    }
    pub(crate) fn region_complete(&self, id: &str, squares: &[(u32, u32)]) -> bool {
        self.storage.as_ref().is_some_and(|s| s.complete(id, squares))
    }
    /// Something of it is here, if only a part of a square: the rest of it is a download to go on with.
    pub(crate) fn region_begun(&self, id: &str, squares: &[(u32, u32)]) -> bool {
        self.storage.as_ref().is_some_and(|s| squares.iter().any(|q| s.square_state_in(id, *q) != SquareState::Missing))
    }
    /// For a country that comes region by region: how many of them are here.
    pub(crate) fn region_parts(&self, id: &str) -> Option<(u32, u32)> {
        self.storage.as_ref()?.regions.iter().find(|r| r.id == id).map(|r| r.parts).filter(|p| p.1 > 0)
    }
    fn state_in(&self, o: &Outline, s: (u32, u32)) -> SquareState {
        self.storage.as_ref().map_or(SquareState::Missing, |x| x.square_state_in(&o.id, s))
    }

    /// The button that gets all of a region.
    fn draw_all(&self, c: &mut Canvas, f: &Fonts, th: &Theme, o: &Outline) {
        let running = self.getting.as_ref().filter(|g| g.w.id == o.id);
        let done = running.is_none() && self.region_complete(&o.id, &o.squares);
        let (x, y, w, h) = (10, ALL_Y + 4, 220, 34);
        let selected = self.pages.last().and_then(|p| p.selected);
        if selected == Some(0) {
            crate::arrange::frame(c, (x - 4, y - 4, w + 8, h + 8), 3, th.panel_text);
        }
        if selected == Some(1) {
            crate::arrange::frame(c, (198, FOOT_Y + 2, 40, 42), 3, th.panel_text);
        }
        for i in 0..3 {
            c.disc(210.0 + i as f32 * 7.0, FOOT_Y as f32 + 23.0, 2.2, th.panel_text);
        }
        let dim = mix(th.panel, th.panel_text, 6);
        c.rect(x, y, w, h, if done || running.is_some() { dim } else { th.accent });
        let label = match running {
            Some(g) => {
                let part = g.w.kb.0 as f32 / g.w.kb.1.max(1) as f32;
                // Keep the progress fill below the lettering.
                c.rect(x, y + h - 4, ((w as f32 * part) as i32).clamp(0, w), 4, th.accent);
                say!("Whole region: {}%", (part * 100.0) as u32)
            }
            None if done => tr("Region downloaded").into(),
            None => tr("Download region").into(),
        };
        let ink = if done || running.is_some() { th.panel_text } else { th.panel };
        f.text.draw_centred(c, 120, y + 8, &label, ink);
    }

    #[inline(never)]
    pub(crate) fn draw_grid_page(&self, c: &mut Canvas, f: &Fonts, th: &Theme, o: &Outline) {
        if o.squares.len() > MOST || o.squares.is_empty() {
            for (i, t) in ["This region is too large to show.", "Download it, or choose a part of it."].iter().enumerate() {
                f.small.draw_centred(c, 120, 120 + i as i32 * 18, tr(t), th.panel_dim);
            }
            self.draw_all(c, f, th, o);
            return;
        }
        let Some(fit) = Fit::new(o) else { return };
        let land = mix(th.panel, th.panel_text, 5);
        let rings: Vec<Vec<P>> = o.rings.iter().map(|r| r.iter().chain(r.first()).map(|p| fit.place(*p)).collect()).collect();
        let gap = if fit.cell > 14.0 { 2 } else { 1 };
        for &s in &o.squares {
            let (p, q) = (fit.corner(s), fit.corner((s.0 + 1, s.1 + 1)));
            let (x, y) = (libm::roundf(p.x) as i32, libm::roundf(p.y) as i32);
            let (w, h) = (libm::roundf(q.x) as i32 - x - gap, libm::roundf(q.y) as i32 - y - gap);
            let ink = match self.state_in(o, s) {
                _ if self.loading(s) => th.accent,
                _ if self.queue.contains(&s) => mix(land, th.accent, 14),
                SquareState::Here => th.cycleway,
                SquareState::Part(_) => mix(land, th.turn, 20),
                SquareState::Missing => land,
            };
            c.rect(x, y, w, h, ink);
        }
        // The squares are cut to the shape of the country: what lies outside of it is painted over, and then the sea.
        let frame = [P::new(-9.0, -9.0), P::new(249.0, -9.0), P::new(249.0, 329.0), P::new(-9.0, 329.0)];
        c.polygon(core::iter::once(&frame[..]).chain(rings.iter().map(|r| &r[..])), th.panel, true);
        for a in o.water.iter().flatten() {
            let rings: Vec<Vec<P>> = a.iter().map(|r| r.iter().map(|p| fit.place(*p)).collect()).collect();
            c.polygon(rings.iter().map(|r| &r[..]), th.panel, true);
        }
        if let Some(s) = self.square.filter(|s| o.squares.contains(s)) {
            let (p, q) = (fit.corner(s), fit.corner((s.0 + 1, s.1 + 1)));
            let k = gap as f32 / 2.0;
            let b = [P::new(p.x - k, p.y - k), P::new(q.x - k, p.y - k), P::new(q.x - k, q.y - k), P::new(p.x - k, q.y - k), P::new(p.x - k, p.y - k)];
            c.polyline(&b, 3.0, th.panel_text, 32);
        }
        if let Some(p) = self.pos.map(|p| fit.place(p)).filter(|p| p.y > TITLE_H as f32 && p.y < FOOT_Y as f32) {
            c.disc(p.x, p.y, 4.5, 0xffff);
            c.disc(p.x, p.y, 3.2, th.alert);
        }

        c.rect(0, FOOT_Y, 240, 320 - FOOT_Y, th.panel);
        c.rect(0, FOOT_Y, 240, 1, mix(th.panel, th.panel_text, 5));
        self.draw_all(c, f, th, o);
        let Some(s) = self.square else { return };
        f.text.draw(c, 12, FOOT_Y + 4, &f.text.fit(&self.square_title(s), 176), th.panel_text);
        let what: String = if self.loading(s) {
            let (d, t, _) = self.progress.unwrap_or((0, 1, 0));
            say!("Downloading, {}%", d * 100 / t.max(1))
        } else if self.queue.contains(&s) {
            tr("Waiting").into()
        } else {
            match self.state_in(o, s) {
                SquareState::Here => tr("Downloaded · Options").into(),
                SquareState::Part(_) => tr("Partial · Resume").into(),
                SquareState::Missing => tr("Missing · Download").into(),
            }
        };
        f.small.draw(c, 12, FOOT_Y + 25, &what, th.panel_dim);
    }
}

/// The corner coordinates of a square, for its page.
pub(crate) fn extent(s: (u32, u32)) -> [String; 2] {
    let r: Rect = square_bounds(s);
    let (n, w) = Pt::new(r.x0, r.y0).to_lat_lon();
    let (b, e) = Pt::new(r.x1, r.y1).to_lat_lon();
    [say!("{} to {}", num(b, 2), num(n, 2)), say!("{} to {}", num(w, 2), num(e, 2))]
}
