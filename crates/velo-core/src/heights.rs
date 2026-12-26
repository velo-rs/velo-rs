//! How high the ground is. For every square of the map one file with a height each hundred metres or so, made of
//! open terrain tiles ("terrarium" PNGs of the public dataset on AWS). From these come the shaded hills and the contour
//! lines of the topographic map, and the profile of a route that has no heights of its own.
//!
//! ```text
//! "VHGT" u8 version (1), u8[3] zero, u32 x, u32 y (the square), u32 date (Unix time)
//! 256 blocks x { u32 offset }, u32 end; then the blocks, row by row, each 32 x 32 heights:
//!   i16 height of the first one, u8 bits, then 1023 x differences of that many bits, zigzag, low bits first:
//!   to the one on the left, and for the first of a row to the one above
//! ```
use crate::bytes::Reader;
use crate::geo::{Pt, WORLD_BITS};
use crate::map::ReadAt;
use crate::online::SQUARE_ZOOM;
use crate::raster::{floor, inv_sqrt, mix, Canvas, Color, P};
use crate::render::View;
use alloc::{boxed::Box, format, string::String, vec, vec::Vec};
use miniz_oxide::inflate::core::{decompress, inflate_flags::*, DecompressorOxide};
use miniz_oxide::inflate::TINFLStatus;

/// Zoom of the tiles that are fetched: two by two of them make a square.
pub const TILE_ZOOM: u8 = SQUARE_ZOOM + 1;
const TILE: usize = 256;
/// Samples along the side of a square, of a block, and blocks along the side of a square.
const SIDE: usize = 2 * TILE;
const BLOCK: usize = 32;
const ACROSS: usize = SIDE / BLOCK;
const HEAD: usize = 20;
const TABLE: usize = HEAD + (ACROSS * ACROSS + 1) * 4;
/// World units from one sample to the next.
const STEP_BITS: u32 = WORLD_BITS - SQUARE_ZOOM as u32 - 9;
/// The samples that a height is made of are no farther away than this.
pub const AROUND: i32 = 3 << STEP_BITS;
/// How many blocks are kept, 2 KB each.
const KEEP: usize = 72;
/// Farther out than this there is no relief: it would take too many blocks.
pub const FAR_MPP: f32 = 45.0;

pub const CREDIT: [&str; 2] = ["Heights: Terrain Tiles on AWS, with", "Copernicus EU-DEM, USGS SRTM and others"];

/// Where a tile is. The four of a square: left and right above, left and right below.
pub fn url((x, y): (u32, u32), n: usize) -> String {
    format!("https://s3.amazonaws.com/elevation-tiles-prod/terrarium/{TILE_ZOOM}/{}/{}.png", 2 * x + n as u32 % 2, 2 * y + n as u32 / 2)
}

