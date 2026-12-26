//! Drawing into an RGB565 buffer: polygons, anti-aliased thick lines, and glyph masks.
use alloc::vec::Vec;

pub type Color = u16;

/// 0xRRGGBB to RGB565.
pub const fn rgb(c: u32) -> Color {
    let (r, g, b) = ((c >> 16) & 0xff, (c >> 8) & 0xff, c & 0xff);
    (((r >> 3) << 11) | ((g >> 2) << 5) | (b >> 3)) as u16
}

/// Mix `fg` over `bg`; `a` is 0..=32. Works on all three channels at once.
#[inline]
pub fn mix(bg: Color, fg: Color, a: u32) -> Color {
    const M: u32 = 0x07E0_F81F;
    let b = (bg as u32 | (bg as u32) << 16) & M;
    let f = (fg as u32 | (fg as u32) << 16) & M;
    let r = (f.wrapping_sub(b).wrapping_mul(a) >> 5).wrapping_add(b) & M;
    (r | r >> 16) as u16
}

/// `mix` for many pixels with one colour, which is spread out beforehand with `spread`.
#[inline(always)]
pub fn mix_spread(bg: Color, f: u32, a: u32) -> Color {
    const M: u32 = 0x07E0_F81F;
    let b = (bg as u32 | (bg as u32) << 16) & M;
    let r = (f.wrapping_sub(b).wrapping_mul(a) >> 5).wrapping_add(b) & M;
    (r | r >> 16) as u16
}
#[inline(always)]
pub fn spread(c: Color) -> u32 {
    (c as u32 | (c as u32) << 16) & 0x07E0_F81F
}

/// The corner at `q` of a line from `a` to `b`, as a curve: gives out its points, and whether they come before the middle.
/// A road in the map is a few points with straight lines between; drawn like that, it looks like folded paper. The curve
/// begins at most half way to the neighbours, so that one passes into the next, and passes the corner within `room` pixels.
pub fn bend(a: P, q: P, b: P, room: f32, mut out: impl FnMut(P, bool)) {
    let (ax, ay, bx, by) = (a.x - q.x, a.y - q.y, b.x - q.x, b.y - q.y);
    let (la, lb) = (ax * ax + ay * ay, bx * bx + by * by);
    if la < 4.0 || lb < 4.0 {
        return out(q, true);
    }
    let (ka, kb) = (inv_sqrt(la), inv_sqrt(lb));
    // 0 straight on, 1 at a right angle, 2 for turning back.
    let turn = 1.0 + (ax * bx + ay * by) * ka * kb;
    if turn < 0.008 {
        return out(q, true);
    }
    let reach = (la * ka).min(lb * kb).min(4.0 * room * inv_sqrt(turn * 0.5)) * 0.5;
    if reach < 1.5 {
        return out(q, true);
    }
    let (s, e) = (P::new(q.x + ax * ka * reach, q.y + ay * ka * reach), P::new(q.x + bx * kb * reach, q.y + by * kb * reach));
    // As many pieces as it takes for each to turn by some ten degrees, but none that is too short to be seen.
    let n = (if turn < 0.06 { 1 } else if turn < 0.3 { 3 } else if turn < 0.8 { 5 } else { 8 }).min(reach as i32);
    let step = [1.0, 0.5, 1.0 / 3.0, 0.25, 0.2, 1.0 / 6.0, 1.0 / 7.0, 0.125][(n - 1).clamp(0, 7) as usize];
    for i in 0..=n {
        let t = i as f32 * step;
        out(s.lerp(q, t).lerp(q.lerp(e, t), t), 2 * i <= n);
    }
}
/// All corners of a line, added to `out`.
pub fn soften(pts: &[P], room: f32, out: &mut Vec<P>) {
    let Some((&first, &last)) = pts.first().zip(pts.last()) else { return };
    out.push(first);
    for w in pts.windows(3) {
        bend(w[0], w[1], w[2], room, |p, _| {
            // One curve ends where the next begins.
            if out.last().is_some_and(|l| (l.x - p.x).abs() + (l.y - p.y).abs() > 0.6) {
                out.push(p);
            }
        });
    }
    out.push(last);
}

