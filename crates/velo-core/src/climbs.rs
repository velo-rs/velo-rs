//! Heights along a route: how steep it is where, and the climbs in it.
//!
//! What counts as a climb is what the bike computers on the market agree on: at least 500 m long and at least
//! 3 % on average, sorted into categories by length times gradient.
use crate::raster::{rgb, Color};
use crate::route::Route;
use alloc::vec::Vec;

pub(crate) const MIN_LENGTH: f32 = 500.0;
pub(crate) const MIN_GRADE: f32 = 3.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Climb {
    /// Metres from the start of the route.
    pub from: f32,
    pub to: f32,
    /// Height of the foot and of the top.
    pub foot: f32,
    pub top: f32,
}
impl Climb {
    pub fn length(&self) -> f32 {
        self.to - self.from
    }
    pub fn average(&self) -> f32 {
        (self.top - self.foot) / self.length().max(1.0) * 100.0
    }
    /// "HC" for the hardest, 1 to 4 as in a race, nothing for a hill.
    pub fn category(&self) -> &'static str {
        match self.length() * self.average() {
            s if s >= 80_000.0 => "HC",
            s if s >= 64_000.0 => "1",
            s if s >= 32_000.0 => "2",
            s if s >= 16_000.0 => "3",
            s if s >= 8_000.0 => "4",
            _ => "",
        }
    }
}

/// How steep, in six steps: 0 is flat or down, 5 is a wall.
pub fn steepness(grade: f32) -> u8 {
    [2.0, 4.0, 7.0, 10.0, 15.0].iter().filter(|g| grade >= **g).count() as u8
}
pub fn steep_color(step: u8) -> Color {
    [rgb(0x9AA5B0), rgb(0x3FA66B), rgb(0xF2C230), rgb(0xF08A24), rgb(0xAA1810), rgb(0x741036)][step.min(5) as usize]
}

/// The heights of a route at even steps, with the noise of the recording taken out.
#[derive(Default)]
pub struct Profile {
    step: f32,
    h: Vec<f32>,
    pub climbs: Vec<Climb>,
}

impl Profile {
    pub fn new(r: &Route) -> Option<Profile> {
        if !r.has_heights() || r.length() < 50.0 {
            return None;
        }
        let step = (r.length() / 12_000.0).max(25.0);
        let n = (r.length() / step) as usize + 1;
        let mut raw = Vec::with_capacity(n);
        let mut i = 1;
        for k in 0..n {
            let d = k as f32 * step;
            while i + 1 < r.pts.len() && r.dist[i] < d {
                i += 1;
            }
            let t = ((d - r.dist[i - 1]) / (r.dist[i] - r.dist[i - 1]).max(0.01)).clamp(0.0, 1.0);
            raw.push((r.ele[i - 1] as f32 + (r.ele[i] - r.ele[i - 1]) as f32 * t) / 10.0);
        }
        // A running average over 150 m, narrower at the ends so that they keep their heights.
        let reach = (75.0 / step) as usize;
        let h: Vec<f32> = (0..n)
            .map(|i| {
                let w = reach.min(i).min(n - 1 - i);
                raw[i - w..=i + w].iter().sum::<f32>() / (2 * w + 1) as f32
            })
            .collect();
        let climbs = find(&h, step);
        Some(Profile { step, h, climbs })
    }

    pub fn height(&self, along: f32) -> f32 {
        let x = (along / self.step).clamp(0.0, (self.h.len() - 1) as f32);
        let i = (x as usize).min(self.h.len().saturating_sub(2));
        self.h[i] + (self.h.get(i + 1).copied().unwrap_or(self.h[i]) - self.h[i]) * (x - i as f32)
    }
    /// Percent, over 100 m around the place.
    pub fn grade(&self, along: f32) -> f32 {
        let end = (self.h.len() - 1) as f32 * self.step;
        let (a, b) = ((along - 50.0).max(0.0), (along + 50.0).min(end));
        if b - a < 10.0 { 0.0 } else { (self.height(b) - self.height(a)) / (b - a) * 100.0 }
    }
    /// The climb the rider is on, or the next one, and its number.
    pub fn next(&self, along: f32) -> Option<(usize, &Climb)> {
        self.climbs.iter().enumerate().find(|(_, c)| along < c.to - 10.0)
    }
}

