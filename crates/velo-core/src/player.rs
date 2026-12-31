//! The music of the rider's iPhone on the screen: a player as everybody knows it. The title and who plays it, how far it has
//! got, a round key to play and to pause between those for the tracks before and after, and how loud it is. It is a view for
//! the riding pages, in any size, and a page of its own.
use crate::faces::{inside, Box4};
use crate::icons::{self, Icon, Size};
use crate::lang::tr;
use crate::music::{Key, Music};
use crate::net::Request;
use crate::pages::{button, text, Act, Page, Row, TITLE_H};
use crate::raster::{mix, Canvas, Color, P};
use crate::theme::Theme;
use crate::ui::App;
use crate::units::passed;
use alloc::{format, string::String, vec::Vec};

/// So long can be seen which key was pressed: the iPhone takes a moment.
const PRESSED_MS: u32 = 250;
/// Lower than this, everything is in one line.
const LOW: i32 = 84;
/// From here on there is room for everything.
const TALL: i32 = 140;
/// How high a line of the title is.
const LARGE: i32 = 31;
const SMALL: i32 = 19;

/// Where everything is in a view of some size: for drawing it, and for a finger on it.
#[derive(Default)]
struct Places {
    /// From the left, from the top, and how wide. The title may take several lines; or two of the large letters, if it fits.
    title: (i32, i32, i32),
    lines: usize,
    large: bool,
    artist: Option<(i32, i32, i32)>,
    /// How far it has got. Its middle; and whether there is a knob on it, and the time below.
    bar: (i32, i32, i32),
    knob: bool,
    times: bool,
    /// Where a finger may be, and where the sign is.
    keys: Vec<(Key, Box4, (i32, i32))>,
    /// Half the size of the round key.
    round: i32,
    /// The keys beside it have room for the large signs.
    roomy: bool,
    volume: Option<(i32, i32, i32)>,
}
impl Places {
    fn new(w: i32, h: i32) -> Self {
        if h < LOW {
            return Self::low(w, h);
        }
        let (tall, wide, narrow) = (h >= TALL, w >= 200, w < 100);
        // A page of its own, or nearly.
        let large = wide && h >= 220;
        let side = if wide { 12 } else { 8 };
        let inner = w - 2 * side;
        let top = if large { 10 } else if tall { 8 } else { 6 };
        let lines = if large { 3 } else if tall && w < 130 { 2 } else { 1 };
        let mut y = top + if large { 2 * LARGE } else { SMALL * lines as i32 };
        let artist = (!narrow || tall).then_some((side, y + if large { 3 } else { 1 }, inner));
        y += if artist.is_none() { 2 } else if large { 24 } else { 17 };
        // Where there is little room, it is a fine line at the lower edge.
        let (bar, mut end) = if tall { ((side, y + 9, inner), h) } else { ((0, h - 2, w), h - 3) };
        if tall {
            y += if large { 31 } else { 16 };
        }
        let volume = (if narrow { None } else if w < 130 { (h >= 190).then_some(36) } else { (h >= 150).then_some(if large { 52 } else { 40 }) }).map(|high| {
            end -= high;
            (side, end + high / 2 - 1, inner)
        });
        let mut p = Self { title: (side, top, inner), lines, large, artist, bar, knob: tall, times: large, volume, ..Self::default() };
        if let Some((x, mid, wide)) = volume {
            let half = w / 2;
            p.keys.push((Key::Quieter, (0, end, half, h - end), (x + 11, mid)));
            p.keys.push((Key::Louder, (half, end, w - half, h - end), (x + wide - 12, mid)));
        }
        // One above the other two, if those are not too low for a glove then.
        if narrow && end - y >= 90 {
            let high = (end - y) * 3 / 5;
            p.one((0, y, w, high));
            p.keys.push((Key::Previous, (0, y + high, w / 2, end - y - high), (w / 4 + 1, y + high + (end - y - high) / 2)));
            p.keys.push((Key::Next, (w / 2, y + high, w - w / 2, end - y - high), (w * 3 / 4, y + high + (end - y - high) / 2)));
        } else if narrow {
            p.one((0, y, w, end - y));
        } else {
            p.three((0, y, w, end - y));
        }
        p
    }
    /// Everything in one line: on the left what is playing, on the right the keys that are wanted most.
    fn low(w: i32, h: i32) -> Self {
        /// Of one key.
        const WIDE: i32 = 50;
        let mid = (h - 3) / 2;
        let mut p = Self { bar: (0, h - 2, w), ..Self::default() };
        if w < 200 {
            if w < 100 { p.one((0, 0, w, h - 3)) } else { p.three((0, 0, w, h - 3)) }
            return p;
        }
        let from = w - 2 * WIDE;
        (p.title, p.lines, p.artist) = ((10, mid - 18, from - 14), 1, Some((10, mid + 2, from - 14)));
        p.one((from, 0, WIDE, h - 3));
        p.keys.push((Key::Next, (from + WIDE, 0, WIDE, h - 3), (w - WIDE / 2 - 2, mid)));
        p
    }
    fn one(&mut self, b: Box4) {
        self.round = (b.3 / 2 - 2).min(b.2 / 2 - 4).clamp(12, 30);
        self.keys.push((Key::Play, b, (b.0 + b.2 / 2, b.1 + b.3 / 2)));
    }
    fn three(&mut self, (x, y, w, h): Box4) {
        self.round = (h / 2 - 3).min(w / 6 - 2).clamp(12, 38);
        self.roomy = self.round >= 22;
        let (third, mid) = (w / 3, y + h / 2);
        // The other two stay close to it, but not so close that they touch.
        let apart = (self.round + 38).clamp(third, third + 6).min(w / 2 - 20);
        self.keys.push((Key::Previous, (x, y, third, h), (x + w / 2 - apart, mid)));
        self.keys.push((Key::Play, (x + third, y, w - 2 * third, h), (x + w / 2, mid)));
        self.keys.push((Key::Next, (x + w - third, y, third, h), (x + w / 2 + apart, mid)));
    }
}

