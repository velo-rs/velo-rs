//! Distances, heights and times the way the rider wants to read them.
use crate::lang::num;
use alloc::{format, string::String};

const MILE: f32 = 1609.344;
const FOOT: f32 = 0.3048;

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct Units {
    /// Miles, feet and Fahrenheit; else kilometres, metres and Celsius.
    pub miles: bool,
    pub half_day: bool,
}

impl Units {
    /// Metres in a kilometre or a mile.
    pub fn long(&self) -> f32 {
        if self.miles { MILE } else { 1000.0 }
    }
    pub fn km(&self) -> &'static str {
        if self.miles { "mi" } else { "km" }
    }
    pub fn kmh(&self) -> &'static str {
        if self.miles { "mph" } else { "km/h" }
    }
    pub fn m(&self) -> &'static str {
        if self.miles { "ft" } else { "m" }
    }
    /// Metres of height, in metres or feet.
    pub fn up(&self, m: f32) -> f32 {
        if self.miles { m / FOOT } else { m }
    }
    /// Metres a second, as an hour's distance.
    pub fn hourly(&self, mps: f32) -> f32 {
        mps * 3600.0 / self.long()
    }
    pub fn degrees(&self, celsius: f32) -> f32 {
        if self.miles { celsius * 1.8 + 32.0 } else { celsius }
    }

    /// A distance as one says it: near ones to ten metres, far ones to a kilometre.
    pub fn distance(&self, m: f32) -> String {
        if self.miles {
            return match m / MILE {
                d if d < 0.1 => format!("{} ft", libm::roundf(m / FOOT / 50.0) * 50.0),
                d if d < 10.0 => format!("{} mi", num(d, 1)),
                d => format!("{d:.0} mi"),
            };
        }
        if m < 1000.0 {
            // Close up, steps of 10 m are as much as GPS can promise.
            let step = if m < 250.0 { 10.0 } else { 50.0 };
            format!("{} m", libm::roundf(m / step) * step)
        } else if m < 10_000.0 {
            format!("{} km", num(m / 1000.0, 1))
        } else {
            format!("{:.0} km", m / 1000.0)
        }
    }
    /// A length to one decimal: of a route, of a ride.
    pub fn length(&self, m: f32) -> String {
        format!("{} {}", num(m / self.long(), 1), self.km())
    }
    pub fn height(&self, m: f32) -> String {
        format!("{:.0} {}", self.up(m), self.m())
    }
    pub fn speed(&self, mps: f32) -> String {
        format!("{} {}", num(self.hourly(mps), 1), self.kmh())
    }
    /// The time of day, from seconds since midnight.
    pub fn clock(&self, s: u32) -> String {
        let h = s / 3600 % 24;
        let h = if self.half_day { (h + 11) % 12 + 1 } else { h };
        format!("{h}:{:02}", s / 60 % 60)
    }
    /// The text of a choice, which is written in kilometres.
    pub fn choice(&self, t: &str) -> String {
        if self.miles && t.starts_with("Every") { t.replace("Every km", "Every mile").replace("km", "miles") } else { t.into() }
    }
}

/// So many of a hundred, as the language writes it.
pub fn percent(n: impl core::fmt::Display) -> String {
    say!("{}%", n)
}

/// Milliseconds from `then` to `now`, on a clock that begins again after 49 days. Events carry the time at which
/// they happened, so one can be a little older than what has been seen already: that is no time at all, not
/// 49 days.
pub fn passed(now: u32, then: u32) -> u32 {
    (now.wrapping_sub(then) as i32).max(0) as u32
}

/// How long something will take, roughly.
pub fn about(seconds: f32) -> String {
    let m = libm::roundf(seconds.clamp(60.0, 3.5e6) / 60.0) as u32;
    if m < 60 { say!("{} min", m) } else { format!("{} h {:02}", m / 60, m % 60) }
}
/// How long something took: "4:07", and "1:04:07" from an hour on.
pub fn span(ms: u32) -> String {
    let s = ms / 1000;
    if s < 3600 { format!("{}:{:02}", s / 60, s % 60) } else { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn distances_read_naturally() {
        let u = Units::default();
        for (m, t) in [(4.0, "0 m"), (87.0, "90 m"), (640.0, "650 m"), (1449.0, "1.4 km"), (23_600.0, "24 km")] {
            assert_eq!(u.distance(m), t);
        }
        let u = Units { miles: true, half_day: true };
        for (m, t) in [(4.0, "0 ft"), (87.0, "300 ft"), (640.0, "0.4 mi"), (23_600.0, "15 mi")] {
            assert_eq!(u.distance(m), t);
        }
        assert_eq!((u.height(100.0), u.speed(10.0), u.length(5000.0)), ("328 ft".into(), "22.4 mph".into(), "3.1 mi".into()));
        assert_eq!((u.clock(0), u.clock(13 * 3600 + 65), u.degrees(20.0)), ("12:00".into(), "1:01".into(), 68.0));
        assert_eq!((span(247_000), span(3_847_900)), ("4:07".into(), "1:04:07".into()));
    }
}
