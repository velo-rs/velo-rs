//! What the page gets to read: lists of what is there, as JSON.
use super::*;
use velo_core::training::{Number, Numbers};

/// Text as a JSON string.
fn quoted(t: &str) -> String {
    let mut o = String::from('"');
    for c in t.chars() {
        match c {
            '"' | '\\' => o.extend(['\\', c]),
            c if c < ' ' => o.push_str(&format!("\\u{:04x}", c as u32)),
            c => o.push(c),
        }
    }
    o.push('"');
    o
}

/// A long answer goes out as it is written, a few kilobytes at a time: with hundreds of maps it would need more memory in one
/// piece than there may be. Its length is not known before, so it ends where the connection does.
struct Sheet<'a>(&'a mut Link, Vec<u8>, std::io::Result<()>);

impl std::fmt::Write for Sheet<'_> {
    fn write_str(&mut self, t: &str) -> std::fmt::Result {
        for t in t.as_bytes().chunks(4 << 10) {
            if self.1.len() + t.len() > 4 << 10 {
                self.send()?;
            }
            self.1.extend_from_slice(t);
        }
        Ok(())
    }
}

impl Sheet<'_> {
    fn send(&mut self) -> std::fmt::Result {
        self.2 = self.0.write_all(&self.1);
        self.1.clear();
        self.2.as_ref().map(drop).map_err(|_| std::fmt::Error)
    }
}
type Out<'a> = &'a mut dyn std::fmt::Write;

pub(super) fn write_out(s: &mut Link, kind: &str, f: impl FnOnce(Out) -> std::fmt::Result) -> std::io::Result<()> {
    s.keep = false;
    s.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: {kind}\r\nConnection: close\r\n{GUARD}\r\n").as_bytes())?;
    let mut o = Sheet(s, Vec::with_capacity(4 << 10), Ok(()));
    let _ = f(&mut o).and_then(|_| o.send());
    o.2
}

/// What JSON calls a list.
pub(super) fn list<T>(o: Out, v: impl IntoIterator<Item = T>, mut f: impl FnMut(Out, T) -> std::fmt::Result) -> std::fmt::Result {
    o.write_char('[')?;
    for (i, x) in v.into_iter().enumerate() {
        if i > 0 {
            o.write_char(',')?;
        }
        f(o, x)?;
    }
    o.write_char(']')
}

pub(super) fn describe(o: Out, s: &velo_core::storage::Storage) -> std::fmt::Result {
    write!(o, "{{\"total\":{},\"free\":{},\"mapVersion\":{},\"maps\":", s.total, s.free, velo_core::map::VERSION)?;
    list(o, &s.maps, |o, m| {
        let square = m.square.map_or("null".into(), |q| format!("[{},{}]", q.0, q.1));
        write!(o, "{{\"name\":{},\"title\":{},\"bytes\":{},\"km\":[{:.0},{:.0}],\"date\":{},\"square\":{square},\"part\":{},\"share\":{}}}", quoted(&m.name), quoted(m.title()), m.bytes, m.km.0, m.km.1, m.date, m.part, m.share)
    })?;
    o.write_str(",\"routes\":")?;
    list(o, &s.routes, |o, r| write!(o, "{{\"name\":{},\"km\":{:.1},\"climb\":{}}}", quoted(&r.name), r.km, r.climb.map_or("null".into(), |c| format!("{c:.0}"))))?;
    o.write_str(",\"rides\":")?;
    list(o, &s.rides, |o, r| write!(o, "{{\"name\":{},\"day\":{},\"bytes\":{},\"km\":{:.1},\"seconds\":{},\"climb\":{:.0}}}", quoted(&r.name), quoted(&velo_core::totals::day(r)), r.bytes, r.metres / 1000.0, r.moving_ms / 1000, r.climbed))?;
    o.write_str(",\"regions\":")?;
    list(o, &s.regions, |o, r| {
        let goes = s.sum(&r.id).map_or(0, |x| x.goes);
        write!(o, "{{\"id\":{},\"name\":{},\"share\":{},\"within\":{:?},\"parts\":[{},{}],\"goes\":{goes},\"squares\":", quoted(&r.id), quoted(&r.name), velo_core::map::share(&r.id), r.within, r.parts.0, r.parts.1)?;
        squares_json(o, &r.squares)?;
        o.write_char('}')
    })?;
    o.write_str(",\"stock\":")?;
    list(o, &s.stock, |o, f| write!(o, "{{\"name\":{},\"bytes\":{},\"files\":{}}}", quoted(&f.name), f.bytes, f.files))?;
    o.write_str(",\"stockMaps\":")?;
    list(o, &s.stock_maps, |o, (n, b)| write!(o, "{{\"name\":{},\"bytes\":{b}}}", quoted(n)))?;
    write!(o, ",\"bare\":{},\"stockRides\":{},\"heights\":", s.bare, s.stock_rides)?;
    squares_json(o, &s.heights)?;
    o.write_char('}')
}

