//! What an iPhone tells an accessory about its notifications: the Apple Notification Center Service (ANCS).
//!
//! By itself the iPhone only says that something has come or gone: eight bytes with a number and what kind of thing it is.
//! Who and what has to be asked, one question at a time, and the numbers are good for one connection only. Of an app that is
//! switched off nothing is asked but its name: what it has to say stays on the iPhone. Nothing is kept here for longer than
//! it takes to pass it on.
use crate::bytes::Reader;
use crate::units::passed;
use alloc::{collections::VecDeque, string::String, vec::Vec};

/// The service and what it consists of, the lowest byte first, as they go over the air.
pub const SERVICE: [u8; 16] = 0x7905F431_B5CE_4E99_A40F_4B1E122D00D0u128.to_le_bytes();
/// Says that something has come or gone,
pub const SOURCE: [u8; 16] = 0x9FBF120D_6301_42D9_8C58_25E699A21DBDu128.to_le_bytes();
/// takes the questions,
pub const CONTROL: [u8; 16] = 0x69D1D8F3_45E1_49A8_9821_9BBDFDAAD9D9u128.to_le_bytes();
/// and gives the answers.
pub const DATA: [u8; 16] = 0x22EAC6E9_24D6_4BB5_BE44_B36ACE7C7BFBu128.to_le_bytes();

/// The questions, and what can be asked for.
pub(crate) const ABOUT_NOTICE: u8 = 0;
pub(crate) const ABOUT_APP: u8 = 1;
/// Not a question: something is to be done about a notification, one thing or its opposite.
pub(crate) const DO: u8 = 2;
pub(crate) const POSITIVE: u8 = 0;
pub(crate) const NEGATIVE: u8 = 1;
pub(crate) const APP_ID: u8 = 0;
pub(crate) const TITLE: u8 = 1;
pub(crate) const SUBTITLE: u8 = 2;
pub(crate) const MESSAGE: u8 = 3;
pub(crate) const DISPLAY_NAME: u8 = 0;

pub(crate) const ADDED: u8 = 0;
pub(crate) const MODIFIED: u8 = 1;
pub(crate) const REMOVED: u8 = 2;
/// Without a sound on the iPhone, and there before the connection.
pub(crate) const SILENT: u8 = 1;
pub(crate) const OLD: u8 = 4;
/// Both can be done about it: a call can be answered and declined.
pub(crate) const ACTS: u8 = 8 | 16;
pub(crate) const INCOMING: u8 = 1;
pub(crate) const MISSED: u8 = 2;
const VOICEMAIL: u8 = 3;

/// The apps of the iPhone itself that are told apart.
pub const PHONE: &str = "com.apple.mobilephone";
pub const FACETIME: &str = "com.apple.facetime";
pub const MESSAGES: &str = "com.apple.MobileSMS";

/// How many bytes to ask for: what the screen has room for, and a little more.
const NAME_BYTES: u16 = 64;
const TEXT_BYTES: u16 = 160;
/// No answer is longer than this.
const LONGEST: usize = 1024;
/// So long an answer may take. Then it is asked once more, and then forgotten.
const PATIENCE_MS: u32 = 5_000;
/// After the connection the iPhone lists what it has already, all at once. Asked something meanwhile, some do not answer
/// any more. So the first question waits until the list is over.
const BURST_MS: u32 = 700;
/// Questions that wait.
const MOST_WAITING: usize = 12;

/// Which app, as a number: the names of the apps are long.
pub const fn app_number(id: &str) -> u32 {
    let (b, mut h, mut i) = (id.as_bytes(), 0x811c_9dc5u32, 0);
    while i < b.len() {
        h = (h ^ b[i] as u32).wrapping_mul(0x0100_0193);
        i += 1;
    }
    h
}

/// What the rider wants to hear of. Everything else is not even asked for.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Allowed {
    pub calls: bool,
    pub messages: bool,
    /// The other apps that are known, and whether they may speak. `None`: none may, known or not.
    pub apps: Option<Vec<(u32, bool)>>,
    /// Whether an app that is not among them may speak as well.
    pub others: bool,
}

