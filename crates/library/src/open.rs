//! The files that are read again and again stay open, but only a few of them at once.
use super::*;

/// The map files that are open. All maps are in use at once, but only a few files may be open at a time, so they
/// are opened as they are needed and the one not used for longest is closed.
#[derive(Default)]
pub(super) struct Files {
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
pub(super) const OPEN_FILES: usize = 8;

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
    pub(super) fn change<T>(&self, p: &Path, f: impl FnOnce() -> io::Result<T>) -> io::Result<T> {
        let mut s = self.state.lock().unwrap();
        s.open.retain(|o| o.0 != p);
        *s.changed.entry(p.into()).or_default() += 1;
        s.changes += 1;
        f()
    }
    /// How often anything has been changed.
    pub(super) fn changes(&self) -> u32 {
        self.state.lock().unwrap().changes
    }
    #[cfg(test)]
    pub(super) fn open_now(&self) -> usize {
        self.state.lock().unwrap().open.len()
    }
}

pub(super) struct FileAt {
    files: Arc<Files>,
    path: PathBuf,
    version: u32,
}

impl FileAt {
    /// The file as it is now. It is opened when something of it is needed.
    pub(super) fn known(files: &Arc<Files>, path: PathBuf) -> Self {
        let version = files.state.lock().unwrap().version(&path);
        Self { files: files.clone(), path, version }
    }
    /// The file, and how long it is.
    pub(super) fn open(files: Arc<Files>, path: PathBuf) -> Result<(Self, u32), String> {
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
pub(super) struct DraftAt(pub(super) Mutex<File>);

impl ReadAt for DraftAt {
    fn read_at(&self, at: u32, buf: &mut [u8]) -> bool {
        let mut f = self.0.lock().unwrap();
        f.seek(SeekFrom::Start(at as u64)).and_then(|_| f.read_exact(buf)).is_ok()
    }
}
