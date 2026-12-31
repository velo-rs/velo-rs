//! `sim there RIDES STORE [--from 0] [--n 1000]`: places along rides that somebody really rode are the destination, and the
//! unit has to find its own way there. The rider goes on as they really did, along that way or not. So it shows whether there
//! is a way, how long it is beside the one that was ridden, how often it is looked for again, whether the turns are where this
//! rider turned, and whether the end is noticed. RIDES and STORE are as for `sim real`. With `SHOW=1` it tells of every part,
//! and with `NEAR=lat,lon` of all roads near a place instead, or with `TO="lat,lon lat,lon"` as well, of the ways from there.
use crate::again::Unit;
use crate::fuzz::Dice;
use crate::memory;
use crate::real::{at, clock, fixes, metres, turned};
use library::Library;
use std::path::Path;
use std::sync::Arc;
use velo_core::geo::{bearing, closest_on_segment, turn, Pt};
use velo_core::nmea::Fix;
use velo_core::roads::{find_and_tell, Goal, Rider};
use velo_core::route::{Route, Turn};
use velo_core::sketch::Effort;
use velo_core::sound::Sound;

/// As far as this from the track, the way is on the same road.
const SAME_M: f32 = 30.0;

/// The points of a track in squares, to find those near a place.
struct Near<'a> {
    v: &'a [Fix],
    size: i32,
    squares: std::collections::HashMap<(i32, i32), Vec<usize>>,
}
impl<'a> Near<'a> {
    fn new(v: &'a [Fix]) -> Self {
        let size = (60.0 / at(&v[0]).metres_per_unit()) as i32;
        let mut squares = std::collections::HashMap::<_, Vec<usize>>::new();
        for (i, f) in v.iter().enumerate() {
            squares.entry((at(f).x / size, at(f).y / size)).or_default().push(i);
        }
        Near { v, size, squares }
    }
    /// The closest piece of the track that leads in this direction, and how far it is.
    fn find(&self, p: Pt, course: f32, max: f32) -> Option<(usize, f32)> {
        let (x, y) = (p.x / self.size, p.y / self.size);
        let near = (x - 1..=x + 1).flat_map(|x| (y - 1..=y + 1).map(move |y| (x, y))).filter_map(|c| self.squares.get(&c)).flatten().copied();
        near.filter(|&i| i + 1 < self.v.len())
            .map(|i| (i, closest_on_segment(p, at(&self.v[i]), at(&self.v[i + 1])).1 * p.metres_per_unit()))
            .filter(|&(i, m)| {
                let ahead = at(&self.v[(i + 4).min(self.v.len() - 1)]);
                let behind = at(&self.v[i.saturating_sub(3)]);
                m < max && behind != ahead && turn(course, bearing(behind, ahead)).abs() < 60.0
            })
            .min_by(|a, b| a.1.total_cmp(&b.1))
    }
}
/// Where a way is after so many metres, and in which direction it leads there.
fn on(r: &Route, m: f32) -> (Pt, f32) {
    let j = r.dist.partition_point(|x| *x <= m).clamp(1, r.pts.len() - 1);
    let (a, b) = (r.dist[j - 1], r.dist[j]);
    (r.pts[j - 1].lerp(r.pts[j], if b > a { ((m - a) / (b - a)).clamp(0.0, 1.0) } else { 0.0 }), bearing(r.pts[j - 1], r.pts[j]))
}

/// What came of one part of a ride.
#[derive(Default)]
struct Part {
    direct: f32,
    ridden: f32,
    way: f32,
    /// How much of the way was ridden.
    same: f32,
    /// Milliseconds and kilobytes of the first search.
    ms: f32,
    kb: usize,
    searches: u32,
    /// Metres to the place, or to the end of the road there, when it was said to be reached.
    told: Option<f32>,
    /// Turns on the same road as the rider, and those that they rode in another direction.
    turns: u32,
    wrong: Vec<String>,
    /// Turns that this rider made on the way without a word from the unit.
    silent: Vec<String>,
    error: Option<String>,
    /// How things stood near the place.
    then: Vec<String>,
}

