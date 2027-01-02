use super::*;
use crate::icons::Size;
use crate::iphone::{Post, Pretend, CALENDAR, MAIL, WECHAT, WHATSAPP};
use crate::net::{Config, NetEvent};
use crate::nmea::Fix;
use crate::route::{Cue, Route, Turn};
use crate::setup::{Action, Opt};
use crate::ui::tests::{choose, requests, stored, tap, tile};
use alloc::{collections::BTreeSet, vec};

/// The unit and an iPhone, second by second.
struct Both {
    a: App<'static>,
    phone: Pretend,
    t: u32,
    saved: Option<Config>,
    /// Letters that were asked for.
    asked: Vec<String>,
}
impl Both {
    fn new() -> Both {
        let mut a = App::new(vec![], None);
        a.on_net(NetEvent::Storage(Some(stored())), 0);
        a.on_net(NetEvent::Unfinished(None), 0);
        requests(&mut a);
        let mut phone = Pretend::default();
        phone.silent = true;
        Both { a, phone, t: 1, saved: None, asked: vec![] }
    }
    fn paired() -> Both {
        let mut b = Both::new();
        b.a.trust_phone(Pretend::known());
        assert!(b.run(3).is_empty());
        b
    }
    fn now(&self) -> u32 {
        self.t * 1000
    }
    /// Lets so many seconds pass, and tells what could be heard.
    fn run(&mut self, seconds: u32) -> Vec<Sound> {
        let mut heard = vec![];
        for _ in 0..seconds {
            self.t += 1;
            let now = self.now();
            for e in self.phone.step(&self.a.wanted_phone()) {
                self.a.on_phone(e, now);
            }
            self.a.tick(now);
            self.a.check().unwrap();
            heard.extend(self.serve());
        }
        heard
    }
    fn serve(&mut self) -> Vec<Sound> {
        let mut heard = vec![];
        for r in requests(&mut self.a) {
            match r {
                Request::PhoneAnswer(same) => self.phone.answer(same),
                Request::PhoneCall { uid, answer } => self.phone.act(uid, answer),
                Request::PhoneKey(k) => self.phone.key(k),
                Request::Play(s) => heard.push(s),
                Request::Save(c) => self.saved = Some(*c),
                Request::Letters(s) => self.asked = s.0,
                _ => {}
            }
        }
        heard
    }
    /// What is in the strip, if it is on the screen.
    fn strip(&self) -> Option<(Icon, String, String)> {
        let a = self.a.alert.as_ref().filter(|x| x.phone.is_some() && self.a.alert_shown())?;
        Some((a.icon, a.title.clone(), if a.rings() { a.line.clone() } else { a.lines.join(" ") }))
    }
    fn labels(&self) -> String {
        self.a.rows(&Page::Phone).iter().map(|r| r.label.clone() + "\n").collect()
    }
}
fn strip(icon: Icon, title: &str, text: &str) -> Option<(Icon, String, String)> {
    Some((icon, title.into(), text.into()))
}
fn click(b: &mut Both, which: Button) {
    let now = b.now();
    b.a.on_button(which, Press::Click, now + 500);
}

#[test]
fn what_is_remembered_comes_back_and_is_never_printed() {
    let mut k = Pretend::known();
    for _ in 0..2 {
        let d = k.encode();
        assert_eq!(Known::decode(&d).as_ref(), Some(&k));
        assert!((0..d.len()).all(|n| Known::decode(&d[..n]).is_none()));
        assert_eq!(Known::decode(&[&d[..], &[0]].concat()), None);
        k.apps = (0..MOST_APPS as u32).map(|app| PhoneApp { app, on: app % 2 == 0, name: "é".repeat(APP_NAME) }).collect();
    }
    let mut many = k.clone();
    many.apps.extend(k.apps.clone());
    assert_eq!(Known::decode(&many.encode()), Some(k.clone()));
    let mut unsupported = k.encode();
    for version in [Known::VERSION - 1, Known::VERSION + 1] {
        unsupported[0] = version;
        assert_eq!(Known::decode(&unsupported), None);
    }
    let task = Task { phone: Want::Keep(Pretend::bond(), Allowed::default()), ..Task::default() };
    let all = format!("{:?} {:?} {:?} {:?}", k, k.bond, task, PhoneEvent::Paired(Box::new(Pretend::bond())));
    assert!(!all.contains(['7', '8', '9', 'é']), "{all}");
}

#[test]
fn it_is_paired_once_the_rider_has_compared_the_numbers() {
    for touch in [true, false] {
        let mut b = Both::new();
        b.a.wifi = Wifi::Online("Home".into());
        b.a.open_page(Page::Phone);
        let now = b.now();
        choose(&mut b.a, "Pair iPhone", now);
        // Only now, and Wi-Fi leaves the antenna to it.
        assert!(b.a.wifi == Wifi::Off && b.a.wanted_phone() == Want::Pair);
        b.run(5);
        assert!(b.a.rows(&Page::PairPhone).iter().any(|r| r.value == "iPhone found") && b.a.phone.compare.is_none());
        assert_eq!(b.run(1), [Sound::Note]);
        // A finger that was on its way already is no answer.
        let (now, yes) = (b.now(), (RIGHT.0 + RIGHT.2 / 2, RIGHT.1 + RIGHT.3 / 2));
        tap(&mut b.a, yes.0, yes.1, now + 100);
        b.a.on_button(Button::Right, Press::Click, now + 300);
        assert!(b.a.phone.compare.is_some() && requests(&mut b.a).is_empty());
        if touch {
            tap(&mut b.a, yes.0, yes.1, now + 900);
        } else {
            b.a.on_button(Button::Right, Press::Click, now + 900);
        }
        assert!(b.a.phone.compare.is_none());
        b.serve();
        b.run(2);
        assert_eq!(b.a.phone.known, Some(Known { bond: Pretend::bond(), apps: vec![] }));
        assert!(matches!(b.a.pages.last().unwrap().page, Page::Phone) && b.a.message.as_ref().unwrap().0 == "iPhone paired");
        assert!(matches!(b.a.wanted_phone(), Want::Keep(k, w) if k == Pretend::bond() && w.calls && w.messages));
        // After a restart it is known without asking again.
        let c = b.saved.take().unwrap();
        let mut n = App::new(vec![], None);
        n.restore(c);
        assert!(n.phone.known == b.a.phone.known && matches!(n.wanted_phone(), Want::Keep(..)));
        b.run(3);
        assert!(b.labels().contains("Do not disturb") && b.a.phone_text() == "Connected");
    }
}

