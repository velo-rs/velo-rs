//! What the next start finds when the power goes, tried at every single step of everything that is written, and when the chip
//! is full.
use super::*;
use crate::desk::Desk;
use disk::{cut_after, restart, steps_of, Rest};
use std::sync::atomic::AtomicU64;
use tests::map_of;
use velo_core::log::{point, totals, Point};
use velo_core::mvt::Converter;
use velo_core::net::{NetEvent, Request};
use velo_core::online::Plan;
use velo_core::package::{sample, At};
use velo_core::ride::Ride as Riding;
use velo_core::storage::Job;
use whole::{Keeper, Kept, Record, Sorter};

/// 14 July 2026, 07:33 UTC.
const START: u32 = 1_784_014_380;

struct Folder(PathBuf);
impl Folder {
    fn new(tag: &str) -> Self {
        let p = std::env::temp_dir().join(format!("velo-cuts-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        Self(p)
    }
    fn library(&self) -> Arc<Library> {
        Arc::new(Library::new(&self.0, |_| Some((4 << 30, 3 << 30))))
    }
    /// All that lies in our folder, except the folders themselves.
    fn files(&self) -> Vec<String> {
        fn walk(p: &Path, v: &mut Vec<String>) {
            for e in std::fs::read_dir(p).into_iter().flatten().flatten() {
                if e.path().is_dir() { walk(&e.path(), v) } else { v.push(e.file_name().to_string_lossy().into_owned()) }
            }
        }
        let mut v = vec![];
        walk(&self.0.join(OURS), &mut v);
        v.sort();
        v
    }
}
impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Does the same on a fresh chip again and again, and each time the power goes one step later, until it does not go any more.
/// `doing` says how much of it was reported as done. `after` looks at what the next start finds.
fn at_every_step(tag: &str, before: impl Fn(&Arc<Library>) + Sync, doing: impl Fn(&Arc<Library>) -> usize + Sync, after: impl Fn(&Arc<Library>, &Folder, usize) + Sync) {
    let f = Folder::new(tag);
    before(&f.library());
    let steps = steps_of(|| _ = doing(&f.library()));
    assert!(steps.len() > 3, "there is nothing to interrupt");
    // In the middle of writing a long file one step is like the other: a few of them will do.
    let dull = |i: usize| steps.len() > 100 && !i.is_multiple_of(41) && i > 1 && steps.get(i - 2..i + 3).is_some_and(|s| s.iter().all(|w| *w));
    let one = |rest: Rest, step: usize| {
        let f = Folder::new(&format!("{tag}-{rest:?}"));
        before(&f.library());
        cut_after(step, rest);
        let done = doing(&f.library());
        assert_eq!(restart(), step < steps.len(), "it takes as many steps as before");
        let l = f.library();
        l.tidy();
        println!("{rest:?} of step {step}: {done} done, {:?}", f.files());
        after(&l, &f, done);
        assert!(!f.files().iter().any(|n| n.ends_with(PART) || n.ends_with(OLD)), "nothing half done stays: {:?}", f.files());
    };
    std::thread::scope(|s| {
        for rest in [Rest::Nothing, Rest::Half, Rest::All] {
            let (one, dull, steps) = (&one, &dull, &steps);
            s.spawn(move || (0..=steps.len()).filter(|i| !dull(*i)).for_each(|step| one(rest, step)));
        }
    });
}

/// Seconds of a ride as the app hands them over, eight metres each.
fn seconds(day: u32, from: u32, n: u32) -> Vec<u8> {
    let (mut ride, mut v) = (Riding::default(), vec![]);
    for i in from..from + n {
        (ride.metres, ride.moving_ms, ride.elapsed_ms) = (i as f32 * 8.0, i * 1000, i * 1000);
        v.extend(point(&at(day, i)));
    }
    v.extend(totals(START + day * 86_400 + from + n - 1, &ride));
    v
}
fn at(day: u32, i: u32) -> Point {
    Point { at: START + day * 86_400 + i, pos: Pt::from_lat_lon(46.0 + i as f64 * 7e-5, 7.0 + day as f64), mps: 8.0, height: Some(500.0), metres: i as f32 * 8.0, ..Default::default() }
}
/// Which seconds of which day are in a file, and that they are where they were ridden.
fn read(l: &Library, name: &str) -> (u32, Vec<u32>) {
    let r = fit::read(&std::fs::read(l.path(Ride, name, "fit").unwrap()).unwrap(), true).unwrap();
    let day = (r.start - START) / 86_400;
    // Every second is a new place, seven thousand times finer than a degree.
    let second = |p: &Pt| ((p.to_lat_lon().0 - 46.0) / 7e-5).round() as u32;
    let s: Vec<u32> = r.pts.iter().map(second).collect();
    for (p, s) in r.pts.iter().zip(&s) {
        assert!(p.units_to(at(day, *s).pos) * p.metres_per_unit() < 0.5, "{name}: second {s} is somewhere else");
    }
    (day, s)
}

#[test]
fn a_ride_loses_only_what_was_being_written() {
    let doing = |l: &Arc<Library>| {
        let saved = (0..3).take_while(|n| l.append_log([seconds(0, n * 5 + 10, 5)]).is_ok()).count();
        saved + (saved == 3 && l.end_log(true, 0).is_ok()) as usize
    };
    at_every_step("ride", |_| (), doing, |l, f, done| {
        // Either it is still going on, or it is over; never both, and never neither.
        let going = l.unfinished().map(|u| u.points as usize);
        l.save_ended();
        match (going, l.rides().len()) {
            (Some(points), 0) => {
                assert!(points >= done * 5, "{points} seconds after {done} pieces");
                l.append_log([seconds(0, 40, 5)]).unwrap();
                assert!(l.end_log(true, 0).unwrap().is_some());
            }
            (None, 0) => {
                // The power went before the first piece was safe.
                assert_eq!(done, 0);
                l.append_log([seconds(0, 40, 5)]).unwrap();
                assert!(l.end_log(true, 0).unwrap().is_some());
            }
            (None, 1) => assert!(done >= 3, "it was over after {done} pieces"),
            other => panic!("{other:?}"),
        }
        let (r, saved) = (l.rides(), read(l, &l.rides()[0].name).1);
        assert_eq!(r.len(), 1);
        assert!((10..10 + done.min(3) as u32 * 5).all(|s| saved.contains(&s)) && saved.is_sorted_by(|a, b| a < b), "{saved:?}");
        assert!(l.unfinished().is_none() && l.save_ended() == 0);
        assert!(f.files().iter().all(|n| !n.ends_with(".log")), "{:?}", f.files());
    });
}

#[test]
fn a_ride_that_is_not_wanted_does_not_come_back_as_a_file() {
    let begun = |l: &Arc<Library>| l.append_log([seconds(0, 10, 20)]).unwrap();
    at_every_step("discard", |_| (), |l| (l.append_log([seconds(0, 10, 20)]).is_ok() && l.end_log(false, 0).is_ok()) as usize, |l, _, done| {
        assert!(l.rides().is_empty() && (done == 0 || l.unfinished().is_none()));
        // The rider discards it once more.
        l.end_log(false, 0).unwrap();
        begun(l);
        assert_eq!(l.unfinished().unwrap().points, 20);
    });
}

fn way(name: &str, km: i32) -> RouteData {
    RouteData::new(name.into(), (0..km).map(|i| Pt::new(500_000 + i * 90_000, 600_000)).collect(), vec![], vec![])
}

#[test]
fn a_route_that_is_replaced_is_there_afterwards_the_old_one_or_the_new_one() {
    let before = |l: &Arc<Library>| drop(l.save_route("Loop", &way("Loop", 20)).unwrap());
    at_every_step("route", before, |l| l.save_route("Loop", &way("Loop", 40)).is_ok() as usize, |l, _, done| {
        let r = l.routes();
        assert_eq!(r.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(), ["Loop"]);
        let n = l.route("Loop").unwrap().pts.len();
        assert!(n == 40 || n == 20 && done == 0, "{n} points");
        // And it goes on as if nothing had been.
        l.save_route("Loop", &way("Loop", 60)).unwrap();
        assert_eq!((l.routes().len(), l.route("Loop").unwrap().pts.len()), (1, 60));
    });
}

#[test]
fn a_route_that_gets_another_name_keeps_one_of_the_two() {
    for to in ["Tour", "loop"] {
        let before = |l: &Arc<Library>| drop(l.save_route("Loop", &way("Loop", 20)).unwrap());
        at_every_step(&format!("name-{to}"), before, |l| l.rename_route("Loop", to).is_ok() as usize, |l, _, done| {
            let r = l.routes();
            assert_eq!(r.len(), 1);
            assert!(r[0].name == to || r[0].name == "Loop" && done == 0, "{}", r[0].name);
            assert_eq!(l.route(&r[0].name).unwrap().pts, way("", 20).pts);
        });
    }
}

/// Free bytes of the chip in the tests that change them, one for each.
static FREE: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];
thread_local!(static ROOM: std::cell::Cell<u64> = const { std::cell::Cell::new(3 << 30) });
fn free(n: usize, bytes: u64) {
    FREE[n].store(bytes, Relaxed);
}

#[test]
fn a_chip_full_of_maps_still_records_the_ride() {
    let f = Folder::new("full");
    let l = Library::new(&f.0, |_| Some((4 << 30, FREE[0].load(Relaxed))));
    // Maps may fill it down to what is kept free, and then there is no room for anything else of theirs.
    free(0, KEEP_FREE);
    assert!(l.save_route("Loop", &way("Loop", 20)).is_err());
    let mut d = l.create("x").unwrap();
    assert!(d.write_all(&[0; 11]).is_err());
    drop(d);
    for n in 0..20 {
        assert_eq!(l.append_log([seconds(0, n * 5 + 10, 5)]), Ok(()));
    }
    let name = l.end_log(true, 0).unwrap().unwrap();
    assert_eq!(read(&l, &name), (0, (10..110).collect()));
    // Only when there is nothing left at all.
    free(0, 1000);
    assert!(l.append_log([seconds(1, 10, 5)]).unwrap_err().contains("not recorded"));
    // If nobody knows how much is free, it is worth a try.
    let l = Library::new(&f.0, |_| None);
    assert_eq!(l.append_log([seconds(1, 10, 5)]), Ok(()));
}

#[test]
fn a_ride_that_cannot_be_saved_waits_and_does_not_mix_with_the_next_one() {
    let f = Folder::new("waits");
    let l = Arc::new(Library::new(&f.0, |_| Some((4 << 30, FREE[1].load(Relaxed)))));
    let mut desk = Desk::new(Some(l.clone()));
    let mut ask = |r: Request| {
        let mut out = vec![];
        desk.answer(r, &mut |_| Err("offline".into()), |e| out.push(e));
        out
    };
    free(1, 1 << 30);
    for n in 0..60 {
        assert!(ask(Request::Log(seconds(0, n * 5 + 10, 5))).is_empty());
    }
    // Enough for the log, not for a file beside it.
    free(1, (1 << 20) + 2000);
    let e = ask(Request::EndRide { keep: true, ahead: 7200 });
    assert!(matches!(&e[0], NetEvent::Say(t) if t.contains("later")), "{:?}", e[0]);
    assert!(l.rides().is_empty());
    // The next day.
    assert!(ask(Request::Log(seconds(1, 10, 5))).is_empty());
    assert_eq!(l.unfinished().map(|u| (u.first.unwrap().at, u.points)), Some((START + 86_410, 5)));
    // The rider has deleted something, and looks at the rides.
    free(1, 1 << 30);
    let e = ask(Request::LookAtStorage);
    assert!(matches!(&e[..], [NetEvent::Say(t), NetEvent::Storage(Some(s))] if t.contains("saved") && s.rides.len() == 1), "{e:?}");
    assert!(matches!(&ask(Request::LookAtStorage)[..], [NetEvent::Storage(Some(s))] if s.rides.len() == 1), "once");
    ask(Request::Log(seconds(1, 15, 15)));
    ask(Request::EndRide { keep: true, ahead: 7200 });
    let r = l.rides();
    assert_eq!(r.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(), ["2026-07-15 09.33", "2026-07-14 09.33"]);
    assert_eq!((read(&l, &r[1].name), read(&l, &r[0].name)), ((0, (10..310).collect()), (1, (10..30).collect())));
    assert_eq!(f.files().len(), 2, "{:?}", f.files());
}

#[test]
fn seconds_that_cannot_be_written_now_are_written_later() {
    let f = Folder::new("later");
    let l = Arc::new(Library::new(&f.0, |_| Some((4 << 30, FREE[2].load(Relaxed)))));
    let mut desk = Desk::new(Some(l.clone()));
    let mut ask = |r: Request| {
        let mut out = vec![];
        desk.answer(r, &mut |_| Err("offline".into()), |e| out.push(e));
        out
    };
    let mut pieces = (2..).map(|n| Request::Log(seconds(0, n * 5, 5)));
    let mut log = |free_now: u64, n: usize| {
        free(2, free_now);
        pieces.by_ref().take(n).map(&mut ask).collect::<Vec<_>>()
    };
    assert!(log(1 << 30, 4).concat().is_empty());
    // Once or twice is nothing to worry the rider with. Then it says so.
    let e = log(0, 5);
    assert!(e[..2].concat().is_empty() && e[2..].iter().all(|e| matches!(&e[..], [NetEvent::Say(t)] if t.contains("full"))), "{e:?}");
    assert_eq!(l.unfinished().unwrap().points, 20);
    assert!(log(1 << 30, 1).concat().is_empty());
    assert_eq!(l.unfinished().unwrap().points, 50);
    // What waits when the ride ends gets into it as well.
    log(0, 2);
    free(2, 1 << 30);
    ask(Request::EndRide { keep: true, ahead: 0 });
    assert_eq!(read(&l, &l.rides()[0].name), (0, (10..70).collect()));
    // And nothing of it into the next one.
    ask(Request::Log(seconds(1, 10, 20)));
    ask(Request::EndRide { keep: true, ahead: 0 });
    assert_eq!(read(&l, &l.rides()[0].name), (1, (10..30).collect()));
}

#[test]
fn two_rides_that_arrive_at_the_same_time_are_two() {
    /// Hands over a ride in small pieces, and in the middle of it another one arrives.
    struct Slow<'a>(&'a Library, &'a [u8], Option<&'a [u8]>);
    impl Read for Slow<'_> {
        fn read(&mut self, b: &mut [u8]) -> io::Result<usize> {
            if let Some(other) = self.2.take_if(|_| self.1.len() < 2000) {
                self.0.add_ride(&mut &other[..], other.len() as u64).unwrap();
            }
            let n = b.len().min(self.1.len()).min(700);
            b[..n].copy_from_slice(&self.1[..n]);
            self.1 = &self.1[n..];
            Ok(n)
        }
    }
    let f = Folder::new("two");
    let l = f.library();
    let files = [0, 1].map(|day| {
        l.append_log([seconds(day, 10, 200)]).unwrap();
        let name = l.end_log(true, 0).unwrap().unwrap();
        let d = std::fs::read(l.path(Ride, &name, "fit").unwrap()).unwrap();
        l.delete(Ride, &name).unwrap();
        d
    });
    l.add_ride(&mut Slow(&l, &files[0], Some(&files[1])), files[0].len() as u64).unwrap();
    let names: Vec<_> = l.rides().iter().map(|r| r.name.clone()).collect();
    assert_eq!(names.iter().map(|n| read(&l, n)).collect::<Vec<_>>(), [(1, (10..210).collect()), (0, (10..210).collect())]);
}

