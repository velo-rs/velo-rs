//! The menu and its pages. Every page is a list of rows, so there is one way to draw them, one way to tap
//! them, and the buttons work everywhere: left moves down, right chooses, power goes back. The menu itself is
//! drawn as a grid of pictures. What arranges the unit is in `arrange`.
use crate::downloads::Auxiliary;
use crate::arrange::draw_mark;
use crate::dev::Setting;
use crate::figures::{Figure, Group};
use crate::fake::DEMO_MAP;
use crate::font::Fonts;
use crate::geo::Pt;
use crate::grid::{extent, ALL_Y, FOOT_Y};
use crate::guide::Aim;
use crate::icons::{self, Icon, Size};
use crate::keyboard::Keyboard;
use crate::nav::{Navigator, State};
use crate::net::{Request, Wifi};
use crate::online::{calendar, square_at, Plan, CREDIT};
use crate::raster::{mix, rgb, Canvas, Color, P};
use crate::roads::Mix;
use crate::search::What;
use crate::regions::{self, Region};
use crate::route::Turn;
use crate::ride::Stage;
use crate::sensors::Address;
use crate::setup::{Action, DataPage, Opt};
use crate::storage::{RegionFile, SquareState, SINGLE};
use crate::story::day_of;
use crate::theme::Theme;
use crate::ui::App;
use crate::zones::Choice;
use crate::units::span;
use alloc::{boxed::Box, format, string::String, vec, vec::Vec};

#[derive(Clone, Debug)]
pub enum Page {
    Menu,
    Tools,
    Browse,
    /// This ride: totals, and ways back.
    Ride,
    Route,
    Turns,
    /// Where to: a place that is looked for, something nearby.
    WhereTo,
    Find(Box<Keyboard>),
    Nearby,
    Found,
    /// The ways to the place that was chosen.
    Plan,
    Routes,
    RouteFile(String),
    DeleteRoute(String),
    Maps,
    /// The ways to get more of them.
    AddMaps,
    /// What a continent or country consists of; empty for the continents.
    Regions(String),
    Region(String),
    RegionMore(String),
    /// All of a region in one go.
    Whole(String),
    Square((u32, u32)),
    DeleteSquare((u32, u32)),
    /// All squares of a region at once.
    DeleteRegions(Vec<String>),
    /// Which countries and regions to delete: those on the list, or those of one country.
    PickRegions(String),
    /// What is missing for the route.
    RouteMaps,
    AllMaps,
    /// One map on the storage chip.
    Map(String),
    DeleteMap(String),
    Download,
    Storage,
    StockMaps,
    /// As a USB drive.
    Cable,
    DeleteStockMap(String),
    /// A place on the map, chosen by holding a finger on it.
    Place(Pt),
    Wifi,
    Password(Box<Keyboard>),
    EndRide,
    DiscardRide,
    /// The rides that are over, and one of them.
    Rides,
    RideFile(String),
    /// The map with all of the way that the page below is about: a ride, a route, one to a place, or the one that is followed.
    WayMap,
    DeleteRide(String),
    Settings,
    /// Options that belong together, and the choices of one.
    Area(usize),
    Choice(Opt),
    Zones,
    Profiles,
    NewProfile,
    DeleteProfile,
    Name(Box<Keyboard>),
    /// A new name for this route.
    RenameRoute(String, Box<Keyboard>),
    DataPages,
    DataPage(usize),
    AddPage,
    /// The figures of a page, laid out as they are while riding.
    Arrange(usize),
    Layout(usize, usize),
    /// What to show on this page in this place; the groups first, then those of a group.
    PickFigure(usize, usize, Option<Group>),
    Buttons,
    ButtonSets,
    LayerSets,
    /// What to do with this button.
    PickAction(usize),
    StartOver,
    /// The Bluetooth sensors, and one of them.
    Sensors,
    Sensor(Address),
    /// The rider's iPhone, pairing it, and letting go of it.
    Phone,
    PairPhone,
    ForgetPhone,
    /// What it plays, and the keys for it.
    Music,
    /// The letters that the program does not have.
    Letters,
    /// What it uses, and how long it lasts.
    Battery,
    Developer,
    /// The page for a browser.
    Web,
    About,
}

pub struct Open {
    pub page: Page,
    pub scroll: f32,
    /// The row the buttons are on.
    pub selected: Option<usize>,
}
impl Open {
    pub fn new(page: Page) -> Self {
        Self { page, scroll: 0.0, selected: None }
    }
}

/// How far a map along a route reaches to either side.
const CORRIDOR_KM: f32 = 2.0;
/// The stretch to leave out where a road is closed.
pub(crate) const CLOSED_M: f32 = 600.0;

#[derive(Clone)]
pub enum Act {
    None,
    Tool(crate::buttons::Tool),
    Edit(usize, usize, crate::arrange::Edit),
    Open(Page),
    Toggle(Setting),
    WifiSwitch,
    Preview,
    Restart,
    ShowTurn(usize),
    /// A route of the storage chip, and whether to ride it backwards.
    Ride(String, bool),
    DropRoute,
    Seek(Aim),
    DropWay,
    Retrace,
    Mark(Option<Pt>),
    GetSquare((u32, u32)),
    AlongRoute,
    StopDownload,
    /// All of a region; or what is newer.
    GetWhole(String, bool),
    /// What is newer, for all regions one after the other.
    UpdateAll,
    GetHeights,
    DeleteRegions(Vec<String>),
    /// Chosen to be deleted, or not any more.
    MarkRegion(String),
    /// All that this page offers, or nothing of it.
    MarkAll(Vec<String>),
    DeleteSquare((u32, u32)),
    ForgetRegion(String),
    Join(usize),
    Forget,
    DeleteMap(String),
    DeleteRoute(String),
    DeleteStockMap(String),
    /// One of `ZONES`, or where the rider is.
    Zone(Option<u8>),
    EndRide(bool),
    DeleteRide(String),
    RideAgain(String),
    TakeRides,
    /// Whether the computer may change files; and becoming a drive.
    CableChanges,
    Cable,
    /// The same as a button or a tile.
    Do(Action),
    Choose(Opt, u8),
    UseProfile(usize),
    CopyProfile,
    NewProfile(usize),
    DeleteProfile,
    ShowPage(usize),
    GoToPage(usize),
    MovePage(usize, i32),
    DropPage(usize),
    AddPage(usize),
    Put(usize, usize, Figure),
    UseKeys(usize),
    UseLayers(usize),
    SetAction(usize, Action),
    StartOver,
    SearchSensors,
    /// Wi-Fi off, so that the sensors can connect.
    SensorsNow,
    AddSensor(Address),
    ForgetSensor(Address),
    PairPhone,
    ForgetPhone,
    /// Whether to show what this app of the iPhone has to say.
    PhoneApp(u32),
    /// A key for the music on the iPhone.
    Music(crate::music::Key),
    GetLetters,
    DeleteLetters,
    Astray,
    Look(What, String),
    /// A place, its name, and what it is.
    WayTo(Pt, String, String),
    PickWay(usize),
    StartWay,
    ShowPlace(Pt),
    ForgetPlaces,
    AsDrawn,
    Back,
    NewCode,
    SwitchOff,
}

pub enum Kind {
    Go,
    /// The same with a second line below the name.
    Two(String),
    /// One of the ways to a place: whether it is chosen, and what it goes on.
    Way(bool, Mix),
    /// What a colour in it means.
    Key(usize),
    Switch(bool),
    /// One of several, and whether it is the one.
    Radio(bool),
    /// Any number of several: whether it is chosen, and a second line below the name.
    Check(bool, String),
    Info,
    /// Two figures side by side, large, each below its name. This is the second one.
    Pair(&'static str, String),
    /// A lap: its number, how far, how long, how fast, and how much uphill.
    Lap([String; 4]),
    /// A choice that acts at once; `false` if it cannot be used now.
    Button(bool),
    /// The same for what the page is there for: a large filled button.
    Main(bool),
    Text,
    /// Some room.
    Gap,
    /// The way of the ride on the map, so many pixels high; and its heights.
    Picture(i32),
    Heights,
    /// An address for the camera of a phone.
    Code(String),
    /// Above rows that belong together.
    Head,
    Signal(u8, bool),
    Progress(f32),
}

/// What a row begins with.
pub enum Mark {
    None,
    Icon(Icon),
    Thumb(Box<DataPage>),
}

pub struct Row {
    pub label: String,
    pub value: String,
    pub kind: Kind,
    pub act: Act,
    pub mark: Mark,
}
impl Row {
    pub(crate) fn with(mut self, m: Mark) -> Row {
        self.mark = m;
        self
    }
}
pub(crate) fn row(label: &str, value: impl Into<String>, kind: Kind, act: Act) -> Row {
    Row { label: label.into(), value: value.into(), kind, act, mark: Mark::None }
}
pub(crate) fn text(s: impl Into<String>) -> Row {
    Row { label: s.into(), value: String::new(), kind: Kind::Text, act: Act::None, mark: Mark::None }
}
pub(crate) fn head(s: &str) -> Row {
    row(s, "", Kind::Head, Act::None)
}
pub(crate) fn info(name: &str, v: String) -> Row {
    row(name, v, Kind::Info, Act::None)
}
pub(crate) fn go(name: &str, v: String, p: Page) -> Row {
    row(name, v, Kind::Go, Act::Open(p))
}
/// The same with a second line for what there is to say.
pub(crate) fn two(name: &str, about: String, p: Page) -> Row {
    row(name, "", Kind::Two(about), Act::Open(p))
}
pub(crate) fn button(name: &str, ok: bool, a: Act) -> Row {
    row(name, "", Kind::Button(ok), a)
}
pub(crate) fn main(name: &str, ok: bool, a: Act) -> Row {
    row(name, "", Kind::Main(ok), a)
}
pub(crate) fn radio(name: &str, on: bool, a: Act) -> Row {
    row(name, "", Kind::Radio(on), a)
}
pub(crate) fn switch(name: &str, on: bool, a: Act) -> Row {
    row(name, "", Kind::Switch(on), a)
}

/// The answers to the question in the title: the safe one first, and then what it asks, in the same words.
pub(crate) fn answers(v: &mut Vec<Row>, safe: &str, yes: &str, ok: bool, a: Act) {
    v.push(button(safe, true, Act::Back));
    v.push(main(yes, ok, a));
}

/// "mars_italy_t1_v1783043750.map" is Italy.
fn stock_title(file: &str) -> String {
    let name = file.strip_prefix("mars_").and_then(|n| n.split("_t1").next()).unwrap_or(file).trim_end_matches(".map").replace('_', " ");
    let mut c = name.chars();
    c.next().map_or(String::new(), |f| f.to_uppercase().chain(c).collect())
}

/// "Dec 2026"
fn month(date: u32) -> String {
    let (_, m, y) = calendar(date);
    format!("{} {y}", MONTHS[(m as usize).clamp(1, 12) - 1])
}
/// "14 Dec 2026"
fn day(date: u32) -> String {
    format!("{} {}", calendar(date).0, month(date))
}
pub(crate) const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

/// A number of bytes, as people say it.
pub fn size(b: u64) -> String {
    match b {
        0..=999_999 => format!("{} KB", b.div_ceil(1000)),
        1_000_000..=99_999_999 => format!("{:.1} MB", b as f32 / 1e6),
        100_000_000..=999_999_999 => format!("{:.0} MB", b as f32 / 1e6),
        _ => format!("{:.1} GB", b as f32 / 1e9),
    }
}

pub const TITLE_H: i32 = 44;
const ROW_H: i32 = 46;
const TEXT_H: i32 = 19;
/// Room above the first row and below the last one.
pub(crate) const LIST_TOP: i32 = 2;
const LIST_END: i32 = 8;
const HEAD_H: i32 = 28;
const MAIN_H: i32 = 54;
const HEIGHTS_H: i32 = 86;
/// The map on the page of a ride.
/// Below it there is room for the four figures that matter most.
pub(crate) const PICTURE_H: i32 = 146;
/// A QR code of 29 by 29 squares, with the four that have to stay free on each side.
const CODE_N: i32 = 29;
const CODE_PX: i32 = 5;
const CODE_H: i32 = (CODE_N + 8) * CODE_PX;
/// Letters that fit into it.
const CODE_MAX: usize = 42;
/// The groups of rows, from here to there.
const SHEET: (i32, i32) = (6, 234);
/// Where the names begin and the values end.
const LEFT: i32 = 15;
const RIGHT: i32 = 226;

/// On a page with a long list to choose from, the button at its end always stays in view.
fn pinned(p: &Page, rows: &[Row]) -> bool {
    matches!(p, Page::PickRegions(_)) && matches!(rows.last().map(|r| &r.kind), Some(Kind::Main(_)))
}
const PIN_Y: i32 = 320 - MAIN_H - 2;
/// How far a list can be scrolled.
fn limit_of(p: &Page, rows: &[Row]) -> f32 {
    if let Page::Menu = p {
        return 0.0;
    }
    (rows.iter().map(height).sum::<i32>() + LIST_TOP + LIST_END - (320 - TITLE_H)).max(0) as f32
}
/// "1 map", "12 maps".
fn count(n: usize, what: &str) -> String {
    format!("{n} {what}{}", if n == 1 { "" } else { "s" })
}

pub(crate) fn height(r: &Row) -> i32 {
    match r.kind {
        Kind::Text => TEXT_H,
        Kind::Gap => 6,
        Kind::Picture(h) => h,
        Kind::Heights => HEIGHTS_H,
        Kind::Code(_) => CODE_H,
        Kind::Key(_) | Kind::Lap(_) => 24,
        Kind::Head => HEAD_H,
        Kind::Main(_) => MAIN_H,
        _ => ROW_H,
    }
}

impl Page {
    pub(crate) fn keyboard(&mut self) -> Option<&mut Keyboard> {
        match self {
            Page::Name(k) | Page::Password(k) | Page::Find(k) | Page::RenameRoute(_, k) => Some(k),
            _ => None,
        }
    }
}

impl<'a> App<'a> {
    pub fn open_page(&mut self, p: Page) {
        if !crate::dev::ENABLED && matches!(p, Page::Developer) {
            return;
        }
        if let Page::PickRegions(_) = p {
            self.marked.clear();
        }
        self.look_at_ride(&p);
        let mut open = Open::new(p);
        // Keep the current choice on screen and start button travel there.
        if matches!(open.page, Page::Choice(_) | Page::Zones | Page::PickAction(_) | Page::LayerSets | Page::ButtonSets) {
            let rows = self.rows(&open.page);
            open.selected = rows.iter().position(|r| matches!(r.kind, Kind::Radio(true)));
            if let Some(i) = open.selected {
                let top = rows[..i].iter().map(height).sum::<i32>();
                open.scroll = ((top - ROW_H * 2).max(0) as f32).min(limit_of(&open.page, &rows));
            }
        }
        self.pages.push(open);
        if self.on_way_map() {
            self.see_way();
        }
        self.dirty = true;
        if self.by_button {
            self.opened = self.stood;
            self.mark_first();
        }
    }
    /// Whoever opens a page with a button goes on with the buttons: what comes first is marked at once, which saves a press
    /// on each page.
    fn mark_first(&mut self) {
        // These have a mark of their own; the squares of a region arrive a moment later.
        let own = self.arranging().is_some() || self.browsing() || matches!(self.pages.last().map(|o| &o.page), Some(Page::Region(_)));
        let Some(o) = self.pages.last_mut().filter(|o| !own && o.selected.is_none()) else { return };
        if o.page.keyboard().is_some() {
            return;
        }
        let page = o.page.clone();
        if self.rows(&page).iter().any(can_be_done) {
            self.select_next(1);
        }
    }

