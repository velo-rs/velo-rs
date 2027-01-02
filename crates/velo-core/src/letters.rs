//! Letters that the program does not have itself: Chinese, Japanese and Korean ones, and emoji. There are tens of thousands,
//! so they stay in two font files on the storage chip, which the rider can download. What a message needs is drawn from
//! there once, at the size of the text, and kept in memory for a while.
//!
//! Two kinds of files are understood, each as far as these two need it: outlines in the Compact Font Format with several
//! private parts (Noto Sans CJK), and coloured pictures (Noto Color Emoji). Whatever is wrong in a file only costs the letter.
use crate::ancs::JOINER;
use crate::font::{is_sign, Font, Inked};
use crate::map::ReadAt;
use crate::raster::{mix_spread, rgb, spread, Canvas, Color};
use crate::units::passed;
use alloc::{boxed::Box, string::String, vec, vec::Vec};

/// One of the files: always the same version, so that it can be checked.
pub struct Face {
    /// What it is called on the storage chip, and for the rider.
    pub file: &'static str,
    pub name: &'static str,
    pub url: &'static str,
    pub bytes: u32,
    pub sha512: [u8; 64],
}
pub const FACES: [Face; 2] = [
    Face {
        file: "NotoSansCJKsc-Regular",
        name: "Chinese, Japanese, Korean",
        url: "https://cdn.jsdelivr.net/gh/notofonts/noto-cjk@Sans2.004/Sans/OTF/SimplifiedChinese/NotoSansCJKsc-Regular.otf",
        bytes: 16_437_364,
        sha512: hex("547b4700975a76d0d96699d19723fce097ec6fde09bba0020bcfdd9b47db197b9e79ef782484e906a951577d772b77ea3e705c68105754b9c6521a6f2c907ff8"),
    },
    Face {
        file: "NotoColorEmoji",
        name: "Emoji",
        url: "https://cdn.jsdelivr.net/gh/googlefonts/noto-emoji@v2.047/fonts/NotoColorEmoji.ttf",
        bytes: 10_643_852,
        sha512: hex("abd660e93b0656ffc792cb511aafae6943ad424183a8ba2e90c48d3944c0ac9f15f4fae27a56868ce512cb2a3e10561cc8ae342f9f6bbcdad83610bea8b5a845"),
    },
];
/// Adds up a file while it arrives, to see whether it is the right one.
pub struct Check {
    sum: ed25519_compact::sha512::Hash,
    pub bytes: u32,
}
impl Default for Check {
    fn default() -> Self {
        Self { sum: ed25519_compact::sha512::Hash::new(), bytes: 0 }
    }
}
impl Check {
    pub fn add(&mut self, d: &[u8]) {
        self.sum.update(d);
        self.bytes = self.bytes.saturating_add(d.len() as u32);
    }
    pub fn sum(self) -> [u8; 64] {
        self.sum.finalize()
    }
}
const fn hex(s: &str) -> [u8; 64] {
    let (b, mut o, mut i) = (s.as_bytes(), [0; 64], 0);
    while i < 128 {
        let v = match b[i] {
            c @ b'0'..=b'9' => c - b'0',
            c => c - b'a' + 10,
        };
        o[i / 2] = o[i / 2] << 4 | v;
        i += 1;
    }
    o
}

/// The square that a letter stands in: a little higher than the capital letters beside it. An emoji is a pixel wider.
const EM: f32 = 17.0;
const EMOJI: usize = 18;
/// No letter is larger than this.
const LARGEST: i32 = 48;

/// A letter, drawn.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Picture {
    w: u8,
    h: u8,
    left: i8,
    /// How far its top is above the line the letters stand on.
    up: i8,
    advance: u8,
    /// How much of each pixel it covers.
    ink: Vec<u8>,
    /// Its colours, if it has any of its own.
    colours: Vec<Color>,
}

impl Picture {
    /// The same for a font file whose letters reach so far above their line.
    pub(crate) fn inked(self, code: char, ascent: i32) -> Inked {
        Inked { code, w: self.w as usize, h: self.h as usize, left: self.left as i32, top: ascent - self.up as i32, advance: self.advance as f32, cover: self.ink }
    }
}

// ---- reading ----

/// Reads the file in blocks and keeps the last ones: a letter is put together from many small parts.
struct Source {
    file: Box<dyn ReadAt>,
    len: u32,
    blocks: Vec<(u32, Vec<u8>)>,
}
impl Source {
    const BLOCK: u32 = 4096;
    const KEPT: usize = 32;

    fn block(&mut self, i: u32) -> Option<&[u8]> {
        if let Some(at) = self.blocks.iter().position(|b| b.0 == i) {
            // The one that was used last is at the end.
            self.blocks[at..].rotate_left(1);
        } else {
            let from = i * Self::BLOCK;
            let mut d = vec![0; (self.len.checked_sub(from)?).min(Self::BLOCK) as usize];
            if !self.file.read_at(from, &mut d) {
                return None;
            }
            if self.blocks.len() >= Self::KEPT {
                self.blocks.remove(0);
            }
            self.blocks.push((i, d));
        }
        self.blocks.last().map(|b| &b.1[..])
    }
    fn bytes(&mut self, at: u32, n: u32) -> Option<Vec<u8>> {
        let end = at.checked_add(n).filter(|e| *e <= self.len && n <= 1 << 18)?;
        let (mut o, mut at) = (Vec::with_capacity(n as usize), at);
        while at < end {
            let (i, from) = (at / Self::BLOCK, at % Self::BLOCK);
            let part = (end - at).min(Self::BLOCK - from);
            o.extend_from_slice(self.block(i)?.get(from as usize..(from + part) as usize)?);
            at += part;
        }
        Some(o)
    }
    /// A number of up to four bytes, the highest first.
    fn number(&mut self, at: u32, n: u32) -> Option<u32> {
        Some(self.bytes(at, n)?.iter().fold(0, |v, b| v << 8 | *b as u32))
    }
    fn u8(&mut self, at: u32) -> Option<u32> {
        self.number(at, 1)
    }
    fn u16(&mut self, at: u32) -> Option<u32> {
        self.number(at, 2)
    }
    fn u32(&mut self, at: u32) -> Option<u32> {
        self.number(at, 4)
    }
    /// Where a table of the font begins.
    fn table(&mut self, tag: &[u8; 4]) -> Option<u32> {
        let n = self.u16(4)?.min(64);
        (0..n).find_map(|i| {
            let r = self.bytes(12 + i * 16, 16)?;
            let at = u32::from_be_bytes([r[8], r[9], r[10], r[11]]);
            (r[..4] == tag[..] && at < self.len).then_some(at)
        })
    }
}

/// The first of `n` things in order for which `less` is false. `None` if something cannot be read.
fn first(n: u32, mut less: impl FnMut(u32) -> Option<bool>) -> Option<u32> {
    let (mut lo, mut hi) = (0, n);
    while lo < hi {
        let mid = lo + (hi - lo) / 2;
        if less(mid)? { lo = mid + 1 } else { hi = mid }
    }
    Some(lo)
}

/// Which glyph a letter has: runs of letters that have glyphs in the same order.
struct Letters12 {
    runs: u32,
    at: u32,
}
impl Letters12 {
    fn open(s: &mut Source) -> Option<Self> {
        let cmap = s.table(b"cmap")?;
        let n = s.u16(cmap + 2)?.min(32);
        (0..n).find_map(|i| {
            let at = cmap.checked_add(s.u32(cmap + 4 + i * 8 + 4)?)?;
            (s.u16(at)? == 12).then_some(())?;
            Some(Self { runs: s.u32(at + 12)?.min(1 << 16), at: at + 16 })
        })
    }
    fn glyph(&self, s: &mut Source, c: char) -> Option<u32> {
        let c = c as u32;
        let i = first(self.runs, |i| Some(s.u32(self.at + i * 12 + 4)? < c))?;
        if i == self.runs {
            return None;
        }
        let r = s.bytes(self.at + i * 12, 12)?;
        let from = u32::from_be_bytes([r[0], r[1], r[2], r[3]]);
        let glyph = u32::from_be_bytes([r[8], r[9], r[10], r[11]]);
        glyph.checked_add(c.checked_sub(from)?).filter(|g| (1..=u16::MAX as u32).contains(g))
    }
}

// ---- outlines ----

