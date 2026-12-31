//! Tests of Wi-Fi, the web page, and the maps and routes on the storage chip.
use super::*;

/// Several countries go with one question; what is chosen stays chosen until then.
#[test]
fn several_regions_are_deleted_at_once() {
    let mut a = App::new(vec![], None);
    let mut st = stored();
    let share = crate::map::share;
    let file = |id: &str, name: &str, x: u32, within: Vec<u32>, parts| RegionFile { id: id.into(), name: name.into(), squares: (0..4).map(|i| (x + i, 100)).collect(), within, parts };
    st.regions = vec![file("land", "Land", 10, vec![share("n"), share("s")], (2, 2)), file("n", "North", 10, vec![], (0, 0)), file("s", "South", 14, vec![], (0, 0)), file("isle", "Isle", 17, vec![], (0, 0))];
    st.regions[0].squares.extend((4..8).map(|i| (10 + i, 100)));
    st.maps = (10..21).map(|x| MapFile { name: format!("Town 9-{x}-100"), square: Some((x, 100)), bytes: 10 << 20, ..st.maps[0].clone() }).collect();
    st.maps.push(MapFile { name: "Village 9-90-90".into(), square: Some((90, 90)), ..st.maps[0].clone() });
    a.on_net(NetEvent::Storage(Some(st)), 0);
    a.open_page(Page::Menu);
    a.open_page(Page::Maps);
    choose(&mut a, "Delete maps", 1000);
    let rows = |a: &App| a.rows(&a.pages.last().unwrap().page);
    assert_eq!(rows(&a).iter().map(|r| r.label.clone()).collect::<Vec<_>>(), ["All maps", "Select regions", "Land", "Isle", "Single maps", "Select maps"]);
    // Nothing is chosen, so nothing happens.
    let main = |a: &mut App, now: u32| tap(a, 120, 290, now);
    main(&mut a, 8000);
    assert!(matches!(a.pages.last().unwrap().page, Page::PickRegions(_)));
    choose(&mut a, "Land", 10_000);
    choose(&mut a, "Isle", 18_000);
    choose(&mut a, "Isle", 26_000);
    let last = rows(&a).pop().unwrap();
    // The square at the coast that the island needs as well stays.
    assert_eq!((last.label.as_str(), last.value.as_str()), ("Delete 1 region", "73.4 MB"));
    choose(&mut a, "Single maps", 34_000);
    choose(&mut a, "Isle", 42_000);
    main(&mut a, 50_000);
    assert!(rows(&a).iter().any(|r| r.label.starts_with("All 12 maps, ")), "{:?}", rows(&a).iter().map(|r| r.label.clone()).collect::<Vec<_>>());
    choose(&mut a, "Cancel", 52_000);
    assert!(matches!(a.pages.last().unwrap().page, Page::PickRegions(_)) && a.marked.len() == 3);
    main(&mut a, 60_000);
    requests(&mut a);
    choose(&mut a, "Delete maps", 62_000);
    assert_eq!(requests(&mut a), [Request::DeleteRegions(vec!["".into(), "isle".into(), "land".into()])]);
    assert!(matches!(a.pages.last().unwrap().page, Page::Maps) && a.marked.is_empty());
    // The regions of one country, from its own page.
    a.open_page(Page::RegionMore("land".into()));
    choose(&mut a, "Delete some regions", 70_000);
    assert_eq!(rows(&a).len(), 4);
    choose(&mut a, "South", 78_000);
    main(&mut a, 86_000);
    choose(&mut a, "Delete maps", 88_000);
    assert_eq!(requests(&mut a), [Request::DeleteRegions(vec!["s".into()])]);
    // All of them, also one of a region that is no longer on the list.
    let mut st = a.storage.clone().unwrap();
    st.maps.push(MapFile { name: "Port 9-11-100b".into(), square: Some((11, 100)), share: share("gone"), ..st.maps[0].clone() });
    let every = st.maps.len();
    assert_eq!((st.single().count(), st.only_of(&["land".into(), "isle".into()]).len(), st.only_of(&["land".into(), "isle".into(), "".into()]).len()), (2, every - 2, every));
    a.on_net(NetEvent::Storage(Some(st.clone())), 90_000);
    a.back(true);
    a.open_page(Page::Maps);
    a.open_page(Page::PickRegions("".into()));
    choose(&mut a, "All maps", 92_000);
    assert_eq!((a.marked.len(), rows(&a).pop().unwrap().label.as_str()), (3, "Delete all maps"));
    choose(&mut a, "All maps", 100_000);
    assert!(a.marked.is_empty());
    choose(&mut a, "All maps", 108_000);
    choose(&mut a, "Isle", 116_000);
    assert_eq!((a.marked.len(), rows(&a).pop().unwrap().label.as_str()), (2, "Delete 2 regions"));
    choose(&mut a, "All maps", 124_000);
    main(&mut a, 132_000);
    assert!(rows(&a)[0].label.starts_with("All "));
    choose(&mut a, "Delete maps", 134_000);
    assert_eq!(requests(&mut a), [Request::DeleteRegions(vec!["".into(), "isle".into(), "land".into()])]);
    // Nothing left; and only single maps, without any region.
    a.on_net(NetEvent::Storage(Some(Storage { maps: vec![], regions: vec![], sums: vec![], ..st.clone() })), 140_000);
    assert_eq!(a.rows(&Page::PickRegions("".into())).len(), 1);
    a.on_net(NetEvent::Storage(Some(Storage { regions: vec![], sums: vec![], ..st })), 141_000);
    assert_eq!(a.rows(&Page::PickRegions("".into())).iter().filter(|r| matches!(r.kind, crate::pages::Kind::Check(..))).count(), 2);
}

