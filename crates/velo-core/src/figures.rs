//! The figures one can put on a page: what they are called and what they are worth right now.
use crate::climbs::Climb;
use crate::guide::Aim;
use crate::nav::State;
use crate::setup::Opt;
use crate::ui::App;
use crate::units::{span, Units};
use alloc::{format, string::String, vec::Vec};

macro_rules! figures {
    ($($id:ident $group:ident $name:literal;)+) => {
        /// The number is what is saved: new ones go at the end.
        #[derive(Clone, Copy, PartialEq, Eq, Debug)]
        #[repr(u8)]
        pub enum Figure { $($id),+ }
        impl Figure {
            pub const ALL: &'static [Figure] = &[$(Figure::$id),+];
            pub fn name(self) -> &'static str {
                match self { $(Figure::$id => $name),+ }
            }
            pub fn group(self) -> Group {
                match self { $(Figure::$id => Group::$group),+ }
            }
        }
    };
}
figures! {
    Speed Speed "Speed";
    Distance Speed "Distance";
    ToGo Route "Distance to go";
    Grade Height "Gradient";
    Climbed Height "Climbed";
    Time Time "Riding time";
    Arrival Route "Arrival";
    Altitude Height "Altitude";
    ClimbLeft Route "Climbing to go";
    Average Speed "Average speed";
    Clock Time "Time of day";
    ToTurn Route "To the next turn";
    Fastest Speed "Top speed";
    Elapsed Time "Time with stops";
    LapTime Laps "Lap: time";
    LapDistance Laps "Lap: distance";
    LapSpeed Laps "Lap: average speed";
    LapClimbed Laps "Lap: climbed";
    LastLapTime Laps "Last lap: time";
    Vam Height "Climbing speed";
    Heading Route "Direction";
    TimeToGo Route "Time left";
    TopDistance Climb "Distance to the top";
    TopHeight Climb "Climbing to the top";
    Temperature Unit "Temperature";
    Sunset Time "Sunset";
    Daylight Time "Daylight left";
    Battery Unit "Battery";
    SpeedGraph Graphs "Graph: speed";
    HeightGraph Graphs "Graph: height";
    RouteGraph Graphs "Graph: route ahead";
    Street Route "Next street";
    TopGrade Climb "Gradient to the top";
    Map Views "Map";
    ClimbView Views "Climb";
    RouteView Views "Route profile";
    LapList Views "Laps";
    Heart Body "Heart rate";
    AvgHeart Body "Average heart rate";
    Cadence Body "Cadence";
    Power Body "Power";
    AvgPower Body "Average power";
    HeartGraph Graphs "Graph: heart rate";
    PowerGraph Graphs "Graph: power";
    Gear Body "Gear";
    BatteryLeft Unit "Battery: hours left";
    MusicView Views "Music";
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Group {
    /// What takes some room: the map, the climb, the route from the side, the laps, the music.
    Views,
    Speed,
    Time,
    Height,
    Climb,
    Route,
    Laps,
    Body,
    Graphs,
    Unit,
}
impl Group {
    pub const ALL: [Group; 10] = [Group::Views, Group::Speed, Group::Time, Group::Height, Group::Climb, Group::Route, Group::Laps, Group::Body, Group::Graphs, Group::Unit];
    pub fn name(self) -> &'static str {
        match self {
            Group::Views => "Map, climb, music",
            Group::Speed => "Speed and distance",
            Group::Time => "Time",
            Group::Height => "Height",
            Group::Climb => "The climb",
            Group::Route => "Route and turns",
            Group::Laps => "Laps",
            Group::Body => "Heart and power",
            Group::Graphs => "Graphs",
            Group::Unit => "Device",
        }
    }
}

