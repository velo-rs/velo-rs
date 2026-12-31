//! Where the battery goes. The unit has no meter for the current, only a gauge that tells the charge in whole percent
//! and the voltage. So the consumption is what the charge falls by over time, and next to it is written what was on
//! meanwhile: the light, the radios, the processor. A line every few minutes goes into a file, which outlives restarts.
use crate::lang::{num, sense};
use crate::net::{Request, Wifi};
use crate::pages::{go, head, info, text, Page, Row};
use crate::setup::Opt;
use crate::ui::App;
use crate::units::{passed, percent};
use alloc::{format, string::String, vec::Vec};
use core::fmt::Write;

/// How long one line of the file is about.
const PIECE_MS: u32 = 300_000;
/// Shorter ones say nothing.
const LEAST_MS: u32 = 45_000;
/// How many of them are kept in memory: two days.
pub const KEPT: usize = 576;
/// What the file begins with.
pub const HEAD: &str = "time,seconds,from,to,millivolts,charging,light,wifi,bluetooth,busy\n";
/// The consumption right now is judged by the last hour and a half.
const NOW_S: u32 = 5_400;
/// From a time this long, and a fall of so many percent, something can be said.
const SURE: (u32, u32) = (1_800, 3);

/// A few minutes of the battery's life.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Piece {
    /// When it ended, as Unix time; 0 if the unit did not know.
    pub at: u32,
    pub secs: u32,
    /// The charge at its beginning and at its end, in percent.
    pub from: u8,
    pub to: u8,
    pub millivolts: u16,
    pub charging: bool,
    /// The backlight on average, and how much of the time the radios were on and the processor was at work: in percent.
    pub light: u8,
    pub wifi: u8,
    pub bluetooth: u8,
    pub busy: u8,
}
impl Piece {
    pub fn line(&self) -> String {
        format!("{},{},{},{},{},{},{},{},{},{}\n", self.at, self.secs, self.from, self.to, self.millivolts, self.charging as u8, self.light, self.wifi, self.bluetooth, self.busy)
    }
    /// Reads a line; nothing for the first one, and for one that was cut off by a restart.
    pub fn read(l: &str) -> Option<Piece> {
        let mut v = l.trim().split(',').map(|x| x.parse::<u32>().ok());
        let mut n = || v.next().flatten();
        let p = Piece { at: n()?, secs: n()?, from: n()?.try_into().ok()?, to: n()?.try_into().ok()?, millivolts: n()?.try_into().ok()?, charging: n()? != 0, light: n()?.try_into().ok()?, wifi: n()?.try_into().ok()?, bluetooth: n()?.try_into().ok()?, busy: n()?.try_into().ok()? };
        (v.next().is_none() && p.secs < 86_400 && p.from <= 100 && p.to <= 100).then_some(p)
    }
    fn fell(&self) -> u32 {
        self.from.saturating_sub(self.to) as u32
    }
}

/// What is on just now: the backlight in percent, and the two radios.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Use {
    pub light: u8,
    pub wifi: bool,
    pub bluetooth: bool,
}

/// The piece that is being lived through. The sums are percent times milliseconds.
#[derive(Clone, Copy, Debug)]
struct Open {
    since: u32,
    last: u32,
    from: u8,
    charging: bool,
    light: u64,
    wifi: u64,
    bluetooth: u64,
    busy_us: u64,
}
impl Open {
    fn new(now: u32, b: (u8, bool)) -> Self {
        Open { since: now, last: now, from: b.0, charging: b.1, light: 0, wifi: 0, bluetooth: 0, busy_us: 0 }
    }
}

#[derive(Default)]
pub struct Power {
    /// The newest is the last.
    pub history: Vec<Piece>,
    pub millivolts: u16,
    open: Option<Open>,
    /// The charge now, and the seconds it has lasted since it was first known, on the battery.
    percent: u8,
    /// Every step of the gauge on the battery: seconds, and what it says since then.
    steps: Vec<(u32, u8)>,
    seconds: u32,
    /// Milliseconds that do not make a second yet.
    rest: u32,
}

/// Percent an hour.
fn rate(secs: u32, fell: u32) -> f32 {
    fell as f32 * 3600.0 / secs.max(1) as f32
}

