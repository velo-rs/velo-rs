//! Pictures as files: a screen, all icons, the logo, and the unit as a USB drive.
use crate::*;
use std::{fs::File, io::BufWriter};

pub fn save(path: &str, px: &[u16]) -> Result<(), String> {
    save_as(path, px, SCREEN_W, SCREEN_H)
}
pub fn save_as(path: &str, px: &[u16], w: usize, h: usize) -> Result<(), String> {
    let mut e = png::Encoder::new(BufWriter::new(File::create(path).map_err(|e| format!("{path}: {e}"))?), w as u32, h as u32);
    e.set_color(png::ColorType::Rgb);
    let rgb: Vec<u8> = px
        .iter()
        .flat_map(|&p| {
            let (r, g, b) = ((p >> 11) as u32, (p >> 5 & 63) as u32, (p & 31) as u32);
            [(r * 255 / 31) as u8, (g * 255 / 63) as u8, (b * 255 / 31) as u8]
        })
        .collect();
    e.write_header().and_then(|mut w| w.write_image_data(&rgb)).map_err(|e| e.to_string())
}

/// All icons with their names, at the sizes they are used in: `sim icons OUT.png [--night]`.
pub fn icons(path: &str, night: bool) -> Result<(), String> {
    use velo_core::icons::{draw, Icon, Size};
    use velo_core::route::Turn;
    const COLS: usize = 8;
    const WIDE: usize = 76;
    let f = velo_core::font::Fonts::load();
    let th = if night { &velo_core::theme::NIGHT } else { &velo_core::theme::DAY };
    let list = th.paper();
    // The turns come first.
    let turns = Turn::ALL.map(Icon::from);
    let large: Vec<Icon> = turns.into_iter().chain(Icon::ALL.iter().copied().filter(|i| Size::Large.has(*i) && !turns.contains(i))).collect();
    let small: Vec<Icon> = Icon::ALL.iter().copied().filter(|i| Size::Small.has(*i)).collect();
    let (rows, big) = (Icon::ALL.len().div_ceil(COLS), large.len().div_ceil(COLS));
    let (w, h) = (COLS * WIDE, rows * 48 + big * 54 + 34);
    let mut px = vec![list.panel; w * h];
    let mut c = Canvas::new(&mut px, w, h);
    for (n, i) in Icon::ALL.iter().enumerate() {
        let (x, y) = ((n % COLS * WIDE + WIDE / 2) as i32, (n / COLS * 48) as i32);
        draw(&mut c, *i, Size::Normal, x, y + 16, list.panel_text);
        f.small.draw_centred(&mut c, x, y + 29, &format!("{i:?}"), list.panel_dim);
    }
    for (n, i) in large.iter().enumerate() {
        let (x, y) = ((n % COLS * WIDE + WIDE / 2) as i32, (rows * 48 + n / COLS * 54) as i32);
        c.rect(x - 22, y + 4, 44, 46, th.alert);
        draw(&mut c, *i, Size::Large, x, y + 27, th.panel_text);
    }
    for (n, i) in small.iter().enumerate() {
        draw(&mut c, *i, Size::Small, n as i32 * 40 + WIDE as i32 / 2, h as i32 - 17, list.panel_text);
    }
    save_as(path, &px, w, h)
}

/// The unit while it is a USB drive.
pub fn cable(a: &Args) -> Result<(), String> {
    use velo_core::cable::{Cable, Traffic};
    let mut k = Cable::new(a.has("--changes"), 0);
    (k.battery, k.charging) = (Some(87), Some(true));
    let kb = a.num("--mb").map_or(0, |m| (m * 1024.0) as u32);
    k.step(Traffic { read: kb, written: 0, errors: 0, quiet_ms: if kb > 0 { 0 } else { 9_999 }, mounted: !a.has("--alone"), asleep: false, ejected: false }, 0);
    if a.has("--ejected") {
        k.step(Traffic { read: kb, mounted: true, ejected: true, ..Default::default() }, 100);
    }
    let mut px = vec![0; SCREEN_W * SCREEN_H];
    k.draw(&mut Canvas::new(&mut px, SCREEN_W, SCREEN_H), &velo_core::font::Fonts::load(), if a.has("--night") { &velo_core::theme::NIGHT } else { &velo_core::theme::DAY }, 420);
    save(a.word(2)?, &px)
}

/// The first thing one sees.
pub fn logo(a: &Args) -> Result<(), String> {
    let mut px = vec![0; SCREEN_W * SCREEN_H];
    let mut app = App::new(vec![], None);
    app.set_version(env!("CARGO_PKG_VERSION"));
    app.show_logo();
    let ms = a.num("--ms").unwrap_or(1000.0) as u32;
    [0, ms].into_iter().for_each(|t| app.draw(&mut Canvas::new(&mut px, SCREEN_W, SCREEN_H), 10 + t));
    save(a.word(2)?, &px)
}
