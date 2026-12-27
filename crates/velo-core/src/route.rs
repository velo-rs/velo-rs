//! A route to follow: the line, its heights, and the turn cues. Made from a GPX or FIT file, on the unit or by `mapc`.
//! A file without turns gets them from the roads of the map.
//!
//! ```text
//! "VRTE" u8 version, varint name, u8 has heights
//! varint point count, i32 x y of the first point
//! per further point: svar dx, svar dy;   then, if heights: per point svar decimetres (differences)
//! varint cue count, per cue: varint points since the last cue, u8 kind, u8 exit, varint road name
//! u8 whether the turns are settled; older programs neither write nor miss it
//! ```
use crate::bytes::{put_string, put_svar, put_var, Reader};
use crate::memory::{exactly, room, NoRoom};
use crate::geo::{bearing, turn, Pt};
use alloc::{string::String, vec::Vec};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
pub enum Turn {
    Straight,
    SlightLeft,
    Left,
    SharpLeft,
    SlightRight,
    Right,
    SharpRight,
    UTurn,
    Roundabout,
    Arrive,
}

impl Turn {
    pub const ALL: [Turn; 10] = {
        use Turn::*;
        [Straight, SlightLeft, Left, SharpLeft, SlightRight, Right, SharpRight, UTurn, Roundabout, Arrive]
    };
    /// From the signed change of direction in degrees, positive to the right.
    pub fn from_angle(a: f32) -> Turn {
        let m = a.abs();
        let right = a > 0.0;
        match m {
            _ if m < 20.0 => Turn::Straight,
            _ if m < 50.0 => if right { Turn::SlightRight } else { Turn::SlightLeft },
            _ if m < 120.0 => if right { Turn::Right } else { Turn::Left },
            _ if m < 165.0 => if right { Turn::SharpRight } else { Turn::SharpLeft },
            _ => Turn::UTurn,
        }
    }
}

/// The direction a line has around one of its points: the turn from `span` metres before to `span` after.
pub fn bend(pts: &[Pt], dist: &[f32], i: usize, span: f32) -> f32 {
    let at = |d: f32| {
        let k = dist.partition_point(|x| *x < d).clamp(1, pts.len() - 1);
        pts[k - 1].lerp(pts[k], ((d - dist[k - 1]) / (dist[k] - dist[k - 1]).max(0.01)).clamp(0.0, 1.0))
    };
    let (a, b) = ((dist[i] - span).max(0.0), (dist[i] + span).min(dist[pts.len() - 1]));
    if a >= dist[i] || b <= dist[i] {
        return 0.0;
    }
    turn(bearing(at(a), pts[i]), bearing(pts[i], at(b)))
}

#[derive(Clone, Debug, PartialEq)]
pub struct Cue {
    pub point: u32,
    pub turn: Turn,
    /// Which exit to take, for a roundabout; 0 if it does not apply.
    pub exit: u8,
    /// The road to turn into; may be empty.
    pub road: String,
}

/// The way in which turns are found by now. Those of an older one are looked for again.
const SETTLED: u8 = 1;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Route {
    pub name: String,
    pub pts: Vec<Pt>,
    /// Decimetres above sea level; empty if the GPX had no heights.
    pub ele: Vec<i32>,
    pub cues: Vec<Cue>,
    /// The turns were found with all of the map there, as well as this program can. No need to look for them again.
    pub settled: bool,
    /// Metres from the start to each point.
    pub dist: Vec<f32>,
    /// What it goes on, if it was looked for on the map; see `roads::Mix`. Not kept in files.
    pub mix: crate::roads::Mix,
    /// An unusually long way found near the edge of available maps. Live searches only.
    pub coverage_limited: bool,
}

impl Route {
    pub fn new(name: String, pts: Vec<Pt>, ele: Vec<i32>, cues: Vec<Cue>) -> Route {
        let mut r = Route { name, dist: Vec::with_capacity(pts.len()), pts, ele, cues, ..Route::default() };
        r.measure();
        r
    }
    /// A long route may fit while its distance table does not.
    pub(crate) fn from_search(pts: Vec<Pt>) -> Result<Self, NoRoom> {
        let mut r = Route { pts, ..Route::default() };
        exactly(&mut r.dist, r.pts.len())?;
        r.measure();
        Ok(r)
    }
    /// How far each point is from the start.
    fn measure(&mut self) {
        let Route { pts, dist, .. } = self;
        dist.clear();
        // f64 for the sum: a long route has tens of thousands of short steps.
        let (mut d, mut mpu) = (0.0f64, 0.0);
        for (i, p) in pts.iter().enumerate() {
            // The scale hardly changes along a route, and working it out is slow on the unit.
            if i % 64 == 0 {
                mpu = p.metres_per_unit();
            }
            if i > 0 {
                d += (pts[i - 1].units_to(*p) * mpu) as f64;
            }
            dist.push(d as f32);
        }
    }

