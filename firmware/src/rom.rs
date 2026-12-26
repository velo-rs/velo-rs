//! The unpacker that is built into the chip. Its code is in the chip itself, so it leaves the cache to the data.
use std::ffi::{c_int, c_void};

unsafe extern "C" {
    /// miniz's, of which the chip has a copy: see `esp_rom/include/miniz.h`.
    fn tinfl_decompress(state: *mut c_void, from: *const u8, from_len: *mut usize, start: *mut u8, to: *mut u8, to_len: *mut usize, flags: u32) -> c_int;
}
/// The size of its state, `sizeof(tinfl_decompressor)`, rounded up, in words.
const STATE: usize = 11_264 / 4;
/// The output is one block and not a ring.
const WHOLE: u32 = 4;
const DONE: c_int = 0;

/// Unpacks raw deflate data into a block of just the right size; false if it is damaged or does not fit.
pub fn unpacker() -> Box<dyn FnMut(&[u8], &mut [u8]) -> bool> {
    let mut state = vec![0u32; STATE];
    Box::new(move |from, to| {
        // Its first word is the only one it wants cleared.
        state[0] = 0;
        let (mut n, mut m) = (from.len(), to.len());
        // SAFETY: the state is large enough, and it is told how much there is to read and to write, which it keeps to.
        let r = unsafe { tinfl_decompress(state.as_mut_ptr().cast(), from.as_ptr(), &mut n, to.as_mut_ptr(), to.as_mut_ptr(), &mut m, WHOLE) };
        r == DONE && m == to.len()
    })
}