/// A place in the middle of a square, and the square.
fn somewhere() -> (Pt, (u32, u32)) {
    let b = square_bounds(square_at(Pt::from_lat_lon(46.0, 7.0)));
    let p = Pt::new(b.x0 + (b.x1 - b.x0) / 2, b.y0 + (b.y1 - b.y0) / 2);
    (p, square_at(p))
}
/// Tiles that can be told apart by their number of roads.
fn tile(roads: usize) -> Vec<u8> {
    let lines: Vec<[(i32, i32); 2]> = (0..roads as i32).map(|i| [(100, 100 + i * 300), (3500, 200 + i * 300)]).collect();
    let roads: Vec<_> = lines.iter().map(|l| (2, &[("class", "primary")][..], &l[..])).collect();
    velo_core::mvt::sample::tile(&[("transportation", &roads)])
}

#[test]
fn a_map_that_is_replaced_is_there_afterwards_the_old_one_or_the_new_one() {
    let small = || Plan::around(somewhere().0, 6.0);
    let new = |l: &Library, roads| map_of(small(), &tile(roads), l, Some("Here"));
    // `map_of` stops at the first error, which is what the power does.
    let doing = |l: &Arc<Library>| std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| new(l, 5))).is_ok() as usize;
    let size = |roads| {
        let f = Folder::new("map-size");
        let l = f.library();
        new(&l, roads);
        l.list()[0].bytes
    };
    let (old, larger) = (size(1), size(5));
    assert!(old < larger);
    at_every_step("map", |l| drop(new(l, 1)), doing, |l, f, done| {
        let m = l.list();
        assert_eq!(m.iter().map(|m| m.name.as_str()).collect::<Vec<_>>(), ["Here"]);
        assert!(m[0].bytes == larger || m[0].bytes == old && done == 0, "{m:?}");
        assert!(l.open("Here").is_ok() && l.atlas().maps().len() == 1);
        // What is remembered of the maps is what there is, also after another start.
        assert_eq!(f.library().list(), m);
        new(l, 3);
        assert_eq!((l.list().len(), f.library().list().len()), (1, 1));
    });
}