fn find(h: &[f32], step: f32) -> Vec<Climb> {
    let mut out = Vec::new();
    let mut close = |mut a: usize, mut b: usize| {
        // The gentle run-up and the flat end do not belong to the climb.
        let k = (200.0 / step) as usize;
        while a + k < b && h[a + k] - h[a] < 0.02 * k as f32 * step {
            a += 1;
        }
        while a + k < b && h[b] - h[b - k] < 0.02 * k as f32 * step {
            b -= 1;
        }
        let c = Climb { from: a as f32 * step, to: b as f32 * step, foot: h[a], top: h[b] };
        if c.length() >= MIN_LENGTH && c.average() >= MIN_GRADE {
            out.push(c);
        }
    };
    let (mut low, mut top) = (0, 0);
    for i in 0..h.len() {
        if h[i] > h[top] {
            top = i;
        }
        let dip = (10.0f32).max((h[top] - h[low]) * 0.12);
        if top > low && (h[top] - h[i] > dip || (i - top) as f32 * step > 800.0) {
            close(low, top);
            (low, top) = (i, i);
        } else if h[i] <= h[low] {
            (low, top) = (i, i);
        }
    }
    if top > low {
        close(low, top);
    }
    out
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::geo::Pt;
    use alloc::{string::String, vec};

    /// A route from (length, gradient in percent) pieces, with a point every 20 m and noisy heights.
    pub fn hills(p: &[(f32, f32)]) -> Route {
        let o = Pt::from_lat_lon(45.0, 6.0);
        let k = o.metres_per_unit();
        let (mut pts, mut ele, mut d, mut h) = (vec![], vec![], 0.0, 500.0);
        for &(len, g) in p {
            for _ in 0..(len / 20.0) as usize {
                pts.push(Pt::new(o.x + (d / k) as i32, o.y));
                ele.push(((h + if pts.len() % 3 == 0 { 1.0 } else { 0.0 }) * 10.0) as i32);
                d += 20.0;
                h += g * 0.2;
            }
        }
        Route::new(String::new(), pts, ele, vec![])
    }

    #[test]
    fn finds_the_climbs_and_only_those() {
        let r = hills(&[(2000.0, 0.5), (3000.0, 7.0), (300.0, -1.0), (2000.0, 6.0), (4000.0, -5.0), (400.0, 6.0), (1000.0, 0.0), (1500.0, 2.0), (800.0, 5.0), (300.0, 0.0)]);
        let p = Profile::new(&r).unwrap();
        assert_eq!(p.climbs.len(), 2, "{:?}", p.climbs);
        let c = p.climbs[0];
        assert!((c.from - 2000.0).abs() < 200.0 && (c.to - 7300.0).abs() < 200.0, "a short dip does not end a climb: {c:?}");
        assert!((c.average() - 6.2).abs() < 0.5 && c.category() == "2", "{} {}", c.average(), c.category());
        assert!((p.climbs[1].length() - 800.0).abs() < 250.0 || p.climbs[1].length() < 2400.0);
        assert!((p.grade(3500.0) - 7.0).abs() < 0.8 && p.grade(9000.0) < -4.0);
        assert_eq!(p.next(0.0).unwrap().0, 0);
        assert_eq!(p.next(8000.0).unwrap().0, 1);
        assert!(p.next(r.length()).is_none());
    }

    #[test]
    fn flat_or_without_heights() {
        assert!(Profile::new(&hills(&[(9000.0, 0.8)])).unwrap().climbs.is_empty());
        let mut r = hills(&[(900.0, 1.0)]);
        r.ele.clear();
        assert!(Profile::new(&r).is_none());
        assert_eq!([0.0, 3.0, 5.0, 8.0, 12.0, 22.0].map(steepness), [0, 1, 2, 3, 4, 5]);
    }
}
