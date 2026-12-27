//! The rider's iPhone. It is paired once; then its calls and messages come up at the bottom of the screen, where they
//! leave by themselves.
//!
//! What it says is kept nowhere: it is shown, and gone. Only the keys of the pairing and the list of its apps stay, sealed
//! like the password of the Wi-Fi. With "Do not disturb" nothing is shown, and the iPhone is not even asked.
use crate::downloads::Auxiliary;
use crate::ancs::{app_number, Allowed, News};
use crate::bytes::{put_string, Reader};
use crate::curtain::{within, LEFT, RIGHT};
use crate::dev::Setting;
use crate::faces::{Alert, ANSWER, DECLINE, STRIP_LINES, STRIP_ROOM};
use crate::guide::Hint;
use crate::icons::Icon;
use crate::letters::{signs, Drawn, Mixed, Signs, FACES};
use crate::music::Music;
use crate::net::{Request, Wifi};
use crate::nrf::{Button, Press};
use crate::pages::{answers, button, go, head, info, main, row, switch, text, Act, Kind, Mark, Page, Row};
use crate::raster::{Canvas, P};
use crate::sensors::{Address, Wanted};
use crate::sound::Sound;
use crate::theme::Theme;
use crate::ui::App;
use crate::units::passed;
use alloc::{boxed::Box, collections::VecDeque, format, string::String, vec::Vec};

/// So long the unit can be found and paired, and only while the page for it is open.
const PAIR_MS: u32 = 180_000;
/// Not found by then: there is another way.
const HELP_MS: u32 = 45_000;
/// The iPhone does not wait longer for the answer to the number.
const COMPARE_MS: u32 = 30_000;
/// A finger or a button that was on its way already is no answer.
const TOO_SOON_MS: u32 = 700;
/// How long a message stays. A call stays while it rings, but never longer than this.
pub(crate) const MESSAGE_MS: u32 = 8_000;
const RING_MS: u32 = 60_000;
/// What could not be shown for so long is no news any more; and so many may wait.
const OLD_MS: u32 = 120_000;
const MOST_WAITING: usize = 3;
/// Messages that follow each other like this make one sound.
const TOGETHER_MS: u32 = 10_000;
/// The iPhone reports a missed call after every one that was not taken. Whoever has just seen it ring knows that.
const SAME_CALL_MS: u32 = 90_000;
/// Off the route: so long that comes before a message.
const LOST_MS: u32 = 6_000;
pub const MOST_APPS: usize = 24;
/// Letters of an app's name.
const APP_NAME: usize = 20;

/// Apps with a sign of their own, by their address in the App Store, and what they are called here if the iPhone writes
/// that in letters the unit does not have.
const APPS: [(&str, &str, Icon); 47] = [
    ("net.whatsapp.WhatsApp", "WhatsApp", Icon::WhatsApp),
    ("net.whatsapp.WhatsAppSMB", "WhatsApp Business", Icon::WhatsApp),
    ("com.tencent.xin", "WeChat", Icon::WeChat),
    ("ph.telegra.Telegraph", "Telegram", Icon::Telegram),
    ("org.whispersystems.signal", "Signal", Icon::Signal),
    ("com.facebook.Messenger", "Messenger", Icon::Messenger),
    ("com.hammerandchisel.discord", "Discord", Icon::Discord),
    ("jp.naver.line", "LINE", Icon::Line),
    ("com.viber", "Viber", Icon::Viber),
    ("com.tencent.mqq", "QQ", Icon::Qq),
    ("com.iwilab.KakaoTalk", "KakaoTalk", Icon::KakaoTalk),
    ("ch.threema.iapp", "Threema", Icon::Threema),
    ("com.toyopagroup.picaboo", "Snapchat", Icon::Snapchat),
    ("com.google.Dynamite", "Google Chat", Icon::GoogleChat),
    ("com.tinyspeck.chatlyio", "Slack", Icon::Message),
    ("com.microsoft.skype.teams", "Teams", Icon::Message),
    ("com.laiwang.DingTalk", "DingTalk", Icon::Message),
    ("com.tencent.ww", "WeCom", Icon::Message),
    ("com.bytedance.ee.lark", "Feishu", Icon::Message),
    ("im.vector.app", "Element", Icon::Message),
    ("com.apple.mobilemail", "Mail", Icon::Mail),
    ("com.google.Gmail", "Gmail", Icon::Gmail),
    ("com.microsoft.Office.Outlook", "Outlook", Icon::Mail),
    ("ch.protonmail.protonmail", "Proton Mail", Icon::Mail),
    ("com.readdle.smartemail", "Spark", Icon::Mail),
    ("com.yahoo.Aerogram", "Yahoo Mail", Icon::Mail),
    ("com.fastmail.FastMail", "Fastmail", Icon::Mail),
    ("com.airmailapp.iphone", "Airmail", Icon::Mail),
    ("com.tencent.qqmail", "QQ Mail", Icon::Mail),
    ("com.netease.mailmaster", "NetEase Mail", Icon::Mail),
    ("com.apple.mobilecal", "Calendar", Icon::Event),
    ("com.google.calendar", "Google Calendar", Icon::Event),
    ("com.burbn.instagram", "Instagram", Icon::Instagram),
    ("com.facebook.Facebook", "Facebook", Icon::Facebook),
    ("com.atebits.Tweetie2", "X", Icon::X),
    ("com.burbn.barcelona", "Threads", Icon::Threads),
    ("com.reddit.Reddit", "Reddit", Icon::Reddit),
    ("com.zhiliaoapp.musically", "TikTok", Icon::TikTok),
    ("com.ss.iphone.ugc.Aweme", "Douyin", Icon::TikTok),
    ("com.google.ios.youtube", "YouTube", Icon::YouTube),
    ("com.xingin.discover", "Xiaohongshu", Icon::Xiaohongshu),
    ("com.sina.weibo", "Weibo", Icon::Weibo),
    ("org.joinmastodon.app", "Mastodon", Icon::Mastodon),
    ("xyz.blueskyweb.app", "Bluesky", Icon::Bluesky),
    ("com.alipay.iphoneclient", "Alipay", Icon::Alipay),
    ("com.strava.stravaride", "Strava", Icon::Strava),
    ("de.komoot.berlinbikeapp", "komoot", Icon::Komoot),
];
/// The same by their numbers, worked out when this is compiled.
const BY_NUMBER: [u32; APPS.len()] = {
    let (mut o, mut i) = ([0; APPS.len()], 0);
    while i < APPS.len() {
        o[i] = app_number(APPS[i].0);
        i += 1;
    }
    o
};
fn known_app(app: u32) -> Option<(&'static str, Icon)> {
    BY_NUMBER.iter().position(|n| *n == app).map(|i| (APPS[i].1, APPS[i].2))
}
/// What shows at a glance which app it is from; 0 is the iPhone's own messages.
fn app_icon(app: u32) -> Icon {
    if app == 0 { Icon::Message } else { known_app(app).map_or(Icon::Bell, |a| a.1) }
}

/// What it takes to recognise the iPhone and to talk to it unheard, made when it was paired.
#[derive(Clone, PartialEq, Eq)]
pub struct Bond {
    /// The address it always has, though it never shows it, and which kind that is.
    pub addr: Address,
    pub kind: u8,
    /// The key of the connection;
    pub key: [u8; 16],
    /// and that by which its changing addresses are recognised.
    pub irk: [u8; 16],
    /// The other way round: by this it recognises the unit, whose address changes as well. An iPhone that was paired before
    /// there was such a key knows the unit by the one address it had, so for that one it has to keep it.
    pub own: Option<[u8; 16]>,
}
impl core::fmt::Debug for Bond {
    fn fmt(&self, f: &mut core::fmt::Formatter) -> core::fmt::Result {
        f.write_str("(keys)")
    }
}

/// An app that has had something to say, by its number (see `ancs::app_number`).
#[derive(Clone, PartialEq, Eq)]
pub struct PhoneApp {
    pub app: u32,
    pub on: bool,
    pub name: String,
}

/// What is remembered of the iPhone. It leaves the memory only sealed.
#[derive(Clone, PartialEq, Eq)]
pub struct Known {
    pub bond: Bond,
    pub apps: Vec<PhoneApp>,
}
impl core::fmt::Debug for Known {
    fn fmt(&self, f: &mut core::fmt::Formatter) -> core::fmt::Result {
        f.write_str("(an iPhone)")
    }
}
impl Known {
    const VERSION: u8 = 2;
    /// Whether a new app would find a place on the list. Without one it could not be switched off, so it must not speak.
    fn has_room(&self) -> bool {
        self.apps.len() < MOST_APPS || self.apps.iter().any(|a| a.on)
    }
    /// To be sealed, and then wiped.
    pub fn encode(&self) -> Vec<u8> {
        let b = &self.bond;
        let mut o = Vec::with_capacity(64 + self.apps.len().min(MOST_APPS) * 48);
        o.extend([Self::VERSION, b.kind]);
        [&b.addr[..], &b.key, &b.irk].into_iter().for_each(|p| o.extend_from_slice(p));
        o.push(b.own.is_some() as u8);
        o.extend_from_slice(b.own.as_ref().map_or(&[], |k| k));
        o.push(self.apps.len().min(MOST_APPS) as u8);
        for a in self.apps.iter().take(MOST_APPS) {
            o.extend_from_slice(&a.app.to_le_bytes());
            o.push(a.on as u8);
            put_string(&mut o, &a.name);
        }
        o
    }
    pub fn decode(d: &[u8]) -> Option<Known> {
        let mut r = Reader::new(d);
        if r.u8()? != Self::VERSION {
            return None;
        }
        let kind = r.u8()?;
        let mut bond = Bond { kind, addr: r.take(6)?.try_into().ok()?, key: r.take(16)?.try_into().ok()?, irk: r.take(16)?.try_into().ok()?, own: None };
        if r.u8()? != 0 {
            bond.own = Some(r.take(16)?.try_into().ok()?);
        }
        let mut apps = Vec::new();
        for _ in 0..r.u8()? {
            let (app, on) = (r.u32()?, r.u8()? != 0);
            apps.push(PhoneApp { app, on, name: r.string()?.chars().take(APP_NAME).collect() });
        }
        (r.is_empty() && apps.len() <= MOST_APPS).then_some(Known { bond, apps })
    }
}

/// What the Bluetooth radio should do about the iPhone.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub enum Want {
    #[default]
    Nothing,
    /// Let itself be found and paired.
    Pair,
    /// Stay in touch with this one and no other, and listen to this much of it.
    Keep(Bond, Allowed),
}
/// All that the Bluetooth radio should be doing.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Task {
    pub sensors: Wanted,
    pub phone: Want,
}
impl Task {
    pub fn on(&self) -> bool {
        self.sensors.on() || self.phone != Want::Nothing
    }
}

/// Why it is not paired.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Why {
    /// Somebody said no, here or there.
    Declined,
    /// Nobody came, or nobody answered.
    Nobody,
    /// The iPhone wanted to talk with keys that are not here any more.
    OldKeys,
    /// It would have been connected, but not safely.
    Weak,
}

