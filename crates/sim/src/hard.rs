//! `sim hard MAP.vpak... [--n 6] [--seed 1]`: does all that needs much memory while there is none: each piece that may be
//! refused is refused once, in turn. That may cost the way or the list, but never the program: on the unit it would start
//! anew in the middle of a ride.
use crate::far::place;
use crate::fuzz::Dice;
use crate::memory::{one_by_one, room, start, ASKED, REFUSE};
use std::sync::atomic::Ordering::Relaxed;
use velo_core::geo::Pt;
use velo_core::map::{Atlas, Class};
use velo_core::nav::Navigator;
use velo_core::roads::{cues, find, Goal, Rider, Taste};
use velo_core::route::Route;
use velo_core::search::{search, What};

pub fn run(maps: Atlas, seed: u64, n: u32) -> Result<(), String> {
    start();
    let mut d = Dice(seed);
    let (mut refusals, mut without) = (0, 0);
    let mut ways: Vec<Route> = vec![];
    for i in 0..n * 40 {
        if ways.len() == n as usize {
            break;
        }
        let Some(from) = place(&maps, &mut d, None) else { continue };
        let Some(to) = place(&maps, &mut d, Some((from, 5.0))) else { continue };
        let who = Rider { at: from, course: None, taste: Taste::default() };
        // Now and then it is a route that is looked for.
        let goal = match ways.last().filter(|_| i % 2 == 1) {
            Some(r) => {
                let ahead: Vec<(Pt, f32)> = r.pts.iter().zip(&r.dist).step_by(3).map(|(p, d)| (*p, *d)).collect();
                Goal::Rejoin { ahead, skip: 0.0, start: i % 4 == 1 }
            }
            None => Goal::To(to),
        };
        let look = || find(&maps, who, &goal, room);
        ASKED.store(0, Relaxed);
        let Ok(way) = look() else { continue };
        let all = ASKED.load(Relaxed);
        // Every one of the first, where most is new, and then some of them.
        for k in (1..=all).filter(|k| *k < 60 || k % (all / 60 + 1) == 0) {
            ASKED.store(0, Relaxed);
            REFUSE.store(k, Relaxed);
            let r = look();
            REFUSE.store(0, Relaxed);
            refusals += 1;
            match r {
                Ok(_) => {}
                Err(e) if e == "Not enough memory to find a way" => without += 1,
                Err(e) => return Err(format!("piece {k} of {all} was refused, and the answer was: {e}")),
            }
        }
        if look().map(|r| r.pts) != Ok(way.pts.clone()) {
            return Err("another way after the refusals".into());
        }
        refusals += one_by_one(&format!("{:5.1} km, its turns", way.length() / 1000.0), || cues(&maps, &way, room).map(|c| c.len()))?;
        ways.push(way);
    }
    println!("{} ways, {without} times there was none for want of memory", ways.len());
    let at = ways.first().and_then(|r| r.pts.first()).copied().ok_or("no way on this map")?;
    for what in [What::Name("sa".into()), What::Name("rue 3".into()), What::Stop(Class::Food), What::Stop(Class::Water)] {
        refusals += one_by_one("a place", || search(&maps, at, &what, room, &|| true, |_| ()).len())?;
    }
    refusals += files(&maps)?;
    println!("{refusals} refusals in all, and the program went on");
    if ways.len() == n as usize { Ok(()) } else { Err("too few ways on this map".into()) }
}

/// The largest files that people bring: a tour of 400 km, and a ride of two days.
fn files(maps: &Atlas) -> Result<usize, String> {
    let dir = std::env::temp_dir().join(format!("velo-hard-{}", std::process::id()));
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let l = library::Library::new(&dir, |_| Some((4 << 30, 3 << 30)));
    let b = maps.maps()[0].bounds;
    let o = Pt::new(b.x0 / 2 + b.x1 / 2, b.y0 / 2 + b.y1 / 2);
    let k = 1.0 / o.metres_per_unit();
    // Bends, and back to the start in the end; a name in an old way of writing accents.
    let line: Vec<Pt> = (0..60_000).map(|i| i as f32).map(|i| {
        let (s, c) = velo_core::geo::sin_cos_deg(i * 0.006);
        let (u, _) = velo_core::geo::sin_cos_deg(i * 2.0);
        Pt::new(o.x + ((s * (9_000.0 + u * 30.0)) * k) as i32, o.y + ((c * (9_000.0 + u * 30.0)) * k) as i32)
    }).collect();
    let mut gpx = b"<gpx><trk><name>Col d'Et\xe9</name><trkseg>".to_vec();
    for (i, p) in line.iter().enumerate() {
        let (la, lo) = p.to_lat_lon();
        gpx.extend(format!("<trkpt lat=\"{la:.6}\" lon=\"{lo:.6}\"><ele>{}</ele></trkpt>", 400 + i / 40 % 1500).bytes());
    }
    let mut n = one_by_one("a GPX file", || l.route_of("Big", gpx.clone()).inspect(|name| drop(l.delete(library::Kind::Route, name))))?;
    l.route_of("Big", gpx)?;
    n += one_by_one("opening it", || l.route("Big").map(|r| r.pts.len()))?;
    n += one_by_one("riding it, both ways", || {
        // From the file each time, as the unit does: a copy would be one large piece more.
        let (Ok(a), Ok(b)) = (l.route("Big"), l.route("Big")) else { return (0.0, 0.0) };
        let (mut a, mut b) = (Navigator::new(a), Navigator::new(b.reversed()));
        let mut last = (0.0, 0.0);
        // Begun in the middle, so that it becomes another route on the way.
        for p in line.iter().skip(20_000).step_by(2).take(400) {
            a.update(*p, None, 7.0);
            b.update(*p, None, 7.0);
            last = (a.route.length(), b.route.length());
        }
        last
    })?;
    std::fs::write(dir.join("ride.fit"), velo_core::fit::pack_as_stock(&crate::fuzz::a_ride())).map_err(|e| e.to_string())?;
    let ride = std::fs::read(dir.join("ride.fit")).map_err(|e| e.to_string())?;
    n += one_by_one("a ride", || l.add_ride(&mut &ride[..], ride.len() as u64).map(|name| l.story(&name, 1500).map(|s| s.ridden.pts.len())))?;
    std::fs::remove_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(n)
}
