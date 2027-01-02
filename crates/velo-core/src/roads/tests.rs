use super::*;
use crate::build::{map_head, map_head_len, Grid, TileOut};
use crate::geo::Rect;
use crate::map::Map;
use core::sync::atomic::{AtomicUsize, Ordering::Relaxed};

pub(crate) type Road<'a> = (Class, u8, &'a str, &'a [(i32, i32)]);
const T: (u32, u32) = (8500, 5800);

/// A map of 2 x 1 fine tiles with these roads, given in tile units from the left tile's corner.
pub(crate) fn town(roads: &[Road]) -> Vec<u8> {
    town_in(Rect { x0: 0, y0: 0, x1: 1 << 30, y1: 1 << 30 }, roads)
}
fn town_in(bounds: Rect, roads: &[Road]) -> Vec<u8> {
    town_of(bounds, [roads; 2])
}
/// With what the left and the right tile each say.
fn town_of(bounds: Rect, roads: [&[Road]; 2]) -> Vec<u8> {
    let g = Grid { zoom: ZOOM, x0: T.0, y0: T.1, cols: 2, rows: 1 };
    let head = map_head_len(&[Grid { ..g }]);
    let (mut entries, mut body) = (vec![], vec![]);
    for x in 0..2 {
        let mut t = TileOut::default();
        for (c, f, n, p) in roads[x as usize] {
            let q: Vec<(i32, i32)> = p.iter().map(|p| (p.0 - x * 4096, p.1)).collect();
            if q.iter().any(|p| (-200..4300).contains(&p.0)) {
                t.line(*c, *f, n, "", &q);
            }
        }
        let b = t.finish().unwrap();
        entries.push(((head + body.len()) as u32, b.len() as u32));
        body.extend(b);
    }
    let mut m = map_head(bounds, 0, &[g], &entries);
    m.extend(body);
    m
}
pub(crate) fn at(x: i32, y: i32) -> Pt {
    world(T, (0, 0)).lerp(world(T, (0, 0)), 0.0).lerp(Pt::new(T.0 as i32 * SIZE + x * UNIT, T.1 as i32 * SIZE + y * UNIT), 1.0)
}
fn go(m: &[u8], from: (i32, i32), course: Option<f32>, goal: Goal) -> Result<Route, String> {
    find(&Atlas::new(vec![Map::open(m).unwrap()]), Rider { at: at(from.0, from.1), course, taste: Taste::default() }, &goal, || usize::MAX)
}
fn turns(r: &Route) -> Vec<(Turn, &str)> {
    r.cues.iter().map(|c| (c.turn, c.road.as_str())).collect()
}

#[test]
fn nothing_is_dearer_on_the_direct_way() {
    for c in [Class::Path, Class::Track, Class::Service, Class::Cycleway, Class::Minor, Class::Tertiary, Class::Secondary, Class::Primary, Class::Trunk, Class::Motorway] {
        for (flags, paved) in [(0, false), (flag::UNPAVED, false), (0, true), (flag::UNPAVED, true)] {
            let w = Lean::ALL.map(|lean| weight(c, flags, Taste { lean, paved, ..Taste::default() }));
            assert!(w[2] <= w[0] && w[2] <= w[1], "{c:?}: {w:?}");
            assert!(w.iter().all(|w| *w >= 1.0), "{c:?}: {w:?}");
        }
    }
}
#[test]
fn a_road_that_is_met_just_at_its_bend() {
    // The side streets end on the bends of the main road: at the end of one piece and the start of the next.
    let main = [(100, 2000), (1000, 2000), (1000, 2600), (1800, 2600), (1800, 2000), (3000, 2000)];
    let mut roads: Vec<Road> = vec![(Class::Tertiary, 0, "Main", &main)];
    let sides = [[(1000, 2000), (700, 900)], [(1000, 2600), (600, 3500)], [(1800, 2600), (2300, 3500)], [(1800, 2003), (1500, 1000)]];
    sides.iter().for_each(|l| roads.push((Class::Minor, 0, "Side", l)));
    let r = go(&town(&roads), (200, 2000), None, Goal::To(at(2800, 2000))).unwrap();
    let k = at(0, 0).metres_per_unit() * UNIT as f32;
    assert!((r.length() - (800 + 600 + 800 + 600 + 1000) as f32 * k).abs() < 30.0 * k, "{} m", r.length());
    for l in &sides {
        assert!(go(&town(&roads), l[1], None, Goal::To(at(200, 2000))).is_ok());
    }
}

#[test]
fn it_makes_do_with_the_memory_there_is() {
    let m = town(&[(Class::Tertiary, 0, "Main", &[(100, 2000), (6000, 2000)]), (Class::Minor, 0, "Side", &[(1000, 1998), (1000, 500)])]);
    let maps = Atlas::new(vec![Map::open(&m).unwrap()]);
    let who = Rider { at: at(200, 2004), course: None, taste: Taste::default() };
    for (room, want) in [((|| 0) as Room, false), (|| SPARE, false), (|| SPARE + 20_000, true)] {
        let r = find(&maps, who, &Goal::To(at(5000, 2000)), room);
        assert!(r.is_ok() == want && (want || r == Err(TOO_LITTLE.into())), "{r:?}");
        assert_eq!(cues(&maps, &Route::new("".into(), vec![at(200, 2000), at(1000, 2000), at(1000, 600)], vec![], vec![]), room).is_some(), want);
    }
    assert_eq!(find(&maps, who, &Goal::To(Pt::new(0, 0)), || usize::MAX).unwrap_err().split_once(' ').unwrap().1, "km is too far to find a way");
}

#[test]
fn turns_at_junctions_that_are_only_drawn() {
    // A main road, a side road ending on the middle of it, and a crossing street with no common point.
    let m = town(&[
        (Class::Tertiary, 0, "Main", &[(100, 2000), (3000, 2003), (6000, 2000)]),
        (Class::Minor, 0, "Side", &[(1000, 1998), (1000, 500)]),
        (Class::Minor, 0, "Cross", &[(4600, 500), (4600, 3500)]),
    ]);
    let r = go(&m, (200, 2004), None, Goal::To(at(1000, 700))).unwrap();
    assert_eq!(turns(&r), [(Turn::Left, "Side"), (Turn::Arrive, "")]);
    // Over the border between two tiles.
    let r = go(&m, (1000, 600), None, Goal::To(at(4600, 3300))).unwrap();
    assert_eq!(turns(&r), [(Turn::Left, "Main"), (Turn::Right, "Cross"), (Turn::Arrive, "")]);
    let k = at(0, 0).metres_per_unit() * UNIT as f32;
    assert!((r.length() - (1400.0 + 3600.0 + 1300.0) * k).abs() < 10.0, "{}", r.length() / k);
    assert!(r.pts.windows(2).all(|w| w[0] != w[1]));
    // To the very place where one is, or nearly: there is no way to show.
    for to in [(200, 2004), (201, 1990), (215, 2000)] {
        assert_eq!(go(&m, (200, 2004), None, Goal::To(at(to.0, to.1))).unwrap_err(), "You are there already");
    }
    // Whatever is asked for at the edges of the world is refused or answered, but harms nothing.
    for p in [Pt::new(0, 0), Pt::new(crate::geo::WORLD - 1, crate::geo::WORLD - 1), Pt::new(0, crate::geo::WORLD - 1)] {
        let maps = Atlas::new(vec![Map::open(&m).unwrap()]);
        assert!(find(&maps, Rider { at: p, course: None, taste: Taste { paved: true, ..Taste::default() } }, &Goal::To(p), || usize::MAX).is_err());
        assert!(find(&maps, Rider { at: p, course: None, taste: Taste { paved: true, ..Taste::default() } }, &Goal::To(at(200, 2004)), || usize::MAX).is_err());
    }
}

