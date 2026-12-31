//! Typing a Wi-Fi password or a name on a small screen. The key under the finger is shown large above it, the finger
//! can slide to the right one, and only lifting it types.
use crate::font::Fonts;
use crate::icons::{self, Icon, Size};
use crate::lang::tr;
use crate::raster::{mix, Canvas, P};
use crate::theme::Theme;
use crate::training::Number;
use alloc::string::String;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Key {
    Char(char),
    Shift,
    Delete,
    Layer,
    Join,
}

const ROWS: [[&str; 3]; 4] = [
    ["qwertyuiop", "asdfghjkl", "zxcvbnm"],
    ["QWERTYUIOP", "ASDFGHJKL", "ZXCVBNM"],
    ["1234567890", "-/:;()$&@", ".,?!'\"_"],
    ["[]{}#%^*+=", "\\|~<>`", ".,?!'\"_"],
];
const TOP: i32 = 136;
const ROW: i32 = 46;
/// WPA passwords are 8 to 63 characters.
const MAX: usize = 63;

#[derive(Clone, Default)]
pub struct Keyboard {
    pub network: String,
    pub text: String,
    layer: usize,
    pub visible: bool,
    /// A name and not a password: nothing to hide, and shorter.
    naming: bool,
    /// What gets the name, and how long it may be.
    what: &'static str,
    most: usize,
    seeking: bool,
    /// Only digits, on larger keys, for this number.
    number: Option<Number>,
    // Row, then the individual key within it. Row four toggles password visibility.
    focus: Option<(i32, Option<Key>)>,
    under: Option<Key>,
    down: bool,
}

pub enum Typed {
    Nothing,
    /// The finger lifted on the title bar.
    Title(P),
    Join,
}

/// Says nothing about what has been typed: it may be a password.
impl core::fmt::Debug for Keyboard {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("..")
    }
}

impl Keyboard {
    pub fn new(network: &str) -> Self {
        Self { network: network.into(), ..Self::default() }
    }
    pub fn name(now: &str) -> Self {
        Self { text: now.into(), visible: true, naming: true, what: "Name of the profile", most: crate::setup::MAX_NAME, ..Self::default() }
    }
    pub fn route(now: &str) -> Self {
        Self { what: "Name of the route", most: 40, ..Self::name(now) }
    }
    pub fn place(now: &str) -> Self {
        Self { what: "Name of the place", most: crate::goals::NAME, ..Self::name(now) }
    }
    pub fn search() -> Self {
        Self { what: "A town, a street, a pass…", most: 48, seeking: true, ..Self::name("") }
    }
    pub fn number(now: &str, n: Number) -> Self {
        Self { what: if n == Number::Heart { "Beats a minute" } else { "Watts" }, most: 3, number: Some(n), ..Self::name(now) }
    }
    pub fn ready(&self) -> bool {
        if let Some((least, most)) = self.number.map(Number::range) {
            return self.text.parse().is_ok_and(|v: u16| (least..=most).contains(&v));
        }
        if self.naming { !self.text.trim().is_empty() } else { self.text.len() >= 8 }
    }

