//! `sim fuzz DATA.vpak [--seed N] [--steps N] [--samples FOLDER]`: hands damaged files and nonsense to everything
//! that reads something from outside. Nothing may panic, take long, or ask for more memory than the unit has.
use crate::memory::{PEAK as MOST, USED as LIVE};
use std::sync::atomic::Ordering::Relaxed;
use std::time::Instant;
use velo_core::geo::Pt;
use velo_core::log::{lap, point, totals, Log, Point};
use velo_core::map::{Atlas, Map, Tile};
use velo_core::net::Config;
use velo_core::nmea::Fix;
use velo_core::online::Plan;
use velo_core::package::{self, Package};
use velo_core::raster::Canvas;
use velo_core::regions::{self, Outline};
use velo_core::ride::{Lap, Ride};
use velo_core::route::Route;
use velo_core::setup::Setup;
use velo_core::sketch::Effort;
use velo_core::ui::App;
use velo_core::{fit, gpx, mvt, nmea, nrf, online, pack, SCREEN_H, SCREEN_W};

/// What a letter looks like that the program does not have.
pub fn a_letter() -> Option<velo_core::letters::Picture> {
    let [d, _] = velo_core::letters::sample::fonts();
    let n = d.len() as u32;
    velo_core::letters::FontFile::open(Box::new(InMemory(d)), n)?.draw("口")
}

struct InMemory(Vec<u8>);
impl velo_core::map::ReadAt for InMemory {
    fn read_at(&self, at: u32, buf: &mut [u8]) -> bool {
        self.0.get(at as usize..at as usize + buf.len()).map(|d| buf.copy_from_slice(d)).is_some()
    }
}

pub struct Dice(pub u64);
impl Dice {
    pub fn roll(&mut self, n: u32) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        ((self.0 >> 20) % n.max(1) as u64) as u32
    }
}

/// One of the ways in which a file goes wrong.
fn damage(d: &mut Dice, good: &[u8]) -> Vec<u8> {
    let mut v = good.to_vec();
    for _ in 0..1 + d.roll(4) {
        if v.is_empty() {
            return v;
        }
        // Heads matter most: half of the damage is done there.
        let n = if d.roll(2) == 0 { v.len().min(64) } else { v.len() } as u32;
        let i = d.roll(n) as usize;
        match d.roll(8) {
            0 => v.truncate(i),
            1 | 2 => v[i] ^= 1 << d.roll(8),
            3 => v[i] = d.roll(256) as u8,
            4 => (i..(i + 4).min(v.len())).for_each(|j| v[j] = 0xff),
            5 => (i..(i + 4).min(v.len())).for_each(|j| v[j] = 0),
            6 => {
                let j = (i + d.roll(40) as usize).min(v.len());
                v.drain(i..j);
            }
            _ => {
                let j = (i + d.roll(40) as usize).min(v.len());
                let part = v[i..j].to_vec();
                v.splice(i..i, part);
            }
        }
    }
    v
}

fn a_log() -> Vec<u8> {
    let o = Pt::from_lat_lon(45.06, 6.04);
    let mut r = Ride::default();
    let mut v = velo_core::log::HEAD.to_vec();
    for i in 0..200u32 {
        (r.metres, r.moving_ms, r.elapsed_ms) = (i as f32 * 6.0, i * 1000, i * 1000);
        let body = velo_core::sensors::Body { heart: (i % 3 > 0).then_some(140), cadence: Some(80), watts: (i % 5 > 0).then_some(210) };
        v.extend(velo_core::log::body(1_784_000_000 + i, &body).into_iter().flatten());
        v.extend(point(&Point { body, at: 1_784_000_000 + i, pos: Pt::new(o.x + i as i32 * 180, o.y), mps: 6.0, height: Some(700.0), celsius: Some(21), metres: r.metres }));
        if i % 60 == 59 {
            v.extend(lap(1_784_000_000 + i, Lap { metres: 360.0, moving_ms: 60_000, climbed: 2.0, fastest: 6.0 }));
        }
    }
    v.extend(totals(1_784_000_199, &r));
    v
}

