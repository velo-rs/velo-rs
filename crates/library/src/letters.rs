//! The files with the letters that the program does not have (see `velo_core::letters`): they are fetched once and checked,
//! and what a message needs is drawn from them.
use crate::Library;
use velo_core::letters::{is_emoji, Drawn, Face, Picture, Signs};

/// A file while it arrives. The unit and the simulator bring their own way to ask a server.
pub trait Arriving {
    /// What has come since; nothing at the end.
    fn next(&mut self) -> Result<&[u8], String>;
}
/// Asks for a file from this byte on. Says from which byte on it comes, for not every server knows about parts.
pub type Open<'o> = &'o mut dyn FnMut(&str, u32) -> Result<(u32, Box<dyn Arriving>), String>;

/// So often in a row it may break off without anything new.
const TRIES: u32 = 8;
pub const STOPPED: &str = "Stopped";

/// Where a file goes while it arrives.
pub(crate) trait Taker {
    fn bytes(&self) -> u32;
    fn put(&mut self, d: &[u8]) -> Result<(), String>;
    /// The server does not know about parts, and sends all of it once more.
    fn begin_anew(&mut self) -> Result<(), String>;
}

/// Fetches those that are missing. `each` hears how much is done, and says whether to go on; `wait` is called before another
/// try, with how many there were.
pub fn fetch(l: &Library, faces: &[Face], open: Open, each: &mut dyn FnMut(u32) -> bool, wait: &mut dyn FnMut(u32)) -> Result<(), String> {
    let mut before = 0;
    for f in faces.iter().filter(|f| !l.has_letters(f)) {
        let mut new = l.new_letters(f)?;
        fetch_one(f.url, f.bytes, &mut new, open, &mut |n| each(before + n), wait)?;
        new.finish()?;
        before += f.bytes;
    }
    each(before);
    Ok(())
}
/// One file of this size. What breaks off goes on where it was.
pub(crate) fn fetch_one(url: &str, size: u32, new: &mut dyn Taker, open: Open, each: &mut dyn FnMut(u32) -> bool, wait: &mut dyn FnMut(u32)) -> Result<(), String> {
    let mut tries = 0;
    let mut furthest = 0;
    while new.bytes() < size {
        let had = new.bytes();
        if !each(had) {
            return Err(STOPPED.into());
        }
        let r = match open(url, had) {
            Ok((from, _)) if from != 0 && from != had => Err(format!("it starts at byte {from}, not at {had}")),
            Ok((from, mut more)) => {
                if from != had {
                    new.begin_anew()?;
                }
                loop {
                    if !each(new.bytes()) {
                        return Err(STOPPED.into());
                    }
                    match more.next() {
                        Ok([]) => break Ok(()),
                        Ok(d) => new.put(d)?,
                        Err(e) => break Err(e),
                    }
                }
            }
            Err(e) => Err(e),
        };
        match r {
            Err(e) if e == STOPPED => return Err(e),
            _ if new.bytes() > furthest => {
                furthest = new.bytes();
                tries = 0;
            }
            Err(e) if tries >= TRIES => return Err(e),
            Ok(()) if tries >= TRIES => return Err("The file is not complete".into()),
            _ => {
                tries += 1;
                wait(tries);
            }
        }
    }
    Ok(())
}

/// Draws these signs from the files that are here.
pub fn draw(l: &Library, faces: &[Face], signs: Signs) -> Drawn {
    let mut all: Vec<(String, Option<Picture>)> = signs.0.into_iter().map(|g| (g, None)).collect();
    // Each file once, and one after the other: they take some memory. First what it probably has; then what the other has not.
    for (i, f) in faces.iter().enumerate() {
        let missing: Vec<usize> = (0..all.len()).filter(|k| all[*k].1.is_none() && (is_emoji(&all[*k].0) == (i == 1) || i + 1 == faces.len())).collect();
        let Some(mut file) = l.letter_file(f).filter(|_| !missing.is_empty()) else { continue };
        let drawn = file.draw_all(&missing.iter().map(|k| all[*k].0.as_str()).collect::<Vec<_>>());
        drawn.into_iter().for_each(|(k, p)| all[missing[k]].1 = Some(p));
    }
    // An emoji that only the font for letters has: a heart without colours.
    if let (true, Some(f)) = (all.iter().any(|g| g.1.is_none() && is_emoji(&g.0)), faces.first()) {
        let missing: Vec<usize> = (0..all.len()).filter(|k| all[*k].1.is_none() && is_emoji(&all[*k].0)).collect();
        let drawn = l.letter_file(f).map_or(vec![], |mut file| file.draw_all(&missing.iter().map(|k| all[*k].0.as_str()).collect::<Vec<_>>()));
        drawn.into_iter().for_each(|(k, p)| all[missing[k]].1 = Some(p));
    }
    Drawn(all)
}