/// The heights in a terrarium PNG: 256 x 256 metres. Only what these tiles are: 8 bits, RGB or RGBA, not interlaced.
pub fn read_png(d: &[u8]) -> Option<Vec<i16>> {
    let mut at = d.strip_prefix(b"\x89PNG\r\n\x1a\n")?;
    let (mut packed, mut channels) = (Vec::new(), 0);
    loop {
        let len = u32::from_be_bytes(at.get(..4)?.try_into().ok()?) as usize;
        let (kind, data) = (at.get(4..8)?, at.get(8..8usize.checked_add(len)?)?);
        match kind {
            b"IHDR" => {
                let size = |i: usize| data.get(i..i + 4).map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]));
                if size(0)? != TILE as u32 || size(4)? != TILE as u32 || *data.get(8)? != 8 || *data.get(12)? != 0 {
                    return None;
                }
                channels = match data.get(9)? { 2 => 3, 6 => 4, _ => return None };
            }
            b"IDAT" => {
                crate::memory::room(&mut packed, len).ok()?;
                packed.extend_from_slice(data);
            }
            b"IEND" => break,
            _ => {}
        }
        at = at.get(12 + len..)?;
    }
    if channels == 0 {
        return None;
    }
    let row = TILE * channels;
    let size = (row + 1) * TILE;
    let mut raw = Vec::new();
    crate::memory::exactly(&mut raw, size).ok()?;
    raw.resize(size, 0);
    let mut inflate: Box<DecompressorOxide> = Box::default();
    let (status, _, n) = decompress(&mut inflate, &packed, &mut raw, 0, TINFL_FLAG_PARSE_ZLIB_HEADER | TINFL_FLAG_USING_NON_WRAPPING_OUTPUT_BUF);
    if status != TINFLStatus::Done || n != size {
        return None;
    }
    drop(packed);
    let mut out = Vec::new();
    crate::memory::exactly(&mut out, TILE * TILE).ok()?;
    let mut before = vec![0u8; row];
    for line in raw.chunks_exact_mut(row + 1) {
        let (filter, line) = (line[0], &mut line[1..]);
        for i in 0..row {
            let a = if i >= channels { line[i - channels] } else { 0 };
            let (b, c) = (before[i], if i >= channels { before[i - channels] } else { 0 });
            let guess = match filter {
                0 => 0,
                1 => a,
                2 => b,
                3 => ((a as u16 + b as u16) / 2) as u8,
                4 => {
                    let p = a as i32 + b as i32 - c as i32;
                    let (pa, pb, pc) = ((p - a as i32).abs(), (p - b as i32).abs(), (p - c as i32).abs());
                    if pa <= pb && pa <= pc { a } else if pb <= pc { b } else { c }
                }
                _ => return None,
            };
            line[i] = line[i].wrapping_add(guess);
        }
        before.copy_from_slice(line);
        // Red x 256 + green + blue / 256 - 32768; the sea is at zero, whatever is below it.
        out.extend(line.chunks_exact(channels).map(|p| ((p[0] as i32 * 256 + p[1] as i32 + (p[2] >= 128) as i32 - 32768).clamp(-430, 8900)) as i16));
    }
    Some(out)
}

fn zigzag(v: i32) -> u32 {
    ((v << 1) ^ (v >> 31)) as u32
}
fn unzigzag(v: u32) -> i32 {
    (v >> 1) as i32 ^ -((v & 1) as i32)
}

/// The file of a square, out of its four tiles. One that is missing is sea.
pub fn pack((x, y): (u32, u32), date: u32, tiles: &[Option<Vec<i16>>; 4]) -> Vec<u8> {
    let at = |i: usize, j: usize| tiles[j / TILE * 2 + i / TILE].as_ref().and_then(|t| t.get(j % TILE * TILE + i % TILE)).copied().unwrap_or(0) as i32;
    let mut out = vec![0u8; TABLE];
    out[..5].copy_from_slice(b"VHGT\x01");
    [x, y, date].iter().enumerate().for_each(|(i, v)| out[8 + 4 * i..12 + 4 * i].copy_from_slice(&v.to_le_bytes()));
    for b in 0..ACROSS * ACROSS {
        let len = out.len() as u32;
        out[HEAD + 4 * b..HEAD + 4 * b + 4].copy_from_slice(&len.to_le_bytes());
        let (bx, by) = (b % ACROSS * BLOCK, b / ACROSS * BLOCK);
        let of = |k: usize| at(bx + k % BLOCK, by + k / BLOCK);
        let step = |k: usize| zigzag(of(k) - of(if k.is_multiple_of(BLOCK) { k - BLOCK } else { k - 1 }));
        let bits = 32 - (1..BLOCK * BLOCK).map(step).max().unwrap_or(0).leading_zeros();
        out.extend((of(0) as i16).to_le_bytes());
        out.push(bits as u8);
        let (mut hold, mut n) = (0u64, 0);
        for k in 1..BLOCK * BLOCK {
            hold |= (step(k) as u64) << n;
            n += bits;
            while n >= 8 {
                out.push(hold as u8);
                hold >>= 8;
                n -= 8;
            }
        }
        if n > 0 {
            out.push(hold as u8);
        }
    }
    let len = out.len() as u32;
    out[TABLE - 4..TABLE].copy_from_slice(&len.to_le_bytes());
    out
}

