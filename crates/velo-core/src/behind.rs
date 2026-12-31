//! Cars from behind, as a radar on the seat post sees them, and the lane at the edge of the screen where they come nearer.
//!
//! The messages are those of the public ANT+ profile for bicycle radars: two pages of four cars each. A radar can only
//! add to looking back; so when it falls silent that is said, and nothing here ever claims that the road is free.
use crate::lang::num;
use crate::ui::STATUS_H;
use crate::icons::Icon;
use crate::raster::{mix, Canvas, P};
use crate::sensors::RADAR;
use crate::sound::Sound;
use crate::theme::Theme;
use crate::ui::App;
use crate::units::passed;
use alloc::{string::String, vec::Vec};

/// A page that is older says nothing any more.
const STALE_MS: u32 = 2_000;
/// After the last car for so long, the next one is a new one.
const QUIET_MS: u32 = 4_000;
/// A radar that is silent for so long is gone.
const GONE_MS: u32 = 5_000;
/// How far the lane reaches back.
pub(crate) const FAR_M: f32 = 150.0;
pub(crate) const LANE_W: i32 = 17;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Car {
    pub metres: f32,
    /// How much faster than the rider.
    pub mps: f32,
    pub fast: bool,
}

/// What one radar has said.
#[derive(Clone, Debug, Default)]
pub(crate) struct Behind {
    halves: [([Option<Car>; 4], Option<u32>); 2],
    heard: Option<u32>,
}

impl Behind {
    pub fn take(&mut self, d: [u8; 8], now: u32) {
        self.heard = Some(now);
        match d[0] & 0x7f {
            p @ (0x30 | 0x31) => {
                let far = u32::from_le_bytes([d[3], d[4], d[5], 0]);
                let speed = u16::from_le_bytes([d[6], d[7]]);
                let cars = core::array::from_fn(|i| {
                    let threat = d[1] >> (2 * i) & 3;
                    // 3 has no meaning yet. A car it is, whatever else it means.
                    (threat != 0).then(|| Car { metres: (far >> (6 * i) & 63) as f32 * 3.125, mps: (speed >> (4 * i) & 15) as f32 * 3.04, fast: threat != 1 })
                });
                self.halves[(p - 0x30) as usize] = (cars, Some(now));
            }
            // It goes to sleep, or says that what it saw is no longer true.
            1 if d[1] & 1 != 0 || d[7] & 1 == 0 => self.halves = Default::default(),
            _ => {}
        }
    }
    pub fn silent(&self) -> bool {
        self.heard.is_none()
    }
    /// The nearest first; nothing at all from a radar that does not speak.
    pub fn cars(&self, now: u32) -> Option<Vec<Car>> {
        self.heard.filter(|t| passed(now, *t) < GONE_MS)?;
        let fresh = self.halves.iter().filter(|h| h.1.is_some_and(|t| passed(now, t) < STALE_MS));
        let mut v: Vec<Car> = fresh.flat_map(|h| h.0).flatten().collect();
        v.sort_by(|a, b| a.metres.total_cmp(&b.metres));
        Some(v)
    }
    pub fn words(&self, now: u32) -> Option<String> {
        let c = self.cars(now)?;
        Some(match c.first() {
            None => "no car".into(),
            Some(n) if c.len() == 1 => say!("1 car, {} m", num(n.metres, 0)),
            Some(n) => say!("{} cars, {} m", c.len(), num(n.metres, 0)),
        })
    }
}

/// What was last seen, for the screen and the warnings.
#[derive(Default)]
pub(crate) struct Watch {
    pub cars: Option<Vec<Car>>,
    /// When there was last one, and whether it was a fast one.
    last: Option<(u32, bool)>,
}

