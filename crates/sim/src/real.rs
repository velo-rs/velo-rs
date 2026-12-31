//! `sim real RIDES STORE [--from 0] [--n 1000]`: rides that somebody really rode, and rode again another day. The first is
//! recorded, saved and repeated from the history, and the second one follows it: the receiver was wrong in both, and each time
//! in another way. RIDES holds `pairs.tsv` with two names on each line, and a file with `seconds lat lon metres` for each of
//! them; STORE the maps. With `SHOW=1` it says where something was not right, with `SHOW=2` also where it was every `STEP` metres, and with `SAVER=1` the battery saver is on, and
//! it says how long the screen was light, and how long before each turn.
use crate::again::Unit;
use crate::fuzz::Dice;
use library::Library;
use std::path::Path;
use std::sync::Arc;
use velo_core::geo::{bearing, closest_on_segment, turn, Pt};
use velo_core::nav::State;
use velo_core::nmea::Fix;
use velo_core::route::{Route, Turn};
use velo_core::setup::Action;
use velo_core::sound::Sound;

/// The unit does not believe a receiver that is years behind. Sixteen years later it is the same time of the year.
const LATER: u32 = 5844 * 86_400;
/// For the oldest rides that is not enough, and it takes four more.
const BELIEVED: u32 = 1_700_000_000;

/// What the receiver has said, one position a second. While nothing was written down, nothing moved, or there was no signal.
pub fn fixes(file: &Path) -> Result<Vec<Fix>, String> {
    let text = std::fs::read_to_string(file).map_err(|e| format!("{}: {e}", file.display()))?;
    let points: Vec<(u32, Pt, f32)> = text.lines().filter_map(|l| {
        let mut w = l.split(' ');
        let (t, lat, lon, e) = (w.next()?.parse::<u32>().ok()?, w.next()?.parse().ok()?, w.next()?.parse().ok()?, w.next()?.parse().ok()?);
        Some((t + LATER, Pt::from_lat_lon(lat, lon), e))
    }).collect();
    let more = if points.first().is_some_and(|p| p.0 < BELIEVED) { 1461 * 86_400 } else { 0 };
    let points: Vec<_> = points.into_iter().map(|(t, p, e)| (t + more, p, e)).collect();
    let mut all: Vec<(u32, Pt, f32)> = vec![];
    for w in points.windows(2) {
        let ((t, p, e), (u, q, f)) = (w[0], w[1]);
        // A gap of a few seconds is how some units save room.
        let n = if u - t <= 15 { u - t } else { 1 };
        all.extend((0..n).map(|i| (t + i, p.lerp(q, i as f32 / n as f32), e + (f - e) * i as f32 / n as f32)));
    }
    Ok((0..all.len()).map(|i| {
        let (a, b) = (all[i.saturating_sub(1)], all[(i + 1).min(all.len() - 1)]);
        let mps = a.1.units_to(b.1) * a.1.metres_per_unit() / (b.0 - a.0).max(1) as f32;
        Fix { pos: Some(all[i].1), speed_mps: mps, course: (mps > 0.8).then(|| bearing(a.1, b.1)), sats: 9, hdop: 1.0, alt_m: Some(all[i].2), time_s: Some(all[i].0 % 86_400), day: Some(all[i].0 / 86_400) }
    }).collect())
}
pub fn clock(f: &Fix) -> u32 {
    f.day.unwrap() * 86_400 + f.time_s.unwrap()
}
pub fn at(f: &Fix) -> Pt {
    f.pos.unwrap()
}

