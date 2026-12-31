//! What the main task does again and again: takes what has happened, lets the app think, and draws at most one picture.
use crate::*;
use library::post::RecvTimeoutError;
use serial::Ask;
use velo_core::dev::FrameTimes;
use velo_core::regions::Region;
use web_page::Input;

/// How long to wait for news when there is nothing to draw. Fingers, buttons, positions and sensors end the wait at once; it is
/// for what the app does by itself, and shorter while a browser may ask for something.
const WAIT_MS: [u64; 2] = [50, 20];
/// After so long without a crash the start counts as a good one.
const PROVEN_MS: u32 = 60_000;

pub struct Rounds {
    screen: Option<Display>,
    frame: Frame,
    began: u32,
    proven: bool,
    /// The battery saver has nothing to show, and the screen is black.
    black: bool,
    receiving: Option<u8>,
    asked: updates::Asked,
    busy: clocks::Busy,
    logged: u32,
    figures_at: u32,
    noted: Noted,
    times: FrameTimes,
}

impl Rounds {
    pub fn new(screen: Option<Display>, frame: Frame) -> Self {
        Self { screen, frame, began: now_ms(), proven: false, black: false, receiving: None, asked: Default::default(), busy: clocks::Busy::new(), logged: 0, figures_at: 0, noted: Noted::default(), times: FrameTimes::default() }
    }

    pub fn go(&mut self, u: &mut Unit, rx: &Receiver<Event>) {
        guard::round();
        Self::listen(u, rx);
        let now = now_ms();
        while let Some(i) = HUB.next_input() {
            self.input(i, u, now);
        }
        self.updates(u, now);
        u.app.tick(now);
        u.perform();
        u.sensors();
        u.finish_off(now);
        // Without a finger that could do something, the glass is asked less often.
        touch::calm(u.app.glass_locked() || u.app.dark() || !u.lit(now));
        if u.power == Power::ChargingOnly {
            return self.charging(u, now);
        }
        if !u.lit(now) {
            if let Some(d) = self.screen.as_mut() {
                d.backlight(0);
            }
            return std::thread::sleep(Duration::from_millis(20));
        }
        if u.app.dark() {
            self.blacken();
        } else {
            self.picture(u, now);
        }
        self.noted.look(u, now);
        if passed(now, self.figures_at) > 1000 {
            self.figures_at = now;
            self.each_second(u, now);
        }
        if let Some(d) = self.screen.as_mut() {
            d.backlight(u.app.backlight());
        }
    }

    /// Everything that has happened. Waits a little if that is nothing.
    fn listen(u: &mut Unit, rx: &Receiver<Event>) {
        let mut wait = if u.app.dirty && !u.app.dark() { 0 } else { WAIT_MS[u.app.web_page_on() as usize] };
        loop {
            match rx.recv_timeout(Duration::from_millis(wait)) {
                Ok(e) => u.handle(e),
                Err(RecvTimeoutError::Timeout) => break,
                Err(RecvTimeoutError::Disconnected) => {
                    std::thread::sleep(Duration::from_millis(20));
                    break;
                }
            }
            wait = 0;
        }
    }

