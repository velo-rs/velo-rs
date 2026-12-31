//! The languages of the screens and the web page.
//!
//! The English texts stand in the code, where they are used, and are what a text is looked up by: `tr("Free space")`, or
//! `say!("{} free", size)` for one with values in it. The other languages are files in `lang`, one for each, which `build.rs` makes
//! into tables. Rows, titles and messages look up what they are given by themselves. A text that is in no table stays as it is: names
//! of places and routes, what others have written, and what one has forgotten; `tests/languages.rs` finds the last kind.
//!
//! What goes to a computer, into files or into the log is always English: programs read it.
use alloc::{format, string::String};
use core::fmt::Display;
use core::sync::atomic::{AtomicU8, Ordering::Relaxed};

include!(concat!(env!("OUT_DIR"), "/lang.rs"));

/// What a browser calls it. The number is what is saved, as a choice of `Opt::Language`: new ones go at the end.
pub const LANGUAGES: [&str; 4] = ["en", "de", "fr", "it"];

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

pub fn speak(n: u8) {
    now(|l| l.store(if (n as usize) < LANGUAGES.len() { n } else { 0 }, Relaxed));
}
fn spoken() -> usize {
    now(|l| l.load(Relaxed)) as usize
}
/// The one that is spoken.
pub fn code() -> &'static str {
    LANGUAGES[spoken()]
}
fn table() -> Option<&'static [&'static str]> {
    Some(OTHERS.get(spoken().checked_sub(1)?)?.as_slice())
}
/// Everything there is in the language that is spoken, beside its English text. Nothing for English.
pub fn all() -> impl Iterator<Item = (&'static str, &'static str)> {
    ENGLISH.into_iter().zip(table().unwrap_or(&[]).iter().copied())
}

/// The text in the language that is spoken.
pub fn tr(english: &str) -> &str {
    match table() {
        Some(v) => ENGLISH.binary_search(&english).map_or(english, |i| v[i]),
        None => english,
    }
}
/// A word that means something else here than usual, such as "Finish" for a place. In the files that is `Finish (place)`.
pub fn sense<'a>(english: &'a str, what: &str) -> &'a str {
    let key = || format!("{english} ({what})");
    table().and_then(|v| ENGLISH.binary_search(&key().as_str()).ok().map(|i| v[i])).unwrap_or_else(|| tr(english))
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
    if table().is_some() { "," } else { "." }
}
/// A number with so many decimals, behind a comma where that is how one writes it.
pub fn num(v: impl Display, decimals: usize) -> String {
    let s = format!("{v:.decimals$}");
    s.replace('.', point())
}
