//! Asks on the unit before accepting a file over Wi-Fi and again before installing firmware.
//!
//! The signature proves that the program is the owner's, but not that the owner has sent it just now: whoever has listened
//! on the network could send an older one again, with a fault that has been mended since. So somebody has to say yes where
//! only the person with the unit can: with a finger or a button. The web page can press neither while this is asked.
use crate::curtain::{within, LEFT, RIGHT};
use crate::icons::Icon;
use crate::lang::tr;
use crate::nrf::{Button, Press};
use crate::raster::{Canvas, P};
use crate::sound::Sound;
use crate::theme::Theme;
use crate::ui::App;
use crate::units::passed;
use alloc::string::String;

/// Without an answer nothing is installed. The sender waits longer than this.
pub const ASK_MS: u32 = 45_000;
/// A finger or a button that was on its way already is no answer.
const TOO_SOON_MS: u32 = 700;
/// Below this an update could end with an empty battery in the middle.
const LEAST_BATTERY: u8 = 15;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Answer {
    Yes,
    No,
    Nobody,
}
impl Answer {
    /// What the sender hears.
    pub fn refusal(self) -> Option<&'static str> {
        match self {
            Answer::Yes => None,
            Answer::No => Some("it was declined on the unit"),
            Answer::Nobody => Some("nobody said yes on the unit"),
        }
    }
}

/// How a version compares with the one that is running.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Age {
    Newer,
    Same,
    Older,
}
pub(crate) fn age(new: &str, now: &str) -> Age {
    let number = |v: &str| {
        let mut n = [0u32; 3];
        for (n, t) in n.iter_mut().zip(v.split('.')) {
            *n = t.bytes().take_while(u8::is_ascii_digit).fold(0, |n, d| n.wrapping_mul(10).wrapping_add((d - b'0') as u32));
        }
        n
    };
    match number(new).cmp(&number(now)) {
        core::cmp::Ordering::Greater => Age::Newer,
        core::cmp::Ordering::Equal => Age::Same,
        core::cmp::Ordering::Less => Age::Older,
    }
}

pub(crate) struct Consent {
    question: Question,
    from: String,
    since: u32,
    answer: Option<Answer>,
}

enum Question {
    Upload { page: bool, bytes: usize },
    Install { version: String, age: Age },
    /// Fetch the newest release, and install it as soon as it is here.
    Release { version: String, bytes: u32 },
}

