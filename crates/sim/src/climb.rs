//! `sim climb MAP.vpak DIR [--watts N] [--kg N]`: somebody rides the whole route with an even effort, slowly where it
//! is steep, and brakes for bends when told to. Says what the unit did on the way, and draws the pages it opened.
use crate::*;
use library::{desk::Desk, Library};
use velo_core::sensors::{Pretend, Sensor, SensorEvent};
use velo_core::sound::Sound;

/// It says so at most this far before the end.
const EARLY_M: f32 = 90.0;

/// The same every time: a wave in place of chance.
fn wave(t: f32, every: f32) -> f32 {
    (t * std::f32::consts::TAU / every).sin()
}

pub struct Rider {
    pub watts: f32,
    pub kg: f32,
}

/// What the storage chip is asked for, until there is nothing more. Returns how often it beeped, and whether it said that
/// this is the end.
fn perform(app: &mut App, desk: &mut Desk, now: u32) -> (u32, bool) {
    let (mut beeps, mut there) = (0, false);
    while let Some(q) = app.next_request() {
        beeps += u32::from(matches!(q, Request::Play(_)));
        there |= q == Request::Play(Sound::Arrived);
        if Desk::takes(&q) {
            let mut out = vec![];
            desk.answer(q, &mut |_| Err("no network".into()), |e| out.push(e));
            out.into_iter().for_each(|e| app.on_net(e, now));
        }
    }
    (beeps, there)
}

