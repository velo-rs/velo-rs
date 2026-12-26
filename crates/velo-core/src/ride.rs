//! This ride: how far, how long, how much climbing, its laps, and the way ridden so far.
use crate::units::passed;
use crate::geo::Pt;
use crate::nmea::Fix;
use crate::sensors::{Body, Effort};
use alloc::{collections::VecDeque, vec::Vec};

/// Slower than this is standing.
pub const MOVING_MPS: f32 = 3.0 / 3.6;
/// Faster than this is riding: nobody walks like that beside the bike.
pub const RIDING_MPS: f32 = 2.5;
pub(crate) const MAX_TRAIL: usize = 20_000;
/// Leaves out every other one.
pub(crate) fn halve<T>(v: &mut Vec<T>) {
    let mut i = 0;
    v.retain(|_| {
        i += 1;
        i % 2 == 1
    });
}
/// One more point of a line that is as long as the ride. When it has too many of them, or there is no memory for more, every
/// other one still shows the way. Says whether it came to that.
pub(crate) fn add_or_thin(v: &mut Vec<Pt>, p: Pt, most: usize) -> bool {
    let thin = v.len() >= most || crate::memory::room(v, 1).is_err();
    if thin {
        halve(v);
    }
    if v.len() < v.capacity() {
        v.push(p);
    }
    thin
}
/// One every kilometre for more than a thousand of them.
pub(crate) const MAX_LAPS: usize = 1200;
/// The graphs show the last twenty minutes: one value every four seconds.
pub(crate) const SAMPLE_MS: u32 = 4_000;
pub(crate) const SAMPLES: usize = 300;

/// Totals of a stretch.
#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub struct Lap {
    pub metres: f32,
    pub moving_ms: u32,
    pub climbed: f32,
    pub fastest: f32,
}
impl Lap {
    pub fn average(&self) -> f32 {
        self.metres / (self.moving_ms as f32 / 1000.0).max(1.0)
    }
}

/// A ride counts from the moment it is started until it is finished, except while it is paused by hand.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Stage {
    /// Not begun: it is up to the rider.
    Waiting,
    #[default]
    Going,
    Paused,
}

/// What is ridden while the unit itself has paused the ride, because the control centre is open. It counts once the ride
/// goes on: neither a look at a switch nor a drop of rain that opens it may cost a part of the ride.
#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub struct Aside {
    metres: f32,
    moving_ms: u32,
    elapsed_ms: u32,
}

/// What the graphs show, at one moment.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Sample {
    pub mps: f32,
    pub height: Option<f32>,
    pub body: Body,
}

#[derive(Clone, Default)]
pub struct Ride {
    pub metres: f32,
    /// What was too little to change `metres`: after some hundred kilometres that is centimetres every second.
    rest: f32,
    pub moving_ms: u32,
    /// Metres a second.
    pub fastest: f32,
    /// Metres of climbing.
    pub climbed: f32,
    pub trail: Vec<Pt>,
    /// Metres between two points of the trail; doubled when it becomes too long.
    apart: f32,
    last: Option<u32>,
    /// Height above sea level: the pressure sensor follows every rise, the satellites say where zero is.
    pub height: Option<f32>,
    pressure_height: Option<f32>,
    /// The last height used for the climbing: when, how high, and whether from the pressure.
    level: Option<(u32, f32, bool)>,
    offset: Option<f32>,
    /// Lowest point since the last climb was counted.
    low: Option<f32>,
    /// Distance and height of the last stretch, for the gradient.
    recent: VecDeque<(f32, f32)>,
    pub descended: f32,
    /// Highest point since the last descent was counted.
    high: Option<f32>,
    pub highest: Option<f32>,
    /// Since the first movement, with every stop; not while paused by hand.
    pub elapsed_ms: u32,
    pub stage: Stage,
    /// Paused by the unit, not by hand.
    pub aside: Option<Aside>,
    /// Heart, cadence and power now, and what they amount to so far.
    pub body: Body,
    pub effort: Effort,
    /// Standing, or slower than what counts as riding.
    pub standing: bool,
    /// Laps that are over, and the totals when the present one began.
    pub laps: Vec<Lap>,
    began: Lap,
    lap_fastest: f32,
    /// When, and how high, over the last minute: for the metres an hour.
    rise: VecDeque<(u32, f32)>,
    pub samples: VecDeque<Sample>,
    sampled: Option<u32>,
}

