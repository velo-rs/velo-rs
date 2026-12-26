//! Where the rider probably is while the satellites are not heard: in a tunnel, under dense trees, between high walls.
//! Along the route if they were on it, else straight on for a short while; at the speed of the wheel if a sensor tells
//! it, else at the last one. The motion sensor tells riding from standing: the road shakes a bicycle that rolls. It also
//! holds the position still at a stop, where that of the satellites wanders about.
use crate::geo::{bearing, sin_cos_deg, Pt};
use crate::nmea::Fix;
use crate::route::Route;
use crate::units::passed;

/// Without a word from the receiver for so long, the estimate begins.
const SILENT_MS: u32 = 1_600;
/// So far it goes along a route or a way; with a wheel sensor, which measures the distance; and without either.
const ON_LINE: (u32, f32) = (240_000, 3_000.0);
const BY_WHEEL: (u32, f32) = (900_000, 12_000.0);
const STRAIGHT_ON: (u32, f32) = (30_000, 250.0);
/// A position less exact than this is not used while there is an estimate, unless it goes on for some seconds.
const POOR: f32 = 6.0;

/// How much the unit is shaken: the spread of the acceleration over a second, in thousandths of the earth's.
#[derive(Default)]
pub struct Shake {
    n: u32,
    sum: f32,
    squares: f32,
}
impl Shake {
    /// One reading of the three axes; 1024 is the earth's pull.
    pub fn add(&mut self, a: [i16; 3]) {
        let [x, y, z] = a.map(|v| v as f32);
        let g = libm::sqrtf(x * x + y * y + z * z) / 1.024 - 1000.0;
        (self.n, self.sum, self.squares) = (self.n + 1, self.sum + g, self.squares + g * g);
    }
    /// What the last second amounts to; `None` with too few readings.
    pub fn take(&mut self) -> Option<f32> {
        let s = core::mem::take(self);
        let mean = s.sum / s.n.max(1) as f32;
        (s.n >= 4).then(|| libm::sqrtf((s.squares / s.n as f32 - mean * mean).max(0.0)))
    }
}

/// What shaking is usual for this bicycle, on this mount: learnt while the satellites tell the speed.
#[derive(Default)]
struct Usual {
    level: f32,
    seconds: u32,
}
impl Usual {
    fn learn(&mut self, x: f32) {
        self.seconds += 1;
        self.level += (x - self.level) / self.seconds.min(60) as f32;
    }
}

struct Lost {
    since: u32,
    at: u32,
    metres: f32,
    pos: Pt,
    course: Option<f32>,
    /// Metres along the line it was lost on, and which one that is.
    along: Option<(f32, Line)>,
}
/// What tells one line from another. A loop that is counted anew ends where it was joined, so the place alone does not.
type Line = (usize, Pt, Pt);
fn which(r: &Route) -> Line {
    let at = |i: usize| r.pts.get(i).copied().unwrap_or_default();
    (r.pts.len(), at(0), at(1))
}

#[derive(Default)]
pub struct Reckon {
    /// The last good fix, and when.
    good: Option<(Fix, u32)>,
    mps: f32,
    lost: Option<Lost>,
    /// Poor positions one after another.
    poor: u32,
    still: Usual,
    rolling: Usual,
    /// The last second's shaking, and for how many seconds it has been that of a bicycle that stands.
    shake: Option<(f32, u32)>,
    calm: u32,
    /// Where it stood when it became calm.
    held: Option<Pt>,
}

impl Reckon {
    /// The position shown is an estimate.
    pub fn active(&self) -> bool {
        self.lost.is_some()
    }
    /// Metres since the last real position.
    pub fn metres(&self) -> f32 {
        self.lost.as_ref().map_or(0.0, |l| l.metres)
    }
    /// Once a second.
    pub fn on_shake(&mut self, x: f32, now: u32) {
        self.shake = Some((x, now));
        if let Some((f, _)) = self.good.filter(|g| passed(now, g.1) < 2_500 && g.0.hdop < 2.5 && self.lost.is_none()) {
            if f.speed_mps < 0.3 {
                self.still.learn(x);
            } else if f.speed_mps > 3.0 {
                self.rolling.learn(x);
            }
        }
        self.calm = if self.limit().is_some_and(|l| x < l) { self.calm + 1 } else { 0 };
        if self.calm == 0 {
            self.held = None;
        }
    }
    /// Less shaking than this means standing. Nothing is said before both are known, and clearly apart.
    fn limit(&self) -> Option<f32> {
        let (a, b) = (&self.still, &self.rolling);
        (a.seconds >= 5 && b.seconds >= 20 && b.level > a.level * 2.5).then(|| libm::sqrtf(a.level.max(1.0) * b.level))
    }
    /// Whether it stands, as far as the motion sensor can tell.
    pub fn stands(&self, now: u32) -> Option<bool> {
        self.limit()?;
        self.shake.filter(|s| passed(now, s.1) < 2_500).map(|_| self.calm >= 3)
    }

