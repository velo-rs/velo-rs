//! What happened, kept for later. Every line of the log also goes to a file on the storage chip, if that is
//! switched on, and into a small memory that survives a restart. So after a crash the next start knows what was
//! going on, and writes it into the file even when the rest is switched off.
//!
//! No positions, no names of networks and no passwords are ever logged.
use esp_idf_svc::hal::task::thread::{MallocCap, ThreadSpawnConfiguration};
use esp_idf_svc::sys::*;
use library::Library;
use std::cell::UnsafeCell;
use std::ffi::{c_char, c_void, CStr};
use std::mem::MaybeUninit;
use std::ptr::{addr_of, addr_of_mut};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const MARK: u32 = 0x10a6_0008;
const ROOM: usize = 3000;
const TRACE: usize = 24;
/// Lines that wait to be written. More than that is lost rather than kept in memory.
const WAITING: usize = 24 << 10;

#[repr(C)]
struct Kept {
    mark: u32,
    /// Where the next line goes, counted on without end.
    at: u32,
    text: [u8; ROOM],
    crash: Crash,
    refused: Refused,
    stuck: Stuck,
}
/// Where the screen loop was when it stood still.
#[repr(C)]
#[derive(Clone, Copy)]
struct Stuck {
    mark: u32,
    trace: [u32; TRACE],
}
#[repr(C)]
#[derive(Clone, Copy)]
struct Crash {
    mark: u32,
    core: u32,
    /// Milliseconds since the start.
    when: u32,
    task: [u8; 16],
    reason: [u8; 100],
    trace: [u32; TRACE],
}
/// The last time there was no memory for something.
#[repr(C)]
#[derive(Clone, Copy)]
struct Refused {
    mark: u32,
    size: u32,
    caps: u32,
    free: u32,
    largest: u32,
    when: u32,
}

struct Slow(UnsafeCell<MaybeUninit<Kept>>);
// SAFETY: the text is written only with `PENDING` locked; the two records by whoever crashes, and torn ones do no harm.
unsafe impl Sync for Slow {}
#[link_section = ".rtc_noinit"]
static KEPT: Slow = Slow(UnsafeCell::new(MaybeUninit::uninit()));
fn kept() -> *mut Kept {
    KEPT.0.get() as *mut Kept
}

struct Pending {
    lines: String,
    /// Written in any case.
    report: String,
}
static PENDING: Mutex<Pending> = Mutex::new(Pending { lines: String::new(), report: String::new() });
static ON: AtomicBool = AtomicBool::new(true);

pub fn enable(on: bool) {
    ON.store(on, Relaxed);
}

/// Adds a line. Never waits: where the lock is taken, as in a crash, only the line is lost.
pub fn line(text: &str) {
    let Ok(mut p) = PENDING.try_lock() else { return };
    let now = crate::now_ms();
    let l = format!("{}.{} {}\n", now / 1000, now / 100 % 10, text.replace('\n', " "));
    // SAFETY: the lock is held, and every index is inside the text.
    unsafe {
        let k = kept();
        for b in l.bytes() {
            let at = addr_of!((*k).at).read_volatile();
            (addr_of_mut!((*k).text) as *mut u8).add(at as usize % ROOM).write_volatile(b);
            addr_of_mut!((*k).at).write_volatile(at.wrapping_add(1));
        }
    }
    if ON.load(Relaxed) && p.lines.len() + l.len() < WAITING && velo_core::memory::letters(&mut p.lines, l.len().max(2 << 10)).is_ok() {
        p.lines.push_str(&l);
    }
}

fn words(b: &[u8]) -> String {
    b.iter().take_while(|b| **b != 0).map(|b| if (32..127).contains(b) { *b as char } else { '?' }).collect()
}

