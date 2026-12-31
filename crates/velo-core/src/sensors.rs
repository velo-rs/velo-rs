//! Sensors: heart rate, cadence, speed and power, over Bluetooth or ANT+, as the public profiles describe them. The
//! radio side only passes on what it hears; what that means, and which sensors belong to the rider, is decided here.
use crate::ant;
use crate::behind::{Behind, Car};
use crate::bytes::{put_string, Reader};
use crate::figures::Figure;
use crate::lang::{num, tr};
use crate::net::Wifi;
use crate::nmea::Fix;
use crate::pages::{button, go, head, info, main, row, text, Act, Kind, Page, Row};
use crate::ui::App;
use crate::units::passed;
use alloc::{string::String, vec::Vec};
use core::ops::Range;

/// What a sensor measures.
pub const HEART: u8 = 1;
pub const POWER: u8 = 2;
pub const SPEED: u8 = 4;
pub const CADENCE: u8 = 8;
/// Speed or cadence or both: only its first message tells.
pub const CYCLE: u8 = 16;
/// Cars from behind, and the gear.
pub const RADAR: u8 = 32;
pub const GEARS: u8 = 64;

/// The messages with the measurements, and the charge of the battery.
pub const HEART_DATA: u16 = 0x2A37;
pub const CYCLE_DATA: u16 = 0x2A5B;
pub const POWER_DATA: u16 = 0x2A63;
pub const BATTERY_DATA: u16 = 0x2A19;

pub const MAX_SENSORS: usize = 8;
/// Connections at the same time, which is what the radio is set up for.
pub const MAX_LINKS: usize = 4;
/// A sensor that says nothing for so long has nothing to say.
const SILENT_MS: u32 = 5_000;
/// Power jumps with every push on the pedals: the mean of so many milliseconds is shown.
pub(crate) const SMOOTH_MS: u32 = 3_000;
const SEARCH_MS: u32 = 60_000;

pub type Address = [u8; 6];

/// A sensor that belongs to the rider.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sensor {
    pub addr: Address,
    /// The kind of Bluetooth address, which is needed to connect; or `ant::KIND`.
    pub kind: u8,
    pub gives: u8,
    /// Wheel size, in millimetres; 0 until it has been measured against the GPS.
    pub wheel_mm: u16,
    pub name: String,
}

impl Sensor {
    pub fn is_ant(&self) -> bool {
        self.kind == ant::KIND
    }
}