impl Power {
    /// How long the processor has worked since the last call.
    pub fn busy(&mut self, us: u32) {
        if let Some(o) = &mut self.open {
            o.busy_us += us as u64;
        }
    }
    /// Often. Returns a piece when one is complete.
    pub fn step(&mut self, now: u32, at: u32, battery: (u8, bool), u: Use) -> Option<Piece> {
        let o = self.open.get_or_insert(Open::new(now, battery));
        let ms = passed(now, o.last);
        o.last = now;
        o.light += u.light as u64 * ms as u64;
        o.wifi += u.wifi as u64 * 100 * ms as u64;
        o.bluetooth += u.bluetooth as u64 * 100 * ms as u64;
        let turned = o.charging != battery.1;
        if battery.1 || turned {
            // What was before says nothing about what comes.
            self.steps.clear();
        } else {
            self.rest += ms;
            self.seconds += self.rest / 1000;
            self.rest %= 1000;
            match self.steps.last() {
                Some(s) if s.1 == battery.0 => {}
                // The gauge has thought again.
                Some(s) if s.1 < battery.0 => self.steps = alloc::vec![(self.seconds, battery.0)],
                _ => self.steps.push((self.seconds, battery.0)),
            }
            let old = self.seconds.saturating_sub(NOW_S);
            while self.steps.len() > 3 && self.steps[1].0 < old {
                self.steps.remove(0);
            }
        }
        // With a turn, the piece ends as it was until now.
        let last = if turned { self.percent } else { battery.0 };
        self.percent = battery.0;
        if turned || passed(now, self.open?.since) >= PIECE_MS {
            let p = self.close(now, at, last);
            self.open = Some(Open::new(now, battery));
            return p;
        }
        None
    }
    fn close(&mut self, now: u32, at: u32, to: u8) -> Option<Piece> {
        let o = self.open.take()?;
        let ms = passed(now, o.since);
        if ms < LEAST_MS {
            return None;
        }
        let part = |sum: u64| (sum / ms as u64).min(100) as u8;
        let p = Piece { at, secs: (ms + 500) / 1000, from: o.from, to, millivolts: self.millivolts, charging: o.charging, light: part(o.light), wifi: part(o.wifi), bluetooth: part(o.bluetooth), busy: part(o.busy_us / 10) };
        if self.history.len() >= KEPT {
            self.history.drain(..KEPT / 8);
        }
        self.history.push(p);
        Some(p)
    }
    /// The unit goes off: what there is of the last piece.
    pub fn end(&mut self, now: u32, at: u32) -> Option<Piece> {
        self.close(now, at, self.percent)
    }

    /// The consumption of the last hour or so, in percent an hour. Only from whole steps of the gauge: the first one was
    /// already on its way when the unit came on.
    fn recent(&self) -> Option<f32> {
        let (first, last) = (self.steps.get(1)?, self.steps.last()?);
        let (secs, fell) = (last.0 - first.0, (first.1 - last.1) as u32);
        if secs < 600 || fell < 2 {
            return None;
        }
        // Without a step for longer than usual it has become less.
        Some(rate(secs, fell).min(rate(self.seconds - first.0, fell + 1)))
    }
    /// The same over all that is remembered; with Wi-Fi on, off, or either.
    pub fn usual(&self, wifi: Option<bool>) -> Option<f32> {
        let mine = self.history.iter().filter(|p| !p.charging && wifi.is_none_or(|w| if w { p.wifi > 80 } else { p.wifi < 20 }));
        let (secs, fell) = mine.fold((0, 0), |a, p| (a.0 + p.secs, a.1 + p.fell()));
        (secs >= SURE.0 && fell >= SURE.1).then(|| rate(secs, fell))
    }
    /// The best guess for now, and whether it comes from the last hour.
    pub fn now(&self, wifi: bool) -> Option<(f32, bool)> {
        self.recent().map(|r| (r, true)).or_else(|| self.usual(Some(wifi)).or_else(|| self.usual(None)).map(|r| (r, false)))
    }
    /// How many minutes are left.
    pub fn left(&self, percent: u8, wifi: bool) -> Option<u32> {
        let r = self.now(wifi)?.0;
        (r > 0.2).then(|| (percent as f32 / r * 60.0) as u32)
    }
    /// All since the last charge: seconds, percent, and what was on, as in a piece.
    pub fn since_charge(&self) -> Piece {
        let mut o = Piece::default();
        let mut sums = [0u64; 4];
        for p in self.history.iter().rev().take_while(|p| !p.charging) {
            o.secs += p.secs;
            o.from = o.from.saturating_add(p.fell() as u8);
            for (s, v) in sums.iter_mut().zip([p.light, p.wifi, p.bluetooth, p.busy]) {
                *s += v as u64 * p.secs as u64;
            }
        }
        [o.light, o.wifi, o.bluetooth, o.busy] = sums.map(|s| (s / o.secs.max(1) as u64) as u8);
        o
    }
}

