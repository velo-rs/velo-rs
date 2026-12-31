use super::*;
use alloc::vec;

const A: Address = [9, 8, 7, 6, 5, 4];

#[test]
fn wifi_makes_room_on_the_road() {
    let home = || Wifi::Online("Home".into());
    let ride = |known: bool| {
        let mut a = App::new(vec![], None);
        a.sensors.known.extend(known.then(|| Sensor { addr: A, kind: 1, gives: HEART, wheel_mm: 0, name: "S".into() }));
        a.act(crate::setup::Action::Pause, 0);
        a.wifi = home();
        a.set(crate::dev::Setting::WebPage, true);
        let f = |v: f32| Fix { pos: Some(crate::geo::Pt::from_lat_lon(45.0, 6.0)), speed_mps: v, ..Fix::default() };
        a.on_fix(f(0.0), 1000);
        assert!(a.wifi != Wifi::Off && !a.wanted_sensors().on(), "at home it may still be needed");
        a.on_fix(f(5.0), 2000);
        a
    };
    assert!(ride(false).wifi != Wifi::Off);
    let mut a = ride(true);
    assert!(a.wifi == Wifi::Off && a.wanted_sensors().on() && !a.web_page_on());
    // Whoever wants it anyway has it.
    a.wifi = home();
    a.on_fix(Fix { speed_mps: 5.0, ..Fix::default() }, 3000);
    assert!(a.wifi != Wifi::Off);
}
#[test]
fn sensors_wait_for_wifi_and_say_so() {
    let mut a = App::new(vec![], None);
    a.sensors.known.push(Sensor { addr: A, kind: 1, gives: HEART, wheel_mm: 0, name: "S".into() });
    // Only one of the radios is on at a time.
    assert!(a.wanted_sensors().on());
    a.wifi = Wifi::Online("Home".into());
    assert!(!a.wanted_sensors().on());
    a.wifi = Wifi::Off;
    let label = |a: &App, l: &str| a.sensor_rows(&Page::Sensors).iter().any(|r| r.label.contains(l) || r.value.contains(l));
    assert!(label(&a, "Not connected") && !label(&a, "Turn off Wi-Fi"));
    a.wifi = Wifi::Online("Home".into());
    assert!(!label(&a, "Not connected") && label(&a, "Waiting") && label(&a, "Turn off Wi-Fi"));
    // Not recording: on the road the sensors come first all the same.
    let f = Fix { pos: Some(crate::geo::Pt::from_lat_lon(45.0, 6.0)), speed_mps: 5.0, ..Fix::default() };
    a.on_fix(f, 1000);
    assert!(a.wifi == Wifi::Off && a.wanted_sensors().on());
    // A network that is not there does not keep them waiting either.
    a.wifi_on();
    for t in 1..2400 {
        if matches!(a.wifi, Wifi::Scanning) {
            a.on_net(crate::net::NetEvent::Networks(vec![]), 1000 + t * 100);
        }
        a.tick(1000 + t * 100);
    }
    assert!(a.wifi == Wifi::Off && a.wifi_wanted, "{:?}", a.wifi);
}
fn with(gives: u8) -> Sensors {
    let mut s = Sensors { known: vec![Sensor { addr: A, kind: 1, gives, wheel_mm: 0, name: "x".into() }], ..Sensors::default() };
    s.on(SensorEvent::Up(A), 0);
    s
}
fn say(s: &mut Sensors, what: u16, d: &[u8], now: u32) -> bool {
    s.on(SensorEvent::Data(A, what, d.into()), now)
}

#[test]
fn adverts_tell_what_a_sensor_is() {
    let strap = [2, 1, 6, 5, 2, 0x0D, 0x18, 0x0F, 0x18, 6, 9, b'H', b'1', b'_', b'9', b'1'];
    assert_eq!(advert(&strap), (HEART, "H1_91".into()));
    assert_eq!(advert(&[3, 3, 0x18, 0x18, 3, 2, 0x16, 0x18]), (POWER | CYCLE, String::new()));
    assert_eq!(advert(&[2, 1, 6, 3, 3, 0x0F, 0x18]).0, 0, "a phone");
    // Cut short, or nonsense.
    for n in 0..strap.len() {
        advert(&strap[..n]);
    }
    assert_eq!(advert(&[200, 9, 65]), (0, String::new()));
    assert_eq!(advert(&[5, 9, b'a', 7, b'b', 0xff]).1, "ab\u{fffd}");
}

