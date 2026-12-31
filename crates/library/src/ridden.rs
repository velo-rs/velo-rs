//! The files with the roads that were ridden (see `velo_core::ridden`). They are made of the rides on the storage, one ride at
//! a time, and can be made anew at any time.
use super::*;
use velo_core::ridden::{squares_of, Sheet as Roads, Square};

/// The rides that are in them already.
const ADDED: &str = "ridden.txt";
/// Enough for a day in the saddle with a point each few metres; of a longer ride there are fewer.
const POINTS: usize = 20_000;

impl Library {
    fn added(&self) -> Vec<String> {
        fs::read_to_string(self.root.join(OURS).join(ADDED)).unwrap_or_default().lines().map(String::from).collect()
    }
    /// All of them, to be read as they are needed.
    pub fn ridden(&self) -> Vec<Roads<'static>> {
        let sheet = |n: String| Some(Roads::new(square_of(&format!(" {n}"))?.0, Box::new(FileAt::known(&self.files, self.path(Ridden, &n, Ridden.ext()).ok()?))));
        self.names(Ridden).into_iter().filter_map(sheet).collect()
    }
    /// The list goes last: if this is interrupted, it still has the ride that is gone, and the rest follows with the next one.
    fn forget_ridden(&self) -> Result<(), String> {
        for n in self.names(Ridden) {
            let p = self.path(Ridden, &n, Ridden.ext())?;
            self.files.change(&p, || fs::remove_file(&p)).map_err(text)?;
        }
        Self::gone(&self.root.join(OURS).join(ADDED))
    }
    /// A ride is deleted: nothing may show any more where it went. The others are added again, one after the other.
    pub(super) fn ridden_without(&self, ride: &str) -> Result<(), String> {
        if self.added().iter().any(|n| n == ride) { self.forget_ridden() } else { Ok(()) }
    }

    /// Adds the roads of the latest ride that is not in them. Returns how many are left, and whether there is anything new.
    pub fn add_ridden(&self) -> Result<(usize, bool), String> {
        let (rides, mut added) = (self.names(Ride), self.added());
        let mut new = false;
        // Somebody has deleted a ride with a computer, or the list.
        if added.iter().any(|n| !rides.contains(n)) || added.is_empty() && !self.names(Ridden).is_empty() {
            self.forget_ridden()?;
            (added, new) = (vec![], true);
        }
        let mut open = rides.into_iter().filter(|n| !added.contains(n));
        let Some(ride) = open.next_back() else { return Ok((0, new)) };
        // One that cannot be read has no roads.
        if let Ok(s) = self.story(&ride, POINTS) {
            let pts = s.ridden.pts;
            for square in squares_of(&pts) {
                new |= self.add_to_square(square, &pts)?;
            }
        }
        let mut list = File::options().create(true).append(true).open(self.root.join(OURS).join(ADDED)).map_err(text)?;
        writeln!(list, "{ride}").and_then(|_| list.sync_all()).map_err(text)?;
        Ok((open.count(), new))
    }
    fn add_to_square(&self, square: (u32, u32), ride: &[Pt]) -> Result<bool, String> {
        let no_room = |_: velo_core::memory::NoRoom| NO_ROOM.to_string();
        let to = self.path(Ridden, &height_name(square), Ridden.ext())?;
        let old = to.exists().then(|| FileAt::known(&self.files, to.clone()));
        let mut s = Square::open(square, old.as_ref().map(|f| f as &dyn ReadAt)).map_err(no_room)?;
        let before = s.size();
        s.add(ride).map_err(no_room)?;
        if s.size() == before {
            return Ok(false);
        }
        if s.size() as u64 > self.room() {
            return Err("the storage is full".into());
        }
        fs::create_dir_all(self.folder(Ridden)).map_err(text)?;
        let (part, mut f) = self.stage_file().map_err(text)?;
        let written = s.write(|b| f.write_all(b)).map_err(no_room).and_then(|r| r.and_then(|_| f.sync_all()).map_err(text));
        drop(f);
        let done = written.and_then(|_| self.files.change(&to, || Self::place(&part, &to)).map_err(text));
        if done.is_err() {
            let _ = fs::remove_file(&part);
        }
        done.map(|_| true)
    }
}
