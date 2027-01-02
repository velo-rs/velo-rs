//! The maps, routes and region outlines on the storage chip, in a folder of our own.
//!
//! The chip belongs to the stock firmware as well: its maps, rides and settings are there. So everything
//! that writes, renames or deletes is a method of `Library` and gets its places from `Library::path`, which only ever
//! gives those inside our folder. The one exception is `delete_stock_map`: the owner may remove the stock
//! firmware's large country maps. Of the rest of the chip only names and sizes of folders are read.
pub mod desk;
#[cfg(test)]
mod cuts;
mod areas;
mod disk;
mod drafts;
pub mod ground;
pub mod letters;
mod maps;
mod open;
pub mod parcel;
pub mod post;
mod program;
mod ridden;
mod rides;
pub mod whole;

use std::collections::{BTreeMap, BTreeSet};
use disk::{self as fs, File};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI32, AtomicU32, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::Instant;
pub use drafts::{Draft, NewLetters};
use areas::{height_name, region_file};
use maps::{Catalogue, Known};
use open::{DraftAt, FileAt, Files};
#[cfg(test)]
use {maps::{CATALOGUE, STOCK_MAPS}, open::OPEN_FILES, rides::{ENDED, RIDE_INDEX, STOCK_RIDES}};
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
use velo_core::hanzi::Hanzi;
use velo_core::letters::{Check, Face, FontFile, FACES};
use velo_core::memory::NO_ROOM;
// KEEP_FREE is for the stock firmware, which records rides here, and for the ride that is going on.
use velo_core::storage::{KEEP_FREE, square_name, square_of, Folder, Job, MapFile, RegionFile, RideFile, RouteFile, Storage};
use velo_core::saved::{self, Place};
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
    /// The roads that were ridden, a file for each square of the map.
    Ridden,
    /// Parts of the program that are loaded when they are needed.
    Program,
    /// Fonts with the letters that the program does not have.
    Letters,
}
use Kind::*;
impl Kind {
    const ALL: [Kind; 8] = [Map, Route, Region, Ride, Height, Ridden, Program, Letters];
    fn folder(self) -> &'static str {
        match self {
            Map => "MAPS",
            Route => "ROUTES",
            Region => "REGIONS",
            Ride => "RIDES",
            Height => "HEIGHTS",
            Ridden => "RIDDEN",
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
            Ridden => "vrdn",
            Program => "vprt",
            Letters => "font",
        }
    }
}
/// The ride that is going on, next to those that are over.
const LOG: (&str, &str) = ("now", "log");
/// More than a week on the bike, with sensors: 1000 km take 40 to 70 hours. It is never in memory as a whole.
const MAX_LOG: u64 = 32 << 20;
/// The file about the battery: enough for a year of rides.
const MAX_BATTERY: u64 = 512 << 10;
/// Eight places take 500 bytes; somebody may have added some words of their own.
const MAX_PLACES: u64 = 8 << 10;
/// A route is refused above this; 8 MB is far more than a week of riding.
const MAX_ROUTE: u64 = 8 << 20;
/// The log of what the unit does, the latest part first, and how large a part may become.
const JOURNAL: [&str; 2] = ["log.txt", "log-before.txt"];
const MAX_JOURNAL: u64 = 2 << 20;
/// Files still being written. They are removed at the next start.
const PART: &str = "part";
/// What is being replaced, until the new file has its place. It gets its name back at the next start if there is no new one.
const OLD: &str = "old";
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
        for (folder, ext) in Kind::ALL.map(|k| (self.folder(k), k.ext())).into_iter().chain([(ours.join("LOG"), "csv"), (ours, "csv")]) {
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
        self.files.changes()
    }

    pub fn has(&self, kind: Kind, name: &str) -> bool {
        self.path(kind, name, kind.ext()).is_ok_and(|p| p.is_file())
    }

    fn names_there(&self) -> Vec<String> {
        let end = format!(".{}", Map.ext());
        fs::read_dir(self.folder(Map)).into_iter().flatten().flatten().filter_map(|e| Some(e.file_name().to_str()?.strip_suffix(&end)?.to_string())).collect()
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
        self.files.change(&p, || fs::remove_file(&p)).map_err(text)?;
        if kind == Ride { self.ridden_without(name) } else { Ok(()) }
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
        self.replace(&to, fill)
    }
    /// The new file is complete before the old one goes.
    fn replace(&self, to: &Path, fill: impl FnOnce(&mut File) -> io::Result<()>) -> Result<(), String> {
        let (part, mut f) = self.stage_file().map_err(text)?;
        let written = fill(&mut f).and_then(|_| f.sync_all());
        drop(f);
        let done = written.and_then(|_| Self::place(&part, to));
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

    fn places_path(&self) -> PathBuf {
        self.root.join(OURS).join("places.csv")
    }
    /// The places that the rider has saved. That they cannot be read is something else than that there are none.
    pub fn places(&self) -> Result<Vec<Place>, String> {
        let mut b = Vec::new();
        match File::open(self.places_path()).and_then(|f| f.take(MAX_PLACES).read_to_end(&mut b)) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(text(e)),
            _ => Ok(saved::read(&String::from_utf8_lossy(&b))),
        }
    }
    /// Saves one, gives it another name, or deletes it. Returns those that there are now.
    pub fn keep_place(&self, at: Pt, name: Option<&str>) -> Result<Vec<Place>, String> {
        let mut l = self.places()?;
        if !saved::change(&mut l, at, name) {
            return Err(format!("there are {} places already", saved::MOST));
        }
        fs::create_dir_all(self.root.join(OURS)).map_err(text)?;
        self.replace(&self.places_path(), |f| f.write_all(saved::write(&l).as_bytes()))?;
        Ok(l)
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
            let half = power::HEAD.to_string() + &late.iter().map(|p| p.line()).collect::<String>();
            self.replace(&p, |f| f.write_all(half.as_bytes()))?;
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
        let mut s = Storage { total, free, regions, maps, routes, rides, stock, stock_maps: self.stock_maps(), version: self.version(), heights: self.height_squares(), job: self.job(), stock_rides: self.stock_rides().len(), letters: FACES.each_ref().map(|f| self.has_letters(f)), places: self.places().ok(), ..Storage::default() };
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

#[cfg(test)]
mod tests;
