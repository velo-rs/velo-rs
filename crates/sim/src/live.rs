//! The unit in a browser window: `sim live`. The screen loop is the one the unit runs; the Wi-Fi networks are
//! made up, the downloads are real, and a folder stands in for the storage chip. The settings are kept beside it,
//! as the unit keeps them in flash.
use web_page::{serve, Hub, Input};
use library::desk::Desk;
use library::{Kind, Library};
use std::net::TcpListener;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::mpsc::{channel, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};
use velo_core::storage::Job;
use velo_core::dev::FrameTimes;
use velo_core::net::{Config, NetEvent, Network, Request};
use velo_core::nmea::Fix;
use velo_core::nrf::Press;
use velo_core::online::{read_source, Download, Plan, SOURCE, USER_AGENT};
use velo_core::pack::{self, Pack};
use velo_core::raster::Canvas;
use velo_core::regions::Region;
use velo_core::route::Route;
use velo_core::ui::App;
use velo_core::{SCREEN_H, SCREEN_W};

fn curl(args: &[String]) -> Option<Vec<u8>> {
    let o = Command::new("curl").args(["-sS", "-f", "-m", "30", "-A", USER_AGENT]).args(args).output().ok()?;
    o.status.success().then_some(o.stdout)
}

fn download(plan: Plan, lib: &Library, tx: &Sender<NetEvent>, stop: &AtomicBool) -> Result<String, String> {
    let json = curl(&["--compressed".into(), SOURCE.into()]).ok_or("The map server does not answer")?;
    let json = String::from_utf8_lossy(&json).into_owned();
    let (url, date) = read_source(&json).ok_or("The map server's answer was not understood")?;
    let piece = lib.next_piece(&plan);
    let mut draft = lib.create("new map")?;
    let mut d = Download::new(&mut draft, plan.clone(), vec![], date).map_err(|_| "Not enough room")?;
    for t in &plan.tiles {
        if stop.load(Relaxed) {
            break;
        }
        let u = url.replace("{z}", &t.z.to_string()).replace("{x}", &t.x.to_string()).replace("{y}", &t.y.to_string());
        let data = curl(&["-H".into(), "Accept-Encoding: gzip".into(), u]);
        let more = d.put(*t, data.as_deref()).map_err(|_| "Writing failed")?;
        let _ = tx.send(d.progress());
        if !more {
            break;
        }
    }
    if !d.worth_keeping() {
        return Err(if stop.load(Relaxed) { "Stopped: nothing to keep yet" } else { "The map server does not answer" }.into());
    }
    d.finish().map_err(|_| "Writing failed")?;
    draft.finish_piece(None, piece)
}

/// Puts a map file on the storage chip, with its route, as an upload does. Returns the name.
fn put_there(lib: &Library, file: &str) -> Result<String, String> {
    let e = |e: std::io::Error| format!("{file}: {e}");
    let name = std::path::Path::new(file).file_stem().and_then(|n| n.to_str()).ok_or("the file has no name")?.to_string();
    if !lib.has(Kind::Map, &name) {
        let mut d = lib.create(&name)?;
        std::io::copy(&mut std::fs::File::open(file).map_err(e)?, &mut d).map_err(e)?;
        d.finish(Some(&name))?;
    }
    if !lib.has(Kind::Route, &name) {
        if let Some(r) = std::fs::read(file).ok().and_then(|b| Pack::open(&b).ok()?.part(pack::ROUTE).and_then(Route::decode)) {
            lib.save_route(&name, &r)?;
        }
    }
    Ok(name)
}

