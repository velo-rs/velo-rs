//! All maps of a region at once, out of one package that is read while it arrives.
//!
//! `Sorter` takes the bytes and picks the tiles that are needed; whoever converts them does that in between, on
//! several processors if there are any; `Keeper` writes the results into the same squares that single downloads make.
//! A square at the border of the region gets only what is in the region, and is marked as such: the neighbour's share is a
//! file of its own, and both are put together when the map is read.
//!
//! After every square it is written down where in the package the next one begins. So after an interruption, however long, the
//! package is asked for from there on.
use crate::{disk as fs, region_file, Draft, Kind, Library};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::io::{BufRead, BufReader, BufWriter, Read as _, Write as _};
use std::sync::Arc;
use velo_core::both_ways::{self, BothWays};
use velo_core::extras::Extras;
use velo_core::geo::Rect;
use velo_core::map::share;
use velo_core::online::{square_bounds, Download, Plan, TileId};
use velo_core::package::{Error, Package, PAGE};
use velo_core::places::{places, Read};
use velo_core::regions::Outline;
use velo_core::storage::{square_of, Job};
use velo_core::tops::{self, Tops};

/// Where the download of a region stands.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Record {
    /// Which edition of the package; the server's own mark for it.
    pub edition: String,
    /// The page at which the next square begins.
    pub page: u32,
    /// The date of the package, once all of it is here, or 0.
    pub done: u32,
    /// Squares older than this are fetched again: that is what an update is.
    pub since: u32,
}

/// The ending of the file with the record.
const RECORD: &str = "all";
/// What the packages lack, and is kept until the region is done.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kept {
    Tops,
    BothWays,
}
/// For the largest square of a city there has to be room before it is begun.
const ONE_SQUARE: u64 = 30 << 20;
pub const FULL: &str = "The storage is full";

impl Library {
    pub fn record(&self, id: &str) -> Record {
        let read = || {
            let t = fs::read_to_string(self.path(Kind::Region, &region_file(id), RECORD).ok()?).ok()?;
            let mut l = t.lines();
            Some(Record { page: l.next()?.parse().ok()?, done: l.next()?.parse().ok()?, since: l.next()?.parse().ok()?, edition: l.next()?.into() })
        };
        read().unwrap_or_default()
    }
    pub fn save_record(&self, id: &str, r: &Record) -> Result<(), String> {
        fs::create_dir_all(self.folder(Kind::Region)).map_err(crate::text)?;
        let edition: String = r.edition.chars().filter(|c| !c.is_control()).take(100).collect();
        fs::write(self.path(Kind::Region, &region_file(id), RECORD)?, format!("{}\n{}\n{}\n{edition}\n", r.page, r.done, r.since)).map_err(crate::text)
    }
    fn kept(&self, id: &str, what: Kept) -> Result<std::path::PathBuf, String> {
        self.path(Kind::Region, &region_file(id), if what == Kept::Tops { "tops" } else { "ways" })
    }
    /// Keeps something until the region is done. `fill` writes it.
    pub fn keep_with(&self, id: &str, what: Kept, fill: impl FnOnce(&mut fs::File) -> std::io::Result<()>) -> Result<(), String> {
        let p = self.kept(id, what)?;
        let r = fs::File::create(&p).and_then(|mut f| fill(&mut f));
        // Half of it would look like all of it.
        r.map_err(|e| {
            let _ = fs::remove_file(&p);
            crate::text(e)
        })
    }
    /// Keeps the answer of the server. `next` hands over some of it, and says whether that was not the end.
    pub fn keep(&self, id: &str, what: Kept, next: &mut dyn FnMut(&mut dyn FnMut(&[u8])) -> std::io::Result<bool>) -> Result<(), String> {
        self.keep_with(id, what, |f| {
            let mut out = BufWriter::with_capacity(16 << 10, f);
            let (mut ways, mut r, mut road) = (both_ways::Answer::default(), Ok(()), Vec::new());
            loop {
                let more = next(&mut |d| {
                    let mut write = |b: &[u8]| {
                        if r.is_ok() {
                            r = out.write_all(b);
                        }
                    };
                    match what {
                        Kept::Tops => write(d),
                        // Only its points: a tenth of what arrives.
                        Kept::BothWays => ways.feed(d, &mut |w| {
                            road.clear();
                            both_ways::put(&mut road, w);
                            write(&road);
                        }),
                    }
                })?;
                std::mem::replace(&mut r, Ok(()))?;
                if !more {
                    break;
                }
            }
            if what == Kept::BothWays {
                let whole = ways.end(&mut |w| {
                    road.clear();
                    both_ways::put(&mut road, w);
                    r = out.write_all(&road);
                });
                r?;
                if !whole {
                    return Err(std::io::Error::other("the answer is not complete"));
                }
            }
            out.flush()
        })
    }
    pub fn has_kept(&self, id: &str, what: Kept) -> bool {
        self.kept(id, what).is_ok_and(|p| p.exists())
    }
    /// What is kept for one square.
    pub(crate) fn extras(&self, id: &str, square: (u32, u32)) -> Extras {
        let b = square_bounds(square);
        let file = |what| self.kept(id, what).ok().and_then(|p| fs::File::open(p).ok()).map(|f| BufReader::with_capacity(16 << 10, f));
        let lines = file(Kept::Tops).into_iter().flat_map(|f| f.split(b'\n')).map_while(Result::ok);
        let tops = Tops::new(lines.filter_map(|l| tops::read(&String::from_utf8_lossy(&l))).filter(|t| b.contains(t.at)).collect());
        let (mut both_ways, mut road) = (BothWays::default(), Vec::new());
        if let Some(mut f) = file(Kept::BothWays) {
            while both_ways::get(&mut road, &mut |b| f.read_exact(b).is_ok()) {
                let mut r = Rect::EMPTY;
                road.iter().for_each(|p| r.add(*p));
                // Without memory for more, the rest of them stay one-way.
                if r.intersects(&b) && both_ways.add(&road).is_err() {
                    break;
                }
            }
        }
        Extras { tops, both_ways }
    }

