//! Bends that are too sharp for the speed. They are found in the shape of the route: how tight they are, how far
//! they turn, and whether it goes down on the way there. The rider sees a small card with the bend as it is, and
//! only while slowing down is still to be done.
use crate::geo::{bearing, turn, Pt};
use crate::raster::P;
use crate::route::Route;
use crate::ui::App;
use alloc::vec::Vec;
use libm::{fabsf, floorf, sqrtf};

/// The shape is looked at every few metres, always at the same places, so that a bend stays the same one.
const STEP: f32 = 4.0;
/// How far to look back and ahead for the direction. Shorter, and a crooked drawing looks like a bend.
const ARM: f32 = 12.0;
/// A bend is where the road turns more tightly than this radius, and by this much altogether.
const WIDE: f32 = 45.0;
const LEAST: f32 = 50.0;
/// What feels safe to the side, and what braking feels like when there is time and when there is not (m/s²).
const GRIP: f32 = 3.0;
const EASY: f32 = 1.8;
const HARD: f32 = 3.5;
const FARTHEST: f32 = 300.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bend {
    /// Metres along the route: where it begins, where it is tightest, and where it ends.
    pub from: f32,
    pub apex: f32,
    pub to: f32,
    /// How far it turns in all, to the right if positive, and the smallest radius.
    pub degrees: f32,
    pub radius: f32,
}
impl Bend {
    /// Metres a second at which it can be taken without thinking about it.
    pub fn speed(&self) -> f32 {
        sqrtf(GRIP * self.radius)
    }
}

/// A bend that needs attention now.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Warning {
    pub bend: Bend,
    /// Metres to where it begins.
    pub ahead: f32,
    /// It takes strong brakes by now.
    pub late: bool,
}

fn place(r: &Route, d: f32) -> Pt {
    let i = r.dist.partition_point(|x| *x <= d).clamp(1, r.dist.len() - 1);
    r.pts[i - 1].lerp(r.pts[i], ((d - r.dist[i - 1]) / (r.dist[i] - r.dist[i - 1]).max(0.01)).clamp(0.0, 1.0))
}

/// The bends between two places of a route. One that has begun before counts as a whole.
pub fn bends(r: &Route, from: f32, to: f32) -> Vec<Bend> {
    let mut out = Vec::new();
    let mut now: Option<Bend> = None;
    let mut d = floorf((from - 80.0).max(0.0) / STEP) * STEP + ARM + STEP;
    let end = (to + 80.0).min(r.length() - ARM);
    while d < end {
        let (a, b, c) = (place(r, d - ARM), place(r, d), place(r, d + ARM));
        let t = turn(bearing(a, b), bearing(b, c));
        // Two arms of the same length on a circle differ by the angle that one of them covers.
        let radius = ARM / (fabsf(t) / 57.3).max(0.01);
        let bent = radius < WIDE;
        if let Some(b) = now.filter(|b| !bent || (b.degrees > 0.0) != (t > 0.0)) {
            out.push(b);
            now = None;
        }
        if bent {
            let b = now.get_or_insert(Bend { from: d, apex: d, to: d, degrees: 0.0, radius });
            b.degrees += t * STEP / ARM;
            b.to = d;
            if radius < b.radius {
                (b.radius, b.apex) = (radius, d);
            }
        }
        d += STEP;
    }
    out.extend(now);
    out.retain(|b| fabsf(b.degrees) > LEAST && b.to > from && b.from < to);
    out
}