    /// Every fix goes through here: a good one as it is; one without a position, or a poor one meanwhile, as `None`.
    pub fn on_fix(&mut self, mut f: Fix, now: u32) -> Option<Fix> {
        let pos = f.pos?;
        self.poor = if f.hdop > POOR { self.poor + 1 } else { 0 };
        if self.lost.is_some() && (1..5).contains(&self.poor) {
            return None;
        }
        self.lost = None;
        if f.speed_mps < 1.4 && self.stands(now) == Some(true) {
            f.pos = Some(*self.held.get_or_insert(pos));
            f.speed_mps = 0.0;
        } else {
            self.held = None;
        }
        self.mps = if f.speed_mps < 1.0 { f.speed_mps } else { self.mps + (f.speed_mps - self.mps) * 0.5 };
        self.good = Some((f, now));
        Some(f)
    }

    /// Several times a second: a made-up fix when one is due. `line` is what the rider was on, and how far along it.
    pub fn step(&mut self, now: u32, wheel: Option<f32>, line: Option<(&Route, f32)>) -> Option<Fix> {
        let (good, heard) = self.good?;
        if self.lost.is_none() {
            // Whoever stood when it became quiet is where they were.
            if passed(now, heard) < SILENT_MS || self.mps < 1.4 {
                return None;
            }
            self.lost = Some(Lost { since: heard, at: heard, metres: 0.0, pos: good.pos?, course: good.course, along: line.map(|l| (l.1, which(l.0))) });
        }
        let stands = self.stands(now) == Some(true);
        let l = self.lost.as_mut()?;
        let dt = passed(now, l.at);
        if dt < 1000 {
            return None;
        }
        let line = line.filter(|_| l.along.is_some());
        if let (Some((r, on)), Some(a)) = (line, l.along.as_mut()) {
            // The way to the route has ended meanwhile, or a loop has been counted anew: metres along the old line mean
            // nothing on this one. Only then is it asked where the navigation is, as that follows this estimate.
            if a.1 != which(r) {
                *a = (on, which(r));
            }
        }
        let most = if wheel.is_some() && line.is_some() { BY_WHEEL } else if line.is_some() { ON_LINE } else { STRAIGHT_ON };
        if passed(now, l.since) > most.0 || l.metres > most.1 {
            // That would be guessing.
            (self.lost, self.good) = (None, None);
            return None;
        }
        l.at = now;
        let v = wheel.unwrap_or(if stands { 0.0 } else { self.mps });
        let d = v * dt as f32 / 1000.0;
        l.metres += d;
        match (line, l.along.as_mut()) {
            (Some((r, _)), Some((a, _))) => {
                *a = (*a + d).min(r.length());
                let (p, c) = point_at(r, *a)?;
                (l.pos, l.course) = (p, Some(c));
            }
            _ => {
                let (s, c) = sin_cos_deg(l.course?);
                let k = d / l.pos.metres_per_unit();
                l.pos = l.pos.step((s * k) as i32, (-c * k) as i32)?;
            }
        }
        let after = passed(now, heard) / 1000;
        Some(Fix {
            pos: Some(l.pos),
            course: l.course,
            speed_mps: v,
            time_s: good.time_s.map(|t| (t + after) % 86_400),
            day: good.day.zip(good.time_s).map(|(d, t)| d + (t + after) / 86_400),
            alt_m: None,
            sats: 0,
            hdop: 99.0,
        })
    }
}