#[test]
fn a_no_or_no_answer_pairs_nobody() {
    for how in 0..5 {
        let mut b = Both::new();
        let now = b.now();
        b.a.open_page(Page::Phone);
        let button = b.a.rows(&Page::Phone).iter().position(|r| matches!(r.act, Act::PairPhone));
        b.a.pages.last_mut().unwrap().selected = button;
        b.a.pair_phone(now);
        b.run(6);
        let (now, no) = (b.now(), (LEFT.0 + LEFT.2 / 2, LEFT.1 + LEFT.3 / 2));
        assert!(b.a.phone.compare.is_some());
        match how {
            0 => tap(&mut b.a, no.0, no.1, now + 900),
            1 => b.a.on_button(Button::Left, Press::Click, now + 900),
            2 => b.a.on_button(Button::Power, Press::Click, now + 900),
            // Nobody looks at it.
            3 => drop(b.run(31)),
            // The iPhone says no.
            _ => b.a.on_phone(PhoneEvent::Failed(Why::Declined), now + 900),
        }
        let answer = requests(&mut b.a);
        assert!(how >= 3 || answer.contains(&Request::PhoneAnswer(false)), "{how}: {answer:?}");
        assert!(b.a.phone.compare.is_none() && b.a.phone.pairing.is_none() && !b.a.has_phone() && b.a.wanted_phone() == Want::Nothing, "{how}");
        assert!(matches!(b.a.pages.last().unwrap().page, Page::Phone) && b.labels().contains(if how == 3 { "no answer" } else { "was no" }), "{how}: {}", b.labels());
        // It says more now, but the mark is still on the button.
        let marked = b.a.pages.last().unwrap().selected;
        assert!(marked > button && matches!(b.a.rows(&Page::Phone)[marked.unwrap()].act, Act::PairPhone), "{how}: {button:?} {marked:?}");
    }
}

#[test]
fn it_can_be_found_only_while_its_page_is_open() {
    // Three minutes, and not longer.
    let mut b = Both::new();
    b.a.pair_phone(1000);
    (1..=180).for_each(|t| b.a.tick(1000 + t * 1000));
    assert!(b.a.wanted_phone() == Want::Pair && b.a.rows(&Page::PairPhone).iter().any(|r| r.label.contains("Not in the list?")));
    b.a.tick(182_000);
    assert!(b.a.wanted_phone() == Want::Nothing && b.a.pages.is_empty());
    // Left, or Wi-Fi wanted: then what comes too late is not wanted any more.
    for wifi in [false, true] {
        b.a.pair_phone(200_000);
        if wifi {
            b.a.wifi_switch();
        } else {
            b.a.back(false);
        }
        b.a.tick(201_000);
        assert!(b.a.wanted_phone() == Want::Nothing && b.a.phone.trouble.is_none());
        requests(&mut b.a);
        b.a.on_phone(PhoneEvent::Compare(123_456), 201_500);
        assert!(b.a.phone.compare.is_none() && requests(&mut b.a) == [Request::PhoneAnswer(false)]);
        b.a.on_phone(PhoneEvent::Paired(Box::new(Pretend::bond())), 202_000);
        assert!(!b.a.has_phone());
        b.a.pages.clear();
        b.a.wifi = Wifi::Off;
    }
}

#[test]
fn a_message_comes_up_at_the_bottom_and_leaves_by_itself() {
    let mut b = Both::paired();
    assert_eq!(b.strip(), None, "what was there before is no news");
    b.phone.post(Post::message("Anna", "OK"));
    assert_eq!(b.run(1), [Sound::Note]);
    assert_eq!(b.strip(), strip(Icon::Message, "Anna", "OK"));
    let s = b.a.strip().unwrap();
    assert!(s.1 >= 270 && s.1 + s.3 <= 320, "{s:?}");
    b.run(MESSAGE_MS / 1000 - 1);
    assert!(b.strip().is_some());
    b.run(2);
    assert_eq!(b.strip(), None);
    // A long one takes three lines and ends with dots, and never covers the upper two thirds.
    b.run(10);
    b.phone.post(Post { app: MAIL, title: "Bike shop", subtitle: "Your new tyres", text: "They are here. We are open until six, and on Saturday until noon. Do not forget to bring the old wheel.", ..Post::default() });
    b.run(1);
    let (icon, title, text) = b.strip().unwrap();
    assert!(icon == Icon::Mail && title == "Bike shop" && text.starts_with("Your new tyres: They are here.") && text.ends_with('…'), "{text}");
    assert!(b.a.alert.as_ref().unwrap().lines.len() == STRIP_LINES && b.a.strip().unwrap().1 >= 220);
    // Read on the iPhone, it goes at once.
    b.run(10);
    let uid = b.phone.post(Post::message("Zoé", "Never mind")).unwrap();
    b.run(1);
    assert!(b.strip().is_some());
    b.phone.remove(uid);
    b.run(1);
    assert_eq!(b.strip(), None);
}

/// Whoever wants it gone presses anything. That does nothing else.
#[test]
fn any_button_and_any_touch_only_closes_it() {
    let mut b = Both::paired();
    for way in 0..4 {
        for page in [None, Some(Page::Settings)] {
            b.a.pages.clear();
            page.clone().into_iter().for_each(|p| b.a.open_page(p));
            let uid = b.phone.post(if way % 2 == 0 { Post::message("Anna", "OK") } else { Post::call("Mum") }).unwrap();
            b.run(1);
            assert!(b.strip().is_some(), "{way}");
            // A call that nothing can be done about from here.
            b.a.phone.call.iter_mut().for_each(|c| c.acts = false);
            b.a.make_room_for_way(b.now());
            let (at, scale, pages) = (b.a.at, b.a.mpp, b.a.pages.len());
            match way {
                3 => {
                    let (now, s) = (b.now(), b.a.strip().unwrap());
                    tap(&mut b.a, s.0 + s.2 / 2, s.1 + s.3 / 2, now + 500);
                }
                _ => click(&mut b, [Button::Left, Button::Power, Button::Right][way]),
            }
            assert!(b.strip().is_none() && (b.a.at, b.a.mpp, b.a.pages.len()) == (at, scale, pages), "{way}");
            // A call that goes on ringing on the iPhone does not come back.
            b.run(5);
            assert_eq!(b.strip(), None);
            b.phone.remove(uid);
            b.run(100);
        }
    }
}

#[test]
fn a_call_stays_as_long_as_it_rings() {
    let mut b = Both::paired();
    let uid = b.phone.post(Post::call("Mum")).unwrap();
    assert_eq!(b.run(1), [Sound::Ring]);
    assert_eq!(b.strip(), strip(Icon::Call, "Mum", "Incoming call"));
    assert!(b.run(30).is_empty(), "it rings once");
    assert!(b.strip().is_some());
    // A message waits until it is over. That it was missed is no news to somebody who saw it.
    b.phone.post(Post::message("Anna", "OK"));
    b.run(3);
    assert_eq!(b.strip().unwrap().0, Icon::Call);
    b.phone.remove(uid);
    b.phone.post(Post::missed("Mum"));
    b.run(1);
    assert_eq!(b.strip(), strip(Icon::Message, "Anna", "OK"));
    b.run(9);
    assert_eq!(b.strip(), None);
    // One that nobody could see ring: the unit was not there.
    b.run(100);
    b.phone.post(Post::missed("Ben"));
    b.run(1);
    assert_eq!(b.strip(), strip(Icon::Call, "Ben", "Missed call"));
    b.run(10);
    // It never says that it is over: the connection was lost, or the iPhone forgot.
    b.phone.post(Post::call("Unknown"));
    b.run(1);
    assert!(b.strip().is_some());
    b.phone.away = true;
    b.run(1);
    assert_eq!(b.strip(), None);
    b.phone.away = false;
    b.run(3);
    b.phone.post(Post::call(""));
    b.run(2);
    assert_eq!(b.strip(), strip(Icon::Call, "Incoming call", "Incoming call"));
    b.run(RING_MS / 1000);
    assert_eq!(b.strip(), None);
}

