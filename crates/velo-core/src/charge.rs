//! What is seen while the unit is switched off and only charges: how full the battery is. It comes up when the charger is
//! plugged in, and again when somebody touches the screen or a button. Then it goes dark, for the unit may lie beside a
//! bed. Nothing else happens meanwhile: the radios rest. Holding the power button switches the unit on, as always.
use crate::curtain::BACK;
use crate::net::Wifi;
use crate::raster::{mix, rgb, Canvas, Color};
use crate::theme::NIGHT;
use crate::ui::App;
use crate::units::passed;
use alloc::format;

/// So long it can be seen.
pub(crate) const SHOWN_MS: u32 = 10_000;
/// The bar that is being filled comes and goes.
const BLINK_MS: u32 = 700;
/// How bright it is, in thousandths. The light sensor is off, too.
pub const LIGHT: u16 = 400;
/// Chargers end a little earlier than the gauge does.
const FULL: u8 = 97;
const INK: Color = rgb(0xFFFFFF);
const DIM: Color = rgb(0x9AA5B5);

impl App<'_> {
    /// The charger has woken the unit, which stays off; or somebody wants to see how full it is.
    pub fn show_charge(&mut self, now: u32) {
        if self.wifi != Wifi::Off {
            self.wifi_off();
        }
        self.leaving = None;
        (self.charge, self.dirty) = (Some(now), true);
    }
    /// The unit is switched on: that begins as always, and Wi-Fi is as the rider has left it.
    pub fn end_charge(&mut self) {
        if self.charge.take().is_some() {
            self.show_logo();
            if self.wifi_wanted && self.wifi == Wifi::Off {
                self.wifi_on();
            }
        }
    }
    /// Whether there is anything to see now. Asks for a new picture when the bar blinks.
    pub fn charge_shown(&mut self, now: u32) -> bool {
        let Some(since) = self.charge else { return false };
        let t = passed(now, since);
        self.dirty |= t / BLINK_MS != passed(self.charge_drawn, since) / BLINK_MS;
        t < SHOWN_MS
    }

    pub fn draw_charge(&mut self, c: &mut Canvas, now: u32) {
        (self.dirty, self.charge_drawn) = (false, now);
        let f = &self.fonts;
        c.clear(BACK);
        f.small.draw_centred(c, 120, 292, "Hold power to switch on", DIM);
        let Some((percent, charging)) = self.battery else { return };
        // Ten bars, and the one that is being filled.
        let (x, y, w, h) = (30, 40, 172, 72);
        c.rect(x, y, w, h, INK);
        c.rect(x + 3, y + 3, w - 6, h - 6, BACK);
        c.rect(x + w, y + 22, 8, h - 44, INK);
        let lit = percent as i32 / 10;
        let blinks = charging && (passed(now, self.charge.unwrap_or(now)) / BLINK_MS).is_multiple_of(2);
        for i in 0..10 {
            let on = i < lit || i == lit && blinks;
            c.rect(x + 8 + i * 16, y + 8, 12, h - 16, if on { NIGHT.positive } else { mix(BACK, INK, 3) });
        }
        // The figure, with a smaller sign behind it.
        let (d, n, sign) = (&f.digits[5], format!("{percent}"), &f.title);
        let (wide, gap) = (d.width(&n), 6);
        let left = 120 - (wide + gap + sign.width("%")) / 2;
        d.draw(c, left, 134, &n, INK);
        sign.draw(c, left + wide + gap, 134 + d.height - sign.height, "%", DIM);
        let state = if charging && percent < 100 { "Charging" } else if percent >= FULL { "Full" } else { "Not charging" };
        f.text.draw_centred(c, 120, 246, state, INK);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::net::Request;
    use crate::ui::tests::requests;
    use crate::{SCREEN_H, SCREEN_W};
    use alloc::{vec, vec::Vec};

    #[test]
    fn it_can_be_seen_for_a_moment_and_again_when_asked() {
        let mut a = App::new(vec![], None);
        let mut px = vec![0; SCREEN_W * SCREEN_H];
        assert!(!a.charge_shown(500));
        a.on_battery(57, true);
        for from in [1_000, u32::MAX - 3_000] {
            a.show_charge(from);
            let (mut pictures, mut seen) = (Vec::new(), 0);
            for t in (0..15_000).step_by(20) {
                let now = from.wrapping_add(t);
                if a.charge_shown(now) {
                    seen += 20;
                    if a.dirty {
                        a.draw_charge(&mut Canvas::new(&mut px, SCREEN_W, SCREEN_H), now);
                        pictures.push(px.iter().filter(|p| **p == NIGHT.positive).count());
                    }
                }
            }
            assert_eq!(seen, SHOWN_MS);
            // One picture for every change of the bar: with it and without it in turn.
            assert!((14..=16).contains(&pictures.len()) && pictures.windows(2).all(|w| w[0] != w[1]), "{pictures:?}");
        }
    }

    #[test]
    fn wifi_rests_meanwhile() {
        let mut a = App::new(vec![], None);
        a.wifi_on();
        requests(&mut a);
        a.show_charge(1000);
        assert!(a.wifi == Wifi::Off && requests(&mut a).contains(&Request::WifiOff));
        a.show_charge(9000);
        assert!(requests(&mut a).is_empty());
        a.end_charge();
        assert!(a.wifi == Wifi::Scanning && requests(&mut a).contains(&Request::Scan));
        assert!(a.logo.is_some());
        // A start by hand has nothing to end, and what the rider has switched off stays off.
        a.end_charge();
        assert!(requests(&mut a).is_empty());
        a.wifi_switch();
        a.show_charge(1000);
        a.end_charge();
        assert!(a.wifi == Wifi::Off && !requests(&mut a).contains(&Request::Scan));
    }

    /// Nobody uses it for hours, and the battery is full: it is off already.
    #[test]
    fn it_does_not_switch_itself_off_once_more() {
        for on in [false, true] {
            let mut a = App::new(vec![], None);
            a.set_opt(crate::setup::Opt::Sleep, 1);
            a.on_battery(100, false);
            a.show_charge(0);
            if on {
                a.end_charge();
            }
            (0..14_400).for_each(|t| a.tick(t * 1000));
            assert_eq!(requests(&mut a).contains(&Request::SwitchOff), on);
        }
    }

    /// Whatever the battery says, the words and the figure are on the screen, one above the other.
    #[test]
    fn every_charge_has_room() {
        let mut a = App::new(vec![], None);
        let mut px = vec![0; SCREEN_W * SCREEN_H];
        for charging in [false, true] {
            for percent in [0, 1, 9, 10, 57, 96, 97, 99, 100, 255] {
                a.on_battery(percent, charging);
                a.show_charge(0);
                a.draw_charge(&mut Canvas::new(&mut px, SCREEN_W, SCREEN_H), 0);
                let clear = |x: usize| (0..SCREEN_H).all(|y| px[y * SCREEN_W + x] == BACK);
                assert!((0..12).all(clear) && (SCREEN_W - 8..SCREEN_W).all(clear), "{percent}");
            }
        }
    }
}
