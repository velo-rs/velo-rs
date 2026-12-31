//! `sim stops RIDES STORE [--from 0] [--n 1000]`: routes through several places along rides that somebody really rode. RIDES and
//! STORE are as for `sim real`. Each trip is ridden twice: by somebody who goes where the unit says, rests at some stops, skips
//! one now and then and has to start the unit again on the way; and as it was really ridden, which is often another road. Some of the
//! stops are beside the road, some close together. Each has to be noticed, nobody may be sent back to one, and it has to go on.
//! With `SHOW=1` it tells of every stop.
use crate::again::Unit;
use crate::fuzz::Dice;
use crate::memory;
use crate::real::{at, clock, fixes, metres};
use library::Library;
use std::path::Path;
use std::sync::Arc;
use velo_core::geo::{bearing, sin_cos_deg, Pt};
use velo_core::nav::State;
use velo_core::nmea::Fix;
use velo_core::sound::Sound;

/// Whoever rides on for so long after a stop, and is still sent there, has been forgotten.
const LATE_M: f32 = 600.0;
/// So long after a new way it may still be told as something else than being on it.
const SETTLES_S: u32 = 40;
const MPS: f32 = 6.0;

fn apart(a: Pt, b: Pt) -> f32 {
    a.units_to(b) * a.metres_per_unit()
}
fn chance(d: &mut Dice, part: f32) -> bool {
    (d.roll(1000) as f32) < part * 1000.0
}

/// The places, and at which second of the ride somebody was there.
struct Trip {
    from: usize,
    stops: Vec<(Pt, usize)>,
}
fn trip(v: &[Fix], d: &[f32], dice: &mut Dice) -> Option<Trip> {
    let n = 2 + dice.roll(velo_core::trip::MOST as u32 - 1) as usize;
    let gaps: Vec<f32> = (0..n).map(|_| [180.0, 500.0, 1500.0, 3000.0, 6000.0, 9000.0][dice.roll(6) as usize] * (0.8 + dice.roll(400) as f32 / 1000.0)).collect();
    let all: f32 = gaps.iter().sum();
    let long = d[d.len() - 1];
    if all > long - 1500.0 {
        return None;
    }
    let start = 200.0 + (long - all - 1200.0) * dice.roll(1000) as f32 / 1000.0;
    let from = d.partition_point(|x| *x < start);
    let mut m = start;
    let mut stops: Vec<(Pt, usize)> = vec![];
    for g in gaps {
        m += g;
        let i = d.partition_point(|x| *x < m).min(v.len() - 2);
        let (mut p, q) = (at(&v[i]), at(&v[i + 1]));
        // The middle of a house, on one side of the road or the other.
        if chance(dice, 0.3) {
            let off = (15.0 + dice.roll(30) as f32) / p.metres_per_unit();
            let (s, c) = sin_cos_deg(bearing(p, q) + if chance(dice, 0.5) { 90.0 } else { -90.0 });
            p = Pt::new(p.x + (off * s) as i32, p.y - (off * c) as i32);
        }
        // The same place once more is refused by the unit.
        if stops.iter().all(|s| apart(s.0, p) > 60.0) && apart(p, at(&v[from])) > 100.0 {
            stops.push((p, i));
        }
    }
    (stops.len() > 1).then_some(Trip { from, stops })
}

#[derive(Default)]
struct Told {
    planned: f32,
    ridden: f32,
    searches: u32,
    /// Seconds in which the unit took somebody who does as it says for lost.
    lost: u32,
    /// Metres from each stop when it was said to be reached.
    reached: Vec<f32>,
    skipped: usize,
    wrong: Vec<String>,
}

fn plan(u: &mut Unit, t: &Trip) -> Result<f32, String> {
    let places: Vec<_> = t.stops.iter().enumerate().map(|(i, s)| (s.0, format!("Stop {i}"))).collect();
    // The ride itself is only here, and not in the unit.
    memory::start();
    u.app.plan_stops(&places, u.now);
    for _ in 0..60 {
        u.work();
        u.app.tick(u.now);
    }
    let long = u.app.planned().ok_or("the plan is not complete")??;
    u.app.start_way(u.now);
    u.work();
    if u.app.stops_left() == t.stops.len() { Ok(long) } else { Err(format!("{} stops of {}", u.app.stops_left(), t.stops.len())) }
}

