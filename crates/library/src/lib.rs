//! The maps, routes and region outlines on the storage chip, in a folder of our own.
//!
//! The chip belongs to the stock firmware as well: its maps, rides and settings are there. So everything
//! that writes, renames or deletes is in this one file and goes through `Library::path`, which only ever
//! gives places inside our folder. The one exception is `delete_stock_map`: the owner may remove the stock
//! firmware's large country maps. Of the rest of the chip only names and sizes of folders are read.
pub mod desk;
#[cfg(test)]
mod cuts;
mod disk;
pub mod ground;
pub mod letters;
pub mod parcel;
pub mod post;
pub mod whole;

use std::collections::{BTreeMap, BTreeSet};
use disk::{self as fs, File};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI32, AtomicU32, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::Instant;
use velo_core::bytes::{crc32_update, put_string, put_var, Reader};
use velo_core::fake::DEMO_MAP;
use velo_core::geo::Pt;
use velo_core::map::{Atlas, Map as MapData, ReadAt};
use velo_core::update::MAX_PART;
use velo_core::online::{Store, StoreError};
use velo_core::online::{square_at, square_bounds};
use velo_core::pack;
use velo_core::regions::{self, Outline, Region};
use velo_core::route::Route as RouteData;
use velo_core::heights::{self, Sheet};
use velo_core::letters::{Check, Face, FontFile, FACES};
use velo_core::memory::NO_ROOM;
use velo_core::storage::{square_name, square_of, Folder, Job, MapFile, RegionFile, RideFile, RouteFile, Storage};
use velo_core::{fit, gpx, log, power};

/// The largest file that is read as a route: it has to fit into the memory.
pub const MAX_GPX: usize = 3 << 20;

/// Our folder, below the root of the chip.
const OURS: &str = "VELO";
/// What we keep, each kind in a folder of its own.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Map,
    Route,
    Region,
    /// Rides that are over, as FIT files.
    Ride,
    /// How high the ground is, a file for each square of the map.
    Height,
    /// Parts of the program that are loaded when they are needed.
    Program,
    /// Fonts with the letters that the program does not have.
    Letters,
}
use Kind::*;
impl Kind {
    const ALL: [Kind; 7] = [Map, Route, Region, Ride, Height, Program, Letters];
    fn folder(self) -> &'static str {
        match self {
            Map => "MAPS",
            Route => "ROUTES",
            Region => "REGIONS",
            Ride => "RIDES",
            Height => "HEIGHTS",
            Program => "PROGRAM",
            Letters => "LETTERS",
        }
    }
    fn ext(self) -> &'static str {
        match self {
            Map => "vpak",
            Route => "vrte",
            Region => "vrgn",
            Ride => "fit",
            Height => "vhgt",
            Program => "vprt",
            Letters => "font",
        }
    }
}
/// The name of the list of all regions, next to the outlines.
const REGION_LIST: &str = "list";
/// The ride that is going on, next to those that are over.
const LOG: (&str, &str) = ("now", "log");
/// A ride that is over and not a file yet. Behind this stands how many seconds the clock was ahead of UTC.
const ENDED: &str = "ended";
/// The download of a region that is going on, so that it goes on after a restart.
const JOB: &str = "job.txt";
/// Where the stock firmware keeps its rides, and which of them have been copied.
const STOCK_RIDES: &str = "FITS/FIT";
const TAKEN: &str = "taken.txt";
/// The totals of rides that other programs have written.
const RIDE_INDEX: &str = "rides.txt";
/// More than a week on the bike, with sensors: 1000 km take 40 to 70 hours. It is never in memory as a whole.
const MAX_LOG: u64 = 32 << 20;
/// The file about the battery: enough for a year of rides.
const MAX_BATTERY: u64 = 512 << 10;
/// A route is refused above this; 8 MB is far more than a week of riding.
const MAX_ROUTE: u64 = 8 << 20;
/// Where the stock firmware keeps its maps, and what they end in.
const STOCK_MAPS: &str = "MAP";
const STOCK_EXT: &str = ".map";
/// The log of what the unit does, the latest part first, and how large a part may become.
const JOURNAL: [&str; 2] = ["log.txt", "log-before.txt"];
const MAX_JOURNAL: u64 = 2 << 20;
/// Files still being written. They are removed at the next start.
const PART: &str = "part";
/// What is being replaced, until the new file has its place. It gets its name back at the next start if there is no new one.
const OLD: &str = "old";
/// Left free for the stock firmware, which records rides here, and for the ride that is going on.
use velo_core::storage::KEEP_FREE;
/// How many files the unit can have open at a time: the maps that stay open, those that each thread reads and writes, and some
/// more. The ride must never be the one too many.
pub const OPEN_AT_ONCE: usize = 18;

/// Total and free bytes of the chip.
pub type Space = fn(&Path) -> Option<(u64, u64)>;

pub struct Library {
    root: PathBuf,
    space: Space,
    files: Arc<Files>,
    catalogue: Mutex<Catalogue>,
    /// All maps, open, and the state of the storage they belong to.
    atlas: Mutex<Option<(u32, Atlas<'static>)>>,
    /// The list of regions as it was made last, and the maps and outlines that it was made of.
    regions_known: Mutex<Option<((u32, u32), Vec<RegionFile>)>>,
    /// Changes whenever an outline or the list of all regions does.
    outlines: AtomicU32,
    /// The folders of the stock firmware: hundreds of files to look at.
    stock_known: Mutex<Vec<Folder>>,
    /// How long the last overview took, and what of it, for the log.
    looked: Mutex<String>,
    /// How many seconds the rider's clock is ahead of UTC: rides are called by the time of day.
    pub zone: AtomicI32,
}

/// What is known of a map file without opening it.
struct Known {
    bytes: u64,
    /// Where the map is in the file, how long it is, and how it begins; nothing for one that does not open.
    map: Option<(u32, u32, Vec<u8>)>,
}
/// All map files. To open one takes 10 to 20 ms, and a country has hundreds; so what they begin with is kept in one small
/// file beside them. Every change goes through the library, which deletes that file before it touches a map: after a power cut in
/// between, all of them are looked at anew. In memory the catalogue follows every change, because to look through a folder of
/// hundreds takes time too.
#[derive(Default)]
struct Catalogue {
    maps: BTreeMap<String, Known>,
    /// The state of the folder that it belongs to; `None` before it has been looked at.
    of: Option<u32>,
    /// The file is gone, because the maps are changing. The next look at them writes it again.
    gone: bool,
}
const CATALOGUE: &str = "maps.idx";
const CATALOGUE_HEAD: &[u8; 5] = b"VIDX\x01";
impl Catalogue {
    fn encode(&self) -> Vec<u8> {
        let mut o = Vec::from(*CATALOGUE_HEAD);
        for (name, k) in &self.maps {
            // One that does not open today may do so after an update of the program.
            let Some((at, len, head)) = &k.map else { continue };
            put_string(&mut o, name);
            [k.bytes as u32, *at, *len, head.len() as u32].iter().for_each(|v| put_var(&mut o, *v));
            o.extend_from_slice(head);
        }
        o.extend_from_slice(&crc32_update(0, &o).to_le_bytes());
        o
    }
    fn decode(b: &[u8]) -> Option<BTreeMap<String, Known>> {
        let (b, crc) = b.split_at_checked(b.len().checked_sub(4)?)?;
        if crc32_update(0, b).to_le_bytes() != crc {
            return None;
        }
        let mut r = Reader::new(b.strip_prefix(CATALOGUE_HEAD)?);
        let mut maps = BTreeMap::new();
        while !r.is_empty() {
            let name = r.string()?.to_string();
            let (bytes, at, len, n) = (r.var()? as u64, r.var()?, r.var()?, r.var()?);
            maps.insert(name, Known { bytes, map: Some((at, len, r.take(n as usize)?.to_vec())) });
        }
        Some(maps)
    }
}

/// The map files that are open. All maps are in use at once, but only a few files may be open at a time, so they
/// are opened as they are needed and the one not used for longest is closed.
#[derive(Default)]
struct Files {
    state: Mutex<FilesState>,
}
#[derive(Default)]
struct FilesState {
    /// Most recently used last.
    open: Vec<(PathBuf, File)>,
    /// How often each file has been replaced or deleted. Whoever has opened an older one gets nothing more.
    changed: BTreeMap<PathBuf, u32>,
    /// All of these together.
    changes: u32,
}
/// A search far around goes through many maps, and to open one takes time.
const OPEN_FILES: usize = 8;
impl FilesState {
    fn version(&self, p: &Path) -> u32 {
        self.changed.get(p).copied().unwrap_or(0)
    }
    fn file(&mut self, p: &Path) -> io::Result<&mut File> {
        if let Some(i) = self.open.iter().position(|o| o.0 == p) {
            let f = self.open.remove(i);
            self.open.push(f);
        } else {
            if self.open.len() >= OPEN_FILES {
                self.open.remove(0);
            }
            self.open.push((p.into(), File::open(p)?));
        }
        Ok(&mut self.open.last_mut().unwrap().1)
    }
}
impl Files {
    /// Changes a file that maps may be reading from: nobody has it open meanwhile, and what was opened before
    /// does not see the new content.
    fn change<T>(&self, p: &Path, f: impl FnOnce() -> io::Result<T>) -> io::Result<T> {
        let mut s = self.state.lock().unwrap();
        s.open.retain(|o| o.0 != p);
        *s.changed.entry(p.into()).or_default() += 1;
        s.changes += 1;
        f()
    }
}

fn text(e: io::Error) -> String {
    e.to_string()
}

/// Whether this can be the name of a file of ours: something FAT can store, and nothing that leads elsewhere.
pub fn good_name(n: &str) -> bool {
    let odd = |c: char| c.is_control() || "/\\:*?\"<>|".contains(c);
    (1..=80).contains(&n.len()) && !n.contains(odd) && !n.starts_with(['.', ' ']) && !n.ends_with(['.', ' '])
}

impl Library {
    /// `root` is where the chip is mounted. Writes nothing yet.
    pub fn new(root: impl Into<PathBuf>, space: Space) -> Self {
        Self { root: root.into(), space, files: Arc::default(), catalogue: Mutex::default(), atlas: Mutex::default(), regions_known: Mutex::default(), stock_known: Mutex::default(), outlines: AtomicU32::new(0), looked: Mutex::default(), zone: AtomicI32::new(0) }
    }

    fn folder(&self, kind: Kind) -> PathBuf {
        self.root.join(OURS).join(kind.folder())
    }
    /// The only way to a file that may be written or deleted.
    fn path(&self, kind: Kind, name: &str, ext: &str) -> Result<PathBuf, String> {
        if !good_name(name) {
            return Err("that name cannot be used".into());
        }
        Ok(self.folder(kind).join(format!("{name}.{ext}")))
    }
    /// Only the names: to tell the size of a file, FAT looks through its folder from the start. With the heights of 578 squares
    /// that took the unit eight seconds.
    fn names(&self, kind: Kind) -> Vec<String> {
        let end = format!(".{}", kind.ext());
        let files = fs::read_dir(self.folder(kind)).into_iter().flatten().flatten();
        let mut v: Vec<String> = files.filter_map(|e| Some(e.file_name().to_str()?.strip_suffix(&end)?.to_string())).collect();
        v.sort_by_cached_key(|n| n.to_lowercase());
        v
    }

    /// Removes what an interrupted download or upload has left, and gives back what it was about to replace.
    pub fn tidy(&self) {
        let ours = self.root.join(OURS);
        for (folder, ext) in Kind::ALL.map(|k| (self.folder(k), k.ext())).into_iter().chain([(ours.join("LOG"), "csv"), (ours, PART)]) {
            for e in fs::read_dir(&folder).into_iter().flatten().flatten() {
                let name = e.file_name().to_string_lossy().into_owned();
                let is = |end: &str| name.strip_suffix(&format!(".{end}")).filter(|n| good_name(n));
                if is(PART).is_some() {
                    let _ = fs::remove_file(folder.join(name));
                } else if let Some(to) = is(OLD).filter(|n| n.ends_with(&format!(".{ext}"))) {
                    let (old, to) = (folder.join(&name), folder.join(to));
                    let _ = if fs::metadata(&to).is_ok() { fs::remove_file(old) } else { fs::rename(old, to) };
                }
            }
        }
    }
    /// How fast the storage is, writing and reading 2 MB in the same pieces as a map from a computer: MB in a second.
    pub fn speed(&self) -> io::Result<(f32, f32)> {
        const PIECES: usize = 64;
        let path = self.draft_path("speed").map_err(io::Error::other)?;
        fs::create_dir_all(self.root.join(OURS))?;
        let mut data = vec![0x5a; parcel::BLOCK];
        let rate = |t: Instant| (PIECES * parcel::BLOCK) as f32 / 1e6 / t.elapsed().as_secs_f32().max(1e-6);
        let mut both = || {
            let t = Instant::now();
            let mut f = File::create(&path)?;
            (0..PIECES).try_for_each(|_| f.write_all(&data))?;
            f.sync_all()?;
            // It cannot be read while it is being written.
            drop(f);
            let write = rate(t);
            let t = Instant::now();
            let mut f = File::open(&path)?;
            (0..PIECES).try_for_each(|_| f.read_exact(&mut data))?;
            Ok((write, rate(t)))
        };
        let r = both();
        let _ = fs::remove_file(&path);
        r
    }
    /// Where a file is until it is complete: not among hundreds of others, which FAT would look through again and again.
    fn draft_path(&self, name: &str) -> Result<PathBuf, String> {
        if !good_name(name) {
            return Err("that name cannot be used".into());
        }
        Ok(self.root.join(OURS).join(format!("{name}.{PART}")))
    }

    /// Each writer owns its staging file, even when two transfers have the same destination name.
    fn stage_file(&self) -> io::Result<(PathBuf, File)> {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let folder = self.root.join(OURS);
        let mut options = File::options();
        options.read(true).write(true).create_new(true);
        loop {
            let id = NEXT.fetch_add(1, Relaxed);
            let part = folder.join(format!("transfer-{id:08x}.{PART}"));
            match options.open(&part) {
                Ok(file) => return Ok((part, file)),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e),
            }
        }
    }

