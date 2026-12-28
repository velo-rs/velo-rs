use super::*;
use alloc::vec::Vec;

fn frame(id: u8, p: &[u8]) -> Vec<u8> {
    let mut f = alloc::vec![0xa5, p.len() as u8 + 4, 0x6f, 0x1f, 5, id];
    f.extend_from_slice(p);
    let c = crc16(&f);
    f.extend_from_slice(&c.to_le_bytes());
    f
}
fn feed(d: &mut Decoder, b: &[u8]) -> Vec<Message> {
    b.iter().filter_map(|&b| d.push(b)).collect()
}
/// What the screens hear of a message at once.
fn told(l: &mut Link, m: Message, now: u32) -> Option<(Button, Press)> {
    l.on_message(m, now);
    l.press(now)
}

#[test]
fn crc_check_value() {
    assert_eq!(crc16(b"123456789"), 0x31C3);
}

#[test]
fn decodes_the_documented_messages() {
    let mut d = Decoder::default();
    let key = |k, e| frame(16, &[0x49, k, 0, 0, 0, 0, e, 0x80]);
    assert_eq!(feed(&mut d, &key(0, 1)), [Message::Button(Button::Power, Press::Click)]);
    assert_eq!(feed(&mut d, &key(2, 4)), [Message::Button(Button::Right, Press::Held)]);
    assert_eq!(feed(&mut d, &frame(16, &[0xe2, 2, 0, 0, 0xff, 5, 0, 0xff])), [Message::OnByHand]);
    // 0x0bf9 = 30.65 C, 0x00994e23 = 100470.11 Pa: the frame quoted in the notes.
    let m = feed(&mut d, &frame(16, &[0xf1, 3, 0xf9, 0x0b, 0x23, 0x4e, 0x99, 0]));
    assert!(matches!(m[0], Message::Barometer { pascals, celsius } if (pascals - 100_470.11).abs() < 0.1 && (celsius - 30.65).abs() < 0.01));
    assert_eq!(feed(&mut d, &frame(0, &[0x52, 0, 0, 0, 0xc2, 0x10, 100, 0])), [Message::Battery { millivolts: 4290, percent: 100 }]);
    assert_eq!(feed(&mut d, &frame(16, &[0xf1, 4, 0x70, 0x17, 0, 0, 0, 0])), [Message::Light(30)]);
}

#[test]
fn ant_and_the_clock() {
    // The commands as other firmware sends them to real units.
    let d = Device { kind: 120, number: 0x1234, trans: 1 };
    for (c, id, p) in [
        (Command::AntOpen(d, 25), 1, [0x17, 120, 0x34, 0x12, 1, 0, 0x19, 0]),
        (Command::AntClose(120), 1, [0x17, 120, 0, 0, 0, 1, 0, 0]),
        (Command::AntScan(29), 16, [0xe1, 2, 0, 29, 0, 0xff, 0, 0]),
        (Command::AntScan(0), 16, [0xe1, 2, 0, 0, 0, 0xff, 0, 0]),
        (Command::GpsReset, 16, [0xe2, 2, 7, 0, 0, 2, 0, 0]),
    ] {
        let f = c.frame();
        assert_eq!((f[..6].to_vec(), &f[6..14]), (alloc::vec![0xa5, 12, 0x6f, 0xf1, 2, id], &p[..]), "{c:?}");
    }
    let mut dec = Decoder::default();
    let mut say = |id, p: &[u8]| feed(&mut dec, &frame(id, p)).pop();
    assert_eq!(say(16, &[0xf3, 3, 120, 0x34, 0x12, 1, 0xc4, 1]), Some(Message::AntFound(d, -60)));
    assert_eq!(say(16, &[0xf3, 3, 0, 0, 0, 0, 0, 0]), Some(Message::AntScanEnd));
    assert_eq!(say(16, &[0xf3, 3, 120, 1, 1, 1, 1, 200]), None);
    assert_eq!(say(120, &[4, 1, 2, 3, 4, 5, 6, 77]), Some(Message::AntPage(120, [4, 1, 2, 3, 4, 5, 6, 77])));
    // Connected, and the report every five seconds that something is not: of no interest. Given up: of interest.
    assert_eq!([3, 4, 5].map(|s| say(1, &[0x17, 120, 0x34, 0, 1, s, 0, 0])), [None, None, Some(Message::AntGaveUp(120))]);
    assert_eq!(say(1, &[0x17, 0, 0, 0, 0, 5, 0, 0]), None, "the end of a search");
    // 4 November 2026, 09:00:09, as it was captured on that day.
    assert_eq!(say(0, &[0x53, 0xff, 9, 0, 9, 0x64, 10, 0x7e]), Some(Message::Clock(1_793_782_809)));
    assert_eq!(say(0, &[0x53, 0xff, 9, 0, 9, 0x60, 10, 0x7e]), None);
    for id in [0, 1, 11, 16, 17, 120, 128] {
        for n in 0..8 {
            say(id, &[0xf3, 3, 5, 5, 5, 5, 5, 5][..n]);
            say(id, &[0x17, 3, 5, 5, 5, 5, 5, 5][..n]);
            say(id, &[0x53, 3, 5, 5, 5, 5, 5, 5][..n]);
        }
    }
}

