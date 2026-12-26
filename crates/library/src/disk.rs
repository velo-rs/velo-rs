//! The file system as the rest of this crate sees it. In the tests it follows the rules of the unit's chip instead of those of
//! the computer, and the power can go at any step.
#[cfg(not(test))]
pub use std::fs::*;
/// On the chip a file never takes the place of another one. In the simulator, on a computer, it would.
#[cfg(not(any(test, target_os = "espidf")))]
pub fn rename(from: impl AsRef<std::path::Path>, to: impl AsRef<std::path::Path>) -> std::io::Result<()> {
    if to.as_ref().exists() {
        return Err(std::io::ErrorKind::AlreadyExists.into());
    }
    std::fs::rename(from, to)
}
#[cfg(test)]
pub use fat::*;

#[cfg(test)]
pub mod fat {
    use std::cell::RefCell;
    pub use std::fs::{read_dir, DirEntry, Metadata};
    use std::fs as real;
    use std::io::{self, Read, Seek, SeekFrom, Write};
    use std::path::{Path, PathBuf};
    use std::sync::Mutex;

    /// What has become of the step at which the power goes, and of everything that was not safe yet.
    #[derive(Clone, Copy, PartialEq, Debug)]
    pub enum Rest {
        Nothing,
        Half,
        All,
    }
    #[derive(Default)]
    struct Power {
        /// It goes after so many more steps.
        left: Option<(usize, Option<Rest>)>,
        gone: bool,
        no_reading: bool,
        /// What was done since, if somebody wants to know: `true` for writing into a file that is open.
        seen: Option<Vec<bool>>,
        /// Files with bytes that a cut may take away again, and how long they are for certain.
        loose: Vec<(PathBuf, u64)>,
    }
    thread_local!(static POWER: RefCell<Power> = RefCell::default());
    /// FAT does not notice when a file is deleted or renamed that somebody still reads. It must not happen.
    static OPEN: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

    /// The power goes at the step with this number, counted from now on.
    pub fn cut_after(steps: usize, rest: Rest) {
        POWER.with_borrow_mut(|p| *p = Power { left: Some((steps, Some(rest))), ..Power::default() });
    }
    /// The steps that this takes.
    pub fn steps_of(doing: impl FnOnce()) -> Vec<bool> {
        POWER.with_borrow_mut(|p| *p = Power { left: Some((usize::MAX, None)), seen: Some(vec![]), ..Power::default() });
        doing();
        POWER.with_borrow_mut(std::mem::take).seen.unwrap()
    }
    /// Nothing can be read for a while.
    pub fn hard_to_read(on: bool) {
        POWER.with_borrow_mut(|p| p.no_reading = on);
    }
    pub fn is_off() -> bool {
        POWER.with_borrow(|p| p.gone)
    }
    /// The power is back. Whether it had been gone.
    pub fn restart() -> bool {
        POWER.with_borrow_mut(|p| std::mem::take(p).gone)
    }
    fn off() -> io::Error {
        io::Error::other("the power is gone")
    }
    fn alive() -> io::Result<()> {
        if POWER.with_borrow(|p| p.gone) { Err(off()) } else { Ok(()) }
    }
    /// One change of the chip. `Rest` says how much of it still happens if the power goes with it.
    fn step(write: bool, change: impl FnOnce(Rest) -> io::Result<()>) -> io::Result<()> {
        alive()?;
        POWER.with_borrow_mut(|p| p.seen.iter_mut().for_each(|s| s.push(write)));
        let cut = POWER.with_borrow_mut(|p| match &mut p.left {
            Some((0, rest)) => rest.take(),
            Some((n, _)) => {
                *n -= 1;
                None
            }
            None => None,
        });
        let Some(rest) = cut else { return change(Rest::All) };
        let _ = change(rest);
        POWER.with_borrow_mut(|p| {
            p.gone = true;
            for (path, safe) in p.loose.drain(..) {
                let Ok(f) = real::File::options().write(true).open(path) else { continue };
                let len = f.metadata().unwrap().len();
                if len > safe {
                    f.set_len(match rest {
                        Rest::Nothing => safe,
                        Rest::Half => safe + (len - safe) / 2,
                        Rest::All => len,
                    })
                    .unwrap();
                }
            }
        });
        Err(off())
    }
    /// The file that FAT takes for the one of this name: large and small letters are the same to it.
    fn found(p: &Path) -> PathBuf {
        let small = |n: &std::ffi::OsStr| n.to_string_lossy().to_lowercase();
        let (Some(name), Some(folder), false) = (p.file_name(), p.parent(), p.exists()) else { return p.into() };
        let like = real::read_dir(folder).into_iter().flatten().flatten().find(|e| small(&e.file_name()) == small(name));
        like.map_or(p.into(), |e| e.path())
    }
    /// The unit has only so many files open at a time.
    fn one_more(p: &Path) -> io::Result<()> {
        let chip: PathBuf = p.components().take_while(|c| c.as_os_str() != crate::OURS).collect();
        let n = OPEN.lock().unwrap().iter().filter(|o| o.starts_with(&chip)).count();
        if n < crate::OPEN_AT_ONCE { Ok(()) } else { Err(io::Error::other("too many open files")) }
    }
    fn nobody_reads(p: &Path) {
        assert!(!OPEN.lock().unwrap().iter().any(|o| o == p), "{} is still open", p.display());
    }

