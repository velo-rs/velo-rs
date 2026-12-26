//! The serial link to the nRF co-processor, which owns the power, the buttons, the GPS supply, the
//! battery gauge and the light sensor.
//!
//! Frame: `A5, length of the next four bytes and the payload, 6F, direction, kind, id, payload,
//! CRC-16/XMODEM low byte first`. The formats are the facts recorded in the cycling3000 notes
//! (docs/NRF-PROTOCOL.md there), which were confirmed on a CC700 Pro. This is a separate implementation.
//!
//! Only a few commands can be built here: ask its mode, switch on, GPS on and its reset, a beep, switch off, and the
//! three for ANT+ sensors, which are in `ant`. There is deliberately nothing that touches the co-processor's own
//! firmware.
use crate::ant::Device;
use crate::units::passed;

const MAX_LEN: usize = 132;

/// The left and the right button pressed within this time are one press of the power button. The co-processor reports a
/// press when the button is let go, and two thumbs never let go at the same moment. Android gives two buttons as long.
const TOGETHER_MS: u32 = 150;

pub fn crc16(data: &[u8]) -> u16 {
    data.iter().fold(0u16, |mut c, &b| {
        c ^= (b as u16) << 8;
        for _ in 0..8 {
            c = if c & 0x8000 != 0 { c << 1 ^ 0x1021 } else { c << 1 };
        }
        c
    })
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Command {
    AskMode,
    PowerOn,
    GpsOn,
    PowerOff,
    /// The receiver's own reset line, for one that has fallen silent.
    GpsReset,
    Beep(u8),
    /// Looks for ANT+ sensors for so many seconds; 0 ends it.
    AntScan(u16),
    /// Looks for this one for so many seconds, and passes on what it says from then on.
    AntOpen(Device, u16),
    /// Ends that for a kind of sensor.
    AntClose(u8),
}

impl Command {
    pub fn frame(self) -> [u8; 16] {
        let (id, p): (u8, [u8; 8]) = match self {
            Command::AskMode => (1, [0x24, 1, 0xff, 0xff, 0, 0xff, 0xff, 0xff]),
            Command::PowerOn => (16, [0xe2, 2, 0, 0, 0, 1, 0, 0]),
            Command::GpsOn => (16, [0xe2, 2, 7, 0, 0, 1, 0, 0]),
            Command::PowerOff => (16, [0xe2, 2, 0, 0, 0, 0, 0, 0]),
            Command::GpsReset => (16, [0xe2, 2, 7, 0, 0, 2, 0, 0]),
            Command::AntScan(s) => (16, [0xe1, 2, 0, s as u8, (s >> 8) as u8, 0xff, 0, 0]),
            Command::AntOpen(d, s) => (1, [0x17, d.kind, d.number as u8, (d.number >> 8) as u8, d.trans, 0, s as u8, (s >> 8) as u8]),
            Command::AntClose(kind) => (1, [0x17, kind, 0, 0, 0, 1, 0, 0]),
            // Tones above 0x1B do not exist.
            Command::Beep(t) => (16, [0xe2, 1, t.min(0x1b), 0, 0, 0, 0, 0]),
        };
        let mut f = [0u8; 16];
        f[..6].copy_from_slice(&[0xa5, 12, 0x6f, 0xf1, 2, id]);
        f[6..14].copy_from_slice(&p);
        let crc = crc16(&f[..14]);
        f[14..].copy_from_slice(&crc.to_le_bytes());
        f
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Button {
    Power,
    Left,
    Right,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Press {
    Click,
    /// Repeats about every 300 ms while the button is down.
    Held,
    Released,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Message {
    /// 1 is ready; 0 means the co-processor is in its own updater and must be left alone.
    Mode(u8),
    /// Switched on with the button.
    OnByHand,
    /// Woken only because a charger was plugged in.
    OnByCharger,
    Button(Button, Press),
    Battery { millivolts: u16, percent: u8 },
    Charging(bool),
    /// Backlight percentage for the measured light.
    Light(u8),
    Barometer { pascals: f32, celsius: f32 },
    /// The motion sensor: along its three axes, 1024 is the earth's pull. On this unit 20 times a second. It has no gyroscope that would tell of bends.
    Motion([i16; 3]),
    /// Another sensor message: proof that the sensors are powered.
    Sensor,
    /// The co-processor's own clock, as Unix time. Nobody sets it, so it may be wrong by any amount; but it goes on
    /// while the unit is off.
    Clock(u32),
    /// An ANT+ sensor that is near, and how strong its signal is.
    AntFound(Device, i8),
    AntScanEnd,
    /// A message of a connected sensor, by its kind.
    AntPage(u8, [u8; 8]),
    /// It has stopped looking for a sensor of this kind.
    AntGaveUp(u8),
}

/// Turns received bytes into messages.
pub struct Decoder {
    buf: [u8; MAX_LEN + 4],
    len: usize,
    pub frames: u32,
    pub rejected: u32,
    /// How many readings of each kind the sensors have sent.
    pub readings: [u32; 16],
}

impl Default for Decoder {
    fn default() -> Self {
        Self { buf: [0; MAX_LEN + 4], len: 0, frames: 0, rejected: 0, readings: [0; 16] }
    }
}

impl Decoder {
    pub fn push(&mut self, b: u8) -> Option<Message> {
        self.buf[self.len] = b;
        self.len += 1;
        loop {
            // Drop bytes until the buffer starts like a frame, so noise costs at most one frame.
            let ok = match self.len {
                0 => return None,
                1 => self.buf[0] == 0xa5,
                2 => (4..=MAX_LEN).contains(&(self.buf[1] as usize)),
                _ => self.buf[2] == 0x6f,
            };
            if ok {
                let total = self.buf[1] as usize + 4;
                if self.len < 3 || self.len < total {
                    return None;
                }
                let crc = u16::from_le_bytes([self.buf[total - 2], self.buf[total - 1]]);
                if crc16(&self.buf[..total - 2]) == crc {
                    self.frames += 1;
                    self.len = 0;
                    if (self.buf[5], self.buf[6]) == (16, 0xf1) && total > 9 {
                        self.readings[self.buf[7] as usize & 15] += 1;
                    }
                    return message(self.buf[4], self.buf[5], &self.buf[6..total - 2]);
                }
                self.rejected += 1;
            }
            // Look for the next possible start inside what is already here.
            let next = self.buf[1..self.len].iter().position(|&b| b == 0xa5).map_or(self.len, |i| i + 1);
            self.buf.copy_within(next..self.len, 0);
            self.len -= next;
        }
    }
}

fn message(kind: u8, id: u8, p: &[u8]) -> Option<Message> {
    let u16_at = |i: usize| Some(u16::from_le_bytes([*p.get(i)?, *p.get(i + 1)?]));
    let u32_at = |i: usize| Some(u16_at(i)? as u32 | (u16_at(i + 2)? as u32) << 16);
    match (id, *p.first()?, p.get(1).copied().unwrap_or(0)) {
        (1, 0x24, 1) => Some(Message::Mode(*p.get(5)?)),
        (1, 0x17, kind) => (*p.get(5)? == 5 && kind != 0).then_some(Message::AntGaveUp(kind)),
        // The kinds of ANT+ sensors. Here the first bytes are the sensor's.
        (kind @ (11 | 17 | 34 | 35 | 40 | 120..=123 | 128), ..) => Some(Message::AntPage(kind, p.get(..8)?.try_into().ok()?)),
        (16, 0xf3, 3) => match *p.get(7)? {
            0 => Some(Message::AntScanEnd),
            1..=15 => Some(Message::AntFound(Device { kind: p[2], number: u16_at(3)?, trans: p[5] }, p[6] as i8)),
            _ => None,
        },
        (0, 0x53, _) => clock(p.get(2..8)?.try_into().ok()?).map(Message::Clock),
        (0, 0x52, _) => Some(Message::Battery { millivolts: u16_at(4)?, percent: (*p.get(6)?).min(100) }),
        (16, 0x49, key) => {
            let button = [Button::Power, Button::Left, Button::Right].get(key as usize).copied()?;
            let press = match *p.get(6)? {
                1 => Press::Click,
                4 => Press::Held,
                5 => Press::Released,
                _ => return None,
            };
            Some(Message::Button(button, press))
        }
        (16, 0xe2, 2) => match *p.get(5)? {
            4 => Some(Message::OnByCharger),
            5 | 6 if kind != 0 => Some(Message::OnByHand),
            _ => None,
        },
        (16, 0xf0, 2) => Some(Message::Charging(*p.get(2)? == 0)),
        (16, 0xf1, 3) => Some(Message::Barometer {
            celsius: u16_at(2)? as i16 as f32 / 100.0,
            pascals: u32_at(4)? as f32 / 100.0,
        }),
        (16, 0xf1, 4) => Some(Message::Light(backlight(u32_at(2)?))),
        (16, 0xf1, 1) => Some(Message::Motion([u16_at(2)? as i16, u16_at(4)? as i16, u16_at(6)? as i16])),
        (16, 0xf1, _) => Some(Message::Sensor),
        _ => None,
    }
}

/// Second, minute, hour, day with the day of the week above it, month from 0, years since 1900.
fn clock(p: [u8; 6]) -> Option<u32> {
    let [s, m, h, d, month, y] = p.map(u32::from);
    let d = d & 31;
    if s > 59 || m > 59 || h > 23 || d == 0 || month > 11 || !(120..200).contains(&y) {
        return None;
    }
    Some(crate::sun::days(1900 + y as i32, month + 1, d) * 86_400 + h * 3600 + m * 60 + s)
}

/// The co-processor reports light in these fifteen steps.
fn backlight(level: u32) -> u8 {
    const STEPS: [(u32, u8); 15] = [
        (0, 1), (10, 1), (30, 5), (50, 5), (600, 10), (2000, 10), (3000, 20), (6000, 30), (9000, 40),
        (50_000, 50), (65_000, 60), (80_000, 70), (90_000, 80), (100_000, 90), (110_000, 100),
    ];
    STEPS.iter().rev().find(|s| level >= s.0).map_or(1, |s| s.1)
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Power {
    /// Waiting for the co-processor to say it is there.
    Asking,
    Starting,
    On,
    /// Plugged in while switched off, or switched off while plugged in. See `charge`.
    ChargingOnly,
    SwitchingOff,
    /// The co-processor is in its updater. Nothing more is sent to it.
    HandsOff,
}

/// The start-up and switch-off conversation. Give it every message and call `poll` often; it says what
/// to send and when.
pub struct Link {
    pub power: Power,
    heard: bool,
    sensors: bool,
    gps_sent: bool,
    since: u32,
    sent: Option<u32>,
    /// The press that switched the unit on must not switch it off again: since when, and for how long.
    ignore_power: Option<(u32, u32)>,
    /// A press of the left or the right button waits for the other one; since when.
    waiting: Option<(Button, u32)>,
    /// What the screens have not been told yet.
    presses: [Option<(Button, Press)>; 2],
    /// How far apart the last two were that counted as one, for the log.
    pub together: Option<u32>,
    /// While it only charges: whether it really does, and the highest charge so far.
    charges: bool,
    best: u8,
}

impl Default for Link {
    fn default() -> Self {
        Self {
            power: Power::Asking,
            heard: false,
            sensors: false,
            gps_sent: false,
            since: 0,
            sent: None,
            // The program starts while the button is still down.
            ignore_power: Some((0, 2500)),
            waiting: None,
            presses: [None; 2],
            together: None,
            charges: true,
            best: 0,
        }
    }
}

impl Link {
    fn enter(&mut self, p: Power, now: u32) {
        if self.power != p {
            self.power = p;
            self.since = now;
            self.sent = None;
        }
    }

    /// What the buttons have done is there for `press` afterwards.
    pub fn on_message(&mut self, m: Message, now: u32) {
        self.heard = true;
        // Plugged in, the co-processor starts the unit again as soon as it is off. Should it only say so, that will do.
        let off = self.power == Power::SwitchingOff && m != Message::OnByCharger;
        if off || self.power == Power::HandsOff {
            return;
        }
        match m {
            Message::Mode(1) if self.power == Power::Asking => self.enter(Power::Starting, now),
            Message::Mode(0) => self.enter(Power::HandsOff, now),
            Message::OnByHand => {
                self.sensors = true;
                self.ignore_power = Some((now, 2500));
                self.enter(Power::On, now);
            }
            Message::OnByCharger if self.power != Power::On => self.enter(Power::ChargingOnly, now),
            Message::Charging(c) => self.charges = c,
            // Unplugged, the co-processor takes the power away by itself. If it ever did not, the battery would run down in
            // the dark: so when it does, the unit switches itself off.
            Message::Battery { percent, .. } if self.power == Power::ChargingOnly => {
                self.best = self.best.max(percent);
                if !self.charges && percent + 2 <= self.best {
                    self.enter(Power::SwitchingOff, now);
                }
            }
            Message::Sensor | Message::Motion(_) | Message::Barometer { .. } | Message::Light(_) => {
                self.sensors = true;
                if self.power == Power::ChargingOnly {
                    self.enter(Power::On, now);
                }
            }
            Message::Button(b, p) if self.power != Power::ChargingOnly => self.on_button(b, p, now),
            _ => {}
        }
    }

    fn on_button(&mut self, mut b: Button, p: Press, now: u32) {
        let short = b != Button::Power && p == Press::Click;
        match self.waiting.take() {
            Some((a, t)) if short && a != b && passed(now, t) < TOGETHER_MS => (b, self.together) = (Button::Power, Some(passed(now, t))),
            before => {
                // Nothing came from the other button, so that press was one of its own.
                if let Some((a, _)) = before {
                    self.tell(a, Press::Click);
                }
                if short {
                    self.waiting = Some((b, now));
                    return;
                }
            }
        }
        // Until the co-processor has said that it is on, a held button can only be the one that does it. Its word comes
        // after the first such report.
        let starting = self.power != Power::On && p != Press::Click;
        if b == Button::Power && (starting || self.ignore_power.is_some_and(|(t, ms)| passed(now, t) < ms)) {
            if p == Press::Held {
                self.ignore_power = Some((now, 1000));
            }
            return;
        }
        self.tell(b, p);
    }
    fn tell(&mut self, b: Button, p: Press) {
        if let Some(room) = self.presses.iter_mut().find(|x| x.is_none()) {
            *room = Some((b, p));
        }
    }
    /// The next press that the screens should act on. Ask until there is none: after every message, and often, because a
    /// press that has waited long enough for the other button comes by itself.
    pub fn press(&mut self, now: u32) -> Option<(Button, Press)> {
        if let Some((b, _)) = self.waiting.take_if(|w| passed(now, w.1) >= TOGETHER_MS) {
            self.tell(b, Press::Click);
        }
        self.presses.swap(0, 1);
        self.presses[1].take()
    }

    /// Somebody presses a button while the unit is off: not to do anything, but to see how full it is.
    pub fn wakes(&self, m: &Message) -> bool {
        self.power == Power::ChargingOnly && matches!(m, Message::Button(..))
    }

    pub fn switch_off(&mut self, now: u32) {
        if self.power != Power::HandsOff {
            self.enter(Power::SwitchingOff, now);
        }
    }

    pub fn poll(&mut self, now: u32) -> Option<Command> {
        let due = |every: u32| self.sent.is_none_or(|s| passed(now, s) >= every);
        let cmd = match self.power {
            Power::Asking if self.heard && due(200) => Command::AskMode,
            Power::Starting => {
                // It answers with why it is on; if the sensors already run, that is answer enough.
                if self.sensors && passed(now, self.since) >= 1000 {
                    self.enter(Power::On, now);
                    return None;
                }
                if !due(100) {
                    return None;
                }
                Command::PowerOn
            }
            Power::On if self.sensors && !self.gps_sent => {
                self.gps_sent = true;
                Command::GpsOn
            }
            Power::SwitchingOff if due(1500) => Command::PowerOff,
            _ => return None,
        };
        self.sent = Some(now);
        Some(cmd)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec::Vec;

    fn frame(id: u8, p: &[u8]) -> Vec<u8> {
        let mut f = alloc::vec![0xa5, p.len() as u8 + 4, 0x6f, 0x1f, 5, id];
        f.extend_from_slice(p);
        let c = crc16(&f);
        f.extend_from_slice(&c.to_le_bytes());
        f
    }
    fn feed(d: &mut Decoder, b: &[u8]) -> Vec<Message> {
        b.iter().filter_map(|&b| d.push(b)).collect()
    }
    /// What the screens hear of a message at once.
    fn told(l: &mut Link, m: Message, now: u32) -> Option<(Button, Press)> {
        l.on_message(m, now);
        l.press(now)
    }

    #[test]
    fn crc_check_value() {
        assert_eq!(crc16(b"123456789"), 0x31C3);
    }

    #[test]
    fn decodes_the_documented_messages() {
        let mut d = Decoder::default();
        let key = |k, e| frame(16, &[0x49, k, 0, 0, 0, 0, e, 0x80]);
        assert_eq!(feed(&mut d, &key(0, 1)), [Message::Button(Button::Power, Press::Click)]);
        assert_eq!(feed(&mut d, &key(2, 4)), [Message::Button(Button::Right, Press::Held)]);
        assert_eq!(feed(&mut d, &frame(16, &[0xe2, 2, 0, 0, 0xff, 5, 0, 0xff])), [Message::OnByHand]);
        // 0x0bf9 = 30.65 C, 0x00994e23 = 100470.11 Pa: the frame quoted in the notes.
        let m = feed(&mut d, &frame(16, &[0xf1, 3, 0xf9, 0x0b, 0x23, 0x4e, 0x99, 0]));
        assert!(matches!(m[0], Message::Barometer { pascals, celsius } if (pascals - 100_470.11).abs() < 0.1 && (celsius - 30.65).abs() < 0.01));
        assert_eq!(feed(&mut d, &frame(0, &[0x52, 0, 0, 0, 0xc2, 0x10, 100, 0])), [Message::Battery { millivolts: 4290, percent: 100 }]);
        assert_eq!(feed(&mut d, &frame(16, &[0xf1, 4, 0x70, 0x17, 0, 0, 0, 0])), [Message::Light(30)]);
    }

    #[test]
    fn ant_and_the_clock() {
        // The commands as other firmware sends them to real units.
        let d = Device { kind: 120, number: 0x1234, trans: 1 };
        for (c, id, p) in [
            (Command::AntOpen(d, 25), 1, [0x17, 120, 0x34, 0x12, 1, 0, 0x19, 0]),
            (Command::AntClose(120), 1, [0x17, 120, 0, 0, 0, 1, 0, 0]),
            (Command::AntScan(29), 16, [0xe1, 2, 0, 29, 0, 0xff, 0, 0]),
            (Command::AntScan(0), 16, [0xe1, 2, 0, 0, 0, 0xff, 0, 0]),
            (Command::GpsReset, 16, [0xe2, 2, 7, 0, 0, 2, 0, 0]),
        ] {
            let f = c.frame();
            assert_eq!((f[..6].to_vec(), &f[6..14]), (alloc::vec![0xa5, 12, 0x6f, 0xf1, 2, id], &p[..]), "{c:?}");
        }
        let mut dec = Decoder::default();
        let mut say = |id, p: &[u8]| feed(&mut dec, &frame(id, p)).pop();
        assert_eq!(say(16, &[0xf3, 3, 120, 0x34, 0x12, 1, 0xc4, 1]), Some(Message::AntFound(d, -60)));
        assert_eq!(say(16, &[0xf3, 3, 0, 0, 0, 0, 0, 0]), Some(Message::AntScanEnd));
        assert_eq!(say(16, &[0xf3, 3, 120, 1, 1, 1, 1, 200]), None);
        assert_eq!(say(120, &[4, 1, 2, 3, 4, 5, 6, 77]), Some(Message::AntPage(120, [4, 1, 2, 3, 4, 5, 6, 77])));
        // Connected, and the report every five seconds that something is not: of no interest. Given up: of interest.
        assert_eq!([3, 4, 5].map(|s| say(1, &[0x17, 120, 0x34, 0, 1, s, 0, 0])), [None, None, Some(Message::AntGaveUp(120))]);
        assert_eq!(say(1, &[0x17, 0, 0, 0, 0, 5, 0, 0]), None, "the end of a search");
        // 4 November 2026, 09:00:09, as it was captured on that day.
        assert_eq!(say(0, &[0x53, 0xff, 9, 0, 9, 0x64, 10, 0x7e]), Some(Message::Clock(1_793_782_809)));
        assert_eq!(say(0, &[0x53, 0xff, 9, 0, 9, 0x60, 10, 0x7e]), None);
        for id in [0, 1, 11, 16, 17, 120, 128] {
            for n in 0..8 {
                say(id, &[0xf3, 3, 5, 5, 5, 5, 5, 5][..n]);
                say(id, &[0x17, 3, 5, 5, 5, 5, 5, 5][..n]);
                say(id, &[0x53, 3, 5, 5, 5, 5, 5, 5][..n]);
            }
        }
    }

    #[test]
    fn the_press_that_switches_it_on_does_not_switch_it_off() {
        // As the unit's own log has it: the button is reported 0.5 s after the start, before the word that it is on.
        for (first, on) in [(500, 600), (300, 2900), (2600, 2700)] {
            let mut l = Link::default();
            l.on_message(Message::Battery { millivolts: 4000, percent: 98 }, 150);
            l.on_message(Message::Mode(1), 200);
            assert_eq!(l.power, Power::Starting);
            let held = Message::Button(Button::Power, Press::Held);
            for t in (first..first + 4000).step_by(100) {
                if t == on {
                    l.on_message(Message::OnByHand, t);
                }
                if (t - first) % 300 == 0 {
                    assert_eq!(told(&mut l, held, t), None, "{t} ms");
                }
            }
            assert_eq!(told(&mut l, Message::Button(Button::Power, Press::Released), first + 4100), None);
            assert_eq!(l.power, Power::On);
            // The next one counts.
            assert_eq!(told(&mut l, held, first + 9000), Some((Button::Power, Press::Held)));
        }
    }

    /// What the screens hear, and when, if the co-processor reports this. Asked as often as the unit does.
    fn heard(reports: &[(u32, Button, Press)]) -> Vec<(u32, Button, Press)> {
        let (mut l, mut out) = (Link::default(), Vec::new());
        l.on_message(Message::Mode(1), 0);
        l.on_message(Message::OnByHand, 5);
        for t in 10_000..reports.last().unwrap().0 + 11_000 {
            for r in reports.iter().filter(|r| r.0 + 10_000 == t) {
                l.on_message(Message::Button(r.1, r.2), t);
                out.extend(core::iter::from_fn(|| l.press(t)).map(|(b, p)| (t - 10_000, b, p)));
            }
            if t % 10 == 0 {
                out.extend(core::iter::from_fn(|| l.press(t)).map(|(b, p)| (t - 10_000, b, p)));
            }
        }
        out
    }
    fn presses(reports: &[(u32, Button, Press)]) -> Vec<(Button, Press)> {
        heard(reports).into_iter().map(|h| (h.1, h.2)).collect()
    }

    #[test]
    fn left_and_right_together_are_a_press_of_the_power_button() {
        use Button::*;
        use Press::*;
        for (a, b) in [(Left, Right), (Right, Left)] {
            for gap in 0..TOGETHER_MS {
                assert_eq!(heard(&[(100, a, Click), (100 + gap, b, Click)]), [(100 + gap, Power, Click)]);
            }
            // One after the other they are what they are, and in their order.
            for gap in [TOGETHER_MS, 160, 200, 400, 2000] {
                assert_eq!(presses(&[(100, a, Click), (100 + gap, b, Click)]), [(a, Click), (b, Click)], "{gap} ms");
            }
            // Twice in a row opens the control centre and closes it.
            assert_eq!(presses(&[(100, a, Click), (130, b, Click), (400, b, Click), (400, a, Click)]), [(Power, Click); 2]);
            // A third press right after them is one of its own.
            assert_eq!(presses(&[(100, a, Click), (130, b, Click), (200, a, Click)]), [(Power, Click), (a, Click)]);
            // One alone comes a little later, and in a hurry none is lost.
            assert_eq!(heard(&[(100, a, Click)]), [(100 + TOGETHER_MS, a, Click)]);
            for every in [20, 90, 140, 150, 200] {
                let many: Vec<_> = (0..12).map(|n| (100 + n * every, a, Click)).collect();
                assert_eq!(presses(&many), [(a, Click); 12], "every {every} ms");
            }
            // Only the short press: held buttons stay two buttons, and nothing waits for them.
            let hold = [(100, a, Held), (100, b, Held), (400, a, Held), (400, b, Held), (450, a, Released), (460, b, Released)];
            assert_eq!(heard(&hold), hold);
            assert_eq!(presses(&[(100, a, Click), (150, b, Held), (450, b, Released)]), [(a, Click), (b, Held), (b, Released)]);
        }
        // The power button waits for nobody, and does not overtake.
        assert_eq!(heard(&[(100, Power, Click), (400, Power, Held)]), [(100, Power, Click), (400, Power, Held)]);
        assert_eq!(heard(&[(100, Left, Click), (140, Power, Click)]), [(140, Left, Click), (140, Power, Click)]);
    }

    #[test]
    fn whatever_the_thumbs_do_no_press_is_lost() {
        let mut s = 7u32;
        let mut dice = |n: u32| {
            s = s.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (s >> 8) % n
        };
        for round in 0..2000 {
            let (mut t, mut r) = (0, Vec::new());
            for _ in 0..1 + dice(12) {
                t += dice(320);
                r.push((t, [Button::Left, Button::Right, Button::Power][dice(3) as usize], Press::Click));
            }
            let out = presses(&r);
            let count = |v: &[(Button, Press)], b| v.iter().filter(|p| p.0 == b).count();
            let [i, o] = [r.iter().map(|r| (r.1, r.2)).collect::<Vec<_>>(), out].map(|v| [Button::Left, Button::Right, Button::Power].map(|b| count(&v, b)));
            // Each press is one of its own, or half of a power button.
            assert!(o[2] >= i[2] && [0, 1].iter().all(|&n| o[n] + (o[2] - i[2]) == i[n]), "round {round}: {r:?} gave {o:?}");
        }
    }

    #[test]
    fn the_restart_with_all_three_buttons_does_not_open_anything() {
        // They are still down when the program starts, and let go one after the other.
        let mut l = Link::default();
        l.on_message(Message::Mode(1), 200);
        for (t, b) in [(500, Button::Power), (520, Button::Left), (560, Button::Right)] {
            assert_eq!(told(&mut l, Message::Button(b, Press::Click), t), None);
        }
        assert!((560..3000).all(|t| l.press(t).is_none()));
    }

    #[test]
    fn recovers_from_noise_and_damage() {
        let mut d = Decoder::default();
        let good = frame(16, &[0x49, 1, 0, 0, 0, 0, 1, 0x80]);
        let mut bytes = alloc::vec![0xa5, 0xa5, 0x07, 0x00, 0xa5];
        bytes.extend(&good);
        let mut bad = good.clone();
        bad[8] ^= 0x40;
        bytes.extend(&bad);
        bytes.extend(&good);
        bytes.extend(&good);
        assert_eq!(feed(&mut d, &bytes).len(), 3);
        // Every possible byte after every other must be safe.
        for i in 0..200_000u32 {
            d.push((i.wrapping_mul(2_654_435_761) >> 13) as u8);
        }
        assert_eq!(feed(&mut d, &[&[0u8; 140][..], &good].concat()).len(), 1);
    }

    #[test]
    fn starts_up_in_order_and_sends_gps_once() {
        let mut l = Link::default();
        assert_eq!(l.poll(0), None, "silent until the co-processor is heard");
        l.on_message(Message::Battery { millivolts: 4000, percent: 80 }, 10);
        assert_eq!(l.poll(10), Some(Command::AskMode));
        assert_eq!(l.poll(100), None);
        assert_eq!(l.poll(210), Some(Command::AskMode));
        l.on_message(Message::Mode(1), 220);
        assert_eq!(l.poll(220), Some(Command::PowerOn));
        l.on_message(Message::OnByHand, 230);
        assert_eq!(l.poll(231), Some(Command::GpsOn));
        assert!((232..60_000).all(|t| l.poll(t).is_none()));
    }

    #[test]
    fn charger_keeps_it_dark_until_switched_on() {
        let mut l = Link::default();
        l.on_message(Message::Mode(1), 0);
        l.on_message(Message::OnByCharger, 5);
        assert_eq!((l.power, l.poll(10)), (Power::ChargingOnly, None));
        let click = Message::Button(Button::Left, Press::Click);
        assert!(told(&mut l, click, 20).is_none() && l.wakes(&click) && !l.wakes(&Message::Charging(true)));
        assert!((20..4000).all(|t| l.press(t).is_none()), "it only shows how full it is");
        l.on_message(Message::OnByHand, 5000);
        assert_eq!(l.poll(5001), Some(Command::GpsOn));
        // Still holding the button that switched it on.
        assert_eq!(told(&mut l, Message::Button(Button::Power, Press::Held), 5300), None);
        assert_eq!(told(&mut l, Message::Button(Button::Power, Press::Released), 5600), None);
        assert!(told(&mut l, Message::Button(Button::Power, Press::Held), 20_000).is_some());
    }

    #[test]
    fn switched_off_at_the_charger_it_only_charges() {
        // As a rule it starts anew. If it is only told so, it stops asking for the power to be taken away.
        let mut l = Link::default();
        l.on_message(Message::Mode(1), 0);
        l.on_message(Message::OnByHand, 5);
        l.switch_off(10_000);
        assert_eq!(l.poll(10_000), Some(Command::PowerOff));
        l.on_message(Message::OnByHand, 10_100);
        l.on_message(Message::Light(5), 10_200);
        assert_eq!(l.power, Power::SwitchingOff);
        l.on_message(Message::OnByCharger, 10_300);
        assert!(l.power == Power::ChargingOnly && (10_300..60_000).all(|t| l.poll(t).is_none()));
    }

    #[test]
    fn unplugged_it_does_not_run_down_in_the_dark() {
        let charge = |charging: bool, percents: &[u8]| {
            let mut l = Link::default();
            l.on_message(Message::Mode(1), 0);
            l.on_message(Message::OnByCharger, 5);
            l.on_message(Message::Charging(charging), 10);
            for p in percents {
                l.on_message(Message::Battery { millivolts: 3900, percent: *p }, 20);
            }
            l.power
        };
        // Full, or resting because it is warm: the gauge may waver by one percent.
        assert_eq!(charge(false, &[99, 100, 99, 100, 99]), Power::ChargingOnly);
        assert_eq!(charge(false, &[60, 61, 60]), Power::ChargingOnly);
        // A weak charger that gives less than the unit takes is still one.
        assert_eq!(charge(true, &[60, 59, 58, 57]), Power::ChargingOnly);
        assert_eq!(charge(false, &[60, 61, 60, 59]), Power::SwitchingOff);
    }

    #[test]
    fn updater_mode_silences_everything_and_off_repeats() {
        let mut l = Link::default();
        l.on_message(Message::Mode(0), 0);
        l.switch_off(1);
        assert!((0..100_000).step_by(50).all(|t| l.poll(t).is_none()));
        let mut l = Link::default();
        l.switch_off(0);
        let n = (0..6000).filter(|&t| l.poll(t) == Some(Command::PowerOff)).count();
        assert_eq!(n, 4);
    }
}
