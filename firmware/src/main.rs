//! Map and navigation firmware. It runs from the second firmware slot and keeps its settings at the end of the
//! same slot. Maps are files in our own folder on the storage chip. It writes nowhere else.
#![allow(unexpected_cfgs)] // raised inside esp_app_desc!

/// Prints a line, and keeps it for the web page and the log.
macro_rules! log {
    ($($a:tt)*) => {{
        let line = format!($($a)*);
        println!("{line}");
        crate::HUB.log(&line);
        crate::journal::line(&line);
    }};
}
pub(crate) use log;

#[cfg(any(not(feature = "emulator"), feature = "bluetooth"))]
mod ble;
mod board;
mod chip;
mod clocks;
mod counters;
mod display;
mod drive;
#[cfg(feature = "emulator")]
mod emulator;
mod flash;
mod guard;
#[cfg(feature = "bluetooth")]
mod hci;
mod heap;
mod http;
mod journal;
mod credentials;
mod net;
mod profile;
mod region;
mod release;
mod pair;
#[cfg(any(not(feature = "emulator"), feature = "bluetooth"))]
mod phone;
#[cfg(not(feature = "emulator"))]
mod radio;
mod rom;
mod rounds;
mod serial;
mod tiles;
mod tls;
mod touch;
mod unit;
mod updates;

use display::{Display, Frame};
use esp_idf_svc::sys::*;
use library::post::{channel, Receiver};
use library::Library;
use net::{Cmd, Net};
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::sync::{Arc, LazyLock};
use std::time::Duration;
use unit::Unit;
use velo_core::map::Atlas;
use velo_core::net::{NetEvent, Request};
use velo_core::nmea::Fix;
use velo_core::nrf::{Button, Power, Press};
use velo_core::raster::Canvas;
use velo_core::sensors::SensorEvent;
use velo_core::ui::App;
use velo_core::units::passed;
use velo_core::{SCREEN_H, SCREEN_W};
use web_page::Hub;

pub static HUB: LazyLock<Arc<Hub>> = LazyLock::new(Default::default);

// Tells the bootloader what this is.
esp_app_desc!();

pub enum Event {
    Touch([(i32, i32); 2], usize, u32),
    Button(Button, Press),
    /// A button while the unit is off and only charges.
    Wake,
    /// Percent, and millivolts.
    Battery(u8, u16),
    Charging(bool),
    Light(u8),
    /// Air pressure in pascals and the temperature in degrees Celsius, once a second.
    Weather(f32, f32),
    /// How much it was shaken in the last second.
    Shake(f32),
    Power(Power),
    Fix(Fix),
    Net(NetEvent),
    /// The newest release is on the storage chip, to be installed.
    Release(web_page::Upload),
    Sensor(SensorEvent),
    /// The co-processor's clock.
    Clock(u32),
    /// The Bluetooth radio is off.
    SensorsOff,
    /// What the rider's iPhone does and says.
    Phone(velo_core::phone::PhoneEvent),
    /// The web page has a new code.
    Code(u32),
    /// Somebody has tried one code for the web page after the other.
    Guessing,
}

fn now_us() -> i64 {
    // SAFETY: always available once the system has started.
    unsafe { esp_timer_get_time() }
}
pub fn now_ms() -> u32 {
    (now_us() / 1000) as u32
}

/// What goes first when two tasks want the same processor. The radios are above all of these. From here down: fingers and
/// buttons, which take next to nothing; the screen (6) and its helper (5); the network (5); searches and the web page;
/// fetching (4) and converting (3) maps; the log (2).
pub const INPUT: u32 = 7;
pub const NETWORK: u32 = 5;
pub const SEARCH: u32 = 4;
/// Changes the priority of the task that calls it.
pub fn priority(p: u32) {
    // SAFETY: only this very task.
    unsafe { esp_idf_svc::sys::vTaskPrioritySet(core::ptr::null_mut(), p) };
}
/// Bytes of this task's stack that have never been used.
pub fn stack_left() -> u32 {
    // SAFETY: a query about the current task.
    unsafe { uxTaskGetStackHighWaterMark(std::ptr::null_mut()) }
}

/// The same for the other tasks: each of them says it from time to time, for a task that is gone cannot be asked.
static STACKS: [(&str, AtomicU32); 6] = [("net", AtomicU32::new(0)), ("page", AtomicU32::new(0)), ("sensors", AtomicU32::new(0)), ("bluetooth", AtomicU32::new(0)), ("helper", AtomicU32::new(0)), ("log", AtomicU32::new(0))];
pub fn tell_stack(task: &str) {
    if let Some((_, n)) = STACKS.iter().find(|t| t.0 == task) {
        n.store(stack_left(), Relaxed);
    }
}
fn stacks() -> String {
    STACKS.iter().filter(|t| t.1.load(Relaxed) > 0).map(|(name, n)| format!(", {name} {}", n.load(Relaxed))).collect()
}

