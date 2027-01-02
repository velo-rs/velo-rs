//! Following a route: where along it the rider is, what the next turn is, and whether they have left it.
//!
//! While on the route only the stretch around the last position is searched, so a route that crosses
//! itself or goes out and back along one road stays on the right leg. The direction of travel breaks
//! ties. Leaving the route takes three bad fixes in a row, and coming back takes two good ones. Riding along it
//! against its direction is noticed after a while: either it is the way back of a route that goes out and back,
//! and that is where the rider is then, or it is the wrong way.
//!
//! A route that ends where it begins (see `round`) needs more care: its end is not reached before one has ridden
//! on it, it may begin where the rider came onto it, and after its end comes the next round.
//!
//! Before a route has been begun, its last part may be the nearest: that of a loop runs past the rider's home, or
//! ends not far from the start. Nobody wants to ride only that, so until then just the first part counts. The end of a loop
//! is its start until somebody sets off, and all of it is still to come. Setting off means going somewhere: the position of
//! somebody who waits at home wanders about, too.
//!
//! Maps, recorded routes and the satellites may each be some metres off. Whoever rides beside the line, always about as far
//! from it, is on the road that it means. Whoever leaves it gets farther and farther away.
use crate::laps::Laps;
use crate::climbs::{steepness, Profile};
use crate::geo::{bearing, closest_on_segment, norm360, turn, Pt};
use crate::round::{begins, begun_at, closed, later, nearly, round, unclear, Round};
use crate::route::{Route, Turn};

/// Metres from the line within which a fix counts as on the route.
const ON_M: f32 = 35.0;
/// Closer than this to come back on, so the state does not flicker at the edge.
const REJOIN_M: f32 = 22.0;
/// A way to somewhere has been looked for while they rode on, by so much at most.
const SET_OFF_M: f32 = 150.0;
const LEAVE_FIXES: u8 = 3;
const REJOIN_FIXES: u8 = 2;
/// Still on the route for whoever rides beside it, and so many fixes until somebody beside it is back on it.
pub(crate) const BESIDE_M: f32 = 50.0;
const BESIDE_FIXES: u8 = 5;
/// So much farther from it than in the last 50 metres is not beside it any more.
const FARTHER_M: f32 = 12.0;
const LATELY_M: f32 = 50.0;
/// Below this speed a GPS heading is noise.
const MOVING_MPS: f32 = 1.5;
const ARRIVE_M: f32 = 20.0;
/// So much farther than the rider rode, the place on the route goes in one step where the line bends beside the road.
const AHEAD_OF_M: f32 = 40.0;
/// So far against the direction of the route is no wandering of the GPS, and so far with it is a new beginning.
const AGAINST_M: f32 = 60.0;
const WITH_M: f32 = 25.0;
/// Of two roads that are not farther from each other than this, no receiver can tell which one it is on.
const ALIKE_M: f32 = 12.0;
/// So far along a route that ends where it begins, it is clear which way round, and from where.
const SURE_M: f32 = 40.0;
/// Whoever leaves so soon after a finished round has not begun another one.
const NO_ROUND_M: f32 = 1000.0;
/// Whoever rides away from a loop for so long, on the road that leads to it, is on the way back from it.
const HOMEWARD_FIXES: u8 = 60;
/// So far along its first part a route has been begun, and all of it counts.
const BEGUN_M: f32 = 80.0;
/// Whoever is so near to the end of a route that they have not been on is there to go to its start.
const END_M: f32 = 200.0;
/// So many fixes one after the other in about the same direction are no wandering of the receiver.
const STEADY_FIXES: u8 = 3;
/// Whoever rides so far along its middle did not want to go to the start. In its first part nothing has been missed.
const ASIDE_M: f32 = 400.0;
const JOINED_M: f32 = 150.0;
/// Whoever has left the route may be on a part of it that they cannot have reached along it yet: it was a short cut
/// if they follow it so far, and only crossed otherwise.
const LEAP_M: f32 = 150.0;
/// Whoever has ridden most of it goes home, perhaps on the road that it began with. That is no new beginning before so far.
const ANEW_M: f32 = 500.0;
/// Whoever has ridden so far by other roads and comes to the end has taken a short cut there. Nearer, it may be a stop at a
/// place that the route passes twice.
const SHORT_CUT_M: f32 = 1000.0;

/// What has happened since the route was left.
#[derive(Clone, Copy)]
struct Left {
    along: f32,
    /// Metres ridden since.
    gone: f32,
    /// Metres ridden along parts that are too far away to be true. The same road may be several of them.
    leapt: f32,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum State {
    /// Not yet on the route.
    Joining,
    On,
    Off,
    Finished,
}

#[derive(Clone, Copy, Debug)]
pub struct Status {
    pub state: State,
    /// Metres from the start of the route, at the matched point.
    pub along: f32,
    /// The matched point on the line.
    pub snapped: Pt,
    /// Metres between the rider and the line.
    pub off_by: f32,
    /// Bearing from the rider to the matched point: the way back when off the route.
    pub way_back: f32,
    /// Direction of the route at the matched point.
    pub heading: f32,
    /// Index of the next cue and the metres to it.
    pub next: Option<(usize, f32)>,
    pub remaining: f32,
    /// Metres of climbing left, if the route has heights.
    pub climb_left: Option<f32>,
    /// Riding along the route the wrong way round.
    pub backwards: bool,
    /// The end was reached before.
    pub arrived: bool,
    /// Metres from the rider to the end, in a straight line.
    pub to_end: f32,
}

struct Match {
    seg: usize,
    t: f32,
    metres: f32,
    cost: f32,
}

/// Where a route is begun that the rider has not been on yet.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Entry {
    /// At the start if it ends near there. A loop that can be begun anywhere: if its first or last part is nearest,
    /// or its start is about as near.
    #[default]
    Best,
    Start,
    Nearest,
}