#[test]
fn a_call_is_answered_or_declined_from_the_unit() {
    let mid = |b: crate::faces::Box4| (b.0 + b.2 / 2, b.1 + b.3 / 2);
    for (answer, touch) in [(true, true), (false, true), (true, false), (false, false)] {
        let mut b = Both::paired();
        let uid = b.phone.post(Post::call("Mum")).unwrap();
        b.run(1);
        assert!(b.a.alert.as_ref().unwrap().acts && b.a.strip().unwrap().1 >= 220);
        let (now, at) = (b.now(), mid(if answer { ANSWER } else { DECLINE }));
        let press = |b: &mut Both, t| if touch {
            tap(&mut b.a, at.0, at.1, t);
        } else {
            b.a.on_button(if answer { Button::Right } else { Button::Left }, Press::Click, t);
        };
        // A press that was meant for the page below does nothing at all.
        let before = (b.a.at, b.a.mpp);
        press(&mut b, now + 200);
        assert!(b.strip().is_some() && requests(&mut b.a).is_empty() && (b.a.at, b.a.mpp) == before);
        press(&mut b, now + 900);
        assert!(b.strip().is_none() && (b.a.at, b.a.mpp) == before);
        b.serve();
        b.run(1);
        assert_eq!(b.phone.done(), [(uid, answer)]);
        assert_eq!(b.a.message.as_ref().unwrap().0, if answer { "Answered on your iPhone" } else { "Call declined" });
        // That it was missed is no news to somebody who has declined it.
        b.phone.post(Post::missed("Mum"));
        assert!(b.run(5).is_empty() && b.strip().is_none());
    }
    // The third button, or a finger on the name, only puts it away: it goes on ringing there.
    for touch in [true, false] {
        let mut b = Both::paired();
        b.phone.post(Post::call("Mum"));
        b.run(2);
        if touch {
            let (now, s) = (b.now(), b.a.strip().unwrap());
            tap(&mut b.a, s.0 + 100, s.1 + 20, now + 100);
        } else {
            click(&mut b, Button::Power);
        }
        assert!(b.strip().is_none() && !b.a.control && requests(&mut b.a).is_empty());
        b.run(5);
        assert!(b.strip().is_none() && b.phone.done().is_empty());
    }
    // The iPhone cannot do it.
    let mut b = Both::paired();
    b.a.on_phone(PhoneEvent::News(News::Acted { answer: true, well: false }), 5000);
    assert_eq!(b.a.message.as_ref().unwrap().0, "Please use your iPhone");
}

#[test]
fn the_music_of_the_iphone_has_a_page_and_buttons() {
    use crate::music::Key;
    let mut b = Both::paired();
    let keys = |b: &Both| b.a.rows(&Page::Music).into_iter().map(|r| r.label).collect::<Vec<_>>();
    let shows = |b: &Both| b.a.phone.music.as_ref().map(|m| (b.a.playing(m), m.playing, m.volume));
    let words = |t: &str, by: &str, playing, volume| Some(((String::from(t), String::from(by)), playing, Some(volume)));
    assert_eq!((keys(&b), shows(&b)), (vec!["Play".into(), "Next track".into(), "Previous track".into(), "Louder".into(), "Quieter".into()], words("Morning on the pass", "The Lanterns", false, 50)));
    let now = b.now();
    b.a.open_control(now);
    tile(&mut b.a, crate::control::Item::Music, now + 100);
    choose(&mut b.a, "Play", now + 1000);
    assert!(b.a.phone.pressed.is_some_and(|p| p.0 == Key::Play), "it can be seen at once");
    b.serve();
    b.run(3);
    assert!(keys(&b)[0] == "Pause" && b.a.phone.pressed.is_none());
    choose(&mut b.a, "Next track", now + 4000);
    choose(&mut b.a, "Louder", now + 5000);
    b.serve();
    b.run(1);
    assert_eq!(shows(&b), words("Zürich by night", "Café Sonata", true, 56));
    // The same with the buttons of the unit: left goes from key to key, right presses.
    assert!(matches!(b.a.pages.last().unwrap().page, Page::Music), "it stays for the next one");
    for which in [Button::Left, Button::Right, Button::Left, Button::Left, Button::Left, Button::Right] {
        click(&mut b, which);
    }
    b.serve();
    b.run(1);
    assert_eq!(shows(&b), words("Zürich by night", "Café Sonata", false, 63));
    // Letters that the unit does not have.
    b.a.act(Action::NextTrack, now + 4000);
    b.a.act(Action::PlayMusic, now + 4000);
    b.serve();
    b.run(1);
    assert_eq!(shows(&b), words("Unknown title", "", true, 63));
    // Do not disturb is about people. The music goes on.
    b.a.pages.clear();
    b.a.act(Action::Quiet, now + 5000);
    b.a.act(Action::PlayMusic, now + 5000);
    b.serve();
    b.run(2);
    assert!(!b.a.phone.music.as_ref().unwrap().playing);
    // The app is closed: no key does anything, and it says so.
    b.phone.player.close();
    b.run(1);
    assert_eq!(shows(&b).unwrap().0, ("Not playing".into(), String::new()));
    b.a.act(Action::PlayMusic, now + 9000);
    assert!(b.a.message.as_ref().unwrap().0 == "Not possible just now" && requests(&mut b.a).is_empty());
    // The iPhone is somewhere else; and what comes too late is not shown.
    b.phone.away = true;
    b.run(1);
    assert_eq!(keys(&b), ["Your iPhone is not connected."]);
    b.a.on_phone(PhoneEvent::Music(Some(Box::default())), now + 9100);
    b.a.act(Action::PlayMusic, now + 9200);
    assert!(b.a.phone.music.is_none() && b.a.message.as_ref().unwrap().0 == "iPhone not connected" && requests(&mut b.a).is_empty());
    let mut a = App::new(vec![], None);
    for x in [Action::Music, Action::PlayMusic, Action::NextTrack] {
        a.message = None;
        a.act(x, 0);
        assert!(a.pages.is_empty() && a.message.as_ref().unwrap().0 == "No iPhone paired");
    }
    assert!(Key::ALL.iter().all(|k| Music::default().can(*k)));
}