fn shortcut(flags: u8) -> Vec<u8> {
    town(&[
        (Class::Secondary, 0, "", &[(200, 2000), (1800, 2000)]),
        (Class::Secondary, flags, "", &[(2200, 2000), (1800, 2000)]),
        (Class::Secondary, 0, "", &[(2200, 2000), (3900, 2000)]),
        (Class::Secondary, 0, "", &[(1800, 2000), (1800, 400), (2200, 400), (2200, 2000)]),
    ])
}

#[test]
fn one_way_does_not_allow_a_shortcut_against_the_arrows() {
    let m = shortcut(flag::ONEWAY);
    let with = go(&m, (3700, 2000), None, Goal::To(at(400, 2000))).unwrap();
    assert!(!with.pts.contains(&at(1800, 400)));
    let against = go(&m, (400, 2000), None, Goal::To(at(3700, 2000))).unwrap();
    assert!(against.pts.contains(&at(1800, 400)), "missed the only permitted way around");
}

#[test]
fn two_points_on_a_one_way_road_without_a_detour() {
    let m = town(&[(Class::Secondary, flag::ONEWAY, "", &[(2200, 2000), (1800, 2000)])]);
    assert!(go(&m, (2150, 2000), None, Goal::To(at(1850, 2000))).is_ok());
    assert!(go(&m, (1850, 2000), None, Goal::To(at(2150, 2000))).is_err());
}

#[test]
fn the_closure_begins_partway_along_the_first_road() {
    let road: Road = (Class::Secondary, 0, "", &[(100, 2000), (3700, 2000)]);
    let bypass: Road = (Class::Secondary, 0, "", &[(100, 2000), (100, 450), (3700, 450), (3700, 2000)]);
    let (a, b) = (at(700, 2000), at(3700, 2000));
    let length = a.units_to(b) * a.metres_per_unit();
    let ahead = (0..=libm::ceilf(length / 12.0) as u32).map(|i| {
        let d = (i as f32 * 12.0).min(length);
        (a.lerp(b, d / length), d)
    }).collect();
    let goal = Goal::Rejoin { ahead, skip: 600.0, start: false };
    let r = go(&town(&[road, bypass]), (700, 2000), None, goal.clone()).unwrap();
    assert!(r.pts.contains(&at(100, 450)), "the route enters the closed stretch");
    assert!(go(&town(&[road]), (700, 2000), None, goal).is_err());
}

#[test]
fn crossing_levels_stay_apart_when_clipped_at_the_border() {
    for x in [2100, 4096] {
        for level in [0, flag::BRIDGE, flag::TUNNEL] {
            let m = town(&[
                (Class::Secondary, 0, "", &[(x - 1700, 2000), (x + 1700, 2000)]),
                (Class::Secondary, level, "", &[(x - 1700, 300), (x + 1700, 3700)]),
            ]);
            let r = go(&m, (x - 1600, 2000), None, Goal::To(at(x + 1600, 3600)));
            assert_eq!(r.is_ok(), level == 0, "x={x}, level={level}");
        }
    }
}

#[test]
fn a_bridge_can_continue_across_a_border_or_begin_there() {
    for level in [flag::BRIDGE, flag::TUNNEL] {
        for x in [2200, 4096] {
            let m = town(&[
                (Class::Secondary, 0, "", &[(300, 2000), (x, 2000)]),
                (Class::Secondary, level, "", &[(x, 2000), (6000, 2000)]),
                (Class::Secondary, 0, "", &[(6000, 2000), (7700, 2000)]),
            ]);
            for (from, to) in [(400, 7600), (7600, 400)] {
                let r = go(&m, (from, 2000), None, Goal::To(at(to, 2000))).unwrap();
                assert!(r.pts.contains(&at(6000, 2000)));
            }
        }
    }
}

#[test]
fn a_bridge_may_end_within_a_step_of_the_border() {
    // As the tiles have it: what sticks out of one is in the other as well, but not the bridge that ends just before.
    for level in [flag::BRIDGE, flag::TUNNEL] {
        for x in [4090, 4093, 4095, 4096, 4097, 4099, 4102] {
            let west: Road = (Class::Secondary, 0, "", &[(300, 2000), (3800, 2000)]);
            let bridge: Road = (Class::Secondary, level, "", &[(3800, 2000), (x, 2000)]);
            let east: Road = (Class::Secondary, 0, "", &[(x, 2000), (7700, 2000)]);
            // And one goes under it, along the border and across.
            let below: Road = (Class::Secondary, 0, "", &[(3900, 300), (3900, 3700)]);
            // It must not matter which of them comes first.
            for m in [town(&[west, bridge, east, below]), town(&[below, east, bridge, west])] {
                for (from, to) in [(400, 7600), (7600, 400)] {
                    assert!(go(&m, (from, 2000), None, Goal::To(at(to, 2000))).is_ok(), "level={level}, x={x}, from {from}");
                }
                assert!(go(&m, (400, 2000), None, Goal::To(at(3900, 3600))).is_err(), "level={level}, x={x}");
            }
        }
    }
}

#[test]
fn a_bridge_ends_where_another_road_goes_past() {
    // Along a river there is a road on each side, and the bridge ends right on both. One more road goes under it.
    for level in [flag::BRIDGE, flag::TUNNEL] {
        for x in [1500, 3700, 4093, 4096] {
            let (left, right): (Road, Road) = ((Class::Minor, 0, "Left", &[(x - 800, 300), (x - 800, 2000), (x - 800, 3700)]), (Class::Minor, 0, "Right", &[(x + 800, 300), (x + 800, 3700)]));
            let below: Road = (Class::Minor, 0, "Below", &[(x, 300), (x, 3700)]);
            for bridge in [[(x - 800, 2000), (x + 800, 2000)], [(x + 799, 2001), (x - 802, 1999)]] {
                let m = town(&[left, right, below, (Class::Tertiary, level, "Bridge", &bridge)]);
                for (from, to) in [(x - 800, x + 800), (x + 800, x - 800)] {
                    let r = go(&m, (from, 400), None, Goal::To(at(to, 3600)));
                    assert!(r.as_ref().is_ok_and(|r| turns(r).iter().any(|t| t.1 == "Bridge")), "{level} {x} {from}: {r:?}");
                    // The road below is only seen from the next one.
                    let r = go(&m, (from, 400), None, Goal::To(at(x, 3600)));
                    assert!(r.map_or(true, |r| r.pts[r.pts.len() - 1].units_to(at(x, 3600)) > (700 * UNIT) as f32), "{level} {x} {from}: down from the bridge");
                }
            }
        }
    }
}