/// What a radio should be doing. Nothing at all: it can be off.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Wanted {
    pub search: bool,
    pub connect: Vec<(Address, u8)>,
}
impl Wanted {
    pub fn on(&self) -> bool {
        self.search || !self.connect.is_empty()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum SensorEvent {
    Found { addr: Address, kind: u8, gives: u8, name: String, rssi: i8 },
    Up(Address),
    Down(Address),
    /// Which measurement, and the message as it came.
    Data(Address, u16, Vec<u8>),
    /// The Bluetooth radio has started or recovered after a reset.
    Ready,
    /// The radio does not start.
    Failed,
}

/// What the body does right now.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Body {
    /// Beats, and turns of the crank, a minute.
    pub heart: Option<u8>,
    pub cadence: Option<u8>,
    pub watts: Option<u16>,
}
impl Body {
    pub fn any(&self) -> bool {
        *self != Body::default()
    }
}

/// Means and highest values of a stretch.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Effort {
    heart: Sum,
    cadence: Sum,
    watts: Sum,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
struct Sum {
    sum: u32,
    n: u32,
    most: u16,
}
impl Sum {
    fn add(&mut self, v: Option<u16>) {
        if let Some(v) = v {
            (self.sum, self.n, self.most) = (self.sum.saturating_add(v as u32), self.n + 1, self.most.max(v));
        }
    }
    fn mean(&self) -> Option<u16> {
        (self.n > 0).then(|| ((self.sum + self.n / 2) / self.n) as u16)
    }
    fn both(self, o: Sum) -> Sum {
        Sum { sum: self.sum.saturating_add(o.sum), n: self.n + o.n, most: self.most.max(o.most) }
    }
}
impl Effort {
    /// Once a second while riding.
    pub fn add(&mut self, b: &Body) {
        self.heart.add(b.heart.map(u16::from));
        // Rolling is not pedalling slowly: as everywhere, the zeros do not count.
        self.cadence.add(b.cadence.filter(|c| *c > 0).map(u16::from));
        self.watts.add(b.watts);
    }
    pub fn and(self, o: Effort) -> Effort {
        Effort { heart: self.heart.both(o.heart), cadence: self.cadence.both(o.cadence), watts: self.watts.both(o.watts) }
    }
    pub fn heart(&self) -> Option<(u16, u16)> {
        Some((self.heart.mean()?, self.heart.most))
    }
    pub fn cadence(&self) -> Option<(u16, u16)> {
        Some((self.cadence.mean()?, self.cadence.most))
    }
    pub fn watts(&self) -> Option<(u16, u16)> {
        Some((self.watts.mean()?, self.watts.most))
    }
}

/// What a sensor says about itself when it looks for company: what it measures, and its name.
pub fn advert(d: &[u8]) -> (u8, String) {
    let (mut gives, mut name) = (0, String::new());
    let mut r = d;
    while let Some((&n, rest)) = r.split_first() {
        let n = n as usize;
        if n == 0 || n > rest.len() {
            break;
        }
        let (kind, body) = (rest[0], &rest[1..n]);
        match kind {
            // Lists of services with short numbers.
            2 | 3 => body.as_chunks::<2>().0.iter().for_each(|c| gives |= service(u16::from_le_bytes([c[0], c[1]]))),
            8 | 9 => name = tidy(body),
            _ => {}
        }
        r = &rest[n..];
    }
    (gives, name)
}
fn service(id: u16) -> u8 {
    match id {
        0x180D => HEART,
        0x1816 => CYCLE,
        0x1818 => POWER,
        _ => 0,
    }
}
/// A name as it may be shown: no control characters, and no longer than a line.
fn tidy(b: &[u8]) -> String {
    let s: String = String::from_utf8_lossy(b).chars().filter(|c| !c.is_control()).take(20).collect();
    s.trim().into()
}

/// Turns of a wheel or a crank, from a counter and the time of its last step.
#[derive(Clone, Debug, Default)]
struct Turns {
    last: Option<(u32, u16)>,
    per_s: f32,
    /// When it last turned, and when it was last heard of.
    changed: u32,
    seen: Option<u32>,
    /// It has stood still since then.
    rested: bool,
    /// All turns since the connection.
    total: u32,
}
/// How many turns a second can be true. Whoever pedals more slowly than that is rolling, and has moved a foot.
const CRANK: Range<f32> = 0.4..4.0;
const WHEEL: Range<f32> = 0.0..15.0;
impl Turns {
    /// `round` is where the counter starts again; `unit` how many ticks its clock makes in a second.
    fn take(&mut self, count: u32, time: u16, round: u32, unit: f32, can: Range<f32>, now: u32) {
        let gap = self.seen.replace(now).map_or(0, |_| passed(now, self.changed));
        let Some((c, t)) = self.last else {
            (self.last, self.changed) = (Some((count, time)), now);
            return;
        };
        let (n, dt) = (count.wrapping_sub(c) & round, time.wrapping_sub(t) as f32 / unit);
        if n == 0 {
            if gap > 2_500 {
                (self.per_s, self.rested) = (0.0, true);
            }
            return;
        }
        self.last = Some((count, time));
        self.changed = now;
        let rested = core::mem::take(&mut self.rested);
        // Its clock has gone round meanwhile, or the sensor has started anew.
        let lost = gap as f32 > 65_536_000.0 / unit * 0.9;
        let v = n as f32 / dt.max(1e-3);
        if !lost && v <= can.end {
            // The first turn of a crank after rolling is counted from the last one before: that is the rest, not the
            // cadence. The next one tells. A wheel that takes long for a turn is slow.
            let rolled = can.start > 0.0 && (rested || v < can.start);
            self.per_s = if rolled { 0.0 } else { v };
            self.total = self.total.wrapping_add(n);
        }
    }
    fn now(&self, now: u32) -> Option<f32> {
        self.seen.filter(|t| passed(now, *t) < SILENT_MS).map(|_| self.per_s)
    }
}

/// A number that a sensor counts up while there is something to count.
#[derive(Clone, Copy, Debug, Default)]
struct Pulse {
    last: Option<(u32, u32)>,
    /// It has counted: some never do, and measure all the same.
    counts: bool,
}
impl Pulse {
    /// Whether it has stood still for some seconds: then the rest of the message is old.
    fn stopped(&mut self, n: u32, now: u32) -> bool {
        match self.last {
            Some((l, t)) if l == n => self.counts && passed(now, t) > 3_500,
            l => {
                self.counts |= l.is_some();
                self.last = Some((n, now));
                false
            }
        }
    }
}

/// The gear, counted from 1 as the shifting itself counts; without a front one where there is no choice.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Gear {
    pub front: Option<u8>,
    pub rear: u8,
}
impl Gear {
    pub fn words(&self) -> String {
        match self.front {
            Some(f) => alloc::format!("{f}-{}", self.rear),
            None => alloc::format!("{}", self.rear),
        }
    }
}

/// A sensor that is connected, and what it last said.
#[derive(Clone, Debug, Default)]
struct Link {
    addr: Address,
    heart: Option<(u8, u32)>,
    /// It has said that it touches the skin. Some always say that they do not, and measure all the same.
    touched: bool,
    /// Power over the last seconds.
    watts: Vec<(u32, u16)>,
    wheel: Turns,
    crank: Turns,
    battery: Option<u8>,
    /// Its battery is low, says one that does not say how much is left.
    weak: bool,
    pulse: Pulse,
    behind: Behind,
    gear: Option<Gear>,
    /// For measuring the wheel: its turns when that began, and the metres since then.
    measure: Option<(u32, f32)>,
}

