//! Checks a firmware image that arrived over the network, before anything is written.
//!
//! The image has to carry an Ed25519 signature made with the key that belongs to the firmware on the unit: its owner has it,
//! or GitHub for the releases. The code in the address of the web page travels unencrypted; the signature is what keeps
//! strangers out, and with a release, which anybody can offer, the questions on the screen.
use alloc::string::String;
use alloc::vec::Vec;
use ed25519_compact::{PublicKey, Signature, VerifyingState};

/// Our slot has nearly 8 MB. But the program runs from memory, which has 8 MB for everything.
pub const MAX_IMAGE: usize = 0x50_0000;
/// Without a storage chip an update has to fit in memory while it arrives, next to the program that is running.
pub const MAX_IN_MEMORY: usize = 0x30_0000;
/// Images are read in pieces of this size.
pub const PIECE: usize = 32 << 10;

/// Signed separately so the unit can reject an unknown sender before prompting or receiving a file.
pub fn offer(path: &str, size: usize, signature: &[u8]) -> Vec<u8> {
    let mut bytes = alloc::format!("velo-rs upload 1\n{path}\n{size}\n").into_bytes();
    bytes.extend_from_slice(signature);
    bytes
}

/// A signature as it is written in a text: 128 digits.
pub fn signature(hex: &str) -> Option<[u8; 64]> {
    let (pairs, []) = hex.as_bytes().as_chunks::<2>() else { return None };
    let mut s = [0; 64];
    if pairs.len() != s.len() || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    for (b, h) in s.iter_mut().zip(pairs) {
        *b = core::str::from_utf8(h).ok().and_then(|h| u8::from_str_radix(h, 16).ok())?;
    }
    Some(s)
}

/// A firmware image, in memory or in a file.
pub trait Image {
    fn size(&self) -> usize;
    /// Fills all of `b` with what begins at `at`.
    fn read(&mut self, at: usize, b: &mut [u8]) -> Result<(), &'static str>;
}
impl Image for &[u8] {
    fn size(&self) -> usize {
        self.len()
    }
    fn read(&mut self, at: usize, b: &mut [u8]) -> Result<(), &'static str> {
        b.copy_from_slice(at.checked_add(b.len()).and_then(|end| self.get(at..end)).ok_or("it is too short")?);
        Ok(())
    }
}

impl Image for Vec<u8> {
    fn size(&self) -> usize {
        self.len()
    }
    fn read(&mut self, at: usize, b: &mut [u8]) -> Result<(), &'static str> {
        self.as_slice().read(at, b)
    }
}

/// Follows an image while it is read from its beginning to its end, and says at the end whether it is ours.
pub struct Proof(VerifyingState);
impl Proof {
    pub fn new(signature: &[u8], key: &[u8; 32]) -> Result<Self, &'static str> {
        let signature = Signature::from_slice(signature).map_err(|_| "the signature is missing")?;
        PublicKey::from_slice(key).and_then(|k| k.verify_incremental(&signature)).map(Self).map_err(|_| "the signature is wrong")
    }
    pub fn add(&mut self, b: &[u8]) {
        self.0.absorb(b);
    }
    #[inline(never)]
    pub fn good(&self) -> Result<(), &'static str> {
        self.0.verify().map_err(|_| "the signature is wrong")
    }
}

/// The version of the image, or why it is refused.
#[inline(never)]
pub fn check(image: &mut dyn Image, signature: &[u8], key: &[u8; 32]) -> Result<String, &'static str> {
    let mut proof = Proof::new(signature, key)?;
    let size = image.size();
    if !(4096..=MAX_IMAGE).contains(&size) {
        return Err("the size is wrong");
    }
    let mut b = Vec::new();
    crate::memory::exactly(&mut b, PIECE).map_err(|_| "there is not enough memory")?;
    b.resize(PIECE, 0);
    for at in (0..size).step_by(PIECE) {
        let b = &mut b[..PIECE.min(size - at)];
        image.read(at, b)?;
        proof.add(b);
    }
    proof.good()?;
    // From here on the image is known to be ours; what follows guards against sending the wrong file.
    describe(image).ok_or("this is not a program for this unit")
}

/// The version, if this is a complete image of this firmware for this chip.
pub fn describe(d: &mut dyn Image) -> Option<String> {
    let mut head = [0; 112];
    d.read(0, &mut head).ok()?;
    let text = |at: usize| core::str::from_utf8(head[at..at + 32].split(|b| *b == 0).next()?).ok();
    // ESP32-S3 is chip 9.
    if head[0] != 0xe9 || head[12..14] != [9, 0] || head[32..36] != 0xABCD_5432u32.to_le_bytes() || text(80)? != "velo-fw" {
        return None;
    }
    let mut p = 24usize;
    for _ in 0..head[1] {
        let mut n = [0; 4];
        d.read(p.checked_add(4)?, &mut n).ok()?;
        p = p.checked_add(8)?.checked_add(u32::from_le_bytes(n) as usize)?;
        if p > d.size() {
            return None;
        }
    }
    // Checksum at the end of a 16-byte block, then the SHA-256.
    let end = p + 16 - p % 16 + if head[23] == 1 { 32 } else { 0 };
    (end == d.size()).then(|| text(48).map(String::from))?
}

