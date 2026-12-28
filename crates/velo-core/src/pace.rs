//! How long the rest of the route takes. The speed of the last minutes says little in the mountains: up a pass it
//! promises the evening, and down the other side it promises lunch. The effort of a rider changes much less than
//! the speed, so that is what is learnt here, and the route's own heights say how fast it makes one. Uphill everybody pushes
//! harder, by about as much for each percent; without that, a pass after a flat morning would seem to take too long.
use crate::climbs::Profile;

/// What one metre in the air costs at 1 m/s, for each kilogram: a rider on the hoods, 85 kg with the bike.
const AIR: f32 = 0.0024;
const ROLLING: f32 = 0.05;
/// How much more effort for each percent uphill, and up to which gradient it grows. Tried on 168 recorded rides: with this the
/// time to go is off by 9.5 % on hilly ones, instead of 11.2.
const PUSH: f32 = 0.05;
const PUSH_UP_TO: f32 = 8.0;
/// The last hour counts.
const MEMORY_S: f32 = 3600.0;
/// Gradients from -14 to 21 %, in steps of 1.
const STEPS: usize = 36;
const LOWEST: f32 = -14.0;
/// Pieces of the route this long are looked at.
const PIECE: f32 = 100.0;

pub struct Pace {
    /// Watts for each kilogram of rider and bike, on the flat.
    effort: f32,
    /// Seconds that has been learnt from, and the same for the speed downhill.
    learnt: f32,
    down: f32,
    downhill: f32,
    /// For a route without heights: metres a second, all in all.
    even: f32,
    seconds: f32,
    /// Metres to go and the seconds for them, when that was last worked out.
    left: Option<(f32, f32)>,
}

impl Default for Pace {
    fn default() -> Self {
        // Somebody who does 25 km/h on the flat; soon outweighed by what the rider really does.
        Self { effort: 1.5, learnt: 120.0, down: 10.0, downhill: 60.0, even: 6.0, seconds: 60.0, left: None }
    }
}

/// Watts per kilogram for this speed on this gradient.
fn needs(v: f32, percent: f32) -> f32 {
    v * (0.0981 * percent + ROLLING + AIR * v * v)
}
/// How many times the effort on the flat goes into this gradient.
fn push(percent: f32) -> f32 {
    1.0 + PUSH * percent.clamp(0.0, PUSH_UP_TO)
}
/// The speed for so many of them. It grows with the speed wherever it is above zero, so halving finds it.
fn speed(effort: f32, percent: f32) -> f32 {
    let (mut a, mut b) = (0.8f32, 25.0f32);
    for _ in 0..12 {
        let v = (a + b) / 2.0;
        if needs(v, percent) < effort {
            a = v;
        } else {
            b = v;
        }
    }
    a
}

impl Pace {
    /// One second of riding at this speed, up so many percent, if that is known.
    pub fn learn(&mut self, v: f32, percent: Option<f32>) {
        self.seconds = (self.seconds + 1.0).min(1800.0);
        self.even += (v - self.even) / self.seconds;
        match percent {
            // Down there one brakes, coasts or enjoys it: no effort to learn from.
            Some(g) if g < -3.0 => {
                self.downhill = (self.downhill + 1.0).min(900.0);
                self.down += (v - self.down) / self.downhill;
            }
            Some(g) if g > -1.0 => {
                self.learnt = (self.learnt + 1.0).min(MEMORY_S);
                self.effort = (self.effort + (needs(v, g).min(8.0) / push(g) - self.effort) / self.learnt).clamp(0.4, 6.0);
            }
            _ => {}
        }
    }

