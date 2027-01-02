//! Reads an OpenStreetMap extract (.osm.pbf) and keeps what a cyclist's map needs.
use osmpbf::{BlobDecode, BlobReader, Element, PrimitiveBlock, RelMemberType};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::{atomic::{AtomicI64, Ordering}, mpsc, Mutex};
use velo_core::geo::{Pt, Rect};
use velo_core::map::{flag, Class};

#[derive(Clone, Debug, Default)]
pub struct Way {
    pub class: Option<Class>,
    pub flags: u8,
    pub name: String,
    pub reference: String,
    pub nodes: Vec<i64>,
    pub roundabout: bool,
    pub oneway: bool,
}
pub struct Area {
    pub class: Class,
    pub rings: Vec<Vec<Pt>>,
}
#[derive(Clone, Debug)]
pub struct Place {
    pub class: Class,
    pub name: String,
    pub extra: String,
    pub at: Pt,
    pub weight: u32,
}
#[derive(Default)]
pub struct Osm {
    pub nodes: HashMap<i64, Pt>,
    pub ways: Vec<Way>,
    pub areas: Vec<Area>,
    pub places: Vec<Place>,
    pub date: u32,
}

type Tags<'a> = HashMap<&'a str, &'a str>;

fn road(t: &Tags) -> Option<Class> {
    let h = *t.get("highway")?;
    if t.get("area") == Some(&"yes") {
        return None;
    }
    let base = h.strip_suffix("_link").unwrap_or(h);
    Some(match base {
        "motorway" => Class::Motorway,
        "trunk" => Class::Trunk,
        "primary" => Class::Primary,
        "secondary" => Class::Secondary,
        "tertiary" => Class::Tertiary,
        "unclassified" | "residential" | "living_street" | "road" => Class::Minor,
        "cycleway" => Class::Cycleway,
        "path" | "footway" if t.get("bicycle") == Some(&"designated") => Class::Cycleway,
        "service" if matches!(t.get("service"), Some(&"parking_aisle" | &"driveway" | &"drive-through")) => return None,
        "service" | "pedestrian" => Class::Service,
        "track" => Class::Track,
        "footway" if matches!(t.get("footway"), Some(&"sidewalk" | &"crossing" | &"traffic_island")) => return None,
        "path" | "footway" | "bridleway" | "steps" => Class::Path,
        _ => return None,
    })
}

fn line(t: &Tags) -> Option<Class> {
    if let Some(c) = road(t) {
        return Some(c);
    }
    match (t.get("waterway"), t.get("railway")) {
        (Some(&"river" | &"canal"), _) => Some(Class::River),
        (Some(&"stream"), _) if t.get("intermittent") != Some(&"yes") => Some(Class::Stream),
        (_, Some(&"rail" | &"light_rail" | &"narrow_gauge" | &"funicular")) if !t.contains_key("service") => Some(Class::Rail),
        _ => None,
    }
}

fn area(t: &Tags) -> Option<Class> {
    match t.get("natural").copied() {
        Some("water") => return Some(Class::Water),
        Some("wood") => return Some(Class::Forest),
        Some("scrub" | "heath" | "grassland" | "fell") => return Some(Class::Grass),
        Some("bare_rock" | "scree" | "shingle") => return Some(Class::Rock),
        Some("glacier") => return Some(Class::Glacier),
        _ => {}
    }
    if t.get("waterway") == Some(&"riverbank") {
        return Some(Class::Water);
    }
    match t.get("landuse").copied() {
        Some("forest") => Some(Class::Forest),
        Some("meadow" | "orchard" | "vineyard" | "village_green" | "recreation_ground") => Some(Class::Grass),
        Some("residential" | "industrial" | "commercial" | "retail") => Some(Class::Urban),
        Some("reservoir" | "basin") => Some(Class::Water),
        _ => matches!(t.get("leisure"), Some(&"park" | &"golf_course")).then_some(Class::Grass),
    }
}

