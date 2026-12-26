//! The page is sent compressed: every browser unpacks it. For the unit, tools/pack_page.py does the same.
use std::{env, fs, path::Path};

fn main() {
    println!("cargo:rerun-if-changed=src/page.html");
    println!("cargo:rerun-if-changed=build.rs");
    if env::var_os("CARGO_FEATURE_PAGE_INSIDE").is_none() {
        return;
    }
    let page = fs::read("src/page.html").unwrap();
    let mut out = vec![0x1f, 0x8b, 8, 0, 0, 0, 0, 0, 2, 0xff];
    out.extend(miniz_oxide::deflate::compress_to_vec(&page, 10));
    let crc = !page.iter().fold(!0u32, |c, b| (0..8).fold(c ^ *b as u32, |c, _| if c & 1 == 1 { c >> 1 ^ 0xedb8_8320 } else { c >> 1 }));
    out.extend(crc.to_le_bytes());
    out.extend((page.len() as u32).to_le_bytes());
    fs::write(Path::new(&env::var("OUT_DIR").unwrap()).join("page.html.gz"), out).unwrap();
}