#[test]
fn a_strap_that_is_taken_off_says_nothing() {
    let mut s = with(HEART);
    say(&mut s, HEART_DATA, &[0x06, 142], 1000);
    assert_eq!(s.body(1500).heart, Some(142));
    assert_eq!(s.body(7000).heart, None, "silent for too long");
    say(&mut s, HEART_DATA, &[0x01, 0x2c, 0x01], 8000);
    assert_eq!(s.body(8000).heart, None, "two bytes, and 300 beats: nobody's");
    say(&mut s, HEART_DATA, &[0x01, 0x8e, 0x00], 8500);
    assert_eq!(s.body(8500).heart, Some(142));
    for v in 0..=255 {
        say(&mut s, HEART_DATA, &[0x00, v], 8600);
        let b = s.body(8600);
        assert!(crate::log::body(0, &b).is_some() == b.any() && b.heart != Some(255));
    }
    // Some never say that they touch the skin; of the others it is believed when they do not.
    say(&mut s, HEART_DATA, &[0x04, 141], 9000);
    assert_eq!(s.body(9000).heart, None, "it had contact before");
    let mut s = with(HEART);
    say(&mut s, HEART_DATA, &[0x04, 142], 9000);
    assert_eq!(s.body(9000).heart, Some(142));
    say(&mut s, HEART_DATA, &[0x00], 9000);
    say(&mut s, HEART_DATA, &[], 9000);
    assert_eq!((s.reading(A, 9000).as_str(), s.body(20_000).heart), ("142 bpm", None), "half a message changes nothing");
}

#[test]
fn cadence_from_a_counter_that_goes_round() {
    let mut s = with(CYCLE);
    // 90 turns a minute: 1.5 turns a second, from just before both counters start again.
    let (mut n, mut t) = (0xfffeu16, 65_000u16);
    let msg = |n: u16, t: u16| [&[2u8][..], &n.to_le_bytes(), &t.to_le_bytes()].concat();
    assert!(say(&mut s, CYCLE_DATA, &msg(n, t), 0), "now it is known to be a cadence sensor");
    assert_eq!((s.known[0].gives, kind_name(s.known[0].gives)), (CADENCE, "Cadence"));
    for i in 1..20u32 {
        (n, t) = (n.wrapping_add(3), t.wrapping_add(2048));
        assert!(!say(&mut s, CYCLE_DATA, &msg(n, t), i * 2000));
        assert_eq!(s.body(i * 2000).cadence, Some(90), "{i}");
    }
    // It repeats its last message while the crank stands still.
    say(&mut s, CYCLE_DATA, &msg(n, t), 39_000);
    assert_eq!(s.body(39_000).cadence, Some(90));
    say(&mut s, CYCLE_DATA, &msg(n, t), 41_000);
    assert_eq!(s.body(41_000).cadence, Some(0));
    // Two minutes later its clock tells nothing any more; the turn after that does.
    say(&mut s, CYCLE_DATA, &msg(n + 1, t.wrapping_add(500)), 160_000);
    assert_eq!(s.body(160_000).cadence, Some(0));
    say(&mut s, CYCLE_DATA, &msg(n + 2, t.wrapping_add(1524)), 161_000);
    assert_eq!(s.body(161_000).cadence, Some(60));
    // Nonsense: 500 turns in a second.
    say(&mut s, CYCLE_DATA, &msg(n + 502, t.wrapping_add(2548)), 162_000);
    assert_eq!(s.body(162_000).cadence, Some(60));
}

