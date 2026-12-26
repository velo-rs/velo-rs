//! What a processor does while it draws: its own counters know how much it does, how long it waits, and what for. Used by the
//! built-in speed test; in the emulator nothing is counted.
use velo_core::bench::Counter;

extern "C" {
    fn eri_read(address: i32) -> u32;
    fn eri_write(address: i32, value: u32);
}
/// The registers, as in xtensa-debug-module.h of ESP-IDF: the switch, the value, and what is counted.
const ON: i32 = 0x10_1000;
const VALUE: i32 = 0x10_1080;
const WHAT: i32 = 0x10_1100;

/// The kind of event, and which of that kind, as in xt_perf_consts.h. The caches are outside of the processor: when something is
/// not in them, that counts as a memory that is busy, not as a cache miss. So all waits of a kind are taken together.
const EVENTS: [(&str, u32, u32); 5] = [
    ("thousands of cycles", 0, 0x0001),
    ("instructions", 2, 0x8dff),
    ("waits for data", 3, 0x01fe),
    ("for the program", 4, 0x01ff),
    ("for the last result", 6, 0x0010),
];

fn choose(i: usize) -> Option<&'static str> {
    let (name, kind, which) = EVENTS.get(i)?;
    // SAFETY: these registers belong to the processor this runs on, and nobody else uses them: no debugger, no tracing.
    unsafe {
        eri_write(ON, 0);
        // Not what its interrupts do.
        eri_write(WHAT, kind << 8 | which << 16);
        eri_write(VALUE, 0);
        eri_write(ON, 1);
    }
    Some(name)
}
fn read() -> u32 {
    // SAFETY: as above.
    unsafe { eri_read(VALUE) }
}
pub const COUNTER: Counter = Counter { choose, read };