    pub fn metadata(p: impl AsRef<Path>) -> io::Result<Metadata> {
        alive()?;
        real::metadata(found(p.as_ref()))
    }
    pub fn read(p: impl AsRef<Path>) -> io::Result<Vec<u8>> {
        alive()?;
        real::read(found(p.as_ref()))
    }
    pub fn read_to_string(p: impl AsRef<Path>) -> io::Result<String> {
        alive()?;
        real::read_to_string(found(p.as_ref()))
    }
    pub fn create_dir_all(p: impl AsRef<Path>) -> io::Result<()> {
        if p.as_ref().is_dir() {
            return alive();
        }
        step(false, |r| if r == Rest::Nothing { Ok(()) } else { real::create_dir_all(p) })
    }
    pub fn remove_dir_all(p: impl AsRef<Path>) -> io::Result<()> {
        real::remove_dir_all(p)
    }
    pub fn remove_file(p: impl AsRef<Path>) -> io::Result<()> {
        alive()?;
        let p = found(p.as_ref());
        real::metadata(&p)?;
        nobody_reads(&p);
        step(false, |r| if r == Rest::Nothing { Ok(()) } else { real::remove_file(p) })
    }
    /// Does not replace what is there.
    pub fn rename(a: impl AsRef<Path>, b: impl AsRef<Path>) -> io::Result<()> {
        alive()?;
        let (a, to) = (found(a.as_ref()), b.as_ref());
        real::metadata(&a)?;
        let there = found(to);
        if there.exists() && there != a {
            return Err(io::ErrorKind::AlreadyExists.into());
        }
        nobody_reads(&a);
        step(false, |r| if r == Rest::Nothing { Ok(()) } else { real::rename(a, to) })
    }
    pub fn write(p: impl AsRef<Path>, d: impl AsRef<[u8]>) -> io::Result<()> {
        File::create(p)?.write_all(d.as_ref())
    }

