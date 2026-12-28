//! The two serial lines: the nRF co-processor (power, buttons, battery, light) and the GPS receiver.
use crate::board::*;
use crate::{now_ms, Event};
use esp_idf_svc::sys::*;
use library::post::{Receiver, Sender, TryRecvError};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use velo_core::ant::Radio;
use velo_core::nmea::{self, Parser};
use velo_core::nrf::{Command, Decoder, Link, Message, Power};
use velo_core::sensors::Wanted;
use velo_core::sound::Sound;

/// What the screens may ask of the co-processor.
pub enum Ask {
    SwitchOff,
    Play(Sound),
    /// One of the co-processor's tones, once: to try them out.
    Tone(u8),
    /// Which ANT+ sensors to look for and to listen to.
    Sensors(Wanted),
    /// Tell the GPS receiver the time.
    Time(u32),
}
/// The unit is on, and with it the receiver.
static ON: AtomicBool = AtomicBool::new(false);
/// A receiver that has said nothing for so long is started anew, as the stock firmware does; but not for ever.
const DEAF_MS: u32 = 15_000;
const RESETS: u32 = 3;
/// Between two tones. The co-processor is not asked for more than about three a second.
const APART_MS: u32 = 350;

fn open(port: u32, tx: i32, rx: i32, tx_buffer: i32) -> Result<(), EspError> {
    let mut cfg = uart_config_t {
        baud_rate: BAUD,
        data_bits: uart_word_length_t_UART_DATA_8_BITS,
        parity: uart_parity_t_UART_PARITY_DISABLE,
        stop_bits: uart_stop_bits_t_UART_STOP_BITS_1,
        flow_ctrl: uart_hw_flowcontrol_t_UART_HW_FLOWCTRL_DISABLE,
        ..Default::default()
    };
    cfg.__bindgen_anon_1.source_clk = soc_periph_uart_clk_src_legacy_t_UART_SCLK_DEFAULT;
    // SAFETY: ESP-IDF set-up calls; `cfg` outlives them.
    unsafe {
        esp!(uart_driver_install(port, 4096, tx_buffer, 0, std::ptr::null_mut(), 0))?;
        esp!(uart_param_config(port, &cfg))?;
        esp!(uart_set_pin(port, tx, rx, -1, -1))
    }
}

/// Waits for the first byte, and takes whatever has come with it. The driver itself would wait until the buffer is full, or
/// nothing has come for the whole time: short waits, then, and a task that never sleeps.
fn read(port: u32, buf: &mut [u8], wait_ms: u32) -> usize {
    let ticks = (wait_ms * configTICK_RATE_HZ).div_ceil(1000);
    // SAFETY: the driver writes at most as many bytes as it is told, and there is room for them.
    let take = |b: &mut [u8], ticks| unsafe { uart_read_bytes(port, b.as_mut_ptr() as *mut _, b.len() as u32, ticks).max(0) as usize };
    match take(&mut buf[..1], ticks) {
        0 => 0,
        n => n + take(&mut buf[n..], 0),
    }
}

pub fn start(tx: Sender<Event>, asks: Receiver<Ask>) {
    let gps_tx = tx.clone();
    // The emulator writes its log where the receiver is on the unit.
    if !cfg!(feature = "emulator") {
        match open(GPS_UART, GPS_TX, GPS_RX, 256) {
            Ok(()) => spawn("gps", move || gps(gps_tx)),
            Err(e) => crate::log!("gps: serial port failed: {e}"),
        }
    }
    match open(NRF_UART, NRF_TX, NRF_RX, 256) {
        Ok(()) => spawn("nrf", move || nrf(tx, asks)),
        Err(e) => crate::log!("nrf: serial port failed: {e}"),
    }
}

fn spawn(name: &'static str, f: impl FnOnce() + Send + 'static) {
    let run = move || {
        crate::priority(crate::INPUT);
        f()
    };
    if let Err(e) = std::thread::Builder::new().stack_size(6144).spawn(run) {
        crate::log!("{name}: {e}");
    }
}

