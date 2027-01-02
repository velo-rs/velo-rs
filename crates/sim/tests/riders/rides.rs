//! Whole rides. Several things go wrong on the way, one after the other or all at once, and the ride has to come out right.
use super::*;
use web_page::{serve, Hub, Input};
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::thread::{self, JoinHandle};
use velo_core::ant::{Device, KIND, RADAR_KIND};
use velo_core::fit;
use velo_core::geo::sin_cos_deg;
use velo_core::online::square_at;
use velo_core::route::{Cue, Route, Turn};
use velo_core::sensors::{Sensor, SensorEvent, RADAR};

// ---- a town ----

const STREETS: [(&str, &str, [(i32, i32); 2]); 4] = [
    ("secondary", "Grande Rue", [(400, 3000), (3600, 3000)]),
    ("minor", "Rue du Lac", [(1000, 3000), (1000, 1000)]),
    ("minor", "Rue de l'Église", [(2200, 3000), (2200, 1000)]),
    ("tertiary", "Rue de la Gare", [(1000, 1000), (3600, 1000)]),
];
/// Like many places it is not on its street, but some 24 m beside it.
const STATION: (i32, i32) = (2000, 940);

/// It does not exist, and is on one tile of the map. Its places are in units of that tile, of about 0.4 m each.
struct Town {
    x: u32,
    y: u32,
}

impl Town {
    fn build(library: &Library) -> Town {
        let p = Pt::from_lat_lon(48.85, 2.35);
        let t = Town { x: p.x as u32 >> 16, y: p.y as u32 >> 16 };
        let (kinds, names) = (STREETS.map(|s| [("class", s.0)]), STREETS.map(|s| [("class", s.0), ("name", s.1)]));
        let roads: Vec<_> = STREETS.iter().zip(&kinds).map(|(s, k)| (2, &k[..], &s.2[..])).collect();
        let labels: Vec<_> = STREETS.iter().zip(&names).map(|(s, k)| (2, &k[..], &s.2[..])).collect();
        let station = [("class", "railway"), ("subclass", "station"), ("name", "Gare de Testbourg")];
        let streets = mvt::sample::tile(&[("transportation", &roads), ("transportation_name", &labels), ("poi", &[(1, &station, &[STATION])])]);
        let middle = [((t.x as i32 & 3) * 1024 + 500, (t.y as i32 & 3) * 1024 + 500)];
        let place = mvt::sample::tile(&[("place", &[(1, &[("class", "town"), ("name", "Testbourg")], &middle)])]);
        save_tiles(library, &Plan::square(square_at(p)), usize::MAX, |id| match id.z {
            14 if (id.x, id.y) == (t.x, t.y) => Some(streets.clone()),
            12 if (id.x, id.y) == (t.x >> 2, t.y >> 2) => Some(place.clone()),
            _ => None,
        });
        t
    }
    /// The real place. The map shows all of it some 20 m too far to the north-west.
    fn real(&self, x: i32, y: i32) -> Pt {
        Pt::new(((self.x as i32) << 16) + (x + 40) * 16, ((self.y as i32) << 16) + (y + 30) * 16)
    }
}

impl Rider {
    /// Whether the unit leads somewhere: Home says so.
    fn led(&self) -> bool {
        self.app.rows(&Page::Menu).iter().any(|r| r.label == tr("Navigation"))
    }
    fn arrivals(&self) -> usize {
        self.heard.iter().filter(|s| **s == Sound::Arrived).count()
    }
    /// Finds out what was asked last, without saying so yet.
    fn work(&mut self) -> Vec<NetEvent> {
        let q = self.pending.pop().expect("a question");
        let mut answers = vec![];
        self.desk.answer(q, &mut |_| Err("offline".into()), |e| answers.push(e));
        answers
    }
    fn finish_and_save(&mut self) {
        self.buttons(&[Power, Right, Right, Right]);
    }
}

