//! `sim find MAP.vpak.. --pos LAT,LON WORDS`: looks for a place.
use crate::memory;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::time::Instant;
use velo_core::geo::Pt;
use velo_core::map::Atlas;
use velo_core::search::{search, What, STOPS};

/// Counts what is read of a map: on the unit that takes the time, not the rest.
pub struct Counted(pub &'static [u8]);
static READS: AtomicUsize = AtomicUsize::new(0);
static BYTES: AtomicUsize = AtomicUsize::new(0);
impl velo_core::map::ReadAt for Counted {
    fn read_at(&self, at: u32, buf: &mut [u8]) -> bool {
        READS.fetch_add(1, Relaxed);
        BYTES.fetch_add(buf.len(), Relaxed);
        self.0.get(at as usize..at as usize + buf.len()).map(|b| buf.copy_from_slice(b)).is_some()
    }
}
pub fn find(maps: &Atlas, from: Pt, words: &str) {
    let what = STOPS.iter().find(|s| s.1 == words).map_or(What::Name(words.into()), |s| What::Stop(s.0));
    memory::start();
    let t = Instant::now();
    let mut told = vec![];
    let l = search(maps, from, &what, memory::room, &|| true, |l| told.push((l.len(), READS.load(Relaxed), BYTES.load(Relaxed) >> 10)));
    println!("{} reads, {} KB", READS.swap(0, Relaxed), BYTES.swap(0, Relaxed) >> 10);
    println!("\"{words}\": {} found, {:.0} ms, {} KB; on the way {told:?}", l.len(), t.elapsed().as_secs_f32() * 1000.0, memory::peak() >> 10);
    for f in l.iter().take(8) {
        println!("  {:32} {:28} {:6.1} km", f.name, f.about(), f.metres / 1000.0);
    }
}