/// The whole message at once, so that two threads do not mix theirs.
fn write(port: u32, b: &[u8]) {
    // SAFETY: the driver copies the bytes into its own buffer.
    unsafe { uart_write_bytes(port, b.as_ptr() as *const _, b.len()) };
}

fn gps(tx: Sender<Event>) {
    let (mut p, mut buf, mut heard) = (Parser::default(), [0u8; 256], false);
    let (mut spoke, mut resets) = (now_ms(), 0);
    // Its answers to what it has been told, for the log. They contain no places.
    let (mut line, mut answers, mut found) = (Vec::<u8>::new(), 0, false);
    loop {
        let n = read(GPS_UART, &mut buf, 500);
        let now = now_ms();
        if n > 0 || !ON.load(Relaxed) {
            spoke = now;
        } else if now.wrapping_sub(spoke) > DEAF_MS && resets < RESETS {
            (resets, spoke, heard) = (resets + 1, now, false);
            crate::log!("gps: silent, reset number {resets}");
            write(NRF_UART, &Command::GpsReset.frame());
        }
        for &b in &buf[..n] {
            match b {
                b'$' => line.clear(),
                b'\r' if answers < 32 && line.starts_with(b"PAIR") => {
                    answers += 1;
                    crate::log!("gps: {}", String::from_utf8_lossy(&line));
                    if let Some(b) = nmea::better(&line) {
                        write(GPS_UART, b);
                    }
                }
                _ if line.len() < 60 => line.push(b),
                _ => {}
            }
            if let Some(f) = p.push(b) {
                if !heard {
                    heard = true;
                    crate::log!("gps: receiver is talking");
                    write(GPS_UART, nmea::PREDICT);
                    write(GPS_UART, nmea::ASK);
                }
                if !found && f.pos.is_some() {
                    found = true;
                    crate::log!("gps: first position {} s after the start, {} satellites", now / 1000, f.sats);
                }
                if tx.send(Event::Fix(f)).is_err() {
                    return;
                }
            }
        }
    }
}

fn pass_presses(link: &mut Link, tx: &Sender<Event>, now: u32) {
    if let Some(ms) = link.together.take() {
        crate::log!("buttons: left and right {ms} ms apart, together the power button");
    }
    while let Some((b, p)) = link.press(now) {
        let _ = tx.send(Event::Button(b, p));
    }
}

