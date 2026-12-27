//! Our slot in flash: the program at its start and one sector of settings at the end. This file is the only one
//! that writes to flash, and it cannot reach anything outside the slot. Maps are on the storage chip.
use esp_idf_svc::sys::*;
use velo_core::net::{Config, Sealed, CONFIG_ROOM};
use velo_core::online::SECTOR;
use velo_core::update::{Image, Proof, MAX_IMAGE, PIECE as PART};

/// The settings are kept twice, in the last two sectors of the slot, so that a power cut in the middle of
/// saving leaves one of them whole.
const COPIES: usize = 2;
const _: () = assert!(CONFIG_ROOM == SECTOR);

/// The slot and its size. Only the second one will do: the first holds the stock firmware.
fn slot() -> Result<(*const esp_partition_t, usize), String> {
    // SAFETY: returns a pointer that stays valid for the whole run, or null.
    let p = unsafe { esp_ota_get_running_partition() };
    let size = unsafe { p.as_ref() }.map_or(0, |p| p.size as usize);
    if unsafe { p.as_ref() }.map_or(true, |p| p.subtype != esp_partition_subtype_t_ESP_PARTITION_SUBTYPE_APP_OTA_1) {
        return Err("not running from the second slot; nothing will be written".into());
    }
    if size < MAX_IMAGE + COPIES * SECTOR || size % SECTOR != 0 {
        return Err("not running from a slot with room for the settings".into());
    }
    Ok((p, size))
}

/// Replaces this very program. It can, because the running copy is in external memory (see
/// `CONFIG_SPIRAM_XIP_FROM_PSRAM`). The first sector goes first and comes back last: a slot without it is
/// not a program to the bootloader, which then starts the stock firmware. So whenever the power goes, the
/// unit starts either the new program or the stock one, never half of one. The signature is checked once more over
/// what is really written, before that first sector.
#[inline(never)]
pub fn install(image: &mut dyn Image, signature: &[u8], key: &[u8; 32]) -> Result<(), String> {
    let (p, _) = slot()?;
    let size = image.size();
    if !(SECTOR..=MAX_IMAGE).contains(&size) {
        return Err("the size is wrong".into());
    }
    // No second copy of the image: after an hour of riding there is no room for one. And everything that is needed
    // is there before the first byte of the old program goes.
    let room = || -> Result<Vec<u8>, String> {
        let mut v = Vec::new();
        velo_core::memory::exactly(&mut v, PART).map_err(|_| "there is not enough memory".to_string())?;
        v.resize(PART, 0);
        Ok(v)
    };
    let (mut part, mut back) = (room()?, room()?);
    let mut proof = Proof::new(signature, key)?;
    let bad = |what: &str| { let what = what.to_string(); move |e: EspError| format!("{what}: {e}") };
    // SAFETY: only the program part of our own slot, checked above; the running copy is elsewhere.
    unsafe {
        esp!(esp_partition_erase_range(p, 0, SECTOR)).map_err(bad("erasing"))?;
        esp!(esp_partition_erase_range(p, SECTOR, size.next_multiple_of(SECTOR) - SECTOR)).map_err(bad("erasing"))?;
    }
    let mut put = |at: usize, d: &[u8]| -> Result<(), String> {
        // Flash takes 16 bytes at a time; what follows the end stays empty.
        let n = d.len().next_multiple_of(16);
        // SAFETY: as above; `d` is the beginning of a buffer of `PART` bytes, and so is `back`.
        unsafe {
            esp!(esp_partition_write(p, at, d.as_ptr() as *const _, n)).map_err(bad("writing"))?;
            esp!(esp_partition_read(p, at, back.as_mut_ptr() as *mut _, n)).map_err(bad("reading back"))?;
        }
        if back[..d.len()] != *d {
            return Err(format!("the flash does not hold what was written at {at:#x}"));
        }
        Ok(())
    };
    let mut first = vec![0; SECTOR];
    image.read(0, &mut first)?;
    proof.add(&first);
    for at in (SECTOR..size).step_by(PART) {
        let n = PART.min(size - at);
        image.read(at, &mut part[..n])?;
        proof.add(&part[..n]);
        part[n..].fill(0xff);
        put(at, &part[..n])?;
    }
    proof.good()?;
    part[..SECTOR].copy_from_slice(&first);
    put(0, &part[..SECTOR])
}