#[derive(Clone, Debug, PartialEq)]
pub enum PhoneEvent {
    /// An iPhone has come to be paired.
    Near,
    /// Both screens show this number.
    Compare(u32),
    Paired(Box<Bond>),
    Failed(Why),
    /// Connected, and nobody can listen; or not any more.
    Up,
    Down,
    /// Whether it lets its notifications be seen.
    Access(bool),
    /// It does not know this unit any more: there it was removed.
    Forgotten,
    News(News),
    /// What it plays now, or that it does not say.
    Music(Option<Box<Music>>),
}

struct Pairing {
    since: u32,
    /// An iPhone is there.
    near: bool,
}

/// The question whether both show the same number.
pub(crate) struct Compare {
    number: u32,
    since: u32,
}

struct Call {
    uid: u32,
    /// As the iPhone has it.
    who: String,
    /// It can be answered and declined from here.
    acts: bool,
    since: u32,
    /// The rider does not want to see it any more.
    closed: bool,
}

struct Waiting {
    uid: u32,
    icon: Icon,
    /// Whom it is from and what it says, as it came; and what stands there if the first cannot be shown.
    from: String,
    or: String,
    text: String,
    since: u32,
}
/// What stands in the place of a text that cannot be shown.
const NO_TEXT: &str = "New message";

#[derive(Default)]
pub(crate) struct Phone {
    pub known: Option<Known>,
    up: bool,
    access: Option<bool>,
    /// The iPhone was told to forget the unit.
    forgotten: bool,
    pairing: Option<Pairing>,
    pub compare: Option<Compare>,
    trouble: Option<Why>,
    call: Option<Call>,
    waiting: VecDeque<Waiting>,
    /// The one that is on the screen. Letters may come that it had to do without.
    shown: Option<Waiting>,
    /// When a message last made a sound, and when the last call rang.
    sounded: Option<u32>,
    rang: Option<u32>,
    /// What it plays, while it is connected and says so, and when it said that. The key that was pressed last, and when.
    pub music: Option<Music>,
    pub music_at: u32,
    pub pressed: Option<(crate::music::Key, u32)>,
}

impl Phone {
    pub fn up(&self) -> bool {
        self.up
    }
    /// Lets go of what it has said.
    fn hush(&mut self) {
        (self.call, self.shown) = (None, None);
        self.waiting.clear();
    }
}