#[test]
fn the_usb_drive_starts_only_when_nothing_is_lost() {
    let mut a = app();
    a.ride.stage = crate::ride::Stage::Waiting;
    let drive = |a: &mut App| later(a).iter().find_map(|r| if let Request::Drive(c) = r { Some(*c) } else { None });
    a.open_page(Page::Cable);
    choose(&mut a, "Connect", 1000);
    assert_eq!(drive(&mut a), Some(false), "read-only at first");
    choose(&mut a, "Allow changes", 2000);
    choose(&mut a, "Connect", 3000);
    assert_eq!(drive(&mut a), Some(true));
    a.ride.stage = crate::ride::Stage::Going;
    a.open_page(Page::Cable);
    assert!(a.place_of("Finish your ride first.").is_some() || a.place_of("Connect").is_some());
    choose(&mut a, "Connect", 5000);
    assert_eq!(drive(&mut a), None, "a ride goes on");
}

#[test]
fn wifi_is_as_it_was_after_a_restart() {
    let start = |c: &crate::net::Config| {
        let mut b = App::new(vec![], None);
        b.restore(c.clone());
        b
    };
    let on = |a: &mut App| later(a).contains(&Request::Scan);
    let mut a = riding();
    a.known = Some(("Home".into(), Secret("qqqqqqqq".into())));
    assert!(!on(&mut start(&a.config())), "it is off at first");
    a.wifi_switch();
    assert!(on(&mut start(&a.config())));
    // Resting because nobody uses it is not the rider's doing.
    a.on_net(NetEvent::Networks(vec![]), 1000);
    a.tick(2000);
    a.tick(2000 + WIFI_IDLE_MS + 1);
    assert!(a.wifi == Wifi::Off && on(&mut start(&a.config())));
    a.wifi_switch();
    a.wifi_switch();
    assert!(a.wifi == Wifi::Off && !on(&mut start(&a.config())));
    // Without a network it knows there is nothing to look for.
    a.wifi_switch();
    a.known = None;
    assert!(!on(&mut start(&a.config())));
}

#[test]
fn a_route_goes_on_under_its_new_name() {
    let mut a = riding();
    a.route_name = "<Loop".into();
    requests(&mut a);
    a.open_page(Page::RouteFile("Loop".into()));
    a.open_page(Page::RenameRoute("Loop".into(), Box::new(crate::keyboard::Keyboard::route("Loop"))));
    a.on_touch(&[(12, 150)], 1000); // q
    a.on_touch(&[], 1050);
    a.on_touch(&[(200, 297)], 1200); // Save
    a.on_touch(&[], 1250);
    assert_eq!(requests(&mut a), [Request::LookAtRoute("Loop".into()), Request::RenameRoute("Loop".into(), "Loopq".into())]);
    assert!(matches!(&a.pages.last().unwrap().page, Page::RouteFile(n) if n == "Loop"));
    a.on_net(NetEvent::Renamed("Loop".into(), "Loopq".into()), 1300);
    assert_eq!((a.route_name.as_str(), a.nav.as_ref().unwrap().route.name.as_str()), ("<Loopq", "Loopq"));
    assert!(matches!(&a.pages.last().unwrap().page, Page::RouteFile(n) if n == "Loopq"));
    assert!(matches!(&requests(&mut a)[..], [Request::Save(c)] if c.route == "<Loopq"));
    // Another one is none of its business.
    a.on_net(NetEvent::Renamed("Loop".into(), "X".into()), 1400);
    assert_eq!(a.route_name, "<Loopq");
    // And while the demo is on, the rider's own waits under the new name.
    a.set(Setting::Demo, true);
    a.on_net(NetEvent::Renamed("Loopq".into(), "Home".into()), 1500);
    a.set(Setting::Demo, false);
    assert_eq!((a.route_name.as_str(), a.nav.as_ref().unwrap().route.name.as_str()), ("<Home", "Home"));
}