impl Link {
    /// Takes a message apart. Returns what this sensor turns out to measure.
    fn take(&mut self, what: u16, d: &[u8], now: u32) -> Option<u8> {
        let mut r = Reader::new(d);
        Some(match what {
            HEART_DATA => {
                let f = r.u8()?;
                let v = if f & 1 != 0 { r.u16()? } else { r.u8()? as u16 };
                // It can tell when it does not touch the skin. And no heart beats faster than that; in the log of a
                // ride 255 means that there is none.
                self.touched |= f & 6 == 6;
                self.heart = ((1..=250).contains(&v) && (f & 6 != 4 || !self.touched)).then_some((v as u8, now));
                HEART
            }
            CYCLE_DATA => {
                let f = r.u8()?;
                if f & 1 != 0 {
                    let (n, t) = (r.u32()?, r.u16()?);
                    self.wheel.take(n, t, u32::MAX, 1024.0, WHEEL, now);
                }
                if f & 2 != 0 {
                    let (n, t) = (r.u16()?, r.u16()?);
                    self.crank.take(n as u32, t, 0xffff, 1024.0, CRANK, now);
                }
                ((f & 1) * SPEED) | ((f >> 1 & 1) * CADENCE)
            }
            POWER_DATA => {
                let (f, w) = (r.u16()?, r.u16()? as i16);
                self.watts.push((now, w.clamp(0, 3000) as u16));
                self.watts.retain(|(t, _)| passed(now, *t) < SMOOTH_MS);
                let mut gives = POWER;
                if f & 1 != 0 {
                    r.u8()?;
                }
                if f & 4 != 0 {
                    r.u16()?;
                }
                if f & 16 != 0 {
                    let (n, t) = (r.u32()?, r.u16()?);
                    self.wheel.take(n, t, u32::MAX, 2048.0, WHEEL, now);
                    gives |= SPEED;
                }
                if f & 32 != 0 {
                    let (n, t) = (r.u16()?, r.u16()?);
                    self.crank.take(n as u32, t, 0xffff, 1024.0, CRANK, now);
                    gives |= CADENCE;
                }
                gives
            }
            BATTERY_DATA => {
                self.battery = Some(r.u8()?.min(100));
                0
            }
            _ if what < 0x100 => return self.take_ant(what as u8, d.try_into().ok()?, now),
            _ => 0,
        })
    }
    /// The same for ANT+: eight bytes, four times a second.
    fn take_ant(&mut self, kind: u8, d: [u8; 8], now: u32) -> Option<u8> {
        let two = |i: usize| u16::from_le_bytes([d[i], d[i + 1]]);
        // The page; the top bit only changes back and forth. Some kinds have none.
        let page = d[0] & 0x7f;
        let mut gives = ant::gives(kind);
        let wheel = |t: &mut Turns, i: usize| t.take(two(i + 2) as u32, two(i), 0xffff, 1024.0, WHEEL, now);
        let crank = |t: &mut Turns, i: usize| t.take(two(i + 2) as u32, two(i), 0xffff, 1024.0, CRANK, now);
        match kind {
            ant::HEART_RATE => {
                let old = self.pulse.stopped(two(4) as u32 | (d[6] as u32) << 16, now);
                self.heart = ((1..=250).contains(&d[7]) && !old).then_some((d[7], now));
                if page == 7 && d[1] <= 100 {
                    self.battery = Some(d[1]);
                }
            }
            ant::SPEED_CADENCE => {
                crank(&mut self.crank, 0);
                wheel(&mut self.wheel, 4);
            }
            ant::CRANK => crank(&mut self.crank, 4),
            ant::WHEEL => wheel(&mut self.wheel, 4),
            ant::POWER_METER | ant::TRAINER => {
                let (rpm, w) = match (kind, page) {
                    (ant::POWER_METER, 0x10) => (d[3], two(6)),
                    (ant::TRAINER, 25) => (d[2], two(5) & 0x0fff),
                    // Its battery, how it was made, its settings, or the forces behind the power.
                    _ => {
                        self.weak = if page == 0x52 { matches!(d[7] >> 4 & 7, 4 | 5) } else { self.weak };
                        return Some(0);
                    }
                };
                // A trainer without power says so with all bits.
                if kind == ant::TRAINER && w == 0x0fff {
                    return Some(0);
                }
                let still = self.pulse.stopped(d[1] as u32, now);
                self.watts.push((now, if still { 0 } else { w.min(3000) }));
                self.watts.retain(|(t, _)| passed(now, *t) < SMOOTH_MS);
                gives = POWER;
                if rpm < 255 {
                    (self.crank.per_s, self.crank.seen) = (if still { 0.0 } else { rpm as f32 / 60.0 }, Some(now));
                    gives |= CADENCE;
                }
            }
            ant::RADAR_KIND => self.behind.take(d, now),
            ant::SHIFTING if page == 1 => {
                // Five bits for the rear, three for the front, all ones if unknown; then how many there are.
                let (rear, front, fronts) = (d[3] & 31, d[3] >> 5, d[4] >> 5);
                self.gear = (rear < 31).then(|| Gear { front: (front < 7 && fronts != 1).then_some(front + 1), rear: rear + 1 });
            }
            ant::DI2 if d[0] == 0 => {
                self.gear = (1..=20).contains(&d[3]).then(|| Gear { front: (1..=3).contains(&d[2]).then_some(d[2]), rear: d[3] });
                self.battery = (d[4] <= 100).then_some(d[4]).or(self.battery);
            }
            ant::SHIFTING | ant::DI2 => {}
            _ => return None,
        }
        // The battery page that all kinds have in common, with one part for each piece of a shifting.
        if matches!(kind, ant::SHIFTING | ant::RADAR_KIND) && d[0] == 0x52 {
            self.weak = matches!(d[7] >> 4 & 7, 4 | 5);
        }
        if matches!(kind, ant::CRANK | ant::WHEEL) && page == 4 {
            self.weak = matches!(d[3] >> 4 & 7, 4 | 5);
        }
        Some(gives)
    }
    fn heart(&self, now: u32) -> Option<u8> {
        self.heart.filter(|h| passed(now, h.1) < SILENT_MS).map(|h| h.0)
    }
    fn watts(&self, now: u32) -> Option<u16> {
        let last = self.watts.last().filter(|w| passed(now, w.0) < SILENT_MS)?;
        let near = || self.watts.iter().filter(|w| passed(last.0, w.0) < SMOOTH_MS);
        Some((near().map(|w| w.1 as u32).sum::<u32>() / near().count().max(1) as u32) as u16)
    }
    fn cadence(&self, now: u32) -> Option<u8> {
        self.crank.now(now).map(|v| libm::roundf(v * 60.0) as u8)
    }
}