/// The very first thing: reads what the last run has left, and starts afresh. Returns why this is a new start.
#[allow(non_upper_case_globals)]
pub fn begin() -> &'static str {
    // SAFETY: a query.
    let why = match unsafe { esp_reset_reason() } {
        esp_reset_reason_t_ESP_RST_POWERON => "the power came on",
        esp_reset_reason_t_ESP_RST_SW => "asked for by the firmware",
        esp_reset_reason_t_ESP_RST_PANIC => "a crash",
        esp_reset_reason_t_ESP_RST_INT_WDT | esp_reset_reason_t_ESP_RST_TASK_WDT | esp_reset_reason_t_ESP_RST_WDT => "it hung",
        esp_reset_reason_t_ESP_RST_BROWNOUT => "the supply voltage dropped",
        esp_reset_reason_t_ESP_RST_USB | esp_reset_reason_t_ESP_RST_JTAG => "asked for over USB",
        esp_reset_reason_t_ESP_RST_CPU_LOCKUP => "the processor locked up",
        _ => "unknown",
    };
    let k = kept();
    let mut r = String::new();
    // SAFETY: nothing else runs yet. Whatever the memory holds is a valid value of these plain numbers.
    unsafe {
        let mut old = Box::<Kept>::new_uninit();
        std::ptr::copy_nonoverlapping(k, old.as_mut_ptr(), 1);
        let old = old.assume_init();
        if old.mark == MARK {
            r = format!("\n==== restarted: {why}\n");
            let (c, m) = (&old.crash, &old.refused);
            if c.mark == MARK {
                r += &format!("crashed after {} s in \"{}\" on core {}: {}\n", c.when / 1000, words(&c.task), c.core, words(&c.reason));
                r += &format!("program at:{}\n", c.trace.iter().take_while(|p| **p != 0).map(|p| format!(" {p:#x}")).collect::<String>());
            }
            if m.mark == MARK {
                r += &format!("no memory after {} s: {} bytes of kind {:#x} wanted, {} free, largest piece {}\n", m.when / 1000, m.size, m.caps, m.free, m.largest);
            }
            if old.stuck.mark == MARK {
                r += &format!("program stood at:{}\n", old.stuck.trace.iter().take_while(|p| **p != 0).map(|p| format!(" {p:#x}")).collect::<String>());
            }
            let n = (old.at as usize).min(ROOM);
            let mut text: String = (0..n).map(|i| old.text[(old.at as usize - n + i) % ROOM]).map(|b| if b == b'\n' || (32..127).contains(&b) { b as char } else { '?' }).collect();
            if n == ROOM {
                text = text.split_once('\n').map_or(String::new(), |t| t.1.into());
            }
            r += &format!("its last lines:\n{text}====\n");
        }
        std::ptr::write_bytes(k as *mut u8, 0, size_of::<Kept>());
        (*k).mark = MARK;
        let _ = heap_caps_register_failed_alloc_callback(Some(refused));
    }
    // Only a start that nobody asked for is worth a report.
    if !matches!(why, "the power came on" | "asked for by the firmware" | "asked for over USB") {
        for l in r.lines().filter(|l| l.starts_with("crashed") || l.starts_with("no memory") || l.starts_with("program ")) {
            println!("{l}");
            crate::HUB.log(l);
        }
        PENDING.lock().unwrap().report = r;
    }
    let usual = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |i| {
        line(&format!("panic: {i}"));
        usual(i);
    }));
    why
}

/// Writes down where a waiting task is in the program, for the next start.
///
/// # Safety
/// The task has to exist, and must not run meanwhile.
pub unsafe fn stands(task: TaskHandle_t) {
    /// As in `esp_private/freertos_debug.h`, which the bindings leave out.
    #[repr(C)]
    struct Snapshot {
        task: *mut c_void,
        top: *mut u32,
        end: *mut u32,
    }
    extern "C" {
        fn vTaskGetSnapshot(task: TaskHandle_t, to: *mut Snapshot) -> i32;
    }
    let mut s = Snapshot { task: std::ptr::null_mut(), top: std::ptr::null_mut(), end: std::ptr::null_mut() };
    if vTaskGetSnapshot(task, &mut s) != 1 || s.top.is_null() {
        return;
    }
    // Whoever gave up the processor by itself has a short frame there, whoever was interrupted a long one.
    let at = |i: usize| s.top.add(i).read_volatile();
    let (pc, next_pc, sp) = if at(0) == 0 { (at(1), at(4), at(5)) } else { (at(1), at(3), at(4)) };
    let mut f = Frame { pc, sp, next_pc, exc_frame: std::ptr::null() };
    let k = addr_of_mut!((*kept()).stuck);
    for i in 0..TRACE {
        // The upper two bits tell the size of the caller's window; the program is at 0x4….
        addr_of_mut!((*k).trace[i]).write_volatile(f.pc & 0x3fff_ffff | 0x4000_0000);
        if f.next_pc == 0 || !esp_backtrace_get_next_frame(&mut f) {
            break;
        }
    }
    addr_of_mut!((*k).mark).write_volatile(MARK);
}

unsafe extern "C" fn refused(size: usize, caps: u32, _function: *const c_char) {
    let m = addr_of_mut!((*kept()).refused);
    let kind = if caps & MALLOC_CAP_INTERNAL != 0 { MALLOC_CAP_INTERNAL } else { MALLOC_CAP_SPIRAM };
    m.write_volatile(Refused { mark: MARK, size: size as u32, caps, free: heap_caps_get_free_size(kind) as u32, largest: heap_caps_get_largest_free_block(kind) as u32, when: crate::now_ms() });
}

