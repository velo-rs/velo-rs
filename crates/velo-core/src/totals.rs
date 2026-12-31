//! What all the saved rides come to: this week, this month, this year and altogether, and which of them stand out. It is worked
//! out from the list of rides whenever the page is open, so it always fits what is there.
use crate::lang::{num, tr};
use crate::online::calendar;
use crate::pages::{head, row, text, two, Act, Kind, Page, Row};
use crate::storage::RideFile;
use crate::story::day_of;
use crate::ui::App;
use crate::units::{span, Units};
use alloc::{format, string::String, vec, vec::Vec};

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Sum {
    pub metres: f64,
    pub ms: u64,
    pub climbed: f64,
    pub rides: u32,
}
/// The first day of each, as rides are named: "2026-07-13". A week begins on Monday.
fn begins(now: u32) -> [(&'static str, String); 3] {
    let day = |t: u32| {
        let (d, m, y) = calendar(t);
        format!("{y}-{m:02}-{d:02}")
    };
    let today = day(now);
    // The first of January 1970 was a Thursday.
    let monday = now.saturating_sub((now / 86_400 + 3) % 7 * 86_400);
    [("Week", day(monday)), ("Month", format!("{}-01", &today[..7])), ("Year", format!("{}-01-01", &today[..4]))]
}
/// The day of a ride where it was ridden: its name says it. Others were copied here under any name.
pub fn day(r: &RideFile) -> String {
    if day_of(&r.name) != r.name {
        return r.name.get(..10).unwrap_or_default().into();
    }
    let (d, m, y) = calendar(r.start);
    format!("{y}-{m:02}-{d:02}")
}
/// `now` is the time where the rider is. As long as nobody knows it, there is only the sum of all.
pub fn sums(rides: &[RideFile], now: Option<u32>) -> Vec<(&'static str, Sum)> {
    let mut v: Vec<_> = now.map(begins).into_iter().flatten().chain([("All", String::new())]).map(|(n, from)| (n, from, Sum::default())).collect();
    for r in rides {
        let day = day(r);
        for (_, _, s) in v.iter_mut().filter(|(_, from, _)| day >= *from) {
            *s = Sum { metres: s.metres + r.metres as f64, ms: s.ms + r.moving_ms as u64, climbed: s.climbed + r.climbed as f64, rides: s.rides + 1 };
        }
    }
    v.into_iter().map(|(n, _, s)| (n, s)).collect()
}
/// The ride that is ahead in each of these. Of two that are equal it is the first one that did it.
pub fn records<'r>(rides: &'r [RideFile], u: &Units) -> Vec<(&'static str, &'r RideFile, String)> {
    let most = |of: fn(&RideFile) -> f32| rides.iter().filter(|r| of(r) > 0.0).max_by(|a, b| of(a).total_cmp(&of(b)).then_with(|| b.start.cmp(&a.start)));
    let mut v = vec![];
    v.extend(most(|r| r.metres).map(|r| ("Longest ride", r, u.length(r.metres))));
    v.extend(most(|r| r.climbed).map(|r| ("Most climbing", r, u.height(r.climbed))));
    v.extend(most(|r| r.moving_ms as f32).map(|r| ("Longest time", r, span(r.moving_ms))));
    v
}
/// Short enough for a narrow column: "4 h 07", and only the hours from a whole day on.
fn hours(ms: u64) -> String {
    let m = ms / 60_000;
    if m < 1440 { format!("{} h {:02}", m / 60, m % 60) } else { format!("{} h", m / 60) }
}
fn metres(up: f64) -> String {
    if up < 99_999.5 { format!("{up:.0}") } else if up < 999_500.0 { format!("{:.0}k", up / 1000.0) } else { format!("{}M", num(up / 1e6, 1)) }
}