/// What comes out of it.
#[derive(Clone, PartialEq, Eq)]
pub enum News {
    /// `acts` if it can be answered and declined from here.
    Ring { uid: u32, who: String, acts: bool },
    Missed { uid: u32, who: String },
    /// `app` is 0 for the iPhone's own messages; `quiet` if the iPhone made no sound.
    Message { uid: u32, app: u32, from: String, text: String, quiet: bool },
    /// It is not on the iPhone any more: read, answered, over.
    Gone(u32),
    /// An app that has not been heard of.
    App { app: u32, name: String },
    /// A call was to be answered, or declined, and whether the iPhone has done it.
    Acted { answer: bool, well: bool },
}
/// Neither names nor texts can be printed by accident.
impl core::fmt::Debug for News {
    fn fmt(&self, f: &mut core::fmt::Formatter) -> core::fmt::Result {
        f.write_str(match self {
            News::Ring { .. } => "a call",
            News::Missed { .. } => "a missed call",
            News::Message { .. } => "a message",
            News::Gone(_) => "one is gone",
            News::App { .. } => "an app",
            News::Acted { well: true, .. } => "a call is taken care of",
            News::Acted { .. } => "a call could not be taken care of",
        })
    }
}

#[derive(Clone, PartialEq, Eq)]
enum Ask {
    /// Who calls, or has called.
    Ring { uid: u32, acts: bool },
    Missed(u32),
    /// Which app it is from.
    App { uid: u32, quiet: bool },
    /// What this app is called.
    Name(String),
    Text { uid: u32, app: u32, quiet: bool },
}
impl Ask {
    fn uid(&self) -> Option<u32> {
        match self {
            Ask::Ring { uid: u, .. } | Ask::Missed(u) | Ask::App { uid: u, .. } | Ask::Text { uid: u, .. } => Some(*u),
            Ask::Name(_) => None,
        }
    }
    /// What to ask for, in this order, and how many bytes of it; 0 where that cannot be said.
    fn parts(&self) -> &'static [(u8, u16)] {
        match self {
            Ask::Ring { .. } | Ask::Missed(_) => &[(TITLE, NAME_BYTES)],
            Ask::App { .. } => &[(APP_ID, 0)],
            Ask::Name(_) => &[(DISPLAY_NAME, 0)],
            Ask::Text { .. } => &[(TITLE, NAME_BYTES), (SUBTITLE, NAME_BYTES), (MESSAGE, TEXT_BYTES)],
        }
    }
    /// The question and its answer begin with the same bytes.
    fn head(&self) -> Vec<u8> {
        let mut v = Vec::new();
        match self {
            Ask::Name(id) => {
                v.push(ABOUT_APP);
                v.extend_from_slice(id.as_bytes());
                v.push(0);
            }
            _ => {
                v.push(ABOUT_NOTICE);
                v.extend_from_slice(&self.uid().unwrap_or(0).to_le_bytes());
            }
        }
        v
    }
    fn bytes(&self) -> Vec<u8> {
        let mut v = self.head();
        for (what, most) in self.parts() {
            v.push(*what);
            if *most > 0 {
                v.extend_from_slice(&most.to_le_bytes());
            }
        }
        v
    }
    /// Takes the answer apart: `Ok(None)` while something is missing, an error if it is no answer to this.
    fn read(&self, d: &[u8]) -> Result<Option<Vec<String>>, ()> {
        let head = self.head();
        if !d.starts_with(&head) {
            return if head.starts_with(d) { Ok(None) } else { Err(()) };
        }
        let mut r = Reader::at(d, head.len());
        let mut v = Vec::new();
        for (what, _) in self.parts() {
            let Some(w) = r.u8() else { return Ok(None) };
            let Some(n) = r.u16().map(usize::from) else { return if w == *what { Ok(None) } else { Err(()) } };
            if w != *what || n > LONGEST {
                return Err(());
            }
            let Some(b) = r.take(n) else { return Ok(None) };
            v.push(tidy(b));
        }
        Ok(Some(v))
    }
}

