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
mod pair;
#[cfg(any(not(feature = "emulator"), feature = "bluetooth"))]
mod phone;
#[cfg(not(feature = "emulator"))]
mod radio;
mod rom;
mod serial;
mod tiles;
mod tls;
mod touch;

use debug_page::{Hub, Input, Upload};
use display::{Display, Frame};
use esp_idf_svc::eventloop::EspSystemEventLoop;
use esp_idf_svc::sys::*;
use net::{Cmd, Net};
use serial::Ask;
use library::post::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::sync::{Arc, LazyLock};
use std::time::Duration;
use velo_core::dev::FrameTimes;
use library::desk::Desk;
use library::Library;
use velo_core::fake::DEMO_MAP;
use velo_core::map::Atlas;
use velo_core::net::{NetEvent, Request};
use velo_core::nmea::Fix;
use velo_core::nrf::{Button, Power, Press};
use velo_core::raster::Canvas;
use velo_core::regions::Region;
use velo_core::sensors::{SensorEvent, Wanted};
use velo_core::ui::App;
use velo_core::units::passed;
use velo_core::{SCREEN_H, SCREEN_W};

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

fn percent(v: Option<u16>) -> String {
    v.map_or("unknown".into(), |v| format!("{v}%"))
}

fn free_kb() -> (u32, u32) {
    // SAFETY: read-only queries.
    unsafe { (heap_caps_get_free_size(MALLOC_CAP_INTERNAL) as u32 / 1024, heap_caps_get_free_size(MALLOC_CAP_SPIRAM) as u32 / 1024) }
}

struct Unit {
    app: Box<App<'static>>,
    settings: flash::Settings,
    library: Option<Arc<Library>>,
    net: Net,
    ask: Sender<Ask>,
    power: Power,
    power_at: u32,
    /// The last word of the light sensor, for the web page.
    light: Option<u8>,
    battery: (Option<u8>, bool),
    /// What was last asked of the two radios for sensors: Bluetooth and ANT+.
    sensors: (velo_core::phone::Task, Wanted),
    /// It is about to start anew as a USB drive.
    drive: Option<bool>,
    /// Switching off: since when, and the sign that everything is saved.
    off: Option<(u32, Receiver<()>)>,
    /// An update with a good signature, and its version. The rider has been asked about it.
    offered: Option<(Upload, String)>,
}

impl Unit {
    #[inline(never)]
    fn handle(&mut self, e: Event) {
        let now = now_ms();
        match e {
            Event::Touch(..) | Event::Wake if self.power == Power::ChargingOnly => self.app.show_charge(now),
            Event::Touch(p, n, at) => self.app.on_touch(&p[..n], at),
            Event::Wake => {}
            Event::Button(b, p) => {
                journal::line(&format!("button: {b:?} {p:?}"));
                self.app.on_button(b, p, now);
            }
            Event::Fix(f) => self.app.on_fix(f, now),
            Event::Battery(p, mv) => {
                self.app.on_millivolts(mv);
                self.battery.0 = Some(p);
                crate::net::Bluetooth::battery(p);
                self.app.on_battery(p, self.battery.1);
            }
            Event::Charging(c) => {
                self.battery.1 = c;
                if let Some(p) = self.battery.0 {
                    self.app.on_battery(p, c);
                }
            }
            Event::Light(l) => {
                self.light = Some(l);
                self.app.on_light(l, now);
            }
            Event::Weather(p, c) => self.app.on_weather(p, c),
            Event::Shake(x) => self.app.on_shake(x, now),
            Event::Power(p) => {
                (self.power, self.power_at) = (p, now);
                self.app.dirty = true;
                match p {
                    Power::ChargingOnly => self.app.show_charge(now),
                    Power::On => self.app.end_charge(),
                    _ => {}
                }
            }
            Event::Code(c) => self.app.set_code(c),
            Event::Guessing => self.app.on_guessing(now),
            Event::Sensor(e) => self.app.on_sensor(e, now),
            Event::Clock(t) => self.app.on_clock(t),
            Event::SensorsOff => self.app.unplug_sensors(),
            Event::Phone(e) => {
                #[cfg(feature = "bluetooth")]
                hci::aloud(&e);
                self.app.on_phone(e, now);
            }
            Event::Net(e) => {
                if let (NetEvent::Storage(Some(_)), Some(l)) = (&e, &self.library) {
                    log!("storage looked at, in ms: {}", l.looked());
                }
                if let NetEvent::Route(_, Ok(r)) = &e {
                    log!("route: {:.1} km, {} turns", r.length() / 1000.0, r.cues.len());
                }
                self.app.on_net(e, now);
            }
        }
        self.perform();
    }

