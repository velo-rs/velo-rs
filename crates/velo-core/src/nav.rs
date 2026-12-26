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
use crate::climbs::{steepness, Profile};
use crate::geo::{bearing, closest_on_segment, norm360, turn, Pt};
use crate::round::{begins, begun_at, closed, later, nearly, round, unclear, Round};
use crate::route::{Route, Turn};

/// Metres from the line within which a fix counts as on the route.
const ON_M: f32 = 35.0;
/// Closer than this to come back on, so the state does not flicker at the edge.
const REJOIN_M: f32 = 22.0;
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
    /// The rider is on the way to its start.
    pub guided: bool,
    /// How far from the line the rider has been lately, and whether they ride beside it.
    usual: Option<f32>,
    beside: bool,
    /// Fixes in a row in which the rider went on in about the same direction, and the last of these.
    steady: u8,
    heading: f32,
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
            guided: false,
            usual: None,
            beside: false,
            steady: 0,
            heading: 0.0,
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
        let (a, b) = (self.route.pts[m.seg], self.route.pts[m.seg + 1]);
        let along = self.route.dist[m.seg] + (self.route.dist[m.seg + 1] - self.route.dist[m.seg]) * m.t;
        // A fix too far away to trust must not drag the progress along.
        if matches!(self.state, State::Off | State::Joining) || m.metres <= self.width(&m) {
            self.along = along;
            self.seg = m.seg;
        }
        let total = self.route.length();
        if self.state == State::On {
            self.began.get_or_insert(self.along);
        }
        if self.state == State::On && total - self.along < ARRIVE_M && self.unsure.is_none() {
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
        n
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
/// heights does not add up to a mountain. Worked out backwards, where the rider's climbs are drops.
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
    let (mut sum, mut level) = (0.0, ele.last().copied().unwrap_or_default());
    ele.iter().rev().map(move |&height| {
        if height > level {
            level = height;
        } else if level - height >= 50 {
            sum += (level - height) as f32 / 10.0;
            level = height;
        }
        sum
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::route::Cue;
    use alloc::{string::String, vec, vec::Vec};

    /// Points given in metres east and north of a fixed place.
    fn at(e: f32, n: f32) -> Pt {
        let o = Pt::from_lat_lon(45.0, 6.0);
        let k = o.metres_per_unit();
        Pt::new(o.x + (e / k) as i32, o.y - (n / k) as i32)
    }
    fn route(p: &[(f32, f32)], cues: &[(u32, Turn)]) -> Route {
        // Points every ~20 m, like a real track.
        let mut pts = Vec::new();
        let mut index = Vec::new();
        for w in p.windows(2) {
            index.push(pts.len() as u32);
            let n = (libm::hypotf(w[1].0 - w[0].0, w[1].1 - w[0].1) / 20.0).max(1.0) as usize;
            for i in 0..n {
                let t = i as f32 / n as f32;
                pts.push(at(w[0].0 + (w[1].0 - w[0].0) * t, w[0].1 + (w[1].1 - w[0].1) * t));
            }
        }
        index.push(pts.len() as u32);
        pts.push(at(p[p.len() - 1].0, p[p.len() - 1].1));
        let cues = cues.iter().map(|&(i, turn)| Cue { point: index[i as usize], turn, exit: 0, road: String::new() }).collect();
        Route::new("t".into(), pts, vec![], cues)
    }
    /// Rides the corners at 6 m/s with one fix a second and returns every status.
    fn ride(n: &mut Navigator, p: &[(f32, f32)]) -> Vec<Status> {
        let mut out = vec![];
        for w in p.windows(2) {
            let (dx, dy) = (w[1].0 - w[0].0, w[1].1 - w[0].1);
            let len = libm::hypotf(dx, dy);
            let course = crate::geo::bearing_of(dx, -dy);
            let mut d = 0.0;
            while d < len {
                // A few metres of repeatable GPS wander.
                let j = libm::sinf((out.len() as f32) * 1.7) * 4.0;
                out.push(n.update(at(w[0].0 + dx * d / len + j, w[0].1 + dy * d / len - j), Some(course), 6.0));
                d += 6.0;
            }
        }
        out
    }

    /// Seconds in which the rider was not on the route.
    fn lost(s: &[Status]) -> usize {
        s.iter().filter(|s| matches!(s.state, State::Off | State::Joining)).count()
    }

    /// Somebody who waits: the position wanders about, with a speed and a direction now and then.
    fn wait(n: &mut Navigator, at_: (f32, f32), seconds: u32) -> Vec<Status> {
        (0..seconds)
            .map(|i| {
                let (s, c) = crate::geo::sin_cos_deg(i as f32 * 77.0);
                n.update(at(at_.0 + s * 7.0, at_.1 + c * 6.0), Some((i * 131 % 360) as f32), if i % 4 < 2 { 2.0 } else { 0.4 })
            })
            .collect()
    }

    /// Somebody who rides round and round in the car park until the others are there.
    fn circle(n: &mut Navigator, at_: (f32, f32), across: f32, seconds: u32) -> Vec<Status> {
        let v = 3.0;
        (0..seconds)
            .map(|i| {
                let a = v * i as f32 / (across / 2.0) * 57.3;
                let (s, c) = crate::geo::sin_cos_deg(a);
                n.update(at(at_.0 - c * across / 2.0, at_.1 + s * across / 2.0), Some(crate::geo::norm360(a)), v)
            })
            .collect()
    }

    #[test]
    fn nothing_of_a_loop_is_over_before_somebody_sets_off() {
        // As rides are recorded: the end is some metres from the start, or the record goes on past the door.
        for (side, gap) in [(120.0, 0.0), (120.0, 25.0), (400.0, 12.0), (400.0, -30.0), (2000.0, 25.0), (2000.0, -30.0), (2000.0, 90.0)] {
            let ring = [(0.0, 0.0), (0.0, side), (side, side), (side, 0.0), (gap, 0.0)];
            let r = route(&ring, &[(1, Turn::Right), (2, Turn::Right), (3, Turn::Right), (4, Turn::Arrive)]);
            let total = r.length();
            for home in [(0.0, 0.0), (gap, 0.0), (40.0, 8.0), (-25.0, -45.0), (60.0, 0.0)] {
                let mut n = Navigator::new(r.clone());
                let mut s = wait(&mut n, home, 150);
                // To the start, which may be along the last metres of the loop.
                s.extend(ride(&mut n, &[home, (0.0, 0.0)]));
                for s in &s {
                    let last = s.next.is_some_and(|(i, _)| i == 3);
                    assert!(s.state != State::Finished && !s.arrived && !last && s.remaining > total * 0.95 && s.along < 80.0, "{side}, {gap}, from {home:?}: {s:?}");
                }
                // Then all of it, and at the end of it that is said once.
                let s = ride(&mut n, &ring);
                let ends = s.windows(2).filter(|w| w[1].arrived && !w[0].arrived).count();
                // One that was begun a little before its start ends there, and what is left is the next round.
                let over = s.last().unwrap().arrived && n.rounds == 0 || home.0 > 30.0 && n.route.pts[0] != r.pts[0];
                assert!(over && ends == 1, "{side}, {gap}, from {home:?}: {ends} ends, {} rounds, {:?}", n.rounds, s.last());
                assert!(s[..s.len() / 2].iter().all(|s| !s.arrived), "{side}, {gap}, from {home:?}");
            }
        }
    }

    #[test]
    fn going_round_in_circles_until_the_others_are_there_is_no_ride() {
        // A loop, a small one, and a road out and back.
        let (loops, back) = ([400.0, 2000.0].map(|s| vec![(0.0, 0.0), (0.0, s), (s, s), (s, 0.0), (0.0, 0.0)]), vec![(0.0, 0.0), (0.0, 3000.0), (8.0, 3000.0), (8.0, 0.0)]);
        for line in loops.into_iter().chain([back]) {
            let r = route(&line, &[(line.len() as u32 - 1, Turn::Arrive)]);
            let total = r.length();
            for (home, across) in [(0.0, 0.0), (20.0, 5.0), (30.0, -10.0), (-10.0, 20.0)].into_iter().flat_map(|h| [10.0, 25.0, 60.0].map(|d| (h, d))) {
                let mut n = Navigator::new(r.clone());
                for (i, s) in circle(&mut n, home, across, 600).iter().enumerate() {
                    assert!(s.state != State::Finished && !s.arrived && s.remaining > total - 130.0, "{total}: {across} m across at {home:?}, {i} s: {s:?}");
                }
                assert!(!n.begun() || across > 20.0 || n.round.is_none(), "{total}: {across} m across at {home:?}");
                let s = ride(&mut n, &line);
                let half = &s[s.len() / 2];
                assert!((half.remaining - total / 2.0).abs() < 130.0 && !half.arrived, "{total}, {across}, {home:?}: {half:?}");
                assert!(s[s.len() - 25..].iter().any(|s| s.arrived), "{total}, {across}, {home:?}: {:?}", s.last());
            }
        }
    }

    #[test]
    fn whoever_waits_where_the_record_went_to_and_fro_has_not_set_off() {
        // It ends with a round through the yard, so near to each other that the unit cannot tell where in it they are.
        for (deep, wide) in [(26.0, 0.0), (26.0, 6.0), (45.0, 9.0), (12.0, 12.0)] {
            let ring = [(0.0, 0.0), (0.0, 2000.0), (2000.0, 2000.0), (2000.0, 0.0), (0.0, 0.0), (-deep, 0.0), (-deep, -wide), (0.0, -wide)];
            for home in [(0.0, 0.0), (-10.0, -3.0), (-20.0, -5.0), (6.0, -8.0)] {
                let mut n = Navigator::new(route(&ring, &[]));
                let total = n.route.length();
                let s = wait(&mut n, home, 400);
                assert!(s.iter().all(|s| s.state != State::Finished && s.remaining > total - 1.0) && !n.begun(), "{deep}, {wide}, {home:?}: {:?}", s.last());
            }
        }
    }

    #[test]
    fn whoever_joins_the_route_further_on_need_not_go_to_its_start() {
        // Twenty kilometres, which are begun in the first part or behind it.
        let line = [(0.0, 0.0), (0.0, 20_000.0)];
        for (from, within) in [(600.0, 160.0), (1800.0, 420.0)] {
            // Nobody leads them there, or somebody did until they came onto the route. Or they have been there before.
            for (guided, before) in [(false, false), (true, false), (false, true)] {
                let mut n = Navigator::new(route(&line, &[]));
                if before {
                    ride(&mut n, &[(-300.0, 0.0), (0.0, 0.0)]);
                    n.at_start();
                }
                n.to_start = true;
                n.guided = guided;
                ride(&mut n, &[(-900.0, from), (0.0, from)]);
                assert!(n.to_start);
                n.guided = false;
                let mut on = None;
                for y in (0..1000).step_by(6) {
                    let y = y as f32;
                    let s = n.update(at(0.0, from + y), Some(0.0), 6.0);
                    let it_is = !n.to_start && s.state == State::On && !n.seeks_start() && (s.along - from - y).abs() < 30.0;
                    on = if it_is { on.or(Some(y)) } else { None };
                }
                assert!(on.is_some_and(|on| on < within), "{from}, {guided}, {before}: after {on:?} m");
            }
            // Whoever goes to the start along the route itself, as they are told, does want to go there.
            let mut n = Navigator::new(route(&line, &[]));
            (n.to_start, n.guided) = (true, true);
            ride(&mut n, &[(0.0, from + 900.0), (0.0, from)]);
            assert!(n.to_start, "{from}");
        }
    }

    #[test]
    fn a_corner_where_two_parts_of_a_loop_part_does_not_settle_which_it_is() {
        // It comes twice through the same street, sixty metres long, and turns left at its end first and right later.
        let ring = [
            (0.0, 0.0), (0.0, 1500.0), (60.0, 1500.0), (60.0, 3000.0), (-1500.0, 3000.0), (-1500.0, 1500.0), (0.0, 1500.0), (60.0, 1500.0), (60.0, 0.0), (0.0, 0.0),
        ];
        // The receiver is some metres off just at the corner, on the side of the wrong one.
        for (side, way) in [(-1.0, [(60.0, 1500.0), (60.0, 2500.0)]), (1.0, [(60.0, 1500.0), (60.0, 500.0)])] {
            for off in [0.0, 6.0, 10.0] {
                let mut n = Navigator::new(route(&ring, &[]));
                let total = n.route.length();
                for x in (5..=54).step_by(7) {
                    n.update(at(x as f32, 1500.0 + side * off * x as f32 / 54.0), Some(90.0), 6.5);
                }
                n.update(at(60.0, 1500.0 + side * off), Some(90.0), 6.5);
                let s = ride(&mut n, &way);
                assert!(s.iter().all(|s| s.state == State::On), "{side}, {off}: {:?}", s.iter().find(|s| s.state != State::On));
                assert!(n.begun() && (s.last().unwrap().remaining - total + 1000.0).abs() < 90.0, "{side}, {off}: {:?} of {total}", s.last());
            }
        }
    }

    #[test]
    fn a_kink_in_a_street_ridden_both_ways_does_not_make_a_loop_shorter() {
        // From far away along a street with a kink, round a village, and back on the same street.
        let kink = [(6.0, -5.0), (-4.0, 3.0), (-8.0, 9.0), (-10.0, -14.0), (-20.0, -110.0)];
        let village = [(-20.0, -1500.0), (-1500.0, -1500.0), (-1500.0, -4000.0), (1500.0, -4000.0), (1500.0, -1500.0), (-20.0, -1500.0)];
        let back = [(1500.0, 0.0), (5000.0, 0.0), (5000.0, 3000.0)];
        let ring: Vec<_> = [(5000.0, 3000.0), (1500.0, 3000.0), (1500.0, 0.0)].into_iter().chain(kink).chain(village).chain(kink.into_iter().rev()).chain(back).collect();
        let r = route(&ring, &[]);
        // They set off shortly before the kink. Behind it, the way back fits a position that is some metres off better for a moment.
        for (before, e, n_) in (30..=62).step_by(4).flat_map(|b| [9.0, 12.0].map(|e| (b, e))).flat_map(|(b, e)| [-4.0, 0.0, 4.0].map(|n| (b as f32, e, n))) {
            let mut n = Navigator::new(r.clone());
            for i in 0..70 {
                let (m, off) = (i as f32 * 6.5, (i as f32 / 5.0).min(1.0));
                let seg = r.dist.partition_point(|d| *d <= 7994.0 - before + m) - 1;
                let (a, b, part) = (r.pts[seg], r.pts[seg + 1], (7994.0 - before + m - r.dist[seg]) / (r.dist[seg + 1] - r.dist[seg]));
                let (p, k) = (a.lerp(b, part), a.metres_per_unit());
                let s = n.update(Pt::new(p.x + (e * off / k) as i32, p.y - (n_ * off / k) as i32), Some(bearing(a, b)), 6.5);
                assert!(i < 2 || s.remaining > r.length() - m - 130.0 && s.state == State::On, "{before} m before, {e} and {n_} off, after {m} m: {s:?}");
            }
            assert!(n.begun());
        }
    }

    #[test]
    fn a_route_is_always_somewhere() {
        // Out and back. On the way back the rider leaves it for a road beside it, and goes the other way there for a while.
        let line = [(0.0, 0.0), (0.0, 5000.0), (15.0, 5000.0), (15.0, 0.0)];
        let mut n = Navigator::new(route(&line, &[]));
        let mut s = ride(&mut n, &[(0.0, 0.0), (0.0, 5000.0), (15.0, 5000.0), (15.0, 3000.0), (300.0, 3000.0)]);
        s.extend(ride(&mut n, &[(300.0, 3000.0), (300.0, 4200.0), (300.0, 1000.0), (15.0, 1000.0), (15.0, 0.0)]));
        let most = s.iter().map(|s| s.off_by).fold(0.0, f32::max);
        assert!(most < 400.0, "{most} m off");
        assert!(s.last().unwrap().arrived);
        // Also while only its first part counts, for somebody who is far from that.
        let mut n = Navigator::new(route(&[(0.0, 0.0), (0.0, 9000.0), (9000.0, 9000.0), (9000.0, 200.0), (300.0, 200.0)], &[]));
        n.to_start = true;
        let s = ride(&mut n, &[(9000.0, 9000.0), (9000.0, 7000.0), (8000.0, 7000.0)]);
        assert!(s.iter().all(|s| s.off_by < 20_000.0));
    }

    #[test]
    fn the_same_road_ridden_three_times_is_found_again() {
        // North on one road, round a block and north on it again, and once more. The rider leaves out the first round.
        let block = [(0.0, 0.0), (0.0, 1500.0), (800.0, 1500.0), (800.0, 0.0)];
        let mut line: Vec<(f32, f32)> = (0..3).flat_map(|_| block).collect();
        line.extend([(0.0, 0.0), (0.0, 4000.0)]);
        let mut n = Navigator::new(route(&line, &[]));
        ride(&mut n, &[(0.0, 0.0), (0.0, 1200.0), (-300.0, 1200.0), (-300.0, -400.0), (0.0, -400.0)]);
        assert_eq!(n.status().unwrap().state, State::Off);
        // Whichever of the times it is: after a few hundred metres it is this road.
        let s = ride(&mut n, &[(0.0, -400.0), (0.0, 1500.0)]);
        let on = s.iter().position(|s| s.state == State::On).expect("on it") as f32 * 6.0 - 400.0;
        assert!(on < 260.0, "after {on} m");
        assert!(s[(400 + 260) / 6..].iter().all(|s| s.state == State::On && !s.backwards));
    }

    #[test]
    fn the_way_out_beside_the_way_back_is_not_the_wrong_way() {
        // Two lines of a road, 25 m from each other. The rider goes out on the one that it comes back on.
        let line = [(0.0, 0.0), (0.0, 3000.0), (25.0, 3000.0), (25.0, 0.0)];
        let mut n = Navigator::new(route(&line, &[]));
        let s = ride(&mut n, &[(0.0, 0.0), (0.0, 300.0), (24.0, 330.0), (24.0, 2900.0)]);
        let wrong = s.iter().filter(|s| s.backwards).count();
        assert!(wrong < 14, "{wrong} s");
        assert!(!s.last().unwrap().backwards && (s.last().unwrap().along - 2900.0).abs() < 60.0, "{:?}", s.last());
        // Farther from each other, and the rider comes onto the wrong one first.
        for (apart, beside) in [(35.0, 40.0), (40.0, 45.0), (45.0, 45.0)] {
            let line = [(0.0, 0.0), (0.0, 3000.0), (apart, 3000.0), (apart, 0.0)];
            let mut n = Navigator::new(route(&line, &[]));
            ride(&mut n, &[(300.0, 600.0), (beside, 600.0)]);
            let s = ride(&mut n, &[(beside, 600.0), (beside, 2900.0)]);
            let wrong = s.iter().filter(|s| s.backwards || s.state != State::On).count();
            assert!(wrong < 14, "{apart} m apart: {wrong} s");
        }
    }

    /// Who comes to the start of a road out and back over its last metres has not been round it, also if there is a loop at
    /// the end of that road.
    #[test]
    fn over_the_end_to_the_start_is_no_round() {
        let back = vec![(0.0, 0.0), (0.0, 3000.0), (8.0, 3000.0), (8.0, 0.0)];
        let and_round = vec![(0.0, 0.0), (0.0, 1000.0), (0.0, 2000.0), (1500.0, 2000.0), (1500.0, 1000.0), (8.0, 1000.0), (8.0, 0.0)];
        for (line, from) in [&back, &and_round].into_iter().flat_map(|l| [60.0, 250.0, 420.0, 500.0].map(|f| (l, f))) {
            let r = route(line, &[]);
            let total = r.length();
            let mut n = Navigator::new(r);
            let s = ride(&mut n, &[(8.0, from), (8.0, 0.0), (0.0, 0.0), (0.0, 700.0), (400.0, 700.0)]);
            assert!(s.iter().all(|s| s.state != State::Finished && !s.arrived && s.remaining > total - 720.0), "{total}, {from}");
            assert!(n.rounds == 0 && s.last().unwrap().state == State::Off, "{total}, {from}: {:?}", s.last());
        }
    }

    #[test]
    fn home_over_the_first_road_is_no_new_beginning() {
        // Most of a loop, and then a short cut to the road that it began with, and home on that.
        for (long, wide, across) in [(8000.0, 1500.0, 400.0), (8000.0, 1500.0, 900.0), (3000.0, 3000.0, 400.0)] {
            let ring = [(0.0, 0.0), (0.0, long), (wide, long), (wide, 0.0), (0.0, 0.0)];
            let mut n = Navigator::new(route(&ring, &[]));
            ride(&mut n, &[(0.0, 0.0), (0.0, long), (wide, long), (wide, across)]);
            assert!(!n.comes_home(), "still on it");
            let s = ride(&mut n, &[(wide, across), (0.0, across), (0.0, 60.0)]);
            assert!(s[10..].iter().all(|s| s.state == State::Off && !s.arrived && !s.backwards), "{long}: {:?}", s.last());
            assert!(n.comes_home());
            // Whoever goes the other way there, and goes on, does begin it once more. Behind its first part that is clear.
            let mut n = Navigator::new(route(&ring, &[]));
            ride(&mut n, &[(0.0, 0.0), (0.0, long), (wide, long), (wide, 400.0), (0.0, 400.0)]);
            let s = ride(&mut n, &[(0.0, 400.0), (0.0, 1400.0)]);
            let on = s.iter().position(|s| s.state == State::On).expect("on it") as f32 * 6.0;
            assert!((180.0..600.0).contains(&on) && s.last().unwrap().along < 1500.0, "{long}, after {on} m: {:?}", s.last());
        }
    }

    #[test]
    fn a_line_beside_the_road_is_still_the_road() {
        let line = [(0.0, 0.0), (0.0, 2000.0), (2000.0, 2000.0)];
        for by in [-40.0, -30.0, 30.0, 40.0] {
            // They are beside it all the way, on either side.
            let mut n = Navigator::new(route(&line, &[(1, Turn::Right)]));
            let s = ride(&mut n, &[(by, 0.0), (by, 2000.0 - by), (2000.0, 2000.0 - by)]);
            // Coming onto it from so far away takes longer; that it was begun is clear by then.
            assert!(lost(&s) <= if by.abs() < 35.0 { 6 } else { s.len() }, "{by}: {}", lost(&s));
            // Or get there little by little.
            let mut n = Navigator::new(route(&line, &[(1, Turn::Right)]));
            let s = ride(&mut n, &[(0.0, 0.0), (by, 600.0), (by, 1960.0)]);
            assert!(lost(&s) <= 1, "{by}: {}", lost(&s));
            assert!(s.last().unwrap().next.is_some_and(|(i, d)| i == 0 && d < 60.0), "the turn is told");
        }
        // Another round of a loop is begun beside it, too.
        let ring = [(0.0, 0.0), (0.0, 1500.0), (1500.0, 1500.0), (1500.0, 0.0), (0.0, 0.0)];
        let mut n = Navigator::new(route(&ring, &[]));
        ride(&mut n, &[(0.0, 0.0), (0.0, 1500.0), (1500.0, 1500.0), (1500.0, 0.0), (0.0, 0.0), (-28.0, 50.0), (-28.0, 300.0)]);
        assert_eq!(n.rounds, 1);
    }

    #[test]
    fn a_wrong_road_is_noticed_wherever_it_leads() {
        let line = [(0.0, 0.0), (0.0, 3000.0)];
        // At a fork the way apart is short, and long where the roads hardly part.
        for (degrees, within) in [(90.0, 60.0), (45.0, 60.0), (20.0, 70.0), (10.0, 80.0), (5.0, 80.0)] {
            let (e, n) = crate::geo::sin_cos_deg(degrees);
            let mut nav = Navigator::new(route(&line, &[]));
            ride(&mut nav, &[(0.0, 0.0), (0.0, 1000.0)]);
            let s = ride(&mut nav, &[(0.0, 1000.0), (e * 1500.0, 1000.0 + n * 1500.0)]);
            let i = s.iter().position(|s| s.state == State::Off).unwrap();
            assert!(s[i].off_by < within, "{degrees} degrees: {} m", s[i].off_by);
        }
        // The next street, which runs beside it: noticed on the way there, and not taken for it afterwards.
        let mut nav = Navigator::new(route(&line, &[]));
        ride(&mut nav, &[(0.0, 0.0), (0.0, 1000.0)]);
        let s = ride(&mut nav, &[(0.0, 1000.0), (60.0, 1000.0), (60.0, 1800.0)]);
        assert!(s[14..].iter().all(|s| s.state == State::Off));
    }

    #[test]
    fn whoever_only_begins_beside_the_end_has_not_ridden_it() {
        // The start of a loop is also its end, and the first position is a little before it.
        let ring = [(0.0, 0.0), (0.0, 1500.0), (1500.0, 1500.0), (1500.0, 0.0), (0.0, 0.0)];
        let mut n = Navigator::new(route(&ring, &[]));
        ride(&mut n, &[(25.0, 0.0), (0.0, 0.0), (0.0, 900.0)]);
        assert!(n.ridden() && !n.status().unwrap().arrived);
        let s = ride(&mut n, &[(0.0, 900.0), (0.0, 1500.0), (1500.0, 1500.0), (1500.0, 0.0), (0.0, 0.0)]);
        assert!(s.last().unwrap().arrived);
        // A route from one place to another that is met at its end.
        let mut n = Navigator::new(route(&[(0.0, 0.0), (0.0, 3000.0)], &[]));
        let s = ride(&mut n, &[(0.0, 2950.0), (0.0, 3000.0), (0.0, 3100.0)]);
        assert!(!n.ridden() && s.iter().all(|s| !s.arrived));
    }

    #[test]
    fn counts_down_to_the_turn_then_moves_on() {
        let line = [(0.0, 0.0), (0.0, 600.0), (500.0, 600.0)];
        let mut n = Navigator::new(route(&line, &[(1, Turn::Right), (2, Turn::Arrive)]));
        let s = ride(&mut n, &line);
        assert!(s[5..].iter().all(|s| s.state == State::On || s.state == State::Finished));
        let (i, d) = s[50].next.unwrap();
        assert!(i == 0 && (d - 300.0).abs() < 10.0, "{i} {d}");
        assert_eq!(s[110].next.unwrap().0, 1);
        assert_eq!(s.last().unwrap().state, State::Finished);
        assert!(s.windows(2).all(|w| w[1].along > w[0].along - 10.0));
    }

    #[test]
    fn out_and_back_stays_on_the_right_leg() {
        let line = [(0.0, 0.0), (0.0, 1000.0), (4.0, 1000.0), (4.0, 0.0)];
        let mut n = Navigator::new(route(&line, &[(3, Turn::Arrive)]));
        let s = ride(&mut n, &line);
        for (k, st) in s.iter().enumerate().skip(4) {
            assert!((st.along - k as f32 * 6.0).abs() < 40.0, "fix {k}: {}", st.along);
        }
    }

    #[test]
    fn crossing_itself_does_not_jump() {
        let line = [(0.0, 0.0), (800.0, 0.0), (800.0, 400.0), (400.0, 400.0), (400.0, -400.0)];
        let mut n = Navigator::new(route(&line, &[]));
        let s = ride(&mut n, &line);
        for (k, st) in s.iter().enumerate().skip(4) {
            assert!((st.along - k as f32 * 6.0).abs() < 40.0, "fix {k}: {}", st.along);
        }
    }

    #[test]
    fn hairpins_are_not_cut_short() {
        // Two legs 24 m apart, joined 200 m further on, with GPS that wanders towards the other leg.
        let line = [(0.0, 0.0), (0.0, 400.0), (24.0, 400.0), (24.0, 0.0)];
        let mut n = Navigator::new(route(&line, &[]));
        ride(&mut n, &[(0.0, 0.0), (0.0, 280.0)]);
        let before = n.status().unwrap().along;
        for i in 1..6 {
            // No heading, as when crawling uphill.
            let s = n.update(at(15.0, 280.0 + i as f32 * 1.2), None, 1.2);
            assert!(s.along - before < 30.0, "{}", s.along - before);
        }
    }

    #[test]
    fn crossing_the_last_part_of_a_loop_is_not_the_end_of_it() {
        let line = [(0.0, 0.0), (0.0, 2000.0), (2000.0, 2000.0), (2000.0, 1000.0), (300.0, 1000.0), (300.0, -100.0), (0.0, -100.0), (0.0, 0.0)];
        // A wrong turn soon after the start, over the last part, and back.
        let mut n = Navigator::new(route(&line, &[(7, Turn::Arrive)]));
        ride(&mut n, &[(0.0, 0.0), (0.0, 250.0)]);
        let s = ride(&mut n, &[(0.0, 250.0), (700.0, 250.0), (0.0, 250.0), (0.0, 900.0)]);
        assert!(s.iter().all(|s| s.remaining > 7000.0 && !s.arrived && s.state != State::Finished), "{:?}", s.iter().map(|s| s.remaining as i32).min());
        let end = s.last().unwrap();
        assert!(end.state == State::On && (end.along - 900.0).abs() < 20.0, "{end:?}");
        // Somebody else has had enough and rides home along it.
        let mut n = Navigator::new(route(&line, &[(7, Turn::Arrive)]));
        ride(&mut n, &[(0.0, 0.0), (0.0, 250.0), (300.0, 250.0)]);
        let s = ride(&mut n, &[(300.0, 250.0), (300.0, -100.0), (0.0, -100.0), (0.0, 0.0)]);
        let found = s.iter().position(|s| s.state == State::On).unwrap();
        assert!((20..35).contains(&found) && s[found].remaining < 650.0, "{found} {}", s[found].remaining);
        assert_eq!(s.last().unwrap().state, State::Finished);
    }

    #[test]
    fn a_real_short_cut_is_accepted() {
        let line = [(0.0, 0.0), (0.0, 200.0), (150.0, 200.0), (150.0, 0.0), (400.0, 0.0)];
        let mut n = Navigator::new(route(&line, &[]));
        let s = ride(&mut n, &[(0.0, 0.0), (0.0, 60.0), (150.0, 60.0), (150.0, 0.0), (300.0, 0.0)]);
        assert!(s.last().unwrap().state == State::On && s.last().unwrap().along > 650.0, "{:?}", s.last());
    }

    #[test]
    fn the_wrong_way_round_is_noticed() {
        let line = [(0.0, 0.0), (0.0, 1500.0)];
        let mut n = Navigator::new(route(&line, &[(1, Turn::Arrive)]));
        assert!(ride(&mut n, &[(0.0, 300.0), (0.0, 900.0)]).iter().all(|s| !s.backwards));
        let s = ride(&mut n, &[(0.0, 900.0), (0.0, 500.0)]);
        assert!(!s[8].backwards && s[14..].iter().all(|s| s.backwards && s.state == State::On));
        assert!((s.last().unwrap().along - 505.0).abs() < 15.0);
        let s = ride(&mut n, &[(0.0, 500.0), (0.0, 1500.0)]);
        assert!(s[8..].iter().all(|s| !s.backwards), "turned round again");
        // Home by the same road after the end: nothing to say, it was reached.
        assert!(s.last().unwrap().arrived);
        assert!(ride(&mut n, &[(0.0, 1500.0), (0.0, 700.0)]).iter().all(|s| s.arrived));
        // Begun near the end, but not there.
        let mut n = Navigator::new(route(&line, &[(1, Turn::Arrive)]));
        let s = ride(&mut n, &[(0.0, 1200.0), (0.0, 500.0)]);
        assert!(s[40..].iter().all(|s| s.backwards && !s.arrived));
        // Whoever turns round at the end would only be there again: it is the start that they need.
        let mut n = Navigator::new(route(&line, &[(1, Turn::Arrive)]));
        let s = ride(&mut n, &[(0.0, 1500.0), (0.0, 800.0)]);
        assert!(n.seeks_start() && s.iter().all(|s| s.state == State::Joining && !s.backwards && s.remaining > 700.0));
        let s = ride(&mut n, &[(0.0, 800.0), (0.0, 0.0), (0.0, 1500.0)]);
        assert!(s.last().unwrap().arrived && s.iter().filter(|s| s.arrived).count() < 8);
        // Standing about at the start is no direction.
        let mut n = Navigator::new(route(&line, &[]));
        for i in 0..200 {
            let s = n.update(at(0.0, 80.0 * ((i % 7) as f32 / 7.0)), None, 0.4);
            assert!(!s.backwards);
        }
    }

    #[test]
    fn turning_back_early_on_a_route_out_and_back_is_the_way_back() {
        let line = [(0.0, 0.0), (0.0, 3000.0), (0.0, 0.0)];
        let mut n = Navigator::new(route(&line, &[(2, Turn::Arrive)]));
        ride(&mut n, &[(0.0, 0.0), (0.0, 1200.0)]);
        let s = ride(&mut n, &[(0.0, 1200.0), (0.0, 0.0)]);
        assert!(s[20..].iter().all(|s| !s.backwards));
        let k = &s[60];
        assert!((k.along - (4800.0 + 360.0)).abs() < 40.0, "{}", k.along);
        assert_eq!(s.last().unwrap().state, State::Finished);
        // And only turned round for a moment: out again.
        let mut n = Navigator::new(route(&line, &[(2, Turn::Arrive)]));
        ride(&mut n, &[(0.0, 0.0), (0.0, 1200.0), (0.0, 1000.0)]);
        let s = ride(&mut n, &[(0.0, 1000.0), (0.0, 2000.0)]);
        assert!((s.last().unwrap().along - 1995.0).abs() < 40.0, "{}", s.last().unwrap().along);
    }

    #[test]
    fn a_loop_starts_at_the_start() {
        let line = [(0.0, 0.0), (500.0, 0.0), (500.0, 500.0), (0.0, 500.0), (0.0, 0.0)];
        let mut n = Navigator::new(route(&line, &[]));
        n.update(at(0.0, 0.0), None, 0.0);
        let s = n.update(at(1.0, 1.0), None, 0.0);
        assert!(s.state == State::On && s.along < 20.0, "{s:?}");
    }

    #[test]
    fn a_loop_joined_just_before_its_start_is_not_taken_for_its_middle() {
        // The road past the start is ridden three times in the same direction: first, in the middle and last.
        let line = [
            (0.0, 0.0), (0.0, 200.0), (2000.0, 200.0), (2000.0, -200.0), (0.0, -200.0), (0.0, 200.0),
            (-600.0, 200.0), (-600.0, -200.0), (0.0, -200.0), (0.0, 0.0),
        ];
        let mut n = Navigator::new(route(&line, &[]));
        for _ in 0..10 {
            n.update(at(1.0, -40.0), None, 0.0);
        }
        let s = ride(&mut n, &[(0.0, -40.0), (0.0, 200.0), (2000.0, 200.0), (2000.0, -200.0)]);
        // Once it is clear where they are, the metres to go only get fewer.
        assert!(s[20..].iter().all(|s| s.state == State::On && !s.backwards), "{:?}", s[20..].iter().find(|s| s.state != State::On));
        assert!(s[20..].windows(2).all(|w| (w[0].remaining - w[1].remaining).abs() < 60.0));
        let left = n.route.length() - 2640.0;
        assert!((s.last().unwrap().remaining - left).abs() < 60.0, "{} of {left}", s.last().unwrap().remaining);
    }

    #[test]
    fn leaving_and_rejoining() {
        let line = [(0.0, 0.0), (0.0, 2000.0)];
        let mut n = Navigator::new(route(&line, &[]));
        ride(&mut n, &[(0.0, 0.0), (0.0, 500.0)]);
        let off = ride(&mut n, &[(0.0, 500.0), (300.0, 500.0)]);
        let last = off.last().unwrap();
        assert_eq!(last.state, State::Off);
        assert!((last.off_by - 295.0).abs() < 15.0, "{}", last.off_by);
        assert!((last.way_back - 270.0).abs() < 5.0, "{}", last.way_back);
        ride(&mut n, &[(300.0, 500.0), (300.0, 900.0), (0.0, 900.0)]);
        let s = ride(&mut n, &[(0.0, 900.0), (0.0, 1100.0)]);
        assert!(s.last().unwrap().state == State::On && s.last().unwrap().along > 1050.0);
    }

    #[test]
    fn one_wild_fix_changes_nothing() {
        let line = [(0.0, 0.0), (0.0, 2000.0)];
        let mut n = Navigator::new(route(&line, &[]));
        let before = *ride(&mut n, &[(0.0, 0.0), (0.0, 600.0)]).last().unwrap();
        let s = n.update(at(180.0, 640.0), Some(0.0), 6.0);
        assert_eq!((s.state, s.along), (State::On, before.along));
    }

    #[test]
    fn climb_left_ignores_small_bumps() {
        let up: Vec<i32> = (0..=100).map(|i| 1000 + i * 10 + (i % 3) * 5).collect();
        let c = climb_after(&up);
        assert!((c[0] - 100.0).abs() < 6.0, "{}", c[0]);
        assert_eq!(c[100], 0.0);
        assert_eq!(climb_after(&[1000, 1020, 1000, 1020, 1000])[0], 0.0);
        let hill: Vec<i32> = [0, 500, 1000, 500, 0, 500, 1000].into();
        assert_eq!(climb_after(&hill)[0], 200.0);
        assert_eq!(climb_after(&hill)[3], 100.0);
    }

    #[test]
    fn nobody_begins_a_loop_on_the_road_back_from_it() {
        // Two kilometres to a square, round it, and back on the same road.
        let r = || route(&[(0.0, 0.0), (0.0, 2000.0), (1000.0, 2000.0), (1000.0, 3000.0), (0.0, 3000.0), (0.0, 2000.0), (0.0, 0.0)], &[]);
        let l = r().length();
        // From a side road onto it, first the wrong way and then back.
        let mut n = Navigator::new(r());
        let s = ride(&mut n, &[(-300.0, 1200.0), (0.0, 1200.0), (0.0, 1000.0)]);
        assert!(s.iter().all(|s| s.along < 2100.0) && n.facing_away(), "{:?}", s.last());
        let s = ride(&mut n, &[(0.0, 1000.0), (0.0, 2000.0), (1000.0, 2000.0), (1000.0, 3000.0), (0.0, 3000.0), (0.0, 2000.0), (0.0, 300.0)]);
        assert!(s.iter().all(|s| !s.arrived) && s.last().unwrap().remaining < 400.0, "{:?}", s.last());
        let s = ride(&mut n, &[(0.0, 300.0), (0.0, 0.0)]);
        assert!(s.last().unwrap().arrived);
        // Whoever keeps on going that way is on the way home.
        let mut n = Navigator::new(r());
        let s = ride(&mut n, &[(-300.0, 1200.0), (0.0, 1200.0), (0.0, 600.0)]);
        assert!((s.last().unwrap().along - (l - 600.0)).abs() < 40.0, "{:?}", s.last());
    }
}