impl Figure {
    /// What a page is filled up with.
    pub const USUAL: [Figure; 13] = {
        use Figure::*;
        [Speed, Distance, ToGo, Grade, Climbed, Time, Arrival, Altitude, ClimbLeft, Average, Clock, ToTurn, Fastest]
    };
    pub fn from(b: u8) -> Option<Figure> {
        Self::ALL.get(b as usize).copied()
    }
    /// What takes its place while it has no value: Garmin calls these alternates.
    fn stand_in(self) -> Option<Figure> {
        use Figure::*;
        Some(match self {
            ToTurn | ToGo => Distance,
            ClimbLeft | TopHeight => Climbed,
            Arrival => Clock,
            TimeToGo => Time,
            TopDistance => Altitude,
            TopGrade => Grade,
            LastLapTime => LapTime,
            Street => Heading,
            RouteGraph => HeightGraph,
            AvgHeart => Heart,
            AvgPower => Power,
            BatteryLeft => Battery,
            _ => return None,
        })
    }
    pub fn is_graph(self) -> bool {
        self.group() == Group::Graphs
    }
    /// One of those that get a place by themselves when a sensor comes.
    pub fn of_a_sensor(self) -> bool {
        matches!(self, Figure::Heart | Figure::Cadence | Figure::Power | Figure::Gear)
    }
    /// Not a figure at all, but a picture that takes some room.
    pub fn is_view(self) -> bool {
        self.group() == Group::Views
    }
}

/// A figure with optional tenths or seconds.
#[derive(Clone, Debug, PartialEq)]
pub struct Value(pub String, pub String);

pub fn tenths(v: f32) -> Value {
    let t = libm::roundf(v * 10.0) as i32;
    Value(format!("{}{}", if t < 0 { "-" } else { "" }, t.abs() / 10), if t.abs() >= 1000 { String::new() } else { format!("{}", t.abs() % 10) })
}
pub fn whole(v: f32) -> Value {
    Value(format!("{}", libm::roundf(v) as i32), String::new())
}
pub fn nothing() -> Value {
    Value("--".into(), String::new())
}
fn plain(t: String) -> Value {
    Value(t, String::new())
}
/// Minutes and seconds below an hour, with the seconds raised above it.
fn took(ms: u32) -> Value {
    let s = ms / 1000;
    if s < 3600 { plain(span(ms)) } else { Value(format!("{}:{:02}", s / 3600, s / 60 % 60), format!("{:02}", s % 60)) }
}
/// Hours and minutes: for what changes slowly.
fn hours(s: u32) -> Value {
    plain(format!("{}:{:02}", s / 3600, s / 60 % 60))
}

const WINDS: [&str; 8] = ["NORTH", "NE", "EAST", "SE", "SOUTH", "SW", "WEST", "NW"];

impl<'a> App<'a> {
    pub fn units(&self) -> Units {
        let o = |x: Opt| self.setup.options.get(x) == 1;
        Units { miles: o(Opt::Units), half_day: o(Opt::Hours) }
    }

