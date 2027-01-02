//! The Chinese characters of the unit's own screens. The program does not have them: it runs from memory, so they would take
//! 370 KB of it from everybody. A rider who chooses Chinese downloads the font that messages use, too (see `letters`). The
//! characters of `lang/zh.txt` are drawn from it once, in the three sizes of the texts, and kept in a file beside it.
//!
//! ```text
//! "VZHC" u32 check of all that follows, u32 which characters, 3 x u32 length, 3 x a font file (see `font`)
//! ```
use crate::bytes::crc32;
use crate::font::{parts, Inked, Pack};
use crate::lang::HANZI;
use crate::letters::FontFile;
use crate::memory;
use alloc::vec::Vec;
use core::ops::Range;

/// The sizes of the characters beside the small letters, the usual ones and those of titles: a little larger, because they
/// have more strokes.
const SIZES: [f32; 3] = [14.0, 17.0, 25.0];
/// How they are drawn. Another number makes a unit draw them anew.
const MANNER: u32 = 1;
const HEAD: usize = 24;

#[derive(Clone)]
pub struct Hanzi {
    data: Vec<u8>,
    /// For each size the glyphs and their pixels.
    sizes: [(Range<usize>, Range<usize>); 3],
}
impl core::fmt::Debug for Hanzi {
    fn fmt(&self, f: &mut core::fmt::Formatter) -> core::fmt::Result {
        write!(f, "Hanzi({} bytes)", self.data.len())
    }
}
impl PartialEq for Hanzi {
    fn eq(&self, o: &Self) -> bool {
        self.data == o.data
    }
}

impl Hanzi {
    /// What the file is called on the storage chip.
    pub const FILE: &'static str = "Chinese";
    /// A file is never larger.
    pub const MOST: u64 = 1 << 20;

