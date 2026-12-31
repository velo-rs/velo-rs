//! The maps: a list of what is in each, so that not every file has to be opened at the start.
use super::*;

/// Where the stock firmware keeps its maps, and what they end in.
pub(super) const STOCK_MAPS: &str = "MAP";
const STOCK_EXT: &str = ".map";

/// What is known of a map file without opening it.
pub(super) struct Known {
    pub(super) bytes: u64,
    /// Where the map is in the file, how long it is, and how it begins; nothing for one that does not open.
    pub(super) map: Option<(u32, u32, Vec<u8>)>,
}

/// All map files. To open one takes 10 to 20 ms, and a country has hundreds; so what they begin with is kept in one small
/// file beside them. Every change goes through the library, which deletes that file before it touches a map: after a power cut in
/// between, all of them are looked at anew. In memory the catalogue follows every change, because to look through a folder of
/// hundreds takes time too.
#[derive(Default)]
pub(super) struct Catalogue {
    maps: BTreeMap<String, Known>,
    /// The state of the folder that it belongs to; `None` before it has been looked at.
    of: Option<u32>,
    /// The file is gone, because the maps are changing. The next look at them writes it again.
    gone: bool,
}
pub(super) const CATALOGUE: &str = "maps.idx";
const CATALOGUE_HEAD: &[u8; 5] = b"VIDX\x01";

impl Catalogue {
    /// One map after the other: several countries have more of them than fit into one piece of memory.
    fn write(&self, out: &mut impl Write) -> std::io::Result<()> {
        let (mut o, mut crc) = (Vec::from(*CATALOGUE_HEAD), 0);
        for (name, k) in &self.maps {
            // One that does not open today may do so after an update of the program.
            let Some((at, len, head)) = &k.map else { continue };
            put_string(&mut o, name);
            [k.bytes as u32, *at, *len, head.len() as u32].iter().for_each(|v| put_var(&mut o, *v));
            o.extend_from_slice(head);
            if o.len() > 4096 {
                crc = crc32_update(crc, &o);
                out.write_all(&o)?;
                o.clear();
            }
        }
        crc = crc32_update(crc, &o);
        out.write_all(&o)?;
        out.write_all(&crc.to_le_bytes())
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

impl Library {
    /// The names of all map files, out of the catalogue if that is as new as the folder.
    pub(super) fn map_names(&self) -> Vec<String> {
        let c = self.catalogue.lock().unwrap();
        if c.of == Some(self.version()) { c.maps.keys().cloned().collect() } else { self.names_there() }
    }
    fn catalogue_at(&self) -> PathBuf {
        self.root.join(OURS).join(CATALOGUE)
    }
    fn save_catalogue(&self, c: &mut Catalogue) {
        // Without it, everything is only slower.
        let _ = fs::File::create(self.catalogue_at()).and_then(|mut f| c.write(&mut f));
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
    pub(super) fn change_map<T>(&self, name: &str, p: &Path, now: Option<Known>, f: impl FnOnce() -> io::Result<T>) -> io::Result<T> {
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
    pub(super) fn known(&self, name: &str, k: &Known) -> Option<MapData<'static>> {
        let (at, len, head) = k.map.as_ref()?;
        let path = self.path(Map, name, Map.ext()).ok()?;
        let mut m = MapData::open_known(Box::new(FileAt::known(&self.files, path)), *at, *len, head).ok()?;
        m.name = name.into();
        Some(m)
    }
    /// Reads the table of contents of a map file.
    pub(super) fn parts(&self, name: &str) -> Result<(FileAt, Vec<([u8; 4], u32, u32)>), String> {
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
    pub(super) fn stock_maps(&self) -> Vec<(String, u64)> {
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
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_list_of_a_thousand_maps_is_written_in_small_pieces() {
        struct Pieces(Vec<u8>, usize);
        impl Write for Pieces {
            fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
                self.1 = self.1.max(b.len());
                self.0.extend_from_slice(b);
                Ok(b.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let known = |i: u32| Known { bytes: 1000 + i as u64, map: (i % 100 != 7).then(|| (48, i, vec![i as u8; 200])) };
        let c = Catalogue { maps: (0..1000).map(|i| (format!("Map {i:04}"), known(i))).collect(), ..Default::default() };
        let mut out = Pieces(vec![], 0);
        c.write(&mut out).unwrap();
        assert!(out.0.len() > 200_000 && out.1 < 8192, "{} in pieces of {}", out.0.len(), out.1);
        let back = Catalogue::decode(&out.0).unwrap();
        assert_eq!(back.len(), 990, "those that do not open are left out");
        assert!(back.iter().all(|(n, k)| k.bytes == c.maps[n].bytes && k.map == c.maps[n].map));
        out.0[100_000] ^= 1;
        assert!(Catalogue::decode(&out.0).is_none(), "a damaged one does not count");
    }
}