fn place(t: &Tags, at: Pt) -> Option<Place> {
    let name = t.get("name").copied().unwrap_or("");
    let number = |k| t.get(k).and_then(|v: &&str| v.trim_end_matches(" m").parse::<f32>().ok());
    let height = || number("ele").map_or(String::new(), |e| format!("{e:.0} m"));
    let mk = |class, name: &str, extra: String, weight| Some(Place { class, name: name.into(), extra, at, weight });
    let kind = ["amenity", "shop", "railway"].into_iter().find_map(|k| velo_core::mvt::stop(k, t.get(k)?));
    if let Some(c) = kind {
        return mk(c, if matches!(c, Class::WaterPoint | Class::Toilets) { "" } else { name }, String::new(), 0);
    }
    if name.is_empty() {
        return None;
    }
    if t.get("mountain_pass") == Some(&"yes") || t.get("natural") == Some(&"saddle") {
        // A pass a road goes over matters more than a saddle on a ridge.
        let on_road = t.get("mountain_pass") == Some(&"yes");
        return mk(Class::Pass, name, height(), number("ele").unwrap_or(0.0) as u32 + if on_road { 10_000 } else { 0 });
    }
    if t.get("natural") == Some(&"peak") {
        return mk(Class::Peak, name, height(), number("ele").unwrap_or(0.0) as u32);
    }
    let people = number("population").unwrap_or(0.0) as u32;
    let c = match *t.get("place")? {
        "city" => Class::City,
        "town" => Class::Town,
        "village" | "suburb" => Class::Village,
        "hamlet" | "neighbourhood" | "quarter" => Class::Hamlet,
        _ => return None,
    };
    mk(c, name, String::new(), people)
}

fn way(t: &Tags, class: Option<Class>, mut nodes: Vec<i64>) -> Way {
    let yes = |k: &str| t.get(k).is_some_and(|v| *v != "no");
    let mut flags = 0;
    if yes("bridge") {
        flags |= flag::BRIDGE;
    }
    if yes("tunnel") {
        flags |= flag::TUNNEL;
    }
    if matches!(t.get("surface"), Some(&"unpaved" | &"gravel" | &"fine_gravel" | &"dirt" | &"ground" | &"earth" | &"grass" | &"pebblestone" | &"compacted" | &"sand")) {
        flags |= flag::UNPAVED;
    }
    let roundabout = matches!(t.get("junction"), Some(&"roundabout" | &"circular"));
    let bikes = t.get("bicycle").copied();
    // A direction explicitly given for bicycles takes precedence over general traffic.
    let opposite = ["cycleway", "cycleway:left", "cycleway:right", "cycleway:both"].iter().any(|k| t.get(k).is_some_and(|v| v.starts_with("opposite")));
    let direction = match t.get("oneway:bicycle").copied() {
        Some("no" | "0" | "false") => 0,
        Some("-1") => -1,
        Some("yes" | "1" | "true") => 1,
        _ if opposite => 0,
        _ => match t.get("oneway").copied() {
            Some("-1") => -1,
            Some("yes" | "1" | "true") => 1,
            None if t.get("junction") == Some(&"roundabout") => 1,
            _ => 0,
        },
    };
    let oneway = direction != 0;
    if class.is_some_and(|c| c.is_road()) {
        if oneway {
            flags |= flag::ONEWAY;
            if direction < 0 {
                nodes.reverse();
            }
        }
        let closed = matches!(bikes, Some("no" | "use_sidepath")) || bikes.is_none() && matches!(t.get("access"), Some(&"no" | &"private")) || t.get("motorroad") == Some(&"yes");
        if closed {
            flags |= flag::NO_BIKES;
        }
    }
    Way {
        class,
        flags,
        name: t.get("name").copied().unwrap_or("").into(),
        // "D 512;D 512B" and "D 512" both become "D512".
        reference: t.get("ref").map_or(String::new(), |r| r.split(';').next().unwrap_or("").replace(' ', "")),
        nodes,
        roundabout,
        oneway,
    }
}

