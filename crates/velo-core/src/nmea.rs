//! GPS sentences (NMEA 0183) from the receiver. RMC carries position, speed, course and time; GGA adds
//! the satellites and the height. A fix is reported at each RMC.
use crate::geo::Pt;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Fix {
    /// `None` while the receiver is still searching.
    pub pos: Option<Pt>,
    pub speed_mps: f32,
    pub course: Option<f32>,
    pub sats: u8,
    pub hdop: f32,
    pub alt_m: Option<f32>,
    /// Seconds since midnight, UTC.
    pub time_s: Option<u32>,
    /// Days since 1 January 1970.
    pub day: Option<u32>,
}
impl Fix {
    /// Unix time.
    pub fn unix(&self) -> Option<u32> {
        Some(self.day? * 86_400 + self.time_s?)
    }
}

/// Asks the receiver to predict the orbits of the satellites by itself, up to three days ahead, from what it has heard;
/// and how far it has got. The stock firmware sends the same at every start.
pub const PREDICT: &[u8] = b"$PAIR490,1*2A\r\n$PAIR491*36\r\n";

/// Asks how it is set: which systems of satellites it hears, whether it filters out interference, what kind of movement
/// it expects, whether it uses the corrections that satellites like those of EGNOS send, how often it tells the
/// position, and whether it saves power. (Quectel, "LC26G, LC76G and LC86G GNSS Protocol Specification", the same chip.)
pub const ASK: &[u8] = b"$PAIR067*3B\r\n$PAIR075*38\r\n$PAIR081*33\r\n$PAIR411*3E\r\n$PAIR051*3E\r\n$PAIR733*3D\r\n";

/// What to send after such an answer: what makes the position better is switched on if it is off. It lasts until the
/// receiver loses its power; nothing is saved in it.
pub fn better(answer: &[u8]) -> Option<&'static [u8]> {
    let is = |k: &[u8]| answer.starts_with(k);
    if is(b"PAIR411,0") {
        Some(b"$PAIR410,1*22\r\n")
    } else if is(b"PAIR075,0") {
        Some(b"$PAIR074,1*24\r\n")
    } else {
        None
    }
}

/// Tells the receiver the time, to within three seconds.
pub fn tell_time(unix: u32) -> alloc::string::String {
    let (d, m, y) = crate::online::calendar(unix);
    let s = unix % 86_400;
    let body = alloc::format!("PAIR590,{y},{m},{d},{},{},{}", s / 3600, s / 60 % 60, s % 60);
    let sum = body.bytes().fold(0, |a, b| a ^ b);
    alloc::format!("${body}*{sum:02X}\r\n")
}

pub struct Parser {
    line: [u8; 120],
    len: usize,
    sats: u8,
    hdop: f32,
    alt: Option<f32>,
    pub bad_checksums: u32,
}

impl Default for Parser {
    fn default() -> Self {
        Self { line: [0; 120], len: 0, sats: 0, hdop: 99.0, alt: None, bad_checksums: 0 }
    }
}

impl Parser {
    pub fn push(&mut self, b: u8) -> Option<Fix> {
        match b {
            b'$' => {
                self.line[0] = b;
                self.len = 1;
                None
            }
            b'\r' | b'\n' => {
                let n = core::mem::take(&mut self.len);
                if n > 6 { self.sentence(n) } else { None }
            }
            _ if self.len > 0 && self.len < self.line.len() => {
                self.line[self.len] = b;
                self.len += 1;
                None
            }
            _ => {
                self.len = 0;
                None
            }
        }
    }

    fn sentence(&mut self, n: usize) -> Option<Fix> {
        let line = self.line;
        let s = core::str::from_utf8(&line[1..n]).ok()?;
        let (body, sum) = s.rsplit_once('*')?;
        if u8::from_str_radix(sum.trim(), 16).ok()? != body.bytes().fold(0, |a, b| a ^ b) {
            self.bad_checksums += 1;
            return None;
        }
        let mut f = [""; 20];
        for (slot, v) in f.iter_mut().zip(body.split(',')) {
            *slot = v;
        }
        match f[0].get(2..)? {
            "GGA" => {
                self.sats = f[7].parse().unwrap_or(0);
                self.hdop = f[8].parse().unwrap_or(99.0);
                self.alt = f[9].parse().ok().filter(|_| f[6] != "0");
                None
            }
            "RMC" => {
                // "E": it hears no satellites and guesses, straight on. The own estimate knows the road.
                let pos = (f[2] == "A" && !f[12].starts_with('E')).then(|| position(&f)).flatten();
                Some(Fix {
                    pos,
                    speed_mps: f[7].parse::<f32>().unwrap_or(0.0) * 0.514_444,
                    course: f[8].parse().ok(),
                    sats: self.sats,
                    hdop: self.hdop,
                    alt_m: self.alt,
                    time_s: clock(f[1]),
                    day: date(f[9]),
                })
            }
            _ => None,
        }
    }
}

