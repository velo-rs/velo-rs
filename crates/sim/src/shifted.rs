//! `sim shifted MAP.vpak [--n 20] [--seed 1]`: maps and recorded routes are not where the roads are. Somebody rides from
//! one place to another while the line that the unit follows lies some metres beside their road, farther on one part of it
//! than on another. It may not be taken for a wrong road, and the end has to be the end, also that of every round of a loop.
//! A really wrong road has to be noticed all the same.
use crate::far::place;
use crate::fuzz::Dice;
use crate::loops::{at, metres, round_trip};
use velo_core::geo::{closest_on_segment, sin_cos_deg, Pt};
use velo_core::map::Atlas;
use velo_core::nav::State;
use velo_core::net::{NetEvent, Request};
use velo_core::nmea::Fix;
use velo_core::roads::{find, Goal, Rider, Taste};
use velo_core::route::Route;
use velo_core::setup::Opt;
use velo_core::sound::Sound;
use velo_core::ui::App;

/// So many metres the lines may be off, and in how many rides of a hundred the right road may then be taken for a wrong one.
/// The last one is more than any map should be off: only the end has to be found.
const LEVELS: [(f32, u32); 5] = [(0.0, 0), (10.0, 0), (20.0, 0), (30.0, 25), (40.0, 100)];
/// Farther from their road than this the rider is on another one.
const WRONG_M: f32 = 50.0;
const RESTS_S: f32 = 70.0;
/// Within so many metres more it has to be noticed.
const NOTICED_M: f32 = 150.0;
/// The end is told of so many metres before it at most.
const EARLY_M: f32 = 120.0;

/// How far off the map is, and in which direction: that changes over a few kilometres.
#[derive(Clone, Copy)]
struct Off {
    by: f32,
    turn: (f64, f64, f64),
    swell: (f64, f64, f64),
}
impl Off {
    fn new(d: &mut Dice, by: f32) -> Self {
        let mut wave = || {
            let mut long = || (2000.0 + d.roll(4000) as f64) * if d.roll(2) == 0 { 1.0 } else { -1.0 };
            (long(), long(), d.roll(360) as f64)
        };
        Self { by, turn: wave(), swell: wave() }
    }
    fn at(&self, p: Pt) -> Pt {
        let k = p.metres_per_unit();
        let angle = |w: (f64, f64, f64)| ((p.x as f64 * k as f64 / w.0 + p.y as f64 * k as f64 / w.1) * 360.0 + w.2).rem_euclid(360.0) as f32;
        let (e, n) = sin_cos_deg(angle(self.turn));
        let far = self.by * (0.75 + 0.25 * sin_cos_deg(angle(self.swell)).0) / k;
        Pt::new(p.x + (e * far) as i32, p.y - (n * far) as i32)
    }
    fn line(&self, r: &Route) -> Route {
        Route::new(r.name.clone(), r.pts.iter().map(|p| self.at(*p)).collect(), r.ele.clone(), r.cues.clone())
    }
}

/// How far this place is from the road that the rider should be on.
fn beside(r: &Route, p: Pt) -> f32 {
    r.pts.windows(2).map(|w| closest_on_segment(p, w[0], w[1]).1).fold(f32::MAX, f32::min) * p.metres_per_unit()
}

struct Ride<'a> {
    app: App<'static>,
    maps: &'a Atlas<'static>,
    off: &'a Off,
    dice: Dice,
    err: (f32, f32),
    now: u32,
    searches: u32,
    arrivals: u32,
}
impl<'a> Ride<'a> {
    fn new(maps: &'a Atlas<'static>, off: &'a Off, r: &Route, dice: u64) -> Self {
        let mut app = App::new(vec![], Some(off.line(r)));
        app.set_opt(Opt::Record, 1);
        Self { app, maps, off, dice: Dice(dice), err: (0.0, 0.0), now: 0, searches: 0, arrivals: 0 }
    }
    fn second(&mut self, p: Pt, c: f32, v: f32) {
        let d = &mut self.dice;
        let mut wander = |e: f32| e * 0.96 + (d.roll(2001) as f32 / 1000.0 - 1.0) * 2.0;
        self.err = (wander(self.err.0), wander(self.err.1));
        let k = p.metres_per_unit();
        let pos = Pt::new(p.x + (self.err.0 / k) as i32, p.y + (self.err.1 / k) as i32);
        self.app.on_fix(Fix { pos: Some(pos), speed_mps: v, course: (v > 0.5).then_some(c), sats: 9, hdop: 1.0, ..Fix::default() }, self.now);
        self.app.tick(self.now + 500);
        self.now += 1000;
        let all: Vec<Request> = std::iter::from_fn(|| self.app.next_request()).collect();
        for q in all {
            match q {
                Request::Play(Sound::Arrived) => self.arrivals += 1,
                Request::FindWay(i, w, g, _) => {
                    self.searches += 1;
                    let way = find(self.maps, w, &g, || usize::MAX).map(|r| Box::new(self.off.line(&r)));
                    self.app.on_net(NetEvent::Way(i, way), self.now);
                }
                _ => {}
            }
        }
    }
    /// Whether the unit takes the rider for being somewhere else.
    fn astray(&self) -> bool {
        self.app.on_a_way() || self.app.nav.as_ref().and_then(|n| n.status()).is_some_and(|s| matches!(s.state, State::Off | State::Joining) || s.backwards)
    }
}

