//! The languages of the screens and the web page.
//!
//! The English texts stand in the code, where they are used, and are what a text is looked up by: `tr("Free space")`, or
//! `say!("{} free", size)` for one with values in it. The other languages are files in `lang`, one for each, which `build.rs` packs.
//! The program runs from memory, so only the one that is spoken is unpacked. Rows, titles and messages look up what they are given by themselves. A text that is in no table stays as it is: names
//! of places and routes, what others have written, and what one has forgotten; `tests/languages.rs` finds the last kind.
//!
//! What goes to a computer, into files or into the log is always English: programs read it.
use crate::memory;
use alloc::{boxed::Box, format, string::String, vec::Vec};
use core::fmt::Display;
use core::sync::atomic::{AtomicU8, Ordering::Relaxed};
use miniz_oxide::inflate::{core::{decompress, inflate_flags::TINFL_FLAG_USING_NON_WRAPPING_OUTPUT_BUF}, TINFLStatus};
use once_cell::race::OnceBox;

include!(concat!(env!("OUT_DIR"), "/lang.rs"));

/// What a browser calls it. The number is what is saved, as a choice of `Opt::Language`: new ones go at the end.
pub const LANGUAGES: [&str; 5] = ["en", "de", "fr", "it", "zh"];

/// The texts of one language, in the order of `ENGLISH`.
struct Texts {
    all: String,
    /// Where each one ends. A zero follows it.
    ends: Vec<u16>,
}
impl Texts {
    /// `None` if there is no memory for them.
    fn unpack((packed, len): (&[u8], usize)) -> Option<Self> {
        let (mut d, mut ends) = (Vec::new(), Vec::new());
        memory::exactly(&mut d, len).ok()?;
        memory::exactly(&mut ends, ENGLISH.len()).ok()?;
        d.resize(len, 0);
        let (status, _, n) = decompress(&mut crate::fit::room(), packed, &mut d, 0, TINFL_FLAG_USING_NON_WRAPPING_OUTPUT_BUF);
        let all = String::from_utf8(d).ok().filter(|_| status == TINFLStatus::Done && n == len)?;
        ends.extend(all.match_indices('\0').map(|(i, _)| i as u16));
        (ends.len() == ENGLISH.len()).then_some(Self { all, ends })
    }
    fn get(&self, i: usize) -> &str {
        let from = i.checked_sub(1).map_or(0, |i| self.ends[i] as usize + 1);
        &self.all[from..self.ends[i] as usize]
    }
}
/// Those that were spoken since the start. They stay, because any part of the program may still show one of their texts.
static UNPACKED: [OnceBox<Texts>; PACKED.len()] = [const { OnceBox::new() }; PACKED.len()];

/// There is one for the whole program, because texts are made in all of its parts.
#[cfg(not(test))]
fn now<T>(f: impl FnOnce(&AtomicU8) -> T) -> T {
    static NOW: AtomicU8 = AtomicU8::new(0);
    f(&NOW)
}
/// Tests run side by side, and each has its own.
#[cfg(test)]
fn now<T>(f: impl FnOnce(&AtomicU8) -> T) -> T {
    extern crate std;
    std::thread_local!(static NOW: AtomicU8 = const { AtomicU8::new(0) });
    NOW.with(f)
}

/// Without memory for its texts, everything stays in the language that it is in.
pub fn speak(n: u8) {
    let n = if (n as usize) < LANGUAGES.len() { n } else { 0 };
    let here = |i: usize| UNPACKED[i].get_or_try_init(|| Texts::unpack(PACKED[i]).map(Box::new).ok_or(())).is_ok();
    if (n as usize).checked_sub(1).is_none_or(here) {
        now(|l| l.store(n, Relaxed));
    }
}
/// Whether its texts need characters that the program does not have (see `hanzi`).
pub fn needs_hanzi(n: u8) -> bool {
    LANGUAGES.get(n as usize) == Some(&"zh")
}
fn spoken() -> usize {
    now(|l| l.load(Relaxed)) as usize
}
/// The one that is spoken.
pub fn code() -> &'static str {
    LANGUAGES[spoken()]
}
fn table() -> Option<&'static Texts> {
    UNPACKED.get(spoken().checked_sub(1)?)?.get()
}
/// Everything there is in the language that is spoken, beside its English text. Nothing for English.
pub fn all() -> impl Iterator<Item = (&'static str, &'static str)> {
    table().into_iter().flat_map(|t| ENGLISH.iter().enumerate().map(|(i, english)| (*english, t.get(i))))
}

