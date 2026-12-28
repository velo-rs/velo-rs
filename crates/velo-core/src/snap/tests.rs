use super::*;
use crate::geo::sin_cos_deg;
use crate::map::{Atlas, Map};
use crate::roads::cues;
use crate::roads::tests::{at, town, Road};
use alloc::vec;

/// A line as a receiver records it, a place every so many metres: for a while it is off to one side, then to another one.
fn recorded(line: &[(i32, i32)], off: f32, each: f32, seed: u32) -> Route {
    let exact = Route::new("".into(), line.iter().map(|p| at(p.0, p.1)).collect(), vec![], vec![]);
    let k = exact.pts[0].metres_per_unit();
    let wave = |d: f32, n: u32| {
        let turned = |long: f32, n: u32| sin_cos_deg(d / long * 360.0 + (seed * 97 + n * 131) as f32).0;
        (turned(410.0, n) * 0.7 + turned(90.0, n + 1) * 0.3) * off / k
    };
    let mut pts = vec![];
    let mut d = 0.0;
    while d < exact.length() {
        let p = on(&exact, d);
        pts.push(Pt::new(p.x + wave(d, 1) as i32, p.y + wave(d, 5) as i32));
        d += each;
    }
    Route::new("".into(), pts, vec![], vec![])
}
/// The turns of a track, and how many metres along it they are.
fn told(roads: &[Road], r: &Route) -> Vec<(Turn, String, i32)> {
    let m = town(roads);
    let c = cues(&Atlas::new(vec![Map::open(&m).unwrap()]), r, || usize::MAX).unwrap();
    assert!(matches!(c.last(), Some(c) if c.turn == Turn::Arrive) && c.windows(2).all(|w| w[0].point <= w[1].point), "{c:?}");
    c[..c.len() - 1].iter().map(|c| (c.turn, c.road.clone(), r.dist[c.point as usize] as i32)).collect()
}
fn kinds(t: &[(Turn, String, i32)]) -> Vec<(Turn, &str)> {
    t.iter().map(|t| (t.0, t.1.as_str())).collect()
}
/// Streets with names, 125 metres from one to the next.
fn blocks() -> Vec<(Class, u8, &'static str, Vec<(i32, i32)>)> {
    let mut v = vec![];
    for (i, (a, b)) in [("A", "One"), ("B", "Two"), ("C", "Three"), ("D", "Four"), ("E", "Five"), ("F", "Six")].into_iter().enumerate() {
        let k = 600 + 300 * i as i32;
        for (name, line) in [(a, vec![(300, k), (2400, k)]), (b, vec![(k, 300), (k, 2400)])] {
            v.push((Class::Minor, 0, "", line.clone()));
            v.push((Class::Minor, flag::LABEL, name, line));
        }
    }
    v
}

#[test]
fn a_shaky_track_gets_the_turns_of_the_streets() {
    let v = blocks();
    let streets: Vec<Road> = v.iter().map(|r| (r.0, r.1, r.2, &r.3[..])).collect();
    let line = [(400, 600), (900, 600), (900, 1200), (1800, 1200), (1800, 900), (2100, 900), (2100, 2300)];
    let want = [(Turn::Right, "Two"), (Turn::Left, "C"), (Turn::Left, "Five"), (Turn::Right, "B"), (Turn::Right, "Six")];
    for seed in 0..12 {
        for (off, each) in [(0.0, 8.0), (4.0, 5.0), (8.0, 8.0), (12.0, 6.0), (6.0, 40.0)] {
            let r = recorded(&line, off, each, seed);
            let t = told(&streets, &r);
            assert_eq!(kinds(&t), want, "{off} m off, every {each} m, seed {seed}");
            // And where they are: at the corners.
            for (c, d) in t.iter().zip([207, 456, 830, 954, 1079]) {
                assert!((c.2 - d).abs() < 25 + each as i32 / 2 + d / 12, "{:?}, {d}", c);
            }
        }
    }
}

