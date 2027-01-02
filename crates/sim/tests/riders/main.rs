//! Rehearse a task using only the rider's controls. The app, screen, storage worker
//! and files are real. Radio replies and the passage of time are under test control.
//!
//! The scripts name everything in English, and read the screens in the language of `VELO_LANGUAGE`: the number of one of
//! `LANGUAGES`. `in_every_language` starts all of them again for each.
use library::{desk::Desk, Library};
use std::path::PathBuf;
use std::sync::Arc;

mod reach;
mod rides;

use velo_core::ancs::News;
use velo_core::mvt;
use velo_core::dev::Setting;
use velo_core::fit::Story;
use velo_core::geo::{bearing, Pt};
use velo_core::hanzi::Hanzi;
use velo_core::iphone;
use velo_core::lang::{needs_hanzi, sense, tr, LANGUAGES};
use velo_core::net::{Config, NetEvent, Network, Request, Secret, Whole};
use velo_core::nmea::Fix;
use velo_core::nrf::{Button::{self, Left, Power, Right}, Link, Message, Press};
use velo_core::online::{Download, Plan, TileId};
use velo_core::pages::{For, Page};
use velo_core::phone::{PhoneEvent, Want};
use velo_core::raster::Canvas;
use velo_core::regions::{self, Outline};
use velo_core::sensors::Pretend;
use velo_core::setup::{self, Opt, Setup};
use velo_core::sound::Sound;
use velo_core::storage::{Job, SquareState};
use velo_core::ui::App;
use velo_core::{say, zones, SCREEN_H, SCREEN_W};

/// What all riders of this run read. The language is one for the whole program.
fn language() -> u8 {
    std::env::var("VELO_LANGUAGE").map_or(0, |n| n.parse().expect("the number of a language"))
}
/// What this may be called on the screen. Some words have a meaning of their own in some places.
fn names(english: &str) -> impl Iterator<Item = &str> {
    let meanings = ["button", "place", "profile", "battery"].map(|w| sense(english, w));
    [english, tr(english)].into_iter().chain(meanings)
}
/// What `where_now` says for a page that one rides with.
fn screen(english: &str) -> String {
    english.strip_suffix(" page").map_or(english.into(), |n| say!("{} page", tr(n)))
}

struct Rider {
    app: App<'static>,
    saved: Config,
    folder: PathBuf,
    library: Arc<Library>,
    desk: Desk,
    now: u32,
    utc: u32,
    pending: Vec<Request>,
    pixels: Vec<u16>,
    /// Where the rider really is, on the rides that go somewhere.
    here: Pt,
    /// What was to be heard so far.
    heard: Vec<Sound>,
    /// Ways take a while to be found: they wait among what is pending.
    slow: bool,
    /// Sensors on the bicycle that can be paired.
    sensors: Option<Pretend>,
    web: Option<rides::Web>,
}

impl Drop for Rider {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.folder);
    }
}

impl Rider {
    fn new(setup: impl FnOnce(&mut Config)) -> Self {
        let name = std::thread::current();
        let folder = std::env::temp_dir().join(format!("velo-{}-{}", std::process::id(), name.name().unwrap()));
        std::fs::create_dir(&folder).unwrap();
        let library = Arc::new(Library::new(&folder, |_| Some((4 << 30, 3 << 30))));
        let app = App::new(library.atlas(), None);
        let mut saved = app.config();
        saved.setup.options.set(Opt::Language, language());
        setup(&mut saved);
        let mut r = Self {
            app, saved, folder, desk: Desk::new(Some(library.clone())), library,
            now: 0, utc: 1_800_000_000, pending: vec![], pixels: vec![0; SCREEN_W * SCREEN_H],
            here: Pt::from_lat_lon(48.85, 2.35), heard: vec![], slow: false, sensors: None, web: None,
        };
        r.boot();
        r
    }

    fn boot(&mut self) {
        self.restart();
        self.at("Menu");
    }

    fn restart(&mut self) {
        self.now = 0;
        self.pending.clear();
        self.app = App::new(self.library.atlas(), None);
        self.app.restore(self.saved.clone());
        self.app.welcome();
        self.app.request_storage();
        self.step();
    }

