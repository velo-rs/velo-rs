//! What covers the screen for a moment: the logo when the unit starts, and the question before it switches off.
use crate::font::Fonts;
use crate::icons::{self, Icon, Size};
use crate::lang::tr;
use crate::nrf::{Button, Press};
use crate::raster::{mix, rgb, Canvas, Color, P};
use crate::theme::Theme;
use crate::ui::App;
use crate::units::passed;
use alloc::string::String;

/// How long the logo stays, and how long its line takes to the top.
const LOGO_MS: u32 = 1500;
const DRAWN_MS: u32 = 800;
/// A question nobody answers goes away, and the unit stays on.
const ASK_MS: u32 = 10_000;
/// Holding the button on is an answer too. The co-processor cuts the power by itself about 1.5 s after it has first
/// reported the button, whatever is on the screen; by then everything has to be in order.
const HOLD_MS: u32 = 900;
/// Off by now, or it will not work.
const GONE_MS: u32 = 9_000;

#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Logo {
    /// From the first picture on.
    Due,
    Since(u32),
}

pub(crate) struct Leaving {
    /// When it was asked, or when it was decided.
    since: u32,
    /// The button has been down since then.
    held: Option<u32>,
    sure: bool,
}

/// The card with a question, and its buttons: right above the unit's own two below the screen.
pub(crate) const CARD: (i32, i32, i32, i32) = (8, 128, 224, 184);
pub(crate) const LEFT: (i32, i32, i32, i32) = (16, 254, 100, 50);
pub(crate) const RIGHT: (i32, i32, i32, i32) = (124, 254, 100, 50);

pub(crate) fn within(b: (i32, i32, i32, i32), p: P) -> bool {
    (b.0 as f32..(b.0 + b.2) as f32).contains(&p.x) && (b.1 as f32..(b.1 + b.3) as f32).contains(&p.y)
}