/// The line goes on once a second while it plays, and only where it can be seen.
#[test]
fn the_player_moves_on_by_itself() {
    let mut b = Both::paired();
    let mut px = vec![0; crate::SCREEN_W * crate::SCREEN_H];
    let mut pictures = |b: &mut Both| {
        let mut n = 0;
        let from = b.now();
        for t in (100..5000).step_by(100) {
            b.a.tick(from + t);
            if b.a.dirty {
                n += 1;
                b.a.draw(&mut Canvas::new(&mut px, crate::SCREEN_W, crate::SCREEN_H), from + t);
            }
        }
        b.t += 5;
        n
    };
    b.a.open_page(Page::Music);
    pictures(&mut b);
    assert_eq!(pictures(&mut b), 0, "it does not play");
    b.phone.key(crate::music::Key::Play);
    b.run(1);
    pictures(&mut b);
    assert!((4..=6).contains(&pictures(&mut b)));
    b.a.pages.clear();
    pictures(&mut b);
    assert!(pictures(&mut b) <= 1, "nobody sees it");
}

/// It can be one of the pages for riding, and its keys are where they are drawn, whatever else is on the screen.
#[test]
fn the_music_can_be_a_page_of_its_own() {
    use crate::figures::Figure;
    let mut b = Both::paired();
    b.a.set_opt(Opt::Record, 1);
    b.a.open_page(Page::AddPage);
    let now = b.now();
    choose(&mut b.a, "Music", now);
    let i = b.a.find_page(Figure::MusicView).unwrap();
    b.a.pages.clear();
    b.a.go_to(i);
    let mut px = vec![0; crate::SCREEN_W * crate::SCREEN_H];
    // The middle of the round key, as it is on the screen: where it is red for a while in every direction.
    let mut play = |b: &mut Both| {
        let now = b.now();
        b.a.draw(&mut Canvas::new(&mut px, crate::SCREEN_W, crate::SCREEN_H), now);
        let red = |x: usize, y: usize| px[y * crate::SCREEN_W + x] == b.a.theme().card_accent;
        let round = |(x, y): (usize, usize)| (14..19).all(|d| red(x - d, y) && red(x + d, y) && red(x, y - d) && red(x, y + d));
        let all: Vec<_> = (100..300).flat_map(|y| (20..220).map(move |x| (x, y))).filter(|p| round(*p)).collect();
        let mid = |f: fn(&(usize, usize)) -> usize| (all.iter().map(f).sum::<usize>() / all.len()) as i32;
        (mid(|p| p.0), mid(|p| p.1))
    };
    let on = |b: &Both| b.a.phone.music.as_ref().unwrap().playing;
    for (turn, wait) in [false, true].into_iter().zip([1, 2]) {
        // The strip of a message covers the lowest row: the keys move up.
        if turn {
            b.phone.post(Post::message("Anna", "OK"));
            b.run(1);
            assert!(b.strip().is_some());
        }
        let (at, now, was) = (play(&mut b), b.now(), on(&b));
        tap(&mut b.a, at.0, at.1, now + 300);
        b.serve();
        b.run(wait);
        assert!(on(&b) != was && b.a.pages.is_empty(), "{at:?}");
    }
    b.run(20);
    // Beside the keys the page with all of them opens; without an iPhone the one where it is paired.
    let v = b.a.cells();
    let view = b.a.cell_box(&v, &v.all()[v.find(Figure::MusicView).unwrap()]);
    let now = b.now();
    tap(&mut b.a, view.0 + 30, view.1 + 14, now + 300);
    assert!(matches!(b.a.pages.last().unwrap().page, Page::Music));
    b.a.pages.clear();
    b.a.forget_phone();
    b.a.pages.clear();
    tap(&mut b.a, view.0 + 30, view.1 + 100, now + 2000);
    assert!(matches!(b.a.pages.last().unwrap().page, Page::Phone));
}

#[test]
fn do_not_disturb_means_nothing_at_all() {
    let mut b = Both::paired();
    let now = b.now();
    b.a.open_control(now);
    tile(&mut b.a, crate::control::Item::Quiet, now + 100);
    assert!(b.a.control && b.a.settings.on(Setting::Quiet), "it stays in view");
    b.a.close_control();
    // The iPhone is not even asked.
    assert!(matches!(b.a.wanted_phone(), Want::Keep(_, w) if w == Allowed::default()));
    b.phone.post(Post::call("Mum"));
    b.phone.post(Post::message("Anna", "OK"));
    assert!(b.run(5).is_empty());
    assert!(b.strip().is_none() && b.a.phone_text() == "Do not disturb");
    // Switched on while something is there, that goes.
    b.a.act(Action::Quiet, 100_000);
    assert_eq!(b.a.message.as_ref().unwrap().0, "Do not disturb: off");
    b.phone.post(Post::message("Anna", "Hello?"));
    b.run(1);
    assert!(b.strip().is_some());
    b.a.act(Action::Quiet, 101_000);
    b.run(1);
    assert!(b.strip().is_none() && b.a.phone.waiting.is_empty());
    // It is kept, but it is about this iPhone: the next one starts afresh.
    b.run(5);
    assert!(b.saved.as_ref().is_some_and(|c| c.settings & 1 << Setting::Quiet as u32 != 0));
    b.a.open_page(Page::Phone);
    let now = b.now();
    choose(&mut b.a, "Forget iPhone", now);
    choose(&mut b.a, "Forget iPhone", now + 9000);
    b.serve();
    assert!(!b.a.has_phone() && !b.a.settings.on(Setting::Quiet) && b.a.wanted_phone() == Want::Nothing);
    assert!(b.saved.as_ref().is_some_and(|c| c.phone.is_none()));
    // Without an iPhone the switch leads to where one is paired.
    b.a.pages.clear();
    b.a.open_control(200_000);
    tile(&mut b.a, crate::control::Item::Quiet, 200_100);
    assert!(matches!(b.a.pages.last().unwrap().page, Page::Phone) && !b.a.settings.on(Setting::Quiet));
    b.a.act(Action::Quiet, 201_000);
    assert_eq!(b.a.message.as_ref().unwrap().0, "No iPhone paired");
}

#[test]
fn only_what_is_switched_on_is_shown_and_heard() {
    let mut b = Both::paired();
    for (s, p) in [(Setting::Calls, Post::call("Mum")), (Setting::Calls, Post::missed("Mum")), (Setting::Messages, Post::message("Anna", "OK"))] {
        b.a.toggle(s);
        b.run(1);
        b.phone.post(p);
        assert!(b.run(3).is_empty() && b.strip().is_none(), "{s:?}");
        b.a.toggle(s);
        b.run(100);
    }
    // Without a sound: all of them, or one that the iPhone did not play either.
    b.a.toggle(Setting::PhoneSound);
    b.phone.post(Post::message("Anna", "OK"));
    assert!(b.run(1).is_empty() && b.strip().is_some());
    b.a.toggle(Setting::PhoneSound);
    b.run(20);
    b.phone.post(Post { quiet: true, ..Post::message("Anna", "OK") });
    assert!(b.run(1).is_empty() && b.strip().is_some());
    // Several one after the other make one sound.
    b.run(20);
    let heard: Vec<_> = (0..4).flat_map(|i| {
        b.phone.post(Post::message("Club", if i % 2 == 0 { "Yes" } else { "No" }));
        b.run(2)
    }).collect();
    assert_eq!(heard, [Sound::Note]);
}