fn free_kb() -> (u32, u32) {
    // SAFETY: read-only queries.
    unsafe { (heap_caps_get_free_size(MALLOC_CAP_INTERNAL) as u32 / 1024, heap_caps_get_free_size(MALLOC_CAP_SPIRAM) as u32 / 1024) }
}

/// It takes nearly 4 KB, and the stack of the main task has 20: it lives on the heap, and what is needed to make it
/// is given back when this returns.
#[inline(never)]
fn new_app(maps: Atlas<'static>, route: Option<velo_core::route::Route>) -> Box<App<'static>> {
    Box::new(App::new(maps, route))
}

/// Lets the processor run at a third of its speed whenever it has nothing to do. By the chip's data sheet (table 5-9) an
/// idle one takes 33 to 48 mA at 240 MHz and 22 to 36 mA at 80. Not slower than that: the clock of the serial lines, the
/// display and the light stays what it is only down to there. Anything that has work gets the full speed at once.
fn slow_down() {
    let c = esp_pm_config_t { max_freq_mhz: 240, min_freq_mhz: 80, light_sleep_enable: false };
    // SAFETY: the driver copies the settings.
    match esp!(unsafe { esp_pm_configure(&c as *const _ as *const _) }) {
        Ok(()) => log!("the processor slows down when it is idle"),
        Err(e) => log!("the processor stays at full speed: {e}"),
    }
}

/// Sets the unit up, and then does its rounds for as long as it is on.
fn main() {
    // Without this the linker may leave out parts the C side needs.
    esp_idf_svc::sys::link_patches();
    // The screen goes before downloads and the web page.
    priority(6);
    let why = journal::begin();
    // SAFETY: the description is part of the program and ends with a zero.
    let version = unsafe { std::ffi::CStr::from_ptr((*esp_app_get_description()).version.as_ptr()) }.to_string_lossy();
    log!("velo-rs {version} starting: {why}");
    log!("{}", velo_core::release::MARK);
    // SAFETY: the random number generator, as a name for this start.
    HUB.version(format!("{version} (start {:08x})", unsafe { esp_random() }));
    HUB.program(&version, updates::update_key());
    let Some((mut u, events, screen, frame)) = begin(&version) else { return };
    let mut rounds = rounds::Rounds::new(screen, frame);
    slow_down();
    if let Err(e) = guard::watch() {
        log!("nobody watches the screen: {e}");
    }
    loop {
        rounds.go(&mut u, &events);
    }
}

/// The start, in an order that matters: first whatever leads back to the stock firmware, then the screen, then the co-processor,
/// which decides whether the unit is on at all, and only then the storage chip and the rest, which may take their time.
#[inline(never)]
fn begin(version: &str) -> Option<(Unit, Receiver<Event>, Option<Display>, Frame)> {
    let start = guard::start();
    drive::port_back();
    if start == guard::Start::GiveUp {
        log!("giving up: the stock firmware starts instead");
        flash::give_up();
        // SAFETY: nothing else is running yet.
        unsafe { esp_restart() };
    }
    let emulated = cfg!(feature = "emulator");
    let screen = if emulated { None } else { Display::new().map_err(|e| log!("display: {e}")).ok() };
    let Some(frame) = Frame::new() else {
        log!("no memory for the screen");
        return None;
    };
    if let Some(changes) = drive::wanted(start) {
        if let Some(d) = screen {
            drive::run(changes, d, frame);
        }
        // SAFETY: nothing else is running that would mind.
        unsafe { esp_restart() };
    }
    heap::keep();
    #[cfg(feature = "emulator")]
    match emulator::trial() {
        Ok(t) => log!("no memory: went well: {t}"),
        Err(t) => log!("no memory: went wrong: {t}"),
    }
    log!("frame buffer in {} memory, free {:?} KB", if frame.internal { "internal" } else { "external" }, free_kb());

    let (tx, events) = channel();
    let (ask, asks) = channel();
    serial::start(tx.clone(), asks);
    if !emulated {
        touch::start(tx.clone());
    }
    let careful = start == guard::Start::Careful;
    let mut u = Unit::new(version, careful, tx, ask)?;
    u.restore(careful);
    #[cfg(feature = "emulator")]
    let frame = emulator::begin(&mut u, frame, careful);
    // After an update the page reopens, so that whoever sent it sees the result.
    if u.app.resumes() {
        u.app.set(velo_core::dev::Setting::WebPage, true);
        u.app.set(velo_core::dev::Setting::Demo, emulated);
    }
    Some((u, events, screen, frame))
}
