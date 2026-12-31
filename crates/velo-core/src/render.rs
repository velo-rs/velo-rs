//! Draws the map, the route and the rider for a given view.
use crate::dev::{Setting, Settings};
use crate::heights::{Heights, Relief};
use crate::icons::{self, Size};
use crate::loose;
use crate::memory::{holds, left, waits, User, MISSED};
use crate::font::{Fonts, Label};
use crate::geo::{sin_cos_deg, Pt, Rect, WORLD_BITS};
use crate::map::{NO_STRING, flag, Atlas, Class, Feature, Tile, EXTENT_BITS, ZOOMS};
use crate::online::{square_bounds, SQUARE_ZOOM};
use crate::raster::{bend, mix, rgb, root, soften, soften_ring, Buffers, Canvas, Color, P};
use crate::shown;
use crate::theme::Theme;
use crate::ui::Gauges;
use alloc::{boxed::Box, rc::Rc, string::String, vec::Vec};
use core::cell::RefCell;
use core::sync::atomic::Ordering::Relaxed;
use libm::fmodf;

/// What part of the world is on the screen.
#[derive(Clone, Copy, Debug)]
pub struct View {
    pub centre: Pt,
    /// Metres per pixel.
    pub mpp: f32,
    /// Compass direction that points up the screen, in degrees.
    pub up: f32,
    /// Where on the screen `centre` is drawn.
    pub anchor: P,
}

impl View {
    pub(crate) fn transform(&self) -> Transform {
        let (sin, cos) = sin_cos_deg(self.up);
        let k = self.centre.metres_per_unit() / self.mpp;
        Transform { c: self.centre, k, sin, cos, at: self.anchor }
    }
    pub fn to_screen(&self, p: Pt) -> P {
        self.transform().pt(p)
    }
    pub fn to_world(&self, p: P) -> Pt {
        self.transform().places()(p)
    }
    pub(crate) fn bounds(&self, w: i32, h: i32, margin: f32) -> Rect {
        let (mut r, place) = (Rect::EMPTY, self.transform().places());
        for (x, y) in [(0, 0), (w, 0), (0, h), (w, h)] {
            let m = |v: i32| if v == 0 { -margin } else { v as f32 + margin };
            r.add(place(P::new(m(x), m(y))));
        }
        r
    }
}

/// A view, made ready for many points.
#[derive(Clone, Copy)]
pub(crate) struct Transform {
    c: Pt,
    k: f32,
    sin: f32,
    cos: f32,
    at: P,
}
impl Transform {
    #[inline]
    pub(crate) fn pt(&self, p: Pt) -> P {
        let (dx, dy) = self.c.delta(p);
        self.rot(dx * self.k, dy * self.k)
    }
    #[inline]
    fn rot(&self, x: f32, y: f32) -> P {
        P::new(self.at.x + x * self.cos + y * self.sin, self.at.y - x * self.sin + y * self.cos)
    }
    /// Finds the place at any point of the picture.
    #[inline]
    pub(crate) fn places(&self) -> impl Fn(P) -> Pt {
        let Transform { c, k, sin, cos, at } = *self;
        let (sin, cos) = (sin / k, cos / k);
        move |p| {
            let (x, y) = (p.x - at.x, p.y - at.y);
            Pt::new(c.x + (x * cos - y * sin) as i32, c.y + (x * sin + y * cos) as i32)
        }
    }
    /// The transform for points inside one tile.
    fn tile(&self, origin: Pt, unit: i32) -> TileTransform {
        let o = self.pt(origin);
        let k = self.k * unit as f32;
        TileTransform { o, a: k * self.cos, b: k * self.sin }
    }
}
#[derive(Clone, Copy)]
struct TileTransform {
    o: P,
    a: f32,
    b: f32,
}
impl TileTransform {
    #[inline]
    fn pt(&self, (x, y): (i16, i16)) -> P {
        let (x, y) = (x as f32, y as f32);
        P::new(self.o.x + x * self.a + y * self.b, self.o.y - x * self.b + y * self.a)
    }
    /// The longer side of its box, in pixels.
    fn size(&self, f: &Feature) -> f32 {
        let (x0, y0, x1, y1) = f.bbox;
        (x1 as i32 - x0 as i32).max(y1 as i32 - y0 as i32) as f32 * (self.a.abs().max(self.b.abs()) + 0.4 * self.a.abs().min(self.b.abs()))
    }
    /// The part of the tile that a picture `w` by `h` shows, and `more` pixels around it.
    fn zone(&self, w: f32, h: f32, more: f32) -> Zone {
        let k = 1.0 / (self.a * self.a + self.b * self.b);
        let mut z = Zone { x0: i32::MAX, y0: i32::MAX, x1: i32::MIN, y1: i32::MIN };
        for (x, y) in [(-more, -more), (w + more, -more), (-more, h + more), (w + more, h + more)] {
            let (dx, dy) = (x - self.o.x, y - self.o.y);
            let (x, y) = (((dx * self.a - dy * self.b) * k) as i32, ((dx * self.b + dy * self.a) * k) as i32);
            z = Zone { x0: z.x0.min(x), y0: z.y0.min(y), x1: z.x1.max(x), y1: z.y1.max(y) };
        }
        z
    }
    /// Which halves of the picture it may touch: 1 the one above `half`, 2 the one below, 3 both.
    fn visible(&self, f: &Feature, w: f32, h: f32, half: f32) -> u32 {
        let (x0, y0, x1, y1) = f.bbox;
        let c = self.pt((((x0 as i32 + x1 as i32) / 2) as i16, ((y0 as i32 + y1 as i32) / 2) as i16));
        let (hx, hy) = ((x1 as f32 - x0 as f32) / 2.0 + 1.0, (y1 as f32 - y0 as f32) / 2.0 + 1.0);
        let (ex, ey) = (hx * self.a.abs() + hy * self.b.abs() + 8.0, hx * self.b.abs() + hy * self.a.abs() + 8.0);
        if c.x + ex > 0.0 && c.x - ex < w && c.y + ey > 0.0 && c.y - ey < h {
            (c.y - ey < half) as u32 | ((c.y + ey > half) as u32) << 1
        } else {
            0
        }
    }
}

/// A box in a tile, in its own units.
#[derive(Clone, Copy, Debug)]
struct Zone {
    x0: i32,
    y0: i32,
    x1: i32,
    y1: i32,
}
impl Zone {
    /// Beyond which of its sides a point lies, one bit for each.
    #[inline(always)]
    fn beyond(&self, (x, y): (i16, i16)) -> u32 {
        let (x, y) = (x as i32, y as i32);
        (x < self.x0) as u32 | ((x > self.x1) as u32) << 1 | ((y < self.y0) as u32) << 2 | ((y > self.y1) as u32) << 3
    }
    #[inline(always)]
    fn holds(&self, (x0, y0, x1, y1): (i16, i16, i16, i16)) -> bool {
        self.beyond((x0, y0)) | self.beyond((x1, y1)) == 0
    }
    #[inline(always)]
    fn touches(&self, (x0, y0, x1, y1): (i16, i16, i16, i16)) -> bool {
        self.beyond((x0, y0)) & self.beyond((x1, y1)) == 0
    }
    /// Hands on the points of a line, without those that make no difference inside. A wood has thousands of points, and most
    /// of them are off the screen. Of those that lie beyond the same side one after the other, the first two and the last two
    /// are enough: the curves at the corners need the neighbours.
    #[inline(always)]
    fn thin(&self, line: &[(i16, i16)], mut put: impl FnMut((i16, i16))) {
        let mut rest = line;
        while let Some((&q, more)) = rest.split_first() {
            let mut side = self.beyond(q);
            if side == 0 {
                put(q);
                rest = more;
                continue;
            }
            let n = 1 + more.iter().take_while(|q| {
                let both = side & self.beyond(**q);
                let on = both != 0;
                if on {
                    side = both;
                }
                on
            }).count();
            let (run, after) = rest.split_at(n);
            if n > 4 {
                [run[0], run[1], run[n - 2], run[n - 1]].into_iter().for_each(&mut put);
            } else {
                run.iter().for_each(|q| put(*q));
            }
            rest = after;
        }
    }
}
/// What is so far outside of the picture that no road is wide enough to reach in, and no curve large enough, in pixels.
const AROUND: f32 = 16.0;

/// The level whose detail suits this scale. Levels are stored finest first.
fn level_for(mpp: f32) -> usize {
    if mpp < 8.0 { 0 } else if mpp < 40.0 { 1 } else { 2 }
}
fn tile_size(level: usize) -> i32 {
    1 << (WORLD_BITS - ZOOMS[level] as u32)
}

struct Cached {
    level: usize,
    tx: u32,
    ty: u32,
    used: u32,
    /// There was memory for all of it. If not, it is read again for the next picture.
    whole: bool,
    tile: Box<Tile>,
}

/// Does two jobs at the same time.
pub type Both = fn(&mut (dyn FnMut() + Send), &mut (dyn FnMut() + Send));
/// Rank, class, tile, and the feature times four, plus 1 if it touches the upper half of the picture and 2 for the lower.
type Shape = (u8, Class, u16, u32);