impl<'a> App<'a> {
    /// What the Bluetooth radio should do now.
    pub fn bluetooth_task(&self) -> Task {
        Task { sensors: self.wanted_sensors(), phone: self.wanted_phone() }
    }
    pub fn wanted_phone(&self) -> Want {
        match &self.phone.known {
            // Like the sensors, it waits while Wi-Fi has the antenna.
            _ if self.sensors_wait() => Want::Nothing,
            Some(k) => Want::Keep(k.bond.clone(), self.allowed(k)),
            None if self.phone.pairing.is_some() => Want::Pair,
            None => Want::Nothing,
        }
    }
    fn allowed(&self, k: &Known) -> Allowed {
        let on = |s| self.settings.on(s);
        if on(Setting::Quiet) {
            return Allowed::default();
        }
        Allowed { calls: on(Setting::Calls), messages: on(Setting::Messages), apps: Some(k.apps.iter().map(|a| (a.app, a.on)).collect()), others: k.has_room() }
    }
    /// Something of the rider's needs Bluetooth, and why Wi-Fi was switched off for it.
    pub(crate) fn need_bluetooth(&self) -> bool {
        self.sensors.need_bluetooth() || self.phone.known.is_some()
    }
    pub(crate) fn wifi_gave_way(&self) -> &'static str {
        if self.sensors.need_bluetooth() { "Wi-Fi off for sensors" } else { "Wi-Fi off for your iPhone" }
    }
    pub(crate) fn has_phone(&self) -> bool {
        self.phone.known.is_some()
    }
    /// Pairs one without asking; for the simulator.
    pub fn trust_phone(&mut self, k: Known) {
        self.phone.known = Some(k);
    }

    // ---- pairing ----

    pub fn pair_phone(&mut self, now: u32) {
        if self.progress.is_none() && self.wifi != Wifi::Off {
            self.wifi_off();
        }
        self.phone.trouble = None;
        self.phone.pairing = Some(Pairing { since: now, near: false });
        self.open_page(Page::PairPhone);
    }
    pub(crate) fn forget_phone(&mut self) {
        self.phone = Phone::default();
        self.drop_phone_alert();
        // The next one starts afresh.
        self.settings.set(Setting::Quiet, false);
        self.save_settings();
        self.back(false);
    }
    fn end_pairing(&mut self, why: Option<Why>) {
        if self.phone.compare.take().is_some() {
            self.send(Request::PhoneAnswer(false));
        }
        if self.phone.pairing.take().is_some() {
            self.phone.trouble = why;
            if matches!(self.pages.last().map(|o| &o.page), Some(Page::PairPhone)) {
                self.back(false);
            }
        }
        self.dirty = true;
    }
    fn compared(&mut self, same: bool, now: u32) {
        if self.phone.compare.as_ref().is_some_and(|c| passed(now, c.since) >= TOO_SOON_MS) {
            self.phone.compare = None;
            self.send(Request::PhoneAnswer(same));
            if !same {
                self.end_pairing(Some(Why::Declined));
            }
            self.dirty = true;
        }
    }
    /// Takes the button if the number waits for its answer. The right one is below "Yes".
    pub(crate) fn compare_button(&mut self, b: Button, p: Press, now: u32) -> bool {
        if self.phone.compare.is_none() || (b, p) == (Button::Power, Press::Held) {
            return false;
        }
        if p == Press::Click {
            self.compared(b == Button::Right, now);
        }
        true
    }
    pub(crate) fn compare_touch(&mut self, at: P, now: u32) {
        if within(RIGHT, at) {
            self.compared(true, now);
        } else if within(LEFT, at) {
            self.compared(false, now);
        }
    }
    fn step_pairing(&mut self, now: u32) {
        let Some(p) = &self.phone.pairing else { return };
        let open = matches!(self.pages.last().map(|o| &o.page), Some(Page::PairPhone));
        if !open || self.sensors_wait() {
            // Left, or Wi-Fi was switched on.
            self.end_pairing(None);
        } else if self.sensors.failed || passed(now, p.since) > PAIR_MS || self.phone.compare.as_ref().is_some_and(|c| passed(now, c.since) > COMPARE_MS) {
            self.end_pairing(Some(Why::Nobody));
        } else {
            // The ring around the number, and the time left.
            self.dirty = true;
        }
    }

    // ---- what it says ----

    pub fn on_phone(&mut self, e: PhoneEvent, now: u32) {
        self.dirty |= self.phone.compare.is_some() || matches!(self.pages.last().map(|o| &o.page), Some(Page::Phone | Page::PairPhone | Page::Music | Page::Settings));
        match e {
            PhoneEvent::Near => {
                if let Some(p) = &mut self.phone.pairing {
                    p.near = true;
                }
            }
            PhoneEvent::Compare(number) if self.phone.pairing.is_some() => {
                self.phone.compare = Some(Compare { number, since: now });
                self.leaving = None;
                self.hide_logo();
                self.play(Sound::Note);
                self.dirty = true;
            }
            // Nobody has asked for it.
            PhoneEvent::Compare(_) => self.send(Request::PhoneAnswer(false)),
            PhoneEvent::Paired(bond) => {
                // The page was left at the last moment: then it was not wanted.
                if self.phone.pairing.take().is_none() {
                    return;
                }
                self.phone.compare = None;
                self.phone.known = Some(Known { bond: *bond, apps: Vec::new() });
                self.save_settings();
                self.back(false);
                self.play(Sound::Note);
                self.say("iPhone paired", now);
            }
            PhoneEvent::Failed(why) => {
                self.phone.compare = None;
                self.end_pairing(Some(why));
            }
            PhoneEvent::Up => (self.phone.up, self.phone.forgotten) = (true, false),
            PhoneEvent::Down => self.phone_gone(),
            PhoneEvent::Access(may) => self.phone.access = Some(may),
            PhoneEvent::Forgotten => self.phone.forgotten = true,
            PhoneEvent::News(n) => self.on_phone_news(n, now),
            // What was on its way when the connection ended is not wanted any more.
            PhoneEvent::Music(m) => {
                self.phone.music = m.filter(|_| self.phone.up).map(|m| *m);
                (self.phone.music_at, self.dirty) = (now, true);
                self.ask_for_music_letters(now);
            }
        }
    }
    fn phone_gone(&mut self) {
        (self.phone.up, self.phone.access) = (false, None);
        self.dirty |= self.phone.music.take().is_some();
        // Nobody can say when it stops ringing.
        self.phone.call = None;
        self.end_call_alert();
    }
    /// The radio is off. What the iPhone has said leaves the screen, too.
    pub(crate) fn unplug_phone(&mut self) {
        self.phone_gone();
        self.phone.hush();
        self.drop_phone_alert();
    }

    /// Only what can be shown, with the letters of the unit and those that have been drawn; nothing at all if that is too little
    /// to make sense.
    pub(crate) fn readable(&self, s: &str) -> String {
        legible(s, self.fonts.mixed())
    }
    /// The same with the unit's own letters alone: for lists, and where a text stands for a moment only.
    fn plain(&self, s: &str) -> String {
        legible(s, Mixed { font: &self.fonts.text, more: &Default::default() })
    }
    /// Has the letters drawn that these need and the unit does not have, if there is a file with them.
    fn ask_for_letters(&mut self, texts: &[&str], now: u32) {
        /// More do not fit on the screen.
        const MOST: usize = 160;
        if !self.letters_here().contains(&true) {
            return;
        }
        let mut v: Vec<String> = Vec::new();
        for g in texts.iter().flat_map(|t| self.fonts.mixed().missing(t)) {
            if v.len() < MOST && !v.contains(&g) {
                v.push(g);
            }
        }
        if !v.is_empty() {
            self.fonts.letters.wait(now);
            self.send(Request::Letters(Signs(v)));
        }
    }
    fn ask_for_music_letters(&mut self, now: u32) {
        if let Some((a, b)) = self.phone.music.as_ref().map(|m| (m.title.clone(), m.artist.clone())) {
            self.ask_for_letters(&[&a, &b], now);
        }
    }
    pub(crate) fn letters_here(&self) -> [bool; 2] {
        self.storage.as_ref().map_or([false; 2], |s| s.letters)
    }
    /// Files with letters have come or gone.
    pub(crate) fn letters_changed(&mut self, now: u32) {
        self.fonts.letters.forget();
        self.ask_for_music_letters(now);
    }
    /// They are drawn. What is on the screen already had to do without them.
    pub(crate) fn on_letters(&mut self, d: Drawn, now: u32) {
        self.fonts.letters.add(d);
        self.dirty = true;
        let new = match (&self.alert, &self.phone.call, &self.phone.shown) {
            (Some(a), Some(c), _) if a.rings() && a.phone == Some(c.uid) => Some((self.caller(c), Vec::new())),
            (Some(a), _, Some(w)) if a.phone == Some(w.uid) => Some(self.written(w)),
            _ => None,
        };
        if let (Some(a), Some(new)) = (&mut self.alert, new) {
            (a.title, a.lines) = new;
        }
        self.step_phone(now);
    }
    /// Who calls, for the strip.
    fn caller(&self, c: &Call) -> String {
        self.fonts.mixed().fit(&or(self.readable(&c.who), "Incoming call"), STRIP_ROOM)
    }
    /// A message for the strip: whom it is from, and what it says in lines that fit.
    fn written(&self, w: &Waiting) -> (String, Vec<String>) {
        let m = self.fonts.mixed();
        (m.fit(&or(self.readable(&w.from), &w.or), STRIP_ROOM), m.wrap_most(&or(self.readable(&w.text), NO_TEXT), STRIP_ROOM, STRIP_LINES))
    }
    fn on_phone_news(&mut self, n: News, now: u32) {
        // What was asked for just before "Do not disturb" or Wi-Fi was switched on.
        if self.settings.on(Setting::Quiet) || self.sensors_wait() || self.phone.known.is_none() {
            return;
        }
        match n {
            News::Ring { uid, who, acts } => {
                self.ask_for_letters(&[&who], now);
                self.phone.rang = Some(now);
                match &mut self.phone.call {
                    // The name is known now.
                    Some(c) if c.uid == uid => (c.who, c.acts) = (who, acts),
                    _ => {
                        self.phone.call = Some(Call { uid, who, acts, since: now, closed: false });
                        self.phone_sound(Sound::Ring);
                    }
                }
                self.end_call_alert();
                self.show_call(now);
            }
            News::Missed { uid, who } => {
                if self.phone.rang.is_some_and(|t| passed(now, t) < SAME_CALL_MS) {
                    return;
                }
                self.phone_message(Waiting { uid, icon: Icon::Call, from: who, or: "Unknown caller".into(), text: "Missed call".into(), since: now }, false, now);
            }
            News::Message { uid, app, from, text, quiet } => {
                let name = self.phone.known.iter().flat_map(|k| &k.apps).find(|a| a.app == app).map_or("Message", |a| &a.name);
                let or = name.into();
                self.phone_message(Waiting { uid, icon: app_icon(app), from, or, text, since: now }, quiet, now);
            }
            News::Gone(uid) => {
                self.phone.waiting.retain(|w| w.uid != uid);
                if self.phone.call.as_ref().is_some_and(|c| c.uid == uid) {
                    self.phone.call = None;
                    self.phone.rang = Some(now);
                }
                if self.alert.as_ref().is_some_and(|a| a.phone == Some(uid)) {
                    self.alert = None;
                    self.dirty = true;
                }
            }
            News::App { app, name } => self.new_app(app, &name),
            News::Acted { answer, well } => self.say(match (well, answer) {
                (true, true) => "Answered on your iPhone",
                (true, false) => "Call declined",
                (false, _) => "Please use your iPhone",
            }, now),
        }
    }
    fn phone_sound(&mut self, s: Sound) {
        if self.settings.on(Setting::PhoneSound) {
            self.play(s);
        }
    }
    fn phone_message(&mut self, w: Waiting, quiet: bool, now: u32) {
        if !quiet && self.phone.sounded.is_none_or(|t| passed(now, t) > TOGETHER_MS) {
            self.phone.sounded = Some(now);
            self.phone_sound(Sound::Note);
        }
        if self.typing() {
            // The keys are at the bottom. In place of the title there is room for a line or two.
            return self.say(&format!("{}: {}", or(self.plain(&w.from), &w.or), or(self.plain(&w.text), NO_TEXT)), now);
        }
        if self.phone.waiting.len() >= MOST_WAITING {
            self.phone.waiting.pop_front();
        }
        self.ask_for_letters(&[&w.from, &w.text], now);
        self.phone.waiting.push_back(w);
        self.show_waiting(now);
    }
    /// An app that has had nothing to say before. It is on the list now, and switched on until the rider says otherwise.
    fn new_app(&mut self, app: u32, name: &str) {
        let own = self.plain(name);
        let name = match known_app(app) {
            Some((plain, _)) if own != name => plain.into(),
            _ => own,
        };
        let name: String = name.chars().take(APP_NAME).collect();
        let Some(k) = self.phone.known.as_mut().filter(|k| !k.apps.iter().any(|a| a.app == app)) else { return };
        if k.apps.len() >= MOST_APPS {
            // The one that has been there longest makes room: it comes back as it was, with its next notification. Never one
            // that is switched off: it would come back switched on.
            let Some(i) = k.apps.iter().position(|a| a.on) else { return };
            k.apps.remove(i);
        }
        let name = if name.trim().is_empty() { format!("App {}", app % 1000) } else { name.trim().into() };
        k.apps.push(PhoneApp { app, on: true, name });
        self.save_soon();
    }

    // ---- showing it ----

    /// The way needs all of the rider's attention: a turn is close, a bend too sharp, or the route was just left.
    fn way_comes_first(&self, now: u32) -> bool {
        self.hint.is_some_and(|((key, near), since)| match key.0 {
            Hint::Turn | Hint::Bend => near >= 2,
            Hint::Off | Hint::WrongWay => passed(now, since) < LOST_MS,
        })
    }
    /// The same, if it can be seen: nobody rides along the route while a page or the control centre is open.
    fn way_needs_room(&self, now: u32) -> bool {
        self.pages.is_empty() && !self.control && self.way_comes_first(now)
    }
    fn covered(&self) -> bool {
        self.consent.is_some() || self.leaving.is_some() || self.update.is_some() || self.logo.is_some() || self.phone.compare.is_some() || self.typing()
    }
    fn show_call(&mut self, now: u32) {
        let Some(c) = self.phone.call.as_ref().filter(|c| !c.closed) else { return };
        if self.typing() {
            // Once is enough there; the strip comes when the keyboard is closed.
            if c.since == now {
                self.say(&format!("{} is calling", or(self.plain(&c.who), "Somebody")), now);
            }
            return;
        }
        // The question whether to record the ride can wait, and so can a message. A lap is over soon.
        if self.covered() || self.alert.as_ref().is_some_and(|a| a.phone.is_none()) || self.fonts.letters.awaited(now) {
            return;
        }
        let (uid, title, acts) = (c.uid, self.caller(c), c.acts && !self.way_needs_room(now));
        self.alert = Some(Alert { icon: Icon::Call, title, line: "Incoming call".into(), lines: Vec::new(), lap: None, number: 0, ask: None, phone: Some(uid), acts, since: now });
        self.dirty = true;
    }
    fn show_waiting(&mut self, now: u32) {
        self.phone.waiting.retain(|w| passed(now, w.since) < OLD_MS);
        if self.phone.waiting.is_empty() || self.alert.is_some() || self.covered() || self.way_needs_room(now) || self.fonts.letters.awaited(now) {
            return;
        }
        let Some(w) = self.phone.waiting.pop_front() else { return };
        let (title, lines) = self.written(&w);
        self.alert = Some(Alert { icon: w.icon, title, line: String::new(), lines, lap: None, number: 0, ask: None, phone: Some(w.uid), acts: false, since: now });
        (self.phone.shown, self.dirty) = (Some(w), true);
    }
    fn end_call_alert(&mut self) {
        if self.alert.as_ref().is_some_and(|a| a.rings()) {
            self.alert = None;
            self.dirty = true;
        }
    }
    fn drop_phone_alert(&mut self) {
        if self.alert.as_ref().is_some_and(|a| a.phone.is_some()) {
            self.alert = None;
            self.dirty = true;
        }
    }
    /// The buttons for a call take a row more. While a turn needs that, there is only the name.
    fn make_room_for_way(&mut self, now: u32) {
        let acts = self.phone.call.as_ref().is_some_and(|c| c.acts) && !self.way_needs_room(now);
        if let Some(a) = self.alert.as_mut().filter(|a| a.rings() && a.acts != acts) {
            // What a button does has changed: one that is on its way already means something else.
            (a.acts, a.since) = (acts, now);
            self.dirty = true;
        }
    }
    fn take_call(&mut self, answer: bool, now: u32) {
        if self.alert.as_ref().is_some_and(|a| passed(now, a.since) >= TOO_SOON_MS) {
            if let Some(uid) = self.alert.take().and_then(|a| a.phone) {
                self.send(Request::PhoneCall { uid, answer });
            }
            self.phone_alert_closed();
            self.dirty = true;
        }
    }
    /// The left button declines and the right one answers, as it says above them. The third only closes the strip.
    pub(crate) fn call_button(&mut self, b: Button, now: u32) -> bool {
        let acts = b != Button::Power && self.alert.as_ref().is_some_and(|a| a.acts);
        if acts {
            self.take_call(b == Button::Right, now);
        }
        acts
    }
    pub(crate) fn call_touch(&mut self, at: P, now: u32) -> bool {
        let on = |b| within(b, at);
        let acts = self.alert.as_ref().is_some_and(|a| a.acts) && (on(ANSWER) || on(DECLINE));
        if acts {
            self.take_call(on(ANSWER), now);
        }
        acts
    }
    /// The rider has seen enough of it. A call goes on ringing on the iPhone only.
    pub(crate) fn phone_alert_closed(&mut self) {
        if let Some(c) = &mut self.phone.call {
            c.closed = true;
        }
    }
    pub(crate) fn step_phone(&mut self, now: u32) {
        self.step_pairing(now);
        // With Wi-Fi the radio is silent, and the web page may show the screen to others.
        if self.settings.on(Setting::Quiet) || self.sensors_wait() {
            self.phone.hush();
            self.drop_phone_alert();
        }
        if self.phone.call.as_ref().is_some_and(|c| passed(now, c.since) > RING_MS) {
            self.phone.call = None;
            self.end_call_alert();
        }
        if self.phone.call.as_ref().is_some_and(|c| !c.closed) && !self.alert.as_ref().is_some_and(|a| a.rings()) {
            self.show_call(now);
        } else if !self.phone.waiting.is_empty() {
            self.show_waiting(now);
        }
        self.make_room_for_way(now);
        self.step_player(now);
    }

    // ---- the pages ----

    pub(crate) fn phone_text(&self) -> String {
        match &self.phone {
            Phone { known: None, .. } => "",
            _ if self.settings.on(Setting::Quiet) => "Do not disturb",
            Phone { up: true, .. } => "Connected",
            _ if self.sensors_wait() => "Waiting",
            _ => "Not connected",
        }
        .into()
    }
    pub(crate) fn toggle_quiet(&mut self, now: u32) {
        if !self.has_phone() {
            return self.say("No iPhone paired", now);
        }
        self.toggle(Setting::Quiet);
        self.say(if self.settings.on(Setting::Quiet) { "Do not disturb: on" } else { "Do not disturb: off" }, now);
        self.save_soon();
    }
    pub(crate) fn switch_app(&mut self, app: u32) {
        if let Some(a) = self.phone.known.as_mut().and_then(|k| k.apps.iter_mut().find(|a| a.app == app)) {
            a.on = !a.on;
            self.save_soon();
            self.dirty = true;
        }
    }

    pub(crate) fn phone_rows(&self, p: &Page) -> Vec<Row> {
        let mut v = Vec::new();
        let on = |s| self.settings.on(s);
        let p1 = &self.phone;
        match (p, &p1.known) {
            (Page::PairPhone, _) => {
                v.push(head("On the iPhone"));
                v.push(text("1. Open Settings > Bluetooth"));
                v.push(text("2. Tap velo-rs"));
                v.push(text("3. Compare the number on both"));
                let near = p1.pairing.as_ref().is_some_and(|p| p.near);
                v.push(info("Status", if near { "iPhone found" } else { "Looking…" }.into()));
                v.push(button("Cancel", true, Act::Back));
                if !near && p1.pairing.as_ref().is_some_and(|p| passed(self.now, p.since) > HELP_MS) {
                    self.paragraph(&mut v, "Not in the list? Get the free app nRF Connect there, scan, and connect velo-rs.");
                }
            }
            (Page::ForgetPhone, _) => {
                self.paragraph(&mut v, "Calls and messages no longer appear here.");
                self.paragraph(&mut v, "Remove velo-rs on the iPhone as well: Settings > Bluetooth, (i), Forget This Device.");
                answers(&mut v, "Cancel", "Forget iPhone", p1.known.is_some(), Act::ForgetPhone);
            }
            (_, None) => {
                self.paragraph(&mut v, "See who calls and writes while you ride. Nothing is stored.");
                if let Some(why) = p1.trouble {
                    self.paragraph(&mut v, match why {
                        Why::Declined => "Not paired: the answer was no.",
                        Why::Nobody if self.sensors.failed => "Bluetooth unavailable.",
                        Why::Nobody => "Not paired: no answer in time.",
                        Why::OldKeys => "The iPhone still has an old pairing. Remove it there: Settings > Bluetooth, (i) beside velo-rs, Forget This Device. Then pair again.",
                        Why::Weak => "Not paired: the connection was not secure.",
                    });
                }
                if self.sensors_busy() {
                    v.push(text("Bluetooth paused for download."));
                }
                v.push(main("Pair iPhone", !self.sensors_busy(), Act::PairPhone));
            }
            (_, Some(k)) => {
                let state = if p1.up { "Connected" } else if self.sensors_wait() { "Waiting" } else { "Not connected" };
                v.push(info("iPhone", state.into()));
                if self.sensors_busy() {
                    v.push(text("Bluetooth paused for download."));
                } else if self.sensors_wait() {
                    v.push(text("Wi-Fi pauses Bluetooth."));
                    v.push(button("Turn off Wi-Fi", true, Act::SensorsNow));
                } else if p1.forgotten && !p1.up {
                    self.paragraph(&mut v, "The iPhone does not know this unit any more. Forget it here, too, and pair again.");
                } else if p1.up && p1.access == Some(false) {
                    self.paragraph(&mut v, "On the iPhone, turn on Share System Notifications: Settings > Bluetooth, (i) beside velo-rs.");
                }
                let set = |name, s, i| switch(name, on(s), Act::Toggle(s)).with(Mark::Icon(i));
                v.push(set("Do not disturb", Setting::Quiet, Icon::Quiet));
                v.push(go("Music", if p1.music.as_ref().is_some_and(|m| m.playing) { "Playing" } else { "" }.into(), Page::Music).with(Mark::Icon(Icon::Music)));
                v.push(head("Show"));
                v.push(set("Calls", Setting::Calls, Icon::Call));
                v.push(set("Messages", Setting::Messages, Icon::Message));
                v.extend(k.apps.iter().map(|a| switch(&a.name, a.on, Act::PhoneApp(a.app)).with(Mark::Icon(app_icon(a.app)))));
                self.paragraph(&mut v, if k.apps.is_empty() { "Other apps appear here with their first notification." } else { "New apps start turned on." });
                v.push(head("More"));
                v.push(set("Sound", Setting::PhoneSound, Icon::Sound));
                v.push(go("More letters", self.letters_text(), Page::Letters).with(Mark::Icon(Icon::Globe)));
                v.push(button("Forget iPhone", true, Act::Open(Page::ForgetPhone)));
            }
        }
        v
    }

    fn letters_text(&self) -> String {
        match self.letters_here() {
            _ if self.auxiliary == Some(Auxiliary::Letters) => format!("{}%", self.coming().unwrap_or(0)),
            [true, true] => "Downloaded".into(),
            here => crate::pages::size(missing_bytes(here)),
        }
    }
    /// Chinese, Japanese and Korean letters and emoji: two files that are fetched once.
    pub(crate) fn letter_rows(&self) -> Vec<Row> {
        let mut v = Vec::new();
        let here = self.letters_here();
        self.paragraph(&mut v, "Names, messages and titles in Chinese, Japanese and Korean, and emoji.");
        for (f, here) in FACES.iter().zip(here) {
            v.push(text(format!("{}: {}", f.name, if here { "Downloaded".into() } else { crate::pages::size(f.bytes as u64) })));
        }
        if self.auxiliary == Some(Auxiliary::Letters) {
            let (done, all, _) = self.progress.unwrap_or_default();
            v.push(row(&format!("{}%", done * 100 / all.max(1)), "", Kind::Progress(done as f32 / all.max(1) as f32), Act::None));
            v.push(button("Stop download", true, Act::StopDownload));
        } else if here != [true; 2] {
            self.wifi_row(&mut v);
            let ready = self.storage.is_some() && self.progress.is_none() && self.wifi_ready();
            v.push(Row { value: crate::pages::size(missing_bytes(here)), ..main("Download", ready, Act::GetLetters) });
        }
        if here != [false; 2] && self.auxiliary != Some(Auxiliary::Letters) {
            v.push(button("Delete letters", true, Act::DeleteLetters));
        }
        self.paragraph(&mut v, "Noto Sans CJK and Noto Color Emoji, SIL Open Font License. They come from jsDelivr.");
        v
    }
    pub(crate) fn get_letters(&mut self, now: u32) {
        if self.progress.is_some() {
            return self.say("Another download is running", now);
        }
        (self.progress, self.auxiliary, self.dirty) = (Some((0, (missing_bytes(self.letters_here()) / 1000) as usize, 0)), Some(Auxiliary::Letters), true);
        self.send(Request::GetLetters);
    }

    /// The number, as large as it goes, with the answers right above their buttons.
    pub(crate) fn draw_compare(&self, c: &mut Canvas, th: &Theme, now: u32) {
        let Some(q) = &self.phone.compare else { return };
        let f = &self.fonts;
        let y = 82;
        let left = 1.0 - passed(now, q.since).min(COMPARE_MS) as f32 / COMPARE_MS as f32;
        self.draw_question(c, th, y, Icon::Phone, left, "Same number?");
        let d = &f.digits[3];
        let (a, b) = (format!("{:03}", q.number / 1000 % 1000), format!("{:03}", q.number % 1000));
        let gap = 14;
        let x = 120 - (d.width(&a) + gap + d.width(&b)) / 2;
        d.draw(c, x, y + 100, &a, th.card_text);
        d.draw(c, x + d.width(&a) + gap, y + 100, &b, th.card_text);
        f.small.draw_centred(c, 120, y + 148, "Your iPhone shows one, too.", th.card_dim);
        self.draw_answers(c, th, "No", "Yes");
    }
}