/// Where on the route the rider really was in each second, as somebody sees it who knows the whole ride: the way along the
/// line that fits best all in all. Nothing while they were beside it.
pub fn truth(r: &Route, v: &[Fix], d: &[f32]) -> Vec<Option<f32>> {
    const FAR: f32 = 45.0;
    const BESIDE: f32 = 7.0;
    let k = at(&v[0]).metres_per_unit();
    // Every tenth metre of riding is enough.
    let mut some: Vec<usize> = vec![0];
    for i in 1..v.len() {
        if d[i] - d[some[some.len() - 1]] >= 10.0 {
            some.push(i);
        }
    }
    struct Spot {
        along: f32,
        cost: f32,
        from: usize,
    }
    // The first one of each second is being beside the route.
    let mut all: Vec<Vec<Spot>> = vec![];
    for (n, &i) in some.iter().enumerate() {
        let p = at(&v[i]);
        let mut spots = vec![Spot { along: -1.0, cost: BESIDE, from: 0 }];
        let mut best: Option<(f32, f32)> = None;
        for j in 0..r.pts.len() - 1 {
            let (a, b) = (r.pts[j], r.pts[j + 1]);
            // Far away in one direction is far away.
            let near = (a.x.min(b.x) - p.x).max(p.x - a.x.max(b.x)).max((a.y.min(b.y) - p.y).max(p.y - a.y.max(b.y))) as f32 * k < FAR;
            let found = near.then(|| closest_on_segment(p, a, b)).map(|(t, u)| (u * k, r.dist[j] + (r.dist[j + 1] - r.dist[j]) * t)).filter(|x| x.0 < FAR);
            let other = v[i].course.filter(|_| v[i].speed_mps > 2.0).is_some_and(|c| turn(c, bearing(a, b)).abs() > 90.0);
            let cost = found.map(|(m, s)| ((m / 12.0) * (m / 12.0) / 2.0 + if other { 6.0 } else { 0.0 }, s));
            match (cost, best) {
                (Some(c), b) if b.is_none_or(|b| c.0 < b.0 && c.1 - b.1 < 60.0) => best = Some(c),
                (Some(c), Some(b)) if c.1 - b.1 >= 60.0 => {
                    spots.push(Spot { along: b.1, cost: b.0, from: 0 });
                    best = Some(c);
                }
                (None, Some(b)) => {
                    spots.push(Spot { along: b.1, cost: b.0, from: 0 });
                    best = None;
                }
                _ => {}
            }
        }
        if let Some(b) = best {
            spots.push(Spot { along: b.1, cost: b.0, from: 0 });
        }
        if n > 0 {
            let went = d[i] - d[some[n - 1]];
            for s in &mut spots {
                let step = |o: &Spot| match (o.along < 0.0, s.along < 0.0) {
                    (true, true) => 0.0,
                    (true, false) | (false, true) => 6.0,
                    _ => ((s.along - o.along - went).abs() / 12.0).min(20.0),
                };
                let (c, from) = all[n - 1].iter().enumerate().map(|(q, o)| (o.cost + step(o), q)).min_by(|a, b| a.0.total_cmp(&b.0)).unwrap();
                (s.cost, s.from) = (s.cost + c, from);
            }
        }
        all.push(spots);
    }
    let mut out = vec![None; v.len()];
    let mut q = (0..all[all.len() - 1].len()).min_by(|a, b| all[all.len() - 1][*a].cost.total_cmp(&all[all.len() - 1][*b].cost)).unwrap();
    for n in (0..all.len()).rev() {
        let s = &all[n][q];
        let to = some.get(n + 1).copied().unwrap_or(v.len());
        out[some[n]..to].fill(Some(s.along).filter(|a| *a >= 0.0));
        q = s.from;
    }
    out
}

