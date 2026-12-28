//! In which lap somebody is who passes the same road several times. All laps of a circuit are drawn on top of each other, and
//! which line is nearest is chance: only the way there tells them apart.
//!
//! Every few metres this looks at all parts of the route that run here in the rider's direction, and keeps for each what it
//! costs to be on it. It costs little to have ridden there along the route, more to have been beside it, and most to have come
//! farther along it than anybody can have ridden. Places that cannot be seen now are kept as well, for whoever has only gone
//! aside and comes back. The cheapest is the most likely one.
use alloc::vec::Vec;

/// So often it is looked at again, in metres of riding.
const EVERY_M: f32 = 20.0;
/// What each metre costs along the route, and beside it. After a way round, rather the same lap than a later one.
const ALONG: f32 = 0.2;
const BESIDE: f32 = 1.0;
/// To be suddenly somewhere else costs no more than this, and a little for the way there: people do leave out a part.
const LEAP_M: f32 = 3000.0;
const FAR: f32 = 0.02;
/// The receiver is not exact.
const SLACK_M: f32 = 10.0;
/// Two places nearer to each other than this are the same one.
const SAME_M: f32 = 40.0;
const MOST: usize = 48;
/// So much more likely another lap has to be than the one where the rider was taken to be.
const SURE_M: f32 = 100.0;
/// On the first metres nothing is said: a route may pass its start again on the same road, and part from it soon after.
const FIRST_M: f32 = 300.0;
/// Whoever begins has all laps before them. But they may have begun in a later one, so that costs no more than this.
const LATER_M: f32 = 500.0;

#[derive(Clone, Copy)]
struct Spot {
    along: f32,
    cost: f32,
    /// Metres ridden since it was seen.
    aside: f32,
    /// It can be seen from here.
    here: bool,
}

#[derive(Default)]
pub struct Laps {
    spots: Vec<Spot>,
    /// Metres ridden since they were looked at, and since the beginning.
    gone: f32,
    ridden: f32,
}

impl Laps {
    pub fn forget(&mut self) {
        self.spots.clear();
        (self.gone, self.ridden) = (0.0, 0.0);
    }
    pub fn known(&self) -> bool {
        !self.spots.is_empty()
    }
    /// The rider is at one of these places, which are on the same road, and rather at the first one.
    pub fn begin(&mut self, places: impl Iterator<Item = f32> + Clone) {
        self.forget();
        let first = places.clone().fold(f32::MAX, f32::min);
        places.for_each(|along| add(&mut self.spots, Spot { along, cost: ((along - first) * ALONG).min(LATER_M), aside: 0.0, here: true }));
    }
    /// So many metres farther. Says when it is time to look again.
    pub fn ride(&mut self, metres: f32) -> bool {
        (self.gone, self.ridden) = (self.gone + metres, self.ridden + metres);
        self.gone >= EVERY_M
    }
    /// The places on the route that go where the rider goes, each with its metres from the rider.
    pub fn look(&mut self, seen: impl Iterator<Item = (f32, f32)>) {
        let gone = core::mem::take(&mut self.gone);
        let mut now: Vec<Spot> = Vec::with_capacity(MOST);
        for (along, metres) in seen {
            let way = |o: &Spot| {
                let on = along - o.along;
                // Nobody gets farther along it than they ride, or backwards on it in its own direction.
                let leap = (on - o.aside - gone).max(-on) - SLACK_M;
                o.cost + if leap > 0.0 { leap.min(LEAP_M) + leap * FAR } else { on.max(0.0) * ALONG }
            };
            let Some(cost) = self.spots.iter().map(way).min_by(f32::total_cmp) else { continue };
            add(&mut now, Spot { along, cost: cost + metres * 0.1, aside: 0.0, here: true });
        }
        for o in &self.spots {
            add(&mut now, Spot { cost: o.cost + gone * BESIDE, aside: o.aside + gone, here: false, ..*o });
        }
        let least = now.iter().map(|s| s.cost).min_by(f32::total_cmp).unwrap_or(0.0);
        now.iter_mut().for_each(|s| s.cost -= least);
        // Whatever costs more than to be there suddenly cannot win any more.
        now.retain(|s| s.cost <= LEAP_M * 2.0);
        self.spots = now;
    }
    /// Where the rider is rather than at this place of the route, if that is clear. A place that is not among those kept is
    /// one that nobody could have come to.
    pub fn rather(&self, along: f32) -> Option<f32> {
        if self.ridden < FIRST_M {
            return None;
        }
        let best = self.spots.iter().filter(|s| s.here).min_by(|a, b| a.cost.total_cmp(&b.cost))?;
        let taken = self.spots.iter().filter(|s| (s.along - along).abs() < 150.0).map(|s| s.cost).min_by(f32::total_cmp);
        ((best.along - along).abs() > 150.0 && taken.is_none_or(|c| c > best.cost + SURE_M)).then_some(best.along)
    }
}

