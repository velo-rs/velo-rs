//! How long frames take here, for each scale.
use crate::*;

/// The same places at every scale, or only at that of --mpp, as the rider goes slowly round in a small circle.
pub fn places(a: &Args, u: &mut Unit) -> Result<(), String> {
    static T0: std::sync::LazyLock<Instant> = std::sync::LazyLock::new(Instant::now);
    u.app.set_clock(|| T0.elapsed().as_nanos() as u32);
    println!("{:28} in us: median of all, then collect, areas,    hills, roads, route, names", "place, m/px");
    for place in a.get("--places").unwrap_or_default().split(';') {
        let v: Vec<f64> = place.split(',').filter_map(|x| x.trim().parse().ok()).collect();
        let [la, lo] = v[..] else { return Err(USAGE.into()) };
        let centre = Pt::from_lat_lon(la, lo);
        for mpp in [1.5, 2.5, 4.0, 7.0, 13.0, 24.0, 48.0, 95.0].into_iter().filter(|m| a.num("--mpp").is_none_or(|only| only == *m)) {
            u.app.set_scale(mpp);
            let mut all: Vec<[f32; 7]> = Vec::new();
            for i in 0..50u32 {
                let (sin, cos) = (i as f32 / 8.0).sin_cos();
                let k = 20.0 * mpp / centre.metres_per_unit();
                u.app.on_fix(u.fix(Pt::new(centre.x + (sin * k) as i32, centre.y + (cos * k) as i32), i as f32 * 7.0), i * 1000);
                let t = frame(&mut u.app, &mut u.px, i * 1000) as f32;
                let words = u.app.stages().replace(',', " ");
                let mut n = words.split_whitespace().filter_map(|w| w.parse::<f32>().ok());
                // The first pictures read the tiles.
                if i >= 10 {
                    all.push([t, n.next().unwrap_or(0.0), n.next().unwrap_or(0.0), n.next().unwrap_or(0.0), n.next().unwrap_or(0.0), n.next().unwrap_or(0.0), n.next().unwrap_or(0.0)]);
                }
            }
            let mid = |k: usize| {
                let mut v: Vec<f32> = all.iter().map(|a| a[k]).collect();
                v.sort_by(f32::total_cmp);
                v[v.len() / 2]
            };
            if let Some(f) = a.get("--last") {
                save(f, &u.px)?;
            }
            println!("{:28} {:7.0} | {} | {}", format!("{place} {mpp}"), mid(0), (1..7).map(|k| format!("{:6.0}", mid(k))).collect::<String>(), u.app.drawn());
        }
    }
    Ok(())
}

/// Pictures along the route at every scale.
pub fn route(u: &mut Unit) -> Result<(), String> {
    let r = u.route()?;
    println!("  m/px   median ms   worst ms");
    static T0: std::sync::LazyLock<Instant> = std::sync::LazyLock::new(Instant::now);
    u.app.set_clock(|| T0.elapsed().as_nanos() as u32);
    for mpp in [1.5, 2.5, 4.0, 7.0, 13.0, 24.0, 48.0, 95.0] {
        u.app.set_scale(mpp);
        let mut t: Vec<u32> = (0..60)
            .map(|i| {
                let (p, c) = at(&r, r.length() * i as f32 / 60.0);
                u.app.on_fix(u.fix(p, c), i * 1000);
                frame(&mut u.app, &mut u.px, i * 1000)
            })
            .collect();
        t.sort_unstable();
        println!("{mpp:6.1} {:10.2} {:10.2}   last, in us: {}", t[30] as f32 / 1000.0, t[59] as f32 / 1000.0, u.app.stages().replace(" ms", ""));
    }
    Ok(())
}
