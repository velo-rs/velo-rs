//! Time zones: how far the clock is ahead of UTC, with summer time, and which zone a place is in. The rules are part
//! of the program; the borders are on the storage chip, in the file with the web page (see tools/make_zones.py).
use crate::geo::Pt;
use crate::sun::days;
pub use crate::zone_list::ZONES;
use alloc::vec::Vec;

const MAGIC: &[u8] = b"VZON\x01";
/// Unpacked, the borders take some 70 KB.
const MOST: usize = 200 << 10;

/// The rider's zone, as the number in `ZONES`, and whether they chose it themselves.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Choice {
    pub by_hand: bool,
    pub zone: Option<u8>,
}

impl Choice {
    pub fn named(by_hand: bool, name: &str) -> Self {
        let zone = ZONES.iter().position(|z| z.0 == name).map(|i| i as u8);
        Self { by_hand: by_hand && zone.is_some(), zone }
    }
    pub fn name(&self) -> &'static str {
        self.zone.and_then(|z| ZONES.get(z as usize)).map_or("", |z| z.0)
    }
    /// Seconds ahead of UTC at this moment, in seconds since 1970.
    pub fn ahead(&self, at: u32) -> i32 {
        self.zone.and_then(|z| ZONES.get(z as usize)).map_or(0, |z| ahead(z.1, at))
    }
}

/// "UTC+5:30"
pub fn words(ahead: i32) -> alloc::string::String {
    let (sign, m) = (if ahead < 0 { '-' } else { '+' }, ahead.abs() / 60);
    match (m / 60, m % 60) {
        (0, 0) => "UTC".into(),
        (h, 0) => alloc::format!("UTC{sign}{h}"),
        (h, m) => alloc::format!("UTC{sign}{h}:{m:02}"),
    }
}

struct Rule<'a>(&'a [u8]);
impl Rule<'_> {
    fn name(&mut self) {
        let long = self.0.first() == Some(&b'<');
        let n = self.0.iter().position(|c| if long { *c == b'>' } else { !c.is_ascii_alphabetic() }).unwrap_or(self.0.len());
        self.0 = &self.0[(n + long as usize).min(self.0.len())..];
    }
    fn eat(&mut self, c: u8) -> bool {
        let there = self.0.first() == Some(&c);
        self.0 = &self.0[there as usize..];
        there
    }
    fn number(&mut self) -> i32 {
        let mut n = 0;
        while let Some(c) = self.0.first().filter(|c| c.is_ascii_digit()) {
            n = n * 10 + (c - b'0') as i32;
            self.0 = &self.0[1..];
        }
        n
    }
    /// "-5:30", in seconds.
    fn time(&mut self) -> i32 {
        let minus = self.eat(b'-');
        self.eat(b'+');
        let mut t = self.number() * 3600;
        if self.eat(b':') {
            t += self.number() * 60;
        }
        if minus { -t } else { t }
    }
    /// ",M3.5.0/2": a week day of a month, and the time. In seconds since 1970, by the clock on the wall.
    fn moment(&mut self, year: i32) -> i64 {
        self.eat(b',');
        self.eat(b'M');
        let month = self.number() as u32;
        self.eat(b'.');
        let week = self.number();
        self.eat(b'.');
        let day = self.number();
        let first = days(year, month, 1) as i32;
        let next = if month >= 12 { days(year + 1, 1, 1) } else { days(year, month + 1, 1) } as i32;
        // 1 January 1970 was a Thursday.
        let mut d = first + (day - (first + 4)).rem_euclid(7) + (week - 1) * 7;
        while d >= next {
            d -= 7;
        }
        let t = if self.eat(b'/') { self.time() } else { 7200 };
        d as i64 * 86_400 + t as i64
    }
}

fn ahead(rule: &str, at: u32) -> i32 {
    let mut r = Rule(rule.as_bytes());
    r.name();
    let usual = -r.time();
    if r.0.is_empty() {
        return usual;
    }
    r.name();
    let summer = if r.0.first() == Some(&b',') { usual + 3600 } else { -r.time() };
    // The year it is there.
    let day = ((at as i64 + usual as i64).max(0) / 86_400) as u32;
    let mut year = 1970 + (day / 366) as i32;
    while days(year + 1, 1, 1) <= day {
        year += 1;
    }
    let (from, to) = (r.moment(year) - usual as i64, r.moment(year) - summer as i64);
    let t = at as i64;
    // In the south summer is around the turn of the year.
    if if from < to { (from..to).contains(&t) } else { !(to..from).contains(&t) } { summer } else { usual }
}