/// Goes where the unit says.
fn follow(show: bool, library: &Arc<Library>, v: &[Fix], t: &Trip, dice: &mut Dice) -> Result<Told, String> {
    let mut u = Unit::new(library, Dice(dice.0 | 1));
    u.desk.room = memory::room;
    u.clock = clock(&v[t.from]);
    let mut p = at(&v[t.from]);
    u.stand(p, 5);
    let mut told = Told { planned: plan(&mut u, t)?, ..Told::default() };
    u.ways = 0;
    u.errs([3.0, 6.0, 10.0][dice.roll(3) as usize]);
    u.sounds.clear();
    let skip = chance(dice, 0.3).then(|| dice.roll(t.stops.len() as u32 - 1) as usize);
    let restart = chance(dice, 0.6).then(|| told.planned * (0.1 + dice.roll(800) as f32 / 1000.0));
    let (mut restarted, mut known, mut m, mut since) = (false, None, 0.0f32, 0);
    let most = (told.planned * 1.6 / MPS) as u32 + 600;
    for second in 0..most {
        let i = t.stops.len() - u.app.stops_left();
        if skip == Some(i) && told.skipped == 0 && i + 1 < t.stops.len() {
            u.app.skip_stop(u.now);
            u.work();
            told.skipped = 1;
            continue;
        }
        if restart.is_some_and(|r| told.ridden > r) && !restarted {
            restarted = true;
            let left = u.app.stops_left();
            u.restart(library, p);
            if u.app.stops_left() != left {
                told.wrong.push(format!("{} stops after a restart, and {left} before", u.app.stops_left()));
            }
        }
        // Along the way, or to where it begins.
        let mut course = 0.0;
        let mut v = 0.0;
        if let Some(n) = u.app.way() {
            let r = &n.route;
            let id = (r.pts.len(), r.pts[0], r.pts[r.pts.len() - 1]);
            if known != Some(id) {
                (known, m, since) = (Some(id), 0.0, second);
            }
            let to = if apart(p, r.pts[0]) > MPS && m == 0.0 {
                p.lerp(r.pts[0], MPS / apart(p, r.pts[0]))
            } else {
                m = (m + MPS).min(r.length());
                let j = r.dist.partition_point(|x| *x <= m).clamp(1, r.pts.len() - 1);
                let (a, b) = (r.dist[j - 1], r.dist[j]);
                r.pts[j - 1].lerp(r.pts[j], if b > a { (m - a) / (b - a) } else { 0.0 })
            };
            let far = apart(p, to);
            (course, v) = (bearing(p, to), if far > 0.5 { MPS } else { 0.0 });
            told.ridden += far;
            p = to;
        }
        u.at(p, course, v);
        let good = u.app.way().and_then(|n| n.status()).is_none_or(|s| matches!(s.state, State::On | State::Finished) && !s.backwards);
        told.lost += u32::from(!good && second > since + SETTLES_S);
        if show && (!good || skip == Some(i) || second % 60 == 0 || second < since + 12) {
            let s = u.app.way().and_then(|n| n.status()).map(|s| format!("{:?} left {:.0} off {:.0}{}", s.state, s.remaining, s.off_by, if s.backwards { " backwards" } else { "" }));
            println!("    follows {second} s, stop {i} at {:.0} m: {}", t.stops.get(i).map_or(0.0, |s| apart(p, s.0)), s.unwrap_or("no way".into()));
        }
        let n = u.sounds.iter().filter(|s| **s == Sound::Arrived).count();
        if n > 0 {
            u.sounds.clear();
            told.reached.extend(t.stops[i..].iter().take(n).map(|s| apart(p, s.0)));
            if u.app.stops_left() == 0 {
                break;
            }
            if chance(dice, 0.4) {
                let left = u.app.stops_left();
                u.stand(p, 30 + dice.roll(600));
                if u.app.stops_left() != left {
                    told.wrong.push(format!("a rest at stop {i} counted for the next one"));
                }
            }
        }
    }
    told.searches = u.ways;
    let due = t.stops.len() - told.skipped;
    if told.reached.len() != due {
        told.wrong.push(format!("{} of {due} stops reached", told.reached.len()));
    }
    if let Some(far) = told.reached.iter().copied().find(|m| *m > 120.0) {
        told.wrong.push(format!("told {far:.0} m before a stop"));
    }
    if told.lost > 20 {
        told.wrong.push(format!("taken for lost for {} s", told.lost));
    }
    if told.skipped == 0 && told.ridden > told.planned * 1.15 + 300.0 {
        told.wrong.push(format!("{:.1} km ridden and {:.1} planned", told.ridden / 1000.0, told.planned / 1000.0));
    }
    Ok(told)
}