/// A list of things of different lengths.
#[derive(Clone, Copy)]
struct Index {
    count: u32,
    size: u32,
    at: u32,
    data: u32,
    end: u32,
}
impl Index {
    fn open(s: &mut Source, at: u32) -> Option<Self> {
        let count = s.u16(at)?;
        if count == 0 {
            return Some(Self { count, size: 1, at, data: at, end: at + 2 });
        }
        let size = s.u8(at + 2).filter(|n| (1..=4).contains(n))?;
        // They are counted from 1.
        let data = at + 3 + (count + 1) * size - 1;
        let end = data.checked_add(s.number(at + 3 + count * size, size)?)?;
        Some(Self { count, size, at: at + 3, data, end })
    }
    fn get(&self, s: &mut Source, i: u32) -> Option<Vec<u8>> {
        let mut at = |i| s.number(self.at + i * self.size, self.size);
        let (from, to) = if i < self.count { (at(i)?, at(i + 1)?) } else { return None };
        s.bytes(self.data.checked_add(from)?, to.checked_sub(from)?.min(1 << 16))
    }
}

/// The entry of a list of settings: the numbers before the sign for it.
fn setting(d: &[u8], sign: u32) -> Option<Vec<i32>> {
    let (mut v, mut i) = (Vec::new(), 0);
    while let Some(b) = d.get(i) {
        let at = |k: usize| d.get(i + k).map(|b| *b as i32);
        i += match *b {
            b @ 0..=21 => {
                let (this, n) = if b == 12 { (12 << 8 | at(1)? as u32, 2) } else { (b as u32, 1) };
                if this == sign {
                    return Some(v);
                }
                v.clear();
                n
            }
            28 => {
                v.push((at(1)? << 8 | at(2)?) as i16 as i32);
                3
            }
            29 => {
                v.push(at(1)? << 24 | at(2)? << 16 | at(3)? << 8 | at(4)?);
                5
            }
            // One with a point ends with half a byte of ones. None of those is of interest.
            30 => {
                v.push(0);
                2 + d[i + 1..].iter().position(|b| b & 15 == 15 || b >> 4 == 15)?
            }
            b @ 32..=246 => {
                v.push(b as i32 - 139);
                1
            }
            b @ 247..=250 => {
                v.push((b as i32 - 247) * 256 + at(1)? + 108);
                2
            }
            b @ 251..=254 => {
                v.push(-(b as i32 - 251) * 256 - at(1)? - 108);
                2
            }
            _ => return None,
        };
    }
    None
}

/// What the glyphs of one script have in common: parts of outlines, and how wide they are if they do not say, or say only how
/// much it differs from the second number.
#[derive(Clone, Copy)]
struct Script {
    parts: Option<Index>,
    usual: f32,
    from: f32,
}
struct Outlines {
    cff: u32,
    glyphs: Index,
    /// Parts that all glyphs have in common.
    shared: Index,
    /// The scripts, and those that have been needed.
    all: Index,
    known: Vec<(u32, Script)>,
    /// Which script a glyph belongs to.
    scripts: u32,
}
impl Outlines {
    fn open(s: &mut Source) -> Option<Self> {
        let cff = s.table(b"CFF ")?;
        let head = s.u8(cff + 2)?;
        let names = Index::open(s, cff + head)?;
        let tops = Index::open(s, names.end)?;
        let strings = Index::open(s, tops.end)?;
        let shared = Index::open(s, strings.end)?;
        let top = tops.get(s, 0)?;
        let place = |sign| cff.checked_add(u32::try_from(*setting(&top, sign)?.last()?).ok()?);
        let glyphs = Index::open(s, place(17)?)?;
        let all = Index::open(s, place(12 << 8 | 36)?)?;
        Some(Self { cff, glyphs, shared, all, known: Vec::new(), scripts: place(12 << 8 | 37)? })
    }
    fn script(&mut self, s: &mut Source, glyph: u32) -> Option<Script> {
        let at = self.scripts;
        let i = match s.u8(at)? {
            0 => s.u8(at + 1 + glyph)?,
            3 => {
                let n = s.u16(at + 1)?;
                // The last one that does not begin behind it.
                let i = first(n, |i| Some(s.u16(at + 3 + i * 3)? <= glyph))?.checked_sub(1)?;
                s.u8(at + 3 + i * 3 + 2)?
            }
            _ => return None,
        };
        if let Some(k) = self.known.iter().find(|k| k.0 == i) {
            return Some(k.1);
        }
        let place = setting(&self.all.get(s, i)?, 18)?;
        let (n, at) = (u32::try_from(*place.first()?).ok()?, self.cff.checked_add(u32::try_from(*place.get(1)?).ok()?)?);
        let d = s.bytes(at, n)?;
        let number = |sign| setting(&d, sign).and_then(|v| v.last().map(|v| *v as f32)).unwrap_or(0.0);
        let parts = setting(&d, 19).and_then(|v| Index::open(s, at.checked_add(u32::try_from(*v.last()?).ok()?)?));
        let new = Script { parts, usual: number(20), from: number(21) };
        self.known.push((i, new));
        Some(new)
    }
    fn draw(&mut self, s: &mut Source, glyph: u32, sizes: &[f32]) -> Option<Vec<Picture>> {
        let script = self.script(s, glyph)?;
        let code = self.glyphs.get(s, glyph)?;
        let mut p = Pen::default();
        p.run(s, &code, (&self.shared, script.parts.as_ref()), 0)?;
        p.close();
        let wide = p.wide.flatten().map_or(script.usual, |w| script.from + w);
        sizes.iter().map(|em| fill(&p.lines, wide.clamp(0.0, 2000.0), *em).map(|p| bolder(p, *em))).collect()
    }
}

type Line = [(f32, f32); 2];

/// Follows the description of a glyph (Type 2 charstrings) and collects its outline, in thousandths of the square.
#[derive(Default)]
struct Pen {
    at: (f32, f32),
    from: (f32, f32),
    lines: Vec<Line>,
    stack: Vec<f32>,
    /// The first sign may have a number too many before it: how wide the glyph is. `None` until that sign has come.
    wide: Option<Option<f32>>,
    hints: usize,
    steps: u32,
}
impl Pen {
    /// Parts within parts, steps and lines: nothing sensible needs as many.
    const DEEP: u32 = 10;
    const STEPS: u32 = 20_000;
    const LINES: usize = 6_000;
    /// Pieces of a curve. The letters are small.
    const PIECES: u32 = 5;

    fn line(&mut self, dx: f32, dy: f32) {
        let to = (self.at.0 + dx, self.at.1 + dy);
        self.lines.push([self.at, to]);
        self.at = to;
    }
    fn close(&mut self) {
        if self.at != self.from {
            self.lines.push([self.at, self.from]);
        }
    }
    fn go(&mut self, dx: f32, dy: f32) {
        self.close();
        self.at = (self.at.0 + dx, self.at.1 + dy);
        self.from = self.at;
    }
    /// A curve: each point from the one before.
    fn curve(&mut self, d: [f32; 6]) {
        let a = self.at;
        let b = (a.0 + d[0], a.1 + d[1]);
        let c = (b.0 + d[2], b.1 + d[3]);
        let e = (c.0 + d[4], c.1 + d[5]);
        for i in 1..=Self::PIECES {
            let t = i as f32 / Self::PIECES as f32;
            let u = 1.0 - t;
            let mix = |a: f32, b: f32, c: f32, e: f32| u * u * u * a + 3.0 * u * u * t * b + 3.0 * u * t * t * c + t * t * t * e;
            let to = if i == Self::PIECES { e } else { (mix(a.0, b.0, c.0, e.0), mix(a.1, b.1, c.1, e.1)) };
            self.lines.push([self.at, to]);
            self.at = to;
        }
    }
    /// Curves that begin level or upright in turn. The last one may end anywhere.
    fn turns(&mut self, v: &[f32], mut level: bool) {
        let n = v.len() / 4;
        for (i, d) in v.as_chunks::<4>().0.iter().enumerate() {
            let last = if i + 1 == n && v.len() % 4 == 1 { v[v.len() - 1] } else { 0.0 };
            self.curve(if level { [d[0], 0.0, d[1], d[2], last, d[3]] } else { [0.0, d[0], d[1], d[2], d[3], last] });
            level = !level;
        }
    }