#[test]
fn a_crossing_is_not_a_closed_stretch() {
    let closed = [(at(900, 2000), at(3000, 2000))];
    let k = at(900, 2000).metres_per_unit();
    let blocked = |a, b| overlaps([a, b].into_iter(), &closed, k);
    assert!(blocked(at(3000, 2000), at(100, 2000)));
    assert!(!blocked(at(900, 2000), at(100, 2000)));
    assert!(!blocked(at(1800, 400), at(1800, 3700)));
}

#[test]
fn preferring_pavement_still_allows_an_unpaved_link() {
    let route = |m: &[u8], paved| {
        let maps = Atlas::new(vec![Map::open(m).unwrap()]);
        let who = Rider { at: at(400, 2000), course: None, taste: Taste { paved, ..Taste::default() } };
        find(&maps, who, &Goal::To(at(3700, 2000)), || usize::MAX).unwrap()
    };
    let rough: Road = (Class::Secondary, flag::UNPAVED, "", &[(200, 2000), (3900, 2000)]);
    // No other connection, and then one with a very long detour.
    assert!(route(&town(&[rough]), true).mix[4] > 0.0);
    assert!(route(&shortcut(flag::UNPAVED), true).mix[4] > 0.0);
    // A reasonable paved alternative still wins when the preference is on.
    let m = town(&[rough, (Class::Secondary, 0, "", &[(200, 2000), (200, 500), (3900, 500), (3900, 2000)])]);
    let (a, b) = (at(200, 2000), at(3900, 2000));
    for paved in [false, true] {
        let maps = Atlas::new(vec![Map::open(&m).unwrap()]);
        let who = Rider { at: a, course: None, taste: Taste { paved, ..Taste::default() } };
        let r = find(&maps, who, &Goal::To(b), || usize::MAX).unwrap();
        assert_eq!(r.mix[4] == 0.0, paved);
    }
}

#[test]
fn bridges_are_not_crossings_and_one_way_streets_count() {
    let m = town(&[
        (Class::Minor, 0, "Low", &[(100, 2000), (3900, 2000)]),
        (Class::Minor, flag::BRIDGE, "High", &[(2000, 1800), (2000, 2200)]),
        (Class::Minor, 0, "High", &[(2000, 1800), (2000, 200)]),
        (Class::Minor, 0, "High", &[(2000, 2200), (2000, 3900)]),
        (Class::Minor, 0, "Ramp", &[(3000, 2000), (2000, 1000)]),
    ]);
    let r = go(&m, (300, 2000), None, Goal::To(at(2000, 3000))).unwrap();
    assert_eq!(turns(&r), [(Turn::SharpLeft, "Ramp"), (Turn::SlightLeft, "High"), (Turn::Arrive, "")].map(|(t, n)| (if t == Turn::SlightLeft { Turn::SharpLeft } else { t }, n)), "over the ramp, not down from the bridge");
    let m = town(&[
        (Class::Minor, flag::ONEWAY, "Up", &[(1000, 3000), (1000, 1000)]),
        (Class::Minor, 0, "Round", &[(1000, 3000), (2000, 3000), (2000, 1000), (1000, 1000)]),
    ]);
    let up = go(&m, (1000, 2900), None, Goal::To(at(1000, 1100))).unwrap();
    let down = go(&m, (1200, 1000), None, Goal::To(at(1200, 3000))).unwrap();
    assert!(up.length() < 2000.0 * 0.5 && down.length() > 1.5 * up.length(), "{} {}", up.length(), down.length());
}

#[test]
fn back_to_the_route_ahead_rather_than_behind() {
    // The route goes along the top; the rider missed it and is on the parallel road below.
    let m = town(&[
        (Class::Minor, 0, "Top", &[(100, 1000), (6000, 1000)]),
        (Class::Minor, 0, "Bottom", &[(1000, 1000), (1000, 1600), (6000, 1600)]),
        (Class::Minor, 0, "Link", &[(2600, 1000), (2600, 1600)]),
        (Class::Minor, 0, "Late", &[(4400, 1000), (4400, 1600)]),
    ]);
    let k = at(0, 0).metres_per_unit() * UNIT as f32;
    let ahead: Vec<(Pt, f32)> = (0..200).map(|i| (at(1000 + i * 24, 1000), i as f32 * 24.0 * k)).collect();
    let r = go(&m, (1500, 1600), Some(90.0), Goal::Rejoin { ahead: ahead.clone(), skip: 0.0, start: false }).unwrap();
    assert_eq!(turns(&r), [(Turn::Left, "Link"), (Turn::Arrive, "")]);
    // Just past the link, a few metres back are nearest. Whoever did not want to turn round is shown the next one.
    for (passed_up, street) in [(0, "Link"), (1, "Late"), (200, "Late")] {
        let who = Rider { at: at(2700, 1600), course: Some(90.0), taste: Taste { passed_up, ..Taste::default() } };
        let r = find(&Atlas::new(vec![Map::open(&m[..]).unwrap()]), who, &Goal::Rejoin { ahead: ahead.clone(), skip: 0.0, start: false }, || usize::MAX).unwrap();
        assert_eq!(r.cues[0].road, street, "{passed_up}");
    }
    // The road above is closed as far as the second link.
    let r = go(&m, (1500, 1600), Some(90.0), Goal::Rejoin { ahead, skip: 2500.0 * k, start: false }).unwrap();
    assert_eq!(turns(&r), [(Turn::Left, "Late"), (Turn::Arrive, "")]);
    assert!(go(&m, (1500, 1600), None, Goal::To(at(1500, 3800))).is_err(), "no road there");
    assert!(go(&m, (1500, 1600), None, Goal::To(Pt::from_lat_lon(0.0, 0.0))).is_err(), "too far");
}

