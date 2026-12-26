//! Fetches the packages with whole regions and makes the squares of the map from them, with the code of the unit but on all
//! processors of a computer. The simulator uses it too.
use library::whole::{Keeper, Piece, Record, Sorter};
use library::Library;
use std::collections::BTreeMap;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};
use std::sync::mpsc::sync_channel;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use velo_core::map::{share, Class, Map, Tile};
use velo_core::mvt::Converter;
use velo_core::online::USER_AGENT;
use velo_core::regions::{packages, Outline, Region};
use velo_core::storage::square_of;
use velo_core::tops;

pub const NO_ANSWER: &str = "The map server does not answer";
/// Some of the servers behind one name do not have every file; so often another one is asked.
const TRIES: u32 = 8;

/// What a package is.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Head {
    pub size: u64,
    /// Unix time.
    pub date: u32,
    /// The server's mark for this edition of it.
    pub edition: String,
}

/// Asks with curl, which is on every system.
pub fn curl(args: &[&str]) -> Option<Vec<u8>> {
    ask(args, TRIES, "900")
}
/// The names of the peaks and passes in an area. Their server is often busy, and a map without them is a map all the same.
pub fn peaks(o: &Outline) -> Option<Vec<u8>> {
    ask(&["-d", &tops::question(o.bounds()), tops::SERVER], 5, "40")
}
/// Whether the maps of a region know any peak or pass. If not, that server was busy when they were made, or there is none.
pub fn has_peaks(l: &Library, o: &Outline) -> bool {
    let (mine, border) = (share(&o.id), o.border());
    let places = |m: &Map, level: usize, x: u32, y: u32| {
        let t = Tile::decode_places(&m.tile_bytes(level, x, y).unwrap_or_default());
        t.features.iter().any(|f| matches!(f.class, Class::Peak | Class::Pass))
    };
    l.open_all().iter().any(|m| {
        let Some((s, _)) = square_of(&m.name) else { return false };
        let ours = if m.is_share() { m.share() == mine } else { o.squares.contains(&s) && !border.contains(&s) };
        ours && m.levels.iter().enumerate().any(|(i, v)| (v.ty0..v.ty0 + v.rows).any(|y| (v.tx0..v.tx0 + v.cols).any(|x| places(m, i, x, y))))
    })
}
fn ask(args: &[&str], tries: u32, seconds: &str) -> Option<Vec<u8>> {
    (0..tries).find_map(|i| {
        if i > 0 {
            std::thread::sleep(Duration::from_millis(500 * (i * i) as u64));
        }
        let o = Command::new("curl").args(["-sS", "-L", "-f", "-m", seconds, "-A", USER_AGENT]).args(args).stderr(Stdio::null()).output().ok()?;
        o.status.success().then_some(o.stdout)
    })
}
/// `None` inside if the server has no such file.
pub fn get(url: &str) -> Result<Option<Vec<u8>>, String> {
    let r = Command::new("curl").args(["-s", "-m", "30", "-w", "%{http_code}", "-A", USER_AGENT, url]).output().map_err(|e| format!("curl: {e}"))?;
    let (body, code) = r.stdout.split_at(r.stdout.len().saturating_sub(3));
    match code {
        b"200" => Ok(Some(body.to_vec())),
        b"403" | b"404" => Ok(None),
        c => Err(format!("The server for the heights answers {}", String::from_utf8_lossy(c))),
    }
}

/// Asks for the first byte only: the answer has the size of the whole.
pub fn head(url: &str) -> Result<Head, String> {
    let h = curl(&["-r", "0-0", "-o", "/dev/null", "-D", "-", url]).ok_or(NO_ANSWER)?;
    read_head(&String::from_utf8_lossy(&h)).ok_or_else(|| "The map server does not tell how large it is".into())
}
fn read_head(h: &str) -> Option<Head> {
    // After a redirection there are two; the last one counts.
    let field = |name: &str| h.lines().filter_map(|l| l.split_once(':')).rfind(|(k, _)| k.trim().eq_ignore_ascii_case(name)).map(|(_, v)| v.trim().to_string());
    let size = field("content-range")?.rsplit('/').next()?.parse().ok()?;
    let date = field("last-modified").and_then(|d| velo_core::package::date(&d)).unwrap_or(0);
    Some(Head { size, date, edition: field("etag").unwrap_or_default() })
}

