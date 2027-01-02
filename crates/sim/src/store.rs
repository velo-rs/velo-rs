//! What a storage folder holds and gets: rides of the stock firmware, heights, letters.
use crate::*;

/// `takerides STORE`: copies the rides of the stock firmware, and says how long that takes and whether all can be read.
pub fn take_rides(a: &Args) -> Result<(), String> {
    let l = library::Library::new(a.word(1)?, |_| Some((3_827_957_760, 2_830_000_000)));
    let t = std::time::Instant::now();
    println!("copied and not readable: {:?} in {:?}", l.take_rides(|_, _| ())?, t.elapsed());
    for (i, r) in l.rides().iter().enumerate() {
        let s = l.story(&r.name, 1500)?;
        println!("{i}: {} KB, {:.1} km, {} s, {:.0} m up, {} points, {} heights, {} laps", r.bytes / 1024, r.metres / 1000.0, r.moving_ms / 1000, r.climbed, s.ridden.pts.len(), s.ridden.ele.len(), s.laps.len());
    }
    Ok(())
}

/// The heights of the squares without, or of one: `sim heights STORE [X,Y]`.
pub fn heights(a: &Args) -> Result<(), String> {
    let l = library::Library::new(a.word(1)?, |_| Some((4 << 30, 3 << 30)));
    let one = a.0.get(2).and_then(|s| s.split_once(',')).and_then(|(x, y)| Some((x.parse().ok()?, y.parse().ok()?)));
    let n = ground::fetch(&l, &one.map_or(l.without_heights(), |s| vec![s]), &mut |n, of| {
        println!("{n} of {of}");
        true
    })?;
    println!("Elevation added: {n} squares");
    Ok(())
}

/// Fetches the first so many of the files with more letters. `each` hears how many kilobytes are here, of how many, and says whether to go on.
pub fn letters(l: &library::Library, files: usize, each: &dyn Fn(usize, usize) -> bool) -> Result<(), String> {
    use library::letters::{fetch, Arriving};
    use velo_core::letters::FACES;
    struct Pieces(Vec<u8>, usize);
    impl Arriving for Pieces {
        fn next(&mut self) -> Result<&[u8], String> {
            let from = self.1;
            self.1 = (from + (64 << 10)).min(self.0.len());
            Ok(&self.0[from..self.1])
        }
    }
    let faces = &FACES[..files];
    let all = faces.iter().filter(|f| !l.has_letters(f)).map(|f| f.bytes as usize).sum::<usize>() / 1000;
    let mut open = |url: &str, from: u32| {
        let d = maps::curl(&["-r", &format!("{from}-"), url]).ok_or("The server for the letters does not answer")?;
        Ok((from, Box::new(Pieces(d, 0)) as Box<dyn Arriving>))
    };
    fetch(l, faces, &mut open, &mut |n| each(n as usize / 1000, all), &mut |_| ())
}