    /// `true` once the glyph has ended.
    fn run(&mut self, s: &mut Source, code: &[u8], parts: (&Index, Option<&Index>), deep: u32) -> Option<bool> {
        let mut i = 0;
        while let Some(&b) = code.get(i) {
            self.steps += 1;
            if self.steps > Self::STEPS || self.lines.len() > Self::LINES || self.stack.len() > 192 {
                return None;
            }
            let at = |k: usize| code.get(i + k).map(|b| *b as i32);
            // First the numbers.
            let number = match b {
                28 => Some(((at(1)? << 8 | at(2)?) as i16 as f32, 3)),
                32..=246 => Some((b as f32 - 139.0, 1)),
                247..=250 => Some(((b as i32 - 247) as f32 * 256.0 + at(1)? as f32 + 108.0, 2)),
                251..=254 => Some((-(b as i32 - 251) as f32 * 256.0 - at(1)? as f32 - 108.0, 2)),
                255 => Some(((at(1)? << 24 | at(2)? << 16 | at(3)? << 8 | at(4)?) as f32 / 65536.0, 5)),
                _ => None,
            };
            if let Some((v, n)) = number {
                self.stack.push(v);
                i += n;
                continue;
            }
            i += 1;
            if let 10 | 29 = b {
                let list = if b == 10 { parts.1? } else { parts.0 };
                let bias = match list.count {
                    ..=1239 => 107,
                    1240..=33_899 => 1131,
                    _ => 32_768,
                };
                let n = u32::try_from(self.stack.pop()? as i32 + bias).ok()?;
                if deep >= Self::DEEP {
                    return None;
                }
                let part = list.get(s, n)?;
                if self.run(s, &part, parts, deep + 1)? {
                    return Some(true);
                }
                continue;
            }
            if b == 11 {
                return Some(false);
            }
            let mut v = core::mem::take(&mut self.stack);
            if self.wide.is_none() {
                let more = match b {
                    1 | 3 | 18 | 23 | 19 | 20 => v.len() % 2 == 1,
                    21 => v.len() > 2,
                    22 | 4 => v.len() > 1,
                    14 => v.len() == 1 || v.len() == 5,
                    _ => false,
                };
                self.wide = Some(more.then(|| v.remove(0)));
            }
            match b {
                // Where stems are: hints for coarse screens. Only their number matters.
                1 | 3 | 18 | 23 => self.hints += v.len() / 2,
                19 | 20 => {
                    self.hints += v.len() / 2;
                    i += self.hints.div_ceil(8);
                }
                21 => {
                    let [.., x, y] = v[..] else { return None };
                    self.go(x, y);
                }
                22 => self.go(*v.last()?, 0.0),
                4 => self.go(0.0, *v.last()?),
                5 => v.as_chunks::<2>().0.iter().for_each(|d| self.line(d[0], d[1])),
                6 | 7 => v.iter().enumerate().for_each(|(i, d)| if (i % 2 == 0) == (b == 6) { self.line(*d, 0.0) } else { self.line(0.0, *d) }),
                8 | 24 => {
                    let (curves, rest) = v.as_chunks::<6>();
                    curves.iter().for_each(|d| self.curve(*d));
                    if let (24, [x, y]) = (b, rest) {
                        self.line(*x, *y);
                    }
                }
                25 => {
                    let (lines, c) = v.split_at(v.len().checked_sub(6)?);
                    lines.as_chunks::<2>().0.iter().for_each(|d| self.line(d[0], d[1]));
                    self.curve([c[0], c[1], c[2], c[3], c[4], c[5]]);
                }
                26 | 27 => {
                    let odd = v.len() % 4;
                    let mut aside = if odd == 1 { v[0] } else { 0.0 };
                    for d in v[odd.min(1)..].as_chunks::<4>().0 {
                        self.curve(if b == 26 { [aside, d[0], d[1], d[2], 0.0, d[3]] } else { [d[0], aside, d[1], d[2], d[3], 0.0] });
                        aside = 0.0;
                    }
                }
                30 | 31 => self.turns(&v, b == 31),
                14 => return Some(true),
                12 => {
                    i += 1;
                    match (code.get(i - 1)?, &v[..]) {
                        (34, [a, b, c, d, e, f, g]) => {
                            self.curve([*a, 0.0, *b, *c, *d, 0.0]);
                            self.curve([*e, 0.0, *f, -*c, *g, 0.0]);
                        }
                        (35, [a, b, c, d, e, f, g, h, i, j, k, l, _]) => {
                            self.curve([*a, *b, *c, *d, *e, *f]);
                            self.curve([*g, *h, *i, *j, *k, *l]);
                        }
                        (36, [a, b, c, d, e, f, g, h, i]) => {
                            self.curve([*a, *b, *c, *d, *e, 0.0]);
                            self.curve([*f, 0.0, *g, *h, *i, -(b + d + h)]);
                        }
                        (37, [a, b, c, d, e, f, g, h, i, j, k]) => {
                            let (x, y) = (a + c + e + g + i, b + d + f + h + j);
                            self.curve([*a, *b, *c, *d, *e, *f]);
                            self.curve(if x.abs() > y.abs() { [*g, *h, *i, *j, *k, -y] } else { [*g, *h, *i, *j, -x, *k] });
                        }
                        // Sums and the like: no font of today has them.
                        _ => return None,
                    }
                }
                _ => return None,
            }
        }
        Some(false)
    }
}

/// Fills an outline: how much of each pixel lies inside. Every line says for its row how much is to the right of it, and
/// adding that up from the left gives the rest.
fn fill(lines: &[Line], advance: f32, em: f32) -> Option<Picture> {
    let k = em / 1000.0;
    let (mut lo, mut hi) = ((f32::MAX, f32::MAX), (f32::MIN, f32::MIN));
    for p in lines.iter().flatten() {
        lo = (lo.0.min(p.0 * k), lo.1.min(p.1 * k));
        hi = (hi.0.max(p.0 * k), hi.1.max(p.1 * k));
    }
    let advance = libm::roundf(advance * k).clamp(0.0, 60.0) as u8;
    if lines.is_empty() {
        return Some(Picture { advance, ..Picture::default() });
    }
    let within = |v: f32| v.abs() < LARGEST as f32;
    if ![lo.0, lo.1, hi.0, hi.1].into_iter().all(within) {
        return None;
    }
    let (left, up) = (libm::floorf(lo.0) as i32, libm::ceilf(hi.1) as i32);
    let (w, h) = (libm::ceilf(hi.0) as i32 - left, up - libm::floorf(lo.1) as i32);
    if w > LARGEST || h > LARGEST {
        return None;
    }
    // Two more in each row, for what lies at its very end.
    let row = w as usize + 2;
    let mut sum = vec![0.0f32; row * h as usize];
    for [a, b] in lines {
        let place = |p: &(f32, f32)| (p.0 * k - left as f32, up as f32 - p.1 * k);
        edge(&mut sum, row, h as usize, place(a), place(b));
    }
    let mut ink = Vec::with_capacity((w * h) as usize);
    for r in sum.chunks_exact(row) {
        let mut v = 0.0;
        ink.extend(r[..w as usize].iter().map(|d| {
            v += d;
            (v.abs().min(1.0) * 255.0 + 0.5) as u8
        }));
    }
    Some(Picture { w: w as u8, h: h as u8, left: left as i8, up: up as i8, advance, ink, colours: Vec::new() })
}
/// A little more on the right and below, an eighth of a pixel for a text: the file has thinner strokes than the letters of the
/// program beside them.
fn bolder(p: Picture, em: f32) -> Picture {
    let (w, h) = (p.w as usize, p.h as usize);
    if p.ink.is_empty() {
        return p;
    }
    let at = |x: Option<usize>, y: Option<usize>| match (x, y) {
        (Some(x), Some(y)) if x < w && y < h => p.ink[y * w + x] as u32,
        _ => 0,
    };
    let share = em as u32;
    let ink = (0..(w + 1) * (h + 1)).map(|i| {
        let (x, y) = (i % (w + 1), i / (w + 1));
        let more = at(x.checked_sub(1), Some(y)) + at(Some(x), y.checked_sub(1));
        (at(Some(x), Some(y)) + more * share / 136).min(255) as u8
    });
    Picture { ink: ink.collect(), w: p.w + 1, h: p.h + 1, ..p }
}
fn edge(sum: &mut [f32], row: usize, h: usize, a: (f32, f32), b: (f32, f32)) {
    if a.1 == b.1 {
        return;
    }
    let (dir, a, b) = if a.1 < b.1 { (1.0, a, b) } else { (-1.0, b, a) };
    let slope = (b.0 - a.0) / (b.1 - a.1);
    let mut x = a.0;
    for y in a.1 as usize..(libm::ceilf(b.1) as usize).min(h) {
        let tall = (y as f32 + 1.0).min(b.1) - (y as f32).max(a.1);
        let next = x + slope * tall;
        let d = tall * dir;
        let (x0, x1) = if x < next { (x, next) } else { (next, x) };
        let (from, to) = (x0 as usize, (libm::ceilf(x1) as usize).max(x0 as usize + 1));
        x = next;
        let Some(r) = sum.get_mut(y * row..(y + 1) * row).and_then(|r| r.get_mut(from..=to)) else { continue };
        if to == from + 1 {
            let mid = (x0 + x1) / 2.0 - from as f32;
            r[0] += d * (1.0 - mid);
            r[1] += d * mid;
            continue;
        }
        // It crosses several pixels: what is to the right of it grows from one to the next.
        let covered = |at: f32| {
            let t = (at - x0).max(0.0).min(x1 - x0);
            t * t / (2.0 * (x1 - x0)) + (at - x1).max(0.0)
        };
        let mut before = 0.0;
        let mut told = 0.0;
        for (i, v) in r.iter_mut().enumerate() {
            let now = covered((from + i + 1) as f32);
            let share = now - before;
            *v += d * (share - told);
            (before, told) = (now, share);
        }
    }
}

