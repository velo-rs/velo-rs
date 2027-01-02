//! The storage chip as a USB drive, so that a computer can fetch rides and bring maps.
//!
//! The port has two masters inside the chip: the serial console, by which a computer can always load a program again, and
//! the free one that a drive needs. Which one is connected survives a restart. So being a drive is a start of its own,
//! which is asked for once: any other start, also after a crash, first of all gives the port back to the console. When the
//! power is off for a moment the chip does that by itself.
//!
//! Nothing else runs meanwhile. Two programs that write to one file system destroy it.
use crate::display::{Display, Frame};
use crate::guard::Start;
use crate::serial::{self, Ask};
use crate::{chip, flash, guard, now_ms, Event};
use esp_idf_svc::sys::*;
use library::post::channel;
use std::ffi::c_void;
use std::sync::atomic::{AtomicU32, Ordering::SeqCst};
use std::time::Duration;
use velo_core::cable::{Cable, Traffic};
use velo_core::nrf::{Button, Power, Press};
use velo_core::raster::Canvas;
use velo_core::say;
use velo_core::{SCREEN_H, SCREEN_W};

/// As in `components/usbdrive/include/usbdrive.h`.
#[repr(C)]
#[derive(Default)]
struct State {
    read: u32,
    written: u32,
    errors: u32,
    quiet_ms: u32,
    mounted: u8,
    asleep: u8,
    ejected: u8,
}
extern "C" {
    fn usbdrive_start(card: *mut c_void, writable: bool) -> i32;
    fn usbdrive_state(to: *mut State);
    fn usbdrive_stop();
    fn usbdrive_port_back() -> bool;
}

const MARK: u32 = 0x05bd_0000;
#[link_section = ".rtc_noinit"]
static WANTED: AtomicU32 = AtomicU32::new(0);

/// Starts anew as a drive.
pub fn begin(changes: bool) -> ! {
    WANTED.store(MARK | changes as u32, SeqCst);
    // SAFETY: everything has been saved, see `Unit::finish_off`.
    unsafe { esp_restart() }
}
/// Whether this start is to be a drive, and whether with changes. It is asked for once, and never after a crash.
pub fn wanted(start: Start) -> Option<bool> {
    let w = WANTED.swap(0, SeqCst);
    // SAFETY: a query.
    let asked = unsafe { esp_reset_reason() } == esp_reset_reason_t_ESP_RST_SW;
    (asked && start == Start::Normal && !guard::crashed() && w & 0xffff_0000 == MARK).then_some(w & 1 == 1)
}
/// The very first thing at every start.
pub fn port_back() {
    // SAFETY: it only touches the switch of the port, and only if the console does not have it.
    if unsafe { usbdrive_port_back() } {
        crate::log!("the USB port belongs to the console again");
    }
}

/// Returns when it is over. The port is given back by then.
#[inline(never)]
pub fn run(changes: bool, mut screen: Display, mut frame: Frame) {
    let (tx, rx) = channel();
    let (ask, asks) = channel();
    serial::start(tx, asks);
    let config = flash::Settings::display().unwrap_or_default();
    let night = config.setup.options.get(velo_core::setup::Opt::Colours) == 1;
    let theme = if night { &velo_core::theme::NIGHT } else { &velo_core::theme::DAY };
    let fonts = velo_core::font::Fonts::load();
    // The characters for Chinese are on the chip, which belongs to the computer now: then it is English.
    let language = config.setup.options.get(velo_core::setup::Opt::Language);
    if !velo_core::lang::needs_hanzi(language) {
        velo_core::lang::speak(language);
    }
    let mut cable = Cable::new(changes, now_ms());
    match chip::open() {
        Ok(card) => {
            // SAFETY: the card stays open until the restart, and nothing else uses it.
            match esp!(unsafe { usbdrive_start(card.card() as *const _ as *mut c_void, changes) }) {
                Ok(()) => crate::log!("a USB drive now"),
                Err(e) => cable.failed = Some(say!("USB: {}", e)),
            }
            std::mem::forget(card);
        }
        Err(e) => cable.failed = Some(say!("Storage chip: {}", e)),
    }
    if let Some(e) = &cable.failed {
        crate::log!("{e}");
    }
    let (mut drawn, mut last, mut off) = (None, None, false);
    loop {
        while let Ok(e) = rx.recv_timeout(Duration::from_millis(20)) {
            match e {
                // Holding the power button. The co-processor cuts the power soon after, with or without this.
                Event::Button(Button::Power, Press::Held) => off = true,
                Event::Button(b, p) => cable.button(b, p, now_ms()),
                Event::Battery(p, _) => cable.battery = Some(p),
                Event::Charging(c) => cable.charging = Some(c),
                Event::Power(Power::SwitchingOff) => off = true,
                _ => {}
            }
        }
        let now = now_ms();
        let mut s = State::default();
        // SAFETY: plain numbers.
        unsafe { usbdrive_state(&mut s) };
        let t = Traffic { read: s.read / 2, written: s.written / 2, errors: s.errors, quiet_ms: s.quiet_ms, mounted: s.mounted != 0, asleep: s.asleep != 0, ejected: s.ejected != 0 };
        if last.is_some_and(|l: Traffic| (l.mounted, l.asleep, l.ejected) != (t.mounted, t.asleep, t.ejected)) {
            crate::log!("USB: {t:?}");
        }
        last = Some(t);
        if cable.step(t, now) || off {
            crate::log!("no USB drive any more: {} KB read, {} KB written, {} errors", t.read, t.written, t.errors);
            // SAFETY: the drive is not used after this.
            unsafe { usbdrive_stop() };
            if off {
                let _ = ask.send(Ask::SwitchOff);
                std::thread::sleep(Duration::from_secs(6));
            }
            return;
        }
        // The dots run along the cable; otherwise the figures twice a second are enough, and leave more time for the drive.
        if drawn.map_or(true, |d| now.wrapping_sub(d) >= if t.quiet_ms < 400 { 200 } else { 500 }) {
            drawn = Some(now);
            cable.draw(&mut Canvas::new(frame.pixels_mut(), SCREEN_W, SCREEN_H), &fonts, theme, now);
            screen.show(&frame);
            screen.backlight((config.brightness as u16 * 10).clamp(150, 1000));
        }
    }
}