/// "3:07"
fn time(ms: u32) -> String {
    format!("{}:{:02}", ms / 60_000, ms / 1000 % 60)
}

impl App<'_> {
    pub(crate) fn open_music(&mut self, now: u32) {
        if self.has_phone() {
            self.open_page(Page::Music);
        } else {
            self.say("No iPhone paired", now);
        }
    }
    /// A key for the music, from the player or from a button of the unit.
    pub(crate) fn play_key(&mut self, k: Key, now: u32) {
        let Some(m) = &self.phone.music else {
            return self.say(if self.has_phone() { "iPhone not connected" } else { "No iPhone paired" }, now);
        };
        if m.can(k) {
            (self.phone.pressed, self.dirty) = (Some((k, now)), true);
            self.send(Request::PhoneKey(k));
        } else {
            self.say("Not possible just now", now);
        }
    }
    /// The line goes on by itself, once a second, where it can be seen.
    pub(crate) fn step_player(&mut self, now: u32) {
        if self.phone.pressed.is_some_and(|(_, t)| passed(now, t) >= PRESSED_MS) {
            (self.phone.pressed, self.dirty) = (None, true);
        }
        let Some(m) = self.phone.music.as_ref().filter(|m| m.playing) else { return };
        let seen = if self.pages.is_empty() { self.cells().find(crate::figures::Figure::MusicView).is_some() } else { self.playing_page() };
        let second = |t: u32| m.place_after(passed(t, self.phone.music_at)) / 1000;
        self.dirty |= seen && second(now) != second(self.drawn_at);
    }

    /// Why there is nothing to see of it.
    fn no_music(&self) -> &'static str {
        match () {
            _ if !self.has_phone() => "No iPhone paired",
            _ if self.sensors_wait() => "Wi-Fi pauses Bluetooth",
            _ if self.phone.up() => "No music here",
            _ => "iPhone not connected",
        }
    }
    /// What is playing, in letters of the unit, and by whom.
    pub(crate) fn playing(&self, m: &Music) -> (String, String) {
        // Some of its letters are being drawn just now: half a title would be another one.
        let soon = |s: &str| self.fonts.letters.awaited(self.now) && !self.fonts.mixed().missing(s).is_empty();
        let [title, artist] = [&m.title, &m.artist].map(|s| if soon(s) { "…".into() } else { self.readable(s) });
        let title = match (m.title.is_empty() && m.artist.is_empty(), title.is_empty()) {
            (true, _) => "Not playing".into(),
            (_, true) => "Unknown title".into(),
            _ => title,
        };
        (title, artist)
    }

    /// The player in a window of its size. `chosen` is the key that the buttons of the unit are on.
    pub(crate) fn draw_player(&self, c: &mut Canvas, th: &Theme, now: u32, chosen: Option<Key>) {
        let (f, w, h) = (&self.fonts, c.w, c.h);
        // How strongly something stands out from the ground, in 32nds.
        let tint = |a| mix(th.card, th.card_text, a);
        let Some(m) = &self.phone.music else {
            let why = tr(self.no_music());
            let (room, mid) = (w >= f.small.width(why) + 8, h / 2);
            if h >= 60 || !room {
                icons::draw(c, Icon::Music, if h >= 60 { Size::Large } else { Size::Normal }, w / 2, if room { mid - 12 } else { mid }, tint(12));
            }
            if room {
                f.small.draw_centred(c, w / 2, if h >= 60 { mid + 14 } else { mid - 7 }, why, th.card_dim);
            }
            return;
        };
        let p = Places::new(w, h);
        let (title, artist) = self.playing(m);
        let quiet = m.title.is_empty() && m.artist.is_empty();
        let ink = if quiet { th.card_dim } else { th.card_text };
        if p.lines > 0 {
            let (x, y, wide) = p.title;
            // The large letters only if they are all there; and one long word would still be too wide.
            let (big, usual) = (f.with(&f.title), f.mixed());
            let two = if p.large && big.plain(&title) { big.wrap(&title, wide) } else { Vec::new() };
            let (t, lines) = if (1..=2).contains(&two.len()) && two.iter().all(|l| big.width(l) <= wide) { (big, two) } else { (usual, usual.wrap_most(&title, wide, p.lines)) };
            // A short one stands next to who plays it.
            let end = y + if p.large { 2 * LARGE } else { SMALL * p.lines as i32 };
            for (i, l) in lines.iter().rev().enumerate() {
                t.draw(c, x, end - (i as i32 + 1) * t.font.height, l, ink);
            }
        }
        if let Some((x, y, wide)) = p.artist {
            let t = f.with(if p.large { &f.text } else { &f.small });
            // Letters that were drawn are higher than the small ones.
            t.draw(c, x, y + if t.plain(&artist) { 0 } else { 2 }, &t.fit(&artist, wide), th.card_dim);
        }

        // How far it has got.
        let place = m.place_after(passed(now, self.phone.music_at));
        let (x, y, wide) = p.bar;
        let done = m.length.map(|l| (place.min(l) as u64 * wide as u64 / l.max(1) as u64) as i32);
        if p.knob {
            c.round_rect(x, y - 2, wide, 4, 2, tint(5));
            if let Some(d) = done.filter(|_| !quiet) {
                c.round_rect(x, y - 2, d.max(4), 4, 2, th.card_accent);
                c.disc((x + d.clamp(4, wide - 4)) as f32, y as f32, 5.0, th.card_accent);
            }
        } else {
            c.rect(x, y - 1, wide, 3, tint(3));
            c.rect(x, y - 1, done.filter(|_| !quiet).unwrap_or(0), 3, th.card_accent);
        }
        if let Some(l) = m.length.filter(|_| p.times && !quiet) {
            f.small.draw(c, x, y + 8, &time(place), th.card_dim);
            f.small.draw_right(c, x + wide, y + 8, &time(l), th.card_dim);
        }

        // How loud it is.
        if let Some((x, y, wide)) = p.volume {
            let (x, wide) = (x + 32, wide - 64);
            c.round_rect(x, y - 2, wide, 4, 2, tint(5));
            if let Some(v) = m.volume.filter(|v| *v > 0) {
                c.round_rect(x, y - 2, (wide * v as i32 / 100).max(4), 4, 2, th.card_dim);
            }
        }
        for (k, _, (x, y)) in &p.keys {
            let (k, can) = (*k, m.can(*k));
            let (at, pressed) = (P::new(*x as f32, *y as f32), self.phone.pressed.is_some_and(|q| q.0 == k));
            let round = if k == Key::Play { p.round as f32 } else { 20.0 };
            if chosen == Some(k) {
                c.disc(at.x, at.y, round + 5.0, th.card_text);
                c.disc(at.x, at.y, round + 3.0, th.card);
            }
            if k == Key::Play {
                let (fill, sign) = if can { (th.card_accent, th.card) } else { (tint(4), tint(13)) };
                c.disc(at.x, at.y, round, if pressed { mix(fill, th.card_text, 8) } else { fill });
                let (i, size) = (if m.playing { Icon::Pause } else { Icon::Play }, if p.round >= 22 { Size::Large } else { Size::Normal });
                // The middle of its weight, not of its box.
                icons::draw(c, i, size, x + if m.playing { 0 } else { p.round / 16 }, *y, sign);
                continue;
            }
            if pressed {
                c.disc(at.x, at.y, round, tint(5));
            }
            let (i, size, ink): (Icon, Size, Color) = match k {
                Key::Next => (Icon::NextTrack, if p.roomy { Size::Large } else { Size::Normal }, th.card_text),
                Key::Previous => (Icon::LastTrack, if p.roomy { Size::Large } else { Size::Normal }, th.card_text),
                Key::Louder => (Icon::Sound, Size::Normal, th.card_dim),
                _ => (Icon::Quieter, Size::Normal, th.card_dim),
            };
            icons::draw(c, i, size, *x, *y, if can { ink } else { tint(9) });
        }
    }

    /// A finger on it: on a key, or beside them, where the page with all of it opens, or the one where an iPhone is paired.
    pub(crate) fn tap_music(&mut self, view: Option<Box4>, at: P, now: u32) {
        let Some((x, y, w, h)) = view else { return };
        let on = P::new(at.x - x as f32 - 1.0, at.y - y as f32 - 1.0);
        match Places::new(w - 2, h - 2).keys.into_iter().find(|k| inside(k.1, on)) {
            _ if !self.has_phone() => self.open_page(Page::Phone),
            Some((k, ..)) if self.phone.music.is_some() => self.play_key(k, now),
            _ => self.open_page(Page::Music),
        }
    }

    // ---- the page ----

    /// The page with the player is open, and there is something to play.
    pub(crate) fn playing_page(&self) -> bool {
        self.phone.music.is_some() && matches!(self.pages.last().map(|o| &o.page), Some(Page::Music))
    }
    /// Its rows are the keys, for the buttons of the unit. Without music they say why.
    pub(crate) fn music_rows(&self) -> Vec<Row> {
        let mut v = Vec::new();
        if let Some(m) = &self.phone.music {
            let name = |k| match k {
                Key::Play if m.playing => "Pause",
                Key::Play => "Play",
                Key::Next => "Next track",
                Key::Previous => "Previous track",
                Key::Louder => "Louder",
                Key::Quieter => "Quieter",
            };
            return Key::ALL.into_iter().map(|k| button(name(k), m.can(k), Act::Music(k))).collect();
        }
        if !self.has_phone() {
            self.paragraph(&mut v, "No iPhone paired.");
        } else if self.sensors_wait() {
            v.push(text("Wi-Fi pauses Bluetooth."));
            v.push(button("Turn Wi-Fi off", !self.sensors_busy(), Act::SensorsNow));
        } else {
            self.paragraph(&mut v, if self.phone.up() { "Your iPhone does not say what it plays." } else { "Your iPhone is not connected." });
        }
        v
    }
    /// Below the title of the page.
    const PAGE: Box4 = (0, TITLE_H, 240, 320 - TITLE_H);
    pub(crate) fn draw_music_page(&self, c: &mut Canvas, th: &Theme, selected: Option<usize>) {
        let (x, y, w, h) = Self::PAGE;
        c.window(x, y, w, h, |c| self.draw_player(c, th, self.drawn_at, selected.and_then(|i| Key::ALL.get(i).copied())));
    }
    /// The key at this place, or where this key is.
    pub(crate) fn key_on_page(&self, at: P) -> Option<usize> {
        let (x, y, w, h) = Self::PAGE;
        let on = P::new(at.x - x as f32, at.y - y as f32);
        let k = Places::new(w, h).keys.into_iter().find(|k| inside(k.1, on))?.0;
        Key::ALL.iter().position(|a| *a == k)
    }
    pub(crate) fn place_of_key(i: usize) -> Option<(i32, i32)> {
        let (x, y, w, h) = Self::PAGE;
        let k = Key::ALL.get(i)?;
        Places::new(w, h).keys.into_iter().find(|p| p.0 == *k).map(|p| (x + p.2 .0, y + p.2 .1))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// In a view of any size every key can be hit, and nothing covers anything else.
    #[test]
    fn everything_has_room_in_every_view() {
        for w in [60, 78, 101, 118, 141, 158, 221, 238, 240] {
            for h in 44..300 {
                let p = Places::new(w, h);
                assert!(p.keys.iter().any(|k| k.0 == Key::Play), "{w} {h}");
                assert!(h < 150 || w < 130 || p.keys.len() == 5, "the page of its own has all of them: {w} {h}");
                for (i, (k, a, sign)) in p.keys.iter().enumerate() {
                    let half = if *k == Key::Play { p.round } else { 10 };
                    assert!(a.0 >= 0 && a.0 + a.2 <= w && a.1 >= 0 && a.1 + a.3 <= h && a.2 >= 30 && a.3 >= 34, "{k:?} {a:?} in {w} {h}");
                    assert!(sign.0 - half >= a.0 && sign.0 + half <= a.0 + a.2 && sign.1 - half >= a.1 && sign.1 + half <= a.1 + a.3, "{k:?} {sign:?} {half} in {a:?} of {w} {h}");
                    for (_, b, _) in &p.keys[..i] {
                        assert!(a.0 >= b.0 + b.2 || b.0 >= a.0 + a.2 || a.1 >= b.1 + b.3 || b.1 >= a.1 + a.3, "{a:?} {b:?}");
                    }
                }
                // The words stand above the keys or beside them.
                let top = p.keys.iter().map(|k| k.1 .1).min().unwrap();
                let left = p.keys.iter().map(|k| k.1 .0).min().unwrap();
                let words = p.artist.map_or(p.title.1 + SMALL * p.lines as i32, |a| a.1 + if p.large { 19 } else { 15 });
                assert!(p.lines == 0 || words <= top || p.title.0 + p.title.2 <= left, "{words} {top} in {w} {h}");
                assert!(!p.knob || words + 3 <= p.bar.1 && p.bar.1 + 5 <= top, "{words} {:?} {top} in {w} {h}", p.bar);
            }
        }
    }
}
