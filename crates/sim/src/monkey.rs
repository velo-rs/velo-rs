//! `sim monkey MAP.vpak [--seed N] [--steps N]`: uses the unit at random, for a very long time, and checks after
//! every step that all is as it must be. Real maps, a real folder as the storage chip, restarts included. Every second of a
//! ride is compared with what the receiver has said, first in the log and then in the file.
use library::desk::Desk;
use library::Library;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::Instant;
use crate::fuzz::Dice;
use velo_core::pack;
use velo_core::dev::{FrameTimes, Setting};
use velo_core::geo::{bearing, Pt};
use velo_core::net::{Config, NetEvent, Network, Request};
use velo_core::pages::Page;
use velo_core::nmea::Fix;
use velo_core::ancs::News;
use velo_core::iphone;
use velo_core::nrf::{Button, Link, Message, Press};
use velo_core::phone::{PhoneEvent, Want, Why};
use velo_core::raster::Canvas;
use velo_core::route::Route;
use velo_core::ant::{self, Air};
use velo_core::sensors::{Pretend, SensorEvent};
use velo_core::setup::{Action, Opt};
use velo_core::ui::App;
use velo_core::{SCREEN_H, SCREEN_W};

struct Monkey {
    dice: Dice,
    app: App<'static>,
    desk: Desk,
    library: Arc<Library>,
    saved: Option<Config>,
    now: u32,
    /// Seconds since the start of the world, for the receiver's clock.
    clock: u32,
    /// The time of the last fix.
    fixed: u32,
    route: Route,
    along: f32,
    speed: f32,
    /// Metres beside the route.
    beside: f32,
    lines: Vec<String>,
    counts: std::collections::BTreeMap<String, u32>,
    seen: std::collections::BTreeMap<String, u32>,
    online: bool,
    /// Tells everything, to look into one case.
    aloud: bool,
    download: Option<(usize, usize)>,
    whole: Option<velo_core::net::Whole>,
    /// A folder with a region list and outlines, in the place of the internet.
    samples: Option<String>,
    /// Metres ridden, by the receiver's own account, and points written down.
    ridden: f64,
    logged: u32,
    /// The buttons as the co-processor reports them.
    link: Link,
    /// Seconds that have to get into the ride: those in which it got longer. When the last one was written down, and how many
    /// there have been since the clock went on by more than a night: that has to be so for a while before it is believed.
    owed: std::collections::BTreeSet<u32>,
    last: Option<u32>,
    far: u32,
    /// When it was told to switch off. The power goes some seconds later, and the button has nothing to say any more.
    off: Option<u32>,
    rides: Rides,
    sensors: Pretend,
    air: Air,
    iphone: iphone::Pretend,
    /// Files with more letters are on the chip, and this is what all of their letters look like.
    letters: Option<velo_core::letters::Picture>,
}

/// Where the receiver has been in the last hours, second by second. Not in the memory, which is counted.
static WAS: Mutex<[(u32, i32, i32); 1 << 16]> = Mutex::new([(0, 0, 0); 1 << 16]);
fn was(at: u32) -> Option<Pt> {
    let w = WAS.lock().unwrap()[at as usize % (1 << 16)];
    (w.0 == at).then(|| Pt::new(w.1, w.2))
}
/// Free bytes of the storage chip.
static FREE: AtomicU64 = AtomicU64::new(ROOM);
const ROOM: u64 = 2_830_000_000;
fn storage(folder: &std::path::Path) -> Arc<Library> {
    let l = Library::new(folder, |_| Some((3_827_957_760, FREE.load(Relaxed))));
    l.tidy();
    Arc::new(l)
}
/// What has been written down, to be compared with the files. It lies in files itself: the memory is counted.
#[derive(Default)]
struct Rides {
    folder: PathBuf,
    /// When the ride that is going on began, and those that are over and have no file yet.
    going: Option<u32>,
    over: Vec<u32>,
    /// Points that the chip had no room for, and the bytes that they take. They are written later, unless they get too many.
    waiting: (Vec<(u32, Pt)>, usize),
    checked: usize,
}
impl Rides {
    fn at(&self, start: u32) -> PathBuf {
        self.folder.join(format!("expected-{start}"))
    }
    fn log(&mut self, points: impl Iterator<Item = (u32, Pt)>, bytes: usize) {
        if self.waiting.1 < 64 << 10 {
            self.waiting.0.extend(points);
        }
        self.waiting.1 += bytes;
        if FREE.load(Relaxed) > 0 {
            self.write();
        }
    }
    fn write(&mut self) {
        let (points, _) = std::mem::take(&mut self.waiting);
        let Some(first) = points.first() else { return };
        let start = *self.going.get_or_insert(first.0);
        let d: Vec<u8> = points.iter().flat_map(|(t, p)| [*t as i32, p.x, p.y].map(i32::to_le_bytes)).flatten().collect();
        let f = std::fs::File::options().create(true).append(true).open(self.at(start));
        f.and_then(|mut f| std::io::Write::write_all(&mut f, &d)).expect("a place for what is expected");
    }
    fn end(&mut self, keep: bool) {
        if FREE.load(Relaxed) > 0 {
            self.write();
        }
        self.waiting = Default::default();
        match self.going.take() {
            Some(start) if keep => self.over.push(start),
            Some(start) => drop(std::fs::remove_file(self.at(start))),
            None => {}
        }
    }
    /// Every ride that is over has its file by now, with every point where it was.
    fn check(&mut self, l: &Library) {
        let rides = l.rides();
        for start in std::mem::take(&mut self.over) {
            let want = std::fs::read(self.at(start)).expect("what is expected");
            let want: Vec<[i32; 3]> = want.as_chunks::<12>().0.iter().map(|c| [0, 4, 8].map(|i| i32::from_le_bytes([c[i], c[i + 1], c[i + 2], c[i + 3]]))).collect();
            let r = rides.iter().find(|r| r.start == start).unwrap_or_else(|| panic!("the ride of {start} is not there, {} points", want.len()));
            let have = points_of(&std::fs::read(self.folder.join(format!("VELO/RIDES/{}.fit", r.name))).expect("a ride"));
            assert_eq!(have.len(), want.len(), "points of {}", r.name);
            for ((at, p), w) in have.iter().zip(&want) {
                assert_eq!(*at as i32, w[0], "a second of {}", r.name);
                assert!(p.units_to(Pt::new(w[1], w[2])) * p.metres_per_unit() < 0.5, "{}: the point of {at} is somewhere else", r.name);
            }
            let _ = std::fs::remove_file(self.at(start));
            self.checked += 1;
        }
        // What this took is not the unit's.
        crate::memory::peak();
    }
}