/// The corners of an area, cut off and rounded, with as few points as will do: a wood has thousands of them. `room`: how far
/// it may be from the corner. Those in `fixed` stay, and so do those nobody sees: too flat, too small, or outside of the
/// picture, which is `size` large.
pub fn soften_ring(pts: &[P], fixed: &[bool], room: f32, size: (f32, f32), out: &mut Vec<P>) {
    let n = pts.len();
    let far = 2.0 * room + 2.0;
    for (i, &q) in pts.iter().enumerate() {
        let (p, r) = (pts[if i == 0 { n - 1 } else { i - 1 }], pts[if i + 1 == n { 0 } else { i + 1 }]);
        let (ax, ay, bx, by) = (q.x - p.x, q.y - p.y, r.x - q.x, r.y - q.y);
        let (a, b) = (ax * ax + ay * ay, bx * bx + by * by);
        let (dot, cross) = (ax * bx + ay * by, ax * by - ay * bx);
        let seen = q.x > -far && q.y > -far && q.x < size.0 + far && q.y < size.1 + far;
        // Less than some 18 degrees is no corner.
        if n < 3 || fixed[i] || !seen || a.min(b) < 9.0 || dot > 0.0 && cross * cross < 0.1 * a * b {
            out.push(q);
            continue;
        }
        // Half the way to the next corner at most, for its own curve.
        let (ka, kb) = (inv_sqrt(a), inv_sqrt(b));
        let (ka, kb) = ((2.0 * room * ka).min(0.5), (2.0 * room * kb).min(0.5));
        let (s, e) = (P::new(q.x - ax * ka, q.y - ay * ka), P::new(q.x + bx * kb, q.y + by * kb));
        let m = P::new((s.x + 2.0 * q.x + e.x) * 0.25, (s.y + 2.0 * q.y + e.y) * 0.25);
        out.extend([s, m, e]);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct P {
    pub x: f32,
    pub y: f32,
}
impl P {
    pub const fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }
    pub fn lerp(self, b: P, t: f32) -> P {
        P::new(self.x + (b.x - self.x) * t, self.y + (b.y - self.y) * t)
    }
}

/// The whole number below `x`. The library version works on the bits and is many times slower on the unit.
#[inline(always)]
pub(crate) fn floor(x: f32) -> i32 {
    let i = x as i32;
    if (i as f32) > x { i - 1 } else { i }
}

/// 1 / sqrt(x), good to about five digits. The chip has no instruction for square roots or divisions, and the
/// library versions take hundreds of cycles; this takes a dozen multiplications.
#[inline(always)]
pub(crate) fn inv_sqrt(x: f32) -> f32 {
    let mut y = f32::from_bits(0x5f37_59df - (x.to_bits() >> 1));
    let h = 0.5 * x;
    y *= 1.5 - h * y * y;
    y *= 1.5 - h * y * y;
    y
}
/// 1 / x for x that is not zero.
#[inline(always)]
fn inv(x: f32) -> f32 {
    let s = inv_sqrt(x * x);
    // One more step, because this is used for slopes across the whole screen.
    let s = s * (2.0 - x.abs() * s);
    if x < 0.0 { -s } else { s }
}

/// Numbers with sixteen binary places. What `as i32` does for numbers that are too large takes a dozen instructions; added to the
/// right number, the bits of a small one are where they are needed. `fix`: up to 64. `place`: somewhere on the screen, up to
/// 1000, with the last four places zero.
const ONE: i32 = 1 << 16;
#[inline(always)]
fn fix(x: f32) -> i32 {
    ((x + 192.0).to_bits() as i32).wrapping_sub(0x4340_0000)
}
#[inline(always)]
fn place(x: f32) -> i32 {
    ((x + 3072.0).to_bits() as i32).wrapping_sub(0x4540_0000) << 4
}
/// The square root of x, as good as `inv_sqrt`. That of the library takes ten times as long on the unit.
#[inline(always)]
pub(crate) fn root(x: f32) -> f32 {
    x * inv_sqrt(x)
}

/// Fills a row, sixteen pixels at a time: on the unit a loop that sets one pixel per round spends most of its
/// time going round.
#[inline]
fn fill(row: &mut [Color], c: Color) {
    let (blocks, rest) = row.as_chunks_mut::<16>();
    for b in blocks {
        *b = [c; 16];
    }
    for p in rest {
        *p = c;
    }
}

pub struct Canvas<'a> {
    pub px: &'a mut [Color],
    pub w: i32,
    pub h: i32,
    /// From a pixel to the one below it: more than the width in a window.
    stride: i32,
    /// For `polygon`: where edges cross rows, how many per row (all zero in between), and the same sorted into rows.
    crossings: Vec<u32>,
    per_row: Vec<u32>,
    sorted: Vec<u32>,
}

#[derive(Default)]
pub struct Buffers(Vec<u32>, Vec<u32>, Vec<u32>);

/// Draws a piece of a line: `n` times a few pixels, `across` apart, starting at `at` and moving on by `along`. `from`, `slope` and
/// `thick`: where they begin, by how much that changes each time, and how many they are. There are `end` pixels across.
#[inline(always)]
#[allow(clippy::too_many_arguments)]
fn across(px: &mut [Color], mut at: usize, along: usize, across: usize, n: usize, end: u32, (from, slope, thick): (i32, i32, i32), c: Color, a: u32) {
    let color = spread(c);
    let mut top = from;
    for _ in 0..n {
        let bottom = top + thick;
        let (i0, i1) = (top >> 16, bottom >> 16);
        // Counted without a sign, what is before the edge is far behind the end.
        if (i0 as u32) < end && (i1 as u32) < end {
            let mut i = at + i0 as usize * across;
            if i0 == i1 {
                px[i] = mix_spread(px[i], color, (thick as u32 * a) >> 16);
            } else {
                px[i] = mix_spread(px[i], color, ((ONE - (top & 0xffff)) as u32 * a) >> 16);
                i += across;
                let stop = at + i1 as usize * across;
                if a >= 32 {
                    while i < stop {
                        px[i] = c;
                        i += across;
                    }
                } else {
                    while i < stop {
                        px[i] = mix_spread(px[i], color, a);
                        i += across;
                    }
                }
                px[i] = mix_spread(px[i], color, ((bottom & 0xffff) as u32 * a) >> 16);
            }
        } else if i1 >= 0 && i0 < end as i32 {
            for k in i0.max(0)..=i1.min(end as i32 - 1) {
                let cov = (bottom.min((k + 1) << 16) - top.max(k << 16)).clamp(0, ONE);
                let i = at + k as usize * across;
                px[i] = mix_spread(px[i], color, (cov as u32 * a) >> 16);
            }
        }
        top += slope;
        at += along;
    }
}