    fn step(&mut self) {
        self.browsed();
        let now = self.now;
        let app = &mut self.app;
        app.tick(now);
        let mut rounds = 0;
        while let Some(r) = app.next_request() {
            rounds += 1;
            assert!(rounds < 100, "repeated request {r:?}");
            match r {
                Request::Save(c) => self.saved = *c,
                Request::Play(s) => self.heard.push(s),
                Request::WifiOff => {}
                Request::Hanzi if needs_hanzi(language()) => app.on_net(NetEvent::Hanzi(Hanzi::boxes()), now),
                Request::OpenMaps => app.set_maps(self.library.atlas(), self.library.heights()),
                Request::OpenRidden => app.set_ridden(self.library.ridden()),
                Request::Scan => app.on_net(NetEvent::Networks(vec![Network { name: "Home".into(), bars: 4, locked: true }]), now),
                Request::Join(name, _) => app.on_net(NetEvent::Online { name }, now),
                Request::Zone(p) => {
                    let z = zones::find(include_bytes!("../../../../tools/zones.bin"), p).unwrap();
                    app.on_net(NetEvent::Zone(z), now);
                }
                Request::WebPage(code) => rides::Web::switch(&mut self.web, code, &self.library, app, now),
                r if Desk::takes(&r) && !(self.slow && matches!(r, Request::FindWay(..))) => self.desk.answer(r, &mut |_| Err("offline".into()), |e| app.on_net(e, now)),
                r => self.pending.push(r),
            }
        }
        app.check().unwrap();
        if app.dirty {
            app.draw(&mut Canvas::new(&mut self.pixels, SCREEN_W, SCREEN_H), now);
            app.check().unwrap();
        }
    }

    #[track_caller]
    fn at(&self, page: &str) {
        assert_eq!(self.app.where_now(), screen(page));
    }

    fn wait(&mut self, ms: u32) {
        self.now += ms;
        self.step();
    }

    fn reply(&mut self, e: NetEvent) {
        self.app.on_net(e, self.now);
        self.step();
    }

    fn press(&mut self, b: Button, p: Press) {
        println!("{}  {b:?} {p:?}", self.app.where_now());
        // Nobody reads a new page and presses again any sooner.
        self.now += if p == Press::Held { 800 } else { 400 };
        self.app.on_button(b, p, self.now);
        self.app.on_button(b, Press::Released, self.now + 1);
        self.now += 1;
        self.step();
    }

    /// Goes back with the power button, page by page.
    fn back_to(&mut self, page: &str) {
        for _ in 0..8 {
            if self.app.where_now() == screen(page) {
                return;
            }
            self.press(Power, Press::Click);
        }
        panic!("{page} not reached, but {}", self.app.where_now());
    }

    fn buttons(&mut self, buttons: &[Button]) {
        for &b in buttons {
            self.press(b, Press::Click);
        }
    }

    /// Left and right with two thumbs, let go so many milliseconds apart, as the co-processor reports it.
    fn thumbs(&mut self, apart: u32) {
        println!("{}  left and right, {apart} ms apart", self.app.where_now());
        let mut link = Link::default();
        link.on_message(Message::OnByHand, self.now.wrapping_sub(5000));
        for (b, later) in [(Some(Left), 100), (Some(Right), apart), (None, 200)] {
            self.now += later;
            if let Some(b) = b {
                link.on_message(Message::Button(b, Press::Click), self.now);
            }
            while let Some((b, p)) = link.press(self.now) {
                self.app.on_button(b, p, self.now);
            }
        }
        self.step();
    }

    fn tap(&mut self, p: (i32, i32)) {
        println!("{}  tap {p:?}", self.app.where_now());
        self.now += 100;
        self.app.on_touch(&[p], self.now);
        self.now += 60;
        self.app.on_touch(&[], self.now);
        self.step();
    }

    fn place_of(&self, label: &str) -> Option<(i32, i32)> {
        names(label).find_map(|n| self.app.place_of(n))
    }
    fn choose(&mut self, label: &str) {
        let p = self.look_for(label);
        println!("choose {label}");
        self.tap(p);
    }

    /// Where it is on the page, which a finger moves until it is in view.
    fn look_for(&mut self, label: &str) -> (i32, i32) {
        // The list of cities opens with the current choice in the middle.
        let (from, to) = if label == "Where I am" { (90, 260) } else { (260, 90) };
        for _ in 0..=20 {
            if let Some(p) = self.place_of(label) {
                return p;
            }
            if self.app.scroll_limit() == 0.0 {
                break;
            }
            for i in 0..=8 {
                self.now += 15;
                self.app.on_touch(&[(100, from + (to - from) * i / 8)], self.now);
            }
            self.now += 20;
            self.app.on_touch(&[], self.now);
            self.step();
        }
        panic!("{label} missing on {}", self.app.where_now());
    }