const DATE: u32 = 1_790_000_000;
/// A region of nine squares: only the one in the middle is not at its border.
fn region(id: &str) -> Outline {
    let m = somewhere().0;
    let side = 1 << (velo_core::geo::WORLD_BITS - velo_core::online::SQUARE_ZOOM as u32);
    let corners = [(-1, -1), (1, -1), (1, 1), (-1, 1)].map(|(x, y)| Pt::new(m.x + x * side, m.y + y * side).to_lat_lon());
    let o = Outline::parse(id, "Test", &format!("x\n1\n{}END\nEND\n", corners.map(|(lat, lon)| format!("{lon} {lat}\n")).concat())).unwrap();
    assert_eq!((o.squares.len(), o.border().len(), o.border().contains(&somewhere().1)), (9, 8, false));
    o
}
/// Its package: of every square a few tiles of each zoom, with so many roads.
fn package(o: &Outline, roads: usize) -> Vec<u8> {
    let of = |s: &(u32, u32)| [(9, 0), (12, 3), (12, 4), (14, 9), (14, 10), (14, 11)].map(|(z, i)| (At { z, x: (s.0 << (z - 9)) + i, y: (s.1 << (z - 9)) + i }, tile(roads)));
    sample::package(&o.squares.iter().flat_map(of).collect::<Vec<_>>())
}
/// Fetches what is missing of a region or older than this package, as the unit does it. Returns how many squares that were.
fn fetch(l: &Arc<Library>, o: &Outline, package: &[u8], date: u32, update: bool) -> Result<usize, String> {
    fetch_and_count(l, o, package, date, update).map(|r| r.0)
}
/// The same with the bytes that were read of the package.
fn fetch_and_count(l: &Arc<Library>, o: &Outline, package: &[u8], date: u32, update: bool) -> Result<(usize, u64), String> {
    if l.whole_outline(&o.id).is_none() {
        l.save_outline(o)?;
    }
    let (mut record, mut missing, goes_on) = l.go_on(o, update)?;
    let edition = date.to_string();
    if record.edition != edition {
        (record.edition, record.page) = (edition, 1);
    }
    if update && !goes_on {
        record.since = date;
        missing = l.wanted(o, true, date);
    }
    if missing.is_empty() {
        return Ok((0, 0));
    }
    if !l.has_kept(&o.id, Kept::Tops) {
        l.keep(&o.id, Kept::Tops, &mut |_| Ok(false))?;
    }
    let mut sorter = Sorter::new(l.clone(), &o.id, missing.keys().copied(), record.page, package.len() as u64);
    let mut read = 0;
    if missing.len() < o.squares.len() {
        sorter.look_up(&mut |at, n| {
            read += n as u64;
            package.get(at as usize..at as usize + n).map(<[u8]>::to_vec)
        });
    }
    let mut keeper = Keeper::new(l, o, missing, record, date);
    let mut c = Converter::default();
    while let Some((from, to)) = sorter.stretch() {
        let (mut pieces, to) = (vec![], to.min(from + 3000));
        read += to - from;
        if let Err(e) = sorter.feed(&package[from as usize..to as usize], &mut |p| pieces.push(p)) {
            if !sorter.go_back() {
                return Err(e.text().into());
            }
        }
        assert!(sorter.progress().0 <= sorter.progress().1);
        for p in pieces {
            let t = c.convert_with(&p.data, p.id.z, &p.extras.within(p.id.z, p.id.x, p.id.y)).unwrap();
            keeper.put(p.id, p.page, (p.data.len(), t))?;
        }
    }
    assert_eq!(keeper.strays + sorter.strays, 0);
    Ok((keeper.finish()?.0, read))
}
/// What is in the maps: their squares, dates and bytes.
fn maps(l: &Library) -> Vec<((u32, u32), u32, u32, Vec<u8>)> {
    let mut v: Vec<_> = l.list().iter().map(|m| (m.square.unwrap(), m.share, m.date, std::fs::read(l.path(Map, &m.name, "vpak").unwrap()).unwrap())).collect();
    v.sort();
    v
}

