//! Makes the tables of the languages from the files in `lang`: the English texts in order, and for each language what they are
//! called there. A mistake in one of the files ends the build.
use std::collections::BTreeMap;
use std::{env, fs, path::Path};

/// In the order of `lang::LANGUAGES`, without English.
const FILES: [&str; 3] = ["de", "fr", "it"];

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
    let mut o = format!("static ENGLISH: [&str; {n}] = [\n{}];\nstatic OTHERS: [[&str; {n}]; {}] = [", list(all[0].keys().collect()), all.len());
    for t in &all {
        o += &format!("[\n{}],\n", list(t.values().collect()));
    }
    fs::write(Path::new(&env::var("OUT_DIR").unwrap()).join("lang.rs"), o + "];\n").unwrap();
}