#[test]
fn to_a_route_that_begins_far_from_any_crossing() {
    let m = town(&[(Class::Secondary, 0, "Pass", &[(200, 2000), (4000, 2000)]), (Class::Minor, 0, "Side", &[(200, 2000), (200, 3000)])]);
    let k = at(0, 0).metres_per_unit() * UNIT as f32;
    // It begins on the pass road, and as much of it as counts has no crossing.
    let ahead: Vec<(Pt, f32)> = (0..80).map(|i| (at(1500 + i * 20, 2000), i as f32 * 20.0 * k)).collect();
    let r = go(&m, (200, 2900), None, Goal::Rejoin { ahead: ahead.clone(), skip: 0.0, start: true }).unwrap();
    assert!((r.length() - 2200.0 * k).abs() < 10.0, "{}", r.length() / k);
    // The same where another road leads off the map: that is not what is in the way.
    let (a, b) = (world(T, (0, 0)), world((T.0 + 2, T.1 + 1), (-1, -1)));
    let edge = town_in(Rect { x0: a.x, y0: a.y, x1: b.x, y1: b.y }, &[(Class::Secondary, 0, "Pass", &[(200, 2000), (4000, 2000)]), (Class::Minor, 0, "Side", &[(200, 2000), (200, 3000)]), (Class::Minor, 0, "Away", &[(200, 3000), (200, 4200)])]);
    let r = go(&edge, (200, 2900), None, Goal::Rejoin { ahead: ahead.clone(), skip: 0.0, start: true }).unwrap();
    assert!((r.length() - 2200.0 * k).abs() < 10.0, "{}", r.length() / k);
    // Closed in front, there is nothing to be done.
    assert!(go(&m, (200, 2900), None, Goal::Rejoin { ahead, skip: 500.0 * k, start: false }).is_err());
}

#[test]
fn a_piece_that_leads_nowhere_is_not_where_one_is() {
    // Next to both ends lies a short path without a connection, nearer than the road.
    let m = town(&[
        (Class::Minor, 0, "Road", &[(200, 2000), (3800, 2000)]),
        (Class::Minor, 0, "", &[(380, 1900), (460, 1900)]),
        (Class::Minor, 0, "", &[(3400, 2080), (3480, 2080)]),
    ]);
    let r = go(&m, (420, 1910), None, Goal::To(at(3440, 2075))).unwrap();
    let k = at(0, 0).metres_per_unit() * UNIT as f32;
    assert!((r.length() - 3020.0 * k).abs() < 10.0, "{}", r.length() / k);
    let r = go(&m, (420, 1910), None, Goal::Rejoin { ahead: vec![(at(200, 2000), 0.0), (at(3800, 2000), 900.0)], skip: 0.0, start: false });
    assert!(r.is_ok(), "{r:?}");
    let apart = town(&[(Class::Minor, 0, "", &[(200, 500), (900, 500)]), (Class::Minor, 0, "", &[(3000, 3500), (3800, 3500)])]);
    assert_eq!(go(&apart, (500, 500), None, Goal::To(at(3400, 3500))), Err("No road on the map leads there".into()));
    // Over there the road goes on where the map ends.
    let (a, b) = (world(T, (0, 0)), world((T.0 + 2, T.1 + 1), (-1, -1)));
    let m = town_in(Rect { x0: a.x, y0: a.y, x1: b.x, y1: b.y }, &[(Class::Minor, 0, "", &[(200, 500), (3000, 500)]), (Class::Minor, 0, "", &[(7000, 3500), (8300, 3500)])]);
    assert_eq!(go(&m, (500, 500), None, Goal::To(at(7500, 3500))), Err("There is no map for a part of the way".into()));
}

#[test]
fn a_hairpin_is_no_turn_but_leaving_the_main_road_is() {
    // The pass road doubles back at (3000, 2000), where a path and a farm road leave it; later a street goes
    // straight on where the pass road turns right.
    let m = town(&[
        (Class::Secondary, 0, "Pass", &[(200, 2000), (2960, 2000), (3000, 2010), (3010, 2040), (2990, 2070), (1000, 2300), (1000, 3500)]),
        (Class::Service, 0, "", &[(3005, 2020), (3900, 2000)]),
        (Class::Path, 0, "", &[(3010, 2040), (3500, 2700)]),
        (Class::Minor, 0, "Village", &[(1000, 2300), (300, 2380)]),
        (Class::Secondary, flag::LABEL, "Pass", &[(200, 2000), (2960, 2000), (3000, 2010), (3010, 2040), (2990, 2070), (1000, 2300), (1000, 3500)]),
    ]);
    let line = |p: &[(i32, i32)]| -> Vec<Pt> { p.windows(2).flat_map(|w| (0..20).map(move |i| at(w[0].0 + (w[1].0 - w[0].0) * i / 20, w[0].1 + (w[1].1 - w[0].1) * i / 20))).collect() };
    let atlas = Atlas::new(vec![Map::open(&m).unwrap()]);
    let up = Route::new("t".into(), line(&[(300, 2000), (2960, 2000), (3000, 2010), (3010, 2040), (2990, 2070), (1000, 2300), (1000, 3400)]), vec![], vec![]);
    assert_eq!(turns(&Route { cues: cues(&atlas, &up, || usize::MAX).unwrap(), ..up }), [(Turn::Left, "Pass"), (Turn::Arrive, "")], "only where a street goes straight on");
    let r = go(&m, (300, 2004), Some(90.0), Goal::To(at(1000, 3400))).unwrap();
    assert_eq!(turns(&r), [(Turn::Left, "Pass"), (Turn::Arrive, "")]);
}

#[test]
fn a_long_way_is_as_good_as_a_short_one() {
    // A square of streets over both tiles, with a dead end, a loop and a path; the way is traced from tile to
    // tile, and then looked for with everything in the memory.
    let mut roads: Vec<Road> = vec![(Class::Tertiary, 0, "Long", &[(100, 1000), (4000, 1004), (8000, 1000)]), (Class::Tertiary, 0, "Lower", &[(0, 3000), (8000, 3800)])];
    // One of them right on the border between the tiles. The lower street slants, so that no two ways are equal.
    let low = |x: i32| (x, 3000 + x / 10);
    let ups: Vec<[(i32, i32); 2]> = (1..8).map(|i| [(i * 1024, 1000), low(i * 1024)]).collect();
    let names = ["One", "Two", "Three", "Four", "Five", "Six", "Seven"];
    ups.iter().zip(names).for_each(|(l, n)| roads.push((Class::Minor, 0, n, l)));
    roads.push((Class::Minor, 0, "Nowhere", &[(1500, 1000), (1500, 300)]));
    roads.push((Class::Path, 0, "", &[(2048, 2000), (2600, 2000), (3072, 2000)]));
    let m = town(&roads);
    let maps = Atlas::new(vec![Map::open(&m).unwrap()]);
    for (from, to) in [((200, 1000), low(7900)), ((1500, 320), (4096, 2500)), ((4096, 1500), low(200)), (low(7000), (2300, 2000)), ((3500, 1003), low(3700))] {
        for paved in [false, true] {
            let who = Rider { at: at(from.0, from.1), course: None, taste: Taste { paved, ..Taste::default() } };
            let goal = Goal::To(at(to.0, to.1));
            let a = Roads::load(&maps, &[(T, Need::All), ((T.0 + 1, T.1), Need::All)], || usize::MAX).unwrap().way(who, &goal).unwrap();
            let b = find_and_tell(&maps, who, &goal, || usize::MAX, &mut Effort { eager: Some(1.0), ..Effort::default() }).unwrap();
            assert!((a.length() - b.length()).abs() < 3.0, "{from:?} {to:?}: {} {}", a.length(), b.length());
            assert_eq!(turns(&a), turns(&b), "{from:?} {to:?}");
            assert!(b.pts.windows(2).all(|w| w[0] != w[1]));
        }
    }
    // Back to a route, the first part of which is closed.
    let k = at(0, 0).metres_per_unit() * UNIT as f32;
    let ahead: Vec<(Pt, f32)> = (0..250).map(|i| (at(2048 + i * 20, 1000), i as f32 * 20.0 * k)).collect();
    for skip in [0.0, 1500.0 * k] {
        let who = Rider { at: at(2048, 1500), course: None, taste: Taste::default() };
        let goal = Goal::Rejoin { ahead: ahead.clone(), skip, start: false };
        let a = Roads::load(&maps, &[(T, Need::All), ((T.0 + 1, T.1), Need::All)], || usize::MAX).unwrap().way(who, &goal).unwrap();
        let b = find(&maps, who, &goal, || usize::MAX).unwrap();
        assert!((a.length() - b.length()).abs() < 3.0 && (skip == 0.0 || a.length() > 1500.0 * k), "{skip}: {} {}", a.length(), b.length());
    }
}