#[test]
fn the_path_beside_a_road_is_not_the_road() {
    // Eight metres beside it all the way, and joined with it at each crossing.
    let roads: [Road; 7] = [
        (Class::Tertiary, 0, "", &[(100, 2000), (3000, 2000), (7000, 2000)]),
        (Class::Tertiary, flag::LABEL, "Main", &[(100, 2000), (7000, 2000)]),
        (Class::Cycleway, 0, "", &[(100, 2020), (3000, 2020), (7000, 2020)]),
        (Class::Minor, 0, "", &[(1500, 1000), (1500, 2000), (1500, 2020), (1500, 3000)]),
        (Class::Minor, 0, "", &[(3000, 1000), (3000, 2000), (3000, 2020), (3000, 3000)]),
        (Class::Minor, 0, "", &[(5000, 1000), (5000, 2000), (5000, 2020), (5000, 3000)]),
        (Class::Minor, flag::LABEL, "Cross", &[(5000, 1000), (5000, 3000)]),
    ];
    for seed in 0..12 {
        // On the road, on the path, and in between.
        for y in [2000, 2010, 2020] {
            let t = told(&roads, &recorded(&[(300, y), (5000, y), (5000, 1100)], 5.0, 7.0, seed));
            assert_eq!(kinds(&t), [(Turn::Left, "Cross")], "at {y}, seed {seed}");
        }
    }
}

#[test]
fn a_path_that_goes_straight_on_is_no_fork_of_the_road() {
    // The road bends a little to the right, and the path does not.
    let roads: [Road; 4] = [
        (Class::Tertiary, 0, "", &[(100, 2000), (3000, 2000), (6500, 3000)]),
        (Class::Tertiary, flag::LABEL, "Main", &[(100, 2000), (3000, 2000), (6500, 3000)]),
        (Class::Cycleway, 0, "", &[(3000, 2000), (6500, 2000)]),
        (Class::Cycleway, flag::LABEL, "Greenway", &[(3000, 2000), (6500, 2000)]),
    ];
    assert_eq!(kinds(&told(&roads, &recorded(&[(300, 2000), (3000, 2000), (6000, 2857)], 0.0, 8.0, 0))), []);
    // If that is a road as well, it is one.
    let two: Vec<Road> = roads.iter().map(|r| (Class::Tertiary, r.1, r.2, r.3)).collect();
    assert_eq!(kinds(&told(&two, &recorded(&[(300, 2000), (3000, 2000), (6000, 2857)], 0.0, 8.0, 0))), [(Turn::SlightRight, "Main")]);
    // Whoever leaves the road for the path has to know.
    let off: [Road; 3] = [
        (Class::Tertiary, 0, "", &[(100, 2000), (3000, 2000), (6500, 2000)]),
        (Class::Cycleway, 0, "", &[(3000, 2000), (6500, 3000)]),
        (Class::Cycleway, flag::LABEL, "Greenway", &[(3000, 2000), (6500, 3000)]),
    ];
    assert_eq!(kinds(&told(&off, &recorded(&[(300, 2000), (3000, 2000), (6000, 2857)], 0.0, 8.0, 0))), [(Turn::SlightRight, "Greenway")]);
}

#[test]
fn of_two_carriageways_it_is_the_one_with_the_right_direction() {
    let roads: [Road; 5] = [
        (Class::Primary, flag::ONEWAY, "", &[(100, 2000), (3000, 2000), (7000, 2000)]),
        (Class::Primary, flag::ONEWAY, "", &[(7000, 1970), (3000, 1970), (100, 1970)]),
        (Class::Primary, flag::LABEL, "Main", &[(100, 1985), (7000, 1985)]),
        (Class::Minor, 0, "", &[(3000, 1000), (3000, 1970), (3000, 2000), (3000, 3000)]),
        (Class::Minor, flag::LABEL, "Side", &[(3000, 1000), (3000, 3000)]),
    ];
    for seed in 0..12 {
        // Even right on the other one there is no turning round, and the turn off it is one turn.
        for y in [2000, 1985, 1970] {
            assert_eq!(kinds(&told(&roads, &recorded(&[(300, y), (6500, y)], 5.0, 7.0, seed))), [], "at {y}, seed {seed}");
            let t = told(&roads, &recorded(&[(300, y), (3000, y), (3000, 1100)], 5.0, 7.0, seed));
            assert_eq!(kinds(&t), [(Turn::Left, "Side")], "at {y}, seed {seed}");
        }
    }
}

#[test]
fn who_turns_round_is_told_so_and_who_stops_at_a_shop_is_not() {
    let v = blocks();
    let streets: Vec<Road> = v.iter().map(|r| (r.0, r.1, r.2, &r.3[..])).collect();
    for seed in 0..12 {
        let t = told(&streets, &recorded(&[(400, 600), (1650, 600), (400, 600)], 4.0, 6.0, seed));
        assert_eq!(kinds(&t), [(Turn::UTurn, "")], "seed {seed}");
        assert!((t[0].2 - 518).abs() < 40, "{t:?}");
        // Twelve metres into a side street and back again.
        let t = told(&streets, &recorded(&[(400, 600), (1200, 600), (1200, 630), (1200, 600), (2300, 600)], 3.0, 6.0, seed));
        assert_eq!(kinds(&t), [], "seed {seed}");
    }
}

