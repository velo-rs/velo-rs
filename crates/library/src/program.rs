//! A release on its way from the internet: its web page and its firmware, each checked before it counts.
//!
//! The page belongs to one version of the program, and it has to be there when the new one starts. So it waits under a name of
//! its own: whenever the power goes, the page and the program that runs still belong together.
use crate::letters::{fetch_one, Open, Taker};
use crate::{File, Kind::Program, Library};
use std::io::Write;
use velo_core::release::Release;
use velo_core::say;
use velo_core::update;

const PAGE: &str = "page";
/// The page of the version that is about to be installed.
const NEXT: &str = "next-page";
const TOO_LONG: &str = "the file is larger than it should be";
const NOT_TAKEN: &str = "the storage chip does not take it";

/// The page, in memory.
struct Held(Vec<u8>, u32);
impl Taker for Held {
    fn bytes(&self) -> u32 {
        self.0.len() as u32
    }
    fn put(&mut self, d: &[u8]) -> Result<(), String> {
        if self.0.len() + d.len() > self.1 as usize {
            return Err(TOO_LONG.into());
        }
        self.0.extend_from_slice(d);
        Ok(())
    }
    fn begin_anew(&mut self) -> Result<(), String> {
        self.0.clear();
        Ok(())
    }
}
/// The firmware, in the file for updates.
struct Written<'l> {
    library: &'l Library,
    file: File,
    done: u32,
    size: u32,
}
impl<'l> Written<'l> {
    fn new(library: &'l Library, size: u32) -> Result<Self, String> {
        Ok(Written { library, file: library.new_update(size as u64).ok_or("the storage is full")?, done: 0, size })
    }
}
impl Taker for Written<'_> {
    fn bytes(&self) -> u32 {
        self.done
    }
    fn put(&mut self, d: &[u8]) -> Result<(), String> {
        if self.done as usize + d.len() > self.size as usize {
            return Err(TOO_LONG.into());
        }
        self.file.write_all(d).map_err(|_| NOT_TAKEN)?;
        self.done += d.len() as u32;
        Ok(())
    }
    fn begin_anew(&mut self) -> Result<(), String> {
        *self = Written::new(self.library, self.size)?;
        Ok(())
    }
}