#[test]
fn the_latest_wait_and_old_ones_are_no_news() {
    let mut b = Both::paired();
    for i in 0..6 {
        b.phone.post(Post::message("Anna", ["1", "2", "3", "4", "5", "6"][i]));
    }
    b.run(1);
    let mut seen = vec![];
    for _ in 0..60 {
        seen.extend(b.strip().map(|s| s.2));
        b.run(1);
    }
    seen.dedup();
    assert_eq!(seen, ["1", "4", "5", "6"], "the first one is on the screen already");
    // While the unit asks whether to switch off there is no place for it; two minutes later it is no news.
    for (wait, still) in [(60, true), (125, false)] {
        b.a.ask_to_leave(b.now(), false);
        b.phone.post(Post::message("Anna", "Hello"));
        b.run(1);
        assert!(b.strip().is_none() && b.a.phone.waiting.len() == 1);
        for _ in 0..wait {
            b.a.ask_to_leave(b.now(), false);
            b.run(1);
        }
        b.a.leaving = None;
        b.run(1);
        assert_eq!(b.strip().is_some(), still);
        b.run(20);
    }
}

#[test]
fn it_comes_over_menus_but_not_over_a_keyboard() {
    let mut b = Both::paired();
    for page in [Page::Settings, Page::Phone, Page::Maps] {
        b.a.open_page(page);
        b.phone.post(Post::message("Anna", "OK"));
        b.run(1);
        assert!(b.strip().is_some());
        b.run(20);
    }
    b.a.pages.clear();
    let now = b.now();
    b.a.open_control(now);
    b.phone.post(Post::message("Anna", "OK"));
    b.run(1);
    assert!(b.a.control && b.strip().is_some());
    b.run(10);
    b.a.close_control();
    // There it takes the place of the title for a moment.
    b.a.open_page(Page::Find(Box::new(crate::keyboard::Keyboard::search())));
    b.phone.post(Post::message("Anna", "OK"));
    b.run(1);
    assert!(b.a.alert.is_none() && b.a.message.as_ref().unwrap().0 == "Anna: OK");
    let uid = b.phone.post(Post::call("Mum")).unwrap();
    b.run(1);
    assert!(b.a.alert.is_none() && b.a.message.as_ref().unwrap().0 == "Mum is calling");
    // Still ringing once the keyboard is closed.
    b.a.pages.clear();
    b.run(1);
    assert_eq!(b.strip().unwrap().0, Icon::Call);
    b.phone.remove(uid);
    b.run(1);
    assert_eq!(b.strip(), None);
}

/// Two hundred metres before a turn nobody wants to read what somebody had for lunch.
#[test]
fn a_turn_comes_before_a_message() {
    let mut pts: Vec<_> = (0..100).map(|i| crate::geo::Pt::from_lat_lon(45.0 + i as f64 * 1e-4, 6.0)).collect();
    pts.extend((1..100).map(|i| crate::geo::Pt::from_lat_lon(45.0099, 6.0 + i as f64 * 1e-4)));
    let cue = |point, turn| Cue { point, turn, exit: 0, road: "Main street".into() };
    let r = Route::new("R".into(), pts.clone(), vec![], vec![cue(99, Turn::Right), cue(198, Turn::Arrive)]);
    for calls in [false, true] {
        let mut b = Both::paired();
        b.a.nav = Some(crate::nav::Navigator::new(r.clone()));
        b.a.set_opt(Opt::Record, 1);
        let (mut posted, mut waited, mut after) = (false, 0, None);
        for (i, p) in pts.iter().enumerate().take(150) {
            let now = b.now();
            b.a.on_fix(Fix { pos: Some(*p), speed_mps: 11.0, course: Some(if i < 99 { 0.0 } else { 90.0 }), ..Fix::default() }, now);
            b.run(1);
            if b.a.way_comes_first(b.now()) {
                if !posted {
                    b.phone.post(if calls { Post::call("Mum") } else { Post::message("Anna", "OK") });
                    posted = true;
                } else {
                    // Somebody who calls cannot wait: the strip is small, and the turn is above it.
                    assert_eq!(b.strip().is_some(), calls, "point {i}");
                    assert!(b.a.alert.as_ref().is_none_or(|a| !a.acts), "the buttons for it take the place of the turn");
                    waited += 1;
                }
            } else if posted && after.is_none() {
                after = b.strip().map(|_| i);
            }
        }
        assert!(!calls || b.a.alert.as_ref().is_some_and(|a| a.acts), "they come once the turn is behind");
        assert!(waited > 2 && after.is_some_and(|i| (97..115).contains(&i)), "{waited} seconds, shown at point {after:?}");
    }
}

/// Nor does anybody answer a call while a bend takes strong brakes.
#[test]
fn a_sharp_bend_comes_before_a_call() {
    use crate::guide::tests::{at, by_itself, drawn};
    let mut b = Both::paired();
    b.a = by_itself(b.a);
    b.a.nav = Some(crate::nav::Navigator::new(drawn(&[(0.0, 0.0), (0.0, 600.0), (20.0, 600.0), (20.0, 0.0)])));
    let mut late = 0;
    for i in 0..42 {
        let now = b.now();
        b.a.on_fix(Fix { pos: Some(at(0.0, i as f32 * 14.0)), speed_mps: 14.0, course: Some(0.0), ..Fix::default() }, now);
        if i == 25 {
            b.phone.post(Post::call("Mum"));
        }
        b.run(1);
        let brakes = b.a.bend.is_some_and(|w| w.late);
        if i > 25 {
            assert_eq!(b.a.alert.as_ref().map(|a| a.acts), Some(!brakes), "at {} m", i * 14);
        }
        late += u32::from(brakes);
    }
    assert!(late >= 2, "{late}");
}

#[test]
fn letters_the_unit_does_not_have_are_left_out() {
    let a = App::new(vec![], None);
    for (from, to) in [("OK 👍", "OK"), ("👍👍", ""), ("你到了吗？", ""), ("我们3点见", ""), ("Café Zürich – 8 °C", "Café Zürich – 8 °C"), ("Привет", ""), ("  a   b  ", "a b"), ("", "")] {
        assert_eq!(a.readable(from), to, "{from}");
    }
    // A unit that speaks Chinese has some signs. One that is missing may be the "not" of a sentence.
    let mut a = App::new(vec![], None);
    a.speaks(4);
    for (from, to) in [("你到了吗？", "你到了吗？"), ("你吃饭了吗？", ""), ("OK 👍", "OK")] {
        assert_eq!(a.readable(from), to, "{from}");
    }
    crate::lang::speak(0);
    let mut b = Both::paired();
    b.phone.post(Post::message("李雷", "你吃饭了吗？"));
    b.run(1);
    assert_eq!(b.strip(), strip(Icon::Message, "Message", "New message"));
    b.run(10);
    b.phone.post(Post { app: WECHAT, title: "李雷", text: "OK!", ..Post::default() });
    b.run(1);
    assert_eq!(b.strip(), strip(Icon::WeChat, "WeChat", "OK!"));
}

