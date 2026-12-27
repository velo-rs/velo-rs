//! The app behind the screens: what is loaded, what is open, and what buttons, fingers and the network do to
//! it. All state that is not hardware lives here, so the unit and the simulator behave the same. The drawing is
//! in `faces` and `pages`, the riding in `guide`.
use crate::heights::{Heights, Sheet};
use crate::units::passed;
use crate::control;
use crate::downloads::{Arriving, Auxiliary, Getting};
use crate::dev::{FrameTimes, Meter, Setting, Settings};
use crate::fake::DEMO_MAP;
use crate::actions::{Watch, UNLOCK};
use crate::cells::Border;
use crate::faces::{inside, Alert, RANGES};
use crate::map_controls::Button as MapButton;
use crate::figures::Figure;
use crate::font::Fonts;
use crate::geo::Pt;
use crate::grid::FOOT_Y;
use crate::guide::{AutoZoom, Fake, Finder, Notice};
use crate::keyboard::Typed;
use crate::map::Atlas;
use crate::nav::{Entry, Navigator};
use crate::net::{Config, NetEvent, Network, Request, Secret, Wifi};
use crate::nmea::Fix;
use crate::nrf::Button;
use crate::online::square_at;
use crate::pages::{Open, Page, TITLE_H};
use crate::raster::{Canvas, P};
use crate::record::Recorder;
use crate::regions::{Outline, Region};
use crate::render::{MapRenderer, View};
use crate::ride::{Ride, Stage};
use crate::sensors::Sensors;
use crate::route::Route;
use crate::setup::Setup;
use crate::storage::Storage;
use crate::theme::Theme;
use alloc::{boxed::Box, collections::VecDeque, format, string::String, vec::Vec};

/// The steps of the zoom buttons, in metres per pixel. Pinching stops anywhere in between.
pub(crate) const SCALES: [f32; 8] = [1.5, 2.5, 4.0, 7.0, 13.0, 24.0, 48.0, 95.0];
const DEFAULT_SCALE: f32 = 4.0;
const CLOSEST: f32 = 0.8;
pub(crate) const WIDEST: f32 = 130.0;
pub(crate) const STATUS_H: i32 = 20;

/// A finger that moves less than this is a tap.
const SLOP: f32 = 9.0;
const TAP_MS: u32 = 450;
const DOUBLE_TAP_MS: u32 = 350;
const HOLD_MS: u32 = 650;
/// With nothing going on, Wi-Fi goes off again after this long, to save the battery.
const WIFI_IDLE_MS: u32 = 180_000;
/// How long another climb than one's own is shown after the last tap.
pub(crate) const PEEK_MS: u32 = 15_000;
/// How long settings have to stay as they are before they are written.
const SAVE_MS: u32 = 2_500;
/// How long to wait before the known network is tried again: the first time, the second, and so on.
const AGAIN_MS: [u32; 4] = [4_000, 10_000, 30_000, 60_000];
/// Counts for the developer displays.
#[derive(Default)]
pub struct Gauges {
    pub tiles: usize,
    /// Tiles that had to be decoded for this frame.
    pub tiles_read: usize,
    pub shapes: usize,
    pub points: usize,
    pub level: usize,
    pub mpp: f32,
    pub fingers: Vec<(i32, i32)>,
    pub most_fingers: usize,
}

/// Which card: its kind, the turn it is about, and whether it belongs to a way that was looked for.
pub(crate) type Key = (crate::guide::Hint, usize, bool);

/// What the fingers are doing, decided by where they came down.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Zone {
    Map,
    /// The figures and the height profile: sideways to the next face.
    Swipe,
    /// From the top edge: pulls the control centre down.
    Edge,
    /// On a page, which was scrolled this far.
    Page(f32),
    /// On the squares of a region.
    Grid,
    /// On the card with the next turn: up or sideways sends it away.
    Card,
    /// In the page editor: on a border, which moves with the finger, or on a cell, which can be taken to another.
    Border(Border),
    Cell(usize),
    Keys,
    Control,
    Slider,
    /// It has done its work; the rest of the movement means nothing.
    Done,
}

/// The fingers now on the glass.
pub(crate) struct Gesture {
    zone: Zone,
    from: P,
    began: u32,
    /// Middle of the fingers, and how far apart they are (0 for one finger).
    mid: P,
    spread: f32,
    /// How far apart they were at first.
    first_spread: f32,
    moved: bool,
}

/// The map while it is held somewhere other than on the rider.
#[derive(Clone, Copy)]
pub struct Look {
    pub centre: Pt,
    /// Fixed when the map is first moved, so it does not turn under the finger as the rider does.
    pub(crate) up: f32,
    pub(crate) touched: u32,
    /// It shows all of a way, as nobody has moved it or changed its scale since.
    pub(crate) whole: bool,
}

/// A question that is answered with one tap.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Ask {
    StartRide,
    GoOn,
    TurnRoute,
    Wifi,
    Web,
}
impl Ask {
    pub(crate) fn yes(self) -> &'static str {
        match self {
            Ask::StartRide => "Start",
            Ask::GoOn => "Resume",
            Ask::TurnRoute => "Reverse",
            Ask::Wifi | Ask::Web => "Wi-Fi",
        }
    }
}

/// What belongs to the rider, put aside while the demo is shown.
pub(crate) struct Own {
    nav: Option<Navigator>,
    pub(crate) route: String,
    pub(crate) ride: Ride,
}

pub struct App<'a> {
    pub(crate) map: MapRenderer<'a>,
    pub nav: Option<Navigator>,
    /// Name of the route on the storage chip, with "<" before it if ridden backwards.
    pub(crate) route_name: String,
    /// What ways should be like.
    pub(crate) lean: crate::roads::Lean,
    pub(crate) goals: crate::goals::Goals,
    /// The rider was asked whether to turn the loop round.
    pub(crate) asked_way: bool,
    /// The loop that is being opened keeps its own end.
    pub(crate) keep_drawn: bool,
    /// After a restart: the route of before is here, and the ride goes on.
    pub(crate) reliving: (bool, bool),
    /// The route of before the restart was asked for.
    restoring: bool,
    pub(crate) finder: Finder,
    pub(crate) ride: Ride,
    pub(crate) setup: Setup,
    /// The page of the profile that is shown, and how many cells of it if it is fewer than all.
    pub(crate) at: usize,
    pub(crate) fewer: Option<usize>,
    /// A small map can temporarily fill the screen without changing the saved grid.
    pub(crate) map_expanded: bool,
    /// The card there would be now, how urgent it is and since when; and the one that was sent away.
    pub(crate) hint: Option<((Key, u8), u32)>,
    /// The bend that is too sharp for the speed, and the last one that was told of: where it is tightest.
    pub(crate) bend: Option<crate::bends::Warning>,
    pub(crate) bend_said: Option<f32>,
    pub(crate) hushed: Option<Key>,
    pub(crate) sensors: Sensors,
    pub(crate) phone: crate::phone::Phone,
    pub(crate) gear: Option<crate::sensors::Gear>,
    pub(crate) behind: crate::behind::Watch,
    pub power: crate::power::Power,
    pub(crate) clock: crate::clock::Clock,
    /// There was no position when the receiver first spoke.
    pub(crate) waited: bool,
    /// The climb the rider is on, and the page to go back to after it; the same for a look at the map.
    pub(crate) climbing: Option<usize>,
    /// Another climb that is being looked at: which one, where it begins, and since when.
    pub(crate) peek: Option<(usize, f32, u32)>,
    pub(crate) before_climb: Option<usize>,
    pub(crate) before_map: Option<usize>,
    pub(crate) alert: Option<Alert>,
    pub(crate) watch: Watch,
    pub(crate) rec: Recorder,
    /// The scale before the whole route was shown.
    pub(crate) whole: Option<f32>,
    pub(crate) celsius: Option<f32>,
    /// How much of the route the profile shows: an index into `RANGES`.
    pub(crate) range: usize,
    pub(crate) zoom: AutoZoom,
    pub(crate) pin: Option<Pt>,
    pub(crate) zone: crate::zones::Choice,
    /// Where and when the zone was last looked up.
    pub(crate) zone_from: Option<(Pt, u32)>,
    /// When `tick` was last called.
    pub(crate) now: u32,
    pub(crate) fonts: Fonts,
    pub(crate) mpp: f32,
    pub settings: Settings,
    /// The open pages, the last one on top. Empty shows the map.
    pub(crate) pages: Vec<Open>,
    /// The computer may change files next time. Not kept.
    pub(crate) cable_changes: bool,
    pub(crate) control: bool,
    /// The tile of the control centre that the buttons are on.
    pub(crate) tile: Option<usize>,
    /// When it was last touched, or a button pressed for it.
    pub(crate) control_at: u32,
    /// The button that is being held, and when it last said so.
    pub(crate) held: Option<(Button, u32)>,
    /// The button that is being held gave the touch back; it does nothing else until it is let go.
    pub(crate) unlocking: bool,
    /// Since when it stands still and nobody touches it.
    pub(crate) stood: Option<u32>,
    /// Whether the last thing used was a button, not a finger; and when a button has opened the page that is open.
    pub by_button: bool,
    pub(crate) opened: Option<u32>,
    /// Touch is ignored until a button is pressed: rain, or a pocket.
    pub(crate) locked: bool,
    /// What covers the screen for a moment; see `curtain`.
    pub(crate) logo: Option<crate::curtain::Logo>,
    pub(crate) leaving: Option<crate::curtain::Leaving>,
    /// The unit is off and charges; since when that can be seen, and when it was drawn last.
    pub(crate) charge: Option<u32>,
    pub(crate) charge_drawn: u32,
    /// An update waits for a yes.
    pub(crate) consent: Option<crate::consent::Consent>,
    /// Who has had the web page open since it was switched on.
    pub(crate) visitors: Vec<String>,
    pub(crate) version: String,
    /// Whether the rider wants Wi-Fi on. It may still rest when nothing uses it, or give way to the sensors.
    pub(crate) wifi_wanted: bool,
    /// Settings have changed: when that was noticed. They are written once things have calmed down.
    unsaved: Option<Option<u32>>,
    pub(crate) brightness: u8,
    pub(crate) eye: crate::light::Eye,
    pub(crate) wifi: Wifi,
    pub(crate) networks: Vec<Network>,
    /// The network that is remembered, and the one being tried.
    pub(crate) known: Option<(String, Secret)>,
    trying: Option<(String, Secret)>,
    /// When joining it failed, if it is to be tried again, and how often that has been done since it last worked.
    pub(crate) again: Option<u32>,
    retries: u8,
    wifi_used: u32,
    /// Tiles done, tiles in all, bytes received.
    pub(crate) progress: Option<(usize, usize, usize)>,
    /// The square that is being downloaded, and those that come after it.
    pub(crate) fetching: Option<(u32, u32)>,
    /// The menu came by itself, and since when one has been riding with it.
    pub(crate) greeting: Option<Option<u32>>,
    pub(crate) welcome: bool,
    pub(crate) queue: VecDeque<(u32, u32)>,
    /// All of a region is on its way.
    pub(crate) getting: Option<Getting>,
    pub(crate) arriving: Option<Arriving>,
    /// The regions still to be looked at for newer maps.
    pub(crate) updates: VecDeque<String>,
    pub(crate) auxiliary: Option<Auxiliary>,
    /// When the screen was drawn last.
    pub(crate) drawn_at: u32,
    /// When to go on with the download of a region that was interrupted.
    pub(crate) resume_at: Option<u32>,
    /// How much there would be to fetch for the one that was looked at last.
    pub(crate) whole_size: Option<(String, Result<u64, String>)>,
    pub(crate) regions: Vec<Region>,
    pub(crate) outline: Option<Outline>,
    /// The square chosen on the page of a region.
    pub(crate) square: Option<(u32, u32)>,
    /// Why the list or the outline of a region is not there.
    pub(crate) region_note: Option<String>,
    pub(crate) debug_at: Option<String>,
    pub(crate) outbox: VecDeque<Request>,
    saved: Config,
    pub(crate) meter: Meter,
    pub(crate) gauges: Gauges,
    pub(crate) fix: Fix,
    pub(crate) fix_at: Option<u32>,
    /// Where they probably are while the satellites are not heard.
    pub(crate) reckon: crate::reckon::Reckon,
    pub(crate) pos: Option<Pt>,
    pub(crate) course: Option<f32>,
    pub(crate) look: Option<Look>,
    pub(crate) gesture: Option<Gesture>,
    pub(crate) last_tap: Option<(P, u32)>,
    pub(crate) battery: Option<(u8, bool)>,
    /// The made-up ride of the demo, or the preview of a route.
    pub(crate) fake: Option<Fake>,
    /// The web page's code, kept so that its address stays the same; and whether it reopens after a restart.
    code: u32,
    resume: bool,
    pub(crate) own: Option<Own>,
    pub(crate) storage: Option<Storage>,
    /// The state of the storage chip that the open maps belong to.
    pub(crate) maps_of: u32,
    /// The ride one looks at.
    pub(crate) story: Option<crate::story::Told>,
    /// Regions chosen to be deleted.
    pub(crate) marked: alloc::collections::BTreeSet<String>,
    /// Percent of an update received; 100 while it is being written.
    pub(crate) update: Option<u8>,
    /// Smoothed speed for the arrival estimate.
    pub(crate) pace: crate::pace::Pace,
    /// When that was last worked out, and for how many metres.
    pub(crate) paced: Option<(u32, f32)>,
    /// The last hint given: on a way that was looked for or not, which turn, and which of its two hints.
    pub(crate) beeped: Option<(bool, usize, u8)>,
    pub(crate) was_off: bool,
    /// When it last beeped for leaving the route.
    pub(crate) lost_said: Option<u32>,
    pub(crate) message: Option<(String, u32)>,
    pub dirty: bool,
}

impl<'a> App<'a> {
    pub fn new(maps: impl Into<Atlas<'a>>, route: Option<Route>) -> Self {
        let mut a = Self {
            map: MapRenderer::new(maps),
            nav: route.map(Navigator::new),
            route_name: String::new(),
            lean: Default::default(),
            goals: Default::default(),
            asked_way: false,
            keep_drawn: false,
            reliving: (false, false),
            restoring: false,
            finder: Finder::default(),
            ride: Ride::default(),
            setup: Setup::default(),
            at: 0,
            fewer: None,
            map_expanded: false,
            hint: None,
            bend: None,
            bend_said: None,
            hushed: None,
            sensors: Sensors::default(),
            phone: Default::default(),
            gear: None,
            behind: Default::default(),
            power: Default::default(),
            clock: Default::default(),
            waited: false,
            climbing: None,
            peek: None,
            before_climb: None,
            before_map: None,
            alert: None,
            watch: Watch::default(),
            rec: Recorder::default(),
            whole: None,
            celsius: None,
            range: 1,
            zoom: AutoZoom::default(),
            pin: None,
            zone: Default::default(),
            zone_from: None,
            now: 0,
            fonts: Fonts::load(),
            logo: None,
            leaving: None,
            charge: None,
            charge_drawn: 0,
            consent: None,
            visitors: Vec::new(),
            version: crate::curtain::version(),
            wifi_wanted: false,
            unsaved: None,
            mpp: DEFAULT_SCALE,
            settings: Settings::default(),
            pages: Vec::new(),
            cable_changes: false,
            control: false,
            tile: None,
            control_at: 0,
            held: None,
            unlocking: false,
            stood: None,
            // It is turned on with one.
            by_button: true,
            opened: None,
            locked: false,
            brightness: 60,
            eye: Default::default(),
            wifi: Wifi::Off,
            networks: Vec::new(),
            known: None,
            trying: None,
            again: None,
            retries: 0,
            wifi_used: 0,
            progress: None,
            fetching: None,
            greeting: None,
            welcome: false,
            queue: VecDeque::new(),
            getting: None,
            arriving: None,
            updates: VecDeque::new(),
            auxiliary: None,
            drawn_at: 0,
            resume_at: None,
            whole_size: None,
            regions: Vec::new(),
            outline: None,
            square: None,
            region_note: None,
            debug_at: None,
            outbox: VecDeque::new(),
            saved: Config::default(),
            meter: Meter::default(),
            gauges: Gauges::default(),
            fix: Fix::default(),
            fix_at: None,
            reckon: Default::default(),
            pos: None,
            course: None,
            look: None,
            gesture: None,
            last_tap: None,
            battery: None,
            fake: None,
            code: 0,
            resume: false,
            own: None,
            storage: None,
            maps_of: 0,
            story: None,
            marked: Default::default(),
            update: None,
            pace: Default::default(),
            paced: None,
            beeped: None,
            was_off: false,
            lost_said: None,
            message: None,
            dirty: true,
        };
        a.settings.take_profile(a.setup.profile().switches);
        a.ride = a.new_ride();
        a.saved = a.config();
        a
    }

    pub fn set(&mut self, which: Setting, on: bool) {
        if self.settings.on(which) != on {
            self.toggle(which);
        }
    }
    /// Changes a switch, with whatever that brings about.
    pub fn toggle(&mut self, which: Setting) {
        if !which.available() {
            return;
        }
        // A dismissed request to pause the sensors must leave the page off.
        if which == Setting::DebugPage && !self.debugging() && self.wifi == Wifi::Off && self.sensor_in_use() {
            self.ask_wifi(Ask::Web);
            return;
        }
        self.settings.toggle(which);
        if which == Setting::Sound {
            // So that one hears what it is about.
            self.play(crate::sound::Sound::Tap);
        }
        self.dirty = true;
        let on = self.settings.on(which);
        if which == Setting::Demo {
            // Coming and going: neither may the demo show where the unit really is, nor may a made-up position be
            // taken for a real one afterwards.
            self.forget_position();
            self.show_demo(on);
            self.fake = on.then(Fake::default);
        }
        if which == Setting::DebugPage {
            self.debug_at = None;
            self.visitors.clear();
            self.send(Request::DebugPage(on.then_some(self.code)));
            if on && self.wifi == Wifi::Off {
                self.wifi_on();
            }
        }
    }

    pub(crate) fn send(&mut self, r: Request) {
        self.outbox.push_back(r);
    }
    /// What the hardware should do next. Ask until there is nothing left.
    pub fn next_request(&mut self) -> Option<Request> {
        self.outbox.pop_front()
    }

    /// Takes over what was saved before the restart.
    pub fn restore(&mut self, c: Config) {
        self.settings.restore(c.settings);
        self.brightness = c.brightness.clamp(control::DARKEST, 100);
        self.known = c.network.clone();
        self.code = c.code;
        self.resume = c.resume;
        self.zone = c.zone;
        self.pin = c.pin;
        self.lean = crate::roads::Lean::ALL[c.lean as usize % 3];
        (self.goals.recent, self.goals.waiting) = (c.recent.clone(), c.heading);
        self.setup = c.setup.clone();
        self.setup_changed();
        self.sensors.known = c.sensors.clone();
        self.clock.known = c.clock;
        self.phone.known = c.phone.clone();
        self.fresh_ride();
        self.route_name = c.route.clone();
        if !c.route.is_empty() {
            self.restoring = true;
            self.send(Request::OpenRoute(c.route.clone()));
        }
        self.saved = c;
        self.dirty = true;
        if self.saved.wifi && self.known.is_some() {
            self.wifi_on();
        }
    }
    /// The number of the firmware; this library has its own.
    pub fn set_version(&mut self, v: &str) {
        self.version = v.into();
    }
    pub fn config(&self) -> Config {
        Config {
            settings: self.settings.kept(),
            brightness: self.brightness,
            network: self.known.clone(),
            code: self.code,
            resume: self.resume,
            route: self.own.as_ref().map_or(&self.route_name, |o| &o.route).clone(),
            zone: self.zone,
            pin: self.pin,
            setup: self.kept_setup(),
            sensors: self.sensors.known.clone(),
            wifi: self.wifi_wanted,
            lean: self.lean as u8,
            recent: self.goals.recent.clone(),
            heading: self.heading_somewhere(),
            clock: self.clock.known,
            phone: self.phone.known.clone(),
        }
    }
    /// How rides begin may have changed; one that has not begun follows.
    pub(crate) fn fresh_ride(&mut self) {
        let stage = self.new_ride().stage;
        let ride = self.own.as_mut().map_or(&mut self.ride, |o| &mut o.ride);
        if ride.metres == 0.0 && ride.stage != Stage::Paused {
            ride.stage = stage;
        }
    }
    /// The hardware side has chosen a code for the web page. It stays the same from now on.
    pub fn set_code(&mut self, code: u32) {
        self.code = code;
        self.save_settings();
    }
    pub(crate) fn new_code(&mut self) {
        self.debug_at = None;
        self.send(Request::DebugPage(Some(0)));
    }
    /// Whether the web page is to open by itself at the next start. Set around an update.
    pub fn set_resume(&mut self, on: bool) {
        self.resume = on;
        self.save_settings();
    }
    pub fn resumes(&self) -> bool {
        self.resume
    }
    pub fn downloading(&self) -> bool {
        self.progress.is_some() || self.arriving.is_some()
    }

    /// The rider is likely to change more: several changes are written once.
    pub(crate) fn save_soon(&mut self) {
        self.unsaved = Some(None);
    }
    pub(crate) fn save_settings(&mut self) {
        self.unsaved = None;
        let c = self.config();
        if c != self.saved {
            self.saved = c.clone();
            self.send(Request::Save(c));
        }
    }
    /// Hands over the maps on the storage chip, freshly opened.
    pub fn set_maps(&mut self, maps: impl Into<Atlas<'a>>, heights: Vec<Sheet<'a>>) {
        self.map.set_maps(maps.into());
        self.set_heights(heights);
    }
    pub fn set_heights(&mut self, heights: Vec<Sheet<'a>>) {
        if let Some(c) = &mut self.goals.choice {
            c.invalidate();
        }
        self.map.heights = Heights::new(heights);
        self.dirty = true;
    }