// ---- pictures ----

struct Pictures {
    /// Where the pictures are, and the lists of where each one is: the first and last glyph, and the list.
    data: u32,
    lists: Vec<(u32, u32, u32)>,
}
impl Pictures {
    fn open(s: &mut Source) -> Option<Self> {
        let (data, list) = (s.table(b"CBDT")?, s.table(b"CBLC")?);
        // The first size is the only one.
        let (at, n) = (list.checked_add(s.u32(list + 8)?)?, s.u32(list + 16)?.min(256));
        let one = |i| Some((s.u16(at + i * 8)?, s.u16(at + i * 8 + 2)?, at.checked_add(s.u32(at + i * 8 + 4)?)?));
        Some(Self { data, lists: (0..n).map(one).collect::<Option<_>>()? })
    }
    fn draw(&self, s: &mut Source, glyph: u32) -> Option<Picture> {
        let (from, _, list) = *self.lists.iter().find(|l| (l.0..=l.1).contains(&glyph))?;
        (s.u16(list)? == 1).then_some(())?;
        let kind = s.u16(list + 2)?;
        let start = self.data.checked_add(s.u32(list + 4)?)?;
        let at = start.checked_add(s.u32(list + 8 + (glyph - from) * 4)?)?;
        // Before the picture is how large it is, in short or at length.
        let head = match kind {
            17 => 5,
            18 => 8,
            _ => return None,
        };
        let size = at.checked_add(head)?;
        let n = s.u32(size)?;
        let png = s.bytes(size.checked_add(4)?, n)?;
        let (w, h, px) = png_pixels(&png)?;
        smaller(w, h, &px)
    }
}

/// A PNG file as red, green, blue and how much it covers. Without the kind that comes in several passes.
fn png_pixels(d: &[u8]) -> Option<(usize, usize, Vec<[u8; 4]>)> {
    let mut rest = d.strip_prefix(b"\x89PNG\r\n\x1a\n")?;
    let (mut head, mut packed, mut palette, mut clear) = (None, Vec::new(), &[][..], &[][..]);
    while let Some((n, more)) = rest.split_first_chunk::<4>() {
        let n = u32::from_be_bytes(*n) as usize;
        let (kind, more) = more.split_first_chunk::<4>()?;
        let part = more.get(..n)?;
        match kind {
            b"IHDR" => head = Some(<[u8; 13]>::try_from(part).ok()?),
            b"PLTE" => palette = part,
            b"tRNS" => clear = part,
            b"IDAT" => packed.extend_from_slice(part),
            b"IEND" => break,
            _ => {}
        }
        rest = more.get(n + 4..)?;
    }
    let head = head?;
    let size = |i: usize| u32::from_be_bytes([head[i], head[i + 1], head[i + 2], head[i + 3]]) as usize;
    let (w, h, bits, kind) = (size(0), size(4), head[8] as usize, head[9]);
    if !(1..=256).contains(&w) || !(1..=256).contains(&h) || head[12] != 0 {
        return None;
    }
    let parts = match (kind, bits) {
        (0 | 3, 1 | 2 | 4 | 8) => 1,
        (2, 8) => 3,
        (4, 8) => 2,
        (6, 8) => 4,
        _ => return None,
    };
    let (row, apart) = ((w * parts * bits).div_ceil(8), (parts * bits).div_ceil(8));
    let mut raw = miniz_oxide::inflate::decompress_to_vec_zlib_with_limit(&packed, (row + 1) * h).ok()?;
    if raw.len() != (row + 1) * h {
        return None;
    }
    // Each byte is given as the difference to those beside or above it.
    let mut above = vec![0u8; row];
    for line in raw.chunks_exact_mut(row + 1) {
        let (how, line) = line.split_first_mut()?;
        for i in 0..row {
            let (a, b, c) = (if i >= apart { line[i - apart] } else { 0 }, above[i], if i >= apart { above[i - apart] } else { 0 });
            line[i] = line[i].wrapping_add(match how {
                0 => 0,
                1 => a,
                2 => b,
                3 => ((a as u32 + b as u32) / 2) as u8,
                4 => {
                    let p = a as i32 + b as i32 - c as i32;
                    let far = |v: u8| (p - v as i32).abs();
                    if far(a) <= far(b) && far(a) <= far(c) { a } else if far(b) <= far(c) { b } else { c }
                }
                _ => return None,
            });
        }
        above.copy_from_slice(line);
    }
    let mut out = Vec::with_capacity(w * h);
    for line in raw.chunks_exact(row + 1).map(|l| &l[1..]) {
        for x in 0..w {
            let v = &line[x * parts * bits / 8..];
            out.push(match kind {
                2 => [v[0], v[1], v[2], 255],
                4 => [v[0], v[0], v[0], v[1]],
                6 => [v[0], v[1], v[2], v[3]],
                _ => {
                    let most = (1usize << bits) - 1;
                    let i = v[0] as usize >> (8 - bits - x * bits % 8) & most;
                    if kind == 0 {
                        let grey = (i * 255 / most) as u8;
                        [grey, grey, grey, 255]
                    } else {
                        let c = palette.get(i * 3..i * 3 + 3)?;
                        [c[0], c[1], c[2], clear.get(i).copied().unwrap_or(255)]
                    }
                }
            });
        }
    }
    Some((w, h, out))
}

/// The same at the size of the letters.
fn smaller(w: usize, h: usize, px: &[[u8; 4]]) -> Option<Picture> {
    let most = w.max(h);
    let (nw, nh) = ((w * EMOJI / most).max(1), (h * EMOJI / most).max(1));
    let (mut ink, mut colours) = (Vec::with_capacity(nw * nh), Vec::with_capacity(nw * nh));
    let range = |i: usize, n: usize, all: usize| i * all / n..((i + 1) * all).div_ceil(n).min(all);
    for y in 0..nh {
        for x in 0..nw {
            let (mut sum, mut n) = ([0u32; 4], 0);
            for line in range(y, nh, h) {
                for p in px.get(line * w..(line + 1) * w)?.get(range(x, nw, w))? {
                    let a = p[3] as u32;
                    (0..3).for_each(|i| sum[i] += p[i] as u32 * a);
                    sum[3] += a;
                    n += 1;
                }
            }
            let a = sum[3].max(1);
            ink.push((sum[3] / n.max(1)) as u8);
            colours.push(rgb((sum[0] / a) << 16 | (sum[1] / a) << 8 | (sum[2] / a)));
        }
    }
    Some(Picture { w: nw as u8, h: nh as u8, left: 1, up: (EMOJI as f32 * 0.84) as i8, advance: EMOJI as u8 + 2, ink, colours })
}

/// Several signs in a row that have one picture together: a flag, a family, a hand of another colour.
struct Together {
    at: Vec<u32>,
}
impl Together {
    fn open(s: &mut Source) -> Option<Self> {
        let gsub = s.table(b"GSUB")?;
        let list = gsub + s.u16(gsub + 8)?;
        let mut at = Vec::new();
        for i in 0..s.u16(list)?.min(64) {
            let one = list + s.u16(list + 2 + i * 2)?;
            // Only the kind that makes one of several.
            if s.u16(one)? == 4 {
                for k in 0..s.u16(one + 4)?.min(16) {
                    at.push(one + s.u16(one + 6 + k * 2)?);
                }
            }
        }
        Some(Self { at })
    }
    fn find(&self, s: &mut Source, glyphs: &[u32]) -> Option<u32> {
        let (head, rest) = glyphs.split_first()?;
        self.at.iter().find_map(|t| {
            let list = t + s.u16(t + 2)?;
            let sets = covered(s, list, *head)?;
            (sets < s.u16(t + 4)?).then_some(())?;
            let set = t + s.u16(t + 6 + sets * 2)?;
            (0..s.u16(set)?.min(4096)).find_map(|i| {
                let one = set + s.u16(set + 2 + i * 2)?;
                (s.u16(one + 2)? as usize == glyphs.len()).then_some(())?;
                for (k, g) in (0..).zip(rest) {
                    (s.u16(one + 4 + k * 2)? == *g).then_some(())?;
                }
                s.u16(one)
            })
        })
    }
}
/// Which place a glyph has in a list of glyphs.
fn covered(s: &mut Source, at: u32, glyph: u32) -> Option<u32> {
    let n = s.u16(at + 2)?;
    if s.u16(at)? == 1 {
        let i = first(n, |i| Some(s.u16(at + 4 + i * 2)? < glyph))?;
        return (i < n && s.u16(at + 4 + i * 2)? == glyph).then_some(i);
    }
    let i = first(n, |i| Some(s.u16(at + 4 + i * 6 + 2)? < glyph))?;
    let (from, place) = (s.u16(at + 4 + i * 6)?, s.u16(at + 4 + i * 6 + 4)?);
    (i < n && from <= glyph).then(|| place + glyph - from)
}