#[test]
fn through_an_unfamiliar_town_with_a_map_that_is_not_quite_right() {
    let mut r = Rider::new(|_| {});
    let town = Town::build(&r.library);
    r.boot();
    r.here = town.real(500, 3000);
    r.stand(3);
    r.choose("Start");
    r.go(town.real(700, 3000), 5.0);

    // Too many letters are wrong for the first try. For the second a single one does not matter, nor does the accent.
    r.menu();
    r.path(&["Where to?", "Find a place"]);
    r.type_in("ecluze");
    // It is broken into lines, in Chinese between any two characters.
    let close = |t: String| t.split_whitespace().collect::<String>();
    let missing = say!("\"{}\" is not on the maps here. Only maps on the unit are searched.", "ecluze");
    assert!(close(r.text(Page::Found)).contains(&close(missing)), "{}", r.text(Page::Found));
    r.choose("Search again");
    r.type_in("eglixe");
    assert!(r.text(Page::Found).contains("Testbourg") || r.place_of("Rue de l'Église").is_some());

    // The rider changes their mind while the way is still being looked for. Its answer comes too late.
    r.slow = true;
    r.choose("Rue de l'Église");
    r.at("Plan");
    let late = r.work();
    r.buttons(&[Power, Power]);
    r.path(&["Nearby", "Train station", "Gare de Testbourg"]);
    late.into_iter().for_each(|e| r.reply(e));
    assert!(r.place_of("Go").is_none(), "that was the way to the street");
    r.slow = false;
    r.work().into_iter().for_each(|e| r.reply(e));
    let climbs = r.text(Page::Plan);
    assert!(!climbs.contains(tr("none")) && !climbs.contains(tr("looking")), "{climbs}");
    for way in ["Quiet", "Direct", "Balanced"] {
        r.choose(way);
        assert!(r.place_of("Go").is_some(), "{way}");
    }
    r.choose("Go");
    assert!(r.led() && r.text(Page::Route).contains("Gare de Testbourg"));

    // The turn into the Rue du Lac is missed. Before the new way is there the rider has had enough of it.
    r.slow = true;
    r.go(town.real(1500, 3000), 5.0);
    let late = r.work();
    r.menu();
    r.path(&["Navigation", "Stop navigation"]);
    late.into_iter().for_each(|e| r.reply(e));
    assert!(!r.led(), "nobody wants that way any more");
    r.slow = false;

    // Then the same place once more, now from the list of the last ones. Under the trees of the Rue de l'Église there are
    // no satellites for a while.
    r.menu();
    r.path(&["Where to?", "Gare de Testbourg", "Go"]);
    r.go(town.real(2200, 3000), 5.0);
    r.go(town.real(2200, 2500), 5.0);
    for _ in 0..20 {
        r.utc += 1;
        r.wait(1000);
    }
    r.here = town.real(2200, 2245);
    r.go(town.real(2200, 1000), 5.0);
    assert!(r.led() && r.arrivals() == 0);
    assert!(!r.pending.iter().any(|q| matches!(q, Request::FindWay(..))), "it was the right way all the time");

    // The street of the station, and then the place where one leaves the bicycle: neither is where the map has it.
    r.go(town.real(2050, 1000), 4.0);
    r.picture("arrived");
    r.stand(15);
    assert_eq!((r.arrivals(), r.led()), (1, false));
    assert_eq!(r.app.rows(&Page::Menu)[0].label, tr("Pause"), "the ride goes on");

    // On the way somewhere else the rider ends the ride, and with it the navigation.
    r.menu();
    r.path(&["Where to?", "Find a place"]);
    r.type_in("lac");
    r.path(&["Rue du Lac", "Go"]);
    r.go(town.real(1700, 1000), 5.0);
    assert!(r.led());
    r.finish_and_save();
    assert_eq!((r.arrivals(), r.led()), (1, false));
    let s = r.story();
    // Along the streets, with the part without satellites as the crow flies.
    let real = [(500, 3000), (2200, 3000), (2200, 1000), (1700, 1000)].windows(2).map(|w| ((w[1].0 - w[0].0) as f32).hypot((w[1].1 - w[0].1) as f32) * 0.393).sum::<f32>();
    assert!((s.ridden.metres / real - 1.0).abs() < 0.03, "{} of {real} m", s.ridden.metres);
}

