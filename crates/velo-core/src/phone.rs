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
use crate::lang::tr;
use crate::font::is_sign;
use crate::letters::{signs, Drawn, Mixed, Signs, FACES};
use crate::music::Music;
use crate::net::{Request, Wifi};
use crate::nrf::{Button, Press};
use crate::pages::{answers, button, go, head, info, main, row, switch, text, Act, For, Kind, Mark, Page, Row};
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
        self.ask_for_hanzi();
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
        self.fonts.mixed().fit(&or(self.readable(&c.who), tr("Incoming call")), STRIP_ROOM)
    }
    /// A message for the strip: whom it is from, and what it says in lines that fit.
    fn written(&self, w: &Waiting) -> (String, Vec<String>) {
        let m = self.fonts.mixed();
        (m.fit(&or(self.readable(&w.from), tr(&w.or)), STRIP_ROOM), m.wrap_most(&or(self.readable(&w.text), tr(NO_TEXT)), STRIP_ROOM, STRIP_LINES))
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
            return self.say(&format!("{}: {}", or(self.plain(&w.from), tr(&w.or)), or(self.plain(&w.text), tr(NO_TEXT))), now);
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
        let name = if name.trim().is_empty() { say!("App {}", app % 1000) } else { name.trim().into() };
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
    /// The same, if it can be seen: nobody rides along the route while a page is open. The control centre leaves it in view.
    fn way_needs_room(&self, now: u32) -> bool {
        self.pages.is_empty() && self.way_comes_first(now)
    }
    fn covered(&self) -> bool {
        self.consent.is_some() || self.leaving.is_some() || self.update.is_some() || self.logo.is_some() || self.phone.compare.is_some() || self.typing()
    }
    fn show_call(&mut self, now: u32) {
        let Some(c) = self.phone.call.as_ref().filter(|c| !c.closed) else { return };
        if self.typing() {
            // Once is enough there; the strip comes when the keyboard is closed.
            if c.since == now {
                self.say(&say!("{} is calling", or(self.plain(&c.who), tr("Somebody"))), now);
            }
            return;
        }
        // The question whether to record the ride can wait, and so can a message. A lap is over soon.
        if self.covered() || self.alert.as_ref().is_some_and(|a| a.phone.is_none()) || self.fonts.letters.awaited(now) {
            return;
        }
        let (uid, title, acts) = (c.uid, self.caller(c), c.acts && !self.way_needs_room(now));
        self.alert = Some(Alert { icon: Icon::Call, title, line: tr("Incoming call").into(), lines: Vec::new(), lap: None, number: 0, ask: None, phone: Some(uid), acts, since: now });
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
                v.push(go("More letters", self.letters_text(), Page::Letters(For::Messages)).with(Mark::Icon(Icon::Globe)));
                v.push(button("Forget iPhone", true, Act::Open(Page::ForgetPhone)));
            }
        }
        v
    }

    fn letters_text(&self) -> String {
        match self.letters_here() {
            _ if self.auxiliary == Some(Auxiliary::Letters) => crate::units::percent(self.coming().unwrap_or(0)),
            [true, true] => "Downloaded".into(),
            here => crate::pages::size(missing_bytes(&here)),
        }
    }
    /// Chinese, Japanese and Korean letters and emoji: two files that are fetched once. The screens need only the first.
    pub(crate) fn letter_rows(&self, what: For) -> Vec<Row> {
        let mut v = Vec::new();
        let here = self.letters_here();
        let here = &here[..what.files()];
        let screens = what == For::Screens;
        if screens && here == [true] {
            self.paragraph(&mut v, "Chinese is almost ready.");
            return v;
        }
        self.paragraph(&mut v, if screens { "Chinese needs more letters. Download them once. Messages use them, too." } else { "Names, messages and titles in Chinese, Japanese and Korean, and emoji." });
        for (f, here) in FACES.iter().zip(here.iter().copied()).filter(|_| !screens) {
            v.push(text(say!("{}: {}", tr(f.name), if here { tr("Downloaded").into() } else { crate::pages::size(f.bytes as u64) })));
        }
        if self.auxiliary == Some(Auxiliary::Letters) {
            let (done, all, _) = self.progress.unwrap_or_default();
            v.push(row(&crate::units::percent(done * 100 / all.max(1)), "", Kind::Progress(done as f32 / all.max(1) as f32), Act::None));
            v.push(button("Stop download", true, Act::StopDownload));
        } else if here.contains(&false) {
            self.wifi_row(&mut v);
            let ready = self.storage.is_some() && self.progress.is_none() && self.wifi_ready();
            v.push(Row { value: crate::pages::size(missing_bytes(here)), ..main("Download", ready, Act::GetLetters(what)) });
        }
        if self.fonts.writes_chinese() {
            self.paragraph(&mut v, "The screens in Chinese need these letters.");
        } else if here.contains(&true) && self.auxiliary != Some(Auxiliary::Letters) {
            v.push(button("Delete letters", true, Act::DeleteLetters));
        }
        self.paragraph(&mut v, if screens { "Noto Sans CJK, SIL Open Font License. It comes from jsDelivr." } else { "Noto Sans CJK and Noto Color Emoji, SIL Open Font License. They come from jsDelivr." });
        v
    }
    pub(crate) fn get_letters(&mut self, what: For, now: u32) {
        if self.progress.is_some() {
            return self.say("Another download is running", now);
        }
        (self.progress, self.auxiliary, self.dirty) = (Some((0, (missing_bytes(&self.letters_here()[..what.files()]) / 1000) as usize, 0)), Some(Auxiliary::Letters), true);
        self.chinese_next |= what == For::Screens;
        self.send(Request::GetLetters(what.files()));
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
        f.small.draw_centred(c, 120, y + 148, tr("Your iPhone shows one, too."), th.card_dim);
        self.draw_answers(c, th, "No", "Yes");
    }
}

/// How much of the files with letters is not here yet.
fn missing_bytes(here: &[bool]) -> u64 {
    FACES.iter().zip(here).filter(|f| !*f.1).map(|f| f.0.bytes as u64).sum()
}
fn or(s: String, or: &str) -> String {
    if s.is_empty() { or.into() } else { s }
}
fn legible(s: &str, m: Mixed) -> String {
    let (mut o, mut kept, mut lost, mut holes) = (String::new(), 0, 0, false);
    for g in signs(s) {
        if g == " " {
            if !o.is_empty() && !o.ends_with(' ') {
                o.push(' ');
            }
        } else if m.has(g) {
            o.push_str(g);
            kept += (g.chars().any(char::is_alphanumeric) || !m.plain(g)) as u32;
        } else {
            holes |= !m.more.known(g) && g.contains(|c: char| is_sign(c) && c.is_alphabetic());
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
    // "OK" beside a smiley is all right, a single number out of a Chinese sentence is not. The unit has the signs of its own texts
    // only: a sentence without the others could say the opposite.
    if lost > kept || holes && o.contains(is_sign) { String::new() } else { o.trim_end().into() }
}

#[cfg(test)]
mod tests;