/// Compares the turns of a way with those of somebody who really rode there.
fn compare(r: &Route, near: &Near, v: &[Fix], d: &[f32], p: &mut Part, first: bool) {
    let l = r.length();
    let steps = (l / 10.0) as usize;
    let same: Vec<Option<usize>> = (0..steps).map(|k| { let (q, c) = on(r, k as f32 * 10.0 + 5.0); near.find(q, c, SAME_M).map(|x| x.0) }).collect();
    if first {
        p.same = same.iter().flatten().count() as f32 / steps.max(1) as f32;
    }
    // On the same road for so many metres before and after it.
    let along = |m: f32, reach: f32| {
        let (a, b) = (((m - reach) / 10.0) as i32, ((m + reach) / 10.0) as i32);
        a >= 0 && b < steps as i32 && (a..=b).all(|k| same[k as usize].is_some())
    };
    for c in &r.cues {
        let m = r.dist[c.point as usize];
        if c.turn == Turn::Arrive || !along(m, 90.0) {
            continue;
        }
        let (Some(a), Some(b)) = (same[((m - 90.0) / 10.0) as usize], same[((m + 90.0) / 10.0) as usize]) else { continue };
        if a >= b || d[b] - d[a] > 400.0 {
            continue;
        }
        p.turns += 1;
        // The receiver may have been a little late: the largest turn thereabouts.
        let most = (a..=b).map(|i| turned(v, d, i)).fold(0.0f32, |x, y| if y.abs() > x.abs() { y } else { x });
        let no = match c.turn {
            Turn::Left | Turn::SharpLeft => (a..=b).all(|i| turned(v, d, i) > -20.0),
            Turn::Right | Turn::SharpRight => (a..=b).all(|i| turned(v, d, i) < 20.0),
            Turn::UTurn => most.abs() < 90.0,
            _ => false,
        };
        if no {
            let (la, lo) = r.pts[c.point as usize].to_lat_lon();
            p.wrong.push(format!("{:?} at {:.2} km ({la:.5} {lo:.5}), but turned {most:.0} degrees", c.turn, m / 1000.0));
        }
    }
    // A corner where the way turns as well, and nothing is said.
    let mut m = 100.0;
    while m < l - 100.0 {
        let (_, a) = on(r, m - 25.0);
        let (q, b) = on(r, m + 25.0);
        let t = turn(a, b);
        if t.abs() > 65.0 && along(m, 60.0) && !r.cues.iter().any(|c| (r.dist[c.point as usize] - m).abs() < 60.0) {
            let i = same[(m / 10.0) as usize].unwrap_or(0);
            let real = (i.saturating_sub(12)..(i + 12).min(v.len())).map(|i| turned(v, d, i)).fold(0.0f32, |x, y| if y.abs() > x.abs() { y } else { x });
            if real * t > 0.0 && real.abs() > 60.0 {
                let (la, lo) = q.to_lat_lon();
                p.silent.push(format!("a corner of {t:.0} degrees at {:.2} km ({la:.5} {lo:.5}) without a word", m / 1000.0));
            }
            m += 60.0;
        }
        m += 10.0;
    }
}

/// From one second of the ride to another.
fn part(library: &Arc<Library>, v: &[Fix], d: &[f32], (a, b): (usize, usize), seed: u64) -> Part {
    let place = at(&v[b]);
    let far = |p: Pt| p.units_to(place) * p.metres_per_unit();
    let mut p = Part { direct: far(at(&v[a])), ridden: d[b] - d[a], ..Default::default() };
    let mut u = Unit::new(library, Dice(seed | 1));
    u.desk.room = memory::room;
    u.clock = clock(&v[a]) - 30;
    u.stand(at(&v[a]), 5);
    let who = Rider { at: at(&v[a]), course: None, taste: Default::default() };
    let t = std::time::Instant::now();
    memory::start();
    if let Err(e) = find_and_tell(&library.atlas(), who, &Goal::To(place), memory::room, &mut Effort::default()) {
        p.error = Some(e);
        return p;
    }
    (p.ms, p.kb) = (t.elapsed().as_secs_f32() * 1000.0, memory::peak() >> 10);
    u.ways = 0;
    u.sounds.clear();
    u.app.set_off_to(place, "The place", u.now);
    u.work();
    let near = Near::new(&v[a..=b]);
    let (mut seen, mut nearest) = (0, f32::MAX);
    // The roads may end before the place does.
    let mut end = place;
    // A little farther than the place: whoever goes past it was there as well.
    for i in a..v.len().min(b + 240) {
        u.now += if i == a { 1000 } else { (clock(&v[i]) - clock(&v[i - 1])).min(20_000) * 1000 };
        if let Some(r) = u.app.way().map(|n| &n.route).filter(|_| u.ways > seen) {
            if seen == 0 {
                p.way = r.length();
            }
            end = r.pts[r.pts.len() - 1];
            compare(r, &near, &v[a..=b], &d[a..=b], &mut p, seen == 0);
            seen = u.ways;
        }
        if i < b {
            p.searches = u.ways;
        }
        u.feed(v[i]);
        if i + 25 > b && i < b + 60 && i % 5 == 0 {
            let s = u.app.way().and_then(|n| n.status().copied().map(|s| (s, n.route.length(), n.route.pts.last().map_or(0.0, |e| far(*e)))));
            p.then.push(format!("{:+} s, {:.0} m away, {:.1} m/s: {}", i as i32 - b as i32, far(at(&v[i])), v[i].speed_mps, s.map_or("no way".into(), |(s, l, e)| format!("{:?}, {:.0} of {l:.0} m left, next {:?}, ends {e:.0} m from it", s.state, s.remaining, s.next.map(|n| n.1)))));
        }
        let left = |p: Pt| far(p).min(p.units_to(end) * p.metres_per_unit());
        nearest = nearest.min(left(at(&v[i])));
        if u.sounds.contains(&Sound::Arrived) {
            // Whoever went past it on another road hears it a little later.
            p.told = Some(if nearest < 40.0 { nearest } else { left(at(&v[i])) });
            break;
        }
        u.sounds.clear();
        if i > b && d[i] - d[b] > 400.0 {
            break;
        }
        // Where the ride is over, the bicycle stands for a while.
        if i + 1 == v.len() {
            u.stand(at(&v[i]), 200);
            p.told = u.sounds.contains(&Sound::Arrived).then_some(left(at(&v[i])));
        }
    }
    p
}