/// A font file that is open.
pub struct FontFile {
    s: Source,
    letters: Letters12,
    kind: Kind,
}
enum Kind {
    Outlines(Outlines),
    Pictures(Pictures, Option<Together>),
}
impl FontFile {
    pub fn open(file: Box<dyn ReadAt>, len: u32) -> Option<Self> {
        let mut s = Source { file, len, blocks: Vec::new() };
        let letters = Letters12::open(&mut s)?;
        let kind = match Outlines::open(&mut s) {
            Some(o) => Kind::Outlines(o),
            None => Kind::Pictures(Pictures::open(&mut s)?, Together::open(&mut s)),
        };
        Some(Self { s, letters, kind })
    }
    /// The glyph for one sign: a letter, or several that belong together (see `signs`).
    fn glyph(&mut self, sign: &str) -> Option<u32> {
        let s = &mut self.s;
        // How something should be shown is no sign of its own.
        let mut all = Vec::new();
        let mut n = 0;
        for c in sign.chars().filter(|c| !matches!(c, '\u{fe0e}' | '\u{fe0f}')) {
            n += 1;
            if all.len() + 1 == n {
                all.extend(self.letters.glyph(s, c));
            }
        }
        match &self.kind {
            Kind::Outlines(_) => if n == 1 { all.first().copied() } else { None },
            Kind::Pictures(_, together) => {
                let whole = if n < 2 || all.len() != n { None } else { together.as_ref().and_then(|t| t.find(s, &all)) };
                // A family that is not known is at least somebody.
                whole.or(all.first().copied())
            }
        }
    }
    /// Draws all that it has of these signs, and says for which one each is. They are looked up first and then drawn as they
    /// lie in the file: going back and forth in it costs far more than the drawing.
    pub(crate) fn draw_sizes(&mut self, signs: &[&str], sizes: &[f32], mut done: impl FnMut(usize, Vec<Picture>)) {
        let mut order: Vec<usize> = (0..signs.len()).collect();
        order.sort_by_key(|i| signs[*i].chars().next());
        let mut all: Vec<(u32, usize)> = order.into_iter().filter_map(|i| Some((self.glyph(signs[i])?, i))).collect();
        all.sort_unstable();
        let s = &mut self.s;
        let mut one = |g| match &mut self.kind {
            Kind::Outlines(o) => o.draw(s, g, sizes),
            // They have one size.
            Kind::Pictures(p, _) => Some(vec![p.draw(s, g)?]),
        };
        all.into_iter().for_each(|(g, i)| if let Some(p) = one(g) { done(i, p) });
    }
    /// At the size of a text.
    pub fn draw_all(&mut self, signs: &[&str]) -> Vec<(usize, Picture)> {
        let mut all = Vec::new();
        self.draw_sizes(signs, &[EM], |i, p| all.extend(p.into_iter().map(|p| (i, p))));
        all
    }
    pub fn draw(&mut self, sign: &str) -> Option<Picture> {
        self.draw_all(&[sign]).pop().map(|p| p.1)
    }
}

/// Which of the two files is more likely to have a sign: emoji have places of their own, or ask to be shown as one.
pub fn is_emoji(sign: &str) -> bool {
    sign.chars().any(|c| matches!(c as u32, 0xfe0f | 0x20e3 | 0x1f000..=0x1ffff))
}

// ---- text ----

/// A text, sign by sign. What belongs together stays together: a flag of two letters, a hand and its colour, a family.
pub fn signs(s: &str) -> impl Iterator<Item = &str> {
    let mut rest = s;
    core::iter::from_fn(move || {
        let mut chars = rest.char_indices().peekable();
        let (_, head) = chars.next()?;
        let flag = |c: char| ('\u{1f1e6}'..='\u{1f1ff}').contains(&c);
        if flag(head) && chars.peek().is_some_and(|c| flag(c.1)) {
            chars.next();
        }
        while let Some(&(_, c)) = chars.peek() {
            match c {
                JOINER => {
                    chars.next();
                    chars.next();
                }
                '\u{fe0e}' | '\u{fe0f}' | '\u{20e3}' | '\u{1f3fb}'..='\u{1f3ff}' | '\u{e0020}'..='\u{e007f}' => drop(chars.next()),
                _ => break,
            }
        }
        let end = chars.peek().map_or(rest.len(), |c| c.0);
        let (one, more) = rest.split_at(end);
        rest = more;
        Some(one)
    })
}

/// The letters that have been drawn, by their signs.
#[derive(Default)]
pub struct Letters {
    /// `None` for one that neither of the files has.
    have: Vec<(String, Option<Picture>)>,
    /// When the last ones were asked for that are not here yet.
    asked: Option<u32>,
}
impl Letters {
    /// More than any two messages need.
    const KEPT: usize = 600;
    /// The storage chip has something else to do. Then it goes on without them.
    const PATIENCE_MS: u32 = 1500;

    fn get(&self, sign: &str) -> Option<&Picture> {
        self.have.iter().find(|h| h.0 == sign)?.1.as_ref()
    }
    pub(crate) fn known(&self, sign: &str) -> bool {
        self.have.iter().any(|h| h.0 == sign)
    }
    pub fn add(&mut self, new: Drawn) {
        self.asked = None;
        for n in new.0 {
            if !self.known(&n.0) {
                self.have.push(n);
            }
        }
        self.have.drain(..self.have.len().saturating_sub(Self::KEPT));
    }
    /// The files have come or gone.
    pub fn forget(&mut self) {
        *self = Self::default();
    }
    pub fn wait(&mut self, now: u32) {
        self.asked = Some(now);
    }
    pub fn awaited(&self, now: u32) -> bool {
        self.asked.is_some_and(|t| passed(now, t) < Self::PATIENCE_MS)
    }
}

/// Signs to be drawn, and what came of them. They are parts of what somebody has written, so they cannot be printed.
#[derive(Clone, PartialEq)]
pub struct Signs(pub Vec<String>);
#[derive(Clone, PartialEq, Default)]
pub struct Drawn(pub Vec<(String, Option<Picture>)>);
impl core::fmt::Debug for Signs {
    fn fmt(&self, f: &mut core::fmt::Formatter) -> core::fmt::Result {
        write!(f, "({} signs)", self.0.len())
    }
}
impl core::fmt::Debug for Drawn {
    fn fmt(&self, f: &mut core::fmt::Formatter) -> core::fmt::Result {
        write!(f, "({} letters)", self.0.len())
    }
}

