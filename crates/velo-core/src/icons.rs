//! The icons: Google's Material Symbols, sharp, filled and bold, and some of our own (`velo_…`) for what they lack.
//! `mapc icons` draws them once, on the PC, at each size they are used in: so their edges lie on whole pixels and stay
//! sharp. `icons/README.md` says how to change one.
//!
//! Every icon has one meaning, on every page and on the map.
use crate::font::Font;
use crate::map::Class;
use crate::raster::{Canvas, Color};
use crate::route::Turn;
use crate::setup::Action;

/// How large they are, in pixels.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
pub enum Size {
    /// The status bar, and signs on the map.
    Small = 20,
    /// Lists, tiles and buttons.
    Normal = 24,
    /// What comes up on the way and is read at a glance: the next turn, and messages.
    Large = 40,
}

impl Size {
    pub const ALL: [Size; 3] = [Size::Small, Size::Normal, Size::Large];
    pub fn has(self, i: Icon) -> bool {
        self.set().has(code(i))
    }
    fn set(self) -> Font {
        Font::new(match self {
            Size::Small => include_bytes!("../fonts/icons20.vfnt"),
            Size::Normal => include_bytes!("../fonts/icons24.vfnt"),
            Size::Large => include_bytes!("../fonts/icons40.vfnt"),
        })
    }
}

macro_rules! icons {
    ($($id:ident $file:literal)+) => {
        #[derive(Clone, Copy, PartialEq, Eq, Debug)]
        pub enum Icon { $($id),+ }
        impl Icon {
            pub const ALL: &'static [Icon] = &[$(Icon::$id),+];
            /// The name of its drawing, which is what Material Symbols calls it.
            pub const fn file(self) -> &'static str {
                match self { $(Icon::$id => $file),+ }
            }
        }
    };
}
icons! {
    // Riding.
    Play "play_arrow"
    Pause "pause"
    Stop "stop"
    Lap "laps"
    Time "timer"
    Finish "velo_finish"
    Bottle "water_bottle"
    Warning "warning"
    // Finding the way.
    Navigate "directions"
    Search "search"
    Near "near_me"
    Route "route"
    Pin "location_on"
    Detour "alt_route"
    Road "road"
    Bend "turn_sharp_right"
    // The next turn.
    Straight "velo_straight"
    SlightLeft "velo_slight_left"
    Left "velo_left"
    SharpLeft "velo_sharp_left"
    SlightRight "velo_slight_right"
    Right "velo_right"
    SharpRight "velo_sharp_right"
    UTurn "velo_u_turn"
    Roundabout "velo_roundabout"
    // The map.
    Map "map"
    Layers "layers"
    Compass "explore"
    Fit "zoom_out_map"
    Closer "zoom_in"
    Farther "zoom_out"
    Locate "my_location"
    Expand "open_in_full"
    Shrink "close_fullscreen"
    // Places and what else is on it.
    Water "water_drop"
    Food "coffee"
    Repair "build"
    Toilets "wc"
    Train "train"
    Bicycle "pedal_bike"
    Signpost "signpost"
    Trail "hiking"
    Peaks "velo_peaks"
    Relief "elevation"
    Tree "park"
    // The unit.
    Rider "directions_bike"
    Rides "history"
    Sensors "ecg_heart"
    Settings "settings"
    Speed "speed"
    Pages "dashboard"
    Buttons "velo_buttons"
    Tune "tune"
    Tools "widgets"
    Controls "toggle_on"
    Battery "battery_android_4"
    Wifi "wifi"
    WifiFair "wifi_2_bar"
    WifiWeak "wifi_1_bar"
    Web "language"
    Phone "mobile"
    Call "call"
    Message "sms"
    Music "music_note"
    NextTrack "skip_next"
    LastTrack "skip_previous"
    // Nothing from the phone, please.
    Quiet "do_not_disturb_on"
    // Who it is that writes: letters, dates, and any app without a sign of its own here.
    Mail "mail"
    Event "calendar_month"
    Bell "notifications"
    // The signs of the apps, from Simple Icons.
    WhatsApp "app_whatsapp"
    WeChat "app_wechat"
    Telegram "app_telegram"
    Signal "app_signal"
    Messenger "app_messenger"
    Discord "app_discord"
    Line "app_line"
    Viber "app_viber"
    Qq "app_qq"
    KakaoTalk "app_kakaotalk"
    Threema "app_threema"
    Snapchat "app_snapchat"
    GoogleChat "app_googlechat"
    Gmail "app_gmail"
    Instagram "app_instagram"
    Facebook "app_facebook"
    X "app_x"
    Threads "app_threads"
    Reddit "app_reddit"
    TikTok "app_tiktok"
    YouTube "app_youtube"
    Xiaohongshu "app_xiaohongshu"
    Weibo "app_sinaweibo"
    Mastodon "app_mastodon"
    Bluesky "app_bluesky"
    Alipay "app_alipay"
    Strava "app_strava"
    Komoot "app_komoot"
    Usb "usb"
    Power "power_settings_new"
    Bolt "bolt"
    Language "translate"
    Code "code"
    Info "info"
    Theme "contrast"
    Moon "dark_mode"
    Sun "light_mode"
    SunAuto "brightness_auto"
    Sound "volume_up"
    Quieter "volume_down"
    Mute "volume_off"
    Ruler "straighten"
    Clock "schedule"
    Globe "public"
    Lock "lock"
    Download "download"
    // Getting about, and the keyboard.
    Home "home"
    Menu "menu"
    Next "arrow_forward"
    Back "arrow_back"
    Shift "shift"
    Delete "backspace"
}

