//! Draws the icons of `velo-core/icons` at the sizes the unit uses, once, on the PC. They end up in the format of the
//! fonts, one file per size.
use std::path::Path;
use crate::font::pack;
use velo_core::font::Inked;
use velo_core::icons::{code, Icon, Size};

type Ring = Vec<(f32, f32)>;

/// Steps of a curve, and lines per pixel when it is filled.
const STEPS: usize = 12;
const LINES: usize = 16;

/// The filled outlines of an SVG file, in pixels.
fn outlines(svg: &str, size: f32) -> Result<Vec<Ring>, String> {
    let doc = roxmltree::Document::parse(svg).map_err(|e| e.to_string())?;
    let view: Vec<f32> = doc.root_element().attribute("viewBox").unwrap_or("").split_whitespace().filter_map(|v| v.parse().ok()).collect();
    let &[x0, y0, w, h] = view.as_slice() else { return Err("no viewBox".into()) };
    if w != h || w <= 0.0 {
        return Err("the viewBox is not a square".into());
    }
    let mut out = Vec::new();
    for n in doc.descendants().filter(|n| n.is_element()) {
        match n.tag_name().name() {
            "svg" | "title" | "g" if n.attribute("transform").is_none() => {}
            "path" if n.attribute("transform").is_none() => out.extend(path(n.attribute("d").unwrap_or(""))?),
            t => return Err(format!("<{t}> is not known here: only plain filled paths are")),
        }
    }
    let k = size / w;
    out.iter_mut().flatten().for_each(|p| *p = ((p.0 - x0) * k, (p.1 - y0) * k));
    Ok(out)
}

/// The numbers of path data are written without gaps where they can be: `1.5-2` and `.5.5` are two each. The two flags of
/// an arc are one digit each, and the next number may follow at once.
fn numbers(s: &str, arc: bool) -> Result<Vec<f32>, String> {
    let mut out = Vec::new();
    let mut rest = s;
    loop {
        rest = rest.trim_start_matches([' ', ',', '\n']);
        if rest.is_empty() {
            return Ok(out);
        }
        let mut dot = false;
        let part = |(i, c): &(usize, char)| c.is_ascii_digit() || (*c == '-' && *i == 0) || (*c == '.' && !std::mem::replace(&mut dot, true));
        let n = if arc && matches!(out.len() % 7, 3 | 4) { 1 } else { rest.char_indices().take_while(part).count() };
        let v = rest.get(..n.max(1)).and_then(|t| t.parse::<f32>().ok()).ok_or_else(|| format!("no number at {rest:?}"))?;
        out.push(v);
        rest = &rest[n.max(1)..];
    }
}

/// An arc of an ellipse from `a` to `b`, as the numbers after an A describe it: half its width and height, how far it is
/// turned, whether to go the long way round, and in which direction. (Appendix B.2.4 of SVG 2.)
fn arc(a: (f32, f32), v: &[f32], b: (f32, f32)) -> Ring {
    let (mut rx, mut ry) = (v[0].abs(), v[1].abs());
    if rx == 0.0 || ry == 0.0 || a == b {
        return vec![b];
    }
    let (sin, cos) = v[2].to_radians().sin_cos();
    let (long, right) = (v[3] != 0.0, v[4] != 0.0);
    // In the axes of the ellipse, seen from the middle between both points.
    let (hx, hy) = ((a.0 - b.0) / 2.0, (a.1 - b.1) / 2.0);
    let (x, y) = (cos * hx + sin * hy, cos * hy - sin * hx);
    // One that is too small to reach grows until it does.
    let need = (x / rx).powi(2) + (y / ry).powi(2);
    if need > 1.0 {
        (rx, ry) = (rx * need.sqrt(), ry * need.sqrt());
    }
    let far = (1.0 / need.min(1.0) - 1.0).max(0.0).sqrt() * if long == right { -1.0 } else { 1.0 };
    let (cx, cy) = (far * rx * y / ry, -far * ry * x / rx);
    let from = ((y - cy) / ry).atan2((x - cx) / rx);
    let mut turn = ((-y - cy) / ry).atan2((-x - cx) / rx) - from;
    let full = std::f32::consts::TAU;
    if right && turn < 0.0 {
        turn += full;
    } else if !right && turn > 0.0 {
        turn -= full;
    }
    let steps = ((turn.abs() / full * 4.0 * STEPS as f32).ceil() as usize).max(1);
    let (mx, my) = ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0);
    let mut o: Ring = (1..steps).map(|i| {
        let (s, c) = (from + turn * i as f32 / steps as f32).sin_cos();
        let (px, py) = (cx + rx * c, cy + ry * s);
        (mx + cos * px - sin * py, my + sin * px + cos * py)
    }).collect();
    o.push(b);
    o
}

