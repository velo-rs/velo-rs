//! While the unit is a USB drive: what the screen says, and when that ends. The unit runs nothing else meanwhile, because
//! two programs that write to one file system destroy it. It starts anew for this, and again afterwards.
use crate::font::Fonts;
use crate::lang::{num, tr};
use crate::nrf::{Button, Press};
use crate::raster::{Canvas, P};
use crate::theme::Theme;
use crate::units::passed;
use alloc::format;
use alloc::string::String;

/// Nobody has connected a computer.
const ALONE_MS: u32 = 300_000;
/// The computer is silent: the cable is out, or it sleeps.
const PULLED_MS: u32 = 3_000;
const ASLEEP_MS: u32 = 60_000;
/// Time to read that it is over.
const OVER_MS: u32 = 2_500;
/// A second press within this time ends it although the computer still holds the drive.
const AGAIN_MS: u32 = 6_000;
/// Something is being written as long as the last block is not older.
const WRITING_MS: u32 = 1_500;

/// What the driver has counted.
#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub struct Traffic {
    /// Kilobytes.
    pub read: u32,
    pub written: u32,
    pub errors: u32,
    pub quiet_ms: u32,
    pub mounted: bool,
    pub asleep: bool,
    pub ejected: bool,
}

pub struct Cable {
    changes: bool,
    since: u32,
    t: Traffic,
    /// When the number of written blocks last grew.
    wrote: Option<u32>,
    was_mounted: bool,
    silent: Option<u32>,
    /// It ends; since when.
    over: Option<u32>,
    pressed: Option<u32>,
    /// Percent, and whether the cable brings power.
    pub battery: Option<u8>,
    pub charging: Option<bool>,
    pub failed: Option<String>,
}

impl Cable {
    pub fn new(changes: bool, now: u32) -> Self {
        Self { changes, since: now, t: Traffic::default(), wrote: None, was_mounted: false, silent: None, over: None, pressed: None, battery: None, charging: None, failed: None }
    }
    fn writing(&self, now: u32) -> bool {
        self.wrote.is_some_and(|w| passed(now, w) < WRITING_MS)
    }
    /// The computer may still have something to write that it has not sent.
    fn holds(&self) -> bool {
        self.changes && self.t.mounted && !self.t.asleep && !self.t.ejected
    }
    /// Says whether it is time to go back to riding.
    pub fn step(&mut self, t: Traffic, now: u32) -> bool {
        if t.written != self.t.written {
            self.wrote = Some(now);
        }
        self.t = t;
        self.was_mounted |= t.mounted;
        self.silent = if t.asleep { self.silent.or(Some(now)) } else { None };
        let pulled = if self.charging == Some(false) { PULLED_MS } else { ASLEEP_MS };
        if t.ejected || (self.was_mounted && self.silent.is_some_and(|s| passed(now, s) >= pulled)) {
            self.over.get_or_insert(now);
        }
        if !self.was_mounted && passed(now, self.since) >= ALONE_MS {
            self.over.get_or_insert(now);
        }
        self.over.is_some_and(|o| passed(now, o) >= OVER_MS)
    }
    /// The two buttons below the screen.
    pub fn button(&mut self, b: Button, p: Press, now: u32) {
        if b == Button::Power || p != Press::Click || self.writing(now) {
            return;
        }
        if self.holds() && !self.pressed.is_some_and(|t| passed(now, t) < AGAIN_MS) {
            self.pressed = Some(now);
        } else {
            self.over.get_or_insert(now);
        }
    }

    pub fn draw(&self, c: &mut Canvas, f: &Fonts, th: &Theme, now: u32) {
        c.clear(th.page);
        let warn = self.pressed.is_some_and(|t| passed(now, t) < AGAIN_MS);
        let (title, lines): (&str, [&str; 2]) = if let Some(e) = &self.failed {
            ("This did not work", [e, "Press a button to go back."])
        } else if self.over.is_some() {
            ("Finished", ["You can pull the cable now.", "Back to riding…"])
        } else if self.writing(now) {
            ("Writing files", ["Do not pull the cable", "or turn off the unit."])
        } else if warn {
            ("Eject it first", ["Eject the drive on the computer.", "Press again to stop anyway."])
        } else if !self.t.mounted {
            ("Plug in the cable", ["The computer will show a", "drive with the unit's files."])
        } else if self.changes {
            ("Connected", ["You can change files. Eject the", "drive before you pull the cable."])
        } else {
            ("Connected", ["The files are in the folder VELO.", "They can only be read."])
        };
        let linked = self.t.mounted && self.over.is_none();
        self.picture(c, th, linked, now);
        let ink = if self.failed.is_some() || warn || self.writing(now) { th.card_accent } else { th.bar_text };
        f.title.draw_centred(c, 120, 154, tr(title), ink);
        for (i, l) in lines.iter().enumerate() {
            f.small.draw_centred(c, 120, 188 + i as i32 * 19, tr(l), th.bar_dim);
        }
        let mb = |kb: u32| if kb < 10_240 { format!("{} MB", num(kb as f32 / 1024.0, 1)) } else { format!("{} MB", kb / 1024) };
        let mut y = 238;
        let mut say = |a: &str, b: String| {
            f.small.draw(c, 16, y, tr(a), th.bar_dim);
            f.small.draw_right(c, 224, y, &b, th.bar_text);
            y += 19;
        };
        if self.t.read + self.t.written > 0 {
            say("Read", mb(self.t.read));
            if self.changes {
                say("Written", mb(self.t.written));
            }
        }
        if let Some(b) = self.battery {
            say("Battery", crate::units::percent(b));
        }
        f.small.draw_centred(c, 120, 300, if self.over.is_some() { "" } else { tr("Left or right button: stop") }, th.bar_dim);
    }