impl App<'_> {
    pub fn on_millivolts(&mut self, mv: u16) {
        self.power.millivolts = mv;
    }
    fn unix(&self) -> u32 {
        self.fix.unix().or_else(|| self.by_clock()).unwrap_or(0)
    }
    /// Several times a second.
    pub(crate) fn step_power(&mut self, now: u32) {
        let Some(b) = self.battery else { return };
        let u = Use { light: (self.backlight() / 10) as u8, wifi: self.wifi != Wifi::Off, bluetooth: self.bluetooth_task().on() };
        let at = self.unix();
        if let Some(p) = self.power.step(now, at, b, u) {
            self.send(Request::Battery(p.line()));
            self.dirty |= matches!(self.pages.last().map(|o| &o.page), Some(Page::Battery));
        }
    }
    pub(crate) fn end_power(&mut self, now: u32) {
        let at = self.unix();
        if let Some(p) = self.power.end(now, at) {
            self.send(Request::Battery(p.line()));
        }
    }
    /// Minutes until it is empty, if that can be told. Not while charging.
    pub(crate) fn battery_left(&self) -> Option<u32> {
        self.battery.filter(|b| !b.1).and_then(|b| self.power.left(b.0, self.wifi != Wifi::Off))
    }
    /// For the web page: percent, millivolts, charging, percent an hour, minutes left.
    pub(crate) fn power_json(&self) -> String {
        let Some((p, c)) = self.battery else { return "null".into() };
        let mut o = format!("[{p},{},{c},", self.power.millivolts);
        let _ = match self.power.now(self.wifi != Wifi::Off).filter(|_| !c) {
            Some((r, _)) => write!(o, "{r:.1},"),
            None => write!(o, "null,"),
        };
        let _ = match self.battery_left() {
            Some(m) => write!(o, "{m}]"),
            None => write!(o, "null]"),
        };
        o
    }

    pub(crate) fn battery_rows(&self) -> Vec<Row> {
        let mut v = Vec::new();
        let Some((p, charging)) = self.battery else {
            v.push(text("The charge is not known yet."));
            self.saver_rows(&mut v);
            return v;
        };
        let an_hour = |r: f32| say!("{}% an hour", num(r, 1));
        let hours = |m: u32| format!("{}:{:02} h", m / 60, m % 60);
        let mv = self.power.millivolts;
        v.push(info("Charge", if mv > 0 { format!("{}, {} V", percent(p), num(mv as f32 / 1000.0, 2)) } else { percent(p) }));
        let now = self.power.now(self.wifi != Wifi::Off);
        if charging {
            v.push(info("Charging", "Yes".into()));
        } else if let Some((r, fresh)) = now {
            v.push(info(if fresh { "Uses now" } else { "Usually uses" }, an_hour(r)));
            if let Some(m) = self.battery_left() {
                v.push(info("Lasts about", if m >= 600 { say!("{} hours", (m + 30) / 60) } else { hours(m) }));
            }
        } else {
            self.paragraph(&mut v, "How much it uses is known after about an hour: the battery tells its charge in whole percent.");
        }
        self.saver_rows(&mut v);
        let o = Opt::Sleep;
        v.push(go(o.name(), o.choices()[self.opt(o) as usize].into(), Page::Choice(o)));
        let s = self.power.since_charge();
        if s.secs >= 600 {
            v.push(head("Since it was charged"));
            v.push(info("On for", hours(s.secs / 60)));
            v.push(info(sense("Used", "battery"), percent(s.from)));
            v.push(info("Screen light", percent(s.light)));
            v.push(info("Processor busy", percent(s.busy)));
            v.push(info("Wi-Fi on", percent(s.wifi)));
            if s.bluetooth > 0 {
                v.push(info("Bluetooth on", percent(s.bluetooth)));
            }
        }
        if let (Some(a), Some(b)) = (self.power.usual(Some(true)), self.power.usual(Some(false))) {
            v.push(head("Usually"));
            v.push(info("With Wi-Fi", an_hour(a)));
            v.push(info("Without", an_hour(b)));
        }
        v
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Different lives of the battery, for the tests that look at all pages.
    pub(crate) fn fill(a: &mut App, n: usize) {
        let piece = |wifi: u8, charging: bool| Piece { at: 0, secs: 300, from: 90, to: if charging { 100 } else { 89 }, millivolts: 3987, charging, light: 100, wifi, bluetooth: 100, busy: 100 };
        a.power.history = (0..n * 40 % 300).map(|i| piece([0, 100][i / 7 % 2], i == 3)).collect();
        a.power.millivolts = 4180;
        a.battery = [None, Some((100, false)), Some((7, true)), Some((88, false))][n % 4];
    }

    const U: Use = Use { light: 40, wifi: false, bluetooth: true };

    /// So many percent an hour for so many minutes; returns the pieces.
    fn run(p: &mut Power, t: &mut u32, charge: &mut f32, an_hour: f32, minutes: u32, u: Use) -> Vec<Piece> {
        let mut o = Vec::new();
        for _ in 0..minutes * 60 * 4 {
            *t = t.wrapping_add(250);
            *charge = (*charge - an_hour / 14_400.0).clamp(0.0, 100.0);
            p.busy(50_000);
            o.extend(p.step(*t, 1_800_000_000, (libm::ceilf(*charge) as u8, an_hour < 0.0), u));
        }
        o
    }

    #[test]
    fn lines_survive_and_broken_ones_do_not() {
        let p = Piece { at: 1_798_000_000, secs: 300, from: 91, to: 90, millivolts: 3987, charging: false, light: 45, wifi: 100, bluetooth: 0, busy: 12 };
        assert_eq!(Piece::read(&p.line()), Some(p));
        for l in [HEAD, "", "1,2,3", "1,300,91,90,3987,0,45,100,0", "1,300,91,190,3987,0,45,100,0,1", "1,300,91,90,3987,0,45,100,0,1,7", "1,300,91,90,99999,0,45,100,0,1", "-1,300,91,90,3987,0,45,100,0,1", "1,300,91,\0\0"] {
            assert_eq!(Piece::read(l), None, "{l:?}");
        }
    }

    #[test]
    fn the_consumption_is_found() {
        // Also over the point where the clock begins again.
        let (mut p, mut t, mut c) = (Power::default(), u32::MAX - 4_000_000, 97.4);
        assert!(p.now(false).is_none() && p.left(90, false).is_none());
        let v = run(&mut p, &mut t, &mut c, 6.0, 20, U);
        assert_eq!(v.len(), 3);
        assert_eq!((v[1].secs, v[1].light, v[1].bluetooth, v[1].wifi, v[1].busy, v[1].charging), (300, 40, 100, 0, 20, false));
        assert!(p.now(false).is_none(), "too early to tell");
        run(&mut p, &mut t, &mut c, 6.0, 70, U);
        let (r, fresh) = p.now(false).unwrap();
        assert!(fresh && (5.5..6.5).contains(&r), "{r}");
        let left = p.left(p.percent, false).unwrap();
        assert!((800..960).contains(&left), "{left}");
        // Now twice as much, and then hardly anything: both are noticed.
        run(&mut p, &mut t, &mut c, 12.0, 100, Use { wifi: true, ..U });
        let r = p.now(true).unwrap().0;
        assert!((11.0..13.0).contains(&r), "{r}");
        run(&mut p, &mut t, &mut c, 2.0, 150, U);
        let r = p.now(false).unwrap().0;
        assert!(r < 4.0, "{r}");
        let s = p.since_charge();
        assert!(s.secs > 20_000 && (30..=35).contains(&s.from), "{s:?}");
        assert!(p.usual(Some(true)).unwrap() > 1.8 * p.usual(Some(false)).unwrap());
    }

    #[test]
    fn a_paired_iphone_counts_as_bluetooth() {
        for (paired, percent) in [(false, 0), (true, 100)] {
            let mut a = App::new(alloc::vec![], None);
            if paired {
                a.trust_phone(crate::iphone::Pretend::known());
            }
            a.battery = Some((80, false));
            (0..=300).for_each(|s| a.step_power(s * 1000));
            let mut pieces = crate::ui::tests::requests(&mut a).into_iter().filter_map(|r| if let Request::Battery(l) = r { Piece::read(&l) } else { None });
            assert_eq!(pieces.next().map(|p| (p.secs, p.bluetooth)), Some((300, percent)), "paired: {paired}");
        }
    }

    #[test]
    fn a_charger_starts_it_anew() {
        let (mut p, mut t, mut c) = (Power::default(), 0, 50.0);
        run(&mut p, &mut t, &mut c, 8.0, 63, U);
        assert!(p.now(false).unwrap().1);
        // Plugged in after three minutes of a piece: that piece ends, as one on the battery.
        let v = run(&mut p, &mut t, &mut c, -60.0, 7, U);
        assert!(v.len() == 2 && !v[0].charging && v[0].secs == 180 && v[0].to >= 41 && v[1].charging && v[1].to > v[1].from, "{v:?}");
        assert_eq!(p.since_charge().secs, 0);
        // What it used before is still known, and is what one goes by at first.
        run(&mut p, &mut t, &mut c, 8.0, 10, U);
        let (r, fresh) = p.now(false).unwrap();
        assert!(!fresh && (6.5..9.5).contains(&r), "{r}");
        // Off again soon after: only what lasted.
        assert!(p.end(t + 60_000, 0).is_some() && p.end(t + 61_000, 0).is_none());
        // Never more than there is room for.
        run(&mut p, &mut t, &mut c, 0.1, 60 * 60, U);
        assert!(p.history.len() <= KEPT);
    }
}