fn path(d: &str) -> Result<Vec<Ring>, String> {
    let mut rings: Vec<Ring> = Vec::new();
    // Where the pen is, and the last control point and its kind of curve, for those that go on smoothly.
    let (mut at, mut last) = ((0.0f32, 0.0f32), None::<(char, (f32, f32))>);
    let mut rest = d.trim();
    while let Some(cmd) = rest.chars().next() {
        let end = rest[1..].find(|c: char| c.is_ascii_alphabetic()).map_or(rest.len(), |i| i + 1);
        let what = cmd.to_ascii_uppercase();
        let n = numbers(&rest[1..end], what == 'A')?;
        rest = rest[end..].trim_start();
        let each = match what {
            'M' | 'L' | 'T' => 2,
            'H' | 'V' => 1,
            'Q' | 'S' => 4,
            'C' => 6,
            'A' => 7,
            'Z' if n.is_empty() => {
                // The pen returns to the start of the ring.
                at = rings.last().and_then(|r| r.first()).copied().unwrap_or(at);
                last = None;
                continue;
            }
            _ => return Err(format!("the path command {cmd} is not known here")),
        };
        if n.is_empty() || n.len() % each != 0 {
            return Err(format!("{} numbers after {cmd}", n.len()));
        }
        for (i, v) in n.chunks(each).enumerate() {
            let from = if cmd.is_ascii_lowercase() { at } else { (0.0, 0.0) };
            let p = |i: usize| (from.0 + v[i], from.1 + v[i + 1]);
            let start = at;
            let mut ctrl = None;
            let curve = |c: &[(f32, f32)], to: (f32, f32)| -> Ring {
                (1..=STEPS).map(|i| {
                    let t = i as f32 / STEPS as f32;
                    // De Casteljau: works for any number of control points.
                    let mut p: Ring = [&[start], c, &[to]].concat();
                    while p.len() > 1 {
                        p = p.windows(2).map(|w| (w[0].0 + (w[1].0 - w[0].0) * t, w[0].1 + (w[1].1 - w[0].1) * t)).collect();
                    }
                    p[0]
                }).collect()
            };
            let smooth = |kind| last.filter(|l| l.0 == kind).map_or(at, |(_, l)| (2.0 * at.0 - l.0, 2.0 * at.1 - l.1));
            let line = match what {
                'M' if i == 0 => {
                    at = p(0);
                    rings.push(vec![at]);
                    last = None;
                    continue;
                }
                'H' => vec![(from.0 + v[0], at.1)],
                'V' => vec![(at.0, from.1 + v[0])],
                'Q' => {
                    ctrl = Some(('Q', p(0)));
                    curve(&[p(0)], p(2))
                }
                'T' => {
                    let c = smooth('Q');
                    ctrl = Some(('Q', c));
                    curve(&[c], p(0))
                }
                'C' => {
                    ctrl = Some(('C', p(2)));
                    curve(&[p(0), p(2)], p(4))
                }
                'S' => {
                    ctrl = Some(('C', p(0)));
                    curve(&[smooth('C'), p(0)], p(2))
                }
                'A' => arc(at, v, p(5)),
                _ => vec![p(0)],
            };
            // After a Z the pen may go on from the start without an M.
            let ring = match rings.last_mut() {
                Some(r) => r,
                None => return Err("the path does not begin with M".into()),
            };
            at = line.last().copied().unwrap_or(at);
            ring.extend(line);
            last = ctrl;
        }
    }
    Ok(rings)
}