/// `sim long [HOURS]`: a ride that is recorded for days, with all sensors and a restart now and then, must not need more
/// memory than one of an hour. The standard is what 1000 km take without much sleep.
pub fn long(hours: u32) -> Result<(), String> {
    let dir = std::env::temp_dir().join(format!("velo-long-{}", std::process::id()));
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let l = library::Library::new(&dir, |_| Some((4 << 30, 3 << 30)));
    let (o, mut r) = (Pt::from_lat_lon(45.06, 6.04), Ride::default());
    let mut lost = 0;
    fn measure<T>(what: &str, f: impl FnOnce() -> T) -> T {
        let (before, t) = (LIVE.load(Relaxed), Instant::now());
        MOST.store(before, Relaxed);
        let result = f();
        print!("{what}: {} KB, {} ms, ", MOST.load(Relaxed).saturating_sub(before) >> 10, t.elapsed().as_millis());
        result
    }
    let found = |l: &library::Library| l.unfinished().and_then(velo_core::log::Unfinished::new).map_or((0.0, 0), |u| (u.total.lap.metres / 1000.0, u.trail.len()));
    // Five seconds at a time, as the unit does.
    let parts = hours * 720;
    for third in 0..3 {
        measure("recording", || {
            for part in parts * third / 3..parts * (third + 1) / 3 {
                let mut v = vec![];
                for i in part * 5..part * 5 + 5 {
                    (r.metres, r.moving_ms, r.elapsed_ms) = (i as f32 * 6.0, i * 1000, i * 1000);
                    let (s, c) = velo_core::geo::sin_cos_deg(i as f32 / 40.0);
                    let body = velo_core::sensors::Body { heart: Some(140), cadence: Some(80), watts: Some(210) };
                    v.extend(velo_core::log::body(1_784_000_000 + i, &body).into_iter().flatten());
                    v.extend(point(&Point { at: 1_784_000_000 + i, pos: Pt::new(o.x + (s * 9e5) as i32, o.y + (c * 9e5) as i32), mps: 6.0, height: Some(700.0), celsius: Some(21), metres: r.metres, body }));
                    if i % 600 == 599 {
                        v.extend(lap(1_784_000_000 + i, Lap { metres: 3600.0, moving_ms: 600_000, climbed: 2.0, fastest: 6.0 }));
                    }
                }
                v.extend(totals(1_784_000_000 + part * 5 + 4, &r));
                // The power goes in the middle of a line.
                let cut = if part % 1000 == 999 { v.len() - 40 } else { v.len() };
                lost += l.append_log([&v[..cut]]).is_err() as u32;
            }
        });
        println!("{lost} pieces not taken");
        if lost != 0 {
            return Err("the chip refused part of the log".into());
        }
        let (km, points) = measure("found after a restart", || found(&l));
        println!("{km} km, {points} points of the trail");
        if (km - r.metres / 1000.0).abs() > 0.1 || points == 0 {
            return Err(format!("{km} km instead of {}, {points} points", r.metres / 1000.0));
        }
    }
    let name = measure("saved", || l.end_log(true, 7200))?.ok_or("no ride saved")?;
    println!("{name}");
    let files = measure("listed", || l.rides());
    let [file] = files.as_slice() else { return Err(format!("{} rides instead of one", files.len())) };
    println!("{} bytes, {} m", file.bytes, file.metres);
    if file.name != name || file.start != 1_784_000_000 || file.moving_ms != r.moving_ms || (file.metres - r.metres).abs() > 0.5 {
        return Err(format!("wrong totals in the ride list: {file:?}"));
    }
    let s = measure("read back", || l.story(&name, 1500))?;
    let ride = &s.ridden;
    println!("{} ms, {} laps", s.elapsed_ms, ride.laps);
    // Each 120th piece ends a lap. At multiples of 1000 pieces the cut can
    // lose that lap marker. The remainder is written as one final lap.
    let lost_laps = parts / 3000;
    let kept = (parts / 120 - lost_laps).min(1200);
    let laps = kept + u32::from(kept < parts / 120);
    if ride.start != file.start || ride.metres != file.metres || ride.moving_ms != file.moving_ms || s.elapsed_ms != r.elapsed_ms
        || ride.laps != laps || s.laps.first().is_none_or(|l| l.metres != 3600.0 || l.moving_ms != 600_000)
        || s.heart != Some((140.0, 140.0)) || s.cadence != Some((80.0, 80.0)) || s.watts != Some((210.0, 210.0))
        || s.celsius != Some((21, 21)) || s.heights != Some((700.0, 700.0)) {
        return Err(format!("wrong FIT summary: expected {laps} laps, got {}, heart {:?}, cadence {:?}, watts {:?}", ride.laps, s.heart, s.cadence, s.watts));
    }
    let route = measure("made a route", || l.ride_as_route(&name))?;
    println!("{route}");
    let path = measure("opened", || l.route(&route))?;
    println!("{} km", path.length() / 1000.0);
    if path.pts.len() < 2 || !path.has_heights() || path.pts.first() != ride.pts.first() {
        return Err("the route lost its start or heights".into());
    }
    std::fs::remove_dir_all(&dir).map_err(|e| e.to_string())
}

