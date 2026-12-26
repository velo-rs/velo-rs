//! The maps of whole countries, made on a computer and brought to the unit. `tools/maps.sh` starts it.
mod unit;

use library::Library;
use maps::{convert, curl, download, has_peaks, head, heights, outline, peaks, Job, NO_ANSWER};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::time::{Duration, Instant};
use unit::{size, Drive, Load, Place, Progress, Web};
use velo_core::regions::{parse_index, Region, INDEX};

const HELP: &str = "\
Makes the maps of whole countries on this computer and brings them to the unit.

  tools/maps.sh list [WORD]             which countries and regions there are
  tools/maps.sh send ADDRESS REGION...  bring them to the unit over Wi-Fi, for example: france switzerland italy.
                                        The address is on the unit under Maps, Add maps, By Wi-Fi. It is remembered: the
                                        next time, tools/maps.sh send is enough
  tools/maps.sh copy FOLDER REGION...   the same by USB: the folder where the unit's drive appears

What is not on this computer yet is downloaded and converted first. Both only bring what the unit does not have, and delete
nothing. Everything can be stopped with Ctrl+C and started again: it goes on where it was.

  tools/maps.sh get REGION...           only download and convert; with --update, get newer maps
  tools/maps.sh show                    what is ready here

  --folder FOLDER where the maps are kept (maps)
  --keep          keep the downloaded packages, which are three times as large as the maps
  --no-heights    without the heights for contour lines, shaded hills and climbs";

struct Options {
    words: Vec<String>,
    folder: PathBuf,
    keep: bool,
    update: bool,
    heights: bool,
}

/// Total and free bytes, as `df` tells them.
fn space(p: &Path) -> Option<(u64, u64)> {
    let o = Command::new("df").args(["-B1", "--output=size,avail"]).arg(p).output().ok()?;
    let t = String::from_utf8(o.stdout).ok()?;
    let mut n = t.lines().nth(1)?.split_whitespace().map(|n| n.parse::<u64>());
    Some((n.next()?.ok()?, n.next()?.ok()?))
}

fn main() {
    let mut o = Options { words: vec![], folder: PathBuf::from(std::env::var_os("MAPS_HOME").unwrap_or_default()).join("maps"), keep: false, update: false, heights: true };
    let mut a = std::env::args().skip(1);
    while let Some(w) = a.next() {
        match w.as_str() {
            "--folder" => o.folder = a.next().unwrap_or_default().into(),
            "--keep" => o.keep = true,
            "--update" => o.update = true,
            "--no-heights" => o.heights = false,
            "-h" | "--help" => o.words.clear(),
            _ if w.starts_with("--") => return end(Err(format!("{w} is not known. {HELP}"))),
            _ => o.words.push(w),
        }
    }
    let words = std::mem::take(&mut o.words);
    let (what, rest) = words.split_first().map_or(("", &[][..]), |(w, r)| (w.as_str(), r));
    end(match what {
        "list" => list(&o, rest),
        "get" if !rest.is_empty() => get(&o, rest),
        "show" => show(&o),
        "send" => send(&o, rest),
        "copy" if !rest.is_empty() => drive(&rest[0]).and_then(|mut d| bring(&o, &rest[1..], &mut d)),
        "" => {
            println!("{HELP}");
            Ok(())
        }
        _ => Err(HELP.into()),
    });
}
fn end(r: Result<(), String>) {
    if let Err(e) = r {
        eprintln!("{e}");
        std::process::exit(1);
    }
}

fn library(o: &Options) -> Result<Arc<Library>, String> {
    std::fs::create_dir_all(&o.folder).map_err(|e| format!("{}: {e}", o.folder.display()))?;
    Ok(Arc::new(Library::new(&o.folder, space)))
}
/// The list of all regions, fetched once.
fn regions(l: &Library) -> Result<Vec<Region>, String> {
    if let Some(v) = l.region_list() {
        return Ok(v);
    }
    let t = curl(&[INDEX]).ok_or(NO_ANSWER)?;
    let v = parse_index(&String::from_utf8_lossy(&t));
    if v.is_empty() {
        return Err("The list of regions was not understood".into());
    }
    l.save_region_list(&v)?;
    Ok(v)
}
fn plain(t: &str) -> String {
    velo_core::search::fold(t).replace([' ', '_'], "-")
}
/// Which region someone means, by its short name or its full one.
fn find<'r>(list: &'r [Region], word: &str) -> Result<&'r Region, String> {
    let w = plain(word);
    let same = |r: &&Region| r.id == word || r.id.rsplit('/').next() == Some(&w) || plain(&r.name) == w;
    let v: Vec<&Region> = list.iter().filter(same).collect();
    match v[..] {
        [r] => Ok(r),
        [] => {
            let like: Vec<&str> = list.iter().filter(|r| r.id.contains(&w) || plain(&r.name).contains(&w)).map(|r| r.id.as_str()).take(8).collect();
            Err(format!("There is no region \"{word}\".{}", if like.is_empty() { " See: tools/maps.sh list".into() } else { format!(" Is it one of these? {}", like.join(", ")) }))
        }
        _ => v.iter().find(|r| r.id == word).copied().ok_or(format!("There are several of that name: {}", v.iter().map(|r| r.id.as_str()).collect::<Vec<_>>().join(", "))),
    }
}