/// So little of a loop has been ridden that the rider may still want the other way round.
pub(crate) const JUST_BEGUN_M: f32 = 400.0;

pub struct Navigator {
    pub route: Route,
    /// Climbing still to do from each point to the end, in metres.
    climb_after: alloc::vec::Vec<f32>,
    pub profile: Option<Profile>,
    /// How steep the route is at each point; empty without heights.
    pub steep: alloc::vec::Vec<u8>,
    state: State,
    along: f32,
    seg: usize,
    streak: u8,
    last: Option<Status>,
    /// The farthest point since the direction was right, or the nearest since it is wrong.
    turned: f32,
    backwards: bool,
    /// Fixes in a row that would also be on another leg, in the right direction.
    elsewhere: u8,
    /// Where the rider came onto the route first.
    began: Option<f32>,
    arrived: bool,
    /// It ends where it begins. Or about there.
    closed: bool,
    nearly: bool,
    pub round: Option<Round>,
    /// Where the rider set off, which need not be on the route.
    home: Option<Pt>,
    /// Metres ridden along it before it was clear where it begins for this rider; `None` once it is.
    unsure: Option<f32>,
    /// Keep the start and the end as they were drawn.
    pub as_drawn: bool,
    /// Rounds that are over.
    pub rounds: u32,
    /// Fixes in a row that say another round has begun.
    again: u8,
    before: Option<Pt>,
    /// Fixes in a row in which the rider faced the other way.
    away: u8,
    /// Metres ridden along the route in its own direction.
    as_meant: f32,
    /// Goes up when turns, climbs and metres have been counted anew.
    pub renewed: u32,
    pub entry: Entry,
    /// On a way to the start: whatever part of the route comes before that does not count.
    pub to_start: bool,
    /// Metres ridden since such a way has ended. The road may be the last one of the route as well, and until some of
    /// it has been ridden it is the first one that is meant.
    led: Option<f32>,
    /// It ends where it begins, or not far from there, and cannot be begun just anywhere. Or the rider was at its end first.
    whole: bool,
    /// Only so many metres from the start count for now.
    window: Option<f32>,
    /// How far along it one may be. Before it has been begun, nobody is on the road back from a loop, which is the road to it as well.
    reach: f32,
    /// They do go back on that road.
    homeward: bool,
    /// Metres ridden along it while the start was meant, how many of them not on the way there, and how far the start was
    /// away at first.
    aside: f32,
    alone: f32,
    start_was: f32,
    left: Option<Left>,
    /// In which lap of a circuit they are.
    laps: Laps,
    /// The rider is on the way to its start.
    pub guided: bool,
    /// How far from the line the rider has been lately, and whether they ride beside it.
    usual: Option<f32>,
    beside: bool,
    /// Fixes in a row in which the rider went on in about the same direction, and the last of these.
    steady: u8,
    heading: f32,
    /// The place on the route went farther ahead than the rider, past a turn: so many metres they have to ride until it is
    /// certain that they are there.
    leapt: f32,
}

impl Navigator {
    pub fn new(mut route: Route) -> Self {
        // Everything below goes from one point to the next, so there are always two.
        while route.pts.len() < 2 {
            let mut pts = core::mem::take(&mut route.pts);
            pts.push(pts.last().copied().unwrap_or_default());
            route = Route::new(core::mem::take(&mut route.name), pts, alloc::vec![], alloc::vec![]);
        }
        let closed = closed(&route);
        let round = round(&route);
        let nearly = nearly(&route);
        let whole = nearly || closed && round.is_none();
        let mut n = Self {
            route: Route::default(),
            climb_after: alloc::vec![],
            profile: None,
            steep: alloc::vec![],
            state: State::Joining,
            along: 0.0,
            seg: 0,
            streak: 0,
            last: None,
            turned: 0.0,
            backwards: false,
            elsewhere: 0,
            began: None,
            arrived: false,
            closed,
            nearly,
            round,
            home: None,
            unsure: closed.then_some(0.0),
            as_drawn: false,
            rounds: 0,
            again: 0,
            before: None,
            away: 0,
            as_meant: 0.0,
            renewed: 0,
            entry: Entry::default(),
            to_start: false,
            led: None,
            whole,
            window: None,
            reach: f32::MAX,
            homeward: false,
            aside: 0.0,
            alone: 0.0,
            start_was: 0.0,
            left: None,
            laps: Laps::default(),
            guided: false,
            usual: None,
            beside: false,
            steady: 0,
            heading: 0.0,
            leapt: 0.0,
        };
        n.take(route);
        n
    }