/// Runs `f` over every block of the file on all cores and collects the results, in the order of the file: which core is
/// done first is chance, and the same data has to make the same map.
fn blocks<T: Send>(path: &Path, f: impl Fn(&PrimitiveBlock) -> T + Sync) -> Result<Vec<T>, String> {
    let n = std::thread::available_parallelism().map_or(4, |n| n.get());
    let (tx, rx) = mpsc::sync_channel(n * 2);
    let rx = Mutex::new(rx);
    let reader = BlobReader::from_path(path).map_err(|e| format!("{}: {e}", path.display()))?;
    std::thread::scope(|s| {
        let workers: Vec<_> = (0..n)
            .map(|_| {
                s.spawn(|| -> Result<Vec<(usize, T)>, String> {
                    let mut out = Vec::new();
                    loop {
                        let (i, blob): (usize, osmpbf::Blob) = match rx.lock().unwrap().recv() {
                            Ok(b) => b,
                            Err(_) => return Ok(out),
                        };
                        if let BlobDecode::OsmData(b) = blob.decode().map_err(|e| e.to_string())? {
                            out.push((i, f(&b)));
                        }
                    }
                })
            })
            .collect();
        let mut failed = None;
        for (i, blob) in reader.enumerate() {
            match blob {
                Ok(b) => {
                    if tx.send((i, b)).is_err() {
                        break;
                    }
                }
                Err(e) => {
                    failed = Some(e.to_string());
                    break;
                }
            }
        }
        drop(tx);
        let mut all = Vec::new();
        for w in workers {
            all.extend(w.join().map_err(|_| "a reader thread failed")??);
        }
        all.sort_unstable_by_key(|x| x.0);
        failed.map_or(Ok(all.into_iter().map(|x| x.1).collect()), Err)
    })
}

/// Only the roads, from an answer of the Overpass service (`out body` in JSON): enough for turn cues.
pub fn read_roads(json: &str) -> Result<Osm, String> {
    let j: serde_json::Value = serde_json::from_str(json).map_err(|e| format!("not Overpass JSON: {e}"))?;
    let mut osm = Osm::default();
    for e in j["elements"].as_array().ok_or("not Overpass JSON")? {
        match e["type"].as_str() {
            Some("node") => {
                if let (Some(id), Some(lat), Some(lon)) = (e["id"].as_i64(), e["lat"].as_f64(), e["lon"].as_f64()) {
                    osm.nodes.insert(id, Pt::from_lat_lon(lat, lon));
                }
            }
            Some("way") => {
                let t: Tags = e["tags"].as_object().into_iter().flatten().filter_map(|(k, v)| Some((k.as_str(), v.as_str()?))).collect();
                if let Some(c) = road(&t) {
                    osm.ways.push(way(&t, Some(c), e["nodes"].as_array().into_iter().flatten().filter_map(|n| n.as_i64()).collect()));
                }
            }
            _ => {}
        }
    }
    if osm.ways.is_empty() { Err("there are no roads in it".into()) } else { Ok(osm) }
}

struct Relation {
    class: Class,
    members: Vec<i64>,
}
#[derive(Default)]
struct Part {
    nodes: Vec<(i64, Pt)>,
    lines: Vec<Way>,
    rings: Vec<(Class, Vec<i64>)>,
    relations: Vec<Relation>,
    places: Vec<Place>,
}

