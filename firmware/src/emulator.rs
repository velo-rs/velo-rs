//! Stands in for the radio in Espressif's emulator, which has a wired network card instead.
use esp_idf_svc::eventloop::EspSystemEventLoop;
use esp_idf_svc::handle::RawHandle;
use esp_idf_svc::netif::{EspNetif, NetifStack};
use esp_idf_svc::sys::*;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::Duration;
use crate::*;
use velo_core::fake::DEMO_MAP;
use velo_core::net::{Network, Secret};

pub const NAME: &str = "Emulator";
static REFUSED_ONCE: AtomicBool = AtomicBool::new(false);

/// Leaves only so much of the external memory, as hours of use do.
pub fn use_up(leave: usize) {
    // SAFETY: a query, and pieces that nobody uses.
    unsafe {
        for piece in [64 << 10, 4 << 10, 256] {
            while heap_caps_get_free_size(MALLOC_CAP_SPIRAM) as usize > leave + piece && !heap_caps_malloc(piece, MALLOC_CAP_SPIRAM).is_null() {}
        }
    }
}

/// Uses all of the memory up and goes on. Whoever can do without is refused in time, everybody else gets what they need from
/// the reserve, and all of it is there again afterwards.
pub fn trial() -> Result<String, String> {
    use std::hint::black_box;
    // SAFETY: queries, and pieces that are given back below.
    let free = |caps| unsafe { heap_caps_get_free_size(caps) } as usize;
    let (whole, before) = (crate::heap::state().0, free(MALLOC_CAP_SPIRAM));
    let mut taken = Vec::new();
    for piece in [64 << 10, 4 << 10, 64] {
        loop {
            let p = unsafe { heap_caps_malloc(piece, MALLOC_CAP_SPIRAM) };
            if p.is_null() {
                break;
            }
            taken.push(p);
        }
    }
    let mut v: Vec<u8> = Vec::new();
    let refused = velo_core::memory::exactly(&mut v, 40 << 10).is_err();
    // Nobody may refuse these: 320 KB for a moment, as one of them grows and moves.
    let mut a: Vec<Vec<u32>> = (0..3).map(|i| black_box(vec![i; 16 << 10])).collect();
    a[1].extend(0..1000);
    let small: Vec<String> = (0..500).map(|i| black_box(i.to_string())).collect();
    let good = a.iter().enumerate().all(|(i, v)| v[..16 << 10].iter().all(|x| *x == i as u32)) && small.iter().enumerate().all(|(i, t)| t.parse() == Ok(i));
    let (left, used, _) = crate::heap::state();
    // Another task needs more than there is, and gets it as soon as somebody gives something back.
    let other = std::thread::spawn(|| black_box(vec![7u8; 300 << 10]).iter().all(|b| *b == 7));
    std::thread::sleep(Duration::from_millis(300));
    let waited = crate::heap::state().2;
    drop(a);
    let came = other.join().unwrap_or(false);
    drop(small);
    // SAFETY: each of them comes from the same allocator, and is given back once.
    taken.into_iter().for_each(|p| unsafe { heap_caps_free(p) });
    crate::heap::short();
    let after = free(MALLOC_CAP_SPIRAM);
    let said = format!("reserve {whole} KB, {left} KB of it left when all else was gone, used {used} times, {waited} waited; {} KB outside before, {} KB after", before >> 10, after >> 10);
    let right = refused && good && came && waited == 1 && left < whole && crate::heap::state().0 == whole && before.abs_diff(after) < 4096;
    if right { Ok(said) } else { Err(format!("refused {refused}, good {good}, came {came}: {said}, {} KB of the reserve", crate::heap::state().0)) }
}

/// Leaves the external memory free, but in pieces of at most `hole` bytes, as happened on the unit during a long download.
/// With 0, puts it together again. Returns the largest piece.
pub fn in_pieces(hole: usize) -> usize {
    static WALLS: std::sync::Mutex<Vec<usize>> = std::sync::Mutex::new(Vec::new());
    let mut walls = WALLS.lock().unwrap();
    // SAFETY: pieces that nobody else knows of, each given back once.
    unsafe {
        for w in walls.drain(..) {
            heap_caps_free(w as *mut _);
        }
        if hole > 0 {
            walls.reserve(400);
            while walls.len() < 400 {
                match heap_caps_malloc(hole, MALLOC_CAP_SPIRAM) {
                    p if p.is_null() => break,
                    p => walls.push(p as usize),
                }
            }
            // Of each only its beginning stays, and that keeps the pieces apart.
            for w in walls.iter_mut() {
                *w = heap_caps_realloc(*w as *mut _, 64, MALLOC_CAP_SPIRAM) as usize;
            }
        }
        heap_caps_get_largest_free_block(MALLOC_CAP_SPIRAM) as usize
    }
}