/// Tiles kept decoded: enough for the largest view plus the next row in any direction.
const CACHE: usize = 24;
/// And how much memory they may take together: less while others need it, but always enough for one picture.
const CACHE_BYTES: (usize, usize) = (250 << 10, 900 << 10);
/// What they leave free, for whoever needs some without asking.
const LEAVE: usize = 750 << 10;
/// While a way is being looked for, another tile is only read if so much is free: the largest takes nearly that.
const FOR_A_TILE: usize = 500 << 10;

/// Up to this scale the corners of the route are rounded.
const SMOOTH: f32 = 8.0;
/// And those of roads and rivers: they are thinner, and from farther away nobody sees it, but there are a thousand of them.
const SMOOTH_ROADS: f32 = 5.0;
/// How far a curve may leave its corner, as a part of the width of the road: what joins there still does.
const ROUND: f32 = 0.3;
/// How far the edge of a wood or lake may be from its corners, in pixels: the map has only a few points of it.
const SOFT: f32 = 4.0;

/// What to put on the map besides the ground and the roads.
#[derive(Clone, Copy)]
pub struct Extras {
    pub labels: bool,
    /// Which layers there are.
    pub on: Settings,
}

/// What drawing one half of the map needs besides the map; kept between frames, so that it settles into no
/// allocation.
#[derive(Default)]
struct Hand {
    pts: Vec<P>,
    /// The points as they are in the map, before their corners are rounded.
    raw: Vec<P>,
    ends: Vec<usize>,
    /// Which corners of an area must stay where they are: those at the edge of a tile, where the next one goes on.
    fixed: Vec<bool>,
    /// What can be seen of each tile.
    zones: Vec<Zone>,
    buffers: Buffers,
    points: usize,
    /// When it began, and when the areas, the hills and the roads were done.
    began: u32,
    at: [u32; 3],
    /// The shapes found by whoever has this hand.
    found: Vec<Shape>,
}
impl Hand {
    fn took(&self) -> u32 {
        self.at[2].wrapping_sub(self.began)
    }
    /// How long the areas, the hills and the roads took.
    fn parts(&self) -> [u32; 3] {
        let a = [self.began, self.at[0], self.at[1], self.at[2]];
        [0, 1, 2].map(|i| a[i + 1].wrapping_sub(a[i]))
    }
}
/// Where to look for the shapes of a picture, and which of them there are.
struct Search<'s> {
    cache: &'s [Cached],
    tiles: &'s [(usize, TileTransform)],
    extras: Extras,
    mpp: f32,
    level: usize,
    /// The size of the picture, and the row where its lower part begins.
    size: (f32, f32),
    half: f32,
}
impl Search<'_> {
    /// Puts what is to be drawn of these tiles, one bit for each, into `order`, and sorts it.
    fn gather(&self, which: u32, order: &mut Vec<Shape>) {
        let Search { extras, mpp, level, size: (w, h), half, .. } = *self;
        let (paths, on) = (extras.on.on(Setting::Paths), |s| extras.on.on(s));
        order.clear();
        for (n, (ci, tt)) in self.tiles.iter().enumerate().filter(|(n, _)| which >> n & 1 != 0) {
            let tile = &self.cache[*ci].tile;
            let zone = tt.zone(w, h, 8.0);
            let mut put = |class: Class, fi: usize, f: &Feature| {
                let halves = tt.visible(f, w, h, half);
                if halves != 0 {
                    order.push((shown::rank(class, f.flags), class, n as u16, (fi as u32) << 2 | halves));
                }
            };
            for (class, range) in tile.groups() {
                let of_it = || tile.near(range.clone(), [zone.x0, zone.y0, zone.x1, zone.y1]).filter(|(_, f)| zone.touches(f.bbox));
                let least = shown::least(class, mpp, paths, extras.labels);
                // Without their layer cycleways look like lanes: left out, the streets they link would end in the air.
                if class == Class::Cycleway && !on(Setting::Cycleways) {
                    if shown::line(Class::Minor, mpp, paths).is_some() {
                        of_it().filter(|(_, f)| f.flags & flag::LABEL == 0 && !shown::hidden(f, mpp)).for_each(|(fi, f)| put(Class::Minor, fi, f));
                    }
                    continue;
                }
                // Where paths are not shown, those that link two roads are, and look like one.
                if least.is_none() && level == 0 && class.is_road() && class < Class::Cycleway && shown::line(Class::Minor, mpp, paths).is_some() {
                    of_it().filter(|(_, f)| shown::link(f)).for_each(|(fi, f)| put(Class::Minor, fi, f));
                }
                let Some(least) = least.filter(|_| shown::layer(class).is_none_or(on)) else { continue };
                for (fi, f) in of_it() {
                    if !(!extras.labels && f.flags & flag::LABEL != 0 || shown::hidden(f, mpp) || least > 0.0 && tt.size(f) < least) {
                        // A few metres of cycleway between two streets are a green speck. They look like the street.
                        let short = class == Class::Cycleway && f.flags & flag::SHORT != 0;
                        put(if short { Class::Minor } else { class }, fi, f);
                    }
                }
            }
        }
        order.sort_unstable();
    }
}
/// Both sorted lists as one.
fn merge(a: &[Shape], b: &[Shape], all: &mut Vec<Shape>) {
    all.clear();
    all.reserve(a.len() + b.len());
    let (mut a, mut b) = (a.iter().copied().peekable(), b.iter().copied().peekable());
    while let Some(next) = match (a.peek(), b.peek()) {
        (Some(x), Some(y)) if y < x => b.next(),
        (Some(_), _) => a.next(),
        _ => b.next(),
    } {
        all.push(next);
    }
}
/// How the picture is best cut in two so that both parts take as long, from how long they took: a part of its height.
fn fair(cut: f32, upper: u32, lower: u32) -> f32 {
    if upper == 0 || lower == 0 {
        return cut;
    }
    let (up, low) = (upper as f32, lower as f32);
    let each = (up + low) / 2.0;
    let best = if up > low { cut * each / up } else { 1.0 - (1.0 - cut) * each / low };
    // Half the way: the next picture is not quite the same.
    ((cut + best) / 2.0).clamp(0.2, 0.8)
}
/// Whether it is drawn with gaps: paths, what is not paved, and the sleepers of a railway.
fn dashes(class: Class, f: &Feature) -> bool {
    matches!(class, Class::Path | Class::Track | Class::Rail) || class.is_road() && f.class == class && f.flags & flag::UNPAVED != 0
}
/// All shapes of a picture, in their order, and what decides how they look.
struct Shapes<'s> {
    cache: &'s [Cached],
    tiles: &'s [(usize, TileTransform)],
    order: &'s [Shape],
    first_line: usize,
    th: &'s Theme,
    mpp: f32,
    paths: bool,
    relief: Option<Relief<'s>>,
    timer: Option<fn() -> u32>,
}
impl Shapes<'_> {
    /// Hills and contour lines, over the woods and lakes and below the roads.
    fn ground(&self, c: &mut Canvas, top: i32) {
        if let Some(r) = &self.relief {
            r.shade(c, top, self.th.relief);
            r.lines(c, top, self.th.contour);
        }
    }
    /// Draws what touches the half `half` (1 for the upper, 2 for the lower), which starts `top` pixels down.
    fn draw(&self, c: &mut Canvas, half: u32, top: f32, hand: &mut Hand) {
        let Shapes { th, mpp, paths, .. } = *self;
        let tick = || self.timer.map_or(0, |c| c());
        let Hand { pts, raw, ends, fixed, zones, buffers, points, began, at, .. } = hand;
        c.swap_buffers(buffers);
        zones.clear();
        zones.extend(self.tiles.iter().map(|(_, tt)| {
            let mut tt = *tt;
            tt.o.y -= top;
            tt.zone(c.w as f32, c.h as f32, AROUND)
        }));
        *began = tick();
        (*points, *at) = (0, [*began; 3]);
        // How the lines of the class at hand look: they come one class after the other.
        let mut look = (None, None);
        for (k, &(_, class, n, fi)) in self.order.iter().enumerate() {
            if k == self.first_line {
                at[0] = tick();
                self.ground(c, top as i32);
                at[1] = tick();
            }
            if fi & half == 0 || class.is_place() {
                continue;
            }
            if look.0 != Some(class) {
                look = (Some(class), shown::line(class, mpp, paths));
            }
            let (ci, mut tt) = self.tiles[n as usize];
            tt.o.y -= top;
            let tile = &self.cache[ci].tile;
            let f = tile.features[(fi >> 2) as usize];
            // Only a name for the road below it, unless it is here as a link, in the place of a road. Private drives are
            // not in the map, but those with a name are streets, and this is all there is of them.
            if f.flags & flag::LABEL != 0 && f.class == class && (class != Class::Service || f.name == NO_STRING) {
                continue;
            }
            pts.clear();
            ends.clear();
            // What the whole of can be seen needs no thinning.
            let zone = zones[n as usize];
            let whole = zone.holds(f.bbox);
            for r in f.rings.0..f.rings.1 {
                let ring = tile.ring(r);
                // Points closer than this add work, not detail.
                let far = |p: P, l: &P, near: f32| (p.x - l.x).abs() + (p.y - l.y).abs() > near;
                if class.is_area() {
                    raw.clear();
                    fixed.clear();
                    let mut put = |q: (i16, i16)| {
                        let p = tt.pt(q);
                        if raw.last().is_none_or(|l| far(p, l, 0.9)) {
                            raw.push(p);
                            fixed.push([q.0, q.1].iter().any(|v| *v <= 0 || *v as i32 >= 1 << EXTENT_BITS));
                        }
                    };
                    if whole { ring.iter().for_each(|q| put(*q)) } else { zone.thin(ring, put) }
                    soften_ring(raw, fixed, SOFT, (c.w as f32, c.h as f32), pts);
                } else {
                    let start = pts.len();
                    let mut put = |q| {
                        let p = tt.pt(q);
                        if pts.len() == start || far(p, &pts[pts.len() - 1], 0.6) {
                            pts.push(p);
                        }
                    };
                    // Where the dashes are must not depend on what can be seen.
                    if whole || dashes(class, &f) { ring.iter().for_each(|q| put(*q)) } else { zone.thin(ring, put) }
                    pts.extend(ring.last().map(|q| tt.pt(*q)));
                }
                ends.push(pts.len());
            }
            // From farther away nobody sees the corners.
            if let Some(l) = look.1.filter(|l| mpp < SMOOTH_ROADS && l.width > 1.3 && !class.is_area() && pts.len() > 2) {
                core::mem::swap(pts, raw);
                pts.clear();
                soften(raw, (l.width * ROUND).max(1.0), pts);
            }
            *points += pts.len();
            let color = th.fill(class);
            let Some(l) = look.1 else {
                let mut from = 0;
                let rings = ends.iter().map(|&e| &pts[core::mem::replace(&mut from, e)..e]);
                c.polygon(rings, color, true);
                continue;
            };
            // A tunnel is only a shadow of a road. From farther away its two tubes would be a wide band across the town.
            let tunnel = f.flags & flag::TUNNEL != 0;
            let l = shown::Look { width: if tunnel && mpp > 5.0 { (l.width * 0.55).max(1.0) } else { l.width }, ..l };
            let color = if tunnel { mix(th.land, color, 11) } else if l.ink < 32 { mix(th.land, color, l.ink) } else { color };
            match class {
                Class::Path => c.dashed(pts, l.width, 2.5, 2.5, color),
                Class::Track => c.dashed(pts, l.width, 5.0, 2.5, color),
                // What is not paved is not a whole line.
                _ if dashes(class, &f) && class != Class::Rail => c.dashed(pts, l.width, 7.0, 3.0, color),
                _ => {
                    c.polyline(pts, l.width, color, 32);
                    // Strokes end with a straight cut, which shows where a wide road ends.
                    if class.is_road() && l.width >= 3.0 {
                        [pts.first(), pts.last()].into_iter().flatten().for_each(|p| c.disc(p.x, p.y, l.width * 0.5, color));
                    }
                    if class == Class::Rail && l.width > 1.0 {
                        c.dashed(pts, 3.0, 1.0, 6.0, color);
                    }
                }
            }
        }
        if self.first_line == self.order.len() {
            at[0] = tick();
            self.ground(c, top as i32);
            at[1] = tick();
        }
        at[2] = tick();
        c.swap_buffers(buffers);
    }
}