#[test]
fn joining_a_network_and_remembering_it() {
    let mut a = riding();
    tap(&mut a, 60, 10, 0);
    choose(&mut a, "Settings", 500);
    choose(&mut a, "Wi-Fi", 1000);
    choose(&mut a, "Wi-Fi", 2000);
    assert_eq!(requests(&mut a), [Request::Scan]);
    a.on_net(NetEvent::Networks(vec![Network { name: "Home".into(), bars: 3, locked: true }]), 3000);
    choose(&mut a, "Home", 4000);
    for i in 0..8 {
        tap(&mut a, 12, 150, 5000 + i * 300); // q
    }
    tap(&mut a, 200, 297, 9000); // Join
    let join = Request::Join("Home".into(), Secret("qqqqqqqq".into()));
    assert_eq!(requests(&mut a), core::slice::from_ref(&join));
    a.on_net(NetEvent::Failed("Wrong password".into()), 9500);
    assert!(a.known.is_none(), "a password that failed is not kept");
    choose(&mut a, "Home", 10_000);
    assert!(matches!(a.pages.last().unwrap().page, Page::Password(_)));
    a.back(false);
    a.join("Home".into(), Secret("qqqqqqqq".into()));
    requests(&mut a);
    a.on_net(NetEvent::Online { name: "Home".into() }, 11_000);
    let saved = requests(&mut a);
    let Request::Save(c) = &saved[0] else { panic!("{saved:?}") };
    // After a restart it connects by itself once the network is seen.
    let mut b = riding();
    assert!(c.wifi);
    b.restore(*c.clone());
    assert_eq!(requests(&mut b), [Request::Scan]);
    b.open_page(Page::Maps);
    b.on_net(NetEvent::Storage(Some(stored())), 500);
    requests(&mut b);
    choose(&mut b, "Add maps", 1200);
    choose(&mut b, "Country or region", 1500);
    assert_eq!(requests(&mut b), [Request::Regions]);
    b.on_net(NetEvent::Networks(a.networks.clone()), 2000);
    assert_eq!(requests(&mut b), [join]);
    b.on_net(NetEvent::Online { name: "Home".into() }, 3000);
    assert_eq!(requests(&mut b), [Request::Regions], "asked for again, now that it can be answered");
    // Left alone on the map, the radio goes off.
    b.back(true);
    b.tick(4000);
    b.tick(4000 + WIFI_IDLE_MS + 1);
    assert_eq!(requests(&mut b), [Request::WifiOff]);
}

#[test]
fn a_network_that_refuses_is_tried_again_by_itself() {
    let home = || NetEvent::Networks(vec![Network { name: "Home".into(), bars: 3, locked: true }]);
    let join = Request::Join("Home".into(), Secret("secret 1".into()));
    let failed = |a: &mut App, t| a.on_net(NetEvent::Failed("The router does not answer".into()), t);
    // After a restart, with the web page open.
    let mut a = riding();
    a.known = Some(("Home".into(), Secret("secret 1".into())));
    a.set(Setting::WebPage, true);
    assert!(requests(&mut a).contains(&Request::Scan));
    a.on_net(home(), 1_000);
    assert!(requests(&mut a).contains(&join));
    let mut t = 2_000;
    for wait in [4_000, 10_000, 30_000, 60_000, 60_000, 60_000] {
        failed(&mut a, t);
        assert_eq!(a.wifi_text(), "Trying again");
        a.tick(t + wait - 1);
        assert!(!requests(&mut a).contains(&join), "not at once");
        a.tick(t + wait);
        assert!(requests(&mut a).contains(&join), "after {wait} ms");
        t += wait + 9_000;
    }
    a.on_net(NetEvent::Online { name: "Home".into() }, t);
    assert!(a.again.is_none() && a.retries == 0);
    // The connection is lost, and later the network is not even there.
    failed(&mut a, t + 1);
    a.tick(t + 4_001);
    assert!(requests(&mut a).contains(&join));
    a.wifi = Wifi::Scanning;
    a.on_net(NetEvent::Networks(vec![]), t + 5_000);
    a.tick(t + 60_000);
    assert!(requests(&mut a).contains(&Request::Scan));
    // Switched off is off, whatever still arrives.
    a.wifi_switch();
    assert_eq!(requests(&mut a), [Request::WebPage(None), Request::WifiOff]);
    assert!(!a.web_page_on());
    failed(&mut a, t + 61_000);
    a.on_net(NetEvent::Online { name: "Home".into() }, t + 61_500);
    a.tick(t + 200_000);
    assert!(a.wifi == Wifi::Off && !requests(&mut a).contains(&join));
}

