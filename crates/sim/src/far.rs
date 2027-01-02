//! `sim far MAP.vpak... [--n 8] [--seed 1] [--lean 0|1|2] [--back] [--best]`: random ways of all lengths between real places on
//! roads, with the memory of the unit. With `--best` compare against a search without the memory limit or the overview.
use crate::fuzz::Dice;
use crate::memory;
use std::collections::BTreeMap;
use std::time::Instant;
use velo_core::geo::{Pt, WORLD_BITS};
use velo_core::map::{Atlas, Class, Tile, EXTENT_BITS};
use velo_core::roads::{find, find_and_tell, Goal, Lean, Rider, Taste};

static T0: std::sync::LazyLock<Instant> = std::sync::LazyLock::new(Instant::now);
const SIZE: i32 = 1 << (WORLD_BITS - 14);

/// Some place on a road where one can live.
pub fn place(maps: &Atlas, d: &mut Dice, near: Option<(Pt, f32)>) -> Option<Pt> {
    let maps_ = maps.maps();
    for _ in 0..400 {
        let b = maps_[if near.is_some() { 0 } else { d.roll(maps_.len() as u32) as usize }].bounds;
        let p = match near {
            None => Pt::new(b.x0 + d.roll((b.x1 - b.x0) as u32) as i32, b.y0 + d.roll((b.y1 - b.y0) as u32) as i32),
            Some((c, km)) => {
                let (s, k) = velo_core::geo::sin_cos_deg(d.roll(360) as f32);
                let r = km * 1000.0 / c.metres_per_unit();
                Pt::new(c.x + (s * r) as i32, c.y + (k * r) as i32)
            }
        };
        if !maps_.iter().any(|m| m.bounds.contains(p)) {
            continue;
        }
        let t = ((p.x / SIZE) as u32, (p.y / SIZE) as u32);
        let Some(data) = maps.tile(14, t.0, t.1) else { continue };
        let tile = Tile::decode(&data);
        let roads: Vec<_> = tile.features.iter().filter(|f| f.class >= Class::Minor && f.class < Class::Trunk && f.flags & velo_core::map::flag::LABEL == 0).collect();
        if roads.is_empty() {
            continue;
        }
        let r = tile.ring(roads[d.roll(roads.len() as u32) as usize].rings.0);
        let q = r[d.roll(r.len() as u32) as usize];
        if q.0 < 0 || q.1 < 0 || q.0 >= 4096 || q.1 >= 4096 {
            continue;
        }
        let u = SIZE >> EXTENT_BITS;
        return Some(Pt::new(t.0 as i32 * SIZE + q.0 as i32 * u, t.1 as i32 * SIZE + q.1 as i32 * u));
    }
    None
}