#[derive(Default)]
struct Told {
    rides: u32,
    /// Rides and seconds in which the right road was taken for a wrong one, and ways looked for.
    off: u32,
    seconds: u32,
    searches: u32,
    /// Metres that were left when it said that the end is reached, for each ride; nothing if it never did.
    left: Vec<Option<f32>>,
    /// Metres ridden on a wrong road until it was noticed.
    late: Vec<Option<f32>>,
    /// Loops ridden twice, and those whose end was not reached twice, or that were left.
    loops: (u32, u32),
}

/// A road that leaves the route somewhere in its middle, with the metres along the route and along that road where it is another one.
fn wrong_road(maps: &Atlas<'static>, d: &mut Dice, r: &Route) -> Option<(f32, Route, f32)> {
    (0..12).find_map(|_| {
        let m = r.length() * (0.2 + d.roll(600) as f32 / 1000.0);
        let (p, c) = at(r, m);
        let to = place(maps, d, Some((p, 0.9)))?;
        let q = find(maps, Rider { at: p, course: Some(c), taste: Taste::default() }, &Goal::To(to), || usize::MAX).ok()?;
        let far: Vec<f32> = (0..(q.length() / 10.0) as usize).map(|i| beside(r, at(&q, i as f32 * 10.0).0)).collect();
        let i = far.iter().position(|m| *m > WRONG_M)?;
        // From there on it leads away, for long enough. But not from the end of the route, where one may go wherever one likes.
        let (on, end) = ((NOTICED_M / 10.0) as usize + 5, r.pts[r.pts.len() - 1]);
        let away = far.len() > i + on && far[i..i + on].iter().all(|m| *m > WRONG_M);
        (away && metres(at(&q, i as f32 * 10.0).0, end) > 300.0).then_some((m, q, i as f32 * 10.0))
    })
}

/// Whether much of a loop is ridden out and back over the same road, which makes it none.
fn doubled(r: &Route) -> bool {
    let places: Vec<Pt> = (0..(r.length() / 25.0) as usize).map(|i| at(r, i as f32 * 25.0).0).collect();
    let twice = |i: usize| (0..places.len()).any(|j| (4..places.len() - 4).contains(&i.abs_diff(j)) && metres(places[i], places[j]) < 25.0);
    (0..places.len()).filter(|i| twice(*i)).count() * 5 > places.len()
}