    /// What somebody has done on the web page.
    #[inline(never)]
    fn input(&mut self, i: Input, u: &mut Unit, now: u32) {
        match i {
            #[cfg(feature = "emulator")]
            Input::Touch(p) if p.len() == 2 && p[0] == (0, 0) && p[1].0 == 239 && emulator::trouble(p[1].1, u) => {}
            Input::Touch(p) => u.app.on_remote_touch(&p, now),
            Input::Button(b) => u.app.on_remote_button(b, Press::Click, now),
            Input::Visitor(from) => u.app.on_visitor(&from, now),
            Input::Hold(b) => {
                u.app.on_remote_button(b, Press::Held, now);
                u.app.on_remote_button(b, Press::Released, now);
            }
            Input::Setup(s) => u.app.take_setup(*s),
            Input::Ride(n) => u.app.request_route(&n),
            Input::GetSquare(s) => u.app.get_square(s, now),
            Input::StopDownload => u.app.stop_download(),
            Input::Whole(id, update) => u.app.get_whole(id, update, now),
            Input::WholeSize(id) => u.app.ask_size(id),
            Input::Regions => u.net.send(Cmd::Desk(Request::Regions)),
            Input::Outline(id) => {
                u.net.send(Cmd::Desk(Request::Outline(Region::known(id))));
                u.app.request_storage();
            }
            Input::ForgetRegion(id) => u.net.send(Cmd::Desk(Request::ForgetRegion(id))),
            Input::DeleteRegions(ids) => u.net.send(Cmd::Desk(Request::DeleteRegions(ids))),
            Input::UpdateAll => u.app.update_all(now),
            Input::Heights => u.app.get_heights(now),
            Input::TakeRides => u.app.take_rides(),
            Input::ShowRide(name) => u.app.show_ride(name),
            Input::StorageChanged => u.app.request_storage(),
            Input::Renamed(from, to) => u.app.route_renamed(&from, &to),
            Input::Find(t) => u.app.look_for(&t),
            Input::Demo(on) => u.app.set(velo_core::dev::Setting::Demo, on),
            Input::Note(l) => log!("{l}"),
            Input::Tone(t) => {
                log!("buzzer: tone {t}");
                let _ = u.ask.send(Ask::Tone(t));
            }
            Input::Bench => {
                velo_core::bench::run(self.frame.pixels_mut(), || now_us() as u32, |l| log!("{l}"));
                velo_core::bench::views(&mut u.app, self.frame.pixels_mut(), || now_us() as u32, now, Some(counters::COUNTER), |l| log!("{l}"));
                if let Some(l) = u.library.clone() {
                    chip::speed(l);
                }
                u.app.dirty = true;
            }
        }
    }

    /// Maps and new versions that arrive, and the questions about them.
    #[inline(never)]
    fn updates(&mut self, u: &mut Unit, now: u32) {
        if !self.proven && now.wrapping_sub(self.began) > PROVEN_MS {
            self.proven = true;
            guard::healthy();
            u.app.set_resume(false);
        }
        if HUB.receiving() != self.receiving {
            self.receiving = HUB.receiving();
            u.app.on_net(NetEvent::Update(self.receiving), now);
        }
        if let Some(a) = HUB.arriving_news() {
            u.app.on_net(NetEvent::Arriving(a), now);
        }
        self.asked.step(u, now);
        if let Some(up) = HUB.take_update().or_else(|| u.fetched.take()) {
            u.update(up);
        }
        if u.offered.is_some() {
            let (screen, frame) = (&mut self.screen, &mut self.frame);
            u.answered(|app| {
                app.draw(&mut Canvas::new(frame.pixels_mut(), SCREEN_W, SCREEN_H), now);
                if let Some(d) = screen.as_mut() {
                    d.show(frame);
                }
            });
        }
    }

    /// Off, but for the charge: that can be seen for some seconds.
    fn charging(&mut self, u: &mut Unit, now: u32) {
        let shown = u.app.charge_shown(now);
        let new = shown && u.app.dirty;
        if new {
            u.app.draw_charge(&mut Canvas::new(self.frame.pixels_mut(), SCREEN_W, SCREEN_H), now);
        }
        if let Some(d) = self.screen.as_mut() {
            if new {
                d.show(&self.frame);
            }
            d.backlight(if shown { velo_core::charge::LIGHT } else { 0 });
        }
        std::thread::sleep(Duration::from_millis(20));
    }

    /// In the sun a screen without light may still show something. That must not be the speed of ten minutes ago.
    fn blacken(&mut self) {
        if !std::mem::replace(&mut self.black, true) {
            self.frame.pixels_mut().fill(0);
            if let Some(d) = self.screen.as_mut() {
                d.show(&self.frame);
            }
        }
    }

