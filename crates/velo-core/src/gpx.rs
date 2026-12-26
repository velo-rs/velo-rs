//! Reads a GPX file on the unit: the points of its track (or route), their heights and its name. It looks only
//! for the few tags it needs, so any size of file works without building a tree of it.
use crate::geo::Pt;
use crate::memory::{push, room, NO_ROOM};
use alloc::{string::String, vec::Vec};

pub struct Track {
    pub name: String,
    pub pts: Vec<Pt>,
    /// Decimetres; empty unless every point has one.
    pub ele: Vec<i32>,
}

/// The most points a route may have here. What shows nothing goes first when there are more: two hundred kilometres with a
/// point every 10 m are not too many.
pub const MOST_POINTS: usize = 20_000;
/// Leaves out points that are hardly beside the line without them, but never two in a row, until a quarter is gone. The first
/// and the last one stay. `ele` has as many as `pts`, or none.
pub fn thin(pts: &mut Vec<Pt>, ele: &mut Vec<i32>) {
    let goal = pts.len() / 4 * 3;
    let mpu = pts.first().map_or(1.0, |p| p.metres_per_unit());
    let mut beside = 0.5;
    while pts.len() > goal.max(2) && beside < 1e6 {
        let (n, heights) = (pts.len(), ele.len() == pts.len());
        let (mut k, mut i) = (1, 1);
        while i < n {
            if i + 1 < n && off(pts[i], pts[k - 1], pts[i + 1]) * mpu < beside {
                i += 1;
            }
            pts[k] = pts[i];
            if heights {
                ele[k] = ele[i];
            }
            k += 1;
            i += 1;
        }
        pts.truncate(k);
        ele.truncate(k);
        beside *= 2.0;
    }
}
/// How far a point is from the line between two others.
fn off(p: Pt, a: Pt, b: Pt) -> f32 {
    let (x, y) = ((b.x - a.x) as f32, (b.y - a.y) as f32);
    let (u, v) = ((p.x - a.x) as f32, (p.y - a.y) as f32);
    let t = ((u * x + v * y) / (x * x + y * y).max(1.0)).clamp(0.0, 1.0);
    let (u, v) = (u - t * x, v - t * y);
    libm::sqrtf(u * u + v * v)
}

/// Points closer together than this add nothing.
const APART_M: f32 = 4.0;

pub fn read(t: &str) -> Result<Track, &'static str> {
    if !t.contains("<gpx") {
        return Err("this is not a GPX file");
    }
    let tag = if t.contains("<trkpt") { "<trkpt" } else { "<rtept" };
    let (mut pts, mut ele): (Vec<Pt>, Vec<i32>) = (Vec::new(), Vec::new());
    let (mut last_h, mut near) = (None, 0.0);
    for (i, p) in t.split(tag).enumerate().skip(1) {
        let head = p.split('>').next().unwrap_or("");
        let (Some(lat), Some(lon)) = (attr(head, "lat"), attr(head, "lon")) else { return Err("a point in it has no position") };
        if !(lat.abs() <= 85.0 && lon.abs() <= 180.0) {
            return Err("a point in it is not on the map");
        }
        let at = Pt::from_lat_lon(lat, lon.min(179.999));
        let h = inside(p, "ele").and_then(|e| e.trim().parse::<f32>().ok()).map(|e| (e * 10.0) as i32).or(last_h);
        last_h = h;
        if i % 64 == 1 || near == 0.0 {
            near = APART_M / at.metres_per_unit();
        }
        if pts.last().is_some_and(|l| l.units_to(at) < near) {
            continue;
        }
        // Heights that begin later: the first one holds for what came before.
        if let Some(h) = h {
            let all = pts.len() + 1;
            let more = all - ele.len();
            room(&mut ele, more).map_err(|_| NO_ROOM)?;
            ele.resize(all, h);
        }
        push(&mut pts, at).map_err(|_| NO_ROOM)?;
        if pts.len() > MOST_POINTS {
            thin(&mut pts, &mut ele);
        }
    }
    if pts.len() < 2 {
        return Err("there is no track in it");
    }
    // The name of the track, or of the whole file.
    let body = t.find("<trk>").or_else(|| t.find("<rte>")).map_or(t, |i| &t[i..]);
    let name = inside(&body[..body.find(tag).unwrap_or(body.len())], "name").or_else(|| inside(&t[..t.find(tag).unwrap_or(0)], "name"));
    Ok(Track { name: plain(name.unwrap_or("")), pts, ele })
}