/// One that is near, but not yet the rider's.
#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub addr: Address,
    pub kind: u8,
    pub gives: u8,
    pub name: String,
    pub rssi: i8,
}

#[derive(Default)]
pub struct Sensors {
    pub known: Vec<Sensor>,
    links: Vec<Link>,
    pub found: Vec<Found>,
    /// Since when it is being looked for new ones.
    search: Option<u32>,
    pub failed: bool,
    /// What a sensor has begun to measure and does not have a place on the pages yet.
    pub unplaced: u8,
    /// Those whose weak battery has been spoken of.
    warned: Vec<Address>,
    /// Those that were connected at some time of this ride.
    joined: Vec<Address>,
    /// The time, for the lists.
    now: u32,
}

impl Sensors {
    pub fn searching(&self) -> bool {
        self.search.is_some()
    }
    pub fn start_search(&mut self, now: u32) {
        (self.search, self.failed) = (Some(now), false);
        self.found.clear();
    }
    pub fn wanted(&self) -> Wanted {
        Wanted { search: self.search.is_some(), connect: self.known.iter().filter(|s| !s.is_ant()).take(MAX_LINKS).map(|s| (s.addr, s.kind)).collect() }
    }
    /// The same for the other radio. It takes one of each kind: the one that was added first.
    pub fn wanted_ant(&self) -> Wanted {
        let mut connect: Vec<(Address, u8)> = Vec::new();
        for s in self.known.iter().filter(|s| s.is_ant()) {
            if !connect.iter().any(|c| c.0[0] == s.addr[0]) {
                connect.push((s.addr, s.kind));
            }
        }
        Wanted { search: self.search.is_some(), connect }
    }
    pub fn bluetooth_connected(&self) -> bool {
        self.known.iter().any(|s| !s.is_ant() && self.connected(s.addr))
    }
    pub fn need_bluetooth(&self) -> bool {
        self.known.iter().any(|s| !s.is_ant())
    }
    fn is_ant(&self, a: Address) -> bool {
        self.known.iter().any(|s| s.addr == a && s.is_ant())
    }
    /// Returns whether something has changed that is worth drawing.
    pub fn tick(&mut self, now: u32) -> bool {
        self.now = now;
        let over = self.search.is_some_and(|t| passed(now, t) > SEARCH_MS);
        if over {
            self.search = None;
        }
        over
    }
    /// Nothing is connected over Bluetooth any more: its radio is off.
    pub fn unplug(&mut self) {
        let known = &self.known;
        self.links.retain(|l| known.iter().any(|s| s.addr == l.addr && s.is_ant()));
    }
    /// Returns true if the list of the rider's sensors has changed and should be saved.
    pub fn on(&mut self, e: SensorEvent, now: u32) -> bool {
        match e {
            SensorEvent::Found { addr, kind, gives, name, rssi } => {
                if self.known.iter().any(|s| s.addr == addr) || self.search.is_none() {
                    return false;
                }
                let room = self.found.len() < 12;
                match self.found.iter_mut().find(|f| f.addr == addr) {
                    Some(f) => {
                        (f.gives, f.rssi) = (f.gives | gives, rssi);
                        if !name.is_empty() {
                            f.name = name;
                        }
                    }
                    None if gives != 0 && room => self.found.push(Found { addr, kind, gives, name, rssi }),
                    None => {}
                }
            }
            SensorEvent::Up(a) => {
                self.links.retain(|l| l.addr != a);
                if self.known.iter().any(|s| s.addr == a) {
                    self.links.push(Link { addr: a, ..Link::default() });
                }
            }
            SensorEvent::Down(a) => self.links.retain(|l| l.addr != a),
            SensorEvent::Data(a, what, d) => {
                let Some(l) = self.links.iter_mut().find(|l| l.addr == a) else { return false };
                let gives = l.take(what, &d, now).unwrap_or(0);
                let Some(s) = self.known.iter_mut().find(|s| s.addr == a) else { return false };
                let all = if gives & (SPEED | CADENCE) != 0 { (s.gives | gives) & !CYCLE } else { s.gives | gives };
                return core::mem::replace(&mut s.gives, all) != all;
            }
            SensorEvent::Ready => self.failed = false,
            SensorEvent::Failed => {
                self.failed = true;
                self.unplug();
            }
        }
        false
    }
    /// Makes one of those found the rider's own.
    pub fn add(&mut self, a: Address) -> bool {
        let Some(i) = self.found.iter().position(|f| f.addr == a).filter(|_| self.known.len() < MAX_SENSORS) else { return false };
        let f = self.found.remove(i);
        let name = if f.name.is_empty() { kind_name(f.gives).into() } else { f.name };
        self.known.push(Sensor { addr: f.addr, kind: f.kind, gives: f.gives, wheel_mm: 0, name });
        true
    }
    pub fn forget(&mut self, a: Address) {
        self.known.retain(|s| s.addr != a);
        self.links.retain(|l| l.addr != a);
    }

