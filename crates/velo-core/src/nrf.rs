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

    /// Something is to happen at a certain moment, not only when the co-processor speaks: ask often.
    pub fn hurries(&self) -> bool {
        self.power != Power::On || self.waiting.is_some()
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
mod tests;
