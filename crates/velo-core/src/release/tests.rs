use super::*;
use crate::nrf::{Button, Press};
use crate::net::{NetEvent, Wifi};
use crate::ui::tests::requests;
use alloc::string::ToString;
use alloc::vec;
use ed25519_compact::{KeyPair, Seed};

fn hex(d: &[u8]) -> String {
    d.iter().map(|b| format!("{b:02x}")).collect()
}
fn keys(n: u8) -> KeyPair {
    KeyPair::from_seed(Seed::new([n; 32]))
}
fn signed(k: &KeyPair, list: &str) -> Vec<u8> {
    [list, &Release::end(&hex(&*k.sk.sign(list, None)))].concat().into_bytes()
}
fn release(version: &str) -> Release {
    Release { version: version.into(), image: 3_400_000, signature: [7; 64], page: 200_000 }
}

#[test]
fn a_list_is_ours_whole_and_for_this_build() {
    let (ours, theirs) = (keys(1), keys(2));
    let sign = hex(&[0xa5; 64]);
    let list = |variant, version| Release::list(variant, version, 3_456_789, &sign, 234_567);
    let read = |d: &[u8]| Release::read(d, "standard", &ours.pk);
    let good = signed(&ours, &list("standard", "1.20.3"));
    assert!(good.len() < MAX_LIST / 2);
    let r = read(&good).unwrap();
    assert_eq!((&*r.version, r.image, r.signature, r.page, r.bytes()), ("1.20.3", 3_456_789, [0xa5; 64], 234_567, 3_691_356));
    assert_eq!(r.addresses("https://example.org/releases", "standard"), ["fw", "page"].map(|f| format!("https://example.org/releases/download/v1.20.3/velo-{f}-standard.bin")));
    assert_eq!(read(&signed(&theirs, &list("standard", "1.20.3"))), Err("the signature is wrong"));
    assert_eq!(read(&signed(&ours, &list("developer", "1.20.3"))), Err("the release is for the other build"));
    // Whatever is changed or missing.
    for i in 0..good.len() - 1 {
        let mut bad = good.clone();
        bad[i] ^= 1;
        assert!(read(&bad).is_err() && read(&good[..i]).is_err(), "{i}");
    }
    // Later versions may say more, and must be able to say that this one is too old for them.
    assert_eq!(read(&signed(&ours, &format!("{}letters 5\n", list("standard", "1.20.3")))), Ok(r));
    assert_eq!(read(&signed(&ours, &list("standard", "1.20.3").replace("release 1", "release 2"))), Err("this release needs a newer version first"));
    // Signed, but nonsense: a mistake of ours must not become an address or a size.
    for bad in ["", "1/../2", "1.2.3-beta", "123456789012345678901"] {
        assert!(read(&signed(&ours, &list("standard", bad))).is_err(), "{bad}");
    }
    for (image, page) in [(0, 9), (9, 0), (MAX_IMAGE + 1, 9), (9, MAX_PART + 1)] {
        assert!(read(&signed(&ours, &Release::list("standard", "1.2.3", image, &sign, page))).is_err(), "{image} {page}");
    }
    assert!(list_name(VARIANT).contains(VARIANT));
}

fn app() -> App<'static> {
    let mut a = App::new(vec![], None);
    a.version = "1.1.1".into();
    a.known = Some(("Home".into(), Default::default()));
    a
}
/// What it wants of GitHub.
fn asked(a: &mut App) -> Vec<Request> {
    requests(a).into_iter().filter(|r| matches!(r, Request::Release | Request::GetRelease(_))).collect()
}
fn shown(a: &App) -> String {
    a.rows(&Page::Update).iter().map(|r| format!("{} {}\n", r.label, r.value)).collect()
}
/// The page is open, the unit is online and GitHub has answered.
fn told(version: &str) -> App<'static> {
    let mut a = app();
    a.perform(row("", "", Kind::Go, Act::Open(Page::Update)), 0);
    a.on_net(NetEvent::Online { name: "Home".into() }, 100);
    a.on_net(NetEvent::Release(Ok(Box::new(release(version)))), 200);
    asked(&mut a);
    a
}
fn install(a: &mut App, now: u32) {
    let r = a.rows(&Page::Update).into_iter().find(|r| matches!(r.act, Act::GetRelease)).expect("a button for it");
    a.perform(r, now);
}