impl App<'_> {
    /// Shows the logo first. Not after a crash: then the map is wanted back.
    pub fn show_logo(&mut self) {
        self.logo = Some(Logo::Due);
        self.dirty = true;
    }
    pub(crate) fn hide_logo(&mut self) {
        self.dirty |= self.logo.take().is_some();
    }

    /// The power button is down. Whatever comes next, nothing is lost.
    pub(crate) fn ask_to_leave(&mut self, now: u32, held: bool) {
        self.save_ride();
        self.save_settings();
        self.leaving = Some(Leaving { since: now, held: held.then_some(now), sure: false });
        self.play(crate::sound::Sound::Off);
        self.dirty = true;
    }
    /// Takes the button if it is about switching off.
    pub(crate) fn leaving_button(&mut self, b: Button, p: Press, again: bool, now: u32) -> bool {
        let Some(l) = &mut self.leaving else {
            if (b, p) == (Button::Power, Press::Held) && !again {
                self.ask_to_leave(now, true);
            }
            // The rest of a hold that was answered otherwise does nothing.
            return b == Button::Power && p != Press::Click;
        };
        if l.sure {
            return true;
        }
        match (b, p) {
            (Button::Power, Press::Held) => match l.held {
                Some(t) if again => {
                    if passed(now, t) >= HOLD_MS {
                        self.switch_off(now);
                    }
                }
                _ => (l.since, l.held) = (now, Some(now)),
            },
            (Button::Power, Press::Released) => l.held = None,
            (Button::Right, Press::Click) => self.switch_off(now),
            (_, Press::Click) => self.leaving = None,
            _ => {}
        }
        true
    }
    pub(crate) fn leaving_touch(&mut self, at: P, now: u32) {
        if self.leaving.as_ref().is_some_and(|l| l.sure) {
            return;
        }
        if within(RIGHT, at) {
            self.switch_off(now);
        } else if within(LEFT, at) || !within(CARD, at) {
            self.leaving = None;
        }
    }
    /// It is decided.
    pub(crate) fn switch_off(&mut self, now: u32) {
        if self.leaving.as_ref().is_some_and(|l| l.sure) {
            return;
        }
        self.leaving = Some(Leaving { since: now, held: None, sure: true });
        self.dirty = true;
        self.save_ride();
        self.drop_rest();
        self.save_settings();
        self.end_power(now);
        self.send(crate::net::Request::SwitchOff);
    }
    pub(crate) fn step_curtain(&mut self, now: u32) {
        if let Some(Logo::Since(t)) = self.logo {
            // It moves until it is all there.
            self.dirty |= passed(now, t) < DRAWN_MS + 200;
            if passed(now, t) >= LOGO_MS {
                self.hide_logo();
            }
        }
        // The word that the button is up may get lost.
        let silent = self.held.is_none_or(|(b, t)| b != Button::Power || passed(now, t) > 700);
        if let Some(l) = &mut self.leaving {
            if l.held.is_some() {
                self.dirty = true;
                if silent {
                    l.held = None;
                }
            }
            if passed(now, l.since) > if l.sure { GONE_MS } else { ASK_MS } {
                self.leaving = None;
                self.dirty = true;
            }
        }
    }

    pub(crate) fn draw_leaving(&self, c: &mut Canvas, th: &Theme, now: u32) {
        let Some(l) = &self.leaving else { return };
        let f = &self.fonts;
        if l.sure {
            c.clear(BACK);
            icons::draw(c, Icon::Power, Size::Large, 120, 132, th.panel_dim);
            return f.text.draw_centred(c, 120, 172, tr("Turning off…"), th.panel_text);
        }
        let y = CARD.1;
        let part = l.held.map_or(0.0, |t| (passed(now, t) as f32 / HOLD_MS as f32).min(1.0));
        self.draw_question(c, th, y, Icon::Power, part, ASK);
        f.small.draw(c, 20, y + 93, &f.small.fit(tr(self.leaving_line(l.held.is_some())), 208), th.card_dim);
        self.draw_answers(c, th, "Stay on", "Turn off");
    }

    /// The two answers line up with the hardware buttons. The ring shows the hold or timeout.
    pub(crate) fn draw_question(&self, c: &mut Canvas, th: &Theme, y: i32, icon: Icon, part: f32, title: &str) {
        let (x, _, w, _) = CARD;
        let (bg, ink) = (th.card, th.card_text);
        c.rect_a(0, 0, 240, 320, 0, 20);
        c.rect(x - 1, y - 1, w + 2, CARD.1 + CARD.3 - y + 2, th.gap);
        c.rect(x, y, w, CARD.1 + CARD.3 - y, bg);
        let at = (40.0, (y + 31) as f32);
        ring(c, at, 19.0, 3.0, 1.0, th.gap);
        if part > 0.0 {
            ring(c, at, 19.0, 3.0, part, th.card_accent);
        }
        icons::draw(c, icon, Size::Normal, at.0 as i32, at.1 as i32, ink);
        // Other languages need more room for the same question.
        let title = tr(title);
        let f = if self.fonts.title.width(title) <= 204 { &self.fonts.title } else { &self.fonts.text };
        f.draw(c, 20, y + 56 + (self.fonts.title.height - f.height) / 2, title, ink);
    }

    pub(crate) fn draw_answers(&self, c: &mut Canvas, th: &Theme, no: &str, yes: &str) {
        let f = &self.fonts.text;
        for (b, name, fill, ink) in [(LEFT, no, th.tile(), th.card_text), (RIGHT, yes, th.card_accent, th.card)] {
            c.rect(b.0, b.1, b.2, b.3, fill);
            f.draw_centred(c, b.0 + b.2 / 2, b.1 + (b.3 - f.height) / 2, tr(name), ink);
        }
    }

    fn leaving_line(&self, held: bool) -> &'static str {
        match self.ride.metres > 0.0 && self.own_ride() && self.recording() {
            _ if held => HOLDING,
            true => SAVED,
            false => PRESS,
        }
    }

    pub(crate) fn draw_logo(&mut self, c: &mut Canvas, now: u32) {
        let since = match self.logo {
            Some(Logo::Since(t)) => t,
            _ => now,
        };
        self.logo = Some(Logo::Since(since));
        logo(c, &self.fonts, passed(now, since) as f32 / DRAWN_MS as f32, &self.version);
    }
}

