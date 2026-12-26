//! ANT+ sensors. Their radio belongs to the co-processor, so they work beside Wi-Fi, downloads and Bluetooth.
//!
//! What is said on the serial line is what the unit's own firmware says, byte for byte: search, connect, disconnect.
//! The co-processor keeps one connection for each kind of sensor and passes on their messages as they are; what is in
//! them is public, in the ANT+ device profiles.
use crate::nrf::{Command, Message};
use crate::sensors::{Address, SensorEvent, Wanted, CADENCE, GEARS, HEART, POWER, RADAR, SPEED};
use crate::units::passed;
use alloc::{string::String, vec::Vec};

/// In place of the kind of a Bluetooth address.
pub const KIND: u8 = 0xA0;

pub const HEART_RATE: u8 = 120;
pub const SPEED_CADENCE: u8 = 121;
pub const CRANK: u8 = 122;
pub const WHEEL: u8 = 123;
pub const POWER_METER: u8 = 11;
pub const TRAINER: u8 = 17;
pub const SHIFTING: u8 = 34;
pub const RADAR_KIND: u8 = 40;
/// Shimano's electronic shifting, which has a language of its own.
pub const DI2: u8 = 128;

/// A sensor's own number. Sent on the air by everything that is near, and as good as a name: it is never logged.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Device {
    pub kind: u8,
    pub number: u16,
    pub trans: u8,
}

impl Device {
    pub fn address(self) -> Address {
        let n = self.number.to_le_bytes();
        [self.kind, n[0], n[1], self.trans, 0, 0]
    }
    pub fn from(a: Address) -> Device {
        Device { kind: a[0], number: u16::from_le_bytes([a[1], a[2]]), trans: a[3] }
    }
    /// They have no names, but most have their number printed on them.
    pub fn name(self) -> String {
        let what = match self.kind {
            HEART_RATE => "Heart rate",
            SPEED_CADENCE => "Speed/cad.",
            CRANK => "Cadence",
            WHEEL => "Speed",
            POWER_METER => "Power",
            SHIFTING => "Shifting",
            RADAR_KIND => "Radar",
            DI2 => "Di2",
            _ => "Trainer",
        };
        alloc::format!("{what} {}", self.number)
    }
}

/// What this kind of sensor measures; nothing for a kind that is not understood here.
pub fn gives(kind: u8) -> u8 {
    match kind {
        HEART_RATE => HEART,
        SPEED_CADENCE => SPEED | CADENCE,
        CRANK => CADENCE,
        WHEEL => SPEED,
        POWER_METER => POWER,
        TRAINER => POWER | CADENCE,
        SHIFTING | DI2 => GEARS,
        RADAR_KIND => RADAR,
        _ => 0,
    }
}

/// How long the co-processor looks for a sensor before it gives up, and for new ones, in seconds: as the unit's own
/// firmware has it.
const TRY_S: u16 = 25;
const SCAN_S: u16 = 29;
/// It tells when it has given up. If it does not, that is assumed after so much longer.
const GRACE_MS: u32 = 5_000;
/// A sensor speaks four times a second.
const LOST_MS: u32 = 8_000;
/// Between two commands.
const APART_MS: u32 = 200;
/// Before the next attempt. Looking costs the battery more than listening.
const WAITS_MS: [u32; 4] = [2_000, 5_000, 15_000, 30_000];
/// One that was here and falls silent often comes back by itself: the co-processor goes on looking for it. To ask for
/// it again would only disturb that.
const RETURN_MS: u32 = 15_000;
/// Nothing is said about sensors for so long after the unit has come on. The co-processor drops all connections in the
/// first seconds; one that is asked for, or closed, meanwhile can leave its ANT+ radio dumb until it has lost its power.
/// The c606-oss project found that out on real units.
const HOLD_MS: u32 = 9_000;
/// After a search has been stopped, if its end is not reported.
const END_MS: u32 = 2_000;

#[derive(Clone, Copy, Debug, PartialEq)]
enum State {
    /// Since when, and for how long.
    Rest(u32, u32),
    Asked(u32),
    /// When it was last heard.
    Up(u32),
}

#[derive(Clone, Copy, Debug)]
struct Slot {
    dev: Device,
    state: State,
    tries: usize,
}

/// The search for new ones. All connections are closed for it, as the unit's own firmware does it.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
enum Look {
    #[default]
    Not,
    Running(u32),
    Ending(u32),
}

