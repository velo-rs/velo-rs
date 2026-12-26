//! Bounds-checked little-endian reading. Every read returns `None` past the end, so a damaged map or
//! route can never panic the unit. The writers are used by the PC tool.
use alloc::vec::Vec;

#[derive(Clone, Copy)]
pub struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }
    pub fn at(data: &'a [u8], pos: usize) -> Self {
        Self { data, pos }
    }
    pub fn pos(&self) -> usize {
        self.pos
    }
    pub fn is_empty(&self) -> bool {
        self.pos >= self.data.len()
    }
    pub fn left(&self) -> usize {
        self.data.len().saturating_sub(self.pos)
    }
    pub fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let end = self.pos.checked_add(n)?;
        let s = self.data.get(self.pos..end)?;
        self.pos = end;
        Some(s)
    }
    pub fn u8(&mut self) -> Option<u8> {
        let b = *self.data.get(self.pos)?;
        self.pos += 1;
        Some(b)
    }
    pub fn u16(&mut self) -> Option<u16> {
        self.take(2).map(|b| u16::from_le_bytes([b[0], b[1]]))
    }
    pub fn u32(&mut self) -> Option<u32> {
        self.take(4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }
    pub fn i32(&mut self) -> Option<i32> {
        self.u32().map(|v| v as i32)
    }
    /// Unsigned LEB128, at most 32 bits.
    #[inline(always)]
    pub fn var(&mut self) -> Option<u32> {
        // Most numbers in a map are one byte.
        let b = *self.data.get(self.pos)? as u32;
        self.pos += 1;
        if b < 0x80 { Some(b) } else { self.var_rest(b & 0x7f) }
    }
    #[inline]
    fn var_rest(&mut self, mut v: u32) -> Option<u32> {
        let rest = self.data.get(self.pos..)?;
        for (i, &b) in rest.iter().take(4).enumerate() {
            v |= ((b & 0x7f) as u32) << (7 * i + 7);
            if b < 0x80 {
                self.pos += i + 1;
                return Some(v);
            }
        }
        None
    }
    /// Zigzag signed LEB128.
    #[inline(always)]
    pub fn svar(&mut self) -> Option<i32> {
        self.var().map(|v| ((v >> 1) as i32) ^ -((v & 1) as i32))
    }
    /// Goes over so many of them.
    pub fn skip_vars(&mut self, n: usize) -> Option<()> {
        let rest = self.data.get(self.pos..)?;
        let mut left = n;
        for (i, b) in rest.iter().enumerate() {
            if left == 0 {
                self.pos += i;
                return Some(());
            }
            left -= (*b < 0x80) as usize;
        }
        self.pos = self.data.len();
        (left == 0).then_some(())
    }
    /// A string with a varint length. Invalid UTF-8 reads as empty rather than failing the feature.
    pub fn string(&mut self) -> Option<&'a str> {
        let n = self.var()? as usize;
        self.take(n).map(|b| core::str::from_utf8(b).unwrap_or(""))
    }
}

pub fn put_var(out: &mut Vec<u8>, mut v: u32) {
    while v >= 0x80 {
        out.push(v as u8 | 0x80);
        v >>= 7;
    }
    out.push(v as u8);
}
pub fn put_svar(out: &mut Vec<u8>, v: i32) {
    put_var(out, ((v << 1) ^ (v >> 31)) as u32);
}
pub fn put_string(out: &mut Vec<u8>, s: &str) {
    put_var(out, s.len() as u32);
    out.extend_from_slice(s.as_bytes());
}

/// CRC-32 (IEEE), bit by bit with a nibble table: small, and fast enough for a one-off check at start.
pub fn crc32(data: &[u8]) -> u32 {
    crc32_update(0, data)
}
pub fn crc32_update(crc: u32, data: &[u8]) -> u32 {
    const T: [u32; 16] = {
        let mut t = [0u32; 16];
        let mut i = 0;
        while i < 16 {
            let mut c = i as u32;
            let mut k = 0;
            while k < 4 {
                c = if c & 1 != 0 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 };
                k += 1;
            }
            t[i] = c;
            i += 1;
        }
        t
    };
    let mut c = !crc;
    for &b in data {
        c ^= b as u32;
        c = T[(c & 15) as usize] ^ (c >> 4);
        c = T[(c & 15) as usize] ^ (c >> 4);
    }
    !c
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn varints_round_trip() {
        for v in [0, 1, -1, 63, -64, 64, 8191, -8192, i32::MAX, i32::MIN, 123_456_789] {
            let mut b = Vec::new();
            put_svar(&mut b, v);
            let mut r = Reader::new(&b);
            assert_eq!(r.svar(), Some(v));
            assert!(r.is_empty());
        }
    }

    #[test]
    fn reading_past_the_end_is_none() {
        let mut r = Reader::new(&[0x80, 0x80]);
        assert_eq!(r.var(), None);
        assert_eq!(Reader::new(&[5, b'a']).string(), None);
        assert_eq!(Reader::at(&[1, 2], 9).u8(), None);
    }

    #[test]
    fn crc32_check_value() {
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
    }
}
