//! Draws a page: its title, its rows, and where one is in a long list.
use crate::lang::tr;
use super::*;

impl App<'_> {
    pub(super) fn draw_open(&self, c: &mut Canvas, f: &Fonts, th: &Theme, rows: &[Row], limit: f32) {
        let Some(o) = self.pages.last() else { return };
        if let Some(i) = self.arranging() {
            return self.draw_arrange(c, th, i);
        }
        let lists = !matches!(o.page, Page::Password(_) | Page::Name(_) | Page::RenameRoute(..) | Page::NamePlace(..) | Page::Enter(..) | Page::Find(_) | Page::Region(_)) || self.open_outline().is_none() && matches!(o.page, Page::Region(_));
        let ground = if lists { th.page } else { th.panel };
        c.clear(ground);
        if let Page::Password(k) | Page::Name(k) | Page::RenameRoute(_, k) | Page::NamePlace(_, k) | Page::Enter(_, k) | Page::Find(k) = &o.page {
            k.draw(c, f, th);
        }
        let outline = self.open_outline();
        if let Some(o) = outline {
            self.draw_grid_page(c, f, th, o);
        }
        let line = th.gap;
        if let Page::Menu = o.page {
            self.draw_home(c, f, th, rows, o.selected);
        } else if self.playing_page() {
            self.draw_music_page(c, th, o.selected);
        } else {
            let mut y = TITLE_H + LIST_TOP - o.scroll as i32;
            let (rows, pin) = if pinned(&o.page, rows) { (&rows[..rows.len() - 1], rows.last()) } else { (rows, None) };
            for (i, r) in rows.iter().enumerate() {
                let h = height(r);
                if y + h > TITLE_H && y < 320 {
                    match r.kind {
                        Kind::Picture(h) => self.draw_way(c, th, (y, h), o.selected == Some(i)),
                        Kind::Code(ref a) => draw_code(c, a, y),
                        Kind::Heights => self.draw_heights(c, th, (SHEET.0, y, SHEET.1 - SHEET.0, HEIGHTS_H)),
                        _ => draw_row(c, f, th, r, y, o.selected == Some(i)),
                    }
                    // A section begins with a rule. Below the title there is one already.
                    if matches!(r.kind, Kind::Head) && i > 0 && y + h <= 320 {
                        c.rect(LEFT, y + 4, RIGHT - LEFT, 1, th.panel_text);
                    }
                    // Between rows, not below the last of a group.
                    if h == ROW_H && rows.get(i + 1).is_some_and(|n| height(n) == ROW_H) {
                        c.rect(LEFT, y + h - 1, RIGHT - LEFT, 1, line);
                    }
                }
                y += h;
            }
            if let Some(r) = pin {
                c.rect(0, PIN_Y - 3, 240, 320 - PIN_Y + 3, ground);
                c.rect(0, PIN_Y - 4, 240, 1, mix(ground, th.panel_text, 5));
                draw_row(c, f, th, r, PIN_Y, o.selected == Some(rows.len()));
            }
        }
        // The title covers what has scrolled under it.
        let y = 22.0;
        if !matches!(o.page, Page::Menu) {
            c.rect(0, 0, 240, TITLE_H, ground);
            c.rect(LEFT, TITLE_H - 2, RIGHT - LEFT, 2, th.panel_text);
            let x = 14.0;
            c.line(P::new(x + 7.0, y - 7.0), P::new(x, y), 2.6, th.panel_text, 32);
            c.line(P::new(x, y), P::new(x + 7.0, y + 7.0), 2.6, th.panel_text, 32);
            let title = self.title(&o.page);
            // Long names of regions in the smaller letters.
            let big = f.title.width(&title) <= 172;
            let t = if big { &f.title } else { &f.text };
            t.draw(c, 32, (TITLE_H - t.height) / 2 - 1, &t.fit(&title, 172), th.panel_text);
        }
        // The home screen draws its own top.
        if !matches!(o.page, Page::Menu) {
            self.draw_corner(c, th);
        }
        if limit > 0.0 {
            let view = (320 - TITLE_H) as f32;
            let size = (view * view / (view + limit)).max(20.0);
            let at = TITLE_H as f32 + (view - size) * (o.scroll / limit).clamp(0.0, 1.0);
            c.rect(235, at as i32, 3, size as i32, th.panel_dim);
        }
    }
}