fn cut_a_region(updated: bool) {
    let (o, neighbour) = (region("test"), region("other"));
    let (old, new) = (package(&o, 1), package(&o, 3));
    // What it has to look like in the end. A neighbour has its own share of the squares at the border, and the middle one.
    let before = |l: &Arc<Library>| _ = fetch(l, &neighbour, &old, DATE - 9, false).unwrap();
    let (first, second) = {
        let f = Folder::new(&format!("region-{updated}"));
        let l = f.library();
        before(&l);
        assert_eq!(fetch(&l, &o, &old, DATE, false), Ok(8));
        let first = maps(&l);
        assert_eq!(fetch(&l, &o, &new, DATE + 99, true), Ok(9));
        (first, maps(&l))
    };
    assert!(first.len() == 17 && second.len() == 17);
    let all_here = |l: &Arc<Library>, f: &Folder| {
        assert!(l.wanted(&o, false, 0).is_empty() && !l.has_kept("test", Kept::Tops), "{:?}", f.files());
        assert_eq!(l.list(), f.library().list());
    };
    if !updated {
        return at_every_step("region", before, |l| fetch(l, &o, &old, DATE, false).is_ok() as usize, |l, f, done| {
            let here = l.list().len() - 9;
            let rest = fetch(l, &o, &old, DATE, false).unwrap();
            assert_eq!(here + rest, 8, "none is fetched twice");
            assert!(done == 0 || rest == 0);
            all_here(l, f);
            assert!(maps(l) == first);
            assert_eq!(fetch(l, &o, &new, DATE + 99, true), Ok(9), "the next edition is found");
            assert!(maps(l) == second);
        });
    }
    let before = |l: &Arc<Library>| {
        before(l);
        fetch(l, &o, &old, DATE, false).unwrap();
    };
    at_every_step("update", before, |l| fetch(l, &o, &new, DATE + 99, true).is_ok() as usize, |l, f, done| {
        // Nothing is missing meanwhile.
        assert!(l.wanted(&o, false, 0).is_empty() && l.list().len() == 17);
        let newer = l.list().iter().filter(|m| m.date > DATE).count();
        assert!(done == 0 || newer == 9);
        let rest = fetch(l, &o, &new, DATE + 99, true).unwrap();
        assert_eq!(newer + rest, 9);
        all_here(l, f);
        assert!(maps(l) == second);
        assert_eq!(fetch(l, &o, &old, DATE + 200, true), Ok(9), "the next edition is found");
    });
}
#[test]
fn the_download_of_a_region_goes_on_where_it_was_whenever_the_power_goes() {
    cut_a_region(false);
}
#[test]
fn the_update_of_a_region_goes_on_where_it_was_whenever_the_power_goes() {
    cut_a_region(true);
}

#[test]
fn heights_and_letters_are_there_afterwards_the_old_ones_or_the_new_ones() {
    let s = somewhere().1;
    let of = |h: i16| [const { None }; 4].map(|_: Option<()>| Some(vec![h; 256 * 256]));
    let high = |l: &Library| velo_core::heights::Heights::new(l.heights()).at(somewhere().0).map(|h| h.round() as i16);
    at_every_step("heights", |l| l.save_heights(s, 1, &of(100)).unwrap(), |l| l.save_heights(s, 2, &of(200)).is_ok() as usize, |l, _, done| {
        let h = high(l);
        assert!(h == Some(200) || h == Some(100) && done == 0, "{h:?}");
        l.save_heights(s, 3, &of(300)).unwrap();
        assert_eq!((high(l), l.height_squares().len()), (Some(300), 1));
    });
    let data = velo_core::letters::sample::chinese();
    let mut sum = Check::default();
    sum.add(&data);
    let face = Face { file: "cjk", name: "", url: "", bytes: data.len() as u32, sha512: sum.sum() };
    let fetch = |l: &Library| {
        use crate::letters::Taker;
        let mut n = l.new_letters(&face)?;
        data.chunks(3000).try_for_each(|d| n.put(d))?;
        n.finish()
    };
    at_every_step("letters", |_| (), |l| fetch(l).is_ok() as usize, |l, _, done| {
        assert!(l.has_letters(&face) || done == 0);
        assert!(l.has_letters(&face) || l.letter_file(&face).is_none(), "nobody reads half a file");
        fetch(l).unwrap();
        assert!(l.letter_file(&face).is_some());
    });
    // What is drawn from them gets its own file: whole, or not at all.
    at_every_step("hanzi", |l| fetch(l).unwrap(), |l| l.hanzi(&face).is_some() as usize, |l, _, _| {
        let h = l.hanzi(&face).unwrap();
        assert!(l.hanzi(&face) == Some(h));
    });
}

