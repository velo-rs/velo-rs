//! `sim loops MAP.vpak [--n 20] [--seed 1]`: loops over real roads, ridden in all the ways people ride them,
//! with a receiver that wanders. Counts what the navigation gets wrong.
use crate::far::place;
use crate::fuzz::Dice;
use std::collections::BTreeMap;
use velo_core::geo::{bearing, Pt};
use velo_core::map::Atlas;
use velo_core::nav::{Navigator, State};
use velo_core::roads::{cues, find, Goal, Rider, Taste};
use velo_core::route::Route;

pub fn metres(a: Pt, b: Pt) -> f32 {
    a.units_to(b) * a.metres_per_unit()
}

/// Out over two other places and back to the start.
pub fn round_trip(maps: &Atlas, d: &mut Dice, km: f32) -> Option<Route> {
    let a = place(maps, d, None)?;
    let b = place(maps, d, Some((a, km)))?;
    let c = place(maps, d, Some((a, km)))?;
    if metres(b, c) < km * 500.0 {
        return None;
    }
    let mut pts = vec![a];
    for (from, to) in [(a, b), (b, c), (c, a)] {
        let r = find(maps, Rider { at: from, course: None, taste: Taste { paved: true, ..Taste::default() } }, &Goal::To(to), || usize::MAX).ok()?;
        pts.extend(r.pts.iter().skip(1));
    }
    pts.push(a);
    pts.dedup();
    let mut r = Route::new("Round".into(), pts, vec![], vec![]);
    r.cues = cues(maps, &r, || usize::MAX)?;
    Some(r)
}

pub fn at(r: &Route, m: f32) -> (Pt, f32) {
    let i = r.dist.partition_point(|x| *x <= m).clamp(1, r.pts.len() - 1);
    let t = ((m - r.dist[i - 1]) / (r.dist[i] - r.dist[i - 1]).max(0.01)).clamp(0.0, 1.0);
    let mut j = i;
    while j > 1 && r.pts[j - 1] == r.pts[j] {
        j -= 1;
    }
    (r.pts[i - 1].lerp(r.pts[i], t), bearing(r.pts[j - 1], r.pts[j]))
}

/// What the start may be away from the place where the ride began, and a bit for the receiver: where a road is ridden out
/// and back, it is clear only after a while which of the two it is.
const SLACK: f32 = 220.0;
static TRACE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

struct Told {
    /// Metres ridden when it first said that the end is reached.
    arrived: Option<f32>,
    /// Seconds off the route, and against it, although neither is so.
    off: u32,
    wrong: u32,
    /// Metres to go after a quarter of the ride.
    left: f32,
    /// Metres ridden when the metres to go jumped by more than 300.
    jumps: Vec<f32>,
    turns: Vec<Pt>,
}

/// Rides from one place on the loop so far round it. Stands for a while first, as everybody does.
fn ride(r: &Route, path: &Route, from: f32, far: f32, d: &mut Dice) -> Told {
    let l = path.length();
    let mut n = Navigator::new(r.clone());
    let mut t = Told { arrived: None, off: 0, wrong: 0, left: 0.0, jumps: vec![], turns: vec![] };
    let (mut e, mut u, mut m, mut last) = (0.0f32, 0.0f32, 0.0f32, None::<f32>);
    let (mut second, mut quarter) = (0u32, false);
    let k = r.pts[0].metres_per_unit();
    // And a little farther: they may have been taken to begin somewhat later than they did.
    while m < far + SLACK {
        let v = if second < 15 { 0.0 } else { 6.5 };
        m += v;
        second += 1;
        // The error drifts, and it is up to about 12 m.
        e = e * 0.96 + (d.roll(2001) as f32 / 1000.0 - 1.0) * 2.0;
        u = u * 0.96 + (d.roll(2001) as f32 / 1000.0 - 1.0) * 2.0;
        let (p, c) = at(path, (from + m) % l);
        let s = n.update(Pt::new(p.x + (e / k) as i32, p.y + (u / k) as i32), (v > 0.0).then_some(c), v);
        if s.state == State::Finished && t.arrived.is_none() {
            t.arrived = Some(m);
        }
        if m > far {
            continue;
        }
        if TRACE.load(std::sync::atomic::Ordering::Relaxed) {
            let round = m % l;
            if !(120.0..l - 120.0).contains(&round) && v > 0.0 || m < 1.0 {
                eprintln!("  {m:.0} m: {:?} along {:.0} of {:.0}, off by {:.0}, backwards {}, rounds {}", s.state, s.along, n.route.length(), s.off_by, s.backwards, n.rounds);
            }
        }
        t.off += u32::from(m > 100.0 && matches!(s.state, State::Off | State::Joining));
        t.wrong += u32::from(s.backwards);
        if last.is_some_and(|x| (x - s.remaining).abs() > 300.0) {
            t.jumps.push(m);
        }
        last = Some(s.remaining);
        if m > far / 4.0 && !quarter {
            (quarter, t.left) = (true, s.remaining);
        }
        if let Some((i, x)) = s.next.filter(|x| x.1 < 60.0 && s.state == State::On) {
            let q = n.route.pts[n.route.cues[i].point as usize];
            let _ = x;
            if t.turns.last() != Some(&q) {
                t.turns.push(q);
            }
        }
    }
    t
}

/// Here a rider may mean two things: to the end of the loop, or all of it from here. The unit has to choose one and stay with it.
const UNCLEAR: &str = "halfway, but beside its start";