#[test]
fn where_the_map_has_no_road_there_is_nothing_to_tell_and_then_it_goes_on() {
    let v = blocks();
    let streets: Vec<Road> = v.iter().map(|r| (r.0, r.1, r.2, &r.3[..])).collect();
    for seed in 0..12 {
        // Out of the streets across a field of half a kilometre, with a bend in it, and in again somewhere else.
        let line = [(400, 600), (1200, 600), (1200, 2400), (1200, 3000), (2100, 3000), (2100, 2400), (2100, 1500), (300, 1500)];
        let t = told(&streets, &recorded(&line, 4.0, 6.0, seed));
        assert_eq!(kinds(&t), [(Turn::Right, "Three"), (Turn::Left, "D")], "seed {seed}");
    }
}

#[test]
fn each_of_many_rounds_has_the_same_turns() {
    // Twelve kilometres in one town: more than is looked at together.
    let v = blocks();
    let streets: Vec<Road> = v.iter().map(|r| (r.0, r.1, r.2, &r.3[..])).collect();
    let round = [(1000, 600), (2100, 600), (2100, 2100), (600, 2100), (600, 600)];
    for seed in 0..3 {
        let line: Vec<(i32, i32)> = (0..16).flat_map(|_| round).chain([(1000, 600)]).collect();
        let r = recorded(&line, 5.0, 8.0, seed);
        assert!(r.length() > 1.4 * 8000.0);
        let one = [(Turn::Right, "Six"), (Turn::Right, "F"), (Turn::Right, "One"), (Turn::Right, "A")];
        assert_eq!(kinds(&told(&streets, &r)), one.repeat(16), "seed {seed}");
    }
}

#[test]
fn a_track_of_a_few_points_has_its_turns_at_them() {
    let v = blocks();
    let streets: Vec<Road> = v.iter().map(|r| (r.0, r.1, r.2, &r.3[..])).collect();
    // As somebody draws it: a point at each corner and nowhere else.
    let r = Route::new("".into(), [(400, 600), (1200, 600), (1200, 1500), (2300, 1500)].iter().map(|p| at(p.0, p.1)).collect(), vec![], vec![]);
    let m = town(&streets);
    let c = cues(&Atlas::new(vec![Map::open(&m).unwrap()]), &r, || usize::MAX).unwrap();
    assert_eq!(c.iter().map(|c| (c.point, c.turn, c.road.as_str())).collect::<Vec<_>>(), [(1, Turn::Right, "Three"), (2, Turn::Left, "D"), (3, Turn::Arrive, "")]);
}

/// How many turns such a line has, each time a little different.
fn counts(roads: &[Road], line: &[(i32, i32)], off: f32) -> Vec<usize> {
    (0..12).map(|seed| told(roads, &recorded(line, off, 7.0, seed)).len()).collect()
}

#[test]
fn what_runs_beside_the_road_forks_for_itself() {
    for (class, y, rides, turns) in [
        // Twelve metres beside it there is a path or a drive: on the road, on the other one and in between it is the road.
        (Class::Cycleway, 2030, &[2000, 2010, 2024, 2030][..], 0),
        (Class::Service, 2030, &[2000, 2010, 2024, 2030], 0),
        // Twice as far away it is not.
        (Class::Cycleway, 2060, &[2060], 1),
    ] {
        let (before, after, other) = ([(100, y), (3000, y)], [(3000, y), (3060, y - 11), (3120, y), (7000, y)], [(3000, y), (3060, y + 11), (3300, y + 370)]);
        let roads: [Road; 4] = [(Class::Tertiary, 0, "", &[(100, 2000), (7000, 2000)]), (class, 0, "", &before), (class, 0, "", &after), (class, 0, "", &other)];
        for &at in rides {
            assert_eq!(counts(&roads, &[(300, at), (6500, at)], 3.0), [turns; 12], "{class:?} at {y}, ridden at {at}");
        }
    }
}

