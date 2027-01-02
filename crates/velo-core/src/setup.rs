//! What the rider can arrange: ride profiles with their own pages and options, what the buttons do, and the
//! options of the unit itself. This is all of it, so it can be saved, sent to a computer and brought back in one
//! piece. Nothing secret is in here. Few options on purpose: what nearly everybody would leave alone is decided
//! in the code.
use crate::bytes::{crc32, put_string, Reader};
use crate::cells::Cells;
use crate::dev::Settings;
use crate::figures::{Figure, Group};
use crate::lang::{sense, tr};
use crate::training::Numbers;
use alloc::{string::String, vec, vec::Vec};

pub const MAX_PROFILES: usize = 6;
pub const MAX_PAGES: usize = 8;
/// Bytes of a name: it has to fit a line on the screen.
pub const MAX_NAME: usize = 16;

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct DataPage {
    pub on: bool,
    pub cells: Cells,
}
impl DataPage {
    pub fn new(cells: Cells) -> Self {
        Self { on: true, cells }
    }
    pub fn has(&self, f: Figure) -> bool {
        self.cells.find(f).is_some()
    }
    /// How it is called in lists: by what takes the most room, or by how many figures there are.
    pub fn title(&self) -> String {
        let view = self.cells.all().iter().filter(|c| c.shows.is_view()).max_by_key(|c| c.w * c.h);
        match (view, self.cells.all()) {
            (Some(v), _) => tr(v.shows.name()).into(),
            (_, [one]) => tr(one.shows.name()).into(),
            (_, all) => say!("{} figures", all.len()),
        }
    }
}

/// Pages one can add, with what they start with.
pub const PAGE_IDEAS: [&str; 9] = ["Figures", "Map", "Map with figures", "Climb", "Route profile", "Laps", "Heart and power", "Graphs", "Music"];
pub fn page_idea(i: usize) -> DataPage {
    use Figure::*;
    DataPage::new(match i {
        1 => map_page(&[Speed, ToTurn, ToGo]),
        2 => Cells::rows(&[(3, &[Map]), (2, &[Speed, Distance]), (1, &[Time, Grade, Climbed])]),
        3 => Cells::rows(&[(1, &[TopDistance, TopHeight]), (1, &[Grade, TopGrade]), (4, &[ClimbView])]),
        4 => Cells::rows(&[(1, &[ToGo, ClimbLeft]), (1, &[Arrival, TimeToGo]), (4, &[RouteView])]),
        5 => Cells::rows(&[(1, &[LapTime, LapSpeed]), (1, &[LapDistance, LapClimbed]), (4, &[LapList])]),
        6 => Cells::rows(&[(2, &[Heart]), (2, &[Power, Cadence]), (2, &[HeartGraph])]),
        7 => Cells::rows(&[(2, &[SpeedGraph]), (2, &[HeightGraph]), (2, &[Speed, Altitude])]),
        8 => Cells::rows(&[(1, &[Speed, Distance]), (1, &[Time, Clock]), (4, &[MusicView])]),
        _ => Cells::rows(&[(2, &[Speed]), (2, &[Distance, Time]), (2, &[Average, Climbed])]),
    })
}
/// Figures above a map, with the heights ahead below it.
fn map_page(f: &[Figure]) -> Cells {
    Cells::rows(&[(1, f), (4, &[Figure::Map]), (1, &[Figure::RouteGraph])])
}