#[test]
fn a_road_crossing_at_a_shallow_angle_in_two_different_maps() {
    // Every tile thins its drawing of the road by itself. One step across the road moves the place where it is cut off by as many
    // along the border as it goes along there for one across. Each tile needs its own end to trace the way, in both directions.
    let west = |class, flags| -> Road<'static> { (class, flags, "", &[(300, 500), (4000, 500), (4094, 1960), (4106, 2200)]) };
    let (road, lane) = (Class::Secondary, Class::Minor);
    let two = |left: &[Road], right: &[Road]| town_of(Rect { x0: 0, y0: 0, x1: 1 << 30, y1: 1 << 30 }, [left, right]);
    // Where it is cut off in the west: at 2000. The eastern half begins `dy` above that, and goes on over `next`.
    for (dy, class, flags, next, connects) in [
        (8, road, 0, (4098, 2020), true),
        (60, road, 0, (4099, 2020), true),
        (-60, road, 0, (4099, 2120), true),
        (60, lane, 0, (4099, 2020), true),
        (60, lane, flag::BRIDGE, (4099, 2020), true),
        // Farther than the angle explains.
        (150, road, 0, (4099, 2020), false),
        (9, road, 0, (4136, 2020), false),
        // Back the way it came from.
        (8, road, 0, (4098, 1960), false),
    ] {
        let east = [(4096 - (next.0 - 4096), 2 * (2000 - dy) - next.1), next, (4300, 3000), (7600, 3000)];
        let m = two(&[west(class, flags)], &[(class, flags, "", &east)]);
        for (from, to) in [((400, 500), (7400, 3000)), ((7400, 3000), (400, 500))] {
            let r = go(&m, from, None, Goal::To(at(to.0, to.1)));
            assert_eq!(r.is_ok(), connects, "{dy} {class:?} {flags} {next:?} {from:?}: {r:?}");
            // It does not go back and forth at the border.
            let pts: Vec<_> = r.map_or(vec![], |r| r.pts.iter().map(|p| ((p.x - at(0, 0).x) / UNIT, (p.y - at(0, 0).y) / UNIT)).collect());
            assert!(pts.windows(2).all(|w| (w[1].0 > w[0].0 || w[1].1 > w[0].1) == (from.0 < to.0)), "{dy} {class:?} {next:?} {from:?}: {pts:?}");
        }
    }
    // What is a different road stays one.
    let east = [(4093, 1900), (4099, 2020), (4300, 3000), (7600, 3000)];
    let back: Vec<_> = east.iter().rev().copied().collect();
    for (class, flags, east, there, home) in [(Class::Tertiary, 0, &east[..], false, false), (road, flag::BRIDGE, &east, false, false), (road, flag::ONEWAY, &east, false, false)] {
        let m = two(&[west(road, 0)], &[(class, flags, "", east)]);
        let ok = |a, b: (i32, i32)| go(&m, a, None, Goal::To(at(b.0, b.1))).is_ok();
        assert_eq!((ok((400, 500), (7400, 3000)), ok((7400, 3000), (400, 500))), (there, home), "{class:?} {flags}");
    }
    // Of two one-way roads beside each other each goes on as itself.
    let other: Vec<(i32, i32)> = west(road, 0).3.iter().rev().map(|p| (p.0, p.1 + 40)).collect();
    let far: Vec<(i32, i32)> = back.iter().map(|p| (p.0, p.1 + 40)).collect();
    let m = two(&[west(road, flag::ONEWAY), (road, flag::ONEWAY, "", &other)], &[(road, flag::ONEWAY, "", &east), (road, flag::ONEWAY, "", &far)]);
    for (from, to) in [((400, 500), (7400, 3000)), ((7400, 3040), (400, 540))] {
        let r = go(&m, from, None, Goal::To(at(to.0, to.1)));
        assert!(r.is_ok(), "{from:?}: {r:?}");
    }
}

#[test]
fn two_roads_that_end_side_by_side_at_the_border_of_a_tile() {
    // In the left tile a path ends beside the road. The road goes on in the right one from a place between the two: to the
    // search all three are the same. The way must still be found, on the right one of the two.
    let (up, down): (Road, Road) = ((Class::Minor, 0, "Up", &[(1500, 1000), (1500, 200)]), (Class::Minor, 0, "Down", &[(6000, 1000), (6000, 2000)]));
    for off in [-1, 1] {
        let west: Road = (Class::Tertiary, 0, "Long", &[(300, 1000), (2000, 1000), (4096, 1000)]);
        let (path, east) = ([(2000, 1000 + 400 * off), (4096, 1000 + 6 * off)], [(4096, 1000 + 4 * off), (5000, 1000), (7000, 1000)]);
        let m = town(&[west, (Class::Path, 0, "", &path), (Class::Tertiary, 0, "Long", &east), up, down]);
        for (from, to) in [((6800, 1000), (400, 1000)), ((400, 1000), (6800, 1000))] {
            let r = go(&m, from, None, Goal::To(at(to.0, to.1)));
            assert!(r.as_ref().is_ok_and(|r| (r.length() - 6400.0 * at(0, 0).metres_per_unit() * UNIT as f32).abs() < 20.0), "{off} {from:?}: {r:?}");
        }
    }
}