#[test]
fn copying_the_stock_rides_can_be_interrupted_anywhere() {
    // Three rides as the stock firmware keeps them.
    let packed: Vec<Vec<u8>> = {
        let f = Folder::new("stock-rides");
        let l = f.library();
        (0..3).map(|day| {
            l.append_log([seconds(day, 10, 30)]).unwrap();
            let name = l.end_log(true, 0).unwrap().unwrap();
            fit::pack_as_stock(&std::fs::read(l.path(Ride, &name, "fit").unwrap()).unwrap())
        }).collect()
    };
    let before = |l: &Arc<Library>| {
        std::fs::create_dir_all(l.root.join(STOCK_RIDES)).unwrap();
        for (i, d) in packed.iter().enumerate() {
            std::fs::write(l.root.join(STOCK_RIDES).join(format!("{i}.fit")), d).unwrap();
        }
    };
    at_every_step("stock", before, |l| l.take_rides(|_, _| ()).is_ok() as usize, |l, _, _| {
        // Whether a line of the list was lost or cut short: what is here already is not copied once more.
        for _ in 0..2 {
            l.take_rides(|_, _| ()).unwrap();
        }
        assert!(l.stock_rides().is_empty());
        let rides: Vec<_> = l.rides().iter().map(|r| read(l, &r.name)).collect();
        assert_eq!(rides, [2, 1, 0].map(|day| (day, (10..40).collect())));
        // The originals stay as they are.
        assert!(packed.iter().enumerate().all(|(i, d)| std::fs::read(l.root.join(STOCK_RIDES).join(format!("{i}.fit"))).unwrap() == *d));
    });
}

#[test]
fn ridden_roads_are_those_of_the_rides_whenever_the_power_goes() {
    let save = |l: &Arc<Library>, day: u32| {
        l.append_log([seconds(day, 0, 200)]).unwrap();
        l.end_log(true, 0).unwrap().unwrap()
    };
    let add = |l: &Arc<Library>| while l.add_ridden().is_ok_and(|r| r.0 > 0) {};
    let roads = |l: &Library| -> Vec<(String, Vec<u8>)> {
        l.names(Ridden).into_iter().map(|n| (n.clone(), std::fs::read(l.path(Ridden, &n, "vrdn").unwrap()).unwrap())).collect()
    };
    // Every day is somewhere else.
    let made = |days: &[u32]| {
        let f = Folder::new(&format!("ridden-{days:?}"));
        let l = f.library();
        days.iter().for_each(|d| drop(save(&l, *d)));
        add(&l);
        roads(&l)
    };
    let (one, two) = (made(&[1]), made(&[0, 1]));
    assert_eq!((one.len(), two.len()), (1, 2));
    let before = |l: &Arc<Library>| {
        [0, 1].iter().for_each(|d| drop(save(l, *d)));
        add(l);
    };
    let first = |l: &Library| l.names(Ride).into_iter().find(|n| read(l, n).0 == 0);
    let doing = |l: &Arc<Library>| {
        let gone = first(l).is_some_and(|n| l.delete(Ride, &n).is_ok()) as usize;
        add(l);
        gone
    };
    at_every_step("ridden", before, doing, |l, _, done| {
        let there = first(l).is_some();
        assert!(!there || done == 0);
        // With the first one that is added, nothing is left of a ride that is gone.
        l.add_ridden().unwrap();
        assert!(there || roads(l).iter().all(|r| one.iter().any(|o| o.0 == r.0)));
        add(l);
        assert_eq!(roads(l), if there { two.clone() } else { one.clone() });
    });
}

#[test]
fn small_files_that_are_written_again_survive_as_well() {
    // The key for the Wi-Fi password: another one would make the saved password useless.
    at_every_step("key", |_| (), |l| l.wifi_key(&[1; 32]).is_ok() as usize, |l, _, done| {
        let key = l.wifi_key(&[2; 32]).unwrap();
        assert!(key == [1; 32] || key == [2; 32] && done == 0);
        assert_eq!(l.wifi_key(&[3; 32]).unwrap(), key);
    });
    // The battery's history, just when its older half goes.
    let piece = |at: u32| power::Piece { at, secs: 300, from: 90, to: 89, ..Default::default() };
    let long = |l: &Arc<Library>| {
        l.append_battery(&piece(1).line()).unwrap();
        let line = piece(START).line();
        std::fs::write(l.battery_path(), power::HEAD.to_string() + &line.repeat(MAX_BATTERY as usize / line.len() + 2)).unwrap();
    };
    at_every_step("battery", long, |l| l.append_battery(&piece(START + 1).line()).is_ok() as usize, |l, _, done| {
        let v = l.battery(1 << 20);
        assert!(v.len() > 1000 && (done == 0 || v.last() == Some(&piece(START + 1))), "{} pieces", v.len());
        // A line that was cut short takes the next one with it, and no more.
        (2..4).for_each(|i| l.append_battery(&piece(START + i).line()).unwrap());
        assert_eq!(l.battery(1 << 20).last(), Some(&piece(START + 3)));
    });
    // The rider's places: all that were there, with the new one or without it.
    let place = |i: i32| (Pt::from_lat_lon(46.0 + i as f64, 7.0), format!("Place {i}"));
    let keep = |l: &Arc<Library>, i| l.keep_place(place(i).0, Some(&place(i).1));
    at_every_step("places", |l| (0..2).for_each(|i| _ = keep(l, i).unwrap()), |l| keep(l, 2).is_ok() as usize, |l, _, done| {
        let names = |l: &Library| l.places().unwrap().into_iter().map(|p| p.1).collect::<Vec<_>>();
        let there = names(l);
        assert!(there == ["Place 0", "Place 1", "Place 2"] || there == ["Place 0", "Place 1"] && done == 0, "{there:?}");
        l.keep_place(place(0).0, None).unwrap();
        assert_eq!(names(l), there[1..]);
    });
    // The log, when the older part of it goes.
    let long = |l: &Arc<Library>| {
        l.append_journal("old\n").unwrap();
        std::fs::write(l.journal_path(0), "x\n".repeat(MAX_JOURNAL as usize / 2 + 1)).unwrap();
    };
    at_every_step("journal", long, |l| l.append_journal("new\n").is_ok() as usize, |l, _, done| {
        let text = l.journal().into_iter().map(|(mut f, _)| { let mut t = String::new(); f.read_to_string(&mut t).unwrap(); t }).collect::<String>();
        assert!(text.len() as u64 > MAX_JOURNAL && (done == 0 || text.ends_with("new\n")));
        l.append_journal("later\n").unwrap();
        assert_eq!(l.journal().len(), 2);
    });
}