pub fn run(maps: Atlas, seed: u64, n: u32) -> Result<(), String> {
    let mut d = Dice(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
    let mut said: BTreeMap<&str, (u32, [u32; 5], u32, u32)> = BTreeMap::new();
    let mut made = 0;
    for _ in 0..n * 6 {
        if made == n {
            break;
        }
        let km = [1.5, 3.0, 6.0][d.roll(3) as usize];
        let Some(r) = round_trip(&maps, &mut d, km) else { continue };
        let l = r.length();
        if l < 2500.0 {
            continue;
        }
        made += 1;
        let o = velo_core::round::round(&r);
        let half = l * (0.25 + d.roll(500) as f32 / 1000.0);
        let part = (d.roll(1000) as f32 / 1000.0 - 0.5) * 0.6 + 0.5;
        for (name, from, far) in [
            ("from its start", 0.0, l),
            ("from 40 m before its start", l - 40.0, l),
            ("from 150 m before its start", l - 150.0, l),
            ("from 150 m after its start", 150.0, l),
            ("from halfway round", half, l),
            ("twice round", 0.0, 2.0 * l),
        ] {
            // On a loop that hangs on a stretch ridden out and back, that is only ridden by whoever starts there.
            let (r, l, from, far) = match (name, o) {
                ("from halfway round", Some(o)) if o.from > 0.0 => {
                    let b = velo_core::round::begun_at(&r, o, o.from + (o.to - o.from) * part).unwrap();
                    (r.clone(), b.length(), b.length(), 0.0)
                }
                (n, Some(o)) if o.from > 0.0 && (n.contains("before")) => continue,
                (_, None) => continue,
                _ => (r.clone(), l, from, far),
            };
            let (from, far, path) = if far == 0.0 { (0.0, l, velo_core::round::begun_at(&r, o.unwrap(), o.unwrap().from + (o.unwrap().to - o.unwrap().from) * part).unwrap()) } else { (from, far, r.clone()) };
            // Whoever sets off beside its start ends there, wherever they come onto it.
            let name = if name == "from halfway round" && metres(at(&path, from).0, r.pts[0]) < 300.0 { UNCLEAR } else { name };
            let before = d.0;
            let t = ride(&r, &path, from, far, &mut d);
            let e = said.entry(name).or_default();
            e.0 += 1;
            // What of the ride is behind the rider at the end of the first round.
            let end = if name == UNCLEAR && t.arrived.is_some_and(|a| a < l - SLACK) { l - from } else { l };
            // Where one round ends and the next begins there is one, a little before that place or after it. And one once it is
            // clear where on the loop this is: two parts of it may go the same way for a while.
            let settled = if name == UNCLEAR { 2.0 * SLACK } else { SLACK };
            let jumps = t.jumps.iter().filter(|m| **m > settled && (SLACK..l - SLACK).contains(&(**m - end).rem_euclid(l))).count();
            if std::env::var("SHOW").is_ok() && (t.arrived.is_none_or(|a| a < end - SLACK) || t.off > 3 || t.wrong > 3 || jumps > 0) {
                eprintln!("{name}: {:.0} m from the drawn start, {l:.0} m, loop {o:?}, arrived {:?}, off {}, wrong {}, to go {:.0}, jumps at {:.0?}", metres(at(&path, from).0, r.pts[0]), t.arrived, t.off, t.wrong, t.left, t.jumps);
                // The same once more, with all that happens near the start.
                TRACE.store(true, std::sync::atomic::Ordering::Relaxed);
                ride(&r, &path, from, far, &mut Dice(before));
                TRACE.store(false, std::sync::atomic::Ordering::Relaxed);
            }
            e.1[0] += u32::from(t.arrived.is_some_and(|a| a < end - SLACK));
            e.1[1] += u32::from(t.arrived.is_none_or(|a| a > end + SLACK));
            // Close to the end of a round it may have begun with the next.
            e.1[2] += u32::from(end - far / 4.0 > SLACK && (t.left - (end - far / 4.0)).abs() > SLACK + 40.0);
            e.1[3] += u32::from(t.off > 3 || t.wrong > 3);
            e.1[4] += u32::from(jumps > 0);
            // Each turn on the way round has to be told, as often as one goes round.
            let want = path.cues.iter().filter(|c| c.turn != velo_core::route::Turn::Arrive).count() as u32 * (far / l) as u32;
            let got = t.turns.iter().filter(|p| path.cues.iter().any(|c| c.turn != velo_core::route::Turn::Arrive && metres(path.pts[c.point as usize], **p) < 3.0)).count() as u32;
            (e.2, e.3) = (e.2 + want, e.3 + got.min(want));
        }
    }
    println!("{made} loops, of the rides on them:");
    println!("{:28} {:>9} {:>9} {:>9} {:>9} {:>9}   turns told", "", "too early", "never", "to go", "off/wrong", "jumps");
    let (mut bad, mut turns) = (vec![], (0, 0));
    for (k, (c, b, want, got)) in said {
        println!("{k:28} {:>6}/{c:<2} {:>6}/{c:<2} {:>6}/{c:<2} {:>6}/{c:<2} {:>6}/{c:<2}   {got} of {want}", b[0], b[1], b[2], b[3], b[4]);
        turns = (turns.0 + got, turns.1 + want);
        if b.iter().any(|b| *b > 0) {
            bad.push(k);
        }
    }
    // Of two turns in one place only one is counted here.
    if turns.0 * 10 < turns.1 * 9 {
        bad.push("the turns");
    }
    if made == 0 { Err("no loops on this map".into()) } else if bad.is_empty() { Ok(()) } else { Err(format!("seed {seed}: not right: {}", bad.join(", "))) }
}