#[test]
fn trying_again_does_not_keep_the_radio_on_for_ever() {
    let mut a = riding();
    a.known = Some(("Home".into(), Secret("secret 1".into())));
    a.wifi_on();
    a.on_net(NetEvent::Networks(vec![Network { name: "Home".into(), bars: 3, locked: true }]), 0);
    let (mut joins, mut off) = (0, None);
    for t in (0..400_000).step_by(500) {
        a.tick(t);
        for r in requests(&mut a) {
            match r {
                Request::Join(..) => {
                    joins += 1;
                    a.on_net(NetEvent::Failed("The router does not answer".into()), t);
                }
                Request::WifiOff => off = off.or(Some(t)),
                _ => {}
            }
        }
    }
    assert!((4..8).contains(&joins) && off.is_some_and(|t| t < 200_000), "{joins} {off:?}");
}

#[test]
fn a_password_that_is_no_longer_accepted_can_be_typed_anew() {
    let mut a = riding();
    a.known = Some(("Home".into(), Secret("old".into())));
    a.wifi_on();
    a.on_net(NetEvent::Networks(vec![Network { name: "Home".into(), bars: 3, locked: true }]), 0);
    a.on_net(NetEvent::Failed(crate::net::REFUSED.into()), 100);
    a.open_page(Page::Wifi);
    requests(&mut a);
    a.perform(crate::pages::row("Home", "", crate::pages::Kind::Button(true), crate::pages::Act::Join(0)), 200);
    assert!(matches!(a.pages.last().unwrap().page, Page::Password(_)));
    a.tick(100_000);
    assert!(!requests(&mut a).iter().any(|r| matches!(r, Request::Join(..))), "nobody interrupts the typing");
}

#[test]
fn region_buttons_open_the_square_the_whole_map_and_options() {
    let mut a = free();
    a.locked = true;
    a.open_page(Page::Region("corse".into()));
    a.on_net(NetEvent::Outline(Ok(Box::new(corsica()))), 10);
    let first = a.square.unwrap();
    a.opened = None;
    a.on_button(Button::Right, Press::Click, 100);
    assert!(matches!(a.pages.last().unwrap().page, Page::Square(s) if s == first));
    a.on_button(Button::Power, Press::Click, 200);
    for large in [false, true] {
        if large {
            a.outline.as_mut().unwrap().squares.resize(crate::grid::MOST + 1, first);
            a.pages.last_mut().unwrap().selected = None;
        }
        a.on_button(Button::Left, Press::Click, 300);
        a.on_button(Button::Right, Press::Click, 400);
        assert!(matches!(a.pages.last().unwrap().page, Page::Whole(_)));
        a.on_button(Button::Power, Press::Click, 500);
        a.on_button(Button::Left, Press::Click, 600);
        a.on_button(Button::Right, Press::Click, 700);
        assert!(matches!(a.pages.last().unwrap().page, Page::RegionMore(_)));
        a.on_button(Button::Power, Press::Click, 800);
        a.on_button(Button::Left, Press::Click, 900);
        if !large {
            assert_ne!(a.square, Some(first));
            a.select_next(-1);
            assert_eq!(a.pages.last().unwrap().selected, Some(1));
        }
    }
    assert!(a.locked);
}