    fn link(&self, a: Address) -> Option<&Link> {
        self.links.iter().find(|l| l.addr == a)
    }
    pub fn connected(&self, a: Address) -> bool {
        self.link(a).is_some()
    }
    /// How many of the rider's sensors are connected.
    pub fn count(&self) -> usize {
        self.known.iter().filter(|s| self.connected(s.addr)).count()
    }
    /// One that took part in this ride is gone. Those that stayed at home do not count.
    pub fn dropped(&self) -> bool {
        self.joined.iter().any(|a| self.known.iter().any(|s| s.addr == *a) && !self.connected(*a))
    }
    /// Remembers who takes part. Before a ride, that is whoever is there now.
    fn note_joined(&mut self, riding: bool) {
        if !riding {
            self.joined.clear();
        }
        let new: Vec<Address> = self.links.iter().map(|l| l.addr).filter(|a| !self.joined.contains(a)).collect();
        self.joined.extend(new);
    }
    pub fn battery(&self, a: Address) -> Option<u8> {
        self.link(a)?.battery
    }
    pub fn weak(&self, a: Address) -> bool {
        self.link(a).is_some_and(|l| l.weak || l.battery.is_some_and(|b| b < 15))
    }
    /// It has not said anything yet.
    fn silent(l: &Link) -> bool {
        l.heart.is_none() && l.watts.is_empty() && l.wheel.seen.is_none() && l.crank.seen.is_none() && l.gear.is_none() && l.behind.silent()
    }
    /// What this one measures now, in words.
    pub fn reading(&self, a: Address, now: u32) -> String {
        let Some(l) = self.link(a) else { return "Not connected".into() };
        let mut v = Vec::new();
        v.extend(l.heart(now).map(|h| say!("{} bpm", h)));
        v.extend(l.watts(now).map(|w| alloc::format!("{w} W")));
        v.extend(l.cadence(now).map(|c| say!("{} rpm", c)));
        v.extend(l.behind.words(now));
        v.extend(l.gear.map(|g| say!("gear {}", g.words())));
        if v.is_empty() {
            v.extend(l.wheel.now(now).map(|w| say!("{} rpm", num(w * 60.0, 0))));
        }
        if !v.is_empty() {
            return v.join(", ");
        }
        if Self::silent(l) { "Connected".into() } else { "No signal".into() }
    }
    /// What the rider's sensors measure together.
    pub fn measures(&self) -> u8 {
        self.known.iter().fold(0, |all, s| all | s.gives)
    }
    /// Whether one of the rider's sensors measures this, connected or not.
    pub fn have(&self, what: u8) -> bool {
        self.known.iter().any(|s| s.gives & what != 0)
    }
    /// All of them together; where two measure the same, the one that was added first.
    pub fn body(&self, now: u32) -> Body {
        let mine = || self.known.iter().filter_map(|s| self.link(s.addr));
        Body { heart: mine().find_map(|l| l.heart(now)), cadence: mine().find_map(|l| l.cadence(now)), watts: mine().find_map(|l| l.watts(now)) }
    }
    /// What the radar sees; nothing at all without one that speaks.
    pub(crate) fn cars(&self, now: u32) -> Option<Vec<Car>> {
        self.known.iter().find_map(|s| self.link(s.addr)?.behind.cars(now))
    }
    pub fn gear(&self) -> Option<Gear> {
        self.known.iter().find_map(|s| self.link(s.addr)?.gear)
    }
    /// The name of one whose battery is low, once each.
    fn weak_one(&mut self) -> Option<String> {
        let s = self.known.iter().find(|s| self.weak(s.addr) && !self.warned.contains(&s.addr))?;
        self.warned.push(s.addr);
        Some(s.name.clone())
    }
    /// Metres a second by a wheel whose size is known.
    pub fn speed(&self, now: u32) -> Option<f32> {
        self.known.iter().filter(|s| s.wheel_mm > 0).find_map(|s| Some(self.link(s.addr)?.wheel.now(now)? * s.wheel_mm as f32 / 1000.0))
    }
    /// The size of the wheel comes from the GPS, so nobody has to look it up: metres by its speed against turns.
    /// Once a second. Returns true when a size has been found.
    pub fn measure(&mut self, metres: f32, good: bool, now: u32) -> bool {
        let mut done = false;
        for l in &mut self.links {
            let Some(s) = self.known.iter_mut().find(|s| s.addr == l.addr && s.gives & SPEED != 0) else { continue };
            if !good || l.wheel.now(now).is_none_or(|v| v < 1.0) {
                l.measure = None;
                continue;
            }
            let Some((from, m)) = &mut l.measure else {
                // The metres count from here on, like the turns.
                l.measure = Some((l.wheel.total, 0.0));
                continue;
            };
            *m += metres;
            // A long way, so that one turn more or less does not matter; longer once there is a size to improve.
            if *m > if s.wheel_mm == 0 { 500.0 } else { 3000.0 } {
                let mm = *m * 1000.0 / l.wheel.total.wrapping_sub(*from).max(1) as f32;
                l.measure = None;
                if (900.0..2500.0).contains(&mm) {
                    let mm = if s.wheel_mm == 0 { mm } else { s.wheel_mm as f32 + (mm - s.wheel_mm as f32) * 0.3 };
                    s.wheel_mm = libm::roundf(mm) as u16;
                    done = true;
                }
            }
        }
        done
    }
}