/// The first turn after rolling is counted from the last one before. It used to be shown as 1 to 20 turns a minute, and
/// was part of the average.
#[test]
fn pedalling_again_after_rolling() {
    for roll in [3u32, 5, 10, 30, 57, 64, 90] {
        // A message a second over Bluetooth, four over ANT+; or none at all while nothing turns.
        for (step, silent) in [(1000, false), (1000, roll > 3), (250, false)] {
            let mut t = Turns::default();
            let (mut effort, mut again) = (Effort::default(), None);
            for ms in (0..(20 + roll + 20) * 1000).step_by(step) {
                // 90 turns a minute, but for the time of rolling: how often it has turned, and when the last time.
                let pedalled = ms.min(20_000) + ms.saturating_sub((20 + roll) * 1000);
                let n = pedalled / 667;
                let at = n * 667 + if n * 667 > 20_000 { roll * 1000 } else { 0 };
                let rolls = (20_000..(20 + roll) * 1000).contains(&ms);
                if silent && rolls {
                    continue;
                }
                // The clock and the counter go round on the way.
                t.take((n + 65_530) & 0xffff, ((at as u64 * 1024 / 1000 + 50_000) & 0xffff) as u16, 0xffff, 1024.0, CRANK, ms);
                let rpm = t.now(ms).map(|v| libm::roundf(v * 60.0) as u8);
                if ms >= 2000 {
                    assert!(matches!(rpm, Some(0 | 89..=91)), "{roll} s, every {step} ms: {rpm:?} at {ms}");
                }
                if ms > (20 + roll) * 1000 && rpm > Some(0) {
                    again = again.or(Some(ms - (20 + roll) * 1000));
                }
                effort.add(&Body { cadence: rpm, ..Body::default() });
            }
            assert_eq!(effort.cadence(), Some((90, 90)), "{roll} s, every {step} ms");
            assert!(again.is_some_and(|ms| ms <= 3000), "{roll} s, every {step} ms: shown again after {again:?}");
        }
    }
    // Whoever pushes the bicycle has a slow wheel, not a resting one.
    let mut t = Turns::default();
    for i in 0..20u32 {
        t.take(i / 4, (i / 4 * 4096) as u16, 0xffff, 1024.0, WHEEL, i * 1000);
    }
    t.take(5, 5 * 4096, 0xffff, 1024.0, WHEEL, 20_000);
    assert_eq!(t.now(20_000), Some(0.25));
}

fn ant_with(kind: u8) -> (Sensors, Address) {
    let addr = ant::Device { kind, number: 7, trans: 1 }.address();
    let mut s = Sensors { known: vec![Sensor { addr, kind: ant::KIND, gives: ant::gives(kind), wheel_mm: 2100, name: "x".into() }], ..Sensors::default() };
    s.on(SensorEvent::Up(addr), 0);
    (s, addr)
}

#[test]
fn a_strap_over_ant() {
    let (mut s, a) = ant_with(ant::HEART_RATE);
    let say = |s: &mut Sensors, d: [u8; 8], now| s.on(SensorEvent::Data(a, ant::HEART_RATE as u16, d.into()), now);
    // The top bit of the first byte changes for no reason of ours.
    for i in 0..20u8 {
        say(&mut s, [(i & 4) << 5, 0xff, 0xff, 0xff, i * 9, i, i, 141], i as u32 * 250);
    }
    assert_eq!((s.body(4750).heart, s.battery(a), s.weak(a)), (Some(141), None, false));
    say(&mut s, [0x87, 64, 0, 0x33, 1, 1, 21, 142], 5000);
    assert_eq!((s.body(5000).heart, s.battery(a)), (Some(142), Some(64)));
    // Taken off, it goes on sending the last beat for a while.
    for i in 0..40 {
        say(&mut s, [0, 0xff, 0xff, 0xff, 1, 1, 21, 142], 5250 + i * 250);
    }
    assert_eq!(s.body(15_000).heart, None);
    say(&mut s, [0, 0xff, 0xff, 0xff, 1, 9, 22, 0], 15_250);
    assert_eq!(s.body(15_250).heart, None);
    // One that never says when the heart beat is believed.
    let (mut s, _) = ant_with(ant::HEART_RATE);
    for i in 0..40 {
        say(&mut s, [0, 0, 0, 0, 0, 0, 0, 99], i * 250);
    }
    assert_eq!(s.body(9750).heart, Some(99));
    // Half a message, or one of another kind.
    for n in 0..12 {
        s.on(SensorEvent::Data(a, 120, vec![1; n]), 9750);
        s.on(SensorEvent::Data(a, 40, vec![1; n]), 9750);
    }
}