/// The beginning of a file: enough for `square_of`.
pub const LEAST: usize = TABLE;
/// Which square a file of so many bytes is for, if it is a good one by its beginning.
pub fn square_of(head: &[u8], len: u32) -> Option<(u32, u32)> {
    let n = |i: usize| Some(u32::from_le_bytes(head.get(i..i + 4)?.try_into().ok()?));
    let (x, y) = (n(8)?, n(12)?);
    let table: Vec<u32> = (0..=ACROSS * ACROSS).map_while(|i| n(HEAD + 4 * i)).collect();
    let good = head.starts_with(b"VHGT\x01") && x.max(y) < 1 << SQUARE_ZOOM && table.len() == ACROSS * ACROSS + 1;
    let good = good && table[0] == TABLE as u32 && *table.last()? == len && table.windows(2).all(|w| w[0] < w[1]);
    good.then_some((x, y))
}

/// The file of one square.
pub struct Sheet<'a> {
    file: Box<dyn ReadAt + 'a>,
    pub square: (u32, u32),
    table: Option<Vec<u32>>,
}
impl<'a> Sheet<'a> {
    /// Its table is only read when it is needed.
    pub fn new(square: (u32, u32), file: Box<dyn ReadAt + 'a>) -> Self {
        Self { file, square, table: None }
    }
    fn block(&mut self, i: usize) -> Option<Box<[i16]>> {
        if self.table.is_none() {
            let mut b = vec![0u8; TABLE];
            let good = self.file.read_at(0, &mut b) && b.starts_with(b"VHGT\x01");
            // A damaged one is not tried again and again.
            self.table = Some(if good { b[HEAD..].as_chunks::<4>().0.iter().map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect() } else { vec![] });
        }
        let t = self.table.as_ref()?;
        let (from, to) = (*t.get(i)?, *t.get(i + 1)?);
        let len = to.checked_sub(from).filter(|n| (3..=8 << 10).contains(n))?;
        let mut b = vec![0u8; len as usize];
        if !self.file.read_at(from, &mut b) {
            return None;
        }
        let mut r = Reader::new(&b);
        let first = r.u16()? as i16;
        let bits = r.u8()? as u32;
        if bits > 17 || b.len() < 3 + (bits as usize * (BLOCK * BLOCK - 1)).div_ceil(8) {
            return None;
        }
        let mut out = vec![0i16; BLOCK * BLOCK].into_boxed_slice();
        out[0] = first;
        let (mut hold, mut n, mut at) = (0u32, 0, 3);
        for k in 1..BLOCK * BLOCK {
            while n < bits {
                hold |= (b[at] as u32) << n;
                at += 1;
                n += 8;
            }
            let v = unzigzag(hold & ((1 << bits) - 1));
            hold >>= bits;
            n -= bits;
            out[k] = (out[if k % BLOCK == 0 { k - BLOCK } else { k - 1 }] as i32 + v) as i16;
        }
        Some(out)
    }
}

struct Kept {
    /// Which block of the world.
    at: (u32, u32),
    used: u32,
    /// `None` where there is nothing.
    data: Option<Box<[i16]>>,
}

/// Which of the kept blocks were used last.
type Last = [usize; 4];
const NONE: Last = [usize::MAX; 4];

/// The heights of all squares there are.
#[derive(Default)]
pub struct Heights<'a> {
    sheets: Vec<Sheet<'a>>,
    kept: Vec<Kept>,
    clock: u32,
    grid: Vec<f32>,
}

impl<'a> Heights<'a> {
    pub fn new(sheets: Vec<Sheet<'a>>) -> Self {
        Self { sheets, ..Self::default() }
    }
    pub fn is_empty(&self) -> bool {
        self.sheets.is_empty()
    }
    pub fn covers(&self, p: Pt) -> bool {
        let s = crate::online::square_at(p);
        self.sheets.iter().any(|x| x.square == s)
    }
    /// Lets go of what it has read.
    pub fn forget(&mut self) {
        (self.kept, self.grid) = (Vec::new(), Vec::new());
    }