/// Of those at the same place the cheapest is enough, and of all of them the cheapest few.
fn add(all: &mut Vec<Spot>, s: Spot) {
    if let Some(o) = all.iter_mut().find(|o| (o.along - s.along).abs() < SAME_M) {
        if s.cost < o.cost {
            *o = s;
        }
        return;
    }
    if all.len() < MOST {
        all.push(s);
    } else if let Some(o) = all.iter_mut().max_by(|a, b| a.cost.total_cmp(&b.cost)).filter(|o| o.cost > s.cost) {
        *o = s;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Rides so many metres; the road there is at these places of the route.
    fn on(l: &mut Laps, metres: f32, at: &[f32]) {
        if l.ride(metres) {
            l.look(at.iter().map(|a| (*a, 3.0)));
        }
    }
    /// Five laps of 2 km: the same road is there once in each.
    fn laps(at: f32) -> [f32; 5] {
        core::array::from_fn(|i| at % 2000.0 + 2000.0 * i as f32)
    }

    #[test]
    fn the_way_there_tells_the_lap() {
        let mut l = Laps::default();
        l.begin(core::iter::once(0.0));
        for i in 1..=250 {
            on(&mut l, 25.0, &laps(i as f32 * 25.0));
        }
        // After 6250 metres it is the fourth lap, whichever line is nearest.
        assert_eq!(l.rather(6250.0), None);
        for wrong in [250.0, 2250.0, 4250.0, 8250.0] {
            assert_eq!(l.rather(wrong), Some(6250.0), "{wrong}");
        }
    }

    #[test]
    fn whoever_goes_aside_comes_back_to_the_same_lap() {
        let mut l = Laps::default();
        l.begin(core::iter::once(0.0));
        for i in 1..=100 {
            on(&mut l, 25.0, &laps(i as f32 * 25.0));
        }
        // To a fountain and back, past a part that belongs to the last lap only, and once as far as a whole lap.
        for far in [24, 80] {
            for i in 0..far {
                on(&mut l, 25.0, if (8..14).contains(&i) { &[9100.0] } else { &[] });
            }
            on(&mut l, 25.0, &laps(2525.0));
            assert_eq!(l.rather(4525.0), Some(2525.0));
            assert_eq!(l.rather(8525.0), Some(2525.0));
            assert_eq!(l.rather(2525.0), None);
        }
    }

    #[test]
    fn past_the_start_again_is_not_the_start() {
        // Both parts run on the same road for 100 metres, and the rider is on the later one.
        let mut l = Laps::default();
        l.begin([0.0, 1050.0].into_iter());
        for i in 1..=40 {
            let m = i as f32 * 25.0;
            let both = [1050.0 + m, m];
            on(&mut l, 25.0, if i <= 4 { &both } else { &both[..1] });
            assert_eq!(l.rather(1050.0 + m), None, "{m}");
        }
        // On a circuit they do not part, and then it is the first lap.
        l.begin(laps(0.0).into_iter());
        for i in 1..=20 {
            on(&mut l, 25.0, &laps(i as f32 * 25.0));
        }
        assert_eq!(l.rather(4500.0), Some(500.0));
    }

    #[test]
    fn going_round_in_circles_is_no_lap() {
        let mut l = Laps::default();
        l.begin(core::iter::once(0.0));
        for i in 0..201 {
            on(&mut l, 25.0, if i % 4 == 0 { &[0.0, 2000.0, 4000.0] } else { &[] });
        }
        assert_eq!(l.rather(2000.0), Some(0.0));
        assert_eq!(l.rather(0.0), None);
    }

    #[test]
    fn whoever_leaves_out_a_lap_is_believed_when_only_that_fits() {
        let mut l = Laps::default();
        l.begin(core::iter::once(0.0));
        for i in 1..=100 {
            on(&mut l, 25.0, &laps(i as f32 * 25.0));
        }
        // The way home begins after the fifth lap, and they take it now.
        for i in 1..=20 {
            on(&mut l, 25.0, &[10_500.0 + 25.0 * i as f32]);
        }
        assert_eq!(l.rather(11_000.0), None);
        assert_eq!(l.rather(3000.0), Some(11_000.0));
    }

    #[test]
    fn there_are_never_too_many_places() {
        let mut l = Laps::default();
        l.begin(core::iter::once(0.0));
        for i in 1..=400 {
            let at: Vec<f32> = (0..200).map(|k| 300.0 * k as f32 + (i as f32 * 25.0) % 300.0).collect();
            on(&mut l, 25.0, &at);
            assert!(l.spots.len() <= MOST);
        }
        assert_eq!(l.rather(700.0), Some(9900.0 + 100.0));
    }
}