/// When and where each point of a FIT file is. The program's own reader has no part in it: that leaves out what is near the
/// last one.
fn points_of(d: &[u8]) -> Vec<(u32, Pt)> {
    let word = |at: usize| u32::from_le_bytes(d[at..at + 4].try_into().unwrap());
    let degrees = |v: u32| v as i32 as f64 * 180.0 / (1u32 << 31) as f64;
    let (mut at, end) = (d[0] as usize, d[0] as usize + word(4) as usize);
    let mut kinds: [(u16, Vec<(u8, usize)>); 16] = Default::default();
    let mut out = vec![];
    while at < end {
        let head = d[at];
        let (global, fields) = &mut kinds[head as usize & 15];
        at += 1;
        if head & 0x40 != 0 {
            *global = u16::from_le_bytes([d[at + 2], d[at + 3]]);
            *fields = (0..d[at + 4] as usize).map(|i| (d[at + 5 + 3 * i], d[at + 6 + 3 * i] as usize)).collect();
            at += 5 + 3 * fields.len();
            continue;
        }
        let mut of = [0; 3];
        for (field, size) in fields.iter() {
            if let Some(i) = [253, 0, 1].iter().position(|f| f == field) {
                of[i] = word(at);
            }
            at += size;
        }
        if *global == 20 {
            out.push((of[0] + 631_065_600, Pt::from_lat_lon(degrees(of[1]), degrees(of[2]))));
        }
    }
    out
}

fn fresh(library: &Arc<Library>, saved: &Option<Config>) -> App<'static> {
    let mut a = App::new(library.atlas(), None);
    a.set_both(crate::both);
    if let Some(c) = saved {
        a.restore(c.clone());
    }
    a.request_storage();
    a
}

impl Monkey {
    fn note(&mut self, t: String) {
        let kind = t.split([' ', '(', '{']).next().unwrap_or("").to_string();
        *self.counts.entry(kind).or_default() += 1;
        self.lines.push(format!("{} {t}", self.now));
        if self.aloud {
            println!("{} {t} | {:.0} m, record {}, demo {}", self.now, self.app.metres(), self.app.opt(Opt::Record) == 0, self.app.in_demo());
        }
        if self.lines.len() > 60 {
            self.lines.remove(0);
        }
    }

