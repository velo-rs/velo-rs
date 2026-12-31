//! The roads of the tiles that a way needs, worked out: which lines meet where. In a city that is most of the work, and
//! the same tiles are needed again and again: around both ends, by the search, for the line and for the turns. So what
//! has been worked out stays for a while, as long as there is enough memory for the rest.
use crate::geo::Pt;
use crate::map::{flag, Atlas, Class, Found, Tile, ZOOMS};
use crate::memory::MISSED;
use crate::roads::{Need, Roads, Room, SIZE, SPARE, TOO_LITTLE, ZOOM};
use alloc::{rc::Rc, vec::Vec};
use core::sync::atomic::Ordering::Relaxed;

/// So much is kept at the most, and nothing at all when less than `ENOUGH` would be left: the search needs that.
const MOST: usize = 1200 << 10;
const ENOUGH: usize = 1400 << 10;

struct Kept {
    at: (u32, u32),
    need: Need,
    roads: Rc<Roads>,
}

pub(crate) struct Shelf<'m, 'a> {
    pub maps: &'m Atlas<'a>,
    pub room: Room,
    pub ticket: crate::net::WayTicket,
    /// Search work across all attempts, including those that ran out of memory.
    pub visited: usize,
    /// The uncovered tile closest to the trip, scored by distance via its centre.
    /// Keep a single candidate even on a long search along a map boundary.
    pub gap: Option<(f32, Pt)>,
    /// The one that was used last comes last.
    kept: Vec<Kept>,
    /// The roads of the overview instead: the proper ones, the long small ones, and what links them. A tile of it is as large
    /// as sixteen of the others. To the search that is the same world, only smaller: all places in it are a quarter of the
    /// real ones.
    pub rough: bool,
    /// Of the overview only the larger roads and what links them, where not all of them are needed.
    pub larger: bool,
}
/// How much smaller, as a power of two.
pub(crate) const ROUGH: u32 = (ZOOMS[0] - ZOOMS[1]) as u32;
/// Metres for a step of the world around a place.
pub(crate) fn scale(p: Pt, rough: bool) -> f32 {
    if rough { Pt::new(p.x << ROUGH, p.y << ROUGH).metres_per_unit() * (1 << ROUGH) as f32 } else { p.metres_per_unit() }
}

pub(crate) fn only(b: &Found, need: Need) -> Tile {
    Tile::decode_only(b, |c, f| f & (flag::LABEL | flag::NO_BIKES) == 0 && need.has(c))
}

/// The roads of an overview. The small ones in it that are marked link two others, and their mark is not for the eye alone. That
/// a road may be ridden one way only is not known there.
fn links(b: &Found, need: Need) -> Tile {
    let small = |c: Class| c < Class::Cycleway;
    let mut t = Tile::decode_only(b, |c, f| c.is_road() && f & flag::NO_BIKES == 0 && if f & flag::LABEL == 0 { need.has(c) } else { small(c) });
    t.features.iter_mut().for_each(|f| f.flags &= !(flag::LABEL | flag::ONEWAY));
    t
}

/// About how much memory it takes to work out the roads of a tile, together with the tile. Measured with the maps of whole regions.
fn takes(t: &Tile) -> usize {
    t.features.iter().filter(|f| f.flags & flag::LABEL == 0).map(|f| 200 + 32 * t.ring(f.rings.0).len()).sum()
}

impl<'m, 'a> Shelf<'m, 'a> {
    pub fn new(maps: &'m Atlas<'a>, room: Room) -> Self {
        Shelf { maps, room, ticket: Default::default(), visited: 0, gap: None, kept: Vec::new(), rough: false, larger: false }
    }
    pub fn rough(maps: &'m Atlas<'a>, room: Room) -> Self {
        Shelf { rough: true, ..Self::new(maps, room) }
    }
    pub fn scale(&self, p: Pt) -> f32 {
        scale(p, self.rough)
    }
    /// A roadless tile inside a map is not evidence that another map would help.
    pub fn missing(&mut self, t: (u32, u32), ends: [Pt; 2]) -> bool {
        let d = if self.rough { ROUGH } else { 0 };
        let limit = 1 << (ZOOM as u32 - d);
        if t.0 >= limit || t.1 >= limit {
            return false;
        }
        let mid = Pt::new(t.0 as i32 * SIZE + SIZE / 2, t.1 as i32 * SIZE + SIZE / 2);
        let place = Pt::new(mid.x << d, mid.y << d);
        if self.maps.covers(place) {
            return false;
        }
        let via = (mid.units_to(ends[0]) + mid.units_to(ends[1])) * (1 << d) as f32;
        if self.gap.is_none_or(|g| via < g.0) {
            self.gap = Some((via, place));
        }
        true
    }

    pub fn bytes(&self) -> usize {
        self.kept.iter().map(|k| k.roads.bytes()).sum()
    }

    /// The roads of a tile, `None` if there is no map of it. With `Need::All` their names are there too.
    pub fn get(&mut self, at: (u32, u32), need: Need) -> Result<Option<Rc<Roads>>, &'static str> {
        if !self.ticket.wanted() {
            return Err("Search cancelled");
        }
        if let Some(i) = self.kept.iter().position(|k| k.at == at && k.need == need) {
            self.kept[i..].rotate_left(1);
            return Ok(self.kept.last().map(|k| k.roads.clone()));
        }
        while !self.kept.is_empty() && (self.bytes() > MOST || (self.room)() < ENOUGH) {
            self.kept.remove(0);
        }
        let r = match self.make(at, need) {
            Err(TOO_LITTLE) if !self.kept.is_empty() => {
                self.kept.clear();
                self.make(at, need)?
            }
            r => r?,
        };
        let Some(roads) = r.map(Rc::new) else { return Ok(None) };
        self.kept.push(Kept { at, need, roads: roads.clone() });
        Ok(Some(roads))
    }

    fn make(&self, at: (u32, u32), need: Need) -> Result<Option<Roads>, &'static str> {
        let missed = MISSED.load(Relaxed);
        let Some(b) = self.maps.tile(if self.rough { ZOOMS[1] } else { ZOOM }, at.0, at.1) else {
            // To want of memory it must not look as if there were no map.
            return if MISSED.load(Relaxed) == missed { Ok(None) } else { Err(TOO_LITTLE) };
        };
        // While it is worked out, a tile takes several times its size. If that is not there, others would get nothing.
        if (self.room)() <= SPARE + b.len() * if need == Need::All { 6 } else { 3 } {
            return Err(TOO_LITTLE);
        }
        let t = if self.rough { links(&b, if self.larger { need } else { Need::All }) } else if need == Need::All { Tile::decode_roads(&b) } else { only(&b, need) };
        drop(b);
        // With every footpath the roads take far more than the tile, and how much depends on them: half of a tile may be houses
        // and water.
        if need == Need::All && !self.rough && (self.room)() <= (SPARE + takes(&t)).saturating_sub(t.bytes()) {
            return Err(TOO_LITTLE);
        }
        let mut r = Roads::default();
        r.rough = self.rough;
        r.add(at, t, if self.rough { Need::All } else { need }, None).ok_or(TOO_LITTLE)?;
        r.trim();
        r.link().ok_or(TOO_LITTLE)?;
        Ok(Some(r))
    }
}
