//! The storage chip: 4 GB of soldered eMMC that the stock firmware uses too, with a FAT file system on it.
//!
//! It is only ever mounted as it is. There is no code to format it in the program, and files are written and
//! deleted only through `library`, which stays inside our own folder.
use velo_core::memory::{left, User};
use crate::board::*;
use esp_idf_svc::fs::fatfs::Fatfs;
use esp_idf_svc::hal::gpio::AnyIOPin;
use esp_idf_svc::hal::peripherals::Peripherals;
use esp_idf_svc::hal::sd::{mmc::SdMmcHostConfiguration, mmc::SdMmcHostDriver, SdCardConfiguration, SdCardDriver};
use esp_idf_svc::io::vfs::MountedFatfs;
use esp_idf_svc::sys::*;
use library::Library;
use std::path::Path;
use std::sync::atomic::{AtomicPtr, Ordering::Relaxed};
use std::sync::Arc;

const ROOT: &str = "/sdcard";

fn space(_: &Path) -> Option<(u64, u64)> {
    let (mut total, mut free) = (0, 0);
    // SAFETY: the path is a constant string; both numbers are plain outputs.
    unsafe { esp!(esp_vfs_fat_info(c"/sdcard".as_ptr(), &mut total, &mut free)) }.ok()?;
    Some((total, free))
}

/// Starts the chip, without looking at what is on it.
pub fn open() -> Result<SdCardDriver<SdMmcHostDriver<'static>>, String> {
    // SAFETY: these pins belong to the storage chip and nothing else uses them; see `board`.
    let pin = |n: i32| unsafe { AnyIOPin::steal(n as u8) };
    let open = |khz: u32| {
        let mut host = SdMmcHostConfiguration::new();
        host.enable_internal_pullups = true;
        let none = None::<AnyIOPin>;
        let [d0, d1, d2, d3] = CHIP_DATA.map(pin);
        // SAFETY: only the storage chip uses this part of the hardware, and an attempt that has failed has let go of it.
        let slot = unsafe { Peripherals::steal() }.sdmmc1;
        let host = SdMmcHostDriver::new_4bits(slot, pin(CHIP_CMD), pin(CHIP_CLK), d0, d1, d2, d3, none, None::<AnyIOPin>, &host)?;
        let mut speed = SdCardConfiguration::new();
        speed.speed_khz = khz;
        SdCardDriver::new_mmc(host, &speed)
    };
    let card = open(CHIP_KHZ[0]).or_else(|why| {
        crate::log!("the storage chip does not work at {} MHz: {why}", CHIP_KHZ[0] / 1000);
        open(CHIP_KHZ[1])
    });
    let card = card.map_err(|e| e.to_string())?;
    crate::log!("the storage chip runs at {} MHz", card.card().real_freq_khz / 1000);
    // The chip's hardware cannot reach external memory, so data goes through a small internal buffer. In
    // steps of many blocks instead of single ones that is several times faster.
    CARD.store(card.card() as *const _ as *mut _, Relaxed);
    steps(STEP);
    Ok(card)
}

/// The chip, which is never let go of.
static CARD: AtomicPtr<sdmmc_card_t> = AtomicPtr::new(std::ptr::null_mut());
/// In blocks of 512 bytes.
const STEP: usize = 16;
fn steps(blocks: usize) {
    if let Some(card) = std::ptr::NonNull::new(CARD.load(Relaxed)) {
        // SAFETY: a plain number in a struct that stays where it is. The driver reads it once for each transfer.
        unsafe { (*card.as_ptr()).host.unaligned_multi_block_rw_max_chunk_size = blocks };
    }
}

/// How fast the chip writes and reads in steps of different sizes, for the log.
pub fn speed(l: Arc<Library>) {
    let test = move || {
        let _hurry = crate::clocks::Hurry::now();
        for blocks in [STEP, 2 * STEP, 4 * STEP] {
            steps(blocks);
            match l.speed() {
                Ok((write, read)) => crate::log!("bench storage chip in steps of {} KB: writes {write:.1} MB/s, reads {read:.1} MB/s", blocks / 2),
                Err(e) => crate::log!("bench storage chip: {e}"),
            }
        }
        steps(STEP);
    };
    if let Err(e) = std::thread::Builder::new().stack_size(6144).spawn(test) {
        crate::log!("bench: {e}");
    }
}

pub fn mount() -> Result<Arc<Library>, String> {
    let e = |e: EspError| e.to_string();
    let card = open()?;
    let mounted = MountedFatfs::mount(Fatfs::new_sdcard(0, card).map_err(e)?, ROOT, library::OPEN_AT_ONCE).map_err(e)?;
    // It stays mounted until the unit is switched off.
    std::mem::forget(mounted);
    let l = Library::new(ROOT, space);
    l.tidy();
    Ok(Arc::new(l))
}

/// How much memory looking for a place may still take: it reads one tile at a time.
pub fn small_room() -> usize {
    // SAFETY: a query.
    left(User::Find, unsafe { heap_caps_get_free_size(MALLOC_CAP_SPIRAM) } as usize)
}
/// How much memory a search for a way may still take. None if there is no large piece left: its tables are up to 300 KB.
pub fn room() -> usize {
    // SAFETY: queries.
    let (free, piece) = unsafe { (heap_caps_get_free_size(MALLOC_CAP_SPIRAM) as usize, heap_caps_get_largest_free_block(MALLOC_CAP_SPIRAM) as usize) };
    if piece < 320 << 10 { 0 } else { left(User::Way, free) }
}
