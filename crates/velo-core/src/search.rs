//! Finds places by name, and what a rider needs nearby, in the maps on the storage chip. Nothing is asked over the
//! network: nobody has to know where somebody is or wants to go, and it works where there is no network.
//!
//! What is near is looked at first, and what was found so far is told in between, best first. A name need not be
//! typed as it is written: without accents, only the beginning, or with one letter wrong.
use crate::geo::Pt;
use crate::map::{flag, Atlas, Class, Tile, EXTENT_BITS};
use crate::roads::{tile_at, Room};
use alloc::{collections::BTreeSet, string::String, vec, vec::Vec};

/// What is looked for.
#[derive(Clone, PartialEq, Debug)]
pub enum What {
    Name(String),
    /// Water, a bike shop, something to eat, toilets, a station.
    Stop(Class),
}
pub const STOPS: [(Class, &str); 5] = [(Class::WaterPoint, "Water"), (Class::Food, "Food and drink"), (Class::BikeShop, "Bike shop"), (Class::Toilets, "Toilets"), (Class::Station, "Train station")];

#[derive(Clone, PartialEq, Debug)]
pub struct Found {
    pub name: String,
    pub class: Class,
    pub at: Pt,
    /// The town it belongs to, for a street or a stop; may be empty.
    pub town: String,
    /// Metres from the rider, in a straight line.
    pub metres: f32,
    /// The kind was asked for, so it goes without saying.
    plain: bool,
    /// How well it fits: less is better.
    rank: f32,
}
impl Found {
    #[cfg(test)]
    pub(crate) fn sample(name: &str, class: Class, at: Pt, town: &str) -> Self {
        Self { name: name.into(), class, at, town: town.into(), metres: 1200.0, plain: false, rank: 0.0 }
    }
    /// What it is, in a word or two.
    pub fn kind(&self) -> &'static str {
        match self.class {
            Class::City => "City",
            Class::Town => "Town",
            Class::Village => "Village",
            Class::Hamlet => "Hamlet",
            Class::Pass => "Pass",
            Class::Peak => "Peak",
            Class::Path | Class::Track => "Path",
            c if c.is_road() => "Street",
            c => STOPS.iter().find(|s| s.0 == c).map_or("Place", |s| s.1),
        }
    }
    /// The line below the name.
    pub fn about(&self) -> String {
        let k = self.kind();
        let k = if self.plain || self.name == k { "" } else { crate::lang::tr(k) };
        match (k.is_empty(), self.town.is_empty()) {
            (true, _) => self.town.clone(),
            (_, true) => k.into(),
            _ => alloc::format!("{k}, {}", self.town),
        }
    }
}

/// The number of the search or the plan that is still wanted; the thread that works on another one stops.
pub static WANTED: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);

/// So many are shown.
const MOST: usize = 24;
/// Tiles of about 1.7 km around the rider: streets within so many, and further out only if there was little.
const NEAR: i32 = 6;
const FAR: i32 = 16;
/// Streets around a town that was named with them.
const IN_TOWN: i32 = 3;
const TOWN_M: f32 = 7_000.0;
/// Towns so far away are still looked at, in tiles of about 7 km, and the near ones first.
const TOWNS: i32 = 16;
const TOWNS_NEAR: i32 = 3;
/// Words that say little: they need not fit.
const SMALL: [&str; 22] = ["de", "du", "des", "la", "le", "les", "l", "d", "en", "et", "a", "au", "aux", "sur", "sous", "of", "the", "am", "im", "an", "der", "di"];

