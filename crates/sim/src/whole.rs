//! A whole region into the squares of a storage folder, as the unit does it.
//! `sim whole PACKAGE.mbtiles ID NAME OUTLINE.poly TOPS.tsv ROADS.json STORE [--stop MB] [--no-index]` does it with files that are there;
//! the browser simulator fetches them, and keeps them in out/packages.
use library::whole::Kept;
use library::Library;
use maps::{convert, curl, head, outline, parts, Head, Job, Made, NO_ANSWER};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::Arc;
use std::time::Instant;
use velo_core::net::Whole;
use velo_core::regions::Outline;

/// The date the maps of a simulated unit get.
fn any(edition: &str) -> Head {
    Head { date: 1_798_000_000, edition: edition.into(), ..Head::default() }
}
fn say(m: &Made) {
    println!("{} MB read, {} tiles converted, {} lost, {} out of turn, {} peaks and passes; {} squares, {:.1} MB, in {:.1} s{}", m.read >> 20, m.tiles, m.lost, m.strays, m.tops, m.squares, m.bytes as f32 / 1048576.0, m.seconds, if m.all { "" } else { "; stopped" });
}

pub fn run(a: &[String], stop: Option<u64>, index: bool) -> Result<(), String> {
    let [package, id, name, poly, tops, roads, store] = a else { return Err("sim whole PACKAGE.mbtiles ID NAME OUTLINE.poly TOPS.tsv ROADS.json STORE [--stop MB]".into()) };
    let text = |p: &str| std::fs::read_to_string(p).map_err(|e| format!("{p}: {e}"));
    let library = Arc::new(Library::new(store, |_| Some((3_827_957_760, 2_830_000_000))));
    let o = Outline::parse(id, name, &text(poly)?).ok_or("the outline is not understood")?;
    library.save_outline(&o)?;
    for (what, file) in [(Kept::Tops, tops), (Kept::BothWays, roads)] {
        let answer = text(file)?;
        // As it comes from the network.
        let mut parts = answer.as_bytes().chunks(5000);
        library.keep(id, what, &mut |f| Ok(parts.next().map(f).is_some()))?;
    }
    let mut from = None;
    let job = Job { region: &o, package: package.as_ref(), head: any("a file"), update: false, again: false, index, threads: 2 };
    let made = convert(&library, job, &mut |(at, _), _| {
        let from = *from.get_or_insert(at);
        stop.is_none_or(|s| at - from < s << 20)
    })?;
    say(&made);
    Ok(())
}

pub fn size(library: &Library, id: &str) -> Result<u64, String> {
    parts(library, id)?.iter().map(|r| Ok(head(&r.package_url())?.size)).sum()
}
pub fn fetch(library: &Arc<Library>, id: &str, update: bool, stop: &AtomicBool, tell: &dyn Fn(Whole)) -> Result<String, String> {
    let v = parts(library, id)?;
    let (mut here, mut all) = (0, 0);
    std::fs::create_dir_all("out/packages").map_err(|e| e.to_string())?;
    for (i, r) in v.iter().enumerate() {
        let o = outline(library, r)?;
        let file = format!("out/packages/{}.mbtiles", r.id.replace('/', "+"));
        if !Path::new(&file).exists() {
            curl(&["-o", &file, &r.package_url()]).ok_or(NO_ANSWER)?;
        }
        maps::extras(library, &o);
        let total = o.squares.len();
        let had = total - library.missing(&o, 0).len();
        let part = (i as u32 + 1, v.len() as u32);
        let mut last = Instant::now();
        let job = Job { region: &o, package: file.as_ref(), head: any("a file"), update, again: false, index: true, threads: 2 };
        let made = convert(library, job, &mut |(at, size), done| {
            if last.elapsed().as_millis() > 300 {
                last = Instant::now();
                tell(Whole { id: id.into(), name: r.name.clone(), part, kb: ((at / 1000) as u32, (size / 1000) as u32), squares: ((had + done) as u32, total as u32), details: false, relief: (0, 0) });
            }
            // Slowly, so that there is something to see.
            std::thread::sleep(std::time::Duration::from_millis(100));
            !stop.load(Relaxed)
        })?;
        say(&made);
        (here, all) = (here + (had + made.squares).min(total), all + total);
        if !stop.load(Relaxed) {
            let flat: Vec<_> = library.without_heights().into_iter().filter(|s| o.squares.contains(s)).collect();
            crate::ground::fetch(library, &flat, &mut |n, of| {
                tell(Whole { id: id.into(), name: r.name.clone(), part, kb: (1, 1), squares: (total as u32, total as u32), details: false, relief: (n as u32, of as u32) });
                !stop.load(Relaxed)
            })?;
        }
        if stop.load(Relaxed) {
            return Ok(format!("{here} of {all} squares downloaded"));
        }
    }
    Ok("Region downloaded".into())
}