/// Goes where that rider went.
fn as_ridden(show: bool, library: &Arc<Library>, v: &[Fix], d: &[f32], t: &Trip, dice: &mut Dice) -> Result<Told, String> {
    let mut u = Unit::new(library, Dice(dice.0 | 1));
    u.desk.room = memory::room;
    u.clock = clock(&v[t.from]) - 30;
    u.stand(at(&v[t.from]), 5);
    let mut told = Told { planned: plan(&mut u, t)?, ..Told::default() };
    u.ways = 0;
    u.sounds.clear();
    let last = t.stops[t.stops.len() - 1].1;
    told.ridden = d[last] - d[t.from];
    // How near they have been to the stop that is next.
    let mut nearest = f32::MAX;
    for i in t.from..v.len().min(last + 400) {
        u.now += if i == t.from { 1000 } else { (clock(&v[i]) - clock(&v[i - 1])).min(20_000) * 1000 };
        u.feed(v[i]);
        let k = told.reached.len();
        if show && apart(at(&v[i]), t.stops[k].0) < 200.0 {
            let s = u.app.way().and_then(|n| n.status().map(|s| format!("{:?} left {:.0} off {:.0}{}, the road ends {:.0} m from it", s.state, s.remaining, s.off_by, if s.backwards { " backwards" } else { "" }, apart(n.route.pts[n.route.pts.len() - 1], t.stops[k].0))));
            println!("    stop {k} at {:.0} m, {:.1} m/s: {}", apart(at(&v[i]), t.stops[k].0), v[i].speed_mps, s.unwrap_or("no way".into()));
        }
        nearest = nearest.min(apart(at(&v[i]), t.stops[k].0));
        if u.sounds.contains(&Sound::Arrived) {
            u.sounds.clear();
            told.reached.push(nearest);
            // They were nearer later. Whoever comes past twice has been there the first time.
            let early = d[t.stops[k].1] - d[i];
            if early > 150.0 && nearest > 20.0 + apart(at(&v[t.stops[k].1]), t.stops[k].0) {
                told.wrong.push(format!("stop {k} counted {early:.0} m too early, {nearest:.0} m away"));
            }
            if nearest > 160.0 {
                told.wrong.push(format!("stop {k} counted, and they were {nearest:.0} m from it"));
            }
            nearest = f32::MAX;
            if u.app.stops_left() == 0 {
                break;
            }
            continue;
        }
        // The last one has its own rules, which `sim there` looks at.
        if k + 1 < t.stops.len() && d[i] - d[t.stops[k].1] > LATE_M {
            told.wrong.push(format!("sent back to stop {k}, {:.0} m after it, which was {nearest:.0} m away", d[i] - d[t.stops[k].1]));
            break;
        }
        if d[i] - d[last] > 500.0 {
            break;
        }
    }
    told.searches = u.ways;
    Ok(told)
}

pub fn run(folder: &str, store: &str, from: usize, n: usize) -> Result<(), String> {
    let folder = Path::new(folder);
    let pairs = std::fs::read_to_string(folder.join("pairs.tsv")).map_err(|e| e.to_string())?;
    let mut rides: Vec<&str> = pairs.lines().flat_map(|l| l.split('\t').take(2)).collect();
    rides.sort_unstable();
    rides.dedup();
    let show = std::env::var("SHOW").is_ok();
    let chip = std::env::temp_dir().join(format!("velo-stops-{}-{from}", std::process::id()));
    std::fs::create_dir_all(chip.join("VELO")).map_err(|e| e.to_string())?;
    std::os::unix::fs::symlink(std::fs::canonicalize(store).map_err(|e| e.to_string())?.join("VELO/MAPS"), chip.join("VELO/MAPS")).map_err(|e| e.to_string())?;
    let library = Arc::new(Library::new(&chip, |_| Some((4 << 30, 3 << 30))));
    let mut bad = 0;
    for (k, name) in rides.iter().enumerate().skip(from).take(n) {
        let v = fixes(&folder.join(format!("{name}.txt")))?;
        let d = metres(&v);
        let mut dice = Dice((k as u64 + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
        (0..20).for_each(|_| { dice.roll(2); });
        for j in 0..3 {
            let Some(t) = trip(&v, &d, &mut dice) else { continue };
            for (what, r) in [("follows", follow(show, &library, &v, &t, &mut dice)), ("as ridden", as_ridden(show, &library, &v, &d, &t, &mut dice))] {
                let r = r.unwrap_or_else(|e| Told { wrong: vec![format!("no plan: {e}")], ..Told::default() });
                println!(
                    "{k}.{j}\t{what}\t{} stops\t{:.1} km planned\t{:.1} ridden\tsearches {}\tlost {} s\treached {}\tskipped {}\t{}",
                    t.stops.len(), r.planned / 1000.0, r.ridden / 1000.0, r.searches, r.lost, r.reached.len(), r.skipped,
                    if r.wrong.is_empty() { "ok".into() } else { r.wrong.join("; ") }
                );
                if show {
                    println!("    metres from each stop: {:?}", r.reached.iter().map(|m| *m as i32).collect::<Vec<_>>());
                }
                bad += r.wrong.len();
            }
        }
    }
    let _ = std::fs::remove_file(chip.join("VELO/MAPS"));
    let _ = std::fs::remove_dir_all(&chip);
    if bad == 0 { Ok(()) } else { Err(format!("{bad} things to look at")) }
}