    /// The rider's route has been read, or could not be.
    fn on_route(&mut self, name: String, r: Result<Box<Route>, String>, now: u32) {
        let nav = match r {
            Ok(r) => {
                let mut n = Navigator::new(*r);
                n.as_drawn = core::mem::take(&mut self.keep_drawn);
                // Chosen in the middle of the ride along it: that has begun already.
                let ridden = !self.restoring && self.ride.metres > n.route.length() * 0.5;
                if ridden && self.ride.trail.iter().any(|p| p.units_to(n.route.pts[0]) * p.metres_per_unit() < 100.0) {
                    n.entry = Entry::Nearest;
                }
                // A loop may end where the ride began.
                if let Some(p) = self.own.as_ref().map_or(&self.ride, |o| &o.ride).trail.first() {
                    n.set_off(*p);
                }
                n
            }
            Err(why) => {
                self.say(&why, now);
                // It is not asked for again at the next start.
                let mine = self.own.as_mut().map_or(&mut self.route_name, |o| &mut o.route);
                if *mine == name {
                    mine.clear();
                    self.save_settings();
                }
                return;
            }
        };
        if let Some(o) = self.own.as_mut() {
            let (new, demo) = (o.route != name, name.trim_start_matches('<') == DEMO_MAP);
            let again = demo.then(|| nav.route.clone());
            (o.nav, o.route) = (Some(nav), name);
            if let Some(r) = again {
                // The one route that may be shown now as well, also backwards.
                self.start_demo(r);
                self.say("The demo begins again", now);
            } else if new {
                self.say("Ready once the demo is off", now);
            }
        } else {
            self.stop_preview();
            self.finder.forget();
            self.follow_rider();
            if self.route_name != name {
                self.say(&nav.route.name, now);
                self.nav = Some(nav);
                // All of it first: it may begin far from here, where the map would show nothing of it.
                self.overview(now);
            } else {
                self.nav = Some(nav);
            }
            self.route_name = name;
            self.beeped = None;
            (self.bend, self.bend_said) = (None, None);
            self.asked_way = false;
            if core::mem::take(&mut self.restoring) {
                self.reliving.0 = true;
                self.relive();
            }
        }
        self.restoring = false;
        self.save_settings();
    }
    /// Stops following the route.
    pub(crate) fn drop_route(&mut self) {
        self.stop_preview();
        self.nav = None;
        self.finder.forget();
        self.route_name.clear();
        // Nor is the place gone on to that was the goal before a restart.
        self.goals.waiting = false;
        self.save_settings();
        self.dirty = true;
    }
    /// The file has a new name; what is being followed, and what is open on the screen, goes on with it.
    pub fn route_renamed(&mut self, from: &str, to: &str) {
        let is = |n: &str| n.trim_start_matches('<') == from;
        let own = self.own.as_mut().map(|o| (&mut o.route, &mut o.nav));
        for (name, nav) in own.into_iter().chain([(&mut self.route_name, &mut self.nav)]) {
            if is(name) {
                *name = if name.starts_with('<') { format!("<{to}") } else { to.into() };
                if let Some(n) = nav {
                    n.route.name = to.into();
                }
            }
        }
        for o in &mut self.pages {
            if let Page::RouteFile(n) | Page::DeleteRoute(n) | Page::RenameRoute(n, _) = &mut o.page {
                if is(n) {
                    *n = to.into();
                }
            }
        }
        self.dirty = true;
        self.save_settings();
    }
    /// The way ridden so far, back to where it began.
    pub(crate) fn retrace(&mut self, now: u32) {
        let Ok(mut pts) = crate::memory::list(self.ride.trail.iter().copied()) else { return self.say(crate::memory::NO_ROOM, now) };
        pts.extend(self.pos);
        pts.dedup();
        if pts.len() > 1 {
            pts.reverse();
            self.nav = Some(Navigator::new(Route::new("Back the same way".into(), pts, Vec::new(), Vec::new())));
            self.finder.forget();
            self.route_name.clear();
        }
    }

    fn show_demo(&mut self, on: bool) {
        self.finder.forget();
        if on {
            let own = Own { nav: self.nav.take(), route: core::mem::take(&mut self.route_name), ride: core::mem::take(&mut self.ride) };
            self.own = Some(own);
            self.send(Request::Demo);
        } else if let Some(o) = self.own.take() {
            (self.nav, self.route_name, self.ride) = (o.nav, o.route, o.ride);
        }
        self.show_map();
    }

    fn start_demo(&mut self, r: Route) {
        self.forget_position();
        // The jump to its start is no climb.
        self.ride = Default::default();
        self.nav = Some(Navigator::new(r));
        self.fake = Some(Fake::default());
    }

    /// How the downloads are going, for the web page.
    pub fn state_json(&self) -> String {
        let square = |s: &(u32, u32)| format!("[{},{}]", s.0, s.1);
        let progress = self.progress.map_or("null".into(), |(d, t, b)| format!("[{d},{t},{b}]"));
        // Maps from a computer, in KB.
        let arriving = self.arriving.as_ref().map_or("null".into(), |a| format!("[{},{}]", a.kb.0, a.kb.1));
        let waiting: Vec<String> = self.queue.iter().map(square).collect();
        let whole = self.getting.as_ref().map_or("null".into(), |g| {
            let w = &g.w;
            let minutes = g.minutes.map_or("null".into(), |m| format!("{m}"));
            format!("{{\"id\":{:?},\"name\":{:?},\"part\":[{},{}],\"kb\":[{},{}],\"squares\":[{},{}],\"peaks\":{},\"relief\":[{},{}],\"minutes\":{minutes}}}", w.id, w.name, w.part.0, w.part.1, w.kb.0, w.kb.1, w.squares.0, w.squares.1, w.peaks, w.relief.0, w.relief.1)
        });
        let asked = self.whole_size.as_ref().map_or("null".into(), |(id, r)| match r {
            Ok(n) => format!("[{id:?},{n}]"),
            Err(why) => format!("[{id:?},{why:?}]"),
        });
        format!(
            "{{\"online\":{},\"developer\":{},\"demo\":{},\"progress\":{progress},\"arriving\":{arriving},\"fetching\":{},\"waiting\":[{}],\"whole\":{whole},\"size\":{asked},\"heights\":{},\"updates\":{},\"battery\":{}}}",
            matches!(self.wifi, Wifi::Online(_)),
            crate::dev::ENABLED,
            self.in_demo(),
            self.fetching.as_ref().filter(|_| self.progress.is_some()).map_or("null".into(), square),
            waiting.join(","),
            self.auxiliary == Some(Auxiliary::Heights),
            self.updates.len(),
            self.power_json()
        )
    }

    /// Asks for a route as if it had been chosen on the screen.
    pub fn request_route(&mut self, name: &str) {
        self.send(Request::OpenRoute(name.into()));
    }
    pub fn route_in_use(&self) -> String {
        self.route_name.clone()
    }
    pub fn request_storage(&mut self) {
        self.send(Request::LookAtStorage);
    }

    // ---- downloads ----

    /// Pretends the radio was switched on, for the simulator's screenshots.
    pub fn wifi_demo(&mut self) {
        self.wifi = Wifi::Scanning;
    }
    pub(crate) fn wifi_on(&mut self) {
        self.wifi_wanted = true;
        self.wifi = Wifi::Scanning;
        self.send(Request::Scan);
    }
    /// Ask before switching off a sensor in the middle of a ride.
    fn ask_wifi(&mut self, ask: Ask) {
        self.back(true);
        self.control = false;
        let now = self.now;
        let title = if ask == Ask::Web { "Web page?" } else { "Use Wi-Fi?" };
        self.tell(crate::icons::Icon::Wifi, title, "Sensors pause".into(), crate::sound::Sound::Note, now);
        if let Some(a) = self.alert.as_mut() {
            a.ask = Some(ask);
        }
    }
    /// The rider's switch.
    pub(crate) fn wifi_switch(&mut self) {
        if self.wifi != Wifi::Off {
            self.wifi_off();
            self.wifi_wanted = false;
        } else if self.sensor_in_use() {
            self.ask_wifi(Ask::Wifi);
        } else {
            self.wifi_on();
        }
        self.dirty = true;
        self.save_soon();
    }
    pub(crate) fn wifi_off(&mut self) {
        if self.progress.is_some() {
            self.stop_download();
        }
        self.set(Setting::DebugPage, false);
        self.wifi = Wifi::Off;
        (self.again, self.retries) = (None, 0);
        self.networks.clear();
        self.dirty = true;
        self.send(Request::WifiOff);
    }
    pub(crate) fn join(&mut self, name: String, secret: Secret) {
        self.retries = 0;
        self.try_join(name, secret);
    }
    /// The network that is known is tried again and again for as long as Wi-Fi is on. After a crash or a power cut
    /// a router often refuses the first times, because for it the old connection still exists.
    fn rejoin(&mut self, now: u32) {
        let Some(since) = self.again else { return };
        let page = self.pages.last().map(|o| &o.page);
        // Not while a password is being typed, and the list of networks stays as it is under somebody's finger.
        let waits = matches!(page, Some(Page::Password(_))) || matches!(page, Some(Page::Wifi)) && self.wifi == Wifi::Idle;
        if waits || passed(now, since) < AGAIN_MS[AGAIN_MS.len().min(self.retries as usize + 1) - 1] {
            return;
        }
        self.again = None;
        self.retries = self.retries.saturating_add(1);
        match (&self.wifi, self.known.clone()) {
            (Wifi::Failed(_), Some((name, secret))) => self.try_join(name, secret),
            (Wifi::Idle, Some(_)) => self.wifi_on(),
            _ => {}
        }
    }
    fn try_join(&mut self, name: String, secret: Secret) {
        self.again = None;
        self.wifi = Wifi::Joining(name.clone());
        self.trying = Some((name.clone(), secret.clone()));
        self.send(Request::Join(name, secret));
        self.dirty = true;
    }

    #[inline(never)]
    pub fn on_net(&mut self, e: NetEvent, now: u32) {
        self.dirty = true;
        // Trying again and again is no use of it.
        if self.retries == 0 {
            self.wifi_used = now;
        }
        match e {
            // It was switched off meanwhile.
            NetEvent::Online { .. } | NetEvent::Failed(_) if self.wifi == Wifi::Off => self.trying = None,
            NetEvent::DebugPage(at) => self.debug_at = at.filter(|_| self.settings.on(Setting::DebugPage)),
            NetEvent::Progress { done, total, bytes } if self.progress.is_some() => self.progress = Some((done, total, bytes)),
            NetEvent::Progress { .. } => {}
            NetEvent::Update(p) => {
                // It needs a large piece of memory, and the map is not on the screen meanwhile.
                if p.is_some() && self.update.is_none() {
                    self.map.forget();
                }
                self.update = p;
            }
            NetEvent::Renamed(from, to) => self.route_renamed(&from, &to),
            NetEvent::Whole(w) => self.on_whole(w, now),
            NetEvent::Arriving(kb) => self.on_arriving(kb, now),
            NetEvent::WholeSize(id, r) => self.whole_size = Some((id, r)),
            NetEvent::Finished(r) => self.finish_download(r, now),
            NetEvent::Zone(z) => {
                if !self.zone.by_hand && self.zone.zone != Some(z) {
                    self.zone.zone = Some(z);
                    self.save_soon();
                }
            }
            NetEvent::Say(t) => self.say(&t, now),
            NetEvent::Letters(d) => self.on_letters(d, now),
            NetEvent::Storage(s) => {
                let letters = self.letters_here();
                self.storage = s;
                if letters != self.letters_here() {
                    self.letters_changed(now);
                }
                if let Some(s) = self.storage.as_mut().filter(|s| s.sums.len() != s.regions.len()) {
                    s.sum_up();
                }
                if self.storage.is_some() {
                    self.ask_for_unfinished();
                }
                let version = self.storage.as_ref().map_or(0, |s| s.version);
                if version != self.maps_of {
                    self.maps_of = version;
                    self.send(Request::OpenMaps);
                }
                // The demo may have been uploaded just now.
                let there = self.storage.iter().flat_map(|s| &s.routes).any(|r| r.name == DEMO_MAP);
                if there && self.own.is_some() && self.nav.is_none() {
                    self.send(Request::Demo);
                }
            }
            NetEvent::Route(name, r) => self.on_route(name, r, now),
            NetEvent::Story(name, r) => self.on_story(name, r),
            // It may come too late.
            NetEvent::Demo(r) => {
                match r {
                    Some(r) if self.own.is_some() => self.start_demo(*r),
                    None if self.own.is_some() => self.say("There is no demo route on the unit", now),
                    _ => {}
                }
            }
            NetEvent::MapGap(id, square) => self.on_map_gap(id, square),
            NetEvent::Way(id, r) => {
                if let Some(r) = self.on_way_there(id, r, now) {
                    self.on_way(id, r, now);
                }
            }
            NetEvent::Found(id, l, done) => self.on_found(id, l, done),
            NetEvent::Cramped(id) => self.on_cramped(id),
            NetEvent::Unfinished(u) => self.unfinished(u, now),
            NetEvent::Regions(Ok(v)) => (self.regions, self.region_note) = (v, None),
            // Asked for by the web page, while another one is open here.
            NetEvent::Outline(Ok(o)) if matches!(self.pages.last().map(|p| &p.page), Some(Page::Region(id)) if *id != o.id) => {}
            NetEvent::Outline(Ok(o)) => {
                // The coasts come later than the rest; whatever was chosen meanwhile stays.
                if self.outline.as_ref().is_none_or(|x| x.id != o.id) || self.square.is_none() {
                    self.square = self.first_square(&o);
                }
                (self.outline, self.region_note) = (Some(*o), None);
                self.send(Request::LookAtStorage);
            }
            NetEvent::Regions(Err(why)) | NetEvent::Outline(Err(why)) => self.region_note = Some(why),
            // Late news from a radio that has been switched off.
            _ if self.wifi == Wifi::Off => {}
            NetEvent::Networks(n) => {
                self.networks = n.into_iter().filter(|n| !n.name.is_empty()).collect();
                if self.wifi == Wifi::Scanning {
                    self.wifi = Wifi::Idle;
                    if let Some((name, secret)) = self.known.clone().filter(|k| self.networks.iter().any(|n| n.name == k.0)) {
                        self.try_join(name, secret);
                    } else if self.known.is_some() {
                        self.again = Some(now);
                    }
                }
            }
            NetEvent::Online { name } => {
                // Only a password that worked is worth remembering.
                if let Some(t) = self.trying.take().filter(|t| t.0 == name) {
                    self.known = Some(t);
                    self.save_settings();
                }
                self.wifi = Wifi::Online(name);
                (self.again, self.retries, self.wifi_used) = (None, 0, now);
                self.resume_at = Some(now.wrapping_add(5000));
                // A page that was waiting for the connection.
                self.fetch_for_page();
            }
            NetEvent::Failed(why) => {
                // Not a password somebody has just typed: that one is for them to look at.
                let known = self.known.is_some() && self.trying.take().is_none_or(|t| self.known == Some(t));
                self.again = known.then_some(now);
                self.wifi = Wifi::Failed(why);
            }
        }
    }

    /// Which screen is up, for the log: only the kind of page, not the name of a network or a place in it.
    pub fn place(&self) -> String {
        let kind = |s: String| -> String { s.split([' ', '(', '{']).next().unwrap_or("").into() };
        match self.pages.last().map(|p| &p.page) {
            // Not even for a moment is what is being typed turned into text for this.
            _ if self.logo.is_some() => "logo".into(),
            _ if self.consent.is_some() => "update confirmation".into(),
            _ if self.phone.compare.is_some() => "pairing question".into(),
            _ if self.leaving.is_some() => "switching off?".into(),
            Some(Page::Password(_) | Page::Name(_) | Page::RenameRoute(..) | Page::Find(_)) => "keyboard".into(),
            Some(p) => kind(format!("{p:?}")),
            None if self.control => "control centre".into(),
            None => format!("riding page {} of {}", self.at + 1, self.setup.profile().pages.len()),
        }
    }
    /// Whether the web page is switched on. Pictures may be handed out only then.
    pub fn debugging(&self) -> bool {
        self.settings.on(Setting::DebugPage)
    }
    /// Whether a made-up ride takes the place of the GPS. The web page has nothing to do with it.
    pub fn in_demo(&self) -> bool {
        self.settings.on(Setting::Demo)
    }

    /// Lets go of everything that says, or lets one work out, where the unit is.
    fn forget_position(&mut self) {
        self.fake = None;
        self.pos = None;
        self.course = None;
        self.fix = Fix::default();
        self.fix_at = None;
        self.follow_rider();
        (self.was_off, self.lost_said) = (false, None);
        self.pace = Default::default();
        self.zoom = AutoZoom::default();
        self.square = None;
        self.outline = None;
        // Pages may be about places; only the plain ones stay open.
        self.pages.retain(|o| matches!(o.page, Page::Menu | Page::Settings | Page::Developer | Page::Web | Page::Wifi));
        self.restart_route();
    }

    /// For the simulator: some tiles had to wait.
    pub fn has_holes(&self) -> bool {
        self.map.holes
    }
    /// Something that tells how much memory is free right now.
    pub fn set_memory(&mut self, free: fn() -> usize) {
        self.map.free = Some(free);
    }
    /// Gives the drawing code a microsecond clock, for the breakdown in `stages`.
    pub fn set_clock(&mut self, c: fn() -> u32) {
        self.map.timer = Some(c);
    }
    /// Something that does two jobs at the same time, for drawing.
    pub fn set_both(&mut self, b: crate::render::Both) {
        self.map.both = Some(b);
    }
    /// How much there was to draw in the last picture.
    pub fn drawn(&self) -> String {
        let c = self.map.counts;
        format!("{} shapes with {} points", c.2, c.3)
    }
    /// Where the time of the last map picture went.
    pub fn stages(&self) -> String {
        let ms = self.map.stages.map(|t| t as f32 / 1000.0);
        format!("map: collect {:.1}, areas {:.1}, hills {:.1}, roads {:.1}, route {:.1}, names {:.1} ms", ms[0], ms[1], ms[2], ms[3], ms[4], ms[5])
    }

    pub(crate) fn has_gps(&self) -> bool {
        self.pos.is_some() && !self.previewing()
    }
    pub(crate) fn restart_route(&mut self) {
        self.nav = self.nav.take().map(|n| Navigator::new(n.route));
        self.finder.forget();
        self.beeped = None;
        (self.bend, self.bend_said) = (None, None);
        self.climbing = None;
        self.dirty = true;
    }
    /// Puts the map on a place, close enough to see it.
    pub(crate) fn show_place(&mut self, p: Pt, now: u32) {
        self.look = Some(Look { centre: p, up: 0.0, touched: now, whole: false });
        self.show_map();
        self.set_scale(self.mpp.min(4.0));
    }