/// Everything the unit can have open at the same time, and in the middle of it the ride goes on and ends.
#[test]
fn the_ride_is_never_the_one_file_too_many() {
    let f = Folder::new("many");
    let l = f.library();
    let places: Vec<Pt> = (0..OPEN_FILES as i32 + 2).map(|i| Pt::from_lat_lon(46.0, 7.0 + i as f64)).collect();
    for (i, p) in places.iter().enumerate() {
        map_of(Plan::around(*p, 3.0), &tile(1), &l, Some(&format!("m{i}")));
    }
    l.append_journal("on\n").unwrap();
    l.append_battery(&power::Piece { at: START, secs: 300, from: 90, to: 89, ..Default::default() }.line()).unwrap();
    for n in 0..60 {
        l.append_log([seconds(0, n * 5 + 10, 5)]).unwrap();
    }
    // The map on the screen reads from as many maps as stay open.
    let atlas = l.atlas();
    for m in atlas.maps() {
        assert!(m.tile_bytes(0, m.levels[0].tx0 + 1, m.levels[0].ty0 + 1).is_some() || m.levels[0].cols > 0);
    }
    assert_eq!(l.files.open_now(), OPEN_FILES);
    // A region is on its way, with the names of its peaks.
    let mut draft = l.create("new region").unwrap();
    draft.write_all(&[0; 9000]).unwrap();
    std::fs::create_dir_all(l.folder(Region)).unwrap();
    l.keep_with("test", Kept::Tops, |tops| {
        tops.write_all(b"half").unwrap();
        // Somebody fetches the log on the web page, or sends an update; and the battery's table.
        let web = (l.journal(), l.new_update(1000).unwrap(), l.battery_file().unwrap());
        assert_eq!(web.0.len(), 1);
        l.append_log([seconds(0, 310, 5)]).unwrap();
        let name = l.end_log(true, 0).unwrap().unwrap();
        assert_eq!(read(&l, &name), (0, (10..315).collect()));
        Ok(())
    }).unwrap();
}
#[test]
fn the_chip_is_set_up_for_that_many_files() {
    // Folders that are looked through count as well there: a few more for them.
    let settings = include_str!("../../../firmware/sdkconfig.defaults");
    let locks: usize = settings.lines().find_map(|l| l.strip_prefix("CONFIG_FATFS_FS_LOCK=")).unwrap().parse().unwrap();
    assert!(locks >= OPEN_AT_ONCE + 4);
}

#[test]
fn of_a_region_only_what_is_missing_is_read() {
    let o = region("test");
    // So large that it is worth leaving something out.
    let big = package(&o, 3000);
    let f = Folder::new("missing");
    let l = f.library();
    let (n, all) = fetch_and_count(&l, &o, &big, DATE, false).unwrap();
    assert!(n == 9 && all <= big.len() as u64 && big.len() > 2_000_000, "{n} {all} of {}", big.len());
    assert!(l.without_heights().len() == 9);
    let (whole, name) = (maps(&l), |i: usize| l.list().iter().find(|m| m.square == Some(o.squares[i])).unwrap().name.clone());
    // Two of them are gone, far from each other.
    let two = [name(1), name(7)];
    l.delete_maps(&two, &mut |_| ()).unwrap();
    let (n, some) = fetch_and_count(&l, &o, &big, DATE, false).unwrap();
    assert!(n == 2 && some < all / 2, "{n}, {some} of {all}");
    assert!(maps(&l) == whole);
    // An index that is not understood: then all of it is read. If a byte of it is wrong, nothing is lost by that.
    let end = big.len();
    for i in 0..60 {
        l.delete_maps(&two, &mut |_| ()).unwrap();
        let mut bad = big.clone();
        match i {
            0 => bad[end - 4096..].fill(0xff),
            _ => bad[end - 1 - i * 131 % 8192] ^= 1 << (i % 8),
        }
        let r = fetch_and_count(&l, &o, &bad, DATE, false);
        assert!(i > 0 || r == Ok((2, r.as_ref().unwrap().1)), "{r:?}");
        fetch(&l, &o, &big, DATE, false).unwrap();
        assert!(maps(&l) == whole, "{i}: {r:?}");
    }
    // Something that is no package, and one that ends too early: an error, and nothing is lost.
    l.delete_maps(&two, &mut |_| ()).unwrap();
    assert!(fetch(&l, &o, &vec![9; 50_000], DATE, false).is_err());
    let _ = fetch(&l, &o, &big[..end / 3], DATE, false);
    assert!(l.list().len() >= 7);
    fetch(&l, &o, &big, DATE, false).unwrap();
    assert!(maps(&l) == whole);
}

