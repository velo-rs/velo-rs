//! A helper on the first processor. The screen is drawn on the second; what can be cut in two takes half the time.
use crate::journal::thread_outside;
use esp_idf_svc::hal::cpu::Core;
use library::post::{sync_channel, Receiver, SyncSender};
use std::sync::{Mutex, OnceLock};

type Work<'a> = dyn FnMut() + Send + 'a;
/// Something to do for the helper, by its address.
struct Job(*mut Work<'static>);
// SAFETY: what it points to may be sent, and `both` keeps it alive and untouched until the helper is done with it.
unsafe impl Send for Job {}

struct Helper {
    jobs: SyncSender<Job>,
    done: Mutex<Receiver<()>>,
}
static HELPER: OnceLock<Helper> = OnceLock::new();
/// In external memory.
const STACK: usize = 16 << 10;

pub fn start() {
    let ((jobs, work), (tell, done)) = (sync_channel::<Job>(1), sync_channel(1));
    // Below the network, above the converting of maps.
    let _set = thread_outside(c"helper", STACK, 5, Some(Core::Core0));
    let run = move || {
        for Job(f) in work.iter() {
            // SAFETY: see `both`.
            unsafe { (*f)() };
            crate::tell_stack("helper");
            if tell.send(()).is_err() {
                break;
            }
        }
    };
    match std::thread::Builder::new().stack_size(STACK).spawn(run) {
        Ok(_) => drop(HELPER.set(Helper { jobs, done: Mutex::new(done) })),
        Err(e) => crate::log!("no helper: {e}"),
    }
}

/// Does both, at the same time if there is a helper, and returns when both are done.
pub fn both(a: &mut Work, b: &mut Work) {
    let helper = HELPER.get().and_then(|h| Some((h, h.done.try_lock().ok()?)));
    let Some((h, done)) = helper else {
        a();
        return b();
    };
    // SAFETY: only the lifetime changes. The helper uses `a` until it says that it is done, and this function does
    // not return before that. A panic in `b` does not unwind here, it restarts the unit.
    let job = Job(unsafe { std::mem::transmute::<*mut Work<'_>, *mut Work<'static>>(a) });
    if h.jobs.send(job).is_err() {
        a();
        return b();
    }
    b();
    let _ = done.recv();
}