    pub fn length(&self) -> f32 {
        self.dist.last().copied().unwrap_or(0.0)
    }

    /// Metres above the sea at this distance from the start.
    pub fn height_at(&self, m: f32) -> Option<f32> {
        if !self.has_heights() {
            return None;
        }
        let i = self.dist.partition_point(|d| *d <= m).clamp(1, self.pts.len() - 1);
        let t = ((m - self.dist[i - 1]) / (self.dist[i] - self.dist[i - 1]).max(0.01)).clamp(0.0, 1.0);
        Some((self.ele[i - 1] as f32 + (self.ele[i] - self.ele[i - 1]) as f32 * t) / 10.0)
    }
    pub fn has_heights(&self) -> bool {
        !self.ele.is_empty() && self.ele.len() == self.pts.len()
    }
    /// Metres of climbing in all.
    pub fn climbing(&self) -> f32 {
        crate::nav::climb_totals(&self.ele).last().unwrap_or(0.0)
    }

    /// The same way in the other direction. Each turn leads into the road that one came from before. That is only about right:
    /// what is a turn one way may be none the other way, see `roads::cues`. It is turned round where it is: there may be no
    /// memory for a second one.
    pub fn reversed(mut self) -> Route {
        let last = self.pts.len() - 1;
        let turns: Vec<Cue> = core::mem::take(&mut self.cues).into_iter().filter(|c| c.turn != Turn::Arrive).collect();
        if !self.has_heights() {
            self.ele.clear();
        }
        self.pts.reverse();
        self.ele.reverse();
        self.measure();
        let mut r = Route { mix: Default::default(), coverage_limited: false, settled: false, ..self };
        for (i, c) in turns.iter().enumerate().rev() {
            let point = last - c.point as usize;
            let turn = Turn::from_angle(bend(&r.pts, &r.dist, point, 18.0));
            if turn != Turn::Straight || c.turn == Turn::Roundabout {
                r.cues.push(Cue { point: point as u32, turn, exit: 0, road: if i > 0 { turns[i - 1].road.clone() } else { String::new() } });
            }
        }
        r.cues.push(Cue { point: last as u32, turn: Turn::Arrive, exit: 0, road: String::new() });
        r
    }

    pub fn encode(&self) -> Vec<u8> {
        self.try_encode().unwrap_or_default()
    }
    /// The same where memory is scarce.
    pub fn try_encode(&self) -> Result<Vec<u8>, NoRoom> {
        let mut o = Vec::from(*b"VRTE");
        room(&mut o, self.name.len() + 32)?;
        o.push(1);
        put_string(&mut o, &self.name);
        let heights = self.has_heights();
        o.push(heights as u8);
        put_var(&mut o, self.pts.len() as u32);
        let mut last = self.pts.first().copied().unwrap_or_default();
        o.extend_from_slice(&last.x.to_le_bytes());
        o.extend_from_slice(&last.y.to_le_bytes());
        for p in self.pts.iter().skip(1) {
            room(&mut o, 10)?;
            put_svar(&mut o, p.x - last.x);
            put_svar(&mut o, p.y - last.y);
            last = *p;
        }
        if heights {
            let mut e0 = 0;
            for &e in &self.ele {
                room(&mut o, 5)?;
                put_svar(&mut o, e - e0);
                e0 = e;
            }
        }
        room(&mut o, 5)?;
        put_var(&mut o, self.cues.len() as u32);
        let mut at = 0;
        for c in &self.cues {
            // With what may come after the last one.
            room(&mut o, c.road.len() + 16)?;
            put_var(&mut o, c.point - at);
            at = c.point;
            o.push(c.turn as u8);
            o.push(c.exit);
            put_string(&mut o, &c.road);
        }
        if self.settled {
            o.push(SETTLED);
        }
        Ok(o)
    }