    /// Which of the kept blocks has these samples; reads it if need be.
    fn find(&mut self, at: (u32, u32)) -> usize {
        if let Some(i) = self.kept.iter().position(|k| k.at == at) {
            self.kept[i].used = self.clock;
            return i;
        }
        let k = ACROSS as u32;
        let sheet = self.sheets.iter_mut().find(|s| s.square == (at.0 / k, at.1 / k));
        let data = sheet.and_then(|s| s.block((at.1 % k * k + at.0 % k) as usize));
        if self.kept.len() >= KEEP {
            if let Some(i) = (0..self.kept.len()).min_by_key(|&i| self.kept[i].used) {
                self.kept.swap_remove(i);
            }
        }
        self.kept.push(Kept { at, used: self.clock, data });
        self.kept.len() - 1
    }

    /// The samples of a block, if there are any. `last` is where the last ones were: a place needs at most four at a time, which
    /// never share an entry.
    #[inline]
    fn block(&mut self, at: (u32, u32), last: &mut Last) -> Option<&[i16]> {
        let k = &mut last[(at.0 & 1 | (at.1 & 1) << 1) as usize];
        if self.kept.get(*k).is_none_or(|b| b.at != at) {
            *k = self.find(at);
        }
        self.kept[*k].data.as_deref()
    }

    /// The height at a place in metres, smooth in every direction (a cubic spline over 4 x 4 samples).
    fn smooth(&mut self, p: Pt, last: &mut Last) -> Option<f32> {
        const HALF: i32 = 1 << (STEP_BITS - 1);
        const B: i32 = BLOCK as i32;
        let (x, y) = (p.x.wrapping_sub(HALF), p.y.wrapping_sub(HALF));
        let part = |v: i32| (v & ((1 << STEP_BITS) - 1)) as f32 * (1.0 / (1u32 << STEP_BITS) as f32);
        let weights = |t: f32| {
            let u = 1.0 - t;
            let (tt, uu) = (t * t * (1.0 / 6.0), u * u * (1.0 / 6.0));
            [u * uu, (3.0 * t - 6.0) * tt + 4.0 / 6.0, (3.0 * u - 6.0) * uu + 4.0 / 6.0, t * tt]
        };
        let (wx, wy) = (weights(part(x)), weights(part(y)));
        // The first of the samples, and how many of the four belong to its block, in either direction.
        let (sx, sy) = ((x >> STEP_BITS) - 1, (y >> STEP_BITS) - 1);
        let same = |s: i32| (B - s.rem_euclid(B)).min(4);
        let (mut sum, mut all) = (0.0, 0.0);
        for (j0, j1) in [(0, same(sy)), (same(sy), 4)] {
            for (i0, i1) in [(0, same(sx)), (same(sx), 4)] {
                let (x, y) = (sx + i0, sy + j0);
                if i0 == i1 || j0 == j1 || x < 0 || y < 0 {
                    continue;
                }
                let Some(d) = self.block(((x / B) as u32, (y / B) as u32), last) else { continue };
                let (wx, wy) = (&wx[i0 as usize..i1 as usize], &wy[j0 as usize..j1 as usize]);
                for (row, w) in d[(y % B * B + x % B) as usize..].chunks(BLOCK).zip(wy) {
                    sum += w * row.iter().zip(wx).map(|(z, w)| *z as f32 * w).sum::<f32>();
                }
                all += wx.iter().sum::<f32>() * wy.iter().sum::<f32>();
            }
        }
        // At the edge of what there is, the rest has to do.
        (all > 0.3).then(|| sum / all)
    }
    pub fn at(&mut self, p: Pt) -> Option<f32> {
        self.clock = self.clock.wrapping_add(1);
        self.smooth(p, &mut NONE.clone())
    }

