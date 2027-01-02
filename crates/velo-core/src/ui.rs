//! The app behind the screens: what is loaded, what is open, and what buttons, fingers and the network do to
//! it. All state that is not hardware lives here, so the unit and the simulator behave the same. The drawing is
//! in `faces` and `pages`, the riding in `guide`.
use crate::heights::{Heights, Sheet};
use crate::lang::tr;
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
use crate::release::News;
use crate::render::{MapRenderer, View};
use crate::ride::{Ride, Stage};
use crate::sensors::Sensors;
use crate::route::Route;
use crate::setup::Setup;
use crate::storage::Storage;
use crate::training::Number;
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
/// From here down is the bottom edge, 5 mm of it.
const FOOT: f32 = 292.0;
const TAP_MS: u32 = 450;
const DOUBLE_TAP_MS: u32 = 350;
const HOLD_MS: u32 = 650;
/// With nothing going on, Wi-Fi goes off again after this long, to save the battery.
const WIFI_IDLE_MS: u32 = 180_000;
/// And with the battery saver.
pub(crate) const SAVER_IDLE_MS: u32 = 10_000;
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
    /// The top edge: sideways like the figures.
    Edge,
    /// The bottom edge: up from here comes the control centre. All else is for what lies there.
    Foot,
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
    /// On the control centre or beside it, and on the bar of its brightness.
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

