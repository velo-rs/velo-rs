//! The time of day before there is a satellite. The co-processor's clock goes on while the unit is off, but nobody has
//! ever set it: how far it is out is learned from the GPS, and kept.
use crate::net::Request;
use crate::nmea::Fix;
use crate::ui::App;
use crate::units::passed;

/// The receiver wants to be told the time only if it is right to about three seconds. A clock like this one loses or
/// gains up to two a day.
const GOOD_FOR_S: u32 = 36 * 3600;
/// So the difference is looked at again this often. Not more often than that: the flash wears out.
const RENEW_S: u32 = 12 * 3600;
const APART_MS: u32 = 600_000;

/// How many seconds have to be added to the co-processor's clock, and when that was found out.
pub type Known = (i64, u32);

#[derive(Default)]
pub(crate) struct Clock {
    /// What it says. It speaks several times a second.
    here: Option<u32>,
    pub known: Option<Known>,
    /// The receiver has the time.
    told: bool,
    saved_at: Option<u32>,
}

impl<'a> App<'a> {
    /// The co-processor's clock, in Unix time.
    pub fn on_clock(&mut self, t: u32) {
        let minute = |t: Option<u32>| t.map(|t| t / 60);
        self.dirty |= self.fix.time_s.is_none() && minute(self.clock.here) != minute(Some(t));
        self.clock.here = Some(t);
    }
    /// Prefer the receiver as soon as it has both the day and the time.
    pub(crate) fn utc(&self) -> Option<u32> {
        self.fix.unix().or_else(|| self.by_clock())
    }
    /// How many seconds the time of day is ahead of UTC.
    pub(crate) fn ahead(&self) -> i32 {
        self.utc().map_or(0, |t| self.zone.ahead(t))
    }
    /// The time of day where the rider is, in seconds.
    pub(crate) fn local_time(&self) -> Option<u32> {
        self.local_time_in(0)
    }
    /// The clocks may change between now and the end of the ride.
    pub(crate) fn local_time_in(&self, seconds: u32) -> Option<u32> {
        let now = self.utc();
        let time = self.fix.time_s.or_else(|| now.map(|t| t % 86_400))?;
        let ahead = now.map_or(0, |t| self.zone.ahead(t.saturating_add(seconds)));
        Some(((time + seconds % 86_400) as i32 + ahead).rem_euclid(86_400) as u32)
    }
    /// Unix time by the co-processor's clock.
    pub(crate) fn by_clock(&self) -> Option<u32> {
        u32::try_from(self.clock.here? as i64 + self.clock.known?.0).ok()
    }
    /// With every report of the receiver.
    pub(crate) fn compare_clocks(&mut self, f: &Fix, now: u32) {
        if f.pos.is_none() {
            // It knows nothing yet. With the time it finds the satellites sooner.
            if let (None, false, Some(t)) = (f.time_s, self.clock.told, self.by_clock()) {
                self.clock.told = true;
                if self.clock.known.is_some_and(|k| t.wrapping_sub(k.1) < GOOD_FOR_S) {
                    self.send(Request::TellTime(t));
                }
            }
            return;
        }
        self.clock.told = true;
        let (Some(t), Some(here)) = (f.unix(), self.clock.here) else { return };
        let off = t as i64 - here as i64;
        let good = self.clock.known.is_some_and(|k| (k.0 - off).abs() <= 2 && t.wrapping_sub(k.1) < RENEW_S);
        if !good && self.clock.saved_at.is_none_or(|a| passed(now, a) > APART_MS) {
            (self.clock.known, self.clock.saved_at) = (Some((off, t)), Some(now));
            self.save_settings();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geo::Pt;
    use alloc::vec;

    fn fix(pos: bool, t: Option<u32>) -> Fix {
        Fix { pos: pos.then(|| Pt::from_lat_lon(45.0, 6.0)), time_s: t.map(|t| t % 86_400), day: t.map(|t| t / 86_400), ..Fix::default() }
    }
    fn told(a: &mut App) -> (Option<u32>, u32) {
        let (mut t, mut saved) = (None, 0);
        while let Some(r) = a.next_request() {
            match r {
                Request::TellTime(x) => t = Some(x),
                Request::Save(_) => saved += 1,
                _ => {}
            }
        }
        (t, saved)
    }

    #[test]
    fn arrival_uses_the_offset_at_the_end_of_the_ride() {
        use crate::figures::Figure;
        use crate::route::Route;
        use crate::sun::days;
        use crate::zones::Choice;
        let points = vec![Pt::from_lat_lon(45.0, 6.0), Pt::from_lat_lon(45.01, 6.0)];
        let mut a = App::new(vec![], Some(Route::new("Hill".into(), points, vec![], vec![])));
        let left = a.seconds_to_go().unwrap() as u32;
        assert!((60..3600).contains(&left));
        assert_eq!(a.known(Figure::Arrival).unwrap().1, "TIME TO GO");
        for (city, day, utc, before, after) in [
            ("Paris", days(2027, 3, 28), 3600, "1:59", "3:00"),
            ("Paris", days(2027, 10, 31), 3600, "2:59", "2:00"),
            ("Kolkata", days(2027, 3, 27), 66_600, "23:59", "0:00"),
        ] {
            a.zone = Choice::named(true, city);
            let at = day * 86_400 + utc;
            a.fix = fix(true, Some(at - left));
            assert_eq!(a.arrival().as_deref(), Some(after));
            assert_eq!(a.known(Figure::Arrival).unwrap().0.0, after);
            a.fix = fix(true, Some(at - 1));
            assert_eq!(a.known(Figure::Clock).unwrap().0.0, before);
            a.fix = fix(true, Some(at));
            assert_eq!(a.known(Figure::Clock).unwrap().0.0, after);
        }
    }

    #[test]
    fn it_learns_the_difference_and_knows_the_time_next_time() {
        const T: u32 = 1_798_000_000;
        let mut a = App::new(vec![], None);
        // The clock is 79 minutes behind.
        a.on_clock(T - 4740);
        a.on_fix(fix(false, None), 0);
        assert_eq!((a.local_time(), told(&mut a)), (None, (None, 0)), "nobody knows yet how wrong it is");
        a.on_fix(fix(true, Some(T)), 1000);
        assert_eq!((a.clock.known, told(&mut a).1), (Some((4740, T)), 1));
        // It is written down once, not every second; and again half a day later.
        for s in 1..3000 {
            a.on_clock(T - 4740 + s);
            a.on_fix(fix(true, Some(T + s + s % 2)), 1000 + s * 1000);
        }
        assert_eq!(told(&mut a), (None, 0));
        a.on_clock(T - 4740 + 50_000);
        a.on_fix(fix(true, Some(T + 50_000)), 50_000_000);
        assert_eq!(told(&mut a).1, 1);
        let c = a.config();
        // The next morning: the time is there at once, and the receiver is told, once.
        let mut b = App::new(vec![], None);
        b.restore(c.clone());
        b.on_clock(T - 4740 + 90_000);
        assert_eq!(b.local_time(), Some((T + 90_000) % 86_400));
        told(&mut b);
        b.on_fix(fix(false, None), 0);
        assert_eq!(told(&mut b).0, Some(T + 90_000));
        b.on_fix(fix(false, None), 1000);
        assert_eq!(told(&mut b).0, None);
        // The receiver is believed as soon as it says something.
        b.on_fix(fix(false, Some(T + 90_007)), 2000);
        assert_eq!(b.local_time(), Some((T + 90_007) % 86_400));
        // After a week the clock is still good enough to look at, but not for the receiver.
        let mut b = App::new(vec![], None);
        b.restore(c);
        b.on_clock(T + 700_000);
        b.on_fix(fix(false, None), 0);
        assert!(told(&mut b).0.is_none() && b.local_time().is_some());
    }

    #[test]
    fn a_clock_gone_mad_does_not_wear_out_the_flash() {
        let mut a = App::new(vec![], None);
        for s in 0..3600u32 {
            a.on_clock(s.wrapping_mul(2_654_435_761));
            a.on_fix(fix(true, Some(1_798_000_000 + s)), s * 1000);
        }
        assert!(told(&mut a).1 <= 7);
    }
}
