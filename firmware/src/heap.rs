//! What the program takes from the memory. Rust ends a program that gets none, and that is a restart in the middle of a ride.
//! So there are two kinds of requests. Whoever wants a large piece asks in a way that can be refused (`velo_core::memory`),
//! and then does without: a way is not found, a tile is drawn a moment later, a line has fewer points. All others must get
//! what they ask for, so a part of the memory is kept for them alone. It is a heap of its own: nobody else can take it or
//! break it into pieces, and what was taken from it comes back to it.
use esp_idf_svc::sys::*;
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering::SeqCst};
use velo_core::memory::may_refuse;

/// Four times the largest piece that is asked for without a plan for a refusal: `sim` looks for larger ones, see its `PLAIN`.
const RESERVE: usize = 384 << 10;
/// Whoever can do without does not get the last of the rest either.
const FLOOR: usize = 96 << 10;
/// Only our reserve has this property, so nothing else is ever put there.
const OURS: u32 = MALLOC_CAP_PID7;
/// So often, 20 ms apart, others get the time to give something back before a task that must have memory is given up.
const WAITS: u32 = 150;

extern "C" {
    // The bindings leave it out. Three sets of properties, the most wanted first.
    fn heap_caps_add_region_with_caps(caps: *const u32, start: isize, end: isize) -> esp_err_t;
}
/// What `xTaskGetSchedulerState` says when tasks may pause.
const RUNNING: i32 = 2;

/// Asks the main loop to let go of what can be read again: `size` bytes did not fit.
pub fn press(size: usize) {
    SHORT.store(size.max(1) as u32, SeqCst);
}
/// Where the reserve is, 0 before there is one.
static KEPT: AtomicUsize = AtomicUsize::new(0);
/// How large the last piece was that did not fit without it.
static SHORT: AtomicU32 = AtomicU32::new(0);
/// How often one came from the reserve, and how often it had to wait.
static USED: AtomicU32 = AtomicU32::new(0);
static WAITED: AtomicU32 = AtomicU32::new(0);
/// The task that lets go of things. It cannot wait for itself.
static MAIN: AtomicUsize = AtomicUsize::new(0);

/// External memory is used up when a piece is refused, or taken from the little fast memory that the radios and the
/// display need.
fn poor(p: *mut u8) -> bool {
    p.is_null() || (SOC_DIRAM_DRAM_LOW as usize..SOC_DIRAM_DRAM_HIGH as usize).contains(&(p as usize))
}
/// From external memory, and not the last of it.
fn modest(l: &Layout) -> *mut u8 {
    // SAFETY: a query, and a piece for the caller.
    unsafe {
        if heap_caps_get_free_size(MALLOC_CAP_SPIRAM) as usize <= l.size() + FLOOR {
            return std::ptr::null_mut();
        }
        heap_caps_aligned_alloc(l.align().max(4), l.size(), MALLOC_CAP_SPIRAM) as *mut u8
    }
}
/// For those who must have it.
#[cold]
#[inline(never)]
fn reserve(l: &Layout) -> *mut u8 {
    if KEPT.load(SeqCst) == 0 {
        return std::ptr::null_mut();
    }
    press(l.size());
    // SAFETY: queries, a piece for the caller, and a pause of a task that may pause.
    unsafe {
        let me = xTaskGetCurrentTaskHandle() as usize;
        let may_wait = me != 0 && me != MAIN.load(SeqCst) && xTaskGetSchedulerState() == RUNNING && xPortInIsrContext() == 0;
        for i in 0.. {
            let p = heap_caps_aligned_alloc(l.align().max(4), l.size(), OURS) as *mut u8;
            if !p.is_null() {
                USED.fetch_add(1, SeqCst);
                return p;
            }
            if !may_wait || i == WAITS {
                return p;
            }
            WAITED.fetch_add((i == 0) as u32, SeqCst);
            vTaskDelay(20 * configTICK_RATE_HZ / 1000);
            // The main loop has let go of something meanwhile.
            let p = System.alloc(*l);
            if !poor(p) {
                return p;
            }
            if !p.is_null() {
                System.dealloc(p, *l);
            }
        }
        std::ptr::null_mut()
    }
}

struct Heap;
#[global_allocator]
static HEAP: Heap = Heap;

// SAFETY: all pieces come from the heaps of ESP-IDF, which know by its address which of them a piece belongs to.
unsafe impl GlobalAlloc for Heap {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        if may_refuse(l.size()) {
            return modest(&l);
        }
        let p = System.alloc(l);
        if !poor(p) {
            return p;
        }
        let q = reserve(&l);
        if q.is_null() {
            return p;
        }
        if !p.is_null() {
            System.dealloc(p, l);
        }
        q
    }
    unsafe fn alloc_zeroed(&self, l: Layout) -> *mut u8 {
        let p = self.alloc(l);
        if !p.is_null() {
            p.write_bytes(0, l.size());
        }
        p
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        System.dealloc(p, l)
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, size: usize) -> *mut u8 {
        let to = Layout::from_size_align_unchecked(size, l.align());
        if !may_refuse(size) {
            let q = System.realloc(p, l, size);
            // What was refused is still where it was.
            if !q.is_null() {
                return q;
            }
        } else if l.align() <= 4 && heap_caps_get_free_size(MALLOC_CAP_SPIRAM) as usize > size + FLOOR {
            // It may be able to grow where it is.
            return heap_caps_realloc(p as *mut _, size, MALLOC_CAP_SPIRAM) as *mut u8;
        }
        let q = self.alloc(to);
        if !q.is_null() {
            p.copy_to_nonoverlapping(q, l.size().min(size));
            self.dealloc(p, l);
        }
        q
    }
}

/// Sets the reserve aside. By the main task, at the start, while there is still plenty.
pub fn keep() {
    // SAFETY: a piece that nobody else has and that is never given back becomes a heap.
    unsafe {
        MAIN.store(xTaskGetCurrentTaskHandle() as usize, SeqCst);
        let p = heap_caps_malloc(RESERVE, MALLOC_CAP_SPIRAM) as usize;
        if p == 0 {
            return;
        }
        match heap_caps_add_region_with_caps([OURS, 0, 0].as_ptr(), p as isize, (p + RESERVE) as isize) {
            ESP_OK => KEPT.store(p, SeqCst),
            e => {
                log!("memory: there is no reserve ({e})");
                heap_caps_free(p as *mut _);
            }
        }
    }
}
/// The size of the last piece that did not fit, once.
pub fn short() -> Option<u32> {
    Some(SHORT.swap(0, SeqCst)).filter(|n| *n > 0)
}
/// For the log: how much of the reserve is free, how often it was needed, and how often somebody had to wait.
pub fn state() -> (u32, u32, u32) {
    // SAFETY: a query.
    (unsafe { heap_caps_get_free_size(OURS) } as u32 >> 10, USED.load(SeqCst), WAITED.load(SeqCst))
}
