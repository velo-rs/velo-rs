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
//! ends not far from the start. Nobody wants to ride only that, so until then just the first part counts.
//!
//! Maps, recorded routes and the satellites may each be some metres off. Whoever rides beside the line, always about as far
//! from it, is on the road that it means. Whoever leaves it gets farther and farther away.
use crate::climbs::{steepness, Profile};
use crate::geo::{bearing, closest_on_segment, norm360, turn, Pt};
use crate::round::{begins, begun_at, closed, nearly, round, unclear, Round};
use crate::route::{Route, Turn};

/// Metres from the line within which a fix counts as on the route.
const ON_M: f32 = 35.0;
/// Closer than this to come back on, so the state does not flicker at the edge.
const REJOIN_M: f32 = 22.0;
const LEAVE_FIXES: u8 = 3;
const REJOIN_FIXES: u8 = 2;
/// Still on the route for whoever rides beside it, and so many fixes until somebody beside it is back on it.
const BESIDE_M: f32 = 50.0;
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
/// So far along a route that ends where it begins, it is clear which way round, and from where.
const SURE_M: f32 = 40.0;
/// Whoever leaves so soon after a finished round has not begun another one.
const NO_ROUND_M: f32 = 1000.0;
/// Whoever rides away from a loop for so long, on the road that leads to it, is on the way back from it.
const HOMEWARD_FIXES: u8 = 60;
/// So far along its first part a route has been begun, and all of it counts.
const BEGUN_M: f32 = 80.0;
/// Whoever rides so far along its middle did not want to go to the start.
const ASIDE_M: f32 = 400.0;
/// Whoever has left the route may be on a part of it that they cannot have reached along it yet: it was a short cut
/// if they follow it so far, and only crossed otherwise.
const LEAP_M: f32 = 150.0;
/// Whoever has ridden so far by other roads and comes to the end has taken a short cut there. Nearer, it may be a stop at a
/// place that the route passes twice.
const SHORT_CUT_M: f32 = 1000.0;

/// What has happened since the route was left.
#[derive(Clone, Copy)]
struct Left {
    along: f32,
    /// Metres ridden since.
    gone: f32,
    /// On a part too far away to be true: where they came onto it, and where they are now.
    leapt: Option<(f32, f32)>,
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
const JUST_BEGUN_M: f32 = 400.0;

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
    /// It ends where it begins.
    closed: bool,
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
    /// It ends where it begins, or not far from there, and cannot be begun just anywhere.
    whole: bool,
    /// Only so many metres from the start count for now.
    window: Option<f32>,
    /// How far along it one may be. Before it has been begun, nobody is on the road back from a loop, which is the road to it as well.
    reach: f32,
    /// They do go back on that road.
    homeward: bool,
    /// Metres ridden along the middle of it while the start was meant, and not because a way leads there.
    aside: f32,
    left: Option<Left>,
    pub guided: bool,
    /// How far from the line the rider has been lately, and whether they ride beside it.
    usual: Option<f32>,
    beside: bool,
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
        let whole = nearly(&route) || closed && round.is_none();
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
            left: None,
            guided: false,
            usual: None,
            beside: false,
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
        (self.route.length() * 0.05).clamp(300.0, 2000.0)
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
        let part = Some(self.first_part() + ASIDE_M);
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
    /// Whoever rides along the middle of the route for a while does not want to begin it at its start, unless they
    /// have said so.
    fn stays_aside(&mut self, pos: Pt, course: Option<f32>, moved: f32) -> bool {
        if self.entry != Entry::Best || self.guided {
            self.aside = 0.0;
            return false;
        }
        let m = self.search(pos, course, f32::MIN, f32::MAX, false);
        let along = self.along_of(&m);
        let middle = along > self.first_part() && along < self.route.length() * 0.85;
        if middle && course.is_some() && m.metres <= ON_M && !self.against(&m, course) {
            self.aside += moved.min(60.0);
        } else if m.metres > ON_M {
            self.aside = 0.0;
        }
        if self.aside > ASIDE_M {
            (self.entry, self.to_start) = (Entry::Nearest, false);
        }
        self.aside > ASIDE_M
    }