pub struct Radio {
    _sysloop: EspSystemEventLoop,
    netif: Option<EspNetif>,
}

impl Radio {
    pub fn new(sysloop: EspSystemEventLoop) -> Self {
        Self { _sysloop: sysloop, netif: None }
    }
    pub fn scan(&mut self) -> Result<Vec<Network>, String> {
        Ok(vec![Network { name: NAME.into(), bars: 4, locked: false }])
    }
    pub fn join(&mut self, _: &str, _: &Secret) -> Result<String, String> {
        // As a router does that has not noticed the crash.
        // SAFETY: a query.
        if unsafe { esp_reset_reason() } == esp_reset_reason_t_ESP_RST_PANIC && !REFUSED_ONCE.swap(true, Relaxed) {
            return Err("The router does not answer".into());
        }
        if self.netif.is_none() {
            let n = EspNetif::new(NetifStack::Eth).map_err(|e| e.to_string())?;
            // SAFETY: the usual ESP-IDF sequence for a wired card; everything lives until the end of the run.
            unsafe {
                let mac = esp_eth_mac_new_openeth(&eth_mac_config_t { sw_reset_timeout_ms: 100, rx_task_stack_size: 4096, rx_task_prio: 15, ..Default::default() });
                let phy = esp_eth_phy_new_dp83848(&eth_phy_config_t { phy_addr: 1, reset_timeout_ms: 100, autonego_timeout_ms: 100, reset_gpio_num: -1, ..Default::default() });
                let mut eth: esp_eth_handle_t = std::ptr::null_mut();
                let cfg = esp_eth_config_t { mac, phy, check_link_period_ms: 500, ..Default::default() };
                esp!(esp_eth_driver_install(&cfg, &mut eth)).map_err(|e| e.to_string())?;
                let mut addr = [0x02u8, 0, 0, 0x12, 0x34, 0x56];
                esp!(esp_eth_ioctl(eth, esp_eth_io_cmd_t_ETH_CMD_S_MAC_ADDR, addr.as_mut_ptr() as *mut _)).map_err(|e| e.to_string())?;
                esp!(esp_netif_attach(n.handle(), esp_eth_new_netif_glue(eth) as *mut _)).map_err(|e| e.to_string())?;
                esp!(esp_eth_start(eth)).map_err(|e| e.to_string())?;
            }
            self.netif = Some(n);
        }
        let n = self.netif.as_ref().expect("just made");
        for _ in 0..100 {
            if n.is_up().unwrap_or(false) {
                return n.get_ip_info().map(|i| i.ip.to_string()).map_err(|e| e.to_string());
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        Err("The network gave no address".into())
    }
    pub fn is_on(&self) -> bool {
        !cfg!(feature = "bluetooth")
    }
    pub fn connected(&self) -> bool {
        true
    }
    pub fn off(&mut self) {}
}

#[cfg(not(feature = "bluetooth"))]
pub use pretended::Bluetooth;
#[cfg(not(feature = "bluetooth"))]
mod pretended {
    use crate::Event;
    use library::post::{channel, RecvTimeoutError, Sender};
    use std::sync::atomic::{AtomicU8, Ordering::Relaxed};
    use std::sync::Mutex;
    use std::time::Duration;
    use velo_core::iphone;
    use velo_core::music::Key;
    use velo_core::phone::Task;
    use velo_core::sensors::Pretend;

    /// Sensors and an iPhone that are not there, but speak as real ones do.
    pub struct Bluetooth {
        events: Sender<Event>,
        on: Option<Sender<Task>>,
    }
    /// What the rider has said to the number: 1 no, 2 yes.
    static ANSWER: AtomicU8 = AtomicU8::new(0);
    /// And to a call.
    static CALL: Mutex<Option<(u32, bool)>> = Mutex::new(None);
    static KEYS: Mutex<Vec<Key>> = Mutex::new(vec![]);
    impl Bluetooth {
        pub fn new(events: Sender<Event>) -> Self {
            Self { events, on: None }
        }
        pub fn answer(same: bool) {
            ANSWER.store(1 + same as u8, Relaxed);
        }
        pub fn call(uid: u32, answer: bool) {
            *CALL.lock().unwrap_or_else(|e| e.into_inner()) = Some((uid, answer));
        }
        pub fn key(k: Key) {
            KEYS.lock().unwrap_or_else(|e| e.into_inner()).push(k);
        }
        pub fn battery(_: u8) {}
        pub fn set(&mut self, w: Task) {
            if !w.on() {
                return self.off();
            }
            log!("bluetooth: searching {}, {} to connect, iphone {:?}", w.sensors.search, w.sensors.connect.len(), w.phone);
            let events = &self.events;
            let tx = self.on.get_or_insert_with(|| {
                let ((tx, rx), events) = (channel::<Task>(), events.clone());
                let run = move || {
                    let (mut p, mut phone, mut want) = (Pretend::default(), iphone::Pretend::default(), Task::default());
                    loop {
                        match rx.recv_timeout(Duration::from_secs(1)) {
                            Ok(w) => want = w,
                            Err(RecvTimeoutError::Timeout) => {
                                p.step(&want.sensors, 6.0).into_iter().for_each(|e| drop(events.send(Event::Sensor(e))));
                                match ANSWER.swap(0, Relaxed) {
                                    0 => {}
                                    a => phone.answer(a == 2),
                                }
                                if let Some((uid, answer)) = CALL.lock().unwrap_or_else(|e| e.into_inner()).take() {
                                    phone.act(uid, answer);
                                }
                                std::mem::take(&mut *KEYS.lock().unwrap_or_else(|e| e.into_inner())).into_iter().for_each(|k| phone.key(k));
                                phone.step(&want.phone).into_iter().for_each(|e| drop(events.send(Event::Phone(e))));
                            }
                            Err(RecvTimeoutError::Disconnected) => return drop(events.send(Event::SensorsOff)),
                        }
                    }
                };
                let _ = std::thread::Builder::new().stack_size(8 * 1024).spawn(run);
                tx
            });
            let _ = tx.send(w);
        }
        pub fn off(&mut self) {
            self.on = None;
        }
    }
}

/// What goes wrong when `tools/test_emulator.py` asks for it, by a drag that no finger makes: from the first corner to this row.
pub fn trouble(row: i32, u: &mut Unit) -> bool {
    match row {
        319 => panic!("a crash, as asked for"),
        318 => {
            use_up(3300 << 10);
            log!("memory used up, free {:?} KB", free_kb());
        }
        316 => {
            use_up(0);
            log!("nothing left, free {:?} KB", free_kb());
            u.app.dirty = true;
        }
        314 | 313 => {
            let most = in_pieces(if row == 314 { 64 << 10 } else { 0 });
            log!("memory {}, free {:?} KB, largest piece {}", if row == 314 { "in pieces" } else { "whole again" }, free_kb(), most >> 10);
        }
        315 => {
            log!("standing still, as asked for");
            std::thread::sleep(Duration::from_secs(3600));
        }
        // The page for updates, and its button.
        312 => u.app.open_update(),
        311 => u.app.want_release(crate::now_ms()),
        // Ways in Innsbruck and around Annecy.
        317 => {
            use velo_core::{geo::Pt, roads::{Goal, Rider}};
            for (a, b) in [((47.265, 11.39), (47.283, 11.505)), ((47.265, 11.39), (47.22, 11.38)), ((47.255, 11.33), (47.3, 11.49)), ((45.9, 6.13), (45.88, 6.32)), ((45.9, 6.13), (46.05, 6.32)), ((45.9, 6.13), (47.0, 6.13))] {
                let who = Rider { at: Pt::from_lat_lon(a.0, a.1), course: None, taste: Default::default() };
                u.net.send(Cmd::Desk(Request::FindWay(u32::MAX, who, Goal::To(Pt::from_lat_lon(b.0, b.1)), Default::default())));
            }
        }
        _ => return false,
    }
    true
}

/// The wired card ignores the password. Saving a synthetic one exercises the flash settings on reboot.
#[cfg(not(feature = "bluetooth"))]
pub fn first_settings(u: &mut Unit, careful: bool) {
    let c = velo_core::net::Config { network: Some((NAME.into(), Secret("emulator credential".into()))), brightness: 60, ..Default::default() };
    if !careful {
        if let Err(e) = u.settings.save(&c) {
            log!("emulator settings: {e}");
        }
    }
    u.app.restore(c);
}

/// The rehearsal, and then the web page: there is no other way in.
pub fn begin(u: &mut Unit, mut frame: Frame, careful: bool) -> Frame {
    if cfg!(feature = "bluetooth") {
        return frame;
    }
    if !careful {
        rehearse(u, &mut frame);
    }
    u.app.set(velo_core::dev::Setting::WebPage, true);
    // There are no satellites in the emulator.
    u.app.set(velo_core::dev::Setting::Demo, true);
    frame
}

/// Draws the self-test and prints its checksums, to compare with the PC.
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

/// A ride from the first line of its log to the FIT file, on the real file system.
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