pub struct MapRenderer<'a> {
    pub maps: Atlas<'a>,
    pub heights: Heights<'a>,
    cache: Vec<Cached>,
    clock: u32,
    /// Tiles, tiles decoded, shapes, points and level of the last frame.
    pub(crate) counts: (usize, usize, usize, usize, usize),
    /// A microsecond clock, where there is one, and how long each part of the last frame took.
    pub timer: Option<fn() -> u32>,
    pub stages: [u32; 6],
    /// Runs two things at the same time and returns when both are done, where there is a second processor.
    pub both: Option<Both>,
    // Reused between frames, so drawing settles into no allocation.
    order: Vec<Shape>,
    hands: [Hand; 2],
    /// Where the picture is cut in two for the two processors, as a part of its height.
    cut: f32,
    /// Whether the tiles were made ready with the paths in mind.
    paths: bool,
    /// How much memory the tiles may take.
    budget: usize,
    /// How much is free right now, where one can ask.
    pub free: Option<fn() -> usize>,
    /// Some tiles had to wait for memory, so the last picture has holes.
    pub holes: bool,
    /// Finished names: which font, the text, when it was last used.
    names: RefCell<Vec<(bool, String, u32, Rc<Label>)>>,
}

/// Screen boxes already taken by a label, and the size of the screen: half a name is worse than none.
struct Taken(Vec<(f32, f32, f32, f32)>, (f32, f32));
impl Taken {
    fn claim(&mut self, cx: f32, cy: f32, ex: f32, ey: f32) -> bool {
        let b = (cx - ex, cy - ey, cx + ex, cy + ey);
        let free = b.0 >= 0.0 && b.1 >= 0.0 && b.2 <= self.1.0 && b.3 <= self.1.1 && self.0.iter().all(|o| b.2 < o.0 || o.2 < b.0 || b.3 < o.1 || o.3 < b.1);
        if free {
            self.0.push(b);
        }
        free
    }
}

impl<'a> MapRenderer<'a> {
    pub fn new(maps: impl Into<Atlas<'a>>) -> Self {
        Self { maps: maps.into(), heights: Heights::default(), cache: Vec::new(), clock: 0, counts: (0, 0, 0, 0, 0), timer: None, stages: [0; 6], both: None, order: Vec::new(), hands: Default::default(), cut: 0.5, paths: false, budget: CACHE_BYTES.1, free: None, holes: false, names: RefCell::default() }
    }

    /// A name ready to draw. The same ones are on the screen picture after picture.
    pub(crate) fn name(&self, fonts: &Fonts, large: bool, text: &str) -> Rc<Label> {
        const KEEP: usize = 48;
        let mut names = self.names.borrow_mut();
        if let Some(n) = names.iter_mut().find(|n| n.0 == large && n.1 == text) {
            n.2 = self.clock;
            return n.3.clone();
        }
        let l = Rc::new(if large { &fonts.text } else { &fonts.small }.label(text));
        if names.len() >= KEEP {
            if let Some(i) = (0..names.len()).min_by_key(|&i| names[i].2) {
                names.swap_remove(i);
            }
        }
        names.push((large, text.into(), self.clock, l.clone()));
        l
    }

    /// Takes other maps from now on.
    pub fn set_maps(&mut self, maps: Atlas<'a>) {
        self.maps = maps;
        self.cache.clear();
    }
    /// Somewhere to look at before there is a position.
    pub fn middle(&self) -> Option<Pt> {
        self.maps.maps().iter().max_by_key(|m| m.len).map(|m| m.middle())
    }

    pub fn gauge(&self, g: &mut Gauges) {
        (g.tiles, g.tiles_read, g.shapes, g.points, g.level) = self.counts;
    }

    /// Outlines the tiles, for the developer display.
    pub fn draw_grid(&self, c: &mut Canvas, v: &View, th: &Theme) {
        let size = tile_size(level_for(v.mpp));
        let b = v.bounds(c.w, c.h, 0.0);
        let pt = |x: i32, y: i32| v.to_screen(Pt::new(x, y));
        for x in b.x0 / size..=b.x1 / size + 1 {
            c.line(pt(x * size, b.y0), pt(x * size, b.y1), 1.0, th.alert, 20);
        }
        for y in b.y0 / size..=b.y1 / size + 1 {
            c.line(pt(b.x0, y * size), pt(b.x1, y * size), 1.0, th.alert, 20);
        }
    }

