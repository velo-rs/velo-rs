//! `sim gaps MAP.vpak [--n 20] [--seed 1]`: somebody rides to a route and along it, or round a loop, and the satellites
//! are not heard for a while. The position that is shown meanwhile has to be about where the rider is. If the unit did not
//! know the line they were on, it goes straight on for a little and waits there: it may never be farther away than that and
//! what they have ridden since.
use crate::far::place;
use crate::fuzz::Dice;
use crate::loops::{at, metres, round_trip};
use velo_core::geo::Pt;
use velo_core::map::Atlas;
use velo_core::nav::State;
use velo_core::net::{NetEvent, Request};
use velo_core::nmea::Fix;
use velo_core::roads::{find, Goal, Rider, Taste};
use velo_core::route::Route;
use velo_core::setup::Opt;
use velo_core::ui::App;

const MPS: f32 = 6.5;
/// The receiver's error, what the line leaves out at corners, and the seconds in which nothing is estimated yet.
const SLACK_M: f32 = 60.0;
/// So far the unit goes straight on, see `reckon`.
const STRAIGHT_ON_M: f32 = 250.0;

struct Ride<'a> {
    app: App<'static>,
    maps: &'a Atlas<'static>,
    now: u32,
    err: (f32, f32),
}
impl Ride<'_> {
    /// One second; without a position while the satellites are not heard. Returns a way if one was looked for.
    fn second(&mut self, d: &mut Dice, p: Pt, c: f32, v: f32, heard: bool) -> Option<Route> {
        let mut wander = |e: f32| e * 0.96 + (d.roll(2001) as f32 / 1000.0 - 1.0) * 2.0;
        self.err = (wander(self.err.0), wander(self.err.1));
        let k = p.metres_per_unit();
        let pos = Pt::new(p.x + (self.err.0 / k) as i32, p.y + (self.err.1 / k) as i32);
        let f = if heard { Fix { pos: Some(pos), speed_mps: v, course: Some(c), sats: 9, hdop: 1.0, ..Fix::default() } } else { Fix { hdop: 99.0, ..Fix::default() } };
        self.app.on_fix(f, self.now);
        for i in 1..=4 {
            self.app.tick(self.now + i * 200);
        }
        self.now += 1000;
        let (i, w, g) = std::iter::from_fn(|| self.app.next_request()).filter_map(|q| if let Request::FindWay(i, w, g, _) = q { Some((i, w, g)) } else { None }).last()?;
        let way = find(self.maps, w, &g, || usize::MAX);
        let kept = way.as_ref().ok().cloned();
        self.app.on_net(NetEvent::Way(i, way.map(Box::new)), self.now);
        kept
    }
}

/// The way, and then the route from where it joins on.
fn both(way: &Route, r: &Route) -> Route {
    let end = way.pts[way.pts.len() - 1];
    let i = (0..r.pts.len()).min_by(|a, b| metres(r.pts[*a], end).total_cmp(&metres(r.pts[*b], end))).unwrap_or(0);
    let mut pts = way.pts.clone();
    pts.extend(&r.pts[i..]);
    pts.dedup();
    Route::new("Both".into(), pts, vec![], vec![])
}

pub fn run(maps: Atlas<'static>, seed: u64, n: u32) -> Result<(), String> {
    let mut d = Dice(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
    let (mut made, mut bad) = (0, 0);
    for _ in 0..n * 12 {
        if made == n {
            break;
        }
        // A route from one place to another, or a loop that is begun in its middle.
        let round = d.roll(3) == 0;
        let r = if round {
            round_trip(&maps, &mut d, 2.0)
        } else {
            place(&maps, &mut d, None).and_then(|a| {
                let b = place(&maps, &mut d, Some((a, 4.0)))?;
                find(&maps, Rider { at: a, course: None, taste: Taste::default() }, &Goal::To(b), || usize::MAX).ok()
            })
        };
        // Of a loop that hangs on a stretch ridden out and back, that is left out by whoever joins it, but not by this rider.
        let clean = |r: &Route| velo_core::round::round(r).is_some_and(|o| o.from == 0.0);
        let Some(r) = r.filter(|r| r.length() > 3000.0 && (!round || clean(r))) else { continue };
        let mut o = Ride { app: App::new(vec![], Some(r.clone())), maps: &maps, now: 0, err: (0.0, 0.0) };
        o.app.set_opt(Opt::Record, 1);
        let (path, joint) = if round {
            let from = r.length() * (0.3 + d.roll(400) as f32 / 1000.0);
            let i = r.dist.partition_point(|x| *x < from);
            let pts: Vec<Pt> = r.pts[i..].iter().chain(&r.pts[1..i]).copied().collect();
            (Route::new("Round".into(), pts, vec![], vec![]), 45.0)
        } else {
            let Some(home) = place(&maps, &mut d, Some((at(&r, r.length() * 0.3).0, 0.7))) else { continue };
            let mut way = None;
            for i in 0..40 {
                let away = if i % 20 < 10 { i % 10 } else { 10 - i % 10 };
                way = o.second(&mut d, Pt::new(home.x + (away as f32 * 3.0 / home.metres_per_unit()) as i32, home.y), 90.0, 3.0, true);
                if way.is_some() {
                    break;
                }
            }
            let Some(way) = way.filter(|w| w.length() > 150.0) else { continue };
            (both(&way, &r), way.length())
        };
        // Nobody turns round in a tunnel, and nothing could tell.
        if (0..path.pts.len()).any(|i| (path.dist[i] - joint).abs() < 60.0 && velo_core::route::bend(&path.pts, &path.dist, i, 30.0).abs() > 110.0) {
            continue;
        }
        made += 1;
        // Around the place where one line takes over from the other, and for longer than that takes.
        let begins = (joint - 150.0 + d.roll(170) as f32).max(15.0);
        let lasts = 200.0 + d.roll(400) as f32;
        let (mut m, mut worst, mut known, mut jumped) = (0.0f32, (0.0f32, 0.0f32), false, false);
        while m < (begins + lasts + 100.0).min(path.length()) {
            let (p, c) = at(&path, m);
            let heard = m < begins || m > begins + lasts;
            o.second(&mut d, p, c, MPS, heard);
            m += MPS;
            // The tick comes most of a second later, on the way to the next place.
            let shown = o.app.shown_place().map_or(0.0, |s| metres(s, p));
            if m < begins {
                known = o.app.on_a_way() || o.app.nav.as_ref().and_then(|n| n.status()).is_some_and(|s| s.state == State::On && !s.backwards);
            }
            if !heard {
                jumped |= shown > (m - begins) + (m - begins).min(STRAIGHT_ON_M) + SLACK_M;
                if shown > worst.0 {
                    worst = (shown, m - begins);
                }
            }
        }
        let much = jumped || known && worst.0 > SLACK_M + lasts * 0.1;
        bad += u32::from(much);
        if much || std::env::var("SHOW").is_ok() {
            println!("{}: joins after {joint:.0} m, quiet from {begins:.0} m for {lasts:.0} m: shown {:.0} m from the rider, {:.0} m into it{}", if round { "loop" } else { "way" }, worst.0, worst.1, if !known { ", not on any line when it began" } else { "" });
        }
    }
    println!("seed {seed}: {made} rides with a gap, {bad} of them shown somewhere else");
    // Where roads run side by side, one may be taken for the other.
    if made == 0 { Err("no routes on this map".into()) } else if bad * 20 > made { Err(format!("seed {seed}: {bad} of {made} shown somewhere else")) } else { Ok(()) }
}