/// A ride of ours, as a file.
pub fn a_ride() -> Vec<u8> {
    fit::write(&Log::decode(&a_log()).unwrap()).unwrap()
}

/// The unit and an iPhone, with a radio between them that spoils, loses and doubles what they say. How much was understood.
fn talk(d: &mut Dice) -> u32 {
    use velo_core::ancs::{app_number, Allowed, Ancs, News};
    use velo_core::iphone::{Iphone, Post, CALENDAR, MAIL, WHATSAPP};
    let mut ancs = Ancs::new(Allowed { calls: true, messages: true, apps: Some(vec![(app_number(WHATSAPP.0), true), (app_number(MAIL.0), false)]), others: d.roll(2) == 0 });
    let mut phone = Iphone::new(1 + d.roll(500) as usize);
    let (mut ams, mut player) = (velo_core::music::Ams::default(), velo_core::iphone::Player::default());
    ams.begin();
    let long = "Ünïcödé 你到了吗 ☕ ".repeat(40);
    let (worse, mut understood, mut now) = (2 + d.roll(20), 0, 0);
    for _ in 0..30 {
        now += d.roll(4000);
        match d.roll(6) {
            0 => drop(phone.post(Post::call("Mum"))),
            1 => drop(phone.post(Post { old: true, ..Post::message("Old", &long) })),
            2 => drop(phone.post(Post { app: WHATSAPP, ..Post::message(&long, "Hello") })),
            3 => drop(phone.post(Post { app: [CALENDAR, MAIL][d.roll(2) as usize], subtitle: "About", ..Post::message("Anna", "x") })),
            4 => phone.remove(d.roll(20)),
            _ => drop(phone.post(Post::message("Anna", ["", "Ü", "OK"][d.roll(3) as usize]))),
        }
        for _ in 0..20 {
            while let Some((source, b)) = phone.next() {
                let b = if d.roll(worse) == 0 { damage(d, &b) } else { b };
                for _ in 0..[1, 1, 1, 1, 1, 1, 0, 2][d.roll(8) as usize] {
                    if source { ancs.on_source(&b, now) } else { ancs.on_data(&b) }
                }
            }
            while let Some(n) = ancs.news() {
                understood += 1;
                if let News::Message { from, text, .. } = n {
                    assert!(from.len() < 1100 && text.len() < 2200, "it asked for less");
                }
            }
            now += d.roll(900);
            while let Some((keys, b)) = player.next() {
                let b = if d.roll(worse) == 0 { damage(d, &b) } else { b };
                if keys { ams.on_keys(&b) } else { ams.on_update(&b, now) }
            }
            ams.press(velo_core::music::Key::ALL[d.roll(5) as usize]);
            if let Some(w) = ams.next() {
                let _ = player.write(&w);
                ams.on_taken();
            }
            player.now = now;
            if let Some(m) = ams.news(now) {
                let at = m.place_after(d.roll(u32::MAX));
                assert!(m.title.len() < 400 && m.volume.is_none_or(|v| v <= 100) && m.length.is_none_or(|l| at <= l));
            }
            if d.roll(6) == 0 {
                ancs.act(d.roll(20), d.roll(2) == 0);
            }
            let Some(q) = ancs.next(now) else { break };
            let q = if d.roll(worse) == 0 { damage(d, &q) } else { q };
            ancs.on_taken(phone.control(&q).is_ok());
        }
    }
    understood.min(1)
}