/// The figures for what sensors measure.
pub fn figures_of(gives: u8) -> Vec<Figure> {
    [(HEART, Figure::Heart), (CADENCE, Figure::Cadence), (POWER, Figure::Power), (GEARS, Figure::Gear)].into_iter().filter(|x| gives & x.0 != 0).map(|x| x.1).collect()
}

/// What to call a sensor on the screen: an ANT+ one is called by what it measures and its number.
pub(crate) fn name_of(name: &str) -> String {
    match name.rsplit_once(' ') {
        Some((what, n)) if n.bytes().all(|b| b.is_ascii_digit()) => alloc::format!("{} {n}", tr(what)),
        _ => name.into(),
    }
}
pub fn kind_name(gives: u8) -> &'static str {
    match gives {
        g if g & POWER != 0 => "Power",
        g if g & HEART != 0 => "Heart rate",
        g if g & SPEED != 0 && g & CADENCE != 0 => "Speed/cadence",
        g if g & SPEED != 0 => "Speed",
        g if g & CADENCE != 0 => "Cadence",
        g if g & RADAR != 0 => "Radar",
        g if g & GEARS != 0 => "Gears",
        _ => "Speed/cadence",
    }
}

pub(crate) fn encode(v: &[Sensor], o: &mut Vec<u8>) {
    o.push(v.len() as u8);
    for s in v {
        o.extend_from_slice(&s.addr);
        o.extend_from_slice(&[s.kind, s.gives]);
        o.extend_from_slice(&s.wheel_mm.to_le_bytes());
        put_string(o, &s.name);
    }
}
pub(crate) fn decode(r: &mut Reader) -> Option<Vec<Sensor>> {
    let mut v = Vec::new();
    for _ in 0..r.u8()? {
        let addr = r.take(6)?.try_into().ok()?;
        let (kind, gives, wheel) = (r.u8()?, r.u8()?, r.u16()?);
        let name = tidy(r.string()?.as_bytes());
        if v.len() < MAX_SENSORS {
            v.push(Sensor { addr, kind, gives, wheel_mm: if (900..2500).contains(&wheel) { wheel } else { 0 }, name });
        }
    }
    Some(v)
}

