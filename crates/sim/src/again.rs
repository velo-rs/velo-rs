//! `sim again [--n 40] [--seed 1]`: rides that end about where they began are recorded, saved, and ridden once more from the
//! history. The receiver needs its time at the start, some stop the recording a little too early or too late, and the rider
//! stands at home for a while before they set off. Nothing may be over before it has been ridden, and it is over at its end.
use crate::fuzz::Dice;
use crate::loops::metres;
use library::desk::Desk;
use library::Library;
use std::collections::BTreeMap;
use std::sync::Arc;
use velo_core::geo::Pt;
use velo_core::log::Unfinished;
use velo_core::nav::State;
use velo_core::net::{NetEvent, Request};
use velo_core::nmea::Fix;
use velo_core::route::{Cue, Route, Turn};
use velo_core::setup::{Action, Opt};
use velo_core::sound::Sound;
use velo_core::ui::App;

fn unit(d: &mut Dice) -> f32 {
    d.roll(100_001) as f32 / 100_000.0
}
/// A closed way of about so many metres, as points every few metres.
fn shape(kind: u32, length: f32, d: &mut Dice) -> Vec<(f32, f32)> {
    let mut p: Vec<(f32, f32)> = vec![];
    let tau = std::f32::consts::TAU;
    match kind {
        // Round a block, or four of them.
        0 => {
            let (a, b) = (0.6 + unit(d), 1.0);
            p.extend([(0.0, 0.0), (0.0, a), (b, a), (b, 0.0), (0.0, 0.0)]);
        }
        // Any other round.
        1 | 2 => {
            let w: Vec<(f32, f32)> = (1..6).map(|k| (unit(d) * 0.5 / k as f32, unit(d) * tau)).collect();
            let r = |t: f32| 1.0 + w.iter().enumerate().map(|(k, w)| w.0 * ((k + 1) as f32 * t + w.1).cos()).sum::<f32>();
            p.extend((0..=360).map(|i| i as f32 / 360.0 * tau).map(|t| (r(t) * t.cos(), r(t) * t.sin())));
        }
        // A way to it, which is the way back as well.
        3 => {
            let s = 0.2 + unit(d);
            p.extend([(0.0, 0.0), (0.0, s), (1.0, s), (1.0, s + 1.0), (0.0, s + 1.0), (0.0, s), (0.0, 0.0)]);
        }
        // There and back.
        4 => p.extend([(0.0, 0.0), (0.0, 1.0), (0.6, 1.5), (0.6, 2.5), (0.6, 1.5), (0.0, 1.0), (0.0, 0.0)]),
        // Past home in the middle of it.
        _ => p.extend([(0.0, 0.0), (0.0, 1.0), (1.0, 1.0), (1.0, 0.02), (0.02, 0.02), (-1.0, 0.02), (-1.0, -1.0), (0.0, -1.0), (0.0, 0.0)]),
    }
    let l: f32 = p.windows(2).map(|w| (w[1].0 - w[0].0).hypot(w[1].1 - w[0].1)).sum();
    let mut out = vec![];
    for w in p.windows(2) {
        let (dx, dy) = ((w[1].0 - w[0].0) * length / l, (w[1].1 - w[0].1) * length / l);
        let n = (dx.hypot(dy) / 8.0).max(1.0) as usize;
        out.extend((0..n).map(|i| i as f32 / n as f32).map(|t| (w[0].0 * length / l + dx * t, w[0].1 * length / l + dy * t)));
    }
    out.push((p[p.len() - 1].0 * length / l, p[p.len() - 1].1 * length / l));
    out
}
fn route(p: &[(f32, f32)]) -> Route {
    let o = Pt::from_lat_lon(45.0, 6.0);
    let k = o.metres_per_unit();
    Route::new("Way".into(), p.iter().map(|p| Pt::new(o.x + (p.0 / k) as i32, o.y - (p.1 / k) as i32)).collect(), vec![], vec![])
}
/// How the receiver errs: it drifts.
struct Error {
    e: (f32, f32),
    by: f32,
}
impl Error {
    fn next(&mut self, d: &mut Dice) -> (f32, f32) {
        let k = 0.31 * self.by;
        self.e = (self.e.0 * 0.95 + (unit(d) * 2.0 - 1.0) * k, self.e.1 * 0.95 + (unit(d) * 2.0 - 1.0) * k);
        self.e
    }
}

