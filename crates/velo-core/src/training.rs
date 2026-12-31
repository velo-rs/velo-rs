//! What heart rate and power say about a ride: in which zone each moment was, what power that changes all the time is worth as an
//! even one, and the best minutes. Without a power meter, a long climb still says how strong somebody is.
use crate::fit::PAUSE_S;
use crate::bytes::Reader;
use alloc::{collections::VecDeque, vec::Vec};

/// What only the rider can know. Without it there are no zones, and nothing asks for it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
pub enum Number {
    Heart,
    Power,
}
impl Number {
    pub const ALL: [Number; 2] = [Number::Heart, Number::Power];
    pub fn name(self) -> &'static str {
        ["Highest heart rate", "Threshold power"][self as usize]
    }
    pub fn unit(self) -> &'static str {
        ["bpm", "W"][self as usize]
    }
    /// The least and the most that anybody has.
    pub fn range(self) -> (u16, u16) {
        [(100, 230), (50, 600)][self as usize]
    }
    pub fn help(self) -> &'static str {
        [
            "The most beats a minute your heart reaches. A hard climb with a sprint at its end shows it. A rough guess is 208 minus 0.7 times your age.",
            "The watts you can just hold for an hour, also called FTP. Ride as hard as you can for 20 minutes and take 95% of the average.",
        ][self as usize]
    }
    pub fn zones(self) -> &'static [&'static str] {
        match self {
            Number::Heart => &["Very easy", "Easy", "Moderate", "Hard", "Very hard"],
            Number::Power => &["Recovery", "Endurance", "Tempo", "Threshold", "VO2 max", "Anaerobic", "Sprint"],
        }
    }
    /// Where the zones begin and end, in percent of the number. The last one of power has no end.
    fn limits(self) -> &'static [u32] {
        match self {
            Number::Heart => &[50, 60, 70, 80, 90, 100],
            Number::Power => &[0, 55, 75, 90, 105, 120, 150],
        }
    }
    /// The zone of this value, counted from 0, and how far it is in it, in tenths. A heart below the first zone counts as in it.
    pub fn zone(self, number: u16, v: u16) -> (usize, Option<u32>) {
        let (l, v, one) = (self.limits(), v as u32 * 100, (number as u32).max(1));
        // By the tables 55% still belongs to the lowest zone of power, but 60% to the second one of the heart.
        let above = |p: &&u32| if self == Number::Heart { v >= **p * one } else { v > **p * one };
        let i = l[1..self.zones().len()].iter().take_while(above).count();
        let tenth = l.get(i + 1).map(|end| (v.saturating_sub(l[i] * one) * 10 / ((end - l[i]) * one)).min(9));
        (i, tenth)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Numbers([u16; 2]);
impl Numbers {
    pub fn get(&self, n: Number) -> Option<u16> {
        Some(self.0[n as usize]).filter(|v| *v > 0)
    }
    /// What nobody can have is as good as nothing.
    pub fn set(&mut self, n: Number, v: Option<u16>) {
        let (least, most) = n.range();
        self.0[n as usize] = v.filter(|v| (least..=most).contains(v)).unwrap_or(0);
    }
    /// Without them nothing is written, as before there were any.
    pub(crate) fn encode(&self, o: &mut Vec<u8>) {
        if *self == Self::default() {
            return;
        }
        o.push(self.0.len() as u8);
        self.0.iter().for_each(|v| o.extend(v.to_le_bytes()));
    }
    /// Older versions have not saved any.
    pub(crate) fn decode(r: &mut Reader) -> Self {
        let mut o = Self::default();
        let n = r.u8().unwrap_or(0) as usize;
        for k in Number::ALL.into_iter().take(n) {
            o.set(k, r.u16());
        }
        o
    }
}

/// How many seconds a point stands for: all since the one before, but not a pause.
pub(crate) fn seconds(at: u32, before: Option<u32>) -> u32 {
    before.map(|b| at.saturating_sub(b)).filter(|s| (1..=PAUSE_S).contains(s)).unwrap_or(1)
}

const WINDOW: usize = 30;
/// The even power that would have been as hard: the mean of every 30 seconds, to the fourth power, the mean of that, and its fourth
/// root. Rolling along counts as nothing done, a pause does not count at all. And the work.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Weighted {
    window: [u16; WINDOW],
    seen: u32,
    sum: u32,
    fourths: f64,
    joules: u32,
}
impl Weighted {
    pub fn add(&mut self, watts: Option<u16>, seconds: u32) {
        let Some(w) = watts else { return };
        for _ in 0..seconds {
            let old = core::mem::replace(&mut self.window[self.seen as usize % WINDOW], w);
            self.sum = self.sum + w as u32 - old as u32;
            self.seen += 1;
            self.joules = self.joules.saturating_add(w as u32);
            if self.seen as usize >= WINDOW {
                let mean = self.sum as f64 / WINDOW as f64;
                self.fourths += mean * mean * mean * mean;
            }
        }
    }
    /// What went before a restart comes first. The half minute in between is lost.
    pub fn and(mut self, o: &Weighted) -> Self {
        let full = |w: &Weighted| (w.seen as usize + 1).saturating_sub(WINDOW);
        let n = full(&self) + full(o);
        (self.fourths, self.joules) = (self.fourths + o.fourths, self.joules.saturating_add(o.joules));
        (self.window, self.sum) = if o.seen as usize >= WINDOW { (o.window, o.sum) } else { (self.window, self.sum) };
        self.seen = if n > 0 { (n + WINDOW - 1) as u32 } else { 0 };
        self
    }
    pub fn watts(&self) -> Option<u16> {
        let n = (self.seen as usize + 1).checked_sub(WINDOW).filter(|n| *n > 0)?;
        Some(libm::round(libm::sqrt(libm::sqrt(self.fourths / n as f64))) as u16)
    }
    pub fn kilojoules(&self) -> Option<u32> {
        (self.seen > 0).then_some((self.joules + 500) / 1000)
    }
}