/// A font of the program together with the letters that have been drawn.
#[derive(Clone, Copy)]
pub struct Mixed<'a> {
    pub font: &'a Font,
    pub more: &'a Letters,
}
enum Piece<'t, 'a> {
    /// A stretch that the font has.
    Own(&'t str),
    Drawn(&'a Picture),
}
/// They do not stand at the beginning of a line.
const NOT_FIRST: &str = "、。，．・：；？！ー”’）〕］｝〉》」』】〙〗…‥%‰℃々〻ぁぃぅぇぉっゃゅょゎァィゥェォッャュョヮ";
/// And these not at the end of one.
const NOT_LAST: &str = "“‘（〔［｛〈《「『【〖〘";

impl<'a> Mixed<'a> {
    fn own(&self, sign: &str) -> bool {
        let mut c = sign.chars();
        c.next().is_some_and(|c| self.font.has(c)) && c.next().is_none()
    }
    /// A letter of a word, and not a word by itself.
    fn spells(&self, sign: &str) -> bool {
        self.own(sign) && !sign.starts_with(is_sign)
    }
    /// Whether this sign can be shown.
    pub fn has(&self, sign: &str) -> bool {
        self.own(sign) || self.more.get(sign).is_some()
    }
    /// Those that could be drawn, if there is a file with them, and have not been asked for.
    pub fn missing(&self, s: &str) -> Vec<String> {
        let mut v: Vec<String> = Vec::new();
        for g in signs(s).filter(|g| !self.own(g) && !self.more.known(g) && !g.trim().is_empty()) {
            if !v.iter().any(|h| h == g) {
                v.push(g.into());
            }
        }
        v
    }
    fn pieces<'t>(&self, s: &'t str, mut f: impl FnMut(Piece<'t, 'a>)) {
        let (mut from, mut at) = (0, 0);
        for g in signs(s) {
            let end = at + g.len();
            if !self.own(g) {
                if from < at {
                    f(Piece::Own(&s[from..at]));
                }
                if let Some(p) = self.more.get(g) {
                    f(Piece::Drawn(p));
                }
                from = end;
            }
            at = end;
        }
        if from < at {
            f(Piece::Own(&s[from..at]));
        }
    }
    pub fn width(&self, s: &str) -> i32 {
        let mut w = 0;
        self.pieces(s, |p| w += match p {
            Piece::Own(t) => self.font.width(t),
            Piece::Drawn(p) => p.advance as i32,
        });
        w
    }
    /// Draws with the top left of the line box at `x, y`.
    pub fn draw(&self, c: &mut Canvas, x: i32, y: i32, s: &str, ink: Color) {
        let mut at = x;
        self.pieces(s, |p| at += match p {
            Piece::Own(t) => self.font.draw(c, at, y, t, ink),
            Piece::Drawn(p) => {
                p.draw(c, at, y + self.font.ascent, ink);
                p.advance as i32
            }
        });
    }
    /// `s`, shortened with an ellipsis if it is wider than `max`.
    pub fn fit(&self, s: &str, max: i32) -> String {
        if self.width(s) <= max {
            return s.into();
        }
        let room = max - self.font.width("…");
        let (mut end, mut used) = (0, 0);
        for g in signs(s) {
            used += self.width(g);
            if used > room {
                break;
            }
            end += g.len();
        }
        String::from(s[..end].trim_end()) + "…"
    }
    /// Whether the font has all of it.
    pub fn plain(&self, s: &str) -> bool {
        signs(s).all(|g| self.own(g))
    }
    /// Where the last piece of a line begins that something has to stay with: a letter or a whole word, and marks behind it.
    fn tail(&self, l: &str) -> usize {
        let all: Vec<&str> = signs(l).collect();
        let mut i = all.iter().rposition(|g| !NOT_FIRST.contains(*g)).unwrap_or(0);
        while i > 0 && all[i - 1] != " " && (self.spells(all[i]) && self.spells(all[i - 1]) || NOT_LAST.contains(all[i - 1])) {
            i -= 1;
        }
        all[..i].iter().map(|g| g.len()).sum()
    }
    /// In lines of this width. Between two Chinese signs and the like it can be broken anywhere, else at a gap.
    pub fn wrap(&self, s: &str, w: i32) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        let mut put = |word: &str, gap: bool| {
            let Some(l) = out.last_mut() else { return out.push(word.into()) };
            let joined = [l.as_str(), if gap { " " } else { "" }, word].concat();
            if self.width(&joined) <= w {
                *l = joined;
                return;
            }
            // What must not stand at the beginning of a line takes along what is before it.
            let at = if !gap && word.chars().all(|c| NOT_FIRST.contains(c)) { self.tail(l) } else { 0 };
            let before = if at > 0 { l.split_off(at) } else { String::new() };
            l.truncate(l.trim_end().len());
            out.push(before + word);
        };
        for (i, part) in s.split(' ').enumerate() {
            // A stretch of Latin letters is one word; every other sign is one by itself, with the bracket before it.
            let (mut word, mut gap) = (String::new(), i > 0);
            for g in signs(part) {
                let (spells, opens) = (self.spells(g), NOT_LAST.contains(g));
                if !spells && !word.is_empty() && !word.ends_with(|c| NOT_LAST.contains(c)) {
                    put(&core::mem::take(&mut word), core::mem::take(&mut gap));
                }
                word.push_str(g);
                if !spells && !opens {
                    put(&core::mem::take(&mut word), core::mem::take(&mut gap));
                }
            }
            if !word.is_empty() || part.is_empty() {
                put(&word, gap);
            }
        }
        out
    }
    /// The same in no more than `most` lines: the last one takes what is left, as far as there is room, and ends with dots.
    pub fn wrap_most(&self, s: &str, w: i32, most: usize) -> Vec<String> {
        let mut v = self.wrap(s, w);
        if v.len() > most.max(1) {
            // As it was: a gap between words, none between letters.
            let from = v[..most.max(1) - 1].iter().fold(0, |at, l| at + s[at..].find(l.as_str()).unwrap_or(0) + l.len());
            v.truncate(most.max(1) - 1);
            v.push(s[from..].trim_start().into());
        }
        v.iter_mut().for_each(|l| *l = self.fit(l, w));
        v
    }
}
impl Picture {
    /// With its left end at `x` and standing on the line `base`.
    fn draw(&self, c: &mut Canvas, x: i32, base: i32, ink: Color) {
        let (x, y, w) = (x + self.left as i32, base - self.up as i32, self.w as usize);
        let ink = spread(ink);
        for (i, row) in self.ink.chunks_exact(w.max(1)).enumerate() {
            let line = c.row(y + i as i32, x, x + w as i32);
            for (k, p) in ((-x).max(0) as usize..).zip(line) {
                let Some(v) = row.get(k).filter(|v| **v > 0) else { continue };
                let colour = self.colours.get(i * w + k).map_or(ink, |c| spread(*c));
                *p = mix_spread(*p, colour, (*v as u32 * 32 + 127) / 255);
            }
        }
    }
}

/// Two tiny fonts, made up for the tests and the simulator: one with outlines, one with pictures.
pub mod sample {
    use alloc::{vec, vec::Vec};

    fn be16(v: impl IntoIterator<Item = u16>) -> Vec<u8> {
        v.into_iter().flat_map(u16::to_be_bytes).collect()
    }
    fn be32(v: impl IntoIterator<Item = u32>) -> Vec<u8> {
        v.into_iter().flat_map(u32::to_be_bytes).collect()
    }
    fn file(tables: &[(&[u8; 4], Vec<u8>)]) -> Vec<u8> {
        let mut o = [be32([0x10000]), be16([tables.len() as u16, 0, 0, 0])].concat();
        let mut at = 12 + 16 * tables.len() as u32;
        for (tag, d) in tables {
            o.extend_from_slice(*tag);
            o.extend(be32([0, at, d.len() as u32]));
            at += (d.len() as u32).next_multiple_of(4);
        }
        for (_, d) in tables {
            o.extend_from_slice(d);
            o.resize(o.len().next_multiple_of(4), 0);
        }
        o
    }
    /// Each letter with its glyph, in order.
    fn cmap(all: &[(char, u32)]) -> Vec<u8> {
        let runs = all.iter().flat_map(|(c, g)| [*c as u32, *c as u32, *g]);
        [be16([0, 1, 3, 10]), be32([12]), be16([12, 0]), be32([16 + 12 * all.len() as u32, 0, all.len() as u32]), be32(runs)].concat()
    }

    fn index(all: &[Vec<u8>]) -> Vec<u8> {
        if all.is_empty() {
            return vec![0, 0];
        }
        let mut o = [be16([all.len() as u16]), vec![2]].concat();
        let mut at = 1;
        o.extend(be16([at]));
        for d in all {
            at += d.len() as u16;
            o.extend(be16([at]));
        }
        o.extend(all.concat());
        o
    }
    /// Numbers and the sign behind them, as the description of a glyph has them.
    fn code(parts: &[(&[i32], &[u8])]) -> Vec<u8> {
        let mut o = Vec::new();
        for (numbers, sign) in parts {
            for n in *numbers {
                match n {
                    -107..=107 => o.push((n + 139) as u8),
                    108..=1131 => o.extend([(247 + (n - 108) / 256) as u8, ((n - 108) % 256) as u8]),
                    _ => o.extend([28, (n >> 8) as u8, *n as u8]),
                }
            }
            o.extend_from_slice(sign);
        }
        o
    }
    fn outlines() -> Vec<u8> {
        const RETURN: &[u8] = &[11];
        // A bar; a square with a hole, whose parts are elsewhere; and a disc.
        let bar = code(&[(&[100, 350], &[21]), (&[800, 100, -800], &[6]), (&[], &[14])]);
        let own = index(&[code(&[(&[800, 800, -800], &[6]), (&[], RETURN)])]);
        let shared = index(&[code(&[(&[100, -700], &[21]), (&[600, 600, -600], &[7]), (&[], RETURN)])]);
        let square = code(&[(&[400, 0, 10, 20, 10], &[18]), (&[0, 10], &[19, 0xc0]), (&[100, 0], &[21]), (&[-107], &[10]), (&[-107], &[29]), (&[], &[14])]);
        // Each quarter begins upright or level: the first two said in short, the others at length.
        let (a, b) = (221, 400 - 221);
        let disc = code(&[(&[900, 400], &[21]), (&[a, -b, b, -a, -a, -b, -b, -a], &[30]), (&[0, -a, b, -b, a, 0, a, 0, b, b, 0, a], &[8]), (&[], &[14])]);
        let glyphs = index(&[code(&[(&[], &[14])]), bar, square, disc]);
        let offset = |v: usize, sign: &[u8]| [&[29][..], &be32([v as u32]), sign].concat();
        // The list at the top has the same length whatever is in it.
        let top = |a, b, c| index(&[[offset(a, &[17]), offset(b, &[12, 37]), offset(c, &[12, 36])].concat()]);
        let head = [vec![1, 0, 4, 2], index(&[vec![b'T']])].concat();
        let begin = head.len() + top(0, 0, 0).len() + 2 + shared.len();
        let scripts = begin + glyphs.len();
        let select = [vec![3], be16([1, 0]), vec![0], be16([4])].concat();
        let parts = scripts + select.len();
        // All are 1000 wide if they do not say otherwise, and what they say is added to 600.
        let common = [offset(1000, &[20]), offset(600, &[21]), offset(18, &[19])].concat();
        let private = |at: usize| index(&[[offset(common.len(), &[]), offset(at, &[18])].concat()]);
        let at = parts + private(0).len();
        [head, top(begin, scripts, parts), vec![0, 0], shared, glyphs, select, private(at), common.clone(), own].concat()
    }

