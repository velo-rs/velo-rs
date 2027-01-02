//! Ways over the roads of the map: one, or many at random.
use crate::*;

/// Looks for a way over the roads and draws it.
pub fn way(a: &Args, u: &mut Unit) -> Result<(), String> {
    let (from, to) = (a.place("--pos").ok_or(USAGE)?, a.place("--to").ok_or(USAGE)?);
    let atlas = Atlas::new(vec![a.map()?]);
    let t = Instant::now();
    memory::start();
    let mut effort = velo_core::sketch::Effort { eager: a.num("--eager"), ..Default::default() };
    let r = velo_core::roads::find_and_tell(&atlas, velo_core::roads::Rider { at: from, course: a.num("--course"), taste: velo_core::roads::Taste { paved: a.has("--paved"), lean: a.lean(), ..Default::default() } }, &velo_core::roads::Goal::To(to), memory::room, &mut effort);
    println!("{} detail tiles, {} overview tiles, {} junctions, {} links, hurried {}, costs {:.0}", effort.tiles, effort.first, effort.junctions, effort.links, effort.hurried, effort.cost);
    let r = r?;
    println!("on {}", (0..5).map(|i| format!("{} {:.1} km", velo_core::roads::MIX_NAMES[i], r.mix[i] / 1000.0)).collect::<Vec<_>>().join(", "));
    let direct = from.units_to(to) * from.metres_per_unit() / 1000.0;
    println!("at most {} KB of memory", memory::peak() >> 10);
    println!("{:.1} km ({direct:.1} km as the crow flies), {} turns, {} points, {:.0} ms", r.length() / 1000.0, r.cues.len(), r.pts.len(), t.elapsed().as_secs_f32() * 1000.0);
    for c in r.cues.iter().take(if a.has("--all") { usize::MAX } else { 12 }) {
        println!("  {:6.2} km {:?} {}", r.dist[c.point as usize] / 1000.0, c.turn, c.road);
    }
    if let Some(p) = a.get("--gpx") {
        let pts: String = r.pts.iter().map(|p| p.to_lat_lon()).map(|(a, b)| format!("<trkpt lat=\"{a:.6}\" lon=\"{b:.6}\"></trkpt>\n")).collect();
        std::fs::write(p, format!("<gpx version=\"1.1\"><trk><trkseg>\n{pts}</trkseg></trk></gpx>\n")).map_err(|e| e.to_string())?;
    }
    let mut app = App::new(atlas, Some(r));
    app.set(Setting::NorthUp, true);
    app.set_scale(a.num("--mpp").unwrap_or(24.0));
    app.on_fix(u.fix(from, 0.0), 1000);
    frame(&mut app, &mut u.px, 1000);
    save(a.word(2)?, &u.px)
}

