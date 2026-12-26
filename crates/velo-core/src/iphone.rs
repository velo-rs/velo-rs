//! An iPhone that is not there, for the tests, the simulator and the emulator. It answers as the specification of its
//! notification service says (see `ancs`), and it can be paired as a real one is.
use crate::ancs::{self, Ancs, ABOUT_APP, ABOUT_NOTICE, ACTS, ADDED, APP_ID, DISPLAY_NAME, DO, INCOMING, MESSAGE, MISSED, OLD, POSITIVE, REMOVED, SILENT, SUBTITLE, TITLE};
use crate::bytes::Reader;
use crate::music::{Ams, Key, Write, ARTIST, LENGTH, PLAYER, PLAYING, TRACK, VOLUME};
use crate::phone::{Bond, Known, PhoneApp, PhoneEvent, Want, Why};
use alloc::{boxed::Box, collections::VecDeque, format, string::String, vec::Vec};

/// Its apps: their addresses, and what they are called.
type App = (&'static str, &'static str);
pub const CALLS: App = (ancs::PHONE, "Phone");
pub const TEXTS: App = (ancs::MESSAGES, "Messages");
pub const WHATSAPP: App = ("net.whatsapp.WhatsApp", "WhatsApp");
/// As it is called on an iPhone that speaks Chinese.
pub const WECHAT: App = ("com.tencent.xin", "微信");
pub const TELEGRAM: App = ("ph.telegra.Telegraph", "Telegram");
pub const MAIL: App = ("com.apple.mobilemail", "Mail");
pub const CALENDAR: App = ("com.apple.mobilecal", "Calendar");

const SOCIAL: u8 = 4;
/// "Invalid parameter": it does not know this notification, or this app.
const UNKNOWN: u8 = 0xA2;

/// Something that comes up on its screen.
#[derive(Clone, Copy)]
pub struct Post<'a> {
    pub app: App,
    pub kind: u8,
    pub title: &'a str,
    pub subtitle: &'a str,
    pub text: &'a str,
    pub quiet: bool,
    /// It was there before the unit was connected.
    pub old: bool,
}
impl Default for Post<'_> {
    fn default() -> Self {
        Post { app: TEXTS, kind: SOCIAL, title: "", subtitle: "", text: "", quiet: false, old: false }
    }
}
impl<'a> Post<'a> {
    pub fn message(from: &'a str, text: &'a str) -> Self {
        Post { title: from, text, ..Post::default() }
    }
    pub fn call(who: &'a str) -> Self {
        Post { app: CALLS, kind: INCOMING, title: who, text: "Incoming Call", ..Post::default() }
    }
    pub fn missed(who: &'a str) -> Self {
        Post { app: CALLS, kind: MISSED, title: who, text: "Missed Call", ..Post::default() }
    }
}

struct Held {
    uid: u32,
    app: App,
    kind: u8,
    parts: [String; 3],
}

pub struct Iphone {
    held: Vec<Held>,
    last: u32,
    /// Bytes that go into one piece.
    room: usize,
    out: VecDeque<(bool, Vec<u8>)>,
    /// What it has been asked for, for the tests.
    pub asked: Vec<u8>,
    /// The calls that were answered (or declined) from the unit.
    pub done: Vec<(u32, bool)>,
}

impl Iphone {
    pub fn new(room: usize) -> Self {
        Self { held: Vec::new(), last: 0, room: room.max(1), out: VecDeque::new(), asked: Vec::new(), done: Vec::new() }
    }
    fn tell(&mut self, event: u8, flags: u8, kind: u8, uid: u32) {
        let mut d = Vec::from([event, flags, kind, 1]);
        d.extend_from_slice(&uid.to_le_bytes());
        self.out.push_back((true, d));
    }
    pub fn post(&mut self, p: Post) -> u32 {
        self.last += 1;
        self.held.push(Held { uid: self.last, app: p.app, kind: p.kind, parts: [p.title.into(), p.subtitle.into(), p.text.into()] });
        self.tell(ADDED, (p.quiet as u8 * SILENT) | (p.old as u8 * OLD) | ((p.kind == INCOMING) as u8 * ACTS), p.kind, self.last);
        self.last
    }
    /// It is read, or over.
    pub fn remove(&mut self, uid: u32) {
        if let Some(i) = self.held.iter().position(|h| h.uid == uid) {
            let h = self.held.remove(i);
            self.tell(REMOVED, 0, h.kind, uid);
        }
    }
    /// The next piece of what it says: whether something has come or gone, or a part of an answer.
    pub fn next(&mut self) -> Option<(bool, Vec<u8>)> {
        self.out.pop_front()
    }