    pub(super) fn png(kind: u8, bits: u8, w: usize, rows: &[Vec<u8>], extra: &[(&[u8; 4], Vec<u8>)]) -> Vec<u8> {
        let mut o = b"\x89PNG\r\n\x1a\n".to_vec();
        let raw: Vec<u8> = rows.iter().flat_map(|r| [&[0], &r[..]].concat()).collect();
        let head = [be32([w as u32, rows.len() as u32]), vec![bits, kind, 0, 0, 0]].concat();
        let all = [&[(b"IHDR", head)][..], extra, &[(b"IDAT", miniz_oxide::deflate::compress_to_vec_zlib(&raw, 6)), (b"IEND", vec![])]].concat();
        for (name, d) in all {
            o.extend([&be32([d.len() as u32])[..], name, &d, &[0; 4]].concat());
        }
        o
    }
    fn pictures() -> Vec<u8> {
        // Red on the left and nothing on the right; and two colours of a list, one of them half clear.
        let half: Vec<Vec<u8>> = (0..8).map(|_| [[255, 0, 0, 255].repeat(4), [0; 4].repeat(4)].concat()).collect();
        let list: Vec<Vec<u8>> = (0..8).map(|_| vec![0b0000_0101, 0b0101_0000]).collect();
        let all = [png(6, 8, 8, &half, &[]), png(3, 2, 8, &list, &[(b"PLTE", vec![0, 0, 255, 0, 255, 0]), (b"tRNS", vec![255, 128])])];
        let mut data = be32([0x30000]);
        let mut at = vec![0];
        for p in &all {
            data.extend([&[8, 8, 0, 8, 8][..], &be32([p.len() as u32]), p].concat());
            at.push(data.len() as u32 - 4);
        }
        // One size, with one list of glyphs, which begins with 1.
        let size = [be32([56, 0, 1, 0]), vec![0; 24], be16([1, 2]), vec![109, 109, 32, 1]].concat();
        let list = [be16([1, 2]), be32([8]), be16([1, 17]), be32([4]), be32(at)].concat();
        let sizes = [be32([0x30000, 1]), size, list].concat();
        // A thumb and its colour are one picture.
        let one = [be16([1, 8, 1, 14]), be16([1, 1, 1]), be16([1, 4]), be16([2, 2, 3])].concat();
        let gsub = [be16([1, 0, 0, 0, 10]), be16([1, 4]), be16([4, 0, 1, 8]), one].concat();
        file(&[(b"CBDT", data), (b"CBLC", sizes), (b"GSUB", gsub), (b"cmap", cmap(&[('\u{1f3fd}', 3), ('\u{1f44d}', 1), ('\u{1f600}', 1)]))])
    }