    fn step(&mut self) {
        let d = &mut self.dice;
        match d.roll(100) {
            // One tap, anywhere.
            0..=24 => {
                let p = (d.roll(240) as i32, d.roll(320) as i32);
                self.note(format!("tap {p:?}"));
                self.app.on_touch(&[p], self.now);
                self.now = self.now.wrapping_add(60);
                self.app.on_touch(&[], self.now);
            }
            25..=34 => {
                let (a, b) = ((d.roll(240) as i32, d.roll(320) as i32), (d.roll(240) as i32, d.roll(320) as i32));
                let two = d.roll(4) == 0;
                self.note(format!("drag {a:?} {b:?} {two}"));
                for i in 0..=6 {
                    let p = (a.0 + (b.0 - a.0) * i / 6, a.1 + (b.1 - a.1) * i / 6);
                    if two { self.app.on_touch(&[p, b], self.now) } else { self.app.on_touch(&[p], self.now) }
                    self.now = self.now.wrapping_add(25);
                }
                self.app.on_touch(&[], self.now);
            }
            // From the very bottom: the control centre.
            35..=36 => {
                self.note("pull".into());
                (0..8).for_each(|i| self.app.on_touch(&[(120, 316 - i * 14)], self.now.wrapping_add(i as u32 * 20)));
                self.now = self.now.wrapping_add(200);
                self.app.on_touch(&[], self.now);
            }
            37..=41 => {
                let p = (d.roll(240) as i32, d.roll(320) as i32);
                self.note(format!("hold {p:?}"));
                self.app.on_touch(&[p], self.now);
                self.now = self.now.wrapping_add(800);
                self.app.tick(self.now);
                self.app.on_touch(&[], self.now.wrapping_add(10));
            }
            42..=61 => {
                let b = [Button::Left, Button::Right, Button::Power][d.roll(3) as usize];
                // Power held switches off; that is a restart of its own below.
                let held = d.roll(4) == 0 && b != Button::Power;
                // Sometimes the other thumb comes as well, soon or late.
                let other = if b == Button::Left { Button::Right } else { Button::Left };
                let apart = (d.roll(4) == 0).then(|| d.roll(400));
                self.note(format!("press {b:?} {held} {apart:?}"));
                self.report(b, if held { Press::Held } else { Press::Click });
                if let Some(ms) = apart {
                    self.wait(ms);
                    self.report(other, Press::Click);
                }
                if held {
                    self.wait(30);
                    self.report(b, Press::Released);
                }
                self.wait(200);
            }
            62..=64 => {
                let a = Action::ALL[d.roll(Action::ALL.len() as u32) as usize];
                self.note(format!("act {a:?}"));
                self.app.act(a, self.now);
            }
            65..=67 => {
                let o = Opt::ALL[d.roll(Opt::ALL.len() as u32) as usize];
                let v = d.roll(o.choices().len() as u32) as u8;
                self.note(format!("option {o:?} {v}"));
                self.app.set_opt(o, v);
            }
            68 => {
                let on = d.roll(2) == 0;
                let which = if d.roll(3) > 0 { Setting::Demo } else { Setting::WebPage };
                self.note(format!("{which:?} {on}"));
                self.app.set(which, on);
            }
            69 if d.roll(3) == 0 => {
                // From the browser: any setup, also one that makes little sense.
                let mut b = velo_core::setup::Setup::default().encode();
                for _ in 0..1 + d.roll(30) {
                    let i = d.roll(b.len() as u32) as usize;
                    b[i] = d.roll(50) as u8;
                }
                if let Some(s) = velo_core::setup::Setup::decode(&b) {
                    self.note("setup".into());
                    self.app.take_setup(s);
                }
            }
            69 => {
                let hours = [0, 1, 5, 9][d.roll(4) as usize];
                let clean = d.roll(2) == 0;
                self.note(format!("restart {clean} {hours}h"));
                if clean {
                    self.app.on_button(Button::Power, Press::Held, self.now);
                    self.perform();
                }
                let goes = self.off.take().is_some_and(|t| self.now.wrapping_sub(t) < 10_000);
                assert!(self.owed.len() < if clean && !goes { 1 } else { 8 }, "a restart costs {:?}", self.owed);
                self.owed.clear();
                self.rides.waiting = Default::default();
                self.link = Link::default();
                self.library = storage(&self.rides.folder);
                // What a full chip had no room for is gone.
                self.last = self.library.read_log().filter(|l| l.begun).map(|l| l.totals.at);
                self.desk = Desk::new(Some(self.library.clone()));
                self.desk.room = crate::memory::room;
                self.app = fresh(&self.library, &self.saved);
                self.clock += self.now.wrapping_sub(self.fixed).div_ceil(1000) + hours * 3600;
                self.download = None;
                (self.now, self.fixed, self.far) = (100, 100, 0);
                let d = &mut self.dice;
                if d.roll(3) == 0 {
                    // Off, on the charger, for a while.
                    let mut px = vec![0; SCREEN_W * SCREEN_H];
                    self.app.on_battery(d.roll(101) as u8, d.roll(2) == 0);
                    self.app.show_charge(self.now);
                    for _ in 0..self.dice.roll(900) {
                        self.now = self.now.wrapping_add(20);
                        self.app.tick(self.now);
                        self.perform();
                        if self.app.charge_shown(self.now) && self.app.dirty {
                            self.app.draw_charge(&mut Canvas::new(&mut px, SCREEN_W, SCREEN_H), self.now);
                        }
                        self.app.check().unwrap_or_else(|e| panic!("off: {e}"));
                    }
                    self.app.end_charge();
                }
            }
            70 => {
                self.online = d.roll(3) > 0;
                self.note(format!("network {}", self.online));
                self.app.on_net(if self.online { NetEvent::Online { name: "Home".into() } } else { NetEvent::Failed("Gone".into()) }, self.now);
            }
            // The iPhone: paired by somebody who may change their mind, or it talks nonsense.
            71 if d.roll(3) == 0 => {
                if self.app.wanted_phone() == Want::Nothing && d.roll(2) == 0 {
                    self.note("pair".into());
                    self.app.pair_phone(self.now);
                    for _ in 0..self.dice.roll(60) {
                        self.fix();
                        if self.dice.roll(8) == 0 {
                            let b = [Button::Left, Button::Right, Button::Right, Button::Power][self.dice.roll(4) as usize];
                            self.app.on_button(b, Press::Click, self.now.wrapping_add(900));
                        }
                    }
                } else {
                    let uid = d.roll(20);
                    let words = ["", "Anna", "李雷", "Are we there yet? ".repeat(9).trim_end(), "☕☕", "a\u{301}\u{fffd} \u{200f}", "WWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWW"].map(String::from);
                    let word = |d: &mut Dice| words[d.roll(words.len() as u32) as usize].clone();
                    let e = match d.roll(18) {
                        0 => PhoneEvent::Down,
                        1 => PhoneEvent::Up,
                        2 => PhoneEvent::Access(d.roll(2) == 0),
                        3 => PhoneEvent::Forgotten,
                        4 => PhoneEvent::Near,
                        5 => PhoneEvent::Compare(d.roll(1_000_000)),
                        6 => PhoneEvent::Failed([Why::Declined, Why::Nobody, Why::OldKeys, Why::Weak][d.roll(4) as usize]),
                        7 => PhoneEvent::Paired(Box::new(iphone::Pretend::bond())),
                        8 => PhoneEvent::News(News::Gone(uid)),
                        9 => PhoneEvent::News(News::App { app: d.roll(40), name: word(d) }),
                        10 | 11 => PhoneEvent::News(News::Ring { uid, who: word(d), acts: d.roll(2) == 0 }),
                        12 => PhoneEvent::News(News::Missed { uid, who: word(d) }),
                        13 => PhoneEvent::Music((d.roll(3) > 0).then(|| Box::new(velo_core::music::Music { title: word(d), artist: word(d), playing: d.roll(2) == 0, place: d.roll(400_000), rate: d.roll(300) as i16 - 100, length: (d.roll(3) > 0).then(|| d.roll(400_000)), volume: Some(d.roll(101) as u8), keys: Some(d.roll(256)) }))),
                        14 => PhoneEvent::News(News::Acted { answer: d.roll(2) == 0, well: d.roll(2) == 0 }),
                        _ => PhoneEvent::News(News::Message { uid, app: d.roll(3), from: word(d), text: word(d), quiet: d.roll(2) == 0 }),
                    };
                    self.note(format!("iphone {e:?}"));
                    self.app.on_phone(e, self.now);
                }
            }
            // Sensors that come, go, and talk nonsense.
            71 if d.roll(2) == 0 => {
                let kind = [ant::HEART_RATE, ant::CRANK, ant::POWER_METER, ant::TRAINER][d.roll(4) as usize];
                let a = if d.roll(2) == 0 { Pretend::ALL[d.roll(4) as usize].0 } else { ant::Device { kind, number: 4821, trans: 1 }.address() };
                let e = match d.roll(7) {
                    0 => SensorEvent::Down(a),
                    2 => SensorEvent::Data(a, kind as u16, (0..8).map(|_| d.roll(256) as u8).collect()),
                    1 => SensorEvent::Failed,
                    _ => SensorEvent::Data(a, [0x2A37, 0x2A5B, 0x2A63, 0x2A19][d.roll(4) as usize], (0..d.roll(14)).map(|_| d.roll(256) as u8).collect()),
                };
                self.note(format!("sensor {e:?}"));
                self.app.on_sensor(e, self.now);
            }
            71 => {
                let (p, c, busy) = (d.roll(101) as u8, d.roll(5) == 0, d.roll(1 << 30));
                self.note(format!("battery {p}"));
                self.app.on_battery(p, c);
                self.app.power.busy(busy);
            }
            72 => {
                self.beside = [0.0, 0.0, 80.0, 400.0, 9000.0][d.roll(5) as usize];
                self.along = d.roll(self.route.length() as u32) as f32;
                self.note(format!("beside {}", self.beside));
            }
            73 => {
                self.speed = [0.0, 0.5, 4.0, 8.0, 14.0, 22.0][d.roll(6) as usize];
                self.note(format!("speed {}", self.speed));
            }
            // The climbs one after the other.
            77..=79 => {
                let taps: Vec<i32> = (0..d.roll(5) + 1).map(|_| if d.roll(3) == 0 { 30 } else { 210 }).collect();
                self.note(format!("climbs {taps:?}"));
                for x in taps {
                    self.app.on_touch(&[(x, 220)], self.now);
                    self.app.on_touch(&[], self.now.wrapping_add(40));
                    self.now = self.now.wrapping_add(100);
                }
            }
            // A route from the list or from the browser, the demo among them, forwards or backwards.
            75 => {
                let all = self.library.routes();
                if !all.is_empty() {
                    let r = &all[d.roll(all.len() as u32) as usize].name;
                    let n = if d.roll(3) == 0 { format!("<{r}") } else { r.clone() };
                    self.note(format!("choose {n}"));
                    self.app.request_route(&n);
                }
            }
            // Full to the last byte, full for all but rides, or not.
            76 if d.roll(3) == 0 => {
                let free = [0, 100 << 20, ROOM, ROOM][d.roll(4) as usize];
                self.note(format!("free {free}"));
                FREE.store(free, Relaxed);
            }
            76 => {
                let l = [1, 5, 10, 20, 40, 100][d.roll(6) as usize];
                self.note(format!("light {l}"));
                self.app.on_light(l, self.now);
            }
            // Without reception, or standing about, for up to an hour.
            74 => {
                let s = [5, 60, 600, 3600][d.roll(4) as usize];
                self.note(format!("quiet {s}"));
                for _ in 0..20 {
                    self.now = self.now.wrapping_add(s * 50);
                    self.app.tick(self.now);
                }
            }
            // Riding, a while.
            _ => {
                let n = 1 + d.roll(40);
                self.note(format!("ride {n}"));
                (0..n).for_each(|_| self.fix());
            }
        }
        self.now = self.now.wrapping_add(self.dice.roll(400));
        self.app.tick(self.now);
        if let Some(mut w) = self.whole.take() {
            w.kb.0 += self.dice.roll(3000);
            if w.kb.1 == 0 {
                (w.kb, w.part, w.squares) = ((self.dice.roll(90_000), 90_000 + self.dice.roll(9)), (1, 1 + self.dice.roll(3)), (self.dice.roll(10), 10));
            } else if w.kb.0 > w.kb.1 {
                (w.kb.0, w.part.0) = (self.dice.roll(99), w.part.0 + 1);
            }
            if w.part.0 > w.part.1 {
                let r = if self.dice.roll(2) == 0 { Ok("Region downloaded".into()) } else { Err("The storage is full: 3 of 10 squares downloaded".into()) };
                self.app.on_net(NetEvent::Finished(r), self.now);
            } else {
                self.app.on_net(NetEvent::Whole(w.clone()), self.now);
                self.whole = Some(w);
            }
        }
        if let Some((done, total)) = self.download {
            let done = (done + 1 + self.dice.roll(300) as usize).min(total);
            self.app.on_net(NetEvent::Progress { done, total, bytes: done * 900 }, self.now);
            self.download = Some((done, total));
            if done == total {
                self.download = None;
                self.app.on_net(NetEvent::Finished(if self.dice.roll(2) == 0 { Ok("Somewhere 9-264-181".into()) } else { Err("Connection lost".into()) }), self.now);
            }
        }
    }