    /// Everything that follows from the shape of the route.
    fn take(&mut self, route: Route) {
        self.climb_after = climb_after(&route.ele);
        self.profile = Profile::new(&route);
        self.steep = self.profile.as_ref().map_or(alloc::vec![], |p| route.dist.iter().map(|d| steepness(p.grade(*d))).collect());
        self.route = route;
    }

    /// The place where the ride began, if that was before the route was chosen.
    pub fn set_off(&mut self, home: Pt) {
        self.home = Some(home);
    }
    /// Whether the rider goes round this loop the other way, and hardly ever did it as it was drawn. The first
    /// street may be the last one too, and then both ways look the same at first.
    pub fn other_way_round(&self) -> bool {
        self.backwards && self.round.is_some() && self.as_meant < JUST_BEGUN_M
    }

    /// At the beginning of a loop, riding in the other direction than it was drawn: what the route has next lies behind.
    pub fn facing_away(&self) -> bool {
        self.away >= 3 && self.round.is_some() && self.as_meant < JUST_BEGUN_M
    }

    /// The first part of the route: whoever comes onto it here has not missed anything.
    pub fn first_part(&self) -> f32 {
        (self.route.length() * 0.05).clamp(300.0, 2000.0).min(self.route.length() * 0.3)
    }
    /// Somebody has set off on it, and it is settled where a loop begins for them.
    pub fn begun(&self) -> bool {
        self.unsure.is_none() && self.window.is_none()
    }
    /// Metres from the start of the route to where the rider is on it, also while that of a loop is not settled.
    pub fn place(&self) -> f32 {
        self.along
    }
    /// The route has not been begun, and it is its start that the rider is shown.
    pub fn seeks_start(&self) -> bool {
        self.window.is_some()
    }
    /// The nearest place on all of the route, in metres from its start.
    pub fn nearest(&self, pos: Pt) -> f32 {
        self.along_of(&self.search(pos, None, f32::MIN, f32::MAX, false))
    }
    /// Whether the start is where somebody who is here should be led.
    pub fn from_start(&self, pos: Pt) -> bool {
        match self.entry {
            Entry::Start => return true,
            Entry::Nearest => return false,
            Entry::Best => {}
        }
        // Joined in the middle, all that comes before would be left out. A clean loop can begin where somebody rides on
        // it already; but whoever needs a way there is led to its start.
        if !self.closed || self.whole {
            return self.whole;
        }
        let l = self.route.length();
        let m = self.search(pos, None, f32::MIN, f32::MAX, false);
        let (along, first) = (self.along_of(&m), self.route.pts[0].units_to(pos) * pos.metres_per_unit());
        m.metres > 100.0 || along <= self.first_part() || l - along < l * 0.15 || first <= 2.0 * m.metres + l * 0.05
    }
    /// The way to its start ends here.
    pub fn at_start(&mut self) {
        (self.to_start, self.led, self.as_meant, self.arrived) = (false, Some(0.0), 0.0, false);
        self.began = self.last.map(|l| l.along);
    }
    /// How much of the route counts now, from its start.
    fn watch_window(&mut self, pos: Pt, course: Option<f32>, moved: f32) -> Option<f32> {
        // And a little more, for those who come onto it at the end of that part.
        let part = Some((self.first_part() + ASIDE_M).min(self.route.length() * 0.35));
        if self.to_start {
            return if self.stays_aside(pos, course, moved) { None } else { part };
        }
        if let Some(m) = self.led {
            self.led = Some(m + moved.min(60.0)).filter(|m| *m < ASIDE_M && (self.unsure.is_some() || self.as_meant < BEGUN_M));
            if self.led.is_some() {
                return part;
            }
        }
        if self.as_meant >= BEGUN_M || !(self.whole || self.entry == Entry::Start) || !self.from_start(pos) {
            return None;
        }
        if self.stays_aside(pos, course, moved) { None } else { part }
    }
    fn before_the_way_back(&mut self) -> f32 {
        let begun = self.unsure.is_none() || self.as_meant >= BEGUN_M || self.rounds > 0;
        let Some(o) = self.round.filter(|o| o.from > 0.0 && !begun && !self.homeward) else { return f32::MAX };
        // Unless they keep on going that way.
        self.homeward = self.away >= HOMEWARD_FIXES;
        if self.homeward { f32::MAX } else { o.to }
    }
    /// Whoever rides along the route for a while does not want to begin it at its start, unless they have said so. The way
    /// there may take the same road: but whoever goes there does not leave it, and does not get farther and farther away.
    fn stays_aside(&mut self, pos: Pt, course: Option<f32>, moved: f32) -> bool {
        if self.entry != Entry::Best {
            self.aside = 0.0;
            return false;
        }
        let m = self.search(pos, course, f32::MIN, f32::MAX, false);
        let along = self.along_of(&m);
        let start = self.route.pts[0].units_to(pos) * pos.metres_per_unit();
        let first = along <= self.first_part();
        if m.metres > ON_M {
            (self.aside, self.alone) = (0.0, 0.0);
        } else if along < self.route.length() * 0.85 && (self.to_start || !first) && self.steady >= STEADY_FIXES && !self.against(&m, course) {
            if self.aside == 0.0 {
                self.start_was = start;
            }
            self.aside += moved.min(60.0);
            self.alone += if self.guided { 0.0 } else { moved.min(60.0) };
        }
        let enough = if first { JOINED_M } else { ASIDE_M };
        let stays = self.alone > enough || self.alone > 0.0 && self.aside > enough && start - self.start_was > self.aside * 0.4;
        if stays {
            (self.entry, self.to_start, self.led) = (Entry::Nearest, false, None);
        }
        stays
    }