/// The part of a line inside `lo..x1` by `lo..y1`.
fn clip(a: P, b: P, lo: f32, x1: f32, y1: f32) -> Option<(P, P)> {
    let (dx, dy) = (b.x - a.x, b.y - a.y);
    let (mut t0, mut t1) = (0.0f32, 1.0f32);
    for (d, from, end) in [(dx, a.x, x1), (dy, a.y, y1)] {
        if d.abs() < 1e-6 {
            if from < lo || from > end {
                return None;
            }
            continue;
        }
        let (p, q) = ((lo - from) / d, (end - from) / d);
        let (p, q) = if p < q { (p, q) } else { (q, p) };
        if p > t0 {
            t0 = p;
        }
        if q < t1 {
            t1 = q;
        }
    }
    (t0 < t1).then(|| (P::new(a.x + dx * t0, a.y + dy * t0), P::new(a.x + dx * t1, a.y + dy * t1)))
}

/// A straight piece of a line, seen along its longer axis: `m` goes along that axis, `n` across it.
struct Piece {
    flat: bool,
    /// It goes towards smaller `m`.
    back: bool,
    m0: f32,
    m1: f32,
    n0: f32,
    slope: f32,
    /// How far it reaches to either side of its middle, along `n`.
    half: f32,
}
impl Piece {
    #[inline(always)]
    fn new(a: P, b: P, width: f32) -> Option<Piece> {
        let (dx, dy) = (b.x - a.x, b.y - a.y);
        let flat = dx.abs() >= dy.abs();
        let (m0, n0, dm, dn) = if flat { (a.x, a.y, dx, dy) } else { (a.y, a.x, dy, dx) };
        if dm.abs() < 1e-3 {
            return None;
        }
        let slope = dn * inv(dm);
        let back = dm < 0.0;
        let (m0, n0, m1) = if back { (m0 + dm, n0 + dn, m0) } else { (m0, n0, m0 + dm) };
        Some(Piece { flat, back, m0, m1, n0, slope, half: 0.5 * width * root(1.0 + slope * slope) })
    }
    /// Whether `self` goes on from `o` without a gap or a step in its edge: both are cut along the same axis.
    #[inline(always)]
    fn follows(&self, o: &Piece) -> bool {
        self.flat == o.flat && self.back == o.back && (self.half - o.half).abs() < 0.4
    }
}

impl<'a> Canvas<'a> {
    pub fn new(px: &'a mut [Color], w: usize, h: usize) -> Self {
        assert!(px.len() >= w * h);
        Self { px, w: w as i32, h: h as i32, stride: w as i32, crossings: Vec::new(), per_row: Vec::new(), sorted: Vec::new() }
    }

    /// Draws into a part of it, as if that were a screen of its own.
    pub fn window(&mut self, x: i32, y: i32, w: i32, h: i32, f: impl FnOnce(&mut Canvas)) {
        let (x0, y0, x1, y1) = (x.max(0), y.max(0), (x + w).min(self.w), (y + h).min(self.h));
        if x0 >= x1 || y0 >= y1 {
            return;
        }
        let px = &mut self.px[(y0 * self.stride + x0) as usize..((y1 - 1) * self.stride + x1) as usize];
        let take = core::mem::take::<Vec<u32>>;
        let mut c = Canvas { px, w: x1 - x0, h: y1 - y0, stride: self.stride, crossings: take(&mut self.crossings), per_row: take(&mut self.per_row), sorted: core::mem::take(&mut self.sorted) };
        f(&mut c);
        let Canvas { crossings, per_row, sorted, .. } = c;
        (self.crossings, self.per_row, self.sorted) = (crossings, per_row, sorted);
    }

    /// Exchanges the buffers that `polygon` works with, to keep them from one canvas to the next.
    pub fn swap_buffers(&mut self, b: &mut Buffers) {
        core::mem::swap(&mut self.crossings, &mut b.0);
        core::mem::swap(&mut self.per_row, &mut b.1);
        core::mem::swap(&mut self.sorted, &mut b.2);
    }
    /// The rows above `y` and the rest, each as a screen of its own.
    pub fn halves(&mut self, y: i32) -> (Canvas<'_>, Canvas<'_>) {
        let y = y.clamp(0, self.h);
        let (w, h, stride) = (self.w, self.h, self.stride);
        let (a, b) = self.px.split_at_mut(((y * stride) as usize).min(self.px.len()));
        let part = |px, h| Canvas { px, w, h, stride, crossings: Vec::new(), per_row: Vec::new(), sorted: Vec::new() };
        (part(a, y), part(b, h - y))
    }

    pub fn clear(&mut self, c: Color) {
        self.rect(0, 0, self.w, self.h, c);
    }