impl Gesture {
    /// This touch has done its work.
    fn done(at: (i32, i32), now: u32) -> Self {
        let mid = P::new(at.0 as f32, at.1 as f32);
        Self { zone: Zone::Done, from: mid, began: now, mid, spread: 0.0, first_spread: 0.0, moved: true }
    }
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
    SkipStop,
    Wifi,
    Web,
    Saver,
}
impl Ask {
    pub(crate) fn yes(self) -> &'static str {
        match self {
            Ask::StartRide => "Start",
            Ask::GoOn => "Resume",
            Ask::TurnRoute => "Reverse",
            Ask::SkipStop => "Skip",
            Ask::Wifi | Ask::Web => "Wi-Fi",
            Ask::Saver => "Turn on",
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
    pub(crate) ridden: crate::ridden::Ridden<'a>,
    pub(crate) adding: crate::ridden::Adding,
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
    /// Chinese was chosen, and its characters are still to come.
    pub(crate) chinese_next: bool,
    pub(crate) mpp: f32,
    pub settings: Settings,
    /// The open pages, the last one on top. Empty shows the map.
    pub(crate) pages: Vec<Open>,
    /// The computer may change files next time. Not kept.
    pub(crate) cable_changes: bool,
    pub(crate) control: bool,
    /// On the full screen.
    pub(crate) control_full: bool,
    /// The tile of the control centre that the buttons are on.
    pub(crate) tile: Option<usize>,
    /// When it was last touched, or a button pressed for it.
    pub(crate) control_at: u32,
    /// The button that is being held, and when it last said so.
    pub(crate) held: Option<(Button, u32)>,
    /// The button that is being held gave the touch back; it does nothing else until it is let go.
    pub(crate) unlocking: bool,
    /// The left button is held to go back in a list, not to open one.
    pub(crate) going_back: bool,
    /// Since when it stands still and nobody touches it.
    pub(crate) stood: Option<u32>,
    /// Since when nothing at all moves, not even slowly; and whether the light is low for that.
    pub(crate) still: Option<u32>,
    pub(crate) resting: bool,
    pub(crate) saver: crate::saver::Saver,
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
    /// Whether this program takes the releases from the internet. One that is signed with another key cannot.
    pub releases: bool,
    pub(crate) news: News,
    /// Why there is no update, for the page.
    pub(crate) news_note: Option<String>,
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
    pub(crate) web_at: Option<String>,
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
            ridden: Default::default(),
            adding: Default::default(),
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
            chinese_next: false,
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
            control_full: false,
            held: None,
            unlocking: false,
            going_back: false,
            stood: None,
            still: None,
            resting: false,
            saver: Default::default(),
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
            releases: true,
            news: News::Nothing,
            news_note: None,
            drawn_at: 0,
            resume_at: None,
            whole_size: None,
            regions: Vec::new(),
            outline: None,
            square: None,
            region_note: None,
            web_at: None,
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
        if which == Setting::WebPage && !self.web_page_on() && self.wifi == Wifi::Off && self.sensor_in_use() {
            self.ask_wifi(Ask::Web);
            return;
        }
        if which == Setting::AutoLight {
            // Switched off, the light stays as it is.
            self.brightness = self.brightness_now();
        }
        self.settings.toggle(which);
        if which == Setting::Ridden {
            self.ridden_switched();
        }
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
        if which == Setting::WebPage {
            self.web_at = None;
            self.visitors.clear();
            self.send(Request::WebPage(on.then_some(self.code)));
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
        self.wifi_wanted = self.saved.wifi && self.known.is_some();
        self.wifi_as_before();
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
            heading: self.still_to_come(),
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
        self.web_at = None;
        self.send(Request::WebPage(Some(0)));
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
            self.send(Request::Save(Box::new(c)));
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
        self.goals.waiting = 0;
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
            format!("{{\"id\":{:?},\"name\":{:?},\"part\":[{},{}],\"kb\":[{},{}],\"squares\":[{},{}],\"details\":{},\"relief\":[{},{}],\"minutes\":{minutes}}}", w.id, w.name, w.part.0, w.part.1, w.kb.0, w.kb.1, w.squares.0, w.squares.1, w.details, w.relief.0, w.relief.1)
        });
        let asked = self.whole_size.as_ref().map_or("null".into(), |(id, r)| match r {
            Ok(n) => format!("[{id:?},{n}]"),
            Err(why) => format!("[{id:?},{why:?}]"),
        });
        format!(
            "{{\"language\":{:?},\"wants_letters\":{},\"online\":{},\"developer\":{},\"demo\":{},\"progress\":{progress},\"arriving\":{arriving},\"fetching\":{},\"waiting\":[{}],\"whole\":{whole},\"size\":{asked},\"heights\":{},\"updates\":{},\"battery\":{}}}",
            crate::lang::code(),
            matches!(self.pages.last().map(|o| &o.page), Some(Page::Letters(crate::pages::For::Screens))) && !self.letters_here()[0],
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
    /// The unit comes on. With the battery saver Wi-Fi waits until somebody needs it.
    pub(crate) fn wifi_as_before(&mut self) {
        if self.wifi_wanted && self.wifi == Wifi::Off && !self.settings.on(Setting::Saver) {
            self.wifi_on();
        }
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
        self.set(Setting::WebPage, false);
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
            NetEvent::WebPage(at) => self.web_at = at.filter(|_| self.settings.on(Setting::WebPage)),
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
            NetEvent::Release(r) => self.on_release(r),
            NetEvent::Letters(d) => self.on_letters(d, now),
            NetEvent::Hanzi(h) => self.on_hanzi(h, now),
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
                self.add_ridden();
                // The demo may have been uploaded just now.
                let there = self.storage.iter().flat_map(|s| &s.routes).any(|r| r.name == DEMO_MAP);
                if there && self.own.is_some() && self.nav.is_none() {
                    self.send(Request::Demo);
                }
            }
            NetEvent::Places(l) => self.storage.iter_mut().for_each(|s| s.places = Some(l.clone())),
            NetEvent::Route(name, r) => self.on_route(name, r, now),
            NetEvent::Story(name, r) => self.on_story(name, r),
            NetEvent::Ridden { left, new } => self.on_ridden(left, new, now),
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
                let other = self.on_way_there(id, r, now).and_then(|r| self.on_early(id, r));
                if let Some(r) = other {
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
            Some(Page::Password(_) | Page::Name(_) | Page::RenameRoute(..) | Page::NamePlace(..) | Page::Enter(..) | Page::Find(_)) => "keyboard".into(),
            Some(p) => kind(format!("{p:?}")),
            None if self.control => "control centre".into(),
            None => format!("riding page {} of {}", self.at + 1, self.setup.profile().pages.len()),
        }
    }
    /// Whether the web page is switched on. Pictures may be handed out only then.
    pub fn web_page_on(&self) -> bool {
        self.settings.on(Setting::WebPage)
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
        self.ridden.forget();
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
            None => say!("{} page", self.page().title()),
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
        must(self.wifi != Wifi::Off || !self.web_page_on(), "web page on with Wi-Fi off")?;
        must(self.wifi == Wifi::Off || self.charge.is_none(), "Wi-Fi on while the unit is off")?;
        let fits = |a: &Alert| {
            let room = if a.ask.is_some() { crate::faces::ASK_ROOM } else { crate::faces::STRIP_ROOM };
            let lines = a.lines.len() <= crate::faces::STRIP_LINES && a.lines.iter().all(|l| self.fonts.mixed().width(l) <= room);
            lines && self.fonts.mixed().width(&a.title) <= room && self.fonts.small.width(&a.line) <= room
        };
        if let Some(a) = self.alert.as_ref().filter(|a| !fits(a)) {
            return Err(format!("a message is cut: {} | {} ({})", a.title, a.line, crate::lang::code()));
        }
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
        let before = self.battery.replace((percent, charging));
        if let Some((b, _)) = before.filter(|_| charging) {
            self.charged(b, percent);
        }
    }
    /// What is said on the page that is open. That the ride is paused, the top of the home screen shows by itself.
    pub(crate) fn message_on_page(&self) -> Option<&str> {
        let home = self.pages.last().is_some_and(|o| matches!(o.page, Page::Menu));
        self.message.as_ref().map(|(m, _)| &m[..]).filter(|_| !home || !self.being_said(crate::record::RIDE_PAUSED))
    }
    /// Whether this is what is being said. The message itself is in the language of the rider.
    pub(crate) fn being_said(&self, text: &str) -> bool {
        self.message.as_ref().is_some_and(|m| m.0 == tr(text))
    }
    /// A line of text over the map for a few seconds.
    pub fn say(&mut self, text: &str, now: u32) {
        self.message = Some((tr(text).into(), now));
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
        if !fingers.is_empty() {
            self.still = Some(now);
        }
        if self.locked && !asked {
            self.gesture = None;
            // Rain does not bring the light back.
            if !fingers.is_empty() && !self.dark() {
                self.say(UNLOCK, now);
            }
            return;
        }
        if !fingers.is_empty() {
            self.stood = Some(now);
            if self.wakes(now) {
                self.gesture = Some(Gesture::done(fingers[0], now));
            }
            self.by_button = false;
            let mid = P::new(fingers[0].0 as f32, fingers[0].1 as f32);
            let curtain = self.logo.is_some() || self.leaving.is_some() || asked;
            if self.gesture.is_none() && (curtain || self.on_alert(mid)) {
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
                self.gesture = Some(Gesture::done(fingers[0], now));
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
        let under = self.under(from);
        let Some(g) = self.gesture.as_mut() else { return };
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
            // Two fingers near the edge are about what lies there.
            Zone::Foot if spread > 0.0 => {
                g.zone = under;
                return;
            }
            Zone::Edge | Zone::Foot | Zone::Swipe if sideways && self.pages.is_empty() => {
                g.zone = Zone::Done;
                return self.turn_page(if dx < 0.0 { 1 } else { -1 });
            }
            Zone::Foot | Zone::Swipe if dy < -34.0 && from.y > 250.0 && self.pages.is_empty() => {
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
            Zone::Slider if dx.abs() > dy.abs() => return self.slide(mid),
            Zone::Control | Zone::Slider => {
                self.control_at = now;
                if self.drag_control(dy) {
                    if let Some(g) = self.gesture.as_mut() {
                        g.zone = Zone::Done;
                    }
                }
                return;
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
        let under = self.gesture.as_ref().map_or(Zone::Done, |g| if g.zone == Zone::Foot { self.under(g.from) } else { g.zone });
        let browses = matches!(self.pages.last().map(|o| &o.page), Some(Page::Browse));
        let Some(g) = self.gesture.as_mut() else { return };
        if g.moved || passed(now, g.began) < HOLD_MS || !(self.pages.is_empty() || browses) || self.control {
            return;
        }
        match under {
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
            return if matches!(self.hit_control(p), control::Hit::Brightness(_)) { Zone::Slider } else { Zone::Control };
        }
        match self.pages.last() {
            Some(Open { page: Page::Password(_) | Page::Name(_) | Page::RenameRoute(..) | Page::NamePlace(..) | Page::Enter(..) | Page::Find(_), .. }) => Zone::Keys,
            Some(Open { page: Page::Browse | Page::WayMap, .. }) if p.y < crate::buttons::BAR as f32 => Zone::Map,
            Some(Open { page: Page::Arrange(_), .. }) if p.y >= 30.0 => self.touch_arrange(p),
            Some(_) if p.y < 30.0 => Zone::Edge,
            Some(_) if self.open_outline().is_some() && p.y > TITLE_H as f32 && p.y < FOOT_Y as f32 => Zone::Grid,
            Some(o) => Zone::Page(o.scroll),
            None if p.y < STATUS_H as f32 => Zone::Edge,
            None if self.card(now).is_some_and(|k| inside(k.at, p)) => Zone::Card,
            None if p.y >= FOOT => Zone::Foot,
            None => self.under(p),
        }
    }
    /// What a finger is on in a riding page, wherever that is.
    fn under(&self, p: P) -> Zone {
        if self.live_map().is_some_and(|b| inside(b, p)) { Zone::Map } else { Zone::Swipe }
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
        let place = if let Page::NamePlace(p, _) = page { Some(*p) } else { None };
        let number = if let Page::Enter(n, _) = page { Some(*n) } else { None };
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
            Typed::Join if place.is_some() => {
                let name = k.text.clone();
                self.name_place(place.unwrap_or_default(), &name);
            }
            Typed::Join if number.is_some() => {
                let (n, v) = (number.unwrap_or(Number::Heart), k.text.parse().ok());
                self.set_number(n, v);
                self.back(false);
            }
            Typed::Join if naming => {
                // One of ours that was left as it is goes on being ours, in every language.
                if k.text != crate::setup::profile_name(&self.setup.profile().name) {
                    self.setup.profile_mut().name = crate::setup::cut(&k.text);
                }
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
        let busy = self.progress.is_some() || !self.pages.is_empty() || self.settings.on(Setting::WebPage) || self.retries == 0 && matches!(self.wifi, Wifi::Joining(_) | Wifi::Scanning);
        self.rejoin(now);
        if self.retries >= 3 && matches!(self.wifi, Wifi::Idle | Wifi::Failed(_)) && self.pages.is_empty() && self.need_bluetooth() {
            // The sensors have waited long enough for a network that is not here. It is tried again after a restart.
            self.wifi_off();
            self.say(self.wifi_gave_way(), now);
        }
        if self.wifi == Wifi::Off || busy {
            self.wifi_used = now;
        } else {
            let idle = if self.settings.on(Setting::Saver) { SAVER_IDLE_MS } else if self.need_bluetooth() { WIFI_IDLE_MS / 3 } else { WIFI_IDLE_MS };
            if passed(now, self.wifi_used) > idle {
                self.wifi_off();
            }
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
        self.step_saver(now);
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
            if let Some(m) = self.message_on_page() {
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
        f.title.draw_centred(c, 120, 96, tr("Update"), th.panel_text);
        let writing = percent >= 100;
        f.text.draw_centred(c, 120, 138, tr(if writing { "Installing…" } else { "Receiving…" }), th.panel_dim);
        c.round_rect(30, 172, 180, 8, 4, crate::raster::mix(th.panel, th.panel_text, 6));
        c.round_rect(30, 172, (180 * percent.min(100) as i32 / 100).max(8), 8, 4, th.accent);
        if writing {
            f.text.draw_centred(c, 120, 206, tr("Do not turn off the unit."), th.panel_text);
            f.small.draw_centred(c, 120, 232, tr("It restarts by itself."), th.panel_dim);
        }
    }
}

#[cfg(test)]
pub(crate) mod tests;
