//! Positions. Inside the library every position is a Web Mercator "world" point: `i32`, with the whole
//! world 2^30 units wide. One unit is about 2.6 cm on the ground at 45 degrees, so integers are exact
//! enough for everything and no `f64` is needed while drawing.
use libm::{atan, atan2f, cosf, exp, expf, log, sqrtf, tan};

pub const WORLD_BITS: u32 = 30;
pub const WORLD: i32 = 1 << WORLD_BITS;
const EQUATOR_M: f64 = 40_075_016.686;
const PI: f64 = core::f64::consts::PI;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Pt {
    pub x: i32,
    pub y: i32,
}

impl Pt {
    pub fn new(x: i32, y: i32) -> Self {
        Self { x, y }
    }
    pub fn from_lat_lon(lat: f64, lon: f64) -> Self {
        let lat = lat.clamp(-85.0, 85.0) * PI / 180.0;
        let x = (lon + 180.0) / 360.0;
        let y = 0.5 - log(tan(PI / 4.0 + lat / 2.0)) / (2.0 * PI);
        let w = WORLD as f64;
        Self { x: (x * w).clamp(0.0, w - 1.0) as i32, y: (y * w).clamp(0.0, w - 1.0) as i32 }
    }
    pub fn to_lat_lon(self) -> (f64, f64) {
        let w = WORLD as f64;
        let lon = self.x as f64 / w * 360.0 - 180.0;
        let lat = (2.0 * atan(exp((0.5 - self.y as f64 / w) * 2.0 * PI)) - PI / 2.0) * 180.0 / PI;
        (lat, lon)
    }
    /// Points from files are checked with this: everywhere else, differences are taken for granted to fit.
    pub fn in_world(self) -> bool {
        (0..WORLD).contains(&self.x) && (0..WORLD).contains(&self.y)
    }
    /// The next point of a line in a file.
    pub fn step(self, dx: i32, dy: i32) -> Option<Pt> {
        Some(Pt::new(self.x.checked_add(dx)?, self.y.checked_add(dy)?)).filter(|p| p.in_world())
    }
    /// Metres on the ground per world unit at this latitude. With this projection that is 1 / cosh of the way to the equator, so it
    /// needs no `f64`, which the chip only knows from software: it is asked for with every point of a ride.
    pub fn metres_per_unit(self) -> f32 {
        const UNIT: f32 = (2.0 * EQUATOR_M / WORLD as f64) as f32;
        const TURN: f32 = (2.0 * PI / WORLD as f64) as f32;
        let e = expf((WORLD / 2).wrapping_sub(self.y) as f32 * TURN);
        UNIT * e / (e * e + 1.0)
    }
    /// Offset from `self` to `o` in world units, as floats. Exact for any distance that matters here.
    pub fn delta(self, o: Pt) -> (f32, f32) {
        ((o.x - self.x) as f32, (o.y - self.y) as f32)
    }
    pub fn units_to(self, o: Pt) -> f32 {
        let (dx, dy) = self.delta(o);
        sqrtf(dx * dx + dy * dy)
    }
    pub fn lerp(self, o: Pt, t: f32) -> Pt {
        let (dx, dy) = self.delta(o);
        Pt::new(self.x + (dx * t) as i32, self.y + (dy * t) as i32)
    }
}

/// Compass bearing in degrees (0 north, 90 east) of a world-unit vector. World y grows southwards.
pub fn bearing_of(dx: f32, dy: f32) -> f32 {
    norm360(atan2f(dx, -dy).to_degrees())
}
pub fn bearing(a: Pt, b: Pt) -> f32 {
    let (dx, dy) = a.delta(b);
    bearing_of(dx, dy)
}
pub fn norm360(d: f32) -> f32 {
    let r = libm::fmodf(d, 360.0);
    if r < 0.0 { r + 360.0 } else { r }
}
/// Signed turn from `a` to `b`, in -180..180. Positive is to the right.
pub fn turn(a: f32, b: f32) -> f32 {
    let d = norm360(b - a);
    if d > 180.0 { d - 360.0 } else { d }
}