// ---- a descent ----

/// 900 m north, a hairpin 18 m across, 60 m back, and a turn into the village.
fn descent() -> Route {
    let mut m: Vec<(f32, f32)> = (0..=90).map(|i| (0.0, i as f32 * 10.0)).collect();
    m.extend((1..=9).map(|i| sin_cos_deg(-90.0 + i as f32 * 20.0)).map(|(s, c)| (9.0 + s * 9.0, 900.0 + c * 9.0)));
    m.extend((1..=6).map(|i| (18.0, 900.0 - i as f32 * 10.0)));
    let corner = m.len() as u32 - 1;
    m.extend((1..=20).map(|i| (18.0 + i as f32 * 10.0, 840.0)));
    let o = Pt::from_lat_lon(48.85, 2.35);
    let k = 1.0 / o.metres_per_unit();
    let pts: Vec<Pt> = m.iter().map(|(e, n)| Pt::new(o.x + (e * k) as i32, o.y - (n * k) as i32)).collect();
    let last = pts.len() as u32 - 1;
    let ele = (0..pts.len()).map(|i| 12_000 - i as i32 * 8).collect();
    let cue = |point, turn, road: &str| Cue { point, turn, exit: 0, road: road.into() };
    Route::new("Col d'Essai".into(), pts, ele, vec![cue(corner, Turn::Left, "Grande Rue"), cue(last, Turn::Arrive, "")])
}

#[test]
fn everything_happens_at_once_on_the_way_down() {
    // The call comes a second later each time, from well before the bend until the rider is in it. By day and by night, on
    // every page there is.
    for shift in 0..12 {
        let (night, page) = (shift % 2 == 1, shift / 2);
        let mut r = Rider::new(|c| c.phone = Some(iphone::Pretend::known()));
        let route = descent();
        r.library.save_route(&route.name, &route).unwrap();
        r.boot();
        r.app.set(Setting::Night, night);
        r.app.set_opt(Opt::AutoLap, 1);
        let radar = Device { kind: RADAR_KIND, number: 7, trans: 1 }.address();
        r.app.trust(Sensor { addr: radar, kind: KIND, gives: RADAR, wheel_mm: 0, name: "Radar".into() });
        r.app.on_sensor(SensorEvent::Up(radar), r.now);
        r.app.on_phone(PhoneEvent::Up, r.now);
        // A second along the route. The car behind comes nearer all the time: its distance is in steps of 3.125 m.
        let ride = |r: &mut Rider, m: f32, speed: f32| {
            let i = route.dist.partition_point(|d| *d <= m).clamp(1, route.pts.len() - 1);
            let (from, to) = (route.pts[i - 1], route.pts[i]);
            r.here = from.lerp(to, ((m - route.dist[i - 1]) / (route.dist[i] - route.dist[i - 1])).min(1.0));
            r.app.on_sensor(SensorEvent::Data(radar, RADAR_KIND as u16, vec![0x30, 1, 0, 60 - (m / 40.0) as u8, 0, 0, 3, 0]), r.now);
            r.position(r.here, speed, bearing(from, to));
        };
        ride(&mut r, 0.0, 0.0);
        r.choose("Start");
        r.menu();
        r.path(&["Where to?", "Routes", &route.name, "Start route"]);
        r.buttons(&vec![Right; page]);
        let mut shown = r.app.where_now();

        let (mut m, mut braked, mut said) = (0.0, 0, vec![]);
        while m < route.length() {
            // The rider lets it run, and brakes at the last moment.
            let speed = if (880.0..960.0).contains(&m) { 5.0 } else { 13.0 };
            let calls = 790.0 + shift as f32 * 13.0;
            if (m..m + speed).contains(&calls) {
                r.app.on_battery(9, false);
                r.news(News::Ring { uid: 5, who: "Mei".into(), acts: true });
                r.news(News::Message { uid: 6, app: 0, from: "Ivo".into(), text: "Wait at the bridge".into(), quiet: false });
            }
            m += speed;
            ride(&mut r, m, speed);
            // Whether it takes strong brakes by now.
            let late = r.app.bend_card().is_some_and(|b| b.1);
            braked += usize::from(late);
            if braked == 2 && late {
                r.picture(&format!("bend-{shift:02}"));
            }
            if let Some((words, acts)) = r.app.says() {
                assert!(!(late && acts), "nobody answers a call before a bend");
                if said.last() != Some(&words) {
                    said.push(words);
                }
            }
            // These are only there as long as there is a route with heights.
            if r.arrivals() == 1 && ["Climb page", "Route profile page"].map(screen).contains(&shown) {
                shown = screen("Map page");
            }
            assert_eq!(r.app.where_now(), shown, "nothing else changes the page");
        }
        println!("shift {shift}, night {night}, {shown}: {said:?}, {braked} s to brake");
        assert!(braked > 1 && r.heard.contains(&Sound::Bend) && r.heard.contains(&Sound::Car));
        assert!(r.heard.contains(&Sound::TurnNow), "the turn right after the bend");
        let rings = format!("Mei {}", tr("Incoming call"));
        assert_eq!(said, [rings.clone(), say!("Lap {}", 1), rings.clone(), format!("{} {}", tr("Arrived"), route.name)], "it goes on after each of them, and the message can wait");
        assert_eq!((r.arrivals(), r.led()), (1, false));

        let wait = |r: &mut Rider, seconds| (0..seconds).for_each(|_| ride(r, m, 0.0));
        wait(&mut r, 7);
        assert_eq!(r.app.says(), Some((rings, true)));
        r.buttons(&[Left]);
        assert_eq!(r.pending.pop(), Some(Request::PhoneCall { uid: 5, answer: false }));
        // Now the message has its turn, and the button that closes it does nothing else.
        r.news(News::Gone(5));
        wait(&mut r, 1);
        assert_eq!(r.app.says(), Some(("Ivo Wait at the bridge".into(), false)));
        r.buttons(&[Right]);
        assert_eq!((r.app.says(), &r.app.where_now()), (None, &shown));
        // Last of all, and not at once, the question about the battery, which has been low for all this time.
        wait(&mut r, 6);
        assert_eq!(r.app.says(), Some((format!("{} {}", say!("{}% left", 9), tr("Battery saver?")), false)));
        r.picture(&format!("saver-{shift:02}"));
        r.buttons(&[Left]);
        assert_eq!((r.app.says(), r.app.where_now(), r.app.settings.on(Setting::Saver)), (None, shown, false));
        r.finish_and_save();
        assert_eq!(r.story().ridden.laps, 2);
    }
}