fn list(o: &Options, words: &[String]) -> Result<(), String> {
    let list = regions(&*library(o)?)?;
    let w: Vec<String> = words.iter().map(|w| plain(w)).collect();
    let mut shown: Vec<&Region> = list.iter().filter(|r| if w.is_empty() { list.iter().any(|p| p.id == r.parent && p.parent.is_empty()) } else { w.iter().all(|w| r.id.contains(w) || plain(&r.name).contains(w) || r.parent == *w) }).collect();
    shown.sort_by_key(|r| (&r.parent, &r.name));
    let (mut last, mut out) = (None, String::new());
    for r in shown {
        if last != Some(&r.parent) {
            out += &format!("{}\n", list.iter().find(|p| p.id == r.parent).map_or("World", |p| &p.name));
            last = Some(&r.parent);
        }
        let n = velo_core::regions::packages(&list, &r.id).len();
        out += &format!("  {:<28} {}{}\n", r.id, r.name, match n { 0 => "  (only square by square, on the unit)".into(), 1 => String::new(), n => format!("  ({n} regions)") });
    }
    // Whoever reads it may have seen enough before the end.
    let _ = std::io::Write::write_all(&mut std::io::stdout(), out.as_bytes());
    Ok(())
}

fn get(o: &Options, words: &[String]) -> Result<(), String> {
    let l = library(o)?;
    // Only here: the others may run beside it, and what it is writing just then is no rubbish.
    l.tidy();
    let list = regions(&l)?;
    let asked: Vec<&Region> = words.iter().map(|w| find(&list, w)).collect::<Result<_, _>>()?;
    let mut all: Vec<Region> = Vec::new();
    for r in &asked {
        let parts = maps::parts(&l, &r.id).map_err(|_| format!("There is no package of {}: it can only be loaded square by square, on the unit", r.name))?;
        // The country itself too, so that the unit shows it as one.
        outline(&l, r)?;
        all.extend(parts.into_iter().filter(|p| !all.iter().any(|a| a.id == p.id)).collect::<Vec<_>>());
    }
    let packages = o.folder.join("packages");
    std::fs::create_dir_all(&packages).map_err(|e| e.to_string())?;
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get()).saturating_sub(2).clamp(1, 16);
    let (mut bad, mut bare) = (Vec::new(), Vec::new());
    for (i, r) in all.iter().enumerate() {
        let n = if all.len() > 1 { format!("{}/{} ", i + 1, all.len()) } else { String::new() };
        match one(o, &l, r, &packages, threads) {
            Ok((t, peaks)) => {
                println!("{n}{}: {t}", r.name);
                if !peaks {
                    bare.push(r);
                }
            }
            Err(e) => {
                println!("{n}{}: {e}", r.name);
                // A full disk stays full.
                if e.contains(library::whole::FULL) || e.contains("space") {
                    return Err("There is not enough room on this computer".into());
                }
                bad.push(r.id.clone());
            }
        }
    }
    // The server of the peaks may have more time by now. Their packages are still here.
    bare.retain(|r| match one(o, &l, r, &packages, threads) {
        Ok((t, true)) => {
            println!("{}: now with the names of its peaks: {t}", r.name);
            false
        }
        _ => true,
    });
    if !bare.is_empty() && bad.is_empty() {
        let ids: Vec<&str> = bare.iter().map(|r| r.id.as_str()).collect();
        println!("Complete, but without the names of peaks and passes, as their server is busy: {}", ids.join(" "));
        println!("To add them, run the same again later: tools/maps.sh get {}", ids.join(" "));
    }
    if !bad.is_empty() {
        return Err(format!("These are not complete. Please try again: tools/maps.sh get {}", bad.join(" ")));
    }
    show(o)
}
/// One package. What came of it, in words, and false if the names of its peaks could not be had.
fn one(o: &Options, l: &Arc<Library>, r: &Region, packages: &Path, threads: usize) -> Result<(String, bool), String> {
    let region = outline(l, r)?;
    let mut said = "it was here already".to_string();
    // The names of peaks and passes are not in the package. A map without them is a map all the same, and gets them later:
    // then all of it is made once more. If that was interrupted, they are still here.
    let here = l.missing(&region, 0).is_empty();
    let (mut named, mut again) = (true, false);
    if here && !o.update && (l.has_tops(&r.id) || !has_peaks(l, &region)) {
        match peaks(&region) {
            // There are none.
            Some(t) if !t.contains(&b'\t') => {}
            Some(t) => {
                l.save_tops(&r.id, &t)?;
                again = true;
            }
            None => named = false,
        }
    }
    if o.update || !here || again {
        let head = head(&r.package_url())?;
        // What is here is of this edition or newer.
        let newer = !here || again || !l.missing(&region, head.date).is_empty();
        if !newer {
            return Ok(("there is nothing newer".into(), true));
        }
        let file = packages.join(format!("{}.mbtiles", r.id.replace('/', "+")));
        if file.metadata().map_or(true, |m| m.len() != head.size) {
            if space(packages).is_some_and(|s| s.1 < head.size + head.size / 2) {
                return Err(format!("no space for {}", size(head.size)));
            }
            let mut p = Progress::new(&format!("{}: downloading", r.name), head.size);
            let done = download(&r.package_url(), &head, &file, &mut |n| p.tell(n));
            p.end();
            done?;
        }
        if !l.has_tops(&r.id) {
            match peaks(&region) {
                Some(t) => l.save_tops(&r.id, &t)?,
                None => {
                    eprintln!("  {}: the names of its peaks come later, their server is busy", r.name);
                    named = false;
                }
            }
        }
        let mut p = Progress::new(&format!("{}: converting", r.name), 0);
        let job = |update| Job { region: &region, package: &file, head: head.clone(), update, again: again && !update, index: true, threads };
        let mut made = convert(l, job(false), &mut |(at, all), _| {
            p.all(all);
            p.tell(at);
            true
        })?;
        if o.update {
            let more = convert(l, job(true), &mut |(at, all), _| {
                p.all(all);
                p.tell(at);
                true
            })?;
            (made.squares, made.bytes, made.lost, made.strays) = (made.squares + more.squares, made.bytes + more.bytes, made.lost + more.lost, made.strays + more.strays);
        }
        p.end();
        said = format!("{} squares, {}, in {:.0} s", made.squares, size(made.bytes), made.seconds);
        if made.lost + made.strays > 0 {
            said += &format!("; {} tiles were damaged", made.lost + made.strays);
        }
        if !o.keep && named {
            let _ = std::fs::remove_file(&file);
        }
    }
    let flat: Vec<_> = l.without_heights().into_iter().filter(|s| region.squares.contains(s)).collect();
    if o.heights && !flat.is_empty() {
        let (all, name) = (flat.len(), r.name.clone());
        let done = heights(l, &flat, 4, &|n| {
            eprint!("\r  {name}: heights, {n} of {all} squares\x1b[K");
            true
        });
        eprint!("\r\x1b[K");
        said += &match done {
            Ok(n) => format!(", heights for {n}"),
            Err(e) => format!("; not all heights: {e}"),
        };
    }
    Ok((said, named))
}