/// Small letters without accents; everything else is a gap between words.
pub fn fold(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for c in s.chars().flat_map(char::to_lowercase) {
        let plain = match c {
            'à'..='å' | 'ā' | 'ă' | 'ą' => "a",
            'æ' => "ae",
            'ç' | 'ć' | 'č' => "c",
            'ď' | 'đ' | 'ð' => "d",
            'è'..='ë' | 'ē' | 'ę' | 'ě' | 'ė' => "e",
            'ğ' => "g",
            'ì'..='ï' | 'ı' | 'ī' => "i",
            'ł' => "l",
            'ñ' | 'ń' | 'ň' => "n",
            'ò'..='ö' | 'ø' | 'ő' | 'ō' => "o",
            'œ' => "oe",
            'ř' => "r",
            'ß' => "ss",
            'ś' | 'š' | 'ş' | 'ș' => "s",
            'ť' | 'ţ' | 'ț' => "t",
            'ù'..='ü' | 'ů' | 'ű' | 'ū' => "u",
            'ý' | 'ÿ' => "y",
            'ź' | 'ż' | 'ž' => "z",
            // Marks that are written after their letter, as some systems do.
            '\u{300}'..='\u{36f}' => "",
            c if c.is_alphanumeric() => {
                o.push(c);
                continue;
            }
            _ => " ",
        };
        o.push_str(plain);
    }
    o
}
/// "st" is written for "saint" more often than not.
fn full(w: &str) -> &str {
    match w {
        "st" => "saint",
        "ste" => "sainte",
        "av" | "ave" => "avenue",
        "bd" | "blvd" => "boulevard",
        "rte" => "route",
        "ch" => "chemin",
        "pl" => "place",
        "str" => "strasse",
        w => w,
    }
}
fn small(w: &str) -> bool {
    SMALL.contains(&w)
}

/// Whether two words differ by one letter at most: another one, one too many, or two that changed places.
fn alike(a: &str, b: &str) -> bool {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    if a.len().abs_diff(b.len()) > 1 || a.len() < 5 {
        return false;
    }
    let i = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let j = a.iter().rev().zip(b.iter().rev()).take_while(|(x, y)| x == y).count().min(a.len().min(b.len()) - i);
    let (ra, rb) = (a.len() - i - j, b.len() - i - j);
    ra <= 1 && rb <= 1 || ra == 2 && rb == 2 && a[i] == b[i + 1] && a[i + 1] == b[i]
}

/// The words that were typed.
struct Query {
    words: Vec<String>,
}
impl Query {
    fn new(s: &str) -> Query {
        let f = fold(s);
        let all: Vec<String> = f.split_whitespace().map(|w| full(w).into()).collect();
        // A house number is not on the map, but the street is.
        let real = all.iter().filter(|w| !small(w) && !w.starts_with(|c: char| c.is_ascii_digit())).count();
        let words = all.into_iter().filter(|w| real == 0 || !small(w) && !w.starts_with(|c: char| c.is_ascii_digit())).take(12).collect();
        Query { words }
    }
    /// Which of the words are in a name, as bits, and how well they fit. `None` if not one is.
    fn fits(&self, name: &str) -> Option<(u32, f32)> {
        let f = fold(name);
        let of: Vec<&str> = f.split_whitespace().map(full).collect();
        let mut taken = 0u64;
        let (mut mask, mut worse) = (0u32, 0.0);
        for (i, w) in self.words.iter().enumerate() {
            let mut best: Option<(f32, usize)> = None;
            for (k, n) in of.iter().enumerate().take(64) {
                if taken >> k & 1 != 0 {
                    continue;
                }
                let r = if n == w {
                    0.0
                } else if w.len() >= 2 && n.starts_with(w.as_str()) {
                    1.0
                } else if alike(w, n) {
                    3.0
                } else {
                    continue;
                };
                if best.is_none_or(|b| r < b.0) {
                    best = Some((r, k));
                }
            }
            if let Some((r, k)) = best {
                taken |= 1 << k;
                mask |= 1 << i;
                worse += r;
            }
        }
        // Words of the name that nobody typed.
        let more = of.iter().enumerate().take(64).filter(|(k, w)| taken >> k & 1 == 0 && !small(w)).count();
        (mask != 0).then_some((mask, worse + more as f32 * 0.5))
    }
    fn all(&self) -> u32 {
        (1u32 << self.words.len()) - 1
    }
}