/// How much of each pixel lies inside, by the non-zero rule: 0 to 255.
fn cover(rings: &[Ring], size: usize) -> Vec<u8> {
    let mut sum = vec![0.0f32; size * size];
    for line in 0..size * LINES {
        let y = (line as f32 + 0.5) / LINES as f32;
        let mut hits: Vec<(f32, i32)> = Vec::new();
        for r in rings {
            for (i, a) in r.iter().enumerate() {
                let b = r[(i + 1) % r.len()];
                if (a.1 <= y) != (b.1 <= y) {
                    hits.push((a.0 + (b.0 - a.0) * (y - a.1) / (b.1 - a.1), if a.1 < b.1 { 1 } else { -1 }));
                }
            }
        }
        hits.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut inside = 0;
        for (i, (x, way)) in hits.iter().enumerate() {
            inside += way;
            let Some((to, _)) = hits.get(i + 1).filter(|_| inside != 0) else { continue };
            let (x, to) = (x.max(0.0), to.min(size as f32));
            for px in x as usize..(to.ceil() as usize).min(size) {
                sum[line / LINES * size + px] += (to.min(px as f32 + 1.0) - x.max(px as f32)).max(0.0);
            }
        }
    }
    sum.iter().map(|s| (s / LINES as f32 * 255.0).round().min(255.0) as u8).collect()
}

/// One icon without the empty space around it.
fn glyph(icon: Icon, svg: &str, size: usize) -> Result<Inked, String> {
    let all = cover(&outlines(svg, size as f32)?, size);
    // Fainter than one step of sixteen is nothing.
    let full = |x: usize, y: usize| all[y * size + x] > 8;
    let cols: Vec<usize> = (0..size).filter(|&x| (0..size).any(|y| full(x, y))).collect();
    let rows: Vec<usize> = (0..size).filter(|&y| (0..size).any(|x| full(x, y))).collect();
    let (Some(&l), Some(&r), Some(&t), Some(&b)) = (cols.first(), cols.last(), rows.first(), rows.last()) else {
        return Err("nothing is drawn".into());
    };
    let cover = (t..=b).flat_map(|y| all[y * size + l..=y * size + r].to_vec()).collect();
    Ok(Inked { code: code(icon), w: r + 1 - l, h: b + 1 - t, left: l as i32, top: t as i32, advance: size as f32, cover })
}

/// The file with all icons that are drawn in this size.
pub fn build(dir: &Path, size: Size) -> Result<Vec<u8>, String> {
    let px = size as usize;
    let dir = dir.join(px.to_string());
    let mut all = Vec::new();
    for f in std::fs::read_dir(&dir).map_err(|e| format!("{}: {e}", dir.display()))?.flatten() {
        let path = f.path();
        let wrong = |e: String| format!("{}: {e}", path.display());
        let name = path.file_stem().and_then(|s| s.to_str()).unwrap_or("");
        let icon = Icon::ALL.iter().find(|i| i.file() == name).ok_or_else(|| wrong("no icon has this name".into()))?;
        let svg = std::fs::read_to_string(&path).map_err(|e| wrong(e.to_string()))?;
        all.push(glyph(*icon, &svg, px).map_err(wrong)?);
    }
    all.sort_by_key(|g| g.code);
    Ok(pack(px as u8, 0, &all))
}