    /// Reads the tiles of a picture that are not in the cache yet, and tells where each one is. What has to go to
    /// make room goes first: for a moment there would be too much of both.
    fn want(&mut self, level: usize, tiles: &[(u32, u32)]) -> Vec<(usize, (u32, u32))> {
        self.clock += 1;
        let now = self.clock;
        let is = |c: &Cached, t: &(u32, u32)| (c.level, c.tx, c.ty) == (level, t.0, t.1);
        self.cache.retain(|c| c.whole);
        self.cache.iter_mut().filter(|c| tiles.iter().any(|t| is(c, t))).for_each(|c| c.used = now);
        let missing: Vec<(u32, u32)> = tiles.iter().filter(|t| !self.cache.iter().any(|c| is(c, t))).copied().collect();
        if !missing.is_empty() {
            self.trim(now, self.budget * 2 / 3, CACHE - missing.len());
        }
        self.holes = false;
        for (tx, ty) in missing {
            if waits(User::Map) && self.free.is_some_and(|free| left(User::Map, free()) < FOR_A_TILE) {
                self.holes = true;
                break;
            }
            // Where there is no map, that is worth remembering too: looking again costs time.
            let before = MISSED.load(Relaxed);
            let found = self.maps.tile(ZOOMS[level], tx, ty);
            let raw_overview = found.as_ref().is_some_and(|b| b.raw_overview);
            let mut tile = Box::new(found.map_or(Tile::default(), |b| Tile::decode_shown(&b, self.paths && level == 0)));
            let whole = !tile.cramped && MISSED.load(Relaxed) == before;
            self.holes |= !whole;
            if level == 1 && raw_overview {
                shown::unmark(&mut tile);
                let _ = loose::hide(&mut tile);
            }
            let size = tile_size(level);
            let metre = 1.0 / (Pt::new(tx as i32 * size, ty as i32 * size).metres_per_unit() * (size >> EXTENT_BITS) as f32);
            tile.find_trails(metre, if level == 0 { 1.8 } else { 0.9 });
            if level == 0 && self.paths {
                tile.drop_pavements(12.0 * metre);
            }
            tile.sort();
            tile.find_road_passes(90.0 * metre);
            if level == 0 {
                tile.hide_scraps(120.0 * metre, 400.0 * metre, 8.0 * metre, self.paths);
            }
            self.counts.1 += 1;
            self.cache.push(Cached { level, tx, ty, used: now, whole, tile });
        }
        holds(User::Map, self.bytes());
        tiles.iter().filter_map(|t| Some((self.cache.iter().position(|c| is(c, t))?, *t))).collect()
    }
    /// Forgets what has not been needed for longest, until the rest fits. What the last picture showed stays. A
    /// tile of a city takes thirty times the memory of one in the mountains, so counting them is not enough.
    fn trim(&mut self, last: u32, bytes: usize, count: usize) {
        let mut all = self.bytes();
        while all > bytes || self.cache.len() > count {
            let Some(i) = (0..self.cache.len()).filter(|&i| self.cache[i].used < last).min_by_key(|&i| self.cache[i].used) else { break };
            all -= self.cache.swap_remove(i).tile.bytes();
        }
    }
    /// How much memory is free now: the tiles take a part of it, and give it back when it gets less.
    pub fn set_free(&mut self, free: usize) {
        let more = if waits(User::Map) { 0 } else { left(User::Map, free) };
        self.budget = (self.bytes() + more).saturating_sub(LEAVE).clamp(CACHE_BYTES.0, CACHE_BYTES.1);
        self.trim(self.clock, self.budget, CACHE);
        holds(User::Map, self.bytes());
    }
    /// Lets go of everything it has kept.
    pub fn forget(&mut self) {
        self.cache = Vec::new();
        self.heights.forget();
        holds(User::Map, 0);
        self.order = Vec::new();
        self.names.borrow_mut().clear();
    }
    /// How much memory the tiles take that are kept.
    pub fn bytes(&self) -> usize {
        self.cache.iter().map(|c| c.tile.bytes()).sum()
    }

    /// The land, as far as there are maps. Beyond them it is not to look like a place where there is nothing.
    fn backdrop(&self, c: &mut Canvas, v: &View, view: &Rect, th: &Theme) {
        let d = WORLD_BITS - SQUARE_ZOOM as u32;
        let cut = |a: &Rect, b: &Rect| Rect { x0: a.x0.max(b.x0), y0: a.y0.max(b.y0), x1: a.x1.min(b.x1), y1: a.y1.min(b.y1) };
        let (mut land, mut everywhere) = (Vec::new(), true);
        for y in view.y0.max(0) >> d..=view.y1.max(0) >> d {
            for x in view.x0.max(0) >> d..=view.x1.max(0) >> d {
                let square = cut(&square_bounds((x as u32, y as u32)), view);
                let mut whole = false;
                for m in self.maps.near(SQUARE_ZOOM, x as u32, y as u32) {
                    let r = cut(&m.bounds, &square);
                    whole |= r == square;
                    if r.x0 < r.x1 && r.y0 < r.y1 && !land.contains(&r) {
                        land.push(r);
                    }
                }
                everywhere &= whole;
            }
        }
        c.clear(if everywhere { th.land } else { th.nowhere });
        if everywhere {
            return;
        }
        // A little larger, so that there is no line between two of them.
        let more = (v.mpp / v.centre.metres_per_unit()) as i32 + 1;
        for r in land {
            let corners = [(r.x0 - more, r.y0 - more), (r.x1 + more, r.y0 - more), (r.x1 + more, r.y1 + more), (r.x0 - more, r.y1 + more)];
            c.polygon(core::iter::once(&corners.map(|(x, y)| v.to_screen(Pt::new(x, y)))[..]), th.land, true);
        }
    }