    /// Gives a complete file its place. FAT does not replace a file by renaming; but to ask first whether there is one is
    /// another look through the whole folder. The old one stays until the new one is there: see `tidy`.
    fn place(part: &Path, to: &Path) -> io::Result<()> {
        fs::rename(part, to).or_else(|e| {
            if e.kind() != io::ErrorKind::AlreadyExists {
                return Err(e);
            }
            let old = to.with_file_name(format!("{}.{OLD}", to.file_name().unwrap_or_default().to_string_lossy()));
            let _ = fs::remove_file(&old);
            fs::rename(to, &old)?;
            if let Err(e) = fs::rename(part, to) {
                let _ = fs::rename(&old, to);
                return Err(e);
            }
            let _ = fs::remove_file(&old);
            Ok(())
        })
    }

    /// Makes routes of the GPX and FIT files that somebody has copied into the folder of the routes by USB. One that cannot be
    /// read gets another ending and stays.
    pub fn take_route_files(&self) -> usize {
        let mut n = 0;
        for e in fs::read_dir(self.folder(Route)).into_iter().flatten().flatten() {
            let (p, name) = (e.path(), e.file_name().to_string_lossy().into_owned());
            let Some((stem, end)) = name.rsplit_once('.') else { continue };
            if !["gpx", "fit"].contains(&end.to_lowercase().as_str()) || stem.starts_with('.') {
                continue;
            }
            let made = match e.metadata() {
                Ok(m) if m.len() > MAX_GPX as u64 => Err("it is too large".to_string()),
                _ => fs::read(&p).map_err(|e| e.to_string()).and_then(|b| self.route_of(stem, b)),
            };
            match made {
                Ok(_) => {
                    n += 1;
                    let _ = fs::remove_file(p);
                }
                Err(_) => {
                    let _ = fs::rename(&p, p.with_file_name(format!("{name}.unreadable")));
                }
            }
        }
        n
    }
    /// Keeps a GPX or FIT file as a route, under a name that is still free.
    pub fn route_of(&self, name: &str, file: Vec<u8>) -> Result<String, String> {
        let (pts, ele) = if file.get(8..12) == Some(b".FIT") || file.starts_with(b".ZIP") {
            let r = fit::read(&file, true)?;
            if r.pts.len() < 2 {
                return Err("there is no way in it".into());
            }
            (r.pts, r.ele)
        } else {
            let t = gpx::read(&readable(file))?;
            (t.pts, t.ele)
        };
        // The file's own name is what the rider knows it by; the one inside is often a date.
        let name = self.free_name(Route, name);
        self.save_route(&name, &RouteData::new(name.clone(), pts, ele, vec![]))
    }

    /// Changes whenever a map is added, replaced or deleted.
    pub fn version(&self) -> u32 {
        self.files.state.lock().unwrap().changes
    }

    pub fn has(&self, kind: Kind, name: &str) -> bool {
        self.path(kind, name, kind.ext()).is_ok_and(|p| p.is_file())
    }

    /// The names of all map files, out of the catalogue if that is as new as the folder.
    fn map_names(&self) -> Vec<String> {
        let c = self.catalogue.lock().unwrap();
        if c.of == Some(self.version()) { c.maps.keys().cloned().collect() } else { self.names_there() }
    }
    fn names_there(&self) -> Vec<String> {
        let end = format!(".{}", Map.ext());
        fs::read_dir(self.folder(Map)).into_iter().flatten().flatten().filter_map(|e| Some(e.file_name().to_str()?.strip_suffix(&end)?.to_string())).collect()
    }
    fn catalogue_at(&self) -> PathBuf {
        self.root.join(OURS).join(CATALOGUE)
    }
    fn save_catalogue(&self, c: &mut Catalogue) {
        // Without it, everything is only slower.
        let _ = fs::write(self.catalogue_at(), c.encode());
        c.gone = false;
    }
    /// All map files as they are now.
    fn with_maps<R>(&self, f: impl FnOnce(&BTreeMap<String, Known>) -> R) -> R {
        let mut c = self.catalogue.lock().unwrap();
        let now = self.version();
        if c.of != Some(now) {
            if c.of.is_none() {
                c.maps = fs::read(self.catalogue_at()).ok().and_then(|b| Catalogue::decode(&b)).unwrap_or_default();
            }
            let names = self.names_there();
            let had = c.maps.len();
            let mut old = std::mem::take(&mut c.maps);
            let mut new = false;
            for name in names {
                let k = old.remove(&name).unwrap_or_else(|| {
                    new = true;
                    // Opened once for all of it: to find a file by its name, FAT looks through the whole folder.
                    let Ok((f, bytes)) = self.path(Map, &name, Map.ext()).and_then(|p| FileAt::open(self.files.clone(), p)) else { return Known { bytes: 0, map: None } };
                    let part = Self::parts_of(&f, bytes).ok().and_then(|parts| parts.into_iter().find(|p| p.0 == pack::MAP));
                    let map = part.and_then(|(_, at, len)| Some((at, len, MapData::open_file(Box::new(f), at, len).ok()?.head()?.into_owned())));
                    Known { bytes: bytes as u64, map }
                });
                c.maps.insert(name, k);
            }
            c.of = Some(now);
            c.gone |= new || c.maps.len() != had;
        }
        if c.gone {
            self.save_catalogue(&mut c);
        }
        f(&c.maps)
    }
    /// The only way to change a map file. `now` is what there is to know of it afterwards. Nobody reads the catalogue until the
    /// change is done.
    fn change_map<T>(&self, name: &str, p: &Path, now: Option<Known>, f: impl FnOnce() -> io::Result<T>) -> io::Result<T> {
        let mut c = self.catalogue.lock().unwrap();
        if !c.gone {
            let _ = fs::remove_file(self.catalogue_at());
            c.gone = c.of.is_some();
        }
        let good = c.of == Some(self.version());
        c.maps.remove(name);
        let r = self.files.change(p, f);
        // Where it did not work, the folder is looked at again.
        if good && r.as_ref().err().is_none_or(|e| e.kind() == io::ErrorKind::NotFound) {
            c.maps.extend(now.filter(|_| r.is_ok()).map(|k| (name.to_string(), k)));
            c.of = Some(self.version());
        }
        r
    }

