//! A made-up ride. In the demo and in the preview of a route it takes the place of the GPS, so that navigation can be
//! watched at a desk. The demo never shows where the unit really is.
use crate::geo::{bearing, sin_cos_deg, Pt};
use crate::nmea::Fix;
use crate::route::Route;

#[derive(Default)]
pub struct FakeGps {
    /// Metres ridden, and seconds since the start.
    pub along: f32,
    seconds: u32,
    /// Off on a wrong road: where it was last, and the way it goes.
    astray: Option<(Pt, f32)>,
    /// The height it was at last, which a wrong turn keeps.
    height: Option<f32>,
}

/// The demo ride: a climb every cyclist knows, from Bourg d'Oisans up its 21 bends. On the storage chip it is a
/// map like any other; none of it is in the firmware. The name says that it is the demo, because a rider may well
/// have a route of their own up there, and that one must not be taken for it.
pub const DEMO_MAP: &str = "Alpe d'Huez (demo)";
/// The village at the top, for riding in circles when that map is not there.
pub fn demo_place() -> Pt {
    Pt::from_lat_lon(45.0958, 6.0703)
}

impl FakeGps {
    /// Leaves the route, to see what the navigation makes of it.
    pub fn go_astray(&mut self, at: Pt, course: f32) {
        self.astray = Some((at, course));
    }
    pub fn come_back(&mut self) {
        self.astray = None;
    }
    /// The next second of the ride: along the route, or round in a circle where there is none. The flag says
    /// that the route was finished and begins again.
    pub fn next(&mut self, route: Option<&Route>, middle: Pt) -> (Fix, bool) {
        let t = self.seconds;
        self.seconds += 1;
        let (slow, _) = sin_cos_deg(t as f32 * 5.0);
        // Two minutes of riding with eight seconds at a traffic light in between.
        let speed = if t % 120 >= 100 && t % 120 < 108 { 0.0 } else { 6.0 + 2.0 * slow };
        self.along += speed;
        let mut again = false;
        let k = middle.metres_per_unit();
        let astray = self.astray.as_mut().map(|(p, c)| {
            let (s, k2) = sin_cos_deg(*c);
            *p = Pt::new(p.x + (s * speed / k) as i32, p.y - (k2 * speed / k) as i32);
            (*p, *c, self.height.unwrap_or(500.0))
        });
        if astray.is_some() {
            self.along -= speed;
        }
        let (at, course, alt) = match route.filter(|r| r.pts.len() > 1 && r.length() > 50.0) {
            _ if astray.is_some() => astray.unwrap_or_default(),
            Some(r) => {
                if self.along > r.length() {
                    self.along = 0.0;
                    again = true;
                }
                let i = r.dist.partition_point(|&d| d <= self.along).clamp(1, r.pts.len() - 1);
                let part = (self.along - r.dist[i - 1]) / (r.dist[i] - r.dist[i - 1]).max(0.01);
                let (a, b) = (r.pts[i - 1], r.pts[i]);
                (a.lerp(b, part.clamp(0.0, 1.0)), bearing(a, b), r.ele.get(i).map_or(500.0, |e| *e as f32 / 10.0))
            }
            None => {
                const RADIUS: f32 = 400.0;
                let angle = self.along / RADIUS * 57.296;
                let (s, c) = sin_cos_deg(angle);
                (Pt::new(middle.x + (s * RADIUS / k) as i32, middle.y - (c * RADIUS / k) as i32), crate::geo::norm360(angle + 90.0), 500.0)
            }
        };
        self.height = Some(alt);
        // Real receivers wander by a few metres.
        let (e, _) = sin_cos_deg(t as f32 * 47.0);
        let (n, _) = sin_cos_deg(t as f32 * 31.0 + 40.0);
        let pos = Pt::new(at.x + (e * 2.5 / k) as i32, at.y + (n * 2.5 / k) as i32);
        let fix = Fix {
            pos: Some(pos),
            speed_mps: speed,
            course: (speed > 0.0).then_some(course),
            sats: 9 + (t / 20 % 5) as u8,
            hdop: 0.9,
            alt_m: Some(alt),
            time_s: Some((36_000 + t) % 86_400),
            // A summer's day.
            day: Some(crate::sun::days(2026, 7, 14)),
        };
        (fix, again)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nav::{Navigator, State};
    use alloc::vec;

    #[test]
    fn rides_the_route_without_leaving_it_and_starts_again() {
        let pts = (0..300).map(|i| Pt::from_lat_lon(47.0 + i as f64 * 1e-4, 11.0 + (i / 100) as f64 * 1e-3)).collect();
        let r = Route::new("t".into(), pts, vec![], vec![]);
        let (mut g, mut n) = (FakeGps::default(), Navigator::new(r.clone()));
        let (mut stopped, mut rounds) = (0, 0);
        for t in 0..1200 {
            let (f, again) = g.next(Some(&r), r.pts[0]);
            if again {
                rounds += 1;
                n = Navigator::new(r.clone());
            }
            stopped += (f.speed_mps == 0.0) as u32;
            let s = n.update(f.pos.unwrap(), f.course, f.speed_mps);
            assert!(t < 3 || s.state != State::Off, "second {t}");
        }
        assert!(stopped > 40 && rounds >= 1);
    }

    #[test]
    fn a_wrong_turn_does_not_change_the_height() {
        let pts = (0..100).map(|i| Pt::from_lat_lon(47.0 + i as f64 * 1e-4, 11.0)).collect();
        let r = Route::new("t".into(), pts, vec![7210; 100], vec![]);
        let mut g = FakeGps::default();
        let mut ride = crate::ride::Ride::default();
        for t in 0..90 {
            match t {
                30 => g.go_astray(r.pts[20], 90.0),
                60 => g.come_back(),
                _ => {}
            }
            let f = g.next(Some(&r), r.pts[0]).0;
            assert_eq!(f.alt_m, Some(721.0), "second {t}");
            ride.on_fix(&f, t * 1000, crate::ride::MOVING_MPS);
        }
        assert!(ride.climbed == 0.0 && ride.metres > 400.0);
    }

    #[test]
    fn without_a_route_it_stays_near_the_middle() {
        let m = Pt::from_lat_lon(47.0, 11.0);
        let mut g = FakeGps::default();
        for _ in 0..600 {
            let p = g.next(None, m).0.pos.unwrap();
            let d = p.units_to(m) * m.metres_per_unit();
            assert!((390.0..410.0).contains(&d), "{d}");
        }
    }
}