    /// Every key with its box: x, y, width.
    fn keys(&self) -> impl Iterator<Item = (Key, i32, i32, i32)> + '_ {
        let digits = "123456789".chars().map(Key::Char).chain([Key::Delete, Key::Char('0'), Key::Join]);
        let digits = digits.enumerate().map(|(i, k)| (k, i as i32 % 3 * 80, TOP + i as i32 / 3 * ROW, 80)).filter(|_| self.number.is_some());
        digits.chain(self.letters().filter(|_| self.number.is_none()))
    }
    fn letters(&self) -> impl Iterator<Item = (Key, i32, i32, i32)> + '_ {
        let rows = ROWS[self.layer];
        let letters = rows.into_iter().enumerate().flat_map(|(r, keys)| {
            let n = keys.chars().count() as i32;
            let x0 = (240 - n * 24) / 2;
            keys.chars().enumerate().map(move |(i, c)| (Key::Char(c), x0 + i as i32 * 24, TOP + r as i32 * ROW, 24))
        });
        let y = TOP + 2 * ROW;
        letters.chain([
            (Key::Shift, 0, y, 35),
            (Key::Delete, 205, y, 35),
            (Key::Layer, 0, TOP + 3 * ROW, 52),
            (Key::Char(' '), 52, TOP + 3 * ROW, 108),
            (Key::Join, 160, TOP + 3 * ROW, 80),
        ])
    }

    fn next_key(&self, row: i32, key: Option<Key>, by: i32) -> Option<Key> {
        // Shift and Delete are emitted after the letters. Walk in screen order.
        let x = key.and_then(|k| self.keys().find(|v| v.0 == k)).map_or(-1, |v| v.1);
        self.keys().filter(|v| v.2 == TOP + row * ROW)
            .min_by_key(|v| ((v.1 - x) * by - 1).rem_euclid(241)).map(|v| v.0)
    }

    pub(crate) fn advance(&mut self, by: i32) {
        let n = if self.naming { 4 } else { 5 };
        self.focus = Some(match self.focus {
            Some((row, Some(k))) => (row, self.next_key(row, Some(k), by)),
            Some((row, None)) => ((row + by).rem_euclid(n), None),
            None => (if by > 0 { 0 } else { n - 1 }, None),
        });
    }

    pub(crate) fn leave_row(&mut self) -> bool {
        let Some((row, Some(_))) = self.focus else { return false };
        self.focus = Some((row, None));
        true
    }

    pub(crate) fn choose(&mut self) -> Typed {
        match self.focus {
            None => self.advance(1),
            Some((4, _)) => self.visible = !self.visible,
            Some((row, None)) => self.focus = Some((row, self.next_key(row, None, 1))),
            Some((row, Some(k))) => {
                self.focus = Some((row, None));
                return self.press(k);
            }
        }
        Typed::Nothing
    }

    fn at(&self, p: P) -> Option<Key> {
        if p.y < TOP as f32 - 6.0 {
            return None;
        }
        // The nearest key, so that no touch falls between two.
        self.keys()
            .min_by_key(|&(_, x, y, w)| {
                let dx = (x as f32 - p.x).max(p.x - (x + w) as f32).max(0.0);
                let dy = (y as f32 - p.y).max(p.y - (y + ROW) as f32).max(0.0);
                ((dx + dy * 2.0) * 8.0) as i32
            })
            .map(|k| k.0)
    }

    /// `at` is the finger, or `None` when it has lifted from `last`. Returns whether to redraw as well.
    pub fn touch(&mut self, at: Option<P>, last: P) -> (Typed, bool) {
        self.focus = None;
        if let Some(p) = at {
            let k = self.at(p);
            let changed = k != self.under || !self.down;
            (self.under, self.down) = (k, true);
            return (Typed::Nothing, changed);
        }
        self.down = false;
        match self.under.take() {
            None if last.y < 44.0 => return (Typed::Title(last), true),
            None if last.y > 50.0 && last.y < 96.0 && last.x > 180.0 && !self.naming => self.visible = !self.visible,
            None => {}
            Some(k) => return (self.press(k), true),
        }
        (Typed::Nothing, true)
    }

    fn press(&mut self, key: Key) -> Typed {
        match key {
            Key::Char(c) => {
                if self.text.len() + c.len_utf8() <= if self.naming { self.most } else { MAX } {
                    self.text.push(c);
                }
                // Shift is for one letter.
                if self.layer == 1 {
                    self.layer = 0;
                }
            }
            Key::Delete => {
                self.text.pop();
            }
            Key::Shift => self.layer ^= 1,
            Key::Layer => self.layer = if self.layer < 2 { 2 } else { 0 },
            Key::Join if self.ready() => return Typed::Join,
            Key::Join => {}
        }
        Typed::Nothing
    }

    pub fn draw(&self, c: &mut Canvas, f: &Fonts, th: &Theme) {
        let what = if self.naming { tr(self.what).into() } else { say!("Password for {}", self.network) };
        f.small.draw(c, 12, 48, &f.small.fit(&what, 216), th.panel_dim);
        let field = th.tile();
        c.rect(8, 66, 224, 32, field);
        let shown: String = if self.visible {
            self.text.clone()
        } else {
            // The last character stays readable while typing.
            let n = self.text.chars().count();
            self.text.chars().enumerate().map(|(i, ch)| if i + 1 == n { ch } else { '•' }).collect()
        };
        // Long passwords show their end, where the typing happens.
        let mut from = 0;
        while f.text.width(&shown[from..]) > 160 {
            from += shown[from..].chars().next().map_or(1, |c| c.len_utf8());
        }
        let x = 16 + f.text.draw(c, 16, 72, &shown[from..], th.panel_text);
        c.rect(x + 1, 73, 2, 18, th.accent);
        if !self.naming {
            f.small.draw_right(c, 226, 75, tr(if self.visible { "Hide" } else { "Show" }), th.accent);
        }
        if !self.naming && !self.text.is_empty() && !self.ready() {
            f.small.draw(c, 12, 104, tr("At least 8 characters"), th.panel_dim);
        } else if let Some((_, key)) = self.focus {
            let help = if key.is_some() { "Left moves · Right types" } else { "Left moves · Right selects" };
            f.small.draw(c, 12, 104, tr(help), th.panel_dim);
        } else if let Some((least, most)) = self.number.map(Number::range).filter(|_| !self.ready()) {
            f.small.draw(c, 12, 104, &say!("{} to {}", least, most), th.panel_dim);
        }
        for (k, x, y, w) in self.keys() {
            let focused = self.focus.is_some_and(|(r, key)| key.map_or(y == TOP + r * ROW, |v| v == k));
            let pressed = self.under == Some(k) || focused;
            let strong = k == Key::Join && self.ready();
            let bg = if focused { th.panel_text } else if pressed || strong { th.accent } else { if matches!(k, Key::Char(_)) { mix(th.panel, th.panel_text, 5) } else { th.tile() } };
            let ink = if pressed || strong { th.panel } else { th.panel_text };
            c.rect(x + 1, y + 2, w - 2, ROW - 4, bg);
            let (cx, ty) = (x + w / 2, y + (ROW - f.text.height) / 2);
            match k {
                Key::Char(' ') => f.small.draw_centred(c, cx, y + 15, tr("space"), ink),
                Key::Char(ch) => f.text.draw_centred(c, cx, ty, ch.encode_utf8(&mut [0; 4]), ink),
                Key::Shift => icons::draw(c, Icon::Shift, Size::Normal, cx, y + ROW / 2, if self.layer == 1 && !pressed { th.accent } else { ink }),
                Key::Delete => icons::draw(c, Icon::Delete, Size::Normal, cx, y + ROW / 2, ink),
                Key::Layer => f.small.draw_centred(c, cx, y + 15, if self.layer < 2 { "123" } else { "abc" }, ink),
                Key::Join => f.text.draw_centred(c, cx, ty, tr(if self.seeking { "Find" } else if self.naming { "Save" } else { "Join" }), ink),
            }
        }
        if matches!(self.focus, Some((4, _))) {
            crate::arrange::frame(c, (178, 66, 54, 32), 3, th.panel_text);
        }
        // On the symbol layers, shift goes to the other symbols, which the key says by its two states.
        if let Some(Key::Char(ch)) = self.under.filter(|k| *k != Key::Char(' ')) {
            if let Some((_, x, y, w)) = self.keys().find(|k| k.0 == Key::Char(ch)) {
                let px = (x + w / 2 - 22).clamp(2, 194);
                c.rect(px, y - 48, 44, 46, th.accent);
                f.title.draw_centred(c, px + 22, y - 41, ch.encode_utf8(&mut [0; 4]), th.panel);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::{collections::BTreeSet, vec::Vec};

    fn centre(k: &Keyboard, key: Key) -> Option<P> {
        k.keys().find(|x| x.0 == key).map(|(_, x, y, w)| P::new((x + w / 2) as f32, (y + ROW / 2) as f32))
    }
    fn press(k: &mut Keyboard, key: Key) -> Typed {
        let p = centre(k, key).unwrap();
        k.touch(Some(p), p);
        k.touch(None, p).0
    }
    /// Types a character the way a person would, changing layers as needed.
    fn type_char(k: &mut Keyboard, ch: char) {
        for _ in 0..4 {
            if centre(k, Key::Char(ch)).is_some() {
                press(k, Key::Char(ch));
                return;
            }
            let other = ROWS.iter().position(|l| l.iter().any(|r| r.contains(ch))).unwrap();
            press(k, if (k.layer < 2) == (other < 2) { Key::Shift } else { Key::Layer });
        }
        panic!("cannot type {ch:?}");
    }

    #[test]
    fn every_character_a_password_may_have_can_be_typed() {
        let mut k = Keyboard::new("Net");
        let all: Vec<char> = (0x20u8..0x7f).map(|b| b as char).collect();
        for part in all.chunks(50) {
            k.text.clear();
            part.iter().for_each(|c| type_char(&mut k, *c));
            assert_eq!(k.text, part.iter().collect::<String>());
        }
        let on: BTreeSet<char> = ROWS.iter().flat_map(|l| l.iter().flat_map(|r| r.chars())).collect();
        assert!(on.len() >= 94);
    }

    #[test]
    fn buttons_reach_every_key_in_both_directions() {
        let mut k = Keyboard::new("Net");
        for layer in 0..ROWS.len() {
            k.layer = layer;
            for row in 0..4 {
                let mut keys: Vec<_> = k.keys().filter(|v| v.2 == TOP + row * ROW).collect();
                keys.sort_by_key(|v| v.1);
                k.focus = Some((row, None));
                k.choose();
                for v in &keys {
                    assert_eq!(k.focus, Some((row, Some(v.0))));
                    k.advance(1);
                }
                for v in keys.iter().rev() {
                    k.advance(-1);
                    assert_eq!(k.focus, Some((row, Some(v.0))));
                }
                assert!(k.leave_row());
                assert!(!k.leave_row());
            }
        }
    }

    #[test]
    fn sliding_corrects_and_join_waits_for_eight() {
        let mut k = Keyboard::new("Net");
        let (a, s) = (centre(&k, Key::Char('a')).unwrap(), centre(&k, Key::Char('s')).unwrap());
        k.touch(Some(a), a);
        k.touch(Some(s), a);
        k.touch(None, s);
        assert_eq!(k.text, "s");
        assert!(matches!(press(&mut k, Key::Join), Typed::Nothing));
        for _ in 0..7 {
            press(&mut k, Key::Char('d'));
        }
        assert!(matches!(press(&mut k, Key::Join), Typed::Join));
        press(&mut k, Key::Delete);
        assert_eq!(k.text, "sdddddd");
    }
}