// ---- a long day ----

#[test]
fn a_long_day_with_a_restart_and_a_night_loses_only_what_it_must() {
    const SPEED: f32 = 6.0;
    let day = |broken: bool| {
        let mut r = Rider::new(|_| {});
        r.sensors = Some(Pretend::default());
        r.path(&["Sensors", "Pair sensor"]);
        r.stand(4);
        for name in ["Strap 4821", &format!("{} 1203", tr("Cadence")), "Pedals 77"] {
            r.choose(name);
        }
        r.stand(3);
        r.back_to("Map page");
        let east = |r: &Rider, m: f32| Pt::new(r.here.x + (m / r.here.metres_per_unit()) as i32, r.here.y);
        let on = |r: &mut Rider, seconds: f32| r.go(east(r, seconds * SPEED), SPEED);
        r.menu();
        r.choose("Start");
        on(&mut r, 300.0);
        r.stand(45); // A traffic light.
        on(&mut r, 200.0);
        // The strap slips.
        let strap = Pretend::ALL[0].0;
        let sensors = r.sensors.take();
        if broken {
            r.app.on_sensor(SensorEvent::Down(strap), r.now);
        } else {
            r.sensors = sensors;
        }
        on(&mut r, 60.0);
        r.sensors = r.sensors.take().or(Some(Pretend::default()));
        on(&mut r, 100.0);
        if broken {
            r.buttons(&[Power]);
            r.at("control centre");
        }
        on(&mut r, 12.0);
        if broken {
            r.buttons(&[Power, Power]);
        }
        on(&mut r, 200.0);
        // The battery comes loose on a cobbled road, just before the next lines are written.
        if broken {
            r.restart();
            r.utc += 8;
            r.here = east(&r, 8.0 * SPEED);
        } else {
            on(&mut r, 8.0);
        }
        on(&mut r, 200.0);
        r.stand(600);
        // The unit stays off for the night.
        if broken {
            r.restart();
        }
        r.utc += 9 * 3600;
        r.stand(5);
        on(&mut r, 100.0);
        r.finish_and_save();
        let s = r.story();
        (s, r.library.rides()[0].name.clone())
    };
    let ((whole, name), (broken, same)) = (day(false), day(true));
    println!("whole:  {whole:?}\nbroken: {broken:?}");
    assert_eq!((&name, whole.ridden.start), (&same, broken.ridden.start));
    // Eight seconds without the unit, and up to five more that it had not written yet.
    let lost = (whole.ridden.metres - broken.ridden.metres) / SPEED;
    assert!((8.0..=14.0).contains(&lost), "{lost} s");
    let still = (whole.ridden.moving_ms - broken.ridden.moving_ms) as f32 / 1000.0;
    assert!((still - lost).abs() < 1.5, "{still} s and {lost} s");
    assert_eq!((whole.ridden.laps, whole.fastest.round()), (broken.ridden.laps, broken.fastest.round()));
    // On average, and at most.
    let close = |a: fit::Both, b: fit::Both| a.zip(b).is_some_and(|(a, b)| (a.0 - b.0).abs() <= 3.0 && (a.1 - b.1).abs() <= 3.0);
    assert!(close(whole.heart, broken.heart) && close(whole.cadence, broken.cadence) && close(whole.watts, broken.watts));
}