/// As in ESP-IDF's private header `panic_internal.h`, version 5.5.6.
#[repr(C)]
pub struct PanicInfo {
    core: i32,
    exception: i32,
    reason: *const c_char,
    description: *const c_char,
    details: *const c_void,
    state: *const c_void,
    addr: *const c_void,
    frame: *const u32,
    pseudo: bool,
}
#[repr(C)]
struct Frame {
    pc: u32,
    sp: u32,
    next_pc: u32,
    exc_frame: *const c_void,
}
extern "C" {
    fn __real_esp_panic_handler(info: *mut PanicInfo);
    fn esp_backtrace_get_next_frame(f: *mut Frame) -> bool;
    static g_panic_abort: bool;
    static g_panic_abort_details: *const c_char;
}

/// The linker puts this in front of the system's own handler (see `build.rs`). It only writes down what happened:
/// nothing here takes memory or a lock.
#[no_mangle]
unsafe extern "C" fn __wrap_esp_panic_handler(info: *mut PanicInfo) {
    let (i, c) = (&*info, addr_of_mut!((*kept()).crash));
    let mut new = Crash { mark: MARK, core: i.core as u32, when: crate::now_ms(), task: [0; 16], reason: [0; 100], trace: [0; TRACE] };
    let copy = |to: &mut [u8], from: *const c_char| {
        if !from.is_null() {
            let room = to.len() - 1;
            to.iter_mut().zip(CStr::from_ptr(from).to_bytes()).take(room).for_each(|(t, f)| *t = *f);
        }
    };
    copy(&mut new.task, pcTaskGetName(std::ptr::null_mut()));
    copy(&mut new.reason, if g_panic_abort { g_panic_abort_details } else { i.reason });
    if !i.frame.is_null() {
        // The saved registers: PC, then A0 (where to go back to) and A1 (the stack).
        let r = |n: usize| i.frame.add(n).read();
        let mut f = Frame { pc: r(1), sp: r(4), next_pc: r(3), exc_frame: i.frame as *const c_void };
        for t in new.trace.iter_mut() {
            // The upper two bits of a return address say something else.
            *t = if f.pc & 0x8000_0000 != 0 { f.pc & 0x3fff_ffff | 0x4000_0000 } else { f.pc };
            if f.next_pc == 0 || !esp_backtrace_get_next_frame(&mut f) {
                break;
            }
        }
    }
    c.write_volatile(new);
    __real_esp_panic_handler(info)
}

/// Writes what is waiting. Called often by a thread of its own, and before the power goes.
pub fn flush(l: &Library) {
    let (report, lines) = {
        let mut p = PENDING.lock().unwrap();
        (std::mem::take(&mut p.report), std::mem::take(&mut p.lines))
    };
    if !(report.is_empty() && lines.is_empty()) && l.append_journal(&format!("{report}{lines}")).is_err() {
        // Somebody fetches the log just now, or the chip is full: they wait for the next time. Saying so here would only
        // make more lines.
        let mut p = PENDING.lock().unwrap();
        if lines.len() + p.lines.len() < WAITING {
            p.lines.insert_str(0, &lines);
        }
        if p.report.is_empty() {
            p.report = report;
        }
    }
}

/// Threads started while the result is alive have their stack in external memory. They must not write to flash.
pub fn thread_outside(name: &'static CStr, stack: usize, priority: u8, core: Option<esp_idf_svc::hal::cpu::Core>) -> impl Drop {
    struct Back(ThreadSpawnConfiguration);
    impl Drop for Back {
        fn drop(&mut self) {
            let _ = self.0.set();
        }
    }
    let back = Back(ThreadSpawnConfiguration::get().unwrap_or_default());
    let c = ThreadSpawnConfiguration { name: Some(name), stack_size: stack, priority, pin_to_core: core, inherit: false, stack_alloc_caps: MallocCap::Spiram | MallocCap::Cap8bit, ..Default::default() };
    if let Err(e) = c.set() {
        crate::log!("thread: {e}");
    }
    back
}

pub fn start(l: Arc<Library>) {
    const STACK: usize = 8 << 10;
    let _set = thread_outside(c"log", STACK, 2, None);
    let run = move || loop {
        flush(&l);
        crate::tell_stack("log");
        std::thread::sleep(Duration::from_secs(2));
    };
    if let Err(e) = std::thread::Builder::new().stack_size(STACK).spawn(run) {
        crate::log!("log: {e}");
    }
}