/// The point so many metres along a route, and where it leads there.
fn point_at(r: &Route, m: f32) -> Option<(Pt, f32)> {
    let i = r.dist.partition_point(|d| *d <= m).clamp(1, r.pts.len().checked_sub(1)?.max(1));
    let (a, b) = (*r.pts.get(i - 1)?, *r.pts.get(i)?);
    let t = ((m - r.dist[i - 1]) / (r.dist[i] - r.dist[i - 1]).max(0.01)).clamp(0.0, 1.0);
    Some((a.lerp(b, t), bearing(a, b)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::string::String;

    fn at(e: f32, n: f32) -> Pt {
        let o = Pt::from_lat_lon(45.0, 6.0);
        let k = 1.0 / o.metres_per_unit();
        Pt::new(o.x + (e * k) as i32, o.y - (n * k) as i32)
    }
    fn fix(p: Pt, v: f32) -> Fix {
        Fix { pos: Some(p), speed_mps: v, course: Some(90.0), sats: 12, hdop: 0.9, time_s: Some(86_390), day: Some(20_000), ..Fix::default() }
    }
    fn apart(a: Pt, b: Pt) -> f32 {
        a.units_to(b) * a.metres_per_unit()
    }
    /// East for 300 m, then north.
    fn corner() -> Route {
        Route::new(String::new(), alloc::vec![at(0.0, 0.0), at(300.0, 0.0), at(300.0, 9000.0)], alloc::vec![], alloc::vec![])
    }

    #[test]
    fn through_a_tunnel_along_the_route() {
        let (r, mut k) = (corner(), Reckon::default());
        for i in 0..10u32 {
            assert!(k.on_fix(fix(at(i as f32 * 10.0, 0.0), 10.0), i * 1000).is_some());
            assert_eq!(k.step(i * 1000 + 900, None, Some((&r, i as f32 * 10.0))), None);
        }
        let mut last = None;
        for t in (9_100..70_000).step_by(100) {
            last = k.step(t, None, Some((&r, 90.0))).or(last);
        }
        // 60 s at 10 m/s from 90 m on: 690 m along it, which is 390 m up north.
        let f = last.unwrap();
        assert!(k.active() && apart(f.pos.unwrap(), at(300.0, 385.0)) < 20.0, "{:?}", apart(f.pos.unwrap(), at(300.0, 385.0)));
        assert!(f.course.unwrap() < 1.0 && f.day == Some(20_001));
        // A poor position does not end it, a good one does.
        assert_eq!(k.on_fix(Fix { hdop: 15.0, ..fix(at(0.0, 0.0), 10.0) }, 70_000), None);
        assert!(k.active());
        assert!(k.on_fix(fix(at(300.0, 400.0), 10.0), 71_000).is_some() && !k.active());
    }

    #[test]
    fn another_line_takes_over_meanwhile() {
        // 600 m on a way that ends at the corner of a route, 5 km from its start; lost 100 m before that.
        let way = Route::new(String::new(), alloc::vec![at(-600.0, 0.0), at(0.0, 0.0)], alloc::vec![], alloc::vec![]);
        let r = Route::new(String::new(), alloc::vec![at(0.0, -5000.0), at(0.0, 0.0), at(0.0, 5000.0)], alloc::vec![], alloc::vec![]);
        let mut k = Reckon::default();
        for i in 0..5 {
            k.on_fix(fix(at(-140.0 + i as f32 * 10.0, 0.0), 10.0), i * 1000);
        }
        let mut last = at(-100.0, 0.0);
        for i in 6..=34u32 {
            // The way first, then the route, on which so many metres are another place.
            let line = if i <= 14 { (&way, 500.0) } else { (&r, 5000.0) };
            let p = k.step(i * 1000, None, Some(line)).unwrap().pos.unwrap();
            assert!(apart(last, p) < 35.0, "a jump of {} m after {i} s", apart(last, p));
            last = p;
        }
        assert!(apart(last, at(0.0, 200.0)) < 25.0, "{}", apart(last, at(0.0, 200.0)));
    }

    #[test]
    fn a_loop_is_counted_anew_meanwhile() {
        // Joined in its middle: from then on it begins there, and ends there.
        let square = |p: &[(f32, f32)]| Route::new(String::new(), p.iter().map(|p| at(p.0, p.1)).collect(), alloc::vec![], alloc::vec![]);
        let drawn = square(&[(0.0, 0.0), (1000.0, 0.0), (1000.0, 1000.0), (0.0, 1000.0), (0.0, 0.0)]);
        let anew = square(&[(500.0, 1000.0), (0.0, 1000.0), (0.0, 0.0), (1000.0, 0.0), (1000.0, 1000.0), (500.0, 1000.0)]);
        let mut k = Reckon::default();
        for i in 0..4 {
            k.on_fix(Fix { course: Some(270.0), ..fix(at(500.0 - i as f32 * 10.0, 1000.0), 10.0) }, i * 1000);
        }
        let mut last = None;
        for i in 5..=33u32 {
            let line = if i <= 6 { (&drawn, 2530.0) } else { (&anew, 40.0 + (i - 6) as f32 * 10.0) };
            last = k.step(i * 1000, None, Some(line)).or(last);
        }
        let p = last.unwrap().pos.unwrap();
        assert!(apart(p, at(170.0, 1000.0)) < 40.0, "{}", apart(p, at(170.0, 1000.0)));
    }

    #[test]
    fn it_does_not_guess_for_long() {
        let mut k = Reckon::default();
        for i in 0..5 {
            k.on_fix(fix(at(i as f32 * 8.0, 0.0), 8.0), i * 1000);
        }
        let v: alloc::vec::Vec<Fix> = (4_000..120_000).step_by(200).filter_map(|t| k.step(t, None, None)).collect();
        assert!((20..=31).contains(&v.len()) && !k.active(), "{}", v.len());
        assert!((200.0..300.0).contains(&apart(v.last().unwrap().pos.unwrap(), at(32.0, 0.0))));
        // Whoever stands when it becomes quiet stays where they are.
        let mut k = Reckon::default();
        k.on_fix(fix(at(0.0, 0.0), 0.2), 0);
        assert!((0..60_000).step_by(200).all(|t| k.step(t, None, None).is_none()));
    }

    #[test]
    fn standing_is_told_from_riding_by_the_shaking() {
        let mut k = Reckon::default();
        let mut t = 0;
        let mut go = |k: &mut Reckon, v: f32, x: f32, n: u32, e: f32| {
            let mut last = None;
            for i in 0..n {
                t += 1000;
                last = k.on_fix(fix(at(e + i as f32 * v, 0.0), v), t);
                k.on_shake(x + (i % 3) as f32, t);
            }
            (last.unwrap(), t)
        };
        let (_, now) = go(&mut k, 0.0, 6.0, 10, 0.0);
        assert_eq!(k.stands(now), None, "not known yet");
        let (_, now) = go(&mut k, 7.0, 130.0, 30, 0.0);
        assert_eq!(k.stands(now), Some(false));
        // At a red light the satellites wander at a metre a second.
        let (f, now) = go(&mut k, 1.0, 7.0, 20, 210.0);
        assert_eq!((k.stands(now), f.speed_mps), (Some(true), 0.0));
        assert!(apart(f.pos.unwrap(), at(210.0, 0.0)) < 6.0);
        // Riding on, and into a tunnel; a stop in there is noticed.
        let (_, now) = go(&mut k, 7.0, 120.0, 10, 230.0);
        let r = corner();
        for i in 1..60u32 {
            k.on_shake(if i < 30 { 125.0 } else { 6.0 }, now + i * 1000);
            k.step(now + i * 1000, None, Some((&r, 290.0)));
        }
        assert!((200.0..240.0).contains(&k.metres()), "{}", k.metres());
    }

    #[test]
    fn a_wheel_measures_it() {
        let (r, mut k) = (corner(), Reckon::default());
        for i in 0..5 {
            k.on_fix(fix(at(i as f32 * 8.0, 0.0), 8.0), i * 1000);
        }
        for t in (4_000..404_000).step_by(1000) {
            k.step(t, Some(5.0), Some((&r, 32.0)));
        }
        assert!(k.active() && (1950.0..2005.0).contains(&k.metres()), "{}", k.metres());
    }

    #[test]
    fn the_shaking_does_not_depend_on_how_it_is_mounted() {
        for axis in 0..3 {
            let mut s = Shake::default();
            (0..125).for_each(|i| s.add(core::array::from_fn(|k| if k == axis { 1024 + if i % 2 == 0 { 100 } else { -100 } } else { 0 })));
            assert!((s.take().unwrap() - 97.6).abs() < 1.0);
        }
        assert_eq!(Shake::default().take(), None);
    }
}