    #[derive(Clone, Default)]
    pub struct OpenOptions {
        real: Option<real::OpenOptions>,
        create: bool,
        truncate: bool,
        writes: bool,
    }
    impl OpenOptions {
        pub fn new() -> Self {
            Self { real: Some(real::OpenOptions::new()), ..Self::default() }
        }
        fn set(&mut self, f: impl FnOnce(&mut real::OpenOptions)) -> &mut Self {
            f(self.real.as_mut().unwrap());
            self
        }
        pub fn read(&mut self, on: bool) -> &mut Self {
            self.set(|o| _ = o.read(on))
        }
        pub fn write(&mut self, on: bool) -> &mut Self {
            self.writes |= on;
            self.set(|o| _ = o.write(on))
        }
        pub fn append(&mut self, on: bool) -> &mut Self {
            self.writes |= on;
            self.set(|o| _ = o.append(on))
        }
        pub fn truncate(&mut self, on: bool) -> &mut Self {
            self.truncate = on;
            self.set(|o| _ = o.truncate(on))
        }
        pub fn create(&mut self, on: bool) -> &mut Self {
            self.create |= on;
            self.set(|o| _ = o.create(on))
        }
        pub fn create_new(&mut self, on: bool) -> &mut Self {
            self.create |= on;
            self.set(|o| _ = o.create_new(on))
        }
        pub fn open(&self, p: impl AsRef<Path>) -> io::Result<File> {
            alive()?;
            one_more(p.as_ref())?;
            let path = found(p.as_ref());
            let len = real::metadata(&path).ok().map(|m| m.len());
            let options = self.real.as_ref().unwrap();
            let f = if self.truncate && len.is_some_and(|n| n > 0) || self.create && len.is_none() {
                let mut opened = None;
                step(false, |r| {
                    if r != Rest::Nothing {
                        opened = Some(options.open(&path)?);
                    }
                    Ok(())
                })?;
                opened.unwrap()
            } else {
                options.open(&path)?
            };
            if self.writes {
                let safe = f.metadata()?.len();
                POWER.with_borrow_mut(|p| if p.left.is_some() { p.loose.push((path.clone(), safe)) });
            }
            OPEN.lock().unwrap().push(path.clone());
            Ok(File { f, path, writes: self.writes })
        }
    }

    pub struct File {
        f: real::File,
        path: PathBuf,
        writes: bool,
    }
    impl File {
        pub fn open(p: impl AsRef<Path>) -> io::Result<Self> {
            OpenOptions::new().read(true).open(p)
        }
        pub fn create(p: impl AsRef<Path>) -> io::Result<Self> {
            OpenOptions::new().write(true).create(true).truncate(true).open(p)
        }
        pub fn options() -> OpenOptions {
            OpenOptions::new()
        }
        pub fn metadata(&self) -> io::Result<Metadata> {
            alive()?;
            self.f.metadata()
        }
        pub fn sync_all(&self) -> io::Result<()> {
            step(false, |r| {
                if r == Rest::All {
                    let len = self.f.metadata()?.len();
                    POWER.with_borrow_mut(|p| p.loose.iter_mut().filter(|l| l.0 == self.path).for_each(|l| l.1 = len));
                }
                Ok(())
            })
        }
    }
    impl Drop for File {
        fn drop(&mut self) {
            let mut open = OPEN.lock().unwrap();
            if let Some(i) = open.iter().position(|o| *o == self.path) {
                open.swap_remove(i);
            }
            drop(open);
            // To close it makes it safe as well.
            if self.writes && POWER.with_borrow(|p| p.left.is_some() && !p.gone) && self.sync_all().is_ok() {
                POWER.with_borrow_mut(|p| p.loose.retain(|l| l.0 != self.path));
            }
        }
    }
    impl Read for File {
        fn read(&mut self, b: &mut [u8]) -> io::Result<usize> {
            alive()?;
            if POWER.with_borrow(|p| p.no_reading) {
                return Err(io::Error::other("a loose contact"));
            }
            self.f.read(b)
        }
    }
    impl Seek for File {
        fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
            alive()?;
            self.f.seek(to)
        }
    }
    impl Write for File {
        fn write(&mut self, b: &[u8]) -> io::Result<usize> {
            step(true, |r| self.f.write_all(&b[..if r == Rest::Half { b.len() / 2 } else { b.len() }]))?;
            Ok(b.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
}