    /// Draws the ground, water and roads, then hands over to `middle` (the route goes there), then the
    /// labels on top. `avoid` are screen boxes labels must keep out of.
    pub fn draw(
        &mut self,
        c: &mut Canvas,
        v: &View,
        th: &Theme,
        fonts: &Fonts,
        avoid: &[(f32, f32, f32, f32)],
        extras: Extras,
        middle: impl FnOnce(&mut Canvas),
    ) {
        let timer = self.timer;
        let tick = || timer.map_or(0, |c| c());
        let mut at = [tick(); 6];
        self.counts = (0, 0, 0, 0, 0);
        self.clock += 1;
        let (w, h) = (c.w as f32, c.h as f32);
        let t = v.transform();
        let level = level_for(v.mpp);
        let size = tile_size(level);
        let b = v.bounds(c.w, c.h, 8.0);
        self.backdrop(c, v, &b, th);
        let shift = size.trailing_zeros();
        let mut wanted: Vec<(u32, u32)> = Vec::new();
        for ty in b.y0.max(0) >> shift..=b.y1.max(0) >> shift {
            for tx in b.x0.max(0) >> shift..=b.x1.max(0) >> shift {
                // A view far larger than the cache would thrash it; the scales on offer never ask for it.
                if wanted.len() < CACHE {
                    wanted.push((tx as u32, ty as u32));
                }
            }
        }
        let at_tile = |(tx, ty): (u32, u32)| t.tile(Pt::new(tx as i32 * size, ty as i32 * size), size >> EXTENT_BITS);
        if core::mem::replace(&mut self.paths, extras.on.on(Setting::Paths)) != self.paths {
            self.cache.retain(|c| c.level != 0);
        }
        let tiles: Vec<(usize, TileTransform)> = self.want(level, &wanted).into_iter().map(|(i, t)| (i, at_tile(t))).collect();

        let half = if self.both.is_some() && self.timer.is_some() { (c.h as f32 * self.cut) as i32 } else { c.h / 2 };
        let mut order = core::mem::take(&mut self.order);
        let search = Search { cache: &self.cache, tiles: &tiles, extras, mpp: v.mpp, level, size: (w, h), half: half as f32 };
        match self.both {
            Some(both) if tiles.len() > 1 => {
                // Each tile goes to who has less to look through so far.
                let (mut mine, mut load) = ([0u32; 2], [0; 2]);
                for (n, (ci, _)) in tiles.iter().enumerate() {
                    let i = (load[1] < load[0]) as usize;
                    mine[i] |= 1 << n;
                    load[i] += self.cache[*ci].tile.features.len();
                }
                let [one, two] = &mut self.hands;
                both(&mut || search.gather(mine[0], &mut one.found), &mut || search.gather(mine[1], &mut two.found));
                merge(&one.found, &two.found, &mut order);
            }
            _ => search.gather(u32::MAX, &mut order),
        }
        at[1] = tick();
        let first_line = order.partition_point(|o| o.0 < shown::LINES);
        (self.counts.0, self.counts.2, self.counts.4) = (tiles.len(), order.len(), level);

        let relief = if extras.on.on(Setting::Relief) { self.heights.look(v, c.w, c.h) } else { None };
        at[2] = tick();
        let shapes = Shapes { cache: &self.cache, tiles: &tiles, order: &order, first_line, th, mpp: v.mpp, paths: extras.on.on(Setting::Paths), relief, timer };
        let [one, two] = &mut self.hands;
        {
            let (mut upper, mut lower) = c.halves(half);
            let mut a = || shapes.draw(&mut upper, 1, 0.0, one);
            let mut b = || shapes.draw(&mut lower, 2, half as f32, two);
            match self.both {
                Some(both) => both(&mut a, &mut b),
                None => {
                    a();
                    b();
                }
            }
        }
        self.counts.3 = one.points + two.points;
        self.cut = fair(self.cut, one.took(), two.took());
        // Side by side whoever took longer counts, one after the other both do.
        let (a, b) = (one.parts(), two.parts());
        let drawn = if self.both.is_none() { [0, 1, 2].map(|i| a[i] + b[i]) } else if one.took() < two.took() { b } else { a };
        at[3] = tick();
        middle(c);
        at[4] = tick();

        if extras.labels {
            let mut taken = Taken(avoid.to_vec(), (w, h));
            self.places(c, v, th, fonts, &order, &tiles, &mut taken);
            let mut pts = core::mem::take(&mut self.hands[0].pts);
            if extras.on.on(Setting::Names) {
                self.road_labels(c, v, th, fonts, &order, &tiles, &mut taken, &mut pts);
            }
            self.hands[0].pts = pts;
        }
        at[5] = tick();
        let took = |i: usize| at[i + 1].wrapping_sub(at[i]);
        self.stages = [took(0), drawn[0], took(1) + drawn[1], drawn[2], took(3), took(4)];
        self.order = order;
        self.trim(self.clock, self.budget, CACHE);
    }

    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    fn places(
        &self,
        c: &mut Canvas,
        v: &View,
        th: &Theme,
        fonts: &Fonts,
        order: &[Shape],
        tiles: &[(usize, TileTransform)],
        taken: &mut Taken,
    ) {
        let places = &order[order.partition_point(|o| !o.1.is_place())..];
        let mut named = 0;
        // The signs drawn so far.
        let mut signs: Vec<(Class, P)> = Vec::new();
        // The names of its quarters say nothing about a town as long as all of it is on the screen, nor do its hills.
        let mut towns: Vec<(P, f32)> = Vec::new();
        for (ci, tt) in tiles {
            let tile = &self.cache[*ci].tile;
            for (class, range) in tile.groups().filter(|g| shown::quarters(g.0, v.mpp) > 0.0) {
                towns.extend(tile.features[range].iter().map(|f| (tt.pt(tile.ring(f.rings.0)[0]), shown::quarters(class, v.mpp) / v.mpp)));
            }
        }
        // A pass with a road is what a ride leads to, so it goes before villages and higher places without one.
        let road = |o: &&Shape| o.1 == Class::Pass && self.cache[tiles[o.2 as usize].0].tile.features[(o.3 >> 2) as usize].flags & flag::ROAD != 0;
        let first = |o: &&Shape| matches!(o.1, Class::City | Class::Town);
        let all = || places.iter();
        for o in all().filter(first).chain(all().filter(road)).chain(all().filter(|o| !first(o) && !road(o))) {
            let &(_, class, n, fi) = o;
            if class == Class::Pass && v.mpp > shown::until(class, road(&o)) {
                continue;
            }
            let (ci, tt) = tiles[n as usize];
            let tile = &self.cache[ci].tile;
            let f = tile.features[(fi >> 2) as usize];
            let p = tt.pt(tile.ring(f.rings.0)[0]);
            if matches!(class, Class::Village | Class::Pass | Class::Peak) && towns.iter().any(|(q, r)| (p.x - q.x) * (p.x - q.x) + (p.y - q.y) * (p.y - q.y) < r * r) {
                continue;
            }
            if p.x < 2.0 || p.y < 2.0 || p.x > c.w as f32 - 2.0 || p.y > c.h as f32 - 2.0 {
                continue;
            }
            if class.is_stop() {
                let near = signs.iter().any(|(k, q)| *k == class && (q.x - p.x).abs().max((q.y - p.y).abs()) < shown::APART);
                let half = SIGN as f32 / 2.0 + 1.0;
                if !near && p.x > half && p.x < c.w as f32 - half && taken.claim(p.x, p.y, half, half) {
                    signs.push((class, p));
                    sign(c, p, class);
                }
                continue;
            }
            let Some(name) = tile.text(f.name) else { continue };
            let height = matches!(class, Class::Peak | Class::Pass);
            let font = if matches!(class, Class::City | Class::Town) { &fonts.text } else { &fonts.small };
            let ink = if height { th.nature_label } else { th.label };
            if first(&o) && named >= shown::towns(v.mpp) {
                continue;
            }
            // Only what finds a place is made ready to draw.
            let (name, more) = font.two(name, 112);
            let lw = font.width(&name).max(more.as_ref().map_or(0, |m| font.width(m))) + 6;
            let lh = font.height * (1 + more.is_some() as i32) + 4;
            // Heights and names of cols matter to a cyclist, so they get a mark and a second line.
            let below = if height { 5.0 + lh as f32 / 2.0 } else { 0.0 };
            let ele = tile.text(f.reference).filter(|_| height).map(|e| self.name(fonts, false, e));
            let extra = ele.as_ref().map_or(0.0, |e| e.h as f32 - 5.0);
            let half = lw.max(ele.as_ref().map_or(0, |e| e.w)) as f32 / 2.0;
            // Keep the whole label on the screen.
            let x = p.x.clamp(half + 1.0, (c.w as f32 - half - 1.0).max(half + 1.0));
            // Below the mark, or above it where something else is in the way. A town has no mark, so its name may move
            // farther: somebody in the middle of it should still see where they are.
            let mut fits = |up: f32| taken.claim(x, p.y + up * (below + extra) / 2.0, half, (lh as f32 + extra + below) / 2.0);
            let y = if fits(1.0) {
                p.y + below
            } else if height && fits(-1.0) {
                p.y - below - extra
            } else if let Some(d) = [18.0, -20.0, 32.0, -34.0].into_iter().find(|d| first(&o) && taken.claim(x, p.y + d, half, lh as f32 / 2.0)) {
                p.y + d
            } else {
                continue;
            };
            if height {
                let s = if class == Class::Pass { [(-5.0, -3.0), (5.0, -3.0), (0.0, 3.5)] } else { [(-4.5, 3.5), (4.5, 3.5), (0.0, -4.0)] };
                let tri = s.map(|(dx, dy)| P::new(p.x + dx, p.y + dy));
                c.shape(&s.map(|(dx, dy)| P::new(p.x + dx * 1.45, p.y + dy * 1.45)), th.halo);
                c.shape(&tri, ink);
            }
            named += first(&o) as usize;
            let up = if more.is_some() { font.height as f32 / 2.0 } else { 0.0 };
            self.name(fonts, first(&o), &name).draw(c, x, y - up, (0.0, 1.0), ink, th.halo);
            if let Some(m) = more {
                self.name(fonts, first(&o), &m).draw(c, x, y + up, (0.0, 1.0), ink, th.halo);
            }
            if let Some(e) = ele {
                e.draw(c, x, y + (lh + e.h) as f32 / 2.0 - 5.0, (0.0, 1.0), ink, th.halo);
            }
        }
    }

    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    fn road_labels(
        &self,
        c: &mut Canvas,
        v: &View,
        th: &Theme,
        fonts: &Fonts,
        order: &[Shape],
        tiles: &[(usize, TileTransform)],
        taken: &mut Taken,
        pts: &mut Vec<P>,
    ) {
        let (names, shields) = (v.mpp <= 4.0, v.mpp <= 45.0);
        if !shields {
            return;
        }
        // Each road is named once per screen.
        let mut done: Vec<(&str, P)> = Vec::new();
        for &(_, class, n, fi) in order.iter().rev().filter(|o| o.1.is_road()) {
            let (ci, tt) = tiles[n as usize];
            let tile = &self.cache[ci].tile;
            let f = tile.features[(fi >> 2) as usize];
            let reference = tile.text(f.reference).filter(|_| class >= Class::Tertiary);
            let name = tile.text(f.name).filter(|_| names && class >= Class::Service);
            for (text, shield) in [(reference, true), (name, false)] {
                let Some(text) = text else { continue };
                let near = |p: P| done.iter().any(|(t, q)| *t == text && (p.x - q.x).abs() + (p.y - q.y).abs() < 190.0);
                pts.clear();
                pts.extend(tile.ring(f.rings.0).iter().map(|&q| tt.pt(q)));
                let font = &fonts.small;
                let need = font.width(text) as f32 + if shield { 0.0 } else { 6.0 };
                if shield {
                    let Some((p, _)) = straight_run(pts, 24.0, c.w as f32, c.h as f32) else { continue };
                    if near(p) || !taken.claim(p.x, p.y, need / 2.0 + 5.0, 9.0) {
                        continue;
                    }
                    let (x, y) = ((p.x - need / 2.0) as i32, (p.y - font.height as f32 / 2.0) as i32);
                    c.round_rect(x - 4, y - 1, need as i32 + 8, font.height + 2, 3, th.rail);
                    c.round_rect(x - 3, y, need as i32 + 6, font.height, 2, th.shield);
                    font.draw(c, x, y, text, th.shield_text);
                    done.push((text, p));
                } else {
                    let Some((p, (mut dx, mut dy))) = straight_run(pts, need, c.w as f32, c.h as f32) else { continue };
                    if dx < 0.0 {
                        (dx, dy) = (-dx, -dy);
                    }
                    let (ex, ey) = (need / 2.0 * dx + 7.0 * dy.abs(), need / 2.0 * dy.abs() + 7.0 * dx);
                    if near(p) || !taken.claim(p.x, p.y, ex, ey) {
                        continue;
                    }
                    let l = self.name(fonts, false, text);
                    l.draw(c, p.x, p.y, (dy, dx), th.label, th.halo);
                    done.push((text, p));
                }
            }
        }
    }
}