    fn path(&mut self, labels: &[&str]) {
        for label in labels {
            self.choose(label);
        }
    }

    fn fix(&mut self, speed: f32) {
        self.position(Pt::from_lat_lon(48.85, 2.35 + (self.app.metres() + speed) as f64 / 73_000.0), speed, 90.0);
    }

    /// A second goes by, and at its end the unit knows where it is.
    fn position(&mut self, pos: Pt, speed: f32, course: f32) {
        self.now += 1000;
        self.utc += 1;
        let wanted = self.app.wanted_sensors();
        for e in self.sensors.iter_mut().flat_map(|s| s.step(&wanted, speed)) {
            self.app.on_sensor(e, self.now);
        }
        self.app.on_fix(Fix {
            pos: Some(pos), speed_mps: speed, course: Some(course), sats: 9, hdop: 1.0,
            time_s: Some(self.utc % 86_400), day: Some(self.utc / 86_400), ..Default::default()
        }, self.now);
        self.step();
    }

    /// Rides straight on to a place.
    fn go(&mut self, to: Pt, speed: f32) {
        let from = self.here;
        let n = (from.units_to(to) * from.metres_per_unit() / speed).round().max(1.0) as usize;
        for i in 1..=n {
            self.here = from.lerp(to, i as f32 / n as f32);
            self.position(self.here, speed, bearing(from, to));
        }
    }
    fn stand(&mut self, seconds: usize) {
        (0..seconds).for_each(|_| self.position(self.here, 0.0, 0.0));
    }

    fn ride(&mut self, seconds: usize, speed: f32) {
        self.fix(0.0);
        for _ in 0..seconds {
            self.fix(speed);
        }
    }

    fn message(&mut self) {
        self.app.on_phone(PhoneEvent::Up, self.now);
        self.news(News::Message { uid: 7, app: 0, from: "Mei".into(), text: "Meet at the café 山".into(), quiet: false });
    }
    fn news(&mut self, n: News) {
        self.app.on_phone(PhoneEvent::News(n), self.now);
        self.step();
    }

    /// From a page one rides with, a finger on the bar at the top.
    fn menu(&mut self) {
        self.tap((120, 12));
        self.at("Menu");
    }
    /// Types with the letters on the screen, and then says that this is all.
    fn type_in(&mut self, text: &str) {
        assert!(["Find", "NamePlace"].contains(&self.app.where_now().as_str()), "{}", self.app.where_now());
        const ROWS: [&str; 3] = ["qwertyuiop", "asdfghjkl", "zxcvbnm"];
        for c in text.chars() {
            let key = ROWS.iter().enumerate().find_map(|(r, keys)| Some((r as i32, keys.find(c)? as i32, keys.len() as i32)));
            let (r, i, n) = key.expect("a key for each letter");
            self.tap(((240 - n * 24) / 2 + i * 24 + 12, 136 + r * 46 + 23));
        }
        self.tap((200, 136 + 3 * 46 + 23));
    }
    /// Keeps the screen as it is now, if PICTURES names a folder for that.
    fn picture(&mut self, name: &str) {
        let Some(folder) = std::env::var_os("PICTURES") else { return };
        self.app.draw(&mut Canvas::new(&mut self.pixels, SCREEN_W, SCREEN_H), self.now);
        let file = std::fs::File::create(PathBuf::from(folder).join(name).with_extension("png")).unwrap();
        let mut e = png::Encoder::new(file, SCREEN_W as u32, SCREEN_H as u32);
        e.set_color(png::ColorType::Rgb);
        let rgb: Vec<u8> = self.pixels.iter().flat_map(|p| [(p >> 11) << 3, (p >> 5 & 63) << 2, (p & 31) << 3]).map(|v| v as u8).collect();
        e.write_header().unwrap().write_image_data(&rgb).unwrap();
    }
    /// What there is to read on a page.
    fn text(&self, p: Page) -> String {
        self.app.rows(&p).iter().map(|r| format!("{} {} ", r.label, r.value)).collect()
    }

