//! mapc: makes the data file for the unit from an OpenStreetMap extract and, optionally, a GPX file.
mod font;
mod icons;
mod online;
mod osm;
mod route;
mod tiles;

use std::path::PathBuf;
use velo_core::geo::{Pt, Rect};
use velo_core::{map, pack};

const HELP: &str = "\
mapc build --osm EXTRACT.osm.pbf --out DATA.vpak [--gpx ROUTE.gpx]
           [--centre LAT,LON --km WIDTH[xHEIGHT] | --margin KM] [--limit BYTES]
    Makes the data file. The area is a box around --centre, or the GPX route plus --margin (default 3).
mapc online --out DATA.vpak [--gpx ROUTE.gpx [--roads OVERPASS.json]] [--centre LAT,LON --km WIDTH | --margin KM] [--limit BYTES]
    The same without an extract: fetches the area from OpenFreeMap, as the unit does over Wi-Fi.
    Turn cues need the roads around the route, from an Overpass query.
mapc region --osm EXTRACT.osm.pbf --poly OUTLINE.poly --out FOLDER [--square X-Y]
    Makes all the squares of a country or region, as files to upload on the web page. Both files are from
    https://download.geofabrik.de. A square at the edge holds only what the extract has of it.
mapc roads --osm EXTRACT.osm.pbf --centre LAT,LON --km WIDTH --out ROADS.json
    Only the roads, for tools/make_demo_route.py.
mapc font FONT.ttf INDEX small|text|title|big OUT.vfnt
    Makes one of the built-in fonts.
mapc icons crates/velo-core/icons crates/velo-core/fonts
    Makes the built-in icons from their drawings.";

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let r = match a.first().map(|s| s.as_str()) {
        Some("build") => build(&a[1..], false),
        Some("online") => build(&a[1..], true),
        Some("region") => region(&a[1..]),
        Some("roads") => roads(&a[1..]),
        Some("icons") if a.len() == 3 => icons::run(a[1].as_ref(), a[2].as_ref()),
        Some("font") if a.len() == 5 => a[2].parse().map_err(|_| "INDEX is a number".into()).and_then(|i| font::run(a[1].as_ref(), i, &a[3], a[4].as_ref())),
        _ => Err(HELP.into()),
    };
    if let Err(e) = r {
        eprintln!("{e}");
        std::process::exit(1);
    }
}

/// The roads of an area in the shape the Overpass service gives them.
fn roads(a: &[String]) -> Result<(), String> {
    use velo_core::map::Class;
    let get = |k: &str| a.iter().position(|v| v == k).and_then(|i| a.get(i + 1)).ok_or(HELP);
    let (lat, lon) = get("--centre")?.split_once(',').and_then(|(a, b)| Some((a.parse().ok()?, b.parse().ok()?))).ok_or(HELP)?;
    let (p, km) = (Pt::from_lat_lon(lat, lon), get("--km")?.parse::<f32>().map_err(|_| HELP)?);
    let u = (km * 500.0 / p.metres_per_unit()) as i32;
    let osm = osm::read(&PathBuf::from(get("--osm")?), Rect { x0: p.x - u, y0: p.y - u, x1: p.x + u, y1: p.y + u })?;
    let ways: Vec<_> = osm.ways.iter().filter(|w| w.class.is_some_and(|c| c >= Class::Minor && c.is_road())).collect();
    let used: std::collections::HashSet<i64> = ways.iter().flat_map(|w| w.nodes.iter().copied()).collect();
    let mut out: Vec<serde_json::Value> = osm.nodes.iter().filter(|n| used.contains(n.0)).map(|(id, p)| {
        let (lat, lon) = p.to_lat_lon();
        serde_json::json!({"type": "node", "id": id, "lat": lat, "lon": lon})
    }).collect();
    // What lies outside the area has no place and is left out.
    out.extend(ways.iter().map(|w| {
        let nodes: Vec<i64> = w.nodes.iter().copied().filter(|n| osm.nodes.contains_key(n)).collect();
        let oneway = if w.oneway { "yes" } else { "no" };
        let junction = if w.roundabout { "roundabout" } else { "" };
        serde_json::json!({"type": "way", "nodes": nodes, "tags": {"highway": "road", "ref": w.reference, "name": w.name, "oneway": oneway, "junction": junction}})
    }));
    std::fs::write(get("--out")?, serde_json::json!({ "elements": out }).to_string()).map_err(|e| e.to_string())?;
    println!("{} roads", ways.len());
    Ok(())
}