#[cfg(test)]
mod tests {
    use super::*;
    use velo_core::letters::{sample, Check};

    /// A server that hangs up after so many bytes, and one that always begins at the beginning.
    struct Server {
        files: Vec<(&'static str, Vec<u8>)>,
        most: usize,
        parts: bool,
        asked: Vec<u32>,
    }
    struct Line(Vec<u8>, usize, bool);
    impl Arriving for Line {
        fn next(&mut self) -> Result<&[u8], String> {
            let from = self.1;
            self.1 = (from + 100).min(self.0.len());
            if from == self.0.len() && self.2 { Err("the connection broke".into()) } else { Ok(&self.0[from..self.1]) }
        }
    }
    impl Server {
        fn open(&mut self, url: &str, from: u32) -> Result<(u32, Box<dyn Arriving>), String> {
            self.asked.push(from);
            let d = &self.files.iter().find(|f| f.0 == url).ok_or("answer 404")?.1;
            let from = if self.parts { from as usize } else { 0 };
            let end = (from + self.most).min(d.len());
            Ok((from as u32, Box::new(Line(d[from..end].into(), 0, end < d.len()))))
        }
    }
    fn faces(files: &[Vec<u8>; 2]) -> [Face; 2] {
        let sum = |d: &[u8]| {
            let mut c = Check::default();
            c.add(d);
            c.sum()
        };
        [("cjk", "a"), ("emoji", "b")].map(|(file, url)| {
            let d = &files[(url == "b") as usize];
            Face { file, name: file, url, bytes: d.len() as u32, sha512: sum(d) }
        })
    }
    fn library(name: &str) -> (Library, std::path::PathBuf) {
        let dir = std::env::temp_dir().join(format!("velo-letters-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        (Library::new(&dir, |_| Some((4 << 30, 3 << 30))), dir)
    }

    /// The characters of the screens are drawn once, and from then on come from their own file, until the font is deleted.
    #[test]
    fn the_chinese_of_the_screens_is_drawn_once() {
        let mut files = sample::fonts();
        files[0] = sample::chinese();
        let f = faces(&files);
        let (l, dir) = library("hanzi");
        assert!(l.hanzi(&f[0]).is_none(), "there is no font yet");
        let mut s = Server { files: vec![("a", files[0].clone())], most: 1 << 20, parts: true, asked: vec![] };
        fetch(&l, &f[..1], &mut |u, from| s.open(u, from), &mut |_| true, &mut |_| ()).unwrap();
        assert!(l.has_letters(&f[0]) && !l.has_letters(&f[1]), "only the first");
        let (own, font) = (dir.join("VELO/LETTERS/Chinese.font"), dir.join("VELO/LETTERS/cjk.font"));
        let h = l.hanzi(&f[0]).unwrap();
        assert!(std::fs::read(&own).unwrap() == h.file());
        // Damaged, or of a version with other texts: it is drawn anew.
        for bad in [h.file()[..5000].to_vec(), vec![], h.file().iter().enumerate().map(|(i, b)| b ^ (i == 9) as u8).collect()] {
            std::fs::write(&own, bad).unwrap();
            assert!(l.hanzi(&f[0]).as_ref() == Some(&h) && std::fs::read(&own).unwrap() == h.file());
        }
        l.delete_letters(&f).unwrap();
        assert!(!own.exists() && !font.exists() && l.hanzi(&f[0]).is_none());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn they_are_fetched_piece_by_piece_and_checked() {
        let files = sample::fonts();
        let f = faces(&files);
        let all = f[0].bytes + f[1].bytes;
        let new = |most, parts| Server { files: vec![("a", files[0].clone()), ("b", files[1].clone())], most, parts, asked: vec![] };
        let (l, dir) = library("fetch");
        // It breaks off again and again, but gets on every time.
        let mut s = new(150, true);
        let mut told = vec![];
        fetch(&l, &f, &mut |u, from| s.open(u, from), &mut |n| { told.push(n); true }, &mut |_| panic!("it always gets on")).unwrap();
        assert!(s.asked.len() > 4 && told.is_sorted() && told.last() == Some(&all), "{:?} {told:?} of {all}", s.asked);
        assert!(f.iter().all(|f| l.has_letters(f)));
        let d = draw(&l, &f, Signs(["一", "口", "😀", "x", "👍🏽"].map(String::from).to_vec()));
        assert_eq!(d.0.iter().map(|d| d.1.is_some()).collect::<Vec<_>>(), [true, true, true, false, true]);
        // All here: nobody is asked.
        s.asked.clear();
        fetch(&l, &f, &mut |u, from| s.open(u, from), &mut |_| true, &mut |_| ()).unwrap();
        assert!(s.asked.is_empty());
        l.delete_letters(&f).unwrap();
        assert!(!f.iter().any(|f| l.has_letters(f)) && draw(&l, &f, Signs(vec!["一".into()])).0[0].1.is_none());
        // A server that knows no parts: from the beginning each time, which only works if it comes in one go.
        let mut s = new(1 << 20, false);
        fetch(&l, &f, &mut |u, from| s.open(u, from), &mut |_| true, &mut |_| ()).unwrap();
        l.delete_letters(&f).unwrap();
        // Stopped, and somebody who sends something else: nothing stays behind.
        let mut s = new(300, true);
        assert_eq!(fetch(&l, &f, &mut |u, from| s.open(u, from), &mut |n| n < 100, &mut |_| ()), Err(STOPPED.into()));
        s.files[0].1[200] ^= 1;
        assert!(fetch(&l, &f, &mut |u, from| s.open(u, from), &mut |_| true, &mut |_| ()).unwrap_err().contains("not the right one"));
        // It has only a part of it.
        s.files[0].1 = files[0][..files[0].len() - 9].to_vec();
        let mut waits = 0;
        let e = fetch(&l, &f, &mut |u, from| s.open(u, from), &mut |_| true, &mut |n| waits = n);
        assert_eq!((e, waits), (Err("The file is not complete".into()), TRIES));
        s.files.clear();
        assert_eq!(fetch(&l, &f, &mut |u, from| s.open(u, from), &mut |_| true, &mut |_| ()), Err("answer 404".into()));
        assert!(!f.iter().any(|f| l.has_letters(f)));
        // The server sends a complete, matching file and then another byte in its own chunk.
        let short = [files[0][..100].to_vec(), files[1].clone()];
        let f = faces(&short);
        let mut too_long = short[0].clone();
        too_long.push(0);
        let mut s = Server { files: vec![("a", too_long)], ..new(300, true) };
        let e = fetch(&l, &f, &mut |u, from| s.open(u, from), &mut |_| true, &mut |_| panic!("a bad file cannot be resumed"));
        assert_eq!(e, Err("The file is larger than it should be".into()));
        assert!(!l.has_letters(&f[0]));
        let left: Vec<_> = std::fs::read_dir(dir.join("VELO")).unwrap().flatten().filter(|e| e.file_type().unwrap().is_file()).collect();
        assert!(left.is_empty(), "{left:?}");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn alternating_restarts_cannot_keep_a_font_transfer_alive() {
        let files = sample::fonts();
        let f = faces(&files);
        let (l, dir) = library("restart");
        let mut requests = Vec::new();
        let mut open = |_: &str, from| {
            requests.push(from);
            assert!(requests.len() <= TRIES as usize + 2, "the retries should stop");
            let len = if requests.len() % 2 == 0 { 100 } else { 200 };
            Ok((0, Box::new(Line(files[0][..len].to_vec(), 0, true)) as Box<dyn Arriving>))
        };
        assert_eq!(fetch(&l, &f, &mut open, &mut |_| true, &mut |_| ()), Err("the connection broke".into()));
        assert_eq!(requests.len(), TRIES as usize + 2);
        assert_eq!(requests[..4], [0, 200, 100, 200]);
        assert!(!l.has_letters(&f[0]));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