    fn story(&self) -> Story {
        assert_eq!(self.app.rows(&Page::Menu)[0].label, tr("Start"));
        let files = self.library.rides();
        assert_eq!(files.len(), 1);
        self.library.story(&files[0].name, 1500).unwrap()
    }
}

#[test]
fn save_after_fifty_metres_even_with_fewer_than_ten_fixes() {
    let mut r = Rider::new(|_| {});
    r.buttons(&[Right]);
    r.ride(7, 7.0);
    r.buttons(&[Power, Right, Right]);
    r.at("EndRide");
    assert_eq!(r.app.metres(), 49.0);
    assert!(r.place_of("Save ride").is_none());
    r.choose("Cancel");
    r.buttons(&[Power, Right]); // It was paused by hand, so it goes on by hand.
    r.fix(0.0);
    r.fix(1.0);
    assert_eq!(r.app.metres(), 50.0);
    r.buttons(&[Power, Right, Right]);
    r.choose("Save ride");
    let s = r.story();
    assert_eq!((s.ridden.metres, s.ridden.moving_ms), (50.0, 8000));
}

#[test]
fn one_button_to_start_four_to_save_and_one_to_dismiss_a_message() {
    for interrupt in [false, true] {
        let mut r = Rider::new(|c| c.phone = Some(iphone::Pretend::known()));
        r.buttons(&[Right]);
        assert_eq!(r.app.rows(&Page::Menu)[0].label, tr("Pause"));
        r.ride(25, 8.0);
        r.buttons(&[Power, Right, Right]);
        r.at("EndRide");
        if interrupt {
            r.message();
            r.buttons(&[Right]);
            r.at("EndRide");
            assert!(r.library.rides().is_empty());
        }
        r.buttons(&[Right]);
        let s = r.story();
        assert_eq!((s.ridden.metres, s.ridden.moving_ms), (200.0, 25_000));
        assert_eq!(s.ridden.pts.len(), 25);
    }
}

#[test]
fn first_ride_without_maps_pause_cancel_resume_and_find_it_again() {
    let mut r = Rider::new(|_| {});
    r.tap((120, 80)); // Miss Start in the gutter.
    r.at("Menu");
    r.wait(5000);
    r.fix(0.0);
    assert_eq!(r.app.rows(&Page::Menu)[4].value, tr("No map"));
    r.choose("Start");
    r.ride(15, 5.0);
    r.tap((120, 12));
    r.choose("Pause");
    r.fix(0.0);
    // The home screen stays open: the ride can be finished here, and on its own page.
    r.choose("Finish");
    r.at("EndRide");
    r.choose("Cancel");
    r.at("Menu");
    r.path(&["This ride", "Finish"]);
    r.at("EndRide");
    r.choose("Cancel");
    assert!(r.library.rides().is_empty());
    assert_eq!(r.app.rows(&Page::Menu)[0].label, tr("Resume"));
    r.choose("Resume");
    r.ride(25, 5.0);
    r.tap((120, 12));
    r.path(&["This ride", "Finish", "Save ride"]);
    let s = r.story();
    assert_eq!((s.ridden.metres, s.ridden.moving_ms), (200.0, 40_000));
    r.boot();
    r.choose("Rides");
    r.buttons(&[Left, Right]);
    r.at("RideFile");
    r.tap((120, 110));
    r.at("WayMap");
    assert_eq!(r.story(), s);
}

#[test]
fn ride_off_without_starting_then_answer_the_reminder() {
    for accept in [false, true] {
        let mut r = Rider::new(|_| {});
        r.ride(63, 5.0);
        r.at("Map page");
        assert_eq!(r.app.metres(), 0.0);
        r.buttons(&[if accept { Right } else { Left }]);
        r.ride(20, 5.0);
        if accept {
            r.buttons(&[Power, Right, Right, Right]);
            assert_eq!(r.story().ridden.metres, 100.0);
        } else {
            assert_eq!(r.app.rows(&Page::Menu)[0].label, tr("Start"));
            assert!(r.library.unfinished().is_none() && r.library.rides().is_empty());
        }
    }
}