/// Where the rider got through and the map does not: every kilometre of their ride by itself.
fn gaps(library: &Arc<Library>, v: &[Fix], d: &[f32], (a, b): (usize, usize)) -> Vec<String> {
    let (mut from, mut all) = (a, vec![]);
    while from < b {
        let to = (from + d[from..=b].partition_point(|x| *x < d[from] + 1000.0)).min(b);
        let who = Rider { at: at(&v[from]), course: None, taste: Default::default() };
        let r = find_and_tell(&library.atlas(), who, &Goal::To(at(&v[to])), memory::room, &mut Effort::default());
        let ridden = d[to] - d[from];
        let l = r.map(|r| r.length());
        if l.as_ref().map_or_else(|e| *e != "You are there already", |l| *l > 1.4 * ridden + 300.0) {
            let ((a, b), (c, e)) = (at(&v[from]).to_lat_lon(), at(&v[to]).to_lat_lon());
            all.push(format!("no way through from {a:.5},{b:.5} to {c:.5},{e:.5}: {l:?} m, ridden {ridden:.0}"));
        }
        from = to.max(from + 1);
    }
    all
}

/// All roads near a place, those closed to bicycles too.
fn beside(library: &Arc<Library>, p: Pt) {
    let maps = library.atlas();
    let (tx, ty) = ((p.x >> 16) as u32, (p.y >> 16) as u32);
    for (tx, ty) in (0..9).map(|i| (tx + i % 3 - 1, ty + i / 3 - 1)) {
        let Some(b) = maps.tile(14, tx, ty) else { continue };
        let t = velo_core::map::Tile::decode_only(&b, |c, _| c.is_road());
        for f in &t.features {
            for r in f.rings.0..f.rings.1 {
                let l: Vec<Pt> = t.ring(r).iter().map(|q| Pt::new((tx as i32 * 4096 + q.0 as i32) * 16, (ty as i32 * 4096 + q.1 as i32) * 16)).collect();
                let near = l.iter().map(|q| q.units_to(p) * p.metres_per_unit()).fold(f32::MAX, f32::min);
                if near < 120.0 {
                    let e = |q: Pt| { let (a, b) = q.to_lat_lon(); format!("{a:.5},{b:.5}") };
                    println!("    {:?} flags {} {near:.0} m away, {} points, {} to {}; tile {tx} {ty} {:?} {:?}", f.class, f.flags, l.len(), e(l[0]), e(l[l.len() - 1]), t.ring(r)[0], t.ring(r)[l.len() - 1]);
                }
            }
        }
    }
}

