//! The unit: its app, and all that the app cannot do itself. Events go in, and what the screens ask for is passed on to whoever
//! does it: the network, the co-processor, the storage chip.
use crate::*;
use esp_idf_svc::eventloop::EspSystemEventLoop;
use library::desk::Desk;
use library::post::{Receiver, Sender};
use serial::Ask;
use velo_core::sensors::Wanted;
use web_page::Upload;

pub struct Unit {
    pub app: Box<App<'static>>,
    pub settings: flash::Settings,
    pub library: Option<Arc<Library>>,
    pub net: Net,
    pub ask: Sender<Ask>,
    pub power: Power,
    pub power_at: u32,
    /// The last word of the light sensor, for the web page.
    pub light: Option<u8>,
    pub battery: (Option<u8>, bool),
    /// What was last asked of the two radios for sensors: Bluetooth and ANT+.
    pub sensors: (velo_core::phone::Task, Wanted),
    /// It is about to start anew as a USB drive.
    pub drive: Option<bool>,
    /// Switching off: since when, and the sign that everything is saved.
    pub off: Option<(u32, Receiver<()>)>,
    /// An update with a good signature, and its version. The rider has been asked about it.
    pub offered: Option<(Upload, String)>,
    /// A release from the internet that has just arrived.
    pub fetched: Option<Upload>,
}

impl Unit {
    /// Without the storage chip in a careful start: whatever crashed may lie there.
    #[inline(never)]
    pub fn new(version: &str, careful: bool, tx: Sender<Event>, ask: Sender<Ask>) -> Option<Self> {
        let sysloop = EspSystemEventLoop::take().map_err(|e| log!("event loop: {e}")).ok()?;
        let library = if careful { None } else { chip::mount().map_err(|e| log!("storage chip: {e}")).ok() };
        #[cfg(feature = "emulator")]
        credentials::trial();
        let settings = flash::Settings::new(library.as_deref());
        if let Some(l) = &library {
            l.place_next_page(version, &crate::updates::update_key());
            HUB.set_library(l.clone());
            if velo_core::dev::ENABLED {
                let _ = HUB.profile.set(profile::command);
            }
            let _ = HUB.fast.set(|| Box::new(clocks::Hurry::now()));
            journal::start(l.clone());
        }
        let net = Net::start(tx, sysloop, library.clone(), settings.secret());
        let history = library.as_ref().map_or(vec![], |l| l.battery(30 << 10));
        let mut u = Self { app: new_app(Atlas::default(), None), settings, library, net, ask, power: Power::Asking, power_at: 0, light: None, battery: (None, false), sensors: Default::default(), drive: None, off: None, offered: None, fetched: None };
        u.app.set_version(version);
        u.app.releases = crate::release::takes_releases();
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
        Some(u)
    }

    /// Its settings and its maps, as they were.
    #[inline(never)]
    pub fn restore(&mut self, careful: bool) {
        if let Some(c) = self.settings.load() {
            log!("settings restored");
            self.app.restore(c);
        } else {
            #[cfg(all(feature = "emulator", not(feature = "bluetooth")))]
            emulator::first_settings(self, careful);
        }
        if careful {
            self.app.say("Safe start after crashes", now_ms());
        }
        if self.library.is_some() {
            self.open_maps();
            self.app.request_storage();
        }
    }

    #[inline(never)]
    pub fn handle(&mut self, e: Event) {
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
            Event::Release(up) => self.fetched = Some(up),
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
    pub fn open_maps(&mut self) {
        let Some(l) = &self.library else { return };
        let t = now_ms();
        // Without the old ones first there would be both for a moment.
        self.app.set_maps(Atlas::default(), Vec::new());
        let maps = l.atlas();
        log!("{} map(s) opened in {} ms", maps.maps().len(), now_ms() - t);
        self.app.set_maps(maps, l.heights());
    }

    /// Lets the radios for sensors and the iPhone do what is wanted now. Nothing while the unit is off and only charging.
    pub fn sensors(&mut self) {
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
    pub fn perform(&mut self) {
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
                Request::GetLetters(files) => self.net.send(Cmd::Letters(files)),
                Request::Release => self.net.send(Cmd::Newest),
                Request::GetRelease(r) => self.net.send(Cmd::Release(r)),
                Request::OpenMaps => self.open_maps(),
                Request::OpenRidden => {
                    if let Some(l) = &self.library {
                        self.app.set_ridden(l.ridden());
                    }
                }
                Request::StopDownload => self.net.stop_download(),
                Request::Save(c) => match self.settings.save(&c) {
                    Ok(()) => log!("settings saved"),
                    Err(e) => {
                        log!("settings: {e}");
                        self.app.say("Settings not fully saved", now_ms());
                    }
                },
                Request::WebPage(code) => self.net.send(Cmd::WebPage(code)),
                Request::PhoneAnswer(same) => crate::net::Bluetooth::answer(same),
                Request::PhoneCall { uid, answer } => crate::net::Bluetooth::call(uid, answer),
                Request::PhoneKey(k) => crate::net::Bluetooth::key(k),
                _ => {}
            }
        }
    }

    /// The power goes only when the ride and the settings are on the chip, or when that takes suspiciously long.
    pub fn finish_off(&mut self, now: u32) {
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

    pub fn lit(&self, now: u32) -> bool {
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
