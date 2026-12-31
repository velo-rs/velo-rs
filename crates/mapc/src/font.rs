//! Draws the glyphs the unit needs from a TrueType font, once, on the PC.
use fontdue::{Font, FontSettings};
use std::path::Path;

/// Printable Latin: enough for French, Italian, German and most other European place names.
fn latin() -> Vec<char> {
    (0x20u32..0x7f).chain(0xa0..0x180).filter_map(char::from_u32).chain("–—‘’“”…€°•ȘșȚț".chars()).collect()
}
fn digits() -> Vec<char> {
    "0123456789.,:-–% ".chars().collect()
}

fn build(font: &Font, px: f32, mut chars: Vec<char>, tight: bool) -> Vec<u8> {
    chars.sort_unstable();
    chars.dedup();
    chars.retain(|&c| c == ' ' || c == '\u{a0}' || font.lookup_glyph_index(c) != 0);
    let m = font.horizontal_line_metrics(px).expect("a horizontal font");
    // Digits have no descenders, so the large ones can sit in a tighter box.
    let (ascent, height) = if tight {
        let h = font.metrics('0', px).height as f32;
        (h, h)
    } else {
        (m.ascent.round(), (m.ascent - m.descent).round())
    };
    let all: Vec<Glyph> = chars.into_iter().map(|c| {
        let (g, cover) = font.rasterize(c, px);
        Glyph { code: c as u16, w: g.width, h: g.height, left: g.xmin, top: ascent as i32 - g.height as i32 - g.ymin, advance: g.advance_width, cover }
    }).collect();
    pack(height as u8, ascent as u8, &all)
}

/// A drawn letter or icon: what of it is not empty, and where that lies below the top left of its line.
pub struct Glyph {
    pub code: u16,
    pub w: usize,
    pub h: usize,
    pub left: i32,
    pub top: i32,
    pub advance: f32,
    /// How much of each pixel is covered, 0 to 255.
    pub cover: Vec<u8>,
}

/// The file `velo_core::font` reads; the glyphs are in the order of their codes.
pub fn pack(height: u8, ascent: u8, glyphs: &[Glyph]) -> Vec<u8> {
    let mut out = b"VFNT".to_vec();
    out.extend([height, ascent]);
    out.extend((glyphs.len() as u16).to_le_bytes());
    let mut pixels = Vec::new();
    for g in glyphs {
        out.extend(g.code.to_le_bytes());
        out.extend([g.w as u8, g.h as u8, g.left as i8 as u8, g.top as i8 as u8]);
        out.extend([(g.advance * 4.0).round() as u8, 0]);
        out.extend((pixels.len() as u32).to_le_bytes());
        for row in g.cover.chunks(g.w.max(1)).take(g.h) {
            for pair in row.chunks(2) {
                let q = |v: u8| (v as u16 * 15 + 127) / 255;
                pixels.push((q(pair[0]) << 4 | pair.get(1).map_or(0, |&v| q(v))) as u8);
            }
        }
    }
    out.extend(pixels);
    out
}

pub fn run(ttf: &Path, collection: u32, style: &str, out: &Path) -> Result<(), String> {
    let data = std::fs::read(ttf).map_err(|e| format!("{}: {e}", ttf.display()))?;
    let (px, chars, tight) = match style {
        "small" => (12.0, latin(), false),
        "text" => (16.0, latin(), false),
        "title" => (26.0, latin(), false),
        // Digits this many pixels tall; the font is Barlow Condensed.
        s if s.starts_with('d') => (s[1..].parse::<f32>().map_err(|e| e.to_string())? / 0.7, digits(), true),
        _ => return Err(format!("unknown style {style}")),
    };
    let font = Font::from_bytes(data, FontSettings { collection_index: collection, scale: px, ..Default::default() })?;
    let f = build(&font, px, chars, tight);
    println!("{style}: {} bytes from {:?}", f.len(), font.name());
    std::fs::write(out, f).map_err(|e| e.to_string())
}