    /// Tells the frame-rate display how long the last frame took.
    pub fn on_frame(&mut self, t: FrameTimes, now: u32) {
        self.meter.add(t, now);
        self.dirty |= self.settings.on(Setting::NonStop);
    }
    /// How much memory the tiles of the map take that are kept.
    pub fn map_bytes(&self) -> usize {
        self.map.bytes()
    }
    /// How much memory is free, now and then.
    pub fn set_free(&mut self, bytes: usize) {
        self.map.set_free(if self.finder.search.is_some() { 0 } else { bytes });
        // Whatever ended the search: the tiles that had to wait for it can come now.
        self.dirty |= self.map.holes && !crate::memory::waits(crate::memory::User::Map);
    }
    /// There is none left: whatever can be read again goes.
    pub fn save_memory(&mut self) {
        self.map.forget();
        self.dirty = true;
    }
    pub fn set_scale(&mut self, mpp: f32) {
        self.mpp = mpp.clamp(CLOSEST, self.widest());
        if let Some(l) = &mut self.look {
            l.whole = false;
        }
        self.dirty = true;
    }
    pub fn scale(&self) -> f32 {
        self.mpp
    }
    /// Shows this page, in the place of the last one. For the simulator and the self-test.
    pub fn try_page(&mut self, p: crate::setup::DataPage) {
        let pages = &mut self.setup.profile_mut().pages;
        if pages.len() < 2 {
            pages.push(p);
        } else if let Some(l) = pages.last_mut() {
            *l = p;
        }
        let last = pages.len() - 1;
        self.setup.profile_mut().mend();
        self.fewer = None;
        self.go_to(last.min(self.setup.profile().pages.len() - 1));
    }
    /// What is on the screen, in a word. For the tests.
    pub fn where_now(&self) -> String {
        let all = match self.pages.last() {
            _ if self.control => return "control centre".into(),
            Some(o) => format!("{:?}", o.page),
            None => format!("{} page", self.page().title()),
        };
        all.split(['(', '{']).next().unwrap_or("").trim().into()
    }
    /// Metres of this ride.
    pub fn metres(&self) -> f32 {
        self.ride.metres
    }
    /// Whether everything is as it must always be. For the tests.
    pub fn check(&self) -> Result<(), String> {
        let n = self.setup.profile().pages.len();
        let must = |ok: bool, what: &str| if ok { Ok(()) } else { Err(String::from(what)) };
        must(self.at < n, "the page that is shown does not exist")?;
        must(self.setup.profile().pages.iter().any(|p| p.has(Figure::Map) && p.on), "no map page is left")?;
        must((1..=crate::setup::MAX_PROFILES).contains(&self.setup.profiles.len()) && n <= crate::setup::MAX_PAGES, "too many profiles or pages")?;
        must((CLOSEST..=self.widest()).contains(&self.mpp), "the scale is out of range")?;
        must(self.pages.len() < 40, "pages are piling up")?;
        must(!self.ride.metres.is_nan() && self.ride.metres >= 0.0 && self.ride.metres < 1e7, "the distance makes no sense")?;
        must(self.outbox.len() < 60, "requests are piling up")?;
        must(self.wifi != Wifi::Off || !self.debugging(), "web page on with Wi-Fi off")?;
        must(self.wifi == Wifi::Off || self.charge.is_none(), "Wi-Fi on while the unit is off")?;
        let fits = |a: &Alert| {
            let room = if a.ask.is_some() { crate::faces::ASK_YES.0 - crate::faces::STRIP.0 - 18 } else { crate::faces::STRIP_ROOM };
            let lines = a.lines.len() <= crate::faces::STRIP_LINES && a.lines.iter().all(|l| self.fonts.mixed().width(l) <= room);
            lines && self.fonts.mixed().width(&a.title) <= room && self.fonts.small.width(&a.line) <= room
        };
        must(self.alert.as_ref().is_none_or(fits), "a message is cut")?;
        let hushed = self.settings.on(Setting::Quiet) || !self.has_phone();
        must(!hushed || self.alert.as_ref().is_none_or(|a| a.phone.is_none()), "the iPhone was to be quiet")?;
        if let Some(o) = self.pages.last() {
            must(o.scroll >= 0.0 && (self.dirty || o.scroll <= self.scroll_limit() + 0.5), "scrolled beyond the end")?;
        }
        let s = self.kept_setup();
        must(Setup::decode(&s.encode()).as_ref() == Some(&s), "the setup does not come back as it was")
    }
    pub(crate) fn set_zone(&mut self, z: Zone) {
        if let Some(g) = self.gesture.as_mut() {
            g.zone = z;
        }
    }
    /// In the page editor: the cell that is on its way, and where the finger is.
    pub(crate) fn carried_cell(&self) -> Option<(usize, P)> {
        self.gesture.as_ref().filter(|g| g.moved).and_then(|g| match g.zone {
            Zone::Cell(i) => Some((i, g.mid)),
            _ => None,
        })
    }
    pub(crate) fn drop_gesture(&mut self) {
        self.gesture = None;
    }
    /// One step of the zoom buttons.
    pub fn zoom_step(&mut self, closer: bool, now: u32) {
        // The next step that is clearly different from where a pinch may have left it.
        let next = if closer {
            // Farther out than the last step in halves.
            let steps = SCALES.iter().rev().find(|&&s| s < self.mpp * 0.9).copied().unwrap_or(CLOSEST);
            steps.max(self.mpp / 2.5)
        } else {
            SCALES.iter().find(|&&s| s > self.mpp * 1.1).copied().unwrap_or(if self.mpp < WIDEST { WIDEST } else { self.mpp * 2.0 })
        };
        self.zoom.held = Some(now);
        self.set_scale(next);
    }
    pub fn on_battery(&mut self, percent: u8, charging: bool) {
        self.dirty |= self.battery != Some((percent, charging));
        self.battery = Some((percent, charging));
    }
    /// A line of text over the map for a few seconds.
    pub fn say(&mut self, text: &str, now: u32) {
        self.message = Some((text.into(), now));
        self.dirty = true;
    }

    pub(crate) fn close_control(&mut self) {
        self.control = false;
        self.dirty = true;
        self.save_settings();
    }

    pub(crate) fn gesture_moved(&self) -> bool {
        self.gesture.as_ref().is_some_and(|g| g.moved && g.zone == Zone::Map)
    }

    /// Give it every finger on the glass each time the panel is read, and an empty slice when there is
    /// none. One finger moves the map, two zoom it, a double tap zooms in.
    #[inline(never)]
    pub fn on_touch(&mut self, fingers: &[(i32, i32)], now: u32) {
        if self.settings.on(Setting::Details) && self.gauges.fingers != fingers {
            self.gauges.fingers = fingers.into();
            self.gauges.most_fingers = self.gauges.most_fingers.max(fingers.len());
            self.dirty = true;
        }
        // A question about an update or a pairing can be answered with the screen locked: nothing else is asked for so rarely.
        let asked = self.consent.is_some() || self.phone.compare.is_some();
        if self.locked && !asked {
            self.gesture = None;
            if !fingers.is_empty() {
                self.say(UNLOCK, now);
            }
            return;
        }
        if !fingers.is_empty() {
            self.stood = Some(now);
            self.by_button = false;
            let mid = P::new(fingers[0].0 as f32, fingers[0].1 as f32);
            let curtain = self.logo.is_some() || self.leaving.is_some() || asked;
            if self.gesture.is_none() && (curtain || self.on_alert(mid)) {
                // This touch has done its work.
                if self.consent.is_some() {
                    self.consent_touch(mid, now);
                } else if self.phone.compare.is_some() {
                    self.compare_touch(mid, now);
                } else if self.leaving.is_some() {
                    self.leaving_touch(mid, now);
                } else if !curtain {
                    self.touch_alert(mid, now);
                }
                self.hide_logo();
                self.gesture = Some(Gesture { zone: Zone::Done, from: mid, began: now, mid, spread: 0.0, first_spread: 0.0, moved: true });
                self.dirty = true;
                return;
            }
        }
        let p = |f: (i32, i32)| P::new(f.0 as f32, f.1 as f32);
        let (mid, spread) = match *fingers {
            [] => {
                if let Some(g) = self.gesture.take() {
                    self.dirty = true;
                    match g.zone {
                        Zone::Keys => self.type_key(None, g.mid),
                        Zone::Done | Zone::Border(_) => {}
                        // A cue can disappear between press and release. Never tap through it.
                        Zone::Card if !self.card(now).is_some_and(|k| inside(k.at, g.from)) => {}
                        Zone::Cell(i) if g.moved => self.drop_cell(i, g.mid),
                        // Rows are read before they are chosen, so a slow tap is still a tap.
                        _ if !g.moved && passed(now, g.began) < if self.pages.is_empty() { TAP_MS } else { 1500 } => self.tap(g.from, now),
                        _ => {}
                    }
                }
                return;
            }
            [a] => (p(a), 0.0),
            [a, b, ..] => {
                let (a, b) = (p(a), p(b));
                (P::new((a.x + b.x) / 2.0, (a.y + b.y) / 2.0), libm::hypotf(a.x - b.x, a.y - b.y).max(12.0))
            }
        };
        if self.gesture.is_none() {
            let zone = self.zone_at(mid, now);
            self.gesture = Some(Gesture { zone, from: mid, began: now, mid, spread, first_spread: spread, moved: spread > 0.0 });
            match zone {
                Zone::Keys => self.type_key(Some(mid), mid),
                Zone::Grid => self.touch_grid(mid),
                _ => {}
            }
            return;
        }
        let Some(g) = self.gesture.as_mut() else { return };
        if (g.spread > 0.0) != (spread > 0.0) {
            // A finger came or went: carry on from here, without the jump in the middle point.
            (g.mid, g.spread, g.first_spread, g.moved) = (mid, spread, spread, true);
            return;
        }
        if !g.moved && g.zone != Zone::Keys && libm::hypotf(mid.x - g.from.x, mid.y - g.from.y) < SLOP {
            return self.hold(now);
        }
        let (was, was_spread) = (g.mid, g.spread);
        (g.mid, g.spread, g.moved) = (mid, spread, true);
        let (zone, from) = (g.zone, g.from);
        let (dx, dy) = (mid.x - from.x, mid.y - from.y);
        let sideways = dx.abs() > 36.0 && dx.abs() > dy.abs() * 1.3;
        match zone {
            Zone::Map => {}
            Zone::Swipe if spread > 0.0 => {
                // Two fingers on the figures: closer means fewer and larger ones, as on the map.
                let ratio = spread / g.first_spread.max(12.0);
                if !(0.75..1.33).contains(&ratio) {
                    g.first_spread = spread;
                    if self.live_map().is_none() {
                        self.zoom_by(ratio > 1.0, now);
                    }
                }
                return;
            }
            Zone::Edge | Zone::Swipe if sideways && self.pages.is_empty() => {
                g.zone = Zone::Done;
                return self.turn_page(if dx < 0.0 { 1 } else { -1 });
            }
            Zone::Edge | Zone::Swipe if dy > 34.0 && from.y < 70.0 => {
                g.zone = Zone::Done;
                return self.open_control(now);
            }
            Zone::Card if dy < -10.0 || dx.abs() > 30.0 => {
                g.zone = Zone::Done;
                self.hushed = self.hint.map(|h| h.0 .0);
                self.dirty = true;
                return;
            }
            Zone::Border(b) => return self.drag_border(b, mid),
            Zone::Cell(_) => {
                self.dirty = true;
                return;
            }
            // Up and away closes it, from the slider too; sideways moves the slider.
            Zone::Control | Zone::Slider if dy < -40.0 => {
                g.zone = Zone::Done;
                return self.close_control();
            }
            Zone::Page(scrolled) => {
                let to = (scrolled - dy).clamp(0.0, self.scroll_limit());
                if let Some(o) = self.pages.last_mut() {
                    self.dirty |= o.scroll != to;
                    o.scroll = to;
                }
                return;
            }
            Zone::Grid => return self.touch_grid(mid),
            Zone::Keys => return self.type_key(Some(mid), mid),
            Zone::Slider if dx.abs() > dy.abs() => return self.slide(mid),
            _ => return,
        }
        let zoom = if spread > 0.0 { was_spread / spread } else { 1.0 };
        if spread > 0.0 {
            self.zoom.held = Some(now);
        }
        if spread > 0.0 && self.look.is_none() && self.pos.is_some() {
            // Pinching while the map follows the rider zooms on the rider and keeps following.
            self.set_scale(self.mpp * zoom);
        } else {
            self.shift(was, mid, zoom, now);
        }
    }

    /// A finger that stays where it came down.
    fn hold(&mut self, now: u32) {
        let v = self.view();
        let Some(g) = self.gesture.as_mut() else { return };
        if g.moved || passed(now, g.began) < HOLD_MS || !self.pages.is_empty() || self.control {
            return;
        }
        match g.zone {
            Zone::Map => {
                g.zone = Zone::Done;
                let at = v.to_world(g.from);
                self.open_page(Page::Place(at));
            }
            Zone::Swipe => {
                g.zone = Zone::Done;
                let at = g.from;
                // The cell of the page itself, however few of them are shown now.
                let cells = self.cells();
                let shows = cells.all().iter().find(|c| inside(self.cell_box(&cells, c), at)).map(|c| c.shows);
                match shows.and_then(|f| self.page().cells.find(f)) {
                    Some(i) => self.open_page(Page::PickFigure(self.at, i, None)),
                    None => self.open_page(Page::DataPage(self.at)),
                }
            }
            _ => {}
        }
    }

    fn zone_at(&self, p: P, now: u32) -> Zone {
        if self.control {
            return if matches!(control::hit(p, self.ride_items()), control::Hit::Brightness(_)) { Zone::Slider } else { Zone::Control };
        }
        match self.pages.last() {
            Some(Open { page: Page::Password(_) | Page::Name(_) | Page::RenameRoute(..) | Page::Find(_), .. }) => Zone::Keys,
            Some(Open { page: Page::Browse | Page::WayMap, .. }) if p.y < crate::buttons::BAR as f32 => Zone::Map,
            Some(Open { page: Page::Arrange(_), .. }) if p.y >= 30.0 => self.touch_arrange(p),
            Some(_) if p.y < 30.0 => Zone::Edge,
            Some(_) if self.open_outline().is_some() && p.y > TITLE_H as f32 && p.y < FOOT_Y as f32 => Zone::Grid,
            Some(o) => Zone::Page(o.scroll),
            None if p.y < STATUS_H as f32 => Zone::Edge,
            None if self.card(now).is_some_and(|k| inside(k.at, p)) => Zone::Card,
            None if self.live_map().is_some_and(|b| inside(b, p)) => Zone::Map,
            None => Zone::Swipe,
        }
    }

    pub(crate) fn slide(&mut self, p: P) {
        self.brightness = control::level(p.x);
        self.settings.set(Setting::AutoLight, false);
        self.dirty = true;
    }

    /// `at` is where the finger is, `None` once it has lifted from `last`.
    fn type_key(&mut self, at: Option<P>, last: P) {
        let Some(k) = self.pages.last_mut().and_then(|o| o.page.keyboard()) else { return };
        let (typed, redraw) = k.touch(at, last);
        self.dirty |= redraw;
        self.finish_key(typed);
    }

    pub(crate) fn finish_key(&mut self, typed: Typed) {
        let Some(Open { page, .. }) = self.pages.last_mut() else { return };
        let naming = matches!(page, Page::Name(_));
        let route = if let Page::RenameRoute(n, _) = page { Some(n.clone()) } else { None };
        let seeking = matches!(page, Page::Find(_));
        let Some(k) = page.keyboard() else { return };
        match typed {
            Typed::Nothing => {}
            Typed::Title(p) => self.back(p.x > 196.0),
            Typed::Join if seeking => {
                let name = k.text.clone();
                self.look_for(&name);
            }
            Typed::Join if route.is_some() => {
                let to = k.text.trim().into();
                self.back(false);
                self.send(Request::RenameRoute(route.unwrap_or_default(), to));
            }
            Typed::Join if naming => {
                self.setup.profile_mut().name = crate::setup::cut(&k.text);
                self.back(false);
            }
            Typed::Join => {
                let (name, secret) = (k.network.clone(), Secret(core::mem::take(&mut k.text)));
                self.back(false);
                self.join(name, secret);
            }
        }
    }

    /// Moves what was under `from` to `to`, changing the scale by `zoom` on the way.
    pub(crate) fn shift(&mut self, from: P, to: P, zoom: f32, now: u32) {
        let v = self.view();
        let held = v.to_world(from);
        self.set_scale(self.mpp * zoom);
        // Where the centre must be for `held` to appear at `to`.
        let probe = View { centre: held, mpp: self.mpp, up: v.up, anchor: to };
        self.look = Some(Look { centre: probe.to_world(self.map_controls(self.map_area()).anchor(false)), up: v.up, touched: now, whole: false });
    }

    fn tap(&mut self, at: P, now: u32) {
        let last = self.last_tap.take();
        if self.control {
            return self.tap_control(at, now);
        }
        if self.browsing() {
            self.keep_looking(now);
            if at.y >= crate::buttons::BAR as f32 {
                return if at.x < 80.0 { self.select_next(1) } else { self.choose_selected(now) };
            }
            if at.y < STATUS_H as f32 {
                return self.back(false);
            }
            let cue = self.card(now);
            if cue.as_ref().is_some_and(|k| inside(k.at, at)) {
                return self.open_page(self.card_page());
            }
            return self.tap_map(at, last, now, cue.is_some_and(|k| k.on_map));
        }
        if !self.pages.is_empty() {
            return self.tap_page(at, now);
        }
        if at.y < STATUS_H as f32 {
            return self.open_page(Page::Menu);
        }
        let cue = self.card(now);
        if cue.as_ref().is_some_and(|k| inside(k.at, at)) {
            // The picture of a bend is all there is to know about it.
            if let Notice::Bend(_) = self.notice() {
                self.hushed = self.hint.map(|h| h.0 .0);
                return;
            }
            return self.open_page(self.card_page());
        }
        let cells = self.cells();
        match cells.all().iter().find(|c| inside(self.cell_box(&cells, c), at)).map(|c| c.shows) {
            Some(Figure::Map) if self.big_map().is_some() => self.tap_map(at, last, now, cue.is_some_and(|k| k.on_map)),
            Some(Figure::Map) => {
                self.map_expanded = true;
                self.dirty = true;
            }
            Some(Figure::ClimbView) => {
                let middle = cells.find(Figure::ClimbView).map_or(120, |i| { let b = self.cell_box(&cells, &cells.all()[i]); b.0 + b.2 / 2 });
                self.look_at_climb(if at.x < middle as f32 { -1 } else { 1 }, now);
            }
            Some(Figure::RouteGraph | Figure::RouteView) => self.range = (self.range + 1) % RANGES.len(),
            Some(Figure::MusicView) => {
                let b = cells.find(Figure::MusicView).and_then(|i| self.free_box(&cells, &cells.all()[i], cue.as_ref()));
                self.tap_music(b, at, now);
            }
            _ => {}
        }
    }

    fn tap_map(&mut self, at: P, last: Option<(P, u32)>, now: u32, cue: bool) {
        let hit = |x: f32, y: f32, r: f32| libm::hypotf(at.x - x, at.y - y) <= r;
        let controls = self.map_controls(self.map_area()).with_cue(cue);
        if let Some(button) = controls.hit(at) {
            match button {
                MapButton::Closer => self.zoom_step(true, now),
                MapButton::Farther => self.zoom_step(false, now),
                MapButton::North => self.act(crate::setup::Action::NorthUp, now),
                MapButton::Layers => self.open_page(Page::Area(crate::arrange::MAP)),
                MapButton::Locate | MapButton::Whole => self.recentre(),
                MapButton::Back => self.back(false),
                MapButton::Restore => {
                    self.map_expanded = false;
                    self.dirty = true;
                }
            }
        } else if self.offers_map() && (at.y - self.offer_y(now) as f32).abs() < 14.0 {
            let s = square_at(self.view().centre);
            self.open_square(s);
        } else {
            match last {
                Some((q, t)) if passed(now, t) < DOUBLE_TAP_MS + TAP_MS && hit(q.x, q.y, 30.0) => {
                    if self.look.is_none() && self.pos.is_some() {
                        self.zoom_step(true, now);
                    } else {
                        let before = self.mpp;
                        self.zoom_step(true, now);
                        let zoom = self.mpp / before;
                        self.mpp = before;
                        self.shift(at, at, zoom, now);
                    }
                }
                _ => self.last_tap = Some((at, now)),
            }
        }
    }

    /// Call about ten times a second.
    #[inline(never)]
    pub fn tick(&mut self, now: u32) {
        self.now = now;
        let busy = self.progress.is_some() || !self.pages.is_empty() || self.settings.on(Setting::DebugPage) || self.retries == 0 && matches!(self.wifi, Wifi::Joining(_) | Wifi::Scanning);
        self.rejoin(now);
        if self.retries >= 3 && matches!(self.wifi, Wifi::Idle | Wifi::Failed(_)) && self.pages.is_empty() && self.need_bluetooth() {
            // The sensors have waited long enough for a network that is not here. It is tried again after a restart.
            self.wifi_off();
            self.say(self.wifi_gave_way(), now);
        }
        if self.wifi == Wifi::Off || busy {
            self.wifi_used = now;
        } else if passed(now, self.wifi_used) > if self.need_bluetooth() { WIFI_IDLE_MS / 3 } else { WIFI_IDLE_MS } {
            self.wifi_off();
        }
        if let Some(since) = &mut self.unsaved {
            if passed(now, *since.get_or_insert(now)) > SAVE_MS {
                self.save_settings();
            }
        }
        self.hold(now);
        // Only on the move: someone standing still is probably reading the map.
        let riding = self.pos.is_some() && self.fix.speed_mps > 1.5;
        let wait = if self.whole.is_some() { 12_000 } else { 15_000 };
        if riding && self.gesture.is_none() && !self.way_map_open() && self.look.is_some_and(|l| passed(now, l.touched) > wait) {
            self.follow_rider();
            self.dirty = true;
        }
        if self.message.as_ref().is_some_and(|(_, t)| passed(now, *t) > 4000) {
            self.message = None;
            self.dirty = true;
        }
        if self.peek.is_some_and(|p| passed(now, p.2) > PEEK_MS) {
            self.peek = None;
            self.dirty = true;
        }
        self.step_greeting(now);
        self.step_control(now);
        self.step_downloads(now);
        self.step_goals(now);
        self.step_fake(now);
        self.watch_end(self.round_over(), now);
        self.step_by_itself(now);
        self.step_sensors(now);
        self.step_power(now);
        if self.gesture.is_none() && self.pages.is_empty() && self.cells().find(Figure::Map).is_some() {
            self.step_zoom(now);
        }
    }

    #[inline(never)]
    pub fn draw(&mut self, c: &mut Canvas, now: u32) {
        (self.dirty, self.drawn_at) = (false, now);
        let th = &self.theme();
        if self.logo.is_some() {
            return self.draw_logo(c, now);
        }
        if let Some(p) = self.update {
            self.draw_update(c, th, p);
            return self.draw_consent(c, th, now);
        }
        if self.pages.is_empty() || self.browsing() {
            if self.on_way_map() && self.look.is_none() {
                self.see_way();
                self.dirty = false;
            }
            self.draw_face(c, th, now);
            if self.browsing() {
                self.draw_browser(c, th);
            }
        } else {
            let paper = th.paper();
            self.prepare_story(&paper);
            self.draw_page(c, &paper);
            if let Some((m, _)) = &self.message {
                // In place of the title: everything below it can be tapped.
                let x = if self.pages.last().is_some_and(|o| matches!(o.page, Page::Menu)) { 6 } else { 34 };
                let f = &self.fonts.small;
                c.rect(x - 2, 0, 208 - x, TITLE_H - 2, paper.panel);
                let (bg, ink) = paper.strong_tile();
                c.rect(x, 3, 206 - x, TITLE_H - 7, bg);
                let lines = crate::arrange::wrap(f, m, 206 - x - 12);
                let n = lines.len().min(2) as i32;
                for (i, line) in lines.iter().take(2).enumerate() {
                    f.draw(c, x + 6, (TITLE_H - n * f.height) / 2 + i as i32 * f.height, &f.fit(line, 206 - x - 12), ink);
                }
            }
        }
        if self.control {
            self.draw_control(c, th);
        }
        if self.control || !self.pages.is_empty() {
            self.draw_alert(c, th);
        }
        if self.settings.on(Setting::Details) {
            for &(x, y) in &self.gauges.fingers {
                c.disc(x as f32, y as f32, 14.0, th.accent);
                c.disc(x as f32, y as f32, 9.0, th.panel);
            }
        }
        self.draw_leaving(c, th, now);
        self.draw_compare(c, th, now);
        self.draw_consent(c, th, now);
    }