    pub fn list(&self) -> Vec<MapFile> {
        let mut v: Vec<MapFile> = self.with_maps(|maps| {
            let one = |(name, k): (&String, &Known)| {
                // One that does not open is still listed, so that it can be deleted.
                let (km, date, part, share) = self.known(name, k).map_or(((0.0, 0.0), 0, 0, 0), |m| (m.size_km(), m.date, m.unfinished(), m.share()));
                MapFile { square: square_of(name).map(|s| s.0), name: name.clone(), bytes: k.bytes, km, date, part, share }
            };
            maps.iter().map(one).collect()
        });
        v.sort_by_cached_key(|m| m.name.to_lowercase());
        v
    }
    /// Opens a map from what is known of it. The file itself is opened when a tile of it is needed.
    fn known(&self, name: &str, k: &Known) -> Option<MapData<'static>> {
        let (at, len, head) = k.map.as_ref()?;
        let path = self.path(Map, name, Map.ext()).ok()?;
        let version = self.files.state.lock().unwrap().version(&path);
        let f = FileAt { files: self.files.clone(), path, version };
        let mut m = MapData::open_known(Box::new(f), *at, *len, head).ok()?;
        m.name = name.into();
        Some(m)
    }

    /// Reads the table of contents of a map file.
    fn parts(&self, name: &str) -> Result<(FileAt, Vec<([u8; 4], u32, u32)>), String> {
        let path = self.path(Map, name, Map.ext())?;
        let (f, len) = FileAt::open(self.files.clone(), path)?;
        let parts = Self::parts_of(&f, len)?;
        Ok((f, parts))
    }
    fn parts_of(f: &FileAt, len: u32) -> Result<Vec<([u8; 4], u32, u32)>, String> {
        let mut head = vec![0; pack::HEAD.min(len as usize)];
        if !f.read_at(0, &mut head) {
            return Err("the file cannot be read".into());
        }
        let (total, _, parts) = pack::parts(&head).ok_or("this is not a map")?;
        if total > len {
            return Err("the file is not complete".into());
        }
        Ok(parts)
    }

    pub fn open(&self, name: &str) -> Result<MapData<'static>, String> {
        let (f, parts) = self.parts(name)?;
        let &(_, at, len) = parts.iter().find(|p| p.0 == pack::MAP).ok_or("there is no map in it")?;
        let mut m = MapData::open_file(Box::new(f), at, len).map_err(|_| "this map is damaged, or from another version")?;
        m.name = name.into();
        Ok(m)
    }
    /// Every map that can be opened, as one. They are open only once, whoever asks.
    pub fn atlas(&self) -> Atlas<'static> {
        let mut a = self.atlas.lock().unwrap();
        let now = self.version();
        if a.as_ref().is_none_or(|a| a.0 != now) {
            // The old ones go first, if nobody else has them.
            *a = None;
            *a = Some((now, Atlas::new(self.open_all())));
        }
        a.as_ref().map(|a| a.1.clone()).unwrap_or_default()
    }
    pub fn open_all(&self) -> Vec<MapData<'static>> {
        self.with_maps(|maps| {
            // Of the right size at once: with hundreds of maps it is one of the largest pieces of all.
            let mut v = Vec::with_capacity(maps.len());
            v.extend(maps.iter().filter_map(|(n, k)| self.known(n, k)));
            v
        })
    }
    /// The route in a map file, as the PC tool puts it there.
    pub fn route_in(&self, name: &str) -> Option<RouteData> {
        let (f, parts) = self.parts(name).ok()?;
        let &(_, at, len) = parts.iter().find(|p| p.0 == pack::ROUTE && p.2 > 0 && (p.2 as u64) < MAX_ROUTE)?;
        let mut b = vec![0; len as usize];
        f.read_at(at, &mut b).then(|| RouteData::decode(&b)).flatten()
    }

    pub fn delete(&self, kind: Kind, name: &str) -> Result<(), String> {
        let p = self.path(kind, name, kind.ext())?;
        if kind == Map {
            self.change_map(name, &p, None, || fs::remove_file(&p)).map_err(text)?;
            // The heights of a square go with the last of its maps.
            if let Some((s, _)) = square_of(name).filter(|(s, _)| !self.map_names().iter().any(|n| square_of(n).is_some_and(|q| q.0 == *s))) {
                let h = self.path(Height, &height_name(s), Height.ext())?;
                if h.exists() {
                    let _ = self.files.change(&h, || fs::remove_file(&h));
                }
            }
            return Ok(());
        }
        if kind == Region {
            self.outlines.fetch_add(1, Relaxed);
        }
        self.files.change(&p, || fs::remove_file(&p)).map_err(text)
    }

    /// Deletes many maps, and the heights of the squares that have none left. `each` hears how many are gone.
    pub fn delete_maps(&self, names: &[String], each: &mut dyn FnMut(usize)) -> Result<(), String> {
        let paths = names.iter().map(|n| self.path(Map, n, Map.ext())).collect::<Result<Vec<_>, _>>()?;
        let mut result = Ok(());
        for (i, (n, p)) in names.iter().zip(&paths).enumerate() {
            match self.change_map(n, p, None, || fs::remove_file(p)) {
                Err(e) if e.kind() != io::ErrorKind::NotFound => result = Err(text(e)),
                _ => {}
            }
            each(i + 1);
        }
        let left: BTreeSet<(u32, u32)> = self.map_names().iter().filter_map(|n| square_of(n)).map(|s| s.0).collect();
        let gone: BTreeSet<(u32, u32)> = names.iter().filter_map(|n| square_of(n)).map(|s| s.0).filter(|s| !left.contains(s)).collect();
        // Without any map, also those that never had one.
        for s in self.height_squares().iter().filter(|s| gone.contains(s) || left.is_empty()) {
            let p = self.path(Height, &height_name(*s), Height.ext())?;
            let _ = self.files.change(&p, || fs::remove_file(&p));
        }
        result
    }

    /// Writes a small file in one go: beside the old one first, so that a power cut leaves one of the two.
    fn save(&self, kind: Kind, name: &str, data: &[u8]) -> Result<(), String> {
        self.save_with(kind, name, data.len() as u64, |f| f.write_all(data))
    }
    fn save_with(&self, kind: Kind, name: &str, size: u64, fill: impl FnOnce(&mut File) -> io::Result<()>) -> Result<(), String> {
        if size > if kind == Ride { self.ride_room() } else { self.room() } {
            return Err("the storage is full".into());
        }
        if kind == Region {
            self.outlines.fetch_add(1, Relaxed);
        }
        let to = self.path(kind, name, kind.ext())?;
        fs::create_dir_all(self.folder(kind)).map_err(text)?;
        let (part, mut f) = self.stage_file().map_err(text)?;
        let written = fill(&mut f).and_then(|_| f.sync_all());
        drop(f);
        let done = written.and_then(|_| Self::place(&part, &to));
        if done.is_err() {
            let _ = fs::remove_file(&part);
        }
        done.map_err(text)
    }
    fn load(&self, kind: Kind, name: &str, max: u64) -> Result<Vec<u8>, String> {
        let (mut f, len) = self.read(kind, name)?;
        if len > max {
            return Err("the file is too large".into());
        }
        let mut b = Vec::new();
        velo_core::memory::exactly(&mut b, len as usize).map_err(|_| "there is not enough memory for this file")?;
        f.read_to_end(&mut b).map_err(text)?;
        Ok(b)
    }

    pub fn routes(&self) -> Vec<RouteFile> {
        let mut v = Vec::new();
        for name in self.names(Route) {
            let r = self.route(&name).ok();
            let km = r.as_ref().map_or(0.0, |r| r.length() / 1000.0);
            v.push(RouteFile { name, km, climb: r.filter(|r| r.has_heights()).map(|r| r.climbing()) });
        }
        v
    }
    pub fn route(&self, name: &str) -> Result<RouteData, String> {
        let d = self.load(Route, name, MAX_ROUTE)?;
        RouteData::decode(&d).ok_or_else(|| if RouteData::fits(&d) { "this route is damaged" } else { "there is not enough memory for this route" }.into())
    }
    /// Keeps a route under this name and returns the name, which may have to be changed a little.
    pub fn save_route(&self, name: &str, r: &RouteData) -> Result<String, String> {
        let name = clean(name, "Route");
        self.save(Route, &name, &r.try_encode().map_err(|_| NO_ROOM)?).map(|_| name)
    }

    /// Gives a route another name, and returns it: it may have to be changed a little.
    pub fn rename_route(&self, from: &str, to: &str) -> Result<String, String> {
        let to = clean(to, "Route");
        if to == from {
            return Ok(to);
        }
        // The chip does not tell small letters from large ones; writing it differently is a new name all the same.
        let is = |a: &str, b: &str| a.to_lowercase() == b.to_lowercase();
        if from == DEMO_MAP || is(&to, DEMO_MAP) {
            return Err("this name belongs to the demo".into());
        }
        if !is(&to, from) && self.names(Route).iter().any(|n| is(n, &to)) {
            return Err("there is a route of that name already".into());
        }
        let (a, b) = (self.path(Route, from, Route.ext())?, self.path(Route, &to, Route.ext())?);
        // It has its name in it as well.
        let mut r = self.route(from)?;
        r.name = to.clone();
        self.save(Route, from, &r.try_encode().map_err(|_| NO_ROOM)?)?;
        self.files.change(&a, || fs::rename(&a, &b)).map_err(text)?;
        Ok(to)
    }

    /// Adds these pieces to the log of the ride that is going on, and begins it if there is none.
    pub fn append_log(&self, lines: impl IntoIterator<Item = impl AsRef<[u8]>>) -> Result<(), String> {
        let p = self.path(Ride, LOG.0, LOG.1)?;
        let there = match fs::metadata(&p) {
            Ok(m) => m.len(),
            Err(e) if e.kind() == io::ErrorKind::NotFound => 0,
            Err(e) => return Err(text(e)),
        };
        if there > MAX_LOG {
            return Err("this ride is too long to record".into());
        }
        if self.ride_room() == 0 {
            return Err("the storage is full: the ride is not recorded".into());
        }
        fs::create_dir_all(self.folder(Ride)).map_err(text)?;
        let new = there < log::HEAD.len() as u64;
        let mut f = File::options().create(true).write(true).append(!new).truncate(new).open(&p).map_err(text)?;
        if new {
            f.write_all(log::HEAD).map_err(text)?;
        }
        // A line that was cut short, by a full chip for instance, would put all later ones out of step.
        let over = there.saturating_sub(log::HEAD.len() as u64) % log::LINE as u64;
        if over > 0 {
            f.write_all(&vec![0; (log::LINE as u64 - over) as usize]).map_err(text)?;
        }
        lines.into_iter().try_for_each(|l| f.write_all(l.as_ref())).and_then(|_| f.sync_all()).map_err(text)
    }
    fn journal_path(&self, i: usize) -> PathBuf {
        self.root.join(OURS).join("LOG").join(JOURNAL[i])
    }
    /// Adds to the log. When it gets long, the older part of it goes.
    pub fn append_journal(&self, t: &str) -> Result<(), String> {
        let p = self.journal_path(0);
        if self.room() < 1 << 20 {
            return Err("the storage is full".into());
        }
        fs::create_dir_all(self.root.join(OURS).join("LOG")).map_err(text)?;
        if fs::metadata(&p).map_or(0, |m| m.len()) > MAX_JOURNAL {
            let _ = fs::remove_file(self.journal_path(1));
            fs::rename(&p, self.journal_path(1)).map_err(text)?;
        }
        let mut f = File::options().create(true).append(true).open(&p).map_err(text)?;
        f.write_all(t.as_bytes()).and_then(|_| f.sync_all()).map_err(text)
    }
    fn battery_path(&self) -> PathBuf {
        self.root.join(OURS).join("LOG").join("battery.csv")
    }
    /// Adds a line to the file about the battery. When it gets long, the older half of it goes.
    pub fn append_battery(&self, line: &str) -> Result<(), String> {
        let p = self.battery_path();
        if self.room() < 1 << 20 {
            return Err("the storage is full".into());
        }
        fs::create_dir_all(self.root.join(OURS).join("LOG")).map_err(text)?;
        let there = fs::metadata(&p).map_or(0, |m| m.len());
        if there > MAX_BATTERY {
            let late = self.battery(MAX_BATTERY as usize / 2);
            let (part, mut f) = self.stage_file().map_err(text)?;
            let half = power::HEAD.to_string() + &late.iter().map(|p| p.line()).collect::<String>();
            let written = f.write_all(half.as_bytes()).and_then(|_| f.sync_all());
            drop(f);
            written.and_then(|_| Self::place(&part, &p)).map_err(|e| {
                let _ = fs::remove_file(&part);
                text(e)
            })?;
        }
        let mut f = File::options().create(true).append(true).open(&p).map_err(text)?;
        let head = if there == 0 { power::HEAD } else { "" };
        f.write_all([head, line].concat().as_bytes()).and_then(|_| f.sync_all()).map_err(text)
    }
    /// What the last so many bytes of it say.
    pub fn battery(&self, bytes: usize) -> Vec<power::Piece> {
        let read = || {
            let mut f = File::open(self.battery_path())?;
            let from = f.metadata()?.len().saturating_sub(bytes as u64);
            f.seek(SeekFrom::Start(from))?;
            let mut b = Vec::new();
            f.take(bytes as u64).read_to_end(&mut b)?;
            Ok::<_, io::Error>((from, String::from_utf8_lossy(&b).into_owned()))
        };
        // The first line may have lost its beginning, and then says something else.
        read().map_or(vec![], |(from, t)| t.lines().skip((from > 0) as usize).filter_map(power::Piece::read).collect())
    }
    pub fn battery_file(&self) -> Option<File> {
        File::open(self.battery_path()).ok()
    }
    /// The parts of the log that are there, the older one first, with their lengths.
    pub fn journal(&self) -> Vec<(File, u64)> {
        [1, 0].into_iter().filter_map(|i| File::open(self.journal_path(i)).ok()).filter_map(|f| Some((f.metadata().ok()?.len(), f))).map(|(n, f)| (f, n)).collect()
    }
    pub fn delete_journal(&self) {
        (0..2).for_each(|i| drop(fs::remove_file(self.journal_path(i))));
    }
    /// Hands on a log line by line. It can be longer than there is memory.
    fn log_lines(log: &Path, mut each: impl FnMut(&[u8]) -> io::Result<()>) -> io::Result<()> {
        let mut f = File::open(log)?;
        let mut b = vec![0; log::LINE * 256];
        f.read_exact(&mut b[..log::HEAD.len()])?;
        let mut n = 0;
        loop {
            let more = f.read(&mut b[n..])?;
            n += more;
            let whole = n / log::LINE * log::LINE;
            b[..whole].as_chunks::<{ log::LINE }>().0.iter().try_for_each(|l| each(l))?;
            b.copy_within(whole..n, 0);
            n -= whole;
            if more == 0 {
                return Ok(());
            }
        }
    }
    pub fn read_log(&self) -> Option<log::Log> {
        Self::read_ride_log(&self.path(Ride, LOG.0, LOG.1).ok()?).ok()
    }

    fn read_ride_log(log: &Path) -> io::Result<log::Log> {
        let mut o = log::Log::default();
        match Self::log_lines(log, |l| {
            o.take(l);
            Ok(())
        }) {
            // The power went before there was anything in it.
            Err(e) if e.kind() != io::ErrorKind::UnexpectedEof => Err(e),
            _ => Ok(o.finish()),
        }
    }
    /// The ride a restart has interrupted, if there is one.
    pub fn unfinished(&self) -> Option<log::Log> {
        let l = self.read_log().filter(|l| l.begun)?;
        if self.is_saved(&l) {
            let _ = self.end_log(false, 0);
            return None;
        }
        Some(l)
    }
    /// When the power went after a ride was saved but before its log was gone, the log is not a second ride.
    fn is_saved(&self, l: &log::Log) -> bool {
        let t = l.totals.lap;
        l.first.is_some_and(|p| self.rides().iter().any(|r| r.start == p.at && r.moving_ms == t.moving_ms && (r.metres - t.metres).abs() < 1.0))
    }
    /// The ride is over. Returns the name of its file, or nothing if there was hardly a ride. If it cannot be saved now, its
    /// log waits: see `save_ended`.
    pub fn end_log(&self, keep: bool, ahead: i32) -> Result<Option<String>, String> {
        let mut p = self.path(Ride, LOG.0, LOG.1)?;
        if !keep {
            return Self::gone(&p).map(|_| None);
        }
        // First of all it is no longer the ride that is going on. Whatever happens next, the coming one does not get into it.
        let ended = (1..).find_map(|n| {
            let to = self.path(Ride, &format!("{ENDED} {ahead} {n}"), LOG.1).ok()?;
            match fs::rename(&p, &to) {
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => None,
                r => Some(r.map(|_| to)),
            }
        });
        match ended {
            Some(Ok(to)) => p = to,
            Some(Err(e)) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            _ => {}
        }
        self.save_log(&p, ahead)
    }
    fn gone(p: &Path) -> Result<(), String> {
        fs::remove_file(p).or_else(|e| if e.kind() == io::ErrorKind::NotFound { Ok(()) } else { Err(text(e)) })
    }
    /// Makes a file of the ride in a log. The log goes only once the file is safe.
    fn save_log(&self, log: &Path, ahead: i32) -> Result<Option<String>, String> {
        let l = Self::read_ride_log(log).map_err(|e| format!("Could not read the ride log: {e}"))?;
        let mut name = None;
        if let (Some(p), Some(size), Some(mut w)) = (l.first, fit::size(&l), fit::Writer::begin(&l)) {
            let n = self.free_name(Ride, &ride_name(p.at, ahead));
            self.save_with(Ride, &n, size as u64, |f| {
                let mut again = log::Log::default();
                Self::log_lines(log, |x| {
                    if let Some(p) = again.take(x) {
                        w.point(&p);
                    }
                    w.flush(16 << 10).map_or(Ok(()), |b| f.write_all(&b))
                })?;
                f.write_all(&w.end(&l))
            })?;
            name = Some(n);
        }
        Self::gone(log).map(|_| name)
    }
    /// Saves the rides that are over and could not be saved then: the storage was full, or the power went. Returns how many.
    pub fn save_ended(&self) -> usize {
        let ended = |e: fs::DirEntry| {
            let name = e.file_name().into_string().ok()?;
            let ahead = name.strip_suffix(&format!(".{}", LOG.1))?.strip_prefix(ENDED)?.trim().split(' ').next()?.parse().ok()?;
            Some((e.path(), ahead))
        };
        let logs: Vec<(PathBuf, i32)> = fs::read_dir(self.folder(Ride)).into_iter().flatten().flatten().filter_map(ended).collect();
        let save = |(log, ahead): &(PathBuf, i32)| {
            if Self::read_ride_log(log).is_ok_and(|l| self.is_saved(&l)) {
                return Self::gone(log).map(|_| None);
            }
            self.save_log(log, *ahead)
        };
        logs.iter().filter(|l| matches!(save(l), Ok(Some(_)))).count()
    }
    /// The rides, the latest first.
    pub fn rides(&self) -> Vec<RideFile> {
        let (mut known, mut new) = (None::<Vec<RideFile>>, false);
        let mut v: Vec<RideFile> = self
            .names(Ride)
            .into_iter()
            .map(|name| {
                // Ours tell it at their end. The others have to be read from one end to the other, but only once.
                let (bytes, totals) = self.ride_totals(&name).unwrap_or_default();
                let r = totals.or_else(|| {
                    let known = known.get_or_insert_with(|| self.ride_index());
                    known.iter().find(|k| k.name == name && k.bytes == bytes).cloned().map(|k| fit::Ridden { start: k.start, metres: k.metres, moving_ms: k.moving_ms, climbed: k.climbed, ..Default::default() }).or_else(|| {
                        let s = self.story(&name, 0).ok()?.ridden;
                        known.push(RideFile { name: name.clone(), bytes, start: s.start, metres: s.metres, moving_ms: s.moving_ms, climbed: s.climbed });
                        new = true;
                        Some(s)
                    })
                });
                let r = r.unwrap_or_default();
                RideFile { name, bytes, start: r.start, metres: r.metres, moving_ms: r.moving_ms, climbed: r.climbed }
            })
            .collect();
        if let Some(k) = known.filter(|_| new) {
            let lines: String = k.iter().filter(|k| v.iter().any(|r| r.name == k.name)).map(|k| format!("{}|{}|{}|{:.1}|{}|{:.0}\n", k.name, k.bytes, k.start, k.metres, k.moving_ms, k.climbed)).collect();
            // If this fails, they are read once more.
            let _ = fs::write(self.root.join(OURS).join(RIDE_INDEX), lines);
        }
        v.sort_by(|a, b| (b.start, &b.name).cmp(&(a.start, &a.name)));
        v
    }
    /// How long the file is, and what it tells at its end.
    fn ride_totals(&self, name: &str) -> Option<(u64, Option<fit::Ridden>)> {
        let (mut f, len) = self.read(Ride, name).ok()?;
        let mut b = vec![0; fit::TAIL];
        let read = len.checked_sub(b.len() as u64).is_some_and(|at| f.seek(SeekFrom::Start(at)).and_then(|_| f.read_exact(&mut b)).is_ok());
        Some((len, if read { fit::totals(&b) } else { None }))
    }
    /// What is known of the rides that other programs have written.
    fn ride_index(&self) -> Vec<RideFile> {
        let t = fs::read_to_string(self.root.join(OURS).join(RIDE_INDEX)).unwrap_or_default();
        let line = |l: &str| {
            let mut f = l.split('|');
            Some(RideFile { name: f.next()?.into(), bytes: f.next()?.parse().ok()?, start: f.next()?.parse().ok()?, metres: f.next()?.parse().ok()?, moving_ms: f.next()?.parse().ok()?, climbed: f.next()?.parse().ok()? })
        };
        t.lines().filter_map(line).collect()
    }
    /// All about a ride, with at most so many points of its way.
    pub fn story(&self, name: &str, most: usize) -> Result<fit::Story, String> {
        let (mut f, _) = self.read(Ride, name)?;
        let (mut r, mut b) = (fit::Reader::new(most), vec![0; 8 << 10]);
        loop {
            match f.read(&mut b).map_err(text)? {
                0 => return r.end().map_err(String::from),
                n => r.feed(&b[..n])?,
            }
        }
    }
    /// Keeps a ride of any other program, as a plain FIT file whatever it was packed in. It is called by when it began.
    pub fn add_ride(&self, from: &mut dyn Read, len: u64) -> Result<String, String> {
        // Unpacked it is larger, but never as much as this.
        if len.saturating_mul(4) > self.room() {
            return Err("the storage is full".into());
        }
        fs::create_dir_all(self.folder(Ride)).map_err(text)?;
        let (part, mut to) = self.stage_file().map_err(text)?;
        let mut go = || {
            let (mut u, mut r) = (fit::Unpacker::default(), fit::Reader::new(0));
            let (mut b, mut out) = (vec![0; 8 << 10], Vec::new());
            loop {
                let n = from.read(&mut b).map_err(text)?;
                u.feed(&b[..n], &mut out)?;
                if n == 0 || out.len() >= 16 << 10 {
                    r.feed(&out)?;
                    to.write_all(&out).map_err(text)?;
                    out.clear();
                }
                if n == 0 {
                    break;
                }
            }
            let s = r.end()?;
            if s.ridden.start == 0 {
                return Err("there is no ride in it".into());
            }
            to.sync_all().map_err(text)?;
            let ahead = s.ahead.unwrap_or(self.zone.load(Relaxed));
            Ok::<_, String>(s.ridden.start.saturating_add_signed(ahead))
        };
        let read = go();
        drop(to);
        let done = read.and_then(|start| {
            let name = ride_name(start, 0);
            // The same ride once more is no second one.
            let same = |n: &str| self.read(Ride, n).is_ok_and(|f| fs::metadata(&part).is_ok_and(|m| m.len() == f.1));
            if same(&name) {
                fs::remove_file(&part).map_err(text)?;
                return Ok(name);
            }
            let name = self.free_name(Ride, &name);
            fs::rename(&part, self.path(Ride, &name, Ride.ext())?).map_err(text)?;
            Ok(name)
        });
        if done.is_err() {
            let _ = fs::remove_file(&part);
        }
        done
    }
    /// The rides that the stock firmware has recorded and that have not been copied yet.
    pub fn stock_rides(&self) -> Vec<String> {
        let taken = fs::read_to_string(self.root.join(OURS).join(TAKEN)).unwrap_or_default();
        let mut v: Vec<String> = fs::read_dir(self.root.join(STOCK_RIDES))
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| e.file_name().to_str().map(String::from))
            .filter(|n| n.to_lowercase().ends_with(".fit") && !taken.lines().any(|t| t == n))
            .collect();
        v.sort();
        v
    }
    /// Copies them; its own files stay as they are. `each` hears which one of how many. Returns how many are here now
    /// and how many could not be read.
    pub fn take_rides(&self, mut each: impl FnMut(usize, usize)) -> Result<(usize, usize), String> {
        let (all, mut here, mut bad) = (self.stock_rides(), 0, 0);
        for (i, n) in all.iter().enumerate() {
            each(i + 1, all.len());
            let mut f = File::open(self.root.join(STOCK_RIDES).join(n)).map_err(text)?;
            let len = f.metadata().map_err(text)?.len();
            match self.add_ride(&mut f, len) {
                Ok(_) => here += 1,
                Err(e) if e == "the storage is full" => return Err(e),
                Err(_) => bad += 1,
            }
            // A ride that is deleted here later does not come back.
            fs::OpenOptions::new().create(true).append(true).open(self.root.join(OURS).join(TAKEN)).and_then(|mut f| writeln!(f, "{n}")).map_err(text)?;
        }
        Ok((here, bad))
    }
    /// A ride as a route, to be ridden again. It gets the name of the ride.
    pub fn ride_as_route(&self, name: &str) -> Result<String, String> {
        let r = self.story(name, 20_000)?.ridden;
        if r.pts.len() < 2 {
            return Err("there is no way in it".into());
        }
        self.save_route(name, &RouteData::new(name.into(), r.pts, r.ele, vec![]))
    }

    /// The list of all countries and regions, if it has been fetched before.
    pub fn region_list(&self) -> Option<Vec<Region>> {
        regions::decode_index(&self.load(Region, REGION_LIST, 1 << 20).ok()?)
    }
    pub fn save_region_list(&self, v: &[Region]) -> Result<(), String> {
        self.save(Region, REGION_LIST, &regions::encode_index(v))
    }
    pub fn outline(&self, id: &str) -> Option<Outline> {
        let mut o = self.whole_outline(id)?;
        let squares = |id: &str| Some(Outline::decode_head(&self.load(Region, &region_file(id), 1 << 20).ok()?)?.0.squares);
        leave_out_the_sea(id, &mut o.squares, &self.region_list().unwrap_or_default(), squares);
        Some(o)
    }
    /// With the squares that are nothing but sea.
    pub fn whole_outline(&self, id: &str) -> Option<Outline> {
        Outline::decode(&self.load(Region, &region_file(id), 1 << 20).ok()?).filter(|o| o.id == id)
    }
    pub fn save_outline(&self, o: &Outline) -> Result<(), String> {
        self.save(Region, &region_file(&o.id), &o.encode())
    }
    /// Takes a region off the list. Its maps stay.
    pub fn forget_region(&self, id: &str) -> Result<(), String> {
        self.delete(Region, &region_file(id))
    }
    /// Deletes the maps of these regions and of all that lie in them, except those that another one on the list needs as well,
    /// and takes them off the list. `each` hears how many are gone, and of how many. Returns how many there were.
    pub fn delete_regions(&self, ids: &[String], each: &mut dyn FnMut(usize, usize)) -> Result<usize, String> {
        let maps = self.list();
        let s = Storage { regions: self.regions(&maps), maps, ..Storage::default() };
        let names: Vec<String> = s.only_of(ids).iter().map(|m| m.name.clone()).collect();
        self.delete_maps(&names, &mut |n| each(n, names.len()))?;
        // Last: if it is interrupted, they are still there to be deleted.
        for r in s.with_inner(ids) {
            self.save_record(&r.id, &whole::Record::default())?;
            self.forget_region(&r.id)?;
        }
        Ok(names.len())
    }

    /// The squares whose heights are here.
    pub fn height_squares(&self) -> Vec<(u32, u32)> {
        self.names(Height).iter().filter_map(|n| square_of(&format!(" {n}"))).map(|s| s.0).collect()
    }
    /// The file with the heights of a square.
    pub fn height_file(&self, s: (u32, u32)) -> Option<PathBuf> {
        self.path(Height, &height_name(s), Height.ext()).ok().filter(|p| p.exists())
    }
    fn sheet(&self, name: &str) -> Option<Sheet<'static>> {
        let path = self.path(Height, name, Height.ext()).ok()?;
        let version = self.files.state.lock().unwrap().version(&path);
        Some(Sheet::new(square_of(&format!(" {name}"))?.0, Box::new(FileAt { files: self.files.clone(), path, version })))
    }
    /// All of them, to be read as they are needed.
    pub fn heights(&self) -> Vec<Sheet<'static>> {
        self.names(Height).into_iter().filter_map(|n| self.sheet(&n)).collect()
    }
    /// Those that a line goes through, without a look at the others.
    pub fn heights_along(&self, pts: &[Pt]) -> Vec<Sheet<'static>> {
        let mut squares: Vec<(u32, u32)> = Vec::new();
        for p in pts {
            // A height is worked out from the samples around it.
            for (x, y) in [(-1, -1), (1, -1), (-1, 1), (1, 1)] {
                let s = square_at(Pt::new((p.x + x * heights::AROUND).max(0), (p.y + y * heights::AROUND).max(0)));
                if squares.last() != Some(&s) && !squares.contains(&s) {
                    squares.push(s);
                }
            }
        }
        squares.into_iter().filter_map(|s| self.sheet(&height_name(s))).collect()
    }
    /// Keeps the heights of a square, made of the four tiles as they came: `None` for one that the server does not have.
    pub fn save_heights(&self, square: (u32, u32), date: u32, tiles: &[Option<Vec<i16>>; 4]) -> Result<(), String> {
        let data = heights::pack(square, date, tiles);
        if data.len() as u64 > self.room() {
            return Err("the storage is full".into());
        }
        let to = self.path(Height, &height_name(square), Height.ext())?;
        fs::create_dir_all(self.folder(Height)).map_err(text)?;
        let (part, mut f) = self.stage_file().map_err(text)?;
        let written = f.write_all(&data).and_then(|_| f.sync_all());
        drop(f);
        let done = written.and_then(|_| self.files.change(&to, || Self::place(&part, &to)));
        if done.is_err() {
            let _ = fs::remove_file(&part);
        }
        done.map_err(text)
    }
    /// Takes the file with the heights of a square, made on a computer.
    pub fn take_heights(&self, from: &mut dyn Read, len: u64) -> Result<(), String> {
        if !(heights::LEAST as u64..=2 << 20).contains(&len) {
            return Err("this is not a file with heights".into());
        }
        if len > self.room() {
            return Err("the storage is full".into());
        }
        fs::create_dir_all(self.folder(Height)).map_err(text)?;
        let (part, mut f) = self.stage_file().map_err(text)?;
        let mut fill = || {
            if io::copy(&mut from.take(len), &mut f).map_err(text)? != len {
                return Err("it did not arrive completely".into());
            }
            f.sync_all().and_then(|_| f.seek(SeekFrom::Start(0))).map_err(text)?;
            let mut head = vec![0; heights::LEAST];
            f.read_exact(&mut head).map_err(text)?;
            heights::square_of(&head, len as u32).ok_or("this is not a file with heights".to_string())
        };
        let read = fill();
        drop(f);
        let done = read.and_then(|s| {
            let to = self.path(Height, &height_name(s), Height.ext())?;
            self.files
                .change(&to, || Self::place(&part, &to))
                .map_err(text)
        });
        if done.is_err() {
            let _ = fs::remove_file(&part);
        }
        done
    }
    /// Puts a region on the list whose squares were made on a computer: `done` is the date of its package.
    pub fn take_region(&self, outline: &[u8], done: u32, edition: &str) -> Result<String, String> {
        let mut o = Outline::decode(outline).ok_or("this is not the outline of a region")?;
        if o.water.is_none() {
            // The computer may not know the coasts. Those that are here were fetched for the same outline.
            o.water = self.whole_outline(&o.id).filter(|here| here.rings == o.rings).and_then(|here| here.water);
        }
        self.save_outline(&o)?;
        if done > 0 {
            self.save_record(&o.id, &whole::Record { edition: edition.into(), page: 1, done, since: 0 })?;
        }
        Ok(o.name)
    }
    /// The squares that have a map but no heights.
    pub fn without_heights(&self) -> Vec<(u32, u32)> {
        let have = self.height_squares();
        let mut v: Vec<(u32, u32)> = self.map_names().iter().filter_map(|n| square_of(n)).map(|s| s.0).filter(|s| !have.contains(s)).collect();
        v.sort();
        v.dedup();
        v
    }

    /// The download of a region that was going on, if it was neither finished nor stopped.
    pub fn job(&self) -> Option<Job> {
        let t = fs::read_to_string(self.root.join(OURS).join(JOB)).ok()?;
        let mut l = t.lines();
        let j = Job { update: l.next()? == "newer", tries: l.next()?.parse().ok()?, id: l.next()?.into() };
        // The region has to be on the list still.
        (!j.id.is_empty()).then_some(j)
    }
    pub fn save_job(&self, j: Option<&Job>) {
        let p = self.root.join(OURS).join(JOB);
        // If this fails, the download only does not go on by itself.
        let _ = match j {
            Some(j) => fs::create_dir_all(self.root.join(OURS)).and_then(|_| fs::write(p, format!("{}\n{}\n{}\n", if j.update { "newer" } else { "rest" }, j.tries, j.id))),
            None => fs::remove_file(p),
        };
    }
    fn regions(&self, maps: &[MapFile]) -> Vec<RegionFile> {
        // Three countries are 36 files to read and to compare with the maps; they rarely change.
        let of = (self.version(), self.outlines.load(Relaxed));
        if let Some((_, v)) = self.regions_known.lock().unwrap().as_ref().filter(|k| k.0 == of) {
            return v.clone();
        }
        let v = self.read_regions(maps);
        *self.regions_known.lock().unwrap() = Some((of, v.clone()));
        v
    }
    fn read_regions(&self, maps: &[MapFile]) -> Vec<RegionFile> {
        let mut v: Vec<RegionFile> = self
            .names(Region)
            .iter()
            .filter(|n| *n != REGION_LIST)
            .filter_map(|n| Some(Outline::decode_head(&self.load(Region, n, 1 << 20).ok()?)?.0))
            .map(|o| RegionFile { id: o.id, name: o.name, squares: o.squares, ..RegionFile::default() })
            .collect();
        v.sort_by(|a, b| a.name.cmp(&b.name));
        // Which of them lie in which, and how much of a country is here that comes region by region.
        if let Some(list) = self.region_list().filter(|_| !v.is_empty()) {
            for i in 0..v.len() {
                let mut squares = std::mem::take(&mut v[i].squares);
                leave_out_the_sea(&v[i].id, &mut squares, &list, |id| v.iter().find(|r| r.id == id).map(|r| r.squares.clone()));
                v[i].squares = squares;
            }
            let mut s = Storage { maps: maps.to_vec(), regions: v, ..Storage::default() };
            for i in 0..s.regions.len() {
                let id = &s.regions[i].id;
                let within: Vec<u32> = regions::inside(&list, id).iter().map(|r| velo_core::map::share(&r.id)).collect();
                let parts = regions::packages(&list, id);
                let parts = if parts.iter().any(|p| p.id == *id) { vec![] } else { parts };
                let here = parts.iter().filter(|p| s.regions.iter().any(|r| r.id == p.id && s.here(&r.id, &r.squares).len() == r.squares.len())).count();
                (s.regions[i].parts, s.regions[i].within) = ((here as u32, parts.len() as u32), within);
            }
            v = s.regions;
        }
        v
    }

    fn stock_maps(&self) -> Vec<(String, u64)> {
        let mut out: Vec<(String, u64)> = fs::read_dir(self.root.join(STOCK_MAPS))
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| Some((e.file_name().into_string().ok()?, e.metadata().ok().filter(|m| m.is_file())?.len())))
            .filter(|(n, _)| n.to_lowercase().ends_with(STOCK_EXT))
            .collect();
        out.sort();
        out
    }

    /// Deletes one of the stock firmware's maps: a `.map` file directly in its map folder, and nothing else.
    pub fn delete_stock_map(&self, name: &str) -> Result<(), String> {
        // Only what the list shows can be deleted, so no path and no other kind of file gets through.
        if !good_name(name) || !self.stock_maps().iter().any(|m| m.0 == name) {
            return Err("there is no such map".into());
        }
        self.stock_known.lock().unwrap().clear();
        fs::remove_file(self.root.join(STOCK_MAPS).join(name)).map_err(text)
    }

    /// The file itself, for copying it to a computer.
    pub fn read(&self, kind: Kind, name: &str) -> Result<(File, u64), String> {
        let f = File::open(self.path(kind, name, kind.ext())?).map_err(text)?;
        let len = f.metadata().map_err(text)?.len();
        Ok((f, len))
    }

    /// How large a new file may become.
    pub fn room(&self) -> u64 {
        (self.space)(&self.root).map_or(0, |(_, free)| free.saturating_sub(KEEP_FREE)).min(u32::MAX as u64)
    }
    /// The same for the ride that is going on. It is small and cannot be had again, so it may use what the rest leaves free.
    /// If nobody knows how much that is, it is worth a try.
    fn ride_room(&self) -> u64 {
        (self.space)(&self.root).map_or(u64::MAX, |(_, free)| free.saturating_sub(1 << 20))
    }

    /// The Wi-Fi key lives on a different chip from the settings. It is not a downloadable program part.
    pub fn wifi_key(&self, fresh: &[u8; 32]) -> io::Result<[u8; 32]> {
        let path = self.path(Program, "wifi", "key").map_err(io::Error::other)?;
        let read = || -> io::Result<[u8; 32]> {
            let mut f = File::open(&path)?;
            let mut key = [0; 32];
            f.read_exact(&mut key)?;
            if f.read(&mut [0])? != 0 || key == [0; 32] {
                return Err(io::ErrorKind::InvalidData.into());
            }
            Ok(key)
        };
        match read() {
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            other => return other,
        }
        fs::create_dir_all(self.folder(Program))?;
        let tmp = self.draft_path("wifi-key").map_err(io::Error::other)?;
        let mut f = File::create(&tmp)?;
        f.write_all(fresh)?;
        f.sync_all()?;
        drop(f);
        fs::rename(tmp, &path)?;
        let saved = read()?;
        if saved != *fresh {
            return Err(io::ErrorKind::InvalidData.into());
        }
        Ok(saved)
    }

    /// A part of the program as it was stored; whether it is ours is for others to check.
    pub fn program_part(&self, name: &str) -> Option<Vec<u8>> {
        let (f, len) = self.read(Program, name).ok()?;
        let mut d = Vec::new();
        velo_core::memory::exactly(&mut d, (len as usize).min(MAX_PART)).ok()?;
        f.take(MAX_PART as u64).read_to_end(&mut d).ok()?;
        Some(d)
    }
    pub fn save_program_part(&self, name: &str, d: &[u8]) -> Result<(), String> {
        self.save(Program, name, d)
    }
    /// An update of the program while it arrives: a new, empty file. It is gone at the next start; `None` if there is no
    /// room for it.
    pub fn new_update(&self, len: u64) -> Option<File> {
        let p = self.path(Program, "update", PART).ok()?;
        // What an update before this one has left does not count.
        let _ = fs::remove_file(&p);
        if len > self.room() {
            return None;
        }
        fs::create_dir_all(self.folder(Program)).ok()?;
        File::create(p).ok()
    }
    /// The same for reading. FAT knows how long a file is when it is opened, so this comes after the writing.
    pub fn open_update(&self) -> io::Result<File> {
        File::open(self.path(Program, "update", PART).map_err(io::Error::other)?)
    }

    /// Whether this file with letters is here, all of it. It was checked when it came.
    pub fn has_letters(&self, f: &Face) -> bool {
        self.path(Letters, f.file, Letters.ext()).and_then(|p| fs::metadata(p).map_err(text)).is_ok_and(|m| m.len() == f.bytes as u64)
    }
    pub fn letter_file(&self, f: &Face) -> Option<FontFile> {
        let (file, len) = FileAt::open(self.files.clone(), self.path(Letters, f.file, Letters.ext()).ok()?).ok()?;
        if len == f.bytes { FontFile::open(Box::new(file), len) } else { None }
    }
    /// The same file while it arrives.
    pub fn new_letters<'l>(&'l self, face: &'l Face) -> Result<NewLetters<'l>, String> {
        if face.bytes as u64 > self.room() {
            return Err("the storage is full".into());
        }
        self.path(Letters, face.file, Letters.ext())?;
        fs::create_dir_all(self.folder(Letters)).map_err(text)?;
        let (path, file) = self.stage_file().map_err(text)?;
        Ok(NewLetters { library: self, face, file: Some(file), path, check: Check::default() })
    }
    pub fn delete_letters(&self, faces: &[Face]) -> Result<(), String> {
        faces.iter().filter(|f| self.has_letters(f)).try_for_each(|f| self.delete(Letters, f.file))
    }

    /// Starts a new map file. It appears in the list only once it is complete and checked.
    pub fn create(&self, name: &str) -> Result<Draft<'_>, String> {
        if !good_name(name) {
            return Err("that name cannot be used".into());
        }
        fs::create_dir_all(self.folder(Map)).map_err(text)?;
        let (path, file) = self.stage_file().map_err(text)?;
        Ok(Draft { library: self, file: Some(file), path, room: self.room(), written: 0, sum: 0, or: "Map", checked: false })
    }

    /// Which piece of its square a download is: 0 for a whole one, else the number after those that are there.
    pub fn next_piece(&self, plan: &velo_core::online::Plan) -> u8 {
        let there = |s| self.map_names().iter().filter_map(|n| square_of(n)).filter(|q| q.0 == s).map(|q| q.1).max();
        plan.square.filter(|_| plan.skipped > 0).and_then(there).map_or(0, |p| p + 1)
    }
    /// `base`, or with a number behind it if there is one already.
    pub fn free_name(&self, kind: Kind, base: &str) -> String {
        let clean = clean(base, "Map");
        (1..).map(|i| if i == 1 { clean.clone() } else { format!("{clean} ({i})") }).find(|n| !self.has(kind, n)).unwrap_or(clean)
    }

    /// Everything the storage page shows. Of the stock firmware's folders only the names and sizes.
    pub fn storage(&self) -> Storage {
        let begin = Instant::now();
        let mut looked = String::new();
        let mut done = |what: &str| {
            looked += &format!("{}{what} {}", if looked.is_empty() { "" } else { ", " }, begin.elapsed().as_millis());
        };
        let (total, free) = (self.space)(&self.root).unwrap_or((0, 0));
        done("space");
        // They are the stock firmware's, which does not run meanwhile; after a visit to a computer this starts anew too.
        let mut stock = self.stock_known.lock().unwrap().clone();
        let folders = if stock.is_empty() { fs::read_dir(&self.root).ok() } else { None };
        for e in folders.into_iter().flatten().flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if name.eq_ignore_ascii_case(OURS) || !e.file_type().is_ok_and(|t| t.is_dir()) {
                continue;
            }
            let (mut bytes, mut files) = (0, 0);
            add_up(&e.path(), 0, &mut bytes, &mut files);
            if files > 0 {
                stock.push(Folder { name, bytes, files });
            }
        }
        stock.sort_by_key(|f| std::cmp::Reverse(f.bytes));
        self.stock_known.lock().unwrap().clone_from(&stock);
        done("stock files");
        let maps = self.list();
        done("maps");
        let regions = self.regions(&maps);
        done("regions");
        let (routes, rides) = (self.routes(), self.rides());
        done("rides");
        let mut s = Storage { total, free, regions, maps, routes, rides, stock, stock_maps: self.stock_maps(), version: self.version(), heights: self.height_squares(), job: self.job(), stock_rides: self.stock_rides().len(), letters: FACES.each_ref().map(|f| self.has_letters(f)), ..Storage::default() };
        done("lists");
        s.sum_up();
        done("all");
        *self.looked.lock().unwrap() = looked;
        s
    }
    pub fn looked(&self) -> String {
        self.looked.lock().unwrap().clone()
    }
}

