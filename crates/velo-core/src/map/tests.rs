use super::*;
use crate::bytes::*;
use alloc::vec;

fn sample() -> Vec<u8> {
    let mut t = Vec::new();
    put_var(&mut t, 1);
    put_string(&mut t, "Rue de l'Église");
    t.extend([Class::Minor as u8, flag::NAME]);
    put_var(&mut t, 0);
    put_var(&mut t, 2);
    for v in [100, 200, -50, 4000] {
        put_svar(&mut t, v);
    }
    t.extend([Class::Water as u8, 0]);
    put_var(&mut t, 1);
    put_var(&mut t, 3);
    for v in [0, 0, 10, 0, 0, 10] {
        put_svar(&mut t, v);
    }
    t.extend([Class::Peak as u8, 0]);
    put_svar(&mut t, 7);
    put_svar(&mut t, 8);
    t
}

#[test]
fn decodes_lines_areas_and_places() {
    let t = Tile::decode(&sample());
    assert_eq!(t.features.len(), 3);
    assert_eq!(t.text(t.features[0].name), Some("Rue de l'Église"));
    assert_eq!(t.ring(t.features[0].rings.0), &[(100, 200), (50, 4200)]);
    assert_eq!(t.features[0].bbox, (50, 200, 100, 4200));
    assert_eq!(t.ring(t.features[1].rings.0).len(), 3);
    assert_eq!(t.ring(t.features[2].rings.0), &[(7, 8)]);
}

#[test]
fn two_shares_become_one_tile() {
    let mut b = Vec::new();
    put_var(&mut b, 2);
    put_string(&mut b, "Other");
    put_string(&mut b, "Rue de l'Église");
    // The same road, with its name in another place; another road there; and a peak with a name.
    for (n, x) in [(1, 100), (0, 101)] {
        b.extend([Class::Minor as u8, flag::NAME]);
        put_var(&mut b, n);
        put_var(&mut b, 2);
        [x, 200, -50, 4000].iter().for_each(|v| put_svar(&mut b, *v));
    }
    b.extend([Class::Peak as u8, flag::NAME]);
    put_var(&mut b, 0);
    [70, 80].iter().for_each(|v| put_svar(&mut b, *v));
    let t = Tile::decode(&merge(&sample(), &b).unwrap());
    assert_eq!(t.features.len(), 5);
    assert_eq!(t.features[3..].iter().map(|f| (f.class, t.text(f.name).unwrap(), t.ring(f.rings.0)[0])).collect::<Vec<_>>(), [(Class::Minor, "Other", (101, 200)), (Class::Peak, "Other", (70, 80))]);
    // With itself it stays what it was, and damage gives nothing or something, never a crash.
    assert_eq!(merge(&sample(), &sample()).map(|m| Tile::decode(&m).features.len()), Some(3));
    for i in 0..b.len() {
        let mut d = b.clone();
        d[i] ^= 0x55;
        let _ = (merge(&sample(), &d), merge(&d, &sample()), merge(&b[..i], &sample()), merge(&sample(), &b[..i]));
    }
}

#[test]
fn the_list_of_squares_finds_the_same_maps_as_a_look_at_all() {
    // Many small maps on squares next to each other, two on the same one, and a large one across them.
    let level = |zoom: u8, tx0: u32, ty0: u32, cols: u32, rows: u32| Level { zoom, tx0, ty0, cols, rows, index: 0 };
    let map = |levels: Vec<Level>| {
        let l = levels[levels.len() - 1];
        let d = WORLD_BITS - l.zoom as u32;
        let bounds = Rect { x0: (l.tx0 << d) as i32, y0: (l.ty0 << d) as i32, x1: ((l.tx0 + l.cols) << d) as i32, y1: ((l.ty0 + l.rows) << d) as i32 };
        Map { data: Source::Memory(&[]), name: String::new(), len: 0, bounds, date: 0, part: 0, raw_overview: false, levels }
    };
    let square = |x: u32, y: u32| map(vec![level(14, x << 5, y << 5, 32, 32), level(12, x << 3, y << 3, 8, 8), level(9, x, y, 1, 1)]);
    let mut maps: Vec<Map> = (0..40).map(|i| square(270 - i % 8, 180 + i / 8)).collect();
    maps.push(square(265, 181));
    maps.push(map(vec![level(14, (264 << 5) + 7, 181 << 5, 90, 40), level(12, (264 << 3) + 1, 181 << 3, 24, 10), level(9, 264, 181, 3, 2)]));
    let atlas = Atlas::new(maps);
    assert_eq!((atlas.0.squares.len(), atlas.0.others.len()), (41, 1));
    for (zoom, tx, ty) in (260..274).flat_map(|x| (178..188).map(move |y| (x, y))).flat_map(|(x, y)| [(9, x, y), (12, (x << 3) + 5, (y << 3) + 1), (14, (x << 5) + 31, y << 5)]) {
        let has = |m: &&Map| m.levels.iter().any(|l| l.zoom == zoom && (l.tx0..l.tx0 + l.cols).contains(&tx) && (l.ty0..l.ty0 + l.rows).contains(&ty));
        let mut found: Vec<usize> = atlas.near(zoom, tx, ty).filter(has).map(|m| m as *const Map as usize).collect();
        found.sort_unstable();
        let all: Vec<usize> = atlas.maps().iter().filter(has).map(|m| m as *const Map as usize).collect();
        assert_eq!(found, all, "{zoom} {tx} {ty}");
        let d = WORLD_BITS - zoom as u32;
        let p = Pt::new((tx << d) as i32 + 9, (ty << d) as i32 + 9);
        assert_eq!(atlas.covers(p), atlas.maps().iter().any(|m| m.bounds.contains(p)));
    }
    assert!(!Atlas::default().covers(Pt::new(5, 5)));
}