    /// Where on the route somebody is who has left it.
    fn search_again(&mut self, pos: Pt, course: Option<f32>, moved: f32, to: f32) -> Match {
        let m = self.search(pos, course, f32::MIN, to, false);
        let Some(mut l) = self.left else { return m };
        l.gone += moved;
        let reach = 2.0 * l.gone + 500.0;
        let along = self.along_of(&m);
        // Most of it is done, and this is a part from long ago: it may be on the way home.
        let half = self.route.length() * 0.5;
        let back = self.as_meant > half && l.along - along > half;
        let anew = back && along < self.first_part();
        let near = !back && (along - l.along).abs() <= reach;
        if near || m.metres > ON_M || back && self.against(&m, course) {
            l.leapt = 0.0;
        } else if self.steady >= STEADY_FIXES && self.across(&m, course) < 45.0 {
            l.leapt += moved.min(60.0);
        }
        self.left = Some(l);
        // It may have been left behind what counts.
        let at = l.along.min(to);
        if near || l.leapt >= if anew { ANEW_M } else { LEAP_M } { m } else { self.search(pos, course, at - if back { reach.min(half) } else { reach }, (at + reach).min(to), false) }
    }

    /// Metres of climbing on the whole route, if it has heights.
    pub fn climbing(&self) -> Option<f32> {
        self.climb_after.first().copied()
    }
    /// How much of it is left so many metres along the route.
    pub fn climb_from(&self, along: f32) -> Option<f32> {
        self.climb_after.get(self.route.dist.partition_point(|d| *d < along).min(self.route.dist.len() - 1)).copied()
    }

    pub fn status(&self) -> Option<&Status> {
        self.last.as_ref()
    }