/// Draws what was asked for, as far as the two tiny fonts have it.
fn drawn(b: &mut Both) -> NetEvent {
    struct Mem(Vec<u8>);
    impl crate::map::ReadAt for Mem {
        fn read_at(&self, at: u32, buf: &mut [u8]) -> bool {
            self.0.get(at as usize..at as usize + buf.len()).map(|d| buf.copy_from_slice(d)).is_some()
        }
    }
    let mut fonts = crate::letters::sample::fonts().map(|d| crate::letters::FontFile::open(Box::new(Mem(d.clone())), d.len() as u32).unwrap());
    let all = core::mem::take(&mut b.asked).into_iter().map(|g| {
        let p = fonts.iter_mut().find_map(|f| f.draw(&g));
        (g, p)
    });
    NetEvent::Letters(Drawn(all.collect()))
}

#[test]
fn letters_from_the_storage_chip_are_waited_for_but_not_for_long() {
    let mut b = Both::paired();
    b.a.fonts = crate::font::Fonts::load();
    let mut here = stored();
    here.letters = [true; 2];
    let now = b.now();
    b.a.on_net(NetEvent::Storage(Some(here)), now);
    b.serve();
    assert_eq!(b.asked, ["Morning", "x"][..0], "all that is on the screen can be shown");
    b.phone.post(Post::message("一口", "丶一 😀 OK"));
    assert_eq!(b.run(1), [Sound::Note], "it is heard at once");
    assert!(b.strip().is_none() && b.asked == ["一", "口", "丶", "😀"], "{:?}", b.asked);
    let (d, now) = (drawn(&mut b), b.now());
    b.a.on_net(d, now + 200);
    assert_eq!(b.strip(), strip(Icon::Message, "一口", "丶一 😀 OK"));
    b.a.check().unwrap();
    b.run(12);
    // The same letters again: nobody has to be asked, and it comes at once.
    b.phone.post(Post::message("口", "一"));
    b.run(1);
    assert!(b.asked.is_empty() && b.strip() == strip(Icon::Message, "口", "一"));
    b.run(12);
    // One that no file has is not asked for twice, and the rest is shown without it.
    b.phone.post(Post::message("二口一", "丶"));
    b.run(1);
    let (d, now) = (drawn(&mut b), b.now());
    b.a.on_net(d, now + 200);
    assert_eq!(b.strip(), strip(Icon::Message, "口一", "丶"));
    b.run(12);
    // The chip has something else to do. It goes on without them; when they come after all, they take their place.
    b.a.on_net(NetEvent::Storage(Some(stored())), 0);
    let mut again = stored();
    again.letters = [true, false];
    b.a.on_net(NetEvent::Storage(Some(again)), 0);
    b.phone.post(Post::message("一", "口口"));
    b.run(2);
    assert!(b.strip().is_none());
    b.run(1);
    assert_eq!(b.strip(), strip(Icon::Message, "Message", "New message"));
    let (d, now) = (drawn(&mut b), b.now());
    b.a.on_net(d, now + 200);
    assert_eq!(b.strip(), strip(Icon::Message, "一", "口口"));
    b.run(12);
    // Somebody calls, and a title.
    b.a.on_net(NetEvent::Storage(Some(stored())), 0);
    let mut again = stored();
    again.letters = [true; 2];
    b.a.on_net(NetEvent::Storage(Some(again)), 0);
    b.phone.post(Post::call("口一"));
    b.run(3);
    assert_eq!(b.strip(), strip(Icon::Call, "Incoming call", "Incoming call"));
    let (d, now) = (drawn(&mut b), b.now());
    b.a.on_net(d, now + 200);
    assert_eq!(b.strip(), strip(Icon::Call, "口一", "Incoming call"));
    assert!(b.a.alert.as_ref().unwrap().acts, "it can still be answered");
    let m = Music { title: "丶口".into(), artist: "一".into(), ..Music::default() };
    b.a.on_phone(PhoneEvent::Music(Some(Box::new(m.clone()))), now + 300);
    b.serve();
    assert_eq!((b.a.playing(&m), b.asked.clone()), (("…".into(), "一".into()), vec!["丶".into()]));
    let d = drawn(&mut b);
    b.a.on_net(d, now + 400);
    assert_eq!(b.a.playing(&m), ("丶口".into(), "一".into()));
    // Above a keyboard there are only the unit's own letters, and in the list of apps, too.
    b.a.phone.hush();
    b.a.alert = None;
    b.a.open_page(Page::Find(Box::new(crate::keyboard::Keyboard::search())));
    b.phone.post(Post::message("一", "OK 口"));
    b.run(1);
    assert_eq!(b.a.message.as_ref().unwrap().0, "Message: OK");
    b.a.new_app(5, "口 App");
    assert_eq!(b.a.phone.known.as_ref().unwrap().apps.last().unwrap().name, "App");
    // The files are deleted: nothing is asked for any more.
    b.a.pages.clear();
    b.a.on_net(NetEvent::Storage(Some(stored())), 0);
    b.asked.clear();
    b.phone.post(Post::message("一", "口"));
    b.run(1);
    assert!(b.asked.is_empty() && b.strip() == strip(Icon::Message, "Message", "New message"));
}

#[test]
fn the_files_with_letters_are_fetched_from_their_page() {
    let mut a = App::new(vec![], None);
    a.on_net(NetEvent::Storage(Some(stored())), 0);
    a.trust_phone(Pretend::known());
    requests(&mut a);
    a.open_page(Page::Phone);
    choose(&mut a, "More letters", 0);
    let labels = |a: &App| a.rows(&Page::Letters(For::Messages)).iter().map(|r| format!("{}{}\n", r.label, r.value)).collect::<String>();
    assert!(labels(&a).contains("Chinese, Japanese, Korean: 16.4 MB") && labels(&a).contains("Download27.1 MB") && !labels(&a).contains("Delete"));
    choose(&mut a, "Download", 1000);
    assert!(requests(&mut a).is_empty(), "not without Wi-Fi");
    a.wifi = Wifi::Online("Home".into());
    choose(&mut a, "Download", 2000);
    assert_eq!(requests(&mut a), [Request::GetLetters(2)]);
    a.on_net(NetEvent::Progress { done: 13_540, total: 27_081, bytes: 13_540_000 }, 3000);
    assert!(labels(&a).contains("49%") && a.letters_text() == "49%");
    choose(&mut a, "Stop download", 4000);
    a.on_net(NetEvent::Finished(Err("Stopped".into())), 4100);
    assert!(requests(&mut a) == [Request::StopDownload, Request::LookAtStorage] && a.progress.is_none() && a.auxiliary.is_none());
    choose(&mut a, "Download", 5000);
    a.on_net(NetEvent::Finished(Ok("Letters and emoji are here".into())), 6000);
    let mut s = stored();
    s.letters = [true; 2];
    a.on_net(NetEvent::Storage(Some(s)), 6100);
    requests(&mut a);
    assert!(labels(&a).contains("Emoji: Downloaded") && !a.rows(&Page::Letters(For::Messages)).iter().any(|r| r.label == "Download") && a.letters_text() == "Downloaded");
    choose(&mut a, "Delete letters", 7000);
    assert_eq!(requests(&mut a), [Request::DeleteLetters]);
}