pub fn read(path: &Path, bounds: Rect) -> Result<Osm, String> {
    let newest = AtomicI64::new(0);
    let first = blocks(path, |b| {
        let mut p = Part::default();
        b.for_each_element(|e| match e {
            Element::DenseNode(n) => {
                let at = Pt::from_lat_lon(n.lat(), n.lon());
                if bounds.contains(at) {
                    p.nodes.push((n.id(), at));
                    if let Some(i) = n.info() {
                        newest.fetch_max(i.milli_timestamp() / 1000, Ordering::Relaxed);
                    }
                    let t: Tags = n.tags().collect();
                    if !t.is_empty() {
                        p.places.extend(place(&t, at));
                    }
                }
            }
            Element::Node(n) => {
                let at = Pt::from_lat_lon(n.lat(), n.lon());
                if bounds.contains(at) {
                    p.nodes.push((n.id(), at));
                    p.places.extend(place(&n.tags().collect(), at));
                }
            }
            Element::Way(w) => {
                let t: Tags = w.tags().collect();
                if let Some(c) = line(&t) {
                    p.lines.push(way(&t, Some(c), w.refs().collect()));
                } else if let Some(c) = area(&t) {
                    let r: Vec<i64> = w.refs().collect();
                    if r.len() > 3 && r.first() == r.last() {
                        p.rings.push((c, r));
                    }
                }
            }
            Element::Relation(r) => {
                let t: Tags = r.tags().collect();
                if t.get("type") == Some(&"multipolygon") {
                    if let Some(class) = area(&t) {
                        let members = r.members().filter(|m| m.member_type == RelMemberType::Way).map(|m| m.member_id).collect();
                        p.relations.push(Relation { class, members });
                    }
                }
            }
        });
        p
    })?;

    let mut osm = Osm { date: newest.into_inner() as u32, ..Osm::default() };
    let (mut rings, mut relations) = (Vec::new(), Vec::new());
    let mut lines = Vec::new();
    for p in first {
        osm.nodes.extend(p.nodes);
        osm.places.extend(p.places);
        lines.extend(p.lines);
        rings.extend(p.rings);
        relations.extend(p.relations);
    }
    let touches = |n: &HashMap<i64, Pt>, r: &[i64]| r.iter().any(|i| n.contains_key(i));
    osm.ways = lines.into_iter().filter(|w| touches(&osm.nodes, &w.nodes)).collect();
    rings.retain(|(_, r)| touches(&osm.nodes, r));

    // The ways that make up multipolygons, then the nodes of any area that reaches outside the box, so
    // that a forest crossing the edge keeps its true shape.
    let wanted: HashSet<i64> = relations.iter().flat_map(|r| r.members.iter().copied()).collect();
    let member: HashMap<i64, Vec<i64>> = blocks(path, |b| {
        let mut out = Vec::new();
        b.for_each_element(|e| {
            if let Element::Way(w) = e {
                if wanted.contains(&w.id()) {
                    out.push((w.id(), w.refs().collect::<Vec<i64>>()));
                }
            }
        });
        out
    })?
    .into_iter()
    .flatten()
    .collect();
    relations.retain(|r| r.members.iter().any(|m| member.get(m).is_some_and(|w| touches(&osm.nodes, w))));
    let mut missing: HashSet<i64> = HashSet::new();
    let area_nodes = rings.iter().map(|r| &r.1).chain(relations.iter().flat_map(|r| r.members.iter().filter_map(|m| member.get(m))));
    for r in area_nodes {
        missing.extend(r.iter().filter(|i| !osm.nodes.contains_key(i)));
    }
    let outside: HashMap<i64, Pt> = if missing.is_empty() {
        HashMap::new()
    } else {
        blocks(path, |b| {
            let mut out = Vec::new();
            b.for_each_element(|e| {
                let (id, lat, lon) = match e {
                    Element::DenseNode(n) => (n.id(), n.lat(), n.lon()),
                    Element::Node(n) => (n.id(), n.lat(), n.lon()),
                    _ => return,
                };
                if missing.contains(&id) {
                    out.push((id, Pt::from_lat_lon(lat, lon)));
                }
            });
            out
        })?
        .into_iter()
        .flatten()
        .collect()
    };
    let points = |r: &[i64]| -> Vec<Pt> { r.iter().filter_map(|i| osm.nodes.get(i).or_else(|| outside.get(i)).copied()).collect() };
    osm.areas = rings.iter().map(|(class, r)| Area { class: *class, rings: vec![points(r)] }).collect();
    for r in &relations {
        let parts: Vec<&[i64]> = r.members.iter().filter_map(|m| member.get(m).map(|v| v.as_slice())).collect();
        let rings: Vec<Vec<Pt>> = join(&parts).iter().map(|r| points(r)).filter(|r| r.len() > 3).collect();
        if !rings.is_empty() {
            osm.areas.push(Area { class: r.class, rings });
        }
    }
    dedupe_passes(&mut osm.places);
    Ok(osm)
}

/// Joins the pieces of a multipolygon end to end into closed rings. Pieces that never close are dropped.
fn join(parts: &[&[i64]]) -> Vec<Vec<i64>> {
    let mut ends: HashMap<i64, Vec<usize>> = HashMap::new();
    let mut used = vec![false; parts.len()];
    let mut out = Vec::new();
    for (i, p) in parts.iter().enumerate() {
        if p.len() < 2 {
            used[i] = true;
        } else if p.first() == p.last() {
            used[i] = true;
            out.push(p.to_vec());
        } else {
            ends.entry(p[0]).or_default().push(i);
            ends.entry(p[p.len() - 1]).or_default().push(i);
        }
    }
    for i in 0..parts.len() {
        if used[i] {
            continue;
        }
        used[i] = true;
        let mut ring = parts[i].to_vec();
        while ring.first() != ring.last() {
            let end = ring[ring.len() - 1];
            let Some(&j) = ends[&end].iter().find(|&&j| !used[j]) else { break };
            used[j] = true;
            if parts[j][0] == end {
                ring.extend(&parts[j][1..]);
            } else {
                ring.extend(parts[j].iter().rev().skip(1));
            }
        }
        if ring.first() == ring.last() {
            out.push(ring);
        }
    }
    out
}