/// The app and its storage, without a screen.
pub struct Unit {
    pub app: App<'static>,
    pub desk: Desk,
    pub now: u32,
    pub clock: u32,
    pub sounds: Vec<Sound>,
    /// How many ways were looked for.
    pub ways: u32,
    d: Dice,
    err: Error,
}
impl Unit {
    pub fn new(library: &Arc<Library>, d: Dice) -> Self {
        let mut u = Unit { app: App::new(library.atlas(), None), desk: Desk::new(Some(library.clone())), now: 0, clock: 1_784_000_000, sounds: vec![], ways: 0, d, err: Error { e: (0.0, 0.0), by: 6.0 } };
        u.app.request_storage();
        u.app.set_opt(Opt::Record, 0);
        u.work();
        u
    }
    /// Does what the app asks for.
    pub fn work(&mut self) {
        for _ in 0..50 {
            let Some(r) = self.app.next_request() else { return };
            self.ways += u32::from(matches!(r, Request::FindWay(..)));
            match r {
                Request::Play(s) => self.sounds.push(s),
                r if Desk::takes(&r) => {
                    let mut out = vec![];
                    self.desk.answer(r, &mut |_| Err("offline".into()), |e| out.push(e));
                    out.into_iter().for_each(|e| self.app.on_net(e, self.now));
                }
                _ => {}
            }
        }
    }
    /// A second at a place.
    pub fn at(&mut self, p: Pt, course: f32, v: f32) {
        (self.now, self.clock) = (self.now + 1000, self.clock + 1);
        let (e, k) = (self.err.next(&mut self.d), p.metres_per_unit());
        // Whoever stands seems to creep about, and now and then a little faster.
        let (v, course) = if v > 0.0 { (v, Some(course)) } else { (unit(&mut self.d).powi(4) * 2.2, Some(unit(&mut self.d) * 360.0)) };
        let (pos, course) = (Some(Pt::new(p.x + (e.0 / k) as i32, p.y + (e.1 / k) as i32)), course.filter(|_| v > 0.5));
        let (time_s, day) = (Some(self.clock % 86_400), Some(self.clock / 86_400));
        self.feed(Fix { pos, speed_mps: v, course, sats: 9, hdop: 1.0, alt_m: Some(400.0), time_s, day });
    }
    /// What the receiver says in this second.
    pub fn feed(&mut self, f: Fix) {
        self.app.on_fix(f, self.now);
        for i in 1..5 {
            self.app.tick(self.now + i * 200);
            self.work();
        }
    }
    /// The receiver errs by about so many metres.
    pub fn errs(&mut self, by: f32) {
        self.err.by = by;
    }
    /// Off and on again in the middle of a ride, at this place.
    pub fn restart(&mut self, library: &Arc<Library>, p: Pt) {
        let kept = self.app.config();
        self.app = App::new(library.atlas(), None);
        self.app.restore(kept);
        let ride = Unfinished { start: None, at: self.clock, total: Default::default(), laps: vec![], trail: vec![p; 4], apart: 8.0, highest: None, effort: Default::default(), lap_effort: Default::default(), weighted: Default::default() };
        self.app.on_net(NetEvent::Unfinished(Some(Box::new(ride))), self.now);
        self.stand(p, 3);
    }
    pub fn stand(&mut self, p: Pt, seconds: u32) {
        (0..seconds).for_each(|_| self.at(p, 0.0, 0.0));
    }
    /// Repeats a ride of the history. `each` sees the route before the app does.
    pub fn repeat(&mut self, name: String, mut each: impl FnMut(&mut Route)) {
        let mut out = vec![];
        self.desk.answer(Request::RideAgain(name), &mut |_| Err("offline".into()), |e| out.push(e));
        for mut e in out {
            if let NetEvent::Route(_, Ok(r)) = &mut e {
                each(r);
            }
            self.app.on_net(e, self.now);
        }
        self.work();
    }
}