    /// Draws them all. `None` if the font does not have every one, for then it is not the right one, or if there is no memory.
    pub fn draw(f: &mut FontFile) -> Option<Self> {
        let signs: Vec<&str> = HANZI.split_inclusive(|_| true).collect();
        let (mut all, mut room) = ([(); 3].map(|_| Pack::default()), true);
        f.draw_sizes(&signs, &SIZES, |i, sizes| {
            for (((to, p), latin), code) in all.iter_mut().zip(sizes).zip(crate::font::ASCENTS).zip(signs[i].chars().cycle()) {
                room = room && to.add(&p.inked(code, latin)).is_ok();
            }
        });
        if !room || all[0].count() != signs.len() { None } else { Self::new(all) }
    }
    /// Boxes as wide as the characters, for where there is no font: the tests and the simulator. `None` if there is no memory.
    pub fn boxes() -> Option<Self> {
        let mut all = [(); 3].map(|_| Pack::default());
        for (k, to) in all.iter_mut().enumerate() {
            let em = SIZES[k] as usize;
            let frame = |i: usize| if [0, em - 3].contains(&(i % (em - 2))) || [0, em - 3].contains(&(i / (em - 2))) { 255 } else { 0 };
            for c in HANZI.chars() {
                let cover = (0..(em - 2) * (em - 2)).map(frame).collect();
                to.add(&Inked { code: c, w: em - 2, h: em - 2, left: 1, top: crate::font::ASCENTS[k] + 2 - em as i32, advance: SIZES[k], cover }).ok()?;
            }
        }
        Self::new(all)
    }
    fn new(all: [Pack; 3]) -> Option<Self> {
        let mut data = Vec::new();
        memory::exactly(&mut data, HEAD + all.iter().map(Pack::size).sum::<usize>()).ok()?;
        data.extend_from_slice(b"VZHC\0\0\0\0");
        data.extend(Self::which().to_le_bytes());
        all.iter().for_each(|f| data.extend((f.size() as u32).to_le_bytes()));
        for f in all {
            // Every size has the line of the letters that it stands beside.
            f.write(0, 0, &mut data).ok()?;
        }
        let sum = crc32(&data[8..]);
        data[4..8].copy_from_slice(&sum.to_le_bytes());
        Self::from_file(data)
    }
    fn which() -> u32 {
        crc32(HANZI.as_bytes()).wrapping_add(MANNER)
    }
    /// `None` also for a file of another version of the program, with other texts.
    pub fn from_file(data: Vec<u8>) -> Option<Self> {
        let number = |at: usize| Some(u32::from_le_bytes(data.get(at..at + 4)?.try_into().ok()?));
        if !data.starts_with(b"VZHC") || number(8)? != Self::which() || number(4)? != crc32(data.get(8..)?) {
            return None;
        }
        let mut at = HEAD;
        let mut one = |k: usize| {
            let (from, end) = (at, at.checked_add(number(12 + 4 * k)? as usize)?);
            at = end;
            let (glyphs, pixels) = parts(data.get(from..end)?)?;
            Some((from + glyphs.start..from + glyphs.end, from + pixels.start..from + pixels.end))
        };
        let sizes = [one(0)?, one(1)?, one(2)?];
        Some(Self { data, sizes })
    }
    pub fn file(&self) -> &[u8] {
        &self.data
    }
    /// The glyphs of one size, and their pixels.
    pub(crate) fn size(&self, k: usize) -> (&[u8], &[u8]) {
        let (glyphs, pixels) = self.sizes[k].clone();
        (&self.data[glyphs], &self.data[pixels])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::font::{is_sign, Fonts};

    #[test]
    fn the_file_is_only_taken_if_it_is_whole_and_for_these_texts() {
        let h = Hanzi::boxes().unwrap();
        let d = h.file().to_vec();
        assert!((d.len() as u64) < Hanzi::MOST);
        assert_eq!(Hanzi::from_file(d.clone()).as_ref(), Some(&h));
        for cut in [0, 3, 8, 20, HEAD, 1000, d.len() - 1] {
            assert!(Hanzi::from_file(d[..cut].to_vec()).is_none(), "{cut}");
        }
        for at in [0, 5, 9, 13, 40, d.len() / 2, d.len() - 1] {
            let mut bad = d.clone();
            bad[at] ^= 16;
            assert!(Hanzi::from_file(bad).is_none(), "{at}");
        }
        // Lengths that lead out of it, with a check that is right.
        let mut bad = d;
        bad[12..16].copy_from_slice(&u32::MAX.to_le_bytes());
        let sum = crc32(&bad[8..]).to_le_bytes();
        bad[4..8].copy_from_slice(&sum);
        assert!(Hanzi::from_file(bad).is_none());
    }

    /// The program does without, and with them it has each one in every size, and as wide as it is high.
    #[test]
    fn the_program_has_none_of_them_itself() {
        let mut f = Fonts::load();
        assert!(HANZI.chars().count() > 600 && HANZI.chars().all(is_sign));
        let has = |f: &Fonts| HANZI.chars().filter(|c| [&f.small, &f.text, &f.title].iter().any(|f| f.has(*c))).count();
        assert_eq!(has(&f), 0);
        f.write_chinese(Hanzi::boxes());
        assert_eq!(has(&f), HANZI.chars().count());
        assert_eq!([&f.small, &f.text, &f.title].map(|f| f.width("设置")), [28, 34, 50]);
        f.write_chinese(None);
        assert_eq!(has(&f), 0);
    }

    /// A font that lacks some of them would leave holes in the texts.
    #[test]
    fn they_are_drawn_in_three_sizes_if_the_font_has_them_all() {
        struct Mem(Vec<u8>);
        impl crate::map::ReadAt for Mem {
            fn read_at(&self, at: u32, buf: &mut [u8]) -> bool {
                self.0.get(at as usize..at as usize + buf.len()).map(|d| buf.copy_from_slice(d)).is_some()
            }
        }
        let open = |d: Vec<u8>| FontFile::open(alloc::boxed::Box::new(Mem(d.clone())), d.len() as u32).unwrap();
        let [few, _] = crate::letters::sample::fonts();
        assert!(Hanzi::draw(&mut open(few)).is_none());
        let h = Hanzi::draw(&mut open(crate::letters::sample::chinese())).unwrap();
        assert!(Some(&h) != Hanzi::boxes().as_ref() && Hanzi::from_file(h.file().to_vec()).as_ref() == Some(&h));
        let mut f = Fonts::load();
        f.write_chinese(Some(h));
        for (f, em) in [(&f.small, 14), (&f.text, 17), (&f.title, 25)] {
            assert_eq!(f.width("设置"), 2 * em);
            // They stand on the line of the letters beside them, and stay within it.
            let (w, l) = (2 * em as usize, f.height as usize);
            let mut px = alloc::vec![0u16; w * l];
            f.draw(&mut crate::raster::Canvas::new(&mut px, w, l), 0, 0, "设置", 0xffff);
            let rows: Vec<usize> = (0..l).filter(|y| px[y * w..(y + 1) * w].iter().any(|p| *p > 0x8000)).collect();
            let (top, foot) = (rows[0] as i32, *rows.last().unwrap() as i32);
            assert!((foot - f.ascent).abs() <= 1 && (foot + 1 - top - em * 8 / 10).abs() <= 2, "{em}: {top} to {foot}, the line is at {}", f.ascent);
        }
    }
}