/// The conversation about sensors: tell it what is wanted and what the co-processor says, and ask it often what to send.
#[derive(Default)]
pub struct Radio {
    want: Wanted,
    slots: Vec<Slot>,
    look: Look,
    /// How often a search was wanted, and which of them has been done: once each, because it costs the connections, while
    /// the screens go on looking with the other radio.
    searches: (u32, u32),
    /// How many sensors were known when the search began.
    before: usize,
    sent: Option<u32>,
    /// Since when the unit is on.
    on_at: Option<u32>,
}

impl Radio {
    pub fn want(&mut self, w: Wanted) {
        self.searches.0 += (w.search && !self.want.search) as u32;
        self.want = w;
    }

    /// The unit has come on, or goes off.
    pub fn power(&mut self, on: bool, now: u32) {
        self.on_at = on.then_some(now);
        if !on {
            self.slots.clear();
            self.look = Look::Not;
        }
    }

    fn wanted(&self) -> impl Iterator<Item = Device> + '_ {
        self.want.connect.iter().filter(|c| c.1 == KIND).map(|c| Device::from(c.0))
    }

    pub fn on(&mut self, m: &Message, now: u32) -> Vec<SensorEvent> {
        let mut o = Vec::new();
        match *m {
            Message::AntFound(d, rssi) if self.want.search && gives(d.kind) != 0 => {
                o.push(SensorEvent::Found { addr: d.address(), kind: KIND, gives: gives(d.kind), name: d.name(), rssi });
            }
            Message::AntScanEnd => self.look = Look::Not,
            Message::AntPage(kind, d) => {
                // Without a slot it is one from before a restart. It is about to be dropped anyway.
                let Some(s) = self.slots.iter_mut().find(|s| s.dev.kind == kind) else { return o };
                if !matches!(s.state, State::Up(_)) {
                    o.push(SensorEvent::Up(s.dev.address()));
                }
                (s.state, s.tries) = (State::Up(now), 0);
                o.push(SensorEvent::Data(s.dev.address(), kind as u16, d.into()));
            }
            // "Connected" is only believed with a message, and "not connected" is said every five seconds of everything
            // that is being looked for: neither changes anything.
            Message::AntGaveUp(kind) => {
                if let Some(s) = self.slots.iter_mut().find(|s| s.dev.kind == kind && matches!(s.state, State::Asked(_))) {
                    s.state = State::Rest(now, s.wait());
                }
            }
            _ => {}
        }
        o
    }

    /// What to send now, and what has happened meanwhile.
    pub fn poll(&mut self, now: u32) -> (Option<Command>, Option<SensorEvent>) {
        for s in &mut self.slots {
            match s.state {
                State::Up(t) if passed(now, t) > LOST_MS => {
                    s.state = State::Rest(now, RETURN_MS);
                    return (None, Some(SensorEvent::Down(s.dev.address())));
                }
                State::Asked(t) if passed(now, t) > TRY_S as u32 * 1000 + GRACE_MS => s.state = State::Rest(now, s.wait()),
                _ => {}
            }
        }
        let ready = self.on_at.is_some_and(|t| passed(now, t) >= HOLD_MS);
        if !ready || self.sent.is_some_and(|t| passed(now, t) < APART_MS) {
            return (None, None);
        }
        let (c, e) = self.next(now);
        if c.is_some() {
            self.sent = Some(now);
        }
        (c, e)
    }

    fn next(&mut self, now: u32) -> (Option<Command>, Option<SensorEvent>) {
        let seek = self.want.search && self.look == Look::Not && self.searches.0 != self.searches.1;
        // Connections that are not wanted any more, and all of them before a search. It is told the kind only, so this
        // comes before another one of that kind.
        if let Some(i) = self.slots.iter().position(|s| seek || !self.wanted().any(|d| d == s.dev)) {
            let s = self.slots.remove(i);
            let down = matches!(s.state, State::Up(_)).then(|| SensorEvent::Down(s.dev.address()));
            // One that was here a moment ago may still be looked for.
            let open = !matches!(s.state, State::Rest(..)) || s.tries == 0;
            return (open.then_some(Command::AntClose(s.dev.kind)), down);
        }
        let c = match self.look {
            Look::Not if seek => {
                (self.look, self.searches.1, self.before) = (Look::Running(now), self.searches.0, self.wanted().count());
                Some(Command::AntScan(SCAN_S))
            }
            // Enough, or found and added: the search makes way.
            Look::Running(_) if !self.want.search || self.wanted().count() > self.before => {
                self.look = Look::Ending(now);
                Some(Command::AntScan(0))
            }
            Look::Running(t) | Look::Ending(t) => {
                let most = if self.look == Look::Ending(t) { END_MS } else { SCAN_S as u32 * 1000 + GRACE_MS };
                if passed(now, t) > most {
                    self.look = Look::Not;
                }
                None
            }
            Look::Not => {
                let new = self.wanted().find(|d| !self.slots.iter().any(|s| s.dev.kind == d.kind));
                self.slots.extend(new.map(|dev| Slot { dev, state: State::Rest(now, 0), tries: 1 }));
                let s = self.slots.iter_mut().find(|s| matches!(s.state, State::Rest(t, ms) if passed(now, t) >= ms));
                s.map(|s| {
                    (s.state, s.tries) = (State::Asked(now), s.tries + 1);
                    Command::AntOpen(s.dev, TRY_S)
                })
            }
        };
        (c, None)
    }
}