/// "9-264-181": the end of the name of its maps.
fn height_name(s: (u32, u32)) -> String {
    square_name("", s, 0).trim_start().into()
}

/// The outline of a country goes straight across the sea, where nobody has a map. Those of its regions are without such squares
/// once they have been downloaded: a country that comes region by region has the squares that they have.
fn leave_out_the_sea(id: &str, squares: &mut Vec<(u32, u32)>, list: &[Region], of: impl Fn(&str) -> Option<Vec<(u32, u32)>>) {
    let parts = regions::packages(list, id);
    if parts.iter().any(|p| p.id == id) {
        return;
    }
    let Some(theirs) = parts.iter().map(|p| of(&p.id)).collect::<Option<Vec<_>>>() else { return };
    let theirs: BTreeSet<(u32, u32)> = theirs.into_iter().flatten().collect();
    if squares.iter().any(|s| theirs.contains(s)) {
        squares.retain(|s| theirs.contains(s));
    }
}

/// The text of a file, whatever it is written in: what is not UTF-8 is a name with an accent, and becomes a question mark.
/// In its place, as a second one of this size may not fit.
fn readable(mut b: Vec<u8>) -> String {
    let mut at = 0;
    while let Err(e) = std::str::from_utf8(&b[at..]) {
        at += e.valid_up_to();
        let n = e.error_len().unwrap_or(b.len() - at);
        b[at..at + n].fill(b'?');
    }
    String::from_utf8(b).unwrap_or_default()
}
/// Turns any text into a name that can be used.
fn clean(base: &str, or: &str) -> String {
    // Some places have two names: "Madalena/La Maddalena".
    let clean: String = base.chars().map(|c| if c == '/' { '-' } else { c }).filter(|c| !c.is_control() && !"\\:*?\"<>|".contains(*c)).collect();
    let mut clean = clean.trim_start_matches(['.', ' ', '-']).trim_end_matches(['.', ' ']).to_string();
    while clean.len() > 70 {
        clean.pop();
    }
    let clean = clean.trim_end_matches(['.', ' ']);
    if clean.is_empty() { or.into() } else { clean.into() }
}
/// "2026-07-14 09.31", in the rider's own time. A name that sorts by itself, without a colon, which FAT refuses.
fn ride_name(start: u32, ahead: i32) -> String {
    let t = (start as i64 + ahead as i64).max(0) as u32;
    let (d, m, y) = velo_core::online::calendar(t);
    format!("{y}-{m:02}-{d:02} {:02}.{:02}", t / 3600 % 24, t / 60 % 60)
}
/// Some regions have names like "us/california".
fn region_file(id: &str) -> String {
    format!("r-{}", id.replace('/', "+"))
}