fn nrf(tx: Sender<Event>, asks: Receiver<Ask>) {
    let (mut dec, mut link, mut buf) = (Decoder::default(), Link::default(), [0u8; 256]);
    let mut power = link.power;
    // How much the road shakes it, once a second; and which readings there are at all, for the log.
    let (mut shake, mut shake_at, mut told) = (velo_core::reckon::Shake::default(), 0u32, false);
    // About ten readings a second; their mean is steadier.
    let (mut air, mut warmth, mut readings, mut air_at) = (0.0f32, 0.0f32, 0u32, 0u32);
    // Tones that are still to come, and when the last one was.
    let (mut tones, mut beeped) = (std::collections::VecDeque::<u8>::new(), now_ms().wrapping_sub(APART_MS));
    let send = |c: Command| write(NRF_UART, &c.frame());
    let (mut ant, mut clock) = (Radio::default(), 0);
    // In the emulator there is a co-processor only in the rehearsals that pretend to be one.
    while cfg!(feature = "emulator") && read(NRF_UART, &mut buf, 100) == 0 {}
    loop {
        // What the co-processor says ends the wait. It is only for what this side has to do by itself.
        let n = read(NRF_UART, &mut buf, if link.hurries() || !tones.is_empty() { 10 } else { 50 });
        let now = now_ms();
        if !told && now > 60_000 {
            told = true;
            let v: Vec<String> = dec.readings.iter().enumerate().filter(|r| *r.1 > 0).map(|(k, n)| format!("{k}: {n}")).collect();
            crate::log!("readings of the sensors in the first minute, by kind: {}", v.join(", "));
        }
        for &b in &buf[..n] {
            let Some(m) = dec.push(b) else { continue };
            for e in ant.on(&m, now) {
                if !matches!(e, velo_core::sensors::SensorEvent::Data(..) | velo_core::sensors::SensorEvent::Found { .. }) {
                    // Which one it is stays between it and the rider.
                    crate::log!("ant+: a sensor is {}", if matches!(e, velo_core::sensors::SensorEvent::Up(_)) { "connected" } else { "gone" });
                }
                let _ = tx.send(Event::Sensor(e));
            }
            if let Message::Motion(a) = m {
                shake.add(a);
                if now.wrapping_sub(shake_at) >= 1000 {
                    shake_at = now;
                    if let Some(x) = shake.take() {
                        let _ = tx.send(Event::Shake(x));
                    }
                }
            }
            link.on_message(m, now);
            pass_presses(&mut link, &tx, now);
            let e = match m {
                _ if link.wakes(&m) => Event::Wake,
                Message::Battery { percent, millivolts } => Event::Battery(percent, millivolts),
                Message::Charging(c) => Event::Charging(c),
                Message::Light(l) => Event::Light(l),
                // Five times a second the same second.
                Message::Clock(t) if t != clock => {
                    clock = t;
                    Event::Clock(t)
                }
                Message::Barometer { pascals, celsius } => {
                    // Added up as the difference from normal, which keeps the small steps.
                    (air, warmth, readings) = (air + (pascals - 101_325.0), warmth + celsius, readings + 1);
                    if now.wrapping_sub(air_at) < 1000 {
                        continue;
                    }
                    let n = readings as f32;
                    let e = Event::Weather(101_325.0 + air / n, warmth / n);
                    (air, warmth, readings, air_at) = (0.0, 0.0, 0, now);
                    e
                }
                _ => continue,
            };
            if tx.send(e).is_err() {
                return;
            }
        }
        pass_presses(&mut link, &tx, now);
        loop {
            match asks.try_recv() {
                Ok(Ask::SwitchOff) => link.switch_off(now),
                // What comes while another one is being played waits its turn, but nobody wants a concert.
                Ok(Ask::Play(s)) if tones.len() < 4 => tones.extend(s.tones()),
                Ok(Ask::Play(_)) => {}
                Ok(Ask::Tone(t)) if link.power == Power::On && now.wrapping_sub(beeped) >= APART_MS => {
                    beeped = now;
                    send(Command::Beep(t));
                }
                Ok(Ask::Tone(_)) => {}
                Ok(Ask::Sensors(w)) => ant.want(w),
                Ok(Ask::Time(t)) => {
                    crate::log!("gps: is told the time");
                    write(GPS_UART, nmea::tell_time(t).as_bytes());
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => return,
            }
        }
        if link.power != Power::On {
            tones.clear();
        } else if now.wrapping_sub(beeped) >= APART_MS {
            if let Some(t) = tones.pop_front() {
                beeped = now;
                send(Command::Beep(t));
            }
        }
        if let Some(c) = link.poll(now) {
            send(c);
        }
        let (c, e) = ant.poll(now);
        if let Some(c) = c {
            match c {
                Command::AntScan(0) => crate::log!("ant+: the search ends"),
                Command::AntScan(_) => crate::log!("ant+: looks for new sensors"),
                Command::AntOpen(..) => crate::log!("ant+: looks for a sensor"),
                _ => crate::log!("ant+: lets go of a sensor"),
            }
            send(c);
        }
        if let Some(e) = e {
            crate::log!("ant+: a sensor is gone");
            let _ = tx.send(Event::Sensor(e));
        }
        if link.power != power {
            power = link.power;
            ON.store(power == Power::On, Relaxed);
            ant.power(power == Power::On, now);
            crate::log!("nrf: {power:?} ({} frames, {} rejected)", dec.frames, dec.rejected);
            if tx.send(Event::Power(power)).is_err() {
                return;
            }
        }
    }
}
