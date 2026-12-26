//! The music on the rider's iPhone: what is playing, and the keys for it. This is the Apple Media Service (AMS).
//!
//! The unit says once what it wants to know. From then on the iPhone tells it whenever that changes, whatever app plays, and
//! which keys can be used just now. Like the messages, the titles are shown and kept nowhere. How it looks is in `player`.
use crate::ancs::tidy;
use crate::units::passed;
use alloc::{collections::VecDeque, string::String, vec::Vec};

/// The service and what it consists of, the lowest byte first, as they go over the air.
pub const SERVICE: [u8; 16] = 0x89D3502B_0F36_433A_8EF4_C502AD55F8DCu128.to_le_bytes();
/// Takes the keys, and says which of them can be used;
pub const KEYS: [u8; 16] = 0x9B3C81D8_57B1_4A8A_B8DF_0E56F7CA51C2u128.to_le_bytes();
/// is told what is of interest, and says it from then on.
pub const UPDATE: [u8; 16] = 0x2F7CABCE_808D_411F_9A0C_BB92BA96C102u128.to_le_bytes();

/// Whom the iPhone tells about, and what of it.
pub(crate) const PLAYER: u8 = 0;
pub(crate) const TRACK: u8 = 2;
pub(crate) const PLAYING: u8 = 1;
pub(crate) const VOLUME: u8 = 2;
pub(crate) const ARTIST: u8 = 0;
pub(crate) const TITLE: u8 = 2;
pub(crate) const LENGTH: u8 = 3;

/// Letters of a title that are kept. The screen has room for fewer.
const LONGEST: usize = 80;
/// Presses that wait. Whoever presses more often than that has given up.
const MOST_WAITING: usize = 8;

/// The keys, by the numbers that the iPhone knows them by.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
pub enum Key {
    /// Play, or pause: whichever comes next.
    Play = 2,
    Next = 3,
    Previous = 4,
    Louder = 5,
    Quieter = 6,
}
impl Key {
    pub const ALL: [Key; 5] = [Key::Play, Key::Next, Key::Previous, Key::Louder, Key::Quieter];
}

/// What is playing.
#[derive(Clone, PartialEq, Eq, Default)]
pub struct Music {
    pub title: String,
    pub artist: String,
    pub playing: bool,
    /// How far it had got when this was told, in milliseconds, and how fast it goes on from there, in percent. How long it is.
    pub place: u32,
    pub rate: i16,
    pub length: Option<u32>,
    /// In percent.
    pub volume: Option<u8>,
    /// The keys that can be used now, a bit for each. `None`: the iPhone has not said.
    pub keys: Option<u32>,
}
impl Music {
    /// How far it has got, so many milliseconds after it was told.
    pub fn place_after(&self, ms: u32) -> u32 {
        let on = ms as i64 * self.rate as i64 / 100;
        (self.place as i64 + on).clamp(0, self.length.unwrap_or(u32::MAX) as i64) as u32
    }
    pub fn can(&self, k: Key) -> bool {
        self.keys.is_none_or(|b| b & 1 << k as u32 != 0)
    }
}
/// The titles cannot be printed by accident.
impl core::fmt::Debug for Music {
    fn fmt(&self, f: &mut core::fmt::Formatter) -> core::fmt::Result {
        f.write_str(if self.playing { "(music)" } else { "(no music)" })
    }
}

/// What to write, and where.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Write {
    Update(Vec<u8>),
    Key(u8),
}