impl App<'_> {
    /// Several times a second.
    pub(crate) fn step_behind(&mut self, now: u32) {
        let seen = if self.in_demo() { None } else { self.sensors.cars(now) };
        if let Some(c) = &seen {
            let known = self.behind.last.filter(|l| passed(now, l.0) < QUIET_MS);
            let fast = c.iter().any(|c| c.fast);
            if c.is_empty() {
                self.behind.last = known;
            } else {
                self.behind.last = Some((now, fast || known.is_some_and(|k| k.1)));
                match known {
                    None => self.play(if fast { Sound::CarFast } else { Sound::Car }),
                    Some((_, false)) if fast => self.play(Sound::CarFast),
                    _ => {}
                }
            }
        }
        if seen == self.behind.cars {
            return;
        }
        match (&self.behind.cars, &seen) {
            (None, Some(_)) => self.say("The radar watches behind you", now),
            // Not when the rider has taken it away themselves, or looks for new sensors.
            (Some(_), None) if self.sensors.have(RADAR) && !self.sensors.searching() && !self.in_demo() => {
                self.tell(Icon::Warning, "Radar lost", "Vehicle alerts unavailable".into(), Sound::Note, now);
            }
            _ => {}
        }
        self.behind.cars = seen;
        self.dirty = true;
    }

    /// The lane at the right edge, with the cars that come nearer, upwards. The rider is at its top. Its side is green
    /// while the radar sees nothing.
    pub(crate) fn draw_behind(&self, c: &mut Canvas, th: &Theme) {
        let Some(cars) = &self.behind.cars else { return };
        let (green, amber, red) = (th.positive, th.primary_ink(), th.card_accent);
        let (top, h) = (STATUS_H, 320 - STATUS_H);
        let ink = if cars.is_empty() { green } else if cars.iter().any(|c| c.fast) { red } else { amber };
        let x = 240 - LANE_W + 2;
        c.rect(x, top, LANE_W - 2, h, mix(th.bar, ink, 5));
        c.rect(x - 2, top, 2, h, ink);
        let mid = x as f32 + 7.5;
        // The rider: an arrow head, as on the map.
        let y = top as f32 + 9.0;
        c.shape(&[P::new(mid, y - 6.0), P::new(mid + 5.0, y + 5.0), P::new(mid, y + 2.0), P::new(mid - 5.0, y + 5.0)], th.bar_text);
        for car in cars.iter().rev() {
            let y = top as f32 + 24.0 + (h as f32 - 34.0) * (car.metres / FAR_M).min(1.0);
            // The fast approach is a diamond, distinguishable without colour.
            if car.fast {
                let diamond = |r: f32| [P::new(mid, y - r), P::new(mid + r, y), P::new(mid, y + r), P::new(mid - r, y)];
                c.shape(&diamond(7.5), th.bar_text);
                c.shape(&diamond(5.5), red);
            } else {
                c.disc(mid, y, 6.5, th.bar_text);
                c.disc(mid, y, 5.0, if th.night { amber } else { th.turn });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A page with these cars: threat, range and speed as numbers of the profile.
    pub(crate) fn page(p: u8, cars: &[(u8, u32, u16)]) -> [u8; 8] {
        let (mut t, mut far, mut v) = (0u8, 0u32, 0u16);
        for (i, c) in cars.iter().enumerate() {
            (t, far, v) = (t | c.0 << (2 * i), far | c.1 << (6 * i), v | c.2 << (4 * i));
        }
        let (f, v) = (far.to_le_bytes(), v.to_le_bytes());
        [p, t, 0, f[0], f[1], f[2], v[0], v[1]]
    }

    #[test]
    fn cars_are_read_and_forgotten_in_time() {
        let mut b = Behind::default();
        assert!(b.silent() && b.cars(0).is_none());
        b.take([0x50; 8], 100);
        assert_eq!(b.cars(200), Some(alloc::vec![]), "it speaks, but has seen nothing");
        b.take(page(0x30, &[(1, 20, 4), (2, 10, 9), (0, 5, 5), (3, 63, 15)]), 1_000);
        b.take(page(0xB1, &[(1, 1, 1)]), 2_000);
        let c = b.cars(2_500).unwrap();
        assert_eq!(c.iter().map(|c| (c.metres, c.fast)).collect::<Vec<_>>(), [(3.125, false), (31.25, true), (62.5, false), (196.875, true)]);
        assert!((c[1].mps - 27.36).abs() < 0.01 && b.words(2_500).unwrap() == "4 cars, 3 m");
        // The first page is old now, the second not yet.
        assert_eq!(b.cars(3_500).unwrap().len(), 1);
        assert_eq!(b.words(4_500).unwrap(), "no car");
        assert!(b.cars(7_500).is_none(), "gone");
        // It says itself that there is nothing any more.
        b.take(page(0x30, &[(1, 20, 4)]), 8_000);
        b.take([1, 0, 0, 0, 0, 0, 0, 1], 8_100);
        assert_eq!(b.cars(8_200).unwrap().len(), 1);
        b.take([1, 1, 0, 0, 0, 0, 0, 1], 8_300);
        assert_eq!(b.cars(8_400).unwrap().len(), 0);
    }

    use crate::ant::{Device, DI2, KIND, RADAR_KIND, SHIFTING};
    use crate::figures::Figure;
    use crate::net::Request;
    use crate::sensors::{Address, Sensor, SensorEvent, GEARS};

    fn add(a: &mut App, kind: u8, gives: u8) -> Address {
        let addr = Device { kind, number: 7, trans: 1 }.address();
        a.trust(Sensor { addr, kind: KIND, gives, wheel_mm: 0, name: "X".into() });
        a.on_sensor(SensorEvent::Up(addr), 1);
        addr
    }
    fn sounds(a: &mut App) -> Vec<Sound> {
        core::iter::from_fn(|| a.next_request()).filter_map(|r| if let Request::Play(s) = r { Some(s) } else { None }).collect()
    }

    #[test]
    fn a_car_is_told_of_once_and_a_silent_radar_too() {
        let mut a = App::new(alloc::vec![], None);
        let r = add(&mut a, RADAR_KIND, RADAR);
        sounds(&mut a);
        let mut t = 1_000;
        let mut go = |a: &mut App, ms: u32, cars: Option<&[(u8, u32, u16)]>| {
            for _ in 0..ms / 250 {
                t += 250;
                if let Some(c) = cars {
                    a.on_sensor(SensorEvent::Data(r, RADAR_KIND as u16, page(0x30, c).into()), t);
                }
                a.tick(t);
            }
            sounds(a)
        };
        assert_eq!(go(&mut a, 5_000, Some(&[])), []);
        assert_eq!(a.behind.cars, Some(alloc::vec![]));
        assert_eq!(go(&mut a, 5_000, Some(&[(1, 40, 3)])), [Sound::Car]);
        // A second one, and a gap of a moment: nothing new. One in a hurry: that is.
        assert_eq!(go(&mut a, 5_000, Some(&[(1, 20, 3), (1, 40, 3)])), []);
        assert_eq!(go(&mut a, 2_000, Some(&[])), []);
        assert_eq!(go(&mut a, 2_000, Some(&[(1, 20, 3)])), []);
        assert_eq!(go(&mut a, 3_000, Some(&[(1, 20, 3), (2, 40, 9)])), [Sound::CarFast]);
        assert_eq!(go(&mut a, 6_000, Some(&[])), []);
        assert_eq!(go(&mut a, 3_000, Some(&[(2, 40, 9)])), [Sound::CarFast]);
        // Silent: the cars go after two seconds, and after some more it is said that it is lost.
        go(&mut a, 3_000, None);
        assert_eq!(a.behind.cars, Some(alloc::vec![]));
        assert_eq!(go(&mut a, 4_000, None), [Sound::Note]);
        assert!(a.behind.cars.is_none() && a.alert.as_ref().is_some_and(|x| x.title == "Radar lost"));
        assert_eq!(go(&mut a, 60_000, None), [], "once");
        assert_eq!(go(&mut a, 2_000, Some(&[(1, 40, 3)])), [Sound::Car]);
        // Taken off the list by the rider: not a word.
        a.sensors.forget(r);
        assert_eq!(go(&mut a, 8_000, None), []);
    }

    #[test]
    fn gears_get_their_place() {
        let mut a = App::new(alloc::vec![], None);
        let s = add(&mut a, SHIFTING, GEARS);
        let gear = |a: &mut App, k: u8, x: Address, d: [u8; 8]| {
            a.on_sensor(SensorEvent::Data(x, k as u16, d.into()), 2_000);
            a.tick(2_100);
            a.gear.map(|g| g.words())
        };
        assert_eq!(gear(&mut a, SHIFTING, s, [1, 0, 0xff, 1 << 5 | 6, 2 << 5 | 12, 0, 0, 0]).as_deref(), Some("2-7"));
        assert!(a.setup.profile().pages.iter().any(|p| p.has(Figure::Gear)), "it appears by itself");
        assert_eq!(gear(&mut a, SHIFTING, s, [1, 0, 0xff, 7 << 5 | 6, 1 << 5 | 12, 0, 0, 0]).as_deref(), Some("7"));
        assert_eq!(gear(&mut a, SHIFTING, s, [1, 0, 0xff, 0xff, 0xff, 0, 0, 0]), None);
        // Its battery: said once.
        for _ in 0..3 {
            gear(&mut a, SHIFTING, s, [0x52, 0xff, 0, 0, 0, 0, 0, 4 << 4]);
        }
        assert_eq!(sounds(&mut a), [Sound::Note]);
        a.sensors.forget(s);
        let d = add(&mut a, DI2, GEARS);
        assert_eq!(gear(&mut a, DI2, d, [0, 0, 2, 11, 80, 0, 0, 0]).as_deref(), Some("2-11"));
        assert_eq!(a.sensors.battery(d), Some(80));
        assert_eq!(gear(&mut a, DI2, d, [0, 0, 0, 5, 255, 0, 0, 0]).as_deref(), Some("5"));
        assert_eq!(gear(&mut a, DI2, d, [0, 0, 0, 0, 80, 0, 0, 0]), None);
    }

    #[test]
    fn any_message_is_harmless() {
        let mut a = App::new(alloc::vec![], None);
        let all = [(RADAR_KIND, RADAR), (SHIFTING, GEARS), (DI2, GEARS)].map(|(k, g)| (k, add(&mut a, k, g)));
        let (mut x, mut t) = (99u32, 0);
        let mut px = alloc::vec![0; 240 * 320];
        for i in 0..20_000 {
            let mut d = [0u8; 8];
            for b in &mut d {
                x = x.wrapping_mul(1_103_515_245).wrapping_add(12345);
                *b = (x >> 16) as u8;
            }
            if i % 3 > 0 {
                d[0] = [0x30, 0x31, 1, 0x52, 0, 0x57][(d[0] % 6) as usize];
            }
            t += d[7] as u32;
            let (k, s) = all[(x >> 8) as usize % 3];
            a.on_sensor(SensorEvent::Data(s, k as u16, d.into()), t);
            a.tick(t);
            if i % 200 == 0 {
                a.draw(&mut Canvas::new(&mut px, 240, 320), t);
            }
        }
    }
}