    /// The pixels `x0..x1` of a row, as far as there are any.
    pub fn row(&mut self, y: i32, x0: i32, x1: i32) -> &mut [Color] {
        let (x0, x1) = (x0.clamp(0, self.w), x1.clamp(0, self.w));
        if y < 0 || y >= self.h || x0 >= x1 {
            return &mut [];
        }
        &mut self.px[(y * self.stride + x0) as usize..(y * self.stride + x1) as usize]
    }

    /// `a` is 0..=32.
    #[inline]
    pub fn blend(&mut self, x: i32, y: i32, c: Color, a: u32) {
        if x >= 0 && y >= 0 && x < self.w && y < self.h {
            let p = &mut self.px[(y * self.stride + x) as usize];
            *p = if a >= 32 { c } else { mix(*p, c, a) };
        }
    }

    pub fn rect(&mut self, x: i32, y: i32, w: i32, h: i32, c: Color) {
        self.rect_a(x, y, w, h, c, 32);
    }
    pub fn rect_a(&mut self, x: i32, y: i32, w: i32, h: i32, c: Color, a: u32) {
        let (x0, x1) = (x.max(0), (x + w).min(self.w));
        for yy in y.max(0)..(y + h).min(self.h) {
            if x0 < x1 {
                let row = &mut self.px[(yy * self.stride + x0) as usize..(yy * self.stride + x1) as usize];
                if a >= 32 {
                    fill(row, c);
                } else {
                    row.iter_mut().for_each(|p| *p = mix(*p, c, a));
                }
            }
        }
    }

    /// A filled rectangle with round corners, anti-aliased.
    pub fn round_rect(&mut self, x: i32, y: i32, w: i32, h: i32, r: i32, c: Color) {
        self.rect(x, y + r, w, h - 2 * r, c);
        let edge = r as f32 + 0.5;
        for cy in 0..r {
            let dy = r as f32 - cy as f32 - 0.5;
            // From outside to the first pixel that is covered; from there on the row is solid.
            let mut solid = 0;
            while solid < r {
                let dx = r as f32 - solid as f32 - 0.5;
                let a = ((edge - root(dx * dx + dy * dy)) * 32.0) as i32;
                if a >= 32 {
                    break;
                }
                if a > 0 {
                    for (px, py) in [(solid, cy), (w - 1 - solid, cy), (solid, h - 1 - cy), (w - 1 - solid, h - 1 - cy)] {
                        self.blend(x + px, y + py, c, a as u32);
                    }
                }
                solid += 1;
            }
            self.rect(x + solid, y + cy, w - 2 * solid, 1, c);
            self.rect(x + solid, y + h - 1 - cy, w - 2 * solid, 1, c);
        }
    }

    /// A round dot, anti-aliased.
    #[inline(never)]
    pub fn disc(&mut self, cx: f32, cy: f32, r: f32, c: Color) {
        self.dot(P::new(cx, cy), r, c, 32);
    }
    fn dot(&mut self, q: P, r: f32, c: Color, a: u32) {
        let outer = r + 0.5;
        // Comparing it this way round, what is not a number goes too.
        if !(q.x > -outer && q.y > -outer && q.x < self.w as f32 + outer && q.y < self.h as f32 + outer) {
            return;
        }
        // How covered a pixel is falls off along the edge, nearly like the square of its distance.
        let (r2, fall) = (outer * outer, inv(2.0 * r.max(0.5)));
        let (y0, y1) = ((place(q.y - outer) >> 16).max(0), ((place(q.y + outer) >> 16) + 1).min(self.h));
        let color = spread(c);
        for y in y0..y1 {
            let dy = y as f32 + 0.5 - q.y;
            let room = r2 - dy * dy;
            if room <= 1e-3 {
                continue;
            }
            let reach = root(room);
            let (x0, x1) = ((place(q.x - reach + 0.5) >> 16).max(0), (place(q.x + reach + 0.5) >> 16).min(self.w));
            if x0 >= x1 {
                continue;
            }
            let row = &mut self.px[(y * self.stride + x0) as usize..(y * self.stride + x1) as usize];
            let cover = |i: usize| {
                let dx = (x0 + i as i32) as f32 + 0.5 - q.x;
                fix((room - dx * dx) * fall)
            };
            // Such a shape has no dents: between the first solid pixel of a row and the last one all are solid.
            let (mut from, mut to) = (0, row.len());
            while from < to {
                let cov = cover(from);
                if cov >= ONE && a >= 32 {
                    break;
                }
                row[from] = mix_spread(row[from], color, (cov.clamp(0, ONE) as u32 * a) >> 16);
                from += 1;
            }
            while from < to {
                let cov = cover(to - 1);
                if cov >= ONE {
                    break;
                }
                to -= 1;
                row[to] = mix_spread(row[to], color, cov.max(0) as u32 >> 11);
            }
            row[from..to].iter_mut().for_each(|p| *p = c);
        }
    }

