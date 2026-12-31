//! Files that come from a browser or go to one.
use velo_core::say;
use super::*;

/// The files on the storage chip: maps, routes and rides.
pub(super) fn files(s: &mut Link, Question { method, what, query, head, early, .. }: Question, hub: &Hub) -> std::io::Result<()> {
    let Some(l) = hub.library.get() else {
        return reply(s, "422 Unprocessable Content", "text/plain", b"the storage chip is not available");
    };
    let name = unescape(query);
    let r = match (method, what) {
        ("GET", "map") => return send_file(s, l, Kind::Map, &name),
        ("GET", "activity") => return send_file(s, l, Kind::Ride, &name),
        ("GET", "story") => {
            let story = l.story(&name, 1200);
            let numbers = Setup::from_file(&hub.setup.lock().unwrap()).unwrap_or_default().numbers;
            return match story {
                Ok(t) => reply(s, "200 OK", "application/json; charset=utf-8", story_json(&t, &numbers).as_bytes()),
                Err(e) => reply(s, "404 Not Found", "text/plain; charset=utf-8", e.as_bytes()),
            };
        }
        ("POST", "show-ride") if l.has(Kind::Ride, &name) => {
            hub.tell(Input::ShowRide(name));
            Ok("look at the screen of the unit".into())
        }
        ("POST", "activity") => take_ride(s, head, early, l),
        ("POST", "again") => l.ride_as_route(&name).map(|n| say!("{} is saved as a route", n)),
        ("POST", "delete-ride") => l.delete(Kind::Ride, &name).map(|_| "deleted".into()),
        ("POST", "maps") => {
            let r = take_maps(s, head, &early, hub, l);
            if r.is_err() {
                // Let what is already on its way arrive, or the sender never gets to read the answer.
                s.set_read_timeout(Some(Duration::from_millis(300)))?;
                let _ = std::io::copy(&mut (&mut *s).take(512 * 1024), &mut std::io::sink());
            }
            r
        }
        ("GET", "route") => return send_route(s, l, &name),
        ("POST", "route") => take_route(s, head, early, l, &name),
        ("POST", "ride") if l.has(Kind::Route, name.trim_start_matches('<')) => {
            hub.tell(Input::Ride(name));
            Ok("the route starts on the unit, or as soon as the demo is off".into())
        }
        ("POST", "delete") => l.delete(Kind::Map, &name).map(|_| "deleted".into()),
        // The new name comes as the content.
        ("POST", "rename-route") => take(s, head, early, 400).and_then(|b| String::from_utf8(b).map_err(|e| e.to_string())).and_then(|to| l.rename_route(&name, &to)).map(|to| {
            hub.tell(Input::Renamed(name.clone(), to.clone()));
            say!("the route is now called {}", to)
        }),
        ("POST", "delete-route") => l.delete(Kind::Route, &name).map(|_| "deleted".into()),
        ("POST", "delete-stock") => l.delete_stock_map(&name).map(|_| "deleted".into()),
        _ => Err("there is no such file".into()),
    };
    // Who sends many files says so: looking through all of them after each one takes time.
    if header(head, "x-more").is_none() {
        hub.tell(Input::StorageChanged);
    }
    let (status, t) = match &r {
        Ok(t) => ("200 OK", t),
        Err(t) => ("422 Unprocessable Content", t),
    };
    reply(s, status, "text/plain; charset=utf-8", t.as_bytes())
}