pub fn run(file: Option<&str>, online: bool, port: u16, folder: &str, gps: impl Fn(u32) -> Option<Fix>) -> Result<(), String> {
    let hub = Arc::new(Hub::default());
    std::fs::create_dir_all(folder).map_err(|e| format!("{folder}: {e}"))?;
    let lib = Arc::new(Library::new(folder, |_| Some((3_827_957_760, 2_830_000_000))));
    lib.tidy();
    let given = file.map(|f| put_there(&lib, f)).transpose()?;
    let kept = format!("{}.settings", folder.trim_end_matches('/'));
    let mut app = App::new(vec![], None);
    app.set_both(crate::both);
    let start = std::fs::read(&kept).ok().and_then(|b| Config::decode_sealed(&b).map(|(c, _)| c));
    // The first time it follows the route of the file.
    app.restore(start.unwrap_or_else(|| Config { route: given.unwrap_or_default(), ..app.config() }));
    if online {
        app.wifi_demo();
        app.on_net(NetEvent::Online { name: "Home".into() }, 0);
    }
    hub.set_library(lib.clone());
    hub.version(format!("{} (simulator)", env!("CARGO_PKG_VERSION")));
    let l = TcpListener::bind(("127.0.0.1", port)).map_err(|e| format!("port {port}: {e}"))?;
    println!("open http://127.0.0.1:{port}/sim/   (Ctrl-C ends it; the password of \"Home\" is \"password\")");
    println!("the storage chip is the folder {folder}, the settings are in {kept}");
    let h = hub.clone();
    std::thread::spawn(move || loop {
        // Here the code protects nothing, so guessing wrong only pauses it.
        let _ = l.try_clone().and_then(|l| serve(l, "sim", h.clone(), Arc::new(AtomicBool::new(false)), || {}));
    });
    let (tx, rx) = channel::<NetEvent>();
    // Its own thread, as on the unit.
    let (jobs, work) = channel::<Request>();
    let (answers, desk_lib) = (tx.clone(), lib.clone());
    std::thread::spawn(move || {
        let mut desk = Desk::new(Some(desk_lib));
        let mut fetch = |u: &str| curl(&["--compressed".into(), u.into()]).ok_or_else(|| "No answer".to_string());
        for r in work {
            desk.answer(r, &mut fetch, |e| {
                let _ = answers.send(e);
            });
        }
    });
    let stop = Arc::new(AtomicBool::new(false));
    let start = Instant::now();
    let mut px = vec![0u16; SCREEN_W * SCREEN_H];
    let (mut second, mut last) = (u32::MAX, String::new());
    // Sensors that are not there, to be found under Menu, Sensors: four over Bluetooth, three over ANT+.
    let (mut pretend, mut air) = (velo_core::sensors::Pretend::default(), velo_core::ant::Air::default());
    // And an iPhone that can be paired, under Menu, Settings, Phone.
    let mut iphone = velo_core::iphone::Pretend::default();
    app.on_battery(82, false);
    app.on_millivolts(3940);
    app.power.history = lib.battery(30 << 10);
    app.set_maps(lib.atlas(), lib.heights());
    app.request_storage();
    loop {
        let now = start.elapsed().as_millis() as u32;
        while let Some(i) = hub.next_input() {
            match i {
                // This loopback-only browser is the local touchscreen and buttons of the simulated unit.
                Input::Touch(p) => app.on_touch(&p, now),
                Input::Button(b) => app.on_button(b, Press::Click, now),
                Input::Hold(b) => {
                    app.on_button(b, Press::Held, now);
                    app.on_button(b, Press::Released, now);
                },
                Input::Setup(s) => app.take_setup(*s),
                Input::Ride(n) => app.request_route(&n),
                Input::GetSquare(s) => app.get_square(s, now),
                Input::StopDownload => app.stop_download(),
                Input::Whole(id, update) => app.get_whole(id, update, now),
                Input::WholeSize(id) => app.ask_size(id),
                Input::Regions => drop(jobs.send(Request::Regions)),
                Input::Outline(id) => {
                    let _ = jobs.send(Request::Outline(Region::known(id)));
                    app.request_storage();
                }
                Input::DeleteRegions(ids) => drop(jobs.send(Request::DeleteRegions(ids))),
                Input::UpdateAll => app.update_all(now),
                Input::Heights => app.get_heights(now),
                Input::TakeRides => app.take_rides(),
                Input::ShowRide(name) => app.show_ride(name),
                Input::ForgetRegion(id) => drop(jobs.send(Request::ForgetRegion(id))),
                Input::StorageChanged => app.request_storage(),
                Input::Renamed(from, to) => app.route_renamed(&from, &to),
                Input::Visitor(from) => app.on_visitor(&from, now),
                Input::Find(t) => app.look_for(&t),
                Input::Demo(on) => app.set(velo_core::dev::Setting::Demo, on),
                Input::Note(l) => hub.log(&l),
                Input::Tone(t) => hub.log(&format!("buzzer: tone {t}")),
                Input::Bench => {
                    static T0: std::sync::LazyLock<Instant> = std::sync::LazyLock::new(Instant::now);
                    velo_core::bench::run(&mut px, || T0.elapsed().as_micros() as u32, |l| hub.log(&l));
                    velo_core::bench::views(&mut app, &mut px, || T0.elapsed().as_micros() as u32, now, None, |l| hub.log(&l));
                    app.dirty = true;
                }
            }
        }
        for e in rx.try_iter() {
            app.on_net(e, now);
        }
        if let Some(a) = hub.arriving_news() {
            app.on_net(NetEvent::Arriving(a), now);
        }
        if now / 1000 != second {
            second = now / 1000;
            let f = gps(second);
            let bluetooth = pretend.step(&app.wanted_sensors(), f.map_or(0.0, |f| f.speed_mps));
            for e in bluetooth.into_iter().chain(air.step(app.wanted_ant(), now)) {
                app.on_sensor(e, now);
            }
            for e in iphone.step(&app.wanted_phone()) {
                app.on_phone(e, now);
            }
            if let Some(f) = f {
                app.on_fix(f, now);
            }
            hub.state(app.state_json());
            hub.setup(app.setup_file());
        }
        app.tick(now);
        while let Some(r) = app.next_request() {
            let what = match &r {
                Request::Download(p) => format!("download {} tiles", p.tiles.len()),
                Request::Save(_) => "save".into(),
                Request::Log(_) => "ride log".into(),
                r => format!("{r:?}"),
            };
            if what != last {
                hub.log(&what);
                last = what;
            }
            let say = |ms: u64, e: NetEvent| {
                let tx = tx.clone();
                std::thread::spawn(move || {
                    std::thread::sleep(Duration::from_millis(ms));
                    let _ = tx.send(e);
                });
            };
            match r {
                r if Desk::takes(&r) => drop(jobs.send(r)),
                Request::Scan => {
                    let n = |name: &str, bars, locked| Network { name: name.into(), bars, locked };
                    say(1200, NetEvent::Networks(vec![n("Home", 4, true), n("Café Central", 3, false), n("Neighbour 5G", 1, true)]));
                }
                Request::Join(name, p) if name == "Home" && p.0 != "password" => say(1500, NetEvent::Failed("Wrong password".into())),
                Request::Join(name, _) => say(900, NetEvent::Online { name }),
                Request::Download(plan) => {
                    stop.store(false, Relaxed);
                    let (tx, stop, lib) = (tx.clone(), stop.clone(), lib.clone());
                    std::thread::spawn(move || {
                        let r = download(*plan, &lib, &tx, &stop);
                        let _ = tx.send(NetEvent::Finished(r));
                    });
                }
                Request::Whole { id, update } => {
                    stop.store(false, Relaxed);
                    let (tx, stop, lib) = (tx.clone(), stop.clone(), lib.clone());
                    std::thread::spawn(move || {
                        let tries = lib.job().filter(|j| j.id == id).map_or(0, |j| j.tries) + 1;
                        lib.save_job(Some(&Job { id: id.clone(), update, tries }));
                        let r = crate::whole::fetch(&lib, &id, update, &stop, &|w| drop(tx.send(NetEvent::Whole(w))));
                        if r.is_ok() {
                            lib.save_job(None);
                        }
                        let _ = tx.send(NetEvent::Finished(r));
                    });
                }
                Request::Heights => {
                    stop.store(false, Relaxed);
                    let (tx, stop, lib) = (tx.clone(), stop.clone(), lib.clone());
                    std::thread::spawn(move || {
                        let r = crate::ground::fetch(&lib, &lib.without_heights(), &mut |done, total| {
                            let _ = tx.send(NetEvent::Progress { done, total, bytes: done * 560_000 });
                            !stop.load(Relaxed)
                        });
                        let _ = tx.send(NetEvent::Finished(r.map(|n| format!("Elevation added: {n} squares"))));
                    });
                }
                Request::GetLetters(files) => {
                    stop.store(false, Relaxed);
                    let (tx, stop, lib) = (tx.clone(), stop.clone(), lib.clone());
                    std::thread::spawn(move || {
                        let r = crate::store::letters(&lib, files, &|done, total| {
                            let _ = tx.send(NetEvent::Progress { done, total, bytes: done * 1000 });
                            !stop.load(Relaxed)
                        });
                        let _ = tx.send(NetEvent::Finished(r.map(|_| if files > 1 { "Letters and emoji downloaded" } else { "Letters downloaded" }.into())));
                    });
                }
                Request::WholeSize(id) => {
                    let (tx, lib) = (tx.clone(), lib.clone());
                    std::thread::spawn(move || {
                        let r = crate::whole::size(&lib, &id);
                        let _ = tx.send(NetEvent::WholeSize(id, r));
                    });
                }
                Request::StopDownload => stop.store(true, Relaxed),
                Request::Save(c) => {
                    // This radio is simulated. Never keep a password typed into its keyboard.
                    if let Err(e) = std::fs::write(&kept, c.encode_sealed(Default::default())) {
                        hub.log(&format!("settings: {e}"));
                    }
                }
                Request::OpenMaps => app.set_maps(lib.atlas(), lib.heights()),
                Request::OpenRidden => app.set_ridden(lib.ridden()),
                Request::WebPage(code) => say(300, NetEvent::WebPage(code.map(|_| format!("127.0.0.1:{port}/sim")))),
                Request::PhoneAnswer(same) => iphone.answer(same),
                Request::PhoneCall { uid, answer } => iphone.act(uid, answer),
                Request::PhoneKey(k) => iphone.key(k),
                Request::SwitchOff => return Ok(()),
                _ => {}
            }
        }
        if app.dirty {
            let t = Instant::now();
            app.draw(&mut Canvas::new(&mut px, SCREEN_W, SCREEN_H), now);
            let us = t.elapsed().as_micros() as u32;
            app.on_frame(FrameTimes { draw_us: us, send_us: 0, free: None }, now);
            hub.figures(format!("draw {us} us\nscale {:.1} m per pixel", app.scale()));
        }
        if hub.wanted() {
            hub.publish(&px);
        }
        std::thread::sleep(Duration::from_millis(8));
    }
}
