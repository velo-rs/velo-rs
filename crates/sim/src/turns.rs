//! `sim turns MAPS [--seed 1] [--n 20] [--error 5] [--every 1] [--least 90]`: are the turns right that a recorded track gets?
//! Ways over the real map are recorded by a receiver that is so many metres wrong, with one point in so many seconds, and get
//! their turns from the map again. The way itself knows them. It fails if fewer of them, in percent, are found or right.
//! `sim turns MAPS RIDES [--from 0] [--n 1000]`: the same way ridden on two days, see `real`: do both get the same turns?
//! MAPS is a map, or a folder with VELO/MAPS in it.
use crate::fuzz::Dice;
use crate::memory::{PEAK, USED};
use std::path::Path;
use std::sync::atomic::Ordering::Relaxed;
use std::time::{Duration, Instant};
use velo_core::geo::{bearing, Pt};
use velo_core::map::{Atlas, Map};
use velo_core::nmea::Fix;
use velo_core::pack;
use velo_core::roads::{cues, find, Goal, Rider, Taste};
use velo_core::route::{Cue, Route, Turn};

const ROOM: fn() -> usize = || usize::MAX;

/// What the search for the turns may need besides the maps.
const MOST_KB: usize = 400;

pub fn maps(store: &str) -> Result<Vec<Vec<u8>>, String> {
    if store.ends_with(".vpak") {
        return Ok(vec![std::fs::read(store).map_err(|e| e.to_string())?]);
    }
    let mut v: Vec<_> = std::fs::read_dir(Path::new(store).join("VELO/MAPS")).map_err(|e| e.to_string())?.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "vpak")).collect();
    v.sort();
    v.iter().map(|p| std::fs::read(p).map_err(|e| e.to_string())).collect()
}

fn part(d: &mut Dice) -> f32 {
    d.roll(1 << 16) as f32 / 65_536.0
}
/// A number about zero, mostly not larger than one.
fn bell(d: &mut Dice) -> f32 {
    (0..12).map(|_| part(d)).sum::<f32>() - 6.0
}
/// How a rider goes along a line: one position a second, slower round the corners, on their side of the road. `error` is how
/// far a receiver is off in each direction, most of the time: for a minute about the same.
pub fn recorded(r: &Route, error: f32, every: u32, d: &mut Dice) -> Vec<Pt> {
    let at = |m: f32| {
        let j = r.dist.partition_point(|x| *x < m).clamp(1, r.pts.len() - 1);
        let t = ((m - r.dist[j - 1]) / (r.dist[j] - r.dist[j - 1]).max(0.01)).clamp(0.0, 1.0);
        (r.pts[j - 1].lerp(r.pts[j], t), bearing(r.pts[j - 1], r.pts[j]))
    };
    let k = r.pts[0].metres_per_unit();
    let (mut m, mut v, mut e) = (0.0f32, 5.0f32, (bell(d) * error, bell(d) * error));
    let (mut out, mut second): (Vec<Pt>, u32) = (vec![], 0);
    while m < r.length() {
        let (p, way) = at(m);
        let (_, next) = at((m + 12.0).min(r.length()));
        let goal = if velo_core::geo::turn(way, next).abs() > 40.0 { 3.0 } else { 4.0 + 5.0 * part(d) };
        v += (goal - v) * 0.3;
        m += v;
        // As much as it drifts away it comes back.
        let keep = 0.984f32;
        let push = error * (1.0 - keep * keep).sqrt();
        e = (e.0 * keep + bell(d) * push, e.1 * keep + bell(d) * push);
        let side = (way + 90.0).to_radians();
        let (x, y) = (e.0 + bell(d) * 0.3 + side.sin() * 1.5, e.1 + bell(d) * 0.3 - side.cos() * 1.5);
        let q = Pt::new(p.x + (x / k) as i32, p.y + (y / k) as i32);
        second += 1;
        // As the unit keeps a ride.
        if second % every == 0 && out.last().is_none_or(|l| l.units_to(q) * k >= 4.0) {
            out.push(q);
        }
    }
    out
}