#[test]
fn maps_square_by_square() {
    let mut a = riding();
    a.wifi = Wifi::Online("Home".into());
    a.on_net(NetEvent::Storage(Some(stored())), 0);
    assert_eq!(requests(&mut a), [Request::Unfinished, Request::OpenMaps]);
    a.on_net(NetEvent::Storage(Some(stored())), 0);
    assert_eq!(requests(&mut a), [], "nothing changed");
    a.open_page(Page::Maps);
    choose(&mut a, "Add maps", 50);
    choose(&mut a, "Country or region", 100);
    assert_eq!(requests(&mut a), [Request::Regions]);
    a.on_net(NetEvent::Regions(Err("No connection".into())), 200);
    assert!(a.place_of("No connection").is_some());
    a.on_net(NetEvent::Regions(Ok(some_regions())), 300);
    choose(&mut a, "Europe", 400);
    choose(&mut a, "France", 700);
    choose(&mut a, "Corse", 1000);
    let r = requests(&mut a);
    assert!(matches!(&r[..], [Request::Outline(r)] if r.id == "corse" && r.outline_url().ends_with("/europe/france/corse.poly")), "{r:?}");
    a.on_net(NetEvent::Outline(Ok(Box::new(corsica()))), 1500);
    requests(&mut a);
    let s = a.square.unwrap();
    assert!(corsica().squares.contains(&s));
    // A finger on the squares chooses one, the strip below opens it.
    a.on_touch(&[(120, 60)], 2000);
    a.on_touch(&[(125, 215)], 2100);
    a.on_touch(&[], 2200);
    let s = a.square.unwrap();
    assert_eq!(s.1, corsica().squares.iter().map(|s| s.1).max().unwrap());
    tap(&mut a, 100, 250, 3000);
    choose(&mut a, "Download", 4000);
    let r = requests(&mut a);
    assert!(matches!(&r[..], [Request::Download(p)] if p.square == Some(s) && p.tiles.len() == 1089), "{r:?}");
    a.on_net(NetEvent::Progress { done: 10, total: 1089, bytes: 5000 }, 5000);
    // A second one waits for the first.
    a.back(false);
    a.on_button(Button::Left, Press::Click, 6000);
    let t = a.square.unwrap();
    assert_ne!(s, t);
    a.on_button(Button::Right, Press::Click, 6100);
    choose(&mut a, "Download", 7000);
    choose(&mut a, "Download", 7500);
    assert!(requests(&mut a).is_empty() && a.queue.len() == 1);
    a.on_net(NetEvent::Progress { done: 1089, total: 1089, bytes: 9 }, 7900);
    a.on_net(NetEvent::Finished(Ok(crate::storage::square_name("Ajaccio", s, 0))), 8000);
    assert_eq!(a.message.as_ref().unwrap().0, "Ajaccio is ready");
    let r = requests(&mut a);
    assert!(matches!(&r[..], [Request::LookAtStorage, Request::Download(p)] if p.square == Some(t)));
    choose(&mut a, "Stop download", 9000);
    assert_eq!(requests(&mut a), [Request::StopDownload]);
    // Stopped half-way: the rest can be fetched later.
    let mut st = stored();
    st.maps.push(MapFile { name: crate::storage::square_name("Bastia", t, 0), square: Some(t), part: 400, ..st.maps[0].clone() });
    a.on_net(NetEvent::Progress { done: 400, total: 1089, bytes: 1 }, 9400);
    a.on_net(NetEvent::Finished(Ok(crate::storage::square_name("Bastia", t, 0))), 9500);
    assert_eq!(a.message.as_ref().unwrap().0, "Bastia: 36% is here");
    a.on_net(NetEvent::Storage(Some(st)), 9600);
    requests(&mut a);
    choose(&mut a, "Resume download", 10_000);
    assert!(matches!(&requests(&mut a)[..], [Request::Download(p)] if p.tiles.len() == 689 && p.skipped == 400));
    a.on_net(NetEvent::Finished(Err("Connection lost".into())), 11_000);
    requests(&mut a);
    choose(&mut a, "Delete map", 12_000);
    choose(&mut a, "Delete map", 13_000);
    assert_eq!(requests(&mut a), [Request::DeleteMaps(vec![crate::storage::square_name("Bastia", t, 0)])]);
    // Without Wi-Fi, or without storage, the row is there but does nothing.
    a.wifi = Wifi::Off;
    choose(&mut a, "Resume download", 14_000);
    assert!(requests(&mut a).is_empty());
}

#[test]
fn maps_come_from_a_computer() {
    let mut a = App::new(vec![], None);
    a.on_net(NetEvent::Storage(Some(stored())), 0);
    requests(&mut a);
    assert!(a.coming().is_none() && !a.downloading());
    let at = |a: &mut App, done: u32, now: u32| a.on_net(NetEvent::Arriving(Some((done, 100_000))), now);
    let told = |a: &App| (a.coming(), a.arriving.as_ref().and_then(|a| a.minutes));
    at(&mut a, 0, 1000);
    at(&mut a, 5_000, 11_000);
    assert_eq!(told(&a), (Some(5), None), "too early to tell how long it takes");
    // 500 KB in a second, and 80,000 are left.
    at(&mut a, 20_000, 41_000);
    assert_eq!(told(&a), (Some(20), Some(3)));
    a.open_page(Page::Menu);
    a.open_page(Page::Maps);
    choose(&mut a, "Receiving", 42_000);
    assert!(matches!(a.pages.last().unwrap().page, Page::Web));
    a.on_net(NetEvent::Arriving(None), 50_000);
    assert_eq!(a.message.as_ref().unwrap().0, "Maps stopped at 20%");
    assert!(requests(&mut a).contains(&Request::LookAtStorage) && !a.downloading());
    at(&mut a, 100_000, 60_000);
    a.on_net(NetEvent::Arriving(None), 61_000);
    assert_eq!(a.message.as_ref().unwrap().0, "All maps received");
}