const ASK: &str = "Turn off?";
const HOLDING: &str = "Hold power to turn off";
const SAVED: &str = "Ride progress saved.";
const PRESS: &str = "Left to cancel. Right to turn off.";

/// The same by day and by night: the light is still coming up.
pub(crate) const BACK: Color = rgb(0x14181F);

/// Part of a circle, from the top clockwise.
pub(crate) fn ring(c: &mut Canvas, (x, y): (f32, f32), r: f32, width: f32, part: f32, ink: Color) {
    let n = (part * 48.0) as usize;
    let at = |i: f32| {
        let (s, k) = (libm::sinf(i / 48.0 * core::f32::consts::TAU), libm::cosf(i / 48.0 * core::f32::consts::TAU));
        P::new(x + r * s, y - r * k)
    };
    let line: alloc::vec::Vec<P> = (0..=n).map(|i| at(i as f32)).chain([at(part * 48.0)]).collect();
    c.polyline(&line, width, ink, 32);
}

/// Ferris, the crab of the Rust language, comes riding in on a bicycle. Ferris was drawn by Karen Rustad Tölva and given
/// to everybody (CC0); this one is made of the unit's own shapes. `t` goes from 0 to 1 on the way to the middle.
pub(crate) fn logo(c: &mut Canvas, f: &Fonts, t: f32, version: &str) {
    const TYRE: Color = rgb(0xE4E8EE);
    const FRAME: Color = rgb(0x4DB2F0);
    const CRAB: Color = rgb(0xF74C00);
    const SHADE: Color = rgb(0xB83A05);
    const DARK: Color = rgb(0x1B0A02);
    const WHITE: Color = rgb(0xFFFFFF);
    c.clear(BACK);
    // Fast at first, then it brakes.
    let t = t.clamp(0.0, 1.0);
    let left = (1.0 - t) * (1.0 - t) * 190.0;
    let p = |x: f32, y: f32| P::new(x - left, y);
    let ground = 178.0;
    c.rect(0, ground as i32, 240, 3, mix(BACK, TYRE, 7));
    // The dashes of the road stand still while it rolls over them.
    (0..7).for_each(|i| c.round_rect(8 + i * 34, ground as i32 + 9, 18, 3, 1, rgb(0xFFD21F)));

    let (back, front, r) = (p(76.0, ground - 29.0), p(166.0, ground - 29.0), 27.0);
    for w in [back, front] {
        ring(c, (w.x, w.y), r, 5.0, 1.0, TYRE);
        // A metre of road turns a wheel as far as it should.
        for k in 0..4 {
            let a = -left / r + k as f32 * core::f32::consts::FRAC_PI_4;
            let (s, q) = (libm::sinf(a) * (r - 3.0), libm::cosf(a) * (r - 3.0));
            c.line(P::new(w.x - q, w.y - s), P::new(w.x + q, w.y + s), 1.2, mix(BACK, TYRE, 13), 32);
        }
        c.disc(w.x, w.y, 4.0, TYRE);
    }
    // The legs behind the frame, the frame, and the legs in front of it.
    let (pedals, seat, head) = (p(114.0, ground - 26.0), p(100.0, 112.0), p(151.0, 108.0));
    let turn = -left / 14.0 + 0.9;
    let foot = |k: f32| P::new(pedals.x + 11.0 * k * libm::cosf(turn), pedals.y + 11.0 * k * libm::sinf(turn));
    let leg = |c: &mut Canvas, hip: P, k: f32, ink: Color| {
        let g = foot(k);
        let knee = P::new((hip.x + g.x) / 2.0 + 11.0, (hip.y + g.y) / 2.0 - 3.0);
        c.polyline(&[hip, knee, g], 7.0, ink, 32);
        c.line(P::new(g.x - 3.0, g.y + 1.0), P::new(g.x + 6.0, g.y + 1.0), 5.0, ink, 32);
    };
    leg(c, p(118.0, 100.0), -1.0, SHADE);
    for l in [[seat, pedals], [pedals, head], [head, seat], [seat, back], [back, pedals], [head, front]] {
        c.line(l[0], l[1], 4.6, FRAME, 32);
    }
    c.polyline(&[head, p(148.0, 97.0), p(160.0, 95.0)], 4.6, TYRE, 32);
    c.line(p(91.0, 109.0), p(110.0, 109.0), 6.0, TYRE, 32);
    ring(c, (pedals.x, pedals.y), 7.0, 3.0, 1.0, TYRE);
    c.line(foot(-1.0), foot(1.0), 3.0, TYRE, 32);
    leg(c, p(100.0, 100.0), 1.0, CRAB);

    // The arms: one holds the bar, the other waves.
    let wave = libm::sinf(t * 9.0) * 4.0 * (1.0 - t * 0.6);
    c.polyline(&[p(134.0, 88.0), p(148.0, 90.0), p(157.0, 92.0)], 7.0, CRAB, 32);
    c.polyline(&[p(70.0, 84.0), p(52.0, 78.0), p(47.0 + wave, 60.0)], 7.0, CRAB, 32);
    let claw = |c: &mut Canvas, at: P, dir: f32, r: f32| {
        c.disc(at.x, at.y, r, CRAB);
        // Open towards `dir`.
        let q = |a: f32, k: f32| P::new(at.x + r * k * libm::cosf(dir + a), at.y + r * k * libm::sinf(dir + a));
        c.shape(&[q(0.0, 0.05), q(-0.42, 1.3), q(0.42, 1.3)], BACK);
    };
    claw(c, p(46.0 + wave, 50.0), -1.45, 13.0);
    claw(c, p(163.0, 90.0), 0.1, 10.5);

    // The shell: spikes along the top, round below.
    let mid = p(102.0, 86.0);
    let mut shell: alloc::vec::Vec<P> = alloc::vec::Vec::with_capacity(60);
    let around = |a: f32, k: f32, tall: f32| P::new(mid.x + 42.0 * k * libm::cosf(a), mid.y + tall * k * libm::sinf(a));
    let pi = core::f32::consts::PI;
    (0..=22).for_each(|i| shell.push(around(pi + pi * i as f32 / 22.0, if i % 2 == 1 { 1.16 } else { 0.99 }, 28.0)));
    (1..22).for_each(|i| shell.push(around(pi * i as f32 / 22.0, 0.99, 17.0)));
    c.shape(&shell, CRAB);
    for x in [-13.0, 13.0] {
        let (ex, ey) = (mid.x + x + 4.0, mid.y - 5.0);
        c.disc(ex, ey, 7.2, DARK);
        c.disc(ex + 2.2, ey - 2.4, 2.6, WHITE);
    }
    let smile: alloc::vec::Vec<P> = (0..=8).map(|i| 0.35 + (pi - 0.7) * i as f32 / 8.0).map(|a| P::new(mid.x + 4.0 + 7.0 * libm::cosf(a), mid.y + 1.0 + 6.0 * libm::sinf(a))).collect();
    c.polyline(&smile, 2.4, DARK, 32);

    f.title.draw_centred(c, 120, 212, "vélo-rs", WHITE);
    f.small.draw_centred(c, 120, 248, version, rgb(0x9AA5B5));
}