fn region(a: &[String]) -> Result<(), String> {
    use std::io::Write;
    let get = |k: &str| a.iter().position(|v| v == k).and_then(|i| a.get(i + 1)).ok_or(HELP);
    let (file, poly, out) = (PathBuf::from(get("--osm")?), get("--poly")?, get("--out")?);
    let text = std::fs::read_to_string(poly).map_err(|e| format!("{poly}: {e}"))?;
    let o = velo_core::regions::Outline::parse("", "", &text).ok_or("the outline was not understood")?;
    let only = get("--square").ok().and_then(|q| q.split_once('-')).and_then(|(x, y)| Some((x.parse::<u32>().ok()?, y.parse::<u32>().ok()?)));
    std::fs::create_dir_all(out).map_err(|e| format!("{out}: {e}"))?;
    // The same names and checks as on the unit.
    let lib = library::Library::new(out, |_| Some((u64::MAX, u64::MAX / 2)));
    let squares: Vec<_> = o.squares.iter().filter(|q| only.is_none_or(|x| x == **q)).collect();
    let mut bytes = 0;
    for (i, q) in squares.iter().enumerate() {
        let bounds = velo_core::online::square_bounds(**q);
        let osm = osm::read(&file, bounds)?;
        if osm.ways.is_empty() {
            println!("{}/{}: square {}-{} is empty", i + 1, squares.len(), q.0, q.1);
            continue;
        }
        let map = tiles::build(&osm, bounds);
        let p = pack::build(&[(pack::MAP, map.as_slice())]);
        let mut d = lib.create("square")?;
        d.write_all(&p).map_err(|e| e.to_string())?;
        let name = d.finish_piece(None, 0)?;
        bytes += p.len();
        println!("{}/{}: {name}, {:.1} MB", i + 1, squares.len(), p.len() as f64 / 1e6);
    }
    println!("{:.0} MB in {out}/VELO/MAPS", bytes as f64 / 1e6);
    Ok(())
}