    fn draw_update(&self, c: &mut Canvas, th: &Theme, percent: u8) {
        let f = &self.fonts;
        c.clear(th.panel);
        f.title.draw_centred(c, 120, 96, "Update", th.panel_text);
        let writing = percent >= 100;
        f.text.draw_centred(c, 120, 138, if writing { "Installing…" } else { "Receiving…" }, th.panel_dim);
        c.round_rect(30, 172, 180, 8, 4, crate::raster::mix(th.panel, th.panel_text, 6));
        c.round_rect(30, 172, (180 * percent.min(100) as i32 / 100).max(8), 8, 4, th.accent);
        if writing {
            f.text.draw_centred(c, 120, 206, "Do not turn off the unit.", th.panel_text);
            f.small.draw_centred(c, 120, 232, "It restarts by itself.", th.panel_dim);
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use crate::net::Whole;
    use crate::storage::SquareState;
    use super::*;
    use crate::setup::Action;
    use crate::control::Item;
    use crate::figures::Figure;
    use crate::nav::State;
    use crate::nrf::Press;
    use crate::regions::Outline;
    use crate::route::Turn;
    use crate::pages::Act;
    use crate::setup::{key_set, page_idea, Opt, PAGE_IDEAS};
    use crate::storage::{Folder, MapFile, RegionFile, RideFile, RouteFile};
    use crate::{SCREEN_H, SCREEN_W};
    use alloc::vec;

    fn app() -> App<'static> {
        let pts = (0..200).map(|i| Pt::from_lat_lon(45.0 + i as f64 * 1e-4, 6.0)).collect();
        let mut a = App::new(vec![], Some(Route::new("R".into(), pts, vec![], vec![])));
        a.set_opt(Opt::Record, 1);
        a.saved = a.config();
        a
    }
    /// Without a route; the ride begins by itself.
    pub(crate) fn free() -> App<'static> {
        let mut a = App::new(vec![], None);
        a.set_opt(Opt::Record, 1);
        a.saved = a.config();
        a
    }
    /// Taps this button in the open control centre.
    pub(crate) fn tile(a: &mut App, x: Item, now: u32) {
        let i = a.items().iter().position(|t| *t == x).unwrap();
        let b = control::place(i, a.ride_items());
        tap(a, b.0 + b.2 / 2, b.1 + b.3 / 2, now);
    }
    fn on_map(a: &App) -> bool {
        a.page().has(Figure::Map)
    }

    fn map_target(a: &App, which: MapButton) -> (i32, i32) {
        let (_, (x, y, w, h)) = a.map_controls(a.map_area()).targets().find(|(b, _)| *b == which).unwrap();
        (x + w / 2, y + h / 2)
    }