/// The first bend that is too much for this speed. `shown`: the one that is on the screen already, which stays
/// there until the speed is right.
pub(crate) fn warning(r: &Route, along: f32, v: f32, shown: Option<f32>) -> Option<Warning> {
    if v < 4.0 || r.pts.len() < 3 {
        return None;
    }
    let reach = (v * v / 1.4 + v * 3.0).min(FARTHEST);
    bends(r, along, along + reach).into_iter().filter(|b| b.apex > along).find_map(|b| {
        let (s, ahead) = (b.speed(), (b.from - along).max(0.0));
        let known = shown == Some(b.apex);
        // Once it is there it stays until one is through, or clearly slow enough: a card that comes and goes is no help.
        if v < s * if known { 0.85 } else { 1.15 } {
            return None;
        }
        // Down a hill the brakes have more to do. Up a hill nobody needs them.
        let (here, there) = (along, b.from.max(along + 40.0).min(r.length()));
        let slope = r.height_at(there).zip(r.height_at(here)).map_or(0.0, |(b, a)| ((b - a) / (there - here).max(1.0)).clamp(-0.2, 0.2));
        if slope > 0.025 {
            return None;
        }
        let way = |brakes: f32, least: f32, think: f32| (v * v - s * s) / 2.0 / (brakes + 9.81 * slope).max(least) + v * think;
        (known || ahead < way(EASY, 0.7, 3.0)).then(|| Warning { bend: b, ahead, late: v > s * 1.1 && ahead < way(HARD, 1.8, 1.0) })
    })
}

impl<'a> App<'a> {
    /// Once for every fix. Returns true when there is a new one to tell of.
    pub(crate) fn watch_bends(&mut self) -> Option<crate::sound::Sound> {
        let shown = self.bend.map(|w| w.bend.apex);
        self.bend = self.guide().filter(|_| self.settings.on(crate::dev::Setting::Bends) && !self.previewing()).and_then(|n| {
            let s = n.status().filter(|s| s.state == crate::nav::State::On && !s.backwards)?;
            // A turn has a card of its own.
            let is_turn = |w: &Warning| s.next.is_some_and(|(_, d)| d > w.ahead - 30.0 && d < w.ahead + w.bend.to - w.bend.from + 30.0);
            warning(&n.route, s.along, self.fix.speed_mps, shown).filter(|w| !is_turn(w))
        });
        let w = self.bend?;
        // Once for each, also if one speeds up again before it. Whoever likes to ride faster than the advice is not
        // beeped at twice in every bend: the card turns red.
        let known = self.bend_said == Some(w.bend.apex);
        self.bend_said = Some(w.bend.apex);
        (!known).then_some(if w.late { crate::sound::Sound::BendNow } else { crate::sound::Sound::Bend })
    }

    /// For the simulator: the speed that the card advises, and whether it is urgent.
    pub fn bend_card(&self) -> Option<(f32, bool)> {
        self.bend.map(|w| (w.bend.speed(), w.late))
    }