/// How much of the files with letters is not here yet.
fn missing_bytes(here: [bool; 2]) -> u64 {
    FACES.iter().zip(here).filter(|f| !f.1).map(|f| f.0.bytes as u64).sum()
}
fn or(s: String, or: &str) -> String {
    if s.is_empty() { or.into() } else { s }
}
fn legible(s: &str, m: Mixed) -> String {
    let (mut o, mut kept, mut lost) = (String::new(), 0, 0);
    for g in signs(s) {
        if g == " " {
            if !o.is_empty() && !o.ends_with(' ') {
                o.push(' ');
            }
        } else if m.has(g) {
            o.push_str(g);
            kept += (g.chars().any(char::is_alphanumeric) || !m.plain(g)) as u32;
        } else {
            // Of several signs in one, perhaps some alone: a figure with a frame around it.
            for c in g.chars() {
                if m.font.has(c) {
                    o.push(c);
                    kept += c.is_alphanumeric() as u32;
                } else {
                    lost += c.is_alphanumeric() as u32;
                }
            }
        }
    }
    // "OK" beside a smiley is all right, a single number out of a Chinese sentence is not.
    if lost > kept { String::new() } else { o.trim_end().into() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::icons::Size;
    use crate::iphone::{Post, Pretend, CALENDAR, MAIL, WECHAT, WHATSAPP};
    use crate::net::{Config, NetEvent};
    use crate::nmea::Fix;
    use crate::route::{Cue, Route, Turn};
    use crate::setup::{Action, Opt};
    use crate::ui::tests::{choose, requests, stored, tap, tile};
    use alloc::{collections::BTreeSet, vec};

    /// The unit and an iPhone, second by second.
    struct Both {
        a: App<'static>,
        phone: Pretend,
        t: u32,
        saved: Option<Config>,
        /// Letters that were asked for.
        asked: Vec<String>,
    }
    impl Both {
        fn new() -> Both {
            let mut a = App::new(vec![], None);
            a.on_net(NetEvent::Storage(Some(stored())), 0);
            a.on_net(NetEvent::Unfinished(None), 0);
            requests(&mut a);
            let mut phone = Pretend::default();
            phone.silent = true;
            Both { a, phone, t: 1, saved: None, asked: vec![] }
        }
        fn paired() -> Both {
            let mut b = Both::new();
            b.a.trust_phone(Pretend::known());
            assert!(b.run(3).is_empty());
            b
        }
        fn now(&self) -> u32 {
            self.t * 1000
        }
        /// Lets so many seconds pass, and tells what could be heard.
        fn run(&mut self, seconds: u32) -> Vec<Sound> {
            let mut heard = vec![];
            for _ in 0..seconds {
                self.t += 1;
                let now = self.now();
                for e in self.phone.step(&self.a.wanted_phone()) {
                    self.a.on_phone(e, now);
                }
                self.a.tick(now);
                self.a.check().unwrap();
                heard.extend(self.serve());
            }
            heard
        }
        fn serve(&mut self) -> Vec<Sound> {
            let mut heard = vec![];
            for r in requests(&mut self.a) {
                match r {
                    Request::PhoneAnswer(same) => self.phone.answer(same),
                    Request::PhoneCall { uid, answer } => self.phone.act(uid, answer),
                    Request::PhoneKey(k) => self.phone.key(k),
                    Request::Play(s) => heard.push(s),
                    Request::Save(c) => self.saved = Some(c),
                    Request::Letters(s) => self.asked = s.0,
                    _ => {}
                }
            }
            heard
        }
        /// What is in the strip, if it is on the screen.
        fn strip(&self) -> Option<(Icon, String, String)> {
            let a = self.a.alert.as_ref().filter(|x| x.phone.is_some() && self.a.alert_shown())?;
            Some((a.icon, a.title.clone(), if a.rings() { a.line.clone() } else { a.lines.join(" ") }))
        }
        fn labels(&self) -> String {
            self.a.rows(&Page::Phone).iter().map(|r| r.label.clone() + "\n").collect()
        }
    }
    fn strip(icon: Icon, title: &str, text: &str) -> Option<(Icon, String, String)> {
        Some((icon, title.into(), text.into()))
    }
    fn click(b: &mut Both, which: Button) {
        let now = b.now();
        b.a.on_button(which, Press::Click, now + 500);
    }

    #[test]
    fn what_is_remembered_comes_back_and_is_never_printed() {
        let mut k = Pretend::known();
        for _ in 0..2 {
            let d = k.encode();
            assert_eq!(Known::decode(&d).as_ref(), Some(&k));
            assert!((0..d.len()).all(|n| Known::decode(&d[..n]).is_none()));
            assert_eq!(Known::decode(&[&d[..], &[0]].concat()), None);
            k.apps = (0..MOST_APPS as u32).map(|app| PhoneApp { app, on: app % 2 == 0, name: "é".repeat(APP_NAME) }).collect();
        }
        let mut many = k.clone();
        many.apps.extend(k.apps.clone());
        assert_eq!(Known::decode(&many.encode()), Some(k.clone()));
        let mut unsupported = k.encode();
        for version in [Known::VERSION - 1, Known::VERSION + 1] {
            unsupported[0] = version;
            assert_eq!(Known::decode(&unsupported), None);
        }
        let task = Task { phone: Want::Keep(Pretend::bond(), Allowed::default()), ..Task::default() };
        let all = format!("{:?} {:?} {:?} {:?}", k, k.bond, task, PhoneEvent::Paired(Box::new(Pretend::bond())));
        assert!(!all.contains(['7', '8', '9', 'é']), "{all}");
    }

    #[test]
    fn it_is_paired_once_the_rider_has_compared_the_numbers() {
        for touch in [true, false] {
            let mut b = Both::new();
            b.a.wifi = Wifi::Online("Home".into());
            b.a.open_page(Page::Phone);
            let now = b.now();
            choose(&mut b.a, "Pair iPhone", now);
            // Only now, and Wi-Fi leaves the antenna to it.
            assert!(b.a.wifi == Wifi::Off && b.a.wanted_phone() == Want::Pair);
            b.run(5);
            assert!(b.a.rows(&Page::PairPhone).iter().any(|r| r.value == "iPhone found") && b.a.phone.compare.is_none());
            assert_eq!(b.run(1), [Sound::Note]);
            // A finger that was on its way already is no answer.
            let (now, yes) = (b.now(), (RIGHT.0 + RIGHT.2 / 2, RIGHT.1 + RIGHT.3 / 2));
            tap(&mut b.a, yes.0, yes.1, now + 100);
            b.a.on_button(Button::Right, Press::Click, now + 300);
            assert!(b.a.phone.compare.is_some() && requests(&mut b.a).is_empty());
            if touch {
                tap(&mut b.a, yes.0, yes.1, now + 900);
            } else {
                b.a.on_button(Button::Right, Press::Click, now + 900);
            }
            assert!(b.a.phone.compare.is_none());
            b.serve();
            b.run(2);
            assert_eq!(b.a.phone.known, Some(Known { bond: Pretend::bond(), apps: vec![] }));
            assert!(matches!(b.a.pages.last().unwrap().page, Page::Phone) && b.a.message.as_ref().unwrap().0 == "iPhone paired");
            assert!(matches!(b.a.wanted_phone(), Want::Keep(k, w) if k == Pretend::bond() && w.calls && w.messages));
            // After a restart it is known without asking again.
            let c = b.saved.take().unwrap();
            let mut n = App::new(vec![], None);
            n.restore(c);
            assert!(n.phone.known == b.a.phone.known && matches!(n.wanted_phone(), Want::Keep(..)));
            b.run(3);
            assert!(b.labels().contains("Do not disturb") && b.a.phone_text() == "Connected");
        }
    }

    #[test]
    fn a_no_or_no_answer_pairs_nobody() {
        for how in 0..5 {
            let mut b = Both::new();
            let now = b.now();
            b.a.open_page(Page::Phone);
            let button = b.a.rows(&Page::Phone).iter().position(|r| matches!(r.act, Act::PairPhone));
            b.a.pages.last_mut().unwrap().selected = button;
            b.a.pair_phone(now);
            b.run(6);
            let (now, no) = (b.now(), (LEFT.0 + LEFT.2 / 2, LEFT.1 + LEFT.3 / 2));
            assert!(b.a.phone.compare.is_some());
            match how {
                0 => tap(&mut b.a, no.0, no.1, now + 900),
                1 => b.a.on_button(Button::Left, Press::Click, now + 900),
                2 => b.a.on_button(Button::Power, Press::Click, now + 900),
                // Nobody looks at it.
                3 => drop(b.run(31)),
                // The iPhone says no.
                _ => b.a.on_phone(PhoneEvent::Failed(Why::Declined), now + 900),
            }
            let answer = requests(&mut b.a);
            assert!(how >= 3 || answer.contains(&Request::PhoneAnswer(false)), "{how}: {answer:?}");
            assert!(b.a.phone.compare.is_none() && b.a.phone.pairing.is_none() && !b.a.has_phone() && b.a.wanted_phone() == Want::Nothing, "{how}");
            assert!(matches!(b.a.pages.last().unwrap().page, Page::Phone) && b.labels().contains(if how == 3 { "no answer" } else { "was no" }), "{how}: {}", b.labels());
            // It says more now, but the mark is still on the button.
            let marked = b.a.pages.last().unwrap().selected;
            assert!(marked > button && matches!(b.a.rows(&Page::Phone)[marked.unwrap()].act, Act::PairPhone), "{how}: {button:?} {marked:?}");
        }
    }

    #[test]
    fn it_can_be_found_only_while_its_page_is_open() {
        // Three minutes, and not longer.
        let mut b = Both::new();
        b.a.pair_phone(1000);
        (1..=180).for_each(|t| b.a.tick(1000 + t * 1000));
        assert!(b.a.wanted_phone() == Want::Pair && b.a.rows(&Page::PairPhone).iter().any(|r| r.label.contains("Not in the list?")));
        b.a.tick(182_000);
        assert!(b.a.wanted_phone() == Want::Nothing && b.a.pages.is_empty());
        // Left, or Wi-Fi wanted: then what comes too late is not wanted any more.
        for wifi in [false, true] {
            b.a.pair_phone(200_000);
            if wifi {
                b.a.wifi_switch();
            } else {
                b.a.back(false);
            }
            b.a.tick(201_000);
            assert!(b.a.wanted_phone() == Want::Nothing && b.a.phone.trouble.is_none());
            requests(&mut b.a);
            b.a.on_phone(PhoneEvent::Compare(123_456), 201_500);
            assert!(b.a.phone.compare.is_none() && requests(&mut b.a) == [Request::PhoneAnswer(false)]);
            b.a.on_phone(PhoneEvent::Paired(Box::new(Pretend::bond())), 202_000);
            assert!(!b.a.has_phone());
            b.a.pages.clear();
            b.a.wifi = Wifi::Off;
        }
    }

    #[test]
    fn a_message_comes_up_at_the_bottom_and_leaves_by_itself() {
        let mut b = Both::paired();
        assert_eq!(b.strip(), None, "what was there before is no news");
        b.phone.post(Post::message("Anna", "OK"));
        assert_eq!(b.run(1), [Sound::Note]);
        assert_eq!(b.strip(), strip(Icon::Message, "Anna", "OK"));
        let s = b.a.strip().unwrap();
        assert!(s.1 >= 270 && s.1 + s.3 <= 320, "{s:?}");
        b.run(MESSAGE_MS / 1000 - 1);
        assert!(b.strip().is_some());
        b.run(2);
        assert_eq!(b.strip(), None);
        // A long one takes three lines and ends with dots, and never covers the upper two thirds.
        b.run(10);
        b.phone.post(Post { app: MAIL, title: "Bike shop", subtitle: "Your new tyres", text: "They are here. We are open until six, and on Saturday until noon. Do not forget to bring the old wheel.", ..Post::default() });
        b.run(1);
        let (icon, title, text) = b.strip().unwrap();
        assert!(icon == Icon::Mail && title == "Bike shop" && text.starts_with("Your new tyres: They are here.") && text.ends_with('…'), "{text}");
        assert!(b.a.alert.as_ref().unwrap().lines.len() == STRIP_LINES && b.a.strip().unwrap().1 >= 220);
        // Read on the iPhone, it goes at once.
        b.run(10);
        let uid = b.phone.post(Post::message("Zoé", "Never mind")).unwrap();
        b.run(1);
        assert!(b.strip().is_some());
        b.phone.remove(uid);
        b.run(1);
        assert_eq!(b.strip(), None);
    }

    /// Whoever wants it gone presses anything. That does nothing else.
    #[test]
    fn any_button_and_any_touch_only_closes_it() {
        let mut b = Both::paired();
        for way in 0..4 {
            for page in [None, Some(Page::Settings)] {
                b.a.pages.clear();
                page.clone().into_iter().for_each(|p| b.a.open_page(p));
                let uid = b.phone.post(if way % 2 == 0 { Post::message("Anna", "OK") } else { Post::call("Mum") }).unwrap();
                b.run(1);
                assert!(b.strip().is_some(), "{way}");
                // A call that nothing can be done about from here.
                b.a.phone.call.iter_mut().for_each(|c| c.acts = false);
                b.a.make_room_for_way(b.now());
                let (at, scale, pages) = (b.a.at, b.a.mpp, b.a.pages.len());
                match way {
                    3 => {
                        let (now, s) = (b.now(), b.a.strip().unwrap());
                        tap(&mut b.a, s.0 + s.2 / 2, s.1 + s.3 / 2, now + 500);
                    }
                    _ => click(&mut b, [Button::Left, Button::Power, Button::Right][way]),
                }
                assert!(b.strip().is_none() && (b.a.at, b.a.mpp, b.a.pages.len()) == (at, scale, pages), "{way}");
                // A call that goes on ringing on the iPhone does not come back.
                b.run(5);
                assert_eq!(b.strip(), None);
                b.phone.remove(uid);
                b.run(100);
            }
        }
    }

    #[test]
    fn a_call_stays_as_long_as_it_rings() {
        let mut b = Both::paired();
        let uid = b.phone.post(Post::call("Mum")).unwrap();
        assert_eq!(b.run(1), [Sound::Ring]);
        assert_eq!(b.strip(), strip(Icon::Call, "Mum", "Incoming call"));
        assert!(b.run(30).is_empty(), "it rings once");
        assert!(b.strip().is_some());
        // A message waits until it is over. That it was missed is no news to somebody who saw it.
        b.phone.post(Post::message("Anna", "OK"));
        b.run(3);
        assert_eq!(b.strip().unwrap().0, Icon::Call);
        b.phone.remove(uid);
        b.phone.post(Post::missed("Mum"));
        b.run(1);
        assert_eq!(b.strip(), strip(Icon::Message, "Anna", "OK"));
        b.run(9);
        assert_eq!(b.strip(), None);
        // One that nobody could see ring: the unit was not there.
        b.run(100);
        b.phone.post(Post::missed("Ben"));
        b.run(1);
        assert_eq!(b.strip(), strip(Icon::Call, "Ben", "Missed call"));
        b.run(10);
        // It never says that it is over: the connection was lost, or the iPhone forgot.
        b.phone.post(Post::call("Unknown"));
        b.run(1);
        assert!(b.strip().is_some());
        b.phone.away = true;
        b.run(1);
        assert_eq!(b.strip(), None);
        b.phone.away = false;
        b.run(3);
        b.phone.post(Post::call(""));
        b.run(2);
        assert_eq!(b.strip(), strip(Icon::Call, "Incoming call", "Incoming call"));
        b.run(RING_MS / 1000);
        assert_eq!(b.strip(), None);
    }

    #[test]
    fn a_call_is_answered_or_declined_from_the_unit() {
        let mid = |b: crate::faces::Box4| (b.0 + b.2 / 2, b.1 + b.3 / 2);
        for (answer, touch) in [(true, true), (false, true), (true, false), (false, false)] {
            let mut b = Both::paired();
            let uid = b.phone.post(Post::call("Mum")).unwrap();
            b.run(1);
            assert!(b.a.alert.as_ref().unwrap().acts && b.a.strip().unwrap().1 >= 220);
            let (now, at) = (b.now(), mid(if answer { ANSWER } else { DECLINE }));
            let press = |b: &mut Both, t| if touch {
                tap(&mut b.a, at.0, at.1, t);
            } else {
                b.a.on_button(if answer { Button::Right } else { Button::Left }, Press::Click, t);
            };
            // A press that was meant for the page below does nothing at all.
            let before = (b.a.at, b.a.mpp);
            press(&mut b, now + 200);
            assert!(b.strip().is_some() && requests(&mut b.a).is_empty() && (b.a.at, b.a.mpp) == before);
            press(&mut b, now + 900);
            assert!(b.strip().is_none() && (b.a.at, b.a.mpp) == before);
            b.serve();
            b.run(1);
            assert_eq!(b.phone.done(), [(uid, answer)]);
            assert_eq!(b.a.message.as_ref().unwrap().0, if answer { "Answered on your iPhone" } else { "Call declined" });
            // That it was missed is no news to somebody who has declined it.
            b.phone.post(Post::missed("Mum"));
            assert!(b.run(5).is_empty() && b.strip().is_none());
        }
        // The third button, or a finger on the name, only puts it away: it goes on ringing there.
        for touch in [true, false] {
            let mut b = Both::paired();
            b.phone.post(Post::call("Mum"));
            b.run(2);
            if touch {
                let (now, s) = (b.now(), b.a.strip().unwrap());
                tap(&mut b.a, s.0 + 100, s.1 + 20, now + 100);
            } else {
                click(&mut b, Button::Power);
            }
            assert!(b.strip().is_none() && !b.a.control && requests(&mut b.a).is_empty());
            b.run(5);
            assert!(b.strip().is_none() && b.phone.done().is_empty());
        }
        // The iPhone cannot do it.
        let mut b = Both::paired();
        b.a.on_phone(PhoneEvent::News(News::Acted { answer: true, well: false }), 5000);
        assert_eq!(b.a.message.as_ref().unwrap().0, "Please use your iPhone");
    }

    #[test]
    fn the_music_of_the_iphone_has_a_page_and_buttons() {
        use crate::music::Key;
        let mut b = Both::paired();
        let keys = |b: &Both| b.a.rows(&Page::Music).into_iter().map(|r| r.label).collect::<Vec<_>>();
        let shows = |b: &Both| b.a.phone.music.as_ref().map(|m| (b.a.playing(m), m.playing, m.volume));
        let words = |t: &str, by: &str, playing, volume| Some(((String::from(t), String::from(by)), playing, Some(volume)));
        assert_eq!((keys(&b), shows(&b)), (vec!["Play".into(), "Next track".into(), "Previous track".into(), "Louder".into(), "Quieter".into()], words("Morning on the pass", "The Lanterns", false, 50)));
        b.a.open_page(Page::Tools);
        let now = b.now();
        choose(&mut b.a, "Music", now);
        choose(&mut b.a, "Play", now + 1000);
        assert!(b.a.phone.pressed.is_some_and(|p| p.0 == Key::Play), "it can be seen at once");
        b.serve();
        b.run(3);
        assert!(keys(&b)[0] == "Pause" && b.a.phone.pressed.is_none());
        choose(&mut b.a, "Next track", now + 4000);
        choose(&mut b.a, "Louder", now + 5000);
        b.serve();
        b.run(1);
        assert_eq!(shows(&b), words("Zürich by night", "Café Sonata", true, 56));
        // The same with the buttons of the unit: left goes from key to key, right presses.
        assert!(matches!(b.a.pages.last().unwrap().page, Page::Music), "it stays for the next one");
        for which in [Button::Left, Button::Right, Button::Left, Button::Left, Button::Left, Button::Right] {
            click(&mut b, which);
        }
        b.serve();
        b.run(1);
        assert_eq!(shows(&b), words("Zürich by night", "Café Sonata", false, 63));
        // Letters that the unit does not have.
        b.a.act(Action::NextTrack, now + 4000);
        b.a.act(Action::PlayMusic, now + 4000);
        b.serve();
        b.run(1);
        assert_eq!(shows(&b), words("Unknown title", "", true, 63));
        // Do not disturb is about people. The music goes on.
        b.a.pages.clear();
        b.a.act(Action::Quiet, now + 5000);
        b.a.act(Action::PlayMusic, now + 5000);
        b.serve();
        b.run(2);
        assert!(!b.a.phone.music.as_ref().unwrap().playing);
        // The app is closed: no key does anything, and it says so.
        b.phone.player.close();
        b.run(1);
        assert_eq!(shows(&b).unwrap().0, ("Not playing".into(), String::new()));
        b.a.act(Action::PlayMusic, now + 9000);
        assert!(b.a.message.as_ref().unwrap().0 == "Not possible just now" && requests(&mut b.a).is_empty());
        // The iPhone is somewhere else; and what comes too late is not shown.
        b.phone.away = true;
        b.run(1);
        assert_eq!(keys(&b), ["Your iPhone is not connected."]);
        b.a.on_phone(PhoneEvent::Music(Some(Box::default())), now + 9100);
        b.a.act(Action::PlayMusic, now + 9200);
        assert!(b.a.phone.music.is_none() && b.a.message.as_ref().unwrap().0 == "iPhone not connected" && requests(&mut b.a).is_empty());
        let mut a = App::new(vec![], None);
        for x in [Action::Music, Action::PlayMusic, Action::NextTrack] {
            a.message = None;
            a.act(x, 0);
            assert!(a.pages.is_empty() && a.message.as_ref().unwrap().0 == "No iPhone paired");
        }
        assert!(Key::ALL.iter().all(|k| Music::default().can(*k)));
    }

    /// The line goes on once a second while it plays, and only where it can be seen.
    #[test]
    fn the_player_moves_on_by_itself() {
        let mut b = Both::paired();
        let mut px = vec![0; crate::SCREEN_W * crate::SCREEN_H];
        let mut pictures = |b: &mut Both| {
            let mut n = 0;
            let from = b.now();
            for t in (100..5000).step_by(100) {
                b.a.tick(from + t);
                if b.a.dirty {
                    n += 1;
                    b.a.draw(&mut Canvas::new(&mut px, crate::SCREEN_W, crate::SCREEN_H), from + t);
                }
            }
            b.t += 5;
            n
        };
        b.a.open_page(Page::Music);
        pictures(&mut b);
        assert_eq!(pictures(&mut b), 0, "it does not play");
        b.phone.key(crate::music::Key::Play);
        b.run(1);
        pictures(&mut b);
        assert!((4..=6).contains(&pictures(&mut b)));
        b.a.pages.clear();
        pictures(&mut b);
        assert!(pictures(&mut b) <= 1, "nobody sees it");
    }

    /// It can be one of the pages for riding, and its keys are where they are drawn, whatever else is on the screen.
    #[test]
    fn the_music_can_be_a_page_of_its_own() {
        use crate::figures::Figure;
        let mut b = Both::paired();
        b.a.set_opt(Opt::Record, 1);
        b.a.open_page(Page::AddPage);
        let now = b.now();
        choose(&mut b.a, "Music", now);
        let i = b.a.find_page(Figure::MusicView).unwrap();
        b.a.pages.clear();
        b.a.go_to(i);
        let mut px = vec![0; crate::SCREEN_W * crate::SCREEN_H];
        // The middle of the round key, as it is on the screen: where it is red for a while in every direction.
        let mut play = |b: &mut Both| {
            let now = b.now();
            b.a.draw(&mut Canvas::new(&mut px, crate::SCREEN_W, crate::SCREEN_H), now);
            let red = |x: usize, y: usize| px[y * crate::SCREEN_W + x] == b.a.theme().card_accent;
            let round = |(x, y): (usize, usize)| (14..19).all(|d| red(x - d, y) && red(x + d, y) && red(x, y - d) && red(x, y + d));
            let all: Vec<_> = (100..300).flat_map(|y| (20..220).map(move |x| (x, y))).filter(|p| round(*p)).collect();
            let mid = |f: fn(&(usize, usize)) -> usize| (all.iter().map(f).sum::<usize>() / all.len()) as i32;
            (mid(|p| p.0), mid(|p| p.1))
        };
        let on = |b: &Both| b.a.phone.music.as_ref().unwrap().playing;
        for (turn, wait) in [false, true].into_iter().zip([1, 2]) {
            // The strip of a message covers the lowest row: the keys move up.
            if turn {
                b.phone.post(Post::message("Anna", "OK"));
                b.run(1);
                assert!(b.strip().is_some());
            }
            let (at, now, was) = (play(&mut b), b.now(), on(&b));
            tap(&mut b.a, at.0, at.1, now + 300);
            b.serve();
            b.run(wait);
            assert!(on(&b) != was && b.a.pages.is_empty(), "{at:?}");
        }
        b.run(20);
        // Beside the keys the page with all of them opens; without an iPhone the one where it is paired.
        let v = b.a.cells();
        let view = b.a.cell_box(&v, &v.all()[v.find(Figure::MusicView).unwrap()]);
        let now = b.now();
        tap(&mut b.a, view.0 + 30, view.1 + 14, now + 300);
        assert!(matches!(b.a.pages.last().unwrap().page, Page::Music));
        b.a.pages.clear();
        b.a.forget_phone();
        b.a.pages.clear();
        tap(&mut b.a, view.0 + 30, view.1 + 100, now + 2000);
        assert!(matches!(b.a.pages.last().unwrap().page, Page::Phone));
    }

    #[test]
    fn do_not_disturb_means_nothing_at_all() {
        let mut b = Both::paired();
        let now = b.now();
        b.a.open_control(now);
        tile(&mut b.a, crate::control::Item::Quiet, now + 100);
        assert!(b.a.control && b.a.settings.on(Setting::Quiet), "it stays in view");
        b.a.close_control();
        // The iPhone is not even asked.
        assert!(matches!(b.a.wanted_phone(), Want::Keep(_, w) if w == Allowed::default()));
        b.phone.post(Post::call("Mum"));
        b.phone.post(Post::message("Anna", "OK"));
        assert!(b.run(5).is_empty());
        assert!(b.strip().is_none() && b.a.phone_text() == "Do not disturb");
        // Switched on while something is there, that goes.
        b.a.act(Action::Quiet, 100_000);
        assert_eq!(b.a.message.as_ref().unwrap().0, "Do not disturb: off");
        b.phone.post(Post::message("Anna", "Hello?"));
        b.run(1);
        assert!(b.strip().is_some());
        b.a.act(Action::Quiet, 101_000);
        b.run(1);
        assert!(b.strip().is_none() && b.a.phone.waiting.is_empty());
        // It is kept, but it is about this iPhone: the next one starts afresh.
        b.run(5);
        assert!(b.saved.as_ref().is_some_and(|c| c.settings & 1 << Setting::Quiet as u32 != 0));
        b.a.open_page(Page::Phone);
        let now = b.now();
        choose(&mut b.a, "Forget iPhone", now);
        choose(&mut b.a, "Forget iPhone", now + 9000);
        b.serve();
        assert!(!b.a.has_phone() && !b.a.settings.on(Setting::Quiet) && b.a.wanted_phone() == Want::Nothing);
        assert!(b.saved.as_ref().is_some_and(|c| c.phone.is_none()));
        // Without an iPhone the switch leads to where one is paired.
        b.a.pages.clear();
        b.a.open_control(200_000);
        tile(&mut b.a, crate::control::Item::Quiet, 200_100);
        assert!(matches!(b.a.pages.last().unwrap().page, Page::Phone) && !b.a.settings.on(Setting::Quiet));
        b.a.act(Action::Quiet, 201_000);
        assert_eq!(b.a.message.as_ref().unwrap().0, "No iPhone paired");
    }

    #[test]
    fn only_what_is_switched_on_is_shown_and_heard() {
        let mut b = Both::paired();
        for (s, p) in [(Setting::Calls, Post::call("Mum")), (Setting::Calls, Post::missed("Mum")), (Setting::Messages, Post::message("Anna", "OK"))] {
            b.a.toggle(s);
            b.run(1);
            b.phone.post(p);
            assert!(b.run(3).is_empty() && b.strip().is_none(), "{s:?}");
            b.a.toggle(s);
            b.run(100);
        }
        // Without a sound: all of them, or one that the iPhone did not play either.
        b.a.toggle(Setting::PhoneSound);
        b.phone.post(Post::message("Anna", "OK"));
        assert!(b.run(1).is_empty() && b.strip().is_some());
        b.a.toggle(Setting::PhoneSound);
        b.run(20);
        b.phone.post(Post { quiet: true, ..Post::message("Anna", "OK") });
        assert!(b.run(1).is_empty() && b.strip().is_some());
        // Several one after the other make one sound.
        b.run(20);
        let heard: Vec<_> = (0..4).flat_map(|i| {
            b.phone.post(Post::message("Club", if i % 2 == 0 { "Yes" } else { "No" }));
            b.run(2)
        }).collect();
        assert_eq!(heard, [Sound::Note]);
    }

    #[test]
    fn the_latest_wait_and_old_ones_are_no_news() {
        let mut b = Both::paired();
        for i in 0..6 {
            b.phone.post(Post::message("Anna", ["1", "2", "3", "4", "5", "6"][i]));
        }
        b.run(1);
        let mut seen = vec![];
        for _ in 0..60 {
            seen.extend(b.strip().map(|s| s.2));
            b.run(1);
        }
        seen.dedup();
        assert_eq!(seen, ["1", "4", "5", "6"], "the first one is on the screen already");
        // While the unit asks whether to switch off there is no place for it; two minutes later it is no news.
        for (wait, still) in [(60, true), (125, false)] {
            b.a.ask_to_leave(b.now(), false);
            b.phone.post(Post::message("Anna", "Hello"));
            b.run(1);
            assert!(b.strip().is_none() && b.a.phone.waiting.len() == 1);
            for _ in 0..wait {
                b.a.ask_to_leave(b.now(), false);
                b.run(1);
            }
            b.a.leaving = None;
            b.run(1);
            assert_eq!(b.strip().is_some(), still);
            b.run(20);
        }
    }

    #[test]
    fn it_comes_over_menus_but_not_over_a_keyboard() {
        let mut b = Both::paired();
        for page in [Page::Settings, Page::Phone, Page::Maps] {
            b.a.open_page(page);
            b.phone.post(Post::message("Anna", "OK"));
            b.run(1);
            assert!(b.strip().is_some());
            b.run(20);
        }
        b.a.pages.clear();
        let now = b.now();
        b.a.open_control(now);
        b.phone.post(Post::message("Anna", "OK"));
        b.run(1);
        assert!(b.a.control && b.strip().is_some());
        b.run(10);
        b.a.close_control();
        // There it takes the place of the title for a moment.
        b.a.open_page(Page::Find(Box::new(crate::keyboard::Keyboard::search())));
        b.phone.post(Post::message("Anna", "OK"));
        b.run(1);
        assert!(b.a.alert.is_none() && b.a.message.as_ref().unwrap().0 == "Anna: OK");
        let uid = b.phone.post(Post::call("Mum")).unwrap();
        b.run(1);
        assert!(b.a.alert.is_none() && b.a.message.as_ref().unwrap().0 == "Mum is calling");
        // Still ringing once the keyboard is closed.
        b.a.pages.clear();
        b.run(1);
        assert_eq!(b.strip().unwrap().0, Icon::Call);
        b.phone.remove(uid);
        b.run(1);
        assert_eq!(b.strip(), None);
    }

    /// Two hundred metres before a turn nobody wants to read what somebody had for lunch.
    #[test]
    fn a_turn_comes_before_a_message() {
        let mut pts: Vec<_> = (0..100).map(|i| crate::geo::Pt::from_lat_lon(45.0 + i as f64 * 1e-4, 6.0)).collect();
        pts.extend((1..100).map(|i| crate::geo::Pt::from_lat_lon(45.0099, 6.0 + i as f64 * 1e-4)));
        let cue = |point, turn| Cue { point, turn, exit: 0, road: "Main street".into() };
        let r = Route::new("R".into(), pts.clone(), vec![], vec![cue(99, Turn::Right), cue(198, Turn::Arrive)]);
        for calls in [false, true] {
            let mut b = Both::paired();
            b.a.nav = Some(crate::nav::Navigator::new(r.clone()));
            b.a.set_opt(Opt::Record, 1);
            let (mut posted, mut waited, mut after) = (false, 0, None);
            for (i, p) in pts.iter().enumerate().take(150) {
                let now = b.now();
                b.a.on_fix(Fix { pos: Some(*p), speed_mps: 11.0, course: Some(if i < 99 { 0.0 } else { 90.0 }), ..Fix::default() }, now);
                b.run(1);
                if b.a.way_comes_first(b.now()) {
                    if !posted {
                        b.phone.post(if calls { Post::call("Mum") } else { Post::message("Anna", "OK") });
                        posted = true;
                    } else {
                        // Somebody who calls cannot wait: the strip is small, and the turn is above it.
                        assert_eq!(b.strip().is_some(), calls, "point {i}");
                        assert!(b.a.alert.as_ref().is_none_or(|a| !a.acts), "the buttons for it take the place of the turn");
                        waited += 1;
                    }
                } else if posted && after.is_none() {
                    after = b.strip().map(|_| i);
                }
            }
            assert!(!calls || b.a.alert.as_ref().is_some_and(|a| a.acts), "they come once the turn is behind");
            assert!(waited > 2 && after.is_some_and(|i| (97..115).contains(&i)), "{waited} seconds, shown at point {after:?}");
        }
    }

    /// Nor does anybody answer a call while a bend takes strong brakes.
    #[test]
    fn a_sharp_bend_comes_before_a_call() {
        use crate::guide::tests::{at, by_itself, drawn};
        let mut b = Both::paired();
        b.a = by_itself(b.a);
        b.a.nav = Some(crate::nav::Navigator::new(drawn(&[(0.0, 0.0), (0.0, 600.0), (20.0, 600.0), (20.0, 0.0)])));
        let mut late = 0;
        for i in 0..42 {
            let now = b.now();
            b.a.on_fix(Fix { pos: Some(at(0.0, i as f32 * 14.0)), speed_mps: 14.0, course: Some(0.0), ..Fix::default() }, now);
            if i == 25 {
                b.phone.post(Post::call("Mum"));
            }
            b.run(1);
            let brakes = b.a.bend.is_some_and(|w| w.late);
            if i > 25 {
                assert_eq!(b.a.alert.as_ref().map(|a| a.acts), Some(!brakes), "at {} m", i * 14);
            }
            late += u32::from(brakes);
        }
        assert!(late >= 2, "{late}");
    }

    #[test]
    fn letters_the_unit_does_not_have_are_left_out() {
        let a = App::new(vec![], None);
        for (from, to) in [("OK 👍", "OK"), ("👍👍", ""), ("你到了吗？", ""), ("我们3点见", ""), ("Café Zürich – 8 °C", "Café Zürich – 8 °C"), ("Привет", ""), ("  a   b  ", "a b"), ("", "")] {
            assert_eq!(a.readable(from), to, "{from}");
        }
        let mut b = Both::paired();
        b.phone.post(Post::message("李雷", "你到了吗？"));
        b.run(1);
        assert_eq!(b.strip(), strip(Icon::Message, "Message", "New message"));
        b.run(10);
        b.phone.post(Post { app: WECHAT, title: "李雷", text: "OK!", ..Post::default() });
        b.run(1);
        assert_eq!(b.strip(), strip(Icon::WeChat, "WeChat", "OK!"));
    }

    /// Draws what was asked for, as far as the two tiny fonts have it.
    fn drawn(b: &mut Both) -> NetEvent {
        struct Mem(Vec<u8>);
        impl crate::map::ReadAt for Mem {
            fn read_at(&self, at: u32, buf: &mut [u8]) -> bool {
                self.0.get(at as usize..at as usize + buf.len()).map(|d| buf.copy_from_slice(d)).is_some()
            }
        }
        let mut fonts = crate::letters::sample::fonts().map(|d| crate::letters::FontFile::open(Box::new(Mem(d.clone())), d.len() as u32).unwrap());
        let all = core::mem::take(&mut b.asked).into_iter().map(|g| {
            let p = fonts.iter_mut().find_map(|f| f.draw(&g));
            (g, p)
        });
        NetEvent::Letters(Drawn(all.collect()))
    }

    #[test]
    fn letters_from_the_storage_chip_are_waited_for_but_not_for_long() {
        let mut b = Both::paired();
        let mut here = stored();
        here.letters = [true; 2];
        let now = b.now();
        b.a.on_net(NetEvent::Storage(Some(here)), now);
        b.serve();
        assert_eq!(b.asked, ["Morning", "x"][..0], "all that is on the screen can be shown");
        b.phone.post(Post::message("一口", "丶一 😀 OK"));
        assert_eq!(b.run(1), [Sound::Note], "it is heard at once");
        assert!(b.strip().is_none() && b.asked == ["一", "口", "丶", "😀"], "{:?}", b.asked);
        let (d, now) = (drawn(&mut b), b.now());
        b.a.on_net(d, now + 200);
        assert_eq!(b.strip(), strip(Icon::Message, "一口", "丶一 😀 OK"));
        b.a.check().unwrap();
        b.run(12);
        // The same letters again: nobody has to be asked, and it comes at once.
        b.phone.post(Post::message("口", "一"));
        b.run(1);
        assert!(b.asked.is_empty() && b.strip() == strip(Icon::Message, "口", "一"));
        b.run(12);
        // One that no file has is not asked for twice, and the rest is shown without it.
        b.phone.post(Post::message("二口一", "丶"));
        b.run(1);
        let (d, now) = (drawn(&mut b), b.now());
        b.a.on_net(d, now + 200);
        assert_eq!(b.strip(), strip(Icon::Message, "口一", "丶"));
        b.run(12);
        // The chip has something else to do. It goes on without them; when they come after all, they take their place.
        b.a.on_net(NetEvent::Storage(Some(stored())), 0);
        let mut again = stored();
        again.letters = [true, false];
        b.a.on_net(NetEvent::Storage(Some(again)), 0);
        b.phone.post(Post::message("一", "口口"));
        b.run(2);
        assert!(b.strip().is_none());
        b.run(1);
        assert_eq!(b.strip(), strip(Icon::Message, "Message", "New message"));
        let (d, now) = (drawn(&mut b), b.now());
        b.a.on_net(d, now + 200);
        assert_eq!(b.strip(), strip(Icon::Message, "一", "口口"));
        b.run(12);
        // Somebody calls, and a title.
        b.a.on_net(NetEvent::Storage(Some(stored())), 0);
        let mut again = stored();
        again.letters = [true; 2];
        b.a.on_net(NetEvent::Storage(Some(again)), 0);
        b.phone.post(Post::call("口一"));
        b.run(3);
        assert_eq!(b.strip(), strip(Icon::Call, "Incoming call", "Incoming call"));
        let (d, now) = (drawn(&mut b), b.now());
        b.a.on_net(d, now + 200);
        assert_eq!(b.strip(), strip(Icon::Call, "口一", "Incoming call"));
        assert!(b.a.alert.as_ref().unwrap().acts, "it can still be answered");
        let m = Music { title: "丶口".into(), artist: "一".into(), ..Music::default() };
        b.a.on_phone(PhoneEvent::Music(Some(Box::new(m.clone()))), now + 300);
        b.serve();
        assert_eq!((b.a.playing(&m), b.asked.clone()), (("…".into(), "一".into()), vec!["丶".into()]));
        let d = drawn(&mut b);
        b.a.on_net(d, now + 400);
        assert_eq!(b.a.playing(&m), ("丶口".into(), "一".into()));
        // Above a keyboard there are only the unit's own letters, and in the list of apps, too.
        b.a.phone.hush();
        b.a.alert = None;
        b.a.open_page(Page::Find(Box::new(crate::keyboard::Keyboard::search())));
        b.phone.post(Post::message("一", "OK 口"));
        b.run(1);
        assert_eq!(b.a.message.as_ref().unwrap().0, "Message: OK");
        b.a.new_app(5, "口 App");
        assert_eq!(b.a.phone.known.as_ref().unwrap().apps.last().unwrap().name, "App");
        // The files are deleted: nothing is asked for any more.
        b.a.pages.clear();
        b.a.on_net(NetEvent::Storage(Some(stored())), 0);
        b.asked.clear();
        b.phone.post(Post::message("一", "口"));
        b.run(1);
        assert!(b.asked.is_empty() && b.strip() == strip(Icon::Message, "Message", "New message"));
    }

    #[test]
    fn the_files_with_letters_are_fetched_from_their_page() {
        let mut a = App::new(vec![], None);
        a.on_net(NetEvent::Storage(Some(stored())), 0);
        a.trust_phone(Pretend::known());
        requests(&mut a);
        a.open_page(Page::Phone);
        choose(&mut a, "More letters", 0);
        let labels = |a: &App| a.rows(&Page::Letters).iter().map(|r| format!("{}{}\n", r.label, r.value)).collect::<String>();
        assert!(labels(&a).contains("Chinese, Japanese, Korean: 16.4 MB") && labels(&a).contains("Download27.1 MB") && !labels(&a).contains("Delete"));
        choose(&mut a, "Download", 1000);
        assert!(requests(&mut a).is_empty(), "not without Wi-Fi");
        a.wifi = Wifi::Online("Home".into());
        choose(&mut a, "Download", 2000);
        assert_eq!(requests(&mut a), [Request::GetLetters]);
        a.on_net(NetEvent::Progress { done: 13_540, total: 27_081, bytes: 13_540_000 }, 3000);
        assert!(labels(&a).contains("49%") && a.letters_text() == "49%");
        choose(&mut a, "Stop download", 4000);
        a.on_net(NetEvent::Finished(Err("Stopped".into())), 4100);
        assert!(requests(&mut a) == [Request::StopDownload, Request::LookAtStorage] && a.progress.is_none() && a.auxiliary.is_none());
        choose(&mut a, "Download", 5000);
        a.on_net(NetEvent::Finished(Ok("Letters and emoji are here".into())), 6000);
        let mut s = stored();
        s.letters = [true; 2];
        a.on_net(NetEvent::Storage(Some(s)), 6100);
        requests(&mut a);
        assert!(labels(&a).contains("Emoji: Downloaded") && !a.rows(&Page::Letters).iter().any(|r| r.label == "Download") && a.letters_text() == "Downloaded");
        choose(&mut a, "Delete letters", 7000);
        assert_eq!(requests(&mut a), [Request::DeleteLetters]);
    }

    /// Every app is heard from the start. It is on the list from then on, with a name that can be read, and it is up to the rider.
    #[test]
    fn other_apps_start_switched_on() {
        let mut b = Both::new();
        b.a.trust_phone(Known { bond: Pretend::bond(), apps: vec![] });
        b.run(3);
        let new = ("com.example.new", "新的 App");
        for (app, icon) in [(WECHAT, Icon::WeChat), (WHATSAPP, Icon::WhatsApp), (CALENDAR, Icon::Event), (new, Icon::Bell)] {
            b.phone.post(Post { app, title: "Zoé", text: "Hello", ..Post::default() });
            assert_eq!(b.run(2), [Sound::Note], "{app:?}");
            assert_eq!(b.strip(), strip(icon, "Zoé", "Hello"));
            b.run(15);
        }
        // Without a name of the sender that can be read, the app's own stands there, from the first time on.
        b.phone.post(Post { app: MAIL, title: "李雷", text: "Hello", ..Post::default() });
        b.run(1);
        assert_eq!(b.strip(), strip(Icon::Mail, "Mail", "Hello"));
        b.run(15);
        let apps = |b: &Both| b.a.phone.known.as_ref().unwrap().apps.iter().map(|a| (a.name.clone(), a.on)).collect::<Vec<_>>();
        assert_eq!(apps(&b), [("WeChat".into(), true), ("WhatsApp".into(), true), ("Calendar".into(), true), ("App".into(), true), ("Mail".into(), true)]);
        let icons: Vec<_> = b.a.rows(&Page::Phone).iter().filter_map(|r| match (&r.act, &r.mark) {
            (Act::PhoneApp(_), Mark::Icon(i)) => Some(*i),
            _ => None,
        }).collect();
        assert_eq!(icons, [Icon::WeChat, Icon::WhatsApp, Icon::Event, Icon::Bell, Icon::Mail]);
        b.a.open_page(Page::Phone);
        let now = b.now();
        choose(&mut b.a, "WhatsApp", now);
        assert_eq!(apps(&b)[1], ("WhatsApp".into(), false));
        b.run(5);
        assert!(b.saved.as_ref().unwrap().phone == b.a.phone.known, "it is kept");
        b.a.pages.clear();
        b.phone.post(Post { app: WHATSAPP, title: "Zoé", text: "Hello", ..Post::default() });
        assert!(b.run(3).is_empty() && b.strip().is_none(), "switched off means switched off");
        b.phone.post(Post { app: WECHAT, title: "Zoé", text: "Hello", ..Post::default() });
        b.run(1);
        assert_eq!(b.strip(), strip(Icon::WeChat, "Zoé", "Hello"));
    }

    #[test]
    fn the_list_of_apps_has_an_end() {
        const N: u32 = MOST_APPS as u32;
        let mut b = Both::new();
        b.a.trust_phone(Known { bond: Pretend::bond(), apps: vec![] });
        for i in 0..3 * N {
            b.a.new_app(i, &format!("Name {i}"));
        }
        let apps = |b: &Both| b.a.phone.known.as_ref().unwrap().apps.iter().map(|a| a.app).collect::<Vec<_>>();
        let others = |b: &Both| matches!(b.a.wanted_phone(), Want::Keep(_, Allowed { others: true, .. }));
        assert_eq!(apps(&b), (2 * N..3 * N).collect::<Vec<_>>());
        // One that is switched off keeps its place: else it would come back switched on.
        b.a.switch_app(2 * N);
        b.a.new_app(3 * N, "");
        let last = |b: &Both| b.a.phone.known.as_ref().unwrap().apps.last().unwrap().name.clone();
        assert!(apps(&b)[0] == 2 * N && !apps(&b).contains(&(2 * N + 1)) && last(&b) == format!("App {}", 3 * N) && others(&b));
        // All switched off: one more could not be switched off, so it stays silent.
        (2 * N + 2..=3 * N).for_each(|i| b.a.switch_app(i));
        b.a.new_app(3 * N + 1, "One more");
        assert!(!apps(&b).contains(&(3 * N + 1)) && apps(&b).len() == MOST_APPS && !others(&b));
        b.a.switch_app(3 * N);
        b.a.new_app(3 * N, "Again");
        assert!(apps(&b).len() == MOST_APPS && others(&b));
    }

    #[test]
    fn every_known_app_has_a_number_a_name_and_a_sign() {
        let f = crate::font::Fonts::load();
        let numbers: BTreeSet<u32> = BY_NUMBER.into_iter().collect();
        assert!(numbers.len() == APPS.len() && !numbers.contains(&0), "two apps with one number");
        for (id, name, icon) in APPS {
            assert!(BY_NUMBER.contains(&app_number(id)) && known_app(app_number(id)) == Some((name, icon)));
            assert!(name.chars().count() <= APP_NAME && name.chars().all(|c| f.text.has(c)), "{name}");
            assert!(Size::Large.has(icon) && Size::Normal.has(icon), "{name}");
        }
        assert_eq!((app_icon(0), app_icon(1)), (Icon::Message, Icon::Bell));
    }

    /// With Wi-Fi the web page may show the screen to others.
    #[test]
    fn nothing_of_it_stays_when_the_radio_goes_off() {
        let mut b = Both::paired();
        b.phone.post(Post::message("Anna", "OK"));
        b.phone.post(Post::message("Ben", "Hello"));
        b.run(1);
        assert!(b.strip().is_some() && b.a.phone.waiting.len() == 1);
        b.a.wifi_switch();
        b.run(1);
        assert!(b.a.alert.is_none() && b.a.phone.waiting.is_empty() && b.a.wanted_phone() == Want::Nothing);
        // What was on its way comes too late.
        let now = b.now();
        b.a.on_phone(PhoneEvent::News(News::Message { uid: 9, app: 0, from: "Anna".into(), text: "OK".into(), quiet: false }), now);
        assert!(b.a.alert.is_none() && b.a.phone.waiting.is_empty());
        assert!(b.labels().contains("Wi-Fi pauses Bluetooth.") && b.a.phone_text() == "Waiting");
    }
}