/// How much sooner a larger place is meant than a smaller one of the same name.
fn weight(c: Class) -> f32 {
    match c {
        Class::City => -5.0,
        Class::Town => -3.0,
        Class::Village => -1.0,
        Class::Pass | Class::Peak => -0.5,
        _ => 0.0,
    }
}

struct Town {
    name: String,
    at: Pt,
    class: Class,
}

/// What was found, and what it still needs before it is shown.
#[derive(Clone)]
struct Hit {
    f: Found,
    street: Option<String>,
    /// It knows its town.
    placed: bool,
}

pub struct Search<'m, 'a> {
    maps: &'m Atlas<'a>,
    from: Pt,
    k: f32,
    room: Room,
    /// Whether anybody still waits for it.
    wanted: &'m dyn Fn() -> bool,
    towns: Vec<Town>,
    /// The tiles whose towns are all known.
    known: BTreeSet<(u32, u32)>,
    list: Vec<Hit>,
    plain: bool,
}

/// So much memory has to be left for the next tile, or the search ends.
pub const ENOUGH: usize = 300 << 10;
/// Looks for it, the near and the likely first. `tell` gets what was found so far, again and again.
pub fn search(maps: &Atlas, from: Pt, what: &What, room: Room, wanted: &dyn Fn() -> bool, mut tell: impl FnMut(Vec<Found>)) -> Vec<Found> {
    let _claim = crate::memory::claim(crate::memory::User::Find, crate::memory::FOR_A_PLACE);
    let mut s = Search { maps, from, k: from.metres_per_unit(), room, wanted, towns: vec![], known: BTreeSet::new(), list: vec![], plain: matches!(what, What::Stop(_)) };
    match what {
        What::Stop(c) => {
            for r in 0..=FAR {
                if !s.ring(tile_at(from), r, |f, t| (f.class == *c).then(|| (t.text(f.name).unwrap_or("").into(), 0.0)), None) {
                    break;
                }
                // One ring more, as the corners of this one are farther away than the sides of the next.
                if s.list.len() >= 8 && r > 0 {
                    break;
                }
                if r % 2 == 1 && !s.list.is_empty() {
                    tell(s.told());
                }
            }
        }
        What::Name(n) => {
            let q = Query::new(n);
            if q.words.is_empty() {
                return vec![];
            }
            let all = q.all();
            let (mut looked, mut also) = (0, vec![]);
            // The towns nearby, what is nearby itself, the towns farther away, and the rest if there was little.
            for part in 0..4 {
                let go_on = match part {
                    0 => (0..=TOWNS_NEAR).all(|r| s.towns_called(&q, r)),
                    1 => (0..NEAR).all(|r| {
                        let ok = s.ring(tile_at(from), r, |f, t| fits(&q, all, f, t), Some(&|x| q.fits(x).is_some_and(|m| m.0 == all)));
                        if r % 2 == 1 {
                            tell(s.told());
                        }
                        ok
                    }),
                    2 => (TOWNS_NEAR + 1..=TOWNS).all(|r| {
                        let ok = s.towns_called(&q, r);
                        if r % 4 == 0 && s.new_towns(&q, &mut looked, &mut also) {
                            tell(s.told());
                        }
                        ok
                    }),
                    _ => s.list.len() >= 6 || (NEAR..=FAR).all(|r| {
                        let ok = s.ring(tile_at(from), r, |f, t| fits(&q, all, f, t), Some(&|x| q.fits(x).is_some_and(|m| m.0 == all)));
                        if r % 4 == 3 {
                            tell(s.told());
                        }
                        ok
                    }),
                };
                s.new_towns(&q, &mut looked, &mut also);
                if !go_on {
                    break;
                }
                // "Gare Annecy": what is called the first, near what is called the second.
                also.sort_by(|a: &(usize, u32, f32), b| (b.1.count_ones(), a.2).partial_cmp(&(a.1.count_ones(), b.2)).unwrap_or(core::cmp::Ordering::Equal));
                also.truncate(3);
                for (i, mask, _) in also.drain(..) {
                    let at = s.towns[i].at;
                    let need = all & !mask;
                    for r in 0..=IN_TOWN {
                        s.ring(tile_at(at), r, |f, t| fits(&q, need, f, t), Some(&|x| q.fits(x).is_some_and(|m| m.0 & need == need)));
                    }
                    let k = s.k;
                    s.list.retain(|h| h.f.class.is_place() || h.f.at.units_to(at) * k < TOWN_M || h.f.metres < 9_000.0);
                }
                tell(s.told());
            }
        }
    }
    s.told()
}
/// The name of a thing with these words in it, and how well it fits.
fn fits(q: &Query, need: u32, f: &crate::map::Feature, t: &Tile) -> Option<(String, f32)> {
    // Towns are known already.
    if matches!(f.class, Class::City | Class::Town | Class::Village) {
        return None;
    }
    let name = t.text(f.name)?;
    let (mask, worse) = q.fits(name)?;
    (mask & need == need).then(|| (name.into(), worse * 3.0))
}