    /// Works it out for the lines to come, each from where to where. Now and then is often enough.
    pub fn look_ahead(&mut self, lines: &[(Option<&Profile>, f32, f32)]) {
        let (mut all, mut metres) = (0.0, 0.0);
        for &(p, along, end) in lines {
            metres += (end - along).max(0.0);
            all += match p {
                Some(p) => {
                    let mut slow = [0.0f32; STEPS];
                    for (i, s) in slow.iter_mut().enumerate() {
                        let g = LOWEST + i as f32;
                        let v = speed(self.effort * push(g), g);
                        *s = 1.0 / if g < -1.0 { v.min(self.down.max(3.0)) } else { v };
                    }
                    let (mut d, mut t, mut low) = (along, 0.0, p.height(along));
                    while d < end - 1.0 {
                        let to = (d + PIECE).min(end);
                        let high = p.height(to);
                        let x = ((high - low) / (to - d) * 100.0 - LOWEST).clamp(0.0, STEPS as f32 - 1.01);
                        let i = x as usize;
                        t += (to - d) * (slow[i] + (slow[i + 1] - slow[i]) * (x - i as f32));
                        (d, low) = (to, high);
                    }
                    t
                }
                None => (end - along).max(0.0) / self.even.max(1.5),
            };
        }
        self.left = (metres > 1.0).then_some((metres, all));
    }
    /// Seconds for this many metres to go, a little less than when it was worked out.
    pub fn seconds(&self, to_go: f32) -> f32 {
        match self.left {
            Some((m, t)) if (to_go - m).abs() < 1000.0 => t * to_go / m,
            _ => to_go / self.even.max(1.5),
        }
    }
    /// For a way without heights, at the usual speed.
    pub fn flat(&self, metres: f32) -> f32 {
        metres / self.even.max(1.5)
    }
    /// Another route, or another way: what was worked out is about something else.
    pub fn forget_route(&mut self) {
        self.left = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::climbs::tests::hills;

    #[test]
    fn speeds_are_those_of_real_riders() {
        // 3 W/kg up 8 % is 12 to 13 km/h, 2 W/kg on the flat about 30, and nobody stands still on a wall.
        let kmh = |e, g| speed(e, g) * 3.6;
        assert!((11.8..13.2).contains(&kmh(3.0, 8.0)), "{}", kmh(3.0, 8.0));
        assert!((28.0..33.0).contains(&kmh(2.0, 0.0)), "{}", kmh(2.0, 0.0));
        assert!(kmh(0.4, 21.0) > 2.5 && kmh(6.0, -14.0) < 91.0);
        for g in -14..21 {
            assert!(speed(2.0, g as f32) >= speed(2.0, g as f32 + 1.0));
        }
    }

    #[test]
    fn a_pass_and_the_way_down_are_told_apart() {
        // 5 km flat, 8 km up at 7 %, 8 km down.
        let r = hills(&[(5000.0, 0.0), (8000.0, 7.0), (8000.0, -7.0)]);
        let p = Profile::new(&r).unwrap();
        let end = r.length();
        let real = |g: f32| if g < -3.0 { 12.0 } else { speed(2.6, g) };
        // How long it really takes from each place on, second by second.
        let mut at = alloc::vec![];
        let mut d = 0.0;
        while d < end {
            at.push(d);
            d += real(p.grade(d));
        }
        let mut pace = Pace::default();
        let mut worst = 0.0f32;
        for (i, d) in at.iter().enumerate() {
            let g = p.grade(*d);
            pace.learn(real(g), Some(g));
            if i % 10 == 0 {
                pace.look_ahead(&[(Some(&p), *d, end)]);
                let left = (at.len() - i) as f32;
                if i > 300 && left > 120.0 {
                    worst = worst.max((pace.seconds(end - d) / left - 1.0).abs());
                }
            }
        }
        // The most just below the top: how fast this rider goes down again, nobody can know yet.
        assert!(worst < 0.21, "{worst}");
    }

    #[test]
    fn without_heights_it_is_the_average() {
        let mut p = Pace::default();
        assert!(p.seconds(6000.0) == 1000.0, "before anything is known");
        (0..3000).for_each(|i| p.learn(if i % 2 == 0 { 4.0 } else { 8.0 }, None));
        p.look_ahead(&[(None, 1000.0, 13_000.0)]);
        assert!((p.seconds(12_000.0) - 2000.0).abs() < 25.0);
        // A little further on, and with a way to ride before the route goes on.
        assert!((p.seconds(11_400.0) - 1900.0).abs() < 25.0);
        p.look_ahead(&[(None, 0.0, 3000.0), (None, 4000.0, 13_000.0)]);
        assert!((p.seconds(12_000.0) - 2000.0).abs() < 25.0);
        p.look_ahead(&[]);
        assert!(p.seconds(0.0) == 0.0);
        p.forget_route();
        assert!(p.seconds(600.0) > 90.0);
    }
}