/// Random ways over the whole map: none may crash, take long, or need more memory than the unit has.
pub fn ways(a: &Args, u: &mut Unit) -> Result<(), String> {
    a.num("--free").inspect(|kb| memory::FREE.store((*kb as usize) << 10, std::sync::atomic::Ordering::Relaxed));
    let m = a.map()?;
    let b = m.bounds;
    let atlas = Atlas::new(vec![m]);
    let mut dice = fuzz::Dice(a.seed().wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
    let mut said: std::collections::BTreeMap<String, u32> = Default::default();
    let (mut most, mut slowest) = (0, 0.0f32);
    for _ in 0..a.num("--n").unwrap_or(100.0) as u32 {
        let mut place = |near: Option<Pt>| {
            let k = 1000 >> dice.roll(6);
            let (w, h) = ((b.x1 - b.x0) / 1000 * k, (b.y1 - b.y0) / 1000 * k);
            let from = near.unwrap_or(Pt::new((b.x0 + b.x1) / 2, (b.y0 + b.y1) / 2));
            Pt::new((from.x + dice.roll(w as u32) as i32 - w / 2).clamp(b.x0, b.x1), (from.y + dice.roll(h as u32) as i32 - h / 2).clamp(b.y0, b.y1))
        };
        let from = place(None);
        let to = place(Some(from));
        let who = velo_core::roads::Rider { at: from, course: (dice.roll(2) == 0).then(|| dice.roll(360) as f32), taste: velo_core::roads::Taste { paved: dice.roll(2) == 0, lean: velo_core::roads::Lean::ALL[dice.roll(3) as usize], ..Default::default() } };
        let goal = if dice.roll(3) == 0 {
            let line: Vec<(Pt, f32)> = (0..300).map(|i| (to.lerp(from, i as f32 / 400.0), i as f32 * 20.0)).collect();
            velo_core::roads::Goal::Rejoin { ahead: line, skip: [0.0, 500.0][dice.roll(2) as usize], start: dice.roll(2) == 0 }
        } else {
            velo_core::roads::Goal::To(to)
        };
        memory::start();
        let t = Instant::now();
        let r = velo_core::roads::find(&atlas, who, &goal, memory::room);
        (most, slowest) = (most.max(memory::peak()), slowest.max(t.elapsed().as_secs_f32()));
        *said.entry(r.map_or_else(|e| e, |_| "found".into())).or_default() += 1;
    }
    println!("at most {} KB, {:.0} ms; {said:?}", most >> 10, slowest * 1000.0);
    if a.has("--only") {
        return Ok(());
    }
    // The same with someone who looks around on the map meanwhile, at every scale: both share the memory.
    let screen = a.map()?;
    memory::start();
    let mut app = App::new(vec![screen], None);
    app.set_both(both);
    app.set_memory(memory::free);
    let (mut drawn, mut holes, mut less) = (0, 0, 0);
    let mut atlas = Some(atlas);
    memory::peak();
    most = 0;
    for i in 0..a.num("--n").unwrap_or(100.0) as u32 {
        let mut place = || Pt::new(b.x0 + dice.roll((b.x1 - b.x0) as u32) as i32, b.y0 + dice.roll((b.y1 - b.y0) as u32) as i32);
        let who = velo_core::roads::Rider { at: place(), course: None, taste: Default::default() };
        let to = velo_core::roads::Goal::To(place());
        // As `seek` does it.
        app.set_free(0);
        std::thread::scope(|s| {
            let theirs = atlas.take().expect("it comes back each time");
            let search = s.spawn(move || (velo_core::roads::find(&theirs, who, &to, memory::room), theirs));
            while !search.is_finished() {
                app.set_scale([1.5, 2.5, 4.0, 7.0, 7.9, 13.0, 24.0, 39.0, 48.0, 95.0][dice.roll(10) as usize]);
                let p = Pt::new(b.x0 + dice.roll((b.x1 - b.x0) as u32) as i32, b.y0 + dice.roll((b.y1 - b.y0) as u32) as i32);
                app.on_fix(u.fix(p, dice.roll(360) as f32), i * 1000);
                frame(&mut app, &mut u.px, i * 1000);
                drawn += 1;
                holes += app.has_holes() as u32;
            }
            let (r, theirs) = search.join().expect("no search may crash");
            atlas = Some(theirs);
            less += r.is_err_and(|e| e.contains("memory")) as u32;
        });
        app.set_free(memory::free());
        most = most.max(memory::peak());
    }
    println!("with {drawn} pictures of the map meanwhile, {holes} of them with tiles missing for a moment: {less} searches without memory, at most {} KB together", most >> 10);
    if most > memory::FREE.load(std::sync::atomic::Ordering::Relaxed) { Err("too much memory".into()) } else { Ok(()) }
}

/// Looks for places by their names.
pub fn find_places(a: &Args) -> Result<(), String> {
    let files = a.0[1..].iter().take_while(|f| f.ends_with(".vpak"));
    let mut maps = vec![];
    for f in files.clone() {
        let m = pack::Pack::open(read(f)?).ok().and_then(|p| p.part(pack::MAP)).ok_or("no map")?;
        maps.push(Map::open_file(Box::new(find::Counted(m)), 0, m.len() as u32).map_err(|_| "no map")?);
    }
    let maps = Atlas::new(maps);
    let at = a.place("--pos").ok_or("a place")?;
    a.0[files.count() + 3..].iter().for_each(|w| find::find(&maps, at, w));
    Ok(())
}