#[test]
fn wheels_and_cranks_over_ant() {
    // 90 turns of the crank a minute, 4 of the wheel a second, over the end of all counters.
    for kind in [ant::SPEED_CADENCE, ant::CRANK, ant::WHEEL] {
        let (mut s, a) = ant_with(kind);
        for i in 0..400u32 {
            let ms = i * 250;
            let at = |per_s: f32, from: u16| {
                let n = (ms as f32 / 1000.0 * per_s) as u32;
                let t = (n as f32 / per_s * 1024.0) as u32;
                ((n as u16).wrapping_add(from), (t as u16).wrapping_add(from))
            };
            let ((cn, ct), (wn, wt)) = (at(1.5, 65_500), at(4.0, 65_400));
            let two = |a: u16, b: u16| [a.to_le_bytes(), b.to_le_bytes()].concat();
            let d = match kind {
                ant::SPEED_CADENCE => [two(ct, cn), two(wt, wn)].concat(),
                ant::CRANK => [vec![0x80, 255, 255, 255], two(ct, cn)].concat(),
                _ => [vec![0, 255, 255, 255], two(wt, wn)].concat(),
            };
            s.on(SensorEvent::Data(a, kind as u16, d), ms);
            if i > 20 {
                let c = s.body(ms).cadence;
                assert!(if kind == ant::WHEEL { c.is_none() } else { c.is_some_and(|c| (89..=91).contains(&c)) }, "{kind} {i} {c:?}");
                let v = s.speed(ms);
                assert!(if kind == ant::CRANK { v.is_none() } else { v.is_some_and(|v| (v - 8.4).abs() < 0.05) }, "{kind} {i} {v:?}");
            }
        }
    }
}

#[test]
fn power_over_ant() {
    let (mut s, a) = ant_with(ant::POWER_METER);
    let say = |s: &mut Sensors, d: [u8; 8], now| s.on(SensorEvent::Data(a, 11, d.into()), now);
    for i in 0..20u8 {
        say(&mut s, [0x10, i, 0xff, 88, 0, 0, 0x2c, 1], i as u32 * 250);
        // Forces, and who made it: nothing for the screen.
        say(&mut s, [0x12, i, 9, 9, 9, 9, 9, 9], i as u32 * 250);
        say(&mut s, [0x50, 255, 255, 1, 2, 3, 4, 5], i as u32 * 250);
    }
    assert_eq!(s.body(5000), Body { heart: None, cadence: Some(88), watts: Some(300) });
    assert!(s.have(CADENCE) && !s.weak(a));
    say(&mut s, [0x52, 255, 255, 0, 0, 0, 0, 4 << 4 | 2], 5000);
    assert!(s.weak(a) && s.reading(a, 5000).contains("300 W"));
    // Rolling: it repeats the last message.
    for i in 0..40 {
        say(&mut s, [0x10, 19, 0xff, 88, 0, 0, 0x2c, 1], 5000 + i * 250);
    }
    assert_eq!(s.body(14_750), Body { heart: None, cadence: Some(0), watts: Some(0) });
    // A trainer; the upper bits beside its power mean something else.
    let (mut s, a) = ant_with(ant::TRAINER);
    s.on(SensorEvent::Data(a, 17, vec![25, 1, 85, 0, 0, 0xc8, 0x31, 0x20]), 0);
    assert_eq!(s.body(0), Body { heart: None, cadence: Some(85), watts: Some(456) });
    s.on(SensorEvent::Data(a, 17, vec![25, 2, 255, 0, 0, 0xff, 0x0f, 0x20]), 0);
    s.on(SensorEvent::Data(a, 17, vec![16, 2, 1, 1, 1, 1, 1, 1]), 0);
    assert_eq!(s.body(0).watts, Some(456));
}