fn add_up(p: &Path, depth: u32, bytes: &mut u64, files: &mut u32) {
    for e in fs::read_dir(p).into_iter().flatten().flatten() {
        match e.metadata() {
            Ok(m) if m.is_dir() && depth < 6 => add_up(&e.path(), depth + 1, bytes, files),
            Ok(m) if m.is_file() => {
                *bytes += m.len();
                *files += 1;
            }
            _ => {}
        }
    }
}

/// A file with letters while it arrives. It gets its place only if it is the right one, and else leaves nothing.
pub struct NewLetters<'l> {
    library: &'l Library,
    face: &'l Face,
    file: Option<File>,
    path: PathBuf,
    check: Check,
}
impl NewLetters<'_> {
    pub fn bytes(&self) -> u32 {
        self.check.bytes
    }
    pub fn put(&mut self, d: &[u8]) -> Result<(), String> {
        if d.len() as u64 + self.check.bytes as u64 > self.face.bytes as u64 {
            return Err("The file is larger than it should be".into());
        }
        self.file.as_mut().ok_or("already finished")?.write_all(d).map_err(text)?;
        self.check.add(d);
        Ok(())
    }
    pub fn begin_anew(&mut self) -> Result<(), String> {
        drop(self.file.take().ok_or("already finished")?);
        self.file = Some(File::create(&self.path).map_err(text)?);
        self.check = Check::default();
        Ok(())
    }
    pub fn finish(mut self) -> Result<(), String> {
        let f = self.file.take().ok_or("already finished")?;
        f.sync_all().map_err(text)?;
        drop(f);
        let check = std::mem::take(&mut self.check);
        if check.bytes != self.face.bytes || check.sum() != self.face.sha512 {
            return Err("The file is not the right one".into());
        }
        let to = self.library.path(Letters, self.face.file, Letters.ext())?;
        self.library.files.change(&to, || Library::place(&self.path, &to)).map_err(text)
    }
}
impl Drop for NewLetters<'_> {
    fn drop(&mut self) {
        self.file = None;
        let _ = fs::remove_file(&self.path);
    }
}

struct FileAt {
    files: Arc<Files>,
    path: PathBuf,
    version: u32,
}
impl FileAt {
    /// The file, and how long it is.
    fn open(files: Arc<Files>, path: PathBuf) -> Result<(Self, u32), String> {
        let (version, len) = {
            let mut s = files.state.lock().unwrap();
            let len = s.file(&path).and_then(|f| f.metadata()).map_err(text)?.len();
            (s.version(&path), len.try_into().map_err(|_| "the file is too large")?)
        };
        Ok((Self { files, path, version }, len))
    }
}
impl ReadAt for FileAt {
    fn read_at(&self, at: u32, buf: &mut [u8]) -> bool {
        let mut s = self.files.state.lock().unwrap();
        if s.version(&self.path) != self.version {
            return false;
        }
        let Ok(f) = s.file(&self.path) else { return false };
        let ok = f.seek(SeekFrom::Start(at as u64)).and_then(|_| f.read_exact(buf)).is_ok();
        if !ok {
            // Opened afresh the next time.
            s.open.pop();
        }
        ok
    }
}