    /// Whether there is memory for a route of this size.
    pub fn fits(data: &[u8]) -> bool {
        let mut r = Reader::new(data);
        let n = (|| {
            r.take(5)?;
            r.string()?;
            r.u8()?;
            r.var()
        })();
        n.is_none_or(|n| n as usize > data.len() || exactly(&mut Vec::<[u32; 4]>::new(), n as usize).is_ok())
    }
    /// `None` for anything that is not a complete, sensible route.
    pub fn decode(data: &[u8]) -> Option<Route> {
        let mut r = Reader::new(data);
        if r.take(4)? != b"VRTE" || r.u8()? != 1 {
            return None;
        }
        let name = String::from(r.string()?);
        let heights = r.u8()? != 0;
        let n = r.var()? as usize;
        // Two bytes per point at least, so a silly count cannot ask for silly memory.
        if n < 2 || n > data.len() / 2 + 1 {
            return None;
        }
        let mut p = Some(Pt::new(r.i32()?, r.i32()?)).filter(|p| p.in_world())?;
        let (mut pts, mut ele) = (Vec::new(), Vec::new());
        exactly(&mut pts, n).ok()?;
        pts.push(p);
        for _ in 1..n {
            p = p.step(r.svar()?, r.svar()?)?;
            pts.push(p);
        }
        if heights {
            exactly(&mut ele, n).ok()?;
            let mut e = 0i32;
            for _ in 0..n {
                e = e.checked_add(r.svar()?)?;
                ele.push(e);
            }
        }
        let mut cues = Vec::new();
        let mut at = 0u32;
        for _ in 0..r.var()? {
            at = at.checked_add(r.var()?)?;
            if at as usize >= n {
                return None;
            }
            let turn = *Turn::ALL.get(r.u8()? as usize)?;
            cues.push(Cue { point: at, turn, exit: r.u8()?, road: String::from(r.string()?) });
        }
        let settled = r.u8() == Some(SETTLED);
        let mut r = Route { name, pts, ele, cues, settled, ..Route::default() };
        exactly(&mut r.dist, n).ok()?;
        r.measure();
        Some(r)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    /// Whatever the names of the roads are like, room is made for them a quarter at a time: doubling what is there would ask
    /// for more in one piece than the unit may have.
    #[test]
    fn long_road_names_ask_for_no_large_piece() {
        let pts: Vec<Pt> = (0..3000).map(|i| Pt::from_lat_lon(45.0 + i as f64 * 1e-3, 6.0)).collect();
        for letters in [0, 3, 9, 14, 30, 47, 80, 200] {
            let cues = (0..2900).map(|i| Cue { point: i, turn: Turn::Right, exit: 0, road: "é".repeat(letters) }).collect();
            let r = Route::new("n".repeat(100), pts.clone(), vec![], cues);
            let d = r.try_encode().unwrap();
            assert!(d.capacity() - d.len() <= (32 << 10).max(d.len() / 4), "{letters}: {} for {}", d.capacity(), d.len());
            assert_eq!(Route::decode(&d).unwrap().cues.len(), 2900);
        }
    }
    #[test]
    fn round_trip_and_truncation() {
        let pts = vec![Pt::from_lat_lon(45.0, 6.0), Pt::from_lat_lon(45.01, 6.0), Pt::from_lat_lon(45.01, 6.02)];
        let cues = vec![
            Cue { point: 1, turn: Turn::Right, exit: 0, road: "Route du Col".into() },
            Cue { point: 2, turn: Turn::Arrive, exit: 0, road: "".into() },
        ];
        let a = Route::new("Test".into(), pts, vec![2000, 2100, 1900], cues);
        assert!((a.length() - 2685.0).abs() < 15.0, "{}", a.length());
        let b = a.encode();
        let c = Route::decode(&b).unwrap();
        assert_eq!((&a.pts, &a.ele, &a.cues, &a.name), (&c.pts, &c.ele, &c.cues, &c.name));
        for n in 0..b.len() {
            assert!(Route::decode(&b[..n]).is_none(), "cut at {n}");
        }
    }

    #[test]
    fn the_other_way_round() {
        let pts = vec![Pt::from_lat_lon(45.0, 6.0), Pt::from_lat_lon(45.01, 6.0), Pt::from_lat_lon(45.01, 6.02), Pt::from_lat_lon(45.03, 6.02)];
        let cue = |point, turn, road: &str| Cue { point, turn, exit: 0, road: road.into() };
        let a = Route::new("T".into(), pts, vec![1000, 2000, 1500, 1500], vec![cue(1, Turn::Right, "B"), cue(2, Turn::Left, "C"), cue(3, Turn::Arrive, "")]);
        let b = a.clone().reversed();
        assert_eq!(b.cues, [cue(1, Turn::Right, "B"), cue(2, Turn::Left, ""), cue(3, Turn::Arrive, "")]);
        assert_eq!((a.climbing(), b.climbing(), b.ele[0]), (100.0, 50.0, 1500));
        assert!((a.length() - b.length()).abs() < 5.0);
        assert_eq!(b.clone().reversed().pts, a.pts);
    }

    #[test]
    fn turns_from_angles() {
        assert_eq!(Turn::from_angle(5.0), Turn::Straight);
        assert_eq!(Turn::from_angle(-90.0), Turn::Left);
        assert_eq!(Turn::from_angle(90.0), Turn::Right);
        assert_eq!(Turn::from_angle(-140.0), Turn::SharpLeft);
        assert_eq!(Turn::from_angle(179.0), Turn::UTurn);
    }
}