/// A map of 16 x 4 fine tiles, about 27 km long, with these roads, and with others in its overview.
fn country(fine: &[Road], overview: &[Road]) -> Vec<u8> {
    let levels = [(Grid { zoom: ZOOM, x0: T.0, y0: T.1, cols: 16, rows: 4 }, 1, fine), (Grid { zoom: ZOOM - ROUGH as u8, x0: T.0 >> ROUGH, y0: T.1 >> ROUGH, cols: 4, rows: 1 }, 4, overview)];
    let grids = levels.map(|l| l.0);
    let head = map_head_len(&grids);
    let (mut entries, mut body) = (vec![], vec![]);
    for (g, shrunk, roads) in levels {
        for (x, y) in (0..g.rows as i32).flat_map(|y| (0..g.cols as i32).map(move |x| (x, y))) {
            let mut t = TileOut::default();
            for (c, f, n, p) in roads {
                let q: Vec<(i32, i32)> = p.iter().map(|p| (p.0 / shrunk - x * 4096, p.1 / shrunk - y * 4096)).collect();
                for w in q.windows(2).filter(|w| w.iter().any(|p| (-200..4300).contains(&p.0) && (-200..4300).contains(&p.1))) {
                    t.line(*c, *f, n, "", w);
                }
            }
            let b = t.finish().unwrap_or_default();
            entries.push(((head + body.len()) as u32, b.len() as u32));
            body.extend(b);
        }
    }
    let mut m = map_head(Rect { x0: 0, y0: 0, x1: 1 << 30, y1: 1 << 30 }, 0, &grids, &entries);
    m.extend(body);
    m
}

#[test]
fn missing_maps_are_distinct_from_disconnected_roads() {
    let a = at(500, 300);
    let b = at(3500, 3600);
    let who = Rider { at: a, course: None, taste: Taste::default() };
    let goal = Goal::To(b);
    let mut effort = Effort::default();
    let empty = Atlas::default();
    let found = find_and_tell(&empty, who, &goal, || usize::MAX, &mut effort);
    assert_eq!(found.unwrap_err(), crate::sketch::NO_MAP);
    assert_eq!(effort.missing, Some(crate::online::square_at(a)));
    let m = town(&[
        (Class::Minor, 0, "", &[(100, 300), (3800, 300)]),
        (Class::Minor, 0, "", &[(100, 3600), (3800, 3600)]),
    ]);
    let maps = Atlas::new(vec![Map::open(&m).unwrap()]);
    assert!(find_and_tell(&maps, who, &goal, || usize::MAX, &mut effort).is_err());
    assert!(effort.missing.is_none());
}

#[test]
fn the_overview_prefers_a_connected_road_over_a_distant_shortcut() {
    // A valley road goes around a ridge. The apparently straight shortcut
    // ends more than two kilometres short of the rider, across the ridge.
    let valley: Vec<_> = (3..12).map(|y| (1000, y * 1000))
        .chain((1..64).map(|x| (x * 1000, 12000)))
        .chain((3..=12).rev().map(|y| (64000, y * 1000))).collect();
    let shortcut: Vec<_> = (7..=64).map(|x| (x * 1000, 3000)).collect();
    let roads: [Road; 2] = [(Class::Minor, 0, "", &valley), (Class::Minor, 0, "", &shortcut)];
    let m = country(&roads, &roads);
    let maps = Atlas::new(vec![Map::open(&m).unwrap()]);
    let mut shelf = Shelf::new(&maps, || usize::MAX);
    for (start, end) in [(1000, 64000), (64000, 1000)] {
        let who = Rider { at: at(start, 3000), course: None, taste: Taste::default() };
        let to = at(end, 3000);
        let w = rough(&mut shelf, who, to, &[], &[], false, &mut Effort::default()).unwrap();
        assert!(w.line.first().unwrap().units_to(who.at) < 100.0);
        assert!(w.line.last().unwrap().units_to(to) < 100.0);
    }
}

#[test]
fn when_the_memory_runs_short_the_overview_does_with_its_larger_roads() {
    // The small road leads straight there. The large one goes around, and in its middle over a small one that is marked
    // because it links two others.
    let flat = |from: i32, to: i32, y: i32| (from..=to).step_by(1000).map(|x| (x, y)).collect::<Vec<_>>();
    let steep = |x: i32| (3000..=12000).step_by(1000).map(|y| (x, y)).collect::<Vec<_>>();
    let (straight, west, link, east) = (flat(200, 65200, 3000), flat(200, 35200, 12000), flat(35200, 37200, 12000), flat(37200, 65200, 12000));
    let ups = [200, 65200].map(steep);
    let mut roads: Vec<Road> = [&west, &east, &ups[0], &ups[1]].map(|l| (Class::Secondary, 0, "", &l[..])).to_vec();
    roads.push((Class::Minor, 0, "", &straight));
    let fine: Vec<Road> = roads.iter().copied().chain([(Class::Service, 0, "", &link[..])]).collect();
    roads.push((Class::Service, flag::LABEL, "", &link));
    let m = country(&fine, &roads);
    let maps = Atlas::new(vec![Map::open(&m).unwrap()]);
    // How often it was asked how much memory is left, and the one time when there is none.
    static ASKED: AtomicUsize = AtomicUsize::new(0);
    static SHORT: AtomicUsize = AtomicUsize::new(0);
    let room = || if ASKED.fetch_add(1, Relaxed) == SHORT.load(Relaxed) { 0 } else { usize::MAX / 2 };
    let way = |short: usize| {
        ASKED.store(0, Relaxed);
        SHORT.store(short, Relaxed);
        let who = Rider { at: at(600, 3000), course: None, taste: Taste::default() };
        let w = rough(&mut Shelf::new(&maps, room), who, at(64800, 3000), &[], &[], false, &mut Effort::default());
        (w.map(|w| w.line.iter().any(|p| p.units_to(at(20000, 12000)) < 5000.0 * UNIT as f32)), ASKED.load(Relaxed))
    };
    let (around, asked) = way(usize::MAX);
    assert!(around == Some(false) && asked > 10, "{around:?} {asked}");
    let all: Vec<_> = (0..asked).map(|short| way(short).0).collect();
    assert!(all.iter().all(|a| a.is_some()), "no way: {all:?}");
    assert!(all.contains(&Some(true)), "never over the large road: {all:?}");
}

#[test]
fn with_little_memory_it_keeps_to_the_larger_roads_after_the_overview_led_nowhere_too() {
    // The overview knows one straight road, and that is closed. Far beside it there are a small one and, farther, a large one.
    let flat = |y: i32| (200..=65200).step_by(1000).map(|x| (x, y)).collect::<Vec<_>>();
    let steep = |x: i32| (3000..=16000).step_by(1000).map(|y| (x, y)).collect::<Vec<_>>();
    let (straight, small, large, ups) = (flat(3000), flat(13000), flat(16000), [200, 65200].map(steep));
    let shut: Vec<Road> = straight.windows(2).enumerate().map(|(i, w)| (Class::Secondary, if (20..45).contains(&i) { flag::NO_BIKES } else { 0 }, "", w)).collect();
    let mut fine: Vec<Road> = [&large, &ups[0], &ups[1]].map(|l| (Class::Secondary, 0, "", &l[..])).to_vec();
    fine.push((Class::Minor, 0, "", &small));
    fine.extend(shut);
    let m = country(&fine, &[(Class::Secondary, 0, "", &straight)]);
    let maps = Atlas::new(vec![Map::open(&m).unwrap()]);
    let who = Rider { at: at(600, 3000), course: None, taste: Taste::default() };
    let rooms: [(Room, i32); 2] = [(|| usize::MAX, 13000), (|| 800 << 10, 16000)];
    for (room, y) in rooms {
        let mut e = Effort::default();
        let r = find_and_tell(&maps, who, &Goal::To(at(64800, 3000)), room, &mut e).unwrap();
        assert!(e.first > 0 && e.hurried == (y == 16000), "{e:?}");
        assert!(r.pts.iter().any(|p| p.units_to(at(33200, y)) < 100.0), "{y}: {} m, {e:?}", r.length());
    }
}

