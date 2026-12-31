//! What happens along a route: a ride with screens, a recorded one, its turns, its bends, and the time to go.
use crate::*;

/// Rides the route and saves a screen every so many seconds.
pub fn ride(a: &Args, u: &mut Unit) -> Result<(), String> {
    let dir = a.word(2)?;
    let r = u.route()?;
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let every = a.num("--every").unwrap_or(30.0) as u32;
    let (mut m, mut s, mut n_beeps, mut n) = (0.0, 0u32, 0, 0);
    while m < r.length() {
        let (p, c) = at(&r, m);
        u.app.on_fix(u.fix(p, c), s * 1000);
        n_beeps += beeps(&mut u.app);
        if s % every == 0 {
            frame(&mut u.app, &mut u.px, s * 1000);
            save(&format!("{dir}/{n:05}.png"), &u.px)?;
            n += 1;
        }
        m += u.speed;
        s += 1;
    }
    println!("{n} screens, {n_beeps} beeps, {} cues", r.cues.len());
    Ok(())
}

/// A made-up ride along the route, saved on the storage chip like any other.
pub fn rode(a: &Args, route: Option<Route>) -> Result<(), String> {
    use velo_core::log::{body, lap, point, totals, Point};
    let (l, r) = (library::Library::new(a.word(2)?, |_| Some((4 << 30, 3 << 30))), route.as_ref().ok_or("this file has no route")?);
    let (start, mut t, mut o) = (1_784_010_900, 0u32, velo_core::ride::Ride::default());
    let up = |a: f32| r.height_at(a.min(r.length() - 1.0)).unwrap_or(0.0);
    while o.metres < r.length() {
        let mut v = vec![];
        for _ in 0..30 {
            let m = o.metres;
            let (steep, (wave, _)) = ((up(m + 60.0) - up(m)) / 60.0, velo_core::geo::sin_cos_deg(t as f32 * 1.7));
            let (mps, hill) = ((8.0 - 62.0 * steep + 0.5 * wave).clamp(2.6, 11.5), steep.max(0.0));
            (o.climbed, o.fastest, o.metres, t) = (o.climbed + (up(m + mps) - up(m)).max(0.0), o.fastest.max(mps), m + mps, t + 1);
            v.extend(body(start + t, &velo_core::sensors::Body { heart: Some((128.0 + 260.0 * hill + 4.0 * wave) as u8), cadence: Some((86.0 - 90.0 * hill + 3.0 * wave) as u8), watts: (!a.has("--strap")).then_some((205.0 + 25.0 * wave) as u16) }).into_iter().flatten());
            v.extend(point(&Point { at: start + t, pos: at(r, m.min(r.length() - 1.0)).0, mps, height: Some(up(m)), celsius: Some(19), metres: o.metres, ..Default::default() }));
        }
        (o.moving_ms, o.elapsed_ms) = (t * 1000, t * 1000 + 412_000);
        if o.metres >= 5000.0 * (o.laps.len() + 1) as f32 {
            v.extend(o.end_lap().map(|l| lap(start + t, l)).into_iter().flatten());
        }
        v.extend(totals(start + t, &o));
        l.append_log([&v])?;
    }
    println!("{:?}", l.end_log(true, 7200)?);
    Ok(())
}

/// Feeds recorded points, one a second, and checks the navigation.
pub fn replay(a: &Args, u: &mut Unit) -> Result<(), String> {
    let r = u.route()?;
    let text = std::fs::read_to_string(a.word(2)?).map_err(|e| e.to_string())?;
    let value = |l: &str, k: &str| l.split_once(k).and_then(|x| x.1.split('"').next()?.parse::<f64>().ok());
    let mut pts: Vec<Pt> = text.split("<trkpt").skip(1).filter_map(|l| Some(Pt::from_lat_lon(value(l, "lat=\"")?, value(l, "lon=\"")?))).collect();
    if a.has("--reverse") {
        pts.reverse();
    }
    let (mut wrong, mut alarms) = (0, 0);
    let mut nav = velo_core::nav::Navigator::new(r.clone());
    let (mut left, mut off_s, mut worst_jump, mut n_beeps, mut last) = (0, 0, 0.0f32, 0, None::<velo_core::nav::Status>);
    for (i, w) in pts.windows(2).enumerate() {
        let v = w[0].units_to(w[1]) * w[1].metres_per_unit();
        let s = nav.update(w[1], Some(bearing(w[0], w[1])), v);
        u.app.on_fix(Fix { speed_mps: v, ..u.fix(w[1], bearing(w[0], w[1])) }, i as u32 * 1000);
        n_beeps += beeps(&mut u.app);
        if let Some(l) = last {
            use velo_core::nav::State::*;
            left += (l.state == On && s.state == Off) as u32;
            off_s += (s.state == Off) as u32;
            let bad = |s: &velo_core::nav::Status| s.state == On && s.backwards && !s.arrived;
            wrong += bad(&s) as u32;
            alarms += (bad(&s) && !bad(&l)) as u32;
            if l.state == On && s.state == On && (s.along - l.along).abs() - v > worst_jump {
                worst_jump = (s.along - l.along).abs() - v;
            }
        }
        last = Some(s);
    }
    let s = last.ok_or("the track is empty")?;
    println!(
        "{} fixes: left the route {left} time(s), {off_s} s off it, {alarms} time(s) the wrong way for {wrong} s, largest jump {worst_jump:.0} m, {n_beeps} beeps for {} turns, ended {:?} with {:.0} m left",
        pts.len(), r.cues.len() - 1, s.state, s.remaining
    );
    Ok(())
}