fn escape_xml(t: &str) -> String {
    t.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

/// A route as a GPX file, so that it can be used anywhere.
fn send_route(s: &mut Link, l: &Library, name: &str) -> std::io::Result<()> {
    let r = match l.route(name) {
        Ok(r) => r,
        Err(e) => return reply(s, "404 Not Found", "text/plain; charset=utf-8", e.as_bytes()),
    };
    write_out(s, "application/gpx+xml; charset=utf-8", |o| {
        write!(o, "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<gpx version=\"1.1\" creator=\"velo-rs\" xmlns=\"http://www.topografix.com/GPX/1/1\">\n<trk><name>{}</name><trkseg>\n", escape_xml(&r.name))?;
        for (i, p) in r.pts.iter().enumerate() {
            let (lat, lon) = p.to_lat_lon();
            write!(o, "<trkpt lat=\"{lat:.6}\" lon=\"{lon:.6}\">")?;
            if let Some(e) = r.ele.get(i) {
                write!(o, "<ele>{:.1}</ele>", *e as f32 / 10.0)?;
            }
            o.write_str("</trkpt>\n")?;
        }
        o.write_str("</trkseg></trk>\n</gpx>\n")
    })
}

/// The whole of what is being sent, if it is not more than `most`.
pub(super) fn take(s: &mut Link, head: &str, early: Vec<u8>, most: usize) -> Result<Vec<u8>, String> {
    let len: usize = header(head, "content-length").and_then(|v| v.parse().ok()).ok_or("the size is missing")?;
    if len > most {
        return Err("this file is too large".into());
    }
    s.set_read_timeout(Some(Duration::from_secs(20))).map_err(|e| e.to_string())?;
    let mut b = early;
    let more = len.saturating_sub(b.len());
    velo_core::memory::exactly(&mut b, more).map_err(|_| "there is not enough memory for this file")?;
    let mut part = vec![0u8; 8192];
    while b.len() < len {
        let n = s.read(&mut part).ok().filter(|n| *n > 0).ok_or("it did not arrive completely")?;
        b.extend_from_slice(&part[..n.min(len - b.len())]);
    }
    Ok(b)
}

/// Stores an uploaded FIT file as a ride.
fn take_ride(s: &mut Link, head: &str, early: Vec<u8>, l: &Library) -> Result<String, String> {
    let len: u64 = header(head, "content-length").and_then(|v| v.parse().ok()).ok_or("the size is missing")?;
    s.set_read_timeout(Some(Duration::from_secs(20))).map_err(|e| e.to_string())?;
    let r = l.add_ride(&mut early.as_slice().chain(&mut *s).take(len), len);
    if r.is_err() {
        // Let the rest arrive, or the sender never gets to read the answer.
        let _ = s.set_read_timeout(Some(Duration::from_millis(300)));
        let _ = std::io::copy(&mut s.take(512 * 1024), &mut std::io::sink());
    }
    r
}

/// Stores an uploaded GPX file as a route. Its turns are worked out when it is first ridden.
fn take_route(s: &mut Link, head: &str, early: Vec<u8>, l: &Library, name: &str) -> Result<String, String> {
    let b = take(s, head, early, library::MAX_GPX)?;
    l.route_of(name, b)
}

fn send_file(s: &mut Link, l: &Library, kind: Kind, name: &str) -> std::io::Result<()> {
    s.keep = false;
    let (mut f, len) = match l.read(kind, name) {
        Ok(f) => f,
        Err(e) => return reply(s, "404 Not Found", "text/plain; charset=utf-8", e.as_bytes()),
    };
    s.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: {len}\r\nConnection: close\r\n{GUARD}\r\n").as_bytes())?;
    let mut buf = vec![0u8; 16 * 1024];
    loop {
        match f.read(&mut buf)? {
            0 => return Ok(()),
            n => s.write_all(&buf[..n])?,
        }
    }
}

/// What a visitor sends: first what has come along with the question. Counts how long nothing was there.
struct Body<'a> {
    early: &'a [u8],
    s: &'a mut Link,
    waited: Duration,
}

impl Read for Body<'_> {
    fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> {
        if !self.early.is_empty() {
            return Read::read(&mut self.early, b);
        }
        let t = Instant::now();
        let r = self.s.read(b);
        self.waited += t.elapsed();
        r
    }
}

/// Stores all files of a parcel. A sender with several parcels says how much went before this
/// one and how much it is altogether, so that the rider sees one progress and not many.
fn take_maps(s: &mut Link, head: &str, early: &[u8], hub: &Hub, l: &Library) -> Result<String, String> {
    let number = |k: &str| header(head, k).and_then(|v| v.parse::<u64>().ok());
    let len = number("content-length").ok_or("the size is missing")?;
    if len > l.room() {
        return Err("there is not enough room".into());
    }
    s.set_read_timeout(Some(Duration::from_secs(20))).map_err(|e| e.to_string())?;
    let (before, all) = (number("x-before").unwrap_or(0), number("x-all").unwrap_or(len).max(len));
    let _fast = hub.hurry();
    // Not complete before it is stored.
    let show = |n: u64| hub.arrived((before + n).min(all.saturating_sub(1000)), all);
    show(0);
    let (began, mut body) = (Instant::now(), Body { early, s, waited: Duration::ZERO });
    let r = l.take_parcel(&mut body, len, &mut |n| show(n));
    let (took, waited) = (began.elapsed().as_secs_f32(), body.waited.as_secs_f32());
    match &r {
        Ok(_) if before + len >= all => hub.arrived(all, all),
        // More is to come, or whoever sends goes on after the break.
        Ok(_) => {}
        Err(e) if e == library::parcel::BROKEN => {}
        Err(_) => hub.arrived(0, 0),
    }
    let files = r?;
    let mb = len as f32 / 1e6;
    hub.tell(Input::Note(format!("maps: {files} from a computer, {mb:.1} MB in {took:.1} s: {:.2} MB/s; waiting for it {waited:.1}, storing {:.1}", mb / took.max(0.01), took - waited)));
    Ok(format!("{files} files"))
}