    /// The part of a line that can be seen from `far` pixels around the picture. That also keeps the numbers small.
    #[inline(always)]
    fn seen(&self, a: P, b: P, far: f32) -> Option<(P, P)> {
        let (w, h) = (self.w as f32, self.h as f32);
        let out = |p: P| (p.x < -far) as u8 | ((p.x > w + far) as u8) << 1 | ((p.y < -far) as u8) << 2 | ((p.y > h + far) as u8) << 3;
        let (o, q) = (out(a), out(b));
        if o & q != 0 {
            None
        } else if o | q != 0 {
            clip(a, b, -far, w + far, h + far)
        } else {
            Some((a, b))
        }
    }

    /// One straight stroke with round ends, `width` pixels wide, anti-aliased. `a` is 0..=32.
    pub fn line(&mut self, p0: P, p1: P, width: f32, c: Color, a: u32) {
        let Some((p0, p1)) = self.seen(p0, p1, width + 2.0) else { return };
        self.stroke(p0, p1, width, c, a);
        self.dot(p0, width * 0.5, c, a);
        self.dot(p1, width * 0.5, c, a);
    }

    /// A straight stroke without round ends.
    pub fn stroke(&mut self, p0: P, p1: P, width: f32, c: Color, a: u32) {
        let Some((p0, p1)) = self.seen(p0, p1, width + 2.0) else { return };
        if let Some(p) = Piece::new(p0, p1, width) {
            self.piece(&p, c, a);
        }
    }
    /// A map picture is thousands of these, most of them a few pixels long, so both the start and the inner loop count. It
    /// goes along the longer axis one pixel at a time, and sets the few pixels across. Only those whose middle lies on the
    /// piece, so the next one goes on from there: none is left out, and none is painted twice.
    #[inline(never)]
    fn piece(&mut self, p: &Piece, c: Color, a: u32) {
        let (m_end, n_end) = if p.flat { (self.w, self.h) } else { (self.h, self.w) };
        let (first, last) = ((place(p.m0 + 0.5) >> 16).max(0), (place(p.m1 + 0.5) >> 16).min(m_end));
        if first >= last {
            return;
        }
        // Where it begins across, and how thick it is there.
        let from = place(p.n0 + (first as f32 + 0.5 - p.m0) * p.slope - p.half);
        let (slope, thick) = (fix(p.slope), fix(2.0 * p.half));
        let stride = self.stride as usize;
        if p.flat {
            across(self.px, first as usize, 1, stride, (last - first) as usize, n_end as u32, (from, slope, thick), c, a);
        } else {
            across(self.px, first as usize * stride, stride, 1, (last - first) as usize, n_end as u32, (from, slope, thick), c, a);
        }
    }

    /// A line through all points; `None` breaks it. Corners are rounded where a gap could show.
    pub fn path(&mut self, pts: impl Iterator<Item = Option<P>>, width: f32, c: Color, a: u32) {
        let far = width + 2.0;
        let mut last: Option<P> = None;
        let mut before: Option<Piece> = None;
        for p in pts {
            if let (Some(q), Some(p)) = (last, p) {
                let piece = self.seen(q, p, far).and_then(|(a, b)| Piece::new(a, b, width));
                if let Some(k) = &piece {
                    if before.as_ref().is_some_and(|b| !k.follows(b)) {
                        self.dot(q, width * 0.5, c, a);
                    }
                    self.piece(k, c, a);
                    before = piece;
                }
            } else {
                before = None;
            }
            last = p;
        }
    }
    pub fn polyline(&mut self, pts: &[P], width: f32, c: Color, a: u32) {
        self.path(pts.iter().map(|p| Some(*p)), width, c, a);
    }

    /// `on` pixels of stroke then `off` pixels of gap, continuous across the corners.
    pub fn dashed(&mut self, pts: &[P], width: f32, on: f32, off: f32, c: Color) {
        let period = on + off;
        let (w, h) = (self.w as f32, self.h as f32);
        let mut phase = 0.0f32;
        for s in pts.windows(2) {
            let (dx, dy) = (s[1].x - s[0].x, s[1].y - s[0].y);
            let len2 = dx * dx + dy * dy;
            if len2 <= 1e-6 {
                continue;
            }
            let k = inv_sqrt(len2);
            let (len, ux, uy) = (len2 * k, dx * k, dy * k);
            // Half of its width can reach in from outside.
            let beside = |a: f32, b: f32, end: f32| (a < -width && b < -width) || (a > end + width && b > end + width);
            if !beside(s[0].x, s[1].x, w) && !beside(s[0].y, s[1].y, h) {
                let mut t = -phase;
                while t < len {
                    let (a, b) = (if t > 0.0 { t } else { 0.0 }, if t + on < len { t + on } else { len });
                    if b > a {
                        let at = |q: f32| P::new(s[0].x + ux * q, s[0].y + uy * q);
                        self.stroke(at(a), at(b), width, c, 32);
                    }
                    t += period;
                }
            }
            phase += len;
            if phase >= period {
                phase -= period * floor(phase * inv(period)) as f32;
            }
        }
    }