impl App<'_> {
    /// Why this is no time for an update, whoever sends it.
    pub fn no_update_now(&self) -> Option<&'static str> {
        if self.consent.is_some() {
            return Some("the unit is asking something else; answer that first");
        }
        if self.downloading() {
            return Some("something is being downloaded; try again afterwards");
        }
        if self.own_ride() && self.fix.speed_mps > crate::ride::RIDING_MPS {
            return Some("the unit is on its way; try again when it stands still");
        }
        self.battery.filter(|b| !b.1 && b.0 < LEAST_BATTERY).map(|_| "the battery is too low; charge the unit first")
    }
    /// A program with a good signature is here. `from`: the address of the computer that sent it.
    pub fn ask_consent(&mut self, version: &str, from: &str, now: u32) {
        let age = age(version, &self.version);
        self.ask_local(Question::Install { version: version.into(), age }, from, now);
    }
    pub fn ask_upload(&mut self, page: bool, bytes: usize, from: &str, now: u32) {
        self.ask_local(Question::Upload { page, bytes }, from, now);
    }
    pub(crate) fn ask_release(&mut self, version: &str, bytes: u32, now: u32) {
        self.ask_local(Question::Release { version: version.into(), bytes }, "GitHub", now);
    }
    fn ask_local(&mut self, question: Question, from: &str, now: u32) {
        self.consent = Some(Consent { question, from: from.into(), since: now, answer: None });
        self.leaving = None;
        self.hide_logo();
        self.play(Sound::Note);
        self.dirty = true;
    }
    /// The answer to somebody who wants to send something, once there is one.
    pub fn take_consent(&mut self) -> Option<Answer> {
        let a = self.consent.as_ref().filter(|c| !matches!(c.question, Question::Release { .. }))?.answer?;
        self.consent = None;
        self.dirty = true;
        Some(a)
    }
    pub(crate) fn step_consent(&mut self, now: u32) {
        if let Some(c) = self.consent.as_mut().filter(|c| c.answer.is_none()) {
            // The ring shows how long there is.
            self.dirty = true;
            if passed(now, c.since) > ASK_MS {
                c.answer = Some(Answer::Nobody);
            }
        }
        // This one the rider has asked for: nobody else waits for the answer.
        if let Some(Consent { question: Question::Release { .. }, answer: Some(a), .. }) = self.consent {
            (self.consent, self.dirty) = (None, true);
            if a == Answer::Yes {
                self.get_release();
            }
        }
    }
    fn consent_says(&mut self, a: Answer, now: u32) {
        if let Some(c) = self.consent.as_mut().filter(|c| c.answer.is_none() && passed(now, c.since) >= TOO_SOON_MS) {
            c.answer = Some(if passed(now, c.since) > ASK_MS { Answer::Nobody } else { a });
            self.dirty = true;
        }
    }
    /// Takes the button if an update waits for its answer. The right one is below "Install", as with every question.
    pub(crate) fn consent_button(&mut self, b: Button, p: Press, now: u32) -> bool {
        let Some(c) = &mut self.consent else { return false };
        // Holding the power button cuts the power soon, whatever is on the screen: no update, and the ride has to be saved.
        if b == Button::Power && p == Press::Held {
            c.answer = Some(Answer::No);
            return false;
        }
        if p == Press::Click {
            self.consent_says(if b == Button::Right { Answer::Yes } else { Answer::No }, now);
        }
        true
    }
    pub(crate) fn consent_touch(&mut self, at: P, now: u32) {
        if within(RIGHT, at) {
            self.consent_says(Answer::Yes, now);
        } else if within(LEFT, at) {
            self.consent_says(Answer::No, now);
        }
    }

    /// Fingers and buttons from the web page. They work like real ones, except where a real one is asked for.
    pub fn on_remote_touch(&mut self, fingers: &[(i32, i32)], now: u32) {
        if self.consent.is_none() && self.phone.compare.is_none() {
            self.on_touch(fingers, now);
        }
    }
    pub fn on_remote_button(&mut self, b: Button, p: Press, now: u32) {
        if self.consent.is_none() && self.phone.compare.is_none() {
            self.on_button(b, p, now);
        }
    }

    /// Another computer or phone uses the web page.
    pub fn on_visitor(&mut self, from: &str, now: u32) {
        if !self.visitors.iter().any(|v| v == from) {
            self.visitors.push(from.into());
            self.say(&say!("Web access from {}", from), now);
        }
    }
    /// Somebody has tried one code after the other. The page stays off until it is wanted again.
    pub fn on_guessing(&mut self, now: u32) {
        self.set(crate::dev::Setting::WebPage, false);
        self.play(Sound::Note);
        self.say("Too many codes. Web page off.", now);
    }

    pub(crate) fn draw_consent(&self, c: &mut Canvas, th: &Theme, now: u32) {
        let Some(q) = &self.consent else { return };
        let f = &self.fonts;
        let y = 66;
        let left = 1.0 - passed(now, q.since).min(ASK_MS) as f32 / ASK_MS as f32;
        let (title, line, yes) = match &q.question {
            Question::Upload { page, bytes } => {
                let kind = tr(if *page { "Web page" } else { "Firmware" });
                ("Allow upload?", say!("{} ({} KB)", kind, bytes.div_ceil(1024)), "Allow")
            }
            Question::Install { version, age } => {
                let line = if *age == Age::Same { say!("Reinstall {}", version) } else { say!("{} to {}", self.version, version) };
                ("Install update?", line, "Install")
            }
            Question::Release { version, bytes } => ("Install update?", say!("{} to {}, {}", self.version, version, crate::pages::size(*bytes as u64)), "Install"),
        };
        self.draw_question(c, th, y, Icon::Download, left, title);
        f.text.draw(c, 20, y + 91, &f.text.fit(&line, 200), th.card_text);
        f.small.draw(c, 20, y + 116, &f.small.fit(&say!("From {}", q.from), 200), th.card_dim);
        let older = matches!(q.question, Question::Install { age: Age::Older, .. });
        if older {
            f.small.draw(c, 20, y + 137, tr("Older firmware version"), th.card_accent);
        }
        // The rider has just asked for the release; anything else may come from somebody else.
        let last = if matches!(q.question, Question::Release { .. }) { "The unit restarts by itself." } else { "Only approve your own request." };
        f.small.draw(c, 20, y + 158, &f.small.fit(tr(last), 208), th.card_text);
        self.draw_answers(c, th, "Decline", yes);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::net::NetEvent;
    use alloc::vec;

    fn asked(version: &str) -> App<'static> {
        let mut a = App::new(vec![], None);
        a.on_net(NetEvent::Update(Some(99)), 0);
        a.ask_consent(version, "192.168.1.20", 1000);
        a
    }

    #[test]
    fn nothing_is_installed_without_a_yes_on_the_unit() {
        let answers: [(&dyn Fn(&mut App), Option<Answer>); 8] = [
            (&|a| a.on_button(Button::Right, Press::Click, 3000), Some(Answer::Yes)),
            (&|a| a.on_touch(&[(170, 280)], 3000), Some(Answer::Yes)),
            (&|a| a.on_button(Button::Left, Press::Click, 3000), Some(Answer::No)),
            (&|a| a.on_button(Button::Power, Press::Click, 3000), Some(Answer::No)),
            (&|a| a.on_touch(&[(60, 280)], 3000), Some(Answer::No)),
            // Next to the buttons, or a button that is held: neither yes nor no.
            (&|a| a.on_touch(&[(120, 40)], 3000), None),
            (&|a| a.on_button(Button::Right, Press::Held, 3000), None),
            (&|a| (10..480).for_each(|t| a.tick(t * 100)), Some(Answer::Nobody)),
        ];
        for (i, (what, want)) in answers.iter().enumerate() {
            for locked in [false, true] {
                let mut a = asked("99.0.0");
                a.locked = locked;
                what(&mut a);
                assert_eq!(a.take_consent(), *want, "{i}, locked: {locked}");
                assert_eq!(a.consent.is_none(), want.is_some());
            }
        }
        assert!(Answer::Yes.refusal().is_none() && Answer::No.refusal().is_some() && Answer::Nobody.refusal().is_some());
    }

    #[test]
    fn an_upload_needs_a_fresh_local_answer() {
        for page in [true, false] {
            let mut a = App::new(vec![], None);
            a.ask_upload(page, 8192, "Computer", 1000);
            a.on_remote_button(Button::Right, Press::Click, 3000);
            a.on_remote_touch(&[(170, 280)], 3250);
            assert_eq!(a.take_consent(), None);
            a.on_button(Button::Right, Press::Click, 3500);
            assert_eq!(a.take_consent(), Some(Answer::Yes));
            a.ask_upload(page, 8192, "Computer", 4000);
            a.on_button(Button::Right, Press::Click, 4001 + ASK_MS);
            assert_eq!(a.take_consent(), Some(Answer::Nobody));
        }
    }

    #[test]
    fn switching_off_comes_first() {
        let mut a = asked("99.0.0");
        a.on_button(Button::Power, Press::Held, 1100);
        assert!(a.leaving.is_some() && a.take_consent() == Some(Answer::No));
    }

    #[test]
    fn the_web_page_cannot_say_yes() {
        let mut a = asked("99.0.0");
        a.on_remote_touch(&[(170, 280)], 3000);
        a.on_remote_touch(&[], 3050);
        a.on_remote_button(Button::Right, Press::Click, 3100);
        assert_eq!(a.take_consent(), None);
        a.on_button(Button::Left, Press::Click, 3200);
        assert_eq!(a.take_consent(), Some(Answer::No));
        // Afterwards it works as before.
        a.on_net(NetEvent::Update(None), 3300);
        let pages = a.pages.len();
        a.on_remote_button(Button::Left, Press::Held, 4000);
        assert!(a.pages.len() != pages || a.control || a.dirty);
    }

    #[test]
    fn what_was_pressed_a_moment_before_is_no_answer() {
        let mut a = asked("99.0.0");
        a.on_button(Button::Right, Press::Click, 1000 + TOO_SOON_MS - 1);
        a.on_touch(&[(170, 280)], 1000 + TOO_SOON_MS - 1);
        assert_eq!(a.take_consent(), None);
        // The same finger, still down, is none either; a new one is.
        a.on_touch(&[(170, 281)], 1000 + TOO_SOON_MS + 100);
        assert_eq!(a.take_consent(), None);
        a.on_touch(&[], 1000 + TOO_SOON_MS + 150);
        a.on_touch(&[(170, 281)], 1000 + TOO_SOON_MS + 200);
        assert_eq!(a.take_consent(), Some(Answer::Yes));
    }

    #[test]
    fn an_older_version_is_called_older() {
        for (new, now, want) in [("1.0.1", "1.0.0", Age::Newer), ("1.10.0", "1.9.9", Age::Newer), ("1.0.0", "1.0.0", Age::Same), ("1.0.6", "1.0.10", Age::Older), ("", "1.0.0", Age::Older), ("1.x.99999999999", "1.0.0", Age::Newer)] {
            assert_eq!(age(new, now), want, "{new} on {now}");
        }
    }

    #[test]
    fn no_update_on_the_way_or_with_an_empty_battery() {
        let mut a = App::new(vec![], None);
        assert_eq!(a.no_update_now(), None);
        a.on_battery(14, false);
        assert!(a.no_update_now().is_some_and(|t| t.contains("battery")));
        a.on_battery(14, true);
        assert_eq!(a.no_update_now(), None);
        a.on_battery(80, false);
        a.fix.speed_mps = 6.0;
        assert!(a.no_update_now().is_some_and(|t| t.contains("still")));
    }

    #[test]
    fn a_new_visitor_is_announced_once() {
        let mut a = App::new(vec![], None);
        a.set(crate::dev::Setting::WebPage, true);
        a.on_visitor("192.168.1.20", 0);
        assert!(a.message.as_ref().is_some_and(|m| m.0.contains("192.168.1.20")));
        a.message = None;
        a.on_visitor("192.168.1.20", 5000);
        assert!(a.message.is_none() && a.visitors.len() == 1);
        a.on_guessing(6000);
        assert!(!a.web_page_on() && a.visitors.is_empty() && a.message.is_some());
    }
}