pub fn run(maps: Atlas<'static>, seed: u64, n: u32) -> Result<(), String> {
    let mut d = Dice(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
    let mut told: Vec<Told> = LEVELS.iter().map(|_| Told::default()).collect();
    let show = std::env::var("SHOW").is_ok();
    let mut made = 0;
    for _ in 0..n * 8 {
        if made == n {
            break;
        }
        let Some(a) = place(&maps, &mut d, None) else { continue };
        let km = [2.0, 4.0][d.roll(2) as usize];
        let Some(b) = place(&maps, &mut d, Some((a, km))) else { continue };
        let Ok(r) = find(&maps, Rider { at: a, course: None, taste: Taste::default() }, &Goal::To(b), || usize::MAX) else { continue };
        if r.length() < 2000.0 {
            continue;
        }
        made += 1;
        let wrong = wrong_road(&maps, &mut d, &r);
        let ring = round_trip(&maps, &mut d, 1.5).filter(|r| r.length() > 2500.0 && !doubled(r));
        let begins = d.roll(2) * d.roll(1000);
        let (mps, dice) = (4.0 + d.roll(60) as f32 / 10.0, d.roll(u32::MAX) as u64 | 1);
        let field = Off::new(&mut d, 1.0);
        for (t, (by, _)) in told.iter_mut().zip(LEVELS) {
            let off = Off { by, ..field };
            let begin = || Ride::new(&maps, &off, &r, dice);
            // All the way to its end, and a rest there.
            let (mut o, mut m, mut left, mut lost) = (begin(), 0.0, None, 0);
            while m < r.length() + mps * RESTS_S {
                let (p, c) = at(&r, m);
                o.second(p, c, if m < r.length() { mps } else { 0.0 });
                lost += u32::from(m > 150.0 && o.arrivals == 0 && o.astray());
                if o.arrivals > 0 && left.is_none() {
                    left = Some((r.length() - m).max(0.0));
                }
                m += mps;
            }
            t.rides += 1;
            t.off += u32::from(lost > 0);
            (t.seconds, t.searches) = (t.seconds + lost, t.searches + o.searches);
            t.left.push(left);
            if show && (lost > 0 || o.searches > 0 || left.is_none_or(|l| l > EARLY_M)) {
                println!("  {by:.0} m off, ride {made} of {:.0} m at {mps:.1} m/s: {lost} s off it, {} ways looked for, {left:.0?} m left at its end", r.length(), o.searches);
            }
            // Down a wrong road in the middle of it.
            let Some((from, q, apart)) = &wrong else { continue };
            let (mut o, mut m) = (begin(), 0.0);
            while m < *from {
                let (p, c) = at(&r, m);
                o.second(p, c, mps);
                m += mps;
            }
            let (mut m, mut late) = (0.0, None);
            while m < apart + NOTICED_M && late.is_none() {
                let (p, c) = at(q, m);
                o.second(p, c, mps);
                m += mps;
                late = (m > *apart && o.astray()).then_some(m - apart);
            }
            if show && late.is_none() {
                println!("  {by:.0} m off, ride {made}: the wrong road at {from:.0} m was not noticed");
            }
            t.late.push(late);
        }
        for (t, (by, _)) in told.iter_mut().zip(LEVELS) {
            // A loop from its start or from anywhere on it, and once more round it.
            // A stretch that leads to it is left out by whoever joins it elsewhere, but not by this rider.
            let clean = |r: &&Route| velo_core::round::round(&Off { by, ..field }.line(r)).is_some_and(|o| o.from == 0.0);
            let Some(r) = ring.as_ref().filter(clean) else { continue };
            let i = r.dist.partition_point(|x| *x < r.length() * begins as f32 / 1000.0).clamp(1, r.pts.len() - 1);
            let path = Route::new("Round".into(), if begins == 0 { r.pts.clone() } else { r.pts[i..].iter().chain(&r.pts[1..=i]).copied().collect() }, vec![], vec![]);
            let off = Off { by, ..field };
            let (mut o, mut m) = (Ride::new(&maps, &off, r, dice), 0.0);
            while m < 2.0 * path.length() + mps * RESTS_S {
                let (p, c) = at(&path, if m < path.length() { m } else { (m - path.length()).min(path.length()) });
                o.second(p, c, if m < 2.0 * path.length() { mps } else { 0.0 });
                m += mps;
            }
            let wrong = o.arrivals != 2 || o.searches > 0;
            t.loops = (t.loops.0 + 1, t.loops.1 + u32::from(wrong));
            if show && wrong {
                println!("  {by:.0} m off, loop {made} of {:.0} m from {begins} at {mps:.1} m/s: at its end {} times, {} ways looked for", path.length(), o.arrivals, o.searches);
            }
        }
    }
    println!("{made} rides; metres left at the end, and metres on a wrong road until it is noticed: half of them, 9 of 10, the most");
    let mut bad = vec![];
    for (t, (by, wrongly)) in told.iter().zip(LEVELS) {
        let spread = |v: &[Option<f32>]| {
            let mut known: Vec<f32> = v.iter().flatten().copied().collect();
            known.sort_by(f32::total_cmp);
            let of = |part: f32| known.get(((known.len() as f32 * part) as usize).min(known.len().saturating_sub(1))).copied().unwrap_or(0.0);
            (of(0.5), of(0.9), of(1.0), v.len() - known.len())
        };
        let (left, late) = (spread(&t.left), spread(&t.late));
        println!("{by:3.0} m off: right road taken for a wrong one in {:3} of {} rides, for {:4} s, {:3} ways looked for; end {:3.0} {:3.0} {:3.0} m, never {}; wrong road {:3.0} {:3.0} {:3.0} m, not noticed {} of {}; {} of {} loops not ended twice",
            t.off, t.rides, t.seconds, t.searches, left.0, left.1, left.2, left.3, late.0, late.1, late.2, late.3, t.late.len(), t.loops.1, t.loops.0);
        let usual = wrongly < 100;
        for (wrong, what) in [
            (t.off * 100 > t.rides * wrongly || wrongly == 0 && t.searches > 0, "the right road taken for a wrong one"),
            (left.3 > if usual { 0 } else { 1 + t.left.len() / 20 }, "never at the end"),
            (usual && left.2 > EARLY_M, "at the end too early"),
            // A road beside the right one may be taken for it.
            (late.3 > 1 + t.late.len() / 50, "a wrong road not noticed"),
            (usual && t.loops.1 > wrongly / 20, "loops not ended twice"),
        ] {
            if wrong {
                bad.push(format!("{by:.0} m off: {what}"));
            }
        }
    }
    if made == 0 { Err("no routes on this map".into()) } else if bad.is_empty() { Ok(()) } else { Err(format!("seed {seed}: {}", bad.join(", "))) }
}
