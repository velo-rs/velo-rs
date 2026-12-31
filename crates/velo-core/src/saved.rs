//! Places with a name of the rider's: Home, Work. Unlike the last ones they stay until they are deleted. They are a small file
//! on the storage chip, which a spreadsheet can read. With the settings there would be no room for them, and those are what
//! riders pass on to others.
use crate::geo::Pt;
use crate::goals::short;
use crate::keyboard::Keyboard;
use crate::lang::{sense, tr};
use crate::net::Request;
use crate::pages::{answers, go, line, main, row, text, two, Act, Kind, Page, Row};
use crate::ui::App;
use alloc::{boxed::Box, format, string::String, vec, vec::Vec};
use core::fmt::Write;

pub type Place = (Pt, String);
/// As many as one finds at a glance.
pub const MOST: usize = 8;
/// Closer together it is the same place: a finger on the map is no more exact.
pub(crate) const SAME_M: f32 = 30.0;
/// The first line of the file.
const HEAD: &str = "latitude,longitude,name\n";
/// What a place is called that nobody has named.
pub(crate) const UNNAMED: [&str; 2] = ["Place on the map", "Marked place"];
/// Where a ride began.
pub(crate) const BEGAN: &str = "Start";
/// What to call a place on the screen. Only the names above and of what is looked for nearby are ours.
pub(crate) fn place_name(n: &str) -> &str {
    let ours = UNNAMED.contains(&n) || n == "Place" || crate::search::STOPS.iter().any(|s| s.1 == n);
    if n == BEGAN { sense(n, "place") } else if ours { tr(n) } else { n }
}

pub(crate) fn same(a: Pt, b: Pt) -> bool {
    a.units_to(b) * a.metres_per_unit() < SAME_M
}
/// Gives the place there a name, or another one; without a name it is gone. `false` if there is no room for one more.
pub fn change(l: &mut Vec<Place>, at: Pt, name: Option<&str>) -> bool {
    match (l.iter().position(|p| same(p.0, at)), name) {
        (Some(i), Some(n)) => l[i].1 = short(n),
        (Some(i), None) => drop(l.remove(i)),
        (None, Some(n)) if l.len() < MOST => l.push((at, short(n))),
        (None, Some(_)) => return false,
        (None, None) => {}
    }
    true
}
pub fn write(l: &[Place]) -> String {
    let mut t = String::from(HEAD);
    for (p, name) in l {
        let (lat, lon) = p.to_lat_lon();
        let odd = name.contains([',', '"']);
        let name = if odd { format!("\"{}\"", name.replace('"', "\"\"")) } else { name.clone() };
        let _ = writeln!(t, "{lat:.6},{lon:.6},{name}");
    }
    t
}
/// Also as a spreadsheet writes it that has commas in its numbers. What is no place is left out.
pub fn read(t: &str) -> Vec<Place> {
    let place = |line: &str, between: char| {
        let mut parts = line.splitn(3, between);
        let mut number = |most: f64| parts.next()?.trim().replace(',', ".").parse::<f64>().ok().filter(|v| v.abs() <= most);
        let at = Pt::from_lat_lon(number(85.0)?, number(180.0)?);
        let name = parts.next()?.trim();
        let name = name.strip_prefix('"').and_then(|n| n.strip_suffix('"')).map_or(name.into(), |n| n.replace("\"\"", "\""));
        let name = short(name.replace(char::is_control, "").trim());
        (!name.is_empty()).then_some((at, name))
    };
    t.lines().filter_map(|l| place(l, ',').or_else(|| place(l, ';'))).take(MOST).collect()
}

