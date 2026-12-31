//! The roads of recorded rides: each ride becomes a FIT file in a storage folder, as if it had been recorded there, and is then
//! added to the ridden roads. What it takes is printed.
use std::time::Instant;
use velo_core::geo::Pt;
use velo_core::log::{self, Log, Point};
use velo_core::ride::Ride;
use velo_core::sensors::Body;

/// Lines of "time latitude longitude height".
fn fit_of(text: &str) -> Option<(u32, Vec<u8>)> {
    let (mut d, mut o, mut last, mut start) = (log::HEAD.to_vec(), Ride::default(), None::<Pt>, None);
    for l in text.lines() {
        let f: Vec<f64> = l.split(' ').map_while(|w| w.parse().ok()).collect();
        let [at, lat, lon, ..] = f[..] else { continue };
        let (at, pos) = (at as u32, Pt::from_lat_lon(lat, lon));
        let start = *start.get_or_insert(at);
        o.metres += last.replace(pos).map_or(0.0, |l| l.units_to(pos) * pos.metres_per_unit());
        o.moving_ms = at.saturating_sub(start).saturating_mul(1000);
        d.extend(log::point(&Point { at, pos, mps: 5.0, height: f.get(3).map(|h| *h as f32), celsius: None, metres: o.metres, body: Body::default() }));
    }
    let start = start?;
    d.extend(log::totals(start + o.moving_ms / 1000, &o));
    Some((start, velo_core::fit::write(&Log::decode(&d)?)?))
}

pub fn run(rides: &str, store: &str, n: usize) -> Result<(), String> {
    let e = |e: std::io::Error| e.to_string();
    let to = format!("{store}/VELO/RIDES");
    std::fs::create_dir_all(&to).map_err(e)?;
    let mut files: Vec<_> = std::fs::read_dir(rides).map_err(e)?.flatten().map(|f| f.path()).filter(|p| p.extension().is_some_and(|x| x == "txt")).collect();
    files.sort();
    for (i, f) in files.iter().take(n).enumerate() {
        if let Some((_, fit)) = fit_of(&std::fs::read_to_string(f).map_err(e)?) {
            // The names of the unit sort by time; here they only have to be different.
            let name = f.file_stem().unwrap_or_default().to_string_lossy();
            std::fs::write(format!("{to}/{i:04} {name}.fit"), fit).map_err(e)?;
        }
    }
    let l = library::Library::new(store, |_| Some((4 << 30, 3 << 30)));
    let (mut worst, mut all, mut added) = (0, 0, 0);
    loop {
        let t = Instant::now();
        let (left, _) = l.add_ridden()?;
        let ms = t.elapsed().as_millis();
        (worst, all, added) = (worst.max(ms), all + ms, added + 1);
        if left == 0 {
            break;
        }
    }
    let sizes: Vec<u64> = std::fs::read_dir(format!("{store}/VELO/RIDDEN")).map_err(e)?.flatten().filter_map(|f| Some(f.metadata().ok()?.len())).collect();
    println!("{added} rides in {all} ms, {worst} ms at most; {} files, {} KB, the largest {} KB", sizes.len(), sizes.iter().sum::<u64>() / 1024, sizes.iter().max().unwrap_or(&0) / 1024);
    Ok(())
}