/// Makes one picture of several: a family, or a profession.
pub(crate) const JOINER: char = '\u{200d}';
/// A text for one line: without line breaks, without the marks for the direction of writing that an iPhone puts around
/// names, and without a last character that was cut in half.
pub(crate) fn tidy(b: &[u8]) -> String {
    let all = String::from_utf8_lossy(b);
    let (mut o, mut gap) = (String::new(), false);
    for c in all.trim_end_matches('\u{fffd}').chars() {
        if c.is_whitespace() || c.is_control() {
            gap = !o.is_empty();
        } else if c == JOINER || !matches!(c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}') {
            if core::mem::take(&mut gap) {
                o.push(' ');
            }
            o.push(c);
        }
    }
    o
}

struct Open {
    ask: Ask,
    since: u32,
    /// It has been asked twice.
    again: bool,
    /// The iPhone has taken the question; and it has been answered.
    taken: bool,
    answered: bool,
    /// What it was about is gone meanwhile: the answer has to be waited for, but nobody wants it any more.
    dead: bool,
}

/// One connection with an iPhone.
pub struct Ancs {
    allowed: Allowed,
    waiting: VecDeque<Ask>,
    open: Option<Open>,
    /// What the rider wants done about a call: it waits for no answer. And one that is on its way.
    act: Option<(u32, bool)>,
    acting: Option<bool>,
    /// Pieces of the answer so far.
    answer: Vec<u8>,
    /// Apps whose name has been asked for: once is enough.
    named: Vec<u32>,
    /// What has been passed on, so that it can be taken back.
    told: VecDeque<u32>,
    /// When one of those that were there before was last heard of.
    burst: Option<u32>,
    news: VecDeque<News>,
}

impl Ancs {
    pub fn new(allowed: Allowed) -> Self {
        Self { allowed, waiting: VecDeque::new(), open: None, act: None, acting: None, answer: Vec::new(), named: Vec::new(), told: VecDeque::new(), burst: None, news: VecDeque::new() }
    }
    /// It is asked from the beginning, but it is still the same connection: the numbers mean what they meant.
    pub fn start_over(&mut self) {
        self.waiting.clear();
        self.answer.clear();
        (self.open, self.burst) = (None, None);
        (self.act, self.acting) = (None, None);
    }
    /// The rider has changed something.
    pub fn allow(&mut self, a: Allowed) {
        self.allowed = a;
        let allowed = &self.allowed;
        self.waiting.retain(|q| match q {
            Ask::Ring { .. } | Ask::Missed(_) => allowed.calls,
            Ask::Text { app: 0, .. } => allowed.messages,
            Ask::Text { app, .. } => allowed.speaks(*app),
            Ask::App { .. } | Ask::Name(_) => allowed.messages || allowed.apps.is_some(),
        });
    }

    fn put(&mut self, a: Ask) {
        if self.waiting.len() >= MOST_WAITING {
            // The oldest one says the least by now, except for a call.
            let old = self.waiting.iter().position(|q| !matches!(q, Ask::Ring { .. })).unwrap_or(0);
            self.waiting.remove(old);
        }
        match a {
            // It does not ring for long.
            Ask::Ring { .. } => self.waiting.push_front(a),
            _ => self.waiting.push_back(a),
        }
    }
    fn tell(&mut self, uid: u32, n: News) {
        if !self.told.contains(&uid) {
            if self.told.len() >= MOST_WAITING {
                self.told.pop_front();
            }
            self.told.push_back(uid);
        }
        self.news.push_back(n);
    }

    /// The iPhone says that something has come, changed or gone.
    pub fn on_source(&mut self, d: &[u8], now: u32) {
        let mut r = Reader::new(d);
        let (Some(event), Some(flags), Some(kind), Some(_count), Some(uid)) = (r.u8(), r.u8(), r.u8(), r.u8(), r.u32()) else { return };
        if event == REMOVED {
            self.waiting.retain(|q| q.uid() != Some(uid));
            self.act = self.act.filter(|a| a.0 != uid);
            if let Some(o) = self.open.as_mut().filter(|o| o.ask.uid() == Some(uid)) {
                o.dead = true;
            }
            if let Some(i) = self.told.iter().position(|t| *t == uid) {
                self.told.remove(i);
                self.news.push_back(News::Gone(uid));
            }
            return;
        }
        if flags & OLD != 0 {
            self.burst = Some(now);
        }
        let about = |q: &Ask| q.uid() == Some(uid);
        if event > MODIFIED || self.waiting.iter().any(about) {
            return;
        }
        let quiet = flags & SILENT != 0;
        match kind {
            // One that rang before the connection still does: afterwards it would be gone.
            INCOMING if self.allowed.calls => self.put(Ask::Ring { uid, acts: flags & ACTS == ACTS }),
            INCOMING | VOICEMAIL => {}
            // The rest is news only once.
            _ if event == MODIFIED || flags & OLD != 0 => {}
            MISSED if self.allowed.calls => self.put(Ask::Missed(uid)),
            MISSED => {}
            _ if self.allowed.messages || self.allowed.apps.is_some() => self.put(Ask::App { uid, quiet }),
            _ => {}
        }
    }