    /// The heights along a line, in metres; `None` if too much of it is where there are none. A road on a slope is smoother than
    /// the ground beside it, of which the samples have some: so they are averaged over a stretch. With this the climbing
    /// of an alpine pass comes out within some two per cent.
    pub fn along(&mut self, pts: &[Pt], dist: &[f32]) -> Option<Vec<f32>> {
        const REACH_M: f32 = 200.0;
        self.clock = self.clock.wrapping_add(1);
        let mut last = NONE;
        let raw: Vec<Option<f32>> = pts.iter().map(|p| self.smooth(*p, &mut last)).collect();
        if raw.is_empty() || raw.iter().filter(|r| r.is_none()).count() * 20 > raw.len() {
            return None;
        }
        let known: Vec<(f32, f32)> = raw.iter().zip(dist).filter_map(|(r, d)| r.map(|r| (*d, r))).collect();
        let (mut from, mut to, mut sum) = (0, 0, 0.0f64);
        let mut out = Vec::new();
        for (i, d) in dist.iter().enumerate().take(pts.len()) {
            while to < known.len() && known[to].0 <= d + REACH_M {
                sum += known[to].1 as f64;
                to += 1;
            }
            while from < to && known[from].0 < d - REACH_M {
                sum -= known[from].1 as f64;
                from += 1;
            }
            out.push(if to > from { (sum / (to - from) as f64) as f32 } else { raw[i].or(out.last().copied()).unwrap_or(known[0].1) });
        }
        Some(out)
    }

    /// Reads what a view needs. The relief can then be drawn by two hands at once.
    pub fn look(&mut self, v: &View, w: i32, h: i32) -> Option<Relief<'_>> {
        if self.sheets.is_empty() || v.mpp > FAR_MPP {
            return None;
        }
        self.clock = self.clock.wrapping_add(1);
        let (cols, rows) = ((w + CELL - 1) / CELL + 3, (h + CELL - 1) / CELL + 3);
        let mut grid = core::mem::take(&mut self.grid);
        grid.clear();
        let (mut last, place) = (NONE, v.transform().places());
        let mut any = false;
        for j in 0..rows {
            for i in 0..cols {
                // Every other column first would save nothing: the blocks are the same.
                let p = place(P::new(((i - 1) * CELL) as f32, ((j - 1) * CELL) as f32));
                let z = self.smooth(p, &mut last);
                // More blocks than are kept would throw out the ones just read.
                any |= z.is_some();
                grid.push(z.unwrap_or(f32::NAN));
            }
        }
        self.grid = grid;
        any.then_some(Relief { grid: &self.grid, cols, rows, mpp: v.mpp })
    }
}

/// Pixels between two places of the picture whose height is looked up.
const CELL: i32 = 8;