/// The music of one connection with an iPhone.
#[derive(Default)]
pub struct Ams {
    music: Music,
    /// When it was at its place.
    since: u32,
    /// It has changed since it was last asked for.
    changed: bool,
    waiting: VecDeque<Write>,
    /// The last one has not been taken yet: until then nothing may be written.
    busy: bool,
}
impl Ams {
    /// The iPhone has this service, and listens: says what is of interest.
    pub fn begin(&mut self) {
        *self = Self { changed: true, ..Self::default() };
        self.waiting.extend([Write::Update(Vec::from([TRACK, ARTIST, TITLE, LENGTH])), Write::Update(Vec::from([PLAYER, PLAYING, VOLUME]))]);
    }
    /// Something has changed. What is too long for one message is cut off by the iPhone.
    pub fn on_update(&mut self, d: &[u8], now: u32) {
        let [whom, what, _cut, value @ ..] = d else { return };
        let before = self.music.clone();
        let m = &mut self.music;
        let line = |v| tidy(v).chars().take(LONGEST).collect();
        let number = |v: &[u8]| core::str::from_utf8(v).ok().and_then(|v| v.trim().parse::<f32>().ok()).filter(|v| v.is_finite());
        let ms = |s: f32| (s.clamp(0.0, 1e6) * 1000.0) as u32;
        match (*whom, *what) {
            (TRACK, TITLE) => {
                let title = line(value);
                // Another track begins at its beginning, also if the iPhone does not say so.
                if !m.title.is_empty() && m.title != title {
                    (m.place, self.since) = (0, now);
                }
                m.title = title;
            }
            (TRACK, ARTIST) => m.artist = line(value),
            // Radio has none.
            (TRACK, LENGTH) => m.length = number(value).map(ms).filter(|l| *l > 0),
            // How it plays, how fast, and how far it has got: "1,1.0,12.5". 2 and 3 are winding, which can be heard as well.
            (PLAYER, PLAYING) => {
                let mut v = value.split(|b| *b == b',');
                let how = v.next();
                m.playing = matches!(how, Some([b'1'..=b'3']));
                let rate = v.next().and_then(number).unwrap_or(1.0);
                m.rate = if m.playing { (rate.clamp(-300.0, 300.0) * 100.0) as i16 } else { 0 };
                (m.place, self.since) = (v.next().and_then(number).map_or(0, ms), now);
                self.changed = true;
            }
            // "0.625"
            (PLAYER, VOLUME) => m.volume = number(value).map(|v| (v.clamp(0.0, 1.0) * 100.0 + 0.5) as u8),
            _ => {}
        }
        self.changed |= *m != before;
    }
    /// Which keys can be used from now on.
    pub fn on_keys(&mut self, d: &[u8]) {
        let keys = Some(d.iter().filter(|k| **k < 32).fold(0, |b, k| b | 1 << *k));
        self.changed |= self.music.keys != keys;
        self.music.keys = keys;
    }
    pub fn press(&mut self, k: Key) {
        if self.waiting.len() < MOST_WAITING {
            self.waiting.push_back(Write::Key(k as u8));
        }
    }
    /// The iPhone has taken what was written last, or refused it: a key that cannot be used just now.
    pub fn on_taken(&mut self) {
        self.busy = false;
    }
    /// Something is on its way.
    pub fn busy(&self) -> bool {
        self.busy
    }
    pub fn next(&mut self) -> Option<Write> {
        let w = if self.busy { None } else { self.waiting.pop_front() };
        self.busy |= w.is_some();
        w
    }
    /// How it is now, if that is new.
    pub fn news(&mut self, now: u32) -> Option<Music> {
        core::mem::take(&mut self.changed).then(|| Music { place: self.music.place_after(passed(now, self.since)), ..self.music.clone() })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::iphone::Player;
    use alloc::format;

    /// Lets both talk until there is nothing left to say.
    fn talk(a: &mut Ams, p: &mut Player) -> Option<Music> {
        loop {
            while let Some((keys, d)) = p.next() {
                if keys { a.on_keys(&d) } else { a.on_update(&d, p.now) }
            }
            let Some(w) = a.next() else { return a.news(p.now) };
            assert_eq!(a.next(), None, "one after the other");
            let _ = p.write(&w);
            a.on_taken();
        }
    }

    #[test]
    fn it_says_what_is_playing_and_takes_the_keys() {
        let (mut a, mut p) = (Ams::default(), Player::default());
        assert_eq!(talk(&mut a, &mut p), None, "nobody has asked yet");
        a.begin();
        let m = talk(&mut a, &mut p).unwrap();
        assert_eq!((m.title.as_str(), m.artist.as_str(), m.playing, m.volume), ("Morning on the pass", "The Lanterns", false, Some(50)));
        assert!(Key::ALL.iter().all(|k| m.can(*k)));
        assert_eq!(talk(&mut a, &mut p), None, "only what is new");
        a.press(Key::Play);
        assert!(talk(&mut a, &mut p).unwrap().playing);
        a.press(Key::Louder);
        a.press(Key::Louder);
        a.press(Key::Next);
        let m = talk(&mut a, &mut p).unwrap();
        assert_eq!((m.title.as_str(), m.playing, m.volume), ("Zürich by night", true, Some(63)));
        a.press(Key::Previous);
        a.press(Key::Quieter);
        a.press(Key::Play);
        let m = talk(&mut a, &mut p).unwrap();
        assert_eq!((m.title.as_str(), m.playing, m.volume), ("Morning on the pass", false, Some(56)));
        // The app is closed: nothing is left, and no key does anything.
        p.close();
        let m = talk(&mut a, &mut p).unwrap();
        assert!(m.title.is_empty() && m.artist.is_empty() && !m.playing && Key::ALL.iter().all(|k| !m.can(*k)));
        a.press(Key::Play);
        assert_eq!(talk(&mut a, &mut p), None);
        // A new connection: all of it once more.
        a.begin();
        assert!(talk(&mut a, &mut p).is_some());
    }

    #[test]
    fn it_goes_on_from_where_it_was() {
        let (mut a, mut p) = (Ams::default(), Player::default());
        a.begin();
        assert_eq!(talk(&mut a, &mut p).map(|m| (m.place, m.rate, m.length)), Some((0, 0, Some(214_000))));
        a.press(Key::Play);
        let m = talk(&mut a, &mut p).unwrap();
        assert_eq!((m.place, m.rate, m.place_after(1500), m.place_after(500_000)), (0, 100, 1500, 214_000));
        // What is told later for another reason says where it is by then.
        p.now = 30_000;
        a.press(Key::Louder);
        assert_eq!(talk(&mut a, &mut p).unwrap().place, 30_000);
        a.press(Key::Play);
        let m = talk(&mut a, &mut p).unwrap();
        assert_eq!((m.place, m.rate, m.place_after(9000)), (30_000, 0, 30_000));
        // The next one, and one that does not say that it begins anew.
        a.press(Key::Next);
        assert_eq!(talk(&mut a, &mut p).map(|m| (m.place, m.length)), Some((0, Some(187_000))));
        a.on_update(b"\0\x01\x001,1.0,42", 40_000);
        a.on_update(&[&[TRACK, TITLE, 0][..], b"Another"].concat(), 50_000);
        assert_eq!(a.news(52_000).unwrap().place, 2000);
        // Half as fast; backwards; and a stream without an end.
        for (v, after) in [("1,0.5,10", 11_000), ("2,-4.0,10", 2_000), ("1,x,10", 12_000), ("1", 2_000), ("0,1.0,10", 10_000)] {
            a.on_update(&[&[PLAYER, PLAYING, 0], v.as_bytes()].concat(), 0);
            assert_eq!(a.news(0).unwrap().place_after(2000), after, "{v}");
        }
        for v in ["", "0", "-1", "NaN"] {
            a.on_update(&[&[TRACK, LENGTH, 0], v.as_bytes()].concat(), 0);
            assert_eq!(a.music.length, None, "{v:?}");
        }
    }

    #[test]
    fn whatever_comes_is_taken_apart_with_care() {
        let mut a = Ams::default();
        for d in [&[][..], &[2], &[2, 2], &[9, 9, 0, 1, 2], &[PLAYER, VOLUME, 0], &[PLAYER, VOLUME, 0, 0xff]] {
            a.on_update(d, 0);
        }
        assert_eq!(a.news(0), None);
        for (v, percent) in [("0", Some(0)), ("1.0", Some(100)), ("0.625", Some(63)), ("-3", Some(0)), ("7e9", Some(100)), ("NaN", None), ("inf", None), ("loud", None)] {
            a.on_update(&[&[PLAYER, VOLUME, 0], v.as_bytes()].concat(), 0);
            assert_eq!(a.music.volume, percent, "{v}");
        }
        for (v, playing) in [("0,0.0,1.5", false), ("1,1.0,1.5", true), ("3,2.0,1", true), ("1", true), ("12,1", false), (",", false)] {
            a.on_update(&[&[PLAYER, PLAYING, 0], v.as_bytes()].concat(), 0);
            assert_eq!(a.music.playing, playing, "{v}");
        }
        a.on_keys(&[2, 31, 32, 255]);
        assert_eq!(a.music.keys, Some(1 << 2 | 1 << 31));
        a.on_update(&[&[TRACK, TITLE, 1][..], "é".repeat(300).as_bytes(), &[0xc3]].concat(), 0);
        assert_eq!(a.music.title, "é".repeat(LONGEST));
        assert_eq!(format!("{:?}", a.music), "(no music)");
        (0..100).for_each(|_| a.press(Key::Next));
        assert_eq!(a.waiting.len(), MOST_WAITING);
    }
}