    /// The squares of a region that are still to be fetched, and whether only its share of them. What is older than `since`
    /// counts as missing, except for a square at the border that is here as a whole: a share would be a step back.
    pub fn missing(&self, o: &Outline, since: u32) -> BTreeMap<(u32, u32), bool> {
        let mine = share(&o.id);
        let border = o.border();
        let mut here = BTreeSet::new();
        for m in self.open_all() {
            let Some((s, _)) = square_of(&m.name) else { continue };
            let new = m.date >= since;
            if if m.is_share() { m.share() == mine && new } else { m.unfinished() == 0 && (new || border.contains(&s)) } {
                here.insert(s);
            }
        }
        o.squares.iter().filter(|s| !here.contains(s)).map(|s| (*s, border.contains(s))).collect()
    }
    /// What to fetch: the squares that are not here, or for an update those that are here and older than `since`.
    pub fn wanted(&self, o: &Outline, update: bool, since: u32) -> BTreeMap<(u32, u32), bool> {
        let mut v = self.missing(o, if update { since } else { 0 });
        if update {
            let never = self.missing(o, 0);
            v.retain(|s, _| !never.contains_key(s));
        }
        v
    }
    /// Where a download or an update of a region begins, what there is to fetch, and whether it goes on where an interruption
    /// has left it.
    pub fn go_on(&self, o: &Outline, update: bool) -> Result<(Record, BTreeMap<(u32, u32), bool>, bool), String> {
        let old = self.record(&o.id);
        // An update that was not finished, and the rest of a download, are two different things.
        if old.done == 0 && old.page > 1 && (old.since > 0) == update {
            let missing = self.wanted(o, update, old.since);
            if !missing.is_empty() {
                return Ok((old, missing, true));
            }
            // The power went between the last square and the last word about it.
            self.all_here(&o.id, &old, old.since)?;
        }
        Ok((Record { edition: old.edition, page: 1, ..Record::default() }, self.wanted(o, update, 0), false))
    }
    /// Nothing is missing any more. What was kept goes first: old peaks would get into the next update.
    fn all_here(&self, id: &str, r: &Record, date: u32) -> Result<(), String> {
        self.drop_kept(id);
        self.save_record(id, &Record { done: date.max(1), page: 1, ..r.clone() })
    }
    pub fn drop_kept(&self, id: &str) {
        for p in [Kept::Tops, Kept::BothWays].into_iter().filter_map(|k| self.kept(id, k).ok()) {
            let _ = fs::remove_file(p);
        }
    }
    /// The number for a region's share of a square: the one it had, or the next.
    pub(crate) fn share_piece(&self, square: (u32, u32), mine: u32) -> u8 {
        let mut last = 0;
        for name in self.map_names() {
            let Some((_, piece)) = square_of(&name).filter(|q| q.0 == square) else { continue };
            if piece > 0 && self.open(&name).is_ok_and(|m| m.share() == mine) {
                return piece;
            }
            last = last.max(piece);
        }
        last + 1
    }
}