#[test]
fn both_radios_in_one_list() {
    let mut a = App::new(vec![], None);
    let (mut near, mut far) = (Pretend::default(), ant::Air::default());
    // During a download only the co-processor's radio looks.
    a.progress = Some((1, 9, 0));
    a.search_sensors(0);
    assert!(a.sensors.searching() && !a.wanted_sensors().on() && a.wanted_ant().search);
    a.progress = None;
    let mut run = |a: &mut App, from: u32, n: u32| {
        for t in from..from + n {
            let mut e = near.step(&a.wanted_sensors(), 6.0);
            e.extend(far.step(a.wanted_ant(), t * 1000));
            e.into_iter().for_each(|e| a.on_sensor(e, t * 1000));
            a.step_sensors(t * 1000);
        }
    };
    run(&mut a, 1, 15);
    let rows = a.sensor_rows(&Page::Sensors);
    let ways: Vec<&str> = rows.iter().filter(|r| matches!(r.act, Act::AddSensor(_))).map(|r| r.value.as_str()).collect();
    assert_eq!(ways, ["ANT+", "ANT+", "ANT+", "ANT+", "ANT+", "Heart rate", "Speed/cadence", "Power", "Speed/cadence"]);
    let strap = rows.iter().find(|r| r.label == "Heart rate 4821").map(|r| r.act.clone()).unwrap();
    a.perform(row("", "", Kind::Button(true), strap), 16_000);
    a.perform(row("", "", Kind::Button(true), Act::AddSensor(Pretend::ALL[1].0)), 16_000);
    run(&mut a, 17, 60);
    assert!(!a.sensors.searching());
    let b = a.sensors.body(76_000);
    assert!(b.heart.is_some() && b.cadence.is_some() && b.watts.is_none(), "{b:?}");
    // Each goes to its own radio, and stays connected when the other one is switched off.
    assert_eq!((a.wanted_sensors().connect.len(), a.wanted_ant().connect.len()), (1, 1));
    a.wifi = Wifi::Online("Home".into());
    assert!(!a.wanted_sensors().on() && a.wanted_ant().on());
    a.unplug_sensors();
    let b = a.sensors.body(76_000);
    assert!(b.heart.is_some() && b.cadence.is_none());
    let shows = |a: &App, l: &str| a.sensor_rows(&Page::Sensors).iter().any(|r| r.value.contains(l));
    assert!(shows(&a, "bpm") && shows(&a, "Waiting"));
    a.on_sensor(SensorEvent::Failed, 76_000);
    assert!(a.sensors.failed && a.sensors.body(76_000).heart.is_some());
    a.on_sensor(SensorEvent::Ready, 76_100);
    assert!(!a.sensors.failed && a.sensors.body(76_100).heart.is_some());
    // With ANT+ only, nothing is asked of Wi-Fi.
    a.sensors.forget(Pretend::ALL[1].0);
    assert!(!a.sensors.need_bluetooth());
    assert!(!a.sensor_rows(&Page::Sensors).iter().any(|r| r.label.contains("Wi-Fi off")));
    if crate::dev::ENABLED {
        a.toggle(crate::dev::Setting::Demo);
        assert!(!a.wanted_ant().on());
    }
}

#[test]
fn power_is_smoothed_and_brings_the_cadence_along() {
    let mut s = with(POWER);
    let msg = |w: i16, n: u16, t: u16| [&0x25u16.to_le_bytes()[..], &w.to_le_bytes(), &[100], &[7, 7], &n.to_le_bytes(), &t.to_le_bytes()].concat();
    for (i, w) in [200, 260, 140, 200, 200].into_iter().enumerate() {
        say(&mut s, POWER_DATA, &msg(w, i as u16, i as u16 * 1024), i as u32 * 1000);
    }
    assert_eq!(s.body(4000), Body { heart: None, cadence: Some(60), watts: Some(180) });
    assert!(s.have(CADENCE) && s.have(POWER) && !s.have(HEART));
    say(&mut s, POWER_DATA, &msg(-20, 5, 5120), 9000);
    assert_eq!(s.body(9000).watts, Some(0));
    for n in 0..11 {
        say(&mut s, POWER_DATA, &msg(1, 1, 1)[..n], 9000);
    }
}

#[test]
fn the_wheel_is_measured_against_the_gps() {
    let mut s = Sensors { known: vec![Sensor { addr: Pretend::ALL[3].0, kind: 1, gives: CYCLE, wheel_mm: 0, name: "w".into() }], ..Sensors::default() };
    let mut p = Pretend::default();
    let mut found = 0;
    for t in 0..200u32 {
        let w = s.wanted();
        for e in p.step(&w, 8.0) {
            s.on(e, t * 1000);
        }
        found += s.measure(8.0, t > 5, t * 1000) as u32;
    }
    assert_eq!(found, 1);
    assert!((2080..2130).contains(&s.known[0].wheel_mm), "{}", s.known[0].wheel_mm);
    assert!((s.speed(199_000).unwrap() - 8.0).abs() < 0.3, "{:?}", s.speed(199_000));
    s.on(SensorEvent::Down(s.known[0].addr), 0);
    assert_eq!(s.speed(199_000), None);
}