/// The draft of a map, opened to look at it once.
struct DraftAt(Mutex<File>);
impl ReadAt for DraftAt {
    fn read_at(&self, at: u32, buf: &mut [u8]) -> bool {
        let mut f = self.0.lock().unwrap();
        f.seek(SeekFrom::Start(at as u64)).and_then(|_| f.read_exact(buf)).is_ok()
    }
}

/// A map being written. Dropped without `finish`, it leaves nothing behind.
pub struct Draft<'l> {
    /// What a square is called if there is no place in it.
    pub or: &'l str,
    library: &'l Library,
    file: Option<File>,
    path: PathBuf,
    room: u64,
    /// What came from front to back, and its checksum.
    written: u64,
    sum: u32,
    /// What is on the chip has just been compared with its checksum.
    pub checked: bool,
}

impl Draft<'_> {
    /// Checks the whole file, as it now is on the chip, and gives it its place. Returns the name it got.
    pub fn finish(self, name: Option<&str>) -> Result<String, String> {
        let piece = name.and_then(square_of).map_or(0, |s| s.1);
        self.finish_piece(name, piece)
    }
    /// The same for a further piece of a square; 0 is the first and replaces all there is of it.
    pub fn finish_piece(mut self, name: Option<&str>, piece: u8) -> Result<String, String> {
        let mut f = self.file.take().ok_or("already finished")?;
        f.sync_all().map_err(text)?;
        f.seek(SeekFrom::Start(0)).map_err(text)?;
        let mut head = Vec::new();
        (&mut f).take(pack::HEAD as u64).read_to_end(&mut head).map_err(text)?;
        let (total, crc, _) = pack::parts(&head).ok_or("this is not a map file (.vpak)")?;
        f.seek(SeekFrom::Start(16)).map_err(text)?;
        let bytes = f.metadata().map_err(text)?.len();
        if bytes < total as u64 {
            return Err("the file is not complete".into());
        }
        // Of what came from front to back, the checksum is known already.
        if !self.checked && (self.written, self.sum) != (total as u64, crc) {
            let (mut left, mut sum, mut buf) = (total as u64 - 16, 0, vec![0; 16 * 1024]);
            while left > 0 {
                let n = buf.len().min(left as usize);
                f.read_exact(&mut buf[..n]).map_err(|_| "the file is not complete")?;
                sum = crc32_update(sum, &buf[..n]);
                left -= n as u64;
            }
            if sum != crc {
                return Err("the file is damaged".into());
            }
        }
        let has_route = pack::parts(&head).is_some_and(|p| p.2.iter().any(|p| p.0 == pack::ROUTE && p.2 > 0));
        let mut known = Known { bytes, map: None };
        let map = {
            let (_, base, len) = pack::parts(&head).and_then(|p| p.2.into_iter().find(|p| p.0 == pack::MAP)).ok_or("there is no map in it")?;
            let m = MapData::open_file(Box::new(DraftAt(Mutex::new(f))), base, len).map_err(|_| "this map format is unsupported")?;
            known.map = m.head().map(|h| (base, len, h.into_owned()));
            m
        };
        let square = Some(square_at(map.middle())).filter(|s| square_bounds(*s) == map.bounds);
        // A region's share of a square is a piece of its own, whatever number it had where it comes from.
        let piece = square.filter(|_| map.is_share()).map_or(piece, |s| self.library.share_piece(s, map.share()));
        // Without a wish, it is called after the place in its middle.
        let place = || map.place().unwrap_or("Map".into());
        // What is added to a square goes by the name the square has.
        let has = || self.library.map_names().into_iter().find(|n| piece > 0 && square_of(n).is_some_and(|q| Some(q.0) == square)).and_then(|n| Some(n.rsplit_once(' ')?.0.to_string()));
        let name = match (name, square) {
            (_, Some(s)) => square_name(&clean(&has().or_else(|| map.place()).unwrap_or(self.or.into()), "Map"), s, piece),
            (Some(n), _) if good_name(n) => n.to_string(),
            _ => {
                let km = map.size_km();
                self.library.free_name(Map, &format!("{} {:.0} km", place(), km.0.max(km.1)))
            }
        };
        let part = map.unfinished() > 0;
        drop(map);
        let to = self.library.path(Map, &name, Map.ext())?;
        self.library.change_map(&name, &to, Some(known).filter(|k| k.map.is_some()), || Library::place(&self.path, &to)).map_err(text)?;
        // The same square under an older name, and what was added to it since.
        for n in self.library.map_names() {
            // An unfinished one leaves the shares of the regions alone: there is more in them.
            let goes = |p: u8| if piece == 0 { !part || self.library.open(&n).map_or(true, |m| !m.is_share()) } else { p == piece };
            if n != name && square_of(&n).is_some_and(|(s, p)| Some(s) == square && goes(p)) {
                let _ = self.library.delete(Map, &n);
            }
        }
        if let Some(r) = has_route.then(|| self.library.route_in(&name)).flatten() {
            self.library.save_route(&name, &r)?;
        }
        self.path = PathBuf::new();
        Ok(name)
    }
}

impl Drop for Draft<'_> {
    fn drop(&mut self) {
        self.file = None;
        if self.path.extension().is_some_and(|e| e == PART) {
            let _ = fs::remove_file(&self.path);
        }
    }
}

/// Filled from front to back, by an upload.
impl Write for Draft<'_> {
    fn write(&mut self, b: &[u8]) -> io::Result<usize> {
        if self.written + b.len() as u64 > self.room {
            return Err(io::Error::new(io::ErrorKind::StorageFull, "the storage is full"));
        }
        let n = self.file.as_mut().ok_or(io::ErrorKind::NotFound)?.write(b)?;
        // Its first 16 bytes hold the checksum itself.
        self.sum = crc32_update(self.sum, &b[16u64.saturating_sub(self.written).min(n as u64) as usize..n]);
        self.written += n as u64;
        Ok(n)
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Filled out of order, by a map download.
impl Store for Draft<'_> {
    fn size(&self) -> usize {
        self.room as usize
    }
    fn erase(&mut self, _: usize, _: usize) -> Result<(), StoreError> {
        Ok(())
    }
    fn write(&mut self, at: usize, data: &[u8]) -> Result<(), StoreError> {
        let room = self.room;
        let f = self.file.as_mut().filter(|_| (at + data.len()) as u64 <= room).ok_or(StoreError)?;
        f.seek(SeekFrom::Start(at as u64)).and_then(|_| f.write_all(data)).map_err(|_| StoreError)
    }
    fn read(&mut self, at: usize, data: &mut [u8]) -> Result<(), StoreError> {
        let f = self.file.as_mut().ok_or(StoreError)?;
        f.seek(SeekFrom::Start(at as u64)).and_then(|_| f.read_exact(data)).map_err(|_| StoreError)
    }
}