#[test]
fn a_pass_with_a_road_is_told_from_one_without() {
    let mut t = Vec::new();
    put_var(&mut t, 0);
    // A road and a path, both 1,000 units long, and a pass near each of them.
    for (class, y) in [(Class::Tertiary, 100), (Class::Path, 900)] {
        t.extend([class as u8, 0]);
        put_var(&mut t, 2);
        [0, y, 1000, 0].iter().for_each(|v| put_svar(&mut t, *v));
    }
    for (class, y) in [(Class::Pass, 120), (Class::Pass, 910), (Class::Peak, 110), (Class::Pass, 125)] {
        t.extend([class as u8, 0]);
        put_svar(&mut t, 500);
        put_svar(&mut t, y);
    }
    let mut t = Tile::decode(&t);
    assert_eq!(t.features.len(), 6);
    t.find_road_passes(21.0);
    let road: Vec<bool> = t.features.iter().map(|f| f.flags & flag::ROAD != 0).collect();
    assert_eq!(road, [false, false, true, false, false, false], "only the pass that is near enough to the road");
}

fn tile_of(lines: &[(Class, u8, [i32; 4])]) -> Vec<u8> {
    let mut t = Vec::new();
    put_var(&mut t, 0);
    for (class, flags, l) in lines {
        t.extend([*class as u8, *flags]);
        put_var(&mut t, 2);
        l.iter().for_each(|v| put_svar(&mut t, *v));
    }
    t
}
#[test]
fn pavements_crossings_and_platforms_are_not_shown_but_paths_are() {
    // Each line is a point and the way to the other one. A road, a railway, and paths in all places.
    let gone = [
        (Class::Path, 0, [200, 1025, 2600, 0]),
        (Class::Path, 0, [200, 975, 40, 0]),
        (Class::Path, 0, [1500, 980, 0, 40]),
        (Class::Path, 0, [1900, 2020, 300, 0]),
        // Along the border of the tile, where the fields end.
        (Class::Path, 0, [4090, 100, 0, 800]),
    ];
    let stay = [
        (Class::Path, 0, [1500, 1000, 0, 400]),
        (Class::Path, 0, [200, 1070, 2600, 0]),
        (Class::Path, 0, [500, 3000, 900, 700]),
        // It joins two roads, so it is one for the eye.
        (Class::Path, flag::LABEL, [600, 1020, 300, 0]),
        (Class::Cycleway, 0, [200, 1020, 2600, 0]),
    ];
    let roads = [(Class::Minor, 0, [100, 1000, 3000, 0]), (Class::Rail, 0, [100, 2000, 3000, 0]), (Class::Tertiary, 0, [4094, 0, 0, 4000])];
    let data = tile_of(&[&roads[..], &gone, &stay].concat());
    let mut t = Tile::decode(&data);
    assert_eq!(t.features.len(), 13);
    t.drop_pavements(30.0);
    let left: Vec<(Class, (i16, i16))> = t.features.iter().map(|f| (f.class, t.ring(f.rings.0)[0])).collect();
    assert_eq!(left, [&roads[..], &stay].concat().iter().map(|l| (l.0, (l.2[0] as i16, l.2[1] as i16))).collect::<Vec<_>>());
    // Without the layer only what joins two roads is read at all.
    let t = Tile::decode_shown(&data, false);
    assert_eq!(t.features.iter().filter(|f| f.class == Class::Path).map(|f| f.flags).collect::<Vec<_>>(), [flag::LABEL]);
    assert_eq!((t.features.len(), t.pts.len()), (5, 10));
}
#[test]
fn fields_grow_to_all_sides_and_not_around_the_border() {
    let mut f = Fields::new().unwrap();
    for (x, y) in [(1000, 1000), (0, 0), (4095, 2000), (-1, 50), (50, 4096)] {
        f.set(x, y);
    }
    f.widen(2);
    let around = |x: i32, y: i32| (-4..=4).flat_map(|j| (-4..=4).map(move |i| (i, j))).filter(|(i, j)| f.get(x + 8 * i, y + 8 * j)).count();
    assert_eq!((around(1000, 1000), around(0, 0), around(4095, 2000), around(0, 2000), around(48, 4080)), (25, 9, 15, 0, 0));
    assert!(f.get(1016, 984) && !f.get(1024, 1000) && !f.get(1000, 975));
}
#[test]
fn the_walks_of_a_small_park_are_short_and_long_paths_are_not() {
    let t = tile_of(&[
        (Class::Minor, 0, [100, 100, 3000, 0]),
        (Class::Path, 0, [500, 1000, 200, 0]),
        (Class::Path, 0, [700, 1000, 0, 200]),
        (Class::Path, 0, [500, 2000, 2000, 0]),
        (Class::Path, flag::LABEL, [500, 3000, 200, 0]),
    ]);
    let mut t = Tile::decode(&t);
    t.hide_scraps(300.0, 300.0, 20.0, true);
    let flags: Vec<u8> = t.features.iter().filter(|f| f.class == Class::Path).map(|f| f.flags).collect();
    assert_eq!(flags, [flag::SHORT, flag::SHORT, 0, flag::LABEL]);
    let hidden = |i: usize, mpp: f32| crate::shown::hidden(&t.features[i], mpp);
    assert!(hidden(1, 7.0) && !hidden(1, 4.0) && !hidden(3, 7.0));
}