/// The middle and direction of a stretch at least `need` pixels long, nearly straight and on the screen.
fn straight_run(pts: &[P], need: f32, w: f32, h: f32) -> Option<(P, (f32, f32))> {
    let inside = |p: &P| p.x > 6.0 && p.x < w - 6.0 && p.y > 6.0 && p.y < h - 6.0;
    let mut best: Option<(f32, P, (f32, f32))> = None;
    let mut i = 0;
    while i + 1 < pts.len() {
        // Clip the first piece to the screen by stepping along it, then grow while it stays straight.
        let (a, b) = (pts[i], pts[i + 1]);
        let len = root((b.x - a.x) * (b.x - a.x) + (b.y - a.y) * (b.y - a.y));
        let steps = (len / 8.0).clamp(1.0, 400.0) as i32;
        let on = |k: i32| P::new(a.x + (b.x - a.x) * k as f32 / steps as f32, a.y + (b.y - a.y) * k as f32 / steps as f32);
        let Some(k0) = (0..=steps).find(|&k| inside(&on(k))) else {
            i += 1;
            continue;
        };
        let start = on(k0);
        let k1 = (k0..=steps).take_while(|&k| inside(&on(k))).last().unwrap_or(k0);
        let mut end = on(k1);
        let mut j = i + 1;
        if k1 == steps {
            while j + 1 < pts.len() && inside(&pts[j + 1]) {
                let q = pts[j + 1];
                let (dx, dy) = (q.x - start.x, q.y - start.y);
                let l = root(dx * dx + dy * dy).max(0.01);
                let bent = pts[i + 1..=j].iter().any(|m| ((m.x - start.x) * dy - (m.y - start.y) * dx).abs() / l > 3.0);
                if bent {
                    break;
                }
                end = q;
                j += 1;
            }
        }
        let (dx, dy) = (end.x - start.x, end.y - start.y);
        let l = root(dx * dx + dy * dy);
        if l >= need && best.as_ref().is_none_or(|b| l > b.0) {
            best = Some((l, P::new((start.x + end.x) / 2.0, (start.y + end.y) / 2.0), (dx / l, dy / l)));
        }
        i = j.max(i + 1);
    }
    best.map(|(_, p, d)| (p, d))
}

/// Turns a line of the world into one on the screen: only the points that matter, `None` where it leaves.
fn trace(t: &Transform, b: &Rect, pts: &[Pt], from: usize, mark: impl Fn(usize) -> u8, first: Option<P>) -> Vec<Option<(P, u8)>> {
    let mut out: Vec<Option<(P, u8)>> = Vec::new();
    out.push(first.map(|p| (p, 0)));
    let near = |j: usize| {
        let (p, q) = (pts[j], pts[(j + 1).min(pts.len() - 1)]);
        p.x.max(q.x) >= b.x0 && p.x.min(q.x) <= b.x1 && p.y.max(q.y) >= b.y0 && p.y.min(q.y) <= b.y1
    };
    let mut before = from > 0 && from < pts.len() && near(from - 1);
    for i in from..pts.len() {
        let here = near(i);
        if !here && !before {
            if !matches!(out.last(), Some(None)) {
                out.push(None);
            }
            continue;
        }
        before = here;
        let p = t.pt(pts[i]);
        if let Some(Some((l, _))) = out.last() {
            if (l.x - p.x).abs() + (l.y - p.y).abs() < 1.5 && i + 1 != pts.len() {
                continue;
            }
        }
        out.push(Some((p, mark(i))));
    }
    out
}

/// Where the route uses a road twice, only the pass that comes first is drawn: arrowheads both ways at once, or the
/// colour of the way back up a hill, tell nothing. The other one shows once that has been ridden.
fn first_pass(line: Vec<Option<(P, u8)>>, width: f32, w: i32, h: i32) -> Vec<Option<(P, u8)>> {
    const STEP: f32 = 3.0;
    const CELL: i32 = 4;
    // So many steps in a row on a road that is taken already are a stretch of it, and not a crossing.
    const RUN: usize = 9;
    let (cols, rows) = ((w + 40) / CELL, (h + 40) / CELL);
    // When a cell was passed first.
    let mut seen = alloc::vec![0u16; (cols * rows) as usize];
    let count = |a: P, b: P| ((root((b.x - a.x) * (b.x - a.x) + (b.y - a.y) * (b.y - a.y)) / STEP) as usize).clamp(1, 400);
    let mut twice: Vec<bool> = Vec::new();
    let near: &[(i32, i32)] = if width >= 7.0 { &[(0, 0), (1, 0), (-1, 0), (0, 1), (0, -1)] } else { &[(0, 0)] };
    let mut n = 1u16;
    for s in line.windows(2) {
        let (Some((a, _)), Some((b, _))) = (s[0], s[1]) else { continue };
        let k = count(a, b);
        for i in 0..k {
            let p = a.lerp(b, (i as f32 + 0.5) / k as f32);
            let (x, y) = ((p.x as i32 + 20) / CELL, (p.y as i32 + 20) / CELL);
            n = n.saturating_add(1);
            let cell = |x: i32, y: i32| ((0..cols).contains(&x) && (0..rows).contains(&y)).then_some((y * cols + x) as usize);
            twice.push(near.iter().filter_map(|d| cell(x + d.0, y + d.1)).any(|c| seen[c] != 0 && n - seen[c] > 14));
            if let Some(c) = cell(x, y).filter(|c| seen[*c] == 0) {
                seen[c] = n;
            }
        }
    }
    // Neither a crossing nor a gap of a few steps counts.
    for (what, least) in [(true, RUN), (false, 6), (true, RUN)] {
        let mut i = 0;
        while i < twice.len() {
            let j = twice[i..].iter().position(|t| *t != twice[i]).map_or(twice.len(), |k| i + k);
            // The way on from the rider is always there.
            if twice[i] == what && j - i < least && (what || i > 0) && (what || j < twice.len()) {
                twice[i..j].fill(!what);
            }
            i = j;
        }
    }
    if !twice.contains(&true) {
        return line;
    }
    let mut out: Vec<Option<(P, u8)>> = Vec::with_capacity(line.len());
    let mut at = 0;
    let mut shown = true;
    for (q, s) in line.windows(2).enumerate() {
        if q == 0 {
            out.push(s[0]);
        }
        let (Some((a, _)), Some((b, m))) = (s[0], s[1]) else {
            // A new piece of the line begins or ends.
            if out.last().is_none_or(|l| l.is_some()) || s[1].is_some() {
                out.push(s[1]);
            }
            shown = true;
            continue;
        };
        let k = count(a, b);
        for i in 0..k {
            let hide = twice[at + i];
            if hide == shown {
                let p = a.lerp(b, i as f32 / k as f32);
                if hide {
                    out.push(Some((p, m)));
                    out.push(None);
                } else {
                    out.push(Some((p, m)));
                }
                shown = !hide;
            }
        }
        at += k;
        if shown {
            out.push(Some((b, m)));
        }
    }
    out
}

/// A route on the map.
pub struct Line<'l> {
    pub pts: &'l [Pt],
    pub dist: &'l [f32],
    /// How steep it is at each point, if known.
    pub steep: &'l [u8],
    /// Metres ridden, and the place on the line that belongs to it.
    pub along: Option<f32>,
    pub snapped: Option<Pt>,
    /// The point of the next turn, to be shown as an arrow on the road.
    pub turn: Option<usize>,
    pub color: Color,
    pub mark: Color,
}

/// The same line with its corners rounded, like the road it lies on. The colour changes in the middle of a corner.
fn curved(line: &[Option<(P, u8)>], room: f32) -> Vec<Option<(P, u8)>> {
    let mut out = Vec::with_capacity(line.len() * 2);
    for (i, p) in line.iter().enumerate() {
        match (i.checked_sub(1).and_then(|i| line[i]), *p, line.get(i + 1).copied().flatten()) {
            (Some((a, _)), Some((q, m)), Some((b, n))) => bend(a, q, b, room, |p, before| out.push(Some((p, if before { m } else { n })))),
            _ => out.push(*p),
        }
    }
    out
}