/// A tile on its way from the package to its square.
pub struct Piece {
    pub id: TileId,
    /// Where in the package to begin to get it again.
    pub page: u32,
    pub extras: Arc<Extras>,
    pub data: Vec<u8>,
}

/// If the end of a stretch comes too early for its last tile, so much more is read.
const MORE: u64 = 1 << 20;

/// Picks the tiles that are needed from a package, and says which bytes of it to fetch. Every square is in one piece in it.
pub struct Sorter {
    library: Arc<Library>,
    region: String,
    package: Package,
    /// Those still to come, and those that are through.
    squares: BTreeSet<(u32, u32)>,
    gone: BTreeSet<(u32, u32)>,
    extras: ((u32, u32), Arc<Extras>),
    /// The square of the last tile.
    now: Option<(u32, u32)>,
    size: u64,
    /// What there is to read, from and to, beginning with the one that is being read; and whether that has begun.
    stretches: VecDeque<(u64, u64)>,
    begun: bool,
    /// Whether anything of it was passed on.
    given: bool,
    /// All of the stretches together, and those that are through, in bytes.
    total: u64,
    past: u64,
    /// Whether the index told where the squares are.
    planned: bool,
    /// Tiles that came after their square had ended. There should be none.
    pub strays: usize,
    /// What to do when there is no memory for a tile.
    pub wait: velo_core::memory::Wait,
}
impl Sorter {
    /// For a package of `size` bytes, to be read from a page on to its end.
    pub fn new(library: Arc<Library>, region: &str, squares: impl Iterator<Item = (u32, u32)>, page: u32, size: u64) -> Self {
        let mut s = Self {
            library,
            region: region.into(),
            package: Package::default(),
            squares: squares.collect(),
            gone: BTreeSet::new(),
            extras: ((0, 0), Arc::default()),
            now: None,
            size,
            stretches: VecDeque::new(),
            begun: false,
            given: false,
            total: 0,
            past: 0,
            planned: false,
            strays: 0,
            wait: None,
        };
        s.read_all((page.max(1) as u64 - 1) * PAGE as u64);
        s
    }
    fn read_all(&mut self, from: u64) {
        self.plan([(from.min(self.size), self.size)].into());
    }
    fn plan(&mut self, v: VecDeque<(u64, u64)>) {
        self.total = v.iter().map(|s| s.1 - s.0).sum();
        (self.stretches, self.past, self.begun, self.given) = (v, 0, false, false);
    }
    /// Looks up in the package where the squares are, so that nothing else has to be read. `read` gets so many bytes from a
    /// place in it. If this is not understood, nothing changes.
    pub fn look_up(&mut self, read: Read) -> bool {
        let Some(v) = places(self.size, &self.squares, read) else { return false };
        self.plan(v.into_iter().map(|(a, z)| ((a as u64 - 1) * PAGE as u64, (z as u64 * PAGE as u64).min(self.size))).collect());
        self.planned = true;
        true
    }
    /// The bytes it needs next, from and to. `None` when all that is needed is through.
    pub fn stretch(&mut self) -> Option<(u64, u64)> {
        loop {
            if self.squares.is_empty() {
                return None;
            }
            let &(from, to) = self.stretches.front()?;
            if !self.begun {
                let seen = self.package.seen;
                self.package = Package::resume((from / PAGE as u64) as u32 + 1);
                (self.package.seen, self.package.wait) = (seen, self.wait);
                (self.begun, self.given) = (true, false);
            }
            let at = self.package.position();
            if at < to {
                return Some((at, to));
            }
            if !self.package.complete() && to < self.size {
                let more = (to + MORE).min(self.size);
                self.total += more - to;
                self.stretches[0].1 = more;
                continue;
            }
            // Nothing after it belongs to this square.
            if let Some(s) = self.now.take().filter(|s| self.squares.remove(s)) {
                self.gone.insert(s);
            }
            self.past += to - from;
            self.stretches.pop_front();
            self.begun = false;
        }
    }
    /// What is read of all that has to be, in bytes.
    pub fn progress(&self) -> (u64, u64) {
        let now = self.stretches.front().filter(|_| self.begun).map_or(0, |s| self.package.position().saturating_sub(s.0));
        (self.past + now, self.total)
    }
    /// Whether there was any tile in it.
    pub fn is_package(&self) -> bool {
        self.package.seen > 0
    }
    pub fn feed(&mut self, d: &[u8], each: &mut dyn FnMut(Piece)) -> Result<(), Error> {
        let Self { library, region, package, squares, gone, extras, now, strays, given, .. } = self;
        let id = |a: velo_core::package::At| TileId::at(a.z, a.x, a.y);
        let mut want = |a| {
            let Some(s) = id(a).map(|t| t.square()) else { return false };
            if *now != Some(s) {
                // The one before it is complete.
                if let Some(s) = now.filter(|s| squares.remove(s)) {
                    gone.insert(s);
                }
                *now = Some(s);
            }
            *strays += gone.contains(&s) as usize;
            squares.contains(&s)
        };
        package.feed(d, &mut want, &mut |a, page, data| {
            let Some(id) = id(a) else { return };
            if extras.0 != id.square() {
                *extras = (id.square(), Arc::new(library.extras(region, id.square())));
            }
            *given = true;
            each(Piece { id, page, extras: extras.1.clone(), data });
        })
    }
    /// After an error: if the index may be the reason, reads everything from the front.
    pub fn go_back(&mut self) -> bool {
        if !self.planned || self.given {
            return false;
        }
        self.planned = false;
        self.read_all(0);
        true
    }
}

