//! What there is on the storage chip, for the pages on the screen and in the browser.
use alloc::{collections::BTreeSet, format, string::String, vec::Vec};

#[derive(Clone, Debug, PartialEq, Default)]
pub struct MapFile {
    /// Which region's share of its square it is; 0 for a map that has all of its area.
    pub share: u32,
    pub name: String,
    pub bytes: u64,
    /// Width and height; zero if the file does not open.
    pub km: (f32, f32),
    /// Date of the map data, Unix time.
    pub date: u32,
    /// For a square of the world's grid: which one.
    pub square: Option<(u32, u32)>,
    /// How many tiles it has, if the download was not completed.
    pub part: u32,
}
impl MapFile {
    /// The name without what only the unit needs to know.
    pub fn title(&self) -> &str {
        match self.square {
            Some(_) => self.name.rsplit_once(' ').map_or(&self.name, |n| n.0),
            None => &self.name,
        }
    }
}

/// Squares are recognised by the end of their names: "Annecy 9-264-182". One that took more than one download
/// has further files, with a letter from "b" on behind that.
pub fn square_name(place: &str, (x, y): (u32, u32), piece: u8) -> String {
    let letter = if piece == 0 { String::new() } else { String::from((b'a' + piece.min(25)) as char) };
    format!("{place} {}-{x}-{y}{letter}", crate::online::SQUARE_ZOOM)
}
/// The square, and which piece of it.
pub fn square_of(name: &str) -> Option<((u32, u32), u8)> {
    let code = name.rsplit_once(' ')?.1;
    let bare = code.trim_end_matches(|c: char| c.is_ascii_lowercase());
    let piece = match code.as_bytes().get(bare.len()..)? {
        [] => 0,
        [c @ b'b'..=b'z'] => c - b'a',
        _ => return None,
    };
    let mut p = bare.split('-');
    let n = |t: Option<&str>| t.filter(|t| t.len() < 5).and_then(|t| t.parse::<u32>().ok());
    let (z, x, y) = (n(p.next())?, n(p.next())?, n(p.next())?);
    let end = 1 << crate::online::SQUARE_ZOOM;
    (z == crate::online::SQUARE_ZOOM as u32 && x < end && y < end && p.next().is_none()).then_some(((x, y), piece))
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct RouteFile {
    pub name: String,
    pub km: f32,
    /// Metres of climbing, if it has heights.
    pub climb: Option<f32>,
}

/// A ride that is over, as a FIT file.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct RideFile {
    pub name: String,
    pub bytes: u64,
    /// Unix time.
    pub start: u32,
    pub metres: f32,
    pub moving_ms: u32,
    pub climbed: f32,
}

/// So much stays free on the storage chip: the stock firmware needs room for its rides.
pub const KEEP_FREE: u64 = 200 << 20;

/// A country or region whose outline has been fetched before.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct RegionFile {
    pub id: String,
    pub name: String,
    pub squares: Vec<(u32, u32)>,
    /// The shares (`map::share`) of the regions that lie in it: what they have of a square, it has too.
    pub within: Vec<u32>,
    /// A country that comes region by region: how many of them are here with all their squares, and how many there are.
    pub parts: (u32, u32),
}

/// What is here of a region. Worked out once for each look at the storage: with hundreds of maps it takes too long to be
/// done for every picture.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Sum {
    /// Squares with a map, and the size and the oldest date of these maps.
    pub here: usize,
    pub bytes: u64,
    pub oldest: u32,
    pub complete: bool,
    /// So many bytes become free when it is deleted.
    pub goes: u64,
}
/// Among regions to delete, this stands for the maps that belong to no region on the list.
pub const SINGLE: &str = "";