    /// The co-processor says something about a button.
    fn report(&mut self, b: Button, p: Press) {
        self.link.on_message(Message::Button(b, p), self.now);
        self.wait(0);
    }
    /// Lets some time pass, and hands on what has become of the presses.
    fn wait(&mut self, ms: u32) {
        self.now = self.now.wrapping_add(ms);
        while let Some((b, p)) = self.link.press(self.now) {
            self.app.on_button(b, p, self.now);
        }
    }

    fn fix(&mut self) {
        // A second later, or at the next full one if more has been done since. The clocks of the unit and of the receiver agree.
        let secs = self.now.wrapping_sub(self.fixed).div_ceil(1000).max(1);
        self.fixed = self.fixed.wrapping_add(secs * 1000);
        self.now = self.fixed;
        self.clock += secs;
        self.along = (self.along + self.speed) % self.route.length();
        let r = &self.route;
        let i = r.dist.partition_point(|d| *d <= self.along).clamp(1, r.pts.len() - 1);
        let (a, b) = (r.pts[i - 1], r.pts[i]);
        let p = a.lerp(b, ((self.along - r.dist[i - 1]) / (r.dist[i] - r.dist[i - 1]).max(0.01)).clamp(0.0, 1.0));
        let off = (self.beside / p.metres_per_unit()) as i32;
        let lost = self.dice.roll(60) == 0;
        let f = Fix {
            pos: (!lost).then_some(Pt::new(p.x + off, p.y)),
            speed_mps: self.speed * (0.8 + self.dice.roll(40) as f32 / 100.0),
            course: (self.speed > 1.0).then_some(bearing(a, b)),
            sats: 9,
            hdop: 1.0,
            alt_m: r.height_at(self.along),
            time_s: Some(self.clock % 86_400),
            day: Some(self.clock / 86_400),
        };
        self.ridden += f.speed_mps as f64;
        let before = self.app.metres();
        let bluetooth = self.sensors.step(&self.app.wanted_sensors(), f.speed_mps);
        for e in bluetooth.into_iter().chain(self.air.step(self.app.wanted_ant(), self.now)) {
            self.app.on_sensor(e, self.now);
        }
        for e in self.iphone.step(&self.app.wanted_phone()) {
            self.app.on_phone(e, self.now);
        }
        self.app.on_fix(f, self.now);
        if let Some(p) = f.pos {
            WAS.lock().unwrap()[self.clock as usize % (1 << 16)] = (self.clock, p.x, p.y);
            // Only the rider's own ride is kept, not the demo's.
            if !self.app.in_demo() {
                self.far = if self.last.is_some_and(|l| self.clock.abs_diff(l) > 6 * 3600) { self.far + 1 } else { 0 };
                if self.app.metres() > before && !(1..11).contains(&self.far) {
                    self.owed.insert(self.clock);
                }
            }
        }
        if self.dice.roll(3) == 0 {
            let h = r.height_at(self.along).unwrap_or(400.0) + self.dice.roll(10) as f32 / 10.0;
            self.app.on_weather(101_325.0 * (1.0 - h / 44_330.0).powf(5.255_88), 18.0);
        }
        self.app.tick(self.now.wrapping_add(1));
        self.perform();
    }

