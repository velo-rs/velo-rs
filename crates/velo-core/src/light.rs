//! How bright the screen is. The light sensor knows fifteen steps only, some of them twice as bright as the one
//! before, and in steady light it hops between two neighbours. So the screen follows a calm average of what the
//! sensor says, and whatever changes the light, it glides there instead of jumping.
use crate::units::passed;
use libm::{expf, fabsf, logf};

/// The least the sensor may ask for, in percent: below this the map cannot be read.
const LEAST: f32 = 8.0;
/// Darker counts only when it has lasted this long, so that a hand over the sensor, or a tree, does nothing.
const SHADOW_MS: u32 = 4_000;
/// Differences the eye notices, as logarithms: at once, and when they stay for a while.
const PLAIN: f32 = 0.40;
const SLIGHT: f32 = 0.12;
const SLIGHT_MS: u32 = 20_000;

/// Everything in here is the logarithm of a percentage, because that is how the eye counts light.
#[derive(Default)]
pub struct Eye {
    /// The last word of the sensor, and the brightest of this and of the last while.
    seen: f32,
    top: (f32, f32),
    turned: u32,
    calm: f32,
    used: Option<f32>,
    at: u32,
    /// Since when the light differs a little, and since when it is on its way to another level.
    slight: Option<u32>,
    moving: Option<u32>,
}

impl Eye {
    /// What the sensor asks for, in percent.
    pub fn see(&mut self, percent: u8, now: u32) {
        self.seen = logf((percent as f32).clamp(LEAST, 100.0));
        self.top.1 = self.top.1.max(self.seen);
        if self.used.is_none() {
            (self.top, self.turned) = ((self.seen, self.seen), now);
            (self.calm, self.used, self.at) = (self.seen, Some(self.seen), now);
        }
    }

    /// Call it several times a second.
    pub fn step(&mut self, now: u32) {
        let Some(used) = self.used else { return };
        let ms = passed(now, self.at).min(1000);
        if ms < 20 {
            return;
        }
        let dt = ms as f32 / 1000.0;
        self.at = now;
        if passed(now, self.turned) >= SHADOW_MS / 2 {
            (self.top, self.turned) = ((self.top.1, self.seen), now);
        }
        let goal = self.top.0.max(self.top.1);
        // Out of a tunnel it has to go quickly; into one the eye needs its time as well.
        let gap = goal - self.calm;
        let time = match (gap > 0.0, fabsf(gap) > 0.8) {
            (true, true) => 1.0,
            // One step of the sensor may be nothing but its hopping.
            (true, false) => 7.0,
            (false, true) => 3.0,
            (false, false) => 10.0,
        };
        self.calm += gap * (1.0 - expf(-dt / time));
        let off = self.calm - used;
        self.slight = if fabsf(off) > SLIGHT { self.slight.or(Some(now)) } else { None };
        if self.moving.is_none() && (fabsf(off) > PLAIN || self.slight.is_some_and(|t| passed(now, t) > SLIGHT_MS)) {
            self.moving = Some(now);
        }
        if let Some(since) = self.moving {
            let most = if off > 0.0 { 0.9 } else { 0.3 } * dt;
            self.used = Some(used + off.clamp(-most, most));
            if (fabsf(off) < 0.02 && fabsf(gap) < 0.05) || passed(now, since) > SLIGHT_MS {
                (self.moving, self.slight) = (None, None);
            }
        }
    }

    /// The light to use, in percent; nothing until the sensor has spoken.
    pub fn level(&self) -> Option<f32> {
        self.used.map(expf)
    }
}

/// One step of the backlight, a hundred times a second, from the level it has towards the one it should have;
/// both in 1023rds. The steps are too small to see, and all the way takes about half a second.
pub fn glide(now: u32, to: u32) -> u32 {
    let step = (now / 24).max(6);
    if to > now { to.min(now + step) } else { to.max(now.saturating_sub(step)) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec::Vec;

    /// The levels, ten a second, while the sensor says what `f` says at each second.
    fn run(e: &mut Eye, from: u32, seconds: u32, f: impl Fn(u32) -> u8) -> Vec<f32> {
        (0..seconds * 10)
            .map(|i| {
                let now = from.wrapping_add(i * 100);
                if i % 10 == 0 {
                    e.see(f(i / 10), now);
                }
                e.step(now);
                e.level().unwrap()
            })
            .collect()
    }
    fn spread(v: &[f32]) -> f32 {
        v.iter().fold(0.0f32, |m, x| m.max(*x)) / v.iter().fold(1e9f32, |m, x| m.min(*x))
    }

    #[test]
    fn a_sensor_that_hops_between_two_steps_does_not_move_the_light() {
        for (a, b) in [(10, 20), (20, 30), (30, 40), (40, 50), (5, 10)] {
            for each in [1, 2, 3, 5, 9, 14] {
                let mut e = Eye::default();
                let v = run(&mut e, 1000, 240, |s| if s / each % 2 == 0 { a } else { b });
                // It may look for its place first.
                let calm = spread(&v[900..]);
                assert!(calm < 1.05, "{a}/{b} every {each} s: {calm}");
                let steps = v.windows(2).map(|w| (w[1] / w[0]).max(w[0] / w[1])).fold(1.0, f32::max);
                assert!(steps < 1.1, "{a}/{b} every {each} s: a jump of {steps}");
            }
        }
    }

    #[test]
    fn a_hand_over_the_sensor_does_nothing() {
        let mut e = Eye::default();
        run(&mut e, 0, 30, |_| 40);
        assert!(spread(&run(&mut e, 30_000, 30, |s| if (5..7).contains(&s) { 1 } else { 40 })) < 1.01);
    }

    #[test]
    fn it_follows_the_real_light_quickly_up_and_slowly_down() {
        let mut e = Eye::default();
        run(&mut e, 0, 30, |_| 10);
        // Out of the tunnel.
        let up = run(&mut e, 30_000, 60, |_| 60);
        assert!(up[45] > 30.0 && up[80] > 45.0 && *up.last().unwrap() > 55.0, "{} {}", up[45], up[80]);
        let down = run(&mut e, 90_000, 60, |_| 10);
        assert!(down[20] > 50.0 && down[60] > 16.0 && down[150] < 18.0 && *down.last().unwrap() < 11.5, "{} {}", down[20], down[150]);
        assert!(down.windows(2).all(|w| w[1] <= w[0] + 0.01), "no wavering on the way");
        // Also one single step, if it stays.
        let one = run(&mut e, 150_000, 60, |_| 20);
        assert!((18.0..21.0).contains(one.last().unwrap()));
        assert!((8.0..9.1).contains(run(&mut e, 210_000, 90, |_| 1).last().unwrap()), "never too dark to read");
    }

    #[test]
    fn the_backlight_glides_and_arrives() {
        for (from, to) in [(0, 1023), (1023, 0), (82, 613), (102, 204), (613, 51), (5, 5)] {
            let (mut l, mut n) = (from, 0);
            while l != to {
                let next = glide(l, to);
                assert!(next.abs_diff(l) <= (l / 24).max(6) && next.abs_diff(to) < l.abs_diff(to));
                (l, n) = (next, n + 1);
            }
            assert!(n <= 80, "{from} to {to}: {n} steps");
        }
        // Where the clock of the unit starts again.
        let mut e = Eye::default();
        run(&mut e, u32::MAX - 5_000, 10, |_| 10);
        assert!(*run(&mut e, 5_000, 60, |_| 50).last().unwrap() > 40.0);
    }
}