/// A folder of the stock firmware. We only look at its size.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Folder {
    pub name: String,
    pub bytes: u64,
    pub files: u32,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Storage {
    pub total: u64,
    pub free: u64,
    pub maps: Vec<MapFile>,
    pub routes: Vec<RouteFile>,
    /// The latest first.
    pub rides: Vec<RideFile>,
    pub regions: Vec<RegionFile>,
    pub stock: Vec<Folder>,
    /// The stock firmware's own maps: file name and size. The only files of its that can be deleted.
    pub stock_maps: Vec<(String, u64)>,
    /// Changes whenever a map file does.
    pub version: u32,
    /// The squares of which the heights are here.
    pub heights: Vec<(u32, u32)>,
    pub job: Option<Job>,
    /// Rides of the stock firmware that have not been copied yet.
    pub stock_rides: usize,
    /// One for each region; see `sum_up`.
    pub sums: Vec<Sum>,
    /// How many squares have a map but no heights.
    pub bare: usize,
    /// Which of the files with more letters are here (see `letters::FACES`).
    pub letters: [bool; 2],
    /// The rider's own places, or `None` if they cannot be read: then nothing may be written over them.
    pub places: Option<Vec<crate::saved::Place>>,
}
/// The download of all of a region, as it is written down: it goes on after a restart.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Job {
    pub id: String,
    /// Only what is here, if there is something newer.
    pub update: bool,
    /// How often it was begun without getting any further.
    pub tries: u32,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SquareState {
    Missing,
    /// So many of its tiles are here.
    Part(u32),
    Here,
}
impl Storage {
    /// The files of a square, the first piece first.
    pub fn square(&self, s: (u32, u32)) -> Vec<&MapFile> {
        let mut v: Vec<&MapFile> = self.maps.iter().filter(|m| m.square == Some(s)).collect();
        v.sort_by_key(|m| square_of(&m.name).map_or(0, |q| q.1));
        v
    }
    pub fn square_state(&self, s: (u32, u32)) -> SquareState {
        let v = self.square(s);
        match v.iter().rev().find(|m| m.share == 0) {
            None if v.is_empty() => SquareState::Missing,
            Some(m) if m.part > 0 => SquareState::Part(m.part),
            _ => SquareState::Here,
        }
    }
    /// Whether a map belongs to what is here of a region: one with all of its area, the region's share of a square at its
    /// border, or the share of a region that lies in it.
    fn is_of<'a>(&'a self, region: &str) -> impl Fn(&MapFile) -> bool + 'a {
        let (mine, r) = (crate::map::share(region), self.regions.iter().find(|r| r.id == region));
        move |m| m.share == 0 || m.share == mine || r.is_some_and(|r| r.within.contains(&m.share))
    }
    /// Which of a region's squares have a map, at least of some of its regions.
    pub fn here(&self, region: &str, squares: &[(u32, u32)]) -> BTreeSet<(u32, u32)> {
        let of = self.is_of(region);
        let here: BTreeSet<(u32, u32)> = self.maps.iter().filter(|m| m.part == 0 && of(m)).filter_map(|m| m.square).collect();
        squares.iter().copied().filter(|q| here.contains(q)).collect()
    }
    /// Whether nothing of it is missing. A square between two regions of a country may have only one side.
    pub fn complete(&self, region: &str, squares: &[(u32, u32)]) -> bool {
        match self.regions.iter().find(|r| r.id == region).map(|r| r.parts) {
            Some((here, all)) if all > 0 => here == all,
            _ => !squares.is_empty() && self.here(region, squares).len() == squares.len(),
        }
    }
    /// The size and the oldest date of the maps of a region.
    pub fn weight(&self, region: &str, squares: &[(u32, u32)]) -> (u64, u32) {
        let (of, squares) = (self.is_of(region), squares.iter().collect::<BTreeSet<_>>());
        let v = self.maps.iter().filter(|m| of(m) && m.square.is_some_and(|q| squares.contains(&q)));
        v.fold((0, u32::MAX), |(b, d), m| (b + m.bytes, d.min(m.date)))
    }
    /// These regions, and those on the list that lie in them.
    pub fn with_inner<'a>(&'a self, ids: &'a [String]) -> impl Iterator<Item = &'a RegionFile> {
        let named = |r: &RegionFile| ids.contains(&r.id);
        let inner: BTreeSet<u32> = self.regions.iter().filter(|r| named(r)).flat_map(|r| r.within.iter().copied()).collect();
        self.regions.iter().filter(move |r| named(r) || inner.contains(&crate::map::share(&r.id)))
    }
    /// The maps that go when these regions are deleted, with all that lies in them: their squares, except those that another
    /// region on the list needs as well.
    pub fn only_of(&self, ids: &[String]) -> Vec<&MapFile> {
        let set: Vec<&RegionFile> = self.with_inner(ids).collect();
        let and_single = ids.iter().any(|i| i == SINGLE);
        if and_single && set.len() == self.regions.len() {
            return self.maps.iter().collect();
        }
        // Also of what lies in them but was taken off the list.
        let shares: BTreeSet<u32> = set.iter().flat_map(|r| r.within.iter().copied().chain([crate::map::share(&r.id)])).collect();
        let squares: BTreeSet<(u32, u32)> = set.iter().flat_map(|r| r.squares.iter().copied()).collect();
        // A country that comes region by region has no maps of its own: it does not hold on to those of its regions.
        let holds = |r: &&RegionFile| r.parts.1 == 0 && !shares.contains(&crate::map::share(&r.id));
        let others: BTreeSet<(u32, u32)> = self.regions.iter().filter(holds).flat_map(|o| o.squares.iter().copied()).collect();
        let single: BTreeSet<&str> = if and_single { self.single().map(|m| m.name.as_str()).collect() } else { BTreeSet::new() };
        let goes = |m: &&MapFile| match m.square {
            _ if single.contains(m.name.as_str()) => true,
            Some(_) if m.share != 0 => shares.contains(&m.share),
            Some(s) => squares.contains(&s) && !others.contains(&s),
            None => false,
        };
        self.maps.iter().filter(goes).collect()
    }
    /// The maps that belong to no region on the list.
    pub fn single(&self) -> impl Iterator<Item = &MapFile> {
        let listed: BTreeSet<(u32, u32)> = self.regions.iter().flat_map(|r| r.squares.iter().copied()).collect();
        let shares: BTreeSet<u32> = self.regions.iter().flat_map(|r| r.within.iter().copied().chain([crate::map::share(&r.id)])).collect();
        self.maps.iter().filter(move |m| m.square.is_none_or(|q| if m.share != 0 { !shares.contains(&m.share) } else { !listed.contains(&q) }))
    }
    /// What is here of a region on the list.
    pub fn sum(&self, id: &str) -> Option<&Sum> {
        self.sums.get(self.regions.iter().position(|r| r.id == id)?)
    }
    /// Works out `sums` and `bare`.
    pub fn sum_up(&mut self) {
        let one = |r: &RegionFile| {
            let ((bytes, oldest), here) = (self.weight(&r.id, &r.squares), self.here(&r.id, &r.squares).len());
            let goes = self.only_of(core::slice::from_ref(&r.id)).iter().map(|m| m.bytes).sum();
            Sum { here, bytes, oldest, complete: self.complete(&r.id, &r.squares), goes }
        };
        self.sums = self.regions.iter().map(one).collect();
        let high: BTreeSet<&(u32, u32)> = self.heights.iter().collect();
        self.bare = self.maps.iter().filter_map(|m| m.square).filter(|s| !high.contains(s)).collect::<BTreeSet<_>>().len();
    }
    /// The same, for the list of a region: what another region has of a square at the border does not count.
    pub fn square_state_in(&self, region: &str, s: (u32, u32)) -> SquareState {
        let of = self.is_of(region);
        match self.square_state(s) {
            SquareState::Here if !self.square(s).iter().any(|m| of(m)) => SquareState::Missing,
            state => state,
        }
    }
}