    /// Goes back one page, or all the way to the map.
    pub fn back(&mut self, all: bool) {
        let way = self.way_map_open();
        self.pages.pop();
        if all {
            self.pages.clear();
        }
        if self.pages.is_empty() {
            self.save_soon();
        }
        if !self.pages.iter().any(|o| matches!(o.page, Page::Plan)) {
            if let Some(c) = &mut self.goals.choice {
                c.leave();
            }
        }
        if !self.pages.iter().any(|o| matches!(o.page, Page::RideFile(_) | Page::RouteFile(_))) {
            self.story = None;
        }
        if way && !self.way_map_open() {
            self.follow_rider();
        }
        self.mark_again();
        self.dirty = true;
    }
    /// A page says more than when it was opened. Whoever has not moved the mark of the buttons yet has it on what comes first.
    pub(crate) fn mark_anew(&mut self) {
        let Some(o) = self.pages.last_mut().filter(|o| matches!(o.page, Page::RideFile(_)) && o.selected.is_some() && o.scroll == 0.0) else { return };
        o.selected = None;
        self.mark_first();
    }
    /// The page below may say more now than before. The mark of the buttons goes on to what can be done next.
    fn mark_again(&mut self) {
        if self.arranging().is_some() || self.browsing() || self.open_outline().is_some() {
            return;
        }
        let Some((o, i)) = self.pages.last().and_then(|o| Some((o, o.selected?))) else { return };
        let next = self.rows(&o.page).iter().skip(i).position(can_be_done).map(|n| i + n);
        if let Some(o) = self.pages.last_mut() {
            o.selected = next;
        }
    }

    pub(crate) fn title(&self, p: &Page) -> String {
        let name = |id: &String| {
            let known = self.regions.iter().find(|r| r.id == *id).map(|r| &r.name);
            let saved = self.storage.iter().flat_map(|s| &s.regions).find(|r| r.id == *id).map(|r| &r.name);
            known.or(saved).cloned().unwrap_or_default()
        };
        match p {
            Page::Menu => "Menu",
            Page::Tools => "Ride tools",
            Page::Browse => "Browse map",
            Page::Ride => "This ride",
            Page::Route => "Navigation",
            Page::Turns => "Turns",
            Page::WhereTo | Page::Find(_) => "Where to?",
            Page::Nearby => "Nearby",
            Page::Found => return self.goals.hunt.as_ref().map_or(String::new(), |h| h.label.clone()),
            Page::Plan => return self.goals.choice.as_ref().map_or(String::new(), |c| c.name.clone()),
            Page::Routes => "Routes",
            Page::RouteFile(_) => "Route",
            Page::Maps => "Maps",
            Page::AddMaps => "Add maps",
            Page::AllMaps => "Single maps",
            Page::Regions(p) if p.is_empty() => "Continents",
            Page::Regions(id) | Page::Region(id) | Page::RegionMore(id) | Page::Whole(id) => return name(id),
            Page::Square(_) => "Map square",
            Page::Map(_) => "Map",
            Page::RouteMaps => "Route maps",
            Page::DeleteRoute(_) => "Delete route?",
            Page::PickRegions(_) => "Delete maps",
            Page::DeleteRegions(_) => "Delete maps?",
            Page::DeleteSquare(_) | Page::DeleteMap(_) | Page::DeleteStockMap(_) => "Delete map?",
            Page::Download => "Download",
            Page::Storage => "Storage",
            Page::StockMaps => "Stock maps",
            Page::Cable => "USB",
            Page::Place(_) => "This place",
            Page::Wifi | Page::Password(_) => "Wi-Fi",
            Page::EndRide => "Finish ride",
            Page::DiscardRide => "Discard ride?",
            Page::Rides => "Rides",
            Page::RideFile(_) => "Ride",
            Page::WayMap => "Map",
            Page::DeleteRide(_) => "Delete ride?",
            Page::DeleteProfile => "Delete profile?",
            Page::Settings => "Settings",
            Page::Area(i) => crate::arrange::AREAS.get(*i).map_or("", |a| a.name),
            Page::Choice(o) => o.name(),
            Page::Zones => "Time zone",
            Page::Profiles => "Profiles",
            Page::NewProfile => "New profile",
            Page::Name(_) | Page::RenameRoute(..) => "Name",
            Page::DataPages => "Pages",
            Page::DataPage(i) => return self.setup.profile().pages.get(*i).map_or(String::new(), |p| p.title()),
            Page::AddPage => "Add page",
            Page::Arrange(_) => "",
            Page::Layout(..) => "Field layout",
            Page::PickFigure(_, _, None) => "Data field",
            Page::PickFigure(_, _, Some(g)) => g.name(),
            Page::Buttons => "Buttons",
            Page::ButtonSets => "Button preset",
            Page::LayerSets => "Layer preset",
            Page::PickAction(slot) => crate::setup::SLOTS.get(*slot).copied().unwrap_or_default(),
            Page::StartOver => "Start over?",
            Page::Sensors => "Sensors",
            Page::Phone => "Phone",
            Page::ForgetPhone => "Forget iPhone?",
            Page::PairPhone => "Pair iPhone",
            Page::Music => "Music",
            Page::Letters => "More letters",
            Page::Sensor(a) => return self.sensors.known.iter().find(|s| s.addr == *a).map_or(String::new(), |s| s.name.clone()),
            Page::Battery => "Battery",
            Page::Developer => "Developer",
            Page::Web => "Web page",
            Page::About => "About",
        }
        .into()
    }

    pub fn wifi_text(&self) -> String {
        match &self.wifi {
            Wifi::Off => "Off".into(),
            Wifi::Scanning => "Searching…".into(),
            Wifi::Idle => "Not connected".into(),
            Wifi::Joining(n) => format!("Joining {n}…"),
            Wifi::Online(n) => n.clone(),
            Wifi::Failed(_) if self.again.is_some() => "Trying again".into(),
            Wifi::Failed(_) => "Failed".into(),
        }
    }

    /// The middle of what the map shows, if that is a real place.
    pub(crate) fn centre(&self) -> Option<Pt> {
        let known = self.look.is_some() || self.pos.is_some() || self.nav.is_some() || self.in_demo() || self.map.middle().is_some();
        known.then(|| self.view().centre)
    }
    /// The page of a square, with what it needs to be downloaded.
    pub(crate) fn open_square(&mut self, s: (u32, u32)) {
        self.perform(row("", "", Kind::Go, Act::Open(Page::Square(s))), 0);
    }
    /// Asks for what the open page shows, if that is not here yet.
    pub(crate) fn fetch_for_page(&mut self) {
        match self.pages.last().map(|o| o.page.clone()) {
            Some(Page::Whole(id)) if self.getting.is_none() && self.wifi_ready() => {
                if self.whole_size.as_ref().is_none_or(|w| w.0 != id || w.1.is_err()) {
                    self.ask_size(id);
                }
            }
            Some(Page::Regions(_)) if self.regions.is_empty() => {
                self.region_note = None;
                self.send(Request::Regions);
            }
            Some(Page::Region(id)) if self.outline.as_ref().is_none_or(|o| o.id != id) => {
                self.region_note = None;
                let known = self.regions.iter().find(|r| r.id == id).cloned();
                self.send(Request::Outline(known.unwrap_or_else(|| Region::known(id))));
            }
            _ => {}
        }
    }
    /// The road to turn into. The sign beside it says which way; only a road without a name needs that in words.
    fn turn_text(n: &Navigator, i: usize) -> String {
        let c = &n.route.cues[i];
        let t = match c.turn {
            Turn::Straight => "Straight on",
            Turn::SlightLeft => "Slightly left",
            Turn::Left => "Left",
            Turn::SharpLeft => "Sharp left",
            Turn::SlightRight => "Slightly right",
            Turn::Right => "Right",
            Turn::SharpRight => "Sharp right",
            Turn::UTurn => "Turn round",
            Turn::Roundabout => return format!("Exit {}  {}", c.exit, c.road).trim_end().into(),
            Turn::Arrive => return "Finish".into(),
        };
        if c.road.is_empty() { t.into() } else { c.road.clone() }
    }
    pub(crate) fn wifi_ready(&self) -> bool {
        matches!(self.wifi, Wifi::Online(_))
    }
    /// A line about the connection, where one is needed and missing.
    pub(crate) fn wifi_row(&self, v: &mut Vec<Row>) {
        if !self.wifi_ready() {
            v.push(row("Wi-Fi", self.wifi_text(), Kind::Go, Act::Open(Page::Wifi)));
        }
    }
    /// Whether this route is being followed: by the rider, or by the demo.
    pub(crate) fn in_use(&self, name: &str) -> bool {
        let mine = self.own.as_ref().map_or(&self.route_name, |o| &o.route);
        mine.trim_start_matches('<') == name || (name == DEMO_MAP && self.own.is_some() && self.nav.is_some())
    }

