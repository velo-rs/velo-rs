//! Text from pre-drawn glyphs. `mapc font` makes the font files from Inter (SIL Open Font Licence), and `mapc icons`
//! those of the icons.
//!
//! ```text
//! "VFNT" u8 line height, u8 ascent, u16 glyph count
//! count x { u16 code point, u8 w, u8 h, i8 left, i8 top (down from the ascent line), u8 advance in
//!           quarter pixels, u8 zero, u32 offset into the pixels }      (sorted by code point)
//! pixels: 4 bits of coverage each, rows padded to a byte
//! ```
use crate::bytes::Reader;
use crate::letters::{Letters, Mixed};
use crate::raster::{mix_spread, spread, Canvas, Color};
use alloc::{vec, vec::Vec};

const GLYPH: usize = 12;

#[derive(Clone, Copy)]
pub struct Font {
    glyphs: &'static [u8],
    pixels: &'static [u8],
    pub height: i32,
    pub ascent: i32,
}

struct Glyph {
    w: i32,
    h: i32,
    left: i32,
    top: i32,
    advance: i32,
    off: usize,
}

/// The fonts the screens use.
pub struct Fonts {
    pub small: Font,
    pub text: Font,
    pub title: Font,
    /// Narrow digits, from small to very large.
    pub digits: [Font; 6],
    /// Letters that none of them has, as far as they have been needed.
    pub letters: Letters,
}

impl Fonts {
    pub fn load() -> Fonts {
        Fonts {
            small: Font::new(include_bytes!("../fonts/small.vfnt")),
            text: Font::new(include_bytes!("../fonts/text.vfnt")),
            title: Font::new(include_bytes!("../fonts/title.vfnt")),
            digits: [
                Font::new(include_bytes!("../fonts/d13.vfnt")),
                Font::new(include_bytes!("../fonts/d19.vfnt")),
                Font::new(include_bytes!("../fonts/d27.vfnt")),
                Font::new(include_bytes!("../fonts/d40.vfnt")),
                Font::new(include_bytes!("../fonts/d60.vfnt")),
                Font::new(include_bytes!("../fonts/d96.vfnt")),
            ],
            letters: Letters::default(),
        }
    }
    /// For what others have written: the usual font, or another one, with the letters that it does not have.
    pub fn mixed(&self) -> Mixed<'_> {
        self.with(&self.text)
    }
    pub fn with<'a>(&'a self, font: &'a Font) -> Mixed<'a> {
        Mixed { font, more: &self.letters }
    }
}

impl Font {
    /// The fonts are compiled in, so a bad one is a build mistake; it shows up as missing text.
    pub fn new(data: &'static [u8]) -> Font {
        let mut r = Reader::new(data);
        let n = (|| {
            (r.take(4)? == b"VFNT").then_some(())?;
            Some((r.u8()? as i32, r.u8()? as i32, r.u16()? as usize))
        })();
        let (height, ascent, count) = n.unwrap_or((1, 1, 0));
        let split = (8 + count * GLYPH).min(data.len());
        Font { glyphs: data.get(8..split).unwrap_or(&[]), pixels: &data[split..], height, ascent }
    }

    fn glyph(&self, ch: char) -> Option<Glyph> {
        let cp = u16::try_from(ch as u32).ok()?;
        let (mut lo, mut hi) = (0, self.glyphs.len() / GLYPH);
        while lo < hi {
            let mid = (lo + hi) / 2;
            let g = &self.glyphs[mid * GLYPH..(mid + 1) * GLYPH];
            match u16::from_le_bytes([g[0], g[1]]).cmp(&cp) {
                core::cmp::Ordering::Less => lo = mid + 1,
                core::cmp::Ordering::Greater => hi = mid,
                core::cmp::Ordering::Equal => {
                    return Some(Glyph {
                        w: g[2] as i32,
                        h: g[3] as i32,
                        left: g[4] as i8 as i32,
                        top: g[5] as i8 as i32,
                        advance: g[6] as i32,
                        off: u32::from_le_bytes([g[8], g[9], g[10], g[11]]) as usize,
                    })
                }
            }
        }
        None
    }
    /// The empty pixels before it.
    pub(crate) fn before(&self, ch: char) -> i32 {
        self.glyph(ch).map_or(0, |g| g.left)
    }
    pub fn has(&self, ch: char) -> bool {
        self.glyph(ch).is_some()
    }
    fn glyph_or_box(&self, ch: char) -> Option<Glyph> {
        self.glyph(ch).or_else(|| self.glyph('?'))
    }

