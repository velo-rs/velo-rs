use super::*;
use crate::geo::Pt;
use crate::net::{NetEvent, Request, Wifi};
use crate::nmea::Fix;
use crate::nrf::{Button, Press};
use crate::route::{Cue, Route, Turn};
use crate::setup::Opt;
use alloc::{string::String, vec};

/// North for 3 km, with one turn to the right after two of them.
fn turning() -> Route {
    let north = |m: f64| Pt::from_lat_lon(45.0 + m / 111_200.0, 6.0);
    let pts: Vec<Pt> = (0..=200).map(|i| north(i as f64 * 10.0)).chain((1..=100).map(|i| Pt::from_lat_lon(45.0 + 2000.0 / 111_200.0, 6.0 + i as f64 * 10.0 / 78_600.0))).collect();
    Route::new("R".into(), pts, vec![], vec![Cue { point: 200, turn: Turn::Right, exit: 0, road: String::new() }])
}
struct Road {
    a: App<'static>,
    now: u32,
    metres: f64,
}
impl Road {
    fn new(route: Option<Route>) -> Self {
        let mut a = App::new(vec![], route);
        a.set_opt(Opt::Record, 1);
        a.set(Setting::Saver, true);
        let mut r = Self { a, now: 1_000, metres: 0.0 };
        r.ride(2, 5.0);
        r
    }
    /// So many seconds at this speed. Returns those in which it was light.
    fn ride(&mut self, seconds: u32, mps: f32) -> Vec<u32> {
        let mut light = vec![];
        for s in 0..seconds {
            self.metres += mps as f64;
            let (n, e) = (self.metres.min(2000.0), (self.metres - 2000.0).max(0.0));
            let pos = Pt::from_lat_lon(45.0 + n / 111_200.0, 6.0 + e / 78_600.0);
            self.a.on_fix(Fix { pos: Some(pos), speed_mps: mps, course: Some(if e > 0.0 { 90.0 } else { 0.0 }), ..Fix::default() }, self.now);
            for _ in 0..10 {
                self.now += 100;
                self.a.tick(self.now);
            }
            if !self.a.dark() {
                light.push(s);
            }
            assert_eq!(self.a.dark(), self.a.backlight() == 0);
        }
        light
    }
    /// Rides until it is dark.
    fn settle(&mut self) {
        self.ride(45, 5.0);
        assert!(self.a.dark());
        self.a.dirty = false;
    }
}

#[test]
fn it_is_dark_until_something_happens() {
    let mut r = Road::new(None);
    assert!(r.ride(20, 5.0).len() == 20 && r.ride(60, 5.0).len() < 25, "after a while");
    r.settle();
    // A finger brings the light back, and does nothing else: not even when it moves.
    let page = r.a.where_now();
    for x in [200, 150, 90, 40] {
        r.now += 20;
        r.a.on_touch(&[(x, 150)], r.now);
    }
    r.a.on_touch(&[], r.now + 20);
    assert!(!r.a.dark() && r.a.dirty && r.a.backlight() > 0 && r.a.where_now() == page && r.a.look.is_none());
    assert_eq!(r.ride(60, 5.0).len(), (USED_MS / 1000) as usize - 1);
    // The same goes for a button; the next press is one as usual.
    r.a.on_button(Button::Right, Press::Click, r.now);
    assert!(!r.a.dark() && r.a.where_now() == page);
    r.a.on_button(Button::Right, Press::Click, r.now + 500);
    assert_ne!(r.a.where_now(), page);
    // What is held acts at once: the menu, or the question whether to switch off, light up with it.
    r.settle();
    r.a.on_button(Button::Left, Press::Held, r.now);
    assert!(!r.a.dark() && r.a.where_now() == "Menu");
    r.a.back(true);
    // A tone, a message and a call for as long as they are there, and with the tones off as well.
    r.settle();
    r.a.set(Setting::Sound, false);
    r.a.play(Sound::Lost);
    assert!((9..12).contains(&r.ride(40, 5.0).len()));
    r.a.tell(Icon::Lap, "Lap 1", String::new(), Sound::Note, r.now);
    let light = r.ride(60, 5.0);
    assert!(light[0] == 0 && light.len() < 25, "{light:?}");
    // Whatever happens, the ride goes on.
    assert!((r.a.metres() as f64 - r.metres).abs() < 20.0, "{} of {}", r.a.metres(), r.metres);
    // Without the switch it is always light.
    r.a.set(Setting::Saver, false);
    assert_eq!(r.ride(300, 5.0).len(), 300);
}