/// What went wrong, and how often each of the shapes was ridden.
type Told = BTreeMap<&'static str, (u32, BTreeMap<&'static str, u32>)>;
const SHAPES: [&str; 6] = ["round a block", "round", "round again", "with a way to it", "there and back", "past home halfway"];

pub fn run(seed: u64, n: u32, only: Option<u32>) -> Result<(), String> {
    let mut told = Told::new();
    let show = std::env::var("SHOW").is_ok();
    for i in 0..n {
        if only.is_some_and(|o| o != i) {
            continue;
        }
        let mut d = Dice((seed * 1000 + i as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
        (0..20).for_each(|_| { d.roll(2); });
        let kind = d.roll(6);
        // Rounds of a few blocks and of a few villages. Of four smaller ones nobody could tell which of them it is: the receiver
        // errs by as much.
        let length = (500.0 * (24.0f32).powf(unit(&mut d))).max(if kind == 5 { 900.0 } else { 0.0 });
        let way = route(&shape(kind, length, &mut d));
        let l = way.length();
        // The receiver was late, and the end was too early, or a little farther on.
        let late = [0.0f32, 0.0, 10.0, 60.0, 130.0, 260.0][d.roll(6) as usize].min(l * 0.2);
        let early = [0.0f32, 0.0, 15.0, 60.0, 130.0, 260.0, -30.0, -90.0][d.roll(8) as usize].min(l * 0.2);
        let folder = std::env::temp_dir().join(format!("velo-again-{}-{seed}-{i}", std::process::id()));
        std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
        let library = Arc::new(Library::new(&folder, |_| Some((4 << 30, 3 << 30))));
        let mut u = Unit::new(&library, d);
        let at = |m: f32| crate::loops::at(&way, m.rem_euclid(l));
        // ---- the ride that goes into the history
        u.stand(at(late).0, 3);
        u.app.act(Action::Pause, u.now);
        let mut m = late;
        while m < l - early {
            let (p, c) = at(m);
            u.at(p, c, 6.0);
            m += 6.0;
        }
        u.app.act(Action::Finish, u.now);
        u.work();
        let ride = library.rides().first().map(|r| r.name.clone());
        let Some(name) = ride else { return Err(format!("ride {i} of seed {seed} is not there")) };
        // ---- the next day
        u.now += 60_000;
        u.clock += 20 * 3600;
        // Home is beside its start.
        let home = { let (p, k) = (at(0.0).0, way.pts[0].metres_per_unit()); Pt::new(p.x + ((unit(&mut u.d) * 50.0 - 25.0) / k) as i32, p.y + ((unit(&mut u.d) * 50.0 - 25.0) / k) as i32) };
        u.err.by = [4.0, 8.0, 16.0][u.d.roll(3) as usize];
        let (by, wait) = (u.err.by, [20, 60, 240][u.d.roll(3) as usize]);
        u.stand(home, 20);
        u.sounds.clear();
        // With a map there would be turns, and the end.
        let mut end = home;
        u.repeat(name, |r| {
            end = r.pts[r.pts.len() - 1];
            r.cues.push(Cue { point: r.pts.len() as u32 - 1, turn: Turn::Arrive, exit: 0, road: String::new() });
        });
        let mut bad: Vec<(&'static str, f32)> = vec![];
        // On a short round two hundred metres are not nearly nothing.
        let nearly = (l * 0.15).min(200.0);
        let mut look = |u: &mut Unit, ridden: f32, standing: bool| {
            if let (Some(_), Some(n)) = (only, u.app.nav.as_ref()) {
                if let Some(s) = n.status().filter(|_| !standing || u.now.is_multiple_of(10_000)) {
                    let next = s.next.map(|x| (n.route.cues[x.0].turn, x.1 as i32));
                    eprintln!(
                        "  {ridden:.0} m{}: {:?} along {:.0} ({:.0}) of {:.0}, off by {:.0}, to go {:.0}, to the end {:.0}, next {next:?}, \
                         backwards {}, arrived {}, begun {}, rounds {}, renewed {}",
                        if standing { ", waits" } else { "" }, s.state, s.along, n.place(), n.route.length(), s.off_by, s.remaining, s.to_end,
                        s.backwards, s.arrived, n.begun(), n.rounds, n.renewed
                    );
                }
            }
            let mut say = |w: &'static str| if !bad.iter().any(|b| b.0 == w) { bad.push((w, ridden)) };
            let s = u.app.nav.as_ref().and_then(|n| Some((*n.status()?, n)));
            let begun = ridden > (l * 0.6).min(l - 400.0);
            if u.sounds.contains(&Sound::Arrived) && !begun {
                say("arrived too early");
            }
            if u.app.nav.is_none() && !begun {
                say("the route is gone");
            }
            if let Some((s, n)) = s {
                let finish = s.next.is_some_and(|(i, m)| n.route.cues[i].turn == Turn::Arrive && m < nearly) && matches!(s.state, State::On | State::Finished) && !s.backwards;
                if finish && !begun {
                    say(if standing { "says finish before the start" } else { "says finish on the way" });
                }
                if s.state == State::Finished && !begun {
                    say("over before it began");
                }
                if standing && s.state == State::On && s.remaining < n.route.length() * 0.3 {
                    say("little to go before the start");
                }
                if (400.0..l - 400.0).contains(&ridden) && matches!(s.state, State::Off | State::Joining) {
                    say("off the route on it");
                }
            }
        };
        for _ in 0..wait {
            u.stand(home, 1);
            look(&mut u, 0.0, true);
        }
        u.err.by = 6.0;
        let mut m = 0.0;
        let mut arrived = None;
        while m < l + 60.0 {
            let (p, c) = at(m.min(l - 0.1));
            u.at(p, c, if m < l { 6.0 } else { 0.0 });
            look(&mut u, m, false);
            if u.sounds.contains(&Sound::Arrived) && arrived.is_none() {
                arrived = Some(m);
            }
            m += if m < l { 6.0 } else { 0.7 };
        }
        // Where they stop at home. If the recording went on for longer than the unit looks for its end, it may not know.
        if arrived.is_none() && metres(at(l - 0.1).0, end) < 70.0 {
            bad.push(("never arrived", l));
        }
        if u.sounds.iter().filter(|s| **s == Sound::Arrived).count() > 1 {
            bad.push(("arrived more than once", l));
        }
        let e = told.entry(SHAPES[kind as usize]).or_default();
        e.0 += 1;
        for (w, at) in &bad {
            *e.1.entry(w).or_default() += 1;
            if show {
                let r = library.rides().first().map(|r| r.name.clone()).unwrap_or_default();
                let gap = library.story(&r, 20_000).map(|s| (s.ridden.pts.len(), metres(s.ridden.pts[0], *s.ridden.pts.last().unwrap()))).ok();
                eprintln!("{i}: {w} after {at:.0} m | {} of {l:.0} m, late {late:.0}, early {early:.0}, points and gap {gap:.0?}, wander {by:.0}, waits {wait}", SHAPES[kind as usize]);
            }
        }
        std::fs::remove_dir_all(&folder).map_err(|e| e.to_string())?;
    }
    let mut wrong = 0;
    for (k, (n, b)) in &told {
        wrong += b.values().sum::<u32>();
        println!("{k:20} {n:>4} rides  {}", b.iter().map(|(w, n)| format!("{w}: {n}")).collect::<Vec<_>>().join(", "));
    }
    if wrong == 0 { Ok(()) } else { Err(format!("seed {seed}: {wrong} things went wrong")) }
}
