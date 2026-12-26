//! Many files in one go, from a computer to the unit. With a connection for each of eight hundred files, and each written down
//! in the odd pieces in which it arrived, the way took longer than the files are worth.
use crate::{text, Library};
use std::io::{Read, Write};

/// What a file is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum What {
    Map = 1,
    Heights,
    /// The outline of a region. Its name is "DATE&EDITION" of the package that the squares were made of.
    Region,
}
const MARK: [u8; 2] = *b"VP";
/// What stands before each file, without its name.
const HEAD: usize = 10;
/// So much goes to the chip at once: whole blocks of it.
pub const BLOCK: usize = 32 << 10;
/// More than an outline has.
const MOST: u64 = 1 << 20;
/// Whoever sends tries again when it hears this.
pub const BROKEN: &str = "it did not arrive completely";

pub fn head(what: What, name: &str, len: u32) -> Vec<u8> {
    let mut v = Vec::with_capacity(HEAD + name.len());
    v.extend(MARK);
    v.extend([what as u8, 0]);
    v.extend((name.len() as u16).to_le_bytes());
    v.extend(len.to_le_bytes());
    v.extend(name.as_bytes());
    v
}

/// Counts what goes through.
struct Counted<'a> {
    from: &'a mut dyn Read,
    done: u64,
    each: &'a mut dyn FnMut(u64),
}
impl Read for Counted<'_> {
    fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> {
        let n = self.from.read(b)?;
        self.done += n as u64;
        (self.each)(self.done);
        Ok(n)
    }
}

impl Library {
    /// Takes a map as it is, from a computer or a browser.
    pub fn take_map(&self, name: &str, from: &mut dyn Read, len: u64) -> Result<String, String> {
        let mut d = self.create(name)?;
        let mut buf = Vec::new();
        velo_core::memory::exactly(&mut buf, BLOCK.min(len as usize)).map_err(|_| "there is not enough memory")?;
        buf.resize(BLOCK.min(len as usize), 0);
        let mut left = len;
        while left > 0 {
            // Always a full one: a few bytes more or less, as they arrive, cost the chip as much time as many.
            let n = left.min(BLOCK as u64) as usize;
            from.read_exact(&mut buf[..n]).map_err(|_| BROKEN)?;
            d.write_all(&buf[..n]).map_err(text)?;
            left -= n as u64;
        }
        d.finish(Some(name))
    }

