//! How far away the things are that a rider does most: counted with a finger, and with the three buttons alone.
use super::*;

#[derive(Clone, Copy, PartialEq)]
enum Begin {
    /// On the road, looking at a page with figures or the map.
    Road,
    /// The unit has just been switched on.
    Home,
    /// On the road, with a place that has been saved.
    Kept,
}
use Begin::*;

/// What is pressed first, and what is chosen then, one after the other.
type Way = (&'static [(Button, Press)], &'static [&'static str]);
struct Task {
    what: &'static str,
    /// The most taps and presses it may take, so that no change makes the way longer unnoticed.
    most: (usize, usize),
    from: Begin,
    /// "pull" pulls the control centre up, "menu" taps the bar at the top; the rest are names on the screen.
    finger: &'static [&'static str],
    buttons: Way,
    done: fn(&Rider) -> bool,
}

const MENU: &[(Button, Press)] = &[(Left, Press::Held)];
const CONTROL: &[(Button, Press)] = &[(Power, Press::Click)];
/// All of it, with what is needed less often.
const FULL: &[(Button, Press)] = &[(Power, Press::Click), (Power, Press::Click)];

fn page(r: &Rider, p: &str) -> bool {
    r.app.where_now() == screen(p)
}
fn road(r: &Rider) -> bool {
    r.app.where_now().ends_with(say!("{} page", "").trim_start())
}

const TASKS: &[Task] = &[
    Task { what: "Start a ride", most: (1, 1), from: Home, finger: &["Start"], buttons: (&[], &["Start"]), done: |r| r.app.rows(&Page::Menu)[0].label == tr("Pause") },
    Task { what: "Next page", most: (1, 1), from: Road, finger: &["swipe"], buttons: (&[(Right, Press::Click)], &[]), done: |r| road(r) && !page(r, "Map page") },
    Task { what: "Zoom the map", most: (1, 1), from: Road, finger: &["closer"], buttons: (&[(Left, Press::Click)], &[]), done: road },
    Task { what: "Pause", most: (2, 2), from: Road, finger: &["pull", "Pause"], buttons: (CONTROL, &["Pause"]), done: |r| r.app.rows(&Page::Menu)[0].label == tr("Resume") },
    Task { what: "Pause and go on", most: (3, 4), from: Road, finger: &["pull", "Pause", "Resume"], buttons: (CONTROL, &["Pause", "Resume"]), done: |r| r.app.rows(&Page::Menu)[0].label == tr("Pause") },
    Task { what: "Mark a lap", most: (2, 3), from: Road, finger: &["pull", "New lap"], buttons: (CONTROL, &["New lap"]), done: |r| r.text(Page::Ride).contains(&format!("{} 2", tr("Laps"))) },
    Task { what: "Finish and save", most: (4, 4), from: Road, finger: &["pull", "Pause", "Finish", "Save ride"], buttons: (CONTROL, &["Pause", "Finish", "Save ride"]), done: |r| r.library.rides().len() == 1 },
    Task { what: "Finish at home", most: (4, 6), from: Road, finger: &["menu", "Pause", "Finish", "Save ride"], buttons: (MENU, &["Pause", "Finish", "Save ride"]), done: |r| r.library.rides().len() == 1 },
    Task { what: "This ride's figures", most: (2, 3), from: Road, finger: &["menu", "This ride"], buttons: (MENU, &["This ride"]), done: |r| page(r, "Ride") },
    Task { what: "Go to a recent place", most: (3, 8), from: Road, finger: &["menu", "Where to?", "Café"], buttons: (MENU, &["Where to?", "Café"]), done: |r| page(r, "Plan") },
    Task { what: "Go to a saved place", most: (3, 5), from: Kept, finger: &["menu", "Where to?", "Home"], buttons: (MENU, &["Where to?", "Home"]), done: |r| page(r, "Plan") },
    Task { what: "Water nearby", most: (4, 7), from: Road, finger: &["menu", "Where to?", "Nearby", "Water"], buttons: (MENU, &["Where to?", "Nearby", "Water"]), done: |r| page(r, "Found") },
    Task { what: "Follow a saved route", most: (5, 9), from: Road, finger: &["menu", "Where to?", "Routes", "Tour", "Start route"], buttons: (MENU, &["Where to?", "Routes", "Tour", "Start route"]), done: |r| road(r) && r.app.rows(&Page::Menu)[2].label == tr("Navigation") },
    Task { what: "Back to the start", most: (3, 5), from: Road, finger: &["menu", "Where to?", "Back to start"], buttons: (MENU, &["This ride", "Back to start"]), done: road },
    Task { what: "Move the map", most: (1, 3), from: Road, finger: &["drag"], buttons: (FULL, &["Browse map"]), done: |r| road(r) || page(r, "Browse") },
    Task { what: "Dark colours", most: (2, 4), from: Road, finger: &["pull", "Dark"], buttons: (CONTROL, &["Dark"]), done: |r| r.app.settings.on(Setting::Night) },
    Task { what: "Brighter", most: (2, 6), from: Road, finger: &["pull", "Brightness"], buttons: (CONTROL, &["Brightness"]), done: |r| !r.app.settings.on(Setting::AutoLight) },
    Task { what: "Automatic brightness", most: (2, 7), from: Road, finger: &["pull", "Auto-brightness"], buttons: (CONTROL, &["Auto-brightness"]), done: |r| !r.app.settings.on(Setting::AutoLight) },
    Task { what: "Tones off", most: (3, 7), from: Road, finger: &["pull", "Sound"], buttons: (FULL, &["Sound"]), done: |r| !r.app.settings.on(Setting::Sound) },
    Task { what: "Wi-Fi on", most: (5, 10), from: Road, finger: &["menu", "Settings", "Wi-Fi"], buttons: (MENU, &["Settings", "Wi-Fi"]), done: |r| r.app.wifi_text() != "Off" },
    Task { what: "Change map layers", most: (1, 11), from: Road, finger: &["layers"], buttons: (FULL, &["Tools", "Map layers"]), done: |r| page(r, "Area") },
    Task { what: "Turn the unit off", most: (0, 2), from: Road, finger: &[], buttons: (&[(Power, Press::Held), (Right, Press::Click)], &[]), done: |r| r.pending.iter().any(|q| matches!(q, Request::SwitchOff)) },
];

impl Rider {
    fn drag(&mut self, from: (i32, i32), to: (i32, i32)) {
        for i in 0..=8 {
            self.now += 15;
            self.app.on_touch(&[(from.0 + (to.0 - from.0) * i / 8, from.1 + (to.1 - from.1) * i / 8)], self.now);
        }
        self.now += 20;
        self.app.on_touch(&[], self.now);
        self.step();
    }
    fn in_control(&self, name: &str) -> Option<(i32, i32)> {
        names(name).find_map(|n| self.app.place_in_control(n))
    }
    fn is_marked(&self, name: &str) -> bool {
        self.app.marked().is_some_and(|m| names(name).any(|n| n == m))
    }
    /// How often the finger touched the glass.
    fn with_a_finger(&mut self, steps: &[&str]) -> usize {
        let mut n = 0;
        for s in steps {
            n += 1;
            match *s {
                "pull" => self.drag((120, 316), (120, 180)),
                "menu" => self.tap((20, 12)),
                "swipe" => self.drag((200, 40), (40, 40)),
                "drag" => self.drag((120, 180), (60, 200)),
                "closer" => self.tap((218, 254)),
                "layers" => self.tap((22, 298)),
                name => {
                    if let Some(p) = self.in_control(name) {
                        self.tap(p);
                        continue;
                    }
                    // Pulled up again, it has more.
                    if self.app.where_now() == "control centre" {
                        self.drag((120, 250), (120, 150));
                        n += 1;
                        self.tap(self.in_control(name).unwrap());
                        continue;
                    }
                    while self.place_of(name).is_none() {
                        assert!(self.app.scroll_limit() > 0.0 && n < 30, "{name} missing on {}", self.app.where_now());
                        self.drag((100, 270), (100, 90));
                        n += 1;
                    }
                    self.tap(self.place_of(name).unwrap());
                }
            }
        }
        n
    }
    /// How many presses it took, each press by the name of what is marked.
    fn with_buttons(&mut self, (first, names): Way) -> usize {
        let mut n = first.len();
        first.iter().for_each(|(b, p)| self.press(*b, *p));
        for name in names {
            // Down with the left button or up with the right one, whichever is nearer.
            let blank = usize::from(self.app.marked().is_none());
            let mut seen = vec![];
            while !self.is_marked(name) {
                self.press(Left, Press::Click);
                seen.push(self.app.marked());
                assert!(seen.len() < 60, "{name} not reached on {}, marked is {:?}", self.app.where_now(), self.app.marked());
            }
            let down = seen.len();
            let mut up = 0;
            while up == 0 || !self.is_marked(name) {
                self.press(Left, Press::Click);
                up += 1;
                assert!(up < 60, "{name} only once on {}", self.app.where_now());
            }
            n += if down == 0 { 1 } else { down.min(up - down + blank) + 1 };
            self.press(Right, Press::Click);
        }
        n
    }
}

/// A rider with a saved route, a place they have been to, and 300 m of a ride.
fn rider(from: Begin) -> Rider {
    let mut r = Rider::new(|c| {
        c.recent = vec![(Pt::from_lat_lon(48.86, 2.36), "Café".into())];
        c.network = Some(("Home".into(), Secret("secret-secret".into())));
    });
    let pts: Vec<_> = (0..60).map(|i| Pt::from_lat_lon(48.85, 2.35 + i as f64 * 0.001)).collect();
    r.library.save_route("Tour", &velo_core::route::Route::new("Tour".into(), pts, vec![], vec![])).unwrap();
    if from == Kept {
        r.library.keep_place(Pt::from_lat_lon(48.86, 2.34), Some("Home")).unwrap();
    }
    r.app.request_storage();
    r.fix(0.0);
    if from != Home {
        r.choose("Start");
        r.ride(60, 5.0);
        assert!(road(&r), "{}", r.app.where_now());
        r.picture("reach");
    }
    r
}

#[test]
fn what_is_done_most_is_near() {
    let (mut table, mut far) = (String::from("task | finger | buttons\n"), String::new());
    for t in TASKS {
        let mut r = rider(t.from);
        // Only the power button turns it off.
        let finger = if t.finger.is_empty() { 0 } else {
            let n = r.with_a_finger(t.finger);
            assert!((t.done)(&r), "{} with a finger ended on {}", t.what, r.app.where_now());
            n
        };
        drop(r);
        let mut r = rider(t.from);
        let n = r.with_buttons(t.buttons);
        assert!((t.done)(&r), "{} with buttons ended on {}", t.what, r.app.where_now());
        table += &format!("{} | {finger} | {n}\n", t.what);
        if finger > t.most.0 || n > t.most.1 {
            far += &format!("{}: {finger} taps and {n} presses, not {:?}\n", t.what, t.most);
        }
    }
    eprintln!("{table}");
    assert!(far.is_empty(), "{far}");
}
