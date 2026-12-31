//! The ride as it is kept on the storage chip while it goes on: a log that only ever grows, in lines of 26
//! bytes, written there every five seconds. If the battery runs out, all but the last seconds is there, and
//! the ride goes on where it was at the next start. At the end it becomes a FIT file (see `fit`).
use crate::fit::{crc, PAUSE_S};
use crate::geo::Pt;
use crate::ride::{add_or_thin, Lap, Ride, MAX_LAPS, MAX_TRAIL};
use crate::sensors::{Body, Effort};
use crate::training::{seconds, Weighted};
use alloc::vec::Vec;

/// Only a label: a damaged one does not cost the ride, because every line speaks for itself.
pub const HEAD: &[u8; 8] = b"VLOG\x01\0\0\0";
/// The last two bytes are a checksum: one damaged line must not spoil the rest.
pub const LINE: usize = 26;
const NO_HEIGHT: u16 = 0xffff;
const NO_DEGREES: i8 = 0x7f;
const NO_BEAT: u8 = 0xff;
const NO_WATTS: u16 = 0xffff;

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Point {
    /// Unix time.
    pub at: u32,
    pub pos: Pt,
    pub mps: f32,
    pub height: Option<f32>,
    pub celsius: Option<i8>,
    /// Metres since the start.
    pub metres: f32,
    pub body: Body,
}

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Totals {
    pub at: u32,
    pub lap: Lap,
    pub descended: f32,
    pub elapsed_ms: u32,
}

/// What a log amounts to. A long day has more points than fit in memory next to the maps, so they are only
/// passed on, one at a time: `take` gives back every point that counts.
#[derive(Clone, PartialEq, Debug)]
pub struct Log {
    /// There is something in it: at least that a ride has been started.
    pub begun: bool,
    pub first: Option<Point>,
    pub last: Option<Point>,
    pub points: u32,
    /// How often the ride stood still.
    pub pauses: u32,
    pub laps: Vec<Totals>,
    /// The highest speed since the last lap, and the highest place.
    pub fastest: f32,
    pub highest: Option<f32>,
    pub totals: Totals,
    /// The way, coarse enough to be drawn.
    pub trail: Vec<Pt>,
    /// Metres between two points of it.
    apart: f32,
    /// What the line before this one says about the body, and when that was.
    body: (u32, Body),
    /// Of every lap that is over, and of the present one.
    pub efforts: Vec<Effort>,
    pub effort: Effort,
    pub weighted: Weighted,
}
impl Default for Log {
    fn default() -> Self {
        Self { begun: false, first: None, last: None, points: 0, pauses: 0, laps: Vec::new(), fastest: 0.0, highest: None, totals: Totals::default(), trail: Vec::new(), apart: 8.0, body: Default::default(), efforts: Vec::new(), effort: Effort::default(), weighted: Weighted::default() }
    }
}

fn line(kind: u8, degrees: i8, a: u16, b: u16, c: u16, words: [u32; 4]) -> [u8; LINE] {
    let mut o = [0; LINE];
    (o[0], o[1]) = (kind, degrees as u8);
    for (i, v) in [a, b, c].into_iter().enumerate() {
        o[2 + i * 2..4 + i * 2].copy_from_slice(&v.to_le_bytes());
    }
    for (i, v) in words.into_iter().enumerate() {
        o[8 + i * 4..12 + i * 4].copy_from_slice(&v.to_le_bytes());
    }
    let c = crc(&o[..LINE - 2]);
    o[LINE - 2..].copy_from_slice(&c.to_le_bytes());
    o
}

