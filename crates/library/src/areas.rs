//! Countries and regions with their outlines, and the heights of the terrain.
use super::*;

/// The name of the list of all regions, next to the outlines.
const REGION_LIST: &str = "list";

/// The download of a region that is going on, so that it goes on after a restart.
const JOB: &str = "job.txt";

/// "9-264-181": the end of the name of its maps.
pub(super) fn height_name(s: (u32, u32)) -> String {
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

/// Some regions have names like "us/california".
pub(super) fn region_file(id: &str) -> String {
    format!("r-{}", id.replace('/', "+"))
}

impl Library {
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
        Some(Sheet::new(square_of(&format!(" {name}"))?.0, Box::new(FileAt::known(&self.files, path))))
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
            return Err("this is not an elevation file".into());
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
            heights::square_of(&head, len as u32).ok_or("this is not an elevation file".to_string())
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
    pub(super) fn regions(&self, maps: &[MapFile]) -> Vec<RegionFile> {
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
}