impl Ride {
    /// Pascals from the pressure sensor.
    pub fn on_pressure(&mut self, p: f32) {
        if (30_000.0..110_000.0).contains(&p) {
            let h = 44_330.0 * (1.0 - libm::powf(p / 101_325.0, 0.190_263));
            self.pressure_height = Some(self.pressure_height.map_or(h, |o| o + (h - o) * 0.4));
        }
    }

    /// The totals so far, as if the ride were one lap.
    pub fn total(&self) -> Lap {
        Lap { metres: self.metres, moving_ms: self.moving_ms, climbed: self.climbed, fastest: self.fastest }
    }
    /// The present lap.
    pub fn lap(&self) -> Lap {
        let b = &self.began;
        Lap { metres: self.metres - b.metres, moving_ms: self.moving_ms - b.moving_ms, climbed: self.climbed - b.climbed, fastest: self.lap_fastest }
    }
    /// Ends the lap and begins the next one. `None` if there was nothing to end.
    pub fn end_lap(&mut self) -> Option<Lap> {
        let l = self.lap();
        if l.metres < 10.0 || self.laps.len() >= MAX_LAPS {
            return None;
        }
        self.laps.push(l);
        self.began = self.total();
        self.lap_fastest = 0.0;
        Some(l)
    }
    fn add_metres(&mut self, m: f32) {
        let (was, m) = (self.metres, m + self.rest);
        self.metres += m;
        self.rest = m - (self.metres - was);
    }
    /// It is on the way, whether or not the unit has paused it for a moment.
    pub fn on(&self) -> bool {
        self.stage == Stage::Going || self.aside.is_some()
    }
    /// The unit pauses it for a moment. Says whether there was anything to pause.
    pub fn hold(&mut self) -> bool {
        let going = self.stage == Stage::Going;
        if going {
            (self.stage, self.aside) = (Stage::Paused, Some(Aside::default()));
        }
        going
    }
    /// It goes on, whoever has paused it.
    pub fn resume(&mut self) {
        self.stage = Stage::Going;
        if let Some(a) = self.aside.take() {
            self.add_metres(a.metres);
            self.moving_ms += a.moving_ms;
            self.elapsed_ms += a.elapsed_ms;
        }
    }
    /// Takes over the totals of a ride that a restart has interrupted. `apart` is the distance between the points of its trail.
    pub fn go_on(&mut self, before: Lap, descended: f32, elapsed_ms: u32, laps: Vec<Lap>, trail: Vec<Pt>, apart: f32) {
        self.apart = self.apart.max(apart);
        (self.metres, self.moving_ms, self.climbed, self.fastest) = (before.metres, before.moving_ms, before.climbed, before.fastest);
        (self.descended, self.elapsed_ms, self.trail) = (descended, elapsed_ms, trail);
        let sum = |f: fn(&Lap) -> f32| laps.iter().map(f).sum::<f32>();
        self.began = Lap { metres: sum(|l| l.metres), climbed: sum(|l| l.climbed), moving_ms: laps.iter().map(|l| l.moving_ms).sum::<u32>().min(self.moving_ms), fastest: 0.0 };
        self.laps = laps;
    }

    /// `slowest` is the speed below which it is not riding, in metres a second.
    pub fn on_fix(&mut self, f: &Fix, now: u32, slowest: f32) {
        if let (Some(p), Some(g)) = (self.pressure_height, f.alt_m) {
            // At once the first time, then slowly: weather moves the pressure, trees and walls the satellites.
            let o = self.offset.get_or_insert(g - p);
            *o += (g - p - *o) * 0.01;
        }
        self.height = match (self.pressure_height, self.offset) {
            (Some(p), o) => Some(p + o.unwrap_or(0.0)),
            _ => f.alt_m.map(|g| self.height.filter(|h| (g - h).abs() < 40.0).map_or(g, |h| h + (g - h) * 0.2)),
        };
        let Some(pos) = f.pos else { return };
        let gap = self.last.replace(now).map_or(0, |l| passed(now, l));
        // A gap in the reception is bridged, but not a pause in a tunnel or a café.
        let dt = gap.min(5000);
        if let Some(a) = &mut self.aside {
            if self.metres > 0.0 {
                a.elapsed_ms += gap;
            }
            if f.speed_mps > RIDING_MPS {
                a.metres += f.speed_mps * dt as f32 / 1000.0;
                a.moving_ms += dt;
            }
            return;
        }
        if self.stage != Stage::Going {
            // Whatever is done meanwhile is not part of the ride: no climbing, no jump at the end of it.
            (self.level, self.low, self.high) = (None, None, None);
            self.recent.clear();
            self.rise.clear();
            return;
        }
        if self.metres > 0.0 || f.speed_mps >= slowest.max(0.2) {
            self.elapsed_ms += gap;
        }
        if self.sampled.is_none_or(|t| passed(now, t) >= SAMPLE_MS) {
            self.sampled = Some(now);
            if self.samples.len() == SAMPLES {
                self.samples.pop_front();
            }
            self.samples.push_back(Sample { mps: f.speed_mps, height: self.height, body: self.body });
        }
        self.standing = f.speed_mps < slowest.max(0.2);
        if self.standing {
            return;
        }
        self.effort.add(&self.body);
        self.lap_fastest = self.lap_fastest.max(f.speed_mps);
        self.add_metres(f.speed_mps * dt as f32 / 1000.0);
        self.moving_ms += dt;
        self.fastest = self.fastest.max(f.speed_mps);
        self.climb(now);
        self.apart = self.apart.max(8.0);
        let far = self.trail.last().is_none_or(|l| l.units_to(pos) * pos.metres_per_unit() > self.apart);
        if far && add_or_thin(&mut self.trail, pos, MAX_TRAIL) {
            self.apart *= 2.0;
        }
    }