/// The same col is often mapped twice, as a saddle and as a point on the road.
fn dedupe_passes(places: &mut Vec<Place>) {
    places.sort_by(|a, b| b.weight.cmp(&a.weight).then_with(|| (a.at.x, a.at.y).cmp(&(b.at.x, b.at.y))));
    let mut seen: HashMap<String, Vec<Pt>> = HashMap::new();
    places.retain(|p| {
        if p.class != Class::Pass {
            return true;
        }
        let v = seen.entry(p.name.to_lowercase()).or_default();
        let new = v.iter().all(|q| q.units_to(p.at) * p.at.metres_per_unit() > 800.0);
        v.push(p.at);
        new
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bicycle_directions_are_kept_in_the_map() {
        let road = |tags: &[(&str, &str)]| way(&tags.iter().copied().collect(), Some(Class::Minor), vec![1, 2]);
        for tags in [
            [("oneway", "yes"), ("oneway:bicycle", "no")],
            [("oneway", "-1"), ("cycleway:right", "opposite_lane")],
            [("junction", "roundabout"), ("oneway:bicycle", "no")],
            [("junction", "roundabout"), ("oneway", "no")],
        ] {
            let w = road(&tags);
            assert_eq!(w.flags & flag::ONEWAY, 0);
            assert_eq!(w.nodes, [1, 2]);
        }
        let w = road(&[("oneway", "yes"), ("oneway:bicycle", "-1")]);
        assert_ne!(w.flags & flag::ONEWAY, 0);
        assert_eq!(w.nodes, [2, 1]);
        assert!(road(&[("junction", "roundabout")]).oneway);
        assert_eq!(road(&[("oneway", "-1")]).nodes, [2, 1]);
    }

    #[test]
    fn the_blocks_stay_in_the_order_of_the_file() {
        let path = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../../tools/fixtures/liechtenstein-260101.osm.pbf"));
        let first = |b: &PrimitiveBlock| {
            let mut first = None;
            b.for_each_element(|e| {
                first.get_or_insert(match e {
                    Element::Node(n) => (0, n.id()),
                    Element::DenseNode(n) => (0, n.id()),
                    Element::Way(w) => (1, w.id()),
                    Element::Relation(r) => (2, r.id()),
                });
            });
            first
        };
        for _ in 0..3 {
            let all = blocks(path, first).unwrap();
            assert!(all.len() > 20 && all.is_sorted(), "{all:?}");
        }
    }
    #[test]
    fn joins_pieces_in_any_order_and_direction() {
        let r = join(&[&[1, 2, 3], &[5, 4, 3], &[5, 6, 1], &[10, 11, 12, 10], &[20, 21]]);
        assert_eq!(r.len(), 2);
        assert_eq!(r[0], [10, 11, 12, 10]);
        assert_eq!(r[1], [1, 2, 3, 4, 5, 6, 1]);
    }

    #[test]
    fn what_a_cyclist_needs_is_kept() {
        let c = |t: &[(&'static str, &'static str)]| line(&t.iter().copied().collect());
        assert_eq!(c(&[("highway", "cycleway")]), Some(Class::Cycleway));
        assert_eq!(c(&[("highway", "path"), ("bicycle", "designated")]), Some(Class::Cycleway));
        assert_eq!(c(&[("highway", "primary_link")]), Some(Class::Primary));
        assert_eq!(c(&[("highway", "footway"), ("footway", "sidewalk")]), None);
        assert_eq!(c(&[("highway", "motorway")]), Some(Class::Motorway));
        assert_eq!(way(&[("ref", "D 512;D 1")].into_iter().collect(), None, vec![]).reference, "D512");
    }
}