#[derive(Clone, Copy, Default, Debug)]
pub struct Score {
    pub real: u32,
    pub given: u32,
    pub right: u32,
    pub other: u32,
}
/// Turns of about the same kind belong together: how sharp it is may be seen in more than one way.
fn side(t: Turn) -> i32 {
    match t {
        Turn::Left | Turn::SharpLeft => -2,
        Turn::SlightLeft => -1,
        Turn::Right | Turn::SharpRight => 2,
        Turn::SlightRight => 1,
        Turn::UTurn => 9,
        _ => 0,
    }
}
fn alike(a: Turn, b: Turn) -> bool {
    let (a, b) = (side(a), side(b));
    a == b || a * b > 0 && a.abs() < 9 && b.abs() < 9
}
/// Compares turns by where they are: `a` is right. Not farther from each other than `apart`.
pub fn compare(a: &[(Pt, Turn, f32)], b: &[(Pt, Turn, f32)], apart: f32, notes: &mut Vec<String>) -> Score {
    let mut s = Score { real: a.len() as u32, given: b.len() as u32, ..Score::default() };
    let mut free: Vec<bool> = vec![true; b.len()];
    let near = |p: Pt, q: Pt| p.units_to(q) * p.metres_per_unit();
    for x in a {
        // In the same order along the way, about as far along.
        let same = (0..b.len()).filter(|i| free[*i] && near(x.0, b[*i].0) < apart && (b[*i].2 - x.2).abs() < 0.04 * x.2 + 200.0);
        match same.min_by(|i, j| (!alike(x.1, b[*i].1), near(x.0, b[*i].0)).partial_cmp(&(!alike(x.1, b[*j].1), near(x.0, b[*j].0))).unwrap()) {
            Some(i) => {
                free[i] = false;
                if alike(x.1, b[i].1) {
                    s.right += 1;
                } else {
                    s.other += 1;
                    notes.push(format!("{:?} instead of {:?} at {:.0} m", b[i].1, x.1, x.2));
                }
            }
            None => notes.push(format!("no {:?} at {:.0} m", x.1, x.2)),
        }
    }
    b.iter().zip(&free).filter(|x| *x.1).for_each(|(x, _)| notes.push(format!("{:?} that is none at {:.0} m", x.1, x.2)));
    s
}
pub fn placed(r: &Route, c: &[Cue]) -> Vec<(Pt, Turn, f32)> {
    c.iter().filter(|c| c.turn != Turn::Arrive).map(|c| (r.pts[c.point as usize], c.turn, r.dist[c.point as usize])).collect()
}

/// The turns of the first one where the second one went the same way, and those of the second one there, by the metres of the
/// first one. Nothing if the second one rode its parts in another order.
fn common(a: &Route, b: &Route) -> Option<(Vec<(Pt, Turn, f32)>, Vec<(Pt, Turn, f32)>)> {
    let v: Vec<Fix> = (0..b.pts.len()).map(|i| Fix { pos: Some(b.pts[i]), speed_mps: 5.0, course: Some(bearing(b.pts[i.saturating_sub(2)], b.pts[(i + 2).min(b.pts.len() - 1)])), ..Fix::default() }).collect();
    let on = crate::real::truth(a, &v, &b.dist);
    if on.iter().flatten().collect::<Vec<_>>().windows(2).any(|w| *w[1] < *w[0] - 200.0) {
        return None;
    }
    // For sixty metres before and after it they have to be together.
    let together = |i: usize| {
        let (x, y) = (b.dist.partition_point(|d| *d < b.dist[i] - 60.0), b.dist.partition_point(|d| *d < b.dist[i] + 60.0));
        on[x..y].iter().all(|o| o.is_some()) && matches!((on[x], on[y - 1]), (Some(p), Some(q)) if (q - p - (b.dist[y - 1] - b.dist[x])).abs() < 60.0)
    };
    let first = placed(a, &a.cues).into_iter().filter(|c| (1..b.pts.len()).any(|i| matches!((on[i - 1], on[i]), (Some(p), Some(q)) if p <= c.2 && q >= c.2 && q - p < 60.0) && together(i))).collect();
    let second = b.cues.iter().filter(|c| c.turn != Turn::Arrive && together(c.point as usize)).map(|c| (b.pts[c.point as usize], c.turn, on[c.point as usize].unwrap())).collect();
    Some((first, second))
}

/// The turns of a track, how long it took, and how much memory.
fn measured(maps: &Atlas, r: &Route, took: &mut (Duration, usize)) -> Vec<Cue> {
    let before = USED.load(Relaxed);
    PEAK.store(before, Relaxed);
    let t = Instant::now();
    let c = cues(maps, r, ROOM);
    took.0 += t.elapsed();
    took.1 = took.1.max(PEAK.load(Relaxed) - before);
    c.unwrap_or_default()
}