impl<'m, 'a> Search<'m, 'a> {
    /// Goes on for as long as it is wanted and there is memory.
    fn can(&self) -> bool {
        (self.wanted)() && (self.room)() >= ENOUGH
    }

    /// The towns, passes and peaks with one of the words in their name, in the tiles for smaller scales `r` steps away.
    fn towns_called(&mut self, q: &Query, r: i32) -> bool {
        let size = 1 << (crate::geo::WORLD_BITS - 12);
        for (x, y) in ring((self.from.x / size, self.from.y / size), r) {
            if !self.can() {
                return false;
            }
            if !self.known.contains(&(x, y)) && self.maps.names(12, x, y, |n| q.fits(n).is_some()) {
                self.towns_in(x, y);
            }
        }
        true
    }
    /// All the towns and villages of a tile.
    fn towns_in(&mut self, x: u32, y: u32) {
        if !self.known.insert((x, y)) {
            return;
        }
        let Some(b) = self.maps.tile(12, x, y) else { return };
        let t = Tile::decode_places(&b);
        let size = 1 << (crate::geo::WORLD_BITS - 12);
        for f in &t.features {
            let (Some(name), Some(&(px, py))) = (t.text(f.name), t.ring(f.rings.0).first()) else { continue };
            let u = size >> EXTENT_BITS;
            let at = Pt::new(x as i32 * size + px as i32 * u, y as i32 * size + py as i32 * u);
            // At the edge of a tile it is in the next one as well.
            if !self.towns.iter().any(|t| t.name == name && t.at.units_to(at) * self.k < 3_000.0) {
                self.towns.push(Town { name: name.into(), at, class: f.class });
            }
        }
    }
    /// Goes through the towns that have come since the last time: those with all the words are an answer, those
    /// with some of them may be where the rest is.
    fn new_towns(&mut self, q: &Query, looked: &mut usize, also: &mut Vec<(usize, u32, f32)>) -> bool {
        let before = self.list.len();
        for i in *looked..self.towns.len() {
            let t = &self.towns[i];
            let Some((mask, worse)) = q.fits(&t.name) else { continue };
            let town = !matches!(t.class, Class::Pass | Class::Peak);
            let metres = t.at.units_to(self.from) * self.k;
            if mask == q.all() {
                let f = Found { name: t.name.clone(), class: t.class, at: t.at, town: String::new(), metres, plain: false, rank: worse * 3.0 + weight(t.class) };
                // One that lies close by may be here already, from the detailed tiles.
                if town || !self.list.iter().any(|h| h.f.name == f.name && h.f.at.units_to(f.at) * self.k < 40.0) {
                    self.list.push(Hit { f, street: None, placed: town });
                }
            } else if town && worse < 1.6 {
                also.push((i, mask, metres));
            }
        }
        *looked = self.towns.len();
        self.list.len() > before
    }