impl App<'_> {
    /// `None` while the storage chip has not been read, or does not work. The demo has nothing to do with the rider's places.
    pub(crate) fn saved(&self) -> Option<&Vec<Place>> {
        self.storage.as_ref().filter(|_| !self.in_demo())?.places.as_ref()
    }
    pub(crate) fn saved_at(&self, p: Pt) -> Option<&Place> {
        self.saved()?.iter().find(|s| same(s.0, p))
    }
    /// On the page of a place: to save it, or what it is saved as.
    pub(crate) fn save_row(&self, p: Pt, name: &str) -> Option<Row> {
        let all = self.saved()?;
        Some(match self.saved_at(p) {
            Some((at, n)) => two("Saved place", n.clone(), Page::Saved(*at)),
            None if all.len() >= MOST => row("Save place", say!("{} of {}", MOST, MOST), Kind::Button(false), Act::None),
            None => {
                let name = if UNNAMED.contains(&name) { "" } else { name };
                go("Save place", String::new(), Page::NamePlace(p, Box::new(Keyboard::place(name))))
            }
        })
    }
    pub(crate) fn saved_rows(&self, p: &Page) -> Vec<Row> {
        let (Page::Saved(at) | Page::DeletePlace(at)) = p else { return vec![] };
        let Some((at, name)) = self.saved_at(*at) else { return vec![text("Place unavailable.")] };
        let mut v = vec![line(name.clone())];
        if let Page::DeletePlace(_) = p {
            answers(&mut v, "Cancel", "Delete place", true, Act::DeletePlace(*at));
        } else {
            v.push(main("Navigate here", self.here().is_some(), Act::WayTo(*at, name.clone(), String::new())));
            v.push(go("Rename", String::new(), Page::NamePlace(*at, Box::new(Keyboard::place(name)))));
            v.push(go("Delete place", String::new(), Page::DeletePlace(*at)));
        }
        v
    }
    /// The name has been typed. One that another place has already would only be confusing.
    pub(crate) fn name_place(&mut self, at: Pt, name: &str) {
        let name = short(name.trim());
        let taken = |s: &Place| !same(s.0, at) && s.1.to_lowercase() == name.to_lowercase();
        if self.saved().is_some_and(|l| l.iter().any(taken)) {
            let now = self.now;
            return self.say("Name already used", now);
        }
        self.back(false);
        self.keep_place(at, Some(name));
    }
    /// It is shown at once. The chip may be busy with a way, and has the last word.
    pub(crate) fn keep_place(&mut self, at: Pt, name: Option<String>) {
        if self.in_demo() {
            return;
        }
        let Some(l) = self.storage.as_mut().and_then(|s| s.places.as_mut()) else { return };
        if change(l, at, name.as_deref()) {
            if let (Some(c), Some(n)) = (self.goals.choice.as_mut().filter(|c| same(c.at, at)), &name) {
                c.name.clone_from(n);
            }
            self.send(Request::KeepPlace(at, name));
        }
        self.dirty = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(i: usize) -> Pt {
        Pt::from_lat_lon(45.9 + i as f64 * 0.01, 6.12)
    }

    #[test]
    fn the_file_can_be_read_again_and_by_others() {
        let l: Vec<Place> = ["Home", "Work, \"new\"", "Crêperie", "a;b;c"].iter().enumerate().map(|(i, n)| (at(i), (*n).into())).collect();
        let t = write(&l);
        assert!(t.starts_with("latitude,longitude,name\n45.900000,6.120000,Home\n45.910000,6.120000,\"Work, \"\"new\"\"\"\n"), "{t}");
        let back = read(&t);
        assert!(back.len() == 4 && back.iter().zip(&l).all(|(a, b)| a.1 == b.1 && a.0.units_to(b.0) * b.0.metres_per_unit() < 1.0), "{back:?}");
        // From a spreadsheet of another country, with its line ends.
        let theirs = "\u{feff}latitude;longitude;name\r\n45,900000;6,120000;Home\r\n\r\n";
        assert_eq!(read(theirs), read(&write(&l[..1])));
        // Nothing else is a place, and there is an end to it.
        for t in ["", "45.9,6.1", "45.9,6.1,", "45.9,6.1,  ", "95,6,North", "45,181,East", "NaN,6,x", "inf,6,x", "x,y,z", "45.9;6.1"] {
            assert!(read(t).is_empty(), "{t:?}");
        }
        assert_eq!(read(&write(&l[..1]).repeat(20)).len(), MOST);
        assert_eq!(read(&format!("45,6,{}é", "x".repeat(39)))[0].1.len(), 39, "never in the middle of a letter");
    }

    #[test]
    fn there_is_one_name_for_each_place() {
        let mut l = vec![];
        assert!((0..MOST).all(|i| change(&mut l, at(i), Some("x"))) && !change(&mut l, at(MOST), Some("x")));
        let k = at(3).metres_per_unit();
        let beside = Pt::new(at(3).x + (20.0 / k) as i32, at(3).y);
        assert!(change(&mut l, beside, Some("Home")) && l.len() == MOST && l[3] == (at(3), "Home".into()));
        assert!(change(&mut l, beside, None) && l.len() == MOST - 1 && change(&mut l, beside, None) && l.len() == MOST - 1);
    }
}