    /// Takes all files of a parcel of `len` bytes. `each` hears how many bytes have arrived. What was complete stays if the rest
    /// does not come. Returns how many files it were.
    pub fn take_parcel(&self, from: &mut dyn Read, len: u64, each: &mut dyn FnMut(u64)) -> Result<usize, String> {
        let mut from = Counted { from, done: 0, each };
        let mut files = 0;
        while from.done < len {
            let mut h = [0; HEAD];
            from.read_exact(&mut h).map_err(|_| BROKEN)?;
            let (name, size) = (u16::from_le_bytes([h[4], h[5]]) as usize, u32::from_le_bytes([h[6], h[7], h[8], h[9]]) as u64);
            if h[..2] != MARK || name > 1000 || from.done + name as u64 + size > len {
                return Err("this is not what the computer's tool sends".into());
            }
            let mut n = vec![0; name];
            from.read_exact(&mut n).map_err(|_| BROKEN)?;
            let name = String::from_utf8(n).map_err(|_| "that name cannot be used")?;
            match h[2] {
                1 => drop(self.take_map(&name, &mut from, size)?),
                2 => self.take_heights(&mut from, size)?,
                3 if size <= MOST => {
                    let mut o = vec![0; size as usize];
                    from.read_exact(&mut o).map_err(|_| BROKEN)?;
                    let (done, edition) = name.split_once('&').unwrap_or((&name, ""));
                    self.take_region(&o, done.parse().unwrap_or(0), edition)?;
                }
                _ => return Err("this needs a newer version of the unit's program".into()),
            }
            files += 1;
        }
        Ok(files)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use velo_core::online::{Download, MemoryStore, Plan};

    fn map(lat: f64) -> Vec<u8> {
        let mut m = MemoryStore(vec![0; 1 << 16]);
        let n = Download::new(&mut m, Plan::around(velo_core::geo::Pt::from_lat_lon(lat, 11.0), 3.0), vec![], 0).unwrap().finish().unwrap();
        m.0.truncate(n);
        m.0
    }
    fn put(v: &mut Vec<u8>, what: What, name: &str, data: &[u8]) {
        v.extend(head(what, name, data.len() as u32));
        v.extend(data);
    }

    #[test]
    fn what_is_complete_stays_and_nothing_else() {
        let dir = std::env::temp_dir().join(format!("velo-parcel-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let l = Library::new(&dir, |_| Some((4 << 30, 3 << 30)));
        let (a, b) = (map(47.0), map(48.0));
        let mut all = Vec::new();
        put(&mut all, What::Map, "Übersee 1", &a);
        let first = all.len();
        put(&mut all, What::Map, "Corse", &b);
        let names = || l.list().iter().map(|m| m.name.clone()).collect::<Vec<_>>();
        let parts = || std::fs::read_dir(dir.join("VELO")).unwrap().flatten().filter(|e| e.file_name().to_string_lossy().ends_with(".part")).count();
        // It ends in the second file.
        let mut heard = 0;
        assert_eq!(l.take_parcel(&mut &all[..first + 300], all.len() as u64, &mut |n| heard = n), Err(BROKEN.into()));
        assert_eq!((names(), heard, parts()), (vec!["Übersee 1".to_string()], first as u64 + 300, 0));
        // A damaged one is refused, with what follows it.
        let mut bad = all.clone();
        let at = bad.len() - 5;
        bad[at] ^= 1;
        assert!(l.take_parcel(&mut &bad[..], bad.len() as u64, &mut |_| {}).unwrap_err().contains("damaged"));
        assert_eq!((names().len(), parts()), (1, 0));
        // All of it, also over what is there; the list is right without a look at the folder.
        assert_eq!(l.take_parcel(&mut &all[..], all.len() as u64, &mut |_| {}), Ok(2));
        assert_eq!(names(), ["Corse", "Übersee 1"]);
        assert_eq!(l.list().iter().map(|m| m.bytes).sum::<u64>(), (a.len() + b.len()) as u64);
        assert!(std::fs::read(dir.join("VELO/MAPS/Corse.vpak")).unwrap() == b);
        // Something else, something newer, a size that is more than there is, a name that leads elsewhere.
        assert!(l.take_parcel(&mut &a[..], a.len() as u64, &mut |_| {}).is_err());
        let mut new = all.clone();
        new[2] = 9;
        assert!(l.take_parcel(&mut &new[..], new.len() as u64, &mut |_| {}).unwrap_err().contains("newer"));
        assert!(l.take_parcel(&mut &all[..], first as u64 - 1, &mut |_| {}).is_err());
        let mut out = Vec::new();
        put(&mut out, What::Map, "../../x", &a);
        assert!(l.take_parcel(&mut &out[..], out.len() as u64, &mut |_| {}).is_err());
        assert_eq!((names().len(), parts()), (2, 0));
        // What a power cut leaves is gone after the next start.
        std::fs::write(dir.join("VELO/Corse.part"), b"half").unwrap();
        std::fs::write(dir.join("VELO/MAPS/Corse.part"), b"half").unwrap();
        l.tidy();
        assert!(parts() == 0 && !dir.join("VELO/MAPS/Corse.part").exists());
        // And what others see after a start is the same list.
        assert_eq!(Library::new(&dir, |_| None).list().len(), 2);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn heights_and_regions_come_from_a_computer_as_well() {
        use velo_core::geo::Pt;
        use velo_core::online::{square_at, square_bounds};
        use velo_core::regions::Outline;
        let dir = std::env::temp_dir().join(format!("velo-parcel-more-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let l = Library::new(&dir, |_| Some((4 << 30, 3 << 30)));
        let square = square_at(Pt::from_lat_lon(47.0, 11.0));
        let b = square_bounds(square);
        let middle = Pt::new(b.x0 + (b.x1 - b.x0) / 2, b.y0 + (b.y1 - b.y0) / 2);
        let heights = velo_core::heights::pack(square, 5, &[const { None }; 4].map(|_: Option<()>| Some(vec![321; 256 * 256])));
        let mut o = Outline { id: "test/one".into(), name: "One".into(), rings: vec![vec![Pt::new(b.x0, b.y0), Pt::new(b.x1, b.y0), Pt::new(b.x1, b.y1)]], squares: vec![square], water: None };
        let mut all = Vec::new();
        put(&mut all, What::Heights, "", &heights);
        put(&mut all, What::Region, "20000&\"edition 7\"", &o.encode());
        assert_eq!(l.take_parcel(&mut &all[..], all.len() as u64, &mut |_| {}), Ok(2));
        assert_eq!(velo_core::heights::Heights::new(l.heights()).at(middle).map(|h| h.round()), Some(321.0));
        assert_eq!((l.outline("test/one").unwrap().name.as_str(), l.record("test/one").done, l.record("test/one").edition.as_str()), ("One", 20_000, "\"edition 7\""));
        assert!(l.height_file(square).is_some() && l.height_file((1, 1)).is_none());
        // The coasts that the unit has fetched itself stay, if the computer does not know them; and what it says of a
        // download that is not finished does not count.
        o.water = Some(vec![vec![o.rings[0].clone()]]);
        l.save_outline(&o).unwrap();
        o.water = None;
        let mut again = Vec::new();
        put(&mut again, What::Region, "0&", &o.encode());
        assert_eq!(l.take_parcel(&mut &again[..], again.len() as u64, &mut |_| {}), Ok(1));
        assert!(l.outline("test/one").unwrap().water.is_some() && l.record("test/one").done == 20_000);
        // What is damaged or cut short changes nothing.
        let files = || { let mut v: Vec<_> = l.heights().iter().map(|s| s.square).collect(); v.sort(); v };
        let there = files();
        for (what, data) in [(What::Heights, &heights[..100]), (What::Heights, &vec![0; heights.len()][..]), (What::Region, b"no outline")] {
            let mut bad = Vec::new();
            put(&mut bad, what, "", data);
            assert!(l.take_parcel(&mut &bad[..], bad.len() as u64, &mut |_| {}).is_err());
        }
        let half = &all[..heights.len() / 2];
        assert!(l.take_parcel(&mut &half[..], all.len() as u64, &mut |_| {}).is_err());
        assert_eq!(files(), there);
        let full = Library::new(&dir, |_| Some((4 << 30, velo_core::storage::KEEP_FREE)));
        assert!(full.take_parcel(&mut &all[..], all.len() as u64, &mut |_| {}).unwrap_err().contains("full"));
        assert_eq!(std::fs::read_dir(dir.join("VELO")).unwrap().flatten().filter(|e| e.file_name().to_string_lossy().ends_with(".part")).count(), 0);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