#[test]
fn nobody_is_asked_before_the_page_is_open() {
    let mut a = app();
    a.wifi = Wifi::Joining("Home".into());
    a.on_net(NetEvent::Online { name: "Home".into() }, 0);
    for p in [Page::Settings, Page::About] {
        a.perform(row("", "", Kind::Go, Act::Open(p)), 100);
    }
    (1..50).for_each(|t| a.tick(t * 1000));
    assert!(asked(&mut a).is_empty());
    a.perform(a.update_row(), 60_000);
    assert_eq!(asked(&mut a), [Request::Release]);
    assert!(shown(&a).contains("Asking GitHub"));
    // Once is enough while the answer is on its way.
    a.on_net(NetEvent::Online { name: "Home".into() }, 61_000);
    assert!(!asked(&mut a).contains(&Request::Release));
}

#[test]
fn opening_the_page_turns_the_known_wifi_on() {
    let mut a = app();
    a.perform(row("", "", Kind::Go, Act::Open(Page::Update)), 0);
    assert!(a.wifi != Wifi::Off && !asked(&mut a).contains(&Request::Release));
    a.on_net(NetEvent::Online { name: "Home".into() }, 100);
    assert!(asked(&mut a).contains(&Request::Release));
}

#[test]
fn only_a_newer_one_is_offered() {
    for (version, offered) in [("1.1.2", true), ("1.2.0", true), ("1.1.1", false), ("1.0.9", false)] {
        let mut a = told(version);
        assert_eq!(shown(&a).contains(&format!("Install {version} 3.6 MB")), offered, "{}", shown(&a));
        assert_eq!(shown(&a).contains(&format!("Newest release {version}")) && shown(&a).contains("up to date"), !offered, "{}", shown(&a));
        // Not even if somebody presses a button that is not there.
        a.want_release(1000);
        assert_eq!(a.consent.is_some(), offered, "{version}");
        a.consent = None;
        a.get_release();
        assert_eq!(asked(&mut a).len(), offered as usize, "{version}");
    }
}

#[test]
fn it_is_fetched_after_a_yes_on_the_unit_and_not_after_a_no() {
    for (button, yes) in [(Button::Right, true), (Button::Left, false)] {
        let mut a = told("1.1.2");
        install(&mut a, 1000);
        // The web page cannot answer, and whoever wants to send something does not hear of it.
        a.on_remote_button(Button::Right, Press::Click, 3000);
        a.tick(3100);
        assert!(a.consent.is_some() && a.take_consent().is_none() && asked(&mut a).is_empty());
        a.on_button(button, Press::Click, 3500);
        assert!(a.take_consent().is_none());
        a.tick(3600);
        assert!(a.consent.is_none());
        assert_eq!(asked(&mut a), if yes { vec![Request::GetRelease(Box::new(release("1.1.2")))] } else { vec![] });
        assert_eq!(a.downloading(), yes);
        if yes {
            a.on_net(NetEvent::Progress { done: 900, total: 3600, bytes: 900_000 }, 4000);
            assert!(shown(&a).contains("25%") && shown(&a).contains("Stop download"));
            // It ends without a word: the next thing is the installation.
            a.on_net(NetEvent::Finished(Ok("1.1.2".to_string())), 5000);
            assert!(a.message.is_none() && !a.downloading());
        }
    }
    // Nobody there.
    let mut a = told("1.1.2");
    install(&mut a, 1000);
    a.tick(1001 + crate::consent::ASK_MS);
    a.tick(1101 + crate::consent::ASK_MS);
    assert!(a.consent.is_none() && asked(&mut a).is_empty());
}

#[test]
fn it_says_why_there_is_no_update() {
    let mut a = told("1.1.2");
    a.on_battery(10, false);
    install(&mut a, 1000);
    assert!(a.consent.is_none() && shown(&a).contains("The battery is too low"), "{}", shown(&a));
    // The battery is charged, and runs down while the question is on the screen.
    a.on_battery(80, false);
    install(&mut a, 2000);
    a.on_battery(10, false);
    a.on_button(Button::Right, Press::Click, 4000);
    a.tick(4100);
    assert!(asked(&mut a).is_empty() && !a.downloading() && shown(&a).contains("The battery is too low"));
    let mut a = told("1.1.2");
    a.on_net(NetEvent::Release(Err("GitHub does not answer".into())), 1000);
    assert!(shown(&a).contains("GitHub does not answer.") && shown(&a).contains("Try again") && !shown(&a).contains("Install"));
    a.perform(button("", true, Act::CheckRelease), 1100);
    assert!(asked(&mut a) == [Request::Release] && !shown(&a).contains("does not answer"));
}

#[test]
fn a_build_of_ones_own_does_not_ask() {
    let mut a = app();
    a.releases = false;
    let rows = a.rows(&Page::About);
    assert!(rows.iter().any(|r| r.label == "Updates" && matches!(r.act, Act::None)) && !rows.iter().any(|r| matches!(r.act, Act::Open(Page::Update))));
}