impl Store for &mut Draft<'_> {
    fn size(&self) -> usize {
        Store::size(&**self)
    }
    fn erase(&mut self, at: usize, len: usize) -> Result<(), StoreError> {
        Store::erase(&mut **self, at, len)
    }
    fn write(&mut self, at: usize, data: &[u8]) -> Result<(), StoreError> {
        Store::write(&mut **self, at, data)
    }
    fn read(&mut self, at: usize, data: &mut [u8]) -> Result<(), StoreError> {
        Store::read(&mut **self, at, data)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use velo_core::geo::Pt;
    use velo_core::online::{Download, Plan};
    use velo_core::storage::SquareState;

    #[test]
    fn wifi_keys_survive_restarts_and_are_not_program_parts() {
        let c = Chip::new("wifi-key");
        assert!(c.library().wifi_key(&[1; 32]).unwrap() == [1; 32]);
        let l = c.library();
        l.tidy();
        assert!(l.wifi_key(&[2; 32]).unwrap() == [1; 32]);
        assert!(l.program_part("wifi").is_none());
        fs::write(l.path(Program, "wifi", "key").unwrap(), [0; 8]).unwrap();
        assert!(l.wifi_key(&[3; 32]).is_err());
    }

    #[test]
    fn its_speed_leaves_nothing_behind() {
        let c = Chip::new("speed");
        let (write, read) = c.library().speed().unwrap();
        assert!(write > 0.0 && read > 0.0);
        assert!(!c.0.join(OURS).join("speed.part").exists());
    }

    struct Chip(PathBuf);
    impl Chip {
        /// A chip as the stock firmware leaves it.
        fn new(tag: &str) -> Self {
            let p = std::env::temp_dir().join(format!("velo-library-{}-{tag}", std::process::id()));
            let _ = fs::remove_dir_all(&p);
            fs::create_dir_all(p.join("FITS/FIT")).unwrap();
            fs::create_dir_all(p.join("MAP")).unwrap();
            fs::write(p.join("FITS/FIT/1.fit"), [1; 1000]).unwrap();
            fs::write(p.join("MAP/a.map"), [2; 5000]).unwrap();
            Chip(p)
        }
        fn library(&self) -> Library {
            Library::new(&self.0, |_| Some((4 << 30, 3 << 30)))
        }
        /// Every file outside our folder, with its content.
        fn stock(&self) -> Vec<(PathBuf, Vec<u8>)> {
            fn walk(p: &Path, out: &mut Vec<(PathBuf, Vec<u8>)>) {
                for e in fs::read_dir(p).unwrap().flatten() {
                    if e.file_name() == OURS {
                        continue;
                    }
                    if e.path().is_dir() { walk(&e.path(), out) } else { out.push((e.path(), fs::read(e.path()).unwrap())) }
                }
            }
            let mut v = Vec::new();
            walk(&self.0, &mut v);
            v.sort();
            v
        }
    }
    impl Drop for Chip {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn fill(d: &mut Draft) {
        let plan = Plan::around(Pt::from_lat_lon(47.0, 11.0), 6.0);
        let route = RouteData::new("r".into(), vec![Pt::new(0, 0), Pt::new(900_000, 0)], vec![], vec![]).encode();
        let mut x = Download::new(d, plan.clone(), route, 1_797_724_800).unwrap();
        for t in &plan.tiles {
            x.put(*t, Some(&[])).unwrap();
        }
        x.finish().unwrap();
    }

    #[test]
    fn a_map_is_made_listed_used_and_deleted_and_the_stock_files_stay() {
        let c = Chip::new("life");
        let (l, before) = (c.library(), c.stock());
        assert!(l.list().is_empty() && l.open_all().is_empty() && !c.0.join(OURS).exists(), "looking writes nothing");
        let mut d = l.create("new").unwrap();
        fill(&mut d);
        assert!(l.list().is_empty(), "not there before it is complete");
        assert_eq!(d.finish(None), Ok("Map 6 km".into()));
        let m = &l.list()[0];
        assert!((m.km.0 - 6.0).abs() < 0.1 && m.square.is_none() && m.date == 1_797_724_800, "{m:?}");
        assert_eq!(l.routes()[0].name, "Map 6 km", "a route that comes with a map gets a file of its own");
        let open = l.open_all();
        assert_eq!(open[0].name, "Map 6 km");
        let s = l.storage();
        assert_eq!(s.stock.iter().map(|f| (f.name.as_str(), f.bytes, f.files)).collect::<Vec<_>>(), [("MAP", 5000, 1), ("FITS", 1000, 1)]);
        l.delete(Map, "Map 6 km").unwrap();
        l.delete(Route, "Map 6 km").unwrap();
        assert!(l.list().is_empty() && l.routes().is_empty() && c.stock() == before);
    }

    #[test]
    fn simultaneous_transfers_with_the_same_name_keep_separate_drafts() {
        let c = Chip::new("upload-drafts");
        let l = c.library();
        let name = "Town";
        let mut map = l.create(name).unwrap();
        fill(&mut map);
        let mut interrupted = l.create(name).unwrap();
        interrupted.write_all(b"a second upload").unwrap();
        let route = RouteData::new(name.into(), vec![Pt::new(0, 0), Pt::new(0, 900_000)], vec![], vec![]);
        l.save_route(name, &route).unwrap();
        drop(interrupted);
        assert_eq!(l.route(name).unwrap().pts, route.pts);
        assert_eq!(map.finish(Some(name)), Ok(name.into()));
        assert!(l.open(name).is_ok());
        assert_eq!(l.route(name).unwrap().pts, [Pt::new(0, 0), Pt::new(900_000, 0)]);
        assert!(fs::read_dir(c.0.join(OURS)).unwrap().flatten().all(|e| e.path().extension().is_none_or(|ext| ext != PART)));
    }

    #[test]
    fn a_missing_draft_does_not_remove_the_previous_file() {
        let c = Chip::new("missing-draft");
        let destination = c.0.join("saved");
        fs::write(&destination, b"complete").unwrap();
        assert!(Library::place(&c.0.join("missing"), &destination).is_err());
        assert_eq!(fs::read(destination).unwrap(), b"complete");
    }

    #[test]
    fn finishing_a_ride_keeps_an_unreadable_log_for_recovery() {
        let c = Chip::new("finish-read-failed");
        let l = c.library();
        fs::create_dir_all(l.folder(Ride)).unwrap();
        let path = l.path(Ride, LOG.0, LOG.1).unwrap();
        // What was only just begun when the power went is no ride.
        fs::write(&path, &log::HEAD[..2]).unwrap();
        assert_eq!(l.end_log(true, 0), Ok(None));
        assert!(!path.exists());
        assert_eq!(l.end_log(true, 0), Ok(None));
        // One that cannot be read for the moment is kept, even if the next ride comes to an end meanwhile.
        for n in 1..3 {
            fs::write(&path, [log::HEAD, &[n; 300][..]].concat()).unwrap();
            disk::hard_to_read(true);
            assert!(l.end_log(true, 0).unwrap_err().starts_with("Could not read the ride log"));
            assert_eq!(l.save_ended(), 0);
            disk::hard_to_read(false);
            assert_eq!(fs::read(l.path(Ride, &format!("{ENDED} 0 {n}"), LOG.1).unwrap()).unwrap()[8..], [n; 300]);
            assert!(!path.exists());
        }
        fs::write(&path, log::HEAD).unwrap();
        assert_eq!(l.end_log(false, 0), Ok(None));
        assert!(!path.exists());
    }

    pub fn map_of(plan: Plan, tile: &[u8], l: &Library, name: Option<&str>) -> String {
        let mut d = l.create("new").unwrap();
        let mut x = Download::new(&mut d, plan.clone(), vec![0; 4], 1).unwrap();
        for t in &plan.tiles {
            x.put(*t, Some(tile)).unwrap();
        }
        x.finish().unwrap();
        d.finish(name).unwrap()
    }

    #[test]
    fn many_maps_are_open_at_once_and_can_be_replaced_or_deleted_meanwhile() {
        let c = Chip::new("many");
        let l = c.library();
        for i in 0..7 {
            map_of(Plan::around(Pt::from_lat_lon(47.0, 11.0 + i as f64), 3.0), &[], &l, Some(&format!("m{i}")));
        }
        let maps = l.open_all();
        assert_eq!(maps.len(), 7);
        let read = |i: usize| { let f = FileAt { files: l.files.clone(), path: l.path(Map, &format!("m{i}"), "vpak").unwrap(), version: 1 }; f.read_at(0, &mut [0; 4]) };
        assert!((0..7).chain(0..7).all(read));
        assert!(l.files.state.lock().unwrap().open.len() <= OPEN_FILES);
        l.delete(Map, "m3").unwrap();
        map_of(Plan::around(Pt::from_lat_lon(47.0, 20.0), 3.0), &[], &l, Some("m4"));
        // Both have changed since they were first put there.
        assert!(!read(3) && !read(4) && read(5));
        assert!(l.open("m4").is_ok() && l.open("m3").is_err());
    }

    #[test]
    fn a_square_keeps_its_place_in_the_grid_and_is_there_once() {
        let c = Chip::new("square");
        let l = c.library();
        let s = square_at(Pt::from_lat_lon(46.5, 10.4));
        let n = map_of(Plan::square(s), &[], &l, Some("whatever"));
        assert_eq!((n.clone(), l.list()[0].square, l.list()[0].title().to_string()), (square_name("Map", s, 0), Some(s), "Map".to_string()));
        // Renamed on a computer: afterwards the unit starts anew.
        let rename = |l: Library, from: &str, to: &str| {
            std::fs::rename(l.path(Map, &square_name(from, s, 0), "vpak").unwrap(), l.path(Map, &square_name(to, s, 0), "vpak").unwrap()).unwrap();
            c.library()
        };
        let l = rename(l, "Map", "Old name");
        map_of(Plan::square(s), &[], &l, None);
        assert_eq!(l.list().len(), 1);
        assert_eq!(l.storage().square_state(s), SquareState::Here);
        // Stopped after ten tiles, then continued in a second file, then fetched anew.
        let get = |l: &Library, plan: Plan, stop: usize, piece: u8| {
            let mut d = l.create("new").unwrap();
            let mut x = Download::new(&mut d, plan.clone(), vec![0; 4], 1).unwrap();
            plan.tiles.iter().take(stop).for_each(|t| { x.put(*t, None).unwrap(); });
            x.finish().unwrap();
            d.finish_piece(None, piece).unwrap()
        };
        get(&l, Plan::square(s), 10, 0);
        assert_eq!(l.storage().square_state(s), SquareState::Part(10));
        let l = rename(l, "Map", "New Town");
        let n = get(&l, Plan::square(s).rest(10), 5, 1);
        assert_eq!((l.storage().square_state(s), n), (SquareState::Part(15), square_name("New Town", s, 1)));
        get(&l, Plan::square(s).rest(15), 9999, 2);
        assert_eq!((l.storage().square_state(s), l.list().len()), (SquareState::Here, 3));
        get(&l, Plan::square(s), 9999, 0);
        assert_eq!(l.list().len(), 1, "a new one replaces all pieces");
    }

    /// Whole countries go at once, with their heights, and leave what a neighbour needs.
    #[test]
    fn several_regions_are_deleted_at_once() {
        let c = Chip::new("several");
        let l = c.library();
        let stock = c.stock();
        let one = |id: &str, parent: &str, package: bool| {
            let at = format!("https://download.geofabrik.de/{id}/{id}");
            let p = if package { format!(r#", "mbtiles": "{at}-shortbread-1.0.mbtiles""#) } else { String::new() };
            format!(r#"{{"properties": {{"id": "{id}", "name": "{id}", "parent": "{parent}", "urls": {{"poly": "{at}.poly"{p}}}}}}}"#)
        };
        l.save_region_list(&regions::parse_index(&[one("land", "", false), one("north", "land", true), one("south", "land", true), one("east", "", true)].join(",\n"))).unwrap();
        let outline = |id: &str, w: (f32, f32), a: f32, b: f32| Outline::parse(id, id, &format!("x\n1\n {0} {a}\n {1} {a}\n {1} {b}\n {0} {b}\nEND\nEND\n", w.0, w.1)).unwrap();
        let coast = vec![vec![vec![Pt::new(1, 1), Pt::new(9, 1), Pt::new(9, 9)]]];
        for (id, w, a, b) in [("land", (6.1, 7.5), 45.0, 46.9), ("north", (6.1, 7.5), 46.0, 46.9), ("south", (6.1, 7.5), 45.0, 46.0), ("east", (7.3, 8.5), 45.0, 45.4)] {
            let mut o = outline(id, w, a, b);
            o.water = Some(coast.clone());
            l.save_outline(&o).unwrap();
        }
        // An outline from a computer that does not know the coasts leaves those that are here.
        l.take_region(&outline("land", (6.1, 7.5), 45.0, 46.9).encode(), 0, "").unwrap();
        assert_eq!(l.whole_outline("land").unwrap().water, Some(coast));
        l.take_region(&outline("land", (6.1, 7.4), 45.0, 46.9).encode(), 0, "").unwrap();
        assert_eq!(l.whole_outline("land").unwrap().water, None, "another outline has other coasts");
        let all: BTreeSet<(u32, u32)> = l.storage().regions.iter().flat_map(|r| r.squares.clone()).collect();
        for q in &all {
            map_of(Plan::square(*q), &[], &l, None);
            l.save_heights(*q, 1, &[None, None, None, None]).unwrap();
        }
        let single = map_of(Plan::square((300, 200)), &[], &l, None);
        let s = l.storage();
        let of = |s: &Storage, id: &str| s.regions.iter().find(|r| r.id == id).cloned();
        assert_eq!((s.maps.len(), s.heights.len(), s.single().count(), s.sums.len()), (all.len() + 1, all.len(), 1, 4));
        assert!(s.sum("land").unwrap().complete && s.sum("land").unwrap().goes > s.sum("north").unwrap().goes && s.sum("north").unwrap().goes > 0);
        let east: BTreeSet<(u32, u32)> = of(&s, "east").unwrap().squares.into_iter().collect();
        let theirs = all.iter().filter(|q| !east.contains(q)).count();
        assert!(theirs > 0 && of(&s, "land").unwrap().squares.iter().any(|q| east.contains(q)));
        let (before, mut heard) = (l.version(), vec![]);
        assert_eq!(l.delete_regions(&["land".into()], &mut |n, all| heard.push((n, all))), Ok(theirs));
        assert_eq!(heard, (1..=theirs).map(|n| (n, theirs)).collect::<Vec<_>>());
        let s = l.storage();
        assert!(l.version() != before && s.regions.len() == 1 && of(&s, "east").is_some());
        assert_eq!(s.maps.iter().filter_map(|m| m.square).filter(|q| *q != (300, 200)).collect::<BTreeSet<_>>(), east);
        assert_eq!(s.heights.iter().copied().collect::<BTreeSet<_>>(), east);
        // After a restart it is the same, and the catalogue still fits.
        let again = Library::new(&c.0, |_| Some((1 << 30, 1 << 30)));
        assert_eq!(again.list(), s.maps);
        // One that is gone already is no reason to stop; the rest goes too.
        std::fs::remove_file(l.path(Map, &single, "vpak").unwrap()).unwrap();
        assert!(l.delete_regions(&["east".into(), "".into()], &mut |_, _| {}).is_ok());
        let s = l.storage();
        assert!(s.maps.is_empty() && s.regions.is_empty() && s.heights.is_empty() && c.stock() == stock);
        assert!(l.delete_maps(&["../../MAP/a".into()], &mut |_| {}).is_err() && c.stock() == stock);
        // All there is: also heights that never had a map, and the piece of a region that is not on the list.
        l.save_outline(&outline("east", (7.3, 8.5), 45.0, 45.4)).unwrap();
        map_of(Plan::square((300, 200)), &[], &l, None);
        l.save_heights((301, 200), 1, &[None, None, None, None]).unwrap();
        l.delete_regions(&["east".into(), "".into()], &mut |_, _| {}).unwrap();
        let s = l.storage();
        assert!(s.maps.is_empty() && s.regions.is_empty() && s.heights.is_empty() && c.stock() == stock);
    }

    /// A country that comes region by region has what its regions have.
    #[test]
    fn a_country_is_made_of_its_regions() {
        let c = Chip::new("country");
        let l = c.library();
        let one = |id: &str, parent: &str, package: bool| {
            let at = format!("https://download.geofabrik.de/{id}/{id}");
            let p = if package { format!(r#", "mbtiles": "{at}-shortbread-1.0.mbtiles""#) } else { String::new() };
            format!(r#"{{"properties": {{"id": "{id}", "name": "{id}", "parent": "{parent}", "urls": {{"poly": "{at}.poly"{p}}}}}}}"#)
        };
        let json = [one("land", "", false), one("north", "land", true), one("south", "land", true), one("town", "south", true), one("loop", "loop", false)].join(",\n");
        let list = regions::parse_index(&json);
        assert_eq!((list.len(), regions::packages(&list, "land").len(), regions::inside(&list, "land").len(), regions::inside(&list, "loop").len()), (5, 2, 3, 0));
        l.save_region_list(&list).unwrap();
        let outline = |id: &str, a: f32, b: f32| Outline::parse(id, id, &format!("x\n1\n 6.1 {a}\n 6.5 {a}\n 6.5 {b}\n 6.1 {b}\nEND\nEND\n")).unwrap();
        for (id, a, b) in [("land", 45.0, 46.9), ("north", 46.0, 46.9), ("south", 45.0, 46.0)] {
            l.save_outline(&outline(id, a, b)).unwrap();
        }
        let of = |s: &Storage, id: &str| s.regions.iter().find(|r| r.id == id).cloned().unwrap();
        let s = l.storage();
        assert_eq!((of(&s, "land").parts, of(&s, "north").parts, of(&s, "land").within.len(), of(&s, "north").within.len()), ((0, 2), (0, 0), 3, 0));
        let north = of(&s, "north").squares;
        for q in &north {
            map_of(Plan::square(*q), &[], &l, None);
        }
        let s = l.storage();
        let land = of(&s, "land");
        assert_eq!((land.parts, s.here("land", &land.squares).len()), ((1, 2), north.len()));
        assert!(s.complete("north", &north) && !s.complete("land", &land.squares) && land.squares.len() > north.len());
        // Once every region is here as it was downloaded, the country is without the squares that none of them has.
        let mut south = l.outline("south").unwrap();
        let sea = south.squares.iter().copied().find(|q| !north.contains(q)).unwrap();
        south.squares.retain(|q| *q != sea);
        l.save_outline(&south).unwrap();
        let (now, whole) = (of(&l.storage(), "land").squares, l.outline("land").unwrap());
        assert!(land.squares.contains(&sea) && !now.contains(&sea) && now == whole.squares && now.len() + 1 == land.squares.len());
        assert!(!whole.rings.is_empty());
        // A region nobody has the outline of cannot be complete.
        l.forget_region("north").unwrap();
        assert_eq!(of(&l.storage(), "land").parts, (0, 2));
    }

    #[test]
    fn regions_are_kept_and_forgotten() {
        let c = Chip::new("regions");
        let l = c.library();
        assert!(l.region_list().is_none() && l.outline("us/x").is_none());
        let o = Outline::parse("us/x", "X", "x\n1\n 5 45\n 6 45\n 6 46\nEND\nEND\n").unwrap();
        l.save_outline(&o).unwrap();
        l.save_region_list(&[]).unwrap();
        assert_eq!((l.outline("us/x").unwrap().squares, l.region_list().unwrap().len()), (o.squares.clone(), 0));
        assert_eq!(l.storage().regions, [RegionFile { id: "us/x".into(), name: "X".into(), squares: o.squares, ..RegionFile::default() }]);
        l.forget_region("us/x").unwrap();
        assert!(l.storage().regions.is_empty() && l.region_list().is_some());
        assert!(l.outline("../../x").is_none() && l.forget_region("../x").is_err());
    }

    #[test]
    fn a_route_gets_another_name() {
        let c = Chip::new("rename");
        let l = c.library();
        let p = |x: i32| velo_core::geo::Pt::from_lat_lon(47.0 + x as f64 * 0.01, 11.0);
        let r = RouteData::new("Track 1".into(), vec![p(0), p(1), p(2)], vec![], vec![]);
        for n in ["Loop", "Other", DEMO_MAP] {
            l.save_route(n, &r).unwrap();
        }
        assert_eq!(l.rename_route("Loop", " Um den See: 40 km? "), Ok("Um den See 40 km".into()));
        assert!(!l.has(Route, "Loop") && l.routes().len() == 3);
        let new = l.route("Um den See 40 km").unwrap();
        assert!(new.name == "Um den See 40 km" && new.pts == r.pts && new.cues == r.cues);
        // Only the way it is written: one file before and after, also where small and large letters are the same.
        assert_eq!(l.rename_route("Other", "OTHER"), Ok("OTHER".into()));
        assert!(l.route("OTHER").unwrap().name == "OTHER" && l.routes().len() == 3);
        assert_eq!(l.rename_route("OTHER", "OTHER"), Ok("OTHER".into()));
        // Nothing is written over, and the demo keeps its name.
        for (from, to) in [("OTHER", "um den see 40 KM"), ("OTHER", DEMO_MAP), (DEMO_MAP, "Mine"), ("gone", "x"), ("../WIFI/x", "y")] {
            assert!(l.rename_route(from, to).is_err(), "{from} to {to}");
        }
        assert_eq!(l.rename_route("OTHER", "../../x"), Ok("x".into()));
        assert_eq!(l.rename_route("x", " . "), Ok("Route".into()));
        assert!(l.routes().len() == 3 && l.has(Route, DEMO_MAP));
    }

    #[test]
    fn a_route_is_saved_under_a_good_name() {
        let c = Chip::new("routes");
        let l = c.library();
        let r = RouteData::new("x".into(), vec![Pt::new(0, 0), Pt::new(900_000, 0)], vec![], vec![]);
        assert_eq!(l.save_route("../My: ride?", &r), Ok("My ride".into()));
        assert_eq!(l.route("My ride").unwrap().pts, r.pts);
    }

    #[test]
    fn no_name_leads_out_of_our_folder() {
        let c = Chip::new("names");
        let (l, before) = (c.library(), c.stock());
        for n in ["../../MAP/a", "..", "", "/etc/passwd", "a/b", "a\\b", "C:x", ".hidden", "x.", " x", "a\0b", "a\nb", &"x".repeat(81)] {
            assert!(!good_name(n) && l.create(n).is_err() && l.open(n).is_err() && l.route(n).is_err(), "{n:?}");
            assert!(Kind::ALL.iter().all(|k| l.delete(*k, n).is_err() && l.read(*k, n).is_err()), "{n:?}");
        }
        assert!(good_name("Übersee 25 km (2)") && l.free_name(Map, "../a:b") == "ab");
        assert_eq!(c.stock(), before);
    }

    #[test]
    fn of_the_stock_files_only_its_maps_can_be_deleted() {
        let c = Chip::new("stock");
        fs::write(c.0.join("MAP/map.trans"), b"names").unwrap();
        fs::create_dir_all(c.0.join("MAP/sub.map")).unwrap();
        fs::write(c.0.join("MAP/sub.map/x.map"), b"x").unwrap();
        fs::write(c.0.join("FITS/b.map"), b"x").unwrap();
        let l = c.library();
        assert_eq!(l.storage().stock_maps, [("a.map".to_string(), 5000)]);
        for n in ["map.trans", "sub.map", "sub.map/x.map", "../FITS/b.map", "../FITS/FIT/1.fit", "b.map", "", "A.MAP/../a.map"] {
            assert!(l.delete_stock_map(n).is_err(), "{n:?}");
        }
        assert_eq!(c.stock().len(), 5);
        l.delete_stock_map("a.map").unwrap();
        assert!(l.storage().stock_maps.is_empty() && c.stock().len() == 4 && !c.0.join("MAP/a.map").exists());
    }

    #[test]
    fn uploads_are_checked_and_leave_nothing_when_they_fail() {
        let c = Chip::new("upload");
        let l = c.library();
        let mut d = l.create("a").unwrap();
        fill(&mut d);
        let good = { d.finish(Some("a")).unwrap(); fs::read(c.0.join("VELO/MAPS/a.vpak")).unwrap() };
        let send = |b: &[u8]| { let mut d = l.create("b").unwrap(); io::Write::write_all(&mut d, b).unwrap(); d.finish(Some("b")) };
        assert_eq!(send(&good), Ok("b".into()));
        assert_eq!(send(&good), Ok("b".into()), "a new version replaces the old");
        l.delete(Map, "b").unwrap();
        let mut bad = good.clone();
        *bad.last_mut().unwrap() ^= 1;
        assert_eq!(send(&bad), Err("the file is damaged".into()));
        assert_eq!(send(&good[..good.len() - 20]), Err("the file is not complete".into()));
        assert!(send(b"hello").is_err());
        assert_eq!(fs::read_dir(c.0.join("VELO/MAPS")).unwrap().count(), 1, "only the first map is there");
        // What a power cut leaves goes at the next start.
        fs::write(c.0.join("VELO/MAPS/c.part"), b"half").unwrap();
        l.tidy();
        assert_eq!(fs::read_dir(c.0.join("VELO/MAPS")).unwrap().count(), 1);
    }

    #[test]
    fn room_is_left_for_the_stock_firmware() {
        let c = Chip::new("room");
        let l = Library::new(&c.0, |_| Some((4 << 30, KEEP_FREE + 10)));
        let mut d = l.create("x").unwrap();
        assert!(io::Write::write_all(&mut d, &[0; 11]).is_err());
        assert_eq!(Library::new(&c.0, |_| None).room(), 0);
    }

    #[test]
    fn the_catalogue_knows_every_change() {
        let c = Chip::new("catalogue");
        let new = || Library::new(&c.0, |_| Some((4 << 30, 3 << 30)));
        let l = new();
        let put = |l: &Library, name: &str, at: (u32, u32), n: u32| {
            let mut d = l.create("x").unwrap();
            let plan = Plan::square(at);
            // The number is its date.
            let mut x = Download::new(&mut d, plan.clone(), vec![0; 4], n).unwrap();
            plan.tiles.iter().for_each(|t| assert!(x.put(*t, None).unwrap()));
            x.finish().unwrap();
            d.finish(Some(name)).unwrap()
        };
        let see = |l: &Library| l.list().into_iter().map(|m| (m.name, m.bytes, m.date)).collect::<Vec<_>>();
        let a = put(&l, "a", (270, 181), 1);
        put(&l, "b", (271, 181), 1);
        let before = see(&l);
        assert_eq!(before.len(), 2);
        let file = c.0.join(OURS).join(CATALOGUE);
        assert!(file.exists());
        // After a restart nothing is opened: even with the files gone bad, the list is the same.
        assert_eq!((see(&new()), new().open_all().len()), (before.clone(), 2));
        // Replaced by another one of the same name, also by somebody who never looked at the catalogue.
        drop(l);
        let l = new();
        put(&l, "a", (270, 181), 50);
        let after = see(&l);
        assert!(after.len() == 2 && after != before && see(&new()) == after);
        drop(l);
        let l = new();
        l.delete(Map, &a).unwrap();
        assert_eq!((see(&l).len(), see(&new()).len()), (1, 1));
        // A damaged catalogue is made again, and so is one that knows too much or too little.
        for bad in [&b"VIDX\x01rubbish"[..], b"", &fs::read(&file).unwrap()[..20]] {
            fs::write(&file, bad).unwrap();
            assert_eq!(see(&new()), see(&l));
        }
        let old = fs::read(&file).unwrap();
        put(&l, "c", (272, 181), 1);
        let two = see(&l);
        fs::write(&file, old).unwrap();
        assert_eq!(see(&new()), two);
    }

    /// A file as another program writes it, with the totals of a ride of ours.
    fn foreign() -> Vec<u8> {
        let mut d = log::HEAD.to_vec();
        for i in 0..900u32 {
            let pos = Pt::from_lat_lon(47.2 + i as f64 * 0.00006, 11.4);
            d.extend(log::point(&log::Point { at: 1_752_480_000 + i, pos, mps: 6.5, height: Some(600.0 + i as f32 * 0.3), metres: i as f32 * 6.5, ..Default::default() }));
        }
        let mut r = velo_core::ride::Ride::default();
        (r.metres, r.moving_ms, r.elapsed_ms, r.climbed) = (5843.0, 899_000, 899_000, 269.0);
        d.extend(log::totals(1_752_480_899, &r));
        fit::write(&log::Log::decode(&d).unwrap()).unwrap()
    }

    #[test]
    fn rides_of_the_stock_firmware_are_copied_once() {
        let c = Chip::new("stockrides");
        let l = c.library();
        let there = c.0.join(STOCK_RIDES);
        fs::remove_file(there.join("1.fit")).unwrap();
        assert!(l.take_rides(|_, _| ()).unwrap() == (0, 0) && l.rides().is_empty());
        let (plain, packed) = (foreign(), fit::pack_as_stock(&foreign()));
        let mut bad = packed.clone();
        bad[900] ^= 1;
        for (n, d) in [("1752480000.fit", &packed), ("1752490000.fit", &bad), ("1752490001.FIT", &packed[..700].to_vec()), ("notes.txt", &packed)] {
            fs::write(there.join(n), d).unwrap();
        }
        l.zone.store(7200, Relaxed);
        assert_eq!(l.stock_rides().len(), 3);
        let mut said = vec![];
        assert_eq!(l.take_rides(|i, n| said.push((i, n))).unwrap(), (1, 2));
        assert_eq!(said, [(1, 3), (2, 3), (3, 3)]);
        let r = l.rides();
        assert_eq!(r.iter().map(|r| (r.name.as_str(), r.metres, r.moving_ms, r.climbed, r.bytes)).collect::<Vec<_>>(), [("2025-07-14 10.00", 5843.0, 899_000, 269.0, plain.len() as u64)]);
        assert!(fs::read(l.path(Ride, &r[0].name, "fit").unwrap()).unwrap() == plain, "a plain file, byte for byte");
        assert!(fs::read(there.join("1752480000.fit")).unwrap() == packed, "the original stays as it is");
        let s = l.story(&r[0].name, 200).unwrap();
        assert!(s.ridden.pts.len() > 100 && s.ridden.pts.len() <= 200 && s.ridden.pts.len() == s.ridden.ele.len());
        assert!(l.stock_rides().is_empty() && l.storage().stock_rides == 0);
        // Deleted here, it does not come back; and nothing half done stays behind.
        l.delete(Ride, &r[0].name).unwrap();
        assert!(l.take_rides(|_, _| ()).unwrap() == (0, 0) && l.rides().is_empty());
        assert!(fs::read_dir(l.folder(Ride)).unwrap().flatten().all(|f| !f.file_name().to_str().unwrap().ends_with(PART)));
        // The same ride sent by hand is there once, however often it comes and however it is packed.
        for d in [&plain, &packed, &plain] {
            assert_eq!(l.add_ride(&mut d.as_slice(), d.len() as u64).unwrap(), "2025-07-14 10.00");
        }
        assert_eq!(l.rides().len(), 1);
        assert!(l.add_ride(&mut &b"GPX"[..], 3).is_err() && l.rides().len() == 1);
    }

    /// The files another program writes tell their totals only when read in full: that is done once.
    #[test]
    fn totals_of_foreign_rides_are_remembered() {
        let c = Chip::new("foreignrides");
        let l = c.library();
        let mut d = foreign();
        // Another file behind it, so that the end is not where ours has its totals.
        d.extend([0; 40]);
        fs::create_dir_all(l.folder(Ride)).unwrap();
        fs::write(l.path(Ride, "from elsewhere", "fit").unwrap(), &d).unwrap();
        let first = l.rides();
        assert_eq!((first.len(), first[0].metres), (1, 5843.0));
        let index = c.0.join(OURS).join(RIDE_INDEX);
        let t = fs::read_to_string(&index).unwrap();
        fs::write(&index, t.replace("5843", "7777")).unwrap();
        assert_eq!(l.rides()[0].metres, 7777.0, "from the list, not from the file");
        fs::write(&index, "nonsense|||\n").unwrap();
        assert_eq!(l.rides()[0].metres, 5843.0);
    }

    #[test]
    fn the_battery_file_is_kept_short_and_read_back() {
        let t = Chip::new("battery");
        let l = Library::new(&t.0, |_| Some((4 << 30, 1 << 30)));
        assert!(l.battery(10_000).is_empty() && l.battery_file().is_none());
        let piece = |i: u32| power::Piece { at: 1_798_000_000 + i * 300, secs: 300, from: 80, to: 79, millivolts: 3900, charging: i.is_multiple_of(9), light: 55, wifi: 100, bluetooth: 0, busy: 14 };
        (0..5).for_each(|i| l.append_battery(&piece(i).line()).unwrap());
        assert_eq!(l.battery(10_000), (0..5).map(piece).collect::<Vec<_>>());
        // Only the end of it: the line that is cut does not count.
        assert_eq!(l.battery(100), [piece(3), piece(4)]);
        // A line that a restart cut off, and one with nonsense, are passed over.
        fs::write(l.battery_path(), format!("{}{}1798,300,8\n\u{fffd}\n{}", power::HEAD, piece(1).line(), piece(2).line())).unwrap();
        assert_eq!(l.battery(10_000), [piece(1), piece(2)]);
        // A long one loses its older half, and keeps its first line.
        fs::write(l.battery_path(), power::HEAD.to_string() + &(0..14_000).map(|i| piece(i).line()).collect::<String>()).unwrap();
        l.append_battery(&piece(14_000).line()).unwrap();
        let (file, all) = (fs::read_to_string(l.battery_path()).unwrap(), l.battery(1 << 20));
        assert!(file.starts_with(power::HEAD) && file.len() < 300_000, "{}", file.len());
        assert!(all.len() > 5000 && all.windows(2).all(|w| w[1].at == w[0].at + 300) && all.last() == Some(&piece(14_000)));
        l.tidy();
        assert_eq!(l.battery(1 << 20).len(), all.len());
        // Nothing more is written when the chip is full.
        assert!(Library::new(&t.0, |_| Some((4 << 30, 0))).append_battery(&piece(1).line()).is_err());
    }

    #[test]
    fn gpx_files_copied_by_usb_become_routes() {
        let t = Chip::new("copied");
        let l = t.library();
        let dir = l.folder(Kind::Route);
        fs::create_dir_all(&dir).unwrap();
        let gpx = |n: usize| format!("<gpx><trk><trkseg>{}</trkseg></trk></gpx>", (0..n).map(|i| format!("<trkpt lat=\"{:.4}\" lon=\"6.1\"><ele>500</ele></trkpt>", 45.0 + i as f64 * 1e-3)).collect::<String>());
        fs::write(dir.join("Sunday Loop.gpx"), gpx(60)).unwrap();
        fs::write(dir.join("SHORT.GPX"), gpx(30)).unwrap();
        fs::write(dir.join("broken.gpx"), "no route at all").unwrap();
        fs::write(dir.join("._Sunday Loop.gpx"), "what a Mac leaves everywhere").unwrap();
        fs::write(dir.join("notes.txt"), "hello").unwrap();
        assert_eq!(l.take_route_files(), 2);
        assert!(l.has(Kind::Route, "Sunday Loop") && l.has(Kind::Route, "SHORT"));
        assert!(l.route("Sunday Loop").unwrap().pts.len() >= 2);
        // What was understood is gone, what was not stays under another name and is not tried again.
        assert!(!dir.join("Sunday Loop.gpx").exists() && dir.join("broken.gpx.unreadable").exists() && dir.join("notes.txt").exists());
        assert_eq!(l.take_route_files(), 0);
        // The same file once more does not replace the first.
        fs::write(dir.join("Sunday Loop.gpx"), gpx(60)).unwrap();
        assert_eq!(l.take_route_files(), 1);
        assert_eq!(l.names(Kind::Route).len(), 3);
    }
}