pub fn run(folder: &str, store: &str, from: usize, n: usize) -> Result<(), String> {
    let folder = Path::new(folder);
    let pairs = std::fs::read_to_string(folder.join("pairs.tsv")).map_err(|e| e.to_string())?;
    let mut rides: Vec<&str> = pairs.lines().flat_map(|l| l.split('\t').take(2)).collect();
    rides.sort_unstable();
    rides.dedup();
    let show = std::env::var("SHOW").is_ok();
    // Nothing is written there: the rides are not recorded.
    let chip = std::env::temp_dir().join(format!("velo-there-{}-{from}", std::process::id()));
    std::fs::create_dir_all(chip.join("VELO")).map_err(|e| e.to_string())?;
    std::os::unix::fs::symlink(std::fs::canonicalize(store).map_err(|e| e.to_string())?.join("VELO/MAPS"), chip.join("VELO/MAPS")).map_err(|e| e.to_string())?;
    let library = Arc::new(Library::new(&chip, |_| Some((4 << 30, 3 << 30))));
    if let Ok(p) = std::env::var("NEAR") {
        let at = |p: &str| p.split_once(',').and_then(|(a, b)| Some(Pt::from_lat_lon(a.parse().ok()?, b.parse().ok()?))).ok_or("LAT,LON");
        let Ok(to) = std::env::var("TO") else {
            beside(&library, at(&p)?);
            return Ok(());
        };
        // From there to each of these.
        for q in to.split(' ') {
            let who = Rider { at: at(&p)?, course: None, taste: Default::default() };
            let mut effort = Effort::default();
            let r = find_and_tell(&library.atlas(), who, &Goal::To(at(q)?), memory::room, &mut effort);
            let e = |p: &Pt| { let (a, b) = p.to_lat_lon(); format!("{a:.5},{b:.5}") };
            println!("to {q}: {}", r.map_or_else(|e| e.to_string(), |r| format!("{:.0} m, from {} to {}", r.length(), e(&r.pts[0]), e(&r.pts[r.pts.len() - 1]))));
            println!("    {} tiles, {} junctions, {} links, {} KB free at first", effort.tiles, effort.junctions, effort.links, effort.room >> 10);
        }
        return Ok(());
    }
    let mut bad = 0;
    for (k, name) in rides.iter().enumerate().skip(from).take(n) {
        let v = fixes(&folder.join(format!("{name}.txt")))?;
        let d = metres(&v);
        let all = d[d.len() - 1];
        let mut dice = Dice((k as u64 + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
        (0..20).for_each(|_| { dice.roll(2); });
        // Short and long ones, the last of them to where the ride ended.
        for (j, km) in [2.0f32, 5.0, 10.0, 20.0, 40.0, 15.0].into_iter().enumerate() {
            let long = km * 1000.0 * (0.7 + dice.roll(600) as f32 / 1000.0);
            if long > all - 1000.0 {
                continue;
            }
            let start = if j == 5 { all - long } else { 300.0 + (all - long - 600.0).max(0.0) * dice.roll(1000) as f32 / 1000.0 };
            let (a, b) = (d.partition_point(|x| *x < start), if j == 5 { v.len() - 1 } else { d.partition_point(|x| *x < start + long) });
            // Back at the same place there is nothing to look for.
            if b >= v.len() || a + 10 > b || at(&v[a]).units_to(at(&v[b])) * at(&v[a]).metres_per_unit() < 500.0 {
                continue;
            }
            let p = part(&library, &v, &d, (a, b), (k * 8 + j) as u64);
            let mut w: Vec<String> = vec![];
            if let Some(e) = &p.error {
                w.push(format!("no way: {e}"));
            } else {
                if p.way > p.ridden * 1.25 + 300.0 {
                    w.push("a detour".into());
                }
                if p.told.is_none() {
                    w.push("never arrived".into());
                }
                if p.told.is_some_and(|m| m > 150.0) {
                    w.push("arrived too early".into());
                }
            }
            println!(
                "{k}.{j}\t{:.1} km direct\t{:.1} ridden\t{:.1} the way\t{:.0} % the same\t{:.0} ms\t{} KB\tsearches {}\ttold {}\tturns {}\tother {}\tsilent {}\t{}",
                p.direct / 1000.0, p.ridden / 1000.0, p.way / 1000.0, p.same * 100.0, p.ms, p.kb, p.searches, p.told.map_or("-".into(), |m| format!("{m:.0}")), p.turns, p.wrong.len(), p.silent.len(),
                if w.is_empty() { "ok".into() } else { w.join("; ") }
            );
            if show {
                let q = |i: usize| { let (a, b) = at(&v[i]).to_lat_lon(); format!("{a:.6},{b:.6}") };
                println!("    from {} to {}", q(a), q(b));
                p.then.iter().filter(|_| p.told.is_none()).for_each(|f| println!("    {f}"));
                if p.error.is_some() || p.way > p.ridden * 1.25 + 300.0 {
                    gaps(&library, &v, &d, (a, b)).iter().take(12).for_each(|f| println!("    {f}"));
                }
                p.wrong.iter().chain(&p.silent).for_each(|f| println!("    {f}"));
            }
            bad += w.len();
        }
    }
    let _ = std::fs::remove_file(chip.join("VELO/MAPS"));
    let _ = std::fs::remove_dir_all(&chip);
    if bad == 0 { Ok(()) } else { Err(format!("{bad} things to look at")) }
}