    /// The time of day where the rider is, in seconds.
    pub(crate) fn local_time(&self) -> Option<u32> {
        self.fix.time_s.or_else(|| self.by_clock().map(|t| t % 86_400)).map(|t| (t as i32 + self.ahead()).rem_euclid(86_400) as u32)
    }
    /// How many seconds the time of day is ahead of UTC.
    pub(crate) fn ahead(&self) -> i32 {
        let now = self.fix.day.zip(self.fix.time_s).map(|(d, t)| d * 86_400 + t).or_else(|| self.by_clock());
        now.map_or(0, |t| self.zone.ahead(t))
    }
    /// Whether it follows the route now, and how many seconds it thinks are left; for the simulator.
    pub fn outlook(&self) -> (bool, Option<f32>) {
        (self.status().is_some_and(|s| matches!(s.state, State::On | State::Finished)), self.seconds_to_go())
    }
    pub(crate) fn seconds_to_go(&self) -> Option<f32> {
        self.to_go().map(|m| self.pace.seconds(m))
    }
    /// The gradient under the wheels: from the route's heights, which know no delay, else as measured.
    pub(crate) fn grade(&self) -> Option<f32> {
        let on = self.followed().and_then(|n| {
            let s = n.status().filter(|s| s.state == State::On)?;
            Some(n.profile.as_ref()?.grade(s.along))
        });
        on.or_else(|| self.ride.grade())
    }
    pub(crate) fn climb_left(&self) -> Option<f32> {
        let n = self.followed()?;
        let own = n.status().map_or(n.climbing(), |s| s.climb_left);
        // On the way to the route, that is still to come.
        let then = self.finder.way.as_ref().filter(|w| core::ptr::eq(&w.nav, n) && !matches!(w.aim, Aim::Place(..)));
        let rest = then.and_then(|w| self.nav.as_ref()?.climb_from(w.joins));
        match (own, rest) {
            (Some(a), Some(b)) => Some(a + b),
            (a, _) => a,
        }
    }
    /// The climb the rider is on, or else the next one; and whether it has begun, and how far along one is.
    pub(crate) fn climb_ahead(&self) -> Option<(usize, Climb, bool, f32)> {
        let n = self.followed()?;
        let at = n.status().map_or(0.0, |s| s.along);
        let (i, c) = n.profile.as_ref()?.next(at)?;
        Some((i, *c, at >= c.from - 40.0, at))
    }
    /// Another climb than that, if the rider looks at one on the page that is open.
    pub(crate) fn peeked(&self) -> Option<(usize, Climb)> {
        let (i, from, _) = self.peek?;
        // By now this may be another route.
        let c = *self.followed()?.profile.as_ref()?.climbs.get(i).filter(|c| c.from == from)?;
        self.cells().find(Figure::ClimbView).map(|_| (i, c))
    }
    /// The climb that the page is about: as `climb_ahead`, or the one that is looked at.
    pub(crate) fn climb_shown(&self) -> Option<(usize, Climb, bool, f32)> {
        match self.peeked() {
            Some((i, c)) => Some((i, c, false, self.followed().and_then(|n| n.status()).map_or(0.0, |s| s.along))),
            None => self.climb_ahead(),
        }
    }
    /// The climb before or after the one that is shown, and whether it is the rider's own again. After the last one
    /// comes the whole route, once all of them are done.
    pub(crate) fn other_climb(&self, by: i32) -> Option<Option<usize>> {
        let all = self.followed()?.profile.as_ref()?.climbs.len();
        let own = self.climb_ahead().map_or(all, |c| c.0);
        let to = usize::try_from(self.peeked().map_or(own, |p| p.0) as i32 + by).ok()?;
        (to < all || to == own).then_some(Some(to).filter(|t| *t != own))
    }
    /// Shows the climb before or after this one for a while.
    pub(crate) fn look_at_climb(&mut self, by: i32, now: u32) {
        match self.other_climb(by) {
            Some(Some(i)) => self.peek = self.followed().and_then(|n| n.profile.as_ref()).and_then(|p| p.climbs.get(i)).map(|c| (i, c.from, now)),
            Some(None) => self.peek = None,
            // There is none, but it is being looked at.
            None => self.peek = self.peek.map(|p| (p.0, p.1, now)),
        }
        self.dirty = true;
    }
    /// Seconds until the sun sets, which are negative after it; and the time of day at which it does.
    pub(crate) fn sunset(&self) -> Option<(i32, u32)> {
        let (day, t) = (self.fix.day?, self.fix.time_s? as i32);
        let (lat, lon) = self.pos?.to_lat_lon();
        let (_, set) = crate::sun::sun(day, lat, lon)?;
        // By the sun's own clock: far from Greenwich the evening is on another day than the satellites say.
        let solar = |x: i32| (x + (lon * 240.0) as i32).rem_euclid(86_400);
        let left = solar(set) - solar(t);
        Some((left, (t + left + self.ahead()).rem_euclid(86_400) as u32))
    }
    /// Whether it is dark outside: from sunset to sunrise.
    pub(crate) fn dark_outside(&self) -> Option<bool> {
        let (day, t) = (self.fix.day?, self.fix.time_s? as i32);
        let (lat, lon) = self.pos?.to_lat_lon();
        let (rise, set) = crate::sun::sun(day, lat, lon)?;
        let since = |x: i32| (t - x).rem_euclid(86_400);
        Some(since(set) < since(rise))
    }

