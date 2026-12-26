//! `sim starts MAP.vpak [--n 20] [--seed 1]`: somebody who lives beside the last part of a loop, or of a route that
//! ends near its start, chooses it at home. The way has to lead to its start, and then all of it has to be ridden.
use crate::far::place;
use crate::fuzz::Dice;
use crate::loops::{at, metres, round_trip};
use velo_core::nmea::Fix;
use velo_core::geo::Pt;
use velo_core::map::Atlas;
use velo_core::nav::State;
use velo_core::net::{NetEvent, Request};
use velo_core::roads::{find, Goal};
use velo_core::route::Route;
use velo_core::setup::Opt;
use velo_core::sound::Sound;
use velo_core::ui::App;

#[derive(Default)]
struct Told {
    /// Whether the way leads to the start.
    start: bool,
    ways: u32,
    /// How far along the route the way ends, and the metres ridden of it when it said that it is finished.
    joins: f32,
    ridden: f32,
    finished: Option<f32>,
    /// How much of the route had been ridden by then, from 0 to 1. The way to a loop may run along it already.
    seen: f32,
    /// How far from home that was.
    at_home: f32,
    /// Seconds on the route in which it was taken for being elsewhere.
    lost: u32,
}

fn ride(maps: &Atlas, r: &Route, home: Pt, d: &mut Dice) -> Option<Told> {
    let mut a = App::new(vec![], Some(r.clone()));
    a.set_opt(Opt::Record, 1);
    let mut t = Told::default();
    let (mut now, mut e, mut u) = (0u32, 0.0f32, 0.0f32);
    let k = home.metres_per_unit();
    // Every 25 m of the route: whether one has been there. Not the stretch that leads to a loop and back from it.
    let (from, to) = velo_core::round::round(r).map_or((0.0, r.length()), |o| (o.from, o.to));
    let places: Vec<Pt> = (0..=((to - from) / 25.0) as usize).map(|i| at(r, from + i as f32 * 25.0).0).collect();
    let (seen, there) = (std::cell::RefCell::new(vec![false; places.len()]), std::cell::Cell::new(false));
    let mut step = |a: &mut App, p: Pt, c: f32, v: f32| {
        for (s, q) in seen.borrow_mut().iter_mut().zip(&places) {
            *s |= q.units_to(p) * k < 20.0;
        }
        e = e * 0.96 + (d.roll(2001) as f32 / 1000.0 - 1.0) * 2.0;
        u = u * 0.96 + (d.roll(2001) as f32 / 1000.0 - 1.0) * 2.0;
        a.on_fix(Fix { pos: Some(Pt::new(p.x + (e / k) as i32, p.y + (u / k) as i32)), speed_mps: v, course: (v > 0.5).then_some(c), ..Fix::default() }, now);
        a.tick(now + 500);
        now += 1000;
        let all: Vec<Request> = std::iter::from_fn(|| a.next_request()).collect();
        // What a rider hears. A route that is over is not there any more.
        there.set(there.get() || all.contains(&Request::Play(Sound::Arrived)));
        let (i, w, g) = all.into_iter().filter_map(|q| if let Request::FindWay(i, w, g, _) = q { Some((i, w, g)) } else { None }).next_back()?;
        let start = matches!(g, Goal::Rejoin { start: true, .. });
        let way = find(maps, w, &g, || usize::MAX);
        let kept = way.as_ref().ok().cloned();
        if let (Err(e), true) = (&way, std::env::var("SHOW").is_ok()) {
            eprintln!("  at {} s, {g:?}: {e}", now / 1000);
        }
        a.on_net(NetEvent::Way(i, way.map(Box::new).map_err(|e| e.to_string())), now);
        kept.map(|k| (k, start))
    };
    // Up and down in front of the house until there is a way.
    let mut way = None;
    for i in 0..60 {
        let away = if i % 20 < 10 { i % 10 } else { 10 - i % 10 };
        way = step(&mut a, Pt::new(home.x + (away as f32 * 3.0 / k) as i32, home.y), 90.0, 3.0);
        if way.is_some() {
            break;
        }
    }
    let (way, start) = way?;
    (t.start, t.ways) = (start, 1);
    let first = if start { (r.length() * 0.05).clamp(300.0, 2000.0) } else { f32::MAX };
    t.joins = (0..r.pts.len()).filter(|i| r.dist[*i] <= first).min_by(|i, j| metres(r.pts[*i], *way.pts.last().unwrap()).total_cmp(&metres(r.pts[*j], *way.pts.last().unwrap()))).map_or(0.0, |i| r.dist[i]);
    if metres(r.pts[0], *way.pts.last()?) < 60.0 {
        t.joins = 0.0;
    }
    let mut follow = |a: &mut App, p: &Route, from: f32, to: f32, rest: f32, t: &mut Told, on: bool| {
        let mut m = from;
        // The rest is seconds at its end, which may be a little farther off on the unit.
        while m < to + rest * 6.5 && t.finished.is_none() {
            let (q, c) = at(p, if m.min(to) > p.length() { m.min(to) - p.length() } else { m.min(to) });
            t.ways += u32::from(step(a, q, c, if m < to { 6.5 } else { 0.0 }).is_some());
            t.ridden += if on && m < to { 6.5 } else { 0.0 };
            m += 6.5;
            // The unit has ended the way as this is the route already: from here on one goes along that.
            if !on && !a.on_a_way() {
                if let Some(n) = a.nav.as_ref().filter(|n| n.renewed == 0).and_then(|n| n.status()).filter(|n| n.state == State::On) {
                    t.joins = n.along;
                    return;
                }
            }
            if there.get() {
                t.finished = Some(t.ridden);
                t.at_home = metres(q, home);
                t.seen = seen.borrow().iter().filter(|s| **s).count() as f32 / places.len() as f32;
                if std::env::var("SHOW").is_ok() {
                    eprintln!("  arrived at {m:.0} m ({on}), rounds {:?}", a.nav.as_ref().map(|v| (v.rounds, v.renewed)));
                }
            }
            if let Some(n) = a.nav.as_ref().and_then(|n| n.status()) {
                t.lost += u32::from(on && t.ridden > 200.0 && t.finished.is_none() && (metres(n.snapped, q) > 60.0 || matches!(n.state, State::Off | State::Joining) || n.backwards));
                if on && std::env::var("SHOW").is_ok() && t.ridden > 200.0 && t.finished.is_none() && (metres(n.snapped, q) > 60.0 || !matches!(n.state, State::On | State::Finished) || n.backwards) {
                    let r = &a.nav.as_ref().unwrap().route;
                    eprintln!("  {m:.0} m: {:?}, along {:.0} of {:.0}, {:.0} m from where one is, off by {:.0}, backwards {}", n.state, n.along, r.length(), metres(n.snapped, q), n.off_by, n.backwards);
                }
            }
        }
    };
    follow(&mut a, &way, 0.0, way.length(), 0.0, &mut t, false);
    if std::env::var("SHOW").is_ok() {
        eprintln!("  joined at {:.0}, loop {:?}", t.joins, velo_core::round::round(r));
    }
    // On its first metres it is settled whether a loop begins there. Then it is ridden all the way round from there, anything
    // else to its end.
    let (from, l, first) = (t.joins, r.length(), 100.0);
    follow(&mut a, r, from, from + first, 0.0, &mut t, true);
    let round = velo_core::round::round(r);
    match round.filter(|_| a.nav.as_ref().is_some_and(|n| n.renewed > 0)) {
        // Without the stretch that leads to it.
        Some(o) => {
            let p = velo_core::round::begun_at(r, o, from.clamp(o.from, o.to)).unwrap();
            follow(&mut a, &p, first, p.length() + 80.0, 70.0, &mut t, true);
            t.finished = t.finished.map(|f| f / p.length() * l);
        }
        None => follow(&mut a, r, from + first, if round.is_some() { from + l + 80.0 } else { l }, 70.0, &mut t, true),
    }
    Some(t)
}