    fn climb(&mut self, now: u32) {
        // For the climbing the pressure alone, without the slow correction, which would add up.
        let Some(h) = self.pressure_height.or(self.height) else { return };
        let pressure = self.pressure_height.is_some();
        let noise = if pressure { 2.0 } else { 6.0 };
        // Nobody rides up faster than this. It is the satellites finding their feet, or the change from their
        // height to that of the pressure, which can be 200 m apart: go on from there without counting it.
        let jump = self.level.replace((now, h, pressure)).is_some_and(|(t, o, p)| p != pressure || (h - o).abs() > 10.0 + passed(now, t) as f32 * 0.004);
        if jump {
            self.low = None;
            self.high = None;
            self.recent.clear();
            self.rise.clear();
        }
        self.highest = self.height.map(|n| self.highest.map_or(n, |o| o.max(n)));
        self.rise.push_back((now, h));
        while self.rise.len() > 2 && passed(now, self.rise[1].0) > 60_000 {
            self.rise.pop_front();
        }
        let high = self.high.get_or_insert(h);
        if h > *high {
            *high = h;
        } else if *high - h > noise {
            self.descended += *high - h;
            *high = h;
        }
        let low = self.low.get_or_insert(h);
        if h < *low {
            *low = h;
        } else if h - *low > noise {
            self.climbed += h - *low;
            *low = h;
        }
        self.recent.push_back((self.metres, h));
        while self.recent.len() > 2 && self.metres - self.recent[1].0 > 80.0 {
            self.recent.pop_front();
        }
    }