    /// Feeds one GPS fix. `course` is the direction of travel in degrees, `speed` is in m/s.
    /// It was looked for from here, so this is its beginning, even if it leads to where one can turn round and comes past here
    /// again. Then there is no need to wait for two fixes.
    pub fn begin_here(&mut self, pos: Pt) {
        let m = self.search(pos, None, f32::MIN, SET_OFF_M, false);
        if m.metres <= REJOIN_M && self.unsure.is_none() {
            (self.state, self.seg, self.along) = (State::On, m.seg, self.along_of(&m));
        }
        self.update(pos, None, 0.0);
        self.update(pos, None, 0.0);
    }
    pub fn update(&mut self, pos: Pt, course: Option<f32>, speed: f32) -> Status {
        let course = course.filter(|_| speed >= MOVING_MPS);
        self.home.get_or_insert(pos);
        let moved = self.before.replace(pos).map_or(0.0, |b| b.units_to(pos) * pos.metres_per_unit());
        self.steady = match course {
            Some(c) => if self.steady > 0 && turn(self.heading, c).abs() < 60.0 { self.steady.saturating_add(1) } else { 1 },
            None => 0,
        };
        self.heading = course.unwrap_or(self.heading);
        self.window = self.watch_window(pos, course, moved);
        self.reach = self.window.unwrap_or(f32::MAX).min(self.before_the_way_back());
        let to = self.reach;
        let mut m = match self.state {
            // The start and the end lie side by side; which one it is shows on the way.
            State::On if self.unsure.is_some() => {
                // Once moving on the first road from the drawn start, keep that
                // match through GPS drift towards a parallel road near the finish.
                let leaving = self.began.is_some_and(|s| s <= REJOIN_M) && self.along < self.first_part()
                    && self.unsure.is_some_and(|ridden| ridden > 0.0);
                self.search(pos, course, f32::MIN, to, leaving)
            }
            State::On | State::Finished => {
                // Far enough ahead for a tunnel or a few lost fixes, not so far as the next lap.
                // Known to ride against it: then that direction finds the right leg of a hairpin.
                let far = 200.0 + speed * 8.0;
                let (course, back, ahead) = if self.backwards { (course.map(|c| norm360(c + 180.0)), far, 60.0) } else { (course, 60.0, far) };
                self.search(pos, course, self.along - back, self.along + ahead, self.state == State::On)
            }
            State::Joining => self.search(pos, course, f32::MIN, to, false),
            State::Off => self.search_again(pos, course, moved, to),
        };
        if self.state == State::Joining && !self.closed && !self.whole && self.entry == Entry::Best && self.route.length() - self.along_of(&m) < END_M.min(self.route.length() * 0.3) {
            self.whole = true;
            self.window = self.watch_window(pos, course, moved);
            self.reach = self.window.unwrap_or(f32::MAX);
            m = self.search(pos, course, f32::MIN, self.reach, false);
        }
        let to = self.reach;
        self.watch_beside(&m, course, moved);
        match self.state {
            // Also from an end that was not reached by riding there.
            State::On | State::Finished if m.metres > self.width(&m) && (self.state == State::On || !self.arrived) => {
                self.streak += 1;
                if self.streak >= LEAVE_FIXES {
                    self.streak = 0;
                    if self.rounds > 0 && self.along < NO_ROUND_M {
                        m = self.back_to_the_end();
                        self.rounds -= 1;
                    } else {
                        self.state = State::Off;
                        self.left = Some(Left { along: self.along, gone: 0.0, leapt: 0.0 });
                        m = self.search_again(pos, course, moved, to);
                    }
                }
            }
            State::On | State::Finished => self.streak = 0,
            State::Joining | State::Off if m.metres <= REJOIN_M || self.beside && m.metres <= ON_M => {
                self.streak += 1;
                if self.streak >= if m.metres <= REJOIN_M { REJOIN_FIXES } else { BESIDE_FIXES } {
                    self.state = State::On;
                    self.streak = 0;
                }
            }
            State::Joining | State::Off => self.streak = 0,
        }
        if self.state == State::Off && self.along > self.route.length() * 0.5 && self.unsure.is_none() && self.off_the_end(pos) < REJOIN_M && self.short_cut() {
            // By another road, but there.
            m = self.back_to_the_end();
        }
        // Without a course it is as it was.
        if course.is_some() {
            let away = m.metres <= ON_M && self.against(&m, course);
            self.away = if away { self.away.saturating_add(1) } else { 0 };
            if !away && m.metres <= ON_M && self.state == State::On && self.steady >= STEADY_FIXES {
                self.as_meant += moved.min(60.0);
            }
        }
        m = self.watch_direction(m, pos, course);
        m = self.watch_start(m, pos, course, moved);
        m = self.watch_round(m, pos, course, speed);
        m = self.watch_laps(m, pos, course, moved);
        let (a, b) = (self.route.pts[m.seg], self.route.pts[m.seg + 1]);
        let along = self.route.dist[m.seg] + (self.route.dist[m.seg + 1] - self.route.dist[m.seg]) * m.t;
        // A fix too far away to trust must not drag the progress along.
        if matches!(self.state, State::Off | State::Joining) || m.metres <= self.width(&m) {
            self.leapt = match self.state {
                State::On if along - self.along > moved + AHEAD_OF_M && self.turns_between(self.along, along) => (along - self.along - moved).min(LEAP_M),
                State::On | State::Finished => (self.leapt - moved).max(0.0),
                State::Off | State::Joining => 0.0,
            };
            self.along = along;
            self.seg = m.seg;
        }
        let total = self.route.length();
        if self.state == State::On {
            self.began.get_or_insert(self.along);
        }
        if self.state == State::On && total - self.along < ARRIVE_M && self.unsure.is_none() && self.leapt == 0.0 {
            self.state = State::Finished;
            self.arrived = self.ridden();
        } else if self.state == State::Finished && total - self.along > 4.0 * ARRIVE_M && m.metres <= ON_M {
            self.state = State::On;
        }
        let snapped = a.lerp(b, m.t);
        // All of a loop is still to come until it is settled where it begins, and whoever is at its end is at its start.
        let waits = self.unsure.is_some();
        let at_start = waits && total - self.along < self.first_part().max(ASIDE_M).min(total * 0.5);
        let s = Status {
            state: self.state,
            along: if at_start { 0.0 } else { self.along },
            snapped,
            off_by: m.metres,
            way_back: bearing(pos, snapped),
            heading: bearing(a, b),
            next: self.next_cue(),
            remaining: if waits { total } else { (total - self.along).max(0.0) },
            climb_left: self.climb_after.get(if waits { 0 } else { self.seg + 1 }).copied(),
            backwards: self.backwards,
            arrived: self.arrived,
            to_end: self.off_the_end(pos),
        };
        self.last = Some(s);
        s
    }

    fn turns_between(&self, from: f32, to: f32) -> bool {
        self.route.cues.iter().any(|c| c.turn != crate::route::Turn::Arrive && (from..to).contains(&self.route.dist[c.point as usize]))
    }
    /// The place on the route has come nearer to the end than the rider has ridden. Where it winds and the line is beside the
    /// road, that may be a piece of it that is still to come.
    pub(crate) fn leapt(&self) -> bool {
        self.leapt > 0.0
    }
    /// Metres ridden along it since the rider came onto it.
    pub(crate) fn taken(&self) -> f32 {
        self.began.map_or(0.0, |b| self.along - b)
    }
    /// Whether so much of it has been ridden that its end is one, and it was not only begun at the wrong end.
    pub fn ridden(&self) -> bool {
        self.arrived || self.unsure.is_none() && self.began.is_some_and(|b| self.along - b > 200.0f32.min(self.route.length() / 2.0))
    }
    /// Not where they should be, but along another part of it. Whether they follow that one will soon be clear.
    pub fn on_another_part(&self) -> bool {
        self.state == State::Off && self.left.is_some_and(|l| l.leapt > 0.0)
    }
    /// Nearly all of it has been ridden, but its end is not ahead: the rider goes there by another road.
    pub fn comes_home(&self) -> bool {
        self.state == State::Off && self.as_meant > self.route.length() * 0.75
    }
    /// It ends where it begins, so another round may follow.
    pub fn is_loop(&self) -> bool {
        self.closed
    }
    /// Where it begins, if whoever is there again has been round it.
    pub fn door(&self) -> Option<Pt> {
        self.route.pts.first().copied().filter(|_| self.closed || self.nearly)
    }
    /// The rider is as good as at the end, and nobody will come nearer to it.
    pub fn arrive(&mut self) {
        let m = self.back_to_the_end();
        self.last.iter_mut().for_each(|l| (l.state, l.arrived, l.along, l.remaining, l.off_by) = (State::Finished, true, self.along, 0.0, m.metres));
    }