/// The packages that make up a country or region.
pub fn parts(library: &Library, id: &str) -> Result<Vec<Region>, String> {
    let list = library.region_list().ok_or("The list of regions is missing")?;
    let v: Vec<Region> = packages(&list, id).into_iter().cloned().collect();
    if v.is_empty() { Err("Only square by square".into()) } else { Ok(v) }
}
/// The outline of a region, from the server if it is not here.
pub fn outline(library: &Library, r: &Region) -> Result<Outline, String> {
    if let Some(o) = library.outline(&r.id) {
        return Ok(o);
    }
    let t = curl(&[&r.outline_url()]).ok_or(NO_ANSWER)?;
    let o = Outline::parse(&r.id, &r.name, &String::from_utf8_lossy(&t)).ok_or("The outline was not understood")?;
    library.save_outline(&o)?;
    Ok(o)
}

/// The coasts of the regions here that have none yet: the server's outlines go straight across the sea. The unit would fetch
/// them too, but only once it has Wi-Fi. Without an answer the maps are as good as before. Returns how many there are now.
pub fn coasts(library: &Arc<Library>) -> usize {
    let bare = || library.storage().regions.into_iter().filter_map(|r| library.outline(&r.id)).filter(|o| o.water.is_none());
    let mut desk = library::desk::Desk::new(Some(library.clone()));
    // Neighbours share most of these tiles.
    let mut here: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    let mut fetch = |url: &str| -> Result<Vec<u8>, String> {
        if let Some(d) = here.get(url) {
            return Ok(d.clone());
        }
        let d = ask(&[url], 2, "20").ok_or(NO_ANSWER)?;
        here.insert(url.into(), d.clone());
        Ok(d)
    };
    bare().take_while(|o| desk.coasts(o.clone(), &mut fetch).is_ok()).count()
}

/// Downloads a file, and goes on where an earlier attempt ended. `each` hears how many bytes are here.
pub fn download(url: &str, head: &Head, to: &Path, each: &mut dyn FnMut(u64)) -> Result<(), String> {
    let e = |e: std::io::Error| e.to_string();
    let len = |p: &Path| p.metadata().map_or(0, |m| m.len());
    let (part, mark) = (to.with_extension("part"), to.with_extension("part.txt"));
    if std::fs::read_to_string(&mark).map_or(true, |m| m != head.edition) {
        // The rest of one edition does not fit to the beginning of another.
        let _ = std::fs::remove_file(&part);
        std::fs::write(&mark, &head.edition).map_err(e)?;
    }
    let mut vain = 0;
    while len(&part) < head.size {
        let before = len(&part);
        let same = format!("If-Range: {}", head.edition);
        let mut c = Command::new("curl");
        c.args(["-sS", "-L", "-f", "-A", USER_AGENT, "--speed-limit", "1000", "--speed-time", "60", "-H", &same, "-C", "-", "-o"]).arg(&part).arg(url);
        let mut child = c.stderr(Stdio::null()).spawn().map_err(|e| format!("curl: {e}"))?;
        while child.try_wait().map_err(e)?.is_none() {
            std::thread::sleep(Duration::from_millis(200));
            each(len(&part));
        }
        vain = if len(&part) > before { 0 } else { vain + 1 };
        if vain >= TRIES {
            return Err(NO_ANSWER.into());
        } else if vain > 0 {
            std::thread::sleep(Duration::from_millis(500 * vain as u64));
        }
    }
    if len(&part) != head.size {
        let _ = std::fs::remove_file(&part);
        return Err("The file is not what the server said: please try again".into());
    }
    std::fs::rename(&part, to).map_err(e)?;
    let _ = std::fs::remove_file(&mark);
    Ok(())
}

