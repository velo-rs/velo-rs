//! What the map shows at which scale. All of it is decided here, by one question: does it help somebody on a bicycle at
//! this scale, or is it only in the way? What is not shown costs no time either.
//!
//! - Where to ride comes first: roads and cycleways, then what they lead to: towns, passes, water to drink.
//! - Small things go before they become a pattern: lanes turn into fine lines, then disappear.
//! - Nothing that cannot be seen from the road: railways in tunnels, the line in the middle of a wide river.
//! - The rider decides about the rest: signs, paths and hills are layers that can be switched off.
use libm::powf;
use crate::dev::Setting;
use crate::map::{flag, Class, Feature, Tile, NO_STRING};

/// How a road or another line is drawn, in pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look {
    pub width: f32,
    /// How much it covers what is below, of 32.
    pub ink: u32,
}

/// Beyond this only what leads far is on the map.
const FAR: f32 = 40.0;

/// Beyond this only the long lanes and cycleways are.
const MANY: f32 = 21.0;

/// Which layer a sign belongs to.
pub fn layer(c: Class) -> Option<Setting> {
    Some(match c {
        Class::WaterPoint | Class::Toilets => Setting::Water,
        Class::Food => Setting::Food,
        Class::BikeShop | Class::Station => Setting::BikeShops,
        Class::Grass | Class::Forest | Class::Rock | Class::Glacier => Setting::Woods,
        Class::Pass | Class::Peak => Setting::Passes,
        _ => return None,
    })
}

/// How a line looks, or `None` where it is too much detail. `all`: with the layer of the paths.
pub fn line(c: Class, mpp: f32, all: bool) -> Option<Look> {
    let bare = |width: f32, ink: u32| Look { width, ink };
    // The width in pixels at 1 m per pixel, the narrowest and the widest, and the coarsest scale it appears at.
    let (m, min, max, until) = match c {
        Class::Motorway => (16.0, 2.4, 11.0, 1e9),
        Class::Trunk => (15.0, 2.3, 10.5, 1e9),
        Class::Primary => (14.0, 2.1, 10.0, 1e9),
        Class::Secondary => (12.0, 1.7, 9.0, 100.0),
        // From farther away only the long ones where there is nothing larger, such as the roads over passes: see `hidden`.
        Class::Tertiary => (10.5, 1.5, 8.0, 100.0),
        Class::Minor => (8.5, 1.1, 7.0, FAR),
        Class::Cycleway => (6.0, 1.6, 4.0, FAR),
        Class::Service => (5.0, 1.0, 4.0, if all { 8.0 } else { 5.0 }),
        Class::Track => (3.8, 1.1, 2.4, if all { 8.0 } else { 7.0 }),
        // In towns these are pavements, crossings, and the walks of every park and graveyard. Without their layer only what
        // links two roads is here: see `link`.
        Class::Path => (3.2, 1.0, 2.0, if all { 8.0 } else { 0.0 }),
        Class::Stream => return (mpp <= 12.0).then(|| bare(1.0, 32)),
        Class::River => return Some(if mpp > FAR { bare(1.1, 20) } else { bare((14.0 / mpp).clamp(1.2, 5.0), 32) }),
        // With its ties only close up: in a station they are a black field otherwise.
        Class::Rail => return (mpp <= 30.0).then(|| if mpp > 2.0 { bare(1.0, 18) } else { bare(1.2, 32) }),
        _ => return None,
    };
    if mpp > until {
        return None;
    }
    // Roads get narrower more slowly than the ground they cross. Twice as wide as real ones, they would fill their own
    // roundabouts and the blocks between them.
    let width = (m * powf(mpp, -0.8)).clamp(if mpp > FAR { min * 0.75 } else { min }, max);
    // On the bike they say where it is good to ride. On an overview hundreds of them would be the loudest thing there is.
    Some(if c == Class::Cycleway && mpp > 10.0 { Look { width: 1.2, ink: if mpp > MANY { 16 } else { 22 } } } else { Look { width, ink: 32 } })
}