/// What can be chosen, for the page to build its lists from. A page or an option in here has the same numbers
/// as in the setup file.
pub(super) fn words_json() -> String {
    // A few kilobytes, whatever is on the chip.
    fn list<T>(v: impl IntoIterator<Item = T>, f: impl Fn(T) -> String) -> String {
        format!("[{}]", v.into_iter().map(f).collect::<Vec<_>>().join(","))
    }
    let opts = |o: &Options| list(Opt::ALL, |k| o.get(*k).to_string());
    let page = |p: DataPage| format!("{{\"on\":{},\"cells\":{}}}", p.on, list(p.cells.all(), |c| format!("[{},{},{},{},{}]", c.x, c.y, c.w, c.h, c.shows as u8)));
    let keys = |k: setup::Keys| list(k, |a| (a as u8).to_string());
    let areas = list(&AREAS, |a| {
        let items = a.items.iter().filter_map(|i| match i {
            Item::Head(n) => Some(format!("{{\"head\":{}}}", quoted(n))),
            Item::Opt(o, ..) => Some(format!("{{\"opt\":{}}}", *o as u8)),
            Item::Number(n, _) => Some(format!("{{\"number\":{}}}", *n as u8)),
            Item::Switch(n, s, ..) => velo_core::dev::PROFILE.contains(s).then(|| format!("{{\"name\":{},\"bit\":{}}}", quoted(n), *s as u8)),
            _ => None,
        });
        format!("{{\"name\":{},\"items\":{}}}", quoted(a.name), list(items, |i| i))
    });
    format!(
        "{{\"numbers\":{},\"climbs\":{},\"tones\":{},\"options\":{},\"areas\":{areas},\"mine\":{},\"actions\":{},\"slots\":{},\"keySets\":{},\"map\":{},\"usual\":{},\"least\":[{},{}],\"figures\":{},\"groups\":{},\"pages\":{},\"profiles\":{},\"most\":[{},{},{},{MAX_CELLS}]}}",
        list(Number::ALL, |n| format!("{{\"name\":{},\"unit\":{},\"help\":{},\"range\":{:?}}}", quoted(n.name()), quoted(n.unit()), quoted(n.help()), <[u16; 2]>::from(n.range()))),
        list([velo_core::story::CLIMBS, velo_core::story::CLIMBS_HELP], quoted),
        list(0..TONES, |t| quoted(velo_core::sound::Sound::of(t).unwrap_or(""))),
        list(Opt::ALL, |o| format!("{{\"name\":{},\"choices\":{},\"help\":{},\"mine\":{}}}", quoted(o.name()), list(o.choices(), |c| quoted(c)), quoted(o.help()), o.mine())),
        velo_core::arrange::MINE,
        list(Action::ALL, |a| quoted(a.name())),
        list(setup::SLOTS, quoted),
        list(setup::KEY_SETS.iter().enumerate(), |(i, k)| format!("{{\"name\":{},\"help\":{},\"keys\":{}}}", quoted(k.0), quoted(k.1), keys(setup::key_set(i)))),
        Figure::Map as u8,
        list(Figure::USUAL, |f| (f as u8).to_string()),
        LEAST.0,
        LEAST.1,
        list(Figure::ALL, |f| format!("[{},{},{}]", quoted(f.name()), f.group() as u8, f.is_view() as u8)),
        list(Group::ALL, |g| quoted(g.name())),
        list(setup::PAGE_IDEAS.iter().enumerate(), |(i, n)| format!("{{\"name\":{},\"page\":{}}}", quoted(n), page(setup::page_idea(i)))),
        list(setup::PROFILE_IDEAS.iter().enumerate(), |(i, n)| {
            let p = setup::profile_idea(i);
            format!("{{\"name\":{},\"help\":{},\"switches\":{},\"options\":{},\"pages\":{}}}", quoted(n.0), quoted(n.1), p.switches, opts(&p.options), list(p.pages, page))
        }),
        setup::MAX_PROFILES,
        setup::MAX_PAGES,
        setup::MAX_NAME
    )
}