    /// Opens all maps on the storage chip.
    fn open_maps(&mut self) {
        let Some(l) = &self.library else { return };
        let t = now_ms();
        // Without the old ones first there would be both for a moment.
        self.app.set_maps(Atlas::default(), Vec::new());
        let maps = l.atlas();
        log!("{} map(s) opened in {} ms", maps.maps().len(), now_ms() - t);
        self.app.set_maps(maps, l.heights());
    }

    /// Lets the radios for sensors and the iPhone do what is wanted now. Nothing while the unit is off and only charging.
    fn sensors(&mut self) {
        let on = self.off.is_none() && !matches!(self.power, Power::ChargingOnly | Power::SwitchingOff);
        let (w, a) = if on { (self.app.bluetooth_task(), self.app.wanted_ant()) } else { Default::default() };
        if w != self.sensors.0 {
            self.sensors.0 = w.clone();
            self.net.send(Cmd::Bluetooth(w));
        }
        if a != self.sensors.1 {
            self.sensors.1 = a.clone();
            let _ = self.ask.send(Ask::Sensors(a));
        }
    }

    /// Does what the screens asked for.
    #[inline(never)]
    fn perform(&mut self) {
        while let Some(r) = self.app.next_request() {
            match r {
                r if Desk::takes(&r) => self.net.send(Cmd::Desk(r)),
                Request::SwitchOff => {
                    log!("switching off");
                    self.net.stop_download();
                    if self.off.is_none() {
                        self.off = Some((now_ms(), self.net.settle()));
                    }
                }
                Request::Drive(changes) => {
                    log!("to be a USB drive, {}", if changes { "with changes" } else { "only to be read" });
                    self.net.stop_download();
                    if self.off.is_none() {
                        (self.drive, self.off) = (Some(changes), Some((now_ms(), self.net.settle())));
                    }
                }
                Request::Play(s) => {
                    let _ = self.ask.send(Ask::Play(s));
                }
                Request::TellTime(t) => {
                    let _ = self.ask.send(Ask::Time(t));
                }
                Request::Scan => self.net.send(Cmd::Scan),
                Request::Join(n, p) => self.net.send(Cmd::Join(n, p)),
                Request::WifiOff => self.net.send(Cmd::Off),
                Request::Download(job) => self.net.send(Cmd::Download(job)),
                Request::Whole { id, update } => self.net.send(Cmd::Whole(id, update)),
                Request::WholeSize(id) => self.net.send(Cmd::WholeSize(id)),
                Request::Heights => self.net.send(Cmd::Heights),
                Request::GetLetters => self.net.send(Cmd::Letters),
                Request::OpenMaps => self.open_maps(),
                Request::StopDownload => self.net.stop_download(),
                Request::Save(c) => match self.settings.save(&c) {
                    Ok(()) => log!("settings saved"),
                    Err(e) => {
                        log!("settings: {e}");
                        self.app.say("Settings not fully saved", now_ms());
                    }
                },
                Request::DebugPage(code) => self.net.send(Cmd::DebugPage(code)),
                Request::PhoneAnswer(same) => crate::net::Bluetooth::answer(same),
                Request::PhoneCall { uid, answer } => crate::net::Bluetooth::call(uid, answer),
                Request::PhoneKey(k) => crate::net::Bluetooth::key(k),
                _ => {}
            }
        }
    }