#[test]
fn what_a_sensor_measures_appears_on_the_pages() {
    let mut a = App::new(vec![], None);
    let mut p = Pretend::default();
    let shows = |a: &App, f: Figure| a.setup.profiles.iter().map(|p| p.pages.iter().filter(|g| g.has(f)).count()).collect::<Vec<_>>();
    assert!(shows(&a, Figure::Heart).iter().all(|n| *n == 0), "nobody without a sensor sees an empty field");
    a.search_sensors(0);
    let run = |a: &mut App, p: &mut Pretend, from: u32| {
        for t in from..from + 6 {
            for e in p.step(&a.wanted_sensors(), 6.0) {
                a.on_sensor(e, t * 1000);
            }
            a.step_sensors(t * 1000);
        }
    };
    run(&mut a, &mut p, 1);
    // The strap says what it is; the one for the crank only once it is connected.
    let add = |a: &mut App, i: usize| a.perform(row("", "", Kind::Button(true), Act::AddSensor(Pretend::ALL[i].0)), 7_000);
    add(&mut a, 0);
    a.step_sensors(7_100);
    assert!(shows(&a, Figure::Heart).iter().all(|n| *n >= 1) && shows(&a, Figure::Cadence).iter().all(|n| *n == 0));
    add(&mut a, 1);
    run(&mut a, &mut p, 8);
    assert!(shows(&a, Figure::Cadence).iter().all(|n| *n >= 1));
    for g in a.setup.profiles.iter().flat_map(|p| &p.pages).filter(|g| g.has(Figure::Map)) {
        let at = |f| g.cells.all()[g.cells.find(f).unwrap()];
        let (h, c, m) = (at(Figure::Heart), at(Figure::Cadence), at(Figure::Map));
        assert!(h.y == c.y && h.w == 3 && c.w == 3 && h.y + 1 == m.y && m.h == 3, "side by side above the map: {h:?} {c:?} {m:?}");
    }
    let v: Vec<_> = a.values(&[Figure::Heart, Figure::Cadence]).into_iter().map(|v| (v.0, v.1 .0.parse::<u32>().unwrap())).collect();
    assert!(v[0].0 == Figure::Heart && (110..150).contains(&v[0].1) && v[1].0 == Figure::Cadence && (80..90).contains(&v[1].1), "{v:?}");
    // It is saved, and one who takes them away is not given them again.
    let saved = core::iter::from_fn(|| a.next_request()).filter_map(|r| if let crate::net::Request::Save(c) = r { Some(*c) } else { None }).last().unwrap();
    assert!(saved.setup == a.setup && saved.sensors.len() == 2);
    a.setup = crate::setup::Setup::default();
    run(&mut a, &mut p, 20);
    assert!(shows(&a, Figure::Heart).iter().all(|n| *n == 0));
    // Starting over, and a new profile, bring them along.
    a.perform(row("", "", Kind::Button(true), Act::StartOver), 30_000);
    run(&mut a, &mut p, 31);
    assert!(shows(&a, Figure::Heart).iter().all(|n| *n >= 1));
    // Not while somebody is changing a page.
    a.setup = crate::setup::Setup::default();
    a.sensors.unplaced = HEART;
    a.open_page(Page::Arrange(0));
    a.step_sensors(40_000);
    assert!(shows(&a, Figure::Heart).iter().all(|n| *n == 0));
    a.back(true);
    a.step_sensors(41_000);
    assert!(shows(&a, Figure::Heart).iter().all(|n| *n >= 1));
}

#[test]
fn finding_adding_forgetting_and_saving() {
    let mut s = Sensors::default();
    let mut p = Pretend::default();
    assert!(!s.wanted().on());
    s.start_search(0);
    for t in 1..5 {
        for e in p.step(&s.wanted(), 5.0) {
            s.on(e, t * 1000);
        }
    }
    assert_eq!(s.found.len(), 4);
    for (a, ..) in Pretend::ALL {
        assert!(s.add(a));
    }
    assert!(!s.add([0; 6]) && s.found.is_empty());
    for t in 5..15 {
        for e in p.step(&s.wanted(), 5.0) {
            s.on(e, t * 1000);
        }
    }
    let b = s.body(14_000);
    assert!(b.heart.is_some() && b.watts.is_some() && b.cadence.is_some_and(|c| (80..88).contains(&c)), "{b:?}");
    assert!(s.tick(70_000) && !s.searching() && !s.tick(70_001));
    let mut o = Vec::new();
    encode(&s.known, &mut o);
    assert_eq!(decode(&mut Reader::new(&o)).as_ref(), Some(&s.known));
    for n in 0..o.len() {
        assert!(decode(&mut Reader::new(&o[..n])).is_none());
    }
    s.forget(Pretend::ALL[0].0);
    assert!(!s.have(HEART) && s.body(14_000).heart.is_none() && s.battery(Pretend::ALL[1].0) == Some(76));
    let mut e = Effort::default();
    for w in [100, 200, 300] {
        e.add(&Body { heart: Some(150), cadence: Some(0), watts: Some(w) });
    }
    assert_eq!((e.heart(), e.cadence(), e.watts()), (Some((150, 150)), None, Some((200, 300))));
    assert_eq!(e.and(e).watts(), Some((200, 300)));
}
