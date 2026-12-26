//! The touch controller's report (Hynitron CST3240, register 0xD000).
//!
//! The first finger is confirmed on this kind of unit. The second finger's place in the report comes from
//! the controller family's public drivers and still has to be seen on the unit; if the panel never fills
//! it in, everything simply behaves as with one finger.

/// Bytes to read: finger one (5), count (1), marker (1), finger two (5).
pub const REPORT: usize = 12;

/// The fingers in a report and how many there are.
pub fn fingers(b: &[u8; REPORT], w: i32, h: i32) -> ([(i32, i32); 2], usize) {
    let mut out = [(0, 0); 2];
    let mut n = 0;
    // An empty or unanswered read is all zeros or all ones.
    let count = b[5] & 0x7f;
    for (i, at) in [0usize, 7].into_iter().enumerate() {
        let f = &b[at..at + 4];
        if f[0] & 0x0f != 0x06 || (i == 1 && !(2..=5).contains(&count)) {
            continue;
        }
        let (x, y) = ((f[1] as i32) << 4 | f[3] as i32 >> 4, (f[2] as i32) << 4 | f[3] as i32 & 15);
        if x < w + 16 && y < h + 16 {
            out[n] = (x.min(w - 1), y.min(h - 1));
            n += 1;
        }
    }
    (out, n)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn none_one_and_two_fingers() {
        assert_eq!(fingers(&[0; 12], 240, 320).1, 0);
        assert_eq!(fingers(&[0xff; 12], 240, 320).1, 0);
        // x = 0x07_8 = 120, y = 0x0c_8 = 200
        let one = [0x06, 0x07, 0x0c, 0x88, 40, 0x81, 0xab, 0, 0, 0, 0, 0];
        assert_eq!(fingers(&one, 240, 320), ([(120, 200), (0, 0)], 1));
        let two = [0x06, 0x07, 0x0c, 0x88, 40, 0x82, 0xab, 0x16, 0x01, 0x02, 0x34, 9];
        assert_eq!(fingers(&two, 240, 320), ([(120, 200), (19, 36)], 2));
        // The first finger has lifted and the second is still down.
        let second = [0x00, 0, 0, 0, 0, 0x82, 0xab, 0x16, 0x01, 0x02, 0x34, 9];
        assert_eq!(fingers(&second, 240, 320), ([(19, 36), (0, 0)], 1));
    }
}