    /// The iPhone answers, often in several pieces.
    pub fn on_data(&mut self, d: &[u8]) {
        let Some(o) = self.open.as_mut().filter(|o| !o.answered) else { return };
        if self.answer.len() + d.len() > LONGEST {
            self.answer.clear();
            return;
        }
        self.answer.extend_from_slice(d);
        match o.ask.read(&self.answer) {
            Ok(None) => {}
            // The rest of an answer that came too late, perhaps. The right one may still come.
            Err(()) => self.answer.clear(),
            Ok(Some(v)) => {
                o.answered = true;
                let ask = (!o.dead).then(|| o.ask.clone());
                self.answer.clear();
                self.close();
                if let Some(ask) = ask {
                    self.conclude(ask, v);
                }
            }
        }
    }

    /// The iPhone has taken the question, or refused it: what it was about is gone, or it was not allowed.
    pub fn on_taken(&mut self, well: bool) {
        if let Some(answer) = self.acting.take() {
            return self.news.push_back(News::Acted { answer, well });
        }
        if let Some(o) = &mut self.open {
            (o.taken, o.answered) = (true, o.answered || !well);
            self.close();
        }
    }
    /// The next question may come once this one is answered and the iPhone has said that it has taken it.
    fn close(&mut self) {
        if self.open.as_ref().is_some_and(|o| o.taken && o.answered) {
            self.open = None;
            self.answer.clear();
        }
    }

    fn conclude(&mut self, ask: Ask, v: Vec<String>) {
        let mut v = v.into_iter();
        let mut next = || v.next().unwrap_or_default();
        match ask {
            Ask::Ring { uid, acts } if self.allowed.calls => self.tell(uid, News::Ring { uid, who: next(), acts }),
            Ask::Missed(uid) if self.allowed.calls => self.tell(uid, News::Missed { uid, who: next() }),
            Ask::App { uid, quiet } => {
                let id = next();
                let app = app_number(&id);
                match id.as_str() {
                    // What the phone itself has to say besides calls is not worth it.
                    "" | PHONE | FACETIME => {}
                    MESSAGES if self.allowed.messages => self.put(Ask::Text { uid, app: 0, quiet }),
                    MESSAGES => {}
                    _ => {
                        // Its name first: the message is shown under it.
                        if self.allowed.is_new(app) && !self.named.contains(&app) && self.named.len() < 64 {
                            self.named.push(app);
                            self.put(Ask::Name(id));
                        }
                        if self.allowed.speaks(app) {
                            self.put(Ask::Text { uid, app, quiet });
                        }
                    }
                }
            }
            Ask::Name(id) => {
                let name = next();
                // Without a name the last part of its address says most.
                let name = if name.is_empty() { id.rsplit('.').next().unwrap_or_default().into() } else { name };
                self.news.push_back(News::App { app: app_number(&id), name });
            }
            Ask::Text { uid, app, quiet } if if app == 0 { self.allowed.messages } else { self.allowed.speaks(app) } => {
                let (from, about, text) = (next(), next(), next());
                // In a group the second line says who it is; in a letter what it is about.
                let text = if about.is_empty() || text.is_empty() { about + &text } else { about + ": " + &text };
                self.tell(uid, News::Message { uid, app, from, text, quiet });
            }
            // Switched off meanwhile.
            _ => {}
        }
    }

    /// The rider answers a call, or declines it.
    pub fn act(&mut self, uid: u32, answer: bool) {
        self.act = Some((uid, answer));
    }

    /// Nothing is on its way that the iPhone has not taken yet: something else may be written.
    pub fn idle(&self) -> bool {
        self.acting.is_none() && self.open.as_ref().is_none_or(|o| o.taken)
    }

