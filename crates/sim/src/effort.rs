//! The training figures of recorded rides: every point goes through the log on the storage chip, becomes a FIT file, and is read from it
//! again, as on the unit. What comes out is printed for another program that knows nothing of this one.
use velo_core::geo::Pt;
use velo_core::log::{self, Log, Point};
use velo_core::ride::{Lap, Ride};
use velo_core::sensors::Body;
use velo_core::training::Number;

/// Lines of "second metres height heart cadence watts", a dash for what is not there.
fn points(t: &str) -> Vec<Point> {
    let start = Pt::from_lat_lon(46.0, 7.0);
    let k = start.metres_per_unit();
    let mut far = 0.0f32;
    let mut v: Vec<Point> = Vec::new();
    for l in t.lines() {
        let f: Vec<Option<f32>> = l.split(' ').map(|w| w.parse().ok()).collect();
        let [Some(at), m, h, heart, cadence, watts] = f[..] else { continue };
        far = m.unwrap_or(far).max(far);
        let body = Body { heart: heart.map(|v| v as u8), cadence: cadence.map(|v| v as u8), watts: watts.map(|v| v as u16) };
        v.push(Point { at: 1_600_000_000 + at as u32, pos: Pt::new(start.x + (far / k) as i32, start.y), mps: 5.0, height: h, celsius: None, metres: far, body });
    }
    v
}

pub fn run(folder: &str, from: usize, n: usize, save: Option<&str>) -> Result<(), String> {
    for i in from..from + n {
        let Ok(t) = std::fs::read_to_string(format!("{folder}/{i}.txt")) else { continue };
        let mut d = log::HEAD.to_vec();
        let (mut laps, mut began) = (0, 1_600_000_000);
        // The climbing, from every change of more than five metres.
        let (mut o, mut low) = (Ride::default(), None::<f32>);
        for p in points(&t) {
            if let Some(h) = p.height {
                let l = low.unwrap_or(h);
                (o.climbed, low) = (o.climbed + if h > l + 5.0 { h - l } else { 0.0 }, Some(if h > l + 5.0 { h } else { l.min(h) }));
            }
            (o.metres, o.moving_ms) = (p.metres, (p.at - 1_600_000_000) * 1000);
            d.extend(log::body(p.at, &p.body).into_iter().flatten());
            d.extend(log::point(&p));
            // A lap every ten kilometres.
            if p.metres >= (laps + 1) as f32 * 10_000.0 {
                laps += 1;
                d.extend(log::lap(p.at, Lap { metres: 10_000.0, moving_ms: (p.at - began) * 1000, climbed: 0.0, fastest: 12.0 }));
                began = p.at;
            }
        }
        d.extend(log::totals(1_600_000_000 + o.moving_ms / 1000, &o));
        let Some(all) = Log::decode(&d) else { continue };
        let Some(fit) = velo_core::fit::write(&all) else {
            println!("{i}\tshort");
            continue;
        };
        // To look at: the ride as a file for the storage chip.
        if let Some(f) = save {
            return std::fs::write(f, fit).map_err(|e| e.to_string());
        }
        let mut r = velo_core::fit::Reader::new(1200);
        r.feed(&fit)?;
        let s = r.end()?;
        // And as if another program had written it, without the sums at its end.
        let alone = {
            let mut st = velo_core::training::Study::default();
            all.1.iter().for_each(|p| st.point(p.at, p.metres, p.height, p.body.heart.map(u16::from), p.body.watts));
            st.end()
        };
        let t = &s.training;
        let list = |v: Option<Vec<u32>>| v.map_or("-".into(), |v| v.iter().map(u32::to_string).collect::<Vec<_>>().join(","));
        let real = |v: Option<f32>| v.map_or("-".into(), |v| format!("{v:.3}"));
        let whole = |v: Option<u32>| v.map_or("-".into(), |v| v.to_string());
        println!(
            "{i}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
            whole(t.weighted), whole(alone.weighted), whole(t.kilojoules), whole(alone.kilojoules), list(t.zones(Number::Heart, 185)), list(t.zones(Number::Power, 250)),
            real(t.best[0]), real(t.best[1]), real(t.uphill[0]), real(t.uphill[1]), s.kcal
        );
    }
    Ok(())
}