/// The ground below a picture.
pub struct Relief<'g> {
    grid: &'g [f32],
    cols: i32,
    rows: i32,
    mpp: f32,
}
impl Relief<'_> {
    fn z(&self, i: i32, j: i32) -> f32 {
        self.grid[(j * self.cols + i) as usize]
    }
    /// How much light falls on a place: 0 is the flat ground, up to 1 towards the light at the upper left, down to -1.
    fn light(&self, i: i32, j: i32) -> f32 {
        let run = 2.0 * CELL as f32 * self.mpp;
        let gx = (self.z(i + 1, j) - self.z(i - 1, j)) / run;
        let gy = (self.z(i, j + 1) - self.z(i, j - 1)) / run;
        // Rising to the right or downwards means that it faces the light.
        let s = (gx + gy) * 0.75;
        if s.is_nan() { 0.0 } else { s * inv_sqrt(1.0 + s * s) }
    }
    /// Light and shadow over what is drawn already. The canvas begins `top` pixels down.
    pub fn shade(&self, c: &mut Canvas, top: i32, strength: f32) {
        const ONE: f32 = 256.0;
        let (w, h) = (c.w, c.h);
        let mut lights: Vec<i32> = Vec::with_capacity(self.cols as usize);
        let mut below: Vec<i32> = Vec::with_capacity(self.cols as usize);
        let row = |out: &mut Vec<i32>, j: i32| {
            out.clear();
            out.extend((1..self.cols - 1).map(|i| if j < 1 || j >= self.rows - 1 { 0 } else { (self.light(i, j) * strength * ONE) as i32 }));
        };
        let first = top / CELL;
        row(&mut lights, first + 1);
        // The light changes slowly, and most pixels look like the one before them: the same again is not worked out again.
        let (mut was, mut seen, mut lit) = (0, 0, 0);
        for j in first..=(top + h - 1) / CELL {
            row(&mut below, j + 2);
            for y in (j * CELL).max(top)..((j + 1) * CELL).min(top + h) {
                let t = y - j * CELL;
                let mut ends = lights.iter().zip(&below).map(|(l, b)| (l * (CELL - t) + b * t) / CELL);
                let mut a = ends.next().unwrap_or(0);
                for (cell, b) in c.row(y - top, 0, w).chunks_mut(CELL as usize).zip(ends) {
                    let (mut v, step) = (a, (b - a) / CELL);
                    if a.abs().max(b.abs()) >= 256 {
                        for px in cell {
                            let s = v / 256;
                            if s != was || *px != seen {
                                (was, seen) = (s, *px);
                                lit = if s < 0 { mix(seen, 0, -s as u32) } else { mix(seen, 0xffff, s as u32) };
                            }
                            *px = lit;
                            v += step;
                        }
                    }
                    a = b;
                }
            }
            core::mem::swap(&mut lights, &mut below);
        }
    }
    /// Metres between two lines, and every how many of them there is a thick one.
    pub fn interval(mpp: f32) -> f32 {
        if mpp < 7.0 { 20.0 } else if mpp < 18.0 { 50.0 } else { 100.0 }
    }
    /// Lines of the same height.
    pub fn lines(&self, c: &mut Canvas, top: i32, ink: Color) {
        let every = Self::interval(self.mpp);
        let (h, off, per) = (c.h, top as f32, 1.0 / every);
        for j in (top / CELL).max(0)..=((top + h) / CELL).min(self.rows - 3) {
            for i in 0..self.cols - 2 {
                // The cell to the lower right of this place; the grid begins one place outside of the picture.
                let z = [self.z(i + 1, j + 1), self.z(i + 2, j + 1), self.z(i + 2, j + 2), self.z(i + 1, j + 2)];
                let (low, high) = z.iter().fold((f32::MAX, f32::MIN), |a, v| (a.0.min(*v), a.1.max(*v)));
                if z.iter().any(|v| v.is_nan()) || high - low > 40.0 * every {
                    continue;
                }
                let corner = |k: usize| P::new(((i + matches!(k, 1 | 2) as i32) * CELL) as f32, ((j + (k >= 2) as i32) * CELL) as f32 - off);
                let mut level = floor(low * per) as f32 + 1.0;
                while level * every <= high {
                    let v = level * every;
                    let mut cuts = [P::default(); 4];
                    let mut n = 0;
                    for k in 0..4 {
                        let (a, b) = (z[k], z[(k + 1) % 4]);
                        if (a < v) != (b < v) {
                            cuts[n] = corner(k).lerp(corner((k + 1) % 4), (v - a) / (b - a));
                            n += 1;
                        }
                    }
                    let thick = level as i32 % 5 == 0;
                    // They go on in the next cell: round ends would only make dots there.
                    for p in cuts[..n].as_chunks::<2>().0 {
                        c.stroke(p[0], p[1], if thick { 1.5 } else { 1.0 }, ink, if thick { 21 } else { 11 });
                    }
                    level += 1.0;
                }
            }
        }
    }
}

/// Small pictures of heights for the tests.
#[cfg(not(target_os = "espidf"))]
pub mod sample {
    use super::*;
    use alloc::vec;