fn show(o: &Options) -> Result<(), String> {
    let s = library(o)?.storage();
    let inside = |id: &str| s.regions.iter().any(|r| r.within.contains(&velo_core::map::share(id)));
    for r in s.regions.iter().filter(|r| !inside(&r.id)) {
        let here = s.here(&r.id, &r.squares).len();
        let parts = if r.parts.1 > 0 { format!("{} of {} regions, ", r.parts.0, r.parts.1) } else { String::new() };
        println!("{:<28} {parts}{here} of {} squares, {}{}", r.name, r.squares.len(), size(s.weight(&r.id, &r.squares).0), if s.complete(&r.id, &r.squares) { "" } else { "  (not complete)" });
    }
    println!("All together: {} of maps, in {}", size(s.maps.iter().map(|m| m.bytes).sum()), o.folder.display());
    println!("To the unit: tools/maps.sh send ADDRESS   or by USB: tools/maps.sh copy FOLDER");
    Ok(())
}

/// The unit's drive, if that is one.
fn drive(folder: &str) -> Result<Drive, String> {
    let p = Path::new(folder);
    if !p.join("VELO").is_dir() {
        return Err(format!("{folder} is not the drive of the unit: there is no folder VELO in it"));
    }
    Ok(Drive(Library::new(p, space)))
}
/// Whether this is the address of a unit, and not the name of a region.
fn is_address(w: &str) -> bool {
    let host = w.trim_start_matches("http://").split(['/', ':']).next().unwrap_or("");
    w.starts_with("http://") || host == "localhost" || host.parse::<std::net::IpAddr>().is_ok()
}
fn send(o: &Options, words: &[String]) -> Result<(), String> {
    let known = o.folder.join("unit.txt");
    let (address, words) = match words.split_first().filter(|w| is_address(w.0)) {
        Some((a, rest)) => (a.clone(), rest),
        None => (std::fs::read_to_string(&known).map_err(|_| "Where is the unit? Its address is on its screen under Maps, Add maps, By Wi-Fi: tools/maps.sh send http://ADDRESS/CODE REGION...")?, words),
    };
    let mut to = Web::new(address.trim())?;
    println!("The unit at {}", to.address());
    to.free().map_err(|e| format!("{e}\nIs its web page on, and is the address still the same? See Maps, Add maps, By Wi-Fi."))?;
    let _ = std::fs::create_dir_all(&o.folder).and_then(|_| std::fs::write(&known, to.address()));
    bring(o, words, &mut to)
}
fn bring(o: &Options, words: &[String], to: &mut dyn Place) -> Result<(), String> {
    let l = library(o)?;
    let list = if words.is_empty() { vec![] } else { regions(&l)? };
    let ids: Vec<String> = words.iter().map(|w| find(&list, w).map(|r| r.id.clone())).collect::<Result<_, _>>()?;
    // What is not here yet.
    let s = l.storage();
    let missing: Vec<String> = ids.iter().filter(|id| !s.regions.iter().any(|r| r.id == **id && s.complete(&r.id, &r.squares))).cloned().collect();
    if !missing.is_empty() {
        get(o, &missing)?;
    }
    let ours = l.list();
    if ours.is_empty() {
        return Err("There are no maps here yet. Say which: tools/maps.sh send REGION...".into());
    }
    maps::coasts(&l);
    let began = Instant::now();
    let mut p: Option<Progress> = None;
    let (mut whole, mut tries) = (0, 0);
    loop {
        let load = Load::new(&l, &ours, &ids, to)?;
        if load.is_empty() {
            break;
        }
        let (bytes, free) = (load.bytes(&l)?, to.free()?);
        if p.is_none() {
            whole = bytes;
            println!("The unit needs {} maps and the heights of {} squares: {}. It has {} free.", load.maps.len(), load.heights.len(), size(bytes), size(free));
        }
        // Files take whole clusters of the drive, and rides need room too.
        let needs = bytes + (load.maps.len() + load.heights.len()) as u64 * (32 << 10) + (60 << 20);
        if needs > free {
            return Err(format!("That does not fit: {} are missing. Name fewer regions, or delete maps on the unit.", size(needs - free)));
        }
        whole = whole.max(bytes);
        let (before, mut now) = (whole - bytes, 0);
        let shown = p.get_or_insert_with(|| Progress::new("sending", whole));
        let r = to.bring(&l, &load, before, &mut |n| {
            now = n - before;
            shown.tell(n);
        });
        match r {
            Ok(()) => break,
            Err(e) => {
                shown.end();
                // As long as something gets through in between, it may break as often as it likes.
                tries = if now > 4 << 20 { 1 } else { tries + 1 };
                if !to.again() || tries > 6 {
                    return Err(format!("{e}\nWhat has arrived stays. The same command goes on from there."));
                }
                eprintln!("  {e}; going on in a moment");
                std::thread::sleep(Duration::from_secs(2 * tries));
            }
        }
    }
    match p {
        None => println!("The unit has all of it already."),
        Some(p) => {
            p.end();
            let s = began.elapsed().as_secs_f64();
            println!("Done: everything is on the unit. {} in {:.0} s, {:.1} MB/s.", size(whole), s, whole as f64 / 1e6 / s.max(0.1));
        }
    }
    Ok(())
}