/// Chinese is chosen: the unit asks for the download, goes on in its language, and changes by itself when all is there.
#[test]
fn chinese_waits_for_its_characters() {
    use crate::hanzi::Hanzi;
    use crate::setup::Opt;
    let page = |a: &App| a.pages.last().map(|o| o.page.clone());
    let asks = |a: &App| matches!(page(a), Some(Page::Letters(For::Screens)));
    let labels = |a: &App| a.rows(&Page::Letters(For::Screens)).iter().map(|r| format!("{}{}\n", r.label, r.value)).collect::<String>();
    let with = |letters| {
        let mut s = stored();
        s.letters = letters;
        NetEvent::Storage(Some(s))
    };
    let start = |letters| {
        let mut a = App::new(vec![], None);
        a.on_net(with(letters), 0);
        a.set_opt(Opt::Language, 1);
        a.wifi = Wifi::Online("Home".into());
        requests(&mut a);
        a.open_page(Page::Choice(Opt::Language));
        a
    };
    let mut a = start([false; 2]);
    choose(&mut a, "Chinesisch", 0);
    assert!(asks(&a) && labels(&a).contains("Laden16,4 MB") && !labels(&a).contains("Korean") && a.opt(Opt::Language) == 1 && crate::lang::code() == "de", "{}", labels(&a));
    assert!(requests(&mut a).is_empty(), "nothing is fetched without a question");
    // Somebody who changes their mind has lost nothing, also if the letters come later for messages.
    a.back(false);
    a.on_net(with([true; 2]), 100);
    assert!(requests(&mut a).is_empty() && a.opt(Opt::Language) == 1);

    // The connection breaks; then it works.
    let mut a = start([false; 2]);
    choose(&mut a, "Chinesisch", 0);
    choose(&mut a, "Laden", 1000);
    assert_eq!(requests(&mut a), [Request::GetLetters(1)]);
    a.on_net(NetEvent::Finished(Err("Connection lost".into())), 2000);
    assert!(asks(&a) && !a.chinese_next && crate::lang::code() == "de");
    requests(&mut a);
    choose(&mut a, "Laden", 3000);
    a.on_net(NetEvent::Progress { done: 8200, total: 16_437, bytes: 8_200_000 }, 3500);
    assert!(labels(&a).contains("49\u{a0}%"), "{}", labels(&a));
    a.on_net(NetEvent::Finished(Ok("Letters downloaded".into())), 4000);
    requests(&mut a);
    a.on_net(with([true, false]), 4100);
    assert!(requests(&mut a) == [Request::Hanzi] && asks(&a) && labels(&a).contains("gleich bereit") && crate::lang::code() == "de");
    a.on_net(NetEvent::Hanzi(Hanzi::boxes()), 9000);
    assert!(a.pages.is_empty() && a.opt(Opt::Language) == 4 && crate::lang::code() == "zh" && a.fonts.text.has('设'));
    assert!(a.config().setup.options.get(Opt::Language) == 4, "and it is kept");
    // They cannot be deleted under its feet.
    a.on_net(with([true; 2]), 9500);
    let rows = a.rows(&Page::Letters(For::Messages));
    assert!(!rows.iter().any(|r| matches!(r.act, Act::DeleteLetters)));
    // Another language needs none, and gives the memory back.
    a.open_page(Page::Choice(Opt::Language));
    a.arrange(Act::Choose(Opt::Language, 2), 10_000);
    assert!(crate::lang::code() == "fr" && !a.fonts.writes_chinese() && a.pages.is_empty());
    assert!(a.rows(&Page::Letters(For::Messages)).iter().any(|r| matches!(r.act, Act::DeleteLetters)));

    // By the buttons alone. Held, the left one goes back: from the first to the last, which is Chinese.
    let mut a = start([true; 2]);
    a.set_opt(Opt::Language, 0);
    a.pages.clear();
    a.open_page(Page::Choice(Opt::Language));
    a.on_button(Button::Left, Press::Held, 1000);
    a.on_button(Button::Right, Press::Click, 2000);
    assert!(asks(&a) && requests(&mut a) == [Request::Hanzi]);
    a.on_net(NetEvent::Hanzi(Hanzi::boxes()), 2300);
    assert!(a.pages.is_empty() && crate::lang::code() == "zh");

    // Whoever has the letters for messages already is not asked for anything.
    let mut a = start([true; 2]);
    requests(&mut a);
    a.arrange(Act::Choose(Opt::Language, 4), 0);
    assert!(requests(&mut a) == [Request::Hanzi] && asks(&a));
    // A file that cannot be read: it says so and stays as it was.
    a.on_net(NetEvent::Hanzi(None), 500);
    assert!(a.opt(Opt::Language) == 1 && crate::lang::code() == "de" && a.message.as_ref().unwrap().0 == "Zeichen nicht lesbar");
    // And another language while they are still being drawn.
    a.back(false);
    a.arrange(Act::Choose(Opt::Language, 4), 1000);
    a.back(false);
    a.arrange(Act::Choose(Opt::Language, 3), 1100);
    a.on_net(NetEvent::Hanzi(Hanzi::boxes()), 5000);
    assert!(a.opt(Opt::Language) == 3 && crate::lang::code() == "it" && !a.fonts.writes_chinese());
}

/// At the start the setting is there before the characters are. Without them it is English, and it can be chosen again.
#[test]
fn a_start_in_chinese() {
    use crate::hanzi::Hanzi;
    use crate::setup::{Opt, Setup};
    crate::lang::speak(0);
    let mut s = Setup::default();
    s.options.set(Opt::Language, 4);
    for here in [true, false] {
        let mut a = App::new(vec![], None);
        a.set_setup(s.clone());
        assert!(requests(&mut a).contains(&Request::Hanzi) && crate::lang::code() == "en");
        a.on_net(NetEvent::Hanzi(here.then(Hanzi::boxes).flatten()), 300);
        assert!(crate::lang::code() == if here { "zh" } else { "en" } && a.opt(Opt::Language) == 4 && a.message.is_none());
        // The list of files comes later, and once is enough.
        let mut stored = stored();
        stored.letters = [here, false];
        requests(&mut a);
        a.on_net(NetEvent::Storage(Some(stored)), 900);
        assert!(!requests(&mut a).contains(&Request::Hanzi));
        a.open_page(Page::Choice(Opt::Language));
        a.arrange(Act::Choose(Opt::Language, 4), 2000);
        assert_eq!(a.pages.iter().any(|o| matches!(o.page, Page::Letters(For::Screens))), !here);
        crate::lang::speak(0);
    }
    // From the browser, without them: the unit asks, and keeps its own language until then.
    let mut a = App::new(vec![], None);
    a.on_net(NetEvent::Storage(Some(stored())), 0);
    a.set_opt(Opt::Language, 2);
    a.take_setup(s);
    assert!(a.state_json().contains("\"wants_letters\":true"), "the page says where to look");
    assert!(a.opt(Opt::Language) == 2 && crate::lang::code() == "fr" && matches!(a.pages.last().unwrap().page, Page::Letters(For::Screens)));
}