#[test]
fn the_press_that_switches_it_on_does_not_switch_it_off() {
    // As the unit's own log has it: the button is reported 0.5 s after the start, before the word that it is on.
    for (first, on) in [(500, 600), (300, 2900), (2600, 2700)] {
        let mut l = Link::default();
        l.on_message(Message::Battery { millivolts: 4000, percent: 98 }, 150);
        l.on_message(Message::Mode(1), 200);
        assert_eq!(l.power, Power::Starting);
        let held = Message::Button(Button::Power, Press::Held);
        for t in (first..first + 4000).step_by(100) {
            if t == on {
                l.on_message(Message::OnByHand, t);
            }
            if (t - first) % 300 == 0 {
                assert_eq!(told(&mut l, held, t), None, "{t} ms");
            }
        }
        assert_eq!(told(&mut l, Message::Button(Button::Power, Press::Released), first + 4100), None);
        assert_eq!(l.power, Power::On);
        // The next one counts.
        assert_eq!(told(&mut l, held, first + 9000), Some((Button::Power, Press::Held)));
    }
}

/// What the screens hear, and when, if the co-processor reports this. Asked as often as the unit does.
fn heard(reports: &[(u32, Button, Press)]) -> Vec<(u32, Button, Press)> {
    let (mut l, mut out) = (Link::default(), Vec::new());
    l.on_message(Message::Mode(1), 0);
    l.on_message(Message::OnByHand, 5);
    for t in 10_000..reports.last().unwrap().0 + 11_000 {
        for r in reports.iter().filter(|r| r.0 + 10_000 == t) {
            l.on_message(Message::Button(r.1, r.2), t);
            out.extend(core::iter::from_fn(|| l.press(t)).map(|(b, p)| (t - 10_000, b, p)));
        }
        if t % 10 == 0 {
            out.extend(core::iter::from_fn(|| l.press(t)).map(|(b, p)| (t - 10_000, b, p)));
        }
    }
    out
}
fn presses(reports: &[(u32, Button, Press)]) -> Vec<(Button, Press)> {
    heard(reports).into_iter().map(|h| (h.1, h.2)).collect()
}

