//! `sim lean PACKAGE.mbtiles [N]`: converts the N largest tiles of a package, or of a folder of `ZOOM_X_Y.pbf`, with too little memory. Each larger piece that the
//! converter asks for is refused once, in turn. It has to say so, and to give the same tile once there is room again.
//! It also measures what a tile really needs.
use crate::memory::{peak, start, ASKED, REFUSE};
use std::sync::atomic::Ordering::Relaxed;
use velo_core::mvt::{self, Converter};
use velo_core::package::Package;

pub fn run(package: &str, count: usize) -> Result<(), String> {
    use std::io::Read;
    let (mut p, mut b, mut v) = (Package::default(), vec![0; 1 << 20], Vec::<(usize, u8, Vec<u8>)>::new());
    let folder = std::fs::read_dir(package).ok();
    for e in folder.into_iter().flatten().flatten() {
        let z = e.file_name().to_string_lossy().split('_').next().and_then(|z| z.parse().ok());
        if let (Some(z), Ok(d)) = (z, std::fs::read(e.path())) {
            v.push((mvt::unpacked_len(&d).unwrap_or(d.len()), z, d));
        }
    }
    let mut f = std::fs::File::open(package).map_err(|e| e.to_string())?;
    while v.is_empty() || p.seen > 0 {
        let n = f.read(&mut b).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        p.feed(&b[..n], &mut |a| matches!(a.z, 9 | 12 | 14), &mut |a, _, d| v.push((mvt::unpacked_len(&d).unwrap_or(0), a.z, d))).map_err(|e| e.text().to_string())?;
        // The largest ones are enough, and all of a package would be too many.
        if v.len() > 40 * count {
            v.sort_by_key(|t| std::cmp::Reverse(t.0));
            v.truncate(20 * count);
        }
    }
    v.sort_by_key(|t| std::cmp::Reverse(t.0));
    v.retain(|t| Converter::default().convert(&t.2, t.1).is_ok());
    let (mut worst, mut refusals, mut short) = (0.0f32, 0, 0);
    for (n, (len, z, d)) in v.iter().enumerate() {
        start();
        let whole = Converter::default().convert(d, *z).map_err(|_| "a tile is damaged")?;
        let used = peak();
        worst = worst.max(used as f32 / mvt::needs(d) as f32);
        short += (used > mvt::needs(d)) as u32;
        if n % (v.len() / 12).max(1) == 0 || used > mvt::needs(d) {
            println!("z{z:<2} {:4} KB packed, {:4} KB unpacked, {:4} KB used, {:4} KB said, {:3} KB as ours", d.len() >> 10, len >> 10, used >> 10, mvt::needs(d) >> 10, whole.len() >> 10);
        }
        if n >= count {
            continue;
        }
        let mut c = Converter::default();
        for k in 1.. {
            ASKED.store(0, Relaxed);
            REFUSE.store(k, Relaxed);
            let r = c.convert(d, *z);
            REFUSE.store(0, Relaxed);
            if ASKED.load(Relaxed) < k {
                break;
            }
            refusals += 1;
            if r != Err(mvt::BadTile::NoRoom) {
                return Err(format!("piece {k} was refused, and the answer was {}", if r.is_ok() { "a tile" } else { "that it is damaged" }));
            }
            if c.convert(d, *z).as_ref() != Ok(&whole) {
                return Err("another tile after a refusal".into());
            }
            c = Converter::default();
        }
    }
    println!("{} tiles measured, at most {:.0}% of what was said, {short} above it; {} tiles with {refusals} refusals: all noticed, and the same tile afterwards", v.len(), worst * 100.0, count.min(v.len()));
    Ok(())
}
