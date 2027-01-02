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
use crate::lang::{num, said, tr};
use crate::nav::{Navigator, State};
use crate::net::{Request, Wifi};
use crate::online::{calendar, square_at, Plan, CREDIT};
use crate::raster::{mix, rgb, Canvas, Color, P};
use crate::roads::Mix;
use crate::saved::place_name;
use crate::search::What;
use crate::regions::{self, Region};
use crate::route::Turn;
use crate::ride::Stage;
use crate::sensors::Address;
use crate::setup::{Action, DataPage, Opt};
use crate::training::Number;
use crate::storage::{RegionFile, SquareState, SINGLE};
use crate::story::day_of;
use crate::theme::Theme;
use crate::ui::App;
use crate::zones::Choice;
use crate::units::span;
use alloc::{boxed::Box, format, string::String, vec, vec::Vec};

mod draw;
mod maps;
mod ride;
mod routes;
mod unit;
#[cfg(test)]
pub use draw::fitted;

/// What more letters are needed for.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum For {
    Messages,
    Screens,
}
impl For {
    /// How many of `letters::FACES` that takes.
    pub fn files(self) -> usize {
        match self {
            For::Messages => 2,
            For::Screens => 1,
        }
    }
}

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
    /// The same for one more stop, and one of the stops.
    AddStop,
    Stop(usize),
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
    /// One that has been saved, its name, and whether to delete it.
    Saved(Pt),
    NamePlace(Pt, Box<Keyboard>),
    DeletePlace(Pt),
    Wifi,
    Password(Box<Keyboard>),
    EndRide,
    DiscardRide,
    /// The rides that are over, and one of them.
    Rides,
    /// What the rides come to, and the longest of them.
    Totals,
    RideFile(String),
    /// The map with all of the way that the page below is about: a ride, a route, one to a place, or the one that is followed.
    WayMap,
    DeleteRide(String),
    Settings,
    /// Options that belong together, and the choices of one.
    Area(usize),
    Choice(Opt),
    /// The highest heart rate, or the threshold power; and typing it.
    Number(Number),
    Enter(Number, Box<Keyboard>),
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
    /// The letters that the program does not have: for messages, or for the screens in Chinese.
    Letters(For),
    /// What it uses, and how long it lasts.
    Battery,
    Developer,
    /// The page for a browser.
    Web,
    About,
    /// The newest release.
    Update,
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
    /// No zones any more.
    DropNumber(Number),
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
    GetLetters(For),
    CheckRelease,
    GetRelease,
    DeleteLetters,
    Astray,
    Look(What, String),
    /// A place, its name, and what it is.
    WayTo(Pt, String, String),
    PickWay(usize),
    StartWay,
    /// The stops, or a new one at once; and what is changed there.
    Stops(bool),
    SkipStop,
    MoveStop(usize),
    DropStop(usize),
    ShowPlace(Pt),
    ForgetPlaces,
    DeletePlace(Pt),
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
    /// A line of a table with a bar, if there is something to compare.
    Share(Option<f32>),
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
    /// A line of the totals: distance, time, climbing and number of rides.
    Sum([String; 4]),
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
    /// What somebody has given a name to: it is the same in all languages.
    pub(crate) fn named(self, name: &str) -> Row {
        Row { label: name.into(), ..self }
    }
    /// The same for what stands on the right.
    pub(crate) fn reads(self, value: &str) -> Row {
        Row { value: value.into(), ..self }
    }
    pub(crate) fn with(mut self, m: Mark) -> Row {
        self.mark = m;
        self
    }
}
pub(crate) fn row(label: &str, value: impl Into<String>, kind: Kind, act: Act) -> Row {
    Row { label: tr(label).into(), value: said(value.into()), kind, act, mark: Mark::None }
}
pub(crate) fn text(s: impl Into<String>) -> Row {
    line(said(s.into()))
}
/// A line that is in the rider's language already.
pub(crate) fn line(label: String) -> Row {
    Row { label, value: String::new(), kind: Kind::Text, act: Act::None, mark: Mark::None }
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
    row(name, "", Kind::Two(said(about)), Act::Open(p))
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

pub(crate) const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

/// A number of bytes, as people say it.
pub fn size(b: u64) -> String {
    match b {
        0..=999_999 => say!("{} KB", b.div_ceil(1000)),
        1_000_000..=99_999_999 => say!("{} MB", num(b as f32 / 1e6, 1)),
        100_000_000..=999_999_999 => say!("{} MB", num(b as f32 / 1e6, 0)),
        _ => say!("{} GB", num(b as f32 / 1e9, 1)),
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
/// A bar between a name and a value: where it begins, and how long it can be.
const BAR: (i32, i32) = (104, 70);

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

pub(crate) fn height(r: &Row) -> i32 {
    match r.kind {
        Kind::Text => TEXT_H,
        Kind::Gap => 6,
        Kind::Picture(h) => h,
        Kind::Heights => HEIGHTS_H,
        Kind::Code(_) => CODE_H,
        Kind::Key(_) | Kind::Lap(_) | Kind::Share(_) => 24,
        Kind::Sum(_) => 28,
        Kind::Head => HEAD_H,
        Kind::Main(_) => MAIN_H,
        _ => ROW_H,
    }
}

impl Page {
    pub(crate) fn keyboard(&mut self) -> Option<&mut Keyboard> {
        match self {
            Page::Name(k) | Page::Password(k) | Page::Find(k) | Page::RenameRoute(_, k) | Page::NamePlace(_, k) | Page::Enter(_, k) => Some(k),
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
        let region = |id: &String| {
            let known = self.regions.iter().find(|r| r.id == *id).map(|r| &r.name);
            let saved = self.storage.iter().flat_map(|s| &s.regions).find(|r| r.id == *id).map(|r| &r.name);
            known.or(saved).map_or(String::new(), |n| tr(n).into())
        };
        let name = match p {
            Page::Menu => "Menu",
            Page::Tools => "Tools",
            Page::Browse => "Browse map",
            Page::Ride => "This ride",
            Page::Route => "Navigation",
            Page::Turns => "Turns",
            Page::WhereTo | Page::Find(_) => "Where to?",
            Page::AddStop => "Add stop",
            Page::Stop(i) => return self.goals.choice.as_ref().and_then(|c| c.places().into_iter().nth(*i)).map_or(String::new(), |p| place_name(&p.1).into()),
            Page::Nearby => "Nearby",
            Page::Found => return self.goals.hunt.as_ref().map_or(String::new(), |h| place_name(&h.label).into()),
            Page::Plan => {
                let several = |c: &crate::goals::Choice| Some(c.parts.more.len()).filter(|n| *n > 0).map(|n| say!("{} stops", n + 1));
                return self.goals.choice.as_ref().map_or(String::new(), |c| several(c).unwrap_or_else(|| place_name(&c.name).into()));
            }
            Page::Routes => "Routes",
            Page::RouteFile(_) => "Route",
            Page::Maps => "Maps",
            Page::AddMaps => "Add maps",
            Page::AllMaps => "Single maps",
            Page::Regions(p) if p.is_empty() => "Continents",
            Page::Regions(id) | Page::Region(id) | Page::RegionMore(id) | Page::Whole(id) => return region(id),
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
            Page::Saved(_) => "Saved place",
            Page::DeletePlace(_) => "Delete place?",
            Page::Wifi | Page::Password(_) => "Wi-Fi",
            Page::EndRide => "Finish ride",
            Page::DiscardRide => "Discard ride?",
            Page::Rides => "Rides",
            Page::Totals => "Totals",
            Page::RideFile(_) => "Ride",
            Page::WayMap => "Map",
            Page::DeleteRide(_) => "Delete ride?",
            Page::DeleteProfile => "Delete profile?",
            Page::Settings => "Settings",
            Page::Area(i) => crate::arrange::AREAS.get(*i).map_or("", |a| a.name),
            Page::Choice(o) => o.name(),
            Page::Number(n) | Page::Enter(n, _) => n.name(),
            Page::Zones => "Time zone",
            Page::Profiles => "Profiles",
            Page::NewProfile => "New profile",
            Page::Name(_) | Page::RenameRoute(..) | Page::NamePlace(..) => "Name",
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
            Page::PickAction(slot) => crate::setup::slot_name(crate::setup::SLOTS.get(*slot).copied().unwrap_or_default()),
            Page::StartOver => "Start over?",
            Page::Sensors => "Sensors",
            Page::Phone => "Phone",
            Page::ForgetPhone => "Forget iPhone?",
            Page::PairPhone => "Pair iPhone",
            Page::Music => "Music",
            Page::Letters(For::Messages) => "More letters",
            Page::Letters(For::Screens) => "Chinese",
            Page::Sensor(a) => return self.sensors.known.iter().find(|s| s.addr == *a).map_or(String::new(), |s| crate::sensors::name_of(&s.name)),
            Page::Battery => "Battery",
            Page::Developer => "Developer",
            Page::Web => "Web page",
            Page::About => "About",
            Page::Update => "Update",
        };
        tr(name).into()
    }

    pub fn wifi_text(&self) -> String {
        match &self.wifi {
            Wifi::Off => tr("Off").into(),
            Wifi::Scanning => tr("Searching…").into(),
            Wifi::Idle => tr("Not connected").into(),
            Wifi::Joining(n) => say!("Joining {}…", n),
            Wifi::Online(n) => n.clone(),
            Wifi::Failed(_) if self.again.is_some() => tr("Trying again").into(),
            Wifi::Failed(_) => tr("Failed").into(),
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
            Some(Page::Update) if self.wifi_ready() => self.check_release(),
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
        match p {
            Page::Menu => self.menu_rows(),
            Page::Tools => self.tool_rows(),
            Page::Browse | Page::WayMap => vec![],
            Page::Ride => self.this_ride_page(),
            Page::EndRide => self.end_ride_page(),
            Page::DiscardRide => self.discard_ride_page(),
            Page::Rides => self.rides_page(),
            Page::Totals => self.totals_page(),
            Page::RideFile(name) => self.ride_file_page(name),
            Page::DeleteRide(name) => self.delete_ride_page(name),
            Page::Route => self.navigation_page(),
            Page::Turns => self.turns_page(),
            Page::Routes => self.routes_page(),
            Page::RouteFile(name) => self.route_file_page(name),
            Page::DeleteRoute(name) => self.delete_route_page(name),
            Page::Maps => self.maps_page(),
            Page::AddMaps => self.add_maps_page(),
            Page::RouteMaps => self.route_maps_page(),
            Page::Regions(parent) => self.regions_page(parent),
            // Drawn as a map, once its outline is here.
            Page::Region(id) => self.region_page(id),
            Page::RegionMore(id) => self.region_more_page(id),
            Page::PickRegions(of) => self.pick_regions_page(of),
            Page::DeleteRegions(ids) => self.delete_regions_page(ids),
            Page::Whole(id) => self.whole_region_page(id),
            Page::Square(s) => self.square_page(*s),
            Page::DeleteSquare(s) => self.delete_square_page(*s),
            Page::AllMaps => self.single_maps_page(),
            Page::Map(name) => self.map_file_page(name),
            Page::DeleteMap(name) => self.delete_map_page(name),
            Page::Storage => self.storage_page(),
            Page::Cable => self.cable_page(),
            Page::StockMaps => self.stock_maps_page(),
            Page::DeleteStockMap(name) => self.delete_stock_map_page(name),
            Page::Download => self.download_page(),
            Page::Place(p) => self.place_page(*p),
            Page::Saved(_) | Page::DeletePlace(_) => self.saved_rows(p),
            Page::Wifi => self.wifi_page(),
            Page::Password(_) | Page::Name(_) | Page::RenameRoute(..) | Page::NamePlace(..) | Page::Enter(..) | Page::Find(_) | Page::Arrange(_) => vec![],
            Page::WhereTo | Page::AddStop | Page::Nearby | Page::Found | Page::Plan => self.goal_rows(p),
            Page::Stop(i) => self.stop_rows(*i),
            Page::Sensors | Page::Sensor(_) => self.sensor_rows(p),
            Page::Phone | Page::PairPhone | Page::ForgetPhone => self.phone_rows(p),
            Page::Music => self.music_rows(),
            Page::Letters(what) => self.letter_rows(*what),
            Page::Battery => self.battery_rows(),
            Page::Developer if crate::dev::ENABLED => self.developer_page(),
            Page::Developer => vec![],
            Page::Web => self.web_page(),
            Page::About => self.about_page(),
            Page::Update => self.update_page(),
            _ => self.arrange_rows(p),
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
            let hit = self.rows(&Page::Menu).into_iter().enumerate().find(|(i, _)| inside(self.place_at_home(*i)));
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
            let b = self.place_at_home(i);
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
        // Most are after the latest ride, and not after the totals above it.
        let fresh = o.selected.is_none() && by > 0;
        let actionable = |r: &Row| can_be_done(r) && !(fresh && matches!(r.act, Act::Open(Page::Totals)));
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
            actionable(r) || end || (limit > 0.0 && gap >= 320 - TITLE_H - 2 * ROW_H && matches!(r.kind, Kind::Info | Kind::Text | Kind::Key(_) | Kind::Share(_) | Kind::Pair(..) | Kind::Lap(_)))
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
    /// After a pause the page stays: finishing is what may come next, and with the buttons it is marked already.
    fn offer_finish(&mut self) {
        let Some(o) = self.pages.last().filter(|o| o.selected.is_some()) else { return };
        let finish = self.rows(&o.page).iter().position(|r| matches!(r.act, Act::Open(Page::EndRide)));
        if let (Some(i), Some(o)) = (finish, self.pages.last_mut()) {
            o.selected = Some(i);
        }
    }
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
                    Page::Wifi | Page::Square(_) | Page::Update => true,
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
            Act::RideAgain(n) => {
                self.send(Request::RideAgain(n));
                self.say("Creating route…", now);
                self.back(true);
            }
            Act::Do(a) => {
                self.act(a, now);
                if a == Action::Pause && self.ride.stage == Stage::Paused {
                    self.offer_finish();
                } else {
                    self.back(true);
                }
            }
            Act::Back => self.back(false),
            other => self.perform_route(other, now),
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
}

const FOR_GOOD: &str = "This cannot be undone.";

fn can_be_done(r: &Row) -> bool {
    !matches!(r.act, Act::None) && !matches!(r.kind, Kind::Button(false) | Kind::Main(false))
}