    /// It is asked something. The error is the one it sends.
    pub fn control(&mut self, d: &[u8]) -> Result<(), u8> {
        const INVALID: u8 = 0xA1;
        let mut r = Reader::new(d);
        let mut answer = Vec::new();
        let mut put = |what: u8, text: &str, most: usize| {
            // It counts bytes, wherever that cuts a character.
            let b = &text.as_bytes()[..text.len().min(most)];
            answer.push(what);
            answer.extend_from_slice(&(b.len() as u16).to_le_bytes());
            answer.extend_from_slice(b);
        };
        let head = match r.u8() {
            Some(ABOUT_NOTICE) => {
                let uid = r.u32().ok_or(INVALID)?;
                let h = self.held.iter().find(|h| h.uid == uid).ok_or(UNKNOWN)?;
                let from = r.pos();
                while let Some(what) = r.u8() {
                    self.asked.push(what);
                    match what {
                        APP_ID => put(what, h.app.0, usize::MAX),
                        TITLE | SUBTITLE | MESSAGE => put(what, &h.parts[what as usize - 1], r.u16().ok_or(INVALID)? as usize),
                        _ => put(what, "", 0),
                    }
                }
                &d[..from]
            }
            Some(ABOUT_APP) => {
                let n = d[1..].iter().position(|b| *b == 0).ok_or(INVALID)?;
                let id = core::str::from_utf8(&d[1..1 + n]).map_err(|_| INVALID)?;
                let app = self.held.iter().map(|h| h.app).find(|a| a.0 == id).ok_or(UNKNOWN)?;
                for what in &d[2 + n..] {
                    self.asked.push(*what);
                    put(*what, if *what == DISPLAY_NAME { app.1 } else { "" }, usize::MAX);
                }
                &d[..2 + n]
            }
            Some(DO) => {
                const FAILED: u8 = 0xA3;
                let (uid, what) = r.u32().zip(r.u8()).ok_or(INVALID)?;
                let h = self.held.iter().find(|h| h.uid == uid).ok_or(UNKNOWN)?;
                if h.kind != INCOMING {
                    return Err(FAILED);
                }
                self.done.push((uid, what == POSITIVE));
                self.remove(uid);
                return Ok(());
            }
            _ => return Err(0xA0),
        };
        let all = [head, &answer].concat();
        self.out.extend(all.chunks(self.room).map(|p| (false, p.to_vec())));
        Ok(())
    }
}

/// The music on it. It answers as the specification of its media service says (see `music`).
#[derive(Default)]
pub struct Player {
    track: usize,
    playing: bool,
    /// In sixteenths, from the middle.
    louder: i32,
    closed: bool,
    /// Its clock, in milliseconds; how far it had got when it was last started, and when that was.
    pub now: u32,
    place: u32,
    since: u32,
    /// What it was asked to tell about.
    told: Vec<(u8, u8)>,
    out: VecDeque<(bool, Vec<u8>)>,
}
/// The title, who plays it, and how many seconds it has.
const TRACKS: [(&str, &str, u32); 3] = [("Morning on the pass", "The Lanterns", 214), ("Zürich by night", "Café Sonata", 187), ("山の歌", "風", 251)];