    /// The value and what stands above it, or `None` if there is none now.
    pub(crate) fn known(&self, f: Figure) -> Option<(Value, &'static str)> {
        let (r, u) = (&self.ride, self.units());
        let pick = |a: &'static str, b: &'static str, second: bool| if second { b } else { a };
        let speed = |v: f32| tenths(u.hourly(v));
        let far = |m: f32| tenths(m / u.long());
        let up = |m: f32| whole(u.up(m));
        let lap = r.lap();
        let last = r.laps.last();
        Some(match f {
            Figure::Speed => (self.pos.map(|_| speed(self.fix.speed_mps))?, pick("KM/H", "MPH", u.miles)),
            Figure::Distance => (far(r.metres), pick("KM", "MILES", u.miles)),
            Figure::ToGo => (far(self.to_go()?), pick("KM LEFT", "MI LEFT", u.miles)),
            Figure::Grade => (tenths(self.grade()?), "GRADE %"),
            Figure::Climbed => (up(r.climbed), pick("CLIMBED M", "CLIMBED FT", u.miles)),
            Figure::Time => (took(r.moving_ms), "RIDING"),
            Figure::Arrival => match (self.seconds_to_go()?, self.local_time()) {
                (s, Some(t)) => (plain(u.clock((t + s as u32) % 86_400)), "ARRIVAL"),
                // Without the time of day at least how long it takes.
                (s, None) => (hours(s as u32), "TIME TO GO"),
            },
            Figure::Altitude => (up(r.height?), pick("ALT. M", "ALT. FT", u.miles)),
            Figure::ClimbLeft => (up(self.climb_left()?), pick("CLIMB, M", "CLIMB, FT", u.miles)),
            Figure::Average => (speed((r.moving_ms > 5000).then(|| r.average())?), pick("AVG KM/H", "AVG MPH", u.miles)),
            Figure::Clock => (plain(u.clock(self.local_time()?)), "CLOCK"),
            Figure::ToTurn => {
                let d = self.status().filter(|s| s.state == State::On)?.next?.1;
                match (u.miles, d) {
                    (false, d) if d < 1000.0 => (whole(libm::roundf(d / 10.0) * 10.0), "TURN M"),
                    (false, d) => (tenths(d / 1000.0), "TURN KM"),
                    (true, d) if d < 160.0 => (whole(libm::roundf(d / 3.048) * 10.0), "TURN FT"),
                    (true, d) => (far(d), "TURN MI"),
                }
            }
            Figure::Fastest => (speed(r.fastest), pick("MAX KM/H", "MAX MPH", u.miles)),
            Figure::Elapsed => (took(r.elapsed_ms), "ALL TIME"),
            Figure::LapTime => (took(lap.moving_ms), "LAP TIME"),
            Figure::LapDistance => (far(lap.metres), pick("LAP KM", "LAP MILES", u.miles)),
            Figure::LapSpeed => (speed((lap.moving_ms > 3000).then(|| lap.average())?), pick("LAP KM/H", "LAP MPH", u.miles)),
            Figure::LapClimbed => (up(lap.climbed), pick("LAP UP M", "LAP UP FT", u.miles)),
            Figure::LastLapTime => (took(last?.moving_ms), "LAST LAP"),
            Figure::Vam => (up(r.climbing_speed()?), pick("CLIMB M/H", "CLIMB FT/H", u.miles)),
            Figure::Heading => {
                let c = self.course?;
                (whole(libm::roundf(c) % 360.0), WINDS[((c + 22.5) / 45.0) as usize % 8])
            }
            Figure::TimeToGo => (hours(self.seconds_to_go()? as u32), "TIME TO GO"),
            Figure::TopDistance => match self.climb_shown()? {
                (_, c, true, at) => (far((c.to - at).max(0.0)), pick("KM TO TOP", "MI TO TOP", u.miles)),
                (_, c, false, at) if at <= c.from => (far(c.from - at), pick("FOOT, KM", "FOOT, MI", u.miles)),
                // Behind the rider, who only looks back at it.
                (_, c, false, _) => (far(c.length()), pick("CLIMB, KM", "CLIMB, MI", u.miles)),
            },
            Figure::TopHeight => {
                let (_, c, on, at) = self.climb_shown()?;
                let h = self.followed()?.profile.as_ref()?.height(at);
                (up(if on { (c.top - h).max(0.0) } else { c.top - c.foot }), pick("M TO TOP", "FT TO TOP", u.miles))
            }
            Figure::TopGrade => match self.climb_shown()? {
                (_, c, true, at) if c.to - at > 30.0 => {
                    let h = self.followed()?.profile.as_ref()?.height(at);
                    (tenths((c.top - h).max(0.0) / (c.to - at) * 100.0), "% TO TOP")
                }
                (_, _, true, _) => (tenths(self.grade()?), "% TO TOP"),
                (_, c, false, _) => (tenths(c.average()), "CLIMB %"),
            },
            Figure::Temperature => (whole(u.degrees(self.celsius?)), pick("DEGREES C", "DEGREES F", u.miles)),
            Figure::Sunset => (plain(u.clock(self.sunset()?.1)), "SUNSET"),
            Figure::Daylight => (hours(self.sunset()?.0.max(0) as u32), "DAYLIGHT"),
            Figure::Battery => (whole(self.battery?.0 as f32), "BATTERY %"),
            Figure::BatteryLeft => (hours(self.battery_left()? * 60), "BATT LEFT"),
            Figure::Gear => (plain(self.gear?.words()), "GEAR"),
            Figure::SpeedGraph => (speed(self.fix.speed_mps), "SPEED, 20 MIN"),
            Figure::HeightGraph => (r.height.map_or_else(nothing, up), "HEIGHT, 20 MIN"),
            Figure::RouteGraph => {
                self.followed()?.profile.as_ref()?;
                (tenths(self.grade().unwrap_or(0.0)), "AHEAD")
            }
            Figure::Street => {
                let n = self.guide()?;
                let (i, _) = n.status().filter(|s| s.state == State::On)?.next?;
                let road = &n.route.cues[i].road;
                (plain(if road.is_empty() { return None } else { road.clone() }), "STREET")
            }
            Figure::Heart => (whole(self.ride.body.heart? as f32), "HEART"),
            Figure::AvgHeart => (whole(self.ride.effort.heart()?.0 as f32), "AVG HEART"),
            Figure::Cadence => (whole(self.ride.body.cadence? as f32), "CADENCE"),
            Figure::Power => (whole(self.ride.body.watts? as f32), "WATTS"),
            Figure::AvgPower => (whole(self.ride.effort.watts()?.0 as f32), "AVG W"),
            Figure::HeartGraph => (self.ride.body.heart.map_or_else(nothing, |h| whole(h as f32)), "HEART, 20 MIN"),
            Figure::PowerGraph => (self.ride.body.watts.map_or_else(nothing, |w| whole(w as f32)), "WATTS, 20 MIN"),
            Figure::Map | Figure::ClimbView | Figure::RouteView | Figure::LapList | Figure::MusicView => return None,
        })
    }