/// Where an icon is in the files, which have the format of the fonts. Codes for private use begin here.
pub fn code(i: Icon) -> char {
    char::from_u32(0xE000 + i as u32).unwrap_or(' ')
}

impl Icon {
    pub fn of(a: Action) -> Option<Icon> {
        Some(match a {
            Action::Nothing => return None,
            Action::NextPage => Icon::Next,
            Action::LastPage => Icon::Back,
            Action::Closer => Icon::Closer,
            Action::Farther => Icon::Farther,
            Action::Menu => Icon::Menu,
            Action::Control => Icon::Controls,
            Action::Lap => Icon::Lap,
            Action::Pause => Icon::Pause,
            Action::Lock => Icon::Lock,
            Action::Night => Icon::Moon,
            Action::NorthUp => Icon::Compass,
            Action::MapPage => Icon::Map,
            Action::Mark => Icon::Pin,
            Action::Home => Icon::Home,
            Action::WholeRoute => Icon::Route,
            Action::Wifi => Icon::Wifi,
            Action::Finish => Icon::Stop,
            Action::Quiet => Icon::Quiet,
            Action::Music | Action::PlayMusic => Icon::Music,
            Action::NextTrack => Icon::NextTrack,
        })
    }
}

/// What one may want to stop at has the same sign on the map and in the lists.
impl From<Class> for Icon {
    fn from(c: Class) -> Icon {
        match c {
            Class::WaterPoint => Icon::Water,
            Class::Food => Icon::Food,
            Class::BikeShop => Icon::Repair,
            Class::Toilets => Icon::Toilets,
            Class::Station => Icon::Train,
            _ => Icon::Pin,
        }
    }
}

impl From<Turn> for Icon {
    fn from(t: Turn) -> Icon {
        match t {
            Turn::Straight => Icon::Straight,
            Turn::SlightLeft => Icon::SlightLeft,
            Turn::Left => Icon::Left,
            Turn::SharpLeft => Icon::SharpLeft,
            Turn::SlightRight => Icon::SlightRight,
            Turn::Right => Icon::Right,
            Turn::SharpRight => Icon::SharpRight,
            Turn::UTurn => Icon::UTurn,
            Turn::Roundabout => Icon::Roundabout,
            Turn::Arrive => Icon::Finish,
        }
    }
}

/// Draws one with its middle at `x`, `y`. What does not exist in this size is drawn in the usual one.
pub fn draw(c: &mut Canvas, i: Icon, size: Size, x: i32, y: i32, ink: Color) {
    let set = if size.has(i) { size } else { Size::Normal }.set();
    set.draw(c, x - set.height / 2, y - set.height / 2, code(i).encode_utf8(&mut [0; 4]), ink);
}

/// The same with its left edge at `x`, in line with the letters below it.
pub(crate) fn draw_flush(c: &mut Canvas, i: Icon, x: i32, y: i32, ink: Color) {
    let set = Size::Normal.set();
    draw(c, i, Size::Normal, x + set.height / 2 - set.before(code(i)), y, ink);
}

/// How well a network is heard: the whole sign, with as much of it lit as there are bars, up to four.
pub fn signal(c: &mut Canvas, x: i32, y: i32, bars: u8, ink: Color, faint: Color) {
    draw(c, Icon::Wifi, Size::Normal, x, y, faint);
    let lit = match bars {
        0 | 1 => Icon::WifiWeak,
        2 => Icon::WifiFair,
        _ => Icon::Wifi,
    };
    draw(c, lit, Size::Normal, x, y, ink);
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::{collections::BTreeSet, vec};

    #[test]
    fn every_icon_is_drawn_and_none_looks_like_another() {
        let mut seen = BTreeSet::new();
        for i in Icon::ALL {
            let mut px = vec![0; 24 * 24];
            draw(&mut Canvas::new(&mut px, 24, 24), *i, Size::Normal, 12, 12, 0xffff);
            assert!(px.iter().filter(|p| **p == 0xffff).count() >= 20 || matches!(i, Icon::WifiWeak), "{i:?}");
            assert!(seen.insert(px), "{i:?} looks like another one");
        }
    }

    /// The turns are read on the way, and so is who writes: they must be there in the large size, and beside it in the
    /// usual one.
    #[test]
    fn turns_and_messages_are_large() {
        let turns = Turn::ALL.map(Icon::from);
        for i in turns.into_iter().chain([Icon::Lap, Icon::Bottle, Icon::Play, Icon::Pause, Icon::Warning, Icon::Wifi, Icon::Sensors, Icon::Power, Icon::Call, Icon::Message, Icon::Mail, Icon::Event, Icon::Bell, Icon::Music, Icon::NextTrack, Icon::LastTrack]) {
            assert!(Size::Large.has(i), "{i:?}");
        }
        for i in [Icon::Wifi, Icon::Lock, Icon::Quiet, Icon::Near, Icon::Water, Icon::Food, Icon::Repair, Icon::Toilets, Icon::Train, Icon::Sun, Icon::Expand] {
            assert!(Size::Small.has(i), "{i:?}");
        }
    }

    #[test]
    fn they_stay_inside_their_box() {
        for size in Size::ALL {
            let n = size as usize;
            for i in Icon::ALL.iter().filter(|i| size.has(**i)) {
                let mut px = vec![0; (n + 4) * (n + 4)];
                draw(&mut Canvas::new(&mut px, n + 4, n + 4), *i, size, n as i32 / 2 + 2, n as i32 / 2 + 2, 0xffff);
                assert!(px.iter().enumerate().all(|(p, v)| *v == 0 || ((2..n + 2).contains(&(p % (n + 4))) && (2..n + 2).contains(&(p / (n + 4))))), "{i:?} {size:?}");
            }
        }
    }
}