pub fn point(p: &Point) -> [u8; LINE] {
    let h = p.height.map_or(NO_HEIGHT, |h| ((h + 500.0) * 5.0).clamp(0.0, 65534.0) as u16);
    line(1, p.celsius.unwrap_or(NO_DEGREES), (p.mps * 1000.0).clamp(0.0, 65534.0) as u16, h, 0, [p.at, p.pos.x as u32, p.pos.y as u32, (p.metres * 100.0) as u32])
}
/// Stands before the point of the same time, if there are any sensors.
pub fn body(at: u32, b: &Body) -> Option<[u8; LINE]> {
    b.any().then(|| line(4, b.heart.unwrap_or(NO_BEAT) as i8, b.cadence.unwrap_or(NO_BEAT) as u16, b.watts.unwrap_or(NO_WATTS), 0, [at, 0, 0, 0]))
}
fn sums(kind: u8, t: &Totals) -> [u8; LINE] {
    let small = |v: f32, k: f32| (v * k).clamp(0.0, 65534.0) as u16;
    line(kind, 0, small(t.lap.fastest, 1000.0), small(t.lap.climbed, 1.0), small(t.descended, 1.0), [t.at, (t.lap.metres * 100.0) as u32, t.lap.moving_ms, t.elapsed_ms])
}
pub fn lap(at: u32, l: Lap) -> [u8; LINE] {
    sums(2, &Totals { at, lap: l, descended: 0.0, elapsed_ms: l.moving_ms })
}
pub fn totals(at: u32, r: &Ride) -> [u8; LINE] {
    sums(3, &Totals { at, lap: r.total(), descended: r.descended, elapsed_ms: r.elapsed_ms })
}

impl Log {
    /// The next line. One that is damaged, empty or cut short is left out.
    pub fn take(&mut self, l: &[u8]) -> Option<Point> {
        if l.len() != LINE || crc(&l[..LINE - 2]).to_le_bytes() != l[LINE - 2..] {
            return None;
        }
        let half = |i: usize| u16::from_le_bytes([l[2 + i * 2], l[3 + i * 2]]);
        let word = |i: usize| u32::from_le_bytes([l[8 + i * 4], l[9 + i * 4], l[10 + i * 4], l[11 + i * 4]]);
        let sums = || Totals {
            at: word(0),
            lap: Lap { metres: word(1) as f32 / 100.0, moving_ms: word(2), climbed: half(1) as f32, fastest: half(0) as f32 / 1000.0 },
            descended: half(2) as f32,
            elapsed_ms: word(3),
        };
        self.begun |= (1..=4).contains(&l[0]);
        match l[0] {
            1 => {
                let p = Point {
                    at: word(0),
                    pos: Pt::new(word(1) as i32, word(2) as i32),
                    mps: half(0) as f32 / 1000.0,
                    height: Some(half(1)).filter(|h| *h != NO_HEIGHT).map(|h| h as f32 / 5.0 - 500.0),
                    celsius: Some(l[1] as i8).filter(|d| *d != NO_DEGREES),
                    metres: word(3) as f32 / 100.0,
                    body: if self.body.0 == word(0) { self.body.1 } else { Body::default() },
                };
                // Times that run backwards are not from one ride.
                if !p.pos.in_world() || self.last.is_some_and(|b| p.at <= b.at) {
                    return None;
                }
                self.add(p);
                return Some(p);
            }
            // Lines that were written only in part come again as a whole.
            2 if self.laps.len() < MAX_LAPS && self.laps.last() != Some(&sums()) => {
                self.laps.push(sums());
                self.efforts.push(core::mem::take(&mut self.effort));
                self.fastest = 0.0;
            }
            3 => self.totals = sums(),
            4 => {
                let beat = |v: u8| Some(v).filter(|v| *v != NO_BEAT);
                self.body = (word(0), Body { heart: beat(l[1]), cadence: beat(half(0) as u8), watts: Some(half(1)).filter(|w| *w != NO_WATTS) });
            }
            // Left empty by the file system, or from a later version.
            _ => {}
        }
        None
    }
    fn add(&mut self, p: Point) {
        self.first.get_or_insert(p);
        self.pauses += self.last.is_some_and(|b| p.at - b.at > PAUSE_S) as u32;
        self.points += 1;
        self.effort.add(&p.body);
        self.weighted.add(p.body.watts, seconds(p.at, self.last.map(|b| b.at)));
        self.fastest = self.fastest.max(p.mps);
        self.highest = p.height.map(|h| self.highest.map_or(h, |o| o.max(h))).or(self.highest);
        self.last = Some(p);
        let far = self.trail.last().is_none_or(|t| t.units_to(p.pos) * p.pos.metres_per_unit() > self.apart);
        if far && add_or_thin(&mut self.trail, p.pos, MAX_TRAIL) {
            self.apart *= 2.0;
        }
    }
    /// After the last line: what came after the last totals counts as well.
    pub fn finish(mut self) -> Log {
        if let (Some(a), Some(p)) = (self.first, self.last) {
            let t = &mut self.totals;
            if t.at < p.at {
                let more = (p.at - t.at.max(a.at)).saturating_mul(1000);
                t.elapsed_ms = t.elapsed_ms.saturating_add(more);
                t.lap.moving_ms = t.lap.moving_ms.saturating_add(more);
                (t.at, t.lap.metres) = (p.at, p.metres.max(t.lap.metres));
            }
        }
        self
    }
    pub fn whole_effort(&self) -> Effort {
        self.efforts.iter().fold(self.effort, |a, b| a.and(*b))
    }
    /// All of a log that is in memory, with its points.
    pub fn decode(d: &[u8]) -> Option<(Log, Vec<Point>)> {
        let mut o = Log::default();
        let p = d.get(HEAD.len()..)?.chunks(LINE).filter_map(|l| o.take(l)).collect();
        Some((o.finish(), p))
    }
}