    /// One picture, if anything on it has changed: for the screen, and for the browser that watches.
    fn picture(&mut self, u: &mut Unit, now: u32) {
        if u.app.dirty {
            self.black = false;
            let t0 = now_us();
            u.app.draw(&mut Canvas::new(self.frame.pixels_mut(), SCREEN_W, SCREEN_H), now);
            let t1 = now_us();
            if let Some(d) = self.screen.as_mut() {
                d.show(&self.frame);
            }
            let t2 = now_us();
            self.times = FrameTimes { draw_us: (t1 - t0) as u32, send_us: (t2 - t1) as u32, free: Some(free_kb()) };
            u.app.on_frame(self.times, now_ms());
            // The first few frames, so the log shows the speed without the display being switched on.
            if self.logged < 5 {
                self.logged += 1;
                log!("frame: draw {} us, send {} us, free {:?} KB", self.times.draw_us, self.times.send_us, free_kb());
            }
        }
        // The page may still be answering for a moment after it was switched off; it gets no more pictures.
        if HUB.wanted() && (u.app.web_page_on() || cfg!(feature = "bluetooth")) {
            HUB.publish(self.frame.pixels());
        }
    }

    /// The memory, the battery, and what the web page says about both.
    #[inline(never)]
    fn each_second(&mut self, u: &mut Unit, now: u32) {
        u.app.power.busy(self.busy.since());
        if let Some(n) = heap::short() {
            let (left, used, waited) = heap::state();
            log!("memory: {n} bytes did not fit any more, the map's tiles are let go ({} KB); {left} KB of the reserve are free, it was needed {used} times, {waited} times somebody had to wait", u.app.map_bytes() >> 10);
            u.app.save_memory();
        }
        u.app.set_free(free_kb().1 as usize * 1024);
        journal::enable(u.app.settings.on(velo_core::dev::Setting::Log));
        let (a, b) = free_kb();
        HUB.state(u.app.state_json());
        HUB.setup(u.app.setup_file());
        HUB.figures(format!(
            "last frame: draw {:.1} ms, send {:.1} ms\n{}\nfree memory: {a} KB internal, {b} KB external, {} bytes of stack\nof it, in KB: {}\nrunning for {} s, power {:?}, light {} (sensor {})",
            self.times.draw_us as f32 / 1000.0,
            self.times.send_us as f32 / 1000.0,
            u.app.stages(),
            stack_left(),
            velo_core::memory::table(),
            now / 1000,
            u.power,
            percent(Some(u.app.backlight() / 10)),
            percent(u.light.map(u16::from))
        ));
    }
}

/// What goes only into the log file: where the rider is in the menus, and now and then the memory.
#[derive(Default)]
struct Noted {
    place: String,
    at: u32,
    least: u32,
}
impl Noted {
    fn look(&mut self, u: &Unit, now: u32) {
        let place = u.app.place();
        if place != self.place {
            journal::line(&format!("screen: {place}"));
            self.place = place;
        }
        // SAFETY: queries.
        let (fast, slow, least) = unsafe {
            let kb = |v: usize| v as u32 / 1024;
            (kb(heap_caps_get_free_size(MALLOC_CAP_INTERNAL) as usize), kb(heap_caps_get_free_size(MALLOC_CAP_SPIRAM) as usize), kb(heap_caps_get_minimum_free_size(MALLOC_CAP_INTERNAL) as usize))
        };
        if passed(now, self.at) > 30_000 || (slow < self.least / 4 * 3 && slow < 3000) {
            (self.at, self.least) = (now, slow);
            // Only now: it goes through all of the memory, and nobody else gets any meanwhile.
            // SAFETY: a query.
            let piece = unsafe { heap_caps_get_largest_free_block(MALLOC_CAP_SPIRAM) } / 1024;
            journal::line(&format!("memory: {fast} KB internal, never less than {least}; {slow} KB external, largest piece {piece}; {}; stack never used: main {}{}; power {:?}, battery {:?}", velo_core::memory::table(), stack_left(), stacks(), u.power, u.battery.0));
        }
    }
}

fn percent(v: Option<u16>) -> String {
    v.map_or("unknown".into(), |v| format!("{v}%"))
}