    /// Notices who rides in the direction of the route and does not get farther away from it. Without a course that goes on.
    fn watch_beside(&mut self, m: &Match, course: Option<f32>, moved: f32) {
        let usual = self.usual.unwrap_or(m.metres);
        if course.is_some() {
            self.beside = self.with_it(m, course) && m.metres - usual < FARTHER_M;
        }
        self.usual = Some(usual + (m.metres - usual) * (moved / LATELY_M).min(1.0));
    }
    /// So far from the line it is still the route.
    fn width(&self, m: &Match) -> f32 {
        if self.beside { BESIDE_M } else { ON_M }.max(ON_M + self.beside_the_gap(m))
    }
    /// Whether the end may be reached now, as far as the rider has ridden since they left the route.
    fn short_cut(&self) -> bool {
        self.left.is_none_or(|l| l.gone >= SHORT_CUT_M || self.route.length() - l.along <= 500.0 + 2.0 * l.gone)
    }

    /// The straight line between the ends of a recorded ride is no road, and the road beside it is right.
    fn beside_the_gap(&self, m: &Match) -> f32 {
        let l = self.route.dist[m.seg + 1] - self.route.dist[m.seg];
        if self.renewed > 0 && l > 30.0 && l < 151.0 { l / 2.0 } else { 0.0 }
    }
    fn off_the_end(&self, pos: Pt) -> f32 {
        self.route.pts[self.route.pts.len() - 1].units_to(pos) * pos.metres_per_unit()
    }
    fn back_to_the_end(&mut self) -> Match {
        (self.state, self.arrived, self.along) = (State::Finished, true, self.route.length());
        self.seg = self.route.pts.len() - 2;
        Match { seg: self.seg, t: 1.0, metres: self.last.map_or(0.0, |l| l.off_by), cost: 0.0 }
    }

    /// Once the rider has gone a little way along a route that ends where it begins, it is settled where that is.
    fn watch_start(&mut self, m: Match, pos: Pt, course: Option<f32>, moved: f32) -> Match {
        let Some(ridden) = self.unsure else { return m };
        if self.state != State::On || self.backwards || self.to_start {
            self.unsure = Some(0.0);
            return m;
        }
        // Where the end runs beside the start it may be taken for it: only what was ridden without a jump counts. From the end
        // to the start is no jump, as they are the same place.
        let l = self.route.length();
        let step = libm::remainderf(self.along_of(&m) - self.along, l.max(1.0));
        let jumped = step < -25.0 || step > moved + 25.0;
        // And only what was ridden along it: whoever crosses it at a corner is near to it for a while, too, and some go round in
        // circles until the others are there. But it may also jump while they take a corner.
        let follows = course.is_some() && m.metres <= self.width(&m) && self.steady >= STEADY_FIXES;
        let ridden = if jumped { 0.0 } else if follows { (ridden + step).max(0.0) } else { ridden };
        self.unsure = Some(ridden);
        if !follows {
            return m;
        }
        let along = self.along_of(&m);
        // Where a loop comes past its start once more, or twice along the same street, the two parts of it have to part first.
        let other = |o: Match| o.metres < m.metres + ALIKE_M && libm::remainderf(self.along_of(&o) - along, l).abs() > 150.0;
        let twice = || later(&self.route, along) && self.along_here(pos, course, f32::MAX).any(other);
        if ridden < SURE_M || self.round.is_some() && ridden < ASIDE_M && (unclear(&self.route, self.home, along) || twice()) {
            return m;
        }
        // On the last metres of a road out and back they are on the way to its start, also if a loop follows on it.
        if self.round.filter(|_| !self.as_drawn).is_none_or(|o| along > o.to) && l - along < self.first_part() {
            return m;
        }
        self.unsure = None;
        // The first fixes may have been taken for its end.
        self.began = Some((along - ridden).max(0.0));
        let Some(o) = self.round.filter(|_| !self.as_drawn) else { return m };
        let Some(at) = begins(&self.route, o, self.home, along - ridden, along) else { return m };
        let Some(r) = begun_at(&self.route, o, at) else { return m };
        let all = o.to - o.from;
        self.along = libm::fmodf(along - at.clamp(o.from, o.to) + all, all).min(r.length());
        self.take(r);
        self.round = Some(Round { from: 0.0, to: self.route.length() });
        self.renewed += 1;
        (self.began, self.turned, self.elsewhere) = (Some((self.along - ridden).max(0.0)), self.along, 0);
        self.search(pos, course, self.along - 80.0, self.along + 80.0, false)
    }

