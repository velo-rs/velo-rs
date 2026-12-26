//! Makes the data file from online tiles, exactly as the unit does it, only with more room.
//! Uses `curl`, at most four requests at a time, as the server's terms ask.
use std::path::Path;
use std::process::Command;
use velo_core::geo::Pt;
use velo_core::online::{read_source, Download, MemoryStore, Plan, MAX_BYTES, SOURCE, USER_AGENT};

fn curl(args: &[&str]) -> Result<Vec<u8>, String> {
    let o = Command::new("curl").args(["-sS", "-A", USER_AGENT, "-H", "Accept-Encoding: gzip"]).args(args).output().map_err(|e| format!("curl: {e}"))?;
    if !o.status.success() {
        return Err(String::from_utf8_lossy(&o.stderr).trim().into());
    }
    Ok(o.stdout)
}

pub fn run(centre: Option<Pt>, km: f32, route: Option<(&[Pt], Vec<u8>)>, room: usize, tmp: &Path) -> Result<Vec<u8>, String> {
    let plan = match (centre, &route) {
        (Some(c), _) => Plan::around(c, km),
        (None, Some((p, _))) => Plan::along(p, km),
        _ => return Err("say which area: --centre and --km, or --gpx".into()),
    };
    if plan.too_large() {
        return Err(format!("{} tiles is more than one download may have; choose a smaller area", plan.tiles.len()));
    }
    let json = String::from_utf8(curl(&["-m", "20", "--compressed", SOURCE])?).map_err(|e| e.to_string())?;
    let (url, date) = read_source(&json).ok_or("the tile server's answer was not understood")?;
    std::fs::create_dir_all(tmp).map_err(|e| e.to_string())?;
    let file = |z: u8, x: u32, y: u32| tmp.join(format!("{z}_{x}_{y}.pbf"));
    let list: String = plan
        .tiles
        .iter()
        .map(|t| {
            let u = url.replace("{z}", &t.z.to_string()).replace("{x}", &t.x.to_string()).replace("{y}", &t.y.to_string());
            format!("url=\"{u}\"\noutput=\"{}\"\n", file(t.z, t.x, t.y).display())
        })
        .collect();
    let config = tmp.join("list.txt");
    std::fs::write(&config, list).map_err(|e| e.to_string())?;
    curl(&["-f", "-Z", "--parallel-max", "4", "--retry", "2", "--max-filesize", &MAX_BYTES.to_string(), "-K", &config.to_string_lossy()])?;
    let mut m = MemoryStore(vec![0; room / 4096 * 4096]);
    let mut d = Download::new(&mut m, plan.clone(), route.map_or(vec![], |r| r.1), date).map_err(|_| "not enough room")?;
    for t in &plan.tiles {
        if !d.put(*t, std::fs::read(file(t.z, t.x, t.y)).ok().as_deref()).map_err(|_| "writing failed")? {
            break;
        }
    }
    println!(
        "{} tiles, {:.1} MB received, {:.2} MB stored{}",
        plan.tiles.len(),
        d.received as f64 / 1e6,
        d.stored as f64 / 1e6,
        if d.full { "; full, so the edge is missing" } else { "" }
    );
    let len = d.finish().map_err(|_| "writing failed")?;
    m.0.truncate(len);
    Ok(m.0)
}