    /// The power goes only when the ride and the settings are on the chip, or when that takes suspiciously long.
    fn finish_off(&mut self, now: u32) {
        let Some((since, saved)) = &self.off else { return };
        let saved = saved.try_recv().is_ok();
        if saved || passed(now, *since) > 6000 {
            let how = if saved { "all saved" } else { "not everything was saved" };
            log!("{how} after {} ms, {}", passed(now, *since), if self.drive.is_some() { "restart" } else { "power off" });
            self.off = None;
            if let Some(changes) = self.drive.take() {
                drive::begin(changes);
            }
            let _ = self.ask.send(Ask::SwitchOff);
        }
    }

    fn lit(&self, now: u32) -> bool {
        // Dark while switching off. If the co-processor never answers, light up anyway after two seconds, so a fault is
        // something one can see.
        match self.power {
            Power::On | Power::HandsOff => true,
            // It is about to say whether the unit is on or only charges.
            Power::Starting => passed(now, self.power_at) > 300,
            Power::Asking => now > 2000,
            Power::ChargingOnly | Power::SwitchingOff => false,
        }
    }
}

/// What goes only into the log file: where the rider is in the menus, and now and then the memory.
#[derive(Default)]
struct Noted {
    place: String,
    at: u32,
    least: u32,
}
impl Noted {
    fn look(&mut self, u: &Unit, now: u32) {
        let place = u.app.place();
        if place != self.place {
            journal::line(&format!("screen: {place}"));
            self.place = place;
        }
        // SAFETY: queries.
        let (fast, slow, least) = unsafe {
            let kb = |v: usize| v as u32 / 1024;
            (kb(heap_caps_get_free_size(MALLOC_CAP_INTERNAL) as usize), kb(heap_caps_get_free_size(MALLOC_CAP_SPIRAM) as usize), kb(heap_caps_get_minimum_free_size(MALLOC_CAP_INTERNAL) as usize))
        };
        if passed(now, self.at) > 30_000 || (slow < self.least / 4 * 3 && slow < 3000) {
            (self.at, self.least) = (now, slow);
            // Only now: it goes through all of the memory, and nobody else gets any meanwhile.
            // SAFETY: a query.
            let piece = unsafe { heap_caps_get_largest_free_block(MALLOC_CAP_SPIRAM) } / 1024;
            journal::line(&format!("memory: {fast} KB internal, never less than {least}; {slow} KB external, largest piece {piece}; {}; stack never used: main {}{}; power {:?}, battery {:?}", velo_core::memory::table(), stack_left(), stacks(), u.power, u.battery.0));
        }
    }
}

/// The key that updates have to be signed with; `ota keygen` makes it, and its other half in `keys/`.
fn update_key() -> [u8; 32] {
    let hex = include_str!("../ota.pub").trim().as_bytes();
    let mut k = [0; 32];
    for (b, h) in k.iter_mut().zip(hex.chunks_exact(2)) {
        *b = std::str::from_utf8(h).ok().and_then(|h| u8::from_str_radix(h, 16).ok()).unwrap_or(0);
    }
    k
}

impl Unit {
    /// Checks an update and, if it is good, asks the rider about it.
    #[inline(never)]
    fn update(&mut self, mut up: Upload) {
        let checked = match self.app.no_update_now() {
            Some(why) => Err(why),
            None => velo_core::update::check(&mut *up.image, &up.signature, &update_key()),
        };
        let version = match checked {
            Ok(v) => v,
            Err(why) => {
                log!("update refused: {why}");
                HUB.decide(Err(why.into()));
                return self.app.on_net(NetEvent::Update(None), now_ms());
            }
        };
        log!("an update to {version} is here, {} bytes; asking on the screen", up.image.size());
        self.app.ask_consent(&version, &up.from, now_ms());
        self.offered = Some((up, version));
    }