#[test]
fn scraps_of_cycleways_are_not_shown_but_short_cuts_are() {
    let mut t = Vec::new();
    put_var(&mut t, 0);
    // Two streets, 200 apart, and cycleways: across one of them, from one to the other, in the open, a long one in the
    // open, and one that goes on in the next tile.
    let lines = [
        (Class::Minor, [100, 1000, 3000, 0]),
        (Class::Minor, [100, 1200, 3000, 0]),
        (Class::Cycleway, [500, 990, 0, 20]),
        (Class::Cycleway, [900, 1000, 0, 200]),
        (Class::Cycleway, [900, 2000, 0, 100]),
        (Class::Cycleway, [900, 2500, 900, 0]),
        (Class::Cycleway, [4050, 3000, 46, 0]),
    ];
    for (class, l) in lines {
        t.extend([class as u8, 0]);
        put_var(&mut t, 2);
        l.iter().for_each(|v| put_svar(&mut t, *v));
    }
    let mut t = Tile::decode(&t);
    assert_eq!(t.features.len(), 7);
    t.hide_scraps(300.0, 300.0, 20.0, true);
    let ways: Vec<u8> = t.features.iter().filter(|f| f.class == Class::Cycleway).map(|f| f.flags).collect();
    let gone = flag::SHORT | flag::LABEL;
    assert_eq!(ways, [gone, flag::SHORT, gone, 0, 0]);
}

#[test]
fn a_name_that_does_not_end_is_cut() {
    let mut t = Vec::new();
    put_var(&mut t, 2);
    put_string(&mut t, &"é".repeat(9000));
    put_string(&mut t, "Rue");
    let t = Tile::decode(&t);
    assert_eq!((t.text(0).unwrap().len(), t.text(1)), (254, Some("Rue")));
}

#[test]
fn any_truncation_or_flipped_byte_is_survived() {
    let s = sample();
    for n in 0..s.len() {
        Tile::decode(&s[..n]);
        for v in [0u8, 0x7f, 0x80, 0xff] {
            let mut d = s.clone();
            d[n] = v;
            Tile::decode(&d);
        }
    }
    assert!(Map::open(&s).is_err());
    assert!(Map::open(b"VMAP\x01\x00\xff\xff").is_err());
}