    /// What to show in the places of these figures: each itself, or what stands in for it. No place gets what
    /// another one shows already: two of the same look like a mistake.
    pub(crate) fn values(&self, figures: &[Figure]) -> Vec<(Figure, Value, &'static str)> {
        let mut taken: Vec<Figure> = figures.into();
        figures
            .iter()
            .map(|&f| {
                if f.is_view() {
                    return (f, nothing(), "");
                }
                if let Some((v, l)) = self.known(f) {
                    return (f, v, l);
                }
                let others = f.stand_in().into_iter().flat_map(|o| [o, Figure::Altitude, Figure::Time, Figure::Average, Figure::Clock]);
                for o in others {
                    if !taken.contains(&o) {
                        if let Some((v, l)) = self.known(o) {
                            taken.push(o);
                            return (o, v, l);
                        }
                    }
                }
                (f, nothing(), self.label_of(f))
            })
            .collect()
    }
    fn label_of(&self, f: Figure) -> &'static str {
        let u = self.units();
        match f {
            Figure::Speed => if u.miles { "MPH" } else { "KM/H" },
            Figure::ToGo => "TO GO",
            Figure::Grade => "GRADE %",
            Figure::Arrival => "ARRIVAL",
            Figure::Altitude => "ALTITUDE",
            Figure::ClimbLeft => "TO CLIMB",
            Figure::Average => if u.miles { "AVG MPH" } else { "AVG KM/H" },
            Figure::Clock => "CLOCK",
            Figure::ToTurn => "TO TURN",
            Figure::TimeToGo => "TIME TO GO",
            Figure::LapSpeed => if u.miles { "LAP MPH" } else { "LAP KM/H" },
            Figure::Heading => "DIRECTION",
            Figure::Vam => "CLIMBING",
            Figure::Sunset => "SUNSET",
            Figure::Daylight => "DAYLIGHT",
            Figure::Temperature => "DEGREES",
            Figure::Battery => "BATTERY %",
            Figure::LastLapTime => "LAST LAP",
            Figure::Street => "STREET",
            Figure::Heart => "HEART",
            Figure::AvgHeart => "AVG HEART",
            Figure::Cadence => "CADENCE",
            Figure::Power => "WATTS",
            Figure::AvgPower => "AVG W",
            Figure::TopDistance | Figure::TopHeight | Figure::TopGrade => "CLIMB",
            _ => "",
        }
    }
    /// For the lists: the figure as it reads now.
    pub(crate) fn now_reads(&self, f: Figure) -> String {
        self.known(f).map_or("--".into(), |(v, _)| if v.1.is_empty() { v.0 } else { format!("{}{}{}", v.0, if v.0.contains(':') { ':' } else { '.' }, v.1) })
    }
}