    /// Does what the app asks for, as the unit would.
    fn perform(&mut self) {
        let mut rounds = 0;
        while let Some(r) = self.app.next_request() {
            rounds += 1;
            assert!(rounds < 200, "it does not stop asking: {r:?}");
            match r {
                Request::Log(l) => {
                    let whole = [&velo_core::log::HEAD[..], &l].concat();
                    let (log, points) = velo_core::log::Log::decode(&whole).expect("the log can be read");
                    let bodies = points.iter().filter(|p| p.body.any()).count();
                    assert_eq!(points.len() + bodies + log.laps.len() + 1, l.len() / velo_core::log::LINE, "a line of the log is damaged");
                    // Neither the demo nor an estimate, but every second that the receiver has told, and where it was.
                    for p in &points {
                        assert_eq!(was(p.at), Some(p.pos), "the receiver was somewhere else at {}", p.at);
                        self.owed.remove(&p.at);
                    }
                    if let Some(last) = points.last() {
                        let missing: Vec<_> = self.owed.range(..last.at).collect();
                        assert!(missing.is_empty(), "these seconds are missing before {}: {missing:?}", last.at);
                    }
                    // A ride may have been started without a point yet.
                    self.last = Some(log.totals.at);
                    self.rides.log(points.iter().map(|p| (p.at, p.pos)), l.len());
                    self.logged += log.points;
                    if self.aloud {
                        println!("  log: {} points to {:?} m, total {:.0} m", log.points, points.last().map(|p| p.metres as u32), log.totals.lap.metres);
                    }
                    self.answer(Request::Log(l));
                }
                Request::EndRide { keep, ahead } => {
                    assert!(self.owed.is_empty(), "the ride ends without {:?}", self.owed);
                    self.rides.end(keep);
                    (self.last, self.far) = (None, 0);
                    self.answer(Request::EndRide { keep, ahead });
                }
                // Some of the letters are there, others not, and some come late.
                Request::Letters(velo_core::letters::Signs(v)) if self.letters.is_some() => {
                    let p = self.letters.clone();
                    let d = v.into_iter().map(|g| (g, p.clone().filter(|_| self.dice.roll(4) > 0))).collect();
                    let late = if self.dice.roll(3) == 0 { self.dice.roll(4000) } else { 100 };
                    self.app.on_net(NetEvent::Letters(velo_core::letters::Drawn(d)), self.now.wrapping_add(late));
                }
                // The file for them is a large one: boxes will do.
                Request::Hanzi if self.letters.is_some() => self.app.on_net(NetEvent::Hanzi(velo_core::hanzi::Hanzi::boxes()), self.now),
                r if Desk::takes(&r) => self.answer(r),
                Request::Save(mut c) => {
                    // This test keeps the simulated secrets in memory and exercises the flash format separately.
                    let (network, phone) = (c.network.take(), c.phone.take());
                    let network_blob = network.as_ref().map_or_else(Vec::new, |(name, pass)| vec![0; name.len() + pass.0.len() + 2 + 28]);
                    let phone_blob = phone.as_ref().map_or_else(Vec::new, |p| vec![0; p.encode().len() + 28]);
                    let sealed = velo_core::net::Sealed { network: &network_blob, phone: &phone_blob };
                    let e = c.encode_sealed(sealed);
                    assert!(e.len() <= velo_core::net::CONFIG_ROOM - 16, "the settings do not fit: {}", e.len());
                    let (mut restored, blobs) = Config::decode_sealed(&e).expect("saved settings can be read");
                    assert_eq!((&restored, blobs), (&*c, sealed), "saved settings come back");
                    (restored.network, restored.phone) = (network, phone);
                    self.saved = Some(restored);
                }
                Request::Scan => {
                    let n = vec![Network { name: "Home".into(), bars: 4, locked: false }, Network { name: "Café Zürich ☕ 5GHz ÆØÅ 山 «ß»".into(), bars: 1, locked: true }, Network { name: String::new(), bars: 9, locked: true }, Network { name: "WWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWW".into(), bars: 0, locked: false }];
                    self.app.on_net(NetEvent::Networks(n), self.now);
                }
                Request::Join(name, _) => self.app.on_net(if self.online { NetEvent::Online { name } } else { NetEvent::Failed("No answer".into()) }, self.now),
                Request::Download(p) => self.download = Some((p.skipped, p.skipped + p.tiles.len())),
                Request::Whole { id, .. } => {
                    assert!(self.whole.is_none() && self.download.is_none(), "one after the other");
                    self.whole = Some(velo_core::net::Whole { id, name: "Bretagne".into(), ..Default::default() });
                }
                Request::GetLetters(_) => {
                    let r = if self.dice.roll(3) == 0 { Err("The connection broke".into()) } else { Ok("Letters and emoji are here".into()) };
                    self.app.on_net(NetEvent::Progress { done: 9_000, total: 27_000, bytes: 9_000_000 }, self.now);
                    self.app.on_net(NetEvent::Finished(r), self.now);
                }
                Request::Release => {
                    let version = ["9.0.0", "1.0.0"][self.dice.roll(2) as usize].to_string();
                    let r = velo_core::release::Release { version, image: 3_400_000, signature: [7; 64], page: 200_000 };
                    let r = if self.dice.roll(4) == 0 { Err("no answer".into()) } else { Ok(Box::new(r)) };
                    // The rider may have gone on meanwhile.
                    self.app.on_net(NetEvent::Release(r), self.now.wrapping_add(self.dice.roll(3000)));
                }
                // One that works ends in a restart; here none ever does.
                Request::GetRelease(_) => {
                    self.app.on_net(NetEvent::Progress { done: 900, total: 3600, bytes: 900_000 }, self.now);
                    if self.dice.roll(2) == 0 {
                        self.app.on_net(NetEvent::Finished(Err("the connection broke".into())), self.now);
                    } else {
                        self.app.on_net(NetEvent::Finished(Ok(String::new())), self.now);
                        self.app.on_net(NetEvent::Update(Some(100)), self.now);
                        self.app.on_net(NetEvent::Update(None), self.now);
                        self.app.say("Update failed: try again", self.now);
                    }
                }
                Request::Heights => {
                    let r = if self.dice.roll(3) == 0 { Err("The server does not answer".into()) } else { Ok("Elevation added: 3 squares".into()) };
                    self.app.on_net(NetEvent::Progress { done: 1, total: 3, bytes: 560_000 }, self.now);
                    self.app.on_net(NetEvent::Finished(r), self.now);
                }
                Request::WholeSize(id) => {
                    let r = if self.dice.roll(3) == 0 { Err("It comes in 27 parts".into()) } else { Ok(self.dice.roll(1 << 30) as u64) };
                    self.app.on_net(NetEvent::WholeSize(id, r), self.now);
                }
                Request::StopDownload => {
                    if self.whole.take().is_some() {
                        self.app.on_net(NetEvent::Finished(Ok("3 of 10 squares downloaded".into())), self.now);
                    }
                    if self.download.take().is_some() {
                        self.app.on_net(NetEvent::Finished(Ok("Somewhere 9-264-181".into())), self.now);
                    }
                }
                Request::OpenRidden => self.app.set_ridden(self.library.ridden()),
                Request::OpenMaps => {
                    self.app.set_maps(self.library.atlas(), self.library.heights());
                    // Whatever is on the chip can be found on the screen, with the web page or without it.
                    let rows = self.app.rows(&Page::Routes);
                    for r in self.library.routes() {
                        assert!(rows.iter().any(|x| x.label == r.name), "{} is missing in the list of routes", r.name);
                    }
                }
                Request::WebPage(c) => self.app.on_net(NetEvent::WebPage(c.map(|_| "10.0.0.2/1".into())), self.now),
                Request::PhoneAnswer(same) => self.iphone.answer(same),
                Request::PhoneCall { uid, answer } => self.iphone.act(uid, answer),
                Request::PhoneKey(k) => self.iphone.key(k),
                Request::SwitchOff => self.off = Some(self.now),
                Request::Drive(_) | Request::Play(_) | Request::WifiOff => {}
                r => panic!("nobody does this: {r:?}"),
            }
        }
    }
    fn answer(&mut self, r: Request) {
        let mut out = vec![];
        let (samples, online) = (self.samples.clone(), self.online);
        let mut fetch = |url: &str| -> Result<Vec<u8>, String> {
            let s = samples.as_ref().filter(|_| online).ok_or("No answer")?;
            let n = url.rsplit('/').next().unwrap_or("");
            std::fs::read(format!("{s}/geo/{n}")).map_err(|_| "Not there".into())
        };
        self.desk.answer(r, &mut fetch, |e| out.push(e));
        for e in &out {
            match e {
                NetEvent::Unfinished(u) => assert_eq!(u.as_ref().and_then(|u| u.start), self.rides.going, "the ride that a restart has interrupted"),
                NetEvent::Say(t) if t == "Too short to save" => _ = self.rides.over.pop(),
                NetEvent::Storage(Some(_)) if FREE.load(Relaxed) > 0 => self.rides.check(&self.library),
                _ => {}
            }
        }
        for mut e in out {
            if let (NetEvent::Storage(Some(s)), Some(_)) = (&mut e, &self.letters) {
                s.letters = [true; 2];
            }
            // Sometimes the answer comes after the rider has done something else.
            self.app.on_net(e, self.now);
        }
    }
}

