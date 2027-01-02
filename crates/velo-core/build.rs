//! Makes the tables of the languages from the files in `lang`: the English texts in order, and for each language what they are
//! called there, packed. A mistake in one of the files ends the build.
use std::collections::{BTreeMap, BTreeSet};
use std::{env, fs, path::Path};

/// In the order of `lang::LANGUAGES`, without English.
const FILES: [&str; 4] = ["de", "fr", "it", "zh"];

fn read(code: &str) -> BTreeMap<String, String> {
    let name = format!("lang/{code}.txt");
    println!("cargo:rerun-if-changed={name}");
    let mut all = BTreeMap::new();
    for (i, l) in fs::read_to_string(&name).unwrap_or_else(|e| panic!("{name}: {e}")).lines().enumerate() {
        if l.trim().is_empty() || l.starts_with('#') {
            continue;
        }
        let at = format!("crates/velo-core/{name}:{}", i + 1);
        let (english, other) = l.split_once(" = ").unwrap_or_else(|| panic!("{at}: there is no \" = \" in this line"));
        assert!(!english.is_empty() && !other.trim().is_empty(), "{at}: a side is empty");
        // Values may change places, with their numbers; but each has to be there.
        let holes = |t: &str| t.matches('{').count();
        assert!(holes(english) == holes(other), "{at}: not as many values as in the English text");
        let old = all.insert(english.to_string(), other.to_string());
        assert!(old.is_none(), "{at}: \"{english}\" is there twice");
    }
    all
}

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    let all = FILES.map(read);
    for (code, t) in FILES.iter().zip(&all) {
        for (other, o) in FILES.iter().zip(&all) {
            let missing: Vec<_> = o.keys().filter(|k| !t.contains_key(*k)).collect();
            assert!(missing.is_empty(), "crates/velo-core/lang/{code}.txt does not have what is in {other}.txt: {missing:#?}");
        }
    }
    let list = |v: Vec<&String>| v.iter().map(|t| format!("{t:?},\n")).collect::<String>();
    let n = all[0].len();
    let out = env::var("OUT_DIR").unwrap();
    let mut o = format!("static ENGLISH: [&str; {n}] = [\n{}];\n/// Each language, and how long it is when it is unpacked.\nstatic PACKED: [(&[u8], usize); {}] = [", list(all[0].keys().collect()), all.len());
    for (code, t) in FILES.iter().zip(&all) {
        // A zero ends each text.
        let texts: String = t.values().map(|t| format!("{t}\0")).collect();
        assert!(texts.len() <= u16::MAX.into() && texts.matches('\0').count() == n, "crates/velo-core/lang/{code}.txt is too long, or has a zero in it");
        fs::write(Path::new(&out).join(code), miniz_oxide::deflate::compress_to_vec(texts.as_bytes(), 10)).unwrap();
        o += &format!("(include_bytes!(concat!(env!(\"OUT_DIR\"), \"/{code}\")), {}), ", texts.len());
    }
    // Which Chinese characters these texts need: the program does not have them itself (see `hanzi`).
    let zh = &all[FILES.iter().position(|f| *f == "zh").unwrap()];
    let signs: BTreeSet<char> = zh.values().flat_map(|t| t.chars()).filter(|c| *c >= '\u{2e80}').collect();
    o += &format!("];\n/// The Chinese characters in these texts, in order.\npub static HANZI: &str = {:?};\n", signs.into_iter().collect::<String>());
    fs::write(Path::new(&out).join("lang.rs"), o).unwrap();
}