/// The same for whoever passes the same road several times, as on a circuit: in which of the laps they were. That is only
/// told by what came before and after, so here it is not forgotten while they were beside the route.
pub fn laps(r: &Route, v: &[Fix], d: &[f32]) -> Vec<Option<f32>> {
    const FAR: f32 = 35.0;
    /// What being beside it costs for each metre, and being suddenly somewhere else at most.
    const BESIDE: f32 = 0.5;
    const LEAP: f32 = 1500.0;
    #[derive(Clone, Copy)]
    struct Spot {
        along: f32,
        cost: f32,
        from: usize,
        there: bool,
    }
    let k = at(&v[0]).metres_per_unit();
    let mut some: Vec<usize> = vec![0];
    for i in 1..v.len() {
        if d[i] - d[some[some.len() - 1]] >= 30.0 && v[i].course.is_some() {
            some.push(i);
        }
    }
    let mut all: Vec<Vec<Spot>> = vec![vec![Spot { along: 0.0, cost: 0.0, from: 0, there: false }]];
    for w in some.windows(2) {
        let (p, went) = (at(&v[w[1]]), d[w[1]] - d[w[0]]);
        let was = &all[all.len() - 1];
        // Those who are beside it, or cannot be seen on it, would go on as far as they ride.
        let mut now: Vec<Spot> = was.iter().enumerate().map(|(q, o)| Spot { along: o.along + went, cost: o.cost + went * BESIDE, from: q, there: false }).collect();
        let mut here: Vec<(f32, f32)> = vec![];
        for j in 0..r.pts.len() - 1 {
            let (a, b) = (r.pts[j], r.pts[j + 1]);
            if (a.x.min(b.x) - p.x).max(p.x - a.x.max(b.x)).max((a.y.min(b.y) - p.y).max(p.y - a.y.max(b.y))) as f32 * k >= FAR || turn(v[w[1]].course.unwrap(), bearing(a, b)).abs() > 70.0 {
                continue;
            }
            let (t, u) = closest_on_segment(p, a, b);
            let (m, s) = (u * k, r.dist[j] + (r.dist[j + 1] - r.dist[j]) * t);
            match here.last_mut().filter(|l| s - l.1 < 100.0) {
                _ if m >= FAR => {}
                Some(l) if m < l.0 => *l = (m, s),
                Some(_) => {}
                None => here.push((m, s)),
            }
        }
        now.extend(here.iter().map(|&(m, s)| {
            let (cost, from) = was.iter().enumerate().map(|(q, o)| {
                let off = ((s - o.along - went).abs() - 10.0).max(0.0);
                (o.cost + off.min(LEAP) + off * 0.02 + m * 0.1, q)
            }).min_by(|a, b| a.0.total_cmp(&b.0)).unwrap();
            Spot { along: s, cost, from, there: true }
        }));
        // Of those at the same place one is enough.
        now.sort_by(|a, b| a.cost.total_cmp(&b.cost));
        let mut keep: Vec<Spot> = vec![];
        for s in now {
            if keep.len() < 120 && !keep.iter().any(|o| (o.along - s.along).abs() < 20.0) {
                keep.push(s);
            }
        }
        all.push(keep);
    }
    let mut out = vec![None; v.len()];
    let mut q = 0;
    for n in (0..all.len()).rev() {
        let s = all[n][q];
        out[some[n]..some.get(n + 1).copied().unwrap_or(v.len())].fill(s.there.then_some(s.along));
        q = s.from;
    }
    out
}

pub struct Told {
    pub km: f32,
    bad: Vec<String>,
    /// Seconds on the route, and how many of them the unit called off it, the wrong way, or took for another place on it, or
    /// for another lap of a circuit.
    on: u32,
    off: u32,
    wrong: u32,
    place: u32,
    lap: u32,
    /// And seconds on it in which it led them somewhere else, and how often it looked for a way.
    led: u32,
    ways: u32,
    turns: u32,
    /// Turns that this rider did not take there, although on the route.
    not_taken: u32,
    notes: Vec<String>,
}
impl Told {
    fn say(&mut self, w: String) {
        if !self.bad.iter().any(|b| b.split(':').next() == w.split(':').next()) {
            self.bad.push(w);
        }
    }
}

pub fn metres(v: &[Fix]) -> Vec<f32> {
    let mut d = vec![0.0f32];
    for w in v.windows(2) {
        d.push(d[d.len() - 1] + at(&w[0]).units_to(at(&w[1])) * at(&w[0]).metres_per_unit());
    }
    d
}
/// Metres from a place to the route there.
fn aside(r: &Route, along: f32, p: Pt) -> f32 {
    let j = r.dist.partition_point(|x| *x < along).clamp(1, r.pts.len() - 1);
    closest_on_segment(p, r.pts[j - 1], r.pts[j]).1 * p.metres_per_unit()
}
/// How far the rider turned on the metres before and after a place.
pub fn turned(v: &[Fix], d: &[f32], i: usize) -> f32 {
    let p = |m: f32| at(&v[d.partition_point(|x| *x < d[i] + m).min(v.len() - 1)]);
    let (a, b, c, e) = (p(-45.0), p(-15.0), p(15.0), p(45.0));
    if a == b || c == e { 0.0 } else { turn(bearing(a, b), bearing(c, e)) }
}