    pub(crate) fn tap(a: &mut App, x: i32, y: i32, now: u32) {
        a.on_touch(&[(x, y)], now);
        a.on_touch(&[], now + 60);
    }
    pub(crate) fn riding() -> App<'static> {
        let mut a = app();
        a.on_fix(Fix { pos: Some(Pt::from_lat_lon(45.01, 6.0)), speed_mps: 6.0, course: Some(40.0), ..Fix::default() }, 0);
        a
    }
    pub(crate) fn swipe(a: &mut App, from: (i32, i32), to: (i32, i32), now: u32) {
        for i in 0..=8 {
            a.on_touch(&[(from.0 + (to.0 - from.0) * i / 8, from.1 + (to.1 - from.1) * i / 8)], now + i as u32 * 15);
        }
        a.on_touch(&[], now + 140);
    }
    /// Taps the row with this name on the open page, scrolling to it if need be.
    pub(crate) fn choose(a: &mut App, name: &str, now: u32) {
        for step in 0..30 {
            if let Some((x, y)) = a.place_of(name) {
                return tap(a, x, y, now + step * 200);
            }
            swipe(a, (100, 280), (100, 180), now + step * 200);
        }
        panic!("no row {name}");
    }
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
    pub(crate) fn requests(a: &mut App) -> Vec<Request> {
        core::iter::from_fn(|| a.next_request()).filter(|r| !matches!(r, Request::Zone(_))).collect()
    }
    /// The same once things have calmed down, when the settings are written.
    fn later(a: &mut App) -> Vec<Request> {
        if a.unsaved.is_some() {
            a.save_settings();
        }
        requests(a)
    }

    #[test]
    fn the_time_zone_is_where_the_rider_is_or_as_they_chose() {
        use crate::zones::Choice;
        let mut a = app();
        let asked = |a: &mut App| core::iter::from_fn(|| a.next_request()).filter(|r| matches!(r, Request::Zone(_))).count();
        let ride = |a: &mut App, p: Pt, from: u32| (0..5).for_each(|i| a.on_fix(Fix { pos: Some(p), ..Fix::default() }, from + i * 1000));
        let (here, there) = (Pt::from_lat_lon(45.9, 6.1), Pt::from_lat_lon(45.95, 6.9));
        ride(&mut a, here, 1000);
        assert_eq!(asked(&mut a), 1, "once");
        a.on_net(NetEvent::Zone(Choice::named(false, "Paris").zone.unwrap()), 7000);
        assert!(a.zone.name() == "Paris" && matches!(&later(&mut a)[..], [Request::Save(c)] if c.zone == a.zone));
        ride(&mut a, here, 8000);
        assert_eq!(asked(&mut a), 0);
        ride(&mut a, there, 20_000);
        assert_eq!(asked(&mut a), 1, "somewhere else");
        // Chosen by hand it stays, wherever they go, until they want it by GPS again.
        let tokyo = Choice::named(true, "Tokyo");
        a.open_page(Page::Zones);
        a.perform(crate::pages::radio("", false, Act::Zone(tokyo.zone)), 30_000);
        a.on_net(NetEvent::Zone(0), 30_100);
        ride(&mut a, here, 31_000);
        assert_eq!((a.zone, asked(&mut a)), (tokyo, 0));
        a.perform(crate::pages::radio("", false, Act::Zone(None)), 40_000);
        ride(&mut a, here, 41_000);
        assert!(!a.zone.by_hand && asked(&mut a) == 1);
    }
    #[test]
    fn the_preview_starts_from_its_page_and_setting_off_ends_it() {
        let mut a = app();
        a.open_page(Page::Route);
        choose(&mut a, "Preview route", 1000);
        assert!(a.previewing() && a.pages.is_empty());
        for t in 20..80 {
            a.tick(t * 1000 + 100);
        }
        assert!(a.status().unwrap().along > 250.0 && a.ride.metres == 0.0, "a preview is not a ride");
        a.on_fix(Fix::default(), 81_000);
        assert!(a.previewing(), "still no satellites");
        let real = |mps| Fix { pos: Some(Pt::from_lat_lon(45.0, 6.0)), speed_mps: mps, ..Fix::default() };
        (82..90).for_each(|t| a.on_fix(real(if t == 85 { 3.0 } else { 0.2 }), t * 1000));
        assert!(a.previewing() && a.status().unwrap().along > 250.0, "satellites at home do not end it");
        (90..95).for_each(|t| a.on_fix(real(5.0), t * 1000));
        assert!(!a.previewing() && a.status().unwrap().along < 20.0);
        // On the move it does not start, at a stop it does.
        a.open_page(Page::Route);
        choose(&mut a, "Preview route", 100_000);
        assert!(!a.previewing());
        a.on_fix(real(0.0), 101_000);
        choose(&mut a, "Preview route", 102_000);
        assert!(a.previewing());
    }

    #[test]
    fn no_figure_is_there_twice() {
        // Whatever is missing, on every page that comes with the unit and on pages full of what is not there.
        let empty = App::new(vec![], None);
        let mut b = riding();
        b.on_fix(Fix { pos: b.pos, speed_mps: 6.0, alt_m: Some(640.0), time_s: Some(50_000), ..Fix::default() }, 1000);
        for a in [empty, app(), riding(), b] {
            let mut pages: Vec<Vec<Figure>> = (0..crate::setup::PROFILE_IDEAS.len()).flat_map(|i| crate::setup::profile_idea(i).pages).map(|p| p.cells.figures()).collect();
            pages.extend(Figure::ALL.windows(6).map(|w| w.into()));
            for p in pages {
                let v = a.values(&p);
                assert_eq!(v.len(), p.len());
                for (i, x) in v.iter().enumerate() {
                    assert!(!v[..i].iter().any(|y| y.0 == x.0) || p[..i].contains(&p[i]), "{p:?} -> {:?}", v.iter().map(|x| x.0).collect::<Vec<_>>());
                }
            }
        }
    }

    #[test]
    fn a_chosen_route_is_shown_as_a_whole_first() {
        let mut a = riding();
        a.set_scale(2.6);
        // It begins 40 km from here.
        let r = || Box::new(Route::new("Far".into(), (0..100).map(|i| Pt::from_lat_lon(45.4 + i as f64 * 1e-3, 6.1)).collect(), vec![], vec![]));
        a.on_net(NetEvent::Route("Far".into(), Ok(r())), 1000);
        let (v, n) = (a.view(), a.nav.as_ref().unwrap());
        for p in [n.route.pts[0], n.route.pts[99]] {
            let q = v.to_screen(p);
            assert!(inside(a.map_area(), q), "{q:?}");
        }
        assert!(a.scale() > 20.0);
        // Under way the rider comes back by itself, standing still with the button. The scale comes back as well.
        let mut b = App::new(vec![], None);
        b.set_scale(2.6);
        b.on_net(NetEvent::Route("Far".into(), Ok(r())), 1000);
        b.tick(60_000);
        assert!(b.look.is_some());
        let (x, y) = map_target(&b, MapButton::Locate);
        tap(&mut b, x, y, 61_000);
        assert!(b.look.is_none() && b.scale() == 2.6);
        a.set(Setting::AutoZoom, false);
        (2..16).for_each(|t| {
            a.on_fix(Fix { pos: a.pos, speed_mps: 6.0, course: Some(40.0), ..Fix::default() }, t * 1000);
            a.tick(t * 1000 + 100);
        });
        assert!(a.look.is_none() && a.scale() == 2.6, "{}", a.scale());
        // After a restart the route in use comes back without any of that.
        let mut c = App::new(vec![], None);
        c.restore(Config { route: "Far".into(), ..Config::default() });
        c.on_net(NetEvent::Route("Far".into(), Ok(r())), 500);
        assert!(c.look.is_none() && c.nav.is_some());
    }

    #[test]
    fn the_demo_route_can_be_ridden_like_any_other() {
        let mut a = riding();
        a.on_net(NetEvent::Storage(Some(stored())), 0);
        let demo = || Box::new(Route::new("Up".into(), (0..200).map(|i| Pt::from_lat_lon(45.06 + i as f64 * 1e-4, 6.04)).collect(), vec![], vec![]));
        // With the demo off it is in the list, after the rider's own, and works like them.
        let labels = |a: &App| a.rows(&Page::Routes).into_iter().filter(|r| matches!(r.act, Act::Open(_))).map(|r| r.label).collect::<Vec<_>>();
        assert_eq!(labels(&a), ["Loop", DEMO_MAP]);
        requests(&mut a);
        a.open_page(Page::Routes);
        choose(&mut a, DEMO_MAP, 1000);
        choose(&mut a, "Start route", 2000);
        assert_eq!(requests(&mut a), [Request::LookAtRoute(DEMO_MAP.into()), Request::OpenRoute(DEMO_MAP.into())]);
        a.on_net(NetEvent::Route(DEMO_MAP.into(), Ok(demo())), 3000);
        assert!(a.nav.as_ref().unwrap().route.name == "Up" && a.route_name == DEMO_MAP);
        if !crate::dev::ENABLED {
            return;
        }
        // The demo comes and goes; the route stays the one in use.
        a.toggle(Setting::Demo);
        a.on_net(NetEvent::Demo(Some(demo())), 4000);
        assert!(a.in_use(DEMO_MAP));
        a.toggle(Setting::Demo);
        assert!(a.nav.as_ref().unwrap().route.name == "Up" && a.route_name == DEMO_MAP);
        a.drop_route();
        assert!(a.nav.is_none() && !a.in_use(DEMO_MAP));
        // Chosen while the page is open, the demo begins again with it, and it is still there afterwards.
        a.toggle(Setting::Demo);
        a.on_net(NetEvent::Demo(Some(demo())), 5000);
        (5..60).for_each(|t| a.tick(t * 1000));
        let along = a.status().unwrap().along;
        let back = Box::new(demo().reversed());
        let start = back.pts[0];
        a.on_net(NetEvent::Route(format!("<{DEMO_MAP}"), Ok(back)), 60_000);
        (60..64).for_each(|t| a.tick(t * 1000 + 500));
        assert!(along > 200.0 && a.status().unwrap().along < 60.0 && a.pos.unwrap().units_to(start) * start.metres_per_unit() < 60.0);
        a.toggle(Setting::Demo);
        assert!(a.nav.as_ref().unwrap().route.pts[0] == start && a.in_use(DEMO_MAP) && a.pos.is_none());
        // Without the file it says so.
        a.toggle(Setting::Demo);
        a.on_net(NetEvent::Demo(None), 70_000);
        assert!(a.message.as_ref().unwrap().0.contains("no demo route"));
    }

    #[test]
    fn the_largest_settings_fit_where_the_unit_keeps_them() {
        let mut a = App::new(vec![], None);
        let small = a.config().encode_sealed(Default::default()).len();
        while a.setup.profiles.len() < crate::setup::MAX_PROFILES {
            a.add_profile(crate::setup::profile_idea(a.setup.profiles.len()));
        }
        for p in &mut a.setup.profiles {
            p.name = crate::setup::cut("ÄÄÄÄÄÄÄÄÄÄÄÄÄÄÄÄÄÄÄÄÄÄÄÄÄ");
            while p.pages.len() < crate::setup::MAX_PAGES {
                p.pages.push(page_idea(0));
            }
            for g in &mut p.pages {
                g.cells = crate::cells::Cells::rows(&[(1, &[Figure::Speed; 2][..]); 6]);
            }
        }
        a.known = Some(("W".repeat(32), Secret("p".repeat(64))));
        a.route_name = format!("<{}", "é".repeat(80));
        a.goals.recent = vec![(Pt::new(1 << 29, 1 << 29), "é".repeat(20)); crate::goals::LATELY];
        let app = crate::phone::PhoneApp { app: 1, on: true, name: "é".repeat(20) };
        a.trust_phone(crate::phone::Known { bond: crate::iphone::Pretend::bond(), apps: vec![app; crate::phone::MOST_APPS] });
        // What sealing adds: a nonce and a tag.
        let phone = vec![0; a.config().phone.unwrap().encode().len() + 12 + 16];
        let n = a.config().encode_sealed(crate::net::Sealed { network: &[0; 32 + 64 + 2 + 12 + 16], phone: &phone }).len();
        assert!(n > 2 * small && n <= crate::net::CONFIG_ROOM - 16, "{small} {n}");
    }

    #[test]
    fn what_is_under_the_finger_stays_under_it() {
        let mut a = riding();
        let held = a.view().to_world(P::new(100.0, 150.0));
        a.on_touch(&[(100, 150)], 0);
        for (i, p) in [(104, 152), (112, 160), (130, 170), (150, 200)].into_iter().enumerate() {
            a.on_touch(&[p], 20 * i as u32);
        }
        let p = a.view().to_screen(held);
        assert!((p.x - 150.0).abs() < 1.0 && (p.y - 200.0).abs() < 1.0, "{p:?}");
        a.on_touch(&[], 100);
        // It stays put while the rider turns, then comes back by itself.
        let up = a.view().up;
        a.on_fix(Fix { pos: Some(Pt::from_lat_lon(45.01, 6.0)), speed_mps: 6.0, course: Some(200.0), ..Fix::default() }, 1000);
        assert_eq!(a.view().up, up);
        a.tick(15_000 + 200);
        assert!(a.look.is_none());
    }

    #[test]
    fn a_map_moved_while_standing_still_waits_for_the_locate_button() {
        let mut a = riding();
        a.on_fix(Fix { pos: a.pos, speed_mps: 0.0, ..Fix::default() }, 100);
        a.on_touch(&[(100, 150)], 200);
        a.on_touch(&[(140, 190)], 220);
        a.on_touch(&[], 240);
        a.tick(10 * 15_000);
        assert!(a.look.is_some());
        let (x, y) = map_target(&a, MapButton::Locate);
        tap(&mut a, x, y, 11 * 15_000);
        assert!(a.look.is_none());
    }

    #[test]
    fn pinching_zooms_around_the_fingers() {
        let mut a = riding();
        // Move the map first, so it no longer follows the rider.
        a.on_touch(&[(100, 150)], 0);
        a.on_touch(&[(60, 130)], 20);
        a.on_touch(&[], 40);
        let (mpp, held) = (a.scale(), a.view().to_world(P::new(120.0, 170.0)));
        a.on_touch(&[(100, 170)], 100);
        a.on_touch(&[(100, 170), (140, 170)], 110);
        for d in 1..=20 {
            a.on_touch(&[(100 - d, 170), (140 + d, 170)], 110 + d as u32 * 10);
        }
        assert!((a.scale() - mpp / 2.0).abs() < 0.02, "{}", a.scale());
        let p = a.view().to_screen(held);
        assert!((p.x - 120.0).abs() < 1.5 && (p.y - 170.0).abs() < 1.5, "{p:?}");
        // Lifting one finger must not make the map jump.
        let before = a.view().centre;
        a.on_touch(&[(160, 170)], 400);
        assert_eq!(a.view().centre, before);
        a.on_touch(&[], 420);
        assert!(a.last_tap.is_none());
    }

    #[test]
    fn pinching_while_following_keeps_following() {
        let mut a = riding();
        a.on_touch(&[(100, 170), (140, 170)], 0);
        a.on_touch(&[(110, 170), (130, 170)], 10);
        assert!((a.scale() - DEFAULT_SCALE * 2.0).abs() < 0.01 && a.look.is_none());
        for i in 0..200 {
            a.on_touch(&[(100, 170), (if i % 2 == 0 { 101 } else { 239 }, 170)], 20 + i);
        }
        assert!((CLOSEST..=WIDEST).contains(&a.scale()));
    }

    #[test]
    fn a_sensor_arriving_in_the_field_picker_cannot_replace_the_map() {
        let mut a = riding();
        let page = a.at;
        let field = a.page().cells.find(Figure::RouteGraph).unwrap();
        let map = a.page().cells.find(Figure::Map).unwrap();
        a.open_page(Page::PickFigure(page, field, None));
        assert!(a.setup.profile_mut().show(&[Figure::Heart]));
        assert!(a.setup.profile_mut().show(&[Figure::Power]));
        a.arrange(Act::Put(page, field, Figure::Sunset), 1000);
        assert_eq!(a.page().cells.find(Figure::Sunset), Some(field));
        assert_eq!(a.page().cells.find(Figure::Map), Some(map));
        a.arrange(Act::Put(page, map, Figure::Grade), 2000);
        a.check().unwrap();
    }

    #[test]
    fn a_tiny_map_expands_and_restores_the_original_grid() {
        let mut a = riding();
        a.try_page(crate::setup::DataPage::new(crate::cells::Cells::rows(&[
            (1, &[Figure::Map, Figure::Time, Figure::Distance]), (5, &[Figure::Speed])
        ])));
        let (grid, page) = (a.cells(), a.at);
        assert_eq!(a.map_area(), (0, STATUS_H, 80, 50));
        tap(&mut a, 34, 45, 1000);
        assert_eq!(a.big_map(), Some((0, STATUS_H, 240, 300)));
        let m = a.scale();
        let (x, y) = map_target(&a, MapButton::Closer);
        tap(&mut a, x, y, 1500);
        assert!(a.scale() < m);
        let (x, y) = map_target(&a, MapButton::Restore);
        tap(&mut a, x, y, 2000);
        assert_eq!((a.cells(), a.at), (grid, page));
        tap(&mut a, 66, 34, 2500);
        assert!(a.map_expanded);
        a.act(crate::setup::Action::MapPage, 3000);
        assert!(!a.map_expanded && a.at == page);
    }

    #[test]
    fn layers_are_one_tap_away_while_following_or_panning() {
        let mut a = riding();
        let (x, y) = map_target(&a, MapButton::Layers);
        tap(&mut a, x, y, 1000);
        assert!(matches!(a.pages.last().map(|p| &p.page), Some(Page::Area(crate::arrange::MAP))));
        a.back(true);
        swipe(&mut a, (120, 200), (100, 160), 3000);
        assert!(a.look.is_some());
        tap(&mut a, x, y, 6000);
        assert!(matches!(a.pages.last().map(|p| &p.page), Some(Page::Area(crate::arrange::MAP))));
        choose(&mut a, "Water and toilets", 7000);
        assert!(!a.settings.on(Setting::Water) && a.settings.on(Setting::Food));
    }

    #[test]
    fn buttons_compass_and_double_tap() {
        let mut a = riding();
        let m = a.scale();
        let (x, y) = map_target(&a, MapButton::Closer);
        tap(&mut a, x, y, 0);
        assert!(a.scale() < m);
        let (x, y) = map_target(&a, MapButton::Farther);
        tap(&mut a, x, y, 1000);
        assert_eq!(a.scale(), m);
        tap(&mut a, 100, 200, 2000);
        assert_eq!(a.scale(), m, "one tap does nothing");
        tap(&mut a, 104, 198, 2250);
        assert!(a.scale() < m);
        let (x, y) = map_target(&a, MapButton::North);
        tap(&mut a, x, y, 5000);
        assert!(a.settings.on(Setting::NorthUp));
        assert_eq!(a.view().up, 0.0);
        for _ in 0..20 {
            a.zoom_step(false, 0);
        }
        assert_eq!(a.scale(), WIDEST);
        for _ in 0..20 {
            a.zoom_step(true, 0);
        }
        assert_eq!(a.scale(), CLOSEST);
        // The buttons go round: past one end comes the other.
        a.act(Action::Closer, 0);
        assert_eq!(a.scale(), WIDEST);
        a.act(Action::Farther, 0);
        assert_eq!(a.scale(), CLOSEST);
        let mut seen = vec![];
        for _ in 0..20 {
            a.act(Action::Farther, 0);
            seen.push(a.scale());
        }
        assert!(seen[9] == CLOSEST && seen[8] == WIDEST && seen[..10] == seen[10..], "{seen:?}");
        // The same on a page with nothing but figures: down to one, and all of them again.
        let f = a.shown_pages().into_iter().find(|p| a.cells_of(*p).find(Figure::Map).is_none() && a.cells_of(*p).len() > 4 && a.cells_of(*p).find(Figure::RouteView).is_none()).unwrap();
        a.at = f;
        a.fewer = None;
        let n: Vec<usize> = (0..10).map(|_| { a.act(Action::Closer, 0); a.cells().len() }).collect();
        let all = a.cells_of(f).len();
        assert!(n[..5] == [4, 3, 2, 1, all] && n[5..] == n[..5], "{n:?}");
        a.act(Action::Farther, 0);
        assert_eq!(a.cells().len(), 1);
    }

    #[test]
    fn the_faces_by_button_and_by_finger() {
        let mut a = riding();
        a.setup.keys = [Action::Farther, Action::Menu, Action::Closer, Action::Lock, Action::NextPage];
        a.on_button(Button::Power, Press::Click, 0);
        assert!(!on_map(&a));
        let n = a.cells().len();
        a.on_button(Button::Right, Press::Click, 10);
        assert_eq!(a.cells().len(), 4, "closer: fewer and larger");
        a.on_button(Button::Left, Press::Click, 20);
        assert_eq!(a.cells().len(), n);
        // Two fingers apart: the same.
        a.on_touch(&[(100, 170), (140, 170)], 100);
        a.on_touch(&[(70, 170), (170, 170)], 120);
        a.on_touch(&[], 140);
        assert_eq!(a.cells().len(), 4);
        (0..3).for_each(|i| a.on_button(Button::Right, Press::Click, 200 + i * 10));
        assert_eq!((a.cells().len(), a.page().cells.len()), (1, n));
        swipe(&mut a, (200, 200), (60, 205), 1000);
        assert!(on_map(&a), "no climb page without heights");
        swipe(&mut a, (60, 45), (200, 45), 2000);
        assert!(!on_map(&a) && a.cells().len() == n, "whole again");
        // Holding a figure lets one choose another in its place.
        let first = a.page().cells.all()[0].shows;
        a.on_touch(&[(120, 110)], 3000);
        a.tick(3000 + HOLD_MS + 50);
        a.on_touch(&[], 3000 + HOLD_MS + 100);
        assert!(matches!(a.pages.last().unwrap().page, Page::PickFigure(_, 0, None)));
        choose(&mut a, "Altitude", 4500);
        choose(&mut a, "Gradient", 5000);
        assert_eq!((a.page().cells.all()[0].shows, a.page().has(first), a.pages.len()), (Figure::Grade, true, 0));
        assert!(matches!(&later(&mut a)[..], [Request::Save(c)] if c.setup.profile().pages[1].cells.all()[0].shows == Figure::Grade));
        // A tap on the top edge is the menu, everywhere.
        tap(&mut a, 10, 8, 9000);
        assert!(matches!(a.pages.last().unwrap().page, Page::Menu));
        a.on_button(Button::Left, Press::Held, 9500);
        assert!(a.pages.is_empty());
        a.on_button(Button::Left, Press::Held, 9800);
        assert!(a.pages.is_empty(), "held on: still one press");
        a.on_button(Button::Left, Press::Released, 9900);
        a.on_button(Button::Left, Press::Held, 10_000);
        assert!(!a.pages.is_empty());
    }

    #[test]
    fn a_held_finger_opens_the_place_under_it() {
        let mut a = riding();
        let at = a.view().to_world(P::new(80.0, 220.0));
        a.on_touch(&[(80, 220)], 0);
        a.on_touch(&[(81, 221)], 400);
        assert!(a.pages.is_empty());
        a.on_touch(&[(81, 221)], 700);
        a.on_touch(&[], 720);
        let Page::Place(p) = a.pages.last().unwrap().page else { panic!() };
        assert_eq!(p, at);
        choose(&mut a, "Mark location", 1000);
        assert_eq!(a.pin, Some(at));
        assert!(matches!(&later(&mut a)[..], [Request::Save(c)] if c.pin == Some(at)));
        a.open_page(Page::Place(at));
        choose(&mut a, "Navigate here", 2000);
        assert!(matches!(&requests(&mut a)[..], [Request::FindWay(1, _, crate::roads::Goal::To(p), _)] if *p == at));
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

    fn all_pages() -> Vec<Page> {
        let s = DEMO_MAP.to_string();
        use alloc::string::ToString;
        vec![Page::Tools, Page::Browse, Page::WhereTo, Page::Find(Box::new(crate::keyboard::Keyboard::search())), Page::Nearby, Page::Found, Page::Plan, Page::LayerSets, Page::Web, Page::AddMaps, Page::RouteMaps, Page::Menu, Page::Ride, Page::Route, Page::Turns, Page::Routes, Page::RouteFile("Loop".into()), Page::DeleteRoute(s.clone()), Page::Maps, Page::Regions("".into()), Page::Regions("europe".into()), Page::Region("corse".into()), Page::RegionMore("corse".into()), Page::PickRegions("".into()), Page::PickRegions("corse".into()), Page::DeleteRegions(vec!["corse".into(), "".into()]), Page::Whole("corse".into()), Page::Square((264, 181)), Page::DeleteSquare((264, 181)), Page::AllMaps, Page::Map(s.clone()), Page::DeleteMap(s.clone()), Page::Download, Page::Storage, Page::Cable, Page::StockMaps, Page::DeleteStockMap(s), Page::Place(Pt::from_lat_lon(45.0, 6.0)), Page::Wifi, Page::Password(Default::default()), Page::EndRide, Page::DiscardRide, Page::Rides, Page::RideFile("2026-07-14 09.31".into()), Page::WayMap, Page::DeleteRide("x".into()), Page::Settings, Page::Area(0), Page::Area(1), Page::Area(2), Page::Choice(Opt::AutoLap), Page::Zones, Page::Profiles, Page::NewProfile, Page::DeleteProfile, Page::Name(Box::new(crate::keyboard::Keyboard::name("Road"))), Page::RenameRoute("Loop".into(), Box::new(crate::keyboard::Keyboard::route("Loop"))), Page::DataPages, Page::DataPage(0), Page::DataPage(9), Page::AddPage, Page::Arrange(0), Page::Arrange(1), Page::Arrange(9), Page::Layout(0, 0), Page::Layout(9, 99), Page::PickFigure(1, 0, None), Page::PickFigure(1, 3, Some(crate::figures::Group::Climb)), Page::PickFigure(9, 99, None), Page::Buttons, Page::ButtonSets, Page::PickAction(4), Page::StartOver, Page::Sensors, Page::Phone, Page::PairPhone, Page::ForgetPhone, Page::Music, Page::Letters, Page::Battery, Page::Sensor([1; 6]), Page::Developer, Page::About]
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
    fn many_changes_are_written_once() {
        let mut a = riding();
        requests(&mut a);
        let saves = |a: &mut App| requests(a).iter().filter(|r| matches!(r, Request::Save(_))).count();
        for i in 0..8 {
            a.open_page(Page::Settings);
            a.set_opt(Opt::AutoLap, i % 3);
            a.back(true);
            (0..10).for_each(|k| a.tick(10_000 + i as u32 * 1000 + k * 100));
        }
        assert_eq!(saves(&mut a), 0);
        (0..40).for_each(|k| a.tick(18_000 + k * 100));
        assert_eq!(saves(&mut a), 1);
        // Nothing is lost when it is switched off before that.
        a.open_page(Page::Settings);
        a.set_opt(Opt::AutoLap, 3);
        a.back(true);
        a.switch_off(23_000);
        assert_eq!(saves(&mut a), 1);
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
    fn every_state_draws_without_a_map() {
        let mut px = vec![0u16; SCREEN_W * SCREEN_H];
        let pages = all_pages();
        for heights in [false, true] {
            let mut a = if heights { App::new(vec![], Some(crate::climbs::tests::hills(&[(500.0, 0.0), (2000.0, 7.0), (900.0, -5.0)]))) } else { app() };
            for step in 0..700u32 {
                a.on_button([Button::Left, Button::Right, Button::Power][step as usize % 3], Press::Click, step * 1000);
                if step % 4 == 1 {
                    a.on_fix(Fix { pos: Some(Pt::from_lat_lon(45.0 + step as f64 * 1e-4, 6.0 + (step / 60) as f64 * 0.01)), speed_mps: 5.0, course: Some(step as f32 * 30.0), time_s: Some(step * 300), ..Fix::default() }, step * 1000);
                }
                a.on_battery(step as u8, step % 2 == 0);
                a.toggle([Setting::NonStop, Setting::Details, Setting::FrameRate][step as usize % 3]);
                a.on_frame(FrameTimes { draw_us: 30_000 + step, send_us: 9_000, free: Some((100, 7000)) }, step * 90);
                a.pages = pages.get(step as usize % (pages.len() + 12)).cloned().map(Open::new).into_iter().collect();
                let mut p = page_idea(step as usize / 3 % PAGE_IDEAS.len());
                // Cells cut in two until there is no room, showing one thing after the other.
                for i in 0..step as usize % 7 {
                    let all = p.cells.len();
                    p.cells.split(i * 3 % all, Figure::ALL[(step as usize * 7 + i) % Figure::ALL.len()]);
                }
                p.cells.put(step as usize % p.cells.len(), Figure::ALL[step as usize % Figure::ALL.len()]);
                a.try_page(p);
                a.fewer = (step % 5 == 0).then_some(1 + step as usize % 4);
                a.ride.stage = [Stage::Waiting, Stage::Going, Stage::Paused][step as usize / 2 % 3];
                for o in Opt::ALL {
                    a.set_opt(*o, ((step as usize / 7 + *o as usize) % o.choices().len()) as u8);
                }
                a.range = step as usize % RANGES.len();
                a.control = step % 11 == 3;
                a.storage = (step % 3 > 0).then(stored);
                a.outline = (step % 5 > 0).then(corsica);
                a.square = a.outline.as_ref().map(|o| o.squares[step as usize % o.squares.len()]);
                a.progress = (step % 7 == 2).then_some((3, 10, 5000));
                a.fetching = a.square;
                crate::goals::tests::fill(&mut a, step as usize);
                crate::power::tests::fill(&mut a, step as usize);
                a.regions = if step % 2 == 0 { some_regions() } else { vec![] };
                a.wifi = [Wifi::Off, Wifi::Scanning, Wifi::Failed("Wrong password".into()), Wifi::Online("Net".into())][step as usize / 3 % 4].clone();
                a.networks = vec![Network { name: "A very long network name indeed".into(), bars: (step % 5) as u8, locked: true }; step as usize % 12];
                a.draw(&mut Canvas::new(&mut px, SCREEN_W, SCREEN_H), step * 1000);
            }
            a.pages.clear();
            a.on_button(Button::Power, Press::Held, 5_000_000);
            a.draw(&mut Canvas::new(&mut px, SCREEN_W, SCREEN_H), 5_000_100);
            assert!(!requests(&mut a).contains(&Request::SwitchOff));
            a.on_button(Button::Right, Press::Click, 5_001_000);
            assert!(requests(&mut a).contains(&Request::SwitchOff));
            a.draw(&mut Canvas::new(&mut px, SCREEN_W, SCREEN_H), 5_001_100);
        }
    }

    /// Whatever the unit itself says fits its line. Names given by others may be cut.
    #[test]
    fn no_name_on_any_page_is_cut_off() {
        let mut a = App::new(vec![], Some(crate::climbs::tests::hills(&[(500.0, 0.0), (2000.0, 7.0), (900.0, -5.0)])));
        a.on_net(NetEvent::Storage(Some(stored())), 0);
        a.on_fix(Fix { pos: Some(Pt::from_lat_lon(45.01, 6.0)), speed_mps: 6.0, time_s: Some(50_000), day: Some(20_649), ..Fix::default() }, 0);
        a.set(Setting::Demo, true);
        let mut pages = all_pages();
        pages.extend((0..crate::arrange::AREAS.len()).map(Page::Area));
        pages.extend(Opt::ALL.iter().map(|o| Page::Choice(*o)));
        pages.extend(crate::figures::Group::ALL.map(|g| Page::PickFigure(1, 0, Some(g))));
        pages.extend((0..5).map(Page::DataPage));
        let mut bad = vec![];
        // The demo, riding, standing, a preview, a way to somewhere, a download, no route, no position, no chip.
        for state in 0..18 {
            let miles = state % 2;
            a.set_opt(Opt::Units, miles);
            a.set_opt(Opt::Hours, miles);
            a.zone = crate::zones::Choice { by_hand: miles == 1, zone: Some(crate::zones::ZONES.iter().position(|z| z.1.contains("45")).unwrap_or(0) as u8) };
            match state {
                2 => a.set(Setting::Demo, false),
                4 => a.on_fix(Fix { pos: Some(Pt::from_lat_lon(45.01, 6.0)), ..Fix::default() }, 5000),
                6 => a.start_preview(),
                8 => {
                    a.stop_preview();
                    a.on_fix(Fix { pos: Some(Pt::from_lat_lon(45.01, 6.0)), speed_mps: 6.0, ..Fix::default() }, 9000);
                    a.seek(crate::guide::Aim::Place(Pt::from_lat_lon(45.1, 6.0), "Marked place".into()), 9000);
                    let way = Route::new("W".into(), vec![Pt::from_lat_lon(45.01, 6.0), Pt::from_lat_lon(45.1, 6.0)], vec![], vec![]);
                    a.on_way(a.finder.last_id, Ok(Box::new(way)), 9000);
                }
                10 => {
                    a.wifi = Wifi::Online("Home".into());
                    a.progress = Some((1234, 3000, 48_000_000));
                    (a.fetching, a.queue) = (Some((269, 189)), [(270, 189), (268, 189)].into());
                }
                12 => a.drop_route(),
                14 => (a.pos, a.wifi) = (None, Wifi::Failed("Wrong password".into())),
                16 => a.storage = None,
                _ => {}
            }
            crate::goals::tests::fill(&mut a, state as usize);
            crate::power::tests::fill(&mut a, state as usize);
            for p in &pages {
                for r in a.rows(p) {
                    let (label, value) = crate::pages::fitted(&a.fonts, &r);
                    if label != r.label || value != r.value {
                        bad.push(format!("{state} {}: {} | {} -> {label} | {value}", a.title(p), r.label, r.value));
                    }
                }
            }
        }
        bad.sort();
        bad.dedup();
        assert!(bad.is_empty(), "{bad:#?}");
        // The names over the figures, in the narrowest place.
        let labels = include_str!("figures.rs").split('"').skip(1).step_by(2).filter(|l| l.chars().any(|c| c.is_ascii_uppercase()) && !l.chars().any(|c| c.is_ascii_lowercase()));
        // The graphs need a wide place anyway.
        let bad: Vec<&str> = labels.filter(|l| !l.contains("20 MIN") && a.fonts.small.width(l) > 72).collect();
        assert!(bad.is_empty(), "{bad:?}");
    }

    #[test]
    fn developer_options_follow_the_build() {
        let mut a = app();
        let enabled = crate::dev::ENABLED;
        assert_eq!(a.rows(&Page::Settings).iter().any(|r| r.label == "Developer"), enabled);
        assert_eq!(!a.rows(&Page::Developer).is_empty(), enabled);
        a.open_page(Page::Developer);
        assert_eq!(a.pages.last().is_some_and(|p| matches!(p.page, Page::Developer)), enabled);
        for setting in [Setting::Demo, Setting::Details, Setting::FrameRate, Setting::NonStop] {
            a.set(setting, true);
            assert_eq!(a.settings.on(setting), enabled);
        }
    }

    #[test]
    #[cfg_attr(not(feature = "developer"), ignore = "for the developer build")]
    fn menus_by_touch_and_by_buttons() {
        let mut a = riding();
        tap(&mut a, 60, 10, 0);
        choose(&mut a, "Settings", 900);
        choose(&mut a, "Developer", 1000);
        choose(&mut a, "Frame rate", 2000);
        assert!(a.settings.on(Setting::FrameRate));
        // Dragging on a page must not move the map behind it.
        swipe(&mut a, (100, 100), (100, 200), 3000);
        assert!(a.look.is_none());
        for i in 0..3 {
            a.on_button(Button::Power, Press::Click, 4000 + i * 100);
        }
        assert!(a.pages.is_empty());
        // The same with the buttons only.
        a.on_button(Button::Left, Press::Held, 5000);
        // Backwards from the first: settings, then about and developer.
        for (i, n) in [1, 2].into_iter().enumerate() {
            let t = 5100 + i as u32 * 200;
            (0..n).for_each(|k| a.on_button(Button::Right, Press::Held, t + k * 10));
            a.on_button(Button::Right, Press::Released, t + 100);
            a.on_button(Button::Right, Press::Click, t + 150);
        }
        assert!(matches!(a.pages.last().unwrap().page, Page::Developer));
        a.on_button(Button::Right, Press::Click, 5900);
        assert!(!a.settings.on(Setting::FrameRate));
    }

    #[test]
    fn the_control_centre_comes_down_and_goes_away() {
        let mut a = riding();
        swipe(&mut a, (120, 10), (120, 120), 0);
        assert!(a.control && a.look.is_none());
        let _ = requests(&mut a);
        tile(&mut a, Item::Dark, 1000);
        assert!(a.settings.on(Setting::Night));
        a.on_touch(&[(60, 288)], 2000);
        a.on_touch(&[(154, 288)], 2020);
        a.on_touch(&[], 2040);
        a.on_light(10, 2050);
        assert_eq!((a.brightness, a.backlight()), (100, 1000));
        tile(&mut a, Item::Auto, 3000);
        assert_eq!(a.backlight(), 100);
        swipe(&mut a, (120, 200), (124, 130), 4000);
        assert!(!a.control);
        assert!(matches!(&requests(&mut a)[..], [Request::Save(c)] if c.brightness == 100));
        // Do not disturb: a switch once an iPhone is paired, and the way there before.
        swipe(&mut a, (120, 10), (120, 120), 5000);
        tile(&mut a, Item::Quiet, 5200);
        assert!(!a.control && !a.settings.on(Setting::Quiet) && matches!(a.pages.last().unwrap().page, Page::Phone));
        a.on_button(Button::Power, Press::Click, 5400);
        a.trust_phone(crate::iphone::Pretend::known());
        swipe(&mut a, (120, 10), (120, 120), 5500);
        tile(&mut a, Item::Quiet, 5700);
        assert!(a.control && a.settings.on(Setting::Quiet));
        a.on_button(Button::Power, Press::Click, 5900);
        // Lock: touch does nothing until the right button is held again. All others still do what they always do.
        a.on_button(Button::Right, Press::Held, 6000);
        a.on_button(Button::Right, Press::Released, 6100);
        assert!(a.locked && !a.control);
        swipe(&mut a, (120, 200), (60, 150), 7000);
        assert!(a.look.is_none());
        a.on_button(Button::Left, Press::Click, 8000);
        assert!(a.locked && a.scale() < DEFAULT_SCALE);
        a.on_button(Button::Right, Press::Held, 9000);
        assert!(!a.locked);
    }

    #[test]
    fn only_the_right_button_gives_the_touch_back() {
        let mut a = riding();
        let hold = |a: &mut App, b: Button, from: u32| {
            (0..8).for_each(|i| a.on_button(b, Press::Held, from + i * 300));
            a.on_button(b, Press::Released, from + 2400);
        };
        // The same button locks and unlocks, however long it is held.
        hold(&mut a, Button::Right, 1000);
        assert!(a.locked);
        // The other one opens the menu, where one gets about with the buttons.
        hold(&mut a, Button::Left, 10_000);
        assert!(a.locked && matches!(a.pages.last().map(|o| &o.page), Some(Page::Menu)));
        tap(&mut a, 120, 262, 13_000);
        assert!(a.pages.len() == 1, "it was tapped with the touch locked");
        a.on_button(Button::Left, Press::Click, 14_000);
        let selected = a.pages.last().and_then(|o| o.selected);
        assert_eq!(selected, Some(1));
        let mut px = vec![0; SCREEN_W * SCREEN_H];
        a.draw(&mut Canvas::new(&mut px, SCREEN_W, SCREEN_H), 14_600);
        // Unlocking does not also go up in the list, neither at once nor while the button stays down.
        hold(&mut a, Button::Right, 20_000);
        assert!(!a.locked && a.pages.last().and_then(|o| o.selected) == selected);
        a.on_button(Button::Right, Press::Held, 30_000);
        assert_eq!(a.pages.last().and_then(|o| o.selected), Some(0));
        a.on_button(Button::Right, Press::Released, 30_200);
        a.on_button(Button::Power, Press::Click, 31_000);
        hold(&mut a, Button::Right, 40_000);
        assert!(a.locked);
        // With another action on that button it unlocks all the same, and does nothing else.
        a.setup.keys[3] = Action::Night;
        let dark = a.settings.on(Setting::Night);
        hold(&mut a, Button::Right, 50_000);
        assert!(!a.locked && a.settings.on(Setting::Night) == dark);
        hold(&mut a, Button::Right, 60_000);
        assert!(!a.locked && a.settings.on(Setting::Night) != dark);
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
        b.restore(c.clone());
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
        a.set(Setting::DebugPage, true);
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
        assert_eq!(requests(&mut a), [Request::DebugPage(None), Request::WifiOff]);
        assert!(!a.debugging());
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

    pub(crate) fn some_regions() -> Vec<Region> {
        crate::regions::parse_index(r#"{"features":[{"properties":{"id":"europe","name":"Europe","urls":{"poly":"https://download.geofabrik.de/europe.poly"}}},{"properties":{"id":"france","parent":"europe","name":"France","urls":{"poly":"https://download.geofabrik.de/europe/france.poly"}}},{"properties":{"id":"corse","parent":"france","name":"Corse","urls":{"poly":"https://download.geofabrik.de/europe/france/corse.poly"}}}]}"#)
    }
    fn corsica() -> Outline {
        Outline::parse("corse", "Corse", "none\n1\n   8.5 41.3\n   9.6 41.3\n   9.6 43.1\n   8.5 43.1\nEND\nEND\n").unwrap()
    }
    pub(crate) fn stored() -> Storage {
        let m = |name: &str| MapFile { share: 0, name: name.into(), bytes: 5_400_000, km: (25.0, 25.0), date: 1_797_724_800, square: crate::storage::square_of(name).map(|s| s.0), part: 0 };
        let r = |name: &str| RouteFile { name: name.into(), km: 24.2, climb: Some(1840.0) };
        Storage {
            total: 3_800_000_000,
            free: 2_800_000_000,
            maps: vec![m("Innsbruck 25 km"), m(DEMO_MAP), m("Bastia 9-269-189")],
            routes: vec![r("Loop"), r(DEMO_MAP)],
            rides: vec![RideFile { name: "2026-07-14 09.31".into(), bytes: 90_000, start: 1_784_000_000, metres: 43_200.0, moving_ms: 6_000_000, climbed: 512.0 }],
            regions: vec![RegionFile { id: "corse".into(), name: "Corse".into(), squares: corsica().squares, ..RegionFile::default() }],
            stock: vec![Folder { name: "MAP".into(), bytes: 892_000_000, files: 4 }],
            stock_maps: vec![("mars_italy.map".into(), 299_000_000)],
            version: 7,
            ..Storage::default()
        }
    }

    #[test]
    fn a_tunnel_on_the_route() {
        let mut a = riding();
        let r = a.nav.as_ref().unwrap().route.clone();
        let (o, k) = (r.pts[0], 1.0 / r.pts[0].metres_per_unit());
        let c = crate::geo::bearing(r.pts[0], r.pts[1]);
        let (s, co) = crate::geo::sin_cos_deg(c);
        let at = |m: f32| Pt::new(o.x + (s * m * k) as i32, o.y - (co * m * k) as i32);
        let fix = |m: f32, i: u32| Fix { pos: Some(at(m)), speed_mps: 8.0, course: Some(c), sats: 12, hdop: 1.0, day: Some(20_600), time_s: Some(36_000 + i), ..Fix::default() };
        for i in 0..6 {
            a.on_fix(fix(i as f32 * 8.0, i), 1000 + i * 1000);
        }
        let (before, ridden) = (a.status().unwrap().along, a.ride.metres);
        assert_eq!(a.status().unwrap().state, State::On);
        a.dirty = false;
        // The receiver goes on saying that it has no position.
        for i in 0..200u32 {
            if i % 10 == 0 {
                a.on_fix(Fix { pos: None, ..Fix::default() }, 6_100 + i * 100);
            }
            a.step_by_itself(6_100 + i * 100);
        }
        let s = a.status().unwrap();
        assert!(a.reckon.active() && s.state == State::On && (130.0..175.0).contains(&(s.along - before)), "{} {:?}", s.along - before, s.state);
        assert!((130.0..175.0).contains(&(a.ride.metres - ridden)));
        // Light again.
        a.on_fix(fix(s.along + 10.0, 27), 27_000);
        assert!(!a.reckon.active() && a.status().unwrap().state == State::On);
    }

    /// What can be chosen on a page can be reached with the left button alone, and is in view when it is.
    #[test]
    fn the_buttons_reach_every_row_of_every_page() {
        use crate::pages::Kind;
        let mut a = riding();
        a.locked = true;
        a.storage = Some(stored());
        a.regions = some_regions();
        let mut pages = all_pages();
        pages.extend(Opt::ALL.iter().map(|o| Page::Choice(*o)));
        pages.extend((0..5).map(Page::PickAction));
        let mut reached = 0;
        for page in pages {
            let rows = a.rows(&page);
            if rows.is_empty() {
                continue;
            }
            a.open_page(page);
            let mut seen = vec![false; rows.len()];
            for _ in 0..rows.len() + 3 {
                a.on_button(Button::Left, Press::Click, 500);
                let open = a.pages.last().unwrap();
                let Some(i) = open.selected.filter(|i| *i < rows.len()) else { continue };
                seen[i] = true;
                let label = &rows[i].label;
                let only = !label.is_empty() && rows.iter().filter(|r| r.label == *label).count() == 1;
                assert!(!only || matches!(rows[i].act, Act::None) || a.place_of(label).is_some(), "{label} is out of view on {:?}", open.page);
            }
            for (r, seen) in rows.iter().zip(seen) {
                if !matches!(r.act, Act::None) && !matches!(r.kind, Kind::Button(false) | Kind::Main(false)) {
                    assert!(seen, "{} cannot be reached on {:?}", r.label, a.pages.last().unwrap().page);
                    reached += 1;
                }
            }
            assert!(a.locked);
            a.back(true);
        }
        assert!(reached > 200, "{reached}");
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
    fn a_map_is_offered_where_there_is_none() {
        let mut a = riding();
        a.on_fix(Fix { pos: a.pos, speed_mps: 6.0, ..Fix::default() }, 900);
        let y = a.offer_y(1000);
        tap(&mut a, 112, y, 1000);
        assert!(matches!(a.pages.last().unwrap().page, Page::Square(s) if s == square_at(Pt::from_lat_lon(45.01, 6.0))));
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
        b.restore(c.clone());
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
    fn back_to_the_start_the_same_way() {
        let mut a = free();
        for i in 0..100 {
            a.on_fix(Fix { pos: Some(Pt::from_lat_lon(45.0 + i as f64 * 1e-4, 6.0)), speed_mps: 10.0, course: Some(0.0), ..Fix::default() }, i * 1000);
        }
        a.open_page(Page::Ride);
        choose(&mut a, "Retrace ride", 200_000);
        let n = a.nav.as_ref().unwrap();
        assert!(n.route.pts[n.route.pts.len() - 1].units_to(Pt::from_lat_lon(45.0, 6.0)) < 1000.0 && n.route.length() > 1000.0);
    }

    #[test]
    #[cfg_attr(not(feature = "developer"), ignore = "for the developer build")]
    fn the_demo_never_shows_the_real_position() {
        let real = Pt::from_lat_lon(45.01, 6.3);
        let fix = |c| Fix { pos: Some(real), speed_mps: 6.0, course: Some(c), sats: 7, alt_m: Some(1234.0), ..Fix::default() };
        let far = |a: &App| [Some(a.view().centre), a.pos, a.status().map(|s| s.snapped)].into_iter().flatten().all(|p| p.units_to(real) * p.metres_per_unit() > 5000.0);
        let mine = || Box::new(Route::new("mine".into(), vec![real, Pt::new(real.x + 90_000, real.y)], vec![], vec![]));
        let mut a = app();
        a.on_weather(90_000.0, 20.0);
        a.on_fix(fix(10.0), 0);
        a.on_fix(fix(10.0), 1000);
        a.on_touch(&[(100, 150)], 1010);
        a.on_touch(&[(150, 190)], 1020);
        a.on_touch(&[], 1030);
        a.open_page(Page::Place(real));
        assert!(a.look.is_some() && !far(&a) && a.ride.metres > 0.0 && !a.ride.trail.is_empty());
        let rode = a.ride.metres;
        a.toggle(Setting::Demo);
        assert!(far(&a) && a.fix.alt_m.is_none() && a.status().is_none() && a.pages.is_empty(), "gone at once, before the first picture");
        assert!(a.ride.metres == 0.0 && a.ride.trail.is_empty() && a.ride.height.is_none());
        for t in 1..200u32 {
            a.on_fix(fix(t as f32), t * 1000);
            a.on_weather(80_000.0, 20.0);
            a.tick(t * 1000 + 1);
            assert!(far(&a) && a.pos.is_some() && a.fix.alt_m != Some(1234.0), "second {t}");
            assert!(a.nav.is_none() && a.ride.height.unwrap() < 700.0, "nor the rider's own route or height");
            if t == 50 {
                // A route chosen meanwhile waits until the demo is over.
                a.on_net(NetEvent::Route("Other".into(), Ok(mine())), t * 1000);
            }
        }
        let far_away = Pt::from_lat_lon(46.6, 10.6);
        let demo = (0..300).map(|i| Pt::new(far_away.x + i * 2000, far_away.y)).collect();
        // An uploaded demo is noticed.
        requests(&mut a);
        a.on_net(NetEvent::Storage(Some(stored())), 200_000);
        assert_eq!(requests(&mut a), [Request::Unfinished, Request::OpenMaps, Request::Demo]);
        a.on_net(NetEvent::Demo(Some(Box::new(Route::new("Demo".into(), demo, vec![], vec![])))), 200_000);
        (200..300u32).for_each(|t| a.tick(t * 1000));
        assert!(a.status().unwrap().state == State::On && far(&a), "the made-up ride follows the demo");
        // Afterwards the made-up position is gone as well, until the receiver speaks again.
        a.toggle(Setting::Demo);
        assert!(a.pos.is_none() && a.status().is_none() && a.ride.metres == rode);
        assert_eq!((a.nav.as_ref().unwrap().route.name.as_str(), a.route_name.as_str()), ("mine", "Other"));
        a.on_net(NetEvent::Demo(None), 300_000);
        assert!(a.nav.is_some(), "a demo that arrives too late is ignored");
        a.tick(300_000);
        assert!(a.pos.is_none());
        a.on_fix(fix(0.0), 301_000);
        assert_eq!(a.pos, Some(real));
    }

    #[test]
    #[cfg_attr(not(feature = "developer"), ignore = "for the developer build")]
    fn a_wrong_turn_in_the_demo_starts_a_search() {
        let mut a = app();
        a.toggle(Setting::Demo);
        let o = Pt::from_lat_lon(46.6, 10.6);
        let line = (0..500).map(|i| Pt::new(o.x + i * 2000, o.y)).collect();
        a.on_net(NetEvent::Demo(Some(Box::new(Route::new("Demo".into(), line, vec![], vec![])))), 0);
        (0..60u32).for_each(|t| a.tick(t * 1000));
        requests(&mut a);
        a.open_page(Page::Developer);
        choose(&mut a, "Take a wrong turn", 60_000);
        (70..110u32).for_each(|t| a.tick(t * 1000));
        let r = requests(&mut a);
        let Some(Request::FindWay(id, who, _, _)) = r.iter().find(|r| matches!(r, Request::FindWay(..))) else { panic!("{r:?}") };
        let joins = Pt::new(o.x + 25 * 2000, o.y);
        a.on_net(NetEvent::Way(*id, Ok(Box::new(Route::new("".into(), vec![who.at, Pt::new(joins.x, who.at.y), joins], vec![], vec![Turn::Arrive].into_iter().map(|t| crate::route::Cue { point: 2, turn: t, exit: 0, road: "".into() }).collect())))), 110_000);
        assert!(a.on_a_way());
        let mut back = 0;
        for t in 111..800u32 {
            a.tick(t * 1000);
            if !a.on_a_way() && back == 0 {
                back = t;
            }
        }
        assert!(back > 0 && a.status().unwrap().state != State::Off, "{back}");
    }

    #[test]
    #[cfg_attr(not(feature = "developer"), ignore = "for the developer build")]
    fn the_web_page_and_the_demo_have_nothing_to_do_with_each_other() {
        let mut a = riding();
        let (at, metres) = (a.pos, a.ride.metres);
        assert!(at.is_some());
        a.toggle(Setting::DebugPage);
        assert!(a.debugging() && !a.in_demo() && a.pos == at && a.ride.metres == metres && a.fake.is_none(), "the page changes nothing about the ride");
        assert!(a.state_json().contains("\"demo\":false") && !requests(&mut a).contains(&Request::Demo));
        a.toggle(Setting::Demo);
        assert!(a.debugging() && a.in_demo() && a.pos != at && a.state_json().contains("\"demo\":true"));
        assert_eq!(requests(&mut a), [Request::Demo], "nor the demo about the page");
        a.toggle(Setting::DebugPage);
        assert!(!a.debugging() && a.in_demo());
        a.toggle(Setting::Demo);
        assert!(!a.in_demo() && a.fake.is_none());
        // Neither is on after a restart.
        a.toggle(Setting::Demo);
        a.toggle(Setting::DebugPage);
        let mut b = riding();
        b.restore(a.config());
        assert!(!b.in_demo() && !b.debugging());
    }

    #[test]
    fn turning_wifi_back_on_leaves_the_web_page_off() {
        let mut a = riding();
        a.wifi = Wifi::Online("Home".into());
        a.set(Setting::DebugPage, true);
        requests(&mut a);
        let address = || NetEvent::DebugPage(Some("https://10.0.0.2/123456".into()));
        a.on_net(address(), 1);
        a.on_visitor("Computer", 2);
        assert!(a.debug_at.is_some() && !a.visitors.is_empty());
        a.wifi_switch();
        assert_eq!(requests(&mut a), [Request::DebugPage(None), Request::WifiOff]);
        assert!(a.wifi == Wifi::Off && !a.debugging() && a.debug_at.is_none() && a.visitors.is_empty());
        a.wifi_switch();
        assert_eq!(requests(&mut a), [Request::Scan]);
        a.on_net(NetEvent::Online { name: "Home".into() }, 3);
        a.on_net(address(), 4);
        assert!(!a.debugging() && a.debug_at.is_none());
    }

    #[test]
    fn the_web_page_is_off_until_asked_for() {
        let mut a = riding();
        assert!(!a.settings.on(Setting::DebugPage));
        a.toggle(Setting::DebugPage);
        assert_eq!(requests(&mut a), [Request::DebugPage(Some(0)), Request::Scan]);
        // The unit picks a code once, and it stays.
        a.set_code(424_242);
        assert!(matches!(&requests(&mut a)[..], [Request::Save(c)] if c.code == 424_242 && !c.resume));
        a.on_net(NetEvent::DebugPage(Some("https://10.0.0.2/123456".into())), 0);
        assert!(a.debug_at.is_some());
        a.toggle(Setting::DebugPage);
        assert!(a.debug_at.is_none());
        assert_eq!(requests(&mut a), [Request::DebugPage(None)]);
        a.set_resume(true);
        let r = requests(&mut a);
        let Request::Save(c) = &r[0] else { panic!("{r:?}") };
        let mut b = riding();
        b.restore(c.clone());
        assert!(b.resumes() && !b.debugging(), "the unit decides what to do with it");
        b.toggle(Setting::DebugPage);
        assert!(requests(&mut b).contains(&Request::DebugPage(Some(424_242))));
    }

    #[test]
    fn buttons_do_what_they_were_told_to() {
        let mut a = riding();
        let first = a.scale();
        // As it comes a click acts at once.
        a.on_button(Button::Left, Press::Click, 0);
        assert!(a.scale() < first);
        a.on_button(Button::Right, Press::Click, 100);
        assert!(!on_map(&a));
        a.at = 0;
        a.open_page(Page::Buttons);
        choose(&mut a, "Button preset", 1000);
        choose(&mut a, "Pages", 2000);
        assert_eq!(a.setup.keys, key_set(1));
        a.back(true);
        a.on_button(Button::Right, Press::Click, 5000);
        assert!(!on_map(&a));
        a.on_button(Button::Left, Press::Click, 5100);
        assert!(on_map(&a));
        // One changed by hand; the others stay.
        a.open_page(Page::Buttons);
        choose(&mut a, "Power", 9000);
        choose(&mut a, "Toggle theme", 10_000);
        assert!(a.setup.keys[4] == Action::Night && a.setup.keys[..4] == key_set(1)[..4]);
        assert!(matches!(a.pages.last().unwrap().page, Page::Buttons));
        a.back(true);
        a.on_button(Button::Power, Press::Click, 11_000);
        assert!(a.settings.on(Setting::Night));
    }

    #[test]
    fn every_action_can_be_done_at_any_time() {
        let mut px = vec![0u16; SCREEN_W * SCREEN_H];
        for mut a in [App::new(vec![], None), app(), riding()] {
            for (i, x) in Action::ALL.into_iter().enumerate() {
                let now = i as u32 * 1000;
                a.act(x, now);
                a.draw(&mut Canvas::new(&mut px, SCREEN_W, SCREEN_H), now);
                a.act(x, now + 100);
                a.draw(&mut Canvas::new(&mut px, SCREEN_W, SCREEN_H), now + 100);
                a.tick(now + 200);
            }
        }
    }

    #[test]
    fn profiles_have_their_own_pages_and_switches() {
        let mut a = riding();
        assert!(!a.settings.on(Setting::Paved));
        a.open_page(Page::Profiles);
        choose(&mut a, "Commute", 0);
        assert!(a.settings.on(Setting::Paved) && !a.settings.on(Setting::Food) && a.settings.on(Setting::Water) && a.shown_pages().len() == 2);
        a.set(Setting::Bends, false);
        choose(&mut a, "Road", 1000);
        assert!(!a.settings.on(Setting::Paved) && a.settings.on(Setting::Bends));
        choose(&mut a, "Commute", 2000);
        assert!(!a.settings.on(Setting::Bends));
        // A copy, renamed, and away again.
        choose(&mut a, "Add profile", 3000);
        choose(&mut a, "Copy Commute", 5000);
        assert_eq!((a.setup.profiles.len(), a.setup.profile().name.as_str()), (4, "Commute 2"));
        choose(&mut a, "Name", 8000);
        tap(&mut a, 12, 150, 9000); // q
        tap(&mut a, 200, 297, 9500); // Save
        assert_eq!(a.setup.profile().name, "Commute 2q");
        choose(&mut a, "Delete profile", 12_000);
        choose(&mut a, "Delete profile", 15_000);
        assert!(a.setup.profiles.len() == 3 && a.setup.used == 2);
        // All of it is there after a restart.
        a.back(true);
        let r = later(&mut a);
        let Some(Request::Save(c)) = r.iter().rev().find(|r| matches!(r, Request::Save(_))) else { panic!() };
        let mut b = App::new(vec![], None);
        b.restore(c.clone());
        assert!(b.setup.profile().name == "Commute" && !b.settings.on(Setting::Bends) && b.settings.on(Setting::Paved));
        // Off to the file and back, on another unit.
        let mut d = riding();
        d.set_setup(Setup::from_file(&b.setup_file()).unwrap());
        assert_eq!(d.setup, b.setup);
    }

    #[test]
    fn a_page_is_arranged_by_touch_and_by_buttons() {
        let mut a = riding();
        a.open_page(Page::Menu);
        choose(&mut a, "Settings", 0);
        choose(&mut a, "Pages", 0);
        let n = a.setup.profile().pages.len();
        choose(&mut a, "Add page", 1000);
        choose(&mut a, "Figures", 5000);
        assert_eq!((a.setup.profile().pages.len(), a.arranging()), (n + 1, Some(n)));
        // Speed is across the top, distance and time below it. One carried onto another: they change places.
        let shows = |a: &App, i: usize| a.setup.profile().pages[n].cells.all()[i].shows;
        let count = |a: &App| a.setup.profile().pages[n].cells.len();
        let was = page_idea(0).cells.figures();
        swipe(&mut a, (120, 60), (60, 150), 10_000);
        assert_eq!((shows(&a, 0), shows(&a, 1), count(&a)), (was[1], was[0], 5));
        // Chosen, and tapped again: something else in its place.
        tap(&mut a, 120, 60, 12_000);
        tap(&mut a, 120, 60, 13_000);
        choose(&mut a, "Graphs", 14_000);
        choose(&mut a, "Graph: route ahead", 15_000);
        assert_eq!((shows(&a, 0), a.arranging()), (Figure::RouteGraph, Some(n)));
        // The line below it follows the finger, a step at a time.
        swipe(&mut a, (120, EDIT.0 + EDIT.1 / 3), (120, EDIT.0 + EDIT.1 / 2 + 4), 16_000);
        let c = a.setup.profile().pages[n].cells.clone();
        assert_eq!((c.all()[0].h, c.all()[1].y, c.all()[1].h), (3, 3, 1));
        // Cut in two, and one of them away again.
        tap(&mut a, 120, 60, 17_000);
        tap(&mut a, 40, 296, 18_000);
        assert_eq!((count(&a), a.pages.last().unwrap().selected), (6, Some(1)));
        tap(&mut a, 120, 296, 19_000);
        assert_eq!((count(&a), a.pages.last().unwrap().selected), (5, None));
        assert_eq!(a.setup.profile().pages[n].cells, c);
        a.on_button(Button::Left, Press::Click, 21_000);
        a.on_button(Button::Left, Press::Click, 21_100);
        assert_eq!(a.pages.last().unwrap().selected, Some(1));
        a.on_button(Button::Right, Press::Click, 21_200);
        assert!(matches!(a.pages.last().unwrap().page, Page::PickFigure(_, 1, None)));
        a.on_button(Button::Power, Press::Click, 21_300);
        tap(&mut a, 204, 296, 22_000);
        assert_eq!(a.arranging(), None);
        // Off, moved and taken away; the last map stays.
        choose(&mut a, "Show this page", 23_000);
        assert!(!a.shown_pages().contains(&n));
        choose(&mut a, "Move up", 26_000);
        assert!(!a.setup.profile().pages[n - 1].on);
        choose(&mut a, "Remove page", 29_000);
        assert_eq!(a.setup.profile().pages.len(), n);
        a.back(true);
        // Nor can the last map be taken off its page.
        a.open_page(Page::Arrange(0));
        for i in 1..a.setup.profile().pages.len() {
            a.setup.profile_mut().pages[i].on = false;
        }
        tap(&mut a, 120, 140, 35_000);
        tap(&mut a, 120, 296, 35_500);
        assert!(on_map(&a));
        tap(&mut a, 120, 140, 36_000);
        assert!(matches!(a.pages.last().unwrap().page, Page::PickFigure(..)));
        let i = a.pages[0].selected.unwrap();
        assert!(a.rows(&Page::PickFigure(0, i, None)).iter().all(|r| matches!(r.act, Act::None | Act::Open(Page::Layout(..)))));
        assert!(a.rows(&Page::Layout(0, i)).iter().any(|r| r.label == "Remove field" && matches!(r.kind, crate::pages::Kind::Button(false))));
        a.back(true);
        a.open_page(Page::DataPage(0));
        choose(&mut a, "Remove page", 40_000);
        choose(&mut a, "Show this page", 41_000);
        assert!(a.setup.profile().pages.len() == n && a.shown_pages().contains(&0));
    }

    /// The page in the editor: where it begins, and how tall it is.
    const EDIT: (i32, i32) = (26, 246);

    /// Waiting, going, paused, finished: all from the control centre.
    #[test]
    fn a_ride_is_started_paused_and_finished_by_hand() {
        let mut a = App::new(vec![], None);
        a.on_net(NetEvent::Storage(Some(stored())), 0);
        a.on_net(NetEvent::Unfinished(None), 0);
        requests(&mut a);
        // On the way without having started: nothing counts, and after a minute it asks, once.
        ride_on(&mut a, 0, 50, 5.0);
        assert!(a.ride.metres == 0.0 && a.alert.is_none() && !a.recording());
        ride_on(&mut a, 50, 20, 5.0);
        assert_eq!(a.alert.as_ref().map(|x| x.title.as_str()), Some("Start ride?"));
        a.check().unwrap();
        tap(&mut a, 216, 295, 70_000); // No
        ride_on(&mut a, 71, 200, 5.0);
        assert!(a.alert.is_none() && a.ride.stage == Stage::Waiting && a.ride.metres == 0.0);
        assert!(!requests(&mut a).iter().any(|r| matches!(r, Request::Log(_) | Request::EndRide { .. })));
        let open = |a: &mut App, now| swipe(a, (120, 10), (120, 120), now);
        open(&mut a, 271_000);
        assert_eq!(a.items()[..3], [Item::Ride(Action::Pause), Item::Tools, Item::Menu]);
        tile(&mut a, Item::Ride(Action::Pause), 272_000);
        assert!(a.ride.stage == Stage::Going && !a.control);
        ride_on(&mut a, 273, 100, 5.0);
        let m = a.ride.metres;
        assert!((m - 500.0).abs() < 15.0, "{m}");
        // Paused by a button, and riding off without going on: nothing counts, and it asks sooner than at the start, once
        // for each pause.
        a.act(Action::Pause, 374_000);
        assert!(a.ride.stage == Stage::Paused && a.ride.aside.is_none());
        ride_on(&mut a, 375, 15, 5.0);
        assert!(a.alert.is_none());
        ride_on(&mut a, 390, 10, 5.0);
        assert_eq!(a.alert.as_ref().map(|x| (x.title.as_str(), x.ask)), Some(("Resume?", Some(Ask::GoOn))));
        a.check().unwrap();
        tap(&mut a, 216, 295, 400_000); // No
        ride_on(&mut a, 401, 74, 5.0);
        assert!(a.ride.metres == m && a.alert.is_none() && a.ride.stage == Stage::Paused);
        a.act(Action::Pause, 474_000);
        a.act(Action::Pause, 474_100);
        ride_on(&mut a, 475, 25, 5.0);
        a.answer(a.alert.as_ref().unwrap().ask.unwrap(), 499_000);
        assert_eq!(a.ride.stage, Stage::Going);
        a.answer(Ask::GoOn, 499_100);
        assert_eq!(a.ride.stage, Stage::Going, "a second yes does not pause it");
        (a.alert, a.ride.stage) = (None, Stage::Paused);
        a.ride.metres = m;
        // What was paused by hand is not started by the control centre. There it goes on, or is finished.
        open(&mut a, 499_200);
        a.close_control();
        a.tick(499_500);
        assert_eq!(a.ride.stage, Stage::Paused);
        open(&mut a, 500_000);
        assert_eq!(a.items()[..2], [Item::Ride(Action::Pause), Item::Ride(Action::Finish)]);
        tile(&mut a, Item::Ride(Action::Pause), 501_000);
        assert!(a.ride.stage == Stage::Going && !a.control);
        ride_on(&mut a, 502, 60, 5.0);
        assert!((a.ride.metres - m - 300.0).abs() < 20.0);
        // The same by buttons: down to the second one, and chosen.
        a.act(Action::Pause, 570_000);
        a.on_button(Button::Power, Press::Click, 570_100);
        requests(&mut a);
        a.on_button(Button::Left, Press::Click, 570_500);
        a.on_button(Button::Right, Press::Click, 570_800);
        assert!(a.ride.stage == Stage::Paused && matches!(a.pages.last().unwrap().page, Page::EndRide));
        assert!(!requests(&mut a).iter().any(|r| matches!(r, Request::EndRide { .. })));
        // Pressed twice in a hurry it asks nevertheless. What it opens on is to save it.
        a.on_button(Button::Right, Press::Click, 570_950);
        assert!(!requests(&mut a).iter().any(|r| matches!(r, Request::EndRide { .. })));
        a.on_button(Button::Right, Press::Click, 571_600);
        assert!(a.ride.stage == Stage::Waiting && a.ride.metres == 0.0 && !a.control);
        assert_eq!(a.alert.as_ref().map(|x| (x.title.as_str(), x.line.starts_with("0.8 km"))), Some(("Ride finished", true)));
        assert!(requests(&mut a).iter().any(|r| matches!(r, Request::EndRide { keep: true, .. })));
        ride_on(&mut a, 580, 30, 5.0);
        assert_eq!(a.ride.metres, 0.0);
        // Yes to the question, with the right button.
        ride_on(&mut a, 610, 45, 5.0);
        assert!(a.alert.as_ref().is_some_and(|x| x.ask.is_some()));
        a.on_button(Button::Right, Press::Click, 656_000);
        assert_eq!(a.ride.stage, Stage::Going);
    }

    #[test]
    fn a_ride_is_paused_while_the_control_centre_is_open() {
        let mut a = App::new(vec![], None);
        a.on_net(NetEvent::Storage(Some(stored())), 0);
        a.on_net(NetEvent::Unfinished(None), 0);
        let open = |a: &mut App, now| swipe(a, (120, 10), (120, 120), now);
        // Nothing to pause yet, and nothing that goes on by itself.
        open(&mut a, 500);
        assert!(a.control && a.ride.stage == Stage::Waiting);
        a.close_control();
        a.tick(1000);
        assert_eq!(a.ride.stage, Stage::Waiting);
        a.act(Action::Pause, 2_000);
        ride_on(&mut a, 3, 96, 5.0);
        let m = a.ride.metres;
        requests(&mut a);

        // What can be done with a ride that is paused is there at once, and what has been ridden is safe.
        open(&mut a, 101_000);
        assert!(a.control && a.ride.stage == Stage::Paused && a.ride.on());
        assert_eq!(a.items()[..2], [Item::Ride(Action::Pause), Item::Ride(Action::Finish)]);
        assert!(requests(&mut a).iter().any(|r| matches!(r, Request::Log(_))));
        // As long as the rider stands there it stays open, and paused.
        ride_on(&mut a, 102, 600, 0.0);
        assert!(a.control && a.ride.stage == Stage::Paused && a.ride.metres == m);
        // Pushing the bike does not count, and does not keep it open.
        ride_on(&mut a, 702, 10, 1.4);
        assert!(a.ride.metres == m && a.ride.stage == Stage::Paused);
        a.close_control();
        a.tick(712_600);
        assert!(a.ride.stage == Stage::Going && a.ride.metres == m && a.ride.aside.is_none());
        assert_eq!(a.message.as_ref().map(|m| m.0.as_str()), Some("Recording resumed"));

        // Rain on the screen opens it on the way: it closes by itself, and not a metre is missing.
        ride_on(&mut a, 713, 20, 5.0);
        let (m, t) = (a.ride.metres, a.ride.moving_ms);
        open(&mut a, 733_000);
        assert_eq!(a.ride.stage, Stage::Paused);
        ride_on(&mut a, 733, 40, 5.0);
        assert!(!a.control && a.ride.stage == Stage::Going);
        assert!((a.ride.metres - m - 200.0).abs() < 1.0 && a.ride.moving_ms - t == 40_000, "{} {}", a.ride.metres - m, a.ride.moving_ms - t);

        // It waits for the answer whether to finish; "Cancel" lets it go on.
        open(&mut a, 780_000);
        tile(&mut a, Item::Ride(Action::Finish), 781_000);
        ride_on(&mut a, 782, 30, 0.0);
        assert!(!a.control && a.ride.stage == Stage::Paused && matches!(a.pages.last().unwrap().page, Page::EndRide));
        choose(&mut a, "Cancel", 813_000);
        a.tick(814_000);
        assert!(a.ride.stage == Stage::Going && a.pages.is_empty());
        // So does "Resume", and any page that is opened from here.
        open(&mut a, 820_000);
        tile(&mut a, Item::Ride(Action::Pause), 821_000);
        assert!(a.ride.stage == Stage::Going && !a.control);
        open(&mut a, 822_000);
        tile(&mut a, Item::Tools, 823_000);
        a.tick(823_500);
        assert!(a.ride.stage == Stage::Going && matches!(a.pages.last().unwrap().page, Page::Tools));
        // The lap is there now.
        ride_on(&mut a, 824, 20, 5.0);
        let laps = a.ride.laps.len();
        choose(&mut a, "New lap", 845_000);
        assert!(a.ride.laps.len() == laps + 1 && a.ride.stage == Stage::Going);
        // The same by buttons: open, and closed again.
        a.pages.clear();
        a.act(Action::Control, 850_000);
        assert_eq!(a.ride.stage, Stage::Paused);
        a.on_button(Button::Power, Press::Click, 851_000);
        a.tick(851_500);
        assert!(!a.control && a.ride.stage == Stage::Going);
    }

    #[test]
    fn a_ride_that_begins_by_itself_is_paused_only_once_it_has_begun() {
        let mut a = free();
        a.on_net(NetEvent::Storage(Some(stored())), 0);
        a.on_net(NetEvent::Unfinished(None), 0);
        a.open_control(100);
        assert!(a.ride.stage == Stage::Going && a.ride.metres == 0.0);
        a.close_control();
        ride_on(&mut a, 1, 60, 5.0);
        a.open_control(61_000);
        assert_eq!(a.ride.stage, Stage::Paused);
        a.close_control();
        a.tick(61_500);
        assert_eq!(a.ride.stage, Stage::Going);
    }

    #[test]
    fn finish_and_discard_allow_a_change_of_mind() {
        let mut a = App::new(vec![], None);
        a.on_net(NetEvent::Storage(Some(stored())), 0);
        a.on_net(NetEvent::Unfinished(None), 0);
        a.act(Action::Pause, 50);
        ride_on(&mut a, 1, 45, 5.0);
        a.act(Action::Pause, 47_000);
        let distance = a.ride.metres;
        assert!(distance > crate::record::MIN_SAVE_M);
        a.open_control(48_000);
        tile(&mut a, Item::Ride(Action::Finish), 49_000);
        choose(&mut a, "Discard ride", 50_000);
        choose(&mut a, "Keep ride", 51_000);
        choose(&mut a, "Cancel", 52_000);
        assert!(a.pages.is_empty() && a.ride.stage == Stage::Paused && a.ride.metres == distance);
        assert!(!requests(&mut a).iter().any(|r| matches!(r, Request::EndRide { .. })));
        a.open_control(53_000);
        tile(&mut a, Item::Ride(Action::Finish), 54_000);
        choose(&mut a, "Discard ride", 55_000);
        assert!(matches!(a.pages.last().unwrap().page, Page::DiscardRide));
        choose(&mut a, "Discard ride", 56_000);
        assert_eq!(a.ride.stage, Stage::Waiting);
        assert!(requests(&mut a).iter().any(|r| matches!(r, Request::EndRide { keep: false, .. })));
    }

    #[test]
    fn ride_readings_and_touch_targets_share_the_grid() {
        let a = App::new(vec![], None);
        for i in [1, 2, 3, 4, 5] {
            let cells = page_idea(i).cells;
            let boxes: Vec<_> = cells.all().iter().map(|c| a.cell_box(&cells, c)).collect();
            for (j, &(x, y, w, h)) in boxes.iter().enumerate() {
                assert!(x >= 0 && y >= STATUS_H && x + w <= 240 && y + h <= 320 && h >= 50);
                for &(xx, yy, ww, hh) in &boxes[..j] {
                    assert!(x >= xx + ww || xx >= x + w || y >= yy + hh || yy >= y + h);
                }
            }
            assert_eq!(boxes.iter().map(|b| b.2 * b.3).sum::<i32>(), 240 * (320 - STATUS_H));
            if i == 1 {
                let speed = boxes[cells.find(Figure::Speed).unwrap()];
                assert!(speed.3 >= a.fonts.digits[3].height + a.fonts.text.height + 5);
                assert!(boxes[cells.find(Figure::Map).unwrap()].3 >= 180);
            }
        }
    }

    #[test]
    fn the_card_with_the_turn_is_small_and_can_be_sent_away() {
        let mut pts: Vec<Pt> = (0..100).map(|i| Pt::from_lat_lon(45.0 + i as f64 * 1e-4, 6.0)).collect();
        pts.extend((1..100).map(|i| Pt::from_lat_lon(45.0099, 6.0 + i as f64 * 1e-4)));
        let cue = |point, turn, road: &str| crate::route::Cue { point, turn, exit: 0, road: road.into() };
        let r = Route::new("R".into(), pts.clone(), vec![], vec![cue(99, Turn::Right, "Avenue of the very long name"), cue(198, Turn::Arrive, "")]);
        let mut a = App::new(vec![], Some(r));
        a.set_opt(Opt::Record, 1);
        let ride = |a: &mut App, from: usize, to: usize| {
            for i in from..to {
                a.on_fix(Fix { pos: Some(pts[i]), speed_mps: 11.0, course: Some(0.0), ..Fix::default() }, i as u32 * 1000);
                a.tick(i as u32 * 1000 + 100);
            }
        };
        ride(&mut a, 0, 40);
        assert!(a.card(40_000).is_none(), "far away");
        ride(&mut a, 40, 80);
        let k = a.card(80_000).unwrap().at;
        // The entire prompt, including the old compass position, opens the turns.
        let map = a.map_area();
        assert_eq!((k.0, k.1, k.2), (map.0, map.1, map.2));
        assert!(k.3 <= 54);
        let north = a.settings.on(Setting::NorthUp);
        tap(&mut a, k.0 + k.2 - 22, k.1 + 22, 80_000);
        assert!(matches!(a.pages.last().unwrap().page, Page::Turns | Page::Route));
        assert_eq!(a.settings.on(Setting::NorthUp), north);
        a.back(true);
        // Even a single row of map must still be visible and tappable during a turn.
        let original = a.at;
        a.try_page(crate::setup::DataPage::new(crate::cells::Cells::rows(&[(1, &[Figure::Map]), (5, &[Figure::Speed])])));
        let strip = a.card(80_000).unwrap().at;
        assert_eq!(strip.1, STATUS_H + 50);
        tap(&mut a, 120, STATUS_H + 25, 80_000);
        assert!(a.map_expanded);
        let full = a.card(80_100).unwrap().at;
        assert!(full.1 < strip.1 && full.0 == 0 && full.2 == 240);
        a.go_to(original);
        assert!(!a.map_expanded);
        // Pushed up: gone until something changes.
        swipe(&mut a, (k.0 + 30, k.1 + 20), (k.0 + 30, 2), 80_000);
        assert!(a.card(81_000).is_none() && a.look.is_none() && !a.control);
        ride(&mut a, 82, 95);
        assert!(a.card(95_000).is_none());
        // On a page of figures it comes when there is news, stays for a while, and leads to the turns.
        a.hushed = None;
        a.go_to(1);
        assert!(!on_map(&a));
        ride(&mut a, 60, 72);
        assert!(a.card(72_000).is_none(), "seen long enough");
        ride(&mut a, 72, 97);
        let k = a.card(97_000).unwrap().at;
        let cells = a.cells();
        let speed = a.cell_box(&cells, &cells.all()[cells.find(Figure::Speed).unwrap()]);
        assert_eq!((k.0, k.1, k.2), (0, speed.1 + speed.3, 240));
        tap(&mut a, k.0 + 20, k.1 + 10, 97_500);
        assert!(matches!(a.pages.last().unwrap().page, Page::Turns | Page::Route));
    }

    #[test]
    fn a_strap_is_found_added_shown_and_kept() {
        use crate::sensors::{SensorEvent, HEART, HEART_DATA};
        let mut a = free();
        let addr = [1, 2, 3, 4, 5, 6];
        a.wifi = Wifi::Online("Home".into());
        a.open_page(Page::Sensors);
        choose(&mut a, "Pair sensor", 1000);
        assert_eq!(requests(&mut a), [Request::WifiOff], "only one of the radios is on at a time");
        a.tick(1200);
        assert!(a.wanted_sensors().search);
        a.on_sensor(SensorEvent::Found { addr, kind: 1, gives: HEART, name: "Strap".into(), rssi: -50 }, 2000);
        choose(&mut a, "Strap", 3000);
        let r = requests(&mut a);
        assert!(matches!(&r[..], [Request::Save(c)] if c.sensors.len() == 1), "{r:?}");
        assert_eq!(a.wanted_sensors().connect, [(addr, 1)]);
        a.on_sensor(SensorEvent::Up(addr), 4000);
        a.on_sensor(SensorEvent::Data(addr, HEART_DATA, vec![0, 131]), 4500);
        a.tick(4600);
        a.back(true);
        assert_eq!(a.ride.body.heart, Some(131));
        assert_eq!(a.values(&[Figure::Heart])[0].1 .0, "131");
        ride_on(&mut a, 5, 4, 5.0);
        a.on_sensor(SensorEvent::Data(addr, HEART_DATA, vec![0, 141]), 9000);
        ride_on(&mut a, 9, 4, 5.0);
        assert!(a.ride.effort.heart().is_some_and(|(mean, most)| (131..141).contains(&mean) && most == 141));
        // Wi-Fi would silence it: on a ride that is recorded, the unit asks first.
        assert_eq!(a.ride.stage, Stage::Going);
        requests(&mut a);
        a.toggle(Setting::DebugPage);
        a.check().unwrap();
        assert_eq!(a.alert.take().and_then(|x| x.ask), Some(Ask::Web));
        assert!(a.wifi == Wifi::Off && !a.debugging());
        assert!(!requests(&mut a).iter().any(|r| matches!(r, Request::Scan | Request::DebugPage(_))));
        a.wifi_switch();
        assert!(a.wifi == Wifi::Off && a.alert.as_ref().is_some_and(|x| x.ask == Some(Ask::Wifi)));
        a.answer(Ask::Wifi, 9100);
        assert!(a.wifi != Wifi::Off && !a.wanted_sensors().on() && !a.debugging());
        a.wifi_off();
        a.toggle(Setting::DebugPage);
        a.answer(Ask::Web, 9200);
        assert!(a.wifi != Wifi::Off && a.debugging());
        a.wifi_off();
        a.alert = None;
        // The demo has a heart of its own, and shows nothing of this one.
        if crate::dev::ENABLED {
            a.toggle(Setting::Demo);
            a.tick(14_000);
            assert!(!a.wanted_sensors().on() && a.rows(&Page::Sensors).iter().all(|r| !r.label.contains("Strap")));
            a.toggle(Setting::Demo);
        }
        a.wifi = Wifi::Off;
        let mut b = App::new(vec![], None);
        b.restore(a.config());
        assert_eq!(b.wanted_sensors().connect, [(addr, 1)]);
        b.open_page(Page::Sensors);
        choose(&mut b, "Strap", 16_000);
        choose(&mut b, "Forget sensor", 17_000);
        assert!(!b.wanted_sensors().on());
    }

    pub(crate) fn ride_on(a: &mut App, from: u32, seconds: u32, mps: f32) {
        for t in from..from + seconds {
            let f = Fix { pos: Some(Pt::from_lat_lon(45.0 + t as f64 * mps as f64 / 111_200.0, 6.5)), speed_mps: mps, course: Some(0.0), time_s: Some(36_000 + t), day: Some(20_649), ..Fix::default() };
            a.on_fix(f, t * 1000);
            a.tick(t * 1000 + 500);
        }
    }

    /// Slower than the rider has chosen, nothing counts.
    #[test]
    fn it_pauses_below_the_chosen_speed() {
        let ridden = |choice: u8, kmh: f32| {
            let mut a = free();
            a.set_opt(Opt::AutoPause, choice);
            ride_on(&mut a, 0, 100, 5.0);
            let before = (a.ride.metres, a.ride.moving_ms);
            ride_on(&mut a, 100, 100, kmh / 3.6);
            assert_eq!(a.ride.elapsed_ms / 10_000, 19);
            (a.ride.metres > before.0 + 1.0, a.ride.moving_ms > before.1 + 50_000, a.ride.standing)
        };
        for (choice, kmh, rides) in [(2, 3.3, true), (2, 2.7, false), (1, 2.7, true), (1, 2.2, true), (1, 1.7, false), (0, 1.7, true), (3, 4.3, true), (3, 3.7, false), (4, 5.3, true), (4, 4.7, false)] {
            assert_eq!(ridden(choice, kmh), (rides, rides, !rides), "choice {choice} at {kmh} km/h");
        }
        assert_eq!(crate::setup::Options::default().get(Opt::AutoPause), 2);
    }

    /// A message lies over the lowest row of the menu: the icons there have to work all the same.
    #[test]
    fn the_menu_works_under_a_message() {
        for (demo, x) in [(false, 34), (false, 90), (false, 146), (true, 90)] {
            let mut a = App::new(vec![], None);
            a.set(Setting::Demo, demo);
            a.on_net(NetEvent::Demo(None), 900);
            a.set(Setting::Demo, false);
            a.say("There is no demo route on the unit", 1000);
            a.open_page(Page::Menu);
            a.tick(1100);
            tap(&mut a, x, 285, 1500);
            for t in 0..40 {
                a.tick(1600 + t * 100);
            }
            assert_eq!(a.pages.len(), 2, "{demo} {x}");
        }
    }

    /// What the unit has to say takes only the touches that are meant for it, and none while a menu hides it.
    #[test]
    fn a_message_is_in_nobodys_way() {
        let mut a = App::new(vec![], None);
        let lap = |a: &mut App, now| {
            a.show_lap(crate::ride::Lap { metres: 1000.0, moving_ms: 150_000, ..Default::default() }, now);
            a.check().unwrap();
        };
        lap(&mut a, 1000);
        a.open_page(Page::Menu);
        let n = a.pages.len();
        tap(&mut a, 220, 20, 1100); // the cross of the menu
        assert!(n == 1 && a.pages.is_empty() && a.alert.is_some());
        let at = a.at;
        swipe(&mut a, (200, 45), (60, 45), 1500);
        assert!(a.at != at && a.alert.is_some(), "the pages still turn");
        tap(&mut a, 120, 295, 3000);
        assert!(a.alert.is_none());
        lap(&mut a, 4000);
        let before = a.at;
        a.on_button(Button::Right, Press::Click, 4100);
        assert!(a.at != before, "a button does what it always does");
        lap(&mut a, 5000);
        a.step_by_itself(5000 + 5_900);
        assert!(a.alert.is_some());
        a.step_by_itself(5000 + 6_100);
        assert!(a.alert.is_none());
    }

    #[test]
    fn laps_and_reminders_come_by_themselves() {
        let mut a = free();
        a.set_opt(Opt::AutoLap, 1);
        a.set_opt(Opt::Remind, 1);
        ride_on(&mut a, 0, 330, 6.5);
        assert_eq!((a.ride.laps.len(), a.ride.laps[0].metres as i32 / 10), (2, 100));
        // The next kilometre is full after 462 seconds; by then the word about this one is long gone.
        ride_on(&mut a, 330, 100, 6.5);
        assert!(a.alert.is_none());
        a.set_opt(Opt::AutoLap, 0);
        ride_on(&mut a, 430, 475, 6.5);
        assert_eq!(a.alert.as_ref().map(|x| x.title.as_str()), Some("Time to refuel"));
        a.check().unwrap();
        ride_on(&mut a, 905, 10, 6.5);
        assert!(a.alert.is_none());
        // By hand, and paused: nothing is counted.
        let (n, m) = (a.ride.laps.len(), a.ride.metres);
        a.act(Action::Lap, 924_000);
        assert_eq!(a.ride.laps.len(), n + 1);
        a.act(Action::Pause, 924_100);
        ride_on(&mut a, 925, 30, 6.5);
        assert_eq!(a.ride.metres, m);
        a.act(Action::Pause, 955_000);
        ride_on(&mut a, 955, 30, 6.5);
        assert!((a.ride.metres - m - 195.0).abs() < 30.0, "{}", a.ride.metres - m);
    }

    #[test]
    fn the_unit_switches_itself_off() {
        let mut a = free();
        a.set_opt(Opt::Sleep, 1);
        a.tick(1000);
        ride_on(&mut a, 41, 2400, 5.0);
        requests(&mut a);
        // Half an hour after the last of it, and of a touch.
        for t in 2500..3000 {
            a.tick(t * 1000);
        }
        tap(&mut a, 120, 150, 3_000_000);
        for t in 3001..4790 {
            a.tick(t * 1000);
        }
        assert!(!requests(&mut a).contains(&Request::SwitchOff));
        for t in 4790..4900 {
            a.tick(t * 1000);
        }
        assert_eq!(requests(&mut a).iter().filter(|r| **r == Request::SwitchOff).count(), 1);
    }

    #[test]
    fn a_ride_is_recorded_and_goes_on_after_a_restart() {
        use crate::log::{Log, Unfinished, HEAD};
        let mut a = free();
        a.on_net(NetEvent::Storage(Some(stored())), 0);
        // Also without any saved settings. Until the answer is there, nothing is written.
        assert!(requests(&mut a).contains(&Request::Unfinished));
        ride_on(&mut a, 0, 50, 5.0);
        assert!(requests(&mut a).is_empty());
        a.ride = a.new_ride();
        a.on_net(NetEvent::Unfinished(None), 0);
        a.on_net(NetEvent::Storage(Some(stored())), 0);
        assert!(!requests(&mut a).contains(&Request::Unfinished), "once is enough");
        ride_on(&mut a, 0, 100, 5.0);
        a.act(Action::Lap, 100_000);
        ride_on(&mut a, 101, 60, 5.0);
        a.open_page(Page::Menu);
        choose(&mut a, "Settings", 169_000);
        choose(&mut a, "Turn off", 170_000);
        assert!(a.leaving.is_some());
        a.on_button(Button::Right, Press::Click, 170_500);
        let r = requests(&mut a);
        assert_eq!(r.last(), Some(&Request::SwitchOff));
        let mut file = HEAD.to_vec();
        r.iter().for_each(|r| if let Request::Log(l) = r { file.extend(l) });
        let (log, _) = Log::decode(&file).unwrap();
        assert!(log.points > 150 && log.laps.len() == 1 && (log.totals.lap.metres - a.ride.metres).abs() < 1.0);
        let u = Unfinished::new(log).unwrap();

        // An hour later it goes on.
        let mut b = free();
        b.on_net(NetEvent::Storage(Some(stored())), 0);
        requests(&mut b);
        // It has gone a few metres before it hears of the old ride.
        ride_on(&mut b, 3590, 10, 5.0);
        b.on_net(NetEvent::Unfinished(Some(Box::new(u.clone()))), 0);
        ride_on(&mut b, 3600, 40, 5.0);
        assert!((b.ride.metres - a.ride.metres - 245.0).abs() < 12.0 && b.ride.laps.len() == 1);
        assert!(!requests(&mut b).iter().any(|r| matches!(r, Request::EndRide { .. })));
        b.open_page(Page::Ride);
        choose(&mut b, "Finish", 3_700_000);
        choose(&mut b, "Save ride", 3_701_000);
        let r = requests(&mut b);
        assert!(matches!(&r[..], [Request::Log(_), Request::EndRide { keep: true, .. }, ..]), "{r:?}");
        assert!(b.ride.metres == 0.0 && b.pages.is_empty());

        // The next day it is another ride.
        let mut c = free();
        c.on_net(NetEvent::Storage(Some(stored())), 0);
        c.on_net(NetEvent::Unfinished(Some(Box::new(u))), 0);
        requests(&mut c);
        ride_on(&mut c, 40_000, 40, 5.0);
        let r = requests(&mut c);
        assert!(matches!(&r[..], [Request::EndRide { keep: true, .. }, rest @ ..] if !rest.is_empty() && rest.iter().all(|r| matches!(r, Request::Log(_)))), "{r:?}");
        assert!(c.ride.metres > 100.0 && c.ride.metres < 250.0, "{}", c.ride.metres);

        // Neither the demo nor a ride that has not been started leaves anything behind.
        if crate::dev::ENABLED {
            c.toggle(Setting::Demo);
            requests(&mut c);
            (0..200u32).for_each(|t| c.tick(41_000_000 + t * 1000));
            ride_on(&mut c, 41_300, 60, 5.0);
            assert!(!requests(&mut c).iter().any(|r| matches!(r, Request::Log(_) | Request::EndRide { .. })));
            c.toggle(Setting::Demo);
        }
        c.act(Action::Finish, 41_390_000);
        c.set_opt(Opt::Record, 0);
        requests(&mut c);
        ride_on(&mut c, 41_400, 60, 5.0);
        assert!(!requests(&mut c).iter().any(|r| matches!(r, Request::Log(_))));
    }

    /// The storage chip's side of a ride. What is written there stays, whatever becomes of the unit.
    #[derive(Default)]
    struct Chip {
        log: Vec<u8>,
        rides: Vec<Vec<u8>>,
    }
    impl Chip {
        /// Does what the unit asks for, in the same way as `library` does. Says whether something was written.
        fn serve(&mut self, a: &mut App) -> bool {
            let before = self.log.len();
            for r in requests(a) {
                match r {
                    Request::Log(l) => {
                        if self.log.is_empty() {
                            self.log = crate::log::HEAD.to_vec();
                        }
                        // A line that was cut short is filled up.
                        let over = (self.log.len() - crate::log::HEAD.len()) % crate::log::LINE;
                        self.log.resize(self.log.len() + (crate::log::LINE - over) % crate::log::LINE, 0);
                        self.log.extend(l);
                    }
                    Request::EndRide { keep, .. } => {
                        let l = core::mem::take(&mut self.log);
                        if keep {
                            self.rides.push(l);
                        }
                    }
                    _ => {}
                }
            }
            self.log.len() != before
        }
        /// The unit starts, whatever it did before, and finds what is on the chip. Rides are started by hand.
        fn start(&self) -> App<'static> {
            use crate::log::{Log, Unfinished};
            let mut a = App::new(vec![], None);
            a.on_net(NetEvent::Storage(Some(stored())), 0);
            assert!(requests(&mut a).contains(&Request::Unfinished));
            a.on_net(NetEvent::Unfinished(Log::decode(&self.log).and_then(|(l, _)| Unfinished::new(l)).map(Box::new)), 0);
            a
        }
    }
    /// On the way north: so many metres from the start, at this time.
    pub(crate) fn north(metres: f64, at: u32, mps: f32) -> Fix {
        Fix { pos: Some(Pt::from_lat_lon(45.0 + metres / 111_200.0, 6.5)), speed_mps: mps, course: Some(0.0), time_s: Some(at % 86_400), day: Some(at / 86_400), ..Fix::default() }
    }
    const MORNING: u32 = 1_784_000_000;

    #[test]
    fn a_ride_that_has_not_moved_yet_goes_on_as_well() {
        let mut chip = Chip::default();
        let mut a = chip.start();
        a.tick(100);
        a.act(Action::Pause, 1_000);
        assert!(chip.serve(&mut a), "that it has been started is written at once");
        // Off and on again before the first metre: the rider does not have to start it a second time.
        let mut b = chip.start();
        assert!(b.ride.stage == Stage::Going && b.ride.metres == 0.0);
        ride_on(&mut b, 0, 60, 5.0);
        chip.serve(&mut b);
        assert!((b.ride.metres - 295.0).abs() < 6.0 && b.alert.is_none());
        let c = chip.start();
        assert!((c.ride.metres - b.ride.metres).abs() <= 25.0, "{} {}", c.ride.metres, b.ride.metres);
        // Discarded, nothing comes back.
        b.end_ride(false, 61_000);
        chip.serve(&mut b);
        assert!(chip.start().ride.stage == Stage::Waiting && chip.rides.is_empty());
        // Started at once, before the chip has answered.
        let mut d = App::new(vec![], None);
        d.act(Action::Pause, 200);
        d.on_net(NetEvent::Storage(Some(stored())), 500);
        d.act(Action::Pause, 600);
        d.act(Action::Pause, 700);
        d.on_net(NetEvent::Unfinished(None), 900);
        assert!(chip.serve(&mut d) && chip.start().ride.stage == Stage::Going);
    }

    /// Started under a roof and restarted there: the unit does not know when that was. Not a second of the way may be missing
    /// for it.
    #[test]
    fn a_ride_started_before_the_time_was_known_misses_nothing() {
        for told in [None, Some(MORNING - 3000 * 86_400)] {
            let mut chip = Chip::default();
            let mut a = chip.start();
            if let Some(at) = told {
                // The receiver tells a time before it has seen a satellite, but a wrong one.
                a.on_fix(Fix { time_s: Some(at % 86_400), day: Some(at / 86_400), ..Fix::default() }, 500);
            }
            a.act(Action::Pause, 1_000);
            chip.serve(&mut a);
            let mut b = chip.start();
            for t in 0..60 {
                b.on_fix(north(t as f64 * 5.0, MORNING + t, 5.0), t * 1000);
                b.tick(t * 1000 + 100);
                chip.serve(&mut b);
            }
            b.save_ride();
            chip.serve(&mut b);
            let l = crate::log::Log::decode(&chip.log).unwrap().0;
            let first = l.first.unwrap();
            assert!(first.at <= MORNING + 3 && l.points >= 57, "{told:?}: the first after {} s, {} points", first.at - MORNING, l.points);
            assert!((55_000..=60_000).contains(&l.totals.lap.moving_ms), "{told:?}: {}", l.totals.lap.moving_ms);
        }
    }

    /// The clock of the unit begins again after 49 days, and after half of that what has never been counts as still to come.
    #[test]
    fn a_ride_is_written_down_however_long_the_unit_has_been_on() {
        for (on, by_hand) in [100, u32::MAX / 2 + 5_000, u32::MAX - 20_000].into_iter().flat_map(|on| [(on, true), (on, false)]) {
            let mut chip = Chip::default();
            let mut a = chip.start();
            a.set_opt(Opt::Record, !by_hand as u8);
            if by_hand {
                a.act(Action::Pause, on);
            }
            for t in 1..60 {
                let now = on.wrapping_add(t * 1000);
                a.on_fix(north(t as f64 * 5.0, MORNING + t, 5.0), now);
                a.tick(now.wrapping_add(100));
                chip.serve(&mut a);
                let there = crate::log::Log::decode(&chip.log).map_or(0, |l| l.0.points);
                assert!(there + 8 >= t, "on for {on} ms, by hand: {by_hand}: after {t} s {there} points are safe");
            }
        }
    }

    #[test]
    fn a_wrong_clock_does_not_tear_a_ride_apart() {
        let mut chip = Chip::default();
        let mut a = chip.start();
        a.act(Action::Pause, 0);
        let (mut metres, mut now) = (0.0, 0);
        let mut ride = |a: &mut App, chip: &mut Chip, from: u32, seconds: u32| {
            for t in 0..seconds {
                (metres, now) = (metres + 5.0, now + 1000);
                a.on_fix(north(metres, from + t, 5.0), now);
                a.tick(now + 100);
                chip.serve(a);
            }
        };
        ride(&mut a, &mut chip, MORNING, 100);
        // Years off for a few seconds, as after a cold start: nobody believes that.
        for wrong in [946_684_800 + 1_000_000_000, MORNING - 600 * 86_400, MORNING + 7 * 86_400] {
            ride(&mut a, &mut chip, wrong, 8);
        }
        ride(&mut a, &mut chip, MORNING + 124, 100);
        assert!(chip.rides.is_empty() && (a.ride.metres - 1115.0).abs() < 10.0, "{}", a.ride.metres);
        let l = crate::log::Log::decode(&chip.log).unwrap().0;
        assert!(l.points >= 190 && l.last.unwrap().at < MORNING + 224 && l.first.unwrap().at < MORNING + 5);
        // A night: the ride has been started by hand, so it goes on.
        ride(&mut a, &mut chip, MORNING + 10 * 3600, 100);
        assert!(chip.rides.is_empty() && (a.ride.metres - 1615.0).abs() < 10.0, "{}", a.ride.metres);
        // The clock was wrong until now: a file cannot go back in time, so what comes is another ride. Nothing is lost.
        ride(&mut a, &mut chip, MORNING - 86_400, 100);
        assert!(chip.rides.len() == 1 && a.ride.stage == Stage::Going, "{}", chip.rides.len());
        let first = crate::log::Log::decode(&chip.rides[0]).unwrap().0;
        assert!((first.totals.lap.metres - 1615.0).abs() < 10.0 && (a.ride.metres - 450.0).abs() < 10.0, "{} {}", first.totals.lap.metres, a.ride.metres);
    }

    /// More than a thousand kilometres in four days, with nights, laps, and a unit that is switched off or fails every now
    /// and then, also in the middle of writing.
    #[test]
    fn a_thousand_kilometres_survive_any_number_of_restarts() {
        const MPS: f32 = 20.0;
        let mut dice = 7u32;
        let mut roll = |n: u32| {
            dice = dice.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (dice >> 8) % n
        };
        let mut chip = Chip::default();
        let mut a = chip.start();
        a.act(Action::Pause, 0);
        let (mut metres, mut at, mut starts, mut most_lost) = (0.0f64, MORNING, 0u32, 0.0f32);
        while metres < 1_100_000.0 {
            let whole = roll(3) == 0;
            for t in 1..=600 + roll(4000) {
                (metres, at) = (metres + MPS as f64, at + 1);
                a.on_fix(north(metres, at, MPS), t * 1000);
                a.tick(t * 1000 + 100);
                if metres as u32 % 50_000 < 20 {
                    a.act(Action::Lap, t * 1000 + 200);
                }
                chip.serve(&mut a);
            }
            if whole {
                // Switched off as it should be.
                a.save_ride();
                chip.serve(&mut a);
            } else if roll(2) == 0 {
                // The power goes while the last lines are being written.
                let n = chip.log.len();
                chip.log.truncate(n - roll(120) as usize);
            }
            let had = a.ride.metres;
            a = chip.start();
            starts += 1;
            let lost = had - a.ride.metres;
            assert!(a.ride.stage == Stage::Going && lost >= -0.5 && lost <= if whole { 0.5 } else { 11.0 * MPS }, "restart {starts}: {had} {}", a.ride.metres);
            most_lost = most_lost.max(lost);
            // A pause, or a night.
            at += [20, 300, 9 * 3600][roll(3) as usize];
        }
        let r = &a.ride;
        // A second or two at each start does not count: the first fix only says where it is.
        let missing = metres as f32 - r.metres;
        assert!(starts > 15 && (0.0..starts as f32 * 13.0 * MPS).contains(&missing), "{starts} restarts, {} m of {metres} m, at most {most_lost} m at once", r.metres);
        assert!(r.metres > 1_090_000.0 && (r.average() - MPS).abs() < 0.2 && r.laps.len() >= 19, "{} {} {}", r.metres, r.average(), r.laps.len());
        assert!(r.trail.len() <= crate::ride::MAX_TRAIL && r.trail.len() > 5_000);
        a.act(Action::Finish, 100);
        chip.serve(&mut a);
        assert!(chip.rides.len() == 1 && a.ride.stage == Stage::Waiting, "one ride, not several");
        // The file of it says the same.
        let l = crate::log::Log::decode(&chip.rides[0]).unwrap();
        let f = crate::fit::read(&crate::fit::write(&l).unwrap(), false).unwrap();
        assert!((metres as f32 - f.metres - missing).abs() < 1.0 && f.start < MORNING + 10 && f.laps as usize == l.0.laps.len() + 1, "{} {}", f.metres, f.laps);
    }

    /// Every screen still has room for the figures of a ride of several days.
    #[test]
    fn the_figures_of_a_very_long_ride_have_room() {
        let mut a = app();
        a.on_net(NetEvent::Storage(Some(stored())), 0);
        a.on_net(NetEvent::Unfinished(None), 0);
        a.goals.go_on = true;
        let laps = vec![crate::ride::Lap { metres: 1_000.0, moving_ms: 150_000, climbed: 12.0, fastest: 9.0 }; crate::ride::MAX_LAPS];
        let whole = crate::ride::Lap { metres: 1_234_567.0, moving_ms: 199 * 3_600_000 + 3_599_000, climbed: 18_765.0, fastest: 22.0 };
        a.ride.go_on(whole, 18_432.0, 299 * 3_600_000 + 3_599_000, laps, vec![], 64.0);
        for miles in [false, true] {
            a.set_opt(Opt::Units, miles as u8);
            // The narrowest place is a third of the screen, with some space beside the figure.
            let d = &a.fonts.digits[0];
            let wide = |v: &crate::figures::Value| d.width(&v.0) + if v.1.is_empty() { 0 } else { d.width(":") + d.width(&v.1) };
            let bad: Vec<_> = Figure::ALL.iter().filter(|f| **f != Figure::Street).filter_map(|f| a.known(*f)).filter(|(v, _)| wide(v) > 74).collect();
            assert!(bad.is_empty(), "{bad:?}");
            for p in [Page::Ride, Page::Tools, Page::Menu, Page::EndRide] {
                for r in a.rows(&p) {
                    let (label, value) = crate::pages::fitted(&a.fonts, &r);
                    assert_eq!((label, value), (r.label.clone(), r.value.clone()));
                }
            }
        }
        assert_eq!(a.ride.end_lap(), None, "no more laps than the list can hold");
    }

    #[test]
    #[cfg_attr(not(feature = "developer"), ignore = "for the developer build")]
    fn non_stop_keeps_asking_for_frames() {
        let mut a = riding();
        a.dirty = false;
        a.on_frame(FrameTimes::default(), 10);
        assert!(!a.dirty);
        a.set(Setting::NonStop, true);
        a.dirty = false;
        a.on_frame(FrameTimes::default(), 20);
        assert!(a.dirty);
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
        let w = |kb, n| NetEvent::Whole(Whole { id: "corse".into(), name: "Corse".into(), part: (1, 1), kb: (kb, 28_410), squares: (n, all), peaks: false, ..Whole::default() });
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
}