impl<'a> App<'a> {
    pub(crate) fn totals_page(&self) -> Vec<Row> {
        let u = self.units();
        let rides = self.storage.as_ref().map_or(&[][..], |s| &s.rides);
        if rides.is_empty() {
            return vec![text("No saved rides.")];
        }
        let now = self.utc().map(|t| t.saturating_add_signed(self.ahead()));
        let mut v = vec![row("", "", Kind::Sum([u.km().into(), tr("Time").into(), say!("Up {}", u.m()), tr("Rides").into()]), Act::None)];
        v.extend(sums(rides, now).into_iter().map(|(name, s)| {
            let km = s.metres / u.long() as f64;
            let km = if km < 999.95 { num(km, 1) } else { format!("{km:.0}") };
            row(name, "", Kind::Sum([km, hours(s.ms), metres(u.up(1.0) as f64 * s.climbed), format!("{}", s.rides)]), Act::None)
        }));
        v.push(head("Records"));
        v.extend(records(rides, &u).into_iter().map(|(name, r, what)| {
            let day = day_of(&r.name);
            two(name, format!("{what}, {}", day.split(',').next().unwrap_or_default()), Page::RideFile(r.name.clone()))
        }));
        v
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::net::NetEvent;
    use crate::nrf::{Button, Press};
    use crate::ui::tests::{free, stored};

    const DAY: u32 = 86_400;
    fn at(y: i32, m: u32, d: u32) -> u32 {
        crate::sun::days(y, m, d) * DAY
    }
    fn ride(name: &str, km: f32, hours: f32, climbed: f32) -> RideFile {
        RideFile { name: name.into(), bytes: 1, start: 0, metres: km * 1000.0, moving_ms: (hours * 3.6e6) as u32, climbed }
    }

    #[test]
    fn every_ride_counts_where_it_belongs() {
        let mut rides = vec![
            ride("2026-07-19 23.59", 10.0, 0.5, 100.0),
            ride("2026-07-13 00.00", 20.0, 1.0, 200.0),
            ride("2026-07-12 23.59", 40.0, 2.0, 400.0),
            ride("2026-07-01 08.00", 80.0, 4.0, 800.0),
            ride("2026-06-30 08.00", 160.0, 8.0, 1600.0),
            ride("2026-01-01 00.01", 320.0, 16.0, 3200.0),
            ride("2025-12-31 23.59", 640.0, 32.0, 6400.0),
        ];
        // One that came by cable: only its file knows when it was.
        rides.push(RideFile { start: at(2026, 7, 14) + 100, ..ride("Morning", 5.0, 0.1, 0.0) });
        let km = |t: Option<u32>| sums(&rides, t).into_iter().map(|(n, s)| (n, libm::round(s.metres / 1000.0) as u32, s.rides)).collect::<Vec<_>>();
        // Sunday evening and Monday morning.
        let all = ("All", 1275, 8);
        assert_eq!(km(Some(at(2026, 7, 19) + DAY - 1)), [("Week", 35, 3), ("Month", 155, 5), ("Year", 635, 7), all]);
        assert_eq!(km(Some(at(2026, 7, 20))), [("Week", 0, 0), ("Month", 155, 5), ("Year", 635, 7), all]);
        // A week that began in the year before.
        assert_eq!(km(Some(at(2026, 1, 1) + 60)), [("Week", 1275, 8), ("Month", 635, 7), ("Year", 635, 7), all]);
        assert_eq!(km(None), [all]);
        let u = Units::default();
        rides.push(RideFile { start: 5, ..ride("2026-07-20 10.00", 640.0, 1.0, 9000.0) });
        let r: Vec<_> = records(&rides, &u).into_iter().map(|(n, r, t)| (n, r.name.as_str(), t)).collect();
        assert_eq!(r, [("Longest ride", "2025-12-31 23.59", "640.0 km".into()), ("Most climbing", "2026-07-20 10.00", "9000 m".into()), ("Longest time", "2025-12-31 23.59", "32:00:00".into())]);
        assert!(records(&[ride("2026-07-20 10.00", 0.0, 0.0, 0.0)], &u).is_empty());
    }

    #[test]
    fn the_columns_hold_what_a_whole_life_comes_to() {
        assert_eq!((hours(59_999), hours(3_600_000), hours(86_340_000), hours(86_400_000)), ("0 h 00".into(), "1 h 00".into(), "23 h 59".into(), "24 h".into()));
        assert_eq!((metres(99_999.4), metres(123_456.0), metres(1_234_567.0)), ("99999".into(), "123k".into(), "1.2M".into()));
        // A hundred and fifty long rides a year for thirty years, in both kinds of units: no column runs into the next.
        for miles in [0, 1] {
            let mut a = free();
            a.set_opt(crate::setup::Opt::Units, miles);
            let mut s = stored();
            s.rides = (0..4500).map(|i| ride(&format!("20{:02}-05-{:02} 08.00", i % 30, i % 28 + 1), 99.9, 4.0, 1999.0)).collect();
            a.on_net(NetEvent::Storage(Some(s)), 0);
            for r in a.rows(&Page::Totals) {
                let Kind::Sum(v) = &r.kind else { continue };
                let mut end = 15 + a.fonts.small.width(&r.label);
                for (x, t) in [92, 146, 188, 226].into_iter().zip(v) {
                    assert!(end + 3 <= x - a.fonts.small.width(t), "{:?} {v:?}", r.label);
                    end = x;
                }
            }
        }
    }

    #[test]
    fn the_totals_and_the_longest_ride_open_with_the_buttons() {
        let mut a = free();
        let mut s = stored();
        s.stock_rides = 0;
        s.rides = vec![ride("2026-07-14 09.31", 30.0, 1.0, 300.0), ride("2026-07-01 08.00", 90.0, 4.0, 800.0)];
        a.on_net(NetEvent::Storage(Some(s)), 0);
        a.open_page(Page::Rides);
        // The latest ride is marked first; the totals are one back.
        assert!(a.marked().unwrap().starts_with("14 Jul"));
        a.on_button(Button::Left, Press::Held, 500);
        a.on_button(Button::Right, Press::Click, 1000);
        assert!(matches!(a.pages.last().unwrap().page, Page::Totals));
        a.on_button(Button::Right, Press::Click, 2000);
        assert!(matches!(&a.pages.last().unwrap().page, Page::RideFile(n) if n == "2026-07-01 08.00"));
    }
}