    /// Percent, over the last 80 metres.
    pub fn grade(&self) -> Option<f32> {
        let (a, b) = (self.recent.front()?, self.recent.back()?);
        (b.0 - a.0 > 40.0).then(|| ((b.1 - a.1) / (b.0 - a.0) * 100.0).clamp(-40.0, 40.0))
    }
    /// Metres of climbing an hour, over the last minute.
    pub fn climbing_speed(&self) -> Option<f32> {
        let (a, b) = (self.rise.front()?, self.rise.back()?);
        let ms = b.0.wrapping_sub(a.0);
        (ms > 20_000).then(|| ((b.1 - a.1) * 3_600_000.0 / ms as f32).max(0.0))
    }
    /// Metres a second while moving.
    pub fn average(&self) -> f32 {
        self.metres / (self.moving_ms as f32 / 1000.0).max(1.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn totals_of_a_hilly_ride_with_a_pause() {
        let o = Pt::from_lat_lon(45.0, 6.0);
        let k = o.metres_per_unit();
        for barometer in [true, false] {
            let mut r = Ride::default();
            let (mut d, mut h) = (0.0f32, 500.0f32);
            for t in 0..1000u32 {
                // Ten minutes up at 6 %, a pause, then down again.
                let v = if (600..700).contains(&t) { 0.0 } else { 5.0 };
                d += v;
                h += v * if t < 600 { 0.06 } else { -0.06 };
                if barometer {
                    // The pressure sensor is 30 m off.
                    r.on_pressure(101_325.0 * libm::powf(1.0 - (h - 30.0) / 44_330.0, 5.255_88));
                }
                let wobble = (t % 7) as f32 - 3.0;
                r.on_fix(&Fix { pos: Some(Pt::new(o.x + (d / k) as i32, o.y)), speed_mps: v, alt_m: Some(h + wobble), ..Fix::default() }, t * 1000, MOVING_MPS);
                if t == 500 {
                    assert!((r.grade().unwrap() - 6.0).abs() < if barometer { 0.4 } else { 3.0 }, "{:?}", r.grade());
                    assert!((r.height.unwrap() - h).abs() < 6.0);
                }
            }
            assert!((r.metres - 4500.0).abs() < 10.0 && r.moving_ms == 899_000, "{} {}", r.metres, r.moving_ms);
            assert!((r.climbed - 180.0).abs() < if barometer { 4.0 } else { 25.0 }, "{}", r.climbed);
            assert!((r.descended - 90.0).abs() < if barometer { 6.0 } else { 25.0 } && r.elapsed_ms > 990_000, "{} {}", r.descended, r.elapsed_ms);
            assert!((r.average() - 5.0).abs() < 0.05 && (450..600).contains(&r.trail.len()), "{}", r.trail.len());
        }
    }

    #[test]
    fn a_jump_in_height_is_no_climbing() {
        let o = Pt::from_lat_lon(45.0, 6.0);
        let at = |t: u32, h: f32| Fix { pos: Some(Pt::new(o.x + t as i32 * 50, o.y)), speed_mps: 8.0, alt_m: Some(h), ..Fix::default() };
        // The satellites are 200 m off for the first minute.
        let mut r = Ride::default();
        (0..300).for_each(|t| r.on_fix(&at(t, if t < 60 { 520.0 } else { 720.0 }), t * 1000, MOVING_MPS));
        assert!(r.climbed == 0.0 && r.height == Some(720.0), "{} {:?}", r.climbed, r.height);
        // The pressure sensor starts late, and says 150 m more.
        let mut r = Ride::default();
        for t in 0..300 {
            if t >= 60 {
                r.on_pressure(101_325.0 * libm::powf(1.0 - 670.0 / 44_330.0, 5.255_88));
            }
            r.on_fix(&at(t, 520.0), t * 1000, MOVING_MPS);
        }
        assert!(r.climbed == 0.0, "{}", r.climbed);
        // Two minutes without reception on a climb of 10 % do count.
        let mut r = Ride::default();
        for t in (0..100).chain(220..300u32) {
            r.on_fix(&at(t, 520.0 + t as f32 * 0.4), t * 1000, MOVING_MPS);
        }
        assert!((r.climbed - 119.0).abs() < 12.0, "{}", r.climbed);
    }

    #[test]
    fn laps_pauses_and_going_on_after_a_restart() {
        let o = Pt::from_lat_lon(45.0, 6.0);
        let mut r = Ride::default();
        let ride = |r: &mut Ride, from: u32, to: u32, v: f32| {
            (from..to).for_each(|t| r.on_fix(&Fix { pos: Some(Pt::new(o.x + t as i32 * 50, o.y)), speed_mps: v, alt_m: Some(500.0), ..Fix::default() }, t * 1000, MOVING_MPS));
        };
        ride(&mut r, 0, 101, 5.0);
        assert!(r.end_lap().is_some_and(|l| l.metres == 500.0 && l.moving_ms == 100_000 && l.fastest == 5.0));
        assert_eq!(r.end_lap(), None, "pressed twice");
        ride(&mut r, 101, 151, 8.0);
        assert!((r.lap().metres, r.lap().fastest, r.lap().average()) == (400.0, 8.0, 8.0));
        r.stage = Stage::Paused;
        ride(&mut r, 151, 300, 8.0);
        r.stage = Stage::Going;
        ride(&mut r, 300, 310, 8.0);
        assert!(r.metres == 980.0 && r.lap().metres == 480.0 && r.elapsed_ms == 160_000, "{} {}", r.metres, r.elapsed_ms);
        let mut n = Ride::default();
        n.go_on(r.total(), r.descended, r.elapsed_ms, r.laps.clone(), r.trail.clone(), 8.0);
        ride(&mut n, 1000, 1011, 8.0);
        assert!(n.metres == 1060.0 && n.lap().metres == 560.0 && n.laps.len() == 1 && n.trail.len() > r.trail.len(), "{} {}", n.metres, n.lap().metres);
    }

    #[test]
    fn a_very_long_trail_is_thinned() {
        let mut r = Ride::default();
        for t in 0..60_000 {
            r.on_fix(&Fix { pos: Some(Pt::new(500_000_000 + t * 400, 400_000_000)), speed_mps: 9.0, ..Fix::default() }, t as u32 * 1000, MOVING_MPS);
        }
        assert!(r.trail.len() <= MAX_TRAIL && r.trail.len() > MAX_TRAIL / 3);
    }
}