/// The lengths of the best efforts, in seconds.
const BEST: [usize; 2] = [300, 1200];
const STEP_S: u32 = 10;
/// Uphill the weight decides, which is not known: so power for each kilogram of rider and bike. What is left is small, and the same
/// for most: the tyres, and the air for an upright rider of 75 kg on a bike of 10 kg.
const GRAVITY: f32 = 9.81;
const TYRES: f32 = 0.005;
const AIR: f32 = 0.5 * 1.1 * 0.35 / 85.0;
/// From here on, a mistake about wind and tyres hardly matters.
const STEEP: f32 = 0.05;
/// Less than this for each kilogram is a stroll, and more is a motor or a mistake.
const LIKELY: core::ops::Range<f32> = 1.0..6.5;

/// What the points of a ride amount to.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Training {
    pub weighted: Option<u32>,
    pub kilojoules: Option<u32>,
    /// Seconds at each number of beats, and at each number of watts: the zones may change later. Empty without a sensor.
    pub beats: Vec<u16>,
    pub watts: Vec<u16>,
    /// The highest mean power over 5 and over 20 minutes; and the same uphill for each kilogram, from the climbing alone.
    pub best: [Option<f32>; 2],
    pub uphill: [Option<f32>; 2],
}
impl Training {
    /// Seconds in each zone, if there is anything to say about it.
    pub fn zones(&self, n: Number, number: u16) -> Option<Vec<u32>> {
        let all = if n == Number::Heart { &self.beats } else { &self.watts };
        let mut o = alloc::vec![0; n.zones().len()];
        all.iter().enumerate().for_each(|(v, s)| o[n.zone(number, v as u16).0] += *s as u32);
        o.iter().any(|s| *s > 0).then_some(o)
    }
    /// The threshold for each kilogram, if there was a climb long enough to tell.
    pub fn threshold(&self) -> Option<f32> {
        self.uphill[1].map(|w| w * 0.95)
    }
}

/// Follows the points of a ride, one after the other.
#[derive(Default)]
pub struct Study {
    last: Option<(u32, f32, Option<f32>)>,
    /// So far: metres up, metres on, what the air took, joules.
    sums: [f32; 4],
    /// The same every ten seconds, for the last twenty minutes.
    marks: VecDeque<[f32; 4]>,
    next: u32,
    weighted: Weighted,
    told: Training,
}

fn count(v: &mut Vec<u16>, most: usize, at: u16, seconds: u32) {
    if v.is_empty() {
        if crate::memory::exactly(v, most).is_err() {
            return;
        }
        v.resize(most, 0);
    }
    let s = &mut v[(at as usize).min(most - 1)];
    *s = s.saturating_add(seconds as u16);
}