/// Every app is heard from the start. It is on the list from then on, with a name that can be read, and it is up to the rider.
#[test]
fn other_apps_start_switched_on() {
    let mut b = Both::new();
    b.a.trust_phone(Known { bond: Pretend::bond(), apps: vec![] });
    b.run(3);
    let new = ("com.example.new", "新的 App");
    for (app, icon) in [(WECHAT, Icon::WeChat), (WHATSAPP, Icon::WhatsApp), (CALENDAR, Icon::Event), (new, Icon::Bell)] {
        b.phone.post(Post { app, title: "Zoé", text: "Hello", ..Post::default() });
        assert_eq!(b.run(2), [Sound::Note], "{app:?}");
        assert_eq!(b.strip(), strip(icon, "Zoé", "Hello"));
        b.run(15);
    }
    // Without a name of the sender that can be read, the app's own stands there, from the first time on.
    b.phone.post(Post { app: MAIL, title: "李雷", text: "Hello", ..Post::default() });
    b.run(1);
    assert_eq!(b.strip(), strip(Icon::Mail, "Mail", "Hello"));
    b.run(15);
    let apps = |b: &Both| b.a.phone.known.as_ref().unwrap().apps.iter().map(|a| (a.name.clone(), a.on)).collect::<Vec<_>>();
    assert_eq!(apps(&b), [("WeChat".into(), true), ("WhatsApp".into(), true), ("Calendar".into(), true), ("App".into(), true), ("Mail".into(), true)]);
    let icons: Vec<_> = b.a.rows(&Page::Phone).iter().filter_map(|r| match (&r.act, &r.mark) {
        (Act::PhoneApp(_), Mark::Icon(i)) => Some(*i),
        _ => None,
    }).collect();
    assert_eq!(icons, [Icon::WeChat, Icon::WhatsApp, Icon::Event, Icon::Bell, Icon::Mail]);
    b.a.open_page(Page::Phone);
    let now = b.now();
    choose(&mut b.a, "WhatsApp", now);
    assert_eq!(apps(&b)[1], ("WhatsApp".into(), false));
    b.run(5);
    assert!(b.saved.as_ref().unwrap().phone == b.a.phone.known, "it is kept");
    b.a.pages.clear();
    b.phone.post(Post { app: WHATSAPP, title: "Zoé", text: "Hello", ..Post::default() });
    assert!(b.run(3).is_empty() && b.strip().is_none(), "switched off means switched off");
    b.phone.post(Post { app: WECHAT, title: "Zoé", text: "Hello", ..Post::default() });
    b.run(1);
    assert_eq!(b.strip(), strip(Icon::WeChat, "Zoé", "Hello"));
}

#[test]
fn the_list_of_apps_has_an_end() {
    const N: u32 = MOST_APPS as u32;
    let mut b = Both::new();
    b.a.trust_phone(Known { bond: Pretend::bond(), apps: vec![] });
    for i in 0..3 * N {
        b.a.new_app(i, &format!("Name {i}"));
    }
    let apps = |b: &Both| b.a.phone.known.as_ref().unwrap().apps.iter().map(|a| a.app).collect::<Vec<_>>();
    let others = |b: &Both| matches!(b.a.wanted_phone(), Want::Keep(_, Allowed { others: true, .. }));
    assert_eq!(apps(&b), (2 * N..3 * N).collect::<Vec<_>>());
    // One that is switched off keeps its place: else it would come back switched on.
    b.a.switch_app(2 * N);
    b.a.new_app(3 * N, "");
    let last = |b: &Both| b.a.phone.known.as_ref().unwrap().apps.last().unwrap().name.clone();
    assert!(apps(&b)[0] == 2 * N && !apps(&b).contains(&(2 * N + 1)) && last(&b) == format!("App {}", 3 * N) && others(&b));
    // All switched off: one more could not be switched off, so it stays silent.
    (2 * N + 2..=3 * N).for_each(|i| b.a.switch_app(i));
    b.a.new_app(3 * N + 1, "One more");
    assert!(!apps(&b).contains(&(3 * N + 1)) && apps(&b).len() == MOST_APPS && !others(&b));
    b.a.switch_app(3 * N);
    b.a.new_app(3 * N, "Again");
    assert!(apps(&b).len() == MOST_APPS && others(&b));
}

#[test]
fn every_known_app_has_a_number_a_name_and_a_sign() {
    let f = crate::font::Fonts::load();
    let numbers: BTreeSet<u32> = BY_NUMBER.into_iter().collect();
    assert!(numbers.len() == APPS.len() && !numbers.contains(&0), "two apps with one number");
    for (id, name, icon) in APPS {
        assert!(BY_NUMBER.contains(&app_number(id)) && known_app(app_number(id)) == Some((name, icon)));
        assert!(name.chars().count() <= APP_NAME && name.chars().all(|c| f.text.has(c)), "{name}");
        assert!(Size::Large.has(icon) && Size::Normal.has(icon), "{name}");
    }
    assert_eq!((app_icon(0), app_icon(1)), (Icon::Message, Icon::Bell));
}

/// With Wi-Fi the web page may show the screen to others.
#[test]
fn nothing_of_it_stays_when_the_radio_goes_off() {
    let mut b = Both::paired();
    b.phone.post(Post::message("Anna", "OK"));
    b.phone.post(Post::message("Ben", "Hello"));
    b.run(1);
    assert!(b.strip().is_some() && b.a.phone.waiting.len() == 1);
    b.a.wifi_switch();
    b.run(1);
    assert!(b.a.alert.is_none() && b.a.phone.waiting.is_empty() && b.a.wanted_phone() == Want::Nothing);
    // What was on its way comes too late.
    let now = b.now();
    b.a.on_phone(PhoneEvent::News(News::Message { uid: 9, app: 0, from: "Anna".into(), text: "OK".into(), quiet: false }), now);
    assert!(b.a.alert.is_none() && b.a.phone.waiting.is_empty());
    assert!(b.labels().contains("Wi-Fi pauses Bluetooth.") && b.a.phone_text() == "Waiting");
}
