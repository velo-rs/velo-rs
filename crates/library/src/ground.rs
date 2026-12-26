//! Fetches the heights of the ground for squares of the map. The unit and the simulator bring their own way to ask a server.
use crate::Library;
use velo_core::heights::{read_png, url};

/// Asks for a file: `None` if the server says that there is no such one.
pub type Get<'g> = &'g mut dyn FnMut(&str) -> Result<Option<Vec<u8>>, String>;

/// Gets them for each of these squares. `each` hears how many are done, and says whether to go on. Returns how many are new.
pub fn add(library: &Library, squares: &[(u32, u32)], date: u32, get: Get, each: &mut dyn FnMut(usize) -> bool) -> Result<usize, String> {
    for (i, s) in squares.iter().enumerate() {
        if !each(i) {
            return Ok(i);
        }
        let mut tiles: [Option<Vec<i16>>; 4] = Default::default();
        for (n, t) in tiles.iter_mut().enumerate() {
            // One that is not there is sea; one that is damaged is asked for once more.
            for last in [false, true] {
                let Some(png) = get(&url(*s, n))? else { break };
                *t = read_png(&png);
                if t.is_some() {
                    break;
                } else if last {
                    return Err("The heights were not understood".into());
                }
            }
        }
        library.save_heights(*s, date, &tiles)?;
    }
    each(squares.len());
    Ok(squares.len())
}