    pub fn width(&self, s: &str) -> i32 {
        (s.chars().filter_map(|c| self.glyph_or_box(c)).map(|g| g.advance).sum::<i32>() + 3) / 4
    }

    /// Calls `f(x, y, pixels)` for each row of each letter, from the top left of the line: two pixels to a byte, the left one
    /// in its upper half.
    fn rows(&self, s: &str, mut f: impl FnMut(i32, i32, &[u8])) {
        let mut pen = 0;
        for ch in s.chars() {
            let Some(g) = self.glyph_or_box(ch) else { continue };
            let stride = (g.w as usize).div_ceil(2);
            let pixels = self.pixels.get(g.off..g.off + stride * g.h as usize).unwrap_or(&[]);
            for (y, row) in (g.top..).zip(pixels.chunks_exact(stride.max(1))) {
                f((pen + 2) / 4 + g.left, y, row);
            }
            pen += g.advance;
        }
    }

    /// Draws with the top left of the line box at `x, y`. Returns the width.
    pub fn draw(&self, c: &mut Canvas, x: i32, y: i32, s: &str, color: Color) -> i32 {
        let ink = spread(color);
        self.rows(s, |px, py, row| {
            // What lies left of the screen is skipped, what lies right of it is not there.
            let x = x + px;
            let line = c.row(y + py, x, x + 2 * row.len() as i32);
            let mut put = |i: i32, v: u8| {
                if let Some(p) = line.get_mut((i + x.min(0)) as usize) {
                    *p = if v == 15 { color } else { mix_spread(*p, ink, alpha(v as u32)) };
                }
            };
            for (i, b) in (0..).step_by(2).zip(row).filter(|(_, b)| **b != 0) {
                put(i, b >> 4);
                put(i + 1, b & 15);
            }
        });
        self.width(s)
    }
    pub fn draw_centred(&self, c: &mut Canvas, cx: i32, y: i32, s: &str, color: Color) {
        self.draw(c, cx - self.width(s) / 2, y, s, color);
    }
    pub fn draw_right(&self, c: &mut Canvas, x: i32, y: i32, s: &str, color: Color) {
        self.draw(c, x - self.width(s), y, s, color);
    }

    /// `s`, shortened with an ellipsis if it is wider than `max`.
    pub fn fit(&self, s: &str, max: i32) -> alloc::string::String {
        if self.width(s) <= max {
            return s.into();
        }
        let mut out = alloc::string::String::new();
        let room = max * 4 - self.glyph('…').map_or(0, |g| g.advance);
        let mut used = 0;
        for ch in s.chars() {
            used += self.glyph_or_box(ch).map_or(0, |g| g.advance);
            if used > room {
                break;
            }
            out.push(ch);
        }
        out.truncate(out.trim_end().len());
        out.push('…');
        out
    }

    /// `s` in one line, or in two if it is wider than `max` and there is a gap or a hyphen to break it at.
    pub fn two(&self, s: &str, max: i32) -> (alloc::string::String, Option<alloc::string::String>) {
        if self.width(s) <= max {
            return (s.into(), None);
        }
        // Where both halves are about as long.
        let halves = s.char_indices().filter(|(_, c)| matches!(c, ' ' | '-')).map(|(i, c)| (s[..i + (c == '-') as usize].trim_end(), s[i + 1..].trim_start()));
        match halves.filter(|(a, b)| !a.is_empty() && !b.is_empty()).min_by_key(|(a, b)| self.width(a).max(self.width(b))) {
            Some((a, b)) => (self.fit(a, max), Some(self.fit(b, max))),
            // One long word is still better whole.
            None => (self.fit(s, max * 4 / 3), None),
        }
    }