    /// The one for letters has 一, 丶 (as a disc) and 口; the other one 😀 and 👍, also with a colour of its own.
    pub fn fonts() -> [Vec<u8>; 2] {
        [file(&[(b"CFF ", outlines()), (b"cmap", cmap(&[('一', 1), ('丶', 3), ('口', 2)]))]), pictures()]
    }
    /// One with every Chinese character of the screens, all of them as a square with a hole.
    pub fn chinese() -> Vec<u8> {
        let all: Vec<(char, u32)> = crate::lang::HANZI.chars().map(|c| (c, 2)).collect();
        file(&[(b"CFF ", outlines()), (b"cmap", cmap(&all))])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::font::Fonts;
    use alloc::sync::Arc;

    #[derive(Clone)]
    struct Mem(Arc<Vec<u8>>);
    impl ReadAt for Mem {
        fn read_at(&self, at: u32, buf: &mut [u8]) -> bool {
            self.0.get(at as usize..at as usize + buf.len()).map(|d| buf.copy_from_slice(d)).is_some()
        }
    }
    fn open(d: &[u8]) -> Option<FontFile> {
        FontFile::open(Box::new(Mem(Arc::new(d.to_vec()))), d.len() as u32)
    }
    /// How many pixels it covers.
    fn area(p: &Picture) -> f32 {
        p.ink.iter().map(|v| *v as f32).sum::<f32>() / 255.0
    }

    #[test]
    fn letters_are_drawn_from_their_outlines() {
        let mut f = open(&sample::fonts()[0]).unwrap();
        let square = EM * EM;
        for (sign, part, (left, up)) in [("一", 0.08, (1, 8)), ("口", 0.64 - 0.36, (1, 14)), ("丶", 0.5, (1, 14))] {
            let p = f.draw(sign).unwrap();
            let want = part * square;
            // A little more, because they are made bolder.
            assert!((1.01..1.15).contains(&(area(&p) / want)), "{sign}: {} instead of {want}", area(&p));
            assert_eq!((p.left, p.up, p.advance, p.ink.len(), p.colours.len()), (left, up, 17, p.w as usize * p.h as usize, 0), "{sign}");
        }
        // The hole is one.
        let p = f.draw("口").unwrap();
        assert!(p.ink[p.w as usize * (p.h as usize / 2) + p.w as usize / 2] == 0 && p.ink[p.w as usize * (p.h as usize / 2) + 1] > 100);
        assert!(["二", "A", "", "一口", "😀"].iter().all(|g| f.draw(g).is_none()));
        assert_eq!(f.draw("一\u{fe0e}"), f.draw("一"));
    }

    #[test]
    fn pictures_are_made_smaller() {
        let mut f = open(&sample::fonts()[1]).unwrap();
        let p = f.draw("😀").unwrap();
        assert_eq!((p.w, p.h, p.advance), (18, 18, 20));
        for (i, (a, c)) in p.ink.iter().zip(&p.colours).enumerate() {
            assert!(if i % 18 < 9 { (*a, *c) == (255, rgb(0xff0000)) } else { *a == 0 }, "{i}: {a} {c:x}");
        }
        // The hand in another colour is a picture of its own, with colours from a list. One that is not known is the plain hand.
        let q = f.draw("👍🏽").unwrap();
        assert!((q.ink[0], q.colours[0]) == (255, rgb(0x0000ff)) && (q.ink[9], q.colours[9]) == (128, rgb(0x00ff00)));
        assert!(f.draw("👍").as_ref() == Some(&p) && f.draw("👍🏿").as_ref() == Some(&p) && f.draw("👍\u{200d}x").as_ref() == Some(&p));
        assert!(f.draw("一").is_none() && f.draw("\u{fe0f}").is_none());
    }

    #[test]
    fn every_kind_of_png_is_read() {
        use sample::png;
        let px = |d: &[u8]| png_pixels(d).map(|p| p.2);
        let row = |v: &[u8]| vec![v.to_vec()];
        assert_eq!(px(&png(0, 1, 3, &row(&[0b1010_0000]), &[])), Some(vec![[255; 4], [0, 0, 0, 255], [255; 4]]));
        assert_eq!(px(&png(0, 4, 2, &row(&[0x0f]), &[])), Some(vec![[0, 0, 0, 255], [255; 4]]));
        assert_eq!(px(&png(2, 8, 1, &row(&[1, 2, 3]), &[])), Some(vec![[1, 2, 3, 255]]));
        assert_eq!(px(&png(4, 8, 1, &row(&[9, 7]), &[])), Some(vec![[9, 9, 9, 7]]));
        assert_eq!(px(&png(3, 8, 1, &row(&[1]), &[(b"PLTE", vec![0, 0, 0, 4, 5, 6])])), Some(vec![[4, 5, 6, 255]]));
        // A colour that is not on the list, too little of it, kinds that do not exist, and none at all.
        assert_eq!(px(&png(3, 8, 1, &row(&[2]), &[(b"PLTE", vec![0; 6])])), None);
        assert_eq!(px(&png(6, 8, 2, &row(&[0; 4]), &[])), None);
        assert!(px(&png(5, 8, 1, &row(&[0]), &[])).is_none() && px(&png(2, 16, 1, &row(&[0; 6]), &[])).is_none() && px(b"GIF89a").is_none() && px(b"").is_none());
        // How each row is packed: as it is, and by what is to the left, above, both, or whichever is nearest.
        let mut c = png(0, 8, 3, &[vec![]], &[]);
        let raw = [[0, 10, 20, 30], [1, 10, 1, 1], [2, 1, 1, 1], [3, 5, 5, 5], [4, 1, 1, 1]].concat();
        let at = c.windows(4).position(|w| w == b"IDAT").unwrap();
        c.truncate(at - 4);
        c[16 + 7] = 5;
        let z = miniz_oxide::deflate::compress_to_vec_zlib(&raw, 6);
        c.extend([&(z.len() as u32).to_be_bytes()[..], b"IDAT", &z, &[0; 4]].concat());
        let grey: Vec<u8> = px(&c).unwrap().iter().map(|p| p[0]).collect();
        assert_eq!(grey, [10, 20, 30, 10, 11, 12, 11, 12, 13, 10, 16, 19, 11, 17, 20]);
    }

    /// Whatever is wrong in a file, a letter is missing and nothing else happens.
    #[test]
    fn damaged_files_only_cost_letters() {
        for d in sample::fonts() {
            let cmap = d.windows(4).position(|w| w == b"cmap").unwrap();
            let mut outside = d.clone();
            outside[cmap + 8..cmap + 12].copy_from_slice(&u32::MAX.to_be_bytes());
            assert!(open(&outside).is_none());
            for i in 0..d.len() {
                for v in [0, 1, 0x7f, 0xff] {
                    let mut c = d.clone();
                    c[i] = v;
                    if let Some(mut f) = open(&c) {
                        ["一", "口", "丶", "😀", "👍🏽"].iter().for_each(|g| drop(f.draw(g)));
                    }
                }
                if let Some(mut f) = open(&d[..i]) {
                    ["一", "口", "丶", "😀", "👍🏽"].iter().for_each(|g| drop(f.draw(g)));
                }
            }
        }
    }

    #[test]
    fn what_belongs_together_is_one_sign() {
        let v = |s| signs(s).collect::<Vec<_>>();
        assert_eq!(v("aé 你"), ["a", "é", " ", "你"]);
        assert_eq!(v("🇨🇭🇫🇷🇩"), ["🇨🇭", "🇫🇷", "🇩"]);
        assert_eq!(v("👍🏽👍❤️1️⃣1"), ["👍🏽", "👍", "❤️", "1️⃣", "1"]);
        assert_eq!(v("👨‍👩‍👧x🏴󠁧󠁢󠁳󠁣󠁴󠁿"), ["👨‍👩‍👧", "x", "🏴󠁧󠁢󠁳󠁣󠁴󠁿"]);
        assert_eq!(v("\u{200d}\u{200d}"), ["\u{200d}\u{200d}"]);
        assert!(v("").is_empty() && is_emoji("❤️") && is_emoji("😀") && !is_emoji("你") && !is_emoji("❤"));
    }

    /// A text with letters of both kinds is measured, cut and broken as one.
    #[test]
    fn texts_of_both_kinds_fit_their_place() {
        let mut f = Fonts::load();
        let mut file = open(&sample::fonts()[0]).unwrap();
        let missing = f.mixed().missing("一口A 一二\u{200b}");
        assert_eq!(missing, ["一", "口", "二", "\u{200b}"]);
        f.letters.wait(0);
        assert!(f.letters.awaited(1000) && !f.letters.awaited(2000));
        f.letters.add(Drawn(missing.into_iter().map(|g| (g.clone(), file.draw(&g))).collect()));
        assert!(!f.letters.awaited(1000) && f.mixed().missing("一口二").is_empty());
        let m = f.mixed();
        assert!(m.has("一") && m.has("A") && !m.has("二") && m.plain("A b") && !m.plain("A 一"));
        assert_eq!(m.width("一口"), 34);
        assert_eq!(m.width("ab 一c"), f.text.width("ab ") + 17 + f.text.width("c"));
        // What is all in the font is as wide, and as short, as without this.
        for s in ["", "Hello", "A longer one, with a few words"] {
            assert_eq!((m.width(s), m.fit(s, 90)), (f.text.width(s), f.text.fit(s, 90)));
            assert_eq!(m.wrap(s, 80), crate::arrange::wrap(&f.text, s, 80));
        }
        assert_eq!(m.fit("一口一口一口", 70), "一口一…");
        // Between two letters anywhere, between words at the gaps, and no mark at the beginning of a line.
        assert_eq!(m.wrap("一口一口一口一", 60), ["一口一", "口一口", "一"]);
        assert_eq!(m.wrap("一口 Hello 一口", 60), ["一口", "Hello", "一口"]);
        let mut g = Fonts::load();
        g.letters.add(Drawn(["一", "口", "。"].map(|c| (c.into(), file.draw(if c == "。" { "丶" } else { c }))).to_vec()));
        let m = g.mixed();
        assert_eq!(m.wrap("一口一。口", 55), ["一口", "一。口"]);
        assert_eq!(m.wrap("一 Hello。一", 62), ["一", "Hello。", "一"]);
        assert_eq!(m.wrap_most("一口一口一口一", 60, 2), ["一口一", "口一…"]);
        let two = m.wrap_most("one two three four", m.width("one two"), 2);
        assert!(two.len() == 2 && two[0] == "one two" && two[1].starts_with("three") && two[1].ends_with('…'), "{two:?}");
        assert_eq!(m.wrap_most("one", 60, 2), ["one"]);
        // Drawn half outside of the screen on every side.
        let mut px = vec![0; 40 * 40];
        for (x, y) in [(-9, -9), (35, 35), (-9, 35), (35, -9), (400, 0), (0, -400)] {
            m.draw(&mut Canvas::new(&mut px, 40, 40), x, y, "一口A", 0xffff);
        }
        m.draw(&mut Canvas::new(&mut px, 40, 40), 2, 2, "口", 0xffff);
        assert!(px.iter().filter(|p| **p == 0xffff).count() > 40);
    }

    /// Chinese has no gaps. A line does not begin with a full stop and does not end with an opening bracket, and words of Latin
    /// letters stay whole.
    #[test]
    fn chinese_is_broken_between_its_signs() {
        let mut f = Fonts::load();
        f.write_chinese(crate::hanzi::Hanzi::boxes());
        let all = ["请先在网页上保存设置。", "在“地图”中下载海拔数据后可显示地形。", "在 USB 驱动器的 VELO 文件夹中可找到路线、地图和日志。", "已从 {}（部分）"];
        for s in all {
            for w in 40..200 {
                let lines = crate::arrange::wrap(&f.small, s, w);
                assert_eq!(lines.concat().replace(' ', ""), s.replace(' ', ""));
                for l in &lines {
                    assert!(f.small.width(l) <= w, "{l} in {w}");
                    assert!(!l.starts_with(|c| NOT_FIRST.contains(c)) && !l.ends_with(|c| NOT_LAST.contains(c)), "{lines:?}");
                }
                assert!(!s.contains("VELO") || lines.iter().any(|l| l.contains("VELO")) && lines.iter().any(|l| l.contains("USB")), "{lines:?}");
            }
        }
        assert_eq!(crate::arrange::wrap(&f.small, "Keep one map", 1), ["Keep", "one", "map"]);
    }

    #[test]
    fn there_is_an_end_to_what_is_kept() {
        let mut l = Letters::default();
        for i in 0..Letters::KEPT + 50 {
            l.add(Drawn(vec![(alloc::format!("{i}"), None), (alloc::format!("{i}"), None)]));
        }
        assert!(l.have.len() == Letters::KEPT && l.known("649") && !l.known("49"));
        assert_eq!(alloc::format!("{:?} {:?}", Signs(vec!["secret".into()]), Drawn(vec![("secret".into(), None)])), "(1 signs) (1 letters)");
    }
}
