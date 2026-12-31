//! What the packages and the map server lack, and OpenStreetMap's query service has: peaks and passes, and one-way roads that
//! bicycles may ride both ways.
use crate::both_ways::BothWays;
use crate::geo::{Pt, Rect};
use crate::tops::{Top, Tops};
use alloc::{format, string::String, vec::Vec};

pub const SERVER: &str = "https://overpass-api.de/api/interpreter";

/// Those of one map square.
#[derive(Default, Clone, Debug)]
pub struct Extras {
    pub tops: Tops,
    pub both_ways: BothWays,
}
/// Those of one tile, in its steps.
#[derive(Default)]
pub struct Extra<'a> {
    pub tops: Vec<(&'a Top, (i32, i32))>,
    pub both_ways: Vec<[Pt; 2]>,
}
impl Extras {
    pub fn within(&self, z: u8, x: u32, y: u32) -> Extra<'_> {
        Extra { tops: self.tops.within(z, x, y), both_ways: self.both_ways.within(z, x, y) }
    }
}

/// An area as the service wants it.
pub(crate) fn area(b: Rect) -> String {
    let ((n, w), (s, e)) = (Pt::new(b.x0, b.y0).to_lat_lon(), Pt::new(b.x1, b.y1).to_lat_lon());
    format!("({s:.3},{w:.3},{n:.3},{e:.3})")
}
/// A question as the body of a form.
pub(crate) fn form(question: &str) -> String {
    let mut o = String::from("data=");
    for c in question.bytes() {
        if c.is_ascii_alphanumeric() { o.push(c as char) } else { o += &format!("%{c:02X}") }
    }
    o
}