    /// A drawn line of text with a border around it, ready to be put on the map at any angle.
    pub fn label(&self, s: &str) -> Label {
        let (w, h) = (self.width(s) + 6, self.height + 4);
        let (wu, hu) = (w as usize, h as usize);
        // Ink in the low half of each byte, the halo in the high half: sixteen steps are plenty for both.
        let mut mask = vec![0u8; wu * hu];
        let mut inked: Vec<(u16, u8)> = Vec::with_capacity(wu * hu / 3);
        self.rows(s, |x, y, row| {
            let (x, y) = (x + 3, y + 2);
            for (i, b) in (x..).step_by(2).zip(row).filter(|(_, b)| **b != 0) {
                for (x, v) in [(i, b >> 4), (i + 1, b & 15)] {
                    if x >= 0 && y >= 0 && x < w && y < h {
                        let i = y as usize * wu + x as usize;
                        if v > mask[i] & 15 {
                            mask[i] = v;
                            if v >= 3 {
                                inked.push((i as u16, v));
                            }
                        }
                    }
                }
            }
        });
        // The halo is the ink spread two pixels sideways and vertically, one and a half diagonally.
        let w2 = w as isize;
        let around = [0, 1, -1, w2, -w2, w2 + 1, w2 - 1, 1 - w2, -w2 - 1, 2, -2, 2 * w2, -2 * w2];
        for (i, v) in inked {
            for d in around {
                // The margins keep this inside the box; at its very edge it may only fall off the end.
                if let Some(p) = mask.get_mut((i as isize + d) as usize) {
                    if *p >> 4 < v {
                        *p = *p & 15 | v << 4;
                    }
                }
            }
        }
        Label { w, h, mask }
    }
}

pub struct Label {
    pub w: i32,
    pub h: i32,
    mask: Vec<u8>,
}

/// Half a step up, so that full coverage of 15 becomes 32.
#[inline(always)]
fn alpha(v: u32) -> u32 {
    (v * 35) >> 4
}

