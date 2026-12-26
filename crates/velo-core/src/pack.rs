//! A map file: one map and one optional route, in a small container with a checksum. On the unit it is a file on the
//! storage chip, of which only the tiles that are needed are read.
//!
//! ```text
//! "VPAK"  u16 version  u16 count  u32 total length  u32 CRC-32 of everything after these 16 bytes
//! count x { [u8;4] kind, u32 offset, u32 length, u32 zero }
//! the parts, each starting on a 16-byte boundary
//! ```
use crate::bytes::{crc32, Reader};
use alloc::vec::Vec;

pub const MAP: [u8; 4] = *b"MAP1";
pub const ROUTE: [u8; 4] = *b"RTE1";
const HEADER: usize = 16;

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum PackError {
    NotAPack,
    WrongVersion,
    Truncated,
    BadChecksum,
}

#[derive(Clone, Copy)]
pub struct Pack<'a> {
    data: &'a [u8],
    count: usize,
}

impl<'a> Pack<'a> {
    pub fn open(data: &'a [u8]) -> Result<Self, PackError> {
        let mut r = Reader::new(data);
        if r.take(4) != Some(b"VPAK") {
            return Err(PackError::NotAPack);
        }
        let head = (|| Some((r.u16()?, r.u16()?, r.u32()?, r.u32()?)))();
        let (version, count, total, crc) = head.ok_or(PackError::Truncated)?;
        if version != 1 {
            return Err(PackError::WrongVersion);
        }
        let data = data.get(..total as usize).ok_or(PackError::Truncated)?;
        if crc32(data.get(HEADER..).ok_or(PackError::Truncated)?) != crc {
            return Err(PackError::BadChecksum);
        }
        Ok(Self { data, count: count as usize })
    }

    pub fn part(&self, kind: [u8; 4]) -> Option<&'a [u8]> {
        (0..self.count).find_map(|i| {
            let mut r = Reader::at(self.data, HEADER + i * 16);
            let (k, off, len) = (r.take(4)?, r.u32()? as usize, r.u32()? as usize);
            (k == kind).then(|| self.data.get(off..off.checked_add(len)?)).flatten()
        })
    }
}

/// How much of a file `parts` needs to see.
pub const HEAD: usize = HEADER + 8 * 16;

/// The parts of a pack that is not in memory, from its first `HEAD` bytes (or all, if it is shorter): total
/// length, checksum, and (kind, offset, length) of each part. The checksum is not checked here.
#[allow(clippy::type_complexity)]
pub fn parts(head: &[u8]) -> Option<(u32, u32, Vec<([u8; 4], u32, u32)>)> {
    let mut r = Reader::new(head);
    if r.take(4)? != b"VPAK" || r.u16()? != 1 {
        return None;
    }
    let count = r.u16()?;
    let (total, crc) = (r.u32()?, r.u32()?);
    let mut out = Vec::new();
    for _ in 0..count.min(8) {
        let (kind, off, len) = (r.take(4)?.try_into().ok()?, r.u32()?, r.u32()?);
        r.u32()?;
        if off.checked_add(len)? > total {
            return None;
        }
        out.push((kind, off, len));
    }
    Some((total, crc, out))
}

pub fn build(parts: &[([u8; 4], &[u8])]) -> Vec<u8> {
    let mut body = Vec::new();
    let mut toc = Vec::new();
    let first = HEADER + parts.len() * 16;
    for (kind, data) in parts {
        while !(first + body.len()).is_multiple_of(16) {
            body.push(0);
        }
        toc.extend_from_slice(kind);
        toc.extend_from_slice(&((first + body.len()) as u32).to_le_bytes());
        toc.extend_from_slice(&(data.len() as u32).to_le_bytes());
        toc.extend_from_slice(&[0; 4]);
        body.extend_from_slice(data);
    }
    toc.extend_from_slice(&body);
    let mut out = Vec::from(*b"VPAK");
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&(parts.len() as u16).to_le_bytes());
    out.extend_from_slice(&((HEADER + toc.len()) as u32).to_le_bytes());
    out.extend_from_slice(&crc32(&toc).to_le_bytes());
    out.extend_from_slice(&toc);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_and_damage() {
        let mut p = build(&[(MAP, b"a map"), (ROUTE, b"a route")]);
        // Flash after the file reads as 0xFF: the pack must still open.
        let len = p.len();
        p.extend_from_slice(&[0xff; 64]);
        let k = Pack::open(&p).unwrap();
        assert_eq!(k.part(MAP), Some(&b"a map"[..]));
        assert_eq!(k.part(ROUTE), Some(&b"a route"[..]));
        assert_eq!(k.part(*b"NONE"), None);
        p[len - 1] ^= 1;
        assert_eq!(Pack::open(&p).err(), Some(PackError::BadChecksum));
        assert_eq!(Pack::open(&p[..40]).err(), Some(PackError::Truncated));
        assert_eq!(Pack::open(&[0xff; 64]).err(), Some(PackError::NotAPack));
    }
}