pub fn run(dir: &Path, out: &Path) -> Result<(), String> {
    for size in Size::ALL {
        let f = build(dir, size)?;
        println!("{} pixels: {} bytes", size as u8, f.len());
        std::fs::write(out.join(format!("icons{}.vfnt", size as u8)), f).map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Whoever changes a drawing, or the order of the icons, has to run `mapc icons` again.
    #[test]
    fn the_packed_icons_are_the_drawn_ones() {
        let core = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../velo-core"));
        for size in Size::ALL {
            let new = build(&core.join("icons"), size).unwrap();
            let old = std::fs::read(core.join(format!("fonts/icons{}.vfnt", size as u8))).unwrap();
            assert!(new == old, "{size:?}: run `mapc icons crates/velo-core/icons crates/velo-core/fonts`");
        }
    }

    #[test]
    fn path_data_is_read() {
        assert_eq!(numbers("1.5-2.5.5,3", false).unwrap(), [1.5, -2.5, 0.5, 3.0]);
        assert_eq!(numbers("2 2 0 012.5-1 3 3 0 1 0 1 1", true).unwrap(), [2.0, 2.0, 0.0, 0.0, 1.0, 2.5, -1.0, 3.0, 3.0, 0.0, 1.0, 0.0, 1.0, 1.0]);
        assert!(numbers("1e3", false).is_err() && numbers("1 - 2", false).is_err() && numbers("é", false).is_err() && numbers("1 1 0 é", true).is_err());
        assert_eq!(path("M1 1h2v2H1Zm4 0h1v1Z").unwrap(), [vec![(1.0, 1.0), (3.0, 1.0), (3.0, 3.0), (1.0, 3.0)], vec![(5.0, 1.0), (6.0, 1.0), (6.0, 2.0)]]);
        // A curve ends where it says, and T goes on in the same direction.
        let r = &path("M0 0Q1 0 1 1T2 2").unwrap()[0];
        assert_eq!((r[STEPS], r[2 * STEPS]), ((1.0, 1.0), (2.0, 2.0)));
        assert!(r[STEPS + 1].0 - 1.0 < 0.05, "{:?}", r[STEPS + 1]);
        // The same for S, but only after a curve of its own kind.
        let r = &path("M0 0C0 1 1 1 1 0S2-1 2 0").unwrap()[0];
        assert!(r[STEPS + 1].0 - 1.0 < 0.05 && r[STEPS + 1].1 < 0.0 && r[2 * STEPS] == (2.0, 0.0), "{:?}", r[STEPS + 1]);
        assert_eq!(path("M0 0Q0 1 1 1S2 1 2 1").unwrap(), path("M0 0Q0 1 1 1C1 1 2 1 2 1").unwrap());
        assert!(path("M0 0A1 1 0 0 0 1").is_err() && path("L1 1").is_err() && path("M0 0L1").is_err());
    }

    #[test]
    fn arcs_are_round() {
        // Two halves of a circle, one with small letters and one with large ones, and the flags without a gap.
        for d in ["M1 3a2 2 0 014 0A2 2 0 0 1 1 3Z", "M1 3A2 2 0 1 1 5 3a2 2 0 11-4 0Z"] {
            let r = &path(d).unwrap()[0];
            assert!(r.iter().all(|p| ((p.0 - 3.0).hypot(p.1 - 3.0) - 2.0).abs() < 1e-4), "{d}: {r:?}");
            assert!(r.iter().any(|p| p.1 < 1.01) && r.iter().any(|p| p.1 > 4.99), "{d}");
        }
        // Which of the four ways it goes: the long one or the short one, to the right or to the left.
        let far = |f: &str| {
            let r = path(&format!("M0 0A5 5 0 {f} 5 5")).unwrap().remove(0);
            r.iter().fold((0.0f32, 0.0f32), |m, p| (m.0.max(p.0), m.1.max(p.1)))
        };
        let near = |a: (f32, f32), b: (f32, f32)| (a.0 - b.0).abs() < 0.05 && (a.1 - b.1).abs() < 0.05;
        assert!(near(far("0 0"), (5.0, 5.0)) && near(far("0 1"), (5.0, 5.0)));
        assert!(near(far("1 1"), (10.0, 5.0)) && near(far("1 0"), (5.0, 10.0)), "{:?} {:?}", far("1 1"), far("1 0"));
        // Too small to reach, it grows; without any size it is a line. A turned ellipse still ends where it says.
        let r = &path("M0 0A1 1 0 0 1 4 0").unwrap()[0];
        assert!(near(r[STEPS], (2.0, -2.0)), "{r:?}");
        assert_eq!(path("M0 0A0 1 0 0 1 4 0").unwrap(), [vec![(0.0, 0.0), (4.0, 0.0)]]);
        let r = &path("M0 0A4 2 30 0 1 3 3").unwrap()[0];
        assert!(r.last() == Some(&(3.0, 3.0)) && r.windows(2).all(|w| (w[0].0 - w[1].0).hypot(w[0].1 - w[1].1) < 0.8), "{r:?}");
    }

    #[test]
    fn whole_pixels_are_covered_wholly_and_holes_stay_open() {
        let c = cover(&path("M1 1H5V5H1ZM2 2V4H4V2Z").unwrap(), 6);
        assert_eq!(c.iter().filter(|v| **v == 255).count(), 12);
        assert_eq!(c.iter().filter(|v| **v == 0).count(), 24);
        // Where two shapes of the same direction overlap, there is no hole.
        assert!(cover(&path("M0 0H3V3H0ZM1 1H3V3H1Z").unwrap(), 3).iter().all(|v| *v == 255));
        assert_eq!(cover(&path("M0 0H0.5V1H0Z").unwrap(), 1), [128]);
    }
}