#[test]
fn drifting_over_to_the_path_for_a_moment_is_no_change_to_it() {
    // Side streets join the road with the path beside it.
    let across = [1500, 3000, 3200, 3400, 3600, 5000].map(|x| [(x, 1000), (x, 2000), (x, 2040), (x, 3000)]);
    let [road, path] = [2000, 2040].map(|y| [100, 1500, 3000, 3200, 3400, 3600, 5000, 7000].map(|x| (x, y)));
    let mut roads: Vec<Road> = vec![(Class::Tertiary, 0, "", &road), (Class::Cycleway, 0, "", &path)];
    roads.extend(across.iter().map(|l| (Class::Minor, 0, "", &l[..])));
    let drift = |long: i32| [(300, 2000), (3000, 2000), (3060, 2050), (3060 + long, 2050), (3120 + long, 2000), (6500, 2000)];
    assert_eq!(counts(&roads, &drift(200), 2.0), [0; 12]);
    // Whoever stays there for a quarter of a kilometre has changed to it, and back again.
    assert!(counts(&roads, &drift(600), 2.0).iter().all(|n| *n >= 2));
}

#[test]
fn nobody_rides_against_the_arrows_where_another_road_will_do() {
    // A road leaves only the other carriageway, at an angle that has to be told.
    let roads: [Road; 4] = [
        (Class::Primary, flag::ONEWAY, "", &[(100, 2000), (7000, 2000)]),
        (Class::Primary, flag::ONEWAY, "", &[(7000, 1970), (3120, 1970), (3060, 1981), (3000, 1970)]),
        (Class::Primary, flag::ONEWAY, "", &[(3000, 1970), (100, 1970)]),
        (Class::Primary, 0, "", &[(3000, 1970), (3060, 1959), (3300, 1600)]),
    ];
    for y in [2000, 1985, 1980, 1970] {
        assert_eq!(counts(&roads, &[(300, y), (6500, y)], 3.0), [0; 12], "at {y}");
    }
    // Without the right one it can only have been the wrong one.
    assert_eq!(counts(&roads[1..], &[(300, 1970), (6500, 1970)], 3.0), [1; 12]);
}

#[test]
fn a_line_between_two_streets_is_on_neither_of_them() {
    let roads: [Road; 3] = [
        (Class::Minor, 0, "", &[(100, 2000), (3000, 2000), (3000, 2160), (6500, 2160)]),
        (Class::Minor, 0, "", &[(3000, 1000), (3000, 2000)]),
        (Class::Minor, 0, "", &[(3000, 2160), (3000, 3000)]),
    ];
    // Some thirty metres from both.
    for y in [2070, 2080, 2090] {
        assert_eq!(counts(&roads, &[(300, y), (6300, y)], 2.0), [0; 12], "at {y}");
    }
    assert_eq!(counts(&roads, &[(300, 2000), (3000, 2000), (3000, 2160), (6300, 2160)], 2.0), [2; 12]);
}

#[test]
fn the_other_side_of_a_hairpin_is_far_away() {
    // Twelve metres apart, and the receiver is off by nearly as much.
    let bend = [(100, 2000), (2000, 2000), (4000, 2000), (4015, 2015), (4000, 2030), (100, 2030)];
    let roads: [Road; 2] = [(Class::Minor, 0, "", &bend), (Class::Minor, 0, "", &[(2000, 2000), (2000, 1000)])];
    for seed in 0..12 {
        let r = recorded(&[(500, 2030), (4000, 2030), (4015, 2015), (4000, 2000), (2000, 2000), (2000, 1200)], 9.0, 6.0, seed);
        let t = told(&roads, &r);
        assert_eq!(kinds(&t), [(Turn::Right, "")], "seed {seed}");
        let near = r.pts.iter().map(|p| p.units_to(at(2000, 2000))).fold(f32::MAX, f32::min) * at(0, 0).metres_per_unit();
        assert!(near < 15.0 && (r.length() - t[0].2 as f32 - 332.0).abs() < 40.0, "seed {seed}: {t:?} of {}", r.length());
    }
}