/// The closest point on segment `a`..`b` to `p`: how far along (0..1) and the distance in world units.
pub fn closest_on_segment(p: Pt, a: Pt, b: Pt) -> (f32, f32) {
    let (abx, aby) = a.delta(b);
    let (apx, apy) = a.delta(p);
    let len2 = abx * abx + aby * aby;
    let t = if len2 > 0.0 { ((apx * abx + apy * aby) / len2).clamp(0.0, 1.0) } else { 0.0 };
    let (ex, ey) = (apx - abx * t, apy - aby * t);
    (t, sqrtf(ex * ex + ey * ey))
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Rect {
    pub x0: i32,
    pub y0: i32,
    pub x1: i32,
    pub y1: i32,
}

impl Rect {
    pub const EMPTY: Rect = Rect { x0: i32::MAX, y0: i32::MAX, x1: i32::MIN, y1: i32::MIN };
    pub fn add(&mut self, p: Pt) {
        self.x0 = self.x0.min(p.x);
        self.y0 = self.y0.min(p.y);
        self.x1 = self.x1.max(p.x);
        self.y1 = self.y1.max(p.y);
    }
    pub fn intersects(&self, o: &Rect) -> bool {
        self.x0 <= o.x1 && o.x0 <= self.x1 && self.y0 <= o.y1 && o.y0 <= self.y1
    }
    pub fn contains(&self, p: Pt) -> bool {
        p.x >= self.x0 && p.x <= self.x1 && p.y >= self.y0 && p.y <= self.y1
    }
}

/// `cos` for heading-up rotation, re-exported so callers need no maths crate of their own.
pub fn sin_cos_deg(d: f32) -> (f32, f32) {
    let r = d.to_radians();
    (libm::sinf(r), cosf(r))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lat_lon_round_trip() {
        for (lat, lon) in [(0.0, 0.0), (45.0, 6.0), (-33.9, 151.2), (60.1, -149.4)] {
            let (a, b) = Pt::from_lat_lon(lat, lon).to_lat_lon();
            assert!((a - lat).abs() < 1e-6 && (b - lon).abs() < 1e-6, "{lat},{lon} -> {a},{b}");
        }
    }

    #[test]
    fn a_known_distance() {
        // One minute of latitude is 1852 m within half a percent.
        let (a, b) = (Pt::from_lat_lon(45.0, 6.0), Pt::from_lat_lon(45.0 + 1.0 / 60.0, 6.0));
        let m = a.units_to(b) * a.metres_per_unit();
        assert!((m - 1852.0).abs() < 10.0, "{m}");
    }

    #[test]
    fn the_scale_of_a_place_needs_no_f64() {
        for i in -170..=170 {
            let lat = i as f64 / 2.0;
            let right = EQUATOR_M * libm::cos(lat * PI / 180.0) / WORLD as f64;
            let got = Pt::from_lat_lon(lat, 6.0).metres_per_unit() as f64;
            assert!((got / right - 1.0).abs() < 1e-6, "{lat}: {got} instead of {right}");
        }
    }

    #[test]
    fn bearings_and_turns() {
        let o = Pt::from_lat_lon(45.0, 6.0);
        assert!(bearing(o, Pt::from_lat_lon(45.1, 6.0)).abs() < 0.1);
        assert!((bearing(o, Pt::from_lat_lon(45.0, 6.1)) - 90.0).abs() < 0.1);
        assert_eq!(turn(350.0, 10.0), 20.0);
        assert_eq!(turn(10.0, 350.0), -20.0);
    }

    #[test]
    fn closest_point_is_clamped_to_the_ends() {
        let (a, b) = (Pt::new(0, 0), Pt::new(100, 0));
        assert_eq!(closest_on_segment(Pt::new(50, 10), a, b), (0.5, 10.0));
        assert_eq!(closest_on_segment(Pt::new(-30, 40), a, b), (0.0, 50.0));
        assert_eq!(closest_on_segment(Pt::new(3, 4), a, a), (0.0, 5.0));
    }
}