    /// Where on the route somebody is who has left it.
    fn search_again(&mut self, pos: Pt, course: Option<f32>, moved: f32, to: f32) -> Match {
        let m = self.search(pos, course, f32::MIN, to, false);
        let Some(mut l) = self.left else { return m };
        l.gone += moved;
        let reach = 2.0 * l.gone + 500.0;
        let along = self.along_of(&m);
        let near = (along - l.along).abs() <= reach;
        l.leapt = match l.leapt {
            _ if near || m.metres > ON_M => None,
            Some((from, now)) if (along - now).abs() < moved + 60.0 => Some((from, along)),
            _ => Some((along, along)),
        };
        self.left = Some(l);
        if near || l.leapt.is_some_and(|(from, now)| (now - from).abs() >= LEAP_M) { m } else { self.search(pos, course, l.along - reach, (l.along + reach).min(to), false) }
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
        self.watch_beside(&m, course, moved);
        match self.state {
            State::On if m.metres > self.width(&m) => {
                self.streak += 1;
                if self.streak >= LEAVE_FIXES {
                    self.streak = 0;
                    if self.rounds > 0 && self.along < NO_ROUND_M {
                        m = self.back_to_the_end();
                    } else {
                        self.state = State::Off;
                        self.left = Some(Left { along: self.along, gone: 0.0, leapt: None });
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
            if !away && m.metres <= ON_M && self.state == State::On {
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
        let s = Status {
            state: self.state,
            along: self.along,
            snapped,
            off_by: m.metres,
            way_back: bearing(pos, snapped),
            heading: bearing(a, b),
            next: self.next_cue(),
            remaining: (total - self.along).max(0.0),
            climb_left: self.climb_after.get(self.seg + 1).copied(),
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
    /// It ends where it begins, so another round may follow.
    pub fn is_loop(&self) -> bool {
        self.closed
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
        if course.is_none() || m.metres > ON_M || self.against(&m, course) {
            return m;
        }
        // Where the end runs beside the start it may be taken for it: only what was ridden without a jump counts.
        // From the end to the start is no jump, as they are the same place.
        let l = self.route.length();
        let step = libm::remainderf(self.along_of(&m) - self.along, l.max(1.0));
        let jumped = step < -25.0 || step > moved + 60.0;
        let ridden = if jumped { 0.0 } else { ridden + moved.min(60.0) };
        self.unsure = Some(ridden);
        let along = self.along_of(&m);
        // Where a loop comes past its start once more, the two parts of it have to part first.
        if ridden < SURE_M || self.round.is_some() && ridden < ASIDE_M && unclear(&self.route, self.home, along) {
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
        (self.state, self.again, self.turned, self.backwards, self.arrived) = (State::On, 0, along, false, false);
        (self.began, self.streak) = (Some(0.0), 0);
        self.rounds += 1;
        self.renewed += 1;
        n
    }

    fn along_of(&self, m: &Match) -> f32 {
        self.route.dist[m.seg] + (self.route.dist[m.seg + 1] - self.route.dist[m.seg]) * m.t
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
            let other = self.search(pos, course, f32::MIN, self.reach, false);
            let there = other.metres <= REJOIN_M && !self.against(&other, course) && (self.along_of(&other) - along).abs() > 150.0;
            self.elsewhere = if there { self.elsewhere + 1 } else { 0 };
            if self.elsewhere >= 4 {
                (self.turned, self.backwards, self.elsewhere) = (self.along_of(&other), false, 0);
                return other;
            }
        }
        m
    }

    fn next_cue(&self) -> Option<(usize, f32)> {
        // A cue stays up until its corner is behind the rider, not merely level with them.
        self.route.cues.iter().enumerate().find_map(|(i, c)| {
            let d = self.route.dist[c.point as usize] - self.along;
            (d > -8.0 || c.turn == Turn::Arrive).then_some((i, d.max(0.0)))
        })
    }

    /// `near`: whether a place far from the last one has to be much better.
    fn search(&self, pos: Pt, course: Option<f32>, from: f32, to: f32, near: bool) -> Match {
        let r = &self.route;
        let mpu = pos.metres_per_unit();
        let first = r.dist.partition_point(|&d| d < from).saturating_sub(1).min(r.pts.len() - 2);
        let mut best = Match { seg: first, t: 0.0, metres: f32::MAX, cost: f32::MAX };
        for seg in first..r.pts.len() - 1 {
            if r.dist[seg] > to {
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
        // Begun at the wrong end.
        let mut n = Navigator::new(route(&line, &[(1, Turn::Arrive)]));
        let s = ride(&mut n, &[(0.0, 1500.0), (0.0, 700.0)]);
        assert!(s[40..].iter().all(|s| s.backwards && !s.arrived));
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