/// A ride that a restart has interrupted, ready to go on.
#[derive(Clone, PartialEq, Debug)]
pub struct Unfinished {
    /// Unix time of the first recorded position, if there was one.
    pub start: Option<u32>,
    /// Unix time of the last thing known of it.
    pub at: u32,
    pub total: Totals,
    pub laps: Vec<Lap>,
    pub trail: Vec<Pt>,
    /// Metres between two points of it.
    pub apart: f32,
    pub highest: Option<f32>,
    pub effort: Effort,
    /// Of the present lap.
    pub lap_effort: Effort,
    pub weighted: Weighted,
}
impl Unfinished {
    /// One that was started and has not moved yet goes on as well.
    pub fn new(l: Log) -> Option<Self> {
        l.begun.then(|| Self { start: l.first.map(|p| p.at), at: l.totals.at, total: l.totals, laps: l.laps.iter().map(|t| t.lap).collect(), effort: l.whole_effort(), lap_effort: l.effort, weighted: l.weighted, apart: l.apart, highest: l.highest, trail: l.trail })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_log_comes_back_even_if_cut_short() {
        let o = Pt::from_lat_lon(47.0, 8.0);
        let mut d = HEAD.to_vec();
        let mut ride = Ride::default();
        for i in 0..100u32 {
            let p = Point { at: 1000 + i, pos: Pt::new(o.x + i as i32 * 200, o.y), mps: 7.5, height: Some(431.2), celsius: Some(-3), metres: i as f32 * 7.5, ..Default::default() };
            d.extend(point(&p));
            if i == 40 {
                d.extend(lap(1040, Lap { metres: 300.0, moving_ms: 40_000, climbed: 12.0, fastest: 9.0 }));
            }
            if i == 60 {
                (ride.metres, ride.moving_ms, ride.elapsed_ms, ride.climbed) = (450.0, 60_000, 65_000, 12.0);
                d.extend(totals(1060, &ride));
            }
        }
        let (l, p) = Log::decode(&d).unwrap();
        assert_eq!((p.len(), l.points, l.laps.len(), l.laps[0].lap.climbed), (100, 100, 1, 12.0));
        assert_eq!((p[3].height, p[3].celsius, p[3].mps), (Some(431.2), Some(-3), 7.5));
        // What came after the last totals counts as well.
        assert_eq!((l.totals.at, l.totals.lap.metres, l.totals.lap.moving_ms, l.totals.elapsed_ms), (1099, 742.5, 99_000, 104_000));
        for n in 0..d.len() {
            if let Some((l, _)) = Log::decode(&d[..n]) {
                assert!(l.points <= 100);
                let _ = Unfinished::new(l);
            }
        }
        // Any one byte wrong costs one line, not the ride.
        for i in 0..d.len() {
            let mut bad = d.clone();
            bad[i] ^= 0x55;
            let b = Log::decode(&bad).unwrap().0;
            assert!(b.points >= 99 && b.points as usize + b.laps.len() >= 100 && b.totals.lap.metres > 730.0, "byte {i}");
        }
        d.extend([0; 500]);
        assert_eq!(Log::decode(&d).unwrap().0, l);
        let u = Unfinished::new(l).unwrap();
        assert!(u.trail.len() > 20 && u.laps.len() == 1 && u.at == 1099);
        assert!(Log::decode(b"short").is_none() && Log::decode(b"").is_none());
        // Going on: the present lap is what is not in the laps that are over.
        let mut r = Ride::default();
        r.go_on(u.total.lap, u.total.descended, u.total.elapsed_ms, u.laps, u.trail, u.apart);
        assert_eq!((r.metres, r.lap().metres, r.laps.len()), (742.5, 442.5, 1));
    }
}
