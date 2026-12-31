//! The figures one can put on a page: what they are called and what they are worth right now.
use crate::climbs::Climb;
use crate::guide::Aim;
use crate::nav::State;
use crate::setup::Opt;
use crate::training::Number;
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
    ToGo Route "Distance left";
    Grade Height "Gradient";
    Climbed Height "Climbed";
    Time Time "Riding time";
    Arrival Route "Arrival";
    Altitude Height "Altitude";
    ClimbLeft Route "Climbing left";
    Average Speed "Average speed";
    Clock Time "Time of day";
    ToTurn Route "Next turn";
    Fastest Speed "Max speed";
    Elapsed Time "Elapsed time";
    LapTime Laps "Lap: time";
    LapDistance Laps "Lap: distance";
    LapSpeed Laps "Lap: average speed";
    LapClimbed Laps "Lap: climbed";
    LastLapTime Laps "Last lap: time";
    Vam Height "Climbing speed";
    Heading Route "Direction";
    TimeToGo Route "Time left";
    TopDistance Climb "Distance to top";
    TopHeight Climb "Climbing to top";
    Temperature Unit "Temperature";
    Sunset Time "Sunset";
    Daylight Time "Daylight left";
    Battery Unit "Battery";
    SpeedGraph Graphs "Graph: speed";
    HeightGraph Graphs "Graph: altitude";
    RouteGraph Graphs "Graph: route ahead";
    Street Route "Next street";
    TopGrade Climb "Gradient to top";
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
    HeartZone Body "Heart rate zone";
    PowerZone Body "Power zone";
    MaxHeart Body "Max heart rate";
    MaxPower Body "Max power";
    Weighted Body "Weighted power";
    Work Body "Work";
    Energy Body "Energy";
    LapHeart Laps "Lap: heart rate";
    LapPower Laps "Lap: power";
    LapCadence Laps "Lap: cadence";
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
            Group::Views => "Map and views",
            Group::Speed => "Speed and distance",
            Group::Time => "Time",
            Group::Height => "Altitude",
            Group::Climb => "Climb",
            Group::Route => "Route and turns",
            Group::Laps => "Laps",
            Group::Body => "Heart and power",
            Group::Graphs => "Graphs",
            Group::Unit => "Other",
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
    /// What takes its place while it has no value.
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
            AvgHeart | HeartZone | LapHeart => Heart,
            AvgPower | PowerZone | Weighted | LapPower => Power,
            LapCadence => Cadence,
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

    /// The zone and how far one is in it; the highest one of power goes on for ever.
    fn zone_now(&self, n: Number, v: u16) -> Option<Value> {
        let (zone, tenth) = n.zone(self.setup.numbers.get(n)?, v);
        Some(Value(format!("{}", zone + 1), tenth.map_or(String::new(), |t| format!("{t}"))))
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
            Figure::Arrival => match self.arrival() {
                Some(t) => (plain(t), "ARRIVAL"),
                // Without the time of day at least how long it takes.
                None => (hours(self.seconds_to_go()? as u32), "TIME LEFT"),
            },
            Figure::Altitude => (up(r.height?), pick("ALT. M", "ALT. FT", u.miles)),
            Figure::ClimbLeft => (up(self.climb_left()?), "TO CLIMB"),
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
            Figure::Elapsed => (took(r.elapsed_ms), "ELAPSED"),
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
            Figure::TimeToGo => (hours(self.seconds_to_go()? as u32), "TIME LEFT"),
            Figure::TopDistance => match self.climb_shown()? {
                (_, c, true, at) => (far((c.to - at).max(0.0)), pick("KM TO TOP", "MI TO TOP", u.miles)),
                (_, c, false, at) if at <= c.from => (far(c.from - at), pick("FOOT KM", "FOOT MI", u.miles)),
                // Behind the rider, who only looks back at it.
                (_, c, false, _) => (far(c.length()), pick("CLIMB KM", "CLIMB MI", u.miles)),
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
            Figure::HeightGraph => (r.height.map_or_else(nothing, up), "ALTITUDE, 20 MIN"),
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
            Figure::HeartZone => (self.zone_now(Number::Heart, r.body.heart?.into())?, "HR ZONE"),
            Figure::PowerZone => (self.zone_now(Number::Power, r.body.watts?)?, "PWR ZONE"),
            Figure::MaxHeart => (whole(r.effort.heart()?.1 as f32), "MAX HEART"),
            Figure::MaxPower => (whole(r.effort.watts()?.1 as f32), "MAX W"),
            Figure::Weighted => (whole(r.weighted.watts()? as f32), "WEIGHTED"),
            Figure::Work => (whole(r.weighted.kilojoules()? as f32), "WORK KJ"),
            // The body turns about a quarter of it into work, so both numbers are the same: see `fit`.
            Figure::Energy => (whole(r.weighted.kilojoules()? as f32), "KCAL"),
            Figure::LapHeart => (whole(r.lap_effort.heart()?.0 as f32), "LAP HEART"),
            Figure::LapPower => (whole(r.lap_effort.watts()?.0 as f32), "LAP W"),
            Figure::LapCadence => (whole(r.lap_effort.cadence()?.0 as f32), "LAP RPM"),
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
            Figure::ToGo => if u.miles { "MI LEFT" } else { "KM LEFT" },
            Figure::Grade => "GRADE %",
            Figure::Arrival => "ARRIVAL",
            Figure::Altitude => "ALTITUDE",
            Figure::ClimbLeft => "TO CLIMB",
            Figure::Average => if u.miles { "AVG MPH" } else { "AVG KM/H" },
            Figure::Clock => "CLOCK",
            Figure::ToTurn => "TO TURN",
            Figure::TimeToGo => "TIME LEFT",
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
            Figure::HeartZone => "HR ZONE",
            Figure::PowerZone => "PWR ZONE",
            Figure::MaxHeart => "MAX HEART",
            Figure::MaxPower => "MAX W",
            Figure::Weighted => "WEIGHTED",
            Figure::Work => "WORK KJ",
            Figure::Energy => "KCAL",
            Figure::LapHeart => "LAP HEART",
            Figure::LapPower => "LAP W",
            Figure::LapCadence => "LAP RPM",
            Figure::TopDistance | Figure::TopHeight | Figure::TopGrade => "CLIMB",
            _ => "",
        }
    }
    /// For the lists: the figure as it reads now.
    pub(crate) fn now_reads(&self, f: Figure) -> String {
        // The map and the graphs show no single value.
        let none = if f.is_view() || f.group() == Group::Graphs { "" } else { "--" };
        self.known(f).map_or(none.into(), |(v, _)| if v.1.is_empty() { v.0 } else { format!("{}{}{}", v.0, if v.0.contains(':') { ":" } else { crate::lang::point() }, v.1) })
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::geo::Pt;
    use crate::nmea::Fix;
    use crate::power::Piece;
    use crate::route::{Cue, Turn};
    use crate::sensors::{Body, Gear};
    use crate::zones::Choice;
    use alloc::vec;

    /// So many metres along a route, after riding there for a minute and a half, with all the sensors there are. From the first
    /// kilometre to the third it goes up at 7 %.
    fn on_the_way(along: f32, miles: bool) -> App<'static> {
        let o = Pt::from_lat_lon(45.0, 6.0);
        let k = o.metres_per_unit();
        let height = |m: f32| 500.0 + (m - 1000.0).clamp(0.0, 2000.0) * 0.07 - (m - 3000.0).max(0.0) * 0.05;
        let points = || (0..250).map(|i| i as f32 * 20.0);
        let cue = |m: u32, turn, road: &str| Cue { point: m / 20, turn, exit: 0, road: road.into() };
        let cues = vec![cue(600, Turn::Left, "Rue Haute"), cue(4000, Turn::Right, "Route du Col"), cue(4980, Turn::Arrive, "")];
        let line = points().map(|m| Pt::new(o.x + (m / k) as i32, o.y)).collect();
        let mut a = App::new(vec![], Some(crate::route::Route::new(String::new(), line, points().map(|m| (height(m) * 10.0) as i32).collect(), cues)));
        a.set_opt(Opt::Record, 1);
        a.set_opt(Opt::Units, miles as u8);
        a.set_opt(Opt::Hours, miles as u8);
        a.zone = Choice::named(true, "Paris");
        for i in 0..=90 {
            let m = (along - (90 - i) as f32 * 5.0).max(0.0);
            a.on_weather(101_325.0 * libm::powf(1.0 - height(m) / 44_330.0, 5.255_88), 21.4);
            let pos = Some(Pt::new(o.x + (m / k) as i32, o.y));
            let speed_mps = if m > 0.0 { 5.0 } else { 0.0 };
            // Until twelve o'clock on the longest day.
            a.on_fix(Fix { pos, speed_mps, course: Some(90.0), sats: 12, hdop: 1.0, alt_m: Some(height(m)), time_s: Some(43_110 + i), day: Some(crate::sun::days(2026, 6, 21)) }, 1000 + i * 1000);
        }
        a.fix.speed_mps = 7.5;
        let r = &mut a.ride;
        (r.metres, r.moving_ms, r.climbed) = (5000.0, 900_000, 100.0);
        r.end_lap().unwrap();
        (r.metres, r.moving_ms, r.climbed, r.fastest, r.elapsed_ms, r.height) = (12_345.0, 3_723_000, 432.1, 15.0, 4_500_000, Some(1234.4));
        r.effort = Default::default();
        r.effort.add(&Body { heart: Some(130), cadence: Some(90), watts: Some(185) });
        r.body = Body { heart: Some(142), cadence: Some(88), watts: Some(215) };
        r.effort.add(&r.body);
        (r.lap_effort, r.weighted) = Default::default();
        r.lap_effort.add(&Body { heart: Some(120), cadence: Some(85), watts: Some(180) });
        r.weighted.add(Some(200), 3000);
        a.setup.numbers.set(Number::Heart, Some(187));
        a.setup.numbers.set(Number::Power, Some(245));
        a.gear = Some(Gear { front: Some(2), rear: 7 });
        a.on_battery(73, false);
        // Ten percent in an hour.
        a.power.history = vec![Piece { at: 1, secs: 3600, from: 90, to: 80, ..Piece::default() }];
        a
    }
    /// Before the climb and shortly before a turn, on it, and between the two.
    pub(crate) fn states(miles: bool) -> [App<'static>; 3] {
        [300.0, 500.0, 1500.0].map(|m| on_the_way(m, miles))
    }
    fn reads(a: &App, f: Figure) -> (String, &'static str) {
        let (_, label) = a.known(f).unwrap_or_else(|| panic!("{} is not known", f.name()));
        (a.now_reads(f), label)
    }

    #[test]
    fn every_field_in_both_kinds_of_units() {
        use Figure::*;
        let [metric, imperial] = [false, true].map(states);
        // 300 metres along the route, 700 before the climb.
        let all = [
            (Speed, "27.0", "KM/H", "16.8", "MPH"),
            (Distance, "12.3", "KM", "7.7", "MILES"),
            (ToGo, "4.7", "KM LEFT", "2.9", "MI LEFT"),
            (Grade, "0.0", "GRADE %", "0.0", "GRADE %"),
            (Climbed, "432", "CLIMBED M", "1418", "CLIMBED FT"),
            (Time, "1:02:03", "RIDING", "1:02:03", "RIDING"),
            (Altitude, "1234", "ALT. M", "4050", "ALT. FT"),
            (ClimbLeft, "140", "TO CLIMB", "459", "TO CLIMB"),
            (Average, "11.9", "AVG KM/H", "7.4", "AVG MPH"),
            (Clock, "14:00", "CLOCK", "2:00", "CLOCK"),
            (ToTurn, "300", "TURN M", "0.2", "TURN MI"),
            (Fastest, "54.0", "MAX KM/H", "33.6", "MAX MPH"),
            (Elapsed, "1:15:00", "ELAPSED", "1:15:00", "ELAPSED"),
            (LapTime, "47:03", "LAP TIME", "47:03", "LAP TIME"),
            (LapDistance, "7.3", "LAP KM", "4.6", "LAP MILES"),
            (LapSpeed, "9.4", "LAP KM/H", "5.8", "LAP MPH"),
            (LapClimbed, "332", "LAP UP M", "1090", "LAP UP FT"),
            (LastLapTime, "15:00", "LAST LAP", "15:00", "LAST LAP"),
            (Vam, "0", "CLIMB M/H", "0", "CLIMB FT/H"),
            (Heading, "90", "EAST", "90", "EAST"),
            (Temperature, "21", "DEGREES C", "71", "DEGREES F"),
            (Battery, "73", "BATTERY %", "73", "BATTERY %"),
            (BatteryLeft, "7:18", "BATT LEFT", "7:18", "BATT LEFT"),
            (SpeedGraph, "27.0", "SPEED, 20 MIN", "16.8", "SPEED, 20 MIN"),
            (HeightGraph, "1234", "ALTITUDE, 20 MIN", "4050", "ALTITUDE, 20 MIN"),
            (RouteGraph, "0.0", "AHEAD", "0.0", "AHEAD"),
            (Street, "Rue Haute", "STREET", "Rue Haute", "STREET"),
            (Heart, "142", "HEART", "142", "HEART"),
            (AvgHeart, "136", "AVG HEART", "136", "AVG HEART"),
            (Cadence, "88", "CADENCE", "88", "CADENCE"),
            (Power, "215", "WATTS", "215", "WATTS"),
            (AvgPower, "200", "AVG W", "200", "AVG W"),
            (HeartGraph, "142", "HEART, 20 MIN", "142", "HEART, 20 MIN"),
            (PowerGraph, "215", "WATTS, 20 MIN", "215", "WATTS, 20 MIN"),
            (Gear, "2-7", "GEAR", "2-7", "GEAR"),
            // 76 % of the highest heart rate, and 88 % of the threshold power.
            (HeartZone, "3.5", "HR ZONE", "3.5", "HR ZONE"),
            (PowerZone, "3.8", "PWR ZONE", "3.8", "PWR ZONE"),
            (MaxHeart, "142", "MAX HEART", "142", "MAX HEART"),
            (MaxPower, "215", "MAX W", "215", "MAX W"),
            (Weighted, "200", "WEIGHTED", "200", "WEIGHTED"),
            (Work, "600", "WORK KJ", "600", "WORK KJ"),
            (Energy, "600", "KCAL", "600", "KCAL"),
            (LapHeart, "120", "LAP HEART", "120", "LAP HEART"),
            (LapPower, "180", "LAP W", "180", "LAP W"),
            (LapCadence, "85", "LAP RPM", "85", "LAP RPM"),
        ];
        let mut wrong = vec![];
        let mut same = |i: usize, f: Figure, value: &str, label, other: &str, its| {
            let (ours, want) = ((reads(&metric[i], f), reads(&imperial[i], f)), ((value.into(), label), (other.into(), its)));
            if ours != want {
                wrong.push((i, f.name(), ours, want));
            }
        };
        for (f, value, label, other, its) in all {
            same(0, f, value, label, other, its);
        }
        // A hundred metres before the turn; and halfway up, where the next one is far.
        for (i, f, value, label, other, its) in [
            (1, ToTurn, "100", "TURN M", "330", "TURN FT"),
            (2, ToTurn, "2.5", "TURN KM", "1.6", "TURN MI"),
            (2, Street, "Route du Col", "STREET", "Route du Col", "STREET"),
            (2, ToGo, "3.5", "KM LEFT", "2.2", "MI LEFT"),
            (2, Grade, "7.0", "GRADE %", "7.0", "GRADE %"),
            (2, RouteGraph, "7.0", "AHEAD", "7.0", "AHEAD"),
            (2, Vam, "1260", "CLIMB M/H", "4134", "CLIMB FT/H"),
        ] {
            same(i, f, value, label, other, its);
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
        // The heights of a route are smoothed, which moves the foot and the top of a climb a little.
        for (i, f, value, near, label, its, unit) in [
            (0, TopDistance, 0.7, 0.13, "FOOT KM", "FOOT MI", 1.609),
            (0, TopHeight, 140.0, 5.0, "M TO TOP", "FT TO TOP", 0.3048),
            (0, TopGrade, 7.0, 0.6, "CLIMB %", "CLIMB %", 1.0),
            (2, ClimbLeft, 105.0, 5.0, "TO CLIMB", "TO CLIMB", 0.3048),
            (2, TopDistance, 1.5, 0.13, "KM TO TOP", "MI TO TOP", 1.609),
            (2, TopHeight, 105.0, 5.0, "M TO TOP", "FT TO TOP", 0.3048),
            (2, TopGrade, 7.0, 0.6, "% TO TOP", "% TO TOP", 1.0),
        ] {
            for (a, label, unit) in [(&metric[i], label, 1.0), (&imperial[i], its, unit)] {
                let (v, l) = reads(a, f);
                assert!(l == label && (v.parse::<f32>().unwrap() * unit - value).abs() <= near, "{} in state {i}: {v} {l}", f.name());
            }
        }
        let minutes = |a, f| {
            let t = reads(a, f).0;
            let (h, m) = t.split_once(':').unwrap();
            h.parse::<u32>().unwrap() * 60 + m.parse::<u32>().unwrap()
        };
        // The sun set at 21:26 there; it is twelve o'clock in Greenwich.
        for (a, clock) in [(&metric[0], 21 * 60 + 26), (&imperial[0], 9 * 60 + 26)] {
            assert!(minutes(a, Sunset).abs_diff(clock) <= 1 && minutes(a, Daylight).abs_diff(7 * 60 + 26) <= 1);
            assert_eq!((reads(a, Sunset).1, reads(a, Daylight).1), ("SUNSET", "DAYLIGHT"));
        }
        // The time of arrival is now and the time that is left.
        for a in &metric {
            let minutes = |f| minutes(a, f);
            assert!((5..60).contains(&minutes(TimeToGo)) && minutes(Arrival) == minutes(Clock) + minutes(TimeToGo));
            assert_eq!((reads(a, Arrival).1, reads(a, TimeToGo).1), ("ARRIVAL", "TIME LEFT"));
        }
        // Nothing was left out, and the others are no figures.
        let seen = all.iter().map(|x| x.0).chain([Arrival, TimeToGo, TopDistance, TopHeight, TopGrade, Sunset, Daylight]);
        let views: Vec<Figure> = Figure::ALL.iter().copied().filter(|f| f.is_view()).collect();
        assert_eq!(seen.count() + views.len(), Figure::ALL.len());
        assert!(views.iter().all(|f| metric[0].known(*f).is_none()));
    }

    #[test]
    fn a_field_without_a_value_shows_something_useful() {
        use Figure::*;
        // Under way without a route, sensors, or a lap that is over.
        let mut a = App::new(vec![], None);
        a.set_opt(Opt::Record, 1);
        for i in 0..30 {
            let from = Pt::from_lat_lon(45.0, 6.0);
            let pos = Some(Pt::new(from.x + (i as f32 * 5.0 / from.metres_per_unit()) as i32, from.y));
            let (time_s, day) = (Some(43_000 + i), Some(20_600));
            a.on_fix(Fix { pos, speed_mps: 5.0, course: Some(90.0), alt_m: Some(700.0), time_s, day, ..Fix::default() }, i * 1000);
        }
        a.on_battery(50, false);
        for (f, instead) in [
            (ToTurn, Distance), (ToGo, Distance), (ClimbLeft, Climbed), (TopHeight, Climbed), (Arrival, Clock), (TimeToGo, Time), (TopDistance, Altitude), (LastLapTime, LapTime),
            (Street, Heading), (RouteGraph, HeightGraph), (BatteryLeft, Battery),
        ] {
            assert!(a.known(f).is_none(), "{}", f.name());
            let shown = a.values(&[f]);
            assert!(shown[0].0 == instead && a.known(instead).is_some_and(|k| (k.0, k.1) == (shown[0].1.clone(), shown[0].2)), "{} shows {:?}", f.name(), shown);
        }
        // What has nothing to stand in for it says what it is, and that it does not know.
        for f in [Heart, Cadence, Power, Gear] {
            let shown = a.values(&[f]);
            assert_eq!((shown[0].0, &shown[0].1), (f, &nothing()), "{}", f.name());
        }
        // Two that would show the same do not.
        let two = a.values(&[ToTurn, ToGo, Distance]);
        assert!(two[0].0 != two[1].0 && two[0].0 != Distance && two[1].0 != Distance && two[2].0 == Distance, "{two:?}");
    }
}