#[test]
fn deep_in_a_forest_the_tracks_may_be_long() {
    // The place is 4 km from the last proper road, on a track; the start is on that road, 8 km away.
    let (road, track) = (steps((1000, 2000), (20000, 2000)), steps((20000, 2000), (20000, 11500)));
    let roads: [Road; 2] = [(Class::Minor, 0, "", &road), (Class::Track, 0, "", &track)];
    let m = country(&roads, &roads[..1]);
    let maps = Atlas::new(vec![Map::open(&m).unwrap()]);
    let k = at(0, 0).metres_per_unit() * UNIT as f32;
    for (from, to) in [((1500, 2000), (20000, 11000)), ((20000, 11000), (1500, 2000))] {
        let who = Rider { at: at(from.0, from.1), course: None, taste: Taste::default() };
        let r = find_and_tell(&maps, who, &Goal::To(at(to.0, to.1)), || usize::MAX, &mut Effort::default()).unwrap();
        assert!((r.length() / k - 27500.0).abs() < 100.0, "{}", r.length() / k);
    }
}
fn steps(a: (i32, i32), b: (i32, i32)) -> Vec<(i32, i32)> {
    let n = ((b.0 - a.0).abs() + (b.1 - a.1).abs()) / 500;
    (0..=n).map(|i| (a.0 + (b.0 - a.0) * i / n, a.1 + (b.1 - a.1) * i / n)).collect()
}

#[test]
fn without_the_memory_for_all_footpaths_of_a_city_a_way_leads_from_street_to_street() {
    // Paths everywhere between two streets that cross, and one path from the rider to the street.
    let small: Vec<[(i32, i32); 2]> = (0..2000).map(|i| (100 + i % 50 * 78, 100 + i / 50 * 90)).map(|(x, y)| [(x, y), (x + 40, y + 30)]).collect();
    let (flat, steep, path) = (steps((100, 3950), (8000, 3950)), steps((6000, 3950), (6000, 8000)), [(3000, 3950), (3000, 3850), (3050, 3800)]);
    let mut roads: Vec<Road> = small.iter().map(|l| (Class::Path, 0, "", &l[..])).collect();
    roads.extend([(Class::Path, 0, "", &path[..]), (Class::Minor, 0, "Long Street", &flat), (Class::Minor, 0, "Steep Street", &steep)]);
    let m = country(&roads, &[]);
    let maps = Atlas::new(vec![Map::open(&m).unwrap()]);
    let who = Rider { at: at(3050, 3800), course: None, taste: Taste::default() };
    let go = |room| find_and_tell(&maps, who, &Goal::To(at(6000, 7500)), room, &mut Effort::default()).unwrap();
    let (rich, poor) = (go(|| usize::MAX), go(|| 500 << 10));
    let k = at(0, 0).metres_per_unit();
    let off = [&rich, &poor].map(|r| r.pts[0].units_to(who.at) * k);
    assert!(off[0] < 1.0 && (20.0..80.0).contains(&off[1]), "{off:?}");
    // Every turn is told all the same.
    let told = |r: &Route| r.cues.iter().filter(|c| r.dist[c.point as usize] > 200.0).map(|c| (c.turn, c.road.clone())).collect::<Vec<_>>();
    assert_eq!(told(&rich), told(&poor));
    assert_eq!(told(&poor), [(Turn::Right, "Steep Street".into()), (Turn::Arrive, String::new())]);
}

#[test]
fn a_long_way_leads_around_what_the_overview_does_not_know_to_be_closed() {
    let flat = |from: i32, to: i32, y: i32| (from..=to).step_by(1000).map(|x| (x, y)).collect::<Vec<_>>();
    let steep = |x: i32| (2000..=12000).step_by(1000).map(|y| (x, y)).collect::<Vec<_>>();
    let (west, shut, east, south) = (flat(1000, 30000, 2000), flat(30000, 31000, 2000), flat(31000, 64000, 2000), flat(1000, 64000, 12000));
    let ups = [1000, 20000, 44000, 64000].map(steep);
    // Beside the closed piece a path goes up and down, still near the straight road and longer than the way around.
    let winding: Vec<(i32, i32)> = [(30000, 2000), (30200, 7800), (30400, 2300), (30600, 7800), (30800, 2300), (30900, 7800), (31000, 2000)]
        .windows(2).flat_map(|w| (0..6).map(|i| (w[0].0 + (w[1].0 - w[0].0) * i / 6, w[0].1 + (w[1].1 - w[0].1) * i / 6))).chain([(31000, 2000)]).collect();
    fn road(l: &[(i32, i32)]) -> Road<'_> {
        (Class::Secondary, 0, "", l)
    }
    let mut open = vec![road(&west[..]), road(&east), road(&south)];
    open.extend(ups.iter().map(|u| road(u)));
    let all: Vec<Road> = open.iter().copied().chain([road(&shut)]).collect();
    let k = at(0, 0).metres_per_unit() * UNIT as f32;
    let path: Road = (Class::Path, 0, "", &winding);
    for (what, extra, tries, units) in [("open", road(&shut), 0, 62000.0), ("closed", (Class::Secondary, flag::NO_BIKES, "", &shut[..]), 1, 82000.0), ("winding", path, 1, 82000.0), ("same overview", path, 1, 82000.0)] {
        let fine: Vec<Road> = open.iter().copied().chain([extra]).collect();
        // Even when the overview repeats itself, one more row of tiles
        // contains the better road. The detailed search must still find it.
        let straight = [road(&west), road(&shut), road(&east)];
        let m = country(&fine, if what == "same overview" { &straight } else { &all });
        let maps = Atlas::new(vec![Map::open(&m).unwrap()]);
        for (from, to) in [(1500, 63500), (63500, 1500)] {
            let who = Rider { at: at(from, 2010), course: None, taste: Taste::default() };
            let goal = Goal::To(at(to, 1990));
            let mut e = Effort::default();
            let r = find_and_tell(&maps, who, &goal, || usize::MAX, &mut e).unwrap();
            let mut plain = Effort { eager: Some(1.0), hurried: true, rough: f32::MAX, ..Effort::default() };
            let best = find_and_tell(&maps, who, &goal, || usize::MAX, &mut plain).unwrap();
            assert!((r.length() - best.length()).abs() < 5.0 && (r.length() / k - units).abs() < 300.0, "{what}: {} m, best {} m, {e:?}", r.length(), best.length());
            assert!(e.off == tries && e.first > 0 && plain.first == 0, "{what}: {e:?}");
        }
    }
}