/// The value (a distance, a state) is what the row is for: it gets the room it needs, up to half the line or
/// whatever the name leaves.
fn fit_row(f: &Fonts, r: &Row, left: i32, right: i32) -> (String, String) {
    let room = (right - left - 8 - f.text.width(&r.label)).max(if left > LEFT { 96 } else { 118 });
    let value = f.small.fit(&r.value, room);
    let vw = if r.value.is_empty() { 0 } else { f.small.width(&value) + 6 };
    (f.text.fit(&r.label, right - left - vw), value)
}
/// What of a row can be read, for the tests.
#[cfg(test)]
pub fn fitted(f: &Fonts, r: &Row) -> (String, String) {
    let left = match r.mark {
        Mark::None => LEFT,
        Mark::Icon(..) => 46,
        Mark::Thumb(_) => 46,
    };
    match r.kind {
        Kind::Text => (f.small.fit(&r.label, 216), r.value.clone()),
        Kind::Head => (f.small.fit(&r.label, 212), r.value.clone()),
        Kind::Main(_) => (f.text.fit(&r.label, 204), f.small.fit(&r.value, 90)),
        Kind::Go | Kind::Two(_) => fit_row(f, r, left, 213),
        Kind::Check(..) => fit_row(f, r, left, 196),
        Kind::Way(..) => fit_row(f, r, left, 202),
        Kind::Switch(_) => fit_row(f, r, left, 184),
        Kind::Radio(_) => fit_row(f, r, left, 202),
        _ => fit_row(f, r, left, RIGHT),
    }
}

/// Cycleways, quiet streets, roads, busy roads, and what is not paved.
const WAY_COLORS: [Color; 5] = [rgb(0x1E9E62), rgb(0x8CCB5E), rgb(0xF2C230), rgb(0xDC3B2C), rgb(0xA07850)];
fn mix_line(th: &Theme) -> Color {
    mix(th.panel, th.panel_text, 5)
}

/// What deletes, discards, forgets or starts over is said in red, and nothing else is.
fn gone(a: &Act) -> bool {
    matches!(a, Act::DeleteRegions(_) | Act::DeleteMap(_) | Act::DeleteRoute(_) | Act::DeleteRide(_) | Act::DeleteStockMap(_) | Act::DeleteSquare(_) | Act::DeleteLetters)
        || matches!(a, Act::DeleteProfile | Act::DropPage(_) | Act::Edit(_, _, crate::arrange::Edit::Remove) | Act::StartOver | Act::EndRide(false))
        || matches!(a, Act::Forget | Act::ForgetSensor(_) | Act::ForgetPhone | Act::ForgetPlaces | Act::DeletePlace(_) | Act::ForgetRegion(_) | Act::Mark(None))
        || matches!(a, Act::Open(Page::DiscardRide | Page::DeleteMap(_) | Page::DeleteRoute(_) | Page::DeletePlace(_) | Page::DeleteRide(_) | Page::DeleteStockMap(_) | Page::DeleteSquare(_)))
        || matches!(a, Act::Open(Page::PickRegions(_) | Page::DeleteRegions(_) | Page::DeleteProfile | Page::ForgetPhone | Page::StartOver))
}