/// The route: a strong line full of arrowheads that say which way it goes, in the colour of the gradient where
/// it climbs. What has been ridden is not drawn; the trail shows that.
#[inline(never)]
pub fn draw_route(c: &mut Canvas, v: &View, th: &Theme, r: &Line) {
    let t = v.transform();
    let b = v.bounds(c.w, c.h, 14.0);
    let from = r.along.map_or(0, |a| r.dist.partition_point(|&d| d <= a));
    let width = (24.0 / v.mpp).clamp(4.5, 9.5);
    // Steps 0 and 1 are flat enough to leave the route in its own colour, but not for a moment in the middle of a climb.
    let climbs = |i: &usize| r.steep.get(*i).is_some_and(|s| *s > 1);
    let mark = |i: usize| {
        let near = |j: &usize| (r.dist[*j] - r.dist[i]).abs() < 400.0;
        match r.steep.get(i) {
            Some(&s) if s > 1 => s,
            Some(_) if (0..i).rev().take_while(near).any(|j| climbs(&j)) && (i..r.steep.len().min(r.dist.len())).take_while(near).any(|j| climbs(&j)) => 1,
            _ => 0,
        }
    };
    let line = first_pass(trace(&t, &b, r.pts, from, mark, r.snapped.map(|s| t.pt(s))), width, c.w, c.h);
    let line = if v.mpp < SMOOTH { curved(&line, width * ROUND) } else { line };
    c.path(line.iter().map(|p| p.map(|p| p.0)), width + 3.0, th.route_edge, 32);
    for k in 0..=5u8 {
        // Each piece has the colour of the point it leads to.
        let mut any = false;
        let mut last: Option<P> = None;
        let mut run: Vec<Option<P>> = Vec::new();
        for q in &line {
            match *q {
                Some((p, m)) if m == k => {
                    if let (Some(l), None) = (last, run.last().copied().flatten()) {
                        run.push(Some(l));
                    }
                    run.push(Some(p));
                    any |= last.is_some();
                }
                _ => {
                    if !matches!(run.last(), None | Some(None)) {
                        run.push(None);
                    }
                }
            }
            last = q.map(|q| q.0);
        }
        if any {
            c.path(run.into_iter(), width, if k == 0 { r.color } else { th.slope(k).0 }, 32);
        }
    }
    if width >= 5.0 {
        // Counted from the route itself, so that they do not slide as the map moves.
        let gap = 15.0f32;
        let mut phase = match (r.along, r.snapped) {
            (Some(a), Some(_)) => fmodf(a / v.mpp, gap),
            _ => 0.0,
        };
        let (r1, thick) = (width * 0.40, (width * 0.24).max(1.5));
        for s in line.windows(2) {
            let (Some((a, _)), Some((b, m))) = (s[0], s[1]) else {
                phase = 0.0;
                continue;
            };
            let (dx, dy) = (b.x - a.x, b.y - a.y);
            let l = root(dx * dx + dy * dy);
            if l < 0.01 {
                continue;
            }
            let (ux, uy) = (dx / l, dy / l);
            let ink = if m == 0 { r.mark } else { th.slope(m).1 };
            let mut d = gap - phase;
            while d <= l {
                let (x, y) = (a.x + ux * d, a.y + uy * d);
                let at = |f: f32, s: f32| P::new(x + ux * f - uy * s, y + uy * f + ux * s);
                let tip = at(r1 * 0.75, 0.0);
                c.line(at(-r1 * 0.45, r1), tip, thick, ink, 32);
                c.line(at(-r1 * 0.45, -r1), tip, thick, ink, 32);
                d += gap;
            }
            phase = fmodf(phase + l, gap);
        }
    }
    let show = |p: P| p.x > -8.0 && p.y > -8.0 && p.x < c.w as f32 + 8.0 && p.y < c.h as f32 + 8.0;
    // A loop shows its start until it has been left, and then its end: they are at one place.
    let same = from == 0 && r.pts.len() > 1 && r.dist[r.pts.len() - 1] > 800.0 && r.pts[0].units_to(r.pts[r.pts.len() - 1]) * t.k < 14.0;
    let ends = [(r.pts.last().filter(|_| !same), false), (r.pts.first().filter(|_| from == 0), true)];
    let shown: Vec<(P, bool)> = ends.into_iter().filter_map(|(p, s)| Some((t.pt(*p?), s))).filter(|e| show(e.0)).collect();
    for (p, start) in shown {
        c.disc(p.x, p.y, 8.0, th.route_edge);
        if start {
            c.disc(p.x, p.y, 6.5, rgb(0x2E9E5B));
            c.shape(&[P::new(p.x - 2.2, p.y - 3.4), P::new(p.x + 3.6, p.y), P::new(p.x - 2.2, p.y + 3.4)], 0xffff);
        } else {
            c.disc(p.x, p.y, 6.5, rgb(0x101216));
            for (x, y) in [(-3, -3), (1, -3), (-1, -1), (3, -1), (-3, 1), (1, 1), (-1, 3), (3, 3)] {
                c.rect(p.x as i32 + x - 1, p.y as i32 + y - 1, 2, 2, 0xffff);
            }
        }
    }
    if let Some(i) = r.turn.filter(|_| v.mpp <= 9.0) {
        turn_arrow(c, &t, th, r, i, v.mpp, width);
    }
}

/// Boxes that signs and names must leave free: the arrow of the next turn, and the way right ahead.
pub fn keep_clear(v: &View, r: &Line, out: &mut Vec<(f32, f32, f32, f32)>) {
    let t = v.transform();
    let end = r.dist.last().copied().unwrap_or(0.0);
    let mut clear = |d: f32, half: f32| {
        if d < end {
            let k = r.dist.partition_point(|x| *x < d).clamp(1, r.pts.len() - 1);
            let p = t.pt(r.pts[k - 1].lerp(r.pts[k], ((d - r.dist[k - 1]) / (r.dist[k] - r.dist[k - 1]).max(0.01)).clamp(0.0, 1.0)));
            out.push((p.x - half, p.y - half, p.x + half, p.y + half));
        }
    };
    if r.pts.len() < 2 {
        return;
    }
    if let Some(a) = r.along {
        (1..8).for_each(|i| clear(a + i as f32 * 14.0 * v.mpp, 6.0));
    }
    if let Some(i) = r.turn.filter(|_| v.mpp <= 9.0) {
        [-16.0, 0.0, 14.0, 28.0].into_iter().for_each(|px| clear(r.dist[i] + px * v.mpp, 9.0));
    }
}

/// The next turn as a bent arrow lying on the road.
fn turn_arrow(c: &mut Canvas, t: &Transform, th: &Theme, r: &Line, i: usize, mpp: f32, width: f32) {
    let at = |d: f32| {
        let k = r.dist.partition_point(|x| *x < d).clamp(1, r.pts.len() - 1);
        t.pt(r.pts[k - 1].lerp(r.pts[k], ((d - r.dist[k - 1]) / (r.dist[k] - r.dist[k - 1]).max(0.01)).clamp(0.0, 1.0)))
    };
    let (mid, end) = (r.dist[i], r.dist[r.dist.len() - 1]);
    let (a, b) = ((mid - 24.0 * mpp).max(r.along.unwrap_or(0.0)), (mid + 26.0 * mpp).min(end));
    if b - a < 12.0 * mpp || a > mid {
        return;
    }
    let first = r.dist.partition_point(|d| *d <= a);
    let last = r.dist.partition_point(|d| *d < b);
    let mut line: Vec<P> = Vec::new();
    line.push(at(a));
    line.extend((first..last.min(first + 200)).map(|k| t.pt(r.pts[k])));
    let tip = at(b);
    if !(tip.x > -20.0 && tip.y > -20.0 && tip.x < c.w as f32 + 20.0 && tip.y < c.h as f32 + 20.0) {
        return;
    }
    line.push(tip);
    let from = at((b - 8.0 * mpp).max(a));
    let (dx, dy) = (tip.x - from.x, tip.y - from.y);
    let l = root(dx * dx + dy * dy).max(0.01);
    let (ux, uy) = (dx / l, dy / l);
    let mut curve = Vec::with_capacity(line.len() * 2);
    soften(&line, width * ROUND, &mut curve);
    let w = width * 0.62 + 1.6;
    let head = |g: f32| {
        let p = |f: f32, s: f32| P::new(tip.x + ux * f - uy * s, tip.y + uy * f + ux * s);
        [p(w * 1.9 + g * 1.4, 0.0), p(-w * 0.5 - g, w * 1.55 + g), p(-w * 0.5 - g, -w * 1.55 - g)]
    };
    c.polyline(&curve, w + 4.0, rgb(0x101216), 32);
    c.shape(&head(2.0), rgb(0x101216));
    c.polyline(&curve, w, th.turn, 32);
    c.shape(&head(0.0), th.turn);
}

/// The way ridden so far.
#[inline(never)]
pub fn draw_trail(c: &mut Canvas, v: &View, th: &Theme, pts: &[Pt], here: Option<Pt>) {
    let t = v.transform();
    let mut line = trace(&t, &v.bounds(c.w, c.h, 6.0), pts, 0, |_| 0, None);
    if let (Some(Some(_)), Some(h)) = (line.last(), here) {
        line.push(Some((t.pt(h), 0)));
    }
    // Its points are a few pixels apart: anything see-through would be twice as dark at each of them.
    let line = if v.mpp < SMOOTH { curved(&line, 1.5) } else { line };
    c.path(line.iter().map(|p| p.map(|p| p.0)), (10.0 / v.mpp).clamp(2.6, 4.5), th.trail, 32);
}

/// The way of a ride that is over, with its beginning and its end.
pub fn draw_story(c: &mut Canvas, v: &View, th: &Theme, pts: &[Pt]) {
    draw_thin(c, v, th, pts);
    let ends = [(pts.last(), th.alert), (pts.first(), rgb(0x2E9E4F))];
    for (p, ink) in ends.into_iter().filter_map(|(p, i)| Some((v.to_screen(*p?), i))) {
        c.disc(p.x, p.y, 6.4, th.route_edge);
        c.disc(p.x, p.y, 4.6, ink);
    }
}