    /// After the end of a loop comes its start again, for whoever rides on.
    fn watch_round(&mut self, m: Match, pos: Pt, course: Option<f32>, speed: f32) -> Match {
        // The end may lie behind the rider already, on the road that the loop was reached by.
        let over = self.state == State::Finished || self.arrived && self.state == State::On;
        if !over || !self.closed || course.is_none() {
            self.again = 0;
            return m;
        }
        let n = self.search(pos, course, 0.0, 250.0 + speed * 8.0, false);
        let along = self.along_of(&n);
        let on = along > 30.0 && (n.metres <= REJOIN_M && !self.against(&n, course) || n.metres <= ON_M && self.with_it(&n, course));
        // Towards the end the road may be the same one, in the other direction.
        let same = (along - self.along_of(&m)).abs() < 1.0;
        self.again = if on && (n.metres < m.metres || same || self.against(&m, course)) { self.again + 1 } else { 0 };
        if self.again < 4 {
            return m;
        }
        // Only over the end to the start: that was no round yet.
        self.rounds += u32::from(self.arrived);
        (self.state, self.again, self.turned, self.backwards, self.arrived) = (State::On, 0, along, false, false);
        (self.began, self.streak) = (Some(0.0), 0);
        self.renewed += 1;
        self.laps.forget();
        n
    }

    /// All laps of a circuit are on the same road, so the nearest line is any of them. The way there tells which it is.
    fn watch_laps(&mut self, m: Match, pos: Pt, course: Option<f32>, moved: f32) -> Match {
        if self.unsure.is_some() || self.window.is_some() {
            self.laps.forget();
            return m;
        }
        let there = matches!(self.state, State::On | State::Finished) && m.metres <= ON_M && !self.against(&m, course);
        let along = self.along_of(&m);
        let rather = if !self.laps.known() {
            if !there || course.is_none() {
                return m;
            }
            let alike = self.along_here(pos, course, f32::MAX).filter(|o| o.metres <= REJOIN_M.max(m.metres + ALIKE_M));
            let places: alloc::vec::Vec<f32> = alike.map(|o| self.along_of(&o)).chain([along]).collect();
            self.laps.begin(places.into_iter());
            None
        } else {
            if self.laps.ride(moved) && course.is_some() {
                let mut laps = core::mem::take(&mut self.laps);
                laps.look(self.along_here(pos, course, f32::MAX).map(|o| (self.along_of(&o), o.metres)));
                self.laps = laps;
            }
            // The end of a loop is its start.
            let same = |a: f32| self.closed && a < 150.0 && self.route.length() - along < 150.0;
            self.laps.rather(along).filter(|a| there && !same(*a))
        };
        let Some(a) = rather else { return m };
        let o = self.search(pos, course, a - 60.0, a + 60.0, false);
        if self.state == State::Finished {
            self.state = State::On;
        }
        (self.turned, self.backwards, self.elsewhere) = (self.along_of(&o), false, 0);
        o
    }

    fn along_of(&self, m: &Match) -> f32 {
        self.route.dist[m.seg] + (self.route.dist[m.seg + 1] - self.route.dist[m.seg]) * m.t
    }

    /// How many degrees the rider's way is turned from the road of the route there, whichever way round.
    fn across(&self, m: &Match, course: Option<f32>) -> f32 {
        let a = course.map_or(90.0, |c| turn(c, bearing(self.route.pts[m.seg], self.route.pts[m.seg + 1])).abs());
        a.min(180.0 - a)
    }
    /// Whether the rider clearly goes in the direction of the route there.
    fn with_it(&self, m: &Match, course: Option<f32>) -> bool {
        course.is_some_and(|c| turn(c, bearing(self.route.pts[m.seg], self.route.pts[m.seg + 1])).abs() < 45.0)
    }
    fn against(&self, m: &Match, course: Option<f32>) -> bool {
        course.is_some_and(|c| turn(c, bearing(self.route.pts[m.seg], self.route.pts[m.seg + 1])).abs() > 110.0)
    }

    /// Notices when the rider goes against the route. Returns where on it they are, which may be on another leg.
    fn watch_direction(&mut self, m: Match, pos: Pt, course: Option<f32>) -> Match {
        let along = self.along_of(&m);
        if self.state != State::On || m.metres > ON_M {
            self.elsewhere = 0;
            return m;
        }
        let wrong = self.against(&m, course);
        if self.last.is_none_or(|l| l.state != State::On) {
            // Back on it, perhaps still the same way round.
            (self.turned, self.backwards) = (along, self.backwards && wrong);
        }
        if self.backwards {
            self.turned = self.turned.min(along);
            if along - self.turned > WITH_M {
                (self.turned, self.backwards) = (along, false);
            }
        } else if self.turned - along < AGAINST_M {
            self.turned = self.turned.max(along);
        } else {
            (self.turned, self.backwards) = (along, wrong);
        }
        if self.backwards && wrong {
            // Another stretch of the route on the same road, in this direction.
            // Not just the piece round the next corner, and not for a moment only.
            let nearest = self.along_here(pos, course, self.reach).min_by(|a, b| a.metres.total_cmp(&b.metres));
            let other = nearest.filter(|o| (self.along_of(o) - along).abs() > 150.0);
            self.elsewhere = if other.is_some() { self.elsewhere + 1 } else { 0 };
            // The road for the one direction may run beside that for the other.
            if let Some(o) = other.filter(|o| self.elsewhere >= if o.metres <= REJOIN_M { 4 } else { 10 }) {
                (self.turned, self.backwards, self.elsewhere) = (self.along_of(&o), false, 0);
                // So far from the line is now where the rider rides.
                (self.usual, self.beside) = (Some(o.metres), true);
                return o;
            }
        }
        m
    }