pub fn follow(folder: &Path, store: &Path, one: &str, two: &str, seed: u64) -> Result<Told, String> {
    let (first, second) = (fixes(&folder.join(format!("{one}.txt")))?, fixes(&folder.join(format!("{two}.txt")))?);
    let chip = std::env::temp_dir().join(format!("velo-real-{}-{one}-{two}", std::process::id()));
    std::fs::create_dir_all(chip.join("VELO")).map_err(|e| e.to_string())?;
    std::os::unix::fs::symlink(std::fs::canonicalize(store.join("VELO/MAPS")).map_err(|e| e.to_string())?, chip.join("VELO/MAPS")).map_err(|e| e.to_string())?;
    let r = ride(&first, &second, &chip, seed);
    std::fs::remove_file(chip.join("VELO/MAPS")).map_err(|e| e.to_string())?;
    std::fs::remove_dir_all(&chip).map_err(|e| e.to_string())?;
    r
}

fn ride(first: &[Fix], second: &[Fix], chip: &Path, seed: u64) -> Result<Told, String> {
    let library = Arc::new(Library::new(chip, |_| Some((4 << 30, 3 << 30))));
    let mut u = Unit::new(&library, Dice(seed | 1));
    let show = std::env::var("SHOW").is_ok_and(|v| v == "2");
    let step = std::env::var("STEP").ok().and_then(|v| v.parse().ok()).unwrap_or(5000.0f32);
    // Longer stops are only as long as it takes to see what the unit does then.
    let next = |v: &[Fix], i: usize| if i == 0 { 1000 } else { (clock(&v[i]) - clock(&v[i - 1])).min(20_000) * 1000 };
    // ---- the ride that goes into the history
    u.app.act(Action::Pause, u.now);
    for (i, f) in first.iter().enumerate() {
        u.now += next(first, i);
        u.app.on_fix(*f, u.now);
        u.app.tick(u.now + 500);
        u.work();
    }
    u.app.act(Action::Finish, u.now);
    u.work();
    let name = library.rides().first().map(|r| r.name.clone()).ok_or("the ride was not saved")?;
    // ---- another day
    (u.now, u.clock) = (u.now + 60_000, clock(&second[0]) - 200);
    let home = at(&second[0]);
    u.stand(home, 10);
    u.sounds.clear();
    let mut route = Route::new(String::new(), vec![], vec![], vec![]);
    u.repeat(name, |r| route = crate::memory::aside(|| r.clone()));
    if route.pts.len() < 2 {
        return Err("no route".into());
    }
    let l = route.length();
    let mut t = Told { km: l / 1000.0, bad: vec![], on: 0, off: 0, wrong: 0, place: 0, lap: 0, led: 0, ways: 0, turns: route.cues.iter().filter(|c| c.turn != Turn::Arrive).count() as u32, not_taken: 0, notes: vec![] };
    let d = metres(second);
    let all = d[d.len() - 1];
    let real = truth(&route, second, &d);
    // Whoever rides up and down the same hill, and another day more often, is on any of these parts of it.
    let on: Vec<f32> = real.iter().flatten().copied().collect();
    let in_order = on.windows(2).all(|w| w[1] > w[0] - 200.0);
    let lap = if in_order { vec![] } else { laps(&route, second, &d) };
    for _ in 0..60 {
        u.stand(home, 1);
        if u.app.nav.is_none() || u.sounds.contains(&Sound::Arrived) {
            t.say("over before the start".into());
        }
        if u.app.nav.as_ref().is_some_and(|n| n.status().is_some_and(|s| matches!(s.state, State::On | State::Finished) && s.next.is_some_and(|(i, m)| n.route.cues[i].turn == Turn::Arrive && m < 200.0))) {
            t.say("says finish before the start".into());
        }
    }
    u.ways = 0;
    let saver = std::env::var("SAVER").is_ok();
    u.app.set(velo_core::dev::Setting::Saver, saver);
    // Seconds, those with light, since when it is light; and for each turn how long it had been when it was time to act.
    let (mut seconds, mut light, mut lit, mut leads) = (0u32, 0u32, None::<u32>, vec![]);
    let mut arrived: Vec<f32> = vec![];
    // A loop begins where the rider came onto it: then the metres are counted from there.
    let (mut renewed, mut shift, mut turned_round) = (0, None::<f32>, None::<f32>);
    // Since when it says something else than what is true.
    let mut since: Option<(usize, &str)> = None;
    for (i, f) in second.iter().enumerate() {
        u.now += next(second, i);
        let ways = u.ways;
        u.feed(*f);
        lit = if u.app.dark() { None } else { lit.or(Some(u.now)) };
        (seconds, light) = (seconds + 1, light + u32::from(lit.is_some()));
        if u.sounds.contains(&Sound::TurnNow) {
            leads.push(lit.map_or(0, |t| (u.now - t) / 1000));
        }
        if u.sounds.contains(&Sound::Arrived) {
            arrived.push(d[i]);
            // The ride may have gone on past the place where it began, or this rider began and ends somewhere else.
            let door = at(f).units_to(route.pts[0]) * at(f).metres_per_unit() < 80.0;
            if real[i].is_some_and(|s| l - s > 400.0) && all - d[i] > 400.0 && !door && u.app.nav.as_ref().is_none_or(|n| n.renewed == 0) {
                t.say(format!("arrived too early: at {:.1} of {:.1} km", d[i] / 1000.0, all / 1000.0));
            }
        }
        u.sounds.clear();
        let Some(n) = u.app.nav.as_ref() else { continue };
        let Some(s) = n.status().copied() else { continue };
        // On it without a break for 150 metres: whoever comes from somewhere else has to be found first.
        let sure = arrived.is_empty() && f.speed_mps > 2.0 && d[i] > 150.0 && real[d.partition_point(|x| *x < d[i] - 150.0)..=i].iter().all(|r| r.is_some());
        if n.renewed != renewed {
            (renewed, shift, turned_round) = (n.renewed, None, None);
        }
        let r = &n.route;
        let k = r.dist.partition_point(|x| *x < n.place()).min(r.pts.len() - 1);
        let near = r.pts[k].units_to(at(f)) * at(f).metres_per_unit() < 250.0;
        if let Some(m) = real[i].filter(|_| shift.is_none() && near && n.begun()) {
            shift = Some(if (n.place() - m).abs() < 400.0 { 0.0 } else { n.place() - m });
        }
        let elsewhere = |m: f32| shift.is_some_and(|x| in_order && { let e = (n.place() - m - x).rem_euclid(r.length()); e.min(r.length() - e) > 400.0 });
        // Where they are found at first tells nothing then, unless the loop has been begun somewhere else.
        if let Some(m) = lap.get(i).copied().flatten().filter(|_| turned_round.is_none() && n.begun()) {
            turned_round = Some(if renewed == 0 { 0.0 } else { n.place() - m });
        }
        let another = |m: f32| turned_round.is_some_and(|x| { let e = n.place() - m - x; let e = if renewed == 0 { e.abs() } else { let e = e.rem_euclid(r.length()); e.min(r.length() - e) }; e > 600.0 });
        let is = match real[i].filter(|_| sure) {
            None => None,
            Some(_) if matches!(s.state, State::Off | State::Joining) => Some("off"),
            Some(_) if s.backwards => Some("wrong way"),
            Some(m) if n.begun() && elsewhere(m) => Some("elsewhere"),
            Some(_) if n.begun() && lap.get(i).copied().flatten().is_some_and(another) => Some("in another lap"),
            _ => None,
        };
        t.on += u32::from(sure);
        t.off += u32::from(is == Some("off"));
        t.wrong += u32::from(is == Some("wrong way"));
        t.place += u32::from(is == Some("elsewhere"));
        t.lap += u32::from(is == Some("in another lap"));
        t.led += u32::from(sure && u.app.on_a_way());
        t.ways += u32::from(sure && u.ways > ways);
        if s.off_by > 1e7 {
            t.say("a route that is nowhere".into());
        }
        if is != since.map(|x| x.1) {
            if let Some((j, w)) = since.filter(|x| i - x.0 > 9) {
                let mut far: Vec<f32> = (j.saturating_sub(4)..i).filter_map(|k| real[k].map(|m| aside(&route, m, at(&second[k])))).collect();
                far.sort_by(f32::total_cmp);
                let (half, most) = (far.get(far.len() / 2).unwrap_or(&0.0), far.last().unwrap_or(&0.0));
                t.notes.push(format!(
                    "{w} for {} s and {:.0} m, at {:.2} km of the route, {:.0} m of the ride, {half:.0} m aside, at most {most:.0} m",
                    i - j, d[i] - d[j], real[j].unwrap_or(0.0) / 1000.0, d[j]
                ));
            }
            since = is.map(|w| (i, w));
        }
        if show && (d[i] / step) as u32 != (d[i.saturating_sub(1)] / step) as u32 || show && all - d[i] < 400.0 && i % 10 == 0 {
            println!(
                "      at {:.2} of {:.2} km: {:?} along {:.2}, really {:.2?}, lap {:.2?}, to go {:.2} of {:.2}, begun {}, backwards {}, arrived {}",
                d[i] / 1000.0, all / 1000.0, s.state, n.place() / 1000.0, real[i].map(|m| m / 1000.0), lap.get(i).copied().flatten().map(|m| m / 1000.0), s.remaining / 1000.0, l / 1000.0,
                n.begun(), s.backwards, s.arrived
            );
        }
    }
    if saver {
        leads.sort_unstable();
        t.notes.push(format!("light for {light} of {seconds} s; at {} turns since {leads:?} s", leads.len()));
    }
    u.stand(at(&second[second.len() - 1]), 90);
    arrived.extend(u.sounds.iter().filter(|s| **s == Sound::Arrived).map(|_| all));
    // Whoever rode to the end of it at last has arrived.
    let end = real[d.partition_point(|x| *x < all - 1500.0)..].iter().flatten().fold(0.0f32, |a, b| a.max(*b));
    if arrived.is_empty() && l - end < 30.0 && u.app.nav.as_ref().is_none_or(|n| n.renewed == 0) {
        t.say("never arrived".into());
    }
    // Later on they may have been there once more.
    if arrived.windows(2).any(|w| w[1] - w[0] < 1000.0) {
        t.say(format!("arrived more than once: at {:.2?} of {:.2} km", arrived.iter().map(|m| m / 1000.0).collect::<Vec<_>>(), all / 1000.0));
    }
    if t.lap > 60 {
        t.say(format!("lost count of the laps: for {} of {} s", t.lap, t.on));
    }
    // Whether this rider turned there as the unit says.
    for c in &route.cues {
        let m = route.dist[c.point as usize];
        let Some(i) = (1..second.len()).find(|&i| matches!((real[i - 1], real[i]), (Some(a), Some(b)) if a <= m && b >= m && b - a < 60.0)) else { continue };
        let a = turned(second, &d, i);
        let no = match c.turn {
            Turn::Left | Turn::SharpLeft => a > -25.0,
            Turn::Right | Turn::SharpRight => a < 25.0,
            Turn::UTurn => a.abs() < 100.0,
            _ => false,
        };
        if no {
            t.not_taken += 1;
            t.notes.push(format!("{:?} at {:.2} km, but turned {a:.0} degrees", c.turn, m / 1000.0));
        }
    }
    Ok(t)
}

pub fn run(folder: &str, store: &str, from: usize, n: usize) -> Result<(), String> {
    let folder = Path::new(folder);
    let pairs = std::fs::read_to_string(folder.join("pairs.tsv")).map_err(|e| e.to_string())?;
    let (mut bad, show) = (0, std::env::var("SHOW").is_ok());
    for (i, l) in pairs.lines().enumerate().skip(from).take(n) {
        let w: Vec<&str> = l.split('\t').collect();
        let t = follow(folder, Path::new(store), w[0], w[1], i as u64)?;
        println!(
            "{i}\t{:.1} km\t{} s on it\toff {}\twrong way {}\telsewhere {}\tled away {}\tways {}\tturns {}\tnot taken {}\t{}",
            t.km, t.on, t.off, t.wrong, t.place, t.led, t.ways, t.turns, t.not_taken,
            if t.bad.is_empty() { "ok".into() } else { t.bad.join("; ") }
        );
        if show {
            t.notes.iter().for_each(|f| println!("    {f}"));
        }
        bad += t.bad.len();
    }
    if bad == 0 { Ok(()) } else { Err(format!("{bad} things went wrong")) }
}