#[test]
fn what_the_packages_lack_is_kept_whole_or_not_at_all() {
    let (f, o) = (Folder::new("kept"), region("test"));
    let l = f.library();
    l.save_outline(&o).unwrap();
    let (at, square) = somewhere();
    let (lat, lon) = at.to_lat_lon();
    let peak = format!("{lat}\t{lon}\tpeak\t\t1200\tSome Peak\n");
    let road = |lat: f64| format!("{{\n \"type\": \"way\", \"id\": 1, \"geometry\": [ {{ \"lat\": {lat:.7}, \"lon\": {lon:.7} }}, {{ \"lat\": {lat:.7}, \"lon\": {:.7} }} ]\n}}", lon + 0.001);
    let roads = format!("{{ \"elements\": [ {}, {} ] }}", road(lat), road(lat + 3.0));
    let keep = |what, text: &str, breaks: bool| {
        let mut parts = text.as_bytes().chunks(40);
        l.keep("test", what, &mut |f| match parts.next() {
            Some(p) => { f(p); Ok(true) }
            None if breaks => Err(std::io::Error::other("the connection broke")),
            None => Ok(false),
        })
    };
    // The connection breaks, or the server gave up in the middle: then it is asked again, and not taken for all there is.
    for (what, text, breaks) in [(Kept::Tops, &peak[..], true), (Kept::BothWays, &roads, true), (Kept::BothWays, &roads[..roads.len() - 9], false), (Kept::BothWays, "busy", false)] {
        assert!(keep(what, text, breaks).is_err() && !l.has_kept("test", what), "{what:?} {text}");
    }
    keep(Kept::Tops, &peak, false).unwrap();
    keep(Kept::BothWays, &roads, false).unwrap();
    // Each square gets its own.
    let (here, there) = (l.extras("test", square), l.extras("test", (square.0, square.1 - 1)));
    assert_eq!([here.tops.len(), here.both_ways.len(), there.tops.len(), there.both_ways.len()], [1, 1, 0, 0]);
    l.drop_kept("test");
    assert!(!l.has_kept("test", Kept::Tops) && !l.has_kept("test", Kept::BothWays) && l.extras("test", square).both_ways.is_empty());
}

#[test]
fn a_region_that_does_not_fit_goes_on_when_there_is_room_again() {
    let (o, f) = (region("test"), Folder::new("no-room"));
    let l = Arc::new(Library::new(&f.0, |_| Some((4 << 30, FREE[3].load(Relaxed)))));
    let p = package(&o, 2);
    free(3, 3 << 30);
    l.save_outline(&o).unwrap();
    l.save_job(Some(&Job { id: o.id.clone(), update: false, tries: 3 }));
    // It ends in the middle, because the storage gets full.
    let full = |l: &Arc<Library>| {
        let (record, missing, _) = l.go_on(&o, false).unwrap();
        let mut sorter = Sorter::new(l.clone(), &o.id, missing.keys().copied(), record.page, p.len() as u64);
        let (mut keeper, mut c) = (Keeper::new(l, &o, missing, Record { edition: DATE.to_string(), page: 1, ..record }, DATE), Converter::default());
        while let Some((from, to)) = sorter.stretch() {
            let mut pieces = vec![];
            sorter.feed(&p[from as usize..to as usize], &mut |p| pieces.push(p)).unwrap();
            for p in pieces {
                free(3, if keeper.done < 4 { 3 << 30 } else { KEEP_FREE + (20 << 20) });
                keeper.put(p.id, p.page, (p.data.len(), c.convert(&p.data, p.id.z).unwrap()))?;
            }
        }
        Ok::<_, String>(())
    };
    assert_eq!(full(&l), Err(whole::FULL.into()));
    // The one that was being written then is whole as well.
    assert_eq!(l.list().len(), 5);
    assert_eq!(l.job().map(|j| j.tries), Some(1), "it got on, so it may try again");
    free(3, 3 << 30);
    assert_eq!(fetch(&l, &o, &p, DATE, false), Ok(4));
    assert!(l.wanted(&o, false, 0).is_empty() && l.record(&o.id).done == DATE);
    l.save_job(None);
    assert!(l.job().is_none());
}

