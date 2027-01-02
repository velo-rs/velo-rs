//! No text that a rider reads is forgotten in the other languages, and the files hold none that nobody uses.
//!
//! What looks like a text in the sources of the unit and on the web page has to be in the files of `lang`, or in `tests/english.txt`
//! if no rider sees it or if it is a name. What is cut off on the screen is found by the tests of the pages.
use std::collections::{BTreeMap, BTreeSet};
use std::{fs, path::Path};
use velo_core::lang::{all, speak, LANGUAGES};

/// Nothing in these is for riders: logs, measurements, what is made up for the demo, and lists of names.
const SKIPPED: [&str; 22] = [
    "velo-core/src/ancs.rs", "velo-core/src/bench.rs", "velo-core/src/fake.rs", "velo-core/src/iphone.rs", "velo-core/src/manual.rs",
    "velo-core/src/package.rs", "velo-core/src/selftest.rs", "velo-core/src/sound.rs", "velo-core/src/zone_list.rs", "library/src/cuts.rs",
    "firmware/src/ble.rs", "firmware/src/counters.rs", "firmware/src/credentials.rs", "firmware/src/emulator.rs", "firmware/src/flash.rs",
    "firmware/src/guard.rs", "firmware/src/hci.rs", "firmware/src/journal.rs", "firmware/src/tls.rs", "web-page/src/link.rs",
    // Only the tool on a computer reads these, and it speaks English.
    "web-page/src/updates.rs", "firmware/src/updates.rs",
];
/// These are for developers.
const LOGS: [&str; 14] =
    ["log!", "log", "assert!", "assert_eq!", "assert_ne!", "debug_assert!", "panic!", "unreachable!", "expect", "include_str!", "include_bytes!", "concat!", "env!", "println!"];
/// Made while the program runs: a choice in miles, and what the server of the regions calls the continents.
const MADE: [&str; 10] =
    ["Every 5 miles", "Every 10 miles", "Africa", "Antarctica", "Asia", "Australia and Oceania", "Central America", "Europe", "North America", "South America"];

/// A text in a source file: the line it is on, and what it is given to, from the inside out.
struct Text {
    line: usize,
    text: String,
    given: Vec<String>,
}

/// All texts in Rust or JavaScript, without comments. In a template of JavaScript, the values are `{}`.
fn texts(source: &str, script: bool) -> Vec<Text> {
    let s: Vec<char> = source.chars().collect();
    let (mut out, mut open, mut i, mut line) = (vec![], Vec::<(char, String)>::new(), 0, 1);
    let mut templates: Vec<(usize, String)> = vec![];
    let word = |to: usize| -> String {
        let from = s[..to].iter().rposition(|c| !c.is_alphanumeric() && *c != '_' && *c != '!').map_or(0, |n| n + 1);
        s[from..to].iter().collect()
    };
    while i < s.len() {
        let c = s[i];
        // The end of a value in a template: its text goes on.
        let in_template = c == '`' || c == '}' && templates.last().is_some_and(|t| t.0 == open.len());
        if c == '\n' {
            line += 1;
        } else if c == '/' && s.get(i + 1) == Some(&'/') {
            i += s[i..].iter().position(|c| *c == '\n').unwrap_or(s.len() - i);
            continue;
        } else if script && in_template {
            let mut t = if c == '`' { String::new() } else { templates.pop().unwrap().1 + "{}" };
            i += 1;
            while s[i] != '`' && !(s[i] == '$' && s[i + 1] == '{') {
                line += (s[i] == '\n') as usize;
                t.push(s[i]);
                i += 1;
            }
            if s[i] == '`' {
                out.push(Text { line, text: t, given: vec!["`".into()] });
            } else {
                templates.push((open.len(), t));
                i += 1;
            }
        } else if c == '"' || script && c == '\'' {
            let raw = if script { 0 } else { s[..i].iter().rev().take_while(|c| **c == '#').count() };
            let raw = (!script && i > raw && s[i - raw - 1] == 'r').then_some(raw);
            let (begins, mut t) = (line, String::new());
            i += 1;
            loop {
                if s[i] == c && raw.is_none_or(|n| s[i + 1..].iter().take_while(|c| **c == '#').count() >= n) {
                    break;
                }
                line += (s[i] == '\n') as usize;
                if s[i] == '\\' && raw.is_none() {
                    i += 1;
                    match s[i] {
                        'n' => t.push('\n'),
                        'r' => t.push('\r'),
                        // The text goes on in the next line.
                        '\n' => {
                            line += 1;
                            i += s[i + 1..].iter().take_while(|c| c.is_whitespace()).count();
                        }
                        c => t.push(c),
                    }
                } else {
                    t.push(s[i]);
                }
                i += 1;
            }
            let given = open.iter().rev().take_while(|o| o.0 != '{').map(|o| o.1.clone()).collect();
            out.push(Text { line: begins, text: t, given });
        } else if c == '\'' {
            // A letter; a lifetime has no end.
            let n = if s[i + 1] == '\\' { 2 + s[i + 3..].iter().position(|c| *c == '\'').unwrap_or(0) } else { 1 };
            if s.get(i + n + 1) == Some(&'\'') {
                i += n + 1;
            }
        } else if "([{".contains(c) {
            open.push((c, word(i)));
        } else if ")]}".contains(c) {
            open.pop();
        }
        i += 1;
    }
    out
}

