//! What the screens and the network side say to each other, and the settings that are kept.
use crate::fit::Story;
use crate::bytes::{crc32, put_string, Reader};
use crate::geo::Pt;
use crate::log::Unfinished;
use crate::online::Plan;
use crate::phone::Known;
use crate::regions::{Outline, Region};
use crate::roads::{Goal, Rider};
use crate::goals::LATELY;
use crate::search::{Found, What};
use crate::route::Route;
use crate::sensors::{self, Sensor};
use crate::setup::Setup;
use crate::storage::Storage;
use alloc::{boxed::Box, string::String, vec::Vec};

/// A password. It cannot be printed by accident: `{:?}` shows only that there is one.
#[derive(Clone, PartialEq, Eq, Default)]
pub struct Secret(pub String);
impl core::fmt::Debug for Secret {
    fn fmt(&self, f: &mut core::fmt::Formatter) -> core::fmt::Result {
        f.write_str(if self.0.is_empty() { "no password" } else { "(hidden)" })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Network {
    pub name: String,
    /// Signal, 1 to 4.
    pub bars: u8,
    pub locked: bool,
}

/// The UI owns the request until the rider leaves or chooses another route.
/// The worker only holds a weak reference, even while the job is queued.
#[derive(Clone, Debug, Default)]
pub struct WayTicket(Option<alloc::sync::Weak<()>>);

impl WayTicket {
    pub(crate) fn new(owner: &alloc::sync::Arc<()>) -> Self {
        Self(Some(alloc::sync::Arc::downgrade(owner)))
    }

    pub fn wanted(&self) -> bool {
        self.0.as_ref().is_none_or(|w| w.strong_count() > 0)
    }
}

impl PartialEq for WayTicket {
    fn eq(&self, other: &Self) -> bool {
        match (&self.0, &other.0) {
            (Some(a), Some(b)) => a.ptr_eq(b),
            _ => self.0.is_none() && other.0.is_none(),
        }
    }
}

/// Things only the hardware can do.
#[derive(Clone, Debug, PartialEq)]
pub enum Request {
    SwitchOff,
    /// So many beeps: one says that something comes, two that it is time to act.
    Play(crate::sound::Sound),
    /// Switch the radio on and look for networks.
    Scan,
    Join(String, Secret),
    WifiOff,
    Download(Box<Plan>),
    StopDownload,
    /// Look at the storage chip and report with `NetEvent::Storage`.
    LookAtStorage,
    DeleteMaps(Vec<String>),
    /// The maps on the storage chip have changed: open them again.
    OpenMaps,
    DeleteRoute(String),
    /// From one name to another.
    RenameRoute(String, String),
    /// Save a place under this name, or give it another one; without a name it is deleted. Answers with `NetEvent::Places`.
    KeepPlace(Pt, Option<String>),
    /// Read a route from the storage chip; the answer is `NetEvent::Route`. A "<" before the name: backwards.
    OpenRoute(String),
    /// The list of countries and regions; the outline of one; and taking one off our list.
    Regions,
    Outline(Region),
    ForgetRegion(String),
    /// All maps that only these need, with the regions that lie in them, and they themselves. See `Storage::only_of`.
    DeleteRegions(Vec<String>),
    /// The heights of all squares that have a map but no heights.
    Heights,
    /// What is missing of a country or region in one go; or, for an update, what is here but older than what the server has.
    Whole { id: String, update: bool },
    /// How much that would be: answers with `NetEvent::WholeSize`.
    WholeSize(String),
    /// Look for a way over the roads. The number comes back with the answer.
    FindWay(u32, Rider, Goal, WayTicket),
    /// The right time, for a receiver that does not have it yet.
    TellTime(u32),
    /// Look on the maps for a place, starting from here. Answers with `NetEvent::Found`, better and better.
    Search(u32, Pt, What),
    /// One of the stock firmware's maps.
    DeleteStockMap(String),
    /// Lines for the log of the ride (see `log`).
    Log(Vec<u8>),
    /// Whether to keep the ride, and the offset from UTC in seconds at the start, for its name.
    EndRide { keep: bool, ahead: i32 },
    /// A line for the file about the battery (see `power`).
    Battery(String),
    /// Whether a ride was going on before the restart. Always answered: nothing is recorded before that.
    Unfinished,
    DeleteRide(String),
    /// Make a route of a ride and open it.
    RideAgain(String),
    /// Copy the rides that the stock firmware has recorded.
    TakeRides(i32),
    /// Which time zone this place is in.
    Zone(Pt),
    /// All about a ride: its way, its heights, its figures.
    Story(String),
    /// Add the roads of one more ride to those on the map. Answers with `NetEvent::Ridden`.
    Ridden,
    /// They have changed: open them again.
    OpenRidden,
    /// The same for a route, without riding it. Answers with `NetEvent::Story` as well.
    LookAtRoute(String),
    /// The demo begins: its route is shown instead of the rider's own.
    Demo,
    /// Start anew as a USB drive; and whether the computer may change files.
    Drive(bool),
    Save(Box<Config>),
    /// Open the web page with this code, or close it. Code 0 asks for a new one.
    WebPage(Option<u32>),
    /// Whether the iPhone shows the same number, for the Bluetooth radio.
    PhoneAnswer(bool),
    /// Answer this call, or decline it.
    PhoneCall { uid: u32, answer: bool },
    /// Press this key of its music.
    PhoneKey(crate::music::Key),
    /// Draw these letters, which the program does not have. Answers with `NetEvent::Letters`.
    Letters(crate::letters::Signs),
    /// Fetch the first so many of the files that have them (see `letters::FACES`); and delete them.
    GetLetters(usize),
    DeleteLetters,
    /// Get the Chinese characters of the screens. Answers with `NetEvent::Hanzi`.
    Hanzi,
    /// Ask which release is the newest. Answers with `NetEvent::Release`.
    Release,
    /// Fetch its files, and install them without another question.
    GetRelease(Box<crate::release::Release>),
}

/// Why joining failed, if it was the password.
pub const REFUSED: &str = "The password is not accepted";

#[derive(Clone, Debug, PartialEq)]
pub enum NetEvent {
    /// The time zone at the place that was asked for.
    Zone(u8),
    Networks(Vec<Network>),
    Online { name: String },
    /// Not connected, and why.
    Failed(String),
    Progress { done: usize, total: usize, bytes: usize },
    /// The same for all of a region.
    Whole(Whole),
    /// What a computer is sending: kilobytes so far, and all. `None` when it has stopped.
    Arriving(Option<(u32, u32)>),
    /// How many bytes would have to be fetched for all of a region, or why that is not known.
    WholeSize(String, Result<u64, String>),
    /// The download is over: the name of the new map, or what went wrong.
    Finished(Result<String, String>),
    /// A line for the rider.
    Say(String),
    /// `None` if the chip does not work.
    Storage(Option<Storage>),
    Letters(crate::letters::Drawn),
    /// `None` without the file that they are drawn from.
    Hanzi(Option<crate::hanzi::Hanzi>),
    Route(String, Result<Box<Route>, String>),
    /// The demo's route, if it is on the chip.
    Demo(Option<Box<Route>>),
    Story(String, Result<Box<Story>, String>),
    /// How many rides are still to be added, and whether there are new roads.
    Ridden { left: usize, new: bool },
    Regions(Result<Vec<Region>, String>),
    Unfinished(Option<Box<Unfinished>>),
    Outline(Result<Box<Outline>, String>),
    /// Optional missing map square, immediately before the answer with this id.
    MapGap(u32, (u32, u32)),
    Way(u32, Result<Box<Route>, String>),
    /// What was found so far, and whether that is all.
    Found(u32, Vec<Found>, bool),
    /// The search ended early for want of memory.
    Cramped(u32),
    /// The saved places, after one of them has changed.
    Places(Vec<crate::saved::Place>),
    /// A route has got a new name: from, to.
    Renamed(String, String),
    /// The address of the web page, or `None` when it has stopped.
    WebPage(Option<String>),
    /// The newest release for this build.
    Release(Result<Box<crate::release::Release>, String>),
    /// An update is arriving (percent) or being written (100).
    Update(Option<u8>),
}

/// How the download of all of a region is going.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Whole {
    pub id: String,
    /// The part that is being fetched, if there are several, and which one it is of how many.
    pub name: String,
    pub part: (u32, u32),
    /// Kilobytes of this part that have arrived, and all.
    pub kb: (u32, u32),
    /// Its squares that are here, and all.
    pub squares: (u32, u32),
    /// Before the map itself comes, what its package lacks is fetched: peaks, and one-way roads that are open to bicycles.
    pub details: bool,
    /// And at the end the heights of its ground: how many squares have them, of how many.
    pub relief: (u32, u32),
}

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub enum Wifi {
    #[default]
    Off,
    Scanning,
    /// On, not connected.
    Idle,
    Joining(String),
    Online(String),
    Failed(String),
}

/// What survives a restart.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Config {
    pub settings: u32,
    pub brightness: u8,
    pub network: Option<(String, Secret)>,
    /// The code of the web page; 0 until it is first needed.
    pub code: u32,
    /// Open the web page at the next start: an update is under way.
    pub resume: bool,
    /// Name of the route in use, on the storage chip.
    pub route: String,
    pub zone: crate::zones::Choice,
    /// A place to go back to later.
    pub pin: Option<Pt>,
    /// Profiles, pages, buttons, options.
    pub setup: Setup,
    /// The rider's Bluetooth sensors.
    pub sensors: Vec<Sensor>,
    /// Whether the rider had Wi-Fi switched on.
    pub wifi: bool,
    /// What ways should be like, as in `Lean::ALL`.
    pub lean: u8,
    /// The last places somebody went to, and how many of them, from the first, they are still on the way to.
    pub recent: Vec<(Pt, String)>,
    pub heading: u8,
    /// How far the co-processor's clock is out.
    pub clock: Option<crate::clock::Known>,
    /// The rider's iPhone.
    pub phone: Option<Known>,
}

