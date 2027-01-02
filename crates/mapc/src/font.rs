//! Draws the glyphs the unit needs from a TrueType font, once, on the PC.
use fontdue::{Font, FontSettings};
use std::path::Path;
use velo_core::font::{Inked, Pack};

/// Printable Latin: enough for French, Italian, German and most other European place names.
fn latin() -> Vec<char> {
    (0x20u32..0x7f).chain(0xa0..0x180).filter_map(char::from_u32).chain("–—‘’“”„…€°•ȘșȚț".chars()).collect()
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
    let all: Vec<Inked> = chars.into_iter().map(|c| {
        let (g, cover) = font.rasterize(c, px);
        Inked { code: c, w: g.width, h: g.height, left: g.xmin, top: ascent as i32 - g.height as i32 - g.ymin, advance: g.advance_width, cover }
    }).collect();
    pack(height as u8, ascent as u8, &all)
}

/// All letters or icons of one size as a file.
pub fn pack(height: u8, ascent: u8, glyphs: &[Inked]) -> Vec<u8> {
    let (mut p, mut out) = (Pack::default(), Vec::new());
    glyphs.iter().try_for_each(|g| p.add(g)).and_then(|()| p.write(height, ascent, &mut out)).expect("memory");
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