pub fn run(a: &[String]) -> Result<(), String> {
    let num = |k: &str| a.iter().position(|x| x == k).and_then(|i| a.get(i + 1)?.parse::<f32>().ok());
    let store = a.get(1).ok_or("sim turns MAPS [RIDES]")?;
    let show = std::env::var("SHOW").is_ok();
    let files = maps(store)?;
    let atlas = Atlas::new(files.iter().filter_map(|f| Map::open(pack::Pack::open(f).ok()?.part(pack::MAP)?).ok()).collect());
    let mut all = Score::default();
    let mut add = |s: Score| (all.real, all.given, all.right, all.other) = (all.real + s.real, all.given + s.given, all.right + s.right, all.other + s.other);
    let (mut km, mut took) = (0.0, (Duration::ZERO, 0));
    if let Some(rides) = a.get(2).filter(|x| !x.starts_with("--")) {
        let folder = Path::new(rides);
        let pairs = std::fs::read_to_string(folder.join("pairs.tsv")).map_err(|e| e.to_string())?;
        for (i, l) in pairs.lines().enumerate().skip(num("--from").unwrap_or(0.0) as usize).take(num("--n").unwrap_or(1000.0) as usize) {
            let w: Vec<&str> = l.split('\t').collect();
            let mut line = |name: &str| -> Result<Route, String> {
                let mut pts: Vec<Pt> = vec![];
                for f in crate::real::fixes(&folder.join(format!("{name}.txt")))? {
                    let p = f.pos.unwrap();
                    if pts.last().is_none_or(|l| l.units_to(p) * p.metres_per_unit() >= 4.0) {
                        pts.push(p);
                    }
                }
                let mut r = Route::new(name.into(), pts, vec![], vec![]);
                r.cues = measured(&atlas, &r, &mut took);
                Ok(r)
            };
            let (one, two) = (line(w[0])?, line(w[1])?);
            let Some((x, y)) = common(&one, &two) else {
                println!("{i}\t{:.1} km\tnot in the same order", one.length() / 1000.0);
                continue;
            };
            let mut notes = vec![];
            let s = compare(&x, &y, 70.0, &mut notes);
            add(s);
            km += one.length() / 1000.0;
            println!("{i}\t{:.1} km\tfirst {}\tsecond {}\tthe same {}\tanother {}", one.length() / 1000.0, s.real, s.given, s.right, s.other);
            if show {
                notes.iter().for_each(|n| println!("    {n}"));
            }
        }
    } else {
        let mut d = Dice((num("--seed").unwrap_or(1.0) as u64) * 7919 + 1);
        let (error, every) = (num("--error").unwrap_or(5.0), num("--every").unwrap_or(1.0) as u32);
        let b = atlas.maps().iter().map(|m| m.bounds).collect::<Vec<_>>();
        let mut n = 0;
        while n < num("--n").unwrap_or(20.0) as u32 {
            let r = b[d.roll(b.len() as u32) as usize];
            let p = Pt::new(r.x0 + ((r.x1 - r.x0) as f32 * part(&mut d)) as i32, r.y0 + ((r.y1 - r.y0) as f32 * part(&mut d)) as i32);
            let far = (3000.0 + 12_000.0 * part(&mut d)) / p.metres_per_unit();
            let w = part(&mut d) * std::f32::consts::TAU;
            let q = Pt::new(p.x + (far * w.cos()) as i32, p.y + (far * w.sin()) as i32);
            let Ok(way) = find(&atlas, Rider { at: p, course: None, taste: Taste::default() }, &Goal::To(q), ROOM) else { continue };
            if way.length() < 1500.0 || way.coverage_limited {
                continue;
            }
            n += 1;
            let r = Route::new(String::new(), recorded(&way, error, every.max(1), &mut d), vec![], vec![]);
            let c = measured(&atlas, &r, &mut took);
            let mut notes = vec![];
            let s = compare(&placed(&way, &way.cues), &placed(&r, &c), 40.0, &mut notes);
            add(s);
            km += way.length() / 1000.0;
            if show {
                println!("{n}: {:.1} km, {s:?}", way.length() / 1000.0);
                notes.iter().for_each(|n| println!("    {n}"));
            }
        }
    }
    println!("sum\t{km:.0}\t{}\t{}\t{}\t{}\t{}\t{}", all.real, all.given, all.right, all.other, took.0.as_millis(), took.1 >> 10);
    if took.1 >> 10 > MOST_KB {
        return Err(format!("it needed {} KB", took.1 >> 10));
    }
    let of = |n: u32| 100.0 * all.right as f32 / n.max(1) as f32;
    match num("--least") {
        Some(least) if of(all.real).min(of(all.given)) < least => Err(format!("{:.1} % of the turns are found, {:.1} % of those it gives are right", of(all.real), of(all.given))),
        _ => Ok(()),
    }
}