#[test]
fn power_loss_before_the_clocks_go_back_keeps_the_start_and_the_ride() {
    let mut r = Rider::new(|_| {});
    let autumn = velo_core::sun::days(2027, 10, 31) * 86_400 + 3600;
    r.utc = autumn - 15;
    r.choose("Start");
    r.ride(12, 5.0); // One stationary second, nine saved and three still in memory.
    r.restart();
    assert_eq!(r.app.metres(), 45.0);
    r.ride(11, 5.0);
    r.buttons(&[Power, Right, Right, Right]);
    let s = r.story();
    assert_eq!(r.library.rides()[0].name, "2027-10-31 02.59");
    assert_eq!((s.ridden.start, s.ridden.metres, s.ridden.moving_ms), (autumn - 13, 100.0, 20_000));
    assert!(r.library.unfinished().is_none());
}

#[test]
fn locked_in_the_rain_mark_a_lap_and_finish_with_gloves() {
    let mut r = Rider::new(|_| {});
    r.buttons(&[Right]);
    r.ride(20, 5.0);
    r.fix(0.0); // The rider stops to mark the lap.
    r.press(Right, Press::Held);
    r.tap((120, 12));
    r.at("Map page");
    r.buttons(&[Power, Left, Right]);
    r.buttons(&[Right]);
    assert_ne!(r.app.where_now(), "Map page");
    r.ride(20, 5.0);
    r.buttons(&[Power, Right, Right]);
    r.at("EndRide");
    r.choose("Discard ride"); // Rain on the locked screen.
    r.at("EndRide");
    r.buttons(&[Right]);
    let s = r.story();
    assert_eq!((s.ridden.metres, s.ridden.laps), (200.0, 2));
    assert_eq!(s.laps[0].metres, 100.0);
}

#[test]
fn two_thumbs_instead_of_the_power_button() {
    let mut r = Rider::new(|_| {});
    r.buttons(&[Right]);
    r.ride(20, 5.0);
    r.fix(0.0);
    r.thumbs(60);
    r.at("control centre");
    r.thumbs(60); // All of it.
    r.at("control centre");
    r.thumbs(60);
    r.at("Map page");
    // In a menu they go back, one page at a time.
    r.menu();
    r.choose("Settings");
    r.thumbs(0);
    r.at("Menu");
    r.thumbs(140);
    r.at("Map page");
    // Too far apart they are what they are: closer, and the next page.
    r.thumbs(200);
    assert!(!["control centre", "Map page"].contains(&r.app.where_now().as_str()));
    // With wet hands and a locked screen, from the ride to its file.
    r.press(Right, Press::Held);
    r.thumbs(90);
    r.at("control centre");
    r.buttons(&[Right, Right]);
    r.at("EndRide");
    r.buttons(&[Right]);
    assert_eq!(r.story().ridden.metres, 100.0);
}

/// Home is saved with a finger on the map. After a restart one tap finds the way there, and the buttons do as well.
#[test]
fn save_home_on_the_map_and_go_there_after_a_restart() {
    let mut r = Rider::new(|_| ());
    r.fix(0.0);
    r.choose("Start");
    r.ride(10, 5.0);
    for _ in 0..12 {
        r.now += 100;
        r.app.on_touch(&[(150, 110)], r.now);
        r.step();
    }
    r.now += 100;
    r.app.on_touch(&[], r.now);
    r.at("Place");
    r.path(&["Save place"]);
    r.type_in("home");
    r.at("Place");
    r.picture("saved");
    let there = r.library.places().unwrap();
    assert!(there.len() == 1 && there[0].1.to_lowercase() == "home", "{there:?}");

    r.restart();
    r.fix(0.0);
    r.menu();
    r.path(&["Where to?", &there[0].1]);
    r.at("Plan");
    assert!(r.text(Page::Plan).contains(tr("Saved place")));
    r.path(&["Saved place", "Rename"]);
    r.type_in("s");
    r.at("Saved");
    assert_eq!(r.library.places().unwrap()[0].1.to_lowercase(), "homes");
    r.path(&["Delete place", "Delete place"]);
    r.at("Plan");
    assert!(r.library.places().unwrap().is_empty() && r.text(Page::Plan).contains(tr("Save place")));
}