pub fn run(maps: Vec<Map<'static>>, r: Route, dir: &str, rider: Rider) -> Result<(), String> {
    let store = std::path::Path::new(dir).join("chip");
    let _ = std::fs::remove_dir_all(&store);
    std::fs::create_dir_all(&store).map_err(|e| e.to_string())?;
    let library = std::sync::Arc::new(Library::new(store.to_str().ok_or("a folder with a plain name")?, |_| Some((3_827_957_760, 2_830_000_000))));
    let mut desk = Desk::new(Some(library.clone()));
    let mut app = App::new(maps, Some(r.clone()));
    for (addr, gives, name) in Pretend::ALL.into_iter().take(3) {
        app.trust(Sensor { addr, kind: 1, gives, wheel_mm: 0, name: name.into() });
        app.on_sensor(SensorEvent::Up(addr), 0);
    }
    app.request_storage();
    perform(&mut app, &mut desk, 0);
    app.act(velo_core::setup::Action::Pause, 0);
    let mut px = vec![0u16; SCREEN_W * SCREEN_H];
    let (mut m, mut v, mut t, mut pulse, mut crank) = (0.0f32, 3.0f32, 0u32, 92.0f32, 0.0f32);
    let (mut place, mut on, mut off_route, mut beeps, mut n, mut top) = (String::new(), None, 0, 0, 0, 0.0f32);
    let (mut said, mut ends): (Vec<(f32, u32, f32)>, Vec<f32>) = Default::default();
    let mut braked = 0;
    let begin = 7 * 3600 + 1800u32;
    while m < r.length() - 1.0 && t < 40_000 {
        t += 1;
        let (p, c) = at(&r, m);
        let h = r.height_at(m).unwrap_or(0.0);
        // Over 60 m, as the wheels feel it and not as the points lie.
        let slope = (r.height_at(m + 30.0).unwrap_or(h) - r.height_at((m - 30.0).max(0.0)).unwrap_or(h)) / 60.0;
        // A little more where it is steep, nothing downhill.
        let watts = if slope < -0.02 { 0.0 } else { rider.watts * (0.92 + slope * 1.6).clamp(0.6, 1.12) * (1.0 + 0.04 * wave(t as f32, 47.0)) };
        let air = 1.2 * (-h / 8500.0).exp();
        let force = watts / v.max(1.2) - rider.kg * 9.81 * (slope + 0.005) - 0.5 * air * 0.36 * v * v;
        v = (v + force / rider.kg).clamp(1.2, 16.0);
        if let Some((slow, _)) = app.bend_card() {
            braked += 1;
            v = v.min((v - 2.5).max(slow * 0.98));
        }
        top = top.max(v);
        m += v;
        pulse += (88.0 + 78.0 * watts / 250.0 - pulse) / 45.0;
        let rpm = if watts > 0.0 { (88.0 - slope * 220.0).clamp(58.0, 95.0) } else { 0.0 };
        crank += rpm / 60.0;
        let now = t * 1000;
        let last = ((t as f32 - if rpm > 0.0 { crank.fract() / (rpm / 60.0) } else { 0.0 }) * 1024.0) as u32 as u16;
        for (i, what, d) in [(0, 0x2A37, vec![0, pulse as u8]), (1, 0x2A5B, [&[2][..], &(crank as u16).to_le_bytes(), &last.to_le_bytes()].concat()), (2, 0x2A63, [&[0, 0][..], &(watts as u16).to_le_bytes()].concat())] {
            app.on_sensor(SensorEvent::Data(Pretend::ALL[i].0, what, d), now);
        }
        // The receiver is a few metres beside it, and wanders slowly.
        let k = p.metres_per_unit();
        let q = Pt::new(p.x + ((3.0 * wave(t as f32, 71.0) + wave(t as f32, 7.3)) / k) as i32, p.y + ((3.0 * wave(t as f32, 97.0) + wave(t as f32, 5.9)) / k) as i32);
        let clock = begin + t;
        app.on_fix(Fix { pos: Some(q), speed_mps: v, course: Some(c + 4.0 * wave(t as f32, 11.0)), sats: 12, hdop: 0.9, alt_m: Some(h + 6.0 * wave(t as f32, 300.0)), time_s: Some(clock % 86_400), day: Some(20_649) }, now);
        for i in 0..5u32 {
            let real = h + 0.25 * wave((t * 5 + i) as f32, 13.0);
            app.on_weather(101_325.0 * (1.0 - real / 44_330.0).powf(5.255_88), 21.0 - (h - 700.0) * 0.0065);
            app.tick(now + i * 200);
        }
        let (heard, there) = perform(&mut app, &mut desk, now);
        beeps += heard;
        if there {
            println!("{:6.2} km: arrived, {:.0} m before the end", m / 1000.0, r.length() - m);
            ends.push(r.length() - m);
        }
        // The navigation is over then, and the last metres are ridden without it.
        let (left, on_route) = (app.outlook().1, app.outlook().0 || !ends.is_empty());
        off_route += u32::from(!on_route && t > 20);
        let bend = app.bend_card().is_some();
        let state = format!("{}{}", app.where_now(), if bend { ", slow down" } else { "" });
        if place != state || on != Some(on_route) || there {
            println!("{:6.2} km {}:{:02} {:5.0} m  {state}{}", m / 1000.0, t / 3600, t / 60 % 60, h, if on_route { "" } else { "  (off the route)" });
            (place, on) = (state, Some(on_route));
            if bend || !place.contains("slow") {
                app.draw(&mut Canvas::new(&mut px, SCREEN_W, SCREEN_H), now + 900);
                save(&format!("{dir}/{n:03}.png"), &px)?;
                n += 1;
            }
        }
        if t % 600 == 0 {
            said.push((m, t, left.unwrap_or(0.0)));
            app.draw(&mut Canvas::new(&mut px, SCREEN_W, SCREEN_H), now + 900);
            save(&format!("{dir}/t{:03}.png", t / 60), &px)?;
        }
    }
    println!("\n{:.1} km in {}:{:02} h, fastest {:.0} km/h, {beeps} beeps, off the route for {off_route} s, told to brake for {braked} s", m / 1000.0, t / 3600, t / 60 % 60, top * 3.6);
    println!("when it said how long it would take:");
    let mut bad = vec![];
    for (m, at, left) in said {
        let really = (t - at) as f32;
        println!("  km {:5.1}: {:3.0} min, really {:3.0}  ({:+.0} %)", m / 1000.0, left / 60.0, really / 60.0, (left / really - 1.0) * 100.0);
        // In the last minutes a few seconds are a large part.
        if (left - really).abs() > 90.0f32.max(really * 0.3) {
            bad.push("the time to go");
        }
    }
    app.act(velo_core::setup::Action::Finish, t * 1000);
    perform(&mut app, &mut desk, t * 1000);
    if !matches!(ends[..], [left] if left < EARLY_M) || app.outlook().1.is_some() {
        bad.push("the arrival");
    }
    let rides = library.rides();
    if rides.len() != 1 || off_route > 5 {
        bad.push("the ride");
    }
    for f in rides {
        if (f.metres / m - 1.0).abs() > 0.02 || (f.climbed / r.climbing() - 1.0).abs() > 0.1 {
            bad.push("what was recorded");
        }
        println!("recorded: {:.1} km, {}:{:02} h, {:.0} m climbed (the road has {:.0}), {} KB", f.metres / 1000.0, f.moving_ms / 3_600_000, f.moving_ms / 60_000 % 60, f.climbed, r.climbing(), f.bytes / 1024);
    }
    if bad.is_empty() { Ok(()) } else { Err(format!("not right: {}", bad.join(", "))) }
}