#[test]
fn left_and_right_together_are_a_press_of_the_power_button() {
    use Button::*;
    use Press::*;
    for (a, b) in [(Left, Right), (Right, Left)] {
        for gap in 0..TOGETHER_MS {
            assert_eq!(heard(&[(100, a, Click), (100 + gap, b, Click)]), [(100 + gap, Power, Click)]);
        }
        // One after the other they are what they are, and in their order.
        for gap in [TOGETHER_MS, 160, 200, 400, 2000] {
            assert_eq!(presses(&[(100, a, Click), (100 + gap, b, Click)]), [(a, Click), (b, Click)], "{gap} ms");
        }
        // Twice in a row opens the control centre and closes it.
        assert_eq!(presses(&[(100, a, Click), (130, b, Click), (400, b, Click), (400, a, Click)]), [(Power, Click); 2]);
        // A third press right after them is one of its own.
        assert_eq!(presses(&[(100, a, Click), (130, b, Click), (200, a, Click)]), [(Power, Click), (a, Click)]);
        // One alone comes a little later, and in a hurry none is lost.
        assert_eq!(heard(&[(100, a, Click)]), [(100 + TOGETHER_MS, a, Click)]);
        for every in [20, 90, 140, 150, 200] {
            let many: Vec<_> = (0..12).map(|n| (100 + n * every, a, Click)).collect();
            assert_eq!(presses(&many), [(a, Click); 12], "every {every} ms");
        }
        // Only the short press: held buttons stay two buttons, and nothing waits for them.
        let hold = [(100, a, Held), (100, b, Held), (400, a, Held), (400, b, Held), (450, a, Released), (460, b, Released)];
        assert_eq!(heard(&hold), hold);
        assert_eq!(presses(&[(100, a, Click), (150, b, Held), (450, b, Released)]), [(a, Click), (b, Held), (b, Released)]);
    }
    // The power button waits for nobody, and does not overtake.
    assert_eq!(heard(&[(100, Power, Click), (400, Power, Held)]), [(100, Power, Click), (400, Power, Held)]);
    assert_eq!(heard(&[(100, Left, Click), (140, Power, Click)]), [(140, Left, Click), (140, Power, Click)]);
}

#[test]
fn whatever_the_thumbs_do_no_press_is_lost() {
    let mut s = 7u32;
    let mut dice = |n: u32| {
        s = s.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (s >> 8) % n
    };
    for round in 0..2000 {
        let (mut t, mut r) = (0, Vec::new());
        for _ in 0..1 + dice(12) {
            t += dice(320);
            r.push((t, [Button::Left, Button::Right, Button::Power][dice(3) as usize], Press::Click));
        }
        let out = presses(&r);
        let count = |v: &[(Button, Press)], b| v.iter().filter(|p| p.0 == b).count();
        let [i, o] = [r.iter().map(|r| (r.1, r.2)).collect::<Vec<_>>(), out].map(|v| [Button::Left, Button::Right, Button::Power].map(|b| count(&v, b)));
        // Each press is one of its own, or half of a power button.
        assert!(o[2] >= i[2] && [0, 1].iter().all(|&n| o[n] + (o[2] - i[2]) == i[n]), "round {round}: {r:?} gave {o:?}");
    }
}

#[test]
fn the_restart_with_all_three_buttons_does_not_open_anything() {
    // They are still down when the program starts, and let go one after the other.
    let mut l = Link::default();
    l.on_message(Message::Mode(1), 200);
    for (t, b) in [(500, Button::Power), (520, Button::Left), (560, Button::Right)] {
        assert_eq!(told(&mut l, Message::Button(b, Press::Click), t), None);
    }
    assert!((560..3000).all(|t| l.press(t).is_none()));
}

#[test]
fn recovers_from_noise_and_damage() {
    let mut d = Decoder::default();
    let good = frame(16, &[0x49, 1, 0, 0, 0, 0, 1, 0x80]);
    let mut bytes = alloc::vec![0xa5, 0xa5, 0x07, 0x00, 0xa5];
    bytes.extend(&good);
    let mut bad = good.clone();
    bad[8] ^= 0x40;
    bytes.extend(&bad);
    bytes.extend(&good);
    bytes.extend(&good);
    assert_eq!(feed(&mut d, &bytes).len(), 3);
    // Every possible byte after every other must be safe.
    for i in 0..200_000u32 {
        d.push((i.wrapping_mul(2_654_435_761) >> 13) as u8);
    }
    assert_eq!(feed(&mut d, &[&[0u8; 140][..], &good].concat()).len(), 1);
}