    /// The unit, a cable, and a computer.
    fn picture(&self, c: &mut Canvas, th: &Theme, linked: bool, now: u32) {
        let (ink, wire) = (th.bar_text, if linked { th.card_accent } else { th.bar_dim });
        c.round_rect(26, 46, 48, 70, 9, ink);
        c.round_rect(31, 52, 38, 50, 4, th.page);
        c.disc(43.0, 109.0, 2.5, th.page);
        c.disc(57.0, 109.0, 2.5, th.page);
        c.polyline(&[P::new(35.0, 92.0), P::new(44.0, 78.0), P::new(51.0, 85.0), P::new(64.0, 62.0)], 3.0, th.card_accent, 32);
        c.round_rect(142, 46, 76, 54, 6, ink);
        c.round_rect(147, 51, 66, 43, 3, th.page);
        c.round_rect(132, 104, 96, 9, 4, ink);
        // The cable is whole once a computer has answered; then dots run along it while there is something to do.
        let end = if linked { 132 } else { 100 };
        c.rect(74, 106, end - 74, 4, wire);
        if linked {
            if self.t.quiet_ms < 400 {
                let k = (now / 60 % 14) as f32 * 4.0;
                c.disc(76.0 + k, 108.0, 4.0, wire);
            }
        } else {
            c.round_rect(96, 102, 12, 12, 3, wire);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ON: Traffic = Traffic { read: 0, written: 0, errors: 0, quiet_ms: 9_999, mounted: true, asleep: false, ejected: false };
    const NONE: Traffic = Traffic { mounted: false, ..ON };

    /// When it ends, if nothing changes any more.
    fn ends(k: &mut Cable, t: Traffic, from: u32, until: u32) -> Option<u32> {
        (from..until).step_by(100).find(|n| k.step(t, *n))
    }

    #[test]
    fn it_ends_by_itself_without_a_computer_and_when_the_cable_is_out() {
        let mut k = Cable::new(false, 0);
        assert_eq!(ends(&mut k, NONE, 0, 400_000), Some(ALONE_MS + OVER_MS));
        let mut k = Cable::new(false, 0);
        assert_eq!(ends(&mut k, ON, 0, 3_600_000), None, "as long as it is connected");
        // A computer that sleeps for a moment is no reason.
        let away = Traffic { asleep: true, ..ON };
        assert_eq!(ends(&mut k, away, 0, 30_000), None);
        assert_eq!(ends(&mut k, ON, 30_000, 31_000), None);
        assert_eq!(ends(&mut k, away, 100_000, 300_000), Some(100_000 + ASLEEP_MS + OVER_MS));
        // Without power from the cable it is out.
        let mut k = Cable::new(false, 0);
        k.step(ON, 0);
        k.charging = Some(false);
        assert_eq!(ends(&mut k, away, 1_000, 90_000), Some(1_000 + PULLED_MS + OVER_MS));
    }
    #[test]
    fn a_button_stops_it_but_not_while_the_computer_holds_the_drive() {
        let press = |k: &mut Cable, now| k.button(Button::Left, Press::Click, now);
        // Nothing can be lost when files can only be read.
        let mut k = Cable::new(false, 0);
        k.step(ON, 0);
        press(&mut k, 100);
        assert_eq!(ends(&mut k, ON, 100, 9_000), Some(100 + OVER_MS));

        let mut k = Cable::new(true, 0);
        k.step(ON, 0);
        press(&mut k, 100);
        assert_eq!(ends(&mut k, ON, 100, 20_000), None, "the first press only warns");
        // While something is being written it does nothing at all.
        k.step(Traffic { written: 64, ..ON }, 20_000);
        press(&mut k, 20_100);
        press(&mut k, 20_200);
        assert_eq!(ends(&mut k, Traffic { written: 64, ..ON }, 20_300, 40_000), None);
        press(&mut k, 40_000);
        press(&mut k, 42_000);
        assert!(ends(&mut k, Traffic { written: 64, ..ON }, 42_000, 50_000).is_some());
        // Ejected on the computer: over without any button.
        let mut k = Cable::new(true, 0);
        k.step(ON, 0);
        assert_eq!(ends(&mut k, Traffic { ejected: true, ..ON }, 5_000, 20_000), Some(5_000 + OVER_MS));
        // The power button is for switching off.
        let mut k = Cable::new(false, 0);
        k.button(Button::Power, Press::Click, 0);
        assert_eq!(ends(&mut k, ON, 0, 9_000), None);
    }
    #[test]
    fn every_line_fits() {
        let f = Fonts::load();
        let mut px = alloc::vec![0; crate::SCREEN_W * crate::SCREEN_H];
        let mut k = Cable::new(true, 0);
        (k.battery, k.charging) = (Some(100), Some(true));
        let busy = Traffic { read: 3_900_000, written: 3_900_000, quiet_ms: 0, ..ON };
        for t in [NONE, ON, busy, Traffic { ejected: true, ..busy }] {
            k.step(t, 1_000);
            for th in [&crate::theme::DAY, &crate::theme::NIGHT] {
                k.draw(&mut Canvas::new(&mut px, crate::SCREEN_W, crate::SCREEN_H), &f, th, 1_100);
            }
        }
        for l in ["The computer will show a", "drive with the unit's files.", "The files are in the folder VELO.", "Eject the drive on the computer.", "You can change files. Eject the", "drive before you pull the cable.", "Left or right button: stop"] {
            assert!(f.small.width(l) <= 228, "{l}: {}", f.small.width(l));
        }
        for l in ["This did not work", "Plug in the cable", "Being written", "Eject it first"] {
            assert!(f.title.width(l) <= 228, "{l}");
        }
    }
}