pub fn run(map: &str, folder: PathBuf, samples: Option<&str>, seed: u64, steps: u32) -> Result<(), String> {
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(folder.join("VELO/MAPS")).map_err(|e| e.to_string())?;
    std::fs::copy(map, folder.join("VELO/MAPS/Test (demo).vpak")).map_err(|e| e.to_string())?;
    // A square of a region, a map that is broken, and what the stock firmware has left.
    std::fs::copy(map, folder.join("VELO/MAPS/Test 9-264-182.vpak")).map_err(|e| e.to_string())?;
    std::fs::write(folder.join("VELO/MAPS/Broken Ærø.vpak"), b"VPAK\x01\0\x01\0").map_err(|e| e.to_string())?;
    std::fs::create_dir_all(folder.join("MAP")).map_err(|e| e.to_string())?;
    for n in ["france", "italy"] {
        std::fs::write(folder.join(format!("MAP/mars_{n}_t1_v1783043750.map")), b"mapsforge binary OSM").map_err(|e| e.to_string())?;
    }
    // Two rides of the stock firmware, and one it could not finish.
    std::fs::create_dir_all(folder.join("FITS/FIT")).map_err(|e| e.to_string())?;
    let ride = velo_core::fit::pack_as_stock(&crate::fuzz::a_ride());
    for (n, len) in [("1784000000.fit", ride.len()), ("1784100000.fit", ride.len()), ("1784200000.fit", ride.len() / 2)] {
        std::fs::write(folder.join("FITS/FIT").join(n), &ride[..len]).map_err(|e| e.to_string())?;
    }
    let library = storage(&folder);
    let pack = std::fs::read(map).map_err(|e| e.to_string())?;
    let route = pack::Pack::open(&pack).ok().and_then(|p| p.part(pack::ROUTE)).and_then(Route::decode).ok_or("the map needs a route in it")?;
    // Half of the riders have a route with several climbs.
    let route = if seed % 2 == 1 { crate::three_climbs(route) } else { route };
    // The demo has to be called that; the rider's own is the same way under another name.
    let shift = |p: &Pt| Pt::new(p.x - 60_000_000, p.y + 9_000_000);
    library.save_route(velo_core::fake::DEMO_MAP, &Route::new("Demo".into(), route.pts.iter().map(shift).collect(), route.ele.clone(), vec![]))?;
    library.save_route("Mine", &route)?;
    library.save_route("WWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWW", &Route::new("Long".into(), route.pts[..2].to_vec(), vec![], vec![]))?;
    let mut app = fresh(&library, &None);
    // Most have an iPhone. Some of these never let the unit see anything.
    if !seed.is_multiple_of(4) {
        app.trust_phone(iphone::Pretend::known());
    }
    let mut m = Monkey {
        dice: Dice(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1),
        app,
        desk: Desk::new(Some(library.clone())),
        library,
        saved: None,
        // Some begin just before the clock of the unit starts again at zero.
        now: if seed.is_multiple_of(3) { u32::MAX - 400_000 } else { 100 },
        clock: 1_784_000_000,
        fixed: if seed.is_multiple_of(3) { u32::MAX - 400_000 } else { 100 },
        route,
        along: 0.0,
        speed: 6.0,
        beside: 0.0,
        lines: vec![],
        counts: Default::default(),
        seen: Default::default(),
        online: true,
        aloud: std::env::var_os("ALOUD").is_some(),
        download: None,
        whole: None,
        samples: samples.map(str::to_string),
        ridden: 0.0,
        logged: 0,
        sensors: Pretend::default(),
        air: Air::default(),
        iphone: iphone::Pretend::default(),
        letters: if seed.is_multiple_of(2) { crate::fuzz::a_letter() } else { None },
        link: Link::default(),
        owed: Default::default(),
        off: None,
        last: None,
        far: 0,
        rides: Rides { folder: folder.clone(), ..Rides::default() },
    };
    m.iphone.shy = seed % 9 == 1;
    // Two of five ride with the battery saver, and find the screen dark at any moment.
    m.app.set(velo_core::dev::Setting::Saver, seed % 5 < 2);
    // Each rider has a language. Chinese is only spoken where its characters are; the others are asked to download them.
    m.app.set_opt(velo_core::setup::Opt::Language, ((seed + seed / 5) % velo_core::lang::LANGUAGES.len() as u64) as u8);
    m.desk.room = crate::memory::room;
    let mut px = vec![0u16; SCREEN_W * SCREEN_H];
    let mut worst = (0, String::new());
    crate::memory::start();
    let mut most = 0;
    let start = Instant::now();
    for n in 0..steps {
        let t = Instant::now();
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            m.step();
            m.perform();
            m.app.check().unwrap_or_else(|e| panic!("{e}"));
            *m.seen.entry(m.app.where_now()).or_default() += 1;
            if m.app.dirty || n % 5 == 0 {
                let (now, _) = (m.now, 0);
                m.app.draw(&mut Canvas::new(&mut px, SCREEN_W, SCREEN_H), now);
                m.app.on_frame(FrameTimes { draw_us: 40_000, send_us: 9_000, free: None }, now);
            }
            m.app.check().unwrap_or_else(|e| panic!("after drawing: {e}"));
            most = most.max(crate::memory::peak());
            assert!(most < crate::memory::UNIT, "the unit has not that much memory: {} KB", most >> 10);
        }));
        if r.is_err() {
            println!("seed {seed}, step {n}; the last things done:");
            m.lines.iter().rev().take(25).rev().for_each(|l| println!("  {l}"));
            return Err(format!("seed {seed} failed at step {n}"));
        }
        let ms = t.elapsed().as_millis();
        if ms > worst.0 {
            worst = (ms, m.lines.last().cloned().unwrap_or_default());
        }
    }
    // What had no room gets its file now.
    FREE.store(ROOM, Relaxed);
    m.answer(Request::LookAtStorage);
    // Every ride that was kept has to make sense, read the slow way and the quick way.
    let list = m.library.rides();
    for r in &list {
        let d = std::fs::read(folder.join(format!("VELO/RIDES/{}.fit", r.name))).map_err(|e| e.to_string())?;
        let f = velo_core::fit::read(&d, true).map_err(|e| format!("seed {seed}: {}: {e}", r.name))?;
        if (f.start, f.metres, f.moving_ms, f.climbed) != (r.start, r.metres, r.moving_ms, r.climbed) || f.metres < 50.0 || f.moving_ms == 0 {
            return Err(format!("seed {seed}: {} makes no sense: {} m in {} ms", r.name, f.metres, f.moving_ms));
        }
        let v = f.metres / (f.moving_ms as f32 / 1000.0);
        if !(0.3..30.0).contains(&v) {
            return Err(format!("seed {seed}: {}: {v} m/s on average", r.name));
        }
    }
    let kept: f64 = list.iter().map(|r| r.metres as f64).sum();
    println!("ridden {:.1} km, kept {:.1} km in {} points, {} files compared point by point", m.ridden / 1000.0, kept / 1000.0, m.logged, m.rides.checked);
    if kept > m.ridden * 1.02 {
        return Err(format!("seed {seed}: more kept than ridden"));
    }
    let rides = list.len();
    println!("seed {seed}: {steps} steps in {:.0} s, at most {} KB, {rides} rides kept, longest step {} ms ({}), {:?}\nseen: {:?}", start.elapsed().as_secs_f32(), most >> 10, worst.0, worst.1, m.counts, m.seen);
    // The rides stay, for other programs to check.
    let _ = std::fs::remove_dir_all(folder.join("VELO/MAPS"));
    Ok(())
}