/// The borders and what comes after them: "VZON" ..., with the length before it.
pub fn split(d: &[u8]) -> (Option<&[u8]>, &[u8]) {
    let it = || {
        let n = u32::from_le_bytes(d.get(..4)?.try_into().ok()?) as usize;
        let z = d.get(4..n.checked_add(4)?)?;
        z.starts_with(MAGIC).then(|| (Some(z), &d[4 + n..]))
    };
    it().unwrap_or((None, d))
}

/// Which zone this place is in. A border may be off by some ten kilometres.
pub fn find(borders: &[u8], p: Pt) -> Option<u8> {
    let d = miniz_oxide::inflate::decompress_to_vec_zlib_with_limit(borders.strip_prefix(MAGIC)?, MOST).ok()?;
    let (lat, lon) = p.to_lat_lon();
    let row = ((lat + 90.0) * 10.0).clamp(0.0, 1799.0) as usize;
    let x = ((lon + 180.0) * 10.0).clamp(0.0, 3599.0) as u16;
    let mut at = &d[..];
    for i in 0..=row {
        let n = u16::from_le_bytes(at.get(..2)?.try_into().ok()?) as usize;
        let runs = at.get(2..2 + n * 3)?;
        if i == row {
            let v: Vec<(u16, u8)> = runs.as_chunks::<3>().0.iter().map(|r| (u16::from_le_bytes([r[0], r[1]]), r[2])).collect();
            // West of the first one it is the last, once around.
            let z = v.iter().rev().find(|r| r.0 <= x).or(v.last())?.1;
            return z.checked_sub(1).filter(|z| (*z as usize) < ZONES.len());
        }
        at = &at[2 + n * 3..];
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(y: i32, m: u32, d: u32, h: u32, min: u32) -> u32 {
        days(y, m, d) * 86_400 + h * 3600 + min * 60
    }
    #[test]
    fn summer_time_begins_and_ends_to_the_minute() {
        let paris = Choice::named(false, "Paris");
        for (t, h) in [((2026, 12, 24, 12, 0), 1), ((2027, 3, 28, 0, 59), 1), ((2027, 3, 28, 1, 0), 2), ((2027, 10, 31, 0, 59), 2), ((2027, 10, 31, 1, 0), 1), ((2027, 1, 1, 0, 0), 1)] {
            assert_eq!(paris.ahead(at(t.0, t.1, t.2, t.3, t.4)), h * 3600, "{t:?}");
        }
        // The other way round in the south, and half hours.
        let sydney = Choice::named(false, "Sydney");
        assert_eq!([1, 7, 12].map(|m| sydney.ahead(at(2027, m, 1, 0, 0)) / 3600), [11, 10, 11]);
        assert_eq!(Choice::named(false, "Kolkata").ahead(0), 19_800);
        assert_eq!(Choice::named(false, "New York").ahead(at(2027, 7, 1, 0, 0)), -4 * 3600);
        assert_eq!([0, 3600, -12_600, 20_700].map(words), ["UTC", "UTC+1", "UTC-3:30", "UTC+5:45"]);
        // All of them can be read, and none is absurd.
        for (i, z) in ZONES.iter().enumerate() {
            let c = Choice { by_hand: true, zone: Some(i as u8) };
            for m in 1..=12 {
                assert!((-12 * 3600..=14 * 3600).contains(&c.ahead(at(2027, m, 15, 0, 0))), "{z:?}");
            }
        }
        assert_eq!(Choice::named(true, "Atlantis"), Choice::default());
    }
    #[test]
    fn a_place_has_its_zone() {
        let b = include_bytes!("../../../tools/zones.bin");
        let mut d = (b.len() as u32).to_le_bytes().to_vec();
        d.extend(b);
        d.extend(b"page");
        let (z, rest) = split(&d);
        assert_eq!((z, rest), (Some(&b[..]), &b"page"[..]));
        assert_eq!(split(b"page only"), (None, &b"page only"[..]));
        let name = |lat, lon| find(b, Pt::from_lat_lon(lat, lon)).map(|z| ZONES[z as usize].0);
        for (lat, lon, n) in [(45.09, 6.07, "Paris"), (46.95, 7.45, "Paris"), (45.46, 9.19, "Paris"), (51.5, -0.12, "London"), (38.72, -9.14, "London"), (40.4, -3.7, "Paris"), (37.98, 23.7, "Athens"),
            (40.7, -74.0, "New York"), (28.6, 77.2, "Kolkata"), (35.7, 139.7, "Tokyo"), (31.2, 121.5, "Beijing"), (-33.9, 151.2, "Sydney")] {
            assert_eq!(name(lat, lon), Some(n), "{lat} {lon}");
        }
        assert!(find(&b[..200], Pt::from_lat_lon(45.0, 6.0)).is_none() && find(b"", Pt::default()).is_none());
    }
}