    /// The way through it, with the direction one comes from below, to fit into a box of size 1 around the middle.
    pub(crate) fn bend_shape(&self, b: &Bend) -> Vec<P> {
        let Some(n) = self.guide() else { return Vec::new() };
        let r = &n.route;
        let (from, to) = ((b.from - 14.0).max(0.0), (b.to + 14.0).min(r.length()));
        let o = place(r, from);
        let up = bearing(o, place(r, from + 8.0));
        let (s, k) = crate::geo::sin_cos_deg(-up);
        let m = o.metres_per_unit();
        let n = ((to - from) / STEP) as usize;
        let v: Vec<P> = (0..=n)
            .map(|i| {
                let p = place(r, from + (to - from) * i as f32 / n.max(1) as f32);
                let (x, y) = ((p.x - o.x) as f32 * m, (p.y - o.y) as f32 * m);
                P::new(x * k - y * s, x * s + y * k)
            })
            .collect();
        let edge = |f: fn(&P) -> f32| v.iter().map(f).fold((f32::MAX, f32::MIN), |a, x| (a.0.min(x), a.1.max(x)));
        let ((x0, x1), (y0, y1)) = (edge(|p| p.x), edge(|p| p.y));
        let size = (x1 - x0).max(y1 - y0).max(1.0);
        v.iter().map(|p| P::new((p.x - (x0 + x1) / 2.0) / size, (p.y - (y0 + y1) / 2.0) / size)).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geo::sin_cos_deg;
    use alloc::vec;

    /// 300 m north, a hairpin to the right of this radius, and back.
    fn hairpin(radius: f32, down: f32) -> Route {
        let o = Pt::from_lat_lon(45.0, 6.0);
        let k = 1.0 / o.metres_per_unit();
        let mut m: Vec<(f32, f32)> = (0..=30).map(|i| (0.0, i as f32 * 10.0)).collect();
        m.extend((1..=9).map(|i| sin_cos_deg(-90.0 + i as f32 * 20.0)).map(|(s, c)| (radius + s * radius, 300.0 + c * radius)));
        m.extend((1..30).map(|i| (radius * 2.0, 300.0 - i as f32 * 10.0)));
        let ele = if down == 0.0 { vec![] } else { (0..m.len()).map(|i| (5000.0 - i as f32 * 100.0 * down) as i32).collect() };
        Route::new("b".into(), m.iter().map(|(e, n)| Pt::new(o.x + (e * k) as i32, o.y - (n * k) as i32)).collect(), ele, vec![])
    }

    #[test]
    fn a_bend_is_found_with_its_size() {
        for radius in [8.0, 12.0, 20.0, 30.0] {
            let r = hairpin(radius, 0.0);
            let v = bends(&r, 0.0, r.length());
            assert_eq!(v.len(), 1, "{v:?}");
            let b = v[0];
            assert!((b.radius / radius - 1.0).abs() < 0.2, "{b:?} for {radius}");
            assert!((160.0..200.0).contains(&b.degrees) && (280.0..312.0).contains(&b.from) && b.from < b.apex && b.apex < b.to, "{b:?}");
            // The same one from everywhere before it.
            for along in [0.0, 101.0, 222.2, 290.0] {
                assert_eq!(bends(&r, along, r.length()), v);
            }
        }
    }

    #[test]
    fn it_warns_in_time_and_only_who_is_too_fast() {
        let r = hairpin(12.0, 0.0);
        let first = |r: &Route, v: f32| (0..320).find(|d| warning(r, *d as f32, v, None).is_some()).map(|d| 300 - d);
        // 6 m/s is what this one takes.
        assert_eq!(first(&r, 6.0), None);
        let (slow, fast) = (first(&r, 9.0).unwrap(), first(&r, 14.0).unwrap());
        assert!((30..60).contains(&slow) && (75..110).contains(&fast), "{slow} {fast}");
        assert!(first(&hairpin(12.0, 0.08), 14.0).unwrap() > fast + 15, "earlier down a hill");
        assert_eq!(first(&hairpin(12.0, -0.06), 9.0), None, "not up a hill");
        // It gets urgent, stays until the speed is right, and is over in the middle of the bend.
        let w = |d: f32, v: f32, shown| warning(&r, d, v, shown);
        assert!(!w(230.0, 14.0, None).unwrap().late && w(272.0, 14.0, None).unwrap().late);
        let apex = w(230.0, 14.0, None).unwrap().bend.apex;
        assert!(w(260.0, 6.6, None).is_none() && w(260.0, 6.6, Some(apex)).is_some() && w(260.0, 5.8, Some(apex)).is_some_and(|w| !w.late) && w(260.0, 4.6, Some(apex)).is_none());
        assert!(w(apex + 1.0, 14.0, Some(apex)).is_none());
    }

    #[test]
    fn a_crooked_line_is_not_a_bend() {
        let o = Pt::from_lat_lon(45.0, 6.0);
        let k = 1.0 / o.metres_per_unit();
        // A straight road that is drawn two metres to either side.
        let pts = (0..80).map(|i| Pt::new(o.x + ((i % 3) as f32 * 2.0 * k) as i32, o.y - (i as f32 * 9.0 * k) as i32)).collect();
        let r = Route::new("c".into(), pts, vec![], vec![]);
        assert_eq!(bends(&r, 0.0, r.length()), vec![]);
    }
}