impl<'a> App<'a> {
    /// What the Bluetooth radio should do now. It rests during downloads and updates, which need the antenna and
    /// the memory; and the demo has a made-up heart.
    pub fn wanted_sensors(&self) -> Wanted {
        if self.sensors_wait() || self.in_demo() { Wanted::default() } else { self.sensors.wanted() }
    }
    /// What the co-processor's ANT+ radio should do now. It has its own antenna and memory.
    pub fn wanted_ant(&self) -> Wanted {
        if self.in_demo() { Wanted::default() } else { self.sensors.wanted_ant() }
    }
    /// A Bluetooth sensor measures for a ride that is being recorded.
    pub(crate) fn sensor_in_use(&self) -> bool {
        self.ride.stage == crate::ride::Stage::Going && !self.in_demo() && self.sensors.bluetooth_connected()
    }
    /// A download or an update needs the antenna and the memory.
    pub(crate) fn sensors_busy(&self) -> bool {
        self.progress.is_some() || self.update.is_some()
    }
    pub(crate) fn sensors_wait(&self) -> bool {
        self.sensors_busy() || self.wifi != Wifi::Off
    }
    /// Adds one without a search; for the simulator.
    pub fn trust(&mut self, s: Sensor) {
        self.sensors.unplaced |= s.gives & !CYCLE;
        self.sensors.known.push(s);
    }
    pub fn on_sensor(&mut self, e: SensorEvent, now: u32) {
        let news = !matches!(e, SensorEvent::Data(..));
        let before = self.sensors.measures();
        if self.sensors.on(e, now) {
            // One for speed or cadence has told which it is.
            self.sensors.unplaced |= self.sensors.measures() & !before;
            self.save_settings();
        }
        if let Some(name) = self.sensors.weak_one() {
            self.tell(crate::icons::Icon::Sensors, "Sensor battery", self.fonts.small.fit(&say!("{}: low", name), crate::faces::STRIP_ROOM), crate::sound::Sound::Note, now);
        }
        self.dirty |= news && self.on_sensors_page();
    }
    /// The Bluetooth radio is off, or starts anew.
    pub fn unplug_sensors(&mut self) {
        self.sensors.unplug();
        self.unplug_phone();
        self.dirty = true;
    }
    fn on_sensors_page(&self) -> bool {
        matches!(self.pages.last().map(|o| &o.page), Some(Page::Sensors | Page::Sensor(_)))
    }
    pub(crate) fn search_sensors(&mut self, now: u32) {
        if self.progress.is_none() && self.wifi != Wifi::Off {
            self.wifi_off();
        }
        self.sensors.start_search(now);
    }
    /// Heart rate, cadence and power appear on the pages by themselves when a sensor for them comes. Only then: a
    /// rider who takes them away again does not want them back.
    fn place_sensors(&mut self, now: u32) {
        // Not under the hands of someone who is changing the page.
        if self.sensors.unplaced == 0 || self.pages.iter().any(|o| matches!(o.page, Page::Arrange(_))) {
            return;
        }
        let new = figures_of(core::mem::take(&mut self.sensors.unplaced));
        // In every profile, not only in the first that has room for them.
        let mut any = false;
        for p in &mut self.setup.profiles {
            any |= p.show(&new);
        }
        if any {
            self.say(if new.len() > 1 { "Your pages show them now" } else { "Your pages show it now" }, now);
            self.save_settings();
        }
        self.dirty = true;
    }
    /// Several times a second.
    pub(crate) fn step_sensors(&mut self, now: u32) {
        self.dirty |= self.sensors.tick(now);
        self.sensors.note_joined(self.ride.stage != crate::ride::Stage::Waiting);
        self.place_sensors(now);
        self.step_behind(now);
        let gear = self.sensors.gear().filter(|_| !self.in_demo());
        if gear != self.gear {
            self.gear = gear;
            self.dirty = true;
        }
        let body = if self.in_demo() {
            // Somebody fit, on a hill.
            let t = (now / 1000) as f32;
            let push = libm::sinf(t / 19.0);
            Body { heart: Some((141.0 + push * 9.0) as u8), cadence: Some((82.0 + libm::sinf(t / 7.0) * 5.0) as u8), watts: Some((228.0 + push * 40.0 + libm::sinf(t * 1.7) * 12.0) as u16) }
        } else {
            self.sensors.body(now)
        };
        if body != self.ride.body {
            self.ride.body = body;
            self.dirty = true;
        }
    }
    /// Once for every fix: the wheel knows the speed better than the satellites, as soon as its size is known.
    pub(crate) fn wheel_speed(&mut self, f: &mut Fix, now: u32) {
        let good = f.pos.is_some() && f.speed_mps > 3.0 && f.hdop < 2.5;
        if self.sensors.measure(f.speed_mps, good, now) {
            self.save_settings();
        }
        if let Some(v) = self.sensors.speed(now) {
            f.speed_mps = v;
        }
    }