/// The turns worked out from the map alone.
pub fn cues(a: &Args, route: Option<Route>) -> Result<(), String> {
    let r = route.as_ref().ok_or("this file has no route")?;
    let atlas = velo_core::map::Atlas::new(vec![a.map()?]);
    let t = Instant::now();
    let c = velo_core::roads::cues(&atlas, r, memory::room).ok_or("no roads there")?;
    println!("{} turns for {:.1} km in {:.0} ms; the file itself has {}", c.len(), r.length() / 1000.0, t.elapsed().as_secs_f32() * 1000.0, r.cues.len());
    c.iter().for_each(|c| println!("  {:6.2} km {:?} {}", r.dist[c.point as usize] / 1000.0, c.turn, c.road));
    Ok(())
}

/// The bends of a route, and a rider who slows down when told to.
pub fn bends(a: &Args, route: Option<Route>) -> Result<(), String> {
    let r = route.ok_or("a map with a route is needed")?;
    let v = velo_core::bends::bends(&r, 0.0, r.length());
    for b in &v {
        println!("{:6.2} km {:5.0} degrees, radius {:4.1} m, {:2.0} km/h", b.apex / 1000.0, b.degrees, b.radius, b.speed() * 3.6);
    }
    println!("{} bends in {:.1} km", v.len(), r.length() / 1000.0);
    // A rider who slows down when told to, and speeds up again afterwards.
    let top = a.num("--speed").unwrap_or(45.0) / 3.6;
    let mut app = App::new(vec![], Some(r.clone()));
    let (mut m, mut v, mut now, mut told, mut shown, mut hot) = (0.0f32, 5.0f32, 0u32, 0, 0, 0);
    while m < r.length() - 50.0 {
        now += 1000;
        let (p, c) = at(&r, m);
        app.on_fix(Fix { pos: Some(p), course: Some(c), speed_mps: v, sats: 14, hdop: 0.8, ..Fix::default() }, now);
        told += std::iter::from_fn(|| app.next_request()).filter(|q| matches!(q, Request::Play(_))).count();
        let card = app.bend_card();
        shown += card.is_some() as u32;
        hot += card.is_some_and(|c| c.1) as u32;
        v = match card {
            Some((slow, _)) => (v - 2.5).max(slow * 0.98),
            None => (v + 0.8).min(top),
        };
        m += v;
    }
    println!("at up to {:.0} km/h: {told} beeps (turns too), the card on for {shown} of {} s, red for {hot} s", top * 3.6, now / 1000);
    Ok(())
}

/// How good the time to go is on a ride that was really ridden: one point a second, and its own way as the route.
pub fn pace(file: &str) -> Result<(), String> {
    let text = std::fs::read(file).map_err(|e| e.to_string())?;
    let t = velo_core::gpx::read(&String::from_utf8_lossy(&text))?;
    let r = Route::new(t.name, t.pts, t.ele, vec![]);
    let p = velo_core::climbs::Profile::new(&r).ok_or("no heights in it")?;
    let end = r.length();
    let value = |l: &str, k: &str| l.split_once(k).and_then(|x| x.1.split('"').next()?.parse::<f64>().ok());
    let text = String::from_utf8_lossy(&text);
    let pts: Vec<Pt> = text.split("<trkpt").skip(1).filter_map(|l| Some(Pt::from_lat_lon(value(l, "lat=\"")?, value(l, "lon=\"")?))).collect();
    let (mut new, mut old, mut d) = (velo_core::pace::Pace::default(), 5.0f32, 0.0f32);
    // Only seconds of riding count, as nobody knows how long the coffee takes.
    let v: Vec<f32> = pts.windows(2).map(|w| w[0].units_to(w[1]) * w[1].metres_per_unit()).collect();
    let riding = v.iter().filter(|v| **v >= 1.2).count();
    let total: f32 = v.iter().sum();
    let (mut gone, mut sums, mut worst, mut n) = (0, [0.0f32; 2], [0.0f32; 2], 0);
    for v in v.into_iter().filter(|v| *v < 40.0) {
        d += v * end / total;
        if v < 1.2 {
            continue;
        }
        gone += 1;
        old += (v - old) * 0.02;
        new.learn(v, Some(p.grade(d)));
        let left = (riding - gone) as f32;
        if gone % 10 == 0 && gone > 600 && left > 300.0 {
            new.look_ahead(&[(Some(&p), d, end)]);
            for (i, t) in [(end - d) / old.max(1.5), new.seconds(end - d)].into_iter().enumerate() {
                let e = (t / left - 1.0).abs() * 100.0;
                sums[i] += e;
                worst[i] = worst[i].max(e);
            }
            n += 1;
        }
    }
    println!("{:.0} km, {:.0} m up, {} min: off by {:.0} % on average and {:.0} % at worst before; {:.0} % and {:.0} % now", end / 1000.0, r.climbing(), riding / 60, sums[0] / n as f32, worst[0], sums[1] / n as f32, worst[1]);
    Ok(())
}
