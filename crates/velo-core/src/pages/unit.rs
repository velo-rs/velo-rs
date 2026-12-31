//! What the pages of the unit itself say: storage, USB, Wi-Fi, the web page, and what it is made of.
use super::*;

impl App<'_> {
    pub(super) fn storage_page(&self) -> Vec<Row> {
        let Some(s) = &self.storage else { return vec![text("Storage unavailable.")] };
        let ours: u64 = s.maps.iter().map(|m| m.bytes).sum();
        let used = s.total.saturating_sub(s.free);
        let mut v = vec![
            row("Used", say!("{} of {}", size(used), size(s.total)), Kind::Progress(used as f32 / s.total.max(1) as f32), Act::None),
            row("Free", size(s.free), Kind::Info, Act::None),
            row("Maps", size(ours), Kind::Go, Act::Open(Page::Maps)),
        ];
        if !s.stock_maps.is_empty() {
            v.push(row("Stock maps", size(s.stock_maps.iter().map(|m| m.1).sum()), Kind::Go, Act::Open(Page::StockMaps)));
        }
        self.paragraph(&mut v, "Files of the stock firmware. Only its maps can be deleted here.");
        v.extend(s.stock.iter().map(|f| row(&f.name, if f.files == 1 { say!("1 file, {}", size(f.bytes)) } else { say!("{} files, {}", f.files, size(f.bytes)) }, Kind::Info, Act::None)));
        v
    }
    pub(super) fn cable_page(&self) -> Vec<Row> {
        let mut v = Vec::new();
        self.paragraph(&mut v, "Open the VELO folder on the USB drive for rides, routes, maps and logs.");
        v.push(switch("Allow changes", self.cable_changes, Act::CableChanges));
        if self.cable_changes {
            self.paragraph(&mut v, "Add GPX files to VELO/ROUTES. Eject the drive before unplugging to avoid file damage.");
        }
        let why = if self.ride.stage != Stage::Waiting { "Finish your ride first." } else if self.downloading() { "Wait for the download, or stop it." } else { "" };
        v.push(button("Connect", why.is_empty(), Act::Cable));
        self.paragraph(&mut v, if why.is_empty() { "The unit restarts when USB connects and disconnects." } else { why });
        v
    }
    pub(super) fn stock_maps_page(&self) -> Vec<Row> {
        let mut v = vec![text("Used by the stock firmware only."), text("Select a map to delete it.")];
        v.extend(self.storage.iter().flat_map(|s| &s.stock_maps).map(|(n, b)| row(&stock_title(n), size(*b), Kind::Go, Act::Open(Page::DeleteStockMap(n.clone())))));
        v
    }
    pub(super) fn delete_stock_map_page(&self, name: &str) -> Vec<Row> {
        let mut v = vec![text(stock_title(name))];
        self.paragraph(&mut v, "To get it back, use the app for the stock firmware.");
        answers(&mut v, "Cancel", "Delete map", true, Act::DeleteStockMap(name.into()));
        v
    }
    pub(super) fn wifi_page(&self) -> Vec<Row> {
        let on = self.wifi != Wifi::Off;
        let mut v = vec![row("Wi-Fi", "", Kind::Switch(on), Act::WifiSwitch)];
        if let Wifi::Failed(why) = &self.wifi {
            self.paragraph(&mut v, &if self.again.is_some() { say!("{}. Trying again…", why) } else { why.clone() });
        }
        match &self.wifi {
            Wifi::Scanning => v.push(text("Looking for networks…")),
            Wifi::Joining(n) => v.push(text(say!("Joining {}…", n))),
            _ if on && self.networks.is_empty() => v.push(text("No networks found.")),
            _ => {}
        }
        if on {
            for (i, n) in self.networks.iter().enumerate() {
                let here = matches!(&self.wifi, Wifi::Online(o) if *o == n.name);
                v.push(row("", if here { "Connected" } else { "" }, Kind::Signal(n.bars, n.locked), Act::Join(i)).named(&n.name));
            }
        }
        if let Some((n, _)) = &self.known {
            v.push(row("Forget network", "", Kind::Button(true), Act::Forget).reads(n));
        }
        v
    }
    pub(super) fn developer_page(&self) -> Vec<Row> {
        let sw = |name: &str, s: Setting| switch(name, self.settings.on(s), Act::Toggle(s));
        let mut v = vec![
            sw("Frame rate", Setting::FrameRate),
            sw("Redraw non-stop", Setting::NonStop),
            sw("Map, GPS and touch", Setting::Details),
            sw("Log to storage", Setting::Log),
            sw("Demo ride", Setting::Demo),
        ];
        if self.in_demo() {
            v.push(row("Take a wrong turn", "", Kind::Button(self.pos.is_some()), Act::Astray));
        }
        self.paragraph(&mut v, "The demo simulates a climb. Your ride pauses until you exit.");
        v
    }
    pub(super) fn web_page(&self) -> Vec<Row> {
        let mut v = vec![switch("Web page", self.web_page_on(), Act::Toggle(Setting::WebPage))];
        if let Some(a) = &self.arriving {
            let left = a.minutes.map_or(String::new(), |m| say!(", {} min", m));
            v.push(row("Receiving", format!("{}{left}", crate::units::percent(a.percent())), Kind::Progress(a.percent() as f32 / 100.0), Act::None));
        }
        if self.web_page_on() {
            match (&self.web_at, &self.wifi) {
                (Some(a), _) => {
                    if a.len() <= CODE_MAX {
                        v.push(text("On the same Wi-Fi, scan or open:"));
                        v.push(row("", "", Kind::Code(a.clone()), Act::None));
                    } else {
                        v.push(text("On the same Wi-Fi, open:"));
                    }
                    // Too long for one row in letters that one can read while typing.
                    let (number, code) = a.rsplit_once('/').unwrap_or((a, ""));
                    v.push(info(number, String::new()));
                    v.push(info(&format!("/{code}"), String::new()));
                    self.paragraph(&mut v, "The browser warns the first time. Check the address, then continue.");
                    if !self.visitors.is_empty() {
                        v.push(text(say!("Used by {}", self.visitors.join(", "))));
                    }
                    v.push(button("Change code", true, Act::NewCode));
                }
                (None, Wifi::Online(_)) => v.push(text("Starting…")),
                (None, Wifi::Failed(_)) if self.again.is_some() => v.push(text("Wi-Fi: trying again…")),
                _ => v.push(text("Waiting for Wi-Fi.")),
            }
        }
        self.paragraph(&mut v, "Use a browser for maps, routes, rides and settings. Anyone with the address can see your screen and location. Approve updates on the unit.");
        v
    }
    pub(super) fn about_page(&self) -> Vec<Row> {
        let mut v = vec![head(&format!("vélo-rs {}", self.version))];
        self.paragraph(&mut v, "Map, navigation and ride computer, in Rust.");
        v.push(self.update_row());
        v.push(head("Maps"));
        self.paragraph(&mut v, &say!("{} {} contributors (ODbL). Time zones: timezone-boundary-builder", CREDIT[0], CREDIT[1]));
        self.paragraph(&mut v, &crate::heights::CREDIT.join(" "));
        v.push(head("Typefaces and icons"));
        self.paragraph(&mut v, "Inter and Barlow (SIL OFL). Material Symbols (Apache 2.0)");
        if let Some((a, b)) = self.meter.free {
            v.push(info("Free memory", say!("{} + {} KB", a, b)));
        }
        v.push(go("Start over", String::new(), Page::StartOver));
        v
    }

    /// What has to do with the unit's connections. All else is about arranging it.
    pub(super) fn perform_unit(&mut self, a: Act, now: u32) {
        match a {
            Act::CableChanges => self.cable_changes ^= true,
            Act::Cable if self.ride.stage == Stage::Waiting && !self.downloading() => {
                self.save_settings();
                self.end_power(now);
                self.send(Request::Drive(self.cable_changes));
            }
            Act::Cable => {}
            Act::Zone(z) => {
                self.zone_from = None;
                self.zone = Choice { by_hand: z.is_some(), zone: z.or(self.zone.zone) };
                self.back(true);
            }
            Act::SearchSensors => self.search_sensors(now),
            Act::SensorsNow => self.wifi_off(),
            Act::AddSensor(a) => {
                let before = self.sensors.measures();
                if self.sensors.add(a) {
                    self.sensors.unplaced |= self.sensors.measures() & !before;
                    self.save_settings();
                }
            }
            Act::ForgetSensor(a) => {
                self.sensors.forget(a);
                self.save_settings();
                self.back(false);
            }
            Act::PairPhone => self.pair_phone(now),
            Act::ForgetPhone => self.forget_phone(),
            Act::PhoneApp(a) => self.switch_app(a),
            Act::Music(k) => self.play_key(k, now),
            Act::Join(i) => {
                let Some(n) = self.networks.get(i).cloned() else { return };
                // One that is no longer accepted has to be typed anew.
                let refused = matches!(&self.wifi, Wifi::Failed(w) if w == crate::net::REFUSED);
                match self.known.clone().filter(|k| k.0 == n.name && !refused) {
                    Some((name, secret)) => self.join(name, secret),
                    None if n.locked => self.open_page(Page::Password(Box::new(Keyboard::new(&n.name)))),
                    None => self.join(n.name, Default::default()),
                }
            }
            Act::Forget => {
                (self.known, self.again) = (None, None);
                self.save_settings();
            }
            Act::NewCode => self.new_code(),
            Act::SwitchOff => self.ask_to_leave(now, false),
            other => self.arrange(other, now),
        }
    }
}

/// "mars_italy_t1_v1783043750.map" is Italy.
fn stock_title(file: &str) -> String {
    let name = file.strip_prefix("mars_").and_then(|n| n.split("_t1").next()).unwrap_or(file).trim_end_matches(".map").replace('_', " ");
    let mut c = name.chars();
    c.next().map_or(String::new(), |f| f.to_uppercase().chain(c).collect())
}