#[test]
fn routes_are_chosen_reversed_and_deleted_on_the_screen() {
    let mut a = riding();
    a.on_net(NetEvent::Storage(Some(stored())), 0);
    a.open_page(Page::Routes);
    requests(&mut a);
    choose(&mut a, "Loop", 1000);
    choose(&mut a, "Ride in reverse", 2000);
    assert_eq!(requests(&mut a), [Request::LookAtRoute("Loop".into()), Request::OpenRoute("<Loop".into())]);
    let r = Route::new("Loop".into(), vec![Pt::from_lat_lon(46.0, 7.0), Pt::from_lat_lon(46.1, 7.0)], vec![], vec![]);
    a.on_net(NetEvent::Route("<Loop".into(), Ok(Box::new(r))), 3000);
    assert_eq!(a.nav.as_ref().unwrap().route.name, "Loop");
    let saved = requests(&mut a);
    let [Request::Save(c)] = &saved[..] else { panic!("{saved:?}") };
    a.open_page(Page::RouteFile("Loop".into()));
    choose(&mut a, "Delete route", 4000);
    assert_eq!(a.pages.len(), 1, "not the one that is being ridden");
    a.back(true);
    a.open_page(Page::Route);
    choose(&mut a, "Stop navigation", 5000);
    assert!(a.nav.is_none() && a.route_name.is_empty());
    requests(&mut a);
    a.open_page(Page::Routes);
    choose(&mut a, "Loop", 6000);
    choose(&mut a, "Delete route", 7000);
    choose(&mut a, "Delete route", 8000);
    assert_eq!(requests(&mut a), [Request::LookAtRoute("Loop".into()), Request::DeleteRoute("Loop".into())]);
    assert!(matches!(a.pages.last().unwrap().page, Page::Routes));
    // After a restart the route comes back by itself.
    let mut b = App::new(vec![], None);
    b.restore(*c.clone());
    assert_eq!(requests(&mut b), [Request::OpenRoute("<Loop".into())]);
    b.on_net(NetEvent::Route("<Loop".into(), Err("This route is gone".into())), 0);
    assert!(matches!(&requests(&mut b)[..], [Request::Save(c)] if c.route.is_empty()));
}

#[test]
fn stock_maps_can_be_deleted_one_by_one() {
    let mut a = riding();
    a.on_net(NetEvent::Storage(Some(stored())), 0);
    requests(&mut a);
    a.open_page(Page::Storage);
    choose(&mut a, "Stock maps", 10_000);
    choose(&mut a, "Italy", 11_000);
    choose(&mut a, "Cancel", 12_000);
    assert_eq!(requests(&mut a), []);
    choose(&mut a, "Italy", 13_000);
    choose(&mut a, "Delete map", 14_000);
    assert_eq!(requests(&mut a), [Request::DeleteStockMap("mars_italy.map".into())]);
    assert!(matches!(a.pages.last().unwrap().page, Page::StockMaps));
}

#[test]
#[cfg_attr(not(feature = "developer"), ignore = "for the developer build")]
fn the_web_page_and_the_demo_have_nothing_to_do_with_each_other() {
    let mut a = riding();
    let (at, metres) = (a.pos, a.ride.metres);
    assert!(at.is_some());
    a.toggle(Setting::WebPage);
    assert!(a.web_page_on() && !a.in_demo() && a.pos == at && a.ride.metres == metres && a.fake.is_none(), "the page changes nothing about the ride");
    assert!(a.state_json().contains("\"demo\":false") && !requests(&mut a).contains(&Request::Demo));
    a.toggle(Setting::Demo);
    assert!(a.web_page_on() && a.in_demo() && a.pos != at && a.state_json().contains("\"demo\":true"));
    assert_eq!(requests(&mut a), [Request::Demo], "nor the demo about the page");
    a.toggle(Setting::WebPage);
    assert!(!a.web_page_on() && a.in_demo());
    a.toggle(Setting::Demo);
    assert!(!a.in_demo() && a.fake.is_none());
    // Neither is on after a restart.
    a.toggle(Setting::Demo);
    a.toggle(Setting::WebPage);
    let mut b = riding();
    b.restore(a.config());
    assert!(!b.in_demo() && !b.web_page_on());
}