/// Each in a program of its own, for the language is one for all of it.
#[test]
fn in_every_language() {
    if language() != 0 {
        return;
    }
    let riders = |n: usize| std::process::Command::new(std::env::current_exe().unwrap()).env("VELO_LANGUAGE", n.to_string()).stdout(std::process::Stdio::piped()).spawn().unwrap();
    let all: Vec<_> = (1..LANGUAGES.len()).map(|n| (LANGUAGES[n], riders(n))).collect();
    let bad: Vec<_> = all.into_iter().filter_map(|(name, r)| {
        let r = r.wait_with_output().unwrap();
        (!r.status.success()).then(|| format!("{name}:\n{}", String::from_utf8_lossy(&r.stdout)))
    }).collect();
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

fn home_network(c: &mut Config) {
    c.network = Some(("Home".into(), Secret("test only".into())));
}

/// The language itself is one for the whole program, and other riders are under way: see `chinese_waits_for_its_characters`.
#[test]
fn choose_chinese_without_its_letters_and_download_them() {
    if needs_hanzi(language()) {
        return;
    }
    let mut r = Rider::new(home_network);
    r.path(&["Settings", "Preferences", "Language", "Chinese"]);
    r.at("Letters");
    assert!(r.pending.is_empty(), "nothing is fetched unasked");
    r.choose("Wi-Fi");
    r.buttons(&[Power]);
    r.choose("Download");
    assert_eq!(r.pending.pop(), Some(Request::GetLetters(1)));
    r.reply(NetEvent::Finished(Err("Connection lost".into())));
    r.at("Letters");
    r.choose("Download");
    assert_eq!(r.pending.pop(), Some(Request::GetLetters(1)));
    r.buttons(&[Power, Power]);
    r.at("Area");
    assert_eq!(r.app.opt(Opt::Language), language(), "it goes on as before until they are here");
}

#[test]
fn read_a_message_retry_missing_letters_then_forget_the_phone() {
    let mut r = Rider::new(|c| {
        home_network(c);
        c.phone = Some(iphone::Pretend::known());
    });
    let paired = r.saved.phone.clone();
    r.message();
    r.buttons(&[Power]);
    r.at("Menu");
    r.path(&["Settings", "Phone", "More letters"]);
    r.at("Letters");
    r.choose("Wi-Fi");
    r.buttons(&[Power]);
    r.choose("Download");
    assert_eq!(r.pending.pop(), Some(Request::GetLetters(2)));
    r.reply(NetEvent::Finished(Err("Connection lost".into())));
    r.choose("Download");
    assert_eq!(r.pending.pop(), Some(Request::GetLetters(2)));
    r.reply(NetEvent::Finished(Ok("Letters are here".into())));
    let mut s = r.library.storage();
    s.letters = [true, true];
    r.reply(NetEvent::Storage(Some(s)));
    // Whoever reads Chinese needs them for the screens, too.
    let deletes = r.app.rows(&Page::Letters(For::Messages)).iter().any(|row| row.label == tr("Delete letters"));
    assert_eq!(deletes, !needs_hanzi(language()));
    r.buttons(&[Power]);
    r.choose("Forget iPhone");
    r.at("ForgetPhone");
    r.choose("Cancel");
    assert_eq!(r.app.config().phone, paired);
    r.path(&["Forget iPhone", "Forget iPhone"]);
    assert!(r.app.config().phone.is_none());
    r.boot();
    assert!(r.app.config().phone.is_none());
    assert_eq!(r.app.wanted_phone(), Want::Nothing);
    r.message(); // A late message from the old phone must not intercept Start.
    r.buttons(&[Right]);
    assert_eq!(r.app.rows(&Page::Menu)[0].label, tr("Pause"));
}

#[test]
fn ride_through_midnight_then_switch_back_to_gps_for_summer_time() {
    let mut r = Rider::new(|_| {});
    let zones = ["Settings", "Preferences", "Time zone"];
    r.path(&zones);
    r.at("Zones");
    r.choose("Kolkata");
    r.wait(4000);
    r.boot();
    assert_eq!(r.app.config().zone, zones::Choice::named(true, "Kolkata"));
    let spring = velo_core::sun::days(2027, 3, 28) * 86_400 + 3600;
    for boundary in [spring - 6 * 3600 - 1800, spring] {
        r.utc = boundary - 12;
        if boundary == spring {
            r.path(&zones);
            r.choose("Where I am");
            r.fix(0.0);
            assert_eq!(r.app.config().zone, zones::Choice::named(false, "Paris"));
            r.press(Left, Press::Held);
        }
        r.choose("Start");
        let start = r.utc + 2;
        r.ride(20, 5.0);
        r.buttons(&[Power, Right, Right, Right]);
        let name = &r.library.rides()[0].name;
        let s = r.library.story(name, 100).unwrap();
        assert_eq!((s.ridden.start, s.ridden.moving_ms, s.elapsed_ms), (start, 20_000, 20_000));
        if boundary == spring {
            assert_eq!(name, "2027-03-28 01.59");
            assert_eq!(r.library.rides().len(), 2);
            let cities = r.app.rows(&Page::Zones);
            assert_eq!(cities.iter().find(|row| row.label == tr("Paris")).unwrap().value, "UTC+2");
        } else {
            assert_eq!(name, "2027-03-27 23.59");
        }
        r.boot();
    }
}

#[test]
fn start_over_preserves_files_and_the_saved_setup_can_be_restored() {
    let mut r = Rider::new(home_network);
    let mut setup = Setup::default();
    setup.options.set(Opt::Language, language());
    setup.profile_mut().name = "Été".into();
    setup.profile_mut().pages.swap(0, 1);
    setup.keys = setup::key_set(1);
    r.choose("Start");
    r.ride(20, 5.0);
    r.buttons(&[Power, Right, Right, Right]);
    let s = r.story();
    let route = r.library.ride_as_route(&r.library.rides()[0].name).unwrap();
    let (map, _) = save_piece(&r.library, &Plan::square((264, 181)), usize::MAX);
    r.app.take_setup(setup.clone());
    r.step();
    r.boot();
    r.path(&["Settings", "Preferences", "Sound", "Auto-brightness", "Time zone", "Kolkata"]);
    r.wait(4000);
    let file = r.app.setup_file();
    let before = r.app.config();
    assert_eq!(before.setup, setup);
    assert!(!r.app.settings.on(Setting::Sound) && !r.app.settings.on(Setting::AutoLight));
    r.boot();
    let reset = ["Settings", "About", "Start over"];
    r.path(&reset);
    r.at("StartOver");
    r.choose("Cancel");
    r.boot();
    assert_eq!(r.app.config(), before);
    r.path(&reset);
    if language() != 0 {
        return; // It would be English from here on, for all riders of this run.
    }
    r.choose("Start over");
    r.boot();
    assert_eq!(r.app.config().setup, Setup::default());
    assert_eq!(r.app.config().network, before.network);
    assert_eq!(r.story(), s);
    assert!(r.library.route(&route).is_ok() && r.library.open(&map).is_ok());
    assert!(r.app.settings.on(Setting::Sound) && r.app.settings.on(Setting::AutoLight));
    assert!(!r.app.config().zone.by_hand);
    r.app.take_setup(Setup::from_file(&file).unwrap());
    r.step();
    r.boot();
    assert_eq!(r.app.config().setup, setup);
}

// One road and otherwise empty tiles.
fn save_piece(library: &Library, plan: &Plan, count: usize) -> (String, NetEvent) {
    let road = mvt::sample::tile(&[("transportation", &[(2, &[("class", "primary")], &[(100, 100), (3500, 3500)])])]);
    let mut data = (plan.skipped == 0).then_some(road);
    save_tiles(library, plan, count, |tile| if tile.level == 0 { data.take() } else { None })
}
// Use the same writer and progress reports as the unit.
fn save_tiles(library: &Library, plan: &Plan, count: usize, mut data: impl FnMut(TileId) -> Option<Vec<u8>>) -> (String, NetEvent) {
    let piece = library.next_piece(plan);
    let mut draft = library.create("new").unwrap();
    let mut d = Download::new(&mut draft, plan.clone(), vec![], 1_800_000_000).unwrap();
    for &tile in plan.tiles.iter().take(count) {
        assert!(d.put(tile, data(tile).as_deref()).unwrap());
    }
    assert!(d.worth_keeping());
    let progress = d.progress();
    d.finish().unwrap();
    (draft.finish_piece(None, piece).unwrap(), progress)
}

#[test]
fn get_a_map_lose_wifi_stop_then_resume_a_square() {
    let mut r = Rider::new(|c| {
        home_network(c);
        c.wifi = true;
    });
    let list = regions::parse_index(r#"{"features":[
        {"properties":{"id":"europe","name":"Europe","urls":{"poly":"https://download.geofabrik.de/europe.poly"}}},
        {"properties":{"id":"corse","parent":"europe","name":"Corse","urls":{"poly":"https://download.geofabrik.de/europe/france/corse.poly"}}}
    ]}"#);
    r.library.save_region_list(&list).unwrap();
    let o = Outline::parse("corse", "Corse", "none\n1\n8.5 41.3\n9.6 41.3\n9.6 43.1\n8.5 43.1\nEND\nEND\n").unwrap();
    r.library.save_outline(&o).unwrap();
    r.path(&["Maps", "Add maps", "Country or region", "Europe", "Corse"]);
    r.at("Region");
    r.tap((220, 250));
    r.at("RegionMore");
    r.choose("Download region");
    r.at("Whole");
    assert_eq!(r.pending.pop(), Some(Request::WholeSize(o.id.clone())));
    r.reply(NetEvent::WholeSize(o.id.clone(), Ok(20_000_000)));
    r.buttons(&[Power, Power]);
    r.tap((100, 298));
    r.at("Whole");
    assert!(r.pending.is_empty());
    r.choose("Download region");
    let whole = Request::Whole { id: o.id.clone(), update: false };
    assert_eq!(r.pending.pop(), Some(whole.clone()));
    let other = o.squares[0];
    let (map, _) = save_piece(&r.library, &Plan::square(other), usize::MAX);
    r.library.save_job(Some(&Job { id: o.id.clone(), ..Job::default() }));
    r.reply(NetEvent::Whole(Whole {
        id: o.id.clone(), name: o.name.clone(), part: (1, 1), kb: (10_000, 20_000),
        squares: (1, o.squares.len() as u32), ..Whole::default()
    }));
    r.reply(NetEvent::Failed("Out of range".into()));
    r.reply(NetEvent::Finished(Err("Connection lost".into())));
    // After a restart Maps can open the download before the outline is on screen.
    r.boot();
    r.wait(6000);
    assert_eq!(r.pending.pop(), Some(whole.clone()));
    r.path(&["Maps", "Downloading", "Stop download"]);
    assert_eq!(r.pending.pop(), Some(Request::StopDownload));
    r.library.save_job(None);
    r.reply(NetEvent::Finished(Ok("Stopped".into())));
    assert_eq!(r.pending.pop(), Some(Request::WholeSize(o.id.clone())));
    r.reply(NetEvent::WholeSize(o.id.clone(), Ok(20_000_000)));
    let rows = r.app.rows(&Page::Whole(o.id.clone()));
    assert_eq!(rows.iter().find(|row| row.label == tr("Map squares")).unwrap().value, say!("{} of {}", 1, o.squares.len()));
    r.choose("Resume download");
    assert_eq!(r.pending.pop(), Some(whole));
    r.choose("Stop download");
    assert_eq!(r.pending.pop(), Some(Request::StopDownload));
    r.library.save_job(None);
    r.reply(NetEvent::Finished(Ok("Stopped".into())));
    r.buttons(&[Power]);
    r.choose("Corse");
    r.buttons(&[Right]);
    r.at("Square");
    r.choose("Download");
    let Some(Request::Download(plan)) = r.pending.pop() else { panic!("no download") };
    let q = plan.square.unwrap();
    assert_ne!(q, other);
    let total = plan.tiles.len();
    let done = total - 1;
    r.reply(NetEvent::Progress { done, total, bytes: 100_000 });
    r.back_to("Menu");
    r.path(&["Maps", "Downloading"]);
    r.at("Download");
    r.choose("Stop download");
    assert_eq!(r.pending.pop(), Some(Request::StopDownload));
    let (part, progress) = save_piece(&r.library, &plan, done);
    r.reply(progress);
    r.reply(NetEvent::Finished(Ok(part)));
    assert_eq!(r.library.storage().square_state(q), SquareState::Part(done as u32));
    r.buttons(&[Power]);
    r.choose("Corse");
    r.buttons(&[Right]);
    r.choose("Resume download");
    let Some(Request::Download(rest)) = r.pending.pop() else { panic!("no continuation") };
    assert_eq!((rest.square, rest.skipped, rest.tiles.len()), (Some(q), done, 1));
    assert!(r.place_of(&say!("{} of {} tiles", done, total)).is_some());
    let (last, progress) = save_piece(&r.library, &rest, 1);
    r.reply(progress);
    assert!(r.place_of(&say!("{} of {} tiles", total, total)).is_some());
    r.reply(NetEvent::Finished(Ok(last)));
    assert_eq!(r.library.storage().square_state(q), SquareState::Here);
    assert!(r.place_of("Download again").is_some());
    assert!(r.library.open(&map).is_ok());
    for m in r.library.storage().square(q) {
        assert!(r.library.open(&m.name).is_ok());
    }
    r.back_to("Map page");
}
