//! Who uses the processor, as the system counts it.
use esp_idf_svc::sys::*;
use std::sync::Mutex;

/// Microseconds a task has run so far; null is the one that asks. It wraps after 71 minutes.
fn ran(task: TaskHandle_t) -> u32 {
    let mut s = TaskStatus_t::default();
    // SAFETY: the task exists: it is the caller, or one that never ends. The state is given, so it is not looked for.
    unsafe { vTaskGetInfo(task, &mut s, 0, eTaskState_eRunning) };
    s.ulRunTimeCounter
}
pub fn mine() -> u32 {
    ran(std::ptr::null_mut())
}

/// How long both cores have worked, as an average of the two.
pub struct Busy {
    idle: [u32; 2],
    at: i64,
}
impl Busy {
    pub fn new() -> Self {
        Self { idle: Self::idle(), at: crate::now_us() }
    }
    /// How long each has done nothing.
    fn idle() -> [u32; 2] {
        // SAFETY: both cores have an idle task from the start, for ever.
        [0, 1].map(|core| ran(unsafe { xTaskGetIdleTaskHandleForCore(core) }))
    }
    /// Microseconds since the last call.
    pub fn since(&mut self) -> u32 {
        let (now, at) = (Self::idle(), crate::now_us());
        let idle: u64 = (0..2).map(|i| now[i].wrapping_sub(self.idle[i]) as u64).sum();
        let all = (at - self.at) as u64;
        (self.idle, self.at) = (now, at);
        (all.saturating_sub(idle / 2)) as u32
    }
}

/// Holds the full speed as long as it lives. The processor slows down whenever both cores have nothing to do, and a download
/// is made of thousands of short waits: every one of them would change the speed twice.
pub struct FullSpeed(esp_pm_lock_handle_t);
impl FullSpeed {
    pub fn hold() -> Self {
        let mut h: esp_pm_lock_handle_t = std::ptr::null_mut();
        // SAFETY: the name is a constant; the handle is used only if there is one.
        let ok = unsafe { esp_pm_lock_create(esp_pm_lock_type_t_ESP_PM_CPU_FREQ_MAX, 0, c"work".as_ptr(), &mut h) == ESP_OK && esp_pm_lock_acquire(h) == ESP_OK };
        Self(if ok { h } else { std::ptr::null_mut() })
    }
}
impl Drop for FullSpeed {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: made and taken in `hold`, given back once.
            unsafe {
                esp_pm_lock_release(self.0);
                esp_pm_lock_delete(self.0);
            }
        }
    }
}

/// How many are in a hurry, and whether Bluetooth is on.
static HURRY: Mutex<(u32, bool)> = Mutex::new((0, false));
fn change(f: impl FnOnce(&mut (u32, bool))) {
    let mut h = HURRY.lock().unwrap_or_else(|e| e.into_inner());
    f(&mut h);
    #[cfg(not(feature = "emulator"))]
    crate::radio::awake(h.0 > 0 && !h.1);
}
/// Full speed and a radio without pauses, as long as it lives: for whoever sends or receives much over Wi-Fi.
pub struct Hurry {
    _speed: FullSpeed,
}
impl Hurry {
    pub fn now() -> Self {
        change(|h| h.0 += 1);
        Self { _speed: FullSpeed::hold() }
    }
}
impl Drop for Hurry {
    fn drop(&mut self) {
        change(|h| h.0 -= 1);
    }
}
/// Bluetooth needs the pauses, and the driver gives up without them. It tells before it starts, and when it is off again.
pub fn bluetooth(on: bool) {
    change(|h| h.1 = on);
}

/// What every task has used so far.
pub struct Table(Vec<(u32, String, u32)>, i64);
impl Table {
    pub fn now() -> Self {
        let mut v = vec![TaskStatus_t::default(); 48];
        // SAFETY: room for as many as given; names are copied before a task can end, as far as they are read right here.
        let n = unsafe { uxTaskGetSystemState(v.as_mut_ptr(), v.len() as u32, std::ptr::null_mut()) } as usize;
        let name = |s: &TaskStatus_t| if s.pcTaskName.is_null() { String::new() } else { unsafe { std::ffi::CStr::from_ptr(s.pcTaskName) }.to_string_lossy().into_owned() };
        Self(v[..n].iter().map(|s| (s.xTaskNumber, name(s), s.ulRunTimeCounter)).collect(), crate::now_us())
    }
    /// The busiest since then, in percent of one core.
    pub fn since(&self) -> String {
        let now = Self::now();
        let all = (now.1 - self.1).max(1) as f32;
        let mut v: Vec<(f32, &str)> = now.0.iter().map(|(id, name, t)| {
            let before = self.0.iter().find(|b| b.0 == *id).map_or(0, |b| b.2);
            (t.wrapping_sub(before) as f32 / all * 100.0, name.as_str())
        }).collect();
        v.sort_by(|a, b| b.0.total_cmp(&a.0));
        v.iter().take(10).filter(|x| x.0 >= 0.5).map(|(p, n)| format!("{n} {p:.0}%")).collect::<Vec<_>>().join(", ")
    }
}