/// How large something has to be on the screen, in pixels along its longer side; `None` if it is not shown at all.
pub fn least(c: Class, mpp: f32, all: bool, labels: bool) -> Option<f32> {
    match c {
        // Meadows and parks are a patchwork from farther away.
        Class::Grass => (mpp <= 16.0).then_some(if mpp > 8.0 { 14.0 } else if mpp > 4.0 { 9.0 } else { 3.0 }),
        // Where towns are is something to see once their streets are gone. Up to there, the borders between quarters, yards and
        // parks are a patchwork that says nothing.
        Class::Urban if mpp <= FAR => None,
        Class::Building => None,
        Class::Water => Some(2.5),
        // Specks of wood and village green say nothing from far away, and there are thousands.
        k if k.is_area() => Some(if mpp > 8.0 { 9.0 } else { 5.0 }),
        k if k.is_place() => (labels && mpp <= until(k, true)).then_some(0.0),
        Class::River if mpp > FAR => Some(5.0),
        k => line(k, mpp, all).map(|_| 0.0),
    }
}
/// What is not on the map at this scale, however large.
pub fn hidden(f: &Feature, mpp: f32) -> bool {
    match f.class {
        // A tick of a few pixels.
        Class::Cycleway | Class::Track | Class::Service | Class::Path if f.flags & flag::SHORT != 0 => f.flags & flag::LABEL != 0 || mpp > 5.0,
        Class::Rail => f.flags & flag::TUNNEL != 0,
        // A short one says nothing from there, and hundreds of them are a grey carpet.
        Class::Minor | Class::Cycleway => mpp > MANY && f.flags & flag::MAIN == 0,
        Class::Tertiary => mpp > FAR && f.flags & flag::MAIN == 0,
        _ => false,
    }
}
/// A piece of a path or the like that joins two roads. It is a road for the eye: without it they would end in the air.
/// See `overview::Overview::links`.
pub fn link(f: &Feature) -> bool {
    f.flags & (flag::LABEL | flag::SHORT) == flag::LABEL && f.name == NO_STRING && f.reference == NO_STRING && f.class < Class::Cycleway
}
/// Clears source tile marks so the fallback overview can rank its own roads.
pub fn unmark(t: &mut Tile) {
    t.features.iter_mut().filter(|f| f.class.is_road()).for_each(|f| f.flags &= !flag::MAIN);
}

/// The coarsest scale a place is shown at. `road`: for a pass, whether a road goes over it.
pub fn until(c: Class, road: bool) -> f32 {
    match c {
        // By then its path is no longer on the map either.
        Class::Pass if !road => 8.0,
        Class::City | Class::Town => 1e9,
        Class::Pass => 60.0,
        Class::Village => 30.0,
        Class::Peak => 13.0,
        Class::Hamlet => 7.0,
        Class::Station => 6.0,
        Class::WaterPoint => 5.0,
        Class::BikeShop => 3.2,
        _ => 2.6,
    }
}
/// How far around its middle a town has names of its own, which are of no help from farther away, in metres.
pub fn quarters(c: Class, mpp: f32) -> f32 {
    match c {
        Class::City if mpp > 16.0 => 6500.0,
        Class::Town if mpp > 16.0 => 1500.0,
        _ => 0.0,
    }
}
/// How many towns are named at most: from far away there are a hundred around a large city.
pub fn towns(mpp: f32) -> usize {
    if mpp > FAR { 7 } else { 12 }
}
/// How far signs of one kind keep from each other, in pixels. The next fountain helps; all of them hide the map.
pub const APART: f32 = 46.0;

