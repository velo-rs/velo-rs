//! When the sun rises and sets, to within a minute or two: good enough for lights and for the colours.
use libm::{acos, asin, cos, floor, sin};

const RAD: f64 = core::f64::consts::PI / 180.0;

/// Days since 1 January 1970.
pub fn days(year: i32, month: u32, day: u32) -> u32 {
    let y = if month <= 2 { year - 1 } else { year };
    let (era, m) = (y.div_euclid(400), (month as i32 + 9) % 12);
    let yoe = y - era * 400;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + (153 * m + 2) / 5 + day as i32 - 1;
    (era * 146_097 + doe - 719_468).max(0) as u32
}

/// Sunrise and sunset in seconds of the day, UTC, which may be below 0 or above 86,400 far from Greenwich.
/// `None` where the sun stays up or down all day.
pub fn sun(day: u32, lat: f64, lon: f64) -> Option<(i32, i32)> {
    // The usual short formula: days since noon of 1 January 2000, the sun's place among the stars, then the
    // time at which it crosses the horizon, 0.83 degrees below because of the air.
    let n = day as f64 - 10_957.0 + 0.0008;
    let noon = n - lon / 360.0;
    let g = (357.5291 + 0.985_600_28 * noon) % 360.0;
    let c = 1.9148 * sin(g * RAD) + 0.02 * sin(2.0 * g * RAD) + 0.0003 * sin(3.0 * g * RAD);
    let l = (g + c + 180.0 + 102.9372) % 360.0;
    let transit = noon + 0.0053 * sin(g * RAD) - 0.0069 * sin(2.0 * l * RAD);
    let dec = asin(sin(l * RAD) * sin(23.44 * RAD));
    let h = (sin(-0.833 * RAD) - sin(lat * RAD) * sin(dec)) / (cos(lat * RAD) * cos(dec));
    if !(-1.0..=1.0).contains(&h) {
        return None;
    }
    let half = acos(h) / RAD / 360.0;
    // `transit` counts from noon, the day from midnight.
    let s = |t: f64| floor((t - (day as f64 - 10_957.0) + 0.5) * 86_400.0) as i32;
    Some((s(transit - half), s(transit + half)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_days_and_suns() {
        assert_eq!((days(1970, 1, 1), days(2000, 1, 1), days(2026, 12, 23), days(2024, 2, 29)), (0, 10_957, 20_810, 19_782));
        // Greenwich at midsummer 2026: 3:43 to 20:21 UTC. Innsbruck in midwinter: 6:59 to 15:27.
        let near = |a: i32, h: i32, m: i32| (a - h * 3600 - m * 60).abs() < 180;
        let (r, s) = sun(days(2026, 6, 21), 51.48, 0.0).unwrap();
        assert!(near(r, 3, 43) && near(s, 20, 21), "{r} {s}");
        let (r, s) = sun(days(2026, 12, 21), 47.27, 11.39).unwrap();
        assert!(near(r, 6, 59) && near(s, 15, 27), "{r} {s}");
        // The far north has no sunset in June.
        assert_eq!(sun(days(2026, 6, 21), 70.0, 20.0), None);
        let (r, s) = sun(days(2026, 3, 20), 35.0, 139.0).unwrap();
        assert!(r < 0 && (42_000..45_000).contains(&(s - r)), "{r} {s}");
    }
}