    fn next_cue(&self) -> Option<(usize, f32)> {
        // A cue stays up until its corner is behind the rider, not merely level with them.
        let next = self.route.cues.iter().enumerate().find_map(|(i, c)| {
            let d = self.route.dist[c.point as usize] - self.along;
            (d > -8.0 || c.turn == Turn::Arrive).then_some((i, d.max(0.0)))
        });
        // After the last turn of a loop that nobody has ridden yet comes its first one, and not the finish.
        let last = |x: &(usize, f32)| self.route.cues[x.0].turn == Turn::Arrive;
        if self.unsure.is_none() || !next.as_ref().is_some_and(last) {
            return next;
        }
        let (i, c) = self.route.cues.iter().enumerate().next().filter(|c| c.1.turn != Turn::Arrive)?;
        Some((i, self.route.length() - self.along + self.route.dist[c.point as usize]))
    }

    /// All stretches of it that go where the rider goes, not farther away than the road beside.
    fn along_here(&self, pos: Pt, course: Option<f32>, to: f32) -> impl Iterator<Item = Match> + '_ {
        let (r, mpu) = (&self.route, pos.metres_per_unit());
        (0..r.pts.len() - 1).take_while(move |i| r.dist[*i] <= to).filter_map(move |seg| {
            let (a, b) = (r.pts[seg], r.pts[seg + 1]);
            let (t, u) = closest_on_segment(pos, a, b);
            let metres = u * mpu;
            (metres < BESIDE_M && turn(course?, bearing(a, b)).abs() < 60.0).then_some(Match { seg, t, metres, cost: metres })
        })
    }
    fn search(&self, pos: Pt, course: Option<f32>, from: f32, to: f32, near: bool) -> Match {
        let r = &self.route;
        let mpu = pos.metres_per_unit();
        let first = r.dist.partition_point(|&d| d < from).saturating_sub(1).min(r.pts.len() - 2);
        let mut best = Match { seg: first, t: 0.0, metres: f32::MAX, cost: f32::MAX };
        for seg in first..r.pts.len() - 1 {
            // There is always one, or the rider would be told of a route that is nowhere.
            if seg > first && r.dist[seg] > to {
                break;
            }
            let (a, b) = (r.pts[seg], r.pts[seg + 1]);
            let (t, u) = closest_on_segment(pos, a, b);
            let metres = u * mpu;
            if metres >= best.cost {
                continue;
            }
            let along = r.dist[seg] + (r.dist[seg + 1] - r.dist[seg]) * t;
            // Riding against the line costs up to 40 m. Being far from the last place costs a little, which
            // picks the start over the end of a loop. Once on the route it costs a lot: a later stretch
            // that happens to pass close by must not win until the rider has clearly gone over to it.
            let wrong_way = course.map_or(0.0, |c| (turn(c, bearing(a, b)).abs() - 60.0).max(0.0) / 3.0);
            let jump = (along - self.along).abs();
            // Whoever begins a loop is at its start, or at its end just before that: rather there than in the middle of it,
            // should that run along the same road.
            let middle = self.closed && self.unsure.is_some() && r.length() - jump > 500.0;
            let hop = if near {
                ((jump - 40.0).max(0.0) * 0.15).min(28.0)
            } else if self.began.is_some() && self.unsure.is_none() && self.along - along > 100.0 {
                // Whoever left it comes back farther on, and hardly ever at the start of a loop that they have nearly done.
                if self.closed && self.along - along > r.length() * 0.5 { 40.0 } else { 9.0 }
            } else {
                (jump * 0.02).min(if middle { 7.0 } else { 6.0 })
            };
            let cost = metres + wrong_way + hop + jump * 1e-5;
            if cost < best.cost {
                best = Match { seg, t, metres, cost };
            }
        }
        best
    }
}

/// Metres of climbing from each point to the end. A rise counts once it reaches 5 m, so noise in the
/// heights does not add up to a mountain. Worked out backwards, where the rider's climbs go down.
pub(crate) fn climb_after(ele: &[i32]) -> alloc::vec::Vec<f32> {
    let mut out = alloc::vec![];
    // It is shown and nothing more: without the memory for it, it is as without heights.
    if crate::memory::exactly(&mut out, ele.len()).is_err() {
        return out;
    }
    out.resize(ele.len(), 0.0);
    out.iter_mut().rev().zip(climb_totals(ele)).for_each(|(at, sum)| *at = sum);
    out
}

/// The same running total for a preview, with no distance-sized scratch buffer.
pub(crate) fn climb_totals(ele: &[i32]) -> impl Iterator<Item = f32> + '_ {
    let (mut sum, mut slope) = (0.0, crate::climbs::Slope::default());
    ele.iter().rev().map(move |&height| {
        sum -= slope.go(height as f32 / 10.0, 5.0).min(0.0);
        sum
    })
}

#[cfg(test)]
mod tests;