/// What there has to be on the chip. Every ride has a day of its own.
#[derive(Default)]
struct Expected {
    /// Of each ride the seconds that are safe, and those that may have arrived when the power went.
    rides: BTreeMap<u32, (BTreeSet<u32>, BTreeSet<u32>)>,
    /// The one that is going on, its next second, and what waits in memory because the chip is full.
    going: Option<(u32, u32)>,
    waiting: Vec<u32>,
    /// Rides that somebody has discarded.
    unwanted: BTreeSet<u32>,
    /// The points of a route, or the roads of a map: one number, or several while nobody can know. `None`: it is not there.
    routes: BTreeMap<String, Vec<Option<usize>>>,
    maps: BTreeMap<String, Vec<Option<usize>>>,
}
/// One unit from the shop to the last day, with a power cut or a full chip every now and then.
fn a_life(seed: u64, steps: u32) {
    let f = Folder::new(&format!("life-{seed}"));
    let mut x = seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1;
    let mut roll = move |n: u32| {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        (x >> 33) as u32 % n
    };
    let new = || Arc::new(Library::new(&f.0, |_| Some((4 << 30, ROOM.get()))));
    let ask = |d: &mut Desk, r: Request| {
        let mut out = vec![];
        d.answer(r, &mut |_| Err("offline".into()), |e| out.push(e));
        out
    };
    let small = Plan::around(somewhere().0, 3.0);
    let size = |roads: usize| {
        let f = Folder::new(&format!("life-size-{seed}-{roads}"));
        let l = f.library();
        map_of(small.clone(), &tile(roads), &l, Some("a"));
        l.list()[0].bytes
    };
    let sizes: Vec<u64> = (0..6).map(|n| if n == 0 { 0 } else { size(n) }).collect();
    let (mut l, mut e, mut days, mut cuts) = (new(), Expected::default(), 0, 0);
    let mut desk = Desk::new(Some(l.clone()));
    for n in 0..steps {
        let op = roll(100);
        // Full to the brim, full for all but rides, or not.
        if op < 6 {
            ROOM.set([0, 100 << 20, 3 << 30, 3 << 30][roll(4) as usize]);
            continue;
        }
        let (full, tight) = (ROOM.get() < 2 << 20, ROOM.get() <= KEEP_FREE);
        let cut = roll(7) == 0;
        if cut {
            cut_after(roll(12) as usize, [Rest::Nothing, Rest::Half, Rest::All][roll(3) as usize]);
        }
        let name = |i: u32| ["Loop", "tour", "Way there", "Zed"][i as usize].to_string();
        // What it may be afterwards: `None` if it went well and is known.
        let after = |now: &mut BTreeMap<String, Vec<Option<usize>>>, name: &str, to: Option<usize>, went: bool, cut: bool| {
            let v = now.entry(name.into()).or_insert(vec![None]);
            if went && !cut { *v = vec![to] } else if cut { v.push(to) }
        };
        match op {
            // Riding: a few seconds, every five of them.
            6..=49 => {
                let (day, at) = *e.going.get_or_insert_with(|| { days += 1; (days, 10) });
                for i in 0..=roll(3) {
                    e.rides.entry(day).or_default();
                    ask(&mut desk, Request::Log(seconds(day, at + i * 5, 5)));
                    e.waiting.extend(at + i * 5..at + i * 5 + 5);
                    e.going = Some((day, at + i * 5 + 5));
                    let there = e.rides.get_mut(&day).unwrap();
                    if disk::is_off() {
                        there.1.extend(e.waiting.drain(..));
                        break;
                    } else if !full {
                        there.0.extend(e.waiting.drain(..));
                    }
                }
            }
            // It is over.
            50..=57 => if let Some((day, _)) = e.going {
                let keep = roll(4) > 0;
                ask(&mut desk, Request::EndRide { keep, ahead: 0 });
                let there = e.rides.get_mut(&day).unwrap();
                if disk::is_off() || !full {
                    // If the power has gone, nobody knows whether these were still written down.
                    let waiting = std::mem::take(&mut e.waiting);
                    if disk::is_off() { there.1.extend(waiting) } else { there.0.extend(waiting) }
                }
                e.waiting.clear();
                if !keep {
                    e.unwanted.insert(day);
                }
                if !disk::is_off() {
                    e.going = None;
                }
            },
            58..=71 => {
                let (n, km) = (name(roll(4)), 5 + roll(60) as i32);
                let went = l.save_route(&n, &way(&n, km)).is_ok();
                assert!(cut || went != tight, "{n}");
                after(&mut e.routes, &n, Some(km as usize), went, disk::is_off());
            }
            72..=77 => {
                let (a, b) = (name(roll(4)), name(roll(4)));
                let there = e.routes.get(&a).cloned().unwrap_or(vec![None]);
                let went = l.rename_route(&a, &b).is_ok();
                if a != b && (went || disk::is_off()) {
                    after(&mut e.routes, &a, None, went, disk::is_off());
                    if went && !disk::is_off() {
                        e.routes.insert(b, there);
                    } else {
                        let v = e.routes.entry(b).or_insert(vec![None]);
                        v.extend(there);
                    }
                }
            }
            78..=81 => {
                let n = name(roll(4));
                let went = l.delete(Route, &n).is_ok();
                after(&mut e.routes, &n, None, went, disk::is_off());
            }
            82..=91 => {
                let (n, roads) = (name(roll(4)), 1 + roll(5) as usize);
                let make = || map_of(small.clone(), &tile(roads), &l, Some(&n));
                let went = !tight && std::panic::catch_unwind(std::panic::AssertUnwindSafe(make)).is_ok();
                assert!(cut || went != tight, "{n}");
                after(&mut e.maps, &n, Some(roads), went, disk::is_off());
            }
            92..=94 => {
                let n = name(roll(4));
                let went = l.delete(Map, &n).is_ok();
                after(&mut e.maps, &n, None, went, disk::is_off());
            }
            _ => _ = ask(&mut desk, Request::LookAtStorage),
        }
        // Now and then it is switched off as it should be.
        let gone = restart();
        if gone || roll(20) == 0 {
            cuts += gone as u32;
            e.waiting.clear();
            l = new();
            l.tidy();
            desk = Desk::new(Some(l.clone()));
            // What the app asks for at every start.
            let u = ask(&mut desk, Request::Unfinished);
            let [NetEvent::Unfinished(u)] = &u[..] else { panic!("{u:?}") };
            let day = u.as_ref().and_then(|u| u.start).map(|s| (s - START) / 86_400);
            if let Some(day) = day {
                assert!(e.going.is_some_and(|g| g.0 == day), "{n}: day {day} goes on, but {:?}", e.going);
                // Discarded, but the power went first: it is still there, and so it goes on.
                e.unwanted.remove(&day);
            } else {
                e.going = None;
            }
        }
        if full {
            continue;
        }
        ask(&mut desk, Request::LookAtStorage);
        let mut found: BTreeMap<u32, Vec<u32>> = BTreeMap::new();
        for r in l.rides() {
            let (day, s) = read(&l, &r.name);
            assert!(found.insert(day, s).is_none(), "{n}: the ride of day {day} is there twice");
        }
        for (day, (sure, maybe)) in &e.rides {
            if e.going.is_some_and(|g| g.0 == *day) {
                assert!(!found.contains_key(day), "{n}: day {day} is over and goes on");
                continue;
            }
            let there: BTreeSet<u32> = found.remove(day).unwrap_or_default().into_iter().collect();
            // A discarded one is gone, or it was over before the power went.
            assert!(e.unwanted.contains(day) && there.is_empty() || sure.is_subset(&there), "{n}: of day {day} {:?} are missing", sure.difference(&there).collect::<Vec<_>>());
            assert!(there.iter().all(|s| sure.contains(s) || maybe.contains(s)), "{n}: day {day} has seconds that nobody has ridden");
        }
        assert!(found.is_empty(), "{n}: nobody has ridden {found:?}");
        for (what, now, is) in [
            ("route", l.routes().into_iter().map(|r| (r.name.clone(), l.route(&r.name).unwrap().pts.len())).collect::<BTreeMap<_, _>>(), &mut e.routes),
            ("map", l.list().into_iter().map(|m| (m.name, sizes.iter().position(|s| *s == m.bytes).expect("a whole map"))).collect(), &mut e.maps),
        ] {
            for (name, may) in is.iter_mut() {
                let there = now.get(name).copied();
                assert!(may.contains(&there), "{n}: {what} {name} is {there:?} instead of {may:?}");
                *may = vec![there];
            }
            assert!(now.keys().all(|k| is.contains_key(k)));
        }
    }
    ROOM.set(3 << 30);
    if e.going.is_some() {
        ask(&mut desk, Request::EndRide { keep: true, ahead: 0 });
    }
    ask(&mut desk, Request::LookAtStorage);
    assert!(!f.files().iter().any(|n| [PART, OLD, "log"].iter().any(|e| n.ends_with(&format!(".{e}")))), "{:?}", f.files());
    assert!(cuts > steps / 60 && days > steps / 60, "{cuts} cuts, {days} rides");
}
#[test]
fn whatever_happens_in_whatever_order_nothing_is_lost() {
    std::thread::scope(|s| {
        for seed in 1..=8 {
            s.spawn(move || a_life(seed, 400));
        }
    });
}