/// The square being written.
struct Now<'l> {
    square: (u32, u32),
    share: bool,
    download: Download<Draft<'l>>,
}

pub struct Keeper<'l> {
    library: &'l Library,
    region: String,
    /// What a square is called that has no place in it.
    name: &'l str,
    /// Unix time of the data.
    date: u32,
    /// Those that are still to come.
    squares: BTreeMap<(u32, u32), bool>,
    pub record: Record,
    now: Option<Now<'l>>,
    /// Finished squares, and bytes written.
    pub done: usize,
    pub bytes: u64,
    /// This is a computer: see `Download::roomy`.
    pub roomy: bool,
    /// Tiles that came after their square was finished. There should be none.
    pub strays: usize,
}
impl<'l> Keeper<'l> {
    /// Goes on at `record.page`, which is 1 for a new one.
    pub fn new(library: &'l Library, o: &'l Outline, squares: BTreeMap<(u32, u32), bool>, record: Record, date: u32) -> Self {
        Self { library, region: o.id.clone(), name: &o.name, date, squares, record, now: None, done: 0, bytes: 0, roomy: false, strays: 0 }
    }

    /// Takes a tile: where it belongs, and what became of it.
    pub fn put(&mut self, id: TileId, page: u32, tile: (usize, Vec<u8>)) -> Result<(), String> {
        let square = id.square();
        if self.now.as_ref().is_none_or(|n| n.square != square) {
            self.close()?;
            let Some(share) = self.squares.remove(&square) else {
                // Every square is in one piece in the package. If one were not, the second piece would be lost.
                self.strays += 1;
                return Ok(());
            };
            if self.library.room() < ONE_SQUARE {
                return Err(FULL.into());
            }
            self.record.page = page;
            self.library.save_record(&self.region, &self.record)?;
            if self.done == 1 {
                // It gets on: so it may go on by itself again.
                if let Some(j) = self.library.job().filter(|j| j.tries > 1) {
                    self.library.save_job(Some(&Job { tries: 1, ..j }));
                }
            }
            let mut draft = self.library.create("new region")?;
            draft.or = self.name;
            let mut download = Download::new(draft, Plan::square(square), vec![], self.date).map_err(|_| FULL)?;
            download.roomy = self.roomy;
            download.part = Some(if share { velo_core::map::share(&self.region) } else { 0 });
            self.now = Some(Now { square, share, download });
        }
        let Some(n) = &mut self.now else { return Ok(()) };
        // The limit of single downloads does not count here.
        n.download.received = 0;
        n.download.put_converted(id, Some(tile)).map_err(|_| "Writing the map failed")?;
        if n.download.full { Err(FULL.into()) } else { Ok(()) }
    }

    /// Completes the square that is being written.
    fn close(&mut self) -> Result<(), String> {
        let Some(n) = self.now.take() else { return Ok(()) };
        if n.download.stored == 0 {
            return Ok(());
        }
        let (len, mut draft) = n.download.finish_with().map_err(|_| "Writing the map failed")?;
        let piece = if n.share { self.library.share_piece(n.square, share(&self.region)) } else { 0 };
        draft.checked = true;
        draft.finish_piece(None, piece)?;
        self.done += 1;
        self.bytes += len as u64;
        Ok(())
    }

    /// The package is at its end.
    pub fn finish(mut self) -> Result<(usize, u64), String> {
        self.close()?;
        self.library.all_here(&self.region, &self.record, self.date)?;
        Ok((self.done, self.bytes))
    }
}