impl Library {
    /// Fetches both files of a release from these addresses. The firmware is then where `open_update` finds it. Whether it is ours
    /// is looked at before it is installed, as with every update. `each` and `wait` are those of `letters::fetch`.
    pub fn fetch_release(&self, r: &Release, [image, page]: &[String; 2], key: &[u8; 32], open: Open, each: &mut dyn FnMut(u32) -> bool, wait: &mut dyn FnMut(u32)) -> Result<(), String> {
        let mut held = Held(Vec::new(), r.page);
        velo_core::memory::exactly(&mut held.0, r.page as usize).map_err(|_| velo_core::memory::NO_ROOM)?;
        fetch_one(page, r.page, &mut held, open, each, wait)?;
        update::part(&held.0, PAGE, &r.version, key).map_err(|e| say!("the web page: {}", e))?;
        self.save_program_part(NEXT, &held.0)?;
        drop(held);
        let mut to = Written::new(self, r.image)?;
        fetch_one(image, r.image, &mut to, open, &mut |n| each(r.page + n), wait)?;
        to.file.sync_all().map_err(|_| NOT_TAKEN)?;
        each(r.bytes());
        Ok(())
    }
    /// At the start: the page that waits takes its place if it belongs to this program, and goes if it does not, because then the
    /// update has not been installed.
    pub fn place_next_page(&self, version: &str, key: &[u8; 32]) {
        let Some(d) = self.program_part(NEXT) else { return };
        if update::part(&d, PAGE, version, key).is_err() || self.save_program_part(PAGE, &d).is_ok() {
            let _ = self.delete(Program, NEXT);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::letters::Arriving;
    use ed25519_compact::{KeyPair, Seed};
    use std::path::PathBuf;

    struct Line(Vec<u8>, usize, bool);
    impl Arriving for Line {
        fn next(&mut self) -> Result<&[u8], String> {
            let from = self.1;
            self.1 = (from + 1000).min(self.0.len());
            if from == self.0.len() && self.2 { Err("the connection broke".into()) } else { Ok(&self.0[from..self.1]) }
        }
    }
    fn page(k: &KeyPair, version: &str) -> Vec<u8> {
        let mut d = update::part_head(PAGE, version);
        d.extend((0..9000u32).map(|i| (i * 7) as u8));
        let s = k.sk.sign(&d, None);
        d.extend_from_slice(&*s);
        d
    }
    fn library(name: &str) -> (Library, PathBuf) {
        let dir = std::env::temp_dir().join(format!("velo-release-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        (Library::new(&dir, |_| Some((4 << 30, 3 << 30))), dir)
    }

    #[test]
    fn a_release_arrives_in_pieces_and_its_page_waits_for_the_new_program() {
        let k = KeyPair::from_seed(Seed::new([1; 32]));
        let (l, dir) = library("whole");
        let (old, new) = (page(&k, "1.1.1"), page(&k, "1.1.2"));
        let image: Vec<u8> = (0..50_000u32).map(|i| (i / 3) as u8).collect();
        let r = Release { version: "1.1.2".into(), image: image.len() as u32, signature: [0; 64], page: new.len() as u32 };
        let at = ["image", "page"].map(String::from);
        l.save_program_part(PAGE, &old).unwrap();
        // The server hangs up after every 7000 bytes, and knows about parts, or does not and sends all of it at once.
        for most in [7000, usize::MAX] {
            let mut open = |url: &str, from: u32| {
                let d: &[u8] = if url == "page" { &new } else { &image };
                let from = if most == usize::MAX { 0 } else { from as usize };
                let end = from.saturating_add(most).min(d.len());
                Ok((from as u32, Box::new(Line(d[from..end].into(), 0, end < d.len())) as Box<dyn Arriving>))
            };
            let mut told = vec![];
            l.fetch_release(&r, &at, &k.pk, &mut open, &mut |n| { told.push(n); true }, &mut |_| ()).unwrap();
            assert!(told.is_sorted() && told.last() == Some(&r.bytes()), "{told:?}");
            let mut here = Vec::new();
            std::io::Read::read_to_end(&mut l.open_update().unwrap(), &mut here).unwrap();
            assert!(here == image && l.program_part(PAGE).unwrap() == old && l.program_part(NEXT).unwrap() == new);
        }
        // The power went before the installation was done, and the old one runs: its page is still there, the other one goes.
        l.place_next_page("1.1.1", &k.pk);
        assert!(l.program_part(PAGE).unwrap() == old && l.program_part(NEXT).is_none());
        // It went well.
        l.save_program_part(NEXT, &new).unwrap();
        l.place_next_page("1.1.2", &k.pk);
        assert!(l.program_part(PAGE).unwrap() == new && l.program_part(NEXT).is_none());
        l.place_next_page("1.1.2", &k.pk);
        assert!(l.program_part(PAGE).unwrap() == new);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn what_is_not_ours_or_too_long_stays_outside() {
        let (k, other) = (KeyPair::from_seed(Seed::new([1; 32])), KeyPair::from_seed(Seed::new([2; 32])));
        let (l, dir) = library("bad");
        let good = page(&k, "1.1.2");
        let mut long = good.clone();
        long.push(0);
        let image = vec![5u8; 6000];
        let mut longer = image.clone();
        longer.push(0);
        let cases = [(page(&other, "1.1.2"), &image, "the signature is wrong"), (page(&k, "1.1.3"), &image, "another version"), (long, &image, TOO_LONG), (good.clone(), &longer, TOO_LONG)];
        for (page, image, why) in cases {
            let r = Release { version: "1.1.2".into(), image: 6000, signature: [0; 64], page: good.len() as u32 };
            let mut open = |url: &str, from: u32| {
                let d: &[u8] = if url == "page" { &page } else { image };
                Ok((from, Box::new(Line(d[from as usize..].into(), 0, false)) as Box<dyn Arriving>))
            };
            let e = l.fetch_release(&r, &["image", "page"].map(String::from), &k.pk, &mut open, &mut |_| true, &mut |_| ()).unwrap_err();
            assert!(e.contains(why), "{e}, expected: {why}");
            assert!(l.program_part(PAGE).is_none());
        }
        // Stopped by the rider, and a server that never gets any further.
        let r = Release { version: "1.1.2".into(), image: 6000, signature: [0; 64], page: good.len() as u32 };
        let mut open = |_: &str, from: u32| Ok((from, Box::new(Line(good[from as usize..].into(), 0, false)) as Box<dyn Arriving>));
        assert_eq!(l.fetch_release(&r, &["image", "page"].map(String::from), &k.pk, &mut open, &mut |n| n < 3000, &mut |_| ()), Err(crate::letters::STOPPED.into()));
        let mut waits = 0;
        assert!(l.fetch_release(&r, &["image", "page"].map(String::from), &k.pk, &mut |_, _| Err("answer 503".into()), &mut |_| true, &mut |_| waits += 1).is_err() && waits > 3);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
