//! Where the processor spends its time. A thousand times a second the system's clock interrupts whatever runs on each core;
//! while a profile is taken, every second time the place that was interrupted is noted, with the task it belongs to. For
//! developers: `tools/profile.py` starts it over the web page and puts names to the places.
use esp_idf_svc::sys::*;
use std::ptr::null_mut;
use std::sync::atomic::{AtomicPtr, AtomicU32, AtomicUsize, Ordering::Relaxed, Ordering::SeqCst};
use std::sync::Mutex;

const TASKS: usize = 48;
const NAME: usize = 12;
/// Two cores for half a minute.
const MOST: usize = 30_000;

/// Four words for each: the place and the task, and three levels of who called that.
static TO: AtomicPtr<[u32; 4]> = AtomicPtr::new(null_mut());
static COUNT: AtomicUsize = AtomicUsize::new(0);
static TICKS: [AtomicU32; 2] = [AtomicU32::new(0), AtomicU32::new(0)];
static SEEN: [AtomicPtr<tskTaskControlBlock>; TASKS] = [const { AtomicPtr::new(null_mut()) }; TASKS];
static NAMES: [[AtomicU32; NAME / 4]; TASKS] = [const { [const { AtomicU32::new(0) }; NAME / 4] }; TASKS];
static BUFFER: Mutex<Vec<[u32; 4]>> = Mutex::new(Vec::new());

/// In the interrupt of the system's clock.
unsafe extern "C" fn tick() {
    let core = esp_idf_svc::hal::cpu::core() as usize & 1;
    let to = TO.load(Relaxed);
    if to.is_null() || TICKS[core].fetch_add(1, Relaxed) % 2 == 1 {
        return;
    }
    let task = xTaskGetCurrentTaskHandleForCore(core as i32);
    if task.is_null() {
        return;
    }
    let Some(k) = (0..TASKS).find(|k| {
        let t = SEEN[*k].load(Relaxed);
        t == task || (t.is_null() && SEEN[*k].compare_exchange(null_mut(), task, SeqCst, SeqCst).map_or_else(|now| now == task, |_| {
            let name = pcTaskGetName(task) as *const u8;
            for (i, w) in NAMES[*k].iter().enumerate() {
                w.store(u32::from_le_bytes(std::array::from_fn(|b| *name.add(i * 4 + b))), Relaxed);
            }
            true
        }))
    }) else { return };
    // The first word of a task is where its registers were put when it was interrupted: exit, place, state, a0, stack.
    let frame = *(task as *const *const u32);
    let i = COUNT.fetch_add(1, Relaxed);
    if i < MOST {
        // Programs lie between 0x40000000 and 0x43ffffff: the task fits into the upper bits.
        let mut s = [*frame.add(1) & 0x03ff_ffff | (k as u32) << 26, *frame.add(3) & 0x03ff_ffff | (core as u32) << 31, 0, 0];
        // Below each function's stack lie the return address and the stack of the one that called it: the system has
        // put all register windows there before it came here.
        let mut sp = *frame.add(4);
        for up in &mut s[2..] {
            if sp & 3 != 0 || !(0x3fc8_8000..0x3fd0_0000).contains(&sp) && !(0x3c00_0010..0x3dff_ffff).contains(&sp) {
                break;
            }
            let below = (sp - 16) as *const u32;
            *up = *below & 0x03ff_ffff;
            sp = *below.add(1);
        }
        *to.add(i) = s;
    }
}

/// "start" begins; anything else ends it and gives back what was found: the names of the tasks, then the places.
pub fn command(what: &str) -> Vec<u8> {
    let mut buffer = BUFFER.lock().unwrap();
    // SAFETY: the hook is registered while `TO` leads to the buffer, and both are undone in the opposite order.
    unsafe {
        let running = !TO.load(SeqCst).is_null();
        if what == "start" {
            if running || velo_core::memory::exactly(&mut buffer, MOST).is_err() {
                return b"not now\n".to_vec();
            }
            COUNT.store(0, SeqCst);
            SEEN.iter().for_each(|t| t.store(null_mut(), SeqCst));
            TO.store(buffer.as_mut_ptr(), SeqCst);
            for core in 0..2 {
                esp_register_freertos_tick_hook_for_cpu(Some(tick), core);
            }
            return b"started\n".to_vec();
        }
        if !running {
            return Vec::new();
        }
        for core in 0..2 {
            esp_deregister_freertos_tick_hook_for_cpu(Some(tick), core);
        }
        TO.store(null_mut(), SeqCst);
        std::thread::sleep(std::time::Duration::from_millis(5));
        let n = COUNT.load(SeqCst).min(MOST);
        buffer.set_len(n);
        let mut out = Vec::new();
        if velo_core::memory::exactly(&mut out, TASKS * NAME + n * 16).is_ok() {
            for name in &NAMES {
                name.iter().for_each(|w| out.extend_from_slice(&w.load(Relaxed).to_le_bytes()));
            }
            buffer.iter().flatten().for_each(|w| out.extend_from_slice(&w.to_le_bytes()));
        }
        *buffer = Vec::new();
        out
    }
}