#[test]
fn in_any_town_the_way_is_the_one_that_a_plain_search_finds() {
    let mut x = 7u32;
    let mut r = |n: i32| { x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223); (x >> 8) as i32 % n };
    let (mut same, mut none, mut other) = (0, 0, 0);
    let m_per_unit = at(0, 0).metres_per_unit();
    for town_no in 0..60 {
        // Corners that do not quite keep to a grid, with streets between most neighbours.
        const W: i32 = 8;
        const H: i32 = 5;
        let corners: Vec<(i32, i32)> = (0..W * H).map(|i| (i % W * 1000 + 300 + r(500), i / W * 750 + 200 + r(400))).collect();
        let mut lines: Vec<(Class, u8, [(i32, i32); 3])> = vec![];
        for i in 0..W * H {
            for to in [(i % W < W - 1).then_some(i + 1), (i / W < H - 1).then_some(i + W)].into_iter().flatten() {
                if r(100) < 78 {
                    let (a, b) = (corners[i as usize], corners[to as usize]);
                    let class = [Class::Minor, Class::Minor, Class::Tertiary, Class::Secondary, Class::Path, Class::Track][r(6) as usize];
                    let flags = [0, 0, 0, flag::ONEWAY, flag::BRIDGE][r(5) as usize];
                    let bend = ((a.0 + b.0) / 2 + r(120) - 60, (a.1 + b.1) / 2 + r(120) - 60);
                    lines.push((class, flags, if r(2) == 0 { [a, bend, b] } else { [b, bend, a] }));
                }
            }
        }
        let roads: Vec<Road> = lines.iter().map(|l| (l.0, l.1, "", &l.2[..])).collect();
        let m = town(&roads);
        let maps = Atlas::new(vec![Map::open(&m).unwrap()]);
        let all = Roads::load(&maps, &[(T, Need::All), ((T.0 + 1, T.1), Need::All)], || usize::MAX).unwrap();
        for _ in 0..12 {
            // Somewhere on a street, and beside it; now and then both on the same one.
            let mut place = |l: usize| { let (l, t) = (&lines[l].2, r(1000)); (l[0].0 + (l[1].0 - l[0].0) * t / 1000 + r(20), l[0].1 + (l[1].1 - l[0].1) * t / 1000 + r(20)) };
            let k = place(0).0 as usize * 31 % lines.len();
            let from = place(k);
            let to = place(if k.is_multiple_of(5) { k } else { (k * 7 + town_no) % lines.len() });
            let who = Rider { at: at(from.0, from.1), course: None, taste: Taste::default() };
            let goal = Goal::To(at(to.0, to.1));
            let a = all.way(who, &goal);
            let b = find_and_tell(&maps, who, &goal, || usize::MAX, &mut Effort { eager: Some(1.0), ..Effort::default() });
            match (a, b) {
                // It may begin or end on another street beside the place, if that is shorter.
                (Ok(a), Ok(b)) if (a.pts[0].units_to(b.pts[0])).max(a.pts[a.pts.len() - 1].units_to(b.pts[b.pts.len() - 1])) * m_per_unit > 1.0 => {
                    let off = b.pts[0].units_to(who.at).max(b.pts[b.pts.len() - 1].units_to(at(to.0, to.1))) * m_per_unit;
                    assert!(off < 25.0, "town {town_no}, {from:?} {to:?}: {off} m beside it");
                    other += 1;
                }
                (Ok(a), Ok(b)) => {
                    assert!((a.length() - b.length()).abs() < 6.0, "town {town_no}, {from:?} {to:?}: {} m, not {} m", b.length(), a.length());
                    same += 1;
                }
                (Err(_), Err(_)) => none += 1,
                // Only from another street.
                (Err(_), Ok(b)) if b.pts[0].units_to(who.at).max(b.pts[b.pts.len() - 1].units_to(at(to.0, to.1))) * m_per_unit < 25.0 => other += 1,
                (Ok(a), Err(e)) if a.length() < 30.0 && e == "You are there already" => {}
                (a, b) => panic!("town {town_no}, {from:?} {to:?}: {:?}, not {:?}", b.map(|r| r.length()), a.map(|r| r.length())),
            }
        }
    }
    assert!(same > 400 && other < 80, "{same} ways, {none} without, {other} to another street");
}

#[test]
fn a_line_is_cut_at_the_edge_of_its_tile() {
    let cut = |l: &[(i16, i16)]| {
        let (mut out, mut v) = (vec![], vec![]);
        clip(l, &mut out, |a, b| v.push((a, b)));
        v.into_iter().map(|(a, b)| out[a as usize..b as usize].to_vec()).collect::<Vec<_>>()
    };
    assert_eq!(cut(&[(10, 10), (20, 20), (30, 10)]), [vec![(10, 10), (20, 20), (30, 10)]]);
    // Out and in again: two pieces. Nothing of what is outside.
    assert_eq!(cut(&[(100, 100), (-100, 100), (-100, 200), (100, 200)]), [vec![(100, 100), (0, 100)], vec![(0, 200), (100, 200)]]);
    assert_eq!(cut(&[(-50, 100), (4146, 100)]), [vec![(0, 100), (4096, 100)]]);
    assert!(cut(&[(-50, 0), (-50, 4000), (-10, 5000)]).is_empty() && cut(&[]).is_empty() && cut(&[(5, 5)]).is_empty());
}

#[test]
fn a_track_gets_its_turns() {
    let m = town(&[
        (Class::Tertiary, 0, "", &[(100, 2000), (3000, 2003), (6000, 2000)]),
        (Class::Tertiary, flag::LABEL, "Main", &[(100, 2000), (6000, 2000)]),
        (Class::Minor, 0, "", &[(1000, 1998), (1000, 500)]),
        (Class::Minor, 0, "", &[(4600, 500), (4600, 3500)]),
        (Class::Minor, flag::LABEL, "Cross", &[(4600, 500), (4600, 3500)]),
        (Class::Path, 0, "", &[(2000, 2000), (2000, 2600)]),
    ]);
    let mut pts: Vec<Pt> = (0..30).map(|i| at(1003, 700 + i * 43)).collect();
    pts.extend((0..120).map(|i| at(1003 + i * 30, 1997 + i % 3)));
    pts.extend((1..40).map(|i| at(4598, 2000 + i * 30)));
    let r = Route::new("t".into(), pts, vec![], vec![]);
    let atlas = Atlas::new(vec![Map::open(&m).unwrap()]);
    let c = cues(&atlas, &r, || usize::MAX).unwrap();
    assert_eq!(c.iter().map(|c| (c.turn, c.road.as_str())).collect::<Vec<_>>(), [(Turn::Left, "Main"), (Turn::Right, "Cross"), (Turn::Arrive, "")]);
    assert!(cues(&Atlas::default(), &r, || usize::MAX).is_none());
}