#[test]
fn turning_wifi_back_on_leaves_the_web_page_off() {
    let mut a = riding();
    a.wifi = Wifi::Online("Home".into());
    a.set(Setting::WebPage, true);
    requests(&mut a);
    let address = || NetEvent::WebPage(Some("https://10.0.0.2/123456".into()));
    a.on_net(address(), 1);
    a.on_visitor("Computer", 2);
    assert!(a.web_at.is_some() && !a.visitors.is_empty());
    a.wifi_switch();
    assert_eq!(requests(&mut a), [Request::WebPage(None), Request::WifiOff]);
    assert!(a.wifi == Wifi::Off && !a.web_page_on() && a.web_at.is_none() && a.visitors.is_empty());
    a.wifi_switch();
    assert_eq!(requests(&mut a), [Request::Scan]);
    a.on_net(NetEvent::Online { name: "Home".into() }, 3);
    a.on_net(address(), 4);
    assert!(!a.web_page_on() && a.web_at.is_none());
}

#[test]
fn the_web_page_is_off_until_asked_for() {
    let mut a = riding();
    assert!(!a.settings.on(Setting::WebPage));
    a.toggle(Setting::WebPage);
    assert_eq!(requests(&mut a), [Request::WebPage(Some(0)), Request::Scan]);
    // The unit picks a code once, and it stays.
    a.set_code(424_242);
    assert!(matches!(&requests(&mut a)[..], [Request::Save(c)] if c.code == 424_242 && !c.resume));
    a.on_net(NetEvent::WebPage(Some("https://10.0.0.2/123456".into())), 0);
    assert!(a.web_at.is_some());
    a.toggle(Setting::WebPage);
    assert!(a.web_at.is_none());
    assert_eq!(requests(&mut a), [Request::WebPage(None)]);
    a.set_resume(true);
    let r = requests(&mut a);
    let Request::Save(c) = &r[0] else { panic!("{r:?}") };
    let mut b = riding();
    b.restore(*c.clone());
    assert!(b.resumes() && !b.web_page_on(), "the unit decides what to do with it");
    b.toggle(Setting::WebPage);
    assert!(requests(&mut b).contains(&Request::WebPage(Some(424_242))));
}

#[test]
fn all_of_a_region_in_one_go() {
    let mut a = App::new(vec![], None);
    a.wifi = Wifi::Online("Home".into());
    let mut none = stored();
    none.maps.clear();
    a.on_net(NetEvent::Storage(Some(none)), 0);
    a.open_page(Page::Region("corse".into()));
    a.on_net(NetEvent::Outline(Ok(Box::new(corsica()))), 100);
    requests(&mut a);
    let all = corsica().squares.len() as u32;
    // The button below the squares; its page asks how much that is.
    tap(&mut a, 120, 298, 1000);
    assert_eq!(requests(&mut a), [Request::WholeSize("corse".into())]);
    a.on_net(NetEvent::WholeSize("corse".into(), Ok(28_409_856)), 1500);
    choose(&mut a, "Download region", 2000);
    assert_eq!(requests(&mut a), [Request::Whole { id: "corse".into(), update: false }]);
    a.get_whole("corse".into(), false, 2100);
    assert!(requests(&mut a).is_empty(), "once is enough");
    let w = |kb, n| NetEvent::Whole(Whole { id: "corse".into(), name: "Corse".into(), part: (1, 1), kb: (kb, 28_410), squares: (n, all), details: false, ..Whole::default() });
    a.on_net(w(0, 0), 3000);
    assert_eq!(a.getting.as_ref().unwrap().minutes, None, "too early to tell");
    a.on_net(w(7_000, 3), 33_000);
    let g = a.getting.as_ref().unwrap();
    assert_eq!((g.minutes, a.progress), (Some(2), Some((7_000, 28_410, 0))));
    assert!(a.state_json().contains("\"squares\":[3,"));
    // One square in between has to wait.
    a.get_square((264, 181), 34_000);
    assert!(requests(&mut a).is_empty());
    choose(&mut a, "Stop download", 35_000);
    assert_eq!(requests(&mut a), [Request::StopDownload]);
    a.on_net(NetEvent::Finished(Ok("3 of 10 squares are here".into())), 36_000);
    assert_eq!(a.message.as_ref().unwrap().0, "3 of 10 squares are here");
    requests(&mut a);
    // The share that another region has of a square does not count for this one.
    let mut st = stored();
    let s = corsica().squares[0];
    st.maps.push(MapFile { name: crate::storage::square_name("Bonifacio", s, 1), square: Some(s), share: crate::map::share("sardegna"), ..st.maps[0].clone() });
    assert_eq!((st.square_state(s), st.square_state_in("corse", s), st.square_state_in("sardegna", s)), (SquareState::Here, SquareState::Missing, SquareState::Here));
    // All here: then only what is newer.
    for s in corsica().squares {
        st.maps.push(MapFile { name: crate::storage::square_name("Corte", s, 2), square: Some(s), share: crate::map::share("corse"), ..st.maps[0].clone() });
    }
    a.on_net(NetEvent::Storage(Some(st)), 37_000);
    requests(&mut a);
    choose(&mut a, "Check for updates", 38_000);
    assert_eq!(requests(&mut a), [Request::Whole { id: "corse".into(), update: true }]);
    a.on_net(NetEvent::Finished(Err("The map server does not answer".into())), 39_000);
    assert!(a.getting.is_none() && a.progress.is_none());
}