    /// What a page shows, with some room between a text and the sheets around it.
    pub fn rows(&self, p: &Page) -> Vec<Row> {
        let mut v = self.content(p);
        let loose = |r: &Row| matches!(r.kind, Kind::Text | Kind::Key(_));
        let mut i = 1;
        while i < v.len() {
            if loose(&v[i - 1]) != loose(&v[i]) && !matches!(v[i].kind, Kind::Head) && !matches!(v[i - 1].kind, Kind::Main(_)) {
                v.insert(i, row("", "", Kind::Gap, Act::None));
                i += 1;
            }
            i += 1;
        }
        v
    }
    #[inline(never)]
    fn content(&self, p: &Page) -> Vec<Row> {
        let sw = |name: &str, s: Setting| switch(name, self.settings.on(s), Act::Toggle(s));
        let u = self.units();
        let percent = self.progress.map(|(d, t, _)| format!("{}%", d * 100 / t.max(1)));
        match p {
            Page::Menu => self.menu_rows(),
            Page::Tools => self.tool_rows(),
            Page::Browse | Page::WayMap => vec![],
            Page::Ride => {
                let r = &self.ride;
                let start = self.set_off_from();
                let any = r.metres > 0.0;
                let e = r.effort;
                let two = |x: Option<(u16, u16)>, unit: &str, names: [&'static str; 2]| x.map_or(vec![], |(mean, most)| vec![(names[0], format!("{mean} {unit}")), (names[1], format!("{most} {unit}"))]);
                let mut all = vec![
                    vec![("Distance", u.length(r.metres)), ("Riding time", span(r.moving_ms))],
                    vec![("Average speed", u.speed(r.average())), ("Climbed", u.height(r.climbed))],
                    vec![("Max speed", u.speed(r.fastest)), ("Elapsed time", span(r.elapsed_ms))],
                    vec![("Laps", format!("{}", r.laps.len() + 1)), ("Descended", u.height(r.descended))],
                    two(e.heart(), "bpm", ["Heart rate", "Max heart rate"]),
                    two(e.watts(), "W", ["Power", "Max power"]),
                    two(e.cadence(), "rpm", ["Cadence", "Max cadence"]),
                    r.highest.map_or(vec![], |h| vec![("Highest point", u.height(h))]),
                ];
                all.retain(|g| !g.is_empty());
                let mut v = crate::story::grid(&all);
                v.insert(0, main(self.record_label(), true, Act::Do(Action::Pause)));
                if r.stage == Stage::Going {
                    v.insert(1, button("New lap", any, Act::Do(Action::Lap)));
                }
                if r.stage != Stage::Waiting && self.own_ride() {
                    v.insert(if r.stage == Stage::Paused { 1 } else { 2 }, go("Finish", String::new(), Page::EndRide));
                }
                v.push(button("Retrace ride", start.is_some(), Act::Retrace));
                v.push(button("Back to start", start.is_some(), Act::Seek(Aim::Place(start.unwrap_or_default(), "Start".into()))));
                v
            }
            Page::EndRide => {
                let r = &self.ride;
                let mut v = vec![head(&format!("{} in {}", u.length(r.metres), span(r.moving_ms)))];
                if self.storage.is_none() {
                    self.paragraph(&mut v, "Storage unavailable. Cannot save this ride.");
                } else if r.metres < crate::record::MIN_SAVE_M {
                    self.paragraph(&mut v, &format!("Ride at least {} to save.", u.distance(crate::record::MIN_SAVE_M)));
                } else {
                    v.push(main("Save ride", true, Act::Do(Action::Finish)));
                }
                v.push(button("Cancel", true, Act::Back));
                if self.own_ride() {
                    v.push(go("Discard ride", String::new(), Page::DiscardRide));
                }
                v
            }
            Page::DiscardRide => {
                let mut v = vec![text(format!("{} in {}", u.length(self.ride.metres), span(self.ride.moving_ms))), text(FOR_GOOD)];
                answers(&mut v, "Keep ride", "Discard ride", self.own_ride(), Act::EndRide(false));
                v
            }
            Page::Rides => {
                let Some(s) = &self.storage else { return vec![text("Storage unavailable.")] };
                let mut v = Vec::new();
                if s.rides.is_empty() {
                    v.push(text("No saved rides."));
                }
                if s.stock_rides > 0 {
                    v.push(main(&if s.stock_rides == 1 { "Copy 1 stock ride".into() } else { format!("Copy {} stock rides", s.stock_rides) }, true, Act::TakeRides));
                }
                v.extend(s.rides.iter().map(|r| two(&day_of(&r.name), format!("{}, {}, {} up", u.length(r.metres), span(r.moving_ms), u.height(r.climbed)), Page::RideFile(r.name.clone()))));
                self.paragraph(&mut v, "To save rides as FIT files, open Settings > Web page.");
                v
            }
            Page::RideFile(name) => {
                let Some(r) = self.storage.iter().flat_map(|s| &s.rides).find(|r| r.name == *name) else {
                    return vec![text("Ride unavailable.")];
                };
                let mut v = vec![head(&day_of(name))];
                let story = self.story.as_ref().filter(|s| s.name == *name);
                match story.map(|s| &s.what) {
                    Some(Ok(t)) => self.story_rows(&mut v, t, button("Repeat ride", true, Act::RideAgain(name.clone()))),
                    s => {
                        v.push(text(s.map_or("Reading it…", |s| s.as_ref().err().map_or("", |e| e))));
                        v.extend(crate::story::grid(&[vec![("Distance", u.length(r.metres)), ("Riding time", span(r.moving_ms))], vec![("Climbed", u.height(r.climbed))]]));
                        v.push(button("Repeat ride", true, Act::RideAgain(name.clone())));
                    }
                }
                v.push(go("Delete ride", String::new(), Page::DeleteRide(name.clone())));
                v
            }
            Page::DeleteRide(name) => {
                let mut v = vec![text(day_of(name)), text(FOR_GOOD)];
                if let Some(r) = self.storage.iter().flat_map(|s| &s.rides).find(|r| r.name == *name) {
                    v.insert(1, text(format!("{} in {}", u.length(r.metres), span(r.moving_ms))));
                }
                answers(&mut v, "Cancel", "Delete ride", true, Act::DeleteRide(name.clone()));
                v
            }
            Page::Route => {
                if self.guide().is_none() {
                    return self.goal_rows(&Page::WhereTo);
                }
                let mut v = vec![go("Where to?", String::new(), Page::WhereTo).with(Mark::Icon(Icon::Navigate))];
                let turns = |n: &Navigator| go("Turns", format!("{}", n.route.cues.iter().filter(|c| c.turn != Turn::Arrive).count()), Page::Turns);
                if let Some(w) = &self.finder.way {
                    let (what, stop) = match &w.aim {
                        Aim::Back => ("Back to the route".into(), "End detour"),
                        Aim::Start => ("To the route start".into(), "End detour"),
                        Aim::Around(_) => ("Detour".into(), "End detour"),
                        Aim::Place(_, name) => (name.clone(), "Stop navigation"),
                    };
                    v.push(text(what));
                    v.push(turns(&w.nav));
                    v.push(go("Whole route", String::new(), Page::WayMap));
                    v.push(button(stop, true, Act::DropWay));
                    let left = w.nav.status().map_or(w.nav.route.length(), |s| s.remaining);
                    v.push(info("Distance left", u.distance(left)));
                    if let Some(t) = self.arrival().filter(|_| matches!(w.aim, Aim::Place(..))) {
                        v.push(info("Arrival", t));
                    }
                    if let Some(up) = w.nav.status().map_or(w.nav.climbing(), |s| s.climb_left) {
                        v.push(info("Climbing left", u.height(up)));
                    }
                    if w.nav.route.coverage_limited {
                        self.paragraph(&mut v, "Long detour. Check nearby maps for gaps.");
                    }
                    if matches!(w.aim, Aim::Place(..)) && w.nav.status().is_some_and(|s| s.state == State::Off) {
                        v.push(button("Recalculate", self.finder.search.is_none(), Act::Seek(w.aim.clone())));
                    }
                }
                let Some(n) = &self.nav else { return v };
                let r = &n.route;
                v.push(text(r.name.clone()));
                let state = n.status().map(|s| s.state);
                if self.pos.is_some() && !self.on_a_way() {
                    match state {
                        Some(State::On) => v.push(button("Avoid closed road", true, Act::Seek(Aim::Around(CLOSED_M)))),
                        Some(State::Off | State::Joining) if self.not_begun() => {
                            let idle = self.finder.search.is_none();
                            v.push(button("Route to start", idle, Act::Seek(Aim::Start)));
                            v.push(button("Join nearest point", idle, Act::Seek(Aim::Back)));
                        }
                        Some(State::Off | State::Joining) => v.push(button("Rejoin route", self.finder.search.is_none(), Act::Seek(Aim::Back))),
                        _ => {}
                    }
                }
                if !self.on_a_way() {
                    v.push(turns(n));
                    v.push(go("Whole route", String::new(), Page::WayMap));
                }
                v.push(button("Stop navigation", true, Act::DropRoute));
                v.push(info("Length", u.length(r.length())));
                if let Some(up) = n.climbing() {
                    v.push(info("Climbing", u.height(up)));
                }
                if n.round.is_some() {
                    v.push(info("Loop ends", if n.renewed > n.rounds { "Where you began" } else { "At its start" }.into()));
                    if n.renewed > n.rounds {
                        v.push(button("End at route start", true, Act::AsDrawn));
                    }
                }
                v.push(button("Restart route", true, Act::Restart));
                let mine = self.route_name.trim_start_matches('<');
                if !mine.is_empty() {
                    v.push(button("Reverse route", true, Act::Ride(mine.into(), mine == self.route_name)));
                }
                let (ok, why) = (self.previewing() || self.can_preview(), if self.in_demo() { "" } else { "Riding" });
                v.push(row(if self.previewing() { "Stop preview" } else { "Preview route" }, if ok { "" } else { why }, Kind::Button(ok), Act::Preview));
                let missing = self.route_squares().len();
                v.push(go("Route maps", if missing == 0 { "Downloaded".into() } else { format!("{missing} missing") }, Page::RouteMaps));
                v
            }
            Page::Turns => {
                let Some(n) = self.guide() else { return vec![] };
                let along = n.status().map_or(0.0, |s| s.along);
                (0..n.route.cues.len())
                    .map(|i| (i, n.route.dist[n.route.cues[i].point as usize] - along))
                    .filter(|x| x.1 >= 0.0)
                    .map(|(i, d)| row(&Self::turn_text(n, i), u.distance(d), Kind::Info, Act::ShowTurn(i)).with(Mark::Icon(n.route.cues[i].turn.into())))
                    .collect()
            }
            Page::Routes => {
                let Some(s) = &self.storage else { return vec![text("Storage unavailable.")] };
                let mut v = Vec::new();
                if s.routes.is_empty() {
                    v.push(text("No saved routes."));
                }
                // The rider's own come first.
                let demo = |r: &&crate::storage::RouteFile| r.name == DEMO_MAP;
                for r in s.routes.iter().filter(|r| !demo(r)).chain(s.routes.iter().filter(demo)) {
                    // Short, so that there is room for the name; the climbing is on the next page.
                    let t = if self.in_use(&r.name) { "In use".into() } else if r.km < 10.0 { u.length(r.km * 1000.0) } else { u.distance(r.km * 1000.0) };
                    v.push(go(&r.name, t, Page::RouteFile(r.name.clone())));
                }
                if self.nav.is_some() {
                    v.push(button("Stop navigation", true, Act::DropRoute));
                }
                self.paragraph(&mut v, "To add GPX or FIT files, open Settings > Web page.");
                v
            }
            Page::RouteFile(name) => {
                let Some(r) = self.storage.iter().flat_map(|s| &s.routes).find(|r| r.name == *name) else {
                    return vec![text("Route unavailable.")];
                };
                let used = self.in_use(name);
                let mut v = vec![text(name.clone()), main("Start route", true, Act::Ride(name.clone(), false))];
                self.picture_row(&mut v);
                let mut facts = vec![("Length", u.length(r.km * 1000.0))];
                // A file without heights gets them from the terrain when it is read.
                let read = self.story.as_ref().filter(|s| s.name == *name).and_then(|s| s.what.as_ref().ok()).map(|s| s.ridden.climbed).filter(|c| *c > 0.0);
                facts.extend(r.climb.or(read).map(|c| ("Climbing", u.height(c))));
                v.extend(crate::story::grid(&[facts]));
                self.heights_row(&mut v);
                v.push(button("Ride in reverse", true, Act::Ride(name.clone(), true)));
                // The demo is found by its name.
                if name != DEMO_MAP {
                    v.push(go("Rename", String::new(), Page::RenameRoute(name.clone(), Box::new(Keyboard::route(name)))));
                }
                v.push(row("Delete route", if used { "In use" } else { "" }, Kind::Button(!used), Act::Open(Page::DeleteRoute(name.clone()))));
                v
            }
            Page::DeleteRoute(name) => {
                let mut v = vec![text(name.clone())];
                answers(&mut v, "Cancel", "Delete route", true, Act::DeleteRoute(name.clone()));
                v
            }
            Page::Maps => {
                let Some(s) = &self.storage else { return vec![text("Storage unavailable.")] };
                let used = s.total.saturating_sub(s.free);
                let mut v = vec![row("Storage", format!("{} free", size(s.free)), Kind::Progress(used as f32 / s.total.max(1) as f32), Act::Open(Page::Storage))];
                if let Some(p) = &percent {
                    let waiting = self.queue.len() + self.updates.len();
                    let more = if waiting == 0 { String::new() } else { format!(", {waiting} waiting") };
                    let page = self.getting.as_ref().map_or(Page::Download, |g| Page::Whole(g.w.id.clone()));
                    v.push(go("Downloading", format!("{p}{more}"), page));
                }
                if let Some(a) = &self.arriving {
                    let left = a.minutes.map_or(String::new(), |m| format!(", {m} min"));
                    v.push(go("Receiving", format!("{}%{left}", a.percent()), Page::Web));
                }
                if !s.maps.is_empty() || !s.regions.is_empty() {
                    v.push(head("Downloaded"));
                }
                v.extend(self.regions_in("").map(|r| two(&r.name, self.region_state(r), Page::Region(r.id.clone()))));
                let other = s.single().count();
                if other > 0 {
                    v.push(go("Single maps", format!("{other}"), Page::AllMaps));
                }
                v.push(row("Add maps", "", Kind::Main(true), Act::Open(Page::AddMaps)));
                if !s.maps.is_empty() {
                    v.push(head("Manage maps"));
                    let idle = self.progress.is_none() && self.wifi_ready();
                    if s.regions.iter().any(|r| self.squares_here(&r.id, &r.squares) > 0) {
                        v.push(button("Check for updates", idle, Act::UpdateAll));
                    }
                    if s.bare > 0 {
                        // Four tiles of about 140 KB for each square.
                        v.push(row("Add elevation", size(s.bare as u64 * 560_000), Kind::Button(idle), Act::GetHeights));
                    }
                    v.push(go("Delete maps", String::new(), Page::PickRegions(String::new())));
                }
                v.push(go("Map layers", String::new(), Page::Area(crate::arrange::MAP)));
                v.push(text(CREDIT[0]));
                v.push(text(CREDIT[1]));
                v
            }
            Page::AddMaps => {
                let mut v = vec![head("Download via Wi-Fi")];
                if let Some(c) = self.centre() {
                    let q = square_at(c);
                    let t = match self.square_state(q) {
                        SquareState::Here => "Downloaded",
                        SquareState::Part(_) => "Partial",
                        SquareState::Missing if self.map.maps.covers(c) => "Downloaded",
                        SquareState::Missing => "Missing",
                    };
                    v.push(go(if self.in_demo() { "Around the demo" } else { "Around here" }, t.into(), Page::Square(q)));
                }
                if self.nav.is_some() {
                    let n = self.route_squares().len();
                    v.push(go("Route maps", if n == 0 { "Downloaded".into() } else { format!("{n} missing") }, Page::RouteMaps));
                }
                v.push(go("Country or region", String::new(), Page::Regions(String::new())));
                self.wifi_row(&mut v);
                v.push(head("From a computer"));
                v.push(go("By Wi-Fi", String::new(), Page::Web));
                v.push(go("By USB cable", String::new(), Page::Cable));
                self.paragraph(&mut v, "For large regions, prepare the maps on a computer to save time.");
                v
            }
            Page::RouteMaps => {
                let Some(n) = &self.nav else { return vec![text("No active route.")] };
                let missing = self.route_squares();
                let mut v = vec![text(n.route.name.clone())];
                if self.progress.is_some() {
                    v.push(go("Downloading", percent.clone().unwrap_or_default(), Page::Maps));
                }
                self.wifi_row(&mut v);
                if missing.is_empty() {
                    v.push(text("All maps for this route are downloaded."));
                } else {
                    v.push(row("Download corridor", self.along_text(), Kind::Main(self.along_plan().is_some() && self.wifi_ready()), Act::AlongRoute));
                    self.paragraph(&mut v, &format!("Covers {CORRIDOR_KM:.0} km on each side. Download full maps for longer detours."));
                    v.push(head("Full maps"));
                    v.extend(missing.iter().map(|s| go(&self.square_title(*s), if self.queue.contains(s) { "Waiting" } else { "" }.into(), Page::Square(*s))));
                }
                v
            }
            Page::Regions(parent) => {
                let mut v = Vec::new();
                if self.regions.is_empty() {
                    self.wifi_row(&mut v);
                    v.push(text(self.region_note.clone().unwrap_or("Reading the list…".into())));
                    self.paragraph(&mut v, "Connect to Wi-Fi once to save the region list.");
                    return v;
                }
                if let Some(r) = self.regions.iter().find(|r| r.id == *parent && !r.parent.is_empty()) {
                    v.push(go(&format!("All of {}", r.name), String::new(), Page::Region(r.id.clone())));
                }
                for r in self.regions.iter().filter(|r| r.parent == *parent) {
                    let parts = self.regions.iter().filter(|x| x.parent == r.id).count();
                    if parts > 0 {
                        v.push(go(&r.name, format!("{parts}"), Page::Regions(r.id.clone())));
                    } else {
                        v.push(go(&r.name, String::new(), Page::Region(r.id.clone())));
                    }
                }
                v.push(text(regions::CREDIT));
                v
            }
            // Drawn as a map, once its outline is here.
            Page::Region(id) => {
                if self.outline.as_ref().is_some_and(|o| o.id == *id) {
                    return vec![];
                }
                let mut v = Vec::new();
                self.wifi_row(&mut v);
                v.push(text(self.region_note.clone().unwrap_or("Reading the outline…".into())));
                v
            }
            Page::RegionMore(id) => {
                let squares = self.region_squares(id);
                let (here, all) = (self.squares_here(id, squares), squares.len());
                let sum = self.storage.as_ref().and_then(|s| s.sum(id));
                let own = sum.map_or(0, |s| s.goes);
                let complete = self.region_complete(id, squares);
                let mut v = vec![info("Map squares", format!("{here} of {all}"))];
                if let Some((n, of)) = self.region_parts(id) {
                    v.insert(0, info("Complete regions", format!("{n} of {of}")));
                }
                if let Some(d) = sum.map(|s| s.oldest).filter(|d| *d > 0 && *d < u32::MAX) {
                    v.push(info("Oldest map", month(d)));
                }
                if !complete {
                    v.push(go(if self.region_begun(id, squares) { "Resume download" } else { "Download region" }, String::new(), Page::Whole(id.clone())));
                }
                if here > 0 {
                    v.push(button("Check for updates", self.progress.is_none() && self.wifi_ready(), Act::GetWhole(id.clone(), true)));
                }
                self.wifi_row(&mut v);
                let inner = self.regions_in(id).count();
                if own > 0 {
                    v.push(go(if inner > 0 { "Delete all maps" } else { "Delete maps" }, size(own), Page::DeleteRegions(vec![id.clone()])));
                    if inner > 1 {
                        v.push(go("Delete some regions", String::new(), Page::PickRegions(id.clone())));
                    }
                } else if sum.is_some() {
                    v.push(button("Remove from list", true, Act::ForgetRegion(id.clone())));
                }
                if inner > 0 {
                    v.push(head("Regions"));
                    v.extend(self.regions_in(id).map(|r| two(&r.name, self.region_state(r), Page::Region(r.id.clone()))));
                }
                v
            }
            Page::PickRegions(of) => {
                let Some(s) = &self.storage else { return vec![text("Storage unavailable.")] };
                let mut v: Vec<Row> = Vec::new();
                let check = |name: &str, about: String, id: &str| row(name, "", Kind::Check(self.marked.contains(id), about), Act::MarkRegion(id.into()));
                let single = s.single().fold((0, 0), |(n, b), m| (n + 1, b + m.bytes));
                let mut offered: Vec<String> = self.regions_in(of).map(|r| r.id.clone()).collect();
                if of.is_empty() && (single.0 > 0 || offered.is_empty() && !s.maps.is_empty()) {
                    offered.push(SINGLE.into());
                }
                if offered.is_empty() {
                    v.push(text("No maps downloaded."));
                    return v;
                }
                let all = offered.iter().all(|id| self.marked.contains(id));
                if of.is_empty() {
                    v.push(row("All maps", "", Kind::Check(all, format!("{}, {}", count(s.maps.len(), "map"), size(s.maps.iter().map(|m| m.bytes).sum()))), Act::MarkAll(offered)));
                    v.push(head("Select regions"));
                } else {
                    v.push(row("All regions", "", Kind::Check(all, count(offered.len(), "region")), Act::MarkAll(offered)));
                }
                v.extend(self.regions_in(of).map(|r| check(&r.name, self.region_state(r), &r.id)));
                if of.is_empty() && single.0 > 0 {
                    v.push(check("Single maps", format!("{}, {}", count(single.0, "map"), size(single.1)), SINGLE));
                }
                let ids = self.chosen(s);
                let label = match ids.len() {
                    0 => "Select maps".into(),
                    _ if all => "Delete all maps".into(),
                    1 if ids[0] == SINGLE => "Delete maps".into(),
                    n => format!("Delete {}", count(n, "region")),
                };
                let bytes: u64 = if ids.is_empty() { 0 } else { s.only_of(&ids).iter().map(|m| m.bytes).sum() };
                let ready = !ids.is_empty() && self.progress.is_none();
                v.push(row(&label, if self.progress.is_some() { "Wait".into() } else if bytes > 0 { size(bytes) } else { String::new() }, Kind::Main(ready), Act::Open(Page::DeleteRegions(ids))));
                v
            }
            Page::DeleteRegions(ids) => {
                let Some(s) = &self.storage else { return vec![text("Storage unavailable.")] };
                let maps = s.only_of(ids);
                let all = maps.len() == s.maps.len();
                let mut v = vec![head(&format!("{}, {}", if all { format!("All {}", count(maps.len(), "map")) } else { count(maps.len(), "map") }, size(maps.iter().map(|m| m.bytes).sum())))];
                let names = ids.iter().map(|id| s.regions.iter().find(|r| r.id == *id).map_or("Single maps", |r| &r.name));
                const FEW: usize = 5;
                let shown = if ids.len() > FEW { FEW - 1 } else { FEW };
                v.extend(names.take(shown).map(|n| info(n, String::new())));
                if ids.len() > shown {
                    v.push(info(&format!("and {} more", ids.len() - shown), String::new()));
                }
                answers(&mut v, "Cancel", "Delete maps", self.progress.is_none(), Act::DeleteRegions(ids.clone()));
                self.paragraph(&mut v, if all { "Navigation needs maps. Your saved routes and rides will stay." } else { "Maps shared with other regions will stay." });
                v
            }
            Page::Whole(id) => {
                let mut v = Vec::new();
                if let Some((w, minutes)) = self.getting.as_ref().filter(|g| g.w.id == *id).map(|g| (&g.w, g.minutes)) {
                    if w.kb.1 == 0 {
                        v.push(text(if w.peaks { "Reading the names of peaks…" } else { "Asking the server…" }));
                    } else {
                        v.push(row(&format!("{} of {} MB", w.kb.0 / 1000, w.kb.1.div_ceil(1000)), format!("{}%", w.kb.0 as u64 * 100 / w.kb.1 as u64), Kind::Progress(w.kb.0 as f32 / w.kb.1 as f32), Act::None));
                        v.push(info("Map squares", format!("{} of {}", w.squares.0, w.squares.1)));
                    }
                    if w.relief.1 > 0 {
                        v.push(info("Elevation", format!("{} of {}", w.relief.0, w.relief.1)));
                    }
                    if w.part.1 > 1 {
                        v.push(info("Part", format!("{} of {}", w.part.0, w.part.1)));
                        v.push(text(w.name.clone()));
                    }
                    if let Some(m) = minutes {
                        v.push(info(if w.part.1 > 1 { "Time for this part" } else { "Time left" }, if m < 60 { format!("{m} min") } else { format!("{}:{:02} h", m / 60, m % 60) }));
                    }
                    v.push(button("Stop download", true, Act::StopDownload));
                    self.paragraph(&mut v, "Bluetooth sensors pause during download.");
                    return v;
                }
                let squares = self.region_squares(id);
                let (here, all) = (self.squares_here(id, squares), squares.len());
                let room = self.storage.as_ref().map(|s| s.free.saturating_sub(crate::storage::KEEP_FREE));
                let (mut full, complete) = (false, self.region_complete(id, squares));
                if let Some((n, of)) = self.region_parts(id) {
                    v.push(info("Complete regions", format!("{n} of {of}")));
                }
                v.push(info("Map squares", format!("{here} of {all}")));
                match self.whole_size.as_ref().filter(|w| w.0 == *id).map(|w| &w.1) {
                    Some(Ok(n)) => {
                        v.push(info("Download size", size(*n)));
                        // Our maps are a third of the size of the package.
                        let takes = n / 3 * (all - here) as u64 / all.max(1) as u64;
                        if here < all {
                            v.push(info("Estimated size", size(takes)));
                        }
                        full = room.is_some_and(|r| takes > r);
                    }
                    Some(Err(why)) => v.push(text(why.clone())),
                    None if self.wifi_ready() => v.push(info("Download size", "…".into())),
                    None => {}
                }
                if let Some(r) = room {
                    v.push(info("Free space", size(r)));
                }
                self.wifi_row(&mut v);
                let n = self.storage.iter().flat_map(|s| &s.regions).find(|r| r.id == *id).map_or(0, |r| r.squares.iter().filter(|q| !self.storage.as_ref().is_some_and(|s| s.heights.contains(q))).count());
                if n > 0 {
                    v.push(info("Elevation data", size(n as u64 * 560_000)));
                }
                let what = if !self.region_begun(id, squares) { "Download region" } else if !complete { "Resume download" } else { "Check for updates" };
                let note = if self.progress.is_some() { "Wait" } else if room.is_none() { "No storage" } else if full { "No space" } else { "" };
                v.push(row(what, note, Kind::Main(self.wifi_ready() && note.is_empty()), Act::GetWhole(id.clone(), complete)));
                self.paragraph(&mut v, "Geofabrik sends the full region even for a partial download. You can stop and resume later.");
                v
            }
            Page::Square(s) => {
                let files = self.storage.as_ref().map_or(vec![], |x| x.square(*s));
                let state = self.square_state(*s);
                let [lat, lon] = extent(*s);
                let mut v = vec![text(self.square_title(*s))];
                let waiting = self.queue.contains(s);
                if self.loading(*s) {
                    let (d, t, b) = self.progress.unwrap_or_default();
                    v.push(row(&format!("{d} of {t} tiles"), size(b as u64), Kind::Progress(d as f32 / t.max(1) as f32), Act::None));
                    v.push(button("Stop download", true, Act::StopDownload));
                } else {
                    self.wifi_row(&mut v);
                    let what = match state {
                        SquareState::Missing => "Download",
                        SquareState::Part(_) => "Resume download",
                        SquareState::Here => "Download again",
                    };
                    let note = if self.storage.is_none() { "No storage" } else if waiting { "Waiting" } else { "" };
                    v.push(row(what, note, Kind::Main(self.wifi_ready() && note.is_empty()), Act::GetSquare(*s)));
                }
                if !files.is_empty() {
                    v.push(info("Size", size(files.iter().map(|m| m.bytes).sum())));
                    v.push(info("Map date", day(files[0].date)));
                    v.push(go("Delete map", String::new(), Page::DeleteSquare(*s)));
                }
                v.push(info("Latitude", lat));
                v.push(info("Longitude", lon));
                self.paragraph(&mut v, "A map square is about 55 km wide and takes 5 to 40 MB.");
                v
            }
            Page::DeleteSquare(s) => {
                let mut v = vec![text(self.square_title(*s))];
                answers(&mut v, "Cancel", "Delete map", !self.loading(*s), Act::DeleteSquare(*s));
                v
            }
            Page::AllMaps => {
                let maps = self.storage.iter().flat_map(|s| s.single());
                let mut v: Vec<Row> = maps
                    .map(|m| match m.square {
                        Some(s) => two(m.title(), format!("{}, {}", size(m.bytes), month(m.date)), Page::Square(s)),
                        None => two(&m.name, size(m.bytes), Page::Map(m.name.clone())),
                    })
                    .collect();
                if v.is_empty() {
                    v.push(text("No maps downloaded."));
                }
                v
            }
            Page::Map(name) => {
                let Some(m) = self.storage.iter().flat_map(|s| &s.maps).find(|m| m.name == *name) else {
                    return vec![text("Map unavailable.")];
                };
                let mut v = vec![text(m.name.clone())];
                if m.km.0 > 0.0 {
                    v.push(info("Area", format!("{:.0} x {:.0} km", m.km.0, m.km.1)));
                    v.push(info("Map date", day(m.date)));
                } else {
                    v.push(text("This map cannot be opened."));
                }
                v.push(info("Size", size(m.bytes)));
                v.push(go("Delete map", String::new(), Page::DeleteMap(m.name.clone())));
                v
            }
            Page::DeleteMap(name) => {
                let mut v = vec![text(name.clone())];
                answers(&mut v, "Cancel", "Delete map", true, Act::DeleteMap(name.clone()));
                v
            }
            Page::Storage => {
                let Some(s) = &self.storage else { return vec![text("Storage unavailable.")] };
                let ours: u64 = s.maps.iter().map(|m| m.bytes).sum();
                let used = s.total.saturating_sub(s.free);
                let mut v = vec![
                    row("Used", format!("{} of {}", size(used), size(s.total)), Kind::Progress(used as f32 / s.total.max(1) as f32), Act::None),
                    row("Free", size(s.free), Kind::Info, Act::None),
                    row("Maps", size(ours), Kind::Go, Act::Open(Page::Maps)),
                ];
                if !s.stock_maps.is_empty() {
                    v.push(row("Stock maps", size(s.stock_maps.iter().map(|m| m.1).sum()), Kind::Go, Act::Open(Page::StockMaps)));
                }
                self.paragraph(&mut v, "Files of the stock firmware. Only its maps can be deleted here.");
                v.extend(s.stock.iter().map(|f| row(&f.name, format!("{} file{}, {}", f.files, if f.files == 1 { "" } else { "s" }, size(f.bytes)), Kind::Info, Act::None)));
                v
            }
            Page::Cable => {
                let mut v = Vec::new();
                self.paragraph(&mut v, "Open the VELO folder on the USB drive for rides, routes, maps and logs.");
                v.push(switch("Allow changes", self.cable_changes, Act::CableChanges));
                if self.cable_changes {
                    self.paragraph(&mut v, "Add GPX files to VELO/ROUTES. Eject the drive before unplugging to avoid file damage.");
                }
                let why = if self.ride.stage != Stage::Waiting { "Finish your ride first." } else if self.downloading() { "Wait for the download, or stop it." } else { "" };
                v.push(button("Connect", why.is_empty(), Act::Cable));
                self.paragraph(&mut v, if why.is_empty() { "The unit restarts when USB connects and disconnects." } else { why });
                v
            }
            Page::StockMaps => {
                let mut v = vec![text("Used by the stock firmware only."), text("Select a map to delete it.")];
                v.extend(self.storage.iter().flat_map(|s| &s.stock_maps).map(|(n, b)| row(&stock_title(n), size(*b), Kind::Go, Act::Open(Page::DeleteStockMap(n.clone())))));
                v
            }
            Page::DeleteStockMap(name) => {
                let mut v = vec![text(stock_title(name))];
                self.paragraph(&mut v, "To get it back, use the app for the stock firmware.");
                answers(&mut v, "Cancel", "Delete map", true, Act::DeleteStockMap(name.clone()));
                v
            }
            Page::Download => match self.progress {
                Some((done, total, bytes)) => {
                    let what = match self.auxiliary {
                        Some(Auxiliary::Letters) => "More letters".into(),
                        Some(Auxiliary::Heights) => format!("Elevation: {done} of {total}"),
                        None => format!("{done} of {total} tiles"),
                    };
                    let mut v = vec![row(&what, size(bytes as u64), Kind::Progress(done as f32 / total.max(1) as f32), Act::None)];
                    if let Some(q) = self.fetching {
                        v.push(text(self.square_title(q)));
                    }
                    if !self.queue.is_empty() {
                        v.push(info("Waiting", format!("{}", self.queue.len())));
                    }
                    v.push(button("Stop download", true, Act::StopDownload));
                    v.push(text("Runs in the background."));
                    v
                }
                None => vec![text("No active download.")],
            },
            Page::Place(p) => {
                let away = self.pos.map(|q| q.units_to(*p) * q.metres_per_unit());
                let name = if self.pin == Some(*p) && !self.in_demo() { "Marked place" } else { "Place on the map" };
                let mut v = vec![];
                if let Some(d) = away {
                    v.push(info("From here", u.distance(d)));
                }
                v.push(row("Navigate here", "", Kind::Main(true), Act::WayTo(*p, name.into(), String::new())));
                if !self.in_demo() {
                    v.push(button("Mark location", self.pin != Some(*p), Act::Mark(Some(*p))));
                    if let Some(q) = self.pin.filter(|q| q != p) {
                        v.push(go("Marked place", self.pos.map_or(String::new(), |x| u.distance(x.units_to(q) * x.metres_per_unit())), Page::Place(q)));
                    }
                    if self.pin.is_some() {
                        v.push(button("Remove marker", true, Act::Mark(None)));
                    }
                }
                let s = square_at(*p);
                v.push(go("Map here", if self.map.maps.covers(*p) { "Downloaded".into() } else { "Missing".into() }, Page::Square(s)));
                v
            }
            Page::Wifi => {
                let on = self.wifi != Wifi::Off;
                let mut v = vec![row("Wi-Fi", "", Kind::Switch(on), Act::WifiSwitch)];
                if let Wifi::Failed(why) = &self.wifi {
                    self.paragraph(&mut v, &if self.again.is_some() { format!("{why}. Trying again…") } else { why.clone() });
                }
                match &self.wifi {
                    Wifi::Scanning => v.push(text("Looking for networks…")),
                    Wifi::Joining(n) => v.push(text(format!("Joining {n}…"))),
                    _ if on && self.networks.is_empty() => v.push(text("No networks found.")),
                    _ => {}
                }
                if on {
                    for (i, n) in self.networks.iter().enumerate() {
                        let here = matches!(&self.wifi, Wifi::Online(o) if *o == n.name);
                        v.push(row(&n.name, if here { "Connected" } else { "" }, Kind::Signal(n.bars, n.locked), Act::Join(i)));
                    }
                }
                if let Some((n, _)) = &self.known {
                    v.push(row("Forget network", n.clone(), Kind::Button(true), Act::Forget));
                }
                v
            }
            Page::Password(_) | Page::Name(_) | Page::RenameRoute(..) | Page::Find(_) | Page::Arrange(_) => vec![],
            Page::WhereTo | Page::Nearby | Page::Found | Page::Plan => self.goal_rows(p),
            Page::Sensors | Page::Sensor(_) => self.sensor_rows(p),
            Page::Phone | Page::PairPhone | Page::ForgetPhone => self.phone_rows(p),
            Page::Music => self.music_rows(),
            Page::Letters => self.letter_rows(),
            Page::Battery => self.battery_rows(),
            Page::Developer if crate::dev::ENABLED => {
                let mut v = vec![
                    sw("Frame rate", Setting::FrameRate),
                    sw("Redraw non-stop", Setting::NonStop),
                    sw("Map, GPS and touch", Setting::Details),
                    sw("Log to storage", Setting::Log),
                    sw("Demo ride", Setting::Demo),
                ];
                if self.in_demo() {
                    v.push(row("Take a wrong turn", "", Kind::Button(self.pos.is_some()), Act::Astray));
                }
                self.paragraph(&mut v, "The demo simulates a climb. Your ride pauses until you exit.");
                v
            }
            Page::Developer => vec![],
            Page::Web => {
                let mut v = vec![switch("Web page", self.debugging(), Act::Toggle(Setting::DebugPage))];
                if let Some(a) = &self.arriving {
                    let left = a.minutes.map_or(String::new(), |m| format!(", {m} min"));
                    v.push(row("Receiving", format!("{}%{left}", a.percent()), Kind::Progress(a.percent() as f32 / 100.0), Act::None));
                }
                if self.debugging() {
                    match (&self.debug_at, &self.wifi) {
                        (Some(a), _) => {
                            if a.len() <= CODE_MAX {
                                v.push(text("On the same Wi-Fi, scan or open:"));
                                v.push(row("", "", Kind::Code(a.clone()), Act::None));
                            } else {
                                v.push(text("On the same Wi-Fi, open:"));
                            }
                            // Too long for one row in letters that one can read while typing.
                            let (number, code) = a.rsplit_once('/').unwrap_or((a, ""));
                            v.push(info(number, String::new()));
                            v.push(info(&format!("/{code}"), String::new()));
                            self.paragraph(&mut v, "The browser warns the first time. Check the address, then continue.");
                            if !self.visitors.is_empty() {
                                v.push(text(format!("Used by {}", self.visitors.join(", "))));
                            }
                            v.push(button("Change code", true, Act::NewCode));
                        }
                        (None, Wifi::Online(_)) => v.push(text("Starting…")),
                        (None, Wifi::Failed(_)) if self.again.is_some() => v.push(text("Wi-Fi: trying again…")),
                        _ => v.push(text("Waiting for Wi-Fi.")),
                    }
                }
                self.paragraph(&mut v, "Use a browser for maps, routes, rides and settings. Anyone with the address can see your screen and location. Approve updates on the unit.");
                v
            }
            Page::About => {
                let mut v = vec![head(&format!("vélo-rs {}", self.version))];
                self.paragraph(&mut v, "Map, navigation and ride computer, in Rust.");
                v.push(head("Maps"));
                self.paragraph(&mut v, &format!("{} {} contributors (ODbL). Time zones: timezone-boundary-builder", CREDIT[0], CREDIT[1]));
                self.paragraph(&mut v, &crate::heights::CREDIT.join(" "));
                v.push(head("Typefaces and icons"));
                self.paragraph(&mut v, "Inter and Barlow (SIL OFL). Material Symbols (Apache 2.0)");
                if let Some((a, b)) = self.meter.free {
                    v.push(info("Free memory", format!("{a} + {b} KB")));
                }
                v.push(go("Start over", String::new(), Page::StartOver));
                v
            }
            _ => self.arrange_rows(p),
        }
    }

    /// The squares that the route goes through where there is no map.
    pub(crate) fn route_squares(&self) -> Vec<(u32, u32)> {
        let Some(n) = &self.nav else { return Vec::new() };
        let r = &n.route;
        let mut v: Vec<(u32, u32)> = Vec::new();
        // A look at each kilometre is enough for squares of 55.
        let mut next = 0.0;
        for (p, d) in r.pts.iter().zip(&r.dist) {
            if *d >= next || *d == r.length() {
                next = d + 1000.0;
                let s = square_at(*p);
                if !v.contains(&s) && !self.map.maps.covers(*p) {
                    v.push(s);
                }
            }
        }
        v
    }
    /// "Complete, 312 MB, Dec 2026".
    fn region_state(&self, r: &RegionFile) -> String {
        let sum = self.storage.as_ref().and_then(|s| s.sum(&r.id)).cloned().unwrap_or_default();
        if sum.here == 0 {
            return format!("Missing, {}", count(r.squares.len(), "square"));
        }
        let what = if sum.complete { "Downloaded".into() } else { format!("{} of {}", sum.here, r.squares.len()) };
        format!("{what}, {}, {}", size(sum.bytes), month(sum.oldest))
    }
    /// What is marked to be deleted. Without any region on the list, "single" are all maps there are.
    fn chosen(&self, s: &crate::storage::Storage) -> Vec<String> {
        self.marked.iter().filter(|id| *id == SINGLE || s.regions.iter().any(|r| r.id == **id)).cloned().collect()
    }
    /// The regions on the list that lie in this one; for "", those that lie in no other.
    fn regions_in<'s>(&'s self, id: &'s str) -> impl Iterator<Item = &'s RegionFile> {
        let all = self.storage.as_ref().map_or(&[][..], |s| &s.regions);
        let of = all.iter().find(|r| r.id == id);
        all.iter().filter(move |r| {
            let share = crate::map::share(&r.id);
            of.map_or_else(|| id.is_empty() && all.iter().all(|c| !c.within.contains(&share)), |c| c.within.contains(&share))
        })
    }
    fn along_plan(&self) -> Option<Plan> {
        self.nav.as_ref().map(|n| Plan::along(&n.route.pts, CORRIDOR_KM)).filter(|p| self.progress.is_none() && self.storage.is_some() && !p.too_large())
    }
    fn along_text(&self) -> String {
        match self.along_plan() {
            _ if self.progress.is_some() => "Wait".into(),
            Some(_) if !self.wifi_ready() => "No Wi-Fi".into(),
            Some(p) => format!("{} tiles", p.tiles.len()),
            None => "Too long".into(),
        }
    }
    /// For pictures of a page.
    pub fn scroll_to(&mut self, y: f32) {
        let limit = self.scroll_limit();
        if let Some(o) = self.pages.last_mut() {
            o.scroll = y.min(limit);
        }
    }
    /// How far the open page can be scrolled.
    pub fn scroll_limit(&self) -> f32 {
        self.pages.last().map_or(0.0, |o| limit_of(&o.page, &self.rows(&o.page)))
    }

    pub fn tap_page(&mut self, at: P, now: u32) {
        if let Some(i) = self.arranging() {
            return self.tap_arrange(i, at);
        }
        if at.y < TITLE_H as f32 {
            self.back(at.x > 196.0);
            return;
        }
        if let Some(o) = self.open_outline() {
            let id = o.id.clone();
            if at.y >= ALL_Y as f32 {
                return self.open_whole(id);
            }
            if at.y >= FOOT_Y as f32 {
                if at.x > 200.0 {
                    self.open_page(Page::RegionMore(id));
                } else if let Some(s) = self.square.filter(|_| o.squares.len() <= crate::grid::MOST) {
                    self.open_square(s);
                }
            }
            return;
        }
        let Some(o) = self.pages.last() else { return };
        if let Page::Menu = o.page {
            let inside = |b: (i32, i32, i32, i32)| (b.0..b.0 + b.2).contains(&(at.x as i32)) && (b.1..b.1 + b.3).contains(&(at.y as i32));
            let hit = self.rows(&Page::Menu).into_iter().enumerate().find(|(i, _)| inside(crate::home::place(*i)));
            return hit.map_or((), |(_, r)| self.perform(r, now));
        }
        if self.playing_page() {
            let hit = self.key_on_page(at).and_then(|i| self.rows(&Page::Music).into_iter().nth(i));
            return hit.map_or((), |r| self.perform(r, now));
        }
        let mut y = (TITLE_H + LIST_TOP) as f32 - o.scroll;
        let mut rows = self.rows(&o.page);
        let hit = if at.y >= PIN_Y as f32 && pinned(&o.page, &rows) {
            rows.pop()
        } else {
            rows.into_iter().find(|r| {
                let top = y;
                y += height(r) as f32;
                (top..y).contains(&at.y)
            })
        };
        if let Some(r) = hit {
            self.perform(r, now);
        }
    }

    /// Where to tap for this row, if it is in view; for the tests and the simulator.
    pub fn place_of(&self, label: &str) -> Option<(i32, i32)> {
        let o = self.pages.last()?;
        let rows = self.rows(&o.page);
        let i = rows.iter().position(|r| r.label == label)?;
        if let Page::Menu = o.page {
            let b = crate::home::place(i);
            return Some((b.0 + b.2 / 2, b.1 + b.3 / 2));
        }
        if self.playing_page() {
            return Self::place_of_key(i);
        }
        if i + 1 == rows.len() && pinned(&o.page, &rows) {
            return Some((100, PIN_Y + MAIN_H / 2));
        }
        let y = TITLE_H + LIST_TOP - o.scroll as i32 + rows[..i].iter().map(height).sum::<i32>() + height(&rows[i]) / 2;
        (TITLE_H + 8..314).contains(&y).then_some((100, y))
    }

    /// What the buttons are on now, by its name; for the tests as well.
    pub fn marked(&self) -> Option<String> {
        if self.control {
            return self.tile.and_then(|t| self.items().get(t).copied()).map(|i| self.name_of(i).into());
        }
        let o = self.pages.last()?;
        self.rows(&o.page).into_iter().nth(o.selected?).map(|r| r.label)
    }

    /// The buttons on a page: one on, or one back.
    pub fn select_next(&mut self, by: i32) {
        self.dirty = true;
        if self.browsing() {
            return self.next_map_tool(by);
        }
        if let Some(k) = self.pages.last_mut().and_then(|o| o.page.keyboard()) {
            return k.advance(by);
        }
        if self.open_outline().is_some() {
            return self.next_square(by);
        }
        let count = self.arranging().map(|i| self.setup.profile().pages[i].cells.len());
        if let (Some(n), Some(o)) = (count, self.pages.last_mut()) {
            let n = n as i32;
            o.selected = (n > 0).then(|| o.selected.map_or(if by > 0 { 0 } else { n - 1 }, |s| (s as i32 + by).rem_euclid(n)) as usize);
            return;
        }
        let Some(o) = self.pages.last() else { return };
        let rows = self.rows(&o.page);
        let n = rows.len() as i32;
        if n == 0 {
            return;
        }
        let limit = limit_of(&o.page, &rows);
        let actionable = can_be_done;
        // Step through long read-only pages by a screenful with one line of overlap.
        if !rows.iter().any(actionable) {
            let scroll = match by {
                1 if o.scroll >= limit => 0.0,
                -1 if o.scroll <= 0.0 => limit,
                _ => (o.scroll + (by * (320 - TITLE_H - ROW_H)) as f32).clamp(0.0, limit),
            };
            if let Some(o) = self.pages.last_mut() {
                o.selected = None;
                o.scroll = scroll;
            }
            return;
        }
        let from = o.selected.map_or(if by > 0 { -1 } else { n }, |s| s as i32);
        // Keep long blocks of statistics and help readable between two actions.
        let mut gap = 0;
        let next = (1..=n).map(|i| (from + i * by).rem_euclid(n) as usize).find(|&i| {
            let r = &rows[i];
            gap += height(r);
            let end = (i + 1 == rows.len() && by > 0 && o.scroll < limit) || (i == 0 && by < 0 && o.scroll > 0.0);
            actionable(r) || end || (limit > 0.0 && gap >= 320 - TITLE_H - 2 * ROW_H && matches!(r.kind, Kind::Info | Kind::Text | Kind::Key(_) | Kind::Pair(..) | Kind::Lap(_)))
        });
        let grid = matches!(o.page, Page::Menu);
        let below = if pinned(&o.page, &rows) { MAIN_H } else { 0 };
        let top: i32 = rows.iter().take(next.unwrap_or(0)).map(height).sum();
        if let Some(o) = self.pages.last_mut() {
            o.selected = next;
            if !grid {
                // Bring it into view, with something of what comes after it.
                o.scroll = o.scroll.clamp((top + ROW_H + 12 + below - (320 - TITLE_H)).max(0) as f32, (top - 12).max(0) as f32).min(limit);
            }
        }
    }
    pub fn choose_selected(&mut self, now: u32) {
        if self.browsing() {
            return self.use_map_tool(now);
        }
        if let Some(k) = self.pages.last_mut().and_then(|o| o.page.keyboard()) {
            let typed = k.choose();
            self.dirty = true;
            return self.finish_key(typed);
        }
        if self.open_outline().is_some() {
            return self.choose_region();
        }
        let Some(o) = self.pages.last() else { return };
        let chosen = o.selected;
        if let Some(i) = self.arranging() {
            return match chosen.filter(|n| *n < self.setup.profile().pages[i].cells.len()) {
                Some(n) => self.open_page(Page::PickFigure(i, n, None)),
                None => self.select_next(1),
            };
        }
        if let Some(r) = chosen.and_then(|i| self.rows(&o.page).into_iter().nth(i)).filter(|r| !matches!(r.act, Act::None)) {
            self.perform(r, now);
        } else {
            self.select_next(1);
        }
    }

    #[inline(never)]
    pub(crate) fn perform(&mut self, r: Row, now: u32) {
        self.dirty = true;
        if matches!(r.kind, Kind::Button(false) | Kind::Main(false)) {
            return;
        }
        match r.act {
            Act::None => {}
            Act::Tool(tool) => self.use_tool(tool, now),
            Act::Open(p) => {
                if matches!(p, Page::Maps | Page::Storage | Page::Routes | Page::AllMaps | Page::Rides) {
                    self.send(Request::LookAtStorage);
                }
                let online = match &p {
                    Page::Wifi | Page::Square(_) => true,
                    Page::Regions(_) => self.regions.is_empty(),
                    Page::Region(id) => !self.storage.iter().flat_map(|s| &s.regions).any(|r| r.id == *id),
                    _ => false,
                };
                if online && self.wifi == Wifi::Off && self.known.is_some() && !self.sensor_in_use() {
                    self.wifi_on();
                }
                self.open_page(p);
                self.fetch_for_page();
            }
            Act::Toggle(s) => self.toggle(s),
            Act::WifiSwitch => self.wifi_switch(),
            Act::Preview => {
                if self.previewing() {
                    self.stop_preview();
                } else {
                    self.start_preview();
                    self.back(true);
                }
            }
            Act::Restart => {
                self.restart_route();
                self.back(true);
            }
            Act::ShowTurn(i) => {
                if let Some(n) = self.guide() {
                    let p = n.route.pts[n.route.cues[i].point as usize];
                    self.show_place(p, now);
                    self.back(true);
                }
            }
            Act::Ride(name, backwards) => {
                self.request_route(&if backwards { format!("<{name}") } else { name });
                self.back(true);
            }
            Act::DropRoute => {
                self.drop_route();
                self.back(true);
            }
            Act::Seek(aim) => {
                self.seek_by_hand(aim, now);
                self.say("Looking for a way…", now);
                self.follow_rider();
                self.back(true);
            }
            Act::DropWay => {
                self.drop_way();
                self.back(true);
            }
            Act::Retrace => {
                self.retrace(now);
                self.back(true);
            }
            Act::EndRide(keep) => {
                self.end_all(keep, now);
                self.back(true);
            }
            Act::DeleteRide(n) => {
                self.send(Request::DeleteRide(n));
                self.back(false);
                self.back(false);
            }
            Act::TakeRides => self.take_rides(),
            Act::CableChanges => self.cable_changes ^= true,
            Act::Cable if self.ride.stage == Stage::Waiting && !self.downloading() => {
                self.save_settings();
                self.end_power(now);
                self.send(Request::Drive(self.cable_changes));
            }
            Act::Cable => {}
            Act::RideAgain(n) => {
                self.send(Request::RideAgain(n));
                self.say("Creating route…", now);
                self.back(true);
            }
            Act::Do(a) => {
                self.act(a, now);
                self.back(true);
            }
            Act::Mark(p) => {
                self.pin = p;
                self.back(true);
            }
            Act::GetSquare(s) => self.get_square(s, now),
            Act::GetWhole(id, update) => {
                self.get_whole(id.clone(), update, now);
                if !matches!(self.pages.last().map(|o| &o.page), Some(Page::Whole(_))) {
                    self.open_page(Page::Whole(id));
                }
            }
            Act::UpdateAll => self.update_all(now),
            Act::GetHeights => self.get_heights(now),
            Act::MarkRegion(id) => {
                if !self.marked.remove(&id) {
                    self.marked.insert(id);
                }
            }
            Act::MarkAll(ids) => {
                let all = ids.iter().all(|id| self.marked.contains(id));
                self.marked.clear();
                if !all {
                    self.marked.extend(ids);
                }
            }
            Act::DeleteRegions(ids) => {
                self.marked.clear();
                self.send(Request::DeleteRegions(ids));
                self.outline = None;
                self.say("Deleting…", now);
                // Back to the list, past the pages of what is gone.
                while self.pages.len() > 1 && !matches!(self.pages.last().map(|o| &o.page), Some(Page::Maps)) {
                    self.back(false);
                }
            }
            Act::AlongRoute => {
                if let Some(plan) = self.along_plan() {
                    self.download(plan);
                    self.open_page(Page::Download);
                }
            }
            Act::StopDownload => self.stop_download(),
            Act::DeleteSquare(s) => {
                let names: Vec<String> = self.storage.iter().flat_map(|x| x.square(s)).map(|m| m.name.clone()).collect();
                self.send(Request::DeleteMaps(names));
                self.back(false);
            }
            Act::ForgetRegion(id) => {
                self.send(Request::ForgetRegion(id));
                self.outline = None;
                self.back(false);
                self.back(false);
            }
            Act::Zone(z) => {
                self.zone_from = None;
                self.zone = Choice { by_hand: z.is_some(), zone: z.or(self.zone.zone) };
                self.back(true);
            }
            Act::SearchSensors => self.search_sensors(now),
            Act::SensorsNow => self.wifi_off(),
            Act::AddSensor(a) => {
                let before = self.sensors.measures();
                if self.sensors.add(a) {
                    self.sensors.unplaced |= self.sensors.measures() & !before;
                    self.save_settings();
                }
            }
            Act::ForgetSensor(a) => {
                self.sensors.forget(a);
                self.save_settings();
                self.back(false);
            }
            Act::PairPhone => self.pair_phone(now),
            Act::ForgetPhone => self.forget_phone(),
            Act::PhoneApp(a) => self.switch_app(a),
            Act::Music(k) => self.play_key(k, now),
            Act::GetLetters => self.get_letters(now),
            Act::DeleteLetters => self.send(Request::DeleteLetters),
            Act::Astray => {
                self.go_astray();
                self.back(true);
            }
            Act::Join(i) => {
                let Some(n) = self.networks.get(i).cloned() else { return };
                // One that is no longer accepted has to be typed anew.
                let refused = matches!(&self.wifi, Wifi::Failed(w) if w == crate::net::REFUSED);
                match self.known.clone().filter(|k| k.0 == n.name && !refused) {
                    Some((name, secret)) => self.join(name, secret),
                    None if n.locked => self.open_page(Page::Password(Box::new(Keyboard::new(&n.name)))),
                    None => self.join(n.name, Default::default()),
                }
            }
            Act::Forget => {
                (self.known, self.again) = (None, None);
                self.save_settings();
            }
            Act::DeleteMap(n) => {
                self.send(Request::DeleteMaps(vec![n]));
                // Past the page of the map, which is gone.
                self.back(false);
                self.back(false);
            }
            Act::DeleteRoute(n) => {
                self.send(Request::DeleteRoute(n));
                self.back(false);
                self.back(false);
            }
            Act::DeleteStockMap(n) => {
                self.send(Request::DeleteStockMap(n));
                self.back(false);
            }
            Act::Look(w, label) => self.hunt(w, label),
            Act::WayTo(p, name, about) => self.choose_way(p, name, about, now),
            Act::PickWay(i) => self.pick_way(i),
            Act::StartWay => self.start_way(now),
            Act::ShowPlace(p) => {
                self.back(true);
                self.show_place(p, now);
            }
            Act::ForgetPlaces => {
                self.goals.recent.clear();
                self.save_soon();
            }
            Act::AsDrawn => {
                self.as_drawn(now);
                self.back(true);
            }
            Act::Back => self.back(false),
            Act::NewCode => self.new_code(),
            Act::SwitchOff => self.ask_to_leave(now, false),
            other => self.arrange(other, now),
        }
    }

    #[inline(never)]
    pub fn draw_page(&mut self, c: &mut Canvas, th: &Theme) {
        let Some(o) = self.pages.last() else { return };
        // Only once for a picture: with many maps and regions they take a while.
        let rows = self.rows(&o.page);
        let limit = limit_of(&o.page, &rows);
        // The list may have become shorter since.
        if let Some(o) = self.pages.last_mut() {
            o.scroll = o.scroll.min(limit);
        }
        self.draw_open(c, &self.fonts, th, &rows, limit);
    }
    fn draw_open(&self, c: &mut Canvas, f: &Fonts, th: &Theme, rows: &[Row], limit: f32) {
        let Some(o) = self.pages.last() else { return };
        if let Some(i) = self.arranging() {
            return self.draw_arrange(c, th, i);
        }
        let lists = !matches!(o.page, Page::Password(_) | Page::Name(_) | Page::RenameRoute(..) | Page::Find(_) | Page::Region(_)) || self.open_outline().is_none() && matches!(o.page, Page::Region(_));
        let ground = if lists { th.page } else { th.panel };
        c.clear(ground);
        if let Page::Password(k) | Page::Name(k) | Page::RenameRoute(_, k) | Page::Find(k) = &o.page {
            k.draw(c, f, th);
        }
        let outline = self.open_outline();
        if let Some(o) = outline {
            self.draw_grid_page(c, f, th, o);
        }
        let line = th.gap;
        if let Page::Menu = o.page {
            self.draw_home(c, f, th, rows, o.selected);
        } else if self.playing_page() {
            self.draw_music_page(c, th, o.selected);
        } else {
            let mut y = TITLE_H + LIST_TOP - o.scroll as i32;
            let (rows, pin) = if pinned(&o.page, rows) { (&rows[..rows.len() - 1], rows.last()) } else { (rows, None) };
            for (i, r) in rows.iter().enumerate() {
                let h = height(r);
                if y + h > TITLE_H && y < 320 {
                    match r.kind {
                        Kind::Picture(h) => self.draw_way(c, th, (y, h), o.selected == Some(i)),
                        Kind::Code(ref a) => draw_code(c, a, y),
                        Kind::Heights => self.draw_heights(c, th, (SHEET.0, y, SHEET.1 - SHEET.0, HEIGHTS_H)),
                        _ => draw_row(c, f, th, r, y, o.selected == Some(i)),
                    }
                    // A section begins with a rule. Below the title there is one already.
                    if matches!(r.kind, Kind::Head) && i > 0 && y + h <= 320 {
                        c.rect(LEFT, y + 4, RIGHT - LEFT, 1, th.panel_text);
                    }
                    // Between rows, not below the last of a group.
                    if h == ROW_H && rows.get(i + 1).is_some_and(|n| height(n) == ROW_H) {
                        c.rect(LEFT, y + h - 1, RIGHT - LEFT, 1, line);
                    }
                }
                y += h;
            }
            if let Some(r) = pin {
                c.rect(0, PIN_Y - 3, 240, 320 - PIN_Y + 3, ground);
                c.rect(0, PIN_Y - 4, 240, 1, mix(ground, th.panel_text, 5));
                draw_row(c, f, th, r, PIN_Y, o.selected == Some(rows.len()));
            }
        }
        // The title covers what has scrolled under it.
        let y = 22.0;
        if !matches!(o.page, Page::Menu) {
            c.rect(0, 0, 240, TITLE_H, ground);
            c.rect(LEFT, TITLE_H - 2, RIGHT - LEFT, 2, th.panel_text);
            let x = 14.0;
            c.line(P::new(x + 7.0, y - 7.0), P::new(x, y), 2.6, th.panel_text, 32);
            c.line(P::new(x, y), P::new(x + 7.0, y + 7.0), 2.6, th.panel_text, 32);
            let title = self.title(&o.page);
            // Long names of regions in the smaller letters.
            let big = f.title.width(&title) <= 172;
            let t = if big { &f.title } else { &f.text };
            t.draw(c, 32, (TITLE_H - t.height) / 2 - 1, &t.fit(&title, 172), th.panel_text);
        }
        let x = 218.0;
        if self.locked {
            // Nothing to tap: here one gets about with the buttons.
            icons::draw(c, Icon::Lock, Size::Normal, x as i32, y as i32, th.panel_text);
        } else {
            c.line(P::new(x - 6.0, y - 6.0), P::new(x + 6.0, y + 6.0), 2.2, th.panel_dim, 32);
            c.line(P::new(x - 6.0, y + 6.0), P::new(x + 6.0, y - 6.0), 2.2, th.panel_dim, 32);
        }
        if limit > 0.0 {
            let view = (320 - TITLE_H) as f32;
            let size = (view * view / (view + limit)).max(20.0);
            let at = TITLE_H as f32 + (view - size) * (o.scroll / limit).clamp(0.0, 1.0);
            c.rect(235, at as i32, 3, size as i32, th.panel_dim);
        }
    }
}

/// The value (a distance, a state) is what the row is for: it gets the room it needs, up to half the line or
/// whatever the name leaves.
fn fit_row(f: &Fonts, r: &Row, left: i32, right: i32) -> (String, String) {
    let room = (right - left - 8 - f.text.width(&r.label)).max(if left > LEFT { 96 } else { 118 });
    let value = f.small.fit(&r.value, room);
    let vw = if r.value.is_empty() { 0 } else { f.small.width(&value) + 6 };
    (f.text.fit(&r.label, right - left - vw), value)
}
/// What of a row can be read, for the tests.
#[cfg(test)]
pub fn fitted(f: &Fonts, r: &Row) -> (String, String) {
    let left = match r.mark {
        Mark::None => LEFT,
        Mark::Icon(..) => 46,
        Mark::Thumb(_) => 46,
    };
    match r.kind {
        Kind::Text => (f.small.fit(&r.label, 216), r.value.clone()),
        Kind::Head => (f.small.fit(&r.label, 212), r.value.clone()),
        Kind::Main(_) => (f.text.fit(&r.label, 204), f.small.fit(&r.value, 90)),
        Kind::Go | Kind::Two(_) => fit_row(f, r, left, 213),
        Kind::Check(..) => fit_row(f, r, left, 196),
        Kind::Way(..) => fit_row(f, r, left, 202),
        Kind::Switch(_) => fit_row(f, r, left, 184),
        Kind::Radio(_) => fit_row(f, r, left, 202),
        _ => fit_row(f, r, left, RIGHT),
    }
}

/// Cycleways, quiet streets, roads, busy roads, and what is not paved.
const WAY_COLORS: [Color; 5] = [rgb(0x1E9E62), rgb(0x8CCB5E), rgb(0xF2C230), rgb(0xDC3B2C), rgb(0xA07850)];
fn mix_line(th: &Theme) -> Color {
    mix(th.panel, th.panel_text, 5)
}

const FOR_GOOD: &str = "This cannot be undone.";
/// What deletes, discards, forgets or starts over is said in red, and nothing else is.
fn gone(a: &Act) -> bool {
    matches!(a, Act::DeleteRegions(_) | Act::DeleteMap(_) | Act::DeleteRoute(_) | Act::DeleteRide(_) | Act::DeleteStockMap(_) | Act::DeleteSquare(_) | Act::DeleteLetters)
        || matches!(a, Act::DeleteProfile | Act::DropPage(_) | Act::Edit(_, _, crate::arrange::Edit::Remove) | Act::StartOver | Act::EndRide(false))
        || matches!(a, Act::Forget | Act::ForgetSensor(_) | Act::ForgetPhone | Act::ForgetPlaces | Act::ForgetRegion(_) | Act::Mark(None))
        || matches!(a, Act::Open(Page::DiscardRide | Page::DeleteMap(_) | Page::DeleteRoute(_) | Page::DeleteRide(_) | Page::DeleteStockMap(_) | Page::DeleteSquare(_)))
        || matches!(a, Act::Open(Page::PickRegions(_) | Page::DeleteRegions(_) | Page::DeleteProfile | Page::ForgetPhone | Page::StartOver))
}

/// At the one of several that counts; the others have nothing there.
fn tick(c: &mut Canvas, th: &Theme, y: f32) {
    c.path([P::new(209.0, y), P::new(214.0, y + 5.5), P::new(223.5, y - 5.5)].into_iter().map(Some), 2.6, th.accent, 32);
}
fn can_be_done(r: &Row) -> bool {
    !matches!(r.act, Act::None) && !matches!(r.kind, Kind::Button(false) | Kind::Main(false))
}
/// What `a` says, for a camera: at most `CODE_MAX` letters. Up to 32, which every address has, a quarter of it may be unreadable.
/// Dark on light also at night, because not every camera reads it the other way round.
fn draw_code(c: &mut Canvas, a: &str, y: i32) {
    use qrcodegen_no_heap::{Mask, QrCode, QrCodeEcc, Version};
    const V: Version = Version::new(3);
    // To look for the best of the eight masks takes 19 times as long, for every picture while the page moves. Readers cope with each.
    let (mut work, mut code) = ([0; V.buffer_len()], [0; V.buffer_len()]);
    let Ok(q) = QrCode::encode_text(a, &mut work, &mut code, QrCodeEcc::Medium, V, V, Some(Mask::new(0)), true) else { return };
    let x = (240 - CODE_H) / 2;
    c.rect(x, y, CODE_H, CODE_H, 0xFFFF);
    for (i, j) in (0..CODE_N).flat_map(|j| (0..CODE_N).map(move |i| (i, j))).filter(|&(i, j)| q.get_module(i, j)) {
        c.rect(x + (i + 4) * CODE_PX, y + (j + 4) * CODE_PX, CODE_PX, CODE_PX, 0);
    }
}
fn draw_row(c: &mut Canvas, f: &Fonts, th: &Theme, r: &Row, y: i32, selected: bool) {
    if let Kind::Gap | Kind::Picture(_) | Kind::Heights | Kind::Code(_) = r.kind {
        return;
    }
    if selected && matches!(r.kind, Kind::Text | Kind::Key(_) | Kind::Head) {
        c.rect(SHEET.0, y + 1, 4, height(r) - 2, th.accent);
    }
    if let Kind::Text = r.kind {
        f.small.draw(c, LEFT, y + 3, &f.small.fit(&r.label, 216), th.panel_dim);
        return;
    }
    if let Kind::Head = r.kind {
        if y + HEAD_H > 320 {
            return;
        }
        f.small.draw(c, LEFT, y + HEAD_H - 4 - f.small.height, &f.small.fit(&r.label, 212), th.panel_text);
        return;
    }
    if let Kind::Key(i) = r.kind {
        c.rect(LEFT, y + 6, 11, 11, WAY_COLORS[i % 5]);
        f.small.draw(c, 34, y + 4, &r.label, th.panel_text);
        f.small.draw_right(c, RIGHT, y + 4, &r.value, th.panel_dim);
        return;
    }
    if let Kind::Pair(name, value) = &r.kind {
        if selected {
            c.rect(SHEET.0, y + 1, 4, ROW_H - 2, th.accent);
        }
        for (x, name, value) in [(LEFT, r.label.as_str(), &r.value), (LEFT + 109, *name, value)] {
            f.small.draw(c, x, y + 4, name, th.panel_dim);
            // The number large and its unit small, both on one line.
            let (number, unit) = value.split_once(' ').unwrap_or((value, ""));
            if number.chars().all(|c| c.is_ascii_digit() || matches!(c, '.' | ':' | '-')) {
                let d = &f.digits[1];
                let end = x + d.draw(c, x, y + ROW_H - 6 - d.height, number, th.panel_text);
                f.small.draw(c, end + 4, y + ROW_H - 5 - f.small.height, unit, th.panel_text);
            } else {
                f.text.draw(c, x, y + ROW_H - 5 - f.text.height, &f.text.fit(value, 102), th.panel_text);
            }
        }
        return;
    }
    if let Kind::Lap(more) = &r.kind {
        let headed = r.label.parse::<u32>().is_err();
        let ink = if headed { th.panel_dim } else { th.panel_text };
        f.small.draw(c, LEFT, y + 4, &r.label, ink);
        for (x, t) in [74, 130, 178, RIGHT].into_iter().zip(more) {
            f.small.draw_right(c, x, y + 4, t, ink);
        }
        return;
    }
    if let Kind::Main(ok) = r.kind {
        let (x, w) = (SHEET.0, SHEET.1 - SHEET.0);
        if selected {
            c.rect(x - 2, y + 1, w + 4, MAIN_H - 2, th.panel_text);
            c.rect(x, y + 3, w, MAIN_H - 6, th.page);
        }
        let (bg, ink) = if ok { (th.accent, th.panel) } else { (mix(th.page, th.panel_text, 4), th.panel_dim) };
        c.rect(x + 2, y + 5, w - 4, MAIN_H - 10, bg);
        let (label, value) = (f.text.fit(&r.label, w - 24), f.small.fit(&r.value, 90));
        let all = f.text.width(&label) + if value.is_empty() { 0 } else { 8 + f.small.width(&value) };
        let mid = y + MAIN_H / 2;
        let end = 120 - all / 2 + f.text.draw(c, 120 - all / 2, mid - f.text.height / 2, &label, ink);
        f.small.draw(c, end + 8, mid - f.small.height / 2, &value, ink);
        return;
    }
    let bg = if selected { th.tile() } else { th.panel };
    if selected {
        c.rect(SHEET.0, y + 1, SHEET.1 - SHEET.0, ROW_H - 2, bg);
        c.rect(SHEET.0, y + 1, 5, ROW_H - 2, th.accent);
    }
    let mid = y + (ROW_H - 1) / 2;
    let mut right = RIGHT;
    let mut ink = th.panel_text;
    match r.kind {
        Kind::Go | Kind::Two(_) => {
            let grey = th.panel_dim;
            c.line(P::new(219.0, mid as f32 - 5.0), P::new(224.0, mid as f32), 2.0, grey, 32);
            c.line(P::new(224.0, mid as f32), P::new(219.0, mid as f32 + 5.0), 2.0, grey, 32);
            if gone(&r.act) {
                ink = th.accent;
            }
            right = 213;
        }
        Kind::Switch(on) => {
            c.rect(190, mid - 10, 36, 20, if on { th.accent } else { mix(th.panel, th.panel_text, 17) });
            c.rect(if on { 209 } else { 193 }, mid - 7, 14, 14, th.panel);
            right = 184;
        }
        Kind::Radio(on) => {
            if on {
                tick(c, th, mid as f32);
            }
            right = 202;
        }
        Kind::Check(on, _) => {
            let (x, y) = (214.0, mid as f32);
            let edge = if on { th.accent } else { mix(th.panel, th.panel_text, 17) };
            c.rect(205, mid - 9, 19, 19, edge);
            if on {
                c.path([P::new(x - 4.5, y + 0.5), P::new(x - 1.0, y + 4.0), P::new(x + 5.0, y - 3.0)].into_iter().map(Some), 2.2, th.panel, 32);
            } else {
                c.rect(207, mid - 7, 15, 15, bg);
            }
            right = 196;
        }
        Kind::Button(ok) => ink = if !ok { th.panel_dim } else if gone(&r.act) { th.accent } else { th.panel_text },
        Kind::Signal(bars, locked) => {
            icons::signal(c, 214, mid, bars, th.panel_text, mix(th.panel, th.panel_text, 8));
            right = 198;
            if locked {
                icons::draw(c, Icon::Lock, Size::Small, 190, mid, th.panel_dim);
                right = 178;
            }
        }
        Kind::Progress(p) => {
            c.rect(LEFT, mid + 12, 211, 4, mix(th.panel, th.panel_text, 5));
            c.rect(LEFT, mid + 12, ((211.0 * p) as i32).max(4), 4, th.accent);
        }
        Kind::Way(on, parts) => {
            if on {
                tick(c, th, mid as f32 - 5.0);
            }
            right = 202;
            let all = parts.iter().sum::<f32>();
            c.rect(LEFT, y + ROW_H - 9, 211, 5, mix_line(th));
            let mut at = 0.0;
            for (i, m) in parts.iter().enumerate().filter(|_| all > 0.0) {
                let (a, b) = ((at / all * 211.0) as i32, ((at + m) / all * 211.0) as i32);
                c.rect(LEFT + a, y + ROW_H - 9, b - a, 5, WAY_COLORS[i]);
                at += m;
            }
        }
        Kind::Info | Kind::Text | Kind::Gap | Kind::Picture(_) | Kind::Heights | Kind::Code(_) | Kind::Head | Kind::Key(_) | Kind::Pair(..) | Kind::Lap(_) | Kind::Main(_) => {}
    }
    let left = draw_mark(c, th, &r.mark, y, ROW_H, ink);
    let (label, value) = fit_row(f, r, left, right);
    // Room for what is below the name.
    let up = match &r.kind {
        Kind::Two(about) | Kind::Check(_, about) if !about.is_empty() => {
            f.small.draw(c, left, mid + 3, &f.small.fit(about, right.min(214) - left), th.panel_dim);
            8
        }
        Kind::Way(..) => 5,
        _ => 0,
    };
    // Where there is only something to read, that is the value; anywhere else the name says what a tap does.
    let reads = matches!(r.act, Act::None) && matches!(r.kind, Kind::Info | Kind::Progress(_)) && !value.is_empty();
    let (ink, more) = if reads { (th.panel_dim, th.panel_text) } else { (ink, th.panel_dim) };
    f.text.draw(c, left, mid - up - f.text.height / 2, &label, ink);
    if !value.is_empty() {
        f.small.draw_right(c, right, mid - up - f.small.height / 2, &value, more);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{SCREEN_H, SCREEN_W};
    use qrcodegen_no_heap::{Mask, QrCode, QrCodeEcc, Version};

    fn at(address: &str) -> App<'static> {
        let mut a = App::new(vec![], None);
        a.wifi = Wifi::Online("Home".into());
        a.settings.set(Setting::DebugPage, true);
        a.debug_at = Some(address.into());
        a.open_page(Page::Web);
        a
    }
    fn code(a: &App) -> Option<String> {
        a.rows(&Page::Web).into_iter().find_map(|r| if let Kind::Code(c) = r.kind { Some(c) } else { None })
    }

    #[test]
    fn a_camera_reads_the_address_from_the_screen() {
        // The longest address there is.
        const LONG: &str = "https://255.255.255.255/999999";
        for night in [false, true] {
            let a = &mut at(LONG);
            a.settings.set(Setting::Night, night);
            assert_eq!(code(a).as_deref(), Some(LONG));
            let mut px = vec![0x1234; SCREEN_W * SCREEN_H];
            a.draw(&mut Canvas::new(&mut px, SCREEN_W, SCREEN_H), 5000);
            let v = Version::new(3);
            let (mut work, mut out) = (vec![0; v.buffer_len()], vec![0; v.buffer_len()]);
            let q = QrCode::encode_text(LONG, &mut work, &mut out, QrCodeEcc::Medium, v, v, Some(Mask::new(0)), true).unwrap();
            // These two squares name the level. The library's own answer about it forgets that they are stored with a pattern over them.
            assert!(q.size() == CODE_N && [0, 1].map(|x| q.get_module(x, 8)) == [false, true], "a quarter of it may be unreadable");
            let top: i32 = TITLE_H + LIST_TOP + a.rows(&Page::Web).iter().take_while(|r| !matches!(r.kind, Kind::Code(_))).map(height).sum::<i32>();
            assert!(top + CODE_H <= SCREEN_H as i32, "all of it is in view at once");
            // Every point of it, and the free edge around it, which is outside of the squares and so not dark.
            for (x, y) in (0..CODE_H).flat_map(|y| (0..CODE_H).map(move |x| (x, y))) {
                let dark = q.get_module(x.div_euclid(CODE_PX) - 4, y.div_euclid(CODE_PX) - 4);
                let at = (top + y) * SCREEN_W as i32 + (SCREEN_W as i32 - CODE_H) / 2 + x;
                assert_eq!(px[at as usize], if dark { 0 } else { 0xFFFF }, "{x}, {y}");
            }
        }
    }

    #[test]
    fn an_address_too_long_for_the_code_is_there_as_text() {
        let long = format!("https://192.168.1.50/{}", "1".repeat(CODE_MAX));
        assert!(code(&at(&long)).is_none() && at(&long).rows(&Page::Web).iter().any(|r| r.label == "https://192.168.1.50"));
        let a = &mut at("https://192.168.1.50/123456");
        a.debug_at = None;
        assert!(code(a).is_none());
    }
}