    /// Installs the update that waits, if that has been answered with yes, and restarts. `show` puts a screen up.
    #[inline(never)]
    fn answered(&mut self, mut show: impl FnMut(&mut App<'static>)) {
        let Some(answer) = self.app.take_consent() else { return };
        let Some((mut up, version)) = self.offered.take() else { return };
        if let Some(why) = answer.refusal() {
            log!("update to {version}: {why}");
            HUB.decide(Err(why.into()));
            return self.app.on_net(NetEvent::Update(None), now_ms());
        }
        log!("update to {version} accepted on the unit");
        HUB.decide(Ok(format!("accepted {version}")));
        // Time for the answer to get out, and for the page to come back by itself after the restart.
        self.app.set_resume(true);
        self.app.save_ride();
        self.perform();
        let _ = self.net.settle().recv_timeout(Duration::from_secs(5));
        self.app.on_net(NetEvent::Update(Some(100)), now_ms());
        show(&mut self.app);
        std::thread::sleep(Duration::from_millis(600));
        // Erasing old flash can take many times as long as usual.
        guard::busy(120_000);
        match flash::install(&mut *up.image, &up.signature, &update_key()) {
            Ok(()) => {
                log!("installed; restarting");
                std::thread::sleep(Duration::from_millis(300));
                // SAFETY: everything is written; nothing needs closing.
                unsafe { esp_restart() };
            }
            Err(e) => {
                // This copy still runs from memory, so there is another chance as long as it stays on.
                log!("update failed: {e}. Do not turn off the unit; send it again.");
                self.app.on_net(NetEvent::Update(None), now_ms());
                self.app.say("Update failed: send it again", now_ms());
                HUB.not_installed();
            }
        }
    }
}

/// It takes nearly 4 KB, and the stack of the main task has 20: it lives on the heap, and what is needed to make it
/// is given back when this returns.
#[inline(never)]
fn new_app(maps: Atlas<'static>, route: Option<velo_core::route::Route>) -> Box<App<'static>> {
    Box::new(App::new(maps, route))
}

fn main() {
    // Without this the linker may leave out parts the C side needs.
    esp_idf_svc::sys::link_patches();
    // SAFETY: this very task. The screen goes before downloads and the web page.
    unsafe { esp_idf_svc::sys::vTaskPrioritySet(core::ptr::null_mut(), 6) };
    let why = journal::begin();
    // SAFETY: the description is part of the program and ends with a zero.
    let version = unsafe { std::ffi::CStr::from_ptr((*esp_app_get_description()).version.as_ptr()) }.to_string_lossy();
    log!("velo-rs {version} starting: {why}");
    // SAFETY: the random number generator, as a name for this start.
    HUB.version(format!("{version} (start {:08x})", unsafe { esp_random() }));
    HUB.program(&version, update_key());
    let start = guard::start();
    drive::port_back();
    if start == guard::Start::GiveUp {
        log!("giving up: the stock firmware starts instead");
        flash::give_up();
        // SAFETY: nothing else is running yet.
        unsafe { esp_restart() };
    }
    let emulated = cfg!(feature = "emulator");
    let mut screen = if emulated { None } else { Display::new().map_err(|e| log!("display: {e}")).ok() };
    let Some(mut frame) = Frame::new() else {
        log!("no memory for the screen");
        return;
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

    let (tx, rx) = channel();
    let (ask, asks) = channel();
    // The co-processor first: it decides whether the unit is on at all.
    serial::start(tx.clone(), asks);
    if !emulated {
        touch::start(tx.clone());
    }
    let sysloop = match EspSystemEventLoop::take() {
        Ok(l) => l,
        Err(e) => return log!("event loop: {e}"),
    };
    let careful = start == guard::Start::Careful;
    let library = if careful { None } else { chip::mount().map_err(|e| log!("storage chip: {e}")).ok() };
    #[cfg(feature = "emulator")]
    credentials::trial();
    let settings = flash::Settings::new(library.as_deref());
    if let Some(l) = &library {
        HUB.set_library(l.clone());
        if velo_core::dev::ENABLED {
            let _ = HUB.profile.set(profile::command);
        }
        let _ = HUB.fast.set(|| Box::new(clocks::Hurry::now()));
        journal::start(l.clone());
    }
    let net = Net::start(tx, sysloop, library.clone(), settings.secret());
    let history = library.as_ref().map_or(vec![], |l| l.battery(30 << 10));
    let mut u = Unit { app: new_app(Atlas::default(), None), settings, library, net, ask, power: Power::Asking, power_at: 0, light: None, battery: (None, false), sensors: Default::default(), drive: None, off: None, offered: None };
    u.app.set_version(&version);
    u.app.power.history = history;
    // After a crash the map is wanted back, not a welcome.
    if !guard::crashed() {
        u.app.show_logo();
        u.app.welcome();
    }
    u.app.set_clock(|| now_us() as u32);
    u.app.set_memory(|| free_kb().1 as usize * 1024);
    pair::start();
    u.app.set_both(pair::both);
    if let Some(c) = u.settings.load() {
        log!("settings restored");
        u.app.restore(c);
    } else if emulated && !cfg!(feature = "bluetooth") {
        // The wired card ignores the password. Saving a synthetic one exercises the flash settings on reboot.
        let c = velo_core::net::Config { network: Some((EMULATOR_NETWORK.into(), velo_core::net::Secret("emulator credential".into()))), brightness: 60, ..Default::default() };
        if !careful {
            if let Err(e) = u.settings.save(&c) {
                log!("emulator settings: {e}");
            }
        }
        u.app.restore(c);
    }
    if careful {
        u.app.say("Safe start after crashes", now_ms());
    }
    if u.library.is_some() {
        u.open_maps();
        u.app.request_storage();
    }
    if emulated && !cfg!(feature = "bluetooth") && !careful {
        rehearse(&mut u, &mut frame);
    }
    // After an update the page reopens, so that whoever sent it sees the result.
    if emulated && !cfg!(feature = "bluetooth") || u.app.resumes() {
        u.app.set(velo_core::dev::Setting::DebugPage, true);
        // There are no satellites in the emulator.
        u.app.set(velo_core::dev::Setting::Demo, emulated);
    }
    let (began, mut proven) = (now_ms(), false);
    let mut receiving = None;
    let mut permission: Option<debug_page::Permission> = None;

    let mut busy = crate::clocks::Busy::new();
    slow_down();
    let (mut logged, mut figures_at, mut noted) = (0, 0, Noted::default());
    let mut times = FrameTimes::default();
    if let Err(e) = guard::watch() {
        log!("nobody watches the screen: {e}");
    }
    loop {
        guard::round();
        // Everything that has happened, then at most one frame.
        let mut wait = if u.app.dirty { 0 } else { 20 };
        loop {
            match rx.recv_timeout(Duration::from_millis(wait)) {
                Ok(e) => u.handle(e),
                Err(RecvTimeoutError::Timeout) => break,
                Err(RecvTimeoutError::Disconnected) => {
                    std::thread::sleep(Duration::from_millis(20));
                    break;
                }
            }
            wait = 0;
        }
        let now = now_ms();
        while let Some(i) = HUB.next_input() {
            match i {
                #[cfg(feature = "emulator")]
                Input::Touch(p) if p == [(0, 0), (239, 319)] => panic!("a crash, as asked for"),
                #[cfg(feature = "emulator")]
                Input::Touch(p) if p == [(0, 0), (239, 318)] => {
                    crate::emulator::use_up(3300 << 10);
                    log!("memory used up, free {:?} KB", free_kb());
                }
                #[cfg(feature = "emulator")]
                Input::Touch(p) if p == [(0, 0), (239, 316)] => {
                    crate::emulator::use_up(0);
                    log!("nothing left, free {:?} KB", free_kb());
                    u.app.dirty = true;
                }
                #[cfg(feature = "emulator")]
                Input::Touch(p) if p == [(0, 0), (239, 314)] || p == [(0, 0), (239, 313)] => {
                    let most = crate::emulator::in_pieces(if p[1].1 == 314 { 64 << 10 } else { 0 });
                    log!("memory {}, free {:?} KB, largest piece {}", if p[1].1 == 314 { "in pieces" } else { "whole again" }, free_kb(), most >> 10);
                }
                #[cfg(feature = "emulator")]
                Input::Touch(p) if p == [(0, 0), (239, 315)] => {
                    log!("standing still, as asked for");
                    std::thread::sleep(Duration::from_secs(3600));
                }
                // Ways in Innsbruck and around Annecy, for the rehearsal.
                #[cfg(feature = "emulator")]
                Input::Touch(p) if p == [(0, 0), (239, 317)] => {
                    use velo_core::{geo::Pt, roads::{Goal, Rider}};
                    for (a, b) in [((47.265, 11.39), (47.283, 11.505)), ((47.265, 11.39), (47.22, 11.38)), ((47.255, 11.33), (47.3, 11.49)), ((45.9, 6.13), (45.88, 6.32)), ((45.9, 6.13), (46.05, 6.32)), ((45.9, 6.13), (47.0, 6.13))] {
                        let who = Rider { at: Pt::from_lat_lon(a.0, a.1), course: None, taste: Default::default() };
                        u.net.send(Cmd::Desk(Request::FindWay(u32::MAX, who, Goal::To(Pt::from_lat_lon(b.0, b.1)), Default::default())));
                    }
                }
                Input::Touch(p) => u.app.on_remote_touch(&p, now),
                Input::Button(b) => u.app.on_remote_button(b, Press::Click, now),
                Input::Visitor(from) => u.app.on_visitor(&from, now),
                Input::Hold(b) => {
                    u.app.on_remote_button(b, Press::Held, now);
                    u.app.on_remote_button(b, Press::Released, now);
                }
                Input::Setup(s) => u.app.take_setup(*s),
                Input::Ride(n) => u.app.request_route(&n),
                Input::GetSquare(s) => u.app.get_square(s, now),
                Input::StopDownload => u.app.stop_download(),
                Input::Whole(id, update) => u.app.get_whole(id, update, now),
                Input::WholeSize(id) => u.app.ask_size(id),
                Input::Regions => u.net.send(Cmd::Desk(Request::Regions)),
                Input::Outline(id) => {
                    u.net.send(Cmd::Desk(Request::Outline(Region::known(id))));
                    u.app.request_storage();
                }
                Input::ForgetRegion(id) => u.net.send(Cmd::Desk(Request::ForgetRegion(id))),
                Input::DeleteRegions(ids) => u.net.send(Cmd::Desk(Request::DeleteRegions(ids))),
                Input::UpdateAll => u.app.update_all(now),
                Input::Heights => u.app.get_heights(now),
                Input::TakeRides => u.app.take_rides(),
                Input::ShowRide(name) => u.app.show_ride(name),
                Input::StorageChanged => u.app.request_storage(),
                Input::Renamed(from, to) => u.app.route_renamed(&from, &to),
                Input::Find(t) => u.app.look_for(&t),
                Input::Demo(on) => u.app.set(velo_core::dev::Setting::Demo, on),
                Input::Note(l) => log!("{l}"),
                Input::Tone(t) => {
                    log!("buzzer: tone {t}");
                    let _ = u.ask.send(Ask::Tone(t));
                }
                Input::Bench => {
                    velo_core::bench::run(frame.pixels_mut(), || now_us() as u32, |l| log!("{l}"));
                    velo_core::bench::views(&mut u.app, frame.pixels_mut(), || now_us() as u32, now, Some(counters::COUNTER), |l| log!("{l}"));
                    if let Some(l) = u.library.clone() {
                        chip::speed(l);
                    }
                    u.app.dirty = true;
                }
            }
        }
        if !proven && now.wrapping_sub(began) > 60_000 {
            proven = true;
            guard::healthy();
            u.app.set_resume(false);
        }
        if HUB.receiving() != receiving {
            receiving = HUB.receiving();
            u.app.on_net(NetEvent::Update(receiving), now);
        }
        if let Some(a) = HUB.arriving_news() {
            u.app.on_net(NetEvent::Arriving(a), now);
        }
        if permission.is_none() && u.offered.is_none() {
            if let Some(p) = HUB.take_permission() {
                if let Some(why) = u.app.no_update_now() {
                    p.decide(Err(why));
                } else if !u.app.debugging() {
                    p.decide(Err("the web page is off"));
                } else {
                    u.app.ask_upload(p.page, p.bytes, &p.from, now);
                    permission = Some(p);
                }
            }
        }
        if permission.is_some() {
            if let Some(answer) = u.app.take_consent() {
                let why = answer.refusal().or_else(|| u.app.no_update_now()).or_else(|| (!u.app.debugging()).then_some("the web page is off"));
                if let Some(p) = permission.take() {
                    p.decide(why.map_or(Ok(()), Err));
                }
            }
        }
        if let Some(up) = HUB.take_update() {
            u.update(up);
        }
        if u.offered.is_some() {
            u.answered(|app| {
                app.draw(&mut Canvas::new(frame.pixels_mut(), SCREEN_W, SCREEN_H), now);
                if let Some(d) = screen.as_mut() {
                    d.show(&frame);
                }
            });
        }
        u.app.tick(now);
        u.perform();
        u.sensors();
        u.finish_off(now);

        if u.power == Power::ChargingOnly {
            // Off, but for the charge: that can be seen for some seconds.
            let shown = u.app.charge_shown(now);
            let new = shown && u.app.dirty;
            if new {
                u.app.draw_charge(&mut Canvas::new(frame.pixels_mut(), SCREEN_W, SCREEN_H), now);
            }
            if let Some(d) = screen.as_mut() {
                if new {
                    d.show(&frame);
                }
                d.backlight(if shown { velo_core::charge::LIGHT } else { 0 });
            }
            std::thread::sleep(Duration::from_millis(20));
            continue;
        }
        if !u.lit(now) {
            if let Some(d) = screen.as_mut() {
                d.backlight(0);
            }
            std::thread::sleep(Duration::from_millis(20));
            continue;
        }
        if u.app.dirty {
            let t0 = now_us();
            u.app.draw(&mut Canvas::new(frame.pixels_mut(), SCREEN_W, SCREEN_H), now);
            let t1 = now_us();
            if let Some(d) = screen.as_mut() {
                d.show(&frame);
            }
            let t2 = now_us();
            times = FrameTimes { draw_us: (t1 - t0) as u32, send_us: (t2 - t1) as u32, free: Some(free_kb()) };
            u.app.on_frame(times, now_ms());
            // The first few frames, so the log shows the speed without the display being switched on.
            if logged < 5 {
                logged += 1;
                log!("frame: draw {} us, send {} us, free {:?} KB", times.draw_us, times.send_us, free_kb());
            }
        }
        // The page may still be answering for a moment after it was switched off; it gets no more pictures.
        if HUB.wanted() && (u.app.debugging() || cfg!(feature = "bluetooth")) {
            HUB.publish(frame.pixels());
        }
        noted.look(&u, now);
        if passed(now, figures_at) > 1000 {
            u.app.power.busy(busy.since());
            figures_at = now;
            if let Some(n) = heap::short() {
                let (left, used, waited) = heap::state();
                log!("memory: {n} bytes did not fit any more, the map's tiles are let go ({} KB); {left} KB of the reserve are free, it was needed {used} times, {waited} times somebody had to wait", u.app.map_bytes() >> 10);
                u.app.save_memory();
            }
            u.app.set_free(free_kb().1 as usize * 1024);
            journal::enable(u.app.settings.on(velo_core::dev::Setting::Log));
            let (a, b) = free_kb();
            HUB.state(u.app.state_json());
            HUB.setup(u.app.setup_file());
            HUB.figures(format!(
                "last frame: draw {:.1} ms, send {:.1} ms\n{}\nfree memory: {a} KB internal, {b} KB external, {} bytes of stack\nof it, in KB: {}\nrunning for {} s, power {:?}, light {} (sensor {})",
                times.draw_us as f32 / 1000.0,
                times.send_us as f32 / 1000.0,
                u.app.stages(),
                stack_left(),
                velo_core::memory::table(),
                now / 1000,
                u.power,
                percent(Some(u.app.backlight() / 10)),
                percent(u.light.map(u16::from))
            ));
        }
        if let Some(d) = screen.as_mut() {
            d.backlight(u.app.backlight());
        }
    }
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

const EMULATOR_NETWORK: &str = "Emulator";

/// In the emulator only: draw the self-test and print its checksums, to compare with the PC.
#[inline(never)]
fn rehearse(u: &mut Unit, frame: &mut Frame) {
    // SAFETY: reads a pointer the system keeps valid.
    let slot = unsafe { esp_ota_get_running_partition().as_ref() };
    println!("running from {:#x}", slot.map_or(0, |p| p.address));
    let Some(l) = u.library.clone() else { return };
    let Some(name) = l.list().into_iter().map(|m| m.name).find(|n| n != DEMO_MAP) else { return println!("no map for the self-test") };
    let (Ok(map), route) = (l.open(&name), l.route_in(&name)) else { return println!("the map does not open") };
    let before = stack_left();
    let mut app = new_app(Atlas::new(vec![map]), route);
    velo_core::selftest::run(&mut app, frame.pixels_mut(), |n, crc| println!("screen {n:2} {crc:08x}"));
    println!("stack never used: {} bytes before, {} after, an app has {}, free {:?} KB", before, stack_left(), std::mem::size_of::<App>(), free_kb());
    println!("self-test finished");
    if let Err(e) = rehearse_ride(&l) {
        println!("ride: failed: {e}");
    }
}

/// In the emulator only: a ride from the first line of its log to the FIT file, on the real file system.
#[inline(never)]
fn rehearse_ride(l: &Library) -> Result<(), String> {
    use velo_core::log::{point, totals, Point};
    let start = 1_784_014_380;
    let mut ride = velo_core::ride::Ride::default();
    let mut slowest = 0;
    for part in 0..20u32 {
        let mut lines = Vec::new();
        for i in part * 30..(part + 1) * 30 {
            (ride.metres, ride.moving_ms, ride.elapsed_ms) = (i as f32 * 8.0, i * 1000, i * 1000);
            lines.extend(point(&Point { at: start + i, pos: velo_core::geo::Pt::from_lat_lon(46.0 + i as f64 * 7e-5, 7.0), mps: 8.0, height: Some(500.0), celsius: Some(20), metres: ride.metres, ..Default::default() }));
        }
        lines.extend(totals(start + part * 30 + 29, &ride));
        let t = now_ms();
        l.append_log([&lines])?;
        slowest = slowest.max(now_ms() - t);
    }
    let log = l.read_log().ok_or("no log")?;
    let t = now_ms();
    let name = l.end_log(true, 7200)?.ok_or("no file")?;
    println!("ride: {} points, {} m, slowest line {slowest} ms, file {name} in {} ms, log gone {}", log.points, log.totals.lap.metres, now_ms() - t, l.read_log().is_none());
    let t = now_ms();
    println!("ride: {:?} in {} ms", l.rides().first(), now_ms() - t);
    Ok(())
}