fn attr(head: &str, k: &str) -> Option<f64> {
    let at = head.match_indices(k).find(|(i, _)| *i > 0 && head.as_bytes()[i - 1].is_ascii_whitespace())?.0;
    let v = head[at + k.len()..].trim_start().strip_prefix('=')?.trim_start();
    let q = v.chars().next().filter(|c| matches!(c, '"' | '\''))?;
    v[1..].split(q).next()?.trim().parse().ok()
}
fn inside<'a>(t: &'a str, tag: &str) -> Option<&'a str> {
    let at = t.match_indices(tag).find(|(i, _)| t[..*i].ends_with('<') && t[i + tag.len()..].starts_with('>'))?.0;
    t[at + tag.len() + 1..].split("</").next()
}
fn plain(t: &str) -> String {
    let t = t.trim().trim_start_matches("<![CDATA[").trim_end_matches("]]>");
    t.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'").replace("&amp;", "&")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_a_track() {
        let t = r#"<?xml version="1.0"?><gpx><metadata><name>File</name></metadata><trk><name>Tour &amp; Col</name><trkseg>
            <trkpt lat="46.5" lon="10.4"><time>x</time></trkpt>
            <trkpt lon='10.401' lat='46.501'><ele>1210.5</ele></trkpt>
            <trkpt lat="46.501" lon="10.40101"><ele>1210.6</ele></trkpt>
            <trkpt lat="46.502" lon="10.402"><ele>1220</ele></trkpt></trkseg></trk></gpx>"#;
        let r = read(t).unwrap();
        assert_eq!((r.name.as_str(), r.pts.len(), r.ele), ("Tour & Col", 3, alloc::vec![12105, 12105, 12200]));
        let (la, lo) = r.pts[1].to_lat_lon();
        assert!((la - 46.501).abs() < 1e-5 && (lo - 10.401).abs() < 1e-5);
    }

    #[test]
    fn a_long_track_keeps_its_shape() {
        // 400 km of bends with a hairpin now and then, a point every five metres.
        let mut t = String::from("<gpx><trk>");
        let line: Vec<(f64, f64)> = (0..80_000).map(|i| i as f64).map(|i| (44.0 + i * 4e-5, 6.0 + libm::sin(i / 60.0) * 2e-3 + libm::sin(i / 1000.0) * 2e-2)).collect();
        for (i, (la, lo)) in line.iter().enumerate() {
            t += &alloc::format!("<trkpt lat=\"{la:.6}\" lon=\"{lo:.6}\"><ele>{}</ele></trkpt>", 500 + (i / 40) % 900);
        }
        let r = read(&t).unwrap();
        assert!(r.pts.len() <= MOST_POINTS && r.pts.len() > MOST_POINTS / 3 && r.ele.len() == r.pts.len(), "{}", r.pts.len());
        let mut k = 1;
        let mut worst = 0.0f32;
        for (la, lo) in line {
            let p = Pt::from_lat_lon(la, lo);
            let near = |k: usize| off(p, r.pts[k - 1], r.pts[k]);
            while k + 1 < r.pts.len() && near(k + 1) <= near(k) {
                k += 1;
            }
            worst = worst.max(near(k) * p.metres_per_unit());
        }
        assert!(worst < 12.0, "{worst} m beside it");
        let end = Pt::from_lat_lon(44.0 + 79_999.0 * 4e-5, 6.0 + libm::sin(79_999.0 / 60.0) * 2e-3 + libm::sin(79.999) * 2e-2);
        assert!(r.pts[0] == Pt::from_lat_lon(44.0, 6.0) && r.pts.last().unwrap().units_to(end) < 20.0);
    }

    #[test]
    fn routes_and_nonsense() {
        let r = read(r#"<gpx><rte><name>R</name><rtept lat="1" lon="2"/><rtept lat="1.1" lon="2"/></rte></gpx>"#).unwrap();
        assert!(r.name == "R" && r.ele.is_empty() && r.pts.len() == 2);
        for bad in ["", "hello", "<gpx></gpx>", r#"<gpx><trkpt lat="1" lon="2"/></gpx>"#, r#"<gpx><trkpt lat="x" lon="2"/><trkpt/></gpx>"#, r#"<gpx><trkpt lat="99" lon="2"/><trkpt lat="1" lon="2"/></gpx>"#] {
            assert!(read(bad).is_err(), "{bad}");
        }
    }
}