    /// The next question to write, if it is time for one.
    pub fn next(&mut self, now: u32) -> Option<Vec<u8>> {
        // Nothing may be written before the last one has been taken.
        if self.acting.is_some() {
            return None;
        }
        // Somebody waits on the line: this comes even before the answer to a question.
        if self.idle() {
            if let Some((uid, answer)) = self.act.take() {
                self.acting = Some(answer);
                let mut v = Vec::from([DO]);
                v.extend_from_slice(&uid.to_le_bytes());
                v.push(if answer { POSITIVE } else { NEGATIVE });
                return Some(v);
            }
        }
        if self.burst.is_some_and(|t| passed(now, t) < BURST_MS) {
            return None;
        }
        self.burst = None;
        if let Some(o) = &mut self.open {
            // Bluetooth itself does not allow a second question before the first has been taken; it ends the connection if
            // that never happens.
            if !o.taken || passed(now, o.since) < PATIENCE_MS {
                return None;
            }
            self.answer.clear();
            if !o.again && !o.dead {
                (o.again, o.taken, o.since) = (true, false, now);
                return Some(o.ask.bytes());
            }
            self.open = None;
        }
        let ask = self.waiting.pop_front()?;
        let bytes = ask.bytes();
        self.answer.clear();
        self.open = Some(Open { ask, since: now, again: false, taken: false, answered: false, dead: false });
        Some(bytes)
    }
    /// What there is to pass on.
    pub fn news(&mut self) -> Option<News> {
        self.news.pop_front()
    }
}

