//! The log of the ride that is going on, and the rides that were saved.
use velo_core::say;
use super::*;

/// A ride that is over and not a file yet. Behind this stands how many seconds the clock was ahead of UTC.
pub(super) const ENDED: &str = "ended";

/// Where the stock firmware keeps its rides, and which of them have been copied.
pub(super) const STOCK_RIDES: &str = "FITS/FIT";
const TAKEN: &str = "taken.txt";

/// The totals of rides that other programs have written.
pub(super) const RIDE_INDEX: &str = "rides.txt";

/// "2026-07-14 09.31", in the rider's own time. A name that sorts by itself, without a colon, which FAT refuses.
fn ride_name(start: u32, ahead: i32) -> String {
    let t = (start as i64 + ahead as i64).max(0) as u32;
    let (d, m, y) = velo_core::online::calendar(t);
    format!("{y}-{m:02}-{d:02} {:02}.{:02}", t / 3600 % 24, t / 60 % 60)
}

impl Library {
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
    pub(super) fn gone(p: &Path) -> Result<(), String> {
        fs::remove_file(p).or_else(|e| if e.kind() == io::ErrorKind::NotFound { Ok(()) } else { Err(text(e)) })
    }
    /// Makes a file of the ride in a log. The log goes only once the file is safe.
    fn save_log(&self, log: &Path, ahead: i32) -> Result<Option<String>, String> {
        let l = Self::read_ride_log(log).map_err(|e| say!("Could not read the ride log: {}", e))?;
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
    /// The same for the ride that is going on. It is small and cannot be had again, so it may use what the rest leaves free.
    /// If nobody knows how much that is, it is worth a try.
    pub(super) fn ride_room(&self) -> u64 {
        (self.space)(&self.root).map_or(u64::MAX, |(_, free)| free.saturating_sub(1 << 20))
    }
}