/// What goes into flash only sealed, each with a label of its own; empty if there is none.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Sealed<'a> {
    pub network: &'a [u8],
    pub phone: &'a [u8],
}

/// What the settings may take on the unit: one sector of flash.
pub const CONFIG_ROOM: usize = 4096;

/// Of what is saved.
const VERSION: u8 = 15;
impl Config {
    /// Flash and other persistent storage never get the plaintext of the network and the iPhone.
    pub fn encode_sealed(&self, sealed: Sealed) -> Vec<u8> {
        let mut o = Vec::from(*b"VSEC");
        o.push(VERSION);
        o.extend_from_slice(&self.settings.to_le_bytes());
        o.push(self.brightness);
        let put = |o: &mut Vec<u8>, b: &[u8]| {
            o.extend_from_slice(&(b.len() as u16).to_le_bytes());
            o.extend_from_slice(b);
        };
        put(&mut o, sealed.network);
        o.extend_from_slice(&self.code.to_le_bytes());
        o.push(self.resume as u8);
        put_string(&mut o, &self.route);
        o.push(self.zone.by_hand as u8);
        put_string(&mut o, self.zone.name());
        let p = self.pin.unwrap_or_default();
        o.extend_from_slice(&p.x.to_le_bytes());
        o.extend_from_slice(&p.y.to_le_bytes());
        let s = self.setup.encode();
        o.extend_from_slice(&(s.len() as u16).to_le_bytes());
        o.extend(s);
        sensors::encode(&self.sensors, &mut o);
        o.push(self.wifi as u8);
        o.extend([self.lean, self.heading, self.recent.len().min(LATELY) as u8]);
        for (p, n) in self.recent.iter().take(LATELY) {
            o.extend_from_slice(&p.x.to_le_bytes());
            o.extend_from_slice(&p.y.to_le_bytes());
            put_string(&mut o, n);
        }
        let (off, at) = self.clock.unwrap_or((0, 0));
        o.extend_from_slice(&off.to_le_bytes());
        o.extend_from_slice(&at.to_le_bytes());
        put(&mut o, sealed.phone);
        let c = crc32(&o);
        o.extend_from_slice(&c.to_le_bytes());
        o
    }
    /// Settings alongside the sealed records for the network and iPhone.
    pub fn decode_sealed(d: &[u8]) -> Option<(Config, Sealed<'_>)> {
        let mut r = Reader::new(d);
        if r.take(4)? != b"VSEC" {
            return None;
        }
        if r.u8()? != VERSION {
            return None;
        }
        let settings = r.u32()?;
        let brightness = r.u8()?;
        fn read_blob<'a>(r: &mut Reader<'a>) -> Option<&'a [u8]> {
            let len = r.u16()? as usize;
            r.take(len)
        }
        let network = read_blob(&mut r)?;
        let (code, resume) = (r.u32()?, r.u8()? != 0);
        let route = r.string()?.into();
        let by_hand = r.u8()? != 0;
        let zone = crate::zones::Choice::named(by_hand, r.string()?);
        let pin = Some(Pt::new(r.i32()?, r.i32()?)).filter(|p| *p != Pt::default() && p.in_world());
        let n_setup = r.u16()? as usize;
        // Whatever is wrong with it, the network and the route are not lost for that.
        let setup = Setup::decode(r.take(n_setup)?).unwrap_or_default();
        let sensors = sensors::decode(&mut r)?;
        let wifi = r.u8()? != 0;
        let (lean, heading) = (r.u8()?.min(2), r.u8()?.min(LATELY as u8));
        let count = r.u8()? as usize;
        let mut recent = Vec::with_capacity(count.min(LATELY));
        for _ in 0..count {
            let point = Pt::new(r.i32()?, r.i32()?);
            let name = r.string()?;
            if recent.len() < LATELY && point.in_world() {
                recent.push((point, String::from(name)));
            }
        }
        let clock = Some((r.u32()? as i64 | (r.u32()? as i64) << 32, r.u32()?)).filter(|c| c.1 != 0);
        let phone = read_blob(&mut r)?;
        let end = r.pos();
        if r.u32()? != crc32(&d[..end]) {
            return None;
        }
        Some((Config { settings, brightness, code, resume, route, zone, pin, setup, sensors, wifi, lean, recent, heading, clock, ..Config::default() }, Sealed { network, phone }))
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn sealed_settings_never_include_the_original_network() {
        let mut c = Config { network: Some(("Hidden network".into(), Secret("never in flash".into()))), ..Config::default() };
        c.phone = Some(iphone());
        let sealed = Sealed { network: b"ciphertext", phone: b"more of it" };
        let mut bytes = c.encode_sealed(sealed);
        for secret in [b"never in flash".as_slice(), b"Hidden network", b"WhatsApp", &[7; 8], &[8; 8], &[9; 8]] {
            assert!(!bytes.windows(secret.len()).any(|w| w == secret));
        }
        (c.network, c.phone) = (None, None);
        assert_eq!(Config::decode_sealed(&bytes), Some((c, sealed)));
        bytes[13] ^= 1;
        assert!(Config::decode_sealed(&bytes).is_none());
    }

    use super::*;
    use crate::phone::PhoneApp;
    use alloc::format;

    fn iphone() -> Known {
        let app = |app, on, name: &str| PhoneApp { app, on, name: name.into() };
        Known { bond: crate::iphone::Pretend::bond(), apps: alloc::vec![app(77, true, "WhatsApp"), app(u32::MAX, false, "Kalender")] }
    }

    #[test]
    fn settings_round_trip_and_erased_flash_is_none() {
        let strap = Sensor { addr: [1, 2, 3, 4, 5, 6], kind: 1, gives: sensors::HEART, wheel_mm: 0, name: "Strap".into() };
        let c = Config { sensors: alloc::vec![strap], settings: 0x51234, brightness: 55, zone: crate::zones::Choice::named(true, "Paris"), setup: Setup { keys: crate::setup::key_set(2), ..Setup::default() }, pin: Some(Pt::new(7, 9)), code: 123_456, resume: true, route: "Übersee 25 km".into(), wifi: true, lean: 1, recent: alloc::vec![(Pt::new(5, 6), "Café".into()), (Pt::new(8, 9), "".into())], heading: 1, clock: Some((-4740, 1_798_000_000)), ..Config::default() };
        let sealed = Sealed::default();
        let mut b = c.encode_sealed(sealed);
        b.resize(4096, 0xff);
        assert_eq!(Config::decode_sealed(&b), Some((c, sealed)));
        assert_eq!(Config::decode_sealed(&[0xff; 4096]), None);
        b[9] ^= 1;
        assert_eq!(Config::decode_sealed(&b), None);
        let defaults = Config::default().encode_sealed(sealed);
        assert_eq!(Config::decode_sealed(&defaults), Some((Config::default(), sealed)));
        for (magic, version) in [(b"VSEC", VERSION - 1), (b"VSEC", VERSION + 1), (b"TEST", VERSION)] {
            let mut old = defaults.clone();
            old[..4].copy_from_slice(magic);
            old[4] = version;
            let end = old.len() - 4;
            let c = crc32(&old[..end]);
            old[end..].copy_from_slice(&c.to_le_bytes());
            assert_eq!(Config::decode_sealed(&old), None);
        }
    }

    #[test]
    fn extra_recent_destinations_are_skipped_before_reading_the_clock() {
        let clock = Some((1300, 1_798_000_000));
        let mut c = Config { clock, ..Config::default() };
        let sealed = Sealed { network: &[], phone: b"phone" };
        let tail = 12 + 2 + sealed.phone.len() + 4;
        let count_at = c.encode_sealed(sealed).len() - tail - 1;
        c.recent = (0..LATELY).map(|i| (Pt::new(1 + i as i32, 1), format!("Place {i}"))).collect();
        let mut encoded = c.encode_sealed(sealed);
        let entry_at = encoded.len() - tail;
        let mut extra = Vec::new();
        extra.extend_from_slice(&12i32.to_le_bytes());
        extra.extend_from_slice(&34i32.to_le_bytes());
        put_string(&mut extra, "Another place");
        encoded.splice(entry_at..entry_at, extra);
        encoded[count_at] += 1;
        encoded.truncate(encoded.len() - 4);
        let sum = crc32(&encoded);
        encoded.extend_from_slice(&sum.to_le_bytes());
        assert_eq!(Config::decode_sealed(&encoded), Some((c, sealed)));
    }

    #[test]
    fn passwords_do_not_print() {
        let r = Request::Join("Home".into(), Secret("hunter22".into()));
        assert!(!format!("{r:?}").contains("hunter"));
        let c = Config { network: Some(("Home".into(), Secret("hunter22".into()))), ..Config::default() };
        assert!(!format!("{c:?}").contains("hunter"));
        let c = format!("{:?}", Config { phone: Some(iphone()), ..Config::default() });
        assert!(!c.contains("WhatsApp") && !c.contains("7, 7"), "{c}");
    }
}