impl Study {
    pub fn point(&mut self, at: u32, metres: f32, height: Option<f32>, heart: Option<u16>, watts: Option<u16>) {
        let s = seconds(at, self.last.map(|l| l.0));
        if let Some(h) = heart.filter(|h| *h > 0) {
            count(&mut self.told.beats, 256, h, s);
        }
        if let Some(w) = watts {
            count(&mut self.told.watts, 2000, w, s);
        }
        self.weighted.add(watts, s);
        let (was, went, high) = self.last.unwrap_or((at, metres, height));
        let gap = at.saturating_sub(was);
        if gap > 0 && gap <= PAUSE_S {
            let (t, m) = (gap as f32, metres - went);
            let up = high.zip(height).map_or(0.0, |(a, b)| b - a);
            // A jump is the receiver finding its feet.
            if (0.0..30.0).contains(&(m / t)) && libm::fabsf(up) < 5.0 * t {
                let v = m / t;
                (self.sums[0], self.sums[1], self.sums[2]) = (self.sums[0] + up, self.sums[1] + m, self.sums[2] + v * v * v * t);
            }
            self.sums[3] += watts.unwrap_or(0) as f32 * t;
        }
        self.last = Some((at, metres, height.or(high)));
        let long = BEST[1] as u32;
        if self.marks.is_empty() || at.saturating_sub(self.next) > long {
            self.marks.clear();
            self.next = at;
        }
        while at >= self.next {
            self.mark();
            // The end of all time is in a damaged file only.
            let Some(n) = self.next.checked_add(STEP_S) else { return };
            self.next = n;
        }
    }
    fn mark(&mut self) {
        const ALL: usize = BEST[1] / STEP_S as usize + 1;
        if self.marks.len() == ALL {
            self.marks.pop_front();
        }
        self.marks.push_back(self.sums);
        for (i, t) in BEST.into_iter().enumerate() {
            let Some(a) = self.marks.len().checked_sub(t / STEP_S as usize + 1).map(|k| self.marks[k]) else { continue };
            let t = t as f32;
            let [up, on, air, joules] = core::array::from_fn(|k| self.sums[k] - a[k]);
            let more = |o: &mut Option<f32>, v: f32| *o = Some(o.map_or(v, |o| o.max(v)));
            if joules > 0.0 {
                more(&mut self.told.best[i], joules / t);
            }
            let kilo = (GRAVITY * (up + TYRES * on) + AIR * air) / t;
            if up >= STEEP * on && LIKELY.contains(&kilo) {
                more(&mut self.told.uphill[i], kilo);
            }
        }
    }
    pub fn end(self) -> Training {
        Training { weighted: self.weighted.watts().map(u32::from), kilojoules: self.weighted.kilojoules(), ..self.told }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    #[test]
    fn the_zones_begin_where_the_tables_say() {
        let heart = |v| Number::Heart.zone(200, v);
        assert_eq!([80, 119, 120, 139, 140, 160, 179, 180, 200, 215].map(|v| heart(v).0), [0, 0, 1, 1, 2, 3, 3, 4, 4, 4]);
        // How far in it: 130 is the middle of 120 to 140. Below the first and above the last nothing runs over.
        assert_eq!((heart(60).1, heart(130).1, heart(139).1, heart(215).1), (Some(0), Some(5), Some(9), Some(9)));
        let power = |v| Number::Power.zone(200, v);
        assert_eq!([0, 110, 111, 150, 151, 180, 181, 210, 211, 240, 241, 300, 301, 1500].map(|v| power(v).0), [0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6]);
        assert_eq!((power(0).1, power(55).1, power(110).1, power(1500).1), (Some(0), Some(5), Some(9), None));
        for n in Number::ALL {
            assert_eq!(n.limits().len(), if n == Number::Heart { n.zones().len() + 1 } else { n.zones().len() });
            for (number, v) in [(0, 0), (1, u16::MAX), (u16::MAX, u16::MAX)] {
                assert!(n.zone(number, v).0 < n.zones().len());
            }
        }
    }

    #[test]
    fn numbers_nobody_has_are_none() {
        let mut n = Numbers::default();
        for (v, out) in [(Some(187), Some(187)), (Some(99), None), (Some(230), Some(230)), (Some(231), None), (None, None)] {
            n.set(Number::Heart, v);
            assert_eq!(n.get(Number::Heart), out);
        }
        n.set(Number::Power, Some(245));
        let mut b = Vec::new();
        n.encode(&mut b);
        assert_eq!((b.len(), Numbers::decode(&mut Reader::new(&b))), (5, n));
        assert_eq!(Numbers::decode(&mut Reader::new(&[])), Numbers::default());
    }

    #[test]
    fn changing_power_is_worth_more_than_its_mean() {
        let mut w = Weighted::default();
        (0..29).for_each(|_| w.add(Some(200), 1));
        assert_eq!((w.watts(), w.kilojoules()), (None, Some(6)));
        w.add(Some(200), 1);
        assert_eq!(w.watts(), Some(200));
        w.add(None, 60);
        w.add(Some(200), 600);
        assert_eq!((w.watts(), w.kilojoules()), (Some(200), Some(126)), "steady, and without the time when nothing was measured");
        // Five minutes at 300 and at nothing by turns: half of the time 300 is worth 300 / 2^(1/4) = 252, a little less for the changes.
        let mut w = Weighted::default();
        (0..12).for_each(|i| w.add(Some(if i % 2 == 0 { 300 } else { 0 }), 300));
        assert!((244..=252).contains(&w.watts().unwrap()), "{:?}", w.watts());
        // After a restart both parts count.
        let mut a = Weighted::default();
        a.add(Some(100), 1000);
        let mut b = Weighted::default();
        b.add(Some(300), 1000);
        let both = a.clone().and(&b);
        assert!((250..=253).contains(&both.watts().unwrap()) && both.kilojoules() == Some(400), "{both:?}");
        assert_eq!((a.clone().and(&Weighted::default()), Weighted::default().and(&a).watts()), (a, Some(100)));
        let mut on = both;
        on.add(Some(300), 1000);
        assert!((265..=275).contains(&on.watts().unwrap()), "{:?}", on.watts());
    }

    #[test]
    fn a_climb_and_the_best_minutes() {
        let mut s = Study::default();
        let (mut m, mut h) = (0.0, 500.0);
        for t in 0..4000u32 {
            // A flat start, half an hour at 8% with a jump of the receiver, then down again.
            let (v, grade) = match t { 0..=999 => (8.0, 0.0), 1000..=2799 => (4.0, 0.08), _ => (12.0, -0.08) };
            (m, h) = (m + v, h + v * grade);
            let seen = if t == 500 { h + 300.0 } else { h };
            s.point(1000 + t, m, Some(seen), Some(if grade > 0.0 { 160 } else { 120 }), None);
        }
        let t = s.end();
        // By hand: 9.81 * (0.32 + 0.005 * 4) + 0.00226 * 64 = 3.48 watts for each kilogram.
        assert!(t.uphill.iter().all(|w| (w.unwrap() - 3.48).abs() < 0.03), "{:?}", t.uphill);
        assert!((t.threshold().unwrap() - 3.31).abs() < 0.03 && t.best == [None, None] && t.weighted.is_none() && t.watts.is_empty());
        assert_eq!(t.zones(Number::Heart, 200), Some(vec![0, 2200, 0, 1800, 0]));
        assert_eq!(t.zones(Number::Power, 200), None);

        // Ten minutes of 300 W in an hour of 100 W, a point only every four seconds, and a pause in the middle of the hard part.
        let mut s = Study::default();
        let mut at = 1000;
        for i in 0..900u32 {
            at += if i == 500 { 600 } else { 4 };
            s.point(at, i as f32 * 20.0, None, None, Some(if (425..575).contains(&i) { 300 } else { 100 }));
        }
        let t = s.end();
        assert!((t.best[0].unwrap() - 300.0).abs() < 3.0, "{:?}", t.best);
        // Without the pause it would be 200. But resting makes nobody stronger: twenty minutes with both halves have it in them.
        assert!((148.0..152.0).contains(&t.best[1].unwrap()), "{:?}", t.best);
        assert_eq!((t.watts.iter().map(|s| *s as u32).sum::<u32>(), t.uphill), (3594, [None, None]));
        // Nothing but nonsense: no crash, and no numbers out of it.
        let mut s = Study::default();
        for (t, m, h) in [(5, 0.0, None), (5, -3.0, Some(f32::MAX)), (4, 1e9, Some(-1e9)), (u32::MAX, f32::INFINITY, Some(f32::NAN)), (0, 0.0, None)] {
            s.point(t, m, h, Some(u16::MAX), Some(u16::MAX));
        }
        assert_eq!(s.end().uphill, [None, None]);
    }
}