#[test]
fn a_corner_that_is_cut_is_one_however_short_the_pieces_of_road_are() {
    // Every seven metres a path leaves one of the two streets.
    let (x, y) = ([1, 2, 3, 4, 5, 6, 7].map(|i| 3000 - 16 * i), [1, 2, 3, 4, 5, 6, 7].map(|i| 2000 + 16 * i));
    let a: Vec<(i32, i32)> = [100].into_iter().chain(x.into_iter().rev()).chain([3000, 6000]).map(|x| (x, 2000)).collect();
    let b: Vec<(i32, i32)> = [1000, 2000].into_iter().chain(y).chain([3900]).map(|y| (3000, y)).collect();
    let paths: Vec<[(i32, i32); 2]> = x.map(|x| [(x, 2000), (x, 1800)]).into_iter().chain(y.map(|y| [(3000, y), (3200, y)])).collect();
    let mut roads: Vec<Road> = vec![(Class::Minor, 0, "", &a), (Class::Minor, 0, "", &b)];
    roads.extend(paths.iter().map(|p| (Class::Path, 0, "", &p[..])));
    for cut in [20, 40, 60, 80] {
        assert_eq!(counts(&roads, &[(300, 2000), (3000 - cut, 2000), (3000, 2000 + cut), (3000, 3600)], 3.0), [1; 12], "cut by {cut}");
    }
}

#[test]
fn a_corner_with_a_drive_beside_it_is_told_once() {
    // Both junctions are part of the same bend, eight metres apart. The points of the track are farther apart than that.
    let roads: [Road; 3] = [
        (Class::Minor, 0, "", &[(100, 2000), (2980, 2000), (3000, 2000), (6000, 2000)]),
        (Class::Minor, 0, "", &[(3000, 1000), (3000, 2000), (3000, 3900)]),
        (Class::Minor, 0, "", &[(2980, 2000), (2980, 1800)]),
    ];
    for each in [8.0, 15.0, 20.0, 30.0] {
        for seed in 0..12 {
            let t = told(&roads, &recorded(&[(300, 2000), (3000, 2000), (3000, 3600)], 2.0, each, seed));
            assert_eq!(kinds(&t), [(Turn::Right, "")], "every {each} m, seed {seed}");
        }
    }
}

#[test]
fn a_turn_lies_between_the_ends_of_the_track_and_at_the_nearer_point() {
    let v = blocks();
    let streets: Vec<Road> = v.iter().map(|r| (r.0, r.1, r.2, &r.3[..])).collect();
    let fork: [Road; 2] = [(Class::Minor, 0, "", &[(100, 2000), (3000, 2000), (7000, 2000)]), (Class::Minor, 0, "", &[(3000, 2000), (7000, 3865)])];
    for (roads, line, turn, point) in [
        // The corner is nearest to where the track begins, or to where it ends.
        (&streets[..], &[(520, 600), (600, 700), (600, 1000)][..], Turn::Right, 1),
        (&streets[..], &[(600, 1000), (600, 700), (520, 600)][..], Turn::Left, 1),
        // Few points, and none of them near the fork: forty metres before it and sixty after, and the other way round.
        (&fork[..], &[(300, 2000), (2904, 2000), (3131, 2061), (6000, 3399)][..], Turn::SlightRight, 1),
        (&fork[..], &[(300, 2000), (2855, 2000), (3087, 2041), (6000, 3399)][..], Turn::SlightRight, 2),
    ] {
        let m = town(roads);
        let r = Route::new("".into(), line.iter().map(|p| at(p.0, p.1)).collect(), vec![], vec![]);
        let c = cues(&Atlas::new(vec![Map::open(&m).unwrap()]), &r, || usize::MAX).unwrap();
        assert_eq!(c.iter().map(|c| (c.turn, c.point as usize)).collect::<Vec<_>>(), [(turn, point), (Turn::Arrive, line.len() - 1)], "{line:?}");
    }
}

#[test]
fn two_turns_where_one_part_ends_and_the_next_begins_stay_two() {
    // Once around a ring of eight kilometres, off it and soon off that road as well.
    let roads: [Road; 4] = [
        (Class::Minor, 0, "", &[(2000, 500), (7500, 500), (7500, 3500), (500, 3500), (500, 500), (2000, 500)]),
        (Class::Minor, 0, "", &[(2000, 500), (2000, 620)]),
        (Class::Minor, 0, "", &[(2000, 620), (2000, 1500)]),
        (Class::Minor, 0, "", &[(2000, 620), (2300, 1200)]),
    ];
    let mut seen = vec![];
    for from in (2700..3500).step_by(50) {
        let line = [(from, 500), (7500, 500), (7500, 3500), (500, 3500), (500, 500), (2000, 500), (2000, 620), (2300, 1200)];
        let t = told(&roads, &recorded(&line, 0.0, 8.0, 0));
        assert_eq!(kinds(&t), [(Turn::Right, ""), (Turn::SlightLeft, "")], "from {from}");
        seen.push(t[0].2);
    }
    // The part that is looked at twice is among them.
    assert!(seen.iter().any(|d| (7760..7830).contains(d)), "{seen:?}");
}