/// What `convert` is to do.
pub struct Job<'a> {
    pub region: &'a Outline,
    pub package: &'a Path,
    pub head: Head,
    /// Only what is here already and older.
    pub update: bool,
    /// All that is here already, however new it is.
    pub again: bool,
    /// Looks up where the squares are, instead of reading everything.
    pub index: bool,
    pub threads: usize,
}
/// What came of it.
#[derive(Default, Debug)]
pub struct Made {
    /// New squares, and their bytes.
    pub squares: usize,
    pub bytes: u64,
    /// False if it was stopped before.
    pub all: bool,
    /// Bytes read, tiles, peaks and passes added; tiles that were damaged or in the wrong place: there should be none.
    pub read: u64,
    pub tiles: usize,
    pub tops: usize,
    pub lost: usize,
    pub strays: usize,
    pub seconds: f32,
}

type Converted = (usize, velo_core::online::TileId, u32, usize, Vec<u8>);

/// The squares of a region out of its package. `each` hears the bytes read of all, and the squares done, and says whether to
/// go on.
pub fn convert(library: &Arc<Library>, job: Job, each: &mut dyn FnMut((u64, u64), usize) -> bool) -> Result<Made, String> {
    let (o, text) = (job.region, |e: std::io::Error| e.to_string());
    let mut f = std::fs::File::open(job.package).map_err(|e| format!("{}: {e}", job.package.display()))?;
    let mut record = library.record(&o.id);
    if job.again || !(record.done == 0 && record.page > 1 && record.edition == job.head.edition) {
        record = Record { edition: job.head.edition.clone(), page: 1, done: 0, since: if job.update { job.head.date } else { 0 } };
    }
    let missing = library.wanted(o, job.update || job.again, if job.again { u32::MAX } else { record.since });
    let (mut made, began) = (Made::default(), Instant::now());
    if missing.is_empty() {
        made.all = true;
        return Ok(made);
    }
    let size = f.metadata().map_err(text)?.len();
    let mut sorter = Sorter::new(library.clone(), &o.id, missing.keys().copied(), record.page, size);
    if job.index && missing.len() < o.squares.len() {
        sorter.look_up(&mut |at, n| {
            let mut b = vec![0; n];
            f.seek(SeekFrom::Start(at)).ok()?;
            f.read_exact(&mut b).ok()?;
            Some(b)
        });
    }
    let mut keeper = Keeper::new(library, o, missing, record, job.head.date);
    keeper.roomy = true;
    let threads = job.threads.max(1);
    let (done, tops, lost, failed) = (AtomicUsize::new(0), AtomicUsize::new(0), AtomicUsize::new(0), AtomicBool::new(false));
    let (keeper, tiles, finished) = std::thread::scope(|s| {
        let (raw, work) = sync_channel::<(usize, Piece)>(4 * threads);
        let (to, ready) = sync_channel::<Converted>(16 * threads);
        let work = Arc::new(Mutex::new(work));
        for _ in 0..threads {
            let (work, to, tops, lost) = (work.clone(), to.clone(), &tops, &lost);
            s.spawn(move || {
                let mut c = Converter::default();
                loop {
                    let next = work.lock().unwrap().recv();
                    let Ok((i, p)) = next else { break };
                    let extra = p.tops.within(p.id.z, p.id.x, p.id.y);
                    tops.fetch_add(extra.len(), Relaxed);
                    let r = c.convert_with(&p.data, p.id.z, &extra).unwrap_or_else(|_| {
                        lost.fetch_add(1, Relaxed);
                        vec![]
                    });
                    if to.send((i, p.id, p.page, p.data.len(), r)).is_err() {
                        break;
                    }
                }
            });
        }
        drop((to, work));
        // One writes, in the order of the package.
        let (done, failed) = (&done, &failed);
        let writer = s.spawn(move || {
            let (mut keeper, mut early, mut next, mut r) = (keeper, BTreeMap::new(), 0, Ok(()));
            for c in ready {
                early.insert(c.0, c);
                while let Some((_, id, page, len, tile)) = early.remove(&next) {
                    next += 1;
                    if r.is_ok() {
                        r = keeper.put(id, page, (len, tile));
                        failed.store(r.is_err(), Relaxed);
                        done.store(keeper.done, Relaxed);
                    }
                }
            }
            r.map(|_| keeper)
        });
        let (mut buf, mut tiles) = (vec![0; 256 << 10], 0);
        let mut read = || {
            while let Some((from, to)) = sorter.stretch() {
                f.seek(SeekFrom::Start(from)).map_err(text)?;
                let n = buf.len().min((to - from) as usize);
                let n = f.read(&mut buf[..n]).map_err(text)?;
                if n == 0 {
                    return Err("The package is not complete".into());
                }
                made.read += n as u64;
                let mut gone = false;
                let fed = sorter.feed(&buf[..n], &mut |p| {
                    gone |= raw.send((tiles, p)).is_err();
                    tiles += 1;
                });
                if let Err(e) = fed {
                    if !sorter.go_back() {
                        return Err(e.text().to_string());
                    }
                }
                if gone || failed.load(Relaxed) || !each(sorter.progress(), done.load(Relaxed)) {
                    return Ok(false);
                }
            }
            Ok(true)
        };
        let finished = read();
        drop(raw);
        (writer.join().map_err(|_| "Writing the map failed".to_string()), tiles, finished)
    });
    let (keeper, whole) = (keeper??, finished?);
    if whole && !sorter.is_package() {
        return Err("This is not a map package".into());
    }
    (made.tiles, made.tops, made.lost, made.strays) = (tiles, tops.into_inner(), lost.into_inner(), keeper.strays + sorter.strays);
    (made.squares, made.bytes) = if whole { keeper.finish()? } else { (keeper.done, keeper.bytes) };
    (made.all, made.seconds) = (whole, began.elapsed().as_secs_f32());
    Ok(made)
}