/// Makes our slot invalid, so that the bootloader starts the stock firmware from now on.
pub fn give_up() {
    if let Ok((p, _)) = slot() {
        // SAFETY: the first sector of our own slot.
        unsafe { esp_partition_erase_range(p, 0, SECTOR) };
    }
}

pub struct Settings {
    keys: Option<crate::credentials::Credentials>,
    // Keep unreadable records through a recovery boot without the storage chip: of the Wi-Fi and of the iPhone.
    locked: [Vec<u8>; 2],
}

impl Settings {
    pub fn new(library: Option<&library::Library>) -> Self {
        Self { keys: library.and_then(crate::credentials::Credentials::start), locked: Default::default() }
    }
    /// Without the storage chip there is none.
    pub fn secret(&self) -> Option<[u8; 32]> {
        self.keys.as_ref().map(|k| k.secret())
    }

    pub fn load(&mut self) -> Option<Config> {
        Self::read(|mut c, sealed| {
            c.network = self.keys.as_ref().and_then(|k| k.open_network(sealed.network));
            c.phone = self.keys.as_ref().and_then(|k| k.open_phone(sealed.phone));
            self.locked = [
                locked(sealed.network, c.network.is_none(), "Wi-Fi"),
                locked(sealed.phone, c.phone.is_none(), "iPhone"),
            ];
            c
        })
    }

    /// USB drive mode only needs the display settings.
    pub fn display() -> Option<Config> {
        Self::read(|c, _| c)
    }

    fn read<T>(take: impl FnOnce(Config, Sealed<'_>) -> T) -> Option<T> {
        let (p, size) = slot().ok()?;
        let mut b = vec![0u8; CONFIG_ROOM];
        // The last sector is written last. If damaged, use the other copy.
        for i in 1..=COPIES {
            // SAFETY: reads a whole sector of our slot into a buffer of that size.
            let read = unsafe { esp!(esp_partition_read(p, size - i * SECTOR, b.as_mut_ptr().cast(), b.len())) };
            if read.is_ok() {
                if let Some((c, sealed)) = Config::decode_sealed(&b) {
                    return Some(take(c, sealed));
                }
            }
        }
        None
    }

    pub fn save(&mut self, c: &Config) -> Result<(), String> {
        // Sealed anew, or as it was found.
        let network = c.network.as_ref().map(|(name, pass)| self.keys.as_mut().and_then(|k| k.seal_network(name, pass)));
        let phone = c.phone.as_ref().map(|p| self.keys.as_mut().and_then(|k| k.seal_phone(p)));
        let [a, b] = &self.locked;
        write_config(c.encode_sealed(Sealed { network: network.as_ref().and_then(|n| n.as_ref()).unwrap_or(a), phone: phone.as_ref().and_then(|p| p.as_ref()).unwrap_or(b) }))?;
        let mut well = true;
        for (old, new) in self.locked.iter_mut().zip([network, phone]) {
            match new {
                Some(Some(_)) => old.clear(),
                Some(None) => well = false,
                None => {}
            }
        }
        if well { Ok(()) } else { Err("the secrets could not be sealed, so they are not saved".into()) }
    }
}

fn locked(sealed: &[u8], unavailable: bool, name: &str) -> Vec<u8> {
    if unavailable && !sealed.is_empty() {
        log!("saved {name} unavailable");
        sealed.to_vec()
    } else {
        Vec::new()
    }
}

fn write_config(mut b: Vec<u8>) -> Result<(), String> {
    let (p, size) = slot()?;
    b.resize(b.len().next_multiple_of(16), 0xff);
    if b.len() > CONFIG_ROOM {
        return Err("the settings are too long".into());
    }
    let mut verify = vec![0u8; b.len()];
    for i in (1..=COPIES).rev() {
        // SAFETY: writes only the last sectors of our own slot, which no program reaches.
        unsafe {
            esp!(esp_partition_erase_range(p, size - i * SECTOR, SECTOR)).map_err(|e| e.to_string())?;
            esp!(esp_partition_write(p, size - i * SECTOR, b.as_ptr() as *const _, b.len())).map_err(|e| e.to_string())?;
            esp!(esp_partition_read(p, size - i * SECTOR, verify.as_mut_ptr().cast(), verify.len())).map_err(|e| e.to_string())?;
        }
        if verify != b {
            return Err("settings readback failed".into());
        }
    }
    Ok(())
}