impl Slot {
    /// Longer after every attempt that found nothing.
    fn wait(&self) -> u32 {
        WAITS_MS[self.tries.saturating_sub(2).min(WAITS_MS.len() - 1)]
    }
}

/// The co-processor and sensors that are not there, for the tests and the emulator: it answers commands as the real one
/// is known to.
#[derive(Default)]
pub struct Pretend {
    pub near: Vec<Device>,
    /// Which are looked for, whether they are here, and since how many quarters of a second.
    open: Vec<(Device, bool, u32)>,
    scan: u32,
    n: u32,
}
impl Pretend {
    pub fn all() -> Pretend {
        let near = [(HEART_RATE, 4821), (SPEED_CADENCE, 77), (POWER_METER, 1203), (RADAR_KIND, 6018), (SHIFTING, 512)].map(|(kind, number)| Device { kind, number, trans: 1 });
        Pretend { near: near.into(), ..Pretend::default() }
    }
    pub fn take(&mut self, c: Command) {
        match c {
            Command::AntScan(s) => self.scan = s as u32 * 4,
            // Another one of the same kind takes its place only when that is free, and none during a search.
            Command::AntOpen(d, _) if self.scan == 0 && !self.open.iter().any(|o| o.0.kind == d.kind) => self.open.push((d, false, 0)),
            Command::AntClose(k) => self.open.retain(|o| o.0.kind != k),
            _ => {}
        }
    }
    /// A quarter of a second.
    pub fn step(&mut self) -> Vec<Message> {
        self.n += 1;
        let (n, mut o) = (self.n, Vec::new());
        if self.scan > 0 {
            self.scan -= 1;
            o.extend(self.near.iter().map(|d| Message::AntFound(*d, -60)));
            o.extend((self.scan == 0).then_some(Message::AntScanEnd));
            return o;
        }
        let near = &self.near;
        self.open.retain_mut(|(d, up, t)| {
            *t = if core::mem::replace(up, near.contains(d)) != *up { 0 } else { *t + 1 };
            if !*up {
                // It gives up after 25 seconds.
                let over = *t > 100;
                o.extend(over.then_some(Message::AntGaveUp(d.kind)));
                return !over;
            }
            // One turn or beat every half second.
            let (turns, at) = ((n / 2) as u16, (n / 2 * 512) as u16);
            let (t, a) = (turns.to_le_bytes(), at.to_le_bytes());
            o.push(Message::AntPage(d.kind, match d.kind {
                HEART_RATE => [0, 0xff, 0xff, 0xff, a[0], a[1], t[0], 120 + (n / 40 % 20) as u8],
                POWER_METER => [0x10, n as u8, 0xff, 88, 0, 0, 210, 0],
                TRAINER => [25, n as u8, 85, 0, 0, 200, 0x20, 0],
                SHIFTING => [1, n as u8, 0xff, 1 << 5 | (4 + n / 60 % 5) as u8, 2 << 5 | 12, 0, 0, 0],
                // Every half minute two cars, the second one in a hurry.
                RADAR_KIND => {
                    let far = |from: u32| (n % 120).checked_sub(from).map(|t| 44u32.saturating_sub(t)).filter(|f| *f > 0);
                    let (a, b) = (far(30), far(46));
                    let f = (a.unwrap_or(0) | b.unwrap_or(0) << 6).to_le_bytes();
                    [0x30, a.is_some() as u8 | (b.is_some() as u8) << 3, 0, f[0], f[1], f[2], 0x53, 0]
                }
                SPEED_CADENCE => [a[0], a[1], t[0], t[1], a[0], a[1], t[0], t[1]],
                _ => [0, 0xff, 0xff, 0xff, a[0], a[1], t[0], t[1]],
            }));
            true
        });
        o
    }
}

