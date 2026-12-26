//! The heights of the ground for the squares of a storage folder: `sim heights STORE`.
use library::Library;

/// For all squares without; `each` hears how many are done of how many.
pub fn fetch(library: &Library, squares: &[(u32, u32)], each: &mut dyn FnMut(usize, usize) -> bool) -> Result<usize, String> {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as u32);
    library::ground::add(library, squares, now, &mut maps::get, &mut |n| each(n, squares.len()))
}