    /// The tiles `r` steps away from one: what is wanted in them. `text`: whether a name is worth a closer look.
    fn ring(&mut self, c: (u32, u32), r: i32, want: impl Fn(&crate::map::Feature, &Tile) -> Option<(String, f32)>, text: Option<&dyn Fn(&str) -> bool>) -> bool {
        let size = 1 << (crate::geo::WORLD_BITS - 14);
        for (x, y) in ring((c.0 as i32, c.1 as i32), r) {
            if !self.can() {
                return false;
            }
            if text.is_some_and(|text| !self.maps.names(14, x, y, text)) {
                continue;
            }
            let Some(b) = self.maps.tile(14, x, y) else { continue };
            let t = Tile::decode_named(&b);
            for f in &t.features {
                if f.flags & flag::NO_BIKES != 0 && f.class.is_road() {
                    continue;
                }
                let Some((name, rank)) = want(f, &t) else { continue };
                let l = t.ring(f.rings.0);
                let Some(&(px, py)) = l.get(l.len() / 2) else { continue };
                let u = size >> EXTENT_BITS;
                let at = Pt::new(x as i32 * size + (px as i32).clamp(0, 4095) * u, y as i32 * size + (py as i32).clamp(0, 4095) * u);
                let street = if f.class.is_stop() { street_at(&t, (px, py)) } else { None };
                self.add(name, f.class, at, rank, street);
            }
        }
        true
    }

    fn add(&mut self, name: String, class: Class, at: Pt, rank: f32, street: Option<String>) {
        let metres = at.units_to(self.from) * self.k;
        let name = if name.is_empty() { STOPS.iter().find(|s| s.0 == class).map_or("", |s| s.1).into() } else { name };
        // A street is in the map in many pieces: the nearest one counts.
        let near = if class.is_place() { 40.0 } else { 2_500.0 };
        if let Some(o) = self.list.iter_mut().map(|o| &mut o.f).find(|o| o.class.is_place() == class.is_place() && o.name == name && o.at.units_to(at) * self.k < near) {
            if metres < o.metres {
                (o.at, o.metres) = (at, metres);
            }
            return;
        }
        // One without a name is known by its street.
        let (name, street) = match street {
            Some(s) if self.plain && self.kind_only(&name) => (s, None),
            s => (name, s),
        };
        self.list.push(Hit { f: Found { name, class, at, town: String::new(), metres, plain: self.plain, rank: rank + 0.5 }, street, placed: false });
        // Only what may still be shown is kept.
        if self.list.len() > 300 {
            self.sort();
            self.list.truncate(150);
        }
    }

    fn kind_only(&self, name: &str) -> bool {
        STOPS.iter().any(|s| s.1 == name)
    }
    fn sort(&mut self) {
        let value = |f: &Found| f.rank + libm::logf(1.0 + f.metres / 1000.0) * 1.5;
        self.list.sort_by(|a, b| value(&a.f).total_cmp(&value(&b.f)));
    }
    /// The best so far, with the towns they are in: only these need to know.
    fn told(&mut self) -> Vec<Found> {
        self.sort();
        for i in 0..self.list.len().min(MOST) {
            if self.list[i].placed {
                continue;
            }
            let town = self.town_at(self.list[i].f.at);
            let h = &mut self.list[i];
            h.placed = true;
            h.f.town = match (h.street.take(), town) {
                (Some(s), Some(t)) => alloc::format!("{s}, {t}"),
                (s, t) => s.or(t).unwrap_or_default(),
            };
        }
        self.list.iter().take(MOST).map(|h| h.f.clone()).collect()
    }
    fn town_at(&mut self, at: Pt) -> Option<String> {
        let size = 1 << (crate::geo::WORLD_BITS - 12);
        // Larger places are the better answer to "where is that".
        let k = self.k;
        let far = |t: &Town| t.at.units_to(at) * k * match t.class { Class::City => 0.4, Class::Town => 0.6, _ => 1.0 };
        let t = |v: i32| (v / size) as u32;
        self.towns_in(t(at.x), t(at.y));
        // Then the tiles that begin so close by that a nearer one may be in them.
        let is_town = |t: &&Town| !matches!(t.class, Class::Pass | Class::Peak);
        let near = self.towns.iter().filter(is_town).map(far).fold(6_000.0, f32::min);
        let rim = (near * 1.3 / k) as i32;
        for y in t(at.y - rim)..=t(at.y + rim) {
            for x in t(at.x - rim)..=t(at.x + rim) {
                self.towns_in(x, y);
            }
        }
        let t = self.towns.iter().filter(is_town).min_by(|a, b| far(a).total_cmp(&far(b)))?;
        (t.at.units_to(at) * self.k < 9_000.0).then(|| t.name.clone())
    }
}