pub fn run(maps: Atlas, seed: u64, n: u32) -> Result<(), String> {
    let mut bad = 0;
    let mut d = Dice(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
    let mut made = 0;
    for _ in 0..n * 8 {
        if made == n {
            break;
        }
        let km = [2.0, 4.0, 7.0][d.roll(3) as usize];
        let Some(mut r) = round_trip(&maps, &mut d, km) else { continue };
        let l = r.length();
        if l < 5000.0 {
            continue;
        }
        // Every other one stops short of its start.
        let nearly = made % 2 == 1;
        if nearly {
            let to = l * (0.90 + d.roll(70) as f32 / 1000.0);
            let i = r.dist.partition_point(|x| *x <= to);
            r = Route::new("Nearly".into(), r.pts[..i].to_vec(), vec![], vec![]);
            if !velo_core::round::nearly(&r) {
                continue;
            }
        }
        let l = r.length();
        let beside = at(&r, l * (0.87 + d.roll(100) as f32 / 1000.0)).0;
        let Some(home) = place(&maps, &mut d, Some((beside, 0.4))) else { continue };
        let first = metres(home, r.pts[0]);
        if first < 500.0 || (0..=(l / 25.0) as usize).any(|i| metres(home, at(&r, i as f32 * 25.0).0) < 60.0) {
            continue;
        }
        made += 1;
        let kind = if nearly { "nearly" } else if velo_core::round::round(&r).is_some() { "loop" } else { "closed" };
        match ride(&maps, &r, home, &mut d) {
            None => {
                // The only road there may lead over the edge of the map.
                let there = Goal::To(r.pts[0]);
                let none = find(&maps, velo_core::roads::Rider { at: home, course: None, taste: Default::default() }, &there, || usize::MAX).is_err();
                bad += u32::from(!none);
                println!("{kind}: no way{}", if none { ", there is none" } else { "   NOT RIGHT" });
            }
            Some(t) => {
                // All of it, and not lost for more than a moment.
                let part = t.finished.map_or(-1.0, |f| f / (l - if kind == "loop" { 0.0 } else { t.joins }));
                // It may end at their own door, if not much is left out.
                let right = part > 0.0 && part < 1.1 && (t.seen > 0.9 || t.seen > 0.74 && t.at_home < 300.0) && t.lost <= 3;
                bad += u32::from(!right);
                println!("{kind}: {l:.0} m, {first:.0} m from its start; start {}, joins {:.0}, ways {}, finished after {:.0} % with {:.0} % of it seen, {:.0} m from home, lost {}{}", t.start, t.joins, t.ways, t.finished.map_or(-1.0, |f| f / (l - if kind == "loop" { 0.0 } else { t.joins }) * 100.0), t.seen * 100.0, t.at_home, t.lost, if right { "" } else { "   NOT RIGHT" });
            }
        }
    }
    if made == 0 { Err("no loops on this map".into()) } else if bad == 0 { Ok(()) } else { Err(format!("seed {seed}: {bad} of {made} not ridden as they should")) }
}