#[test]
fn a_turn_and_a_climb_light_up_in_time() {
    for mps in [4.0, 8.0, 14.0] {
        let mut r = Road::new(Some(turning()));
        r.settle();
        r.metres = 1000.0;
        r.ride(1, mps);
        r.settle();
        let from = r.metres;
        let light: Vec<f64> = r.ride(2200, mps).iter().map(|s| from + (s + 1) as f64 * mps as f64 - 2000.0).filter(|m| *m < 600.0).collect();
        let (first, last) = (light[0], light.iter().copied().take_while(|m| *m < 300.0).last().unwrap());
        assert!(-first / mps as f64 >= 14.0 && -first < 260.0, "at {mps} m/s from {first} m on");
        assert!(last >= mps as f64 * 4.0 && last < mps as f64 * 20.0 + 60.0, "at {mps} m/s until {last} m after it");
    }
    let hills = crate::climbs::tests::hills(&[(1500.0, 0.0), (2000.0, 7.0), (900.0, -5.0)]);
    let mut a = App::new(vec![], Some(hills.clone()));
    a.set(Setting::Saver, true);
    let mut light = vec![];
    for s in 0..900u32 {
        let i = hills.dist.partition_point(|d| *d < s as f32 * 4.0).min(hills.pts.len() - 1);
        a.on_fix(Fix { pos: Some(hills.pts[i]), speed_mps: 4.0, ..Fix::default() }, s * 1000);
        (1..=10).for_each(|i| a.tick(s * 1000 + i * 100));
        if !a.dark() {
            light.push(s * 4);
        }
    }
    let climb: Vec<_> = light.iter().filter(|m| (1200..3300).contains(*m)).collect();
    assert!((1300..1500).contains(climb[0]) && climb.len() < 30, "the foot of it, and then no more: {climb:?}");
}

#[test]
fn rain_on_the_locked_glass_leaves_it_dark() {
    (0..crate::lang::LANGUAGES.len() as u8).for_each(rain_in);
}
fn rain_in(language: u8) {
    let mut r = Road::new(None);
    r.a.speaks(language);
    r.a.on_button(Button::Right, Press::Held, r.now);
    r.a.on_button(Button::Right, Press::Released, r.now + 900);
    assert!(r.a.glass_locked());
    let mut light = 0;
    for _ in 0..120 {
        r.a.on_touch(&[(120, 100)], r.now);
        r.a.on_touch(&[], r.now + 40);
        light += r.ride(1, 5.0).len();
    }
    assert!(light < 40 && r.a.dark(), "{light} s of 120");
    // Held again, the button unlocks it, and it is light.
    r.a.on_button(Button::Right, Press::Held, r.now);
    assert!(!r.a.dark() && !r.a.glass_locked());
}

#[test]
fn it_is_offered_once_and_ends_with_the_charge() {
    let mut r = Road::new(None);
    r.a.set(Setting::Saver, false);
    r.a.on_battery(21, false);
    r.ride(5, 5.0);
    assert!(r.a.alert.is_none());
    r.a.on_battery(20, false);
    r.ride(6, 5.0);
    assert!(r.a.alert.as_ref().is_some_and(|a| a.title == "20% left" && a.ask == Some(Ask::Saver)));
    r.a.check().unwrap();
    r.ride(60, 5.0);
    r.a.on_battery(19, false);
    r.ride(5, 5.0);
    assert!(r.a.alert.is_none() && !r.a.settings.on(Setting::Saver), "asked once, and no answer is no");
    // Charged a little and low again: that is another time.
    r.a.on_battery(19, true);
    r.ride(1, 5.0);
    r.a.on_battery(18, false);
    r.a.tell(Icon::Lap, "Lap 1", String::new(), Sound::Note, r.now);
    r.ride(1, 5.0);
    r.a.on_button(Button::Right, Press::Click, r.now);
    r.ride(4, 5.0);
    assert!(r.a.alert.is_none(), "not at once");
    r.ride(3, 5.0);
    r.a.on_button(Button::Right, Press::Click, r.now);
    assert!(r.a.settings.on(Setting::Saver));
    r.settle();
    r.a.save_settings();
    let saved = r.a.config();
    // It is kept over a restart, and says so.
    let mut b = App::new(vec![], None);
    b.restore(saved);
    (1..100).for_each(|i| b.tick(i * 100));
    assert!(b.settings.on(Setting::Saver) && b.saver.welcomed);
    b.on_battery(60, true);
    b.on_battery(79, true);
    assert!(b.settings.on(Setting::Saver));
    b.on_battery(80, true);
    assert!(!b.settings.on(Setting::Saver));
    // Switched on with a full battery it stays on.
    b.set(Setting::Saver, true);
    b.on_battery(95, true);
    b.on_battery(94, false);
    assert!(b.settings.on(Setting::Saver));
}

#[test]
fn wifi_goes_off_and_stays_off() {
    let asked = |a: &mut App| core::iter::from_fn(|| a.next_request()).collect::<Vec<_>>();
    let mut a = App::new(vec![], None);
    a.known = Some(("Home".into(), crate::net::Secret("secret-secret".into())));
    a.wifi_on();
    a.on_net(NetEvent::Online { name: "Home".into() }, 0);
    a.set(Setting::Saver, true);
    (0..150).for_each(|i| a.tick(i * 100));
    assert!(a.wifi == Wifi::Off && asked(&mut a).contains(&Request::WifiOff));
    let c = a.config();
    assert!(c.wifi, "what the rider wants is kept");
    for saver in [true, false] {
        let mut c = c.clone();
        let mut s = crate::dev::Settings::default();
        s.set(Setting::Saver, saver);
        c.settings = s.kept();
        let mut b = App::new(vec![], None);
        b.restore(c);
        assert_eq!((b.wifi == Wifi::Off, b.config().wifi), (saver, true));
    }
}