impl Player {
    fn tell(&mut self, whom: u8, what: u8) {
        if !self.told.contains(&(whom, what)) {
            return;
        }
        let (title, artist, seconds) = if self.closed { ("", "", 0) } else { TRACKS[self.track] };
        let text = match (whom, what) {
            (TRACK, ARTIST) => artist.into(),
            (TRACK, LENGTH) => format!("{seconds}.0"),
            (TRACK, _) => title.into(),
            (PLAYER, PLAYING) => format!("{0},{0}.0,{1}", self.playing as u8, self.place() as f32 / 1000.0),
            _ => format!("{}", (8 + self.louder) as f32 / 16.0),
        };
        self.out.push_back((false, [&[whom, what, 0], text.as_bytes()].concat()));
    }
    fn tell_all(&mut self) {
        self.out.push_back((true, if self.closed { Vec::new() } else { Vec::from([0, 1, 2, 3, 4, 5, 6]) }));
        self.told.clone().into_iter().for_each(|(whom, what)| self.tell(whom, what));
    }
    fn place(&self) -> u32 {
        self.place + if self.playing { self.now.wrapping_sub(self.since) } else { 0 }
    }
    /// The app is closed.
    pub fn close(&mut self) {
        (self.closed, self.playing) = (true, false);
        self.tell_all();
    }
    fn left(&mut self) {
        self.told.clear();
        self.out.clear();
    }
    /// What it says: which keys there are, or something about what it plays.
    pub fn next(&mut self) -> Option<(bool, Vec<u8>)> {
        self.out.pop_front()
    }
    pub fn write(&mut self, w: &Write) -> Result<(), u8> {
        match w {
            Write::Update(d) => {
                let (whom, what) = d.split_first().ok_or(0xA1)?;
                self.told.extend(what.iter().map(|w| (*whom, *w)));
                self.tell_all();
            }
            Write::Key(_) if self.closed => return Err(0xA0),
            Write::Key(k) => match Key::ALL.into_iter().find(|x| *x as u8 == *k).ok_or(0xA1)? {
                Key::Play => {
                    (self.place, self.since) = (self.place(), self.now);
                    self.playing ^= true;
                    self.tell(PLAYER, PLAYING);
                }
                k @ (Key::Next | Key::Previous) => {
                    self.track = (self.track + if k == Key::Next { 1 } else { TRACKS.len() - 1 }) % TRACKS.len();
                    (self.place, self.since) = (0, self.now);
                    [(TRACK, ARTIST), (TRACK, crate::music::TITLE), (TRACK, LENGTH), (PLAYER, PLAYING)].into_iter().for_each(|(a, b)| self.tell(a, b));
                }
                k => {
                    self.louder = (self.louder + if k == Key::Louder { 1 } else { -1 }).clamp(-8, 8);
                    self.tell(PLAYER, VOLUME);
                }
            },
        }
        Ok(())
    }
}

/// The radio and an iPhone together, as the rest of the unit sees them. One step is one second.
#[derive(Default)]
pub struct Pretend {
    t: u32,
    /// How far pairing has got, in seconds.
    pairing: Option<u32>,
    /// What the rider has said to the number.
    said: Option<bool>,
    talk: Option<(Ancs, Iphone)>,
    ams: Ams,
    pub player: Player,
    ringing: Option<(u32, u32)>,
    /// The iPhone does not let the unit see its notifications yet.
    pub shy: bool,
    /// It is somewhere else.
    pub away: bool,
    /// It has nothing to say by itself.
    pub silent: bool,
}

/// What it has to say by itself, one after the other.
const STORY: [(App, &str, &str, &str); 9] = [
    (TEXTS, "Anna", "", "Are you nearly there? We are sitting outside, by the lake."),
    (CALLS, "Mum", "", ""),
    (WHATSAPP, "Sunday ride", "Ben", "Coffee at the top?"),
    (TEXTS, "Zoé", "", "OK"),
    (CALENDAR, "Dentist", "", "Tomorrow at 9:00"),
    (WECHAT, "李雷", "", "你到了吗？"),
    (MAIL, "Bike shop", "Your new tyres", "They are here. We are open until six."),
    (TELEGRAM, "Club", "Zoé", "Same time next week?"),
    (WHATSAPP, "Anna", "", "Bring some bread, please, and two bottles of the good apple juice if the shop is still open."),
];