/// The order of drawing. Rivers go below lakes and wide rivers, so that nobody sees the line in the middle of them. A
/// cycleway lies on the road it runs along or crosses: below it, one would only see bits of it.
/// Tunnels go below everything else on the ground.
pub fn rank(c: Class, flags: u8) -> u8 {
    match c {
        _ if c.is_road() && flags & flag::TUNNEL != 0 => LINES + 1,
        Class::Cycleway => Class::Motorway as u8 * 2 + 1,
        Class::Stream | Class::River => Class::Water as u8 * 2 - 1,
        _ => c as u8 * 2,
    }
}
/// From this rank on, everything is a line on top of the hills.
pub const LINES: u8 = Class::Stream as u8 * 2;

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec::Vec;

    const SCALES: [f32; 9] = [1.5, 2.5, 4.0, 7.0, 13.0, 24.0, 48.0, 95.0, 130.0];

    #[test]
    fn farther_away_nothing_new_appears_and_larger_roads_stay_longer() {
        for all in [false, true] {
            for c in Class::ALL.into_iter().filter(|c| *c != Class::Urban) {
                let shown: Vec<bool> = SCALES.iter().map(|m| least(c, *m, all, true).is_some()).collect();
                assert!(shown.windows(2).all(|w| w[0] || !w[1]), "{c:?} comes back: {shown:?}");
            }
            for m in SCALES {
                let roads = [Class::Minor, Class::Tertiary, Class::Secondary, Class::Primary, Class::Trunk, Class::Motorway];
                let looks: Vec<_> = roads.iter().map(|c| line(*c, m, all)).collect();
                assert!(looks.windows(2).all(|w| w[0].is_none() || w[1].is_some()), "at {m}");
                assert!(looks.iter().flatten().collect::<Vec<_>>().windows(2).all(|w| w[0].width <= w[1].width), "at {m}");
                assert!(looks[5].is_some() && looks[3].is_some());
            }
        }
    }

    #[test]
    fn what_a_cyclist_needs_is_there() {
        assert!(SCALES.iter().all(|m| least(Class::City, *m, false, true).is_some() && least(Class::River, *m, false, true).is_some()));
        // While riding, at the scales used for that.
        for m in [1.5, 2.5, 4.0, 7.0, 13.0, 24.0] {
            for c in [Class::Minor, Class::Cycleway, Class::Tertiary, Class::Village, Class::Pass, Class::Water] {
                assert!(least(c, m, false, true).is_some(), "{c:?} at {m}");
            }
        }
        for c in Class::ALL {
            assert!(SCALES.iter().all(|m| least(c, *m, false, true).is_none() || least(c, *m, true, true).is_some()), "{c:?}: the paths take something away");
        }
        assert!(least(Class::Path, 1.5, false, true).is_none() && least(Class::Path, 7.0, true, true).is_some());
        assert!(least(Class::Track, 1.5, false, true).is_some());
        assert!(least(Class::Town, 7.0, false, false).is_none(), "no names, no places");
        let f = |class, flags| Feature { class, flags, name: NO_STRING, reference: NO_STRING, rings: (0, 1), bbox: (0, 0, 9, 9) };
        assert!(hidden(&f(Class::Rail, flag::TUNNEL), 4.0) && !hidden(&f(Class::Rail, flag::BRIDGE), 4.0));
        assert!(hidden(&f(Class::Minor, 0), 24.0) && !hidden(&f(Class::Minor, 0), 13.0) && !hidden(&f(Class::Cycleway, flag::MAIN), 24.0));
        assert!(!hidden(&f(Class::Tertiary, 0), 24.0) && hidden(&f(Class::Tertiary, 0), 48.0) && !hidden(&f(Class::Tertiary, flag::MAIN), 95.0));
        assert!(link(&f(Class::Path, flag::LABEL)) && !link(&f(Class::Path, 0)) && !link(&f(Class::Minor, flag::LABEL)));
        assert!(Class::ALL.iter().filter(|c| c.is_stop()).all(|c| layer(*c).is_some()));
    }

    #[test]
    fn a_river_is_below_the_lake_it_flows_through() {
        let rank = |c| rank(c, 0);
        assert!(rank(Class::River) < rank(Class::Water) && rank(Class::River) > rank(Class::Forest));
        assert!(rank(Class::Building) < LINES && rank(Class::Rail) >= LINES && rank(Class::Path) >= LINES);
        assert!(rank(Class::Cycleway) > rank(Class::Motorway) && rank(Class::Cycleway) < rank(Class::City));
        assert!(super::rank(Class::Motorway, flag::TUNNEL) < rank(Class::Rail));
    }
}