/// At the one of several that counts; the others have nothing there.
fn tick(c: &mut Canvas, th: &Theme, y: f32) {
    c.path([P::new(209.0, y), P::new(214.0, y + 5.5), P::new(223.5, y - 5.5)].into_iter().map(Some), 2.6, th.accent, 32);
}
/// What `a` says, for a camera: at most `CODE_MAX` letters. Up to 32, which every address has, a quarter of it may be unreadable.
/// Dark on light also at night, because not every camera reads it the other way round.
fn draw_code(c: &mut Canvas, a: &str, y: i32) {
    use qrcodegen_no_heap::{Mask, QrCode, QrCodeEcc, Version};
    const V: Version = Version::new(3);
    // To look for the best of the eight masks takes 19 times as long, for every picture while the page moves. Readers cope with each.
    let (mut work, mut code) = ([0; V.buffer_len()], [0; V.buffer_len()]);
    let Ok(q) = QrCode::encode_text(a, &mut work, &mut code, QrCodeEcc::Medium, V, V, Some(Mask::new(0)), true) else { return };
    let x = (240 - CODE_H) / 2;
    c.rect(x, y, CODE_H, CODE_H, 0xFFFF);
    for (i, j) in (0..CODE_N).flat_map(|j| (0..CODE_N).map(move |i| (i, j))).filter(|&(i, j)| q.get_module(i, j)) {
        c.rect(x + (i + 4) * CODE_PX, y + (j + 4) * CODE_PX, CODE_PX, CODE_PX, 0);
    }
}
fn draw_row(c: &mut Canvas, f: &Fonts, th: &Theme, r: &Row, y: i32, selected: bool) {
    match r.kind {
        Kind::Gap | Kind::Picture(_) | Kind::Heights | Kind::Code(_) => {}
        Kind::Text | Kind::Key(_) | Kind::Share(_) | Kind::Head | Kind::Pair(..) | Kind::Lap(_) | Kind::Sum(_) => draw_words(c, f, th, r, y, selected),
        Kind::Main(ok) => draw_main(c, f, th, r, y, (ok, selected)),
        _ => draw_choice(c, f, th, r, y, selected),
    }
}
/// Text, a heading, a line of a key or a table, and figures side by side: what is only there to be read.
fn draw_words(c: &mut Canvas, f: &Fonts, th: &Theme, r: &Row, y: i32, selected: bool) {
    if selected && matches!(r.kind, Kind::Text | Kind::Key(_) | Kind::Share(_) | Kind::Head) {
        c.rect(SHEET.0, y + 1, 4, height(r) - 2, th.accent);
    }
    match &r.kind {
        Kind::Text => {
            f.small.draw(c, LEFT, y + 3, &f.small.fit(&r.label, 216), th.panel_dim);
        }
        Kind::Head => {
            if y + HEAD_H > 320 {
                return;
            }
            f.small.draw(c, LEFT, y + HEAD_H - 4 - f.small.height, &f.small.fit(&r.label, 212), th.panel_text);
        }
        Kind::Key(i) => {
            c.rect(LEFT, y + 6, 11, 11, WAY_COLORS[*i % 5]);
            f.small.draw(c, 34, y + 4, &r.label, th.panel_text);
            f.small.draw_right(c, RIGHT, y + 4, &r.value, th.panel_dim);
        }
        Kind::Share(part) => {
            f.small.draw(c, LEFT, y + 4, &r.label, th.panel_text);
            f.small.draw_right(c, RIGHT, y + 4, &r.value, th.panel_text);
            if let Some(p) = part {
                c.rect(BAR.0, y + 7, BAR.1, 10, mix(th.panel, th.panel_text, 4));
                c.rect(BAR.0, y + 7, libm::roundf(BAR.1 as f32 * p) as i32, 10, th.panel_text);
            }
        }
        Kind::Pair(name, value) => {
            if selected {
                c.rect(SHEET.0, y + 1, 4, ROW_H - 2, th.accent);
            }
            for (x, name, value) in [(LEFT, r.label.as_str(), &r.value), (LEFT + 109, tr(name), value)] {
                f.small.draw(c, x, y + 4, name, th.panel_dim);
                // The number large and its unit small, both on one line.
                let (number, unit) = value.split_once(' ').unwrap_or((value, ""));
                if number.chars().all(|c| c.is_ascii_digit() || matches!(c, '.' | ',' | ':' | '-')) {
                    let d = &f.digits[1];
                    let end = x + d.draw(c, x, y + ROW_H - 6 - d.height, number, th.panel_text);
                    f.small.draw(c, end + 4, y + ROW_H - 5 - f.small.height, unit, th.panel_text);
                } else {
                    f.text.draw(c, x, y + ROW_H - 5 - f.text.height, &f.text.fit(value, 102), th.panel_text);
                }
            }
        }
        Kind::Lap(more) => {
            let headed = r.label.parse::<u32>().is_err();
            let ink = if headed { th.panel_dim } else { th.panel_text };
            f.small.draw(c, LEFT, y + 4, &r.label, ink);
            for (x, t) in [74, 130, 178, RIGHT].into_iter().zip(more) {
                f.small.draw_right(c, x, y + 4, t, ink);
            }
        }
        Kind::Sum(more) => {
            let ink = if r.label.is_empty() { th.panel_dim } else { th.panel_text };
            f.small.draw(c, LEFT, y + 6, &r.label, ink);
            c.rect(LEFT, y + 27, RIGHT - LEFT, 1, mix_line(th));
            for (x, t) in [92, 146, 188, RIGHT].into_iter().zip(more) {
                f.small.draw_right(c, x, y + 6, t, ink);
            }
        }
        _ => {}
    }
}
/// The one thing that most come to a page for: red, and as wide as the screen.
fn draw_main(c: &mut Canvas, f: &Fonts, th: &Theme, r: &Row, y: i32, (ok, selected): (bool, bool)) {
    let (x, w) = (SHEET.0, SHEET.1 - SHEET.0);
    if selected {
        c.rect(x - 2, y + 1, w + 4, MAIN_H - 2, th.panel_text);
        c.rect(x, y + 3, w, MAIN_H - 6, th.page);
    }
    let (bg, ink) = if ok { (th.accent, th.panel) } else { (mix(th.page, th.panel_text, 4), th.panel_dim) };
    c.rect(x + 2, y + 5, w - 4, MAIN_H - 10, bg);
    let (label, value) = (f.text.fit(&r.label, w - 24), f.small.fit(&r.value, 90));
    let all = f.text.width(&label) + if value.is_empty() { 0 } else { 8 + f.small.width(&value) };
    let mid = y + MAIN_H / 2;
    let end = 120 - all / 2 + f.text.draw(c, 120 - all / 2, mid - f.text.height / 2, &label, ink);
    f.small.draw(c, end + 8, mid - f.small.height / 2, &value, ink);
}
/// A row to tap or to look something up in: a mark, a name, a value, and at its end what a tap does.
fn draw_choice(c: &mut Canvas, f: &Fonts, th: &Theme, r: &Row, y: i32, selected: bool) {
    let bg = if selected { th.tile() } else { th.panel };
    if selected {
        c.rect(SHEET.0, y + 1, SHEET.1 - SHEET.0, ROW_H - 2, bg);
        c.rect(SHEET.0, y + 1, 5, ROW_H - 2, th.accent);
    }
    let mid = y + (ROW_H - 1) / 2;
    let mut right = RIGHT;
    let mut ink = th.panel_text;
    match r.kind {
        Kind::Go | Kind::Two(_) => {
            let grey = th.panel_dim;
            c.line(P::new(219.0, mid as f32 - 5.0), P::new(224.0, mid as f32), 2.0, grey, 32);
            c.line(P::new(224.0, mid as f32), P::new(219.0, mid as f32 + 5.0), 2.0, grey, 32);
            if gone(&r.act) {
                ink = th.accent;
            }
            right = 213;
        }
        Kind::Switch(on) => {
            c.rect(190, mid - 10, 36, 20, if on { th.accent } else { mix(th.panel, th.panel_text, 17) });
            c.rect(if on { 209 } else { 193 }, mid - 7, 14, 14, th.panel);
            right = 184;
        }
        Kind::Radio(on) => {
            if on {
                tick(c, th, mid as f32);
            }
            right = 202;
        }
        Kind::Check(on, _) => {
            let (x, y) = (214.0, mid as f32);
            let edge = if on { th.accent } else { mix(th.panel, th.panel_text, 17) };
            c.rect(205, mid - 9, 19, 19, edge);
            if on {
                c.path([P::new(x - 4.5, y + 0.5), P::new(x - 1.0, y + 4.0), P::new(x + 5.0, y - 3.0)].into_iter().map(Some), 2.2, th.panel, 32);
            } else {
                c.rect(207, mid - 7, 15, 15, bg);
            }
            right = 196;
        }
        Kind::Button(ok) => ink = if !ok { th.panel_dim } else if gone(&r.act) { th.accent } else { th.panel_text },
        Kind::Signal(bars, locked) => {
            icons::signal(c, 214, mid, bars, th.panel_text, mix(th.panel, th.panel_text, 8));
            right = 198;
            if locked {
                icons::draw(c, Icon::Lock, Size::Small, 190, mid, th.panel_dim);
                right = 178;
            }
        }
        Kind::Progress(p) => {
            c.rect(LEFT, mid + 12, 211, 4, mix(th.panel, th.panel_text, 5));
            c.rect(LEFT, mid + 12, ((211.0 * p) as i32).max(4), 4, th.accent);
        }
        Kind::Way(on, parts) => {
            if on {
                tick(c, th, mid as f32 - 5.0);
            }
            right = 202;
            let all = parts.iter().sum::<f32>();
            c.rect(LEFT, y + ROW_H - 9, 211, 5, mix_line(th));
            let mut at = 0.0;
            for (i, m) in parts.iter().enumerate().filter(|_| all > 0.0) {
                let (a, b) = ((at / all * 211.0) as i32, ((at + m) / all * 211.0) as i32);
                c.rect(LEFT + a, y + ROW_H - 9, b - a, 5, WAY_COLORS[i]);
                at += m;
            }
        }
        Kind::Info | Kind::Text | Kind::Gap | Kind::Picture(_) | Kind::Heights | Kind::Code(_) | Kind::Head | Kind::Key(_) | Kind::Share(_) | Kind::Pair(..) | Kind::Sum(_) | Kind::Lap(_) | Kind::Main(_) => {}
    }
    let left = draw_mark(c, th, &r.mark, y, ROW_H, ink);
    let (label, value) = fit_row(f, r, left, right);
    // Room for what is below the name.
    let up = match &r.kind {
        Kind::Two(about) | Kind::Check(_, about) if !about.is_empty() => {
            f.small.draw(c, left, mid + 3, &f.small.fit(about, right.min(214) - left), th.panel_dim);
            8
        }
        Kind::Way(..) => 5,
        _ => 0,
    };
    // Where there is only something to read, that is the value; anywhere else the name says what a tap does.
    let reads = matches!(r.act, Act::None) && matches!(r.kind, Kind::Info | Kind::Progress(_)) && !value.is_empty();
    let (ink, more) = if reads { (th.panel_dim, th.panel_text) } else { (ink, th.panel_dim) };
    f.text.draw(c, left, mid - up - f.text.height / 2, &label, ink);
    if !value.is_empty() {
        f.small.draw_right(c, right, mid - up - f.small.height / 2, &value, more);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{SCREEN_H, SCREEN_W};
    use qrcodegen_no_heap::{Mask, QrCode, QrCodeEcc, Version};

    fn at(address: &str) -> App<'static> {
        let mut a = App::new(vec![], None);
        a.wifi = Wifi::Online("Home".into());
        a.settings.set(Setting::WebPage, true);
        a.web_at = Some(address.into());
        a.open_page(Page::Web);
        a
    }
    fn code(a: &App) -> Option<String> {
        a.rows(&Page::Web).into_iter().find_map(|r| if let Kind::Code(c) = r.kind { Some(c) } else { None })
    }

    #[test]
    fn a_camera_reads_the_address_from_the_screen() {
        // The longest address there is.
        const LONG: &str = "https://255.255.255.255/999999";
        for night in [false, true] {
            let a = &mut at(LONG);
            a.settings.set(Setting::Night, night);
            assert_eq!(code(a).as_deref(), Some(LONG));
            let mut px = vec![0x1234; SCREEN_W * SCREEN_H];
            a.draw(&mut Canvas::new(&mut px, SCREEN_W, SCREEN_H), 5000);
            let v = Version::new(3);
            let (mut work, mut out) = (vec![0; v.buffer_len()], vec![0; v.buffer_len()]);
            let q = QrCode::encode_text(LONG, &mut work, &mut out, QrCodeEcc::Medium, v, v, Some(Mask::new(0)), true).unwrap();
            // These two squares name the level. The library's own answer about it forgets that they are stored with a pattern over them.
            assert!(q.size() == CODE_N && [0, 1].map(|x| q.get_module(x, 8)) == [false, true], "a quarter of it may be unreadable");
            let top: i32 = TITLE_H + LIST_TOP + a.rows(&Page::Web).iter().take_while(|r| !matches!(r.kind, Kind::Code(_))).map(height).sum::<i32>();
            assert!(top + CODE_H <= SCREEN_H as i32, "all of it is in view at once");
            // Every point of it, and the free edge around it, which is outside of the squares and so not dark.
            for (x, y) in (0..CODE_H).flat_map(|y| (0..CODE_H).map(move |x| (x, y))) {
                let dark = q.get_module(x.div_euclid(CODE_PX) - 4, y.div_euclid(CODE_PX) - 4);
                let at = (top + y) * SCREEN_W as i32 + (SCREEN_W as i32 - CODE_H) / 2 + x;
                assert_eq!(px[at as usize], if dark { 0 } else { 0xFFFF }, "{x}, {y}");
            }
        }
    }

    #[test]
    fn an_address_too_long_for_the_code_is_there_as_text() {
        let long = format!("https://192.168.1.50/{}", "1".repeat(CODE_MAX));
        assert!(code(&at(&long)).is_none() && at(&long).rows(&Page::Web).iter().any(|r| r.label == "https://192.168.1.50"));
        let a = &mut at("https://192.168.1.50/123456");
        a.web_at = None;
        assert!(code(a).is_none());
    }
}