impl Pretend {
    /// The one that is always paired.
    pub fn bond() -> Bond {
        Bond { addr: [0xC0, 1, 2, 3, 4, 5], kind: 0, key: [7; 16], irk: [8; 16], own: Some([9; 16]) }
    }
    /// The same with some apps, all but one of them switched on.
    pub fn known() -> Known {
        let app = |a: App, name: &str, on| PhoneApp { app: ancs::app_number(a.0), on, name: name.into() };
        let apps = [app(WHATSAPP, "WhatsApp", true), app(WECHAT, "WeChat", true), app(TELEGRAM, "Telegram", true), app(MAIL, "Mail", true), app(CALENDAR, "Calendar", false)];
        Known { bond: Self::bond(), apps: Vec::from(apps) }
    }
    /// The rider has compared the numbers.
    pub fn answer(&mut self, same: bool) {
        self.said = Some(same);
    }
    /// The rider answers a call, or declines it.
    pub fn act(&mut self, uid: u32, answer: bool) {
        if let Some(t) = &mut self.talk {
            t.0.act(uid, answer);
        }
    }
    /// The rider presses a key for the music.
    pub fn key(&mut self, k: Key) {
        if self.talk.is_some() {
            self.ams.press(k);
        }
    }
    /// The calls that were answered, or declined, from the unit.
    pub fn done(&self) -> &[(u32, bool)] {
        self.talk.as_ref().map_or(&[], |t| &t.1.done)
    }
    /// Something comes up on its screen now.
    pub fn post(&mut self, p: Post) -> Option<u32> {
        self.talk.as_mut().map(|t| t.1.post(p))
    }
    /// The same is read there, or over.
    pub fn remove(&mut self, uid: u32) {
        if let Some(t) = &mut self.talk {
            t.1.remove(uid);
        }
    }

    pub fn step(&mut self, w: &Want) -> Vec<PhoneEvent> {
        self.t += 1;
        let mut o = Vec::new();
        let allowed = match w {
            Want::Keep(_, a) if !self.away => a.clone(),
            _ => {
                if self.talk.take().is_some() {
                    o.push(PhoneEvent::Down);
                }
                self.ringing = None;
                if *w == Want::Pair { self.pair(&mut o) } else { (self.pairing, self.said) = (None, None) }
                return o;
            }
        };
        (self.pairing, self.said) = (None, None);
        if self.talk.is_none() {
            let mut p = Iphone::new(100);
            // Yesterday's.
            for i in 0..3 {
                p.post(Post { old: true, ..Post::message("Old", &format!("{i}")) });
            }
            self.talk = Some((Ancs::new(allowed.clone()), p));
            self.player.left();
            self.ams.begin();
            o.push(PhoneEvent::Up);
            o.push(PhoneEvent::Access(!self.shy));
        }
        // The music does not depend on whether it lets its notifications be seen.
        self.player.now = self.t * 1000;
        loop {
            while let Some((keys, d)) = self.player.next() {
                if keys { self.ams.on_keys(&d) } else { self.ams.on_update(&d, self.player.now) }
            }
            let Some(w) = self.ams.next() else { break };
            let _ = self.player.write(&w);
            self.ams.on_taken();
        }
        o.extend(self.ams.news(self.player.now).map(|m| PhoneEvent::Music(Some(Box::new(m)))));
        let t = self.t;
        let Some((ancs, phone)) = self.talk.as_mut().filter(|_| !self.shy) else { return o };
        ancs.allow(allowed);
        if t % 40 == 15 && !self.silent {
            let (app, who, about, text) = STORY[(t / 40) as usize % STORY.len()];
            if app == CALLS {
                self.ringing = Some((phone.post(Post::call(who)), t));
            } else {
                phone.post(Post { app, title: who, subtitle: about, text, ..Post::default() });
            }
        }
        if let Some((uid, _)) = self.ringing.filter(|r| t - r.1 > 12) {
            self.ringing = None;
            phone.remove(uid);
            phone.post(Post::missed("Mum"));
        }
        let now = t * 1000;
        for _ in 0..50 {
            while let Some((source, d)) = phone.next() {
                if source { ancs.on_source(&d, now) } else { ancs.on_data(&d) }
            }
            match ancs.next(now) {
                Some(q) => ancs.on_taken(phone.control(&q).is_ok()),
                None => break,
            }
        }
        o.extend(core::iter::from_fn(|| ancs.news()).map(PhoneEvent::News));
        o
    }
    fn pair(&mut self, o: &mut Vec<PhoneEvent>) {
        let n = self.pairing.get_or_insert(0);
        *n += 1;
        match (*n, self.said) {
            (4, _) => o.push(PhoneEvent::Near),
            (6, _) => o.push(PhoneEvent::Compare(self.t * 7919 % 1_000_000)),
            (7.., Some(true)) => o.push(PhoneEvent::Paired(Box::new(Self::bond()))),
            (7.., Some(false)) | (36, None) => {
                o.push(PhoneEvent::Failed(if self.said.is_some() { Why::Declined } else { Why::Nobody }));
                *n = 0;
            }
            _ => {}
        }
        if *n > 6 && self.said.is_some() || *n == 0 {
            self.said = None;
        }
    }
}