pub(crate) fn version() -> String {
    env!("CARGO_PKG_VERSION").into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::net::Request;
    use crate::{SCREEN_H, SCREEN_W};
    use alloc::vec;
    use alloc::vec::Vec;

    fn requests(a: &mut App) -> Vec<Request> {
        core::iter::from_fn(|| a.next_request()).collect()
    }
    fn off(a: &mut App) -> usize {
        requests(a).iter().filter(|r| **r == Request::SwitchOff).count()
    }
    fn app() -> App<'static> {
        let mut a = App::new(vec![], None);
        requests(&mut a);
        a
    }
    /// The unit reports a held button about every 300 ms.
    fn hold(a: &mut App, from: u32, ms: u32) {
        for t in (from..=from + ms).step_by(100) {
            if (t - from).is_multiple_of(300) {
                a.on_button(Button::Power, Press::Held, t);
            }
            a.tick(t);
        }
    }

    #[test]
    fn it_asks_before_it_switches_off() {
        // Let go after half a second: the question stays, and the unit stays on until it is answered.
        let answers: [(&dyn Fn(&mut App), usize); 7] = [
            (&|a| a.on_button(Button::Right, Press::Click, 3000), 1),
            (&|a| a.on_button(Button::Left, Press::Click, 3000), 0),
            (&|a| a.on_button(Button::Power, Press::Click, 3000), 0),
            (&|a| a.on_touch(&[(170, 280)], 3000), 1),
            (&|a| a.on_touch(&[(60, 280)], 3000), 0),
            (&|a| a.on_touch(&[(120, 40)], 3000), 0),
            (&|a| (30..150).for_each(|i| a.tick(i * 100)), 0),
        ];
        for (i, (answer, n)) in answers.into_iter().enumerate() {
            let mut a = app();
            hold(&mut a, 1000, 600);
            a.on_button(Button::Power, Press::Released, 1700);
            a.tick(2500);
            assert!(a.leaving.is_some() && off(&mut a) == 0, "{i}");
            answer(&mut a);
            assert_eq!(off(&mut a), n, "{i}");
            assert_eq!(a.leaving.is_some(), n > 0, "{i}");
            // A touch is over with the finger: it does nothing to what is below.
            a.on_touch(&[], 3050);
            assert!(!a.control && a.pages.is_empty(), "{i}");
        }
        // On the card, beside its buttons, is no answer.
        let mut a = app();
        hold(&mut a, 1000, 0);
        a.on_touch(&[(120, 200)], 1500);
        assert!(a.leaving.is_some() && off(&mut a) == 0);
    }

    #[test]
    fn holding_on_switches_it_off_in_good_time() {
        let mut a = app();
        hold(&mut a, 1000, 800);
        assert_eq!(off(&mut a), 0);
        hold(&mut a, 1900, 400);
        assert_eq!(off(&mut a), 1, "before the co-processor does it, 1.5 s after the first report");
        // Still held, and once is enough.
        hold(&mut a, 2400, 3000);
        assert_eq!(off(&mut a), 0);
        // It did not work: back to the map, and the button does its work again.
        a.tick(14_000);
        assert!(a.leaving.is_none());
        hold(&mut a, 20_000, 100);
        assert!(a.leaving.is_some());
    }

    #[test]
    fn it_can_be_switched_off_with_the_touch_locked() {
        let mut a = app();
        a.locked = true;
        hold(&mut a, 1000, 100);
        a.on_touch(&[(170, 280)], 1500);
        assert_eq!(off(&mut a), 0, "rain on the glass");
        a.on_button(Button::Right, Press::Click, 2000);
        assert_eq!(off(&mut a), 1);
    }

    #[test]
    fn the_logo_comes_first_and_does_not_get_in_the_way() {
        let mut px = vec![0; SCREEN_W * SCREEN_H];
        let mut a = app();
        a.show_logo();
        a.tick(700);
        assert!(a.logo.is_some() && a.dirty, "it waits for the first picture");
        for t in (800..2300).step_by(50) {
            a.tick(t);
            a.draw(&mut Canvas::new(&mut px, SCREEN_W, SCREEN_H), t);
            assert_eq!(px[0], BACK);
        }
        a.tick(2300);
        assert!(a.logo.is_none() && a.dirty);
        a.draw(&mut Canvas::new(&mut px, SCREEN_W, SCREEN_H), 2300);
        // Whoever is in a hurry touches it away, and that is all the touch does.
        for i in 0..2 {
            a.show_logo();
            a.draw(&mut Canvas::new(&mut px, SCREEN_W, SCREEN_H), 3000);
            if i == 0 {
                a.on_touch(&[(120, 160)], 3100);
                a.on_touch(&[], 3150);
            } else {
                a.on_button(Button::Left, Press::Click, 3100);
            }
            assert!(a.logo.is_none() && a.pages.is_empty() && !a.control);
        }
    }

    #[test]
    fn its_words_fit() {
        let f = Fonts::load();
        for s in [HOLDING, SAVED, PRESS] {
            assert!(f.small.width(s) <= CARD.2 - 12, "{s}");
        }
        assert!(f.title.width(ASK) <= CARD.2 - 20);
        assert!(["Stay on", "Turn off"].iter().all(|s| f.text.width(s) <= LEFT.2 - 8));
    }
}