/// The heights for these squares. `each` hears how many are done, and says whether to go on.
pub fn heights(library: &Library, squares: &[(u32, u32)], lines: usize, each: &(dyn Fn(usize) -> bool + Sync)) -> Result<usize, String> {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as u32);
    let done = AtomicUsize::new(0);
    std::thread::scope(|s| {
        let work: Vec<_> = squares
            .chunks(squares.len().div_ceil(lines.max(1)).max(1))
            .map(|part| {
                let done = &done;
                s.spawn(move || {
                    let mut had = 0;
                    library::ground::add(library, part, now, &mut |url| (0..3).find_map(|_| get(url).ok()).map_or_else(|| get(url), Ok), &mut |n| {
                        done.fetch_add(n - had, Relaxed);
                        had = n;
                        each(done.load(Relaxed))
                    })
                })
            })
            .collect();
        work.into_iter().map(|w| w.join().map_err(|_| "The heights failed".to_string())?).sum()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_the_server_says_of_a_file() {
        let h = "HTTP/1.1 302 Found\r\nLocation: x\r\nETag: \"old\"\r\n\r\nHTTP/1.1 206 Partial Content\r\nLast-Modified: Thu, 24 Dec 2026 04:07:36 GMT\r\nETag: \"22623000-6635958f81cd0\"\r\nContent-Range: bytes 0-0/576860160\r\n\r\n";
        assert_eq!(read_head(h), Some(Head { size: 576_860_160, date: 1_798_085_256, edition: "\"22623000-6635958f81cd0\"".into() }));
        assert_eq!(read_head("HTTP/1.1 200 OK\r\nContent-Length: 5\r\n"), None);
    }
}