/// Someone who has all of one region was told of 4 squares of 324 in France: only those it does not share.
#[test]
fn what_a_region_has_its_country_has_too() {
    let all = corsica().squares;
    let (north, south) = all.split_at(all.len() / 2);
    let mut st = stored();
    st.maps.retain(|m| m.square.is_none());
    let map = |s: (u32, u32), of: &str| MapFile { name: crate::storage::square_name("Corte", s, 1), square: Some(s), share: if of.is_empty() { 0 } else { crate::map::share(of) }, bytes: 10 << 20, date: 1_797_724_800, ..MapFile::default() };
    // The first region is here, two of its squares with all of their area; the last one it shares with the other region.
    st.maps.extend(north.iter().enumerate().map(|(i, s)| map(*s, if i < 2 { "" } else { "north" })));
    let within = vec![crate::map::share("north"), crate::map::share("south")];
    let file = |id: &str, squares: &[(u32, u32)], within: Vec<u32>, parts| RegionFile { id: id.into(), name: id.into(), squares: squares.into(), within, parts };
    let border = [&north[north.len() - 1..], south].concat();
    st.regions = vec![file("corse", &all, within, (1, 2)), file("north", north, vec![], (0, 0)), file("south", &border, vec![], (0, 0))];
    assert_eq!((st.here("corse", &all).len(), st.here("north", north).len(), st.here("south", &border).len()), (north.len(), north.len(), 0));
    assert!(st.complete("north", north) && !st.complete("corse", &all) && !st.complete("south", &border));
    assert_eq!(st.weight("corse", &all), ((north.len() as u64 * 10) << 20, 1_797_724_800));
    assert_eq!(st.square_state_in("corse", north[3]), SquareState::Here);
    // A country goes with its regions, and one of them alone with the squares that only the country itself has too.
    let gone = |ids: &[&str]| st.only_of(&ids.iter().map(|i| String::from(*i)).collect::<Vec<_>>()).len();
    assert_eq!((gone(&["corse"]), gone(&["north"]), gone(&["south"]), gone(&["north", "south"]), gone(&[""])), (north.len(), north.len(), 0, north.len(), 2));
    let mut a = App::new(vec![], None);
    a.on_net(NetEvent::Storage(Some(st.clone())), 0);
    let words = |a: &App, p: Page| a.rows(&p).iter().map(|r| format!("{} {} {}", r.label, r.value, if let crate::pages::Kind::Two(t) = &r.kind { t } else { "" })).collect::<Vec<_>>().join("|");
    let maps = words(&a, Page::Maps);
    assert!(maps.contains(&format!("{} of {}", north.len(), all.len())), "{maps}");
    assert!(!maps.contains("Downloaded,") && !maps.contains("north"), "a region stands under its country: {maps}");
    a.on_net(NetEvent::Outline(Ok(Box::new(corsica()))), 0);
    let more = words(&a, Page::RegionMore("corse".into()));
    assert!(more.contains("Complete regions 1 of 2") && more.contains("Resume download"), "{more}");
    assert!(more.contains("|north  Downloaded, ") && more.contains("|south  Missing, 6 squares"), "{more}");
    // Only the region is asked for newer maps, not the country as well.
    a.update_all(0);
    requests(&mut a);
    assert_eq!((a.getting.as_ref().map(|g| g.w.id.as_str()), a.updates.len()), (Some("north"), 0));
    // Both sides of every square: now it is all of it.
    st.maps.extend(border.iter().map(|s| map(*s, "south")));
    st.regions[0].parts = (2, 2);
    assert!(st.complete("corse", &all) && st.here("corse", &all).len() == all.len());
    let mut a = App::new(vec![], None);
    a.on_net(NetEvent::Storage(Some(st)), 0);
    assert_eq!([Page::Maps, Page::RegionMore("corse".into())].map(|p| words(&a, p).matches("  Downloaded, ").count()), [1, 2]);
}