/// The text in the language that is spoken.
pub fn tr(english: &str) -> &str {
    match table() {
        Some(v) => ENGLISH.binary_search(&english).map_or(english, |i| v.get(i)),
        None => english,
    }
}
/// A word that means something else here than usual, such as "Finish" for a place. In the files that is `Finish (place)`.
pub fn sense<'a>(english: &'a str, what: &str) -> &'a str {
    let key = || format!("{english} ({what})");
    table().and_then(|v| ENGLISH.binary_search(&key().as_str()).ok().map(|i| v.get(i))).unwrap_or_else(|| tr(english))
}
/// The same for one that is already a string.
pub fn said(s: String) -> String {
    match tr(&s) {
        x if x == s => s,
        x => x.into(),
    }
}

/// A text with values: `{}` stands for the next one, `{2}` for the second.
pub fn fill(english: &str, values: &[&dyn Display]) -> String {
    let (mut o, mut rest, mut next) = (String::new(), tr(english), 0);
    while let Some((before, after)) = rest.split_once('{') {
        let (n, more) = after.split_once('}').unwrap_or((after, ""));
        next = n.parse().unwrap_or(next + 1);
        o.push_str(before);
        if let Some(v) = values.get(next - 1) {
            o += &format!("{v}");
        }
        rest = more;
    }
    o + rest
}
/// `format!` for what a rider reads. The text has no names or forms in its braces: a number with decimals comes from `num`.
#[macro_export]
macro_rules! say {
    ($text:literal $(, $value:expr)* $(,)?) => { $crate::lang::fill($text, &[$(&$value as &dyn core::fmt::Display),*]) };
}

/// What stands before the decimals.
pub fn point() -> &'static str {
    if matches!(code(), "en" | "zh") { "." } else { "," }
}
/// What ends a sentence.
pub fn stop() -> &'static str {
    if code() == "zh" { "。" } else { "." }
}
/// A number with so many decimals, behind a comma where that is how one writes it.
pub fn num(v: impl Display, decimals: usize) -> String {
    let s = format!("{v:.decimals$}");
    s.replace('.', point())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each language has every text of its file, and is unpacked once: who tries them all out and back does not fill the memory.
    #[test]
    fn a_language_is_unpacked_when_it_is_spoken() {
        let files = [include_str!("../lang/de.txt"), include_str!("../lang/fr.txt"), include_str!("../lang/it.txt"), include_str!("../lang/zh.txt")];
        let mut first = Vec::new();
        for n in [1u8, 2, 3, 4, 0, 1, 4] {
            speak(n);
            assert_eq!(code(), LANGUAGES[n as usize]);
            let Some(file) = (n as usize).checked_sub(1).map(|i| files[i]) else {
                assert!(all().next().is_none() && tr("Finish") == "Finish");
                continue;
            };
            let mut lines: Vec<(&str, &str)> = file.lines().filter(|l| !l.starts_with('#')).filter_map(|l| l.split_once(" = ")).collect();
            lines.sort_unstable();
            assert!(all().eq(lines.iter().copied()) && lines.iter().all(|(english, other)| tr(english) == *other));
            first.push((n, table().unwrap() as *const Texts));
        }
        assert!(first[0] == first[4] && first[3] == first[5]);
        speak(200);
        assert_eq!(code(), "en");
    }
    /// By value, the list of the English texts would lie on the stack of whoever goes through them: 11 KB, more than the web page has left.
    #[test]
    fn going_through_all_texts_takes_no_stack() {
        speak(1);
        assert!(size_of_val(&all()) < 200, "{} bytes", size_of_val(&all()));
    }
    #[test]
    fn damaged_texts_are_no_texts() {
        let (packed, len) = PACKED[0];
        assert!(Texts::unpack((packed, len)).is_some());
        assert!(Texts::unpack((&packed[..packed.len() / 2], len)).is_none() && Texts::unpack((packed, len - 1)).is_none());
        assert!(Texts::unpack((packed, len + 1)).is_none() && Texts::unpack((&[], len)).is_none());
    }
}