/// Where a word may mean something else: "Finish (place)" is what "Finish" means there.
const SENSES: [&str; 4] = ["place", "profile", "button", "battery"];
fn bare(key: &str) -> &str {
    key.strip_suffix(')').and_then(|k| k.rsplit_once(" (")).filter(|k| SENSES.contains(&k.1)).map_or(key, |k| k.0)
}
/// On one line.
fn flat(t: &str) -> String {
    t.replace('\n', "⏎").replace('\r', "")
}
/// Whether somebody may read this: two words, or one with a capital letter.
fn readable(t: &str) -> bool {
    let words: Vec<&str> = t.split(' ').collect();
    let plain = |w: &str| w.chars().count() > 1 && w.trim_end_matches(['.', ',', ':', '?', '!', '…']).chars().all(|c| c.is_alphabetic() || c == '\'' || c == '-');
    let capital = |w: &str| plain(w) && w.chars().next().is_some_and(char::is_uppercase) && w.chars().nth(1).is_some_and(char::is_lowercase);
    capital(words[0]) || words.windows(2).any(|w| plain(w[0]) && plain(w[1]))
}

fn files(dir: &Path, out: &mut Vec<(String, String)>) {
    let mut v: Vec<_> = fs::read_dir(dir).unwrap().map(|f| f.unwrap().path()).collect();
    v.sort();
    for p in v {
        let name = p.to_str().unwrap().replace('\\', "/");
        if name.ends_with("/tests") || name.ends_with("/tests.rs") {
        } else if p.is_dir() {
            files(&p, out);
        } else if name.ends_with(".rs") {
            let s = fs::read_to_string(&p).unwrap();
            let end = s.find("#[cfg(test)]\nmod tests {").unwrap_or(s.len());
            out.push((name, s[..end].into()));
        }
    }
}

/// What stands on the page itself, without the part for developers.
fn page_texts(page: &str) -> Vec<String> {
    let (head, _) = page.split_once("<script>").unwrap();
    let (_, body) = head.split_once("</style>").unwrap();
    let (before, after) = body.split_once("<section id=\"t-developer\"").unwrap();
    let body = [before, after.split_once("</section>").unwrap().1].concat();
    let mut out = vec![];
    for t in body.split('<').skip(1) {
        let (tag, text) = t.split_once('>').unwrap();
        out.push(text.trim().to_string());
        for a in ["placeholder=\"", "aria-label=\"", "title=\""] {
            out.extend(tag.split_once(a).map(|t| t.1.split('"').next().unwrap().to_string()));
        }
    }
    out.retain(|t| !t.is_empty());
    out
}