/// Both ends of the conversation together, for the simulator: sensors that are not there, over a co-processor that is not
/// there either.
pub struct Air {
    radio: Radio,
    pub others: Pretend,
    at: Option<u32>,
}
impl Default for Air {
    fn default() -> Self {
        Air { radio: Radio::default(), others: Pretend::all(), at: None }
    }
}
impl Air {
    /// Everything that has happened up to now.
    pub fn step(&mut self, w: Wanted, now: u32) -> Vec<SensorEvent> {
        let mut o = Vec::new();
        self.radio.want(w);
        let Some(at) = &mut self.at else {
            self.radio.power(true, now);
            self.at = Some(now);
            return o;
        };
        *at = if passed(now, *at) > 10_000 { now } else { *at };
        while passed(now, *at) >= 50 {
            *at = at.wrapping_add(50);
            let (c, e) = self.radio.poll(*at);
            o.extend(e);
            c.into_iter().for_each(|c| self.others.take(c));
            if *at / 50 % 5 == 0 {
                for m in self.others.step() {
                    o.extend(self.radio.on(&m, *at));
                }
            }
        }
        o
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    const STRAP: Device = Device { kind: HEART_RATE, number: 0x1234, trans: 1 };
    const OTHER: Device = Device { kind: HEART_RATE, number: 9, trans: 5 };
    const CLOSE: Command = Command::AntClose(HEART_RATE);
    const OPEN: Command = Command::AntOpen(STRAP, 25);
    fn want(search: bool, d: &[Device]) -> Wanted {
        Wanted { search, connect: d.iter().map(|d| (d.address(), KIND)).collect() }
    }
    fn start(near: &[Device]) -> (Radio, Pretend, u32) {
        let mut r = Radio::default();
        r.power(true, 1_000);
        (r, Pretend { near: near.into(), ..Pretend::default() }, 1_000)
    }
    /// Lets time pass, and returns what was sent and what was reported.
    fn run(r: &mut Radio, p: &mut Pretend, t: &mut u32, ms: u32) -> (Vec<Command>, Vec<SensorEvent>) {
        let (mut cs, mut es) = (vec![], vec![]);
        let end = *t + ms;
        while *t < end {
            *t += 10;
            let (c, e) = r.poll(*t);
            es.extend(e);
            if let Some(c) = c {
                cs.push(c);
                p.take(c);
            }
            if t.is_multiple_of(250) {
                for m in p.step() {
                    es.extend(r.on(&m, *t));
                }
            }
        }
        (cs, es)
    }
    /// How many came, went, and spoke.
    fn count(e: &[SensorEvent]) -> (usize, usize, usize) {
        let n = |f: fn(&SensorEvent) -> bool| e.iter().filter(|e| f(e)).count();
        (n(|e| matches!(e, SensorEvent::Up(_))), n(|e| matches!(e, SensorEvent::Down(_))), n(|e| matches!(e, SensorEvent::Data(..))))
    }

    #[test]
    fn addresses_and_names() {
        for d in [STRAP, OTHER, Device { kind: TRAINER, number: 65535, trans: 255 }] {
            assert_eq!(Device::from(d.address()), d);
        }
        assert_eq!(STRAP.name(), "Heart rate 4660");
        assert!(gives(35) == 0 && gives(0) == 0 && gives(RADAR_KIND) == RADAR);
    }

    #[test]
    fn nothing_is_said_in_the_first_seconds() {
        // Whatever is wanted, and also when it is dropped again: that is what leaves the real one dumb.
        let (mut r, mut p, mut t) = start(&[STRAP]);
        r.want(want(false, &[STRAP]));
        assert!(run(&mut r, &mut p, &mut t, 4_000).0.is_empty());
        r.want(want(true, &[]));
        assert!(run(&mut r, &mut p, &mut t, 2_000).0.is_empty());
        r.want(want(false, &[STRAP]));
        assert!(run(&mut r, &mut p, &mut t, 2_500).0.is_empty());
        assert_eq!(run(&mut r, &mut p, &mut t, 2_000).0, [OPEN]);
        // A connection from before a restart: its messages are ignored, and nobody closes it.
        let mut r = Radio::default();
        p.take(OPEN);
        assert_eq!(run(&mut r, &mut p, &mut t, 20_000), (vec![], vec![]), "not on yet");
        r.power(true, t);
        assert_eq!(run(&mut r, &mut p, &mut t, 20_000), (vec![], vec![]), "not wanted");
        r.want(want(false, &[STRAP]));
        let (c, e) = run(&mut r, &mut p, &mut t, 20_000);
        assert_eq!((c, count(&e).0, count(&e).1), (vec![OPEN], 1, 0));
    }

    #[test]
    fn it_searches_connects_and_comes_back() {
        let (mut r, mut p, mut t) = start(&[STRAP]);
        assert_eq!(run(&mut r, &mut p, &mut t, 60_000), (vec![], vec![]), "nothing is said without need");
        r.want(want(true, &[]));
        let (c, e) = run(&mut r, &mut p, &mut t, 5_000);
        assert_eq!(c, [Command::AntScan(29)]);
        assert!(matches!(&e[0], SensorEvent::Found { addr, kind: KIND, gives: HEART, .. } if *addr == STRAP.address()));
        // Added: the search makes way, and is not begun again while the other radio still looks.
        r.want(want(true, &[STRAP]));
        let (c, e) = run(&mut r, &mut p, &mut t, 20_000);
        assert_eq!(c, [Command::AntScan(0), OPEN]);
        assert!(count(&e).0 == 1 && count(&e).2 > 10);
        r.want(want(false, &[STRAP]));
        assert_eq!(run(&mut r, &mut p, &mut t, 60_000).0, []);
        // A new search closes the connection first, and it comes back by itself afterwards.
        r.want(want(true, &[STRAP]));
        let (c, e) = run(&mut r, &mut p, &mut t, 60_000);
        assert_eq!(c, [CLOSE, Command::AntScan(29), OPEN]);
        assert_eq!((count(&e).0, count(&e).1), (1, 1));
        r.want(want(false, &[STRAP]));
        // Taken off for ten minutes: tried now and then, and found again.
        p.near.clear();
        let (c, e) = run(&mut r, &mut p, &mut t, 600_000);
        assert_eq!((count(&e).1, c.iter().all(|c| *c == OPEN)), (1, true));
        assert!((8..16).contains(&c.len()), "{}", c.len());
        p.near.push(STRAP);
        assert_eq!(count(&run(&mut r, &mut p, &mut t, 60_000).1).0, 1);
        // A few seconds behind a truck: it comes back without a word.
        p.near.clear();
        run(&mut r, &mut p, &mut t, 12_000);
        p.near.push(STRAP);
        let (c, e) = run(&mut r, &mut p, &mut t, 12_000);
        assert_eq!((c, count(&e).0), (vec![], 1));
        // Another strap instead: the old one has to go first.
        p.near.push(OTHER);
        r.want(want(false, &[OTHER]));
        let (c, e) = run(&mut r, &mut p, &mut t, 5_000);
        assert_eq!(c, [CLOSE, Command::AntOpen(OTHER, 25)]);
        assert!(count(&e).0 == 1 && count(&e).1 == 1);
        r.want(want(false, &[]));
        assert_eq!(run(&mut r, &mut p, &mut t, 60_000).0, [CLOSE]);
        // Switched off and on.
        r.want(want(false, &[STRAP]));
        run(&mut r, &mut p, &mut t, 5_000);
        r.power(false, t);
        assert_eq!(run(&mut r, &mut p, &mut t, 60_000).0, []);
    }

    #[test]
    fn it_never_says_much_whatever_comes() {
        // A co-processor that answers anything at all, at any time.
        let (mut r, mut t, mut x) = (Radio::default(), 0u32, 12345u32);
        r.power(true, 0);
        let mut sent = 0;
        for _ in 0..200_000 {
            x = x.wrapping_mul(1_103_515_245).wrapping_add(12345);
            let v = x >> 16;
            t += v % 40;
            let d = [STRAP, OTHER, Device { kind: POWER_METER, number: 3, trans: 1 }][(v / 7 % 3) as usize];
            match v % 97 {
                0 => r.want(want(v & 256 != 0, &[d])),
                1 => drop(r.on(&Message::AntGaveUp(d.kind), t)),
                2 => drop(r.on(&Message::AntFound(d, -50), t)),
                3 => drop(r.on(&Message::AntScanEnd, t)),
                4 => drop(r.on(&Message::AntPage(d.kind, [v as u8; 8]), t)),
                _ => sent += r.poll(t).0.is_some() as u32,
            }
            assert!(r.slots.len() <= 2);
        }
        assert!(sent < t / APART_MS);
    }
}