fn build(a: &[String], online: bool) -> Result<(), String> {
    let get = |k: &str| a.iter().position(|v| v == k).and_then(|i| a.get(i + 1)).map(|s| s.as_str());
    let out = PathBuf::from(get("--out").ok_or(HELP)?);
    let track = match get("--gpx") {
        Some(p) => Some(route::read_gpx(&std::fs::read_to_string(p).map_err(|e| format!("{p}: {e}"))?)?),
        None => None,
    };
    if online {
        let centre = get("--centre").and_then(|c| c.split_once(',')).and_then(|(a, b)| Some(Pt::from_lat_lon(a.trim().parse().ok()?, b.trim().parse().ok()?)));
        let km = get(if centre.is_some() { "--km" } else { "--margin" }).and_then(|v| v.parse().ok()).unwrap_or(if centre.is_some() { 25.0 } else { 2.0 });
        let roads = match get("--roads") {
            Some(p) => Some(osm::read_roads(&std::fs::read_to_string(p).map_err(|e| format!("{p}: {e}"))?)?),
            None => None,
        };
        let route = track.as_ref().map(|t| {
            if let Some(o) = &roads {
                let m = route::build(o, t);
                println!("route: {:.1} km, {} points, {:.0}% on mapped roads, cues:", m.route.length() / 1000.0, m.route.pts.len(), m.on_roads * 100.0);
                m.route.cues.iter().for_each(|c| println!("  {:6.2} km {:?} {}", m.route.dist[c.point as usize] / 1000.0, c.turn, c.road));
                return m.route.encode();
            }
            let ele = t.ele.iter().map(|e| (e * 10.0).round() as i32).collect();
            velo_core::route::Route::new(t.name.clone(), t.pts.clone(), ele, vec![]).encode()
        });
        let limit = get("--limit").and_then(|v| v.parse().ok()).unwrap_or(64 << 20);
        let tmp = std::env::temp_dir().join(format!("mapc-{}", std::process::id()));
        let r = online::run(centre, km, track.as_ref().zip(route).map(|(t, r)| (t.pts.as_slice(), r)), limit, &tmp);
        let _ = std::fs::remove_dir_all(&tmp);
        let p = r?;
        std::fs::write(&out, &p).map_err(|e| format!("{}: {e}", out.display()))?;
        println!("{}: {:.2} MB", out.display(), p.len() as f64 / 1e6);
        return Ok(());
    }
    let osm_file = PathBuf::from(get("--osm").ok_or(HELP)?);
    let bounds = match (get("--centre"), &track) {
        (Some(c), _) => {
            let bad = || "--centre is LAT,LON and --km is WIDTH or WIDTHxHEIGHT".to_string();
            let (lat, lon) = c.split_once(',').and_then(|(a, b)| Some((a.trim().parse().ok()?, b.trim().parse().ok()?))).ok_or_else(bad)?;
            let km = get("--km").unwrap_or("40");
            let (w, h) = km.split_once('x').unwrap_or((km, km));
            let (w, h): (f32, f32) = (w.parse().map_err(|_| bad())?, h.parse().map_err(|_| bad())?);
            let p = Pt::from_lat_lon(lat, lon);
            let u = |km: f32| (km * 500.0 / p.metres_per_unit()) as i32;
            Rect { x0: p.x - u(w), y0: p.y - u(h), x1: p.x + u(w), y1: p.y + u(h) }
        }
        (None, Some(t)) => {
            let mut r = Rect::EMPTY;
            t.pts.iter().for_each(|p| r.add(*p));
            let km: f32 = get("--margin").unwrap_or("3").parse().map_err(|_| "--margin is a number of km")?;
            let u = (km * 1000.0 / t.pts[0].metres_per_unit()) as i32;
            Rect { x0: r.x0 - u, y0: r.y0 - u, x1: r.x1 + u, y1: r.y1 + u }
        }
        _ => return Err(format!("say which area: --centre and --km, or --gpx\n\n{HELP}")),
    };
    let t0 = std::time::Instant::now();
    let osm = osm::read(&osm_file, bounds)?;
    if osm.nodes.is_empty() {
        return Err("this extract has nothing in that area".into());
    }
    println!("read {} lines, {} areas, {} places in {:.1} s", osm.ways.len(), osm.areas.len(), osm.places.len(), t0.elapsed().as_secs_f32());
    let map_bytes = tiles::build(&osm, bounds);
    let mut parts: Vec<([u8; 4], Vec<u8>)> = vec![(pack::MAP, map_bytes)];
    if let Some(t) = &track {
        let m = route::build(&osm, t);
        let r = &m.route;
        println!("route: {:.1} km, {} points, {} cues, {:.0}% on mapped roads", r.length() / 1000.0, r.pts.len(), r.cues.len(), m.on_roads * 100.0);
        if a.iter().any(|v| v == "--cues") {
            for c in &r.cues {
                println!("  {:7.2} km  {:?}{} {}", r.dist[c.point as usize] / 1000.0, c.turn, if c.exit > 0 { format!(" exit {}", c.exit) } else { String::new() }, c.road);
            }
        }
        parts.push((pack::ROUTE, r.encode()));
    }
    let p = pack::build(&parts.iter().map(|(k, v)| (*k, v.as_slice())).collect::<Vec<_>>());
    // Read it back the way the unit will.
    let k = pack::Pack::open(&p).map_err(|e| format!("internal error: {e:?}"))?;
    map::Map::open(k.part(pack::MAP).unwrap_or(&[])).map_err(|_| "internal error: the map does not open")?;
    if let Some(limit) = get("--limit") {
        let limit: usize = limit.parse().map_err(|_| "--limit is a number of bytes")?;
        if p.len() > limit {
            return Err(format!("{:.2} MB is more than the {:.2} MB available: choose a smaller area", p.len() as f64 / 1e6, limit as f64 / 1e6));
        }
    }
    std::fs::write(&out, &p).map_err(|e| format!("{}: {e}", out.display()))?;
    println!("{}: {:.2} MB in {:.1} s", out.display(), p.len() as f64 / 1e6, t0.elapsed().as_secs_f32());
    Ok(())
}