    /// A PNG as the server makes them, with every kind of filter.
    pub fn png(z: impl Fn(usize, usize) -> i32, channels: usize) -> Vec<u8> {
        let mut raw = vec![];
        let mut before = vec![0u8; TILE * channels];
        for y in 0..TILE {
            let line: Vec<u8> = (0..TILE).flat_map(|x| { let v = z(x, y) + 32768; [(v >> 8) as u8, v as u8, 0, 255].into_iter().take(channels) }).collect();
            let filter = (y % 5) as u8;
            raw.push(filter);
            for i in 0..line.len() {
                let a = if i >= channels { line[i - channels] as i32 } else { 0 };
                let (b, c) = (before[i] as i32, if i >= channels { before[i - channels] as i32 } else { 0 });
                let p = a + b - c;
                let paeth = if (p - a).abs() <= (p - b).abs() && (p - a).abs() <= (p - c).abs() { a } else if (p - b).abs() <= (p - c).abs() { b } else { c };
                raw.push(line[i].wrapping_sub([0, a, b, (a + b) / 2, paeth][filter as usize] as u8));
            }
            before = line;
        }
        let z = miniz_oxide::deflate::compress_to_vec_zlib(&raw, 6);
        let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
        let mut chunk = |k: &[u8], d: &[u8]| {
            out.extend((d.len() as u32).to_be_bytes());
            out.extend(k);
            out.extend(d);
            out.extend([0; 4]);
        };
        let size = (TILE as u32).to_be_bytes();
        chunk(b"IHDR", &[&size[..], &size[..], &[8, if channels == 3 { 2 } else { 6 }, 0, 0, 0]].concat());
        z.chunks(5000).for_each(|p| chunk(b"IDAT", p));
        chunk(b"IEND", &[]);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::sample::png;
    use super::*;
    use crate::raster::rgb;

    struct Mem(Vec<u8>);
    impl ReadAt for Mem {
        fn read_at(&self, at: u32, buf: &mut [u8]) -> bool {
            self.0.get(at as usize..at as usize + buf.len()).map(|d| buf.copy_from_slice(d)).is_some()
        }
    }
    const HERE: (u32, u32) = (264, 183);
    /// A slope that rises by two metres a sample to the east and one to the south, with a hill on it.
    fn ground(i: usize, j: usize) -> i32 {
        let (x, y) = (i as f32 - 200.0, j as f32 - 300.0);
        2 * i as i32 + j as i32 + (900.0 * libm::expf(-(x * x + y * y) / 2000.0)) as i32
    }
    fn sheet() -> Vec<u8> {
        let tiles = [0, 1, 2, 3].map(|n| read_png(&png(|x, y| ground(x + n % 2 * TILE, y + n / 2 * TILE), if n == 1 { 4 } else { 3 })));
        assert!(tiles.iter().all(|t| t.is_some()));
        pack(HERE, 7, &tiles)
    }
    fn place(i: f32, j: f32) -> Pt {
        let step = (1 << STEP_BITS) as f32;
        let o = |v: u32| (v as i64) << (WORLD_BITS - SQUARE_ZOOM as u32);
        Pt::new((o(HERE.0) + ((i + 0.5) * step) as i64) as i32, (o(HERE.1) + ((j + 0.5) * step) as i64) as i32)
    }

    #[test]
    fn heights_go_through_the_file_and_come_back() {
        let d = sheet();
        assert!(d.len() < 300_000, "{}", d.len());
        let mut h = Heights::new(vec![Sheet::new(HERE, Box::new(Mem(d)))]);
        for (i, j) in [(1.0, 1.0), (31.0, 32.0), (255.0, 256.0), (200.0, 300.0), (77.5, 400.25), (510.0, 510.0)] {
            let z = h.at(place(i, j)).unwrap();
            // The spline rounds off the top of the hill a little.
            assert!((z - ground(i as usize, j as usize) as f32).abs() < 4.5, "{i} {j}: {z}");
        }
        assert_eq!(h.at(Pt::from_lat_lon(10.0, 10.0)), None);
        assert!(h.covers(place(3.0, 3.0)) && !h.covers(Pt::from_lat_lon(10.0, 10.0)));
        assert!(h.kept.len() <= KEEP);
    }

    #[test]
    fn the_borders_of_blocks_do_not_show() {
        let mut h = Heights::new(vec![Sheet::new(HERE, Box::new(Mem(sheet())))]);
        // On an even slope the spline is exact, whichever and however many blocks the samples are from.
        for (i, j) in (0..48).flat_map(|a| (0..48).map(move |b| (27.0 + a as f32 / 4.0, 59.0 + b as f32 / 4.0))) {
            let z = h.at(place(i, j)).unwrap();
            assert!((z - 2.0 * i - j).abs() < 0.01, "{i} {j}: {z}");
        }
        // Where there are no samples to one side, the others have to do.
        assert!(h.at(place(0.0, 5.0)).is_some_and(|z| (z - 5.0).abs() < 2.0) && h.at(place(-1.5, 5.0)).is_none());
    }

    #[test]
    fn a_line_up_the_slope_has_its_climb() {
        let mut h = Heights::new(vec![Sheet::new(HERE, Box::new(Mem(sheet())))]);
        let pts: Vec<Pt> = (0..100).map(|i| place(20.0 + i as f32, 20.0)).collect();
        let dist: Vec<f32> = (0..100).map(|i| i as f32 * 107.0).collect();
        let z = h.along(&pts, &dist).unwrap();
        assert!((z[90] - z[10] - 160.0).abs() < 3.0, "{} {}", z[10], z[90]);
        assert!(h.along(&[Pt::from_lat_lon(1.0, 1.0)], &[0.0]).is_none());
    }

    #[test]
    fn the_relief_is_lit_from_the_upper_left() {
        let mut h = Heights::new(vec![Sheet::new(HERE, Box::new(Mem(sheet())))]);
        let v = View { centre: place(200.0, 300.0), mpp: 20.0, up: 0.0, anchor: P::new(120.0, 150.0) };
        let r = h.look(&v, 240, 300).unwrap();
        let mut px = vec![rgb(0x808080); 240 * 300];
        let mut c = Canvas::new(&mut px, 240, 300);
        r.shade(&mut c, 0, 32.0);
        let mid = |x: usize, y: usize| (0..64).map(|k| (px[(y + k / 8) * 240 + x + k % 8] >> 5 & 63) as u32).sum::<u32>();
        assert!(mid(60, 90) > mid(170, 200) + 150, "{} {}", mid(60, 90), mid(170, 200));
        let far = View { mpp: 100.0, ..v };
        assert!(h.look(&far, 240, 300).is_none());
        // The two halves together are the same picture as the whole.
        let r = h.look(&v, 240, 300).unwrap();
        let mut two = vec![rgb(0x808080); 240 * 300];
        let (a, b) = two.split_at_mut(240 * 150);
        r.shade(&mut Canvas::new(a, 240, 150), 0, 12.0);
        r.shade(&mut Canvas::new(b, 240, 150), 150, 12.0);
        let mut one = vec![rgb(0x808080); 240 * 300];
        r.shade(&mut Canvas::new(&mut one, 240, 300), 0, 12.0);
        assert!(one == two);
    }

    #[test]
    fn damage_is_survived() {
        let good = png(|x, y| (x * y) as i32 / 40, 3);
        assert!(read_png(&good).is_some() && read_png(&good[..good.len() / 2]).is_none() && read_png(b"").is_none());
        for i in (0..good.len()).step_by(7) {
            let mut d = good.clone();
            d[i] ^= 0x41;
            let _ = read_png(&d);
        }
        let s = sheet();
        for i in (0..s.len()).step_by(997).chain(0..TABLE) {
            let mut d = s.clone();
            d[i] ^= 0xa5;
            let mut h = Heights::new(vec![Sheet::new(HERE, Box::new(Mem(d)))]);
            let _ = (h.at(place(5.0, 5.0)), h.at(place(300.0, 200.0)), h.at(place(511.0, 511.0)));
        }
        let mut h = Heights::new(vec![Sheet::new(HERE, Box::new(Mem(s[..3000].to_vec())))]);
        assert_eq!(h.at(place(400.0, 400.0)), None);
    }
}
