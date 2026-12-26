//! Peaks and passes, which Geofabrik's packages do not have. OpenStreetMap's query service gives them for a whole
//! region at once, as a small table: a few dozen bytes for each.
use crate::geo::{Pt, Rect};
use crate::map::{Class, EXTENT_BITS};
use crate::geo::WORLD_BITS;
use alloc::{format, string::String, vec::Vec};

pub const SERVER: &str = "https://overpass-api.de/api/interpreter";
/// Two with the same name this near to each other are one: the saddle, and the highest point of the road over it.
const SAME: f32 = 400.0;

#[derive(Clone, Debug, PartialEq)]
pub struct Top {
    pub class: Class,
    pub name: String,
    /// Metres above the sea.
    pub ele: Option<i32>,
    pub at: Pt,
    /// A road goes over it.
    road: bool,
}

/// What to ask for, as the body of a form.
pub fn question(b: Rect) -> String {
    let ((n, w), (s, e)) = (Pt::new(b.x0, b.y0).to_lat_lon(), Pt::new(b.x1, b.y1).to_lat_lon());
    let area = format!("({s:.3},{w:.3},{n:.3},{e:.3})");
    let q = format!("[out:csv(::lat,::lon,\"natural\",\"mountain_pass\",\"ele\",\"name\";false;\"\t\")][timeout:25];(node[natural~\"^(peak|volcano|saddle)$\"][name]{area};node[mountain_pass=yes][name]{area};);out;");
    let mut o = String::from("data=");
    for c in q.bytes() {
        if c.is_ascii_alphanumeric() { o.push(c as char) } else { o += &format!("%{c:02X}") }
    }
    o
}

/// One line of the answer.
pub fn read(line: &str) -> Option<Top> {
    let mut f = line.split('\t');
    let mut next = || f.next().map(str::trim);
    let (lat, lon): (f64, f64) = (next()?.parse().ok()?, next()?.parse().ok()?);
    let (natural, road, ele, name) = (next()?, next()? == "yes", next()?, next()?);
    let ok = lat.abs() < 85.0 && lon.abs() < 180.0 && !name.is_empty() && name.len() < 100;
    let shown = name.chars().all(|c| !c.is_control() && ((c as u32) < 0x180 || matches!(c, '’' | '‘' | '–' | '—')));
    let class = if road || natural == "saddle" { Class::Pass } else { Class::Peak };
    // "1183", "1183.4" or "1183 m".
    let ele = ele.split([' ', 'm', ';']).next().and_then(|e| e.replace(',', ".").parse::<f32>().ok()).filter(|e| (-500.0..9000.0).contains(e));
    (ok && shown).then(|| Top { class, name: name.into(), ele: ele.map(|e| (e + 0.5) as i32), at: Pt::from_lat_lon(lat, lon), road })
}

/// Those of one map square.
#[derive(Default, Clone, Debug)]
pub struct Tops(Vec<Top>);
impl Tops {
    pub fn new(mut v: Vec<Top>) -> Self {
        // The same twice: that on the road stays, and gets the height if only the other one has it.
        v.sort_by(|a, b| (&a.name, b.road).cmp(&(&b.name, a.road)));
        let mut out: Vec<Top> = Vec::with_capacity(v.len());
        for t in v {
            let near = |o: &&mut Top| o.class == t.class && o.at.units_to(t.at) * t.at.metres_per_unit() < SAME;
            match out.iter_mut().rev().take_while(|o| o.name == t.name).find(near) {
                Some(o) => o.ele = o.ele.or(t.ele),
                None => out.push(t),
            }
        }
        Self(out)
    }
    pub fn len(&self) -> usize {
        self.0.len()
    }
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
    /// Those in a tile, and where in it.
    pub fn within(&self, z: u8, x: u32, y: u32) -> Vec<(&Top, (i32, i32))> {
        let s = WORLD_BITS - z as u32;
        let at = |p: Pt| ((p.x & ((1 << s) - 1)) >> (s - EXTENT_BITS), (p.y & ((1 << s) - 1)) >> (s - EXTENT_BITS));
        self.0.iter().filter(|t| (t.at.x >> s, t.at.y >> s) == (x as i32, y as i32)).map(|t| (t, at(t.at))).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pass_with_a_road_is_one_pass() {
        let t = |l: &str| read(l).unwrap();
        let a = t("45.0641\t6.4079\tsaddle\t\t2642\tCol du Galibier");
        let b = t("45.0646\t6.4084\t\tyes\t\tCol du Galibier");
        let c = t("45.1346\t6.4084\tsaddle\t\t1500.6\tCol du Galibier");
        let p = t("45.08\t6.41\tpeak\t\t3228 m\tGrand Galibier");
        assert_eq!((a.class, b.class, p.class, p.ele, c.ele), (Class::Pass, Class::Pass, Class::Peak, Some(3228), Some(1501)));
        let v = Tops::new([a, b.clone(), c, p].into());
        assert_eq!(v.len(), 3);
        let (x, y) = ((b.at.x >> 16) as u32, (b.at.y >> 16) as u32);
        let here = v.within(14, x, y);
        assert_eq!((here.len(), &*here[0].0.name, here[0].0.ele, here[0].0.at), (1, "Col du Galibier", Some(2642), b.at));
        assert!((0..4096).contains(&here[0].1 .0) && (0..4096).contains(&here[0].1 .1));
    }

    #[test]
    fn nonsense_is_left_out() {
        for l in ["", "x\ty\tpeak\t\t1\tA", "45\t5\tpeak\t\t1\t", "45\t5\tpeak\t\t1", "99\t5\tpeak\t\t1\tA", "45\t5\tpeak\t\t1\t東京", "<html>\t\t\t\t\t"] {
            assert_eq!(read(l), None, "{l}");
        }
        assert_eq!(read("45\t5\tpeak\t\thigh\tA").unwrap().ele, None);
    }

    #[test]
    fn the_question_is_one_form_field() {
        let a = Pt::from_lat_lon(43.1, 8.5);
        let b = Pt::from_lat_lon(41.3, 9.6);
        let q = question(Rect { x0: a.x, y0: a.y, x1: b.x, y1: b.y });
        assert!(q.starts_with("data=%5Bout") && q.bytes().all(|c| c.is_ascii_alphanumeric() || b"=%".contains(&c)) && q.contains("41%2E300%2C8%2E500%2C43%2E100%2C9%2E600"), "{q}");
    }
}
