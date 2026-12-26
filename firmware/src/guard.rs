//! Notices when the firmware keeps crashing, which after a bad update would otherwise need a cable.
//!
//! The count sits in memory that survives a restart but not a power cut. Three crashes in a row: start with
//! as little as possible, so that another update can be sent. Six: make our own slot invalid, so that the
//! bootloader starts the stock firmware.
//!
//! It also notices when the screen loop stands still, which looks like a unit that is broken: then only holding
//! all three buttons would help. A restart does the same, and the ride goes on.
use esp_idf_svc::sys::*;
use std::ffi::c_void;
use std::sync::atomic::{AtomicPtr, AtomicU32, Ordering::SeqCst};

/// When the screen loop last came round, in milliseconds since the start.
static ROUND: AtomicU32 = AtomicU32::new(0);
static LOOP: AtomicPtr<c_void> = AtomicPtr::new(std::ptr::null_mut());
/// Nothing it does takes a third of this; saving the longest ride is the slowest.
const TOO_LONG: i32 = 30_000;

const MARK: u32 = 0x5afe_0000;
#[link_section = ".rtc_noinit"]
static CRASHES: AtomicU32 = AtomicU32::new(0);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Start {
    Normal,
    /// Without the map and the route.
    Careful,
    GiveUp,
}

pub fn start() -> Start {
    // SAFETY: a query.
    let reason = unsafe { esp_reset_reason() };
    let crashed = [
        esp_reset_reason_t_ESP_RST_PANIC,
        esp_reset_reason_t_ESP_RST_INT_WDT,
        esp_reset_reason_t_ESP_RST_TASK_WDT,
        esp_reset_reason_t_ESP_RST_WDT,
    ]
    .contains(&reason);
    let old = CRASHES.load(SeqCst);
    // Anything without the mark is what the memory happened to hold after power came on.
    let n = if !crashed { 0 } else if old & 0xffff_0000 == MARK { (old & 0xffff) + 1 } else { 1 };
    CRASHES.store(MARK | n.min(99), SeqCst);
    if n > 0 {
        crate::log!("this is a restart after a crash, number {n} in a row");
    }
    match n {
        0..=2 => Start::Normal,
        3..=5 => Start::Careful,
        _ => Start::GiveUp,
    }
}

/// Called by the screen loop each time round.
pub fn round() {
    ROUND.store(crate::now_ms(), SeqCst);
}
/// The loop is about to do something that may take that much longer.
pub fn busy(ms: u32) {
    ROUND.store(crate::now_ms() + ms, SeqCst);
}
/// From now on somebody looks whether the calling task still comes round.
pub fn watch() -> Result<(), EspError> {
    round();
    let mut timer = std::ptr::null_mut();
    // SAFETY: `look` needs nothing that could go away, and neither do the task and the timer.
    unsafe {
        LOOP.store(xTaskGetCurrentTaskHandle() as *mut _, SeqCst);
        esp!(esp_timer_create(&esp_timer_create_args_t { callback: Some(look), name: c"watch".as_ptr(), skip_unhandled_events: true, ..Default::default() }, &mut timer))?;
        esp!(esp_timer_start_periodic(timer, 2_000_000))
    }
}
unsafe extern "C" fn look(_: *mut c_void) {
    // Seen as a difference with a sign: the loop may come round just now.
    if crate::now_ms().wrapping_sub(ROUND.load(SeqCst)) as i32 > TOO_LONG {
        crate::journal::stands(LOOP.load(SeqCst) as TaskHandle_t);
        esp_system_abort(c"the screen stood still".as_ptr());
    }
}

/// Whether this start follows a crash.
pub fn crashed() -> bool {
    CRASHES.load(SeqCst) & 0xffff > 0
}

/// It has run for a while: earlier crashes no longer count.
pub fn healthy() {
    CRASHES.store(MARK, SeqCst);
}