/// A part of the program that is not in the image but on the storage chip, and is loaded when it is needed. It is
/// signed like the image, and belongs to one version of it.
///
/// "VPRT", 1; the name, the version, both with their length before them; the content; 64 bytes of signature over
/// all of that. An image begins differently, so neither can be taken for the other.
pub const PART: &[u8; 5] = b"VPRT\x01";
/// Nothing that is loaded into memory whole may be larger.
pub const MAX_PART: usize = 1 << 20;

/// The beginning of a part. What follows is the content, then the signature.
pub fn part_head(name: &str, version: &str) -> Vec<u8> {
    let mut o = PART.to_vec();
    for t in [name, version] {
        o.push(t.len() as u8);
        o.extend_from_slice(t.as_bytes());
    }
    o
}
/// The content of the part called `name` for this `version`, if it is whole and ours.
pub fn part<'a>(d: &'a [u8], name: &str, version: &str, key: &[u8; 32]) -> Result<&'a [u8], &'static str> {
    let (signed, signature) = d.split_at_checked(d.len().wrapping_sub(64)).ok_or("it is too short")?;
    let mut proof = Proof::new(signature, key)?;
    proof.add(signed);
    proof.good()?;
    signed.strip_prefix(&part_head(name, version)[..]).ok_or("it belongs to another version")
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::{vec, vec::Vec};
    use ed25519_compact::{KeyPair, Seed};

    fn image(project: &str) -> Vec<u8> {
        let mut d = vec![0u8; 24 + 8 + 8000];
        d[0] = 0xe9;
        d[1] = 1;
        d[12] = 9;
        d[23] = 1;
        d[28..32].copy_from_slice(&8000u32.to_le_bytes());
        d[32..36].copy_from_slice(&0xABCD_5432u32.to_le_bytes());
        d[48..53].copy_from_slice(b"1.2.3");
        d[80..80 + project.len()].copy_from_slice(project.as_bytes());
        d.resize(d.len() + 16 - d.len() % 16 + 32, 0);
        d
    }

    #[test]
    fn only_our_own_signed_program_is_accepted() {
        let (ours, theirs) = (KeyPair::from_seed(Seed::new([1; 32])), KeyPair::from_seed(Seed::new([2; 32])));
        let good = image("velo-fw");
        let sign = |k: &KeyPair, d: &[u8]| k.sk.sign(d, None);
        assert_eq!(check(&mut &good[..], &*sign(&ours, &good), &ours.pk), Ok("1.2.3".into()));
        assert_eq!(check(&mut &good[..], &*sign(&theirs, &good), &ours.pk), Err("the signature is wrong"));
        assert_eq!(check(&mut &good[..], &[], &ours.pk), Err("the signature is missing"));
        let s = sign(&ours, &good);
        let mut bad = good.clone();
        bad[5000] ^= 1;
        assert_eq!(check(&mut &bad[..], &*s, &ours.pk), Err("the signature is wrong"));
        let other = image("something");
        assert_eq!(check(&mut &other[..], &*sign(&ours, &other), &ours.pk), Err("this is not a program for this unit"));
        let mut cut = &good[..good.len() - 1];
        let s = sign(&ours, cut);
        assert_eq!(check(&mut cut, &*s, &ours.pk), Err("this is not a program for this unit"));
        let big = vec![0xe9; MAX_IMAGE + 1];
        assert_eq!(check(&mut &big[..], &*sign(&ours, &big), &ours.pk), Err("the size is wrong"));
        // One of several pieces.
        let mut long = good.clone();
        long[28..32].copy_from_slice(&(8000u32 + 4 * PIECE as u32).to_le_bytes());
        long.splice(100..100, vec![7; 4 * PIECE]);
        // What it is called stays where it was.
        assert_eq!(check(&mut &long[..], &*sign(&ours, &long), &ours.pk), Ok("1.2.3".into()));
        let s = sign(&ours, &long);
        *long.last_mut().unwrap() ^= 1;
        assert_eq!(check(&mut &long[..], &*s, &ours.pk), Err("the signature is wrong"));
    }

    #[test]
    fn a_part_of_the_program_belongs_to_one_version_of_it() {
        let (ours, theirs) = (KeyPair::from_seed(Seed::new([1; 32])), KeyPair::from_seed(Seed::new([2; 32])));
        let make = |k: &KeyPair, name: &str, version: &str| {
            let mut d = part_head(name, version);
            d.extend_from_slice(b"hello");
            let s = k.sk.sign(&d, None);
            d.extend_from_slice(&*s);
            d
        };
        let good = make(&ours, "page", "1.0.0");
        assert_eq!(part(&good, "page", "1.0.0", &ours.pk), Ok(&b"hello"[..]));
        assert_eq!(part(&good, "page", "1.0.1", &ours.pk), Err("it belongs to another version"));
        assert_eq!(part(&good, "font", "1.0.0", &ours.pk), Err("it belongs to another version"));
        assert_eq!(part(&make(&theirs, "page", "1.0.0"), "page", "1.0.0", &ours.pk), Err("the signature is wrong"));
        for i in 0..good.len() {
            let mut bad = good.clone();
            bad[i] ^= 4;
            assert!(part(&bad, "page", "1.0.0", &ours.pk).is_err() && part(&good[..i], "page", "1.0.0", &ours.pk).is_err());
        }
        // A signed image is no part, whatever it is called.
        let i = image("velo-fw");
        let mut d = i.clone();
        d.extend_from_slice(&*ours.sk.sign(&i, None));
        assert!(part(&d, "page", "1.0.0", &ours.pk).is_err());
    }
}