macro_rules! options {
    ($($id:ident $mine:ident $usual:literal $name:literal [$($c:literal),+] $help:literal;)+) => {
        /// The options with a few choices each. The number is what is saved: new ones go at the end.
        #[derive(Clone, Copy, PartialEq, Eq, Debug)]
        #[repr(u8)]
        pub enum Opt { $($id),+ }
        impl Opt {
            pub const ALL: &'static [Opt] = &[$(Opt::$id),+];
            const FACTS: &'static [Facts] = &[$(Facts { name: $name, choices: &[$($c),+], usual: $usual, mine: options!(@ $mine), help: $help }),+];
        }
    };
    (@ profile) => { true };
    (@ unit) => { false };
}
struct Facts {
    name: &'static str,
    choices: &'static [&'static str],
    usual: u8,
    /// Whether every profile has its own.
    mine: bool,
    help: &'static str,
}
options! {
    Colours unit 0 "Theme" ["Light", "Dark", "Sunset to sunrise"] "GPS sets local sunrise and sunset times.";
    Units unit 0 "Units" ["Metric", "Imperial"] "Use kilometres and metres, or miles and feet.";
    Hours unit 0 "Clock" ["24 hours", "12 hours"] "";
    Sleep unit 0 "Auto power-off" ["Never", "After 30 min", "After 1 hour"] "Turns off when idle. Stays on while charging.";
    Record unit 0 "Ride start" ["Manual", "Automatic"] "Manual waits for Start. Automatic records when you move.";
    AutoLap profile 0 "Auto lap" ["Off", "Every km", "Every 5 km", "Every 10 km", "At each climb"] "You can also press New lap in the control centre.";
    Remind profile 0 "Fuel reminder" ["Off", "Every 15 min", "Every 20 min", "Every 30 min"] "Eat and drink reminders use moving time.";
    AutoPause profile 2 "Auto-pause" ["Off", "Below 2 km/h", "Below 3 km/h", "Below 4 km/h", "Below 5 km/h"] "Pauses time and distance below this speed. Use a lower speed for steep climbs.";
    Reroute profile 0 "Off course" ["Automatic", "Alert only"] "Alert only keeps the planned route. To change it, open Navigation.";
    Language unit 0 "Language" ["English", "Deutsch", "Français", "Italiano", "Chinese"] "The names you give stay as they are.";
}
impl Opt {
    fn facts(self) -> &'static Facts {
        &Self::FACTS[self as usize]
    }
    pub fn name(self) -> &'static str {
        self.facts().name
    }
    pub fn choices(self) -> &'static [&'static str] {
        self.facts().choices
    }
    pub fn help(self) -> &'static str {
        self.facts().help
    }
    pub fn mine(self) -> bool {
        self.facts().mine
    }
}

const OPTS: usize = Opt::ALL.len();
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Options([u8; OPTS]);
impl Default for Options {
    fn default() -> Self {
        let mut o = [0; OPTS];
        (0..OPTS).for_each(|i| o[i] = Opt::FACTS[i].usual);
        Self(o)
    }
}
impl Options {
    pub fn get(&self, o: Opt) -> u8 {
        self.0[o as usize]
    }
    pub fn set(&mut self, o: Opt, v: u8) {
        if (v as usize) < o.choices().len() {
            self.0[o as usize] = v;
        }
    }
    fn encode(&self, out: &mut Vec<u8>) {
        // As the first release has written it, unless there is more to say.
        let n = if self.get(Opt::Language) == 0 { Opt::Language as usize } else { OPTS };
        out.push(n as u8);
        out.extend_from_slice(&self.0[..n]);
    }
    /// Missing or invalid options keep their default values.
    fn decode(r: &mut Reader) -> Option<Self> {
        let n = r.u8()? as usize;
        let mut o = Self::default();
        for (&value, option) in r.take(n)?.iter().zip(Opt::ALL) {
            o.set(*option, value);
        }
        Some(o)
    }
}

/// What a button or a tile can do. The number is what is saved: new ones go at the end.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
pub enum Action {
    Nothing,
    NextPage,
    LastPage,
    Closer,
    Farther,
    Menu,
    Control,
    Lap,
    Pause,
    Lock,
    Night,
    NorthUp,
    MapPage,
    WholeRoute,
    Mark,
    Home,
    Wifi,
    Finish,
    /// Do not disturb, for the iPhone.
    Quiet,
    /// The page with the music on it; and what is wanted most often without looking.
    Music,
    PlayMusic,
    NextTrack,
}
impl Action {
    pub const ALL: [Action; 22] = {
        use Action::*;
        [Nothing, NextPage, LastPage, Closer, Farther, Menu, Control, Lap, Pause, Lock, Night, NorthUp, MapPage, WholeRoute, Mark, Home, Wifi, Finish, Quiet, Music, PlayMusic, NextTrack]
    };
    pub fn name(self) -> &'static str {
        match self {
            Action::Nothing => "Nothing",
            Action::NextPage => "Next page",
            Action::LastPage => "Previous page",
            Action::Closer => "Zoom in",
            Action::Farther => "Zoom out",
            Action::Menu => "Menu",
            Action::Control => "Control centre",
            Action::Lap => "New lap",
            Action::Pause => "Start / pause",
            Action::Lock => "Touch lock",
            Action::Night => "Toggle theme",
            Action::NorthUp => "Map orientation",
            Action::MapPage => "Toggle map",
            Action::WholeRoute => "Whole route",
            Action::Mark => "Mark location",
            Action::Home => "Back to start",
            Action::Wifi => "Toggle Wi-Fi",
            Action::Finish => "Finish and save",
            Action::Quiet => "Do not disturb",
            Action::Music => "Music",
            Action::PlayMusic => "Play / pause music",
            Action::NextTrack => "Next track",
        }
    }
    fn from(b: u8) -> Option<Action> {
        Self::ALL.get(b as usize).copied()
    }
}