// ---- home again ----

/// The unit's web page, as a browser on the same network finds it.
pub struct Web {
    hub: Arc<Hub>,
    at: SocketAddr,
    code: u32,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Drop for Web {
    fn drop(&mut self) {
        self.stop.store(true, Relaxed);
        self.thread.take().into_iter().for_each(|t| t.join().unwrap());
    }
}

impl Web {
    /// As the firmware does it. A code of 0 stands for a new one.
    pub fn switch(web: &mut Option<Web>, code: Option<u32>, library: &Arc<Library>, app: &mut App, now: u32) {
        *web = None;
        let Some(code) = code else { return };
        let code = if code == 0 { 246_810 } else { code };
        app.set_code(code);
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let (at, hub, stop) = (l.local_addr().unwrap(), Arc::new(Hub::default()), Arc::new(AtomicBool::new(false)));
        hub.set_library(library.clone());
        let (h, s) = (hub.clone(), stop.clone());
        let thread = Some(thread::spawn(move || serve(l, &code.to_string(), h, s, || {}).unwrap()));
        *web = Some(Web { hub, at, code, stop, thread });
        app.on_net(NetEvent::WebPage(Some(format!("http://{at}/{code}"))), now);
    }
}

impl Rider {
    /// What the browser has asked for, and what it can see of the unit.
    pub fn browsed(&mut self) {
        let Some(web) = &self.web else { return };
        web.hub.state(self.app.state_json());
        web.hub.setup(self.app.setup_file());
        let hub = web.hub.clone();
        while let Some(i) = hub.next_input() {
            match i {
                Input::Setup(s) => self.app.take_setup(*s),
                Input::Ride(n) => self.app.request_route(&n),
                Input::StorageChanged => self.app.request_storage(),
                Input::Renamed(from, to) => self.app.route_renamed(&from, &to),
                Input::Visitor(from) => self.app.on_visitor(&from, self.now),
                i => panic!("nobody asked for {i:?}"),
            }
        }
    }
    /// Sends `part` of a request, and returns the status and what comes with it.
    fn browse(&mut self, method: &str, path: &str, body: &[u8], part: usize) -> (u32, Vec<u8>) {
        let web = self.web.as_ref().expect("a web page");
        let mut s = TcpStream::connect(web.at).unwrap();
        let path = path.replace(' ', "%20");
        write!(s, "{method} /{}/{path} HTTP/1.1\r\nHost: {}\r\nContent-Length: {}\r\n\r\n", web.code, web.at, body.len()).unwrap();
        s.write_all(&body[..part]).unwrap();
        s.shutdown(std::net::Shutdown::Write).unwrap();
        let mut b = vec![];
        s.read_to_end(&mut b).unwrap();
        self.step();
        self.step();
        let end = b.windows(4).position(|w| w == b"\r\n\r\n").expect("an answer") + 4;
        (std::str::from_utf8(&b[9..12]).unwrap().parse().unwrap(), b[end..].to_vec())
    }
    fn get(&mut self, path: &str) -> Vec<u8> {
        let (status, b) = self.browse("GET", path, &[], 0);
        assert_eq!(status, 200, "{path}");
        b
    }
    fn post(&mut self, path: &str, body: &[u8]) -> u32 {
        self.browse("POST", path, body, body.len()).0
    }
}

#[test]
fn home_again_with_a_browser_on_the_same_network() {
    let mut r = Rider::new(home_network);
    r.choose("Start");
    r.ride(100, 5.0);
    r.finish_and_save();
    let (ride, story) = (r.library.rides()[0].name.clone(), r.story());
    r.boot();
    r.path(&["Settings", "Web page", "Web page"]);
    r.wait(1000);
    let (number, code) = r.web.as_ref().map(|w| (format!("http://{}", w.at), format!("/{}", w.code))).expect("the page is on");
    // The unit says where it is: in a code for a phone, and to read below it.
    assert!(r.app.rows(&Page::Web).iter().any(|row| matches!(&row.kind, velo_core::pages::Kind::Code(c) if *c == format!("{number}{code}"))));
    r.look_for(&number);
    r.look_for(&code);

    // The ride as a file, which is the one on the chip and can be read elsewhere.
    assert!(String::from_utf8(r.get("storage")).unwrap().contains(&ride));
    let file = r.get(&format!("activity?{ride}"));
    let (mut on_chip, mut same) = (r.library.read(library::Kind::Ride, &ride).unwrap().0, vec![]);
    on_chip.read_to_end(&mut same).unwrap();
    assert!(file == same && fit::read(&file, true).unwrap() == story.ridden);

    // It becomes a route, with a name of its own.
    assert_eq!(r.post(&format!("again?{ride}"), &[]), 200);
    let route = r.library.routes()[0].name.clone();
    assert_eq!(r.post(&format!("rename-route?{route}"), "Vers le café".as_bytes()), 200);

    // The profile gets a new name. The network is gone in the middle of it: nothing of it may arrive.
    let mut setup = Setup::from_file(&r.get("setup")).unwrap();
    let old = setup.profile().name.clone();
    setup.profile_mut().name = "Été".into();
    setup.profile_mut().pages.truncate(2);
    let new = setup.to_file();
    assert_eq!(r.browse("POST", "setup", &new, new.len() / 2).0, 422);
    let mut damaged = new.clone();
    damaged[9] ^= 1;
    assert_eq!(r.post("setup", &damaged), 422);
    r.boot();
    let profile = |r: &Rider| r.app.rows(&Page::Menu).iter().find(|row| row.label == tr("Profile")).unwrap().value.clone();
    assert_eq!(profile(&r), sense(&old, "profile"));
    assert!(r.web.is_none() || r.place_of("Start").is_some());

    // The page is switched on again. It is still where it was, and now all of it arrives.
    let code = r.app.config().code;
    r.path(&["Settings", "Web page", "Web page"]);
    r.wait(1000);
    assert_eq!(r.web.as_ref().unwrap().code, code);
    assert_eq!(r.post("setup", &new), 200);
    assert_eq!((profile(&r), r.app.config().setup), ("Été".into(), setup));
    assert_eq!(r.post("ride?Vers le café", &[]), 200);
    assert!(r.led() && r.text(Page::Route).contains("Vers le café"));
    // After the next start all of that is still there.
    r.boot();
    assert_eq!((profile(&r), r.led()), ("Été".into(), true));
    assert_eq!(r.story(), story);
}