#[test]
fn starts_up_in_order_and_sends_gps_once() {
    let mut l = Link::default();
    assert_eq!(l.poll(0), None, "silent until the co-processor is heard");
    l.on_message(Message::Battery { millivolts: 4000, percent: 80 }, 10);
    assert_eq!(l.poll(10), Some(Command::AskMode));
    assert_eq!(l.poll(100), None);
    assert_eq!(l.poll(210), Some(Command::AskMode));
    l.on_message(Message::Mode(1), 220);
    assert_eq!(l.poll(220), Some(Command::PowerOn));
    l.on_message(Message::OnByHand, 230);
    assert_eq!(l.poll(231), Some(Command::GpsOn));
    assert!((232..60_000).all(|t| l.poll(t).is_none()));
}

#[test]
fn charger_keeps_it_dark_until_switched_on() {
    let mut l = Link::default();
    l.on_message(Message::Mode(1), 0);
    l.on_message(Message::OnByCharger, 5);
    assert_eq!((l.power, l.poll(10)), (Power::ChargingOnly, None));
    let click = Message::Button(Button::Left, Press::Click);
    assert!(told(&mut l, click, 20).is_none() && l.wakes(&click) && !l.wakes(&Message::Charging(true)));
    assert!((20..4000).all(|t| l.press(t).is_none()), "it only shows how full it is");
    l.on_message(Message::OnByHand, 5000);
    assert_eq!(l.poll(5001), Some(Command::GpsOn));
    // Still holding the button that switched it on.
    assert_eq!(told(&mut l, Message::Button(Button::Power, Press::Held), 5300), None);
    assert_eq!(told(&mut l, Message::Button(Button::Power, Press::Released), 5600), None);
    assert!(told(&mut l, Message::Button(Button::Power, Press::Held), 20_000).is_some());
}

#[test]
fn switched_off_at_the_charger_it_only_charges() {
    // As a rule it starts anew. If it is only told so, it stops asking for the power to be taken away.
    let mut l = Link::default();
    l.on_message(Message::Mode(1), 0);
    l.on_message(Message::OnByHand, 5);
    l.switch_off(10_000);
    assert_eq!(l.poll(10_000), Some(Command::PowerOff));
    l.on_message(Message::OnByHand, 10_100);
    l.on_message(Message::Light(5), 10_200);
    assert_eq!(l.power, Power::SwitchingOff);
    l.on_message(Message::OnByCharger, 10_300);
    assert!(l.power == Power::ChargingOnly && (10_300..60_000).all(|t| l.poll(t).is_none()));
}

#[test]
fn unplugged_it_does_not_run_down_in_the_dark() {
    let charge = |charging: bool, percents: &[u8]| {
        let mut l = Link::default();
        l.on_message(Message::Mode(1), 0);
        l.on_message(Message::OnByCharger, 5);
        l.on_message(Message::Charging(charging), 10);
        for p in percents {
            l.on_message(Message::Battery { millivolts: 3900, percent: *p }, 20);
        }
        l.power
    };
    // Full, or resting because it is warm: the gauge may waver by one percent.
    assert_eq!(charge(false, &[99, 100, 99, 100, 99]), Power::ChargingOnly);
    assert_eq!(charge(false, &[60, 61, 60]), Power::ChargingOnly);
    // A weak charger that gives less than the unit takes is still one.
    assert_eq!(charge(true, &[60, 59, 58, 57]), Power::ChargingOnly);
    assert_eq!(charge(false, &[60, 61, 60, 59]), Power::SwitchingOff);
}

#[test]
fn updater_mode_silences_everything_and_off_repeats() {
    let mut l = Link::default();
    l.on_message(Message::Mode(0), 0);
    l.switch_off(1);
    assert!((0..100_000).step_by(50).all(|t| l.poll(t).is_none()));
    let mut l = Link::default();
    l.switch_off(0);
    let n = (0..6000).filter(|&t| l.poll(t) == Some(Command::PowerOff)).count();
    assert_eq!(n, 4);
}