pub fn run(maps: Atlas, seed: u64, n: u32, back: bool, only: (Option<f32>, Option<f32>), compare: bool, rough: (f32, u32), lean: Lean) -> Result<(), String> {
    let (mut found, mut not, mut gaps) = (0, 0, vec![]);
    let mut d = Dice(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
    for km in [2.0f32, 5.0, 10.0, 20.0, 35.0, 55.0, 80.0].into_iter().filter(|k| only.0.is_none_or(|o| o == *k)) {
        let (mut tiles, mut overview, mut worse, mut hurried, mut steps): (Vec<usize>, Vec<usize>, Vec<f32>, usize, [f32; 3]) = Default::default();
        let (mut said, mut ms, mut peak, mut ratio): (BTreeMap<String, u32>, Vec<f32>, usize, Vec<f32>) = Default::default();
        for _ in 0..n {
            let Some((a, b)) = place(&maps, &mut d, None).and_then(|a| Some((a, place(&maps, &mut d, Some((a, km)))?))) else { continue };
            // PAIR="LAT,LON LAT,LON": always between these two.
            let pair = std::env::var("PAIR").ok().and_then(|p| {
                let v: Vec<f64> = p.split([' ', ',']).filter_map(|x| x.parse().ok()).collect();
                (v.len() == 4).then(|| (Pt::from_lat_lon(v[0], v[1]), Pt::from_lat_lon(v[2], v[3])))
            });
            let (a, b) = pair.unwrap_or((a, b));
            let goal = if back {
                // A route of 4 km that somebody drew by hand, roughly along the roads there.
                let Some(c) = place(&maps, &mut d, Some((b, 4.0))) else { continue };
                let Ok(r) = find(&maps, Rider { at: b, course: None, taste: Taste::default() }, &Goal::To(c), || usize::MAX) else { continue };
                Goal::Rejoin { ahead: (0..r.pts.len()).map(|i| (r.pts[i], r.dist[i])).collect(), skip: 0.0, start: false }
            } else {
                Goal::To(b)
            };
            let who = Rider { at: a, course: None, taste: Taste { paved: d.roll(2) == 0, lean, ..Taste::default() } };
            memory::start();
            let t = Instant::now();
            let mut effort = velo_core::sketch::Effort { eager: only.1, rough: rough.0, wide: rough.1, clock: Some(|| T0.elapsed().as_micros() as u32), ..Default::default() };
            let r = find_and_tell(&maps, who, &goal, memory::room, &mut effort);
            // Stop measuring before the unlimited reference search. It can take far more time and memory.
            let took = t.elapsed();
            peak = peak.max(memory::peak());
            ms.push(took.as_secs_f32() * 1000.0);
            tiles.push(effort.tiles);
            overview.push(effort.first);
            hurried += usize::from(effort.hurried);
            (0..3).for_each(|i| steps[i] += effort.took[i] as f32 / 1000.0);
            if compare && r.is_ok() {
                // It must not hurry, so it is told that it does already.
                let mut best = velo_core::sketch::Effort { eager: Some(1.0), hurried: true, rough: f32::MAX, ..Default::default() };
                match find_and_tell(&maps, who, &goal, || usize::MAX, &mut best) {
                    Ok(b) => {
                        worse.push(effort.cost / best.cost);
                        if std::env::var("SHOW").is_ok() {
                            eprintln!("  best: {:.1} km, costs {:.0}, {} tiles: {:.3}", b.length() / 1000.0, best.cost, best.tiles, effort.cost / best.cost);
                        }
                    }
                    Err(e) => eprintln!("  {km} km reference search failed: {e}"),
                }
            }
            if std::env::var("SHOW").is_ok() {
                eprintln!("{km} km {:?} -> {:?}: {effort:?}, {} ms, {}", a.to_lat_lon(), b.to_lat_lon(), took.as_millis(), r.as_ref().map_or_else(|e| e.clone(), |r| format!("{:.1} km", r.length() / 1000.0)));
            }
            if let Ok(r) = &r {
                ratio.push(r.length() / (a.units_to(b) * a.metres_per_unit()));
            }
            *said.entry(r.map_or_else(|e| if e.contains("too far") { "too far".into() } else { e }, |_| "found".into())).or_default() += 1;
        }
        for (what, n) in &said {
            *if what == "found" || what == "You are there already" { &mut found } else { &mut not } += n;
        }
        if ms.is_empty() {
            gaps.push(format!("{km} km"));
            continue;
        }
        let count = ms.len();
        let steps = steps.map(|sum| sum / count as f32);
        ms.sort_by(f32::total_cmp);
        ratio.sort_by(f32::total_cmp);
        tiles.sort_unstable();
        overview.sort_unstable();
        let mut quality = String::new();
        if compare {
            quality = format!("; compared {} of {count}", worse.len());
            if !worse.is_empty() {
                let mean = worse.iter().sum::<f32>() / worse.len() as f32;
                let worst = worse.iter().copied().fold(f32::NEG_INFINITY, f32::max);
                quality.push_str(&format!(", mean cost {:+.1} %, worst {:+.1} %", (mean - 1.0) * 100.0, (worst - 1.0) * 100.0));
            }
        }
        println!("{km:2.0} km: {said:?}; {:.0} ms, worst {:.0}; {} KB; {:.2} times the straight line; {} detail tiles, most {}; {} overview tiles, most {}; hurried {hurried}{quality}; steps {steps:.0?}",
            ms[count / 2], ms[count - 1], peak >> 10, ratio.get(ratio.len() / 2).unwrap_or(&0.0),
            tiles[count / 2], tiles[count - 1], overview[count / 2], overview[count - 1]);
    }
    if !gaps.is_empty() {
        println!("not tried: ways of {}, for which this map is too small", gaps.join(", "));
    }
    // Some places on a small map can only be reached over a road that leaves it.
    if not * 20 <= found && found > 0 { Ok(()) } else { Err(format!("seed {seed}: {not} of {} ways not found", found + not)) }
}