#[test]
fn every_text_is_in_every_language_and_none_is_left_over() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    speak(1);
    let keys: BTreeSet<&str> = all().map(|t| t.0).collect();
    let known: BTreeSet<&str> = keys.iter().map(|k| bare(k)).chain(keys.iter().copied()).collect();
    assert!(keys.len() > 1000);
    let english = include_str!("english.txt");
    let english: BTreeSet<&str> = english.lines().filter(|l| !l.is_empty() && !l.starts_with("# ")).collect();
    let (mut seen, mut forgotten) = (BTreeSet::from(MADE.map(String::from)), BTreeMap::<String, String>::new());
    let mut check = |at: String, t: &str, must: bool, shown: bool| {
        let one = flat(t);
        if (must || shown && readable(t)) && !known.contains(t) && !english.contains(one.trim()) && !SENSES.contains(&t) {
            forgotten.entry(one.clone()).or_insert(at);
        }
        seen.extend([one.trim().into(), one]);
    };

    let mut sources = vec![];
    for d in ["crates/velo-core/src", "crates/library/src", "crates/web-page/src", "firmware/src"] {
        files(&root.join(d), &mut sources);
    }
    for (name, s) in &sources {
        let short = name.rsplit_once("/../../").map_or(name.as_str(), |n| n.1);
        let shown = !SKIPPED.iter().any(|f| name.ends_with(f));
        for t in texts(s, false) {
            let given = |names: &[&str]| t.given.iter().any(|g| names.contains(&g.as_str()));
            let looked_up = t.given.first().is_some_and(|g| ["say!", "tr", "sense"].contains(&g.as_str())) && t.text.chars().filter(|c| c.is_alphabetic()).count() > 1;
            check(format!("{short}:{}", t.line), &t.text, looked_up && shown && !given(&["log!"]), shown && !given(&LOGS));
        }
    }
    let page = fs::read_to_string(root.join("crates/web-page/src/page.html")).unwrap();
    for t in page_texts(&page) {
        check("page.html".into(), &t, false, true);
    }
    let script = page.split_once("<script>").unwrap().1;
    let first = page.len() - script.len();
    let first = page[..first].matches('\n').count();
    for t in texts(script, true) {
        let looked_up = t.given.first().is_some_and(|g| ["T", "many", "sure"].contains(&g.as_str())) && readable(&t.text);
        check(format!("page.html:{}", first + t.line), &t.text, looked_up, !t.text.contains(['<', '=']) );
    }

    let over: Vec<_> = known.iter().filter(|k| !seen.contains(**k) && bare(k) == **k).collect();
    let unused: Vec<_> = english.iter().filter(|t| !seen.contains(**t)).collect();
    let forgotten: String = forgotten.iter().map(|(t, at)| format!("\n  {t}   ({at})")).collect();
    assert!(forgotten.is_empty(), "in no file of lang, and not in tests/english.txt: {forgotten}");
    assert!(over.is_empty(), "in the files of lang, but nowhere in the sources: {over:#?}");
    assert!(unused.is_empty(), "in tests/english.txt, but nowhere in the sources: {unused:#?}");
}

/// The mark that a Chinese one stands for.
fn latin(c: char) -> char {
    "。？：，".chars().zip(".?:,".chars()).find(|m| m.0 == c).map_or(c, |m| m.1)
}

#[test]
fn a_text_ends_as_the_english_one_does() {
    let end = |t: &str| t.trim_end_matches(['\u{a0}', '“', '”', '»', '"']).chars().last().map(latin).filter(|c| ".?…:,".contains(*c));
    let mut bad = vec![];
    for n in 1..LANGUAGES.len() {
        speak(n as u8);
        for (english, other) in all() {
            let edges = |t: &str| (t.starts_with(' '), t.ends_with(' '), t.starts_with([',', '，']));
            // A single word may be shortened.
            let long = english.split(' ').count() > 3;
            if long && end(english) != end(other) || edges(english) != edges(other) || other.contains("  ") && !english.contains("  ") {
                bad.push(format!("{}: {english} = {other}", LANGUAGES[n]));
            }
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}