    pub(crate) fn sensor_rows(&self, p: &Page) -> Vec<Row> {
        let mut v = Vec::new();
        if self.in_demo() {
            v.push(text("Demo heart rate is simulated."));
            return v;
        }
        let now = self.sensors.now;
        // They wait, which is not the same as being away.
        let waits = self.sensors_wait();
        let reading = |a: Address| {
            // The other radio looks for new ones and listens to the known ones by turns.
            let rests = if self.sensors.is_ant(a) { self.sensors.searching() && !self.sensors.connected(a) } else { waits };
            if rests { "Waiting".into() } else { self.sensors.reading(a, now) }
        };
        match p {
            Page::Sensor(a) => {
                let Some(s) = self.sensors.known.iter().find(|s| s.addr == *a) else { return alloc::vec![text("Sensor unavailable.")] };
                v.push(info(kind_name(s.gives), reading(*a)));
                if let Some(b) = self.sensors.battery(*a) {
                    v.push(info("Battery", crate::units::percent(b)));
                } else if self.sensors.weak(*a) {
                    v.push(info("Battery", "Low".into()));
                }
                v.push(info("Radio", if s.is_ant() { "ANT+" } else { "Bluetooth" }.into()));
                if s.gives & SPEED != 0 {
                    v.push(info("Wheel size", if s.wheel_mm > 0 { say!("{} mm", s.wheel_mm) } else { "Calibrating".into() }));
                    self.paragraph(&mut v, "GPS calibrates the wheel over the first 500 m.");
                }
                v.push(button("Forget sensor", true, Act::ForgetSensor(*a)));
            }
            _ => {
                if waits && self.sensors.need_bluetooth() {
                    if self.sensors_busy() {
                        v.push(text("Bluetooth paused for download."));
                    } else {
                        v.push(text("Wi-Fi pauses Bluetooth."));
                        v.push(button("Turn off Wi-Fi", true, Act::SensorsNow));
                    }
                }
                for s in &self.sensors.known {
                    v.push(go("", reading(s.addr), Page::Sensor(s.addr)).named(&name_of(&s.name)));
                }
                let near = self.sensors.found.iter().filter(|f| !self.sensors.known.iter().any(|s| s.addr == f.addr));
                let mut near: Vec<&Found> = near.collect();
                // Many sensors speak both. ANT+ costs nothing here, so it comes first.
                near.sort_by_key(|f| f.kind != ant::KIND);
                if !near.is_empty() {
                    v.push(head("Tap to pair"));
                    v.extend(near.iter().map(|f| {
                        let what = kind_name(f.gives);
                        let name = if f.name.is_empty() { tr(what).into() } else { name_of(&f.name) };
                        row("", if f.kind == ant::KIND { "ANT+" } else { what }, Kind::Button(true), Act::AddSensor(f.addr)).named(&name)
                    }));
                }
                if self.sensors.searching() {
                    v.push(text("Looking for sensors…"));
                } else if self.sensors.known.len() < MAX_SENSORS {
                    v.push(main("Pair sensor", true, Act::SearchSensors));
                }
                if self.sensors.failed {
                    v.push(text("Bluetooth unavailable."));
                }
                let hint = if self.sensors.known.is_empty() {
                    "Wear your strap or turn the crank to wake sensors. Choose ANT+ if listed twice. It works with Wi-Fi. Radar and gears require ANT+."
                } else {
                    "Paired sensors reconnect automatically. If a Bluetooth sensor is missing, disconnect it from your phone or watch."
                };
                self.paragraph(&mut v, hint);
            }
        }
        v
    }
}

/// Sensors that are not there, for the simulator and the emulator: real messages of a made-up rider.
#[derive(Default)]
pub struct Pretend {
    t: u32,
    up: Vec<Address>,
    wheel: f32,
    crank: f32,
}
impl Pretend {
    pub const ALL: [(Address, u8, &'static str); 4] = [([1, 0, 0, 0, 0, 1], HEART, "Strap 4821"), ([1, 0, 0, 0, 0, 2], CYCLE, "Cadence 1203"), ([1, 0, 0, 0, 0, 3], POWER, "Pedals 77"), ([1, 0, 0, 0, 0, 4], CYCLE, "Wheel 09")];
    /// One second of it, for a rider who goes at `mps`.
    pub fn step(&mut self, w: &Wanted, mps: f32) -> Vec<SensorEvent> {
        let mut o = Vec::new();
        self.t += 1;
        let (up, t) = (core::mem::take(&mut self.up), self.t);
        o.extend(up.iter().filter(|a| !w.connect.iter().any(|c| c.0 == **a)).map(|a| SensorEvent::Down(*a)));
        self.wheel += mps / 2.105;
        self.crank += if mps > 1.0 { 1.4 } else { 0.0 };
        for (addr, gives, name) in Self::ALL {
            if !w.connect.iter().any(|c| c.0 == addr) {
                if w.search && t % 2 == 0 {
                    o.push(SensorEvent::Found { addr, kind: 1, gives, name: name.into(), rssi: -50 - addr[5] as i8 * 8 });
                }
                continue;
            }
            self.up.push(addr);
            if !up.contains(&addr) {
                o.push(SensorEvent::Up(addr));
                o.push(SensorEvent::Data(addr, BATTERY_DATA, [90 - addr[5] * 7].into()));
                continue;
            }
            // A counter says when its last whole turn was; the time between two whole turns is what counts.
            let turned = |all: f32, per_s: f32, unit: f32| {
                let whole = all as u32;
                let ago = if per_s > 0.0 { (all - whole as f32) / per_s } else { 0.0 };
                (whole, ((t as f32 - ago) * unit) as u32 as u16)
            };
            let (what, d) = match addr[5] {
                1 => (HEART_DATA, alloc::vec![0, 118 + (t / 7 % 25) as u8]),
                2 => {
                    let (n, at) = turned(self.crank, 1.4, 1024.0);
                    let mut d = alloc::vec![2];
                    d.extend_from_slice(&(n as u16).to_le_bytes());
                    d.extend_from_slice(&at.to_le_bytes());
                    (CYCLE_DATA, d)
                }
                3 => (POWER_DATA, [&[0, 0][..], &(170 + (t % 9 * 12) as u16).to_le_bytes()].concat()),
                _ => {
                    let (n, at) = turned(self.wheel, mps / 2.105, 1024.0);
                    let mut d = alloc::vec![1];
                    d.extend_from_slice(&n.to_le_bytes());
                    d.extend_from_slice(&at.to_le_bytes());
                    (CYCLE_DATA, d)
                }
            };
            o.push(SensorEvent::Data(addr, what, d));
        }
        o
    }
}

#[cfg(test)]
mod tests;