fn position(f: &[&str; 20]) -> Option<Pt> {
    // ddmm.mmmm and dddmm.mmmm
    let angle = |v: &str, digits: usize| -> Option<f64> {
        let d: f64 = v.get(..digits)?.parse().ok()?;
        let m: f64 = v.get(digits..)?.parse().ok()?;
        (m < 60.0).then_some(d + m / 60.0)
    };
    let lat = angle(f[3], 2)? * if f[4] == "S" { -1.0 } else { 1.0 };
    let lon = angle(f[5], 3)? * if f[6] == "W" { -1.0 } else { 1.0 };
    (lat.abs() <= 90.0 && lon.abs() <= 180.0).then(|| Pt::from_lat_lon(lat, lon))
}

/// ddmmyy. A receiver that has not seen a satellite yet makes up a date long ago.
fn date(t: &str) -> Option<u32> {
    let two = |a: usize| t.get(a..a + 2)?.parse::<u32>().ok();
    let (d, m, y) = (two(0)?, two(2)?, two(4)?);
    ((1..=31).contains(&d) && (1..=12).contains(&m) && (24..80).contains(&y)).then(|| crate::sun::days(2000 + y as i32, m, d))
}

fn clock(t: &str) -> Option<u32> {
    let two = |a: usize| t.get(a..a + 2)?.parse::<u32>().ok();
    Some(two(0)? * 3600 + two(2)? * 60 + two(4)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_said_to_the_receiver() {
        assert_eq!(tell_time(1_798_034_969), "$PAIR590,2026,12,23,14,9,29*05\r\n");
        let more = [better(b"PAIR411,0*").unwrap(), better(b"PAIR075,0*").unwrap(), ASK, PREDICT].map(|b| core::str::from_utf8(b).unwrap());
        for l in more.iter().flat_map(|t| t.lines()).chain([tell_time(951_782_400).trim_end()]) {
            let (b, c) = l[1..].split_once('*').unwrap();
            assert_eq!(u8::from_str_radix(c, 16).unwrap(), b.bytes().fold(0, |a, b| a ^ b), "{l}");
        }
        assert!(tell_time(951_782_400).starts_with("$PAIR590,2000,2,29,0,0,0*"));
        assert_eq!((better(b"PAIR411,1*3F"), better(b"PAIR075,1*39"), better(b"PAIR001,411,0*3E")), (None, None, None));
    }
    #[test]
    fn a_guess_of_the_receiver_is_no_position() {
        let say = |mode: &str| {
            let b = alloc::format!("GNRMC,123519,A,4807.038,N,01131.000,E,022.4,084.4,231226,,,{mode},V");
            alloc::format!("${b}*{:02X}\r\n", b.bytes().fold(0, |a, b| a ^ b))
        };
        let pos = |m: &str| feed(&mut Parser::default(), &say(m)).unwrap().pos.is_some();
        assert_eq!((pos("A"), pos("D"), pos("E")), (true, true, false));
    }

    fn feed(p: &mut Parser, s: &str) -> Option<Fix> {
        s.bytes().fold(None, |a, b| p.push(b).or(a))
    }

    #[test]
    fn a_fix_from_rmc_and_gga() {
        let mut p = Parser::default();
        assert_eq!(feed(&mut p, "$GPGGA,123519,4807.038,N,01131.000,E,1,08,0.9,545.4,M,46.9,M,,*47\r\n"), None);
        let f = feed(&mut p, "$GPRMC,123519,A,4807.038,N,01131.000,E,022.4,084.4,230394,003.1,W*6A\r\n").unwrap();
        let (lat, lon) = f.pos.unwrap().to_lat_lon();
        assert!((lat - 48.1173).abs() < 1e-5 && (lon - 11.516_667).abs() < 1e-5);
        assert!((f.speed_mps - 11.52).abs() < 0.01);
        assert_eq!((f.course, f.sats, f.alt_m, f.time_s), (Some(84.4), 8, Some(545.4), Some(45319)));
    }

    #[test]
    fn searching_noise_and_bad_checksums() {
        let mut p = Parser::default();
        let f = feed(&mut p, "junk\r\n$GNRMC,,V,,,,,,,,,,N*4D\r\n").unwrap();
        assert_eq!((f.pos, f.course, f.time_s), (None, None, None));
        assert_eq!(feed(&mut p, "$GPRMC,123519,A,4807.038,N,01131.000,E,022.4,084.4,230394,003.1,W*6B\r\n"), None);
        assert_eq!(p.bad_checksums, 1);
        // An overlong line, then a good one.
        for _ in 0..500 {
            p.push(b'x');
        }
        assert!(feed(&mut p, "\r\n$GNRMC,,V,,,,,,,,,,N*4D\r\n").is_some());
    }
}
