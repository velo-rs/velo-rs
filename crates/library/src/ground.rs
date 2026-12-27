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
                    return Err("The elevation data cannot be read".into());
                }
            }
        }
        library.save_heights(*s, date, &tiles)?;
    }
    each(squares.len());
    Ok(squares.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use velo_core::geo::Pt;
    use velo_core::heights::{sample::png, Heights};
    use velo_core::online::square_bounds;

    #[test]
    fn heights_are_fetched_square_by_square() {
        let dir = std::env::temp_dir().join(format!("velo-ground-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let l = Library::new(&dir, |_| Some((4 << 30, 3 << 30)));
        let squares = [(264, 181), (265, 181), (266, 181)];
        let of = |s: (u32, u32), n: usize| url(s, n);
        let good = |u: &str| Ok(Some(png(|_, _| if u.contains("/528/") { 100 } else { 300 }, 3)));
        // One tile is damaged on its way, once; another one is sea, and the server does not have it.
        let (mut asked, mut heard) = (vec![], vec![]);
        let mut get = |u: &str| {
            asked.push(u.to_string());
            if u == of(squares[0], 2) && asked.iter().filter(|a| *a == u).count() == 1 {
                return Ok(Some(b"no picture".to_vec()));
            }
            if u == of(squares[1], 3) { Ok(None) } else { good(u) }
        };
        assert_eq!(add(&l, &squares[..2], 9, &mut get, &mut |n| { heard.push(n); true }), Ok(2));
        assert_eq!((asked.len(), heard), (9, vec![0, 1, 2]));
        let at = |s: (u32, u32), x: i32, y: i32| {
            let b = square_bounds(s);
            Heights::new(l.heights()).at(Pt::new(b.x0 + (b.x1 - b.x0) / 4 * x, b.y0 + (b.y1 - b.y0) / 4 * y)).map(|h| h.round())
        };
        assert_eq!((at(squares[0], 1, 1), at(squares[0], 3, 3), at(squares[1], 3, 1)), (Some(100.0), Some(300.0), Some(300.0)));
        assert_eq!(l.height_squares().len(), 2);
        // Stopped in between: what is there stays.
        l.delete_maps(&[], &mut |_| ()).unwrap();
        assert!(l.height_squares().is_empty());
        assert_eq!(add(&l, &squares, 9, &mut |u| good(u), &mut |n| n < 1), Ok(1));
        assert_eq!(l.height_squares(), squares[..1]);
        // Damaged twice, and no answer at all.
        let e = add(&l, &squares[1..], 9, &mut |_| Ok(Some(vec![1, 2, 3])), &mut |_| true);
        assert_eq!(e, Err("The elevation data cannot be read".into()));
        assert_eq!(add(&l, &squares[1..], 9, &mut |_| Err("no answer".into()), &mut |_| true), Err("no answer".into()));
        // No room.
        let full = Library::new(&dir, |_| Some((4 << 30, velo_core::storage::KEEP_FREE)));
        assert_eq!(add(&full, &squares[1..], 9, &mut |u| good(u), &mut |_| true), Err("the storage is full".into()));
        assert_eq!(l.height_squares(), squares[..1]);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
