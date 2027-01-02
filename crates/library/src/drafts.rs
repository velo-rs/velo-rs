//! Files that are still being written. They get their place only when they are complete.
use super::*;

/// A file with letters while it arrives. It gets its place only if it is the right one, and else leaves nothing.
pub struct NewLetters<'l> {
    library: &'l Library,
    face: &'l Face,
    file: Option<File>,
    path: PathBuf,
    check: Check,
}

impl crate::letters::Taker for NewLetters<'_> {
    fn bytes(&self) -> u32 {
        self.check.bytes
    }
    fn put(&mut self, d: &[u8]) -> Result<(), String> {
        if d.len() as u64 + self.check.bytes as u64 > self.face.bytes as u64 {
            return Err("The file is larger than it should be".into());
        }
        self.file.as_mut().ok_or("already finished")?.write_all(d).map_err(text)?;
        self.check.add(d);
        Ok(())
    }
    fn begin_anew(&mut self) -> Result<(), String> {
        drop(self.file.take().ok_or("already finished")?);
        self.file = Some(File::create(&self.path).map_err(text)?);
        self.check = Check::default();
        Ok(())
    }
}
impl NewLetters<'_> {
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

impl Library {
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
        // What was drawn from them goes first: without them it would be of no use.
        let drawn = self.path(Letters, Hanzi::FILE, Letters.ext())?;
        if fs::metadata(drawn).is_ok() {
            self.delete(Letters, Hanzi::FILE)?;
        }
        faces.iter().filter(|f| self.has_letters(f)).try_for_each(|f| self.delete(Letters, f.file))
    }
    /// The Chinese characters of the screens. They are drawn once from the file with the letters, and then have their own.
    /// Where that cannot be written, they are drawn again the next time.
    pub fn hanzi(&self, face: &Face) -> Option<Hanzi> {
        let to = self.path(Letters, Hanzi::FILE, Letters.ext()).ok()?;
        let mut font = self.letter_file(face)?;
        let mut d = Vec::new();
        if let Ok(mut f) = File::open(&to) {
            let len = f.metadata().map_or(0, |m| m.len().min(Hanzi::MOST)) as usize;
            velo_core::memory::exactly(&mut d, len).ok()?;
            d.resize(len, 0);
            let _ = f.read_exact(&mut d);
        }
        Hanzi::from_file(d).or_else(|| {
            let h = Hanzi::draw(&mut font)?;
            let _ = self.files.change(&to, || self.replace(&to, |f| f.write_all(h.file())).map_err(io::Error::other));
            Some(h)
        })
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
}