impl Allowed {
    fn speaks(&self, app: u32) -> bool {
        self.apps.as_ref().is_some_and(|v| v.iter().find(|a| a.0 == app).map_or(self.others, |a| a.1))
    }
    /// Its name has to be asked for.
    fn is_new(&self, app: u32) -> bool {
        self.apps.as_ref().is_some_and(|v| v.iter().all(|a| a.0 != app))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::iphone::{Iphone, Post, CALENDAR, WHATSAPP};
    use alloc::{format, vec};

    fn all() -> Allowed {
        Allowed { calls: true, messages: true, apps: Some(vec![]), others: true }
    }
    /// Lets both talk until there is nothing left to say.
    fn talk(a: &mut Ancs, p: &mut Iphone, now: u32) -> Vec<News> {
        let mut v = Vec::new();
        for _ in 0..200 {
            while let Some((source, d)) = p.next() {
                if source { a.on_source(&d, now) } else { a.on_data(&d) }
            }
            v.extend(core::iter::from_fn(|| a.news()));
            match a.next(now) {
                Some(q) => a.on_taken(p.control(&q).is_ok()),
                None => break,
            }
        }
        v
    }

    #[test]
    fn a_message_comes_with_name_and_text() {
        for room in [20, 23, 60, 180] {
            let (mut a, mut p) = (Ancs::new(all()), Iphone::new(room));
            let uid = p.post(Post::message("Anna", "I am at the café, come and join us when you are done with your ride!"));
            assert_eq!(talk(&mut a, &mut p, 0), [News::Message { uid, app: 0, from: "Anna".into(), text: "I am at the café, come and join us when you are done with your ride!".into(), quiet: false }]);
            // Read on the iPhone.
            p.remove(uid);
            assert_eq!(talk(&mut a, &mut p, 0), [News::Gone(uid)]);
            p.remove(uid);
            assert_eq!(talk(&mut a, &mut p, 0), []);
        }
    }

    #[test]
    fn a_call_rings_until_it_is_over() {
        let (mut a, mut p) = (Ancs::new(all()), Iphone::new(100));
        // It comes before messages that wait.
        for i in 0..5 {
            p.post(Post::message("Ben", &format!("{i}")));
        }
        let call = p.post(Post::call("Mum"));
        let v = talk(&mut a, &mut p, 0);
        assert_eq!((v.len(), &v[0]), (6, &News::Ring { uid: call, who: "Mum".into(), acts: true }), "{v:?}");
        p.remove(call);
        let missed = p.post(Post::missed("Mum"));
        assert_eq!(talk(&mut a, &mut p, 0), [News::Gone(call), News::Missed { uid: missed, who: "Mum".into() }]);
    }

    #[test]
    fn a_call_is_answered_or_declined() {
        for answer in [true, false] {
            let (mut a, mut p) = (Ancs::new(all()), Iphone::new(20));
            let uid = p.post(Post::call("Mum"));
            assert_eq!(talk(&mut a, &mut p, 0), [News::Ring { uid, who: "Mum".into(), acts: true }]);
            a.act(uid, answer);
            assert_eq!(talk(&mut a, &mut p, 0), [News::Acted { answer, well: true }, News::Gone(uid)]);
            assert_eq!(p.done, [(uid, answer)]);
            // It is over: the iPhone cannot do it any more, and says so.
            a.act(uid, answer);
            assert_eq!(talk(&mut a, &mut p, 0), [News::Acted { answer, well: false }]);
        }
        // It does not wait for the answer to a question, but for the question to be taken; and what comes then is still understood.
        let (mut a, mut p) = (Ancs::new(all()), Iphone::new(20));
        let uid = p.post(Post::call("Mum"));
        let first = talk(&mut a, &mut p, 0);
        let other = p.post(Post::missed("Ben"));
        let (_, d) = p.next().unwrap();
        a.on_source(&d, 0);
        let q = a.next(0).unwrap();
        a.act(uid, false);
        assert_eq!((first.len(), a.next(0)), (1, None));
        a.on_taken(p.control(&q).is_ok());
        let done = a.next(0).unwrap();
        assert_eq!((&done[..], a.next(60_000)), (&[DO, uid as u8, 0, 0, 0, NEGATIVE][..], None));
        a.on_taken(p.control(&done).is_ok());
        assert_eq!(talk(&mut a, &mut p, 0), [News::Acted { answer: false, well: true }, News::Missed { uid: other, who: "Ben".into() }, News::Gone(uid)]);
        // The caller has given up first: nothing is written.
        let uid = p.post(Post::call("Mum"));
        talk(&mut a, &mut p, 0);
        a.act(uid, true);
        p.remove(uid);
        let (_, d) = p.next().unwrap();
        a.on_source(&d, 0);
        assert_eq!(a.next(0), None);
    }

    #[test]
    fn an_app_that_is_off_says_nothing_but_its_name() {
        let (mut a, mut p) = (Ancs::new(all()), Iphone::new(100));
        let post = |p: &mut Iphone| p.post(Post { app: WHATSAPP, title: "Zoe", text: "secret", ..Post::default() });
        let app = app_number(WHATSAPP.0);
        a.allow(Allowed { others: false, ..all() });
        post(&mut p);
        assert_eq!(talk(&mut a, &mut p, 0), [News::App { app, name: "WhatsApp".into() }]);
        assert!(p.asked.iter().all(|q| *q == APP_ID), "its text has not been asked for");
        // Nobody asks for the name again, whatever becomes of the app.
        post(&mut p);
        assert_eq!(talk(&mut a, &mut p, 0), []);
        a.allow(Allowed { apps: Some(vec![(app, true)]), ..all() });
        let uid = post(&mut p);
        assert_eq!(talk(&mut a, &mut p, 0), [News::Message { uid, app, from: "Zoe".into(), text: "secret".into(), quiet: false }]);
        a.allow(Allowed { apps: Some(vec![(app, false)]), ..all() });
        p.asked.clear();
        post(&mut p);
        assert_eq!(talk(&mut a, &mut p, 0), []);
        assert_eq!(p.asked, [APP_ID]);
    }

    #[test]
    fn a_new_app_says_its_name_and_then_what_it_has_to_say() {
        let (mut a, mut p) = (Ancs::new(all()), Iphone::new(100));
        let app = app_number(WHATSAPP.0);
        let post = |p: &mut Iphone| p.post(Post { app: WHATSAPP, title: "Zoe", text: "Hello", ..Post::default() });
        let said = |uid| News::Message { uid, app, from: "Zoe".into(), text: "Hello".into(), quiet: false };
        // Two at once: the name comes once, and before both.
        let (one, two) = (post(&mut p), post(&mut p));
        assert_eq!(talk(&mut a, &mut p, 0), [News::App { app, name: "WhatsApp".into() }, said(one), said(two)]);
        // Switched off between the question for the name and that for the text.
        let uid = post(&mut p);
        while let Some((_, d)) = p.next() {
            a.on_source(&d, 0);
        }
        let q = a.next(0).unwrap();
        a.on_taken(p.control(&q).is_ok());
        while let Some((_, d)) = p.next() {
            a.on_data(&d);
        }
        assert!(a.waiting.contains(&Ask::Text { uid, app, quiet: false }));
        a.allow(Allowed { apps: Some(vec![(app, false)]), ..all() });
        assert_eq!(talk(&mut a, &mut p, 0), []);
    }

    #[test]
    fn do_not_disturb_asks_nothing_at_all() {
        let (mut a, mut p) = (Ancs::new(Allowed::default()), Iphone::new(100));
        p.post(Post::message("Anna", "hello"));
        p.post(Post::call("Mum"));
        p.post(Post::missed("Mum"));
        p.post(Post { app: CALENDAR, title: "Dentist", ..Post::default() });
        assert_eq!(talk(&mut a, &mut p, 0), []);
        assert!(p.asked.is_empty());
        // Switched on while questions wait: they are not asked any more, and an answer that is on its way is not shown.
        a.allow(all());
        p.post(Post::call("Mum"));
        p.post(Post::message("Anna", "hello"));
        while let Some((_, d)) = p.next() {
            a.on_source(&d, 0);
        }
        let q = a.next(0).unwrap();
        a.allow(Allowed::default());
        a.on_taken(p.control(&q).is_ok());
        assert_eq!(talk(&mut a, &mut p, 0), []);
        assert_eq!(p.asked.len(), 1);
    }

    #[test]
    fn what_was_there_before_is_left_alone_and_the_burst_waited_for() {
        let (mut a, mut p) = (Ancs::new(all()), Iphone::new(100));
        for i in 0..40 {
            p.post(Post { old: true, ..Post::message("Old", &format!("{i}")) });
        }
        let call = p.post(Post { old: true, ..Post::call("Mum") });
        while let Some((_, d)) = p.next() {
            a.on_source(&d, 1000);
        }
        assert_eq!((a.next(1000), a.next(1600)), (None, None));
        // Only the call still matters.
        assert_eq!(talk(&mut a, &mut p, 1800), [News::Ring { uid: call, who: "Mum".into(), acts: true }]);
        let uid = p.post(Post::message("Anna", "new"));
        assert!(matches!(&talk(&mut a, &mut p, 1801)[..], [News::Message { uid: u, .. }] if *u == uid));
    }

    #[test]
    fn a_silent_iphone_is_asked_twice_and_not_forever() {
        let (mut a, mut p) = (Ancs::new(all()), Iphone::new(100));
        let post = |p: &mut Iphone, a: &mut Ancs, t: &str| {
            p.post(Post::call(t));
            let (_, d) = p.next().unwrap();
            a.on_source(&d, 0);
        };
        post(&mut p, &mut a, "First");
        post(&mut p, &mut a, "Second");
        let q = a.next(0).unwrap();
        // Not even taken yet: nothing else may be asked.
        assert_eq!(a.next(60_000), None);
        a.on_taken(true);
        assert_eq!(a.next(4_000), None);
        assert_eq!(a.next(5_000), Some(q.clone()), "once more");
        a.on_taken(true);
        // The answer to the first try comes late, and that to the second still later: it does not harm the next question.
        p.control(&q).unwrap();
        let late: Vec<_> = core::iter::from_fn(|| p.next()).collect();
        late.iter().for_each(|(_, d)| a.on_data(d));
        assert!(matches!(a.news(), Some(News::Ring { who, .. }) if who == "Second"));
        let q = a.next(5_100).unwrap();
        a.on_taken(true);
        late.iter().for_each(|(_, d)| a.on_data(d));
        p.control(&q).unwrap();
        while let Some((_, d)) = p.next() {
            a.on_data(&d);
        }
        assert!(matches!(a.news(), Some(News::Ring { who, .. }) if who == "First"));
        assert_eq!(a.next(5_200), None);
        // Never answered at all: the next one has its turn.
        post(&mut p, &mut a, "Third");
        assert!(a.next(6_000).is_some());
        a.on_taken(true);
        assert!(a.next(11_000).is_some());
        a.on_taken(true);
        assert_eq!(a.next(16_000), None);
        post(&mut p, &mut a, "Fourth");
        assert!(a.next(16_001).is_some());
    }

    #[test]
    fn a_question_that_is_refused_is_dropped() {
        let (mut a, mut p) = (Ancs::new(all()), Iphone::new(100));
        let uid = p.post(Post::message("Anna", "gone at once"));
        let (_, d) = p.next().unwrap();
        a.on_source(&d, 0);
        p.remove(uid);
        // The iPhone does not know it any more, and the word of that comes after the question.
        let q = a.next(0).unwrap();
        assert_eq!(p.control(&q), Err(0xA2));
        a.on_taken(false);
        assert_eq!(talk(&mut a, &mut p, 1), []);
        let uid = p.post(Post::message("Anna", "stays"));
        assert!(matches!(&talk(&mut a, &mut p, 2)[..], [News::Message { uid: u, .. }] if *u == uid));
    }

    #[test]
    fn what_is_read_before_the_answer_comes_is_not_shown() {
        let (mut a, mut p) = (Ancs::new(all()), Iphone::new(20));
        let uid = p.post(Post::call("Mum"));
        let (_, d) = p.next().unwrap();
        a.on_source(&d, 0);
        let q = a.next(0).unwrap();
        a.on_taken(p.control(&q).is_ok());
        // Taken on the iPhone: the word of that overtakes the name.
        let answer: Vec<_> = core::iter::from_fn(|| p.next()).collect();
        p.remove(uid);
        let (_, d) = p.next().unwrap();
        a.on_source(&d, 0);
        answer.iter().for_each(|(_, d)| a.on_data(d));
        assert!(a.news().is_none() && a.next(0).is_none());
        // And if the answer never comes, it is not asked again.
        let uid = p.post(Post::call("Mum"));
        let (_, d) = p.next().unwrap();
        a.on_source(&d, 0);
        assert!(a.next(0).is_some());
        a.on_taken(true);
        p.remove(uid);
        let (_, d) = p.next().unwrap();
        a.on_source(&d, 0);
        assert_eq!((a.next(4_999), a.next(5_000), a.open.is_none()), (None, None, true));
    }

    #[test]
    fn texts_are_made_fit_for_one_line() {
        assert_eq!(tidy("\u{2068}Anna\u{2069}".as_bytes()), "Anna");
        assert_eq!(tidy(b"  two\n\nlines\t \r\n"), "two lines");
        assert_eq!(tidy(&"café".as_bytes()[..4]), "caf", "cut in the middle of a character");
        assert_eq!(tidy(&[0xff, b'a']), "\u{fffd}a");
        assert_eq!(tidy(b""), "");
        // Groups and letters have a second line.
        let (mut a, mut p) = (Ancs::new(all()), Iphone::new(100));
        p.post(Post { subtitle: "Ben", ..Post::message("Family", "On my way") });
        p.post(Post { subtitle: "Photo", ..Post::message("Zoe", "") });
        let texts: Vec<_> = talk(&mut a, &mut p, 0).into_iter().filter_map(|n| if let News::Message { text, .. } = n { Some(text) } else { None }).collect();
        assert_eq!(texts, ["Ben: On my way", "Photo"]);
    }

    #[test]
    fn nothing_it_says_can_be_printed() {
        let n = News::Message { uid: 1, app: 0, from: "Anna".into(), text: "secret".into(), quiet: false };
        assert_eq!(format!("{n:?}"), "a message");
    }

    #[test]
    fn a_flood_does_not_fill_the_memory() {
        let mut a = Ancs::new(all());
        for i in 0..10_000u32 {
            let mut d = vec![ADDED, 0, if i == 100 { INCOMING } else { 4 }, 1];
            d.extend_from_slice(&i.to_le_bytes());
            a.on_source(&d, 0);
        }
        assert_eq!(a.waiting.len(), MOST_WAITING);
        assert!(a.waiting.contains(&Ask::Ring { uid: 100, acts: false }), "the call is still there");
        a.next(0);
        for _ in 0..1000 {
            a.on_data(&[0; 100]);
            assert!(a.answer.len() <= LONGEST);
        }
    }
}