    /// Even-odd fill of any number of rings. Rings need not be closed. `soft`: the edges fade out over the pixel outside of
    /// them, along flat ones over several. Pieces of the same colour side by side show no seam, since what is inside is solid.
    #[inline(never)]
    pub fn polygon<'r>(&mut self, rings: impl Iterator<Item = &'r [P]>, c: Color, soft: bool) {
        let (w, h) = (self.w, self.h);
        let (mut cross, mut rows, mut sorted) =
            (core::mem::take(&mut self.crossings), core::mem::take(&mut self.per_row), core::mem::take(&mut self.sorted));
        cross.clear();
        rows.resize(h as usize + 1, 0);
        // The rows it touches: most areas are small.
        let (mut top, mut bottom) = (h, 0);
        // Whole numbers with eight binary places, made like in `fix`. Nothing drawn is ever this far outside the screen.
        let q = |v: f32| {
            let v = if v.abs() < 8000.0 { v } else if v > 0.0 { 8000.0 } else { -8000.0 };
            ((v + 24_576.0).to_bits() as i32).wrapping_sub(0x46c0_0000) >> 1
        };
        for ring in rings {
            let Some(last) = ring.last() else { continue };
            let (mut ax, mut ay) = (q(last.x), q(last.y));
            for p in ring {
                let (bx, by) = (q(p.x), q(p.y));
                // Rows whose centre lies between the ends. For most of the short edges there is none.
                let (r0, r1) = ((ay + 127) >> 8, (by + 127) >> 8);
                if r0 != r1 {
                    let (y0, y1, tx, ty, dx, dy) = if r0 < r1 { (r0, r1, ax, ay, bx - ax, by - ay) } else { (r1, r0, bx, by, ax - bx, ay - by) };
                    let (y0, y1) = (y0.max(0), y1.min(h));
                    if y0 < y1 {
                        // The chip divides 32 bits by itself; 64 bits take it hundreds of cycles.
                        let step = if dx.abs() < 1 << 22 { (dx << 8) / dy } else { ((dx as i64 * 256) / dy as i64) as i32 };
                        let mut x = tx + ((((y0 * 256 + 128 - ty) as i64) * step as i64) >> 8) as i32;
                        rows[y0 as usize..y1 as usize].iter_mut().for_each(|r| *r += 1);
                        (top, bottom) = (top.min(y0), bottom.max(y1));
                        // The row, the place in eighths of a pixel, and how far it fades out to either side.
                        let key = |y: i32, x: i32| (y as u32) << 20 | (((x + 15) >> 5).clamp(0, w * 8) as u32) << 8;
                        let wide = step.abs() >> 8;
                        if wide < 2 {
                            cross.extend((y0..y1).map(|y| {
                                let k = key(y, x) | 0x11;
                                x += step;
                                k
                            }));
                        } else {
                            // As many pixels as the edge takes for one row, but never past its own ends.
                            let (wide, left, right) = (wide.min(15), ax.min(bx), ax.max(bx));
                            let fade = |room: i32| wide.min((room >> 8) + 1).max(1) as u32;
                            cross.extend((y0..y1).map(|y| {
                                let k = key(y, x) | fade(x - left) << 4 | fade(right - x);
                                x += step;
                                k
                            }));
                        }
                    }
                }
                (ax, ay) = (bx, by);
            }
        }
        // Sorted into rows by counting, then along each row, where there are only a few.
        let touched = top.min(bottom) as usize..bottom as usize;
        let mut sum = 0;
        for r in &mut rows[touched.clone()] {
            sum += core::mem::replace(r, sum);
        }
        sorted.clear();
        sorted.resize(cross.len(), 0);
        for k in &cross {
            let r = &mut rows[(k >> 20) as usize];
            sorted[*r as usize] = *k & 0xfffff;
            *r += 1;
        }
        // `rows[y]` is now where row y ends.
        let mut from = 0;
        let lines = self.px[touched.start * self.stride as usize..].chunks_mut(self.stride as usize);
        for (end, row) in rows[touched].iter_mut().zip(lines) {
            let end = core::mem::take(end) as usize;
            let xs = &mut sorted[from..end];
            from = end;
            for i in 1..xs.len() {
                let (v, mut k) = (xs[i], i);
                while k > 0 && xs[k - 1] > v {
                    xs[k] = xs[k - 1];
                    k -= 1;
                }
                xs[k] = v;
            }
            let row = &mut row[..w as usize];
            // Pixels whose centre is inside are solid.
            let first = |k: u32| (((k >> 8) + 3) >> 3) as usize;
            // How much of a pixel is covered, so many eighths away. Dividing takes longest, and is seldom needed.
            let cover = |d: u32, wide: u32| 32u32.saturating_sub(if wide == 1 { d * 4 } else { d * 4 / wide });
            let mut free = 0;
            for s in xs.as_chunks::<2>().0 {
                let (a, b) = (first(s[0]), first(s[1]));
                if a < b {
                    fill(&mut row[a..b], c);
                }
                if !soft || s[0] >> 8 == s[1] >> 8 {
                    continue;
                }
                let (at, wide) = (s[0] >> 8, s[0] >> 4 & 15);
                for i in (free.max(a.saturating_sub(wide as usize))..a).rev() {
                    row[i] = mix(row[i], c, cover(at - (i as u32 * 8 + 4), wide));
                }
                let (at, wide) = (s[1] >> 8, s[1] & 15);
                free = (b + wide as usize).min(w as usize).max(b);
                for i in b..free {
                    row[i] = mix(row[i], c, cover(i as u32 * 8 + 4 - at, wide));
                }
                free = b.max(a);
            }
        }
        (self.crossings, self.per_row, self.sorted) = (cross, rows, sorted);
    }

    /// A polygon with smooth edges, for icons: the fill plus a one-pixel stroke of the same colour.
    pub fn shape(&mut self, pts: &[P], c: Color) {
        self.polygon(core::iter::once(pts), c, false);
        for i in 0..pts.len() {
            self.line(pts[i], pts[(i + 1) % pts.len()], 1.0, c, 32);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    const W: Color = 0xffff;

    #[test]
    fn mix_ends_and_middle() {
        assert_eq!(mix(0, W, 0), 0);
        assert_eq!(mix(0, W, 32), W);
        assert_eq!(mix(W, 0, 32), 0);
        assert_eq!(mix(rgb(0xff0000), rgb(0xff0000), 13), rgb(0xff0000));
        let m = mix(0, W, 16);
        assert_eq!((m >> 11, m >> 5 & 63, m & 31), (15, 31, 15));
    }

    #[test]
    fn square_covers_exactly_its_pixels() {
        let mut b = vec![0; 400];
        let mut c = Canvas::new(&mut b, 20, 20);
        let sq = [P::new(5.0, 5.0), P::new(15.0, 5.0), P::new(15.0, 15.0), P::new(5.0, 15.0)];
        c.polygon(core::iter::once(&sq[..]), W, false);
        assert_eq!(b.iter().filter(|&&p| p == W).count(), 100);
        assert_eq!((b[5 * 20 + 5], b[4 * 20 + 5], b[14 * 20 + 14], b[15 * 20 + 14]), (W, 0, W, 0));
    }

    #[test]
    fn a_hole_stays_empty() {
        let mut b = vec![0; 400];
        let mut c = Canvas::new(&mut b, 20, 20);
        let o = [P::new(0.0, 0.0), P::new(20.0, 0.0), P::new(20.0, 20.0), P::new(0.0, 20.0)];
        let i = [P::new(5.0, 5.0), P::new(15.0, 5.0), P::new(15.0, 15.0), P::new(5.0, 15.0)];
        c.polygon([&o[..], &i[..]].into_iter(), W, false);
        assert_eq!(b.iter().filter(|&&p| p == W).count(), 300);
    }

    #[test]
    fn shapes_far_outside_do_not_panic_or_leak() {
        let mut b = vec![0; 400];
        let mut c = Canvas::new(&mut b, 20, 20);
        let far = [P::new(-1e6, -1e6), P::new(1e6, -1e6), P::new(1e6, 1e6), P::new(-1e6, 1e6)];
        c.polygon(core::iter::once(&far[..]), W, true);
        assert!(c.px.iter().all(|&p| p == W));
        c.clear(0);
        c.line(P::new(-500.0, 40.0), P::new(700.0, 40.0), 3.0, W, 32);
        c.line(P::new(100.0, -500.0), P::new(100.0, 700.0), 3.0, W, 32);
        assert!(c.px.iter().all(|&p| p == 0));
    }

    #[test]
    fn quick_roots_are_close_enough() {
        for i in 1..4000 {
            let x = i as f32 * i as f32 * 0.013;
            assert!((inv_sqrt(x) * libm::sqrtf(x) - 1.0).abs() < 1e-5);
            assert!((inv(x) * x - 1.0).abs() < 1e-5 && (inv(-x) * x + 1.0).abs() < 1e-5);
        }
    }

    #[test]
    fn strokes_have_the_right_width_and_leave_no_gaps() {
        for k in 0..36 {
            let (s, co) = (libm::sinf(k as f32 * 0.1745), libm::cosf(k as f32 * 0.1745));
            let mut b = vec![0; 10000];
            let at = |d: f32| P::new(50.0 + d * co, 50.0 + d * s);
            // In five pieces, as roads are.
            let pts: Vec<P> = [-30.0, -21.3, -8.8, 2.1, 17.7, 30.0].map(at).into();
            Canvas::new(&mut b, 100, 100).polyline(&pts, 6.0, W, 32);
            let area: f32 = b.iter().map(|&p| (p & 31) as f32 / 31.0).sum();
            assert!((area - 360.0).abs() < 32.0, "{k}: {area}");
            for d in -28..28 {
                let p = at(d as f32);
                assert_eq!(b[p.y as usize * 100 + p.x as usize], W, "angle {k}, at {d}");
            }
        }
    }

    #[test]
    fn areas_get_round_corners_but_not_where_tiles_meet() {
        let square = [P::new(0.0, 0.0), P::new(100.0, 0.0), P::new(100.0, 100.0), P::new(0.0, 100.0)];
        let mut out = Vec::new();
        soften_ring(&square, &[true, true, false, false], 4.0, (100.0, 100.0), &mut out);
        assert!(out.contains(&square[0]) && out.contains(&square[1]) && !out.contains(&square[2]));
        assert!(out.len() == 8 && out.iter().all(|p| (0.0..=100.0).contains(&p.x) && (0.0..=100.0).contains(&p.y)));
        let near = |c: P| out.iter().map(|p| (p.x - c.x).hypot(p.y - c.y)).fold(f32::MAX, f32::min);
        assert!(near(square[2]) < 6.0 && near(square[3]) < 6.0);
        // What is outside of the picture is left alone.
        out.clear();
        soften_ring(&square, &[false; 4], 4.0, (50.0, 50.0), &mut out);
        assert!(out.len() == 6 && out.contains(&square[1]) && out.contains(&square[2]) && out.contains(&square[3]));
        for n in 0..3 {
            soften_ring(&square[..n], &[false; 3][..n], 4.0, (100.0, 100.0), &mut out);
        }
    }

    #[test]
    fn corners_become_curves_that_stay_on_the_road() {
        let line = [P::new(0.0, 0.0), P::new(40.0, 0.0), P::new(40.0, 40.0), P::new(80.0, 48.0), P::new(81.0, 48.0), P::new(20.0, 50.0)];
        for room in [1.0, 2.7, 9.0] {
            let mut out = Vec::new();
            soften(&line, room, &mut out);
            assert_eq!((out[0], out[out.len() - 1]), (line[0], line[5]));
            // No corner is farther from the curve than allowed, and no point of the curve lies outside of the corners.
            for q in line {
                let d = out.windows(2).flat_map(|w| (0..9).map(move |i| w[0].lerp(w[1], i as f32 / 8.0))).map(|p| (p.x - q.x).hypot(p.y - q.y)).fold(f32::MAX, f32::min);
                assert!(d <= room + 0.3, "{d} at {q:?} with {room}");
            }
            assert!(out.iter().all(|p| (-0.1..=81.1).contains(&p.x) && (-0.1..=50.1).contains(&p.y)));
            // The right angle is made of so many pieces that nobody sees them: between its points the real curve is a
            // quarter as far from the line as each point is from its neighbours.
            let near: Vec<P> = out.iter().copied().filter(|p| (p.x - 40.0).abs() < 19.0 && p.y < 19.0).collect();
            assert!(near.len() > 2);
            for w in near.windows(3) {
                let m = w[0].lerp(w[2], 0.5);
                let off = (w[1].x - m.x).hypot(w[1].y - m.y) / 4.0;
                assert!(off < 0.3, "{off} at {:?} with {room}", w[1]);
            }
        }
        let mut out = Vec::new();
        soften(&[], 1.0, &mut out);
        soften(&line[..1], 1.0, &mut out);
        assert_eq!(out.len(), 2);
    }

    #[test]
    fn corners_are_closed() {
        for k in 1..18 {
            let mut b = vec![0; 10000];
            let turn = k as f32 * 0.17;
            let pts = [P::new(10.0, 50.0), P::new(50.0, 50.0), P::new(50.0 + 35.0 * libm::cosf(turn), 50.0 + 35.0 * libm::sinf(turn))];
            Canvas::new(&mut b, 100, 100).polyline(&pts, 8.0, W, 32);
            // The outside of the corner, three pixels from its middle.
            let out = turn * 0.5 - core::f32::consts::FRAC_PI_2;
            let (x, y) = (50.0 + 2.8 * libm::cosf(out), 50.0 + 2.8 * libm::sinf(out));
            assert!(b[y as usize * 100 + x as usize] & 31 > 24, "turn {k}");
        }
    }

    #[test]
    fn long_rows_are_filled_exactly() {
        for n in [0, 1, 31, 63, 64, 65, 100, 240, 1000] {
            let mut v = vec![7u16; n + 2];
            fill(&mut v[1..n + 1], 9);
            assert!(v[0] == 7 && v[n + 1] == 7 && v[1..n + 1].iter().all(|p| *p == 9), "{n}");
        }
    }

    #[test]
    fn a_line_from_far_away_looks_like_a_short_one() {
        let draw = |a: P, b: P| {
            let mut v = vec![0; 100 * 100];
            Canvas::new(&mut v, 100, 100).line(a, b, 5.0, W, 32);
            v
        };
        let (near, far) = (draw(P::new(-20.0, 10.0), P::new(120.0, 80.0)), draw(P::new(-40_020.0, -19_990.0), P::new(40_120.0, 20_080.0)));
        let off = near.iter().zip(&far).filter(|(a, b)| ((**a & 31) as i32 - (**b & 31) as i32).abs() > 4).count();
        assert!(off < 12, "{off}");
    }

    #[test]
    fn line_width_is_right_at_any_angle() {
        let diagonal = core::f32::consts::FRAC_1_SQRT_2;
        for (dx, dy) in [(1.0, 0.0), (0.0, 1.0), (diagonal, diagonal), (0.9, 0.436)] {
            let mut b = vec![0; 10000];
            let mut c = Canvas::new(&mut b, 100, 100);
            c.line(P::new(50.0 - 30.0 * dx, 50.0 - 30.0 * dy), P::new(50.0 + 30.0 * dx, 50.0 + 30.0 * dy), 6.0, W, 32);
            let area: f32 = b.iter().map(|&p| (p & 31) as f32 / 31.0).sum();
            let want = 60.0 * 6.0 + core::f32::consts::PI * 9.0;
            assert!((area - want).abs() < want * 0.04, "{dx},{dy}: {area} vs {want}");
        }
    }
}