/// A short extract from a local package if available, otherwise a few pages
/// of real vector tiles made locally. Check the undamaged input before fuzzing it.
fn sample_package(samples: Option<&str>, tile: &[u8]) -> Result<Vec<u8>, String> {
    use std::io::Read;
    let mut data = Vec::new();
    if let Some(path) = samples.map(|s| std::path::Path::new(s).join("sb/data/liechtenstein.mbtiles")).filter(|p| p.exists()) {
        let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
        file.take(600 << 10).read_to_end(&mut data).map_err(|e| e.to_string())?;
    } else {
        let tiles: Vec<_> = (0..256).map(|i| (package::At { z: 14, x: 8000 + i, y: 5000 }, tile.to_vec())).collect();
        data = package::sample::package(&tiles);
    }
    let mut n = 0;
    Package::default().feed(&data, &mut |t| t.z == 14 || t.z == 9, &mut |_, _, _| n += 1).map_err(|e| e.text())?;
    if n == 0 {
        return Err("no tiles read from the undamaged package".into());
    }
    println!("clean package: {n} tiles");
    Ok(data)
}

pub fn run(map: &'static [u8], route: Route, samples: Option<&str>, seed: u64, steps: u32) -> Result<(), String> {
    let mut d = Dice(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
    let text = |p: String| std::fs::read_to_string(p).ok();
    let files = |dir: &str, end: &str| -> Vec<Vec<u8>> {
        let Some(s) = samples else { return vec![] };
        std::fs::read_dir(format!("{s}/{dir}")).into_iter().flatten().flatten().filter(|e| e.file_name().to_string_lossy().ends_with(end)).filter_map(|e| std::fs::read(e.path()).ok()).collect()
    };
    let log = a_log();
    let ride = a_ride();
    let packed = fit::pack_as_stock(&ride);
    let config = Config { route: "Somewhere".into(), recent: (0..6).map(|i| (Pt::new(i * 1000, 5), "Café du Lac".into())).collect(), ..Config::default() };
    let config = config.encode_sealed(velo_core::net::Sealed { network: &[1; 38], phone: &[2; 90] });
    let setup = Setup::default().to_file();
    let track: String = "<gpx><trk><name>A &amp; B</name><trkseg>".to_string()
        + &(0..60).map(|i| format!("<trkpt lat=\"{}\" lon=\"6.0\"><ele>{}</ele></trkpt>", 45.0 + i as f64 * 0.001, 400 + i)).collect::<String>()
        + "</trkseg></trk></gpx>";
    let poly = samples.and_then(|s| text(format!("{s}/geo/corse.poly"))).unwrap_or("corse\n1\n 8.5 41.3\n 9.6 41.3\n 9.4 43.1\nEND\nEND\n".into());
    let outline = Outline::parse("corse", "Corse", &poly).ok_or("the outline does not parse")?.encode();
    let index = r#"{"type":"FeatureCollection","features":[{"properties":{"id":"france","parent":"europe","name":"France","urls":{"poly":"https://download.geofabrik.de/europe/france.poly"}}},{"properties":{"id":"corse","parent":"france","name":"Corse","urls":{"poly":"https://download.geofabrik.de/europe/france/corse.poly"}}}]}"#;
    let list = regions::encode_index(&regions::parse_index(index));
    let tile = mvt::sample::tile(&[("transportation", &[(2, &[("class", "primary")], &[(0, 100), (3000, 500)])])]);
    let package = sample_package(samples, &tile)?;
    let mut tiles = files("mvt", ".pbf");
    if tiles.is_empty() {
        tiles.push(tile);
    }
    let route_bytes = Route { pts: route.pts[..200.min(route.pts.len())].to_vec(), ..Route::new("R".into(), route.pts[..200.min(route.pts.len())].to_vec(), vec![], vec![]) }.encode();
    let small = pack::parts(&map[..pack::HEAD.min(map.len())]).ok_or("no pack")?;
    let &(_, at, len) = small.2.iter().find(|p| p.0 == pack::MAP).ok_or("no map")?;
    let whole = &map[at as usize..(at + len) as usize];
    let good = Map::open(whole).map_err(|_| "the map does not open")?;
    let good_map = Map::open(whole).map_err(|_| "the map does not open")?;
    let route_pts = route.pts.clone();
    // Tiles of our own kind, as they are in the file.
    let own: Vec<Vec<u8>> = (0..good.levels.len())
        .flat_map(|l| {
            let v = &good.levels[l];
            let (n, mut out) = (v.cols * v.rows, vec![]);
            for i in (0..n).step_by((n as usize / 12).max(1)) {
                out.extend(good.tile_bytes(l, v.tx0 + i % v.cols, v.ty0 + i / v.cols).map(|b| b.into_owned()));
            }
            out
        })
        .collect();
    let some = Plan::square((268, 190)).tiles;
    let fonts = velo_core::letters::sample::fonts();
    let mut px = vec![0u16; SCREEN_W * SCREEN_H];
    let names = ["fit", "log", "config", "setup", "gpx", "poly", "outline", "index.json", "index", "server tile", "own tile", "route", "pack head", "map", "nmea", "nrf", "sensor", "old setup", "way", "find", "package", "peaks", "two shares", "stock ride", "iphone", "known iphone", "letters"];
    let peaks = "42.3799\t8.9457\tpeak\t\t2706\tMonte Cinto\n42.29\t8.88\tsaddle\tyes\t1477 m\tCol de Vergio\n";
    let mut most = vec![(0usize, 0u128, 0u32); names.len()];
    for n in 0..steps {
        let k = (n as usize) % names.len();
        // Drawing a damaged map takes longest; it comes less often.
        if (k == 13 || (18..=20).contains(&k)) && !(n as usize / names.len()).is_multiple_of(8) {
            continue;
        }
        let pick = |v: &[Vec<u8>], d: &mut Dice| if v.is_empty() { vec![] } else { v[d.roll(v.len() as u32) as usize].clone() };
        let good: Vec<u8> = match k {
            0 => ride.clone(),
            1 => log.clone(),
            2 => config.clone(),
            3 => setup.clone(),
            4 => track.clone().into_bytes(),
            5 => poly.clone().into_bytes(),
            6 => outline.clone(),
            7 => index.into(),
            8 => list.clone(),
            9 => pick(&tiles, &mut d),
            10 => pick(&own, &mut d),
            11 => route_bytes.clone(),
            12 => map[..pack::HEAD].to_vec(),
            13 | 18 | 19 => whole.to_vec(),
            20 => package.clone(),
            21 => peaks.into(),
            22 => pick(&own, &mut d),
            23 => packed.clone(),
            24 => vec![],
            25 => velo_core::iphone::Pretend::known().encode(),
            26 => pick(&fonts, &mut d),
            14 => b"$GNRMC,120000.00,A,4511.31,N,00543.47,E,12.1,084.4,140726,,,A*7F\r\n$GNGGA,120000.00,4511.31,N,00543.47,E,1,12,0.9,214.0,M,50.0,M,,*4F\r\n".to_vec(),
            16 => (0..14).map(|_| d.roll(256) as u8).collect(),
            17 => velo_core::setup::Setup::default().to_file(),
            _ => (0..4)
                .flat_map(|_| {
                    // A true frame with something in it, or a small lie about its length.
                    let id = [0, 1, 16, 120, 11, 17][d.roll(6) as usize];
                    let first = [0x24, 0x52, 0x49, 0xe2, 0xf0, 0xf1, 0x17, 0x53, 0xf3][d.roll(9) as usize];
                    let mut f = vec![0xa5, 0, 0x6f, 0x1f, 1, id, first, d.roll(5) as u8];
                    (0..d.roll(12)).for_each(|_| f.push([0, 1, 4, 5, 255][d.roll(5) as usize]));
                    f[1] = f.len() as u8 - 2 + (d.roll(10) == 0) as u8;
                    let c = nrf::crc16(&f);
                    f.extend(c.to_le_bytes());
                    f
                })
                .collect(),
        };
        let mut bad = if k == 18 || k == 19 { good.clone() } else { damage(&mut d, &good) };
        let ends = [0, 1].map(|_| route_pts[d.roll(route_pts.len() as u32) as usize]);
        if k == 18 || k == 19 {
            // Only the tiles along the way, so that the search meets the damage.
            for p in ends {
                for (dx, dy) in [(0, 0), (1, 0), (0, 1), (-1, 0), (0, -1)] {
                    let (tx, ty) = ((p.x >> 16) + dx, (p.y >> 16) + dy);
                    let Some(l) = good_map.levels.iter().position(|l| l.zoom == 14) else { continue };
                    if let Some(std::borrow::Cow::Borrowed(b)) = good_map.tile_bytes(l, tx as _, ty as _) {
                        let from = b.as_ptr() as usize - whole.as_ptr() as usize;
                        for _ in 0..d.roll(6) {
                            bad[from + d.roll(b.len() as u32) as usize] = d.roll(256) as u8;
                        }
                    }
                }
            }
        }
        // Damage behind a checksum is found there. To get further in, make the checksum right again.
        if d.roll(4) != 0 {
            match k {
                0 if bad.len() > 16 => {
                    let n = bad.len() - 2;
                    let size = (n - (bad[0] as usize).min(n)) as u32;
                    bad[4..8].copy_from_slice(&size.to_le_bytes());
                    let c = fit::crc(&bad[..n]);
                    bad[n..].copy_from_slice(&c.to_le_bytes());
                }
                2 | 3 | 17 if bad.len() > 4 => {
                    let n = bad.len() - 4;
                    let c = velo_core::bytes::crc32(&bad[..n]);
                    bad[n..].copy_from_slice(&c.to_le_bytes());
                }
                _ => {}
            }
        }
        let (before, t) = (LIVE.load(Relaxed), Instant::now());
        MOST.store(before, Relaxed);
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let a = |x: Option<()>| x.is_some() as u32;
            match k {
                0 => {
                    let _ = fit::totals(&bad[bad.len().saturating_sub(fit::TAIL)..]);
                    let r = fit::read(&bad, true).ok();
                    a(r.map(|r| assert!(r.ele.is_empty() || r.ele.len() == r.pts.len(), "heights without points")));
                    let mut r = fit::Reader::new(300);
                    a(r.feed(&bad).ok().and_then(|_| r.end().ok()).map(|s| drop((velo_core::story::figures(&s, &Default::default()), velo_core::story::laps(&s, &Default::default())))))
                }
                1 => a(Log::decode(&bad).map(|l| drop(fit::write(&l).map(|f| fit::read(&f, true).expect("our own file can be read"))))),
                2 => a(Config::decode_sealed(&bad).map(|(c, sealed)| assert_eq!(Config::decode_sealed(&c.encode_sealed(sealed)), Some((c, sealed))))),
                3 | 17 => a(Setup::from_file(&bad).map(|s| assert_eq!(Setup::from_file(&s.to_file()), Some(s)))),
                4 => a(gpx::read(&String::from_utf8_lossy(&bad)).ok().map(|t| assert!(t.ele.is_empty() || t.ele.len() == t.pts.len(), "heights without points"))),
                5 => a(Outline::parse("x", "X", &String::from_utf8_lossy(&bad)).map(|o| drop(Outline::decode(&o.encode()).expect("an outline comes back")))),
                6 => a(Outline::decode(&bad).map(drop)),
                7 => {
                    regions::parse_index(&String::from_utf8_lossy(&bad));
                    a(Some(()))
                }
                8 => a(regions::decode_index(&bad).map(drop)),
                9 => {
                    let z = [9, 12, 14][d.roll(3) as usize];
                    a(mvt::convert(&bad, z).ok().map(|t| drop(Tile::decode(&t)))) + (online::convert(&bad, some[d.roll(some.len() as u32) as usize]).len() > 9_000_000) as u32
                }
                10 => {
                    let t = Tile::decode(&bad);
                    assert!((0..64).filter_map(|i| t.text(i)).all(|t| t.len() < 300), "a very long name");
                    1
                }
                11 => a(Route::decode(&bad).map(|r| {
                    let _ = (r.length(), r.height_at(500.0), r.climbing());
                    if r.pts.len() < 100_000 {
                        drop(Route::decode(&r.reversed().encode()).expect("a route comes back"));
                    }
                })),
                12 => a(pack::parts(&bad).map(drop)),
                20 => {
                    let pages = (bad.len() / package::PAGE).max(1) as u32;
                    let mut p = Package::resume(1 + d.roll(pages));
                    let from = (p.position() as usize).min(bad.len());
                    let mut n = 0;
                    let mut ok = true;
                    for part in bad[from..].chunks(1 + d.roll(20_000) as usize) {
                        ok = ok && p.feed(part, &mut |t| t.z == 14 || t.z == 9, &mut |t, page, b| {
                            assert!(page as usize <= bad.len() / 4096 + 1);
                            n += 1;
                            if n % 16 == 0 {
                                let _ = mvt::convert(&b, t.z);
                            }
                        }).is_ok();
                    }
                    n.min(1)
                }
                21 => {
                    let v: Vec<_> = bad.split(|b| *b == b'\n').filter_map(|l| velo_core::tops::read(&String::from_utf8_lossy(l))).collect();
                    let n = v.len() as u32;
                    let tops = velo_core::tops::Tops::new(v);
                    let _ = [(9, 268, 189), (12, 2149, 1512), (14, 8598, 6050)].map(|(z, x, y)| tops.within(z, x, y).len());
                    // The other answer of that server, in pieces of any size.
                    let (mut a, mut ways) = (velo_core::both_ways::Answer::default(), velo_core::both_ways::BothWays::default());
                    let mut keep = |r: &[velo_core::geo::Pt]| {
                        let _ = ways.add(r);
                    };
                    bad.chunks(1 + bad.len() % 700).for_each(|b| a.feed(b, &mut keep));
                    a.end(&mut keep);
                    let _ = ways.within(14, 8598, 6050).len();
                    n.min(1)
                }
                23 => {
                    // In pieces of any size, and all there is to tell about it.
                    let (mut r, n) = (fit::Reader::new(300), 1 + bad.len() % 700);
                    let s = bad.chunks(n).try_for_each(|b| r.feed(b)).ok().and_then(|_| r.end().ok());
                    a(s.map(|s| {
                        assert!(s.ridden.pts.len() <= 300 && (s.ridden.ele.is_empty() || s.ridden.ele.len() == s.ridden.pts.len()));
                        drop((velo_core::story::figures(&s, &Default::default()), velo_core::story::laps(&s, &Default::default())));
                    }))
                }
                24 => talk(&mut d),
                26 => {
                    let signs = ["一", "口", "丶", "😀", "👍🏽", "二"];
                    let f = velo_core::letters::FontFile::open(Box::new(InMemory(bad.clone())), bad.len() as u32);
                    f.map_or(0, |mut f| signs.iter().filter(|g| f.draw(g).is_some()).count().min(1) as u32)
                }
                25 => a(velo_core::phone::Known::decode(&bad).map(|k| assert_eq!(velo_core::phone::Known::decode(&k.encode()), Some(k)))),
                22 => {
                    let other = pick(&own, &mut d);
                    let both = [velo_core::map::merge(&bad, &other), velo_core::map::merge(&other, &bad)];
                    both.iter().flatten().for_each(|b| drop(Tile::decode(b)));
                    both[0].is_some() as u32
                }
                13 => {
                    // The file lives as long as the map does: only for this step.
                    let ok = Map::open(&bad).is_ok();
                    let mut app = App::new(Map::open(&bad).into_iter().collect::<Vec<_>>(), Some(route.clone()));
                    let p = route.pts[d.roll(route.pts.len() as u32) as usize];
                    app.on_fix(Fix { pos: Some(p), speed_mps: 6.0, course: Some(d.roll(360) as f32), time_s: Some(43_200), day: Some(20_649), ..Fix::default() }, 1000);
                    for mpp in [2.0, 7.0, 25.0, 90.0, 400.0] {
                        app.set_scale(mpp);
                        app.draw(&mut Canvas::new(&mut px, SCREEN_W, SCREEN_H), 2000);
                    }
                    ok as u32
                }
                19 => {
                    use velo_core::search::{search, What, STOPS};
                    let words = ["col de la", "rue", "a", "huez alpe", "L", "bourg d'oisans", "\u{301}\u{301}", "ß ß ß ß ß ß ß ß ß ß ß ß ß ß ß ß ß ß ß ß ß ß ß ß ß ß ß ß ß ß ß ß ß ß ß ß"];
                    let what = if d.roll(3) == 0 { What::Stop(STOPS[d.roll(5) as usize].0) } else { What::Name(words[d.roll(words.len() as u32) as usize].into()) };
                    let maps = Atlas::new(Map::open(&bad).into_iter().collect());
                    search(&maps, ends[0], &what, || 3 << 20, &|| true, |_| {}).len() as u32
                }
                18 => {
                    use velo_core::roads::{cues, find_and_tell, Goal, Rider};
                    let maps = Atlas::new(Map::open(&bad).into_iter().collect());
                    let who = Rider { at: ends[0], course: Some(d.roll(360) as f32), taste: velo_core::roads::Taste { paved: d.roll(2) == 0, lean: velo_core::roads::Lean::ALL[d.roll(3) as usize], ..Default::default() } };
                    let mut e = Effort::default();
                    let r = find_and_tell(&maps, who, &Goal::To(ends[1]), || 2_500_000, &mut e);
                    let _ = cues(&maps, &route, || 2_500_000);
                    if let Ok(r) = &r {
                        assert!(r.cues.iter().all(|c| (c.point as usize) < r.pts.len()), "a turn beyond the end");
                    }
                    r.is_ok() as u32
                }
                14 => {
                    let mut r = nmea::Parser::default();
                    bad.iter().filter_map(|b| r.push(*b)).count() as u32
                }
                16 => {
                    use velo_core::sensors::{advert, Pretend, SensorEvent, Sensors, Sensor};
                    let mut s = Sensors::default();
                    s.known = Pretend::ALL.iter().map(|(addr, gives, name)| Sensor { addr: *addr, kind: 1, gives: *gives, wheel_mm: 2105, name: name.to_string() }).collect();
                    s.start_search(0);
                    let (gives, name) = advert(&bad);
                    s.on(SensorEvent::Found { addr: [7; 6], kind: 0, gives, name, rssi: -40 }, 0);
                    for kind in [120, 121, 122, 123, 11, 17, 40] {
                        let addr = velo_core::ant::Device { kind, number: 1, trans: 1 }.address();
                        s.known.push(Sensor { addr, kind: velo_core::ant::KIND, gives: velo_core::ant::gives(kind), wheel_mm: 2105, name: "x".into() });
                        s.on(SensorEvent::Up(addr), 0);
                        for (i, part) in bad.chunks(8).enumerate() {
                            s.on(SensorEvent::Data(addr, kind as u16, part.to_vec()), i as u32 * 250);
                            let v = s.speed(i as u32 * 250).unwrap_or(0.0);
                            assert!((0.0..60.0).contains(&v), "{v} m/s");
                            let _ = (s.body(i as u32 * 250), s.reading(addr, i as u32 * 250), s.weak(addr));
                        }
                    }
                    for (i, part) in bad.chunks(5).chain([&bad[..]]).enumerate() {
                        for (addr, ..) in Pretend::ALL {
                            s.on(SensorEvent::Up(addr), 0);
                            for what in [0x2A37, 0x2A5B, 0x2A63, 0x2A19] {
                                s.on(SensorEvent::Data(addr, what, part.to_vec()), i as u32 * 700);
                                let v = s.speed(i as u32 * 700).unwrap_or(0.0);
                                assert!((0.0..60.0).contains(&v), "{v} m/s");
                                s.measure(v, true, i as u32 * 700);
                                let _ = (s.body(i as u32 * 700), s.reading(addr, i as u32 * 700), s.battery(addr));
                            }
                        }
                    }
                    1
                }
                _ => {
                    let mut r = nrf::Decoder::default();
                    bad.iter().filter_map(|b| r.push(*b)).count() as u32
                }
            }
        }));
        let used = MOST.load(Relaxed).saturating_sub(before);
        let us = t.elapsed().as_micros();
        let save = || {
            let p = format!("out/fuzz-{}-{seed}-{n}.bin", names[k].replace(' ', "-"));
            let _ = std::fs::write(&p, &bad);
            p
        };
        match r {
            Err(_) => return Err(format!("{}: panicked, seed {seed}, step {n}, see {}", names[k], save())),
            Ok(ok) => most[k].2 += (ok > 0) as u32,
        }
        // A map keeps some decoded tiles; anything else that asks for more than this is wrong.
        let limit = if k == 13 { 6 << 20 } else { 3 << 20 };
        if used > limit {
            return Err(format!("{}: {} KB of memory for {} bytes, seed {seed}, step {n}, see {}", names[k], used >> 10, bad.len(), save()));
        }
        most[k].0 = most[k].0.max(used);
        most[k].1 = most[k].1.max(us);
    }
    print!("seed {seed}, {steps} steps:");
    for (n, m) in names.iter().zip(&most) {
        print!(" {n} {}x read, {} KB, {} us;", m.2, m.0 >> 10, m.1);
    }
    println!(" all well");
    Ok(())
}