/// A way that nobody is on now.
pub fn draw_thin(c: &mut Canvas, v: &View, th: &Theme, pts: &[Pt]) {
    let line = trace(&v.transform(), &v.bounds(c.w, c.h, 8.0), pts, 0, |_| 0, None);
    for (width, ink) in [(5.4, th.route_edge), (2.8, th.route)] {
        c.path(line.iter().map(|p| p.map(|p| p.0)), width, ink, 32);
    }
}
/// The stops with their numbers. The first is on top, where two are close together.
pub fn draw_stops(c: &mut Canvas, v: &View, th: &Theme, f: &crate::font::Font, stops: &[Pt]) {
    for (i, p) in stops.iter().enumerate().rev().map(|(i, p)| (i, v.to_screen(*p))) {
        c.disc(p.x, p.y, 10.0, th.route_edge);
        c.disc(p.x, p.y, 8.4, th.alert);
        f.draw_centred(c, p.x as i32, p.y as i32 - f.height / 2, &alloc::format!("{}", i + 1), 0xffff);
    }
}

/// A place that was marked by hand.
pub fn draw_pin(c: &mut Canvas, v: &View, th: &Theme, at: Pt) {
    let p = v.to_screen(at);
    for (g, col) in [(1.8, th.route_edge), (0.0, th.alert)] {
        c.disc(p.x, p.y - 15.0, 8.0 + g, col);
        c.shape(&[P::new(p.x - 7.0 - g, p.y - 12.0), P::new(p.x + 7.0 + g, p.y - 12.0), P::new(p.x, p.y + g)], col);
    }
    c.disc(p.x, p.y - 15.0, 3.2, 0xffff);
}

/// A sign for something a cyclist may want to stop at, with the icon it has in the lists.
fn sign(c: &mut Canvas, p: P, class: Class) {
    let ink = match class {
        Class::WaterPoint => rgb(0x1577C8),
        Class::BikeShop => rgb(0xD2591B),
        Class::Food => rgb(0x8A5A2B),
        Class::Toilets => rgb(0x5A6472),
        _ => rgb(0x2A2F38),
    };
    let (x, y, half) = (p.x as i32, p.y as i32, SIGN / 2);
    c.rect(x - half, y - half, SIGN, SIGN, 0xffff);
    c.rect(x - half + 1, y - half + 1, SIGN - 2, SIGN - 2, ink);
    icons::draw(c, class.into(), Size::Small, x, y, 0xffff);
}
/// Its width with the white line around it.
const SIGN: i32 = 22;

/// The rider: an arrowhead pointing where they are going, or a dot when that is not known.
pub fn draw_rider(c: &mut Canvas, v: &View, th: &Theme, pos: Pt, course: Option<f32>, stale: bool, estimated: bool) {
    let p = v.to_screen(pos);
    let fill = if stale { th.shield_text } else { th.rider };
    let outline = th.route_edge;
    let Some(course) = course else {
        c.disc(p.x, p.y, 9.0, outline);
        c.disc(p.x, p.y, 6.5, fill);
        if estimated {
            c.disc(p.x, p.y, 3.5, outline);
        }
        return;
    };
    let (s, k) = sin_cos_deg(course - v.up);
    let at = |x: f32, y: f32| P::new(p.x + x * k - y * s, p.y + x * s + y * k);
    let shape = |g: f32| [at(0.0, -13.0 - g * 1.6), at(9.5 + g, 9.0 + g), at(0.0, 4.5 + g * 0.6), at(-9.5 - g, 9.0 + g)];
    c.shape(&shape(2.4), outline);
    c.shape(&shape(0.0), fill);
    if estimated {
        c.shape(&shape(-3.4), outline);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    /// Two processors draw what one does, wherever the picture is cut in two.
    #[test]
    fn two_processors_draw_the_same_picture() {
        use crate::roads::tests::{at, town, Road};
        let lines: Vec<Vec<(i32, i32)>> = (0..60).map(|i| (0..9).map(|k| (300 + i * 120 + (k * k * 37 + i * 11) % 90, 300 + k * 430)).collect()).collect();
        let kinds = [Class::Minor, Class::Cycleway, Class::Primary, Class::Service, Class::Track, Class::Secondary];
        let mut roads: Vec<Road> = lines.iter().enumerate().map(|(i, l)| (kinds[i % 6], 0, if i % 6 == 2 { "Main Street" } else { "" }, &l[..])).collect();
        roads.push((Class::Primary, 0, "Long Road", &[(100, 2000), (8000, 2100)]));
        let map = town(&roads);
        let picture = |two: bool, cut: f32, up: f32, mpp: f32| {
            let mut r = MapRenderer::new(vec![crate::map::Map::open(&map).unwrap()]);
            if two {
                r.both = Some(|a, b| (a(), b()).0);
                r.timer = Some(|| 0);
            }
            r.cut = cut;
            let mut px = vec![0u16; 240 * 296];
            let v = View { centre: at(4096, 2000), mpp, up, anchor: P::new(120.0, 180.0) };
            let extras = Extras { labels: true, on: Settings::default() };
            r.draw(&mut Canvas::new(&mut px, 240, 296), &v, &crate::theme::DAY, &Fonts::load(), &[], extras, |_| {});
            assert!(r.counts.2 > 10 && r.cut == cut, "{:?}", r.counts);
            px
        };
        for (up, mpp) in [(0.0, 1.5), (33.0, 2.5), (200.0, 7.0)] {
            let one = picture(false, 0.5, up, mpp);
            assert!(picture(true, 0.5, up, mpp) == one);
            for cut in [0.2, 0.37, 0.8] {
                // The sums are rounded a little differently on the way.
                let other = picture(true, cut, up, mpp).iter().zip(&one).filter(|(a, b)| a != b).count();
                assert!(other < 30, "{up} {mpp} {cut}: {other}");
            }
        }
    }

    #[test]
    fn the_cut_goes_to_where_both_have_as_much_to_do() {
        // Three quarters of the work are in the upper third of the picture.
        let work = |to: f32| if to < 1.0 / 3.0 { to * 2.25 } else { 0.75 + (to - 1.0 / 3.0) * 0.375 };
        let mut cut = 0.5;
        for _ in 0..12 {
            cut = fair(cut, (work(cut) * 40_000.0) as u32, ((1.0 - work(cut)) * 40_000.0) as u32);
        }
        assert!((work(cut) - 0.5).abs() < 0.02, "{cut}");
        assert_eq!((fair(0.4, 0, 900), fair(0.4, 900, 0)), (0.4, 0.4));
        assert!((0.2..=0.8).contains(&fair(0.2, u32::MAX, 1)) && (0.2..=0.8).contains(&fair(0.8, 1, u32::MAX)));
        let shape = |i: u32| (i as u8 / 9, Class::Minor, i as u16 % 7, i);
        let all: Vec<Shape> = (0..100).map(shape).collect::<alloc::collections::BTreeSet<_>>().into_iter().collect();
        let (a, b): (Vec<Shape>, Vec<Shape>) = all.iter().partition(|s| s.3 % 3 == 0);
        let mut both = vec![shape(3)];
        merge(&a, &b, &mut both);
        assert_eq!(both, all);
        merge(&[], &b, &mut both);
        assert_eq!(both, b);
    }

    #[test]
    fn screen_and_world_agree_at_any_heading() {
        let c = Pt::from_lat_lon(45.9, 6.1);
        for up in [0.0, 37.0, 90.0, 181.0, 300.0] {
            let v = View { centre: c, mpp: 3.0, up, anchor: P::new(120.0, 210.0) };
            for (x, y) in [(0.0, 0.0), (239.0, 319.0), (120.0, 210.0), (17.0, 200.0)] {
                let q = v.to_screen(v.to_world(P::new(x, y)));
                assert!((q.x - x).abs() < 0.1 && (q.y - y).abs() < 0.1, "{up}: {x},{y} -> {q:?}");
            }
        }
    }

    #[test]
    fn heading_points_up() {
        let c = Pt::from_lat_lon(45.0, 6.0);
        let v = View { centre: c, mpp: 5.0, up: 90.0, anchor: P::new(120.0, 200.0) };
        let east = v.to_screen(Pt::from_lat_lon(45.0, 6.005));
        assert!((east.x - 120.0).abs() < 0.5 && (200.0 - east.y - 393.1 / 5.0).abs() < 1.0, "{east:?}");
    }

    #[test]
    fn names_go_on_straight_visible_stretches_only() {
        let line = [P::new(-100.0, 50.0), P::new(200.0, 50.0), P::new(200.0, 60.0)];
        let (p, d) = straight_run(&line, 80.0, 240.0, 320.0).unwrap();
        assert!(p.x > 60.0 && p.x < 140.0 && (p.y - 50.0).abs() < 0.1 && d.0 > 0.99);
        assert!(straight_run(&line, 230.0, 240.0, 320.0).is_none());
        let zigzag: Vec<P> = (0..20).map(|i| P::new(20.0 + i as f32 * 10.0, 100.0 + (i % 2) as f32 * 20.0)).collect();
        assert!(straight_run(&zigzag, 60.0, 240.0, 320.0).is_none());
    }
}