impl Label {
    /// Draws centred on `cx, cy`, turned by the angle whose sine and cosine are given.
    pub fn draw(&self, c: &mut Canvas, cx: f32, cy: f32, (sin, cos): (f32, f32), ink: Color, halo: Color) {
        if sin == 0.0 {
            return self.draw_level(c, (cx - self.w as f32 / 2.0) as i32, (cy - self.h as f32 / 2.0) as i32, ink, halo);
        }
        let (hw, hh) = (self.w as f32 / 2.0, self.h as f32 / 2.0);
        let ex = hw * cos.abs() + hh * sin.abs();
        let ey = hw * sin.abs() + hh * cos.abs();
        let (x0, x1) = (((cx - ex) as i32 - 1).max(0), ((cx + ex) as i32 + 2).min(c.w));
        let (y0, y1) = (((cy - ey) as i32 - 1).max(0), ((cy + ey) as i32 + 2).min(c.h));
        // Position in the label, with sixteen binary places, moved on from pixel to pixel.
        let q = |v: f32| (v * 65536.0) as i32;
        let (du, dv) = (q(cos), q(-sin));
        let (inks, halos, w) = (spread(ink), spread(halo), self.w as usize);
        // Which pixels of a row lie on the label: its box is mostly empty, the more so the more it is turned.
        let on = |at: i32, step: i32, end: i32, n: &mut (i32, i32)| {
            let last = ((end - 1) << 16) - 1;
            if step == 0 {
                if at < 0 || at > last {
                    n.1 = 0;
                }
                return;
            }
            let (a, b) = if step > 0 { (-at, last - at) } else { (at - last, at) };
            let step = step.abs();
            // The first one that is not before it, and the last one that is not behind it.
            *n = (n.0.max(if a > 0 { (a + step - 1) / step } else { 0 }), n.1.min(if b >= 0 { b / step + 1 } else { 0 }));
        };
        for y in y0..y1 {
            let (dx, dy) = (x0 as f32 + 0.5 - cx, y as f32 + 0.5 - cy);
            let (u, v) = (q(dx * cos + dy * sin + hw - 0.5), q(dy * cos - dx * sin + hh - 0.5));
            let mut n = (0, x1 - x0);
            on(u, du, self.w, &mut n);
            on(v, dv, self.h, &mut n);
            // For a nearly vertical label the first sample may be many thousands
            // of pixels away. Skip empty rows before the fixed-point multiply.
            if n.0 >= n.1 {
                continue;
            }
            let (mut u, mut v) = (u + du * n.0, v + dv * n.0);
            for p in c.row(y, x0 + n.0, x0 + n.1) {
                let i = (v >> 16) as usize * w + (u >> 16) as usize;
                let (fx, fy) = ((u >> 12 & 15) as u32, (v >> 12 & 15) as u32);
                u += du;
                v += dv;
                let (Some(&[a, b]), Some(&[d, e])) = (self.mask.get(i..i + 2).and_then(|m| m.first_chunk()), self.mask.get(i + w..i + w + 2).and_then(|m| m.first_chunk())) else { continue };
                if a | b | d | e == 0 {
                    continue;
                }
                // Halo from bit 16, ink from bit 0: both at once.
                let two = |m: u8| (m as u32 & 0xf0) << 12 | m as u32 & 15;
                let m = (two(a) * (16 - fx) + two(b) * fx) * (16 - fy) + (two(d) * (16 - fx) + two(e) * fx) * fy;
                let (h, k) = (m >> 24, m >> 8 & 15);
                if h > 0 {
                    let under = if h == 15 { halo } else { mix_spread(*p, halos, alpha(h)) };
                    *p = if k == 0 { under } else { mix_spread(under, inks, alpha(k)) };
                }
            }
        }
    }

    /// The common case: upright, on whole pixels, so it stays sharp.
    fn draw_level(&self, c: &mut Canvas, x0: i32, y0: i32, ink: Color, halo: Color) {
        let (inks, halos) = (spread(ink), spread(halo));
        for (y, row) in (y0..).zip(self.mask.chunks_exact(self.w as usize)) {
            let line = c.row(y, x0, x0 + self.w);
            for (p, m) in line.iter_mut().zip(row.iter().skip((-x0).max(0) as usize)).filter(|(_, m)| **m > 15) {
                let (h, k) = ((m >> 4) as u32, (m & 15) as u32);
                let under = if h == 15 { halo } else { mix_spread(*p, halos, alpha(h)) };
                *p = match k {
                    0 => under,
                    15 => ink,
                    _ => mix_spread(under, inks, alpha(k)),
                };
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn almost_vertical_labels_skip_rows_outside_the_ink() {
        let label = Label { w: 12, h: 6, mask: alloc::vec![0xff; 72] };
        let mut pixels = [0; 32 * 32];
        let mut c = Canvas::new(&mut pixels, 32, 32);
        for tilt in [-1.0, 1.0] {
            label.draw(&mut c, 16.0, 16.0, (1.0, tilt / 65536.0), 0xffff, 0);
        }
        assert!(pixels.contains(&0xffff));
        assert_eq!(pixels[0], 0);
    }

    #[test]
    fn long_names_take_two_lines() {
        let f = Fonts::load();
        let two = |s: &str| f.text.two(s, 112);
        assert_eq!(two("Annecy"), ("Annecy".into(), None));
        assert_eq!(two("Saint-Cyr-sur-Loire"), ("Saint-Cyr-".into(), Some("sur-Loire".into())));
        assert_eq!(two("Pas de la Confession"), ("Pas de la".into(), Some("Confession".into())));
        assert!(two("Ostermundigenbergstrasse").0.ends_with('…') && two("").1.is_none() && two("-").1.is_none());
    }
}