/// The name of the nearest street in a tile, if one is near.
fn street_at(t: &Tile, p: (i16, i16)) -> Option<String> {
    let q = Pt::new(p.0 as i32, p.1 as i32);
    // About 50 m; a unit is some 40 cm.
    let mut best = (120.0, None);
    for f in t.features.iter().filter(|f| f.class.is_road() && f.flags & flag::NO_BIKES == 0) {
        if t.text(f.name).is_none() {
            continue;
        }
        for w in t.ring(f.rings.0).windows(2) {
            let (a, b) = (Pt::new(w[0].0 as i32, w[0].1 as i32), Pt::new(w[1].0 as i32, w[1].1 as i32));
            let near = |a: i32, b: i32, q: i32| q > a.min(b) - 120 && q < a.max(b) + 120;
            if near(a.x, b.x, q.x) && near(a.y, b.y, q.y) {
                let d = crate::geo::closest_on_segment(q, a, b).1;
                if d < best.0 {
                    best = (d, t.text(f.name));
                }
            }
        }
    }
    best.1.map(Into::into)
}

/// The tiles that are `r` steps away from the middle one, once around: neighbours are mostly in the same map, and
/// to change from one file to another takes time.
fn ring(c: (i32, i32), r: i32) -> impl Iterator<Item = (u32, u32)> {
    let sides = (-r..r).flat_map(move |k| [(0, (k, -r)), (1, (r, k)), (2, (-k, r)), (3, (-r, -k))]);
    let mut all: Vec<(u8, (i32, i32))> = if r == 0 { vec![(0, (0, 0))] } else { sides.collect() };
    all.sort_by_key(|s| s.0);
    all.into_iter().filter_map(move |(_, (x, y))| Some((u32::try_from(c.0 + x).ok()?, u32::try_from(c.1 + y).ok()?)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::build::{map_head, map_head_len, Grid, TileOut};
    use crate::geo::Rect;
    use crate::map::Map;

    #[test]
    fn words_are_compared_as_people_write_them() {
        assert_eq!(fold("Saint-Pierre-d'Entremont"), "saint pierre d entremont");
        assert_eq!(fold("Œuvre Çà ÉTÉ Straße e\u{301}"), "oeuvre ca ete strasse e");
        let fits = |q: &str, n: &str| Query::new(q).fits(n).filter(|m| m.0 == Query::new(q).all()).map(|m| m.1);
        assert_eq!(fits("rue de la gare", "Rue de la Gare"), Some(0.0));
        assert_eq!(fits("12 rue gare", "Rue de la Gare"), Some(0.0));
        assert!(fits("st pier", "Saint-Pierre-d'Entremont").unwrap() > fits("st pierre d'entremont", "Saint-Pierre-d'Entremont").unwrap());
        assert!(fits("bordaux", "Bordeaux").is_some() && fits("brdoeux", "Bordeaux").is_none() && fits("bodreaux", "Bordeaux").is_some());
        assert!(fits("lac", "Rue de la Gare").is_none() && fits("rue de lyon", "Rue de la Gare").is_none());
        assert!(fits("bd", "Boulevard Vauban").is_some());
        // Only small words: then they are what is meant.
        assert!(fits("la", "La Tour").is_some());
        assert!(Query::new("  '- ").words.is_empty());
        for (a, b, yes) in [("annecy", "anecy", true), ("annecy", "annexy", true), ("annecy", "annceyx", false), ("lyon", "lion", false), ("aaaaaa", "aaaaa", true)] {
            assert_eq!(alike(a, b), yes, "{a} {b}");
        }
    }

    #[test]
    fn every_kind_of_place_nearby_is_found_nearest_first() {
        // Three tiles beside each other with a street and stops, and above them a tile with a town.
        let grids = [Grid { zoom: 14, x0: 8460, y0: 5880, cols: 4, rows: 1 }, Grid { zoom: 12, x0: 2115, y0: 1470, cols: 1, rows: 1 }];
        let mut tiles: Vec<TileOut> = (0..5).map(|_| TileOut::default()).collect();
        let far = ["Chez Anton", "Chez Berta", "Chez Cesar", "Chez Dora", "Chez Emil"];
        for (i, (c, _)) in STOPS.iter().enumerate() {
            tiles[3].place(*c, far[i], "", 0, (1000 + 100 * i as i32, 2048));
            let i = i as i32;
            // Without a name, and the last ones close to the street.
            tiles[1].place(*c, "", "", 0, (2048, 1048 - 100 * i));
        }
        tiles[1].line(Class::Minor, 0, "Rue du Lac", "", &[(0, 700), (4000, 700)]);
        tiles[4].place(Class::Town, "Testbourg", "", 100, (1536, 512));
        let (mut entries, mut body) = (vec![], vec![]);
        for t in tiles {
            let b = t.finish().unwrap();
            entries.push(((map_head_len(&grids) + body.len()) as u32, b.len() as u32));
            body.extend(b);
        }
        let mut m = map_head(Rect { x0: 0, y0: 0, x1: 1 << 30, y1: 1 << 30 }, 0, &grids, &entries);
        m.extend(body);
        let maps = Atlas::new(vec![Map::open(&m).unwrap()]);
        let (size, u) = (1 << (crate::geo::WORLD_BITS - 14), 1 << (crate::geo::WORLD_BITS - 14 - EXTENT_BITS));
        let me = Pt::new(8461 * size + 2048 * u, 5880 * size + 2048 * u);
        let look = |what: What| search(&maps, me, &what, || usize::MAX, &|| true, |_| ());
        for (i, (c, kind)) in STOPS.into_iter().enumerate() {
            let v = look(What::Stop(c));
            assert!(v.len() == 2 && v.iter().all(|f| f.class == c && f.town == "Testbourg"), "{kind}: {v:?}");
            assert_eq!([&v[0].name, &v[1].name], [if i < 3 { kind } else { "Rue du Lac" }, far[i]]);
            // A unit of a tile is this long here.
            let k = me.metres_per_unit() * u as f32;
            for (f, away) in v.iter().zip([1000 + 100 * i, 2 * 4096 - 1048 + 100 * i]) {
                assert!((f.metres - away as f32 * k).abs() < 2.0, "{kind}: {} m, not {} m", f.metres, away as f32 * k);
            }
        }
        // By its name: the beginning of a word is enough.
        for (what, name, class) in [("rue lac", "Rue du Lac", Class::Minor), ("testb", "Testbourg", Class::Town), ("chez dor", "Chez Dora", Class::Toilets)] {
            let v = look(What::Name(what.into()));
            assert!(v.first().is_some_and(|f| f.name == name && f.class == class), "{what}: {v:?}");
        }
        assert!(look(What::Name("nowhere".into())).is_empty());
    }

    #[test]
    fn rings_have_every_tile_once() {
        let mut all: Vec<(u32, u32)> = (0..=4).flat_map(|r| ring((10, 10), r)).collect();
        assert_eq!(all.len(), 81);
        all.sort_unstable();
        all.dedup();
        assert_eq!(all.len(), 81);
        assert_eq!(ring((0, 0), 1).count(), 3, "nothing beyond the edge of the world");
    }
}
