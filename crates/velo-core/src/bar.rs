//! The signs at the top of the screen: the same ones, in the same order, on the riding pages and the home screen.
//! From the right: the battery, the position, the sensors, Wi-Fi, the lock, and Do not disturb.
use crate::dev::Setting;
use crate::icons::{self, Icon, Size};
use crate::lang::tr;
use crate::net::Wifi;
use crate::raster::{Canvas, Color, P};
use crate::ride::Stage;
use crate::theme::{Theme, DARK};
use crate::ui::App;
use alloc::{format, string::String, vec::Vec};

/// Between two signs.
const GAP: i32 = 5;
const BATTERY_W: i32 = 20;

struct Sign {
    icon: Option<Icon>,
    /// How wide the icon is drawn, and what stands behind it.
    w: i32,
    more: String,
    ink: Color,
    /// Those with the highest number give way first when there is too little room.
    waits: u8,
}

/// The colours: of the ground, of what counts, and of what is quiet.
#[derive(Clone, Copy)]
pub(crate) struct Inks {
    pub ground: Color,
    pub ink: Color,
    pub dim: Color,
}

impl App<'_> {
    fn signs(&self, th: &Theme, k: Inks, words: bool, stale: bool) -> Vec<Sign> {
        let sign = |icon, w, ink, waits| Sign { icon: Some(icon), w, more: String::new(), ink, waits };
        let mut v = Vec::with_capacity(5);
        v.push(match self.pos {
            // Before a ride one waits for it: there it stands in words. In a break there is no room for them.
            None if words && self.ride.stage != Stage::Paused => Sign { icon: None, w: 0, more: "No GPS".into(), ink: k.ink, waits: 0 },
            None => sign(Icon::Near, 12, k.dim, 0),
            Some(_) => sign(Icon::Near, 12, if stale || self.reckon.active() { th.primary_ink() } else { k.ink }, 0),
        });
        // Without any there is nothing to say, unless one has dropped out on this ride.
        let dropped = self.sensors.dropped();
        if self.sensors.count() > 0 || dropped {
            let ink = if dropped { th.card_accent } else { k.ink };
            v.push(Sign { more: format!("{}", self.sensors.count()), ..sign(Icon::Sensors, 12, ink, 1) });
        }
        // Nothing on a ride depends on it.
        if self.wifi != Wifi::Off {
            v.push(sign(Icon::Wifi, 16, if matches!(self.wifi, Wifi::Online(_)) { k.ink } else { k.dim }, 4));
        }
        // The home screen has it in the corner.
        if self.locked && !words {
            v.push(sign(Icon::Lock, 10, k.ink, 2));
        }
        if self.has_phone() && self.settings.on(Setting::Quiet) {
            v.push(sign(Icon::Quiet, 14, k.ink, 3));
        }
        v
    }

    /// Draws them between `left` and `right` and returns where they begin.
    pub(crate) fn draw_signs(&self, c: &mut Canvas, th: &Theme, k: Inks, (left, right): (i32, i32), cy: i32, words: bool, stale: bool) -> i32 {
        let f = &self.fonts.small;
        let mut x = right;
        if let Some((p, charging)) = self.battery {
            x -= BATTERY_W;
            let low = p <= 20;
            let ink = if charging { th.positive } else if low { th.card_accent } else { k.ink };
            c.round_rect(x, cy - 5, 18, 10, 2, k.dim);
            c.rect(x + 18, cy - 2, 2, 4, k.dim);
            c.rect(x + 1, cy - 4, 16, 8, k.ground);
            c.rect(x + 2, cy - 3, (14 * p.min(100) as i32 + 99) / 100, 6, ink);
            let t = format!("{p}");
            x -= f.width(&t) + 4;
            f.draw(c, x, cy - f.height / 2, &t, if low || charging { ink } else { k.ink });
        }
        let wide = |s: &Sign| GAP + s.w + if s.more.is_empty() { 0 } else { f.width(&s.more) + if s.icon.is_some() { 2 } else { 0 } };
        let mut signs = self.signs(th, k, words, stale);
        while x - signs.iter().map(wide).sum::<i32>() < left {
            let Some(i) = (0..signs.len()).filter(|i| signs[*i].waits > 0).max_by_key(|i| signs[*i].waits) else { break };
            signs.remove(i);
        }
        for s in &signs {
            x -= wide(s);
            if let Some(icon) = s.icon {
                icons::draw(c, icon, Size::Small, x + s.w / 2, cy, s.ink);
            }
            if !s.more.is_empty() {
                f.draw(c, x + if s.icon.is_some() { s.w + 2 } else { 0 }, cy - f.height / 2, &s.more, s.ink);
            }
        }
        x
    }

    /// A word for what is not the usual state. It stands out from everything beside it.
    pub(crate) fn draw_state(&self, c: &mut Canvas, th: &Theme, cx: i32, cy: i32, word: &str) {
        let f = &self.fonts.small;
        let half = f.width(word) / 2 + 6;
        c.round_rect(cx - half, cy - 8, 2 * half, 15, 7, th.turn);
        f.draw_centred(c, cx, cy - f.height / 2 - 1, word, DARK);
    }

    /// Where the time and the word beside it end, and where the middle of that word is, if the ride is paused.
    fn top_until(&self, clock: &str) -> (i32, Option<i32>) {
        let end = CLOCK_X + self.fonts.digits[1].width(clock);
        if self.ride.stage != Stage::Paused {
            return (end, None);
        }
        let half = self.fonts.small.width(tr(PAUSED)) / 2 + 6;
        (end + 7 + 2 * half, Some(end + 7 + half))
    }
    /// The top of the home screen: the time, whether the ride is paused, the signs, and the cross that closes it.
    pub(crate) fn draw_top(&self, c: &mut Canvas, th: &Theme) {
        let clock = self.local_time().map_or_else(|| "--:--".into(), |t| self.units().clock(t));
        let d = &self.fonts.digits[1];
        d.draw(c, CLOCK_X, TOP_Y - d.height / 2, &clock, th.panel_text);
        let (end, middle) = self.top_until(&clock);
        if let Some(x) = middle {
            self.draw_state(c, th, x, TOP_Y, tr(PAUSED));
        }
        self.draw_signs(c, th, Inks { ground: th.page, ink: th.panel_text, dim: th.panel_dim }, (end + 4, SIGNS_END), TOP_Y, true, false);
        self.draw_corner(c, th);
    }

    /// Where every page is closed. While the touchscreen is locked, one gets about with the buttons.
    pub(crate) fn draw_corner(&self, c: &mut Canvas, th: &Theme) {
        let (x, y) = (218, TOP_Y);
        if self.locked {
            return icons::draw(c, Icon::Lock, Size::Normal, x, y, th.panel_text);
        }
        let (x, y) = (x as f32, y as f32);
        c.line(P::new(x - 6.0, y - 6.0), P::new(x + 6.0, y + 6.0), 2.2, th.panel_dim, 32);
        c.line(P::new(x - 6.0, y + 6.0), P::new(x + 6.0, y - 6.0), 2.2, th.panel_dim, 32);
    }
}
/// The rider's own pause, on the riding pages and the home screen.
pub(crate) const PAUSED: &str = "PAUSED";
/// The top of the home screen: where the time begins, and where the signs end.
const CLOCK_X: i32 = 9;
const SIGNS_END: i32 = 200;
/// The middle of the line at the top of the pages.
const TOP_Y: i32 = 22;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sensors::{Sensor, SensorEvent, HEART, POWER};
    use crate::theme::{DAY, NIGHT};
    use alloc::vec;

    fn with_sensors() -> App<'static> {
        let mut a = App::new(vec![], None);
        let known = |n: u8, gives| Sensor { addr: [n; 6], kind: 0, gives, wheel_mm: 0, name: "Sensor".into() };
        a.sensors.known = vec![known(1, HEART), known(2, POWER), known(3, POWER)];
        a
    }
    fn event(a: &mut App, e: SensorEvent, now: u32) {
        a.sensors.on(e, now);
        a.step_sensors(now);
    }

    #[test]
    fn a_sensor_that_drops_out_on_a_ride_is_noticed() {
        let mut a = with_sensors();
        let addr = |a: &App, i: usize| a.sensors.known[i].addr;
        let (heart, power) = (addr(&a, 0), addr(&a, 1));
        // Before the ride they come and go as they like.
        event(&mut a, SensorEvent::Up(heart), 1000);
        event(&mut a, SensorEvent::Down(heart), 2000);
        assert!(a.sensors.count() == 0 && !a.sensors.dropped());
        event(&mut a, SensorEvent::Up(heart), 3000);
        a.ride.stage = Stage::Going;
        event(&mut a, SensorEvent::Up(power), 4000);
        // The third one has stayed at home.
        let hearts = |a: &App| a.signs(&DAY, Inks { ground: DAY.bar, ink: DAY.bar_text, dim: DAY.bar_dim }, false, false).into_iter().filter(|s| matches!(s.icon, Some(Icon::Sensors))).map(|s| (s.more, s.ink == DAY.card_accent)).collect::<Vec<_>>();
        assert_eq!(hearts(&a), [("2".into(), false)]);
        assert!(a.sensors.count() == 2 && !a.sensors.dropped());
        event(&mut a, SensorEvent::Down(power), 5000);
        assert!(a.sensors.count() == 1 && a.sensors.dropped());
        assert_eq!(hearts(&a), [("1".into(), true)]);
        event(&mut a, SensorEvent::Down(heart), 5100);
        assert_eq!(hearts(&a), [("0".into(), true)], "the last one is missed, too");
        event(&mut a, SensorEvent::Up(heart), 5200);
        a.ride.stage = Stage::Paused;
        a.step_sensors(6000);
        assert!(a.sensors.dropped(), "a break does not make it forgotten");
        event(&mut a, SensorEvent::Up(power), 7000);
        assert!(!a.sensors.dropped());
        // One that is removed is not missed, and the next ride begins anew.
        event(&mut a, SensorEvent::Down(power), 8000);
        a.sensors.forget(power);
        assert!(!a.sensors.dropped());
        event(&mut a, SensorEvent::Down(heart), 9000);
        a.ride.stage = Stage::Waiting;
        a.step_sensors(10_000);
        assert!(!a.sensors.dropped());
        // None connected and none missed: no sign at all, though some are paired.
        assert!(!a.sensors.known.is_empty() && a.sensors.count() == 0 && hearts(&a).is_empty());
    }

    /// On the home screen the word at the top says that the ride is paused, so no message covers the time there.
    #[test]
    fn a_pause_does_not_cover_the_top_of_the_home_screen() {
        (0..crate::lang::LANGUAGES.len() as u8).for_each(pause_in);
    }
    fn pause_in(language: u8) {
        let mut a = with_sensors();
        a.speaks(language);
        a.ride.stage = Stage::Going;
        a.open_page(crate::pages::Page::Menu);
        a.act(crate::setup::Action::Pause, 1000);
        assert!(a.ride.stage == Stage::Paused && a.message_on_page().is_none());
        a.say("Storage full", 1100);
        assert_eq!(a.message_on_page(), Some(tr("Storage full")), "all else is still said");
        a.act(crate::setup::Action::Pause, 1200);
        assert_eq!(a.message_on_page(), Some(tr("Recording resumed")));
        // No other page has the word.
        a.open_page(crate::pages::Page::Ride);
        a.act(crate::setup::Action::Pause, 1300);
        assert_eq!(a.message_on_page(), Some(tr(crate::record::RIDE_PAUSED)));
        // The position and a full battery have room beside it, whatever the time is.
        a.battery = Some((100, false));
        let mut px = vec![0; 240 * 44];
        let mut c = Canvas::new(&mut px, 240, 44);
        let k = Inks { ground: DAY.page, ink: DAY.panel_text, dim: DAY.panel_dim };
        for (pos, clock) in [(None, "20:08"), (Some(crate::fake::demo_place()), "20:08"), (None, "9:41")] {
            a.pos = pos;
            let end = a.top_until(clock).0;
            let x = a.draw_signs(&mut c, &DAY, k, (end + 4, SIGNS_END), TOP_Y, true, false);
            assert!(x >= end + 4, "{x} {end}");
        }
    }

    #[test]
    fn the_signs_never_run_into_the_time() {
        for (th, battery) in [(&DAY, 100), (&NIGHT, 7)] {
            let mut a = with_sensors();
            a.trust_phone(crate::iphone::Pretend::known());
            a.settings.set(Setting::Quiet, true);
            let first = a.sensors.known[0].addr;
            event(&mut a, SensorEvent::Up(first), 1000);
            (a.battery, a.locked, a.wifi) = (Some((battery, false)), true, Wifi::Online("192.168.1.50".into()));
            let k = Inks { ground: th.bar, ink: th.bar_text, dim: th.bar_dim };
            let mut px = vec![0; 240 * 40];
            let mut c = Canvas::new(&mut px, 240, 40);
            for words in [false, true] {
                // The more room, the more signs, and never one too far to the left.
                let mut was = 0;
                for left in (40..=170).rev().step_by(5) {
                    let x = a.draw_signs(&mut c, th, k, (left, 235), 10, words, false);
                    let signs = 235 - x;
                    assert!(x >= left || left > 140, "{x} {left}");
                    assert!(signs >= was, "{left}");
                    was = signs;
                }
                assert!(was > 100);
            }
        }
    }
}