/// How a button is pressed. Holding the power button always switches off, so that one cannot be changed.
pub const SLOTS: [&str; 5] = ["Left", "Left held", "Right", "Right held", "Power"];
pub type Keys = [Action; 5];
pub const KEY_SETS: [(&str, &str); 3] = [
    ("Standard", "Left zooms, right changes page. Power opens controls."),
    ("Pages", "Left and right change pages. Power starts a lap."),
    ("Laps", "Left starts a lap, right changes page. Power starts or pauses."),
];
pub fn key_set(i: usize) -> Keys {
    use Action::*;
    match i {
        1 => [LastPage, Menu, NextPage, Lock, Lap],
        2 => [Lap, Menu, NextPage, Lock, Pause],
        _ => [Closer, Menu, NextPage, Lock, Control],
    }
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Profile {
    pub name: String,
    /// The switches of `dev::Setting` that belong to a profile.
    pub switches: u32,
    pub options: Options,
    /// At least one of them is a map that is on.
    pub pages: Vec<DataPage>,
}

impl Profile {
    /// Gives these a place on the pages one rides with: those with the map, and those with nothing but figures.
    pub fn show(&mut self, f: &[Figure]) -> bool {
        let plain = |p: &DataPage| p.cells.all().iter().all(|c| !matches!(c.shows.group(), Group::Views | Group::Graphs));
        let mut any = false;
        for p in self.pages.iter_mut().filter(|p| p.has(Figure::Map) || plain(p)) {
            any |= p.cells.add_row(f);
        }
        any
    }
}

/// What to call a profile on the screen: only the names of these are ours.
pub fn profile_name(n: &str) -> &str {
    if PROFILE_IDEAS.iter().any(|p| p.0 == n) { sense(n, "profile") } else { n }
}
/// Two have the name of a turn, and the third that of what a sensor measures.
pub fn slot_name(n: &str) -> &str {
    sense(n, "button")
}
pub const PROFILE_IDEAS: [(&str, &str); 4] = [
    ("Road", "The map, five figures, climbs."),
    ("Gravel", "More of the small ways on the map."),
    ("Commute", "Arrival and time of day, a simple map, paved roads."),
    ("Training", "Laps of 5 km first."),
];
pub fn profile_idea(i: usize) -> Profile {
    use crate::dev::Setting;
    use Figure::*;
    let mut s = Settings::default();
    let mut o = Options::default();
    let map = |f: &[Figure]| DataPage::new(map_page(f));
    let off = |mut p: DataPage| {
        p.on = false;
        p
    };
    let five = |f: [Figure; 5]| DataPage::new(Cells::rows(&[(2, &f[..1]), (2, &f[1..3]), (2, &f[3..])]));
    let (climb, route, laps) = (page_idea(3), page_idea(4), page_idea(5));
    let usual = [Speed, ToTurn, ToGo];
    let pages = match i {
        1 => {
            s.set(Setting::Paths, true);
            vec![map(&usual), five([Speed, Distance, Grade, Climbed, Time]), climb, route, off(laps)]
        }
        2 => {
            s.set(Setting::Paved, true);
            [Setting::Food, Setting::BikeShops].into_iter().for_each(|l| s.set(l, false));
            vec![map(&[Speed, Clock, Arrival]), DataPage::new(Cells::rows(&[(3, &[Clock]), (3, &[Speed, Distance])]))]
        }
        3 => {
            o.set(Opt::AutoLap, 2);
            vec![five([LapTime, LapSpeed, LapDistance, LastLapTime, Average]), page_idea(6), laps, map(&[Speed, LapTime, LapSpeed]), off(climb)]
        }
        _ => vec![map(&usual), five([Speed, Distance, ToGo, Grade, Climbed]), climb, route, off(laps)],
    };
    Profile { name: PROFILE_IDEAS[i.min(PROFILE_IDEAS.len() - 1)].0.into(), switches: s.profile(), options: o, pages }
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Setup {
    /// Never empty.
    pub profiles: Vec<Profile>,
    pub used: usize,
    pub options: Options,
    pub keys: Keys,
    pub numbers: Numbers,
}
impl Default for Setup {
    fn default() -> Self {
        Self { profiles: vec![profile_idea(0), profile_idea(1), profile_idea(2)], used: 0, options: Options::default(), keys: key_set(0), numbers: Numbers::default() }
    }
}

impl Setup {
    pub fn profile(&self) -> &Profile {
        &self.profiles[self.used]
    }
    pub fn profile_mut(&mut self) -> &mut Profile {
        &mut self.profiles[self.used]
    }
    /// Puts right what must hold whatever was saved or sent: a profile, a map in it, a way into the menu.
    fn mend(mut self) -> Self {
        self.profiles.truncate(MAX_PROFILES);
        if self.profiles.is_empty() {
            self.profiles.push(profile_idea(0));
        }
        self.used = self.used.min(self.profiles.len() - 1);
        for p in &mut self.profiles {
            p.pages.truncate(MAX_PAGES);
            p.mend();
            if p.name.trim().is_empty() {
                p.name = "Profile".into();
            }
        }
        self
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut o = Vec::with_capacity(1024);
        o.push(self.used as u8);
        self.options.encode(&mut o);
        o.extend(self.keys.iter().map(|a| *a as u8));
        o.push(self.profiles.len() as u8);
        for p in &self.profiles {
            put_string(&mut o, &p.name);
            o.extend_from_slice(&p.switches.to_le_bytes());
            p.options.encode(&mut o);
            o.push(p.pages.len() as u8);
            for g in &p.pages {
                o.push(g.on as u8);
                g.cells.encode(&mut o);
            }
        }
        // Older versions stop reading before this.
        self.numbers.encode(&mut o);
        o
    }
    pub fn decode(d: &[u8]) -> Option<Setup> {
        let mut r = Reader::new(d);
        let used = r.u8()? as usize;
        let options = Options::decode(&mut r)?;
        let mut keys = key_set(0);
        for k in &mut keys {
            *k = Action::from(r.u8()?).unwrap_or(Action::Nothing);
        }
        let mut profiles = Vec::new();
        for _ in 0..r.u8()? {
            let name = cut(r.string()?);
            let switches = r.u32()?;
            let options = Options::decode(&mut r)?;
            let mut pages = Vec::new();
            for _ in 0..r.u8()? {
                let on = r.u8()? & 1 != 0;
                pages.extend(Cells::decode(&mut r)?.map(|cells| DataPage { on, cells }));
            }
            profiles.push(Profile { name, switches, options, pages });
        }
        Some(Setup { profiles, used, options, keys, numbers: Numbers::decode(&mut r) }.mend())
    }

    /// As a file, to keep on a computer or to pass on.
    pub fn to_file(&self) -> Vec<u8> {
        let mut o = Vec::from(*b"VSET\x05");
        o.extend(self.encode());
        let c = crc32(&o);
        o.extend_from_slice(&c.to_le_bytes());
        o
    }
    pub fn from_file(d: &[u8]) -> Option<Setup> {
        let (body, sum) = d.split_at_checked(d.len().checked_sub(4)?)?;
        let good = crc32(body).to_le_bytes() == *sum;
        let (kind, rest) = body.split_at_checked(5).filter(|_| good)?;
        if kind != b"VSET\x05" {
            return None;
        }
        Self::decode(rest)
    }
}

impl Profile {
    /// One map page stays, whatever happens: without it one could not find the way.
    pub fn mend(&mut self) {
        if !self.pages.iter().any(|p| p.has(Figure::Map)) {
            self.pages.insert(0, page_idea(1));
            self.pages.truncate(MAX_PAGES);
        }
        if !self.pages.iter().any(|p| p.on && p.has(Figure::Map)) {
            if let Some(p) = self.pages.iter_mut().find(|p| p.has(Figure::Map)) {
                p.on = true;
            }
        }
    }
    /// Whether this page may go, be switched off or lose its map.
    pub fn spare(&self, i: usize) -> bool {
        self.pages.iter().enumerate().any(|(j, p)| j != i && p.on && p.has(Figure::Map))
    }
}

/// A name no longer than fits.
pub fn cut(s: &str) -> String {
    let s = s.trim();
    let mut n = s.len().min(MAX_NAME);
    while !s.is_char_boundary(n) {
        n -= 1;
    }
    s[..n].trim().into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::training::Number;

    #[test]
    fn the_largest_setup_fits_and_comes_back() {
        let mut s = Setup { profiles: (0..MAX_PROFILES).map(profile_idea).collect(), ..Setup::default() };
        for p in &mut s.profiles {
            p.name = "Sixteen letters.".into();
            while p.pages.len() < MAX_PAGES {
                p.pages.push(page_idea(p.pages.len()));
            }
        }
        s.options.set(Opt::Colours, 2);
        s.profiles[2].options.set(Opt::AutoLap, 4);
        s.profiles[2].options.set(Opt::Reroute, 1);
        s.used = 2;
        s.keys = key_set(2);
        s.numbers.set(Number::Heart, Some(187));
        let b = s.encode();
        // It shares one block of 4096 bytes with the network and the rest.
        assert!(b.len() < 3000, "{}", b.len());
        assert_eq!(Setup::decode(&b), Some(s.clone()));
        let f = s.to_file();
        assert_eq!(Setup::from_file(&f), Some(s));
        assert_eq!(Setup::from_file(&f[..f.len() - 1]), None);
        assert_eq!(Setup::from_file(b""), None);
        for n in 0..b.len() {
            let _ = Setup::decode(&b[..n]);
        }
        // From a version that did not know the last five bytes; and with numbers that nobody can have.
        let old = Setup::decode(&b[..b.len() - 5]).unwrap();
        assert!(old.numbers == Numbers::default() && old.profiles == Setup::decode(&b).unwrap().profiles);
        let mut odd = b.clone();
        odd[b.len() - 4..].copy_from_slice(&[0xff; 4]);
        assert_eq!(Setup::decode(&odd).unwrap().numbers, Numbers::default());
    }

    #[test]
    fn whatever_is_saved_there_is_a_map_and_a_profile() {
        let s = Setup { profiles: vec![Profile { name: String::new(), pages: vec![page_idea(0)], ..profile_idea(0) }], used: 7, ..Setup::default() };
        let s = Setup::decode(&s.encode()).unwrap();
        assert_eq!((s.used, s.profiles[0].pages.len()), (0, 2));
        assert!(s.profiles[0].pages[0].has(Figure::Map) && !s.profiles[0].spare(0) && s.profiles[0].spare(1));
        // Every byte wrong in turn: never a crash, always something usable.
        let b = Setup::default().encode();
        for i in 0..b.len() {
            for v in [0, 1, 77, 255] {
                let mut c = b.clone();
                c[i] = v;
                if let Some(s) = Setup::decode(&c) {
                    assert!(s.used < s.profiles.len());
                    for p in &s.profiles {
                        assert!(p.pages.iter().any(|g| g.has(Figure::Map) && g.on) && p.pages.len() <= MAX_PAGES);
                    }
                }
            }
        }
    }

    #[test]
    fn options_and_names() {
        for i in 0..PAGE_IDEAS.len() {
            assert!(!page_idea(i).title().is_empty());
        }
        assert_eq!((page_idea(0).title(), page_idea(2).title()), ("5 figures".into(), "Map".into()));
        for o in Opt::ALL {
            assert!((o.facts().usual as usize) < o.choices().len() && o.choices().len() > 1);
        }
        assert_eq!((cut("  Übungsfahrt am Berg"), cut("ééééééééé")), ("Übungsfahrt am".into(), "éééééééé".into()));
    }
}