pub(super) fn language_json(o: Out) -> std::fmt::Result {
    write!(o, "{{\"code\":{},\"texts\":", quoted(velo_core::lang::code()))?;
    list(o, velo_core::lang::all(), |o, (english, other)| write!(o, "[{},{}]", quoted(english), quoted(other)))?;
    o.write_char('}')
}

fn squares_json(o: Out, v: &[(u32, u32)]) -> std::fmt::Result {
    list(o, v, |o, q| write!(o, "[{},{}]", q.0, q.1))
}

pub(super) fn regions_json(o: Out, v: &[Region]) -> std::fmt::Result {
    list(o, v, |o, r| write!(o, "[{},{},{}]", quoted(&r.id), quoted(&r.name), quoted(&r.parent)))
}

/// The outline in units of squares, which is what the page draws in.
pub(super) fn outline_json(o: Out, x: &Outline) -> std::fmt::Result {
    let size = (square_bounds((1, 0)).x0 - square_bounds((0, 0)).x0) as f64;
    // Ready for an SVG path, which is a third shorter than lists of numbers and nothing the page has to put together.
    let path = |o: Out, rings: &[Vec<Pt>]| {
        o.write_char('"')?;
        for r in rings {
            for (i, p) in r.iter().enumerate() {
                write!(o, "{}{:.3} {:.3}", if i == 0 { 'M' } else { 'L' }, p.x as f64 / size, p.y as f64 / size)?;
            }
            o.write_char('Z')?;
        }
        o.write_char('"')
    };
    write!(o, "{{\"id\":{},\"name\":{},\"share\":{},\"land\":", quoted(&x.id), quoted(&x.name), velo_core::map::share(&x.id))?;
    path(o, &x.rings)?;
    o.write_str(",\"water\":")?;
    match &x.water {
        Some(w) => list(o, w, |o, a| path(o, a))?,
        None => o.write_str("null")?,
    }
    o.write_str(",\"squares\":")?;
    squares_json(o, &x.squares)?;
    o.write_char('}')
}

/// All about a ride. Its way is drawn as a line on nothing: no map comes from anywhere, and no place goes there.
pub(super) fn story_json(t: &fit::Story, numbers: &Numbers) -> String {
    let u = velo_core::units::Units::default();
    let list = |v: &[String]| format!("[{}]", v.iter().map(|t| quoted(t)).collect::<Vec<_>>().join(","));
    let pairs = |v: Vec<Vec<(&'static str, String)>>| v.into_iter().flatten().map(|(n, t)| list(&[n.into(), t])).collect::<Vec<_>>().join(",");
    let (all, climbs) = (pairs(velo_core::story::figures(t, &u)), pairs(velo_core::story::climbs(t)));
    // The name of each group, and its zones with the time in them and how long the bar is.
    let zones: Vec<String> = velo_core::story::zones(t, numbers).into_iter().map(|(name, z)| {
        let z: Vec<String> = z.iter().map(|(n, t, part)| format!("[{},{},{part:.3}]", quoted(n), quoted(t))).collect();
        format!("[{},[{}]]", quoted(name), z.join(","))
    }).collect();
    // What the columns are, then a line for each.
    let [far, time, fast, up] = velo_core::story::lap_heads(&u);
    let bodies = velo_core::story::lap_bodies(t);
    let more = core::iter::once(velo_core::story::LAP_BODY.map(String::from)).filter(|_| !bodies.is_empty()).chain(bodies.iter().cloned());
    let laps: Vec<String> = core::iter::once(["Lap".into(), far, time, fast, up]).chain(velo_core::story::laps(t, &u))
        .zip(more.map(Vec::from).chain(core::iter::repeat(vec![])))
        .map(|(l, m)| list(&[&l[..], &m].concat())).collect();
    let p = &t.ridden.pts;
    let (x0, y0) = (p.iter().map(|p| p.x).min().unwrap_or(0), p.iter().map(|p| p.y).min().unwrap_or(0));
    let k = p.first().map_or(1.0, |p| p.metres_per_unit());
    let way: Vec<String> = p.iter().map(|p| format!("{:.0},{:.0}", (p.x - x0) as f32 * k, (p.y - y0) as f32 * k)).collect();
    let heights: Vec<String> = t.ridden.ele.iter().map(|e| format!("{}", e / 10)).collect();
    format!("{{\"figures\":[{all}],\"zones\":[{}],\"climbs\":[{climbs}],\"laps\":[{}],\"way\":[{}],\"heights\":[{}]}}", zones.join(","), laps.join(","), way.join(","), heights.join(","))
}
