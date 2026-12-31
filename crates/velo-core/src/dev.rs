//! The switches, the frame-rate meter and the developer displays.
use crate::units::passed;
use crate::font::Fonts;
use crate::nmea::Fix;
use crate::raster::Canvas;
use crate::theme::Theme;
use crate::ui::Gauges;
use alloc::{format, string::String, vec::Vec};

pub const ENABLED: bool = cfg!(feature = "developer");

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Setting {
    Night,
    NorthUp,
    Sound,
    AutoLight,
    /// Closer in before a turn, farther out when fast.
    AutoZoom,
    /// Prefer paved roads when searching for a way.
    Paved,
    /// A layer of the map, like those at the end.
    Relief,
    /// Warns when it is too fast for a sharp bend that comes.
    Bends,
    FrameRate,
    NonStop,
    /// What the map, the GPS and the touchscreen are doing.
    Details,
    /// The page for a browser on the same Wi-Fi.
    WebPage,
    /// Keep the log as a file on the storage chip.
    Log,
    /// A made-up ride instead of the GPS.
    Demo,
    /// The layers of the map, from here on.
    /// With the toilets.
    Water,
    Food,
    /// The names and numbers of roads.
    Names,
    /// With the stations.
    BikeShops,
    /// Woods, fields, rocks and ice.
    Woods,
    Passes,
    Paths,
    /// Cycleways in green; without it they look like lanes.
    Cycleways,
    /// Do not disturb: nothing from the iPhone.
    Quiet,
    /// What to show of the iPhone, and whether it may be heard.
    Calls,
    Messages,
    PhoneSound,
    /// The screen is dark while there is nothing to see (see `saver`).
    Saver,
    /// The roads of earlier rides on the map (see `ridden`).
    Ridden,
}
impl Setting {
    pub(crate) fn available(self) -> bool {
        ENABLED || !matches!(self, Self::FrameRate | Self::NonStop | Self::Details | Self::Demo | Self::Log)
    }
}
/// The ones that survive a restart. The web page and the demo are not among them on purpose.
const KEPT: [Setting; 23] = {
    use Setting::*;
    [Night, NorthUp, Sound, AutoLight, AutoZoom, Paved, Bends, Log, Water, Food, Names, BikeShops, Woods, Passes, Paths, Relief, Cycleways, Quiet, Calls, Messages, PhoneSound, Saver, Ridden]
};
/// Those of them that every profile has for itself.
pub const PROFILE: [Setting; 13] = {
    use Setting::*;
    [NorthUp, AutoZoom, Paved, Bends, Water, Food, Names, BikeShops, Woods, Passes, Paths, Relief, Cycleways]
};
/// The layers of the map, and sets of them for one tap.
pub const LAYERS: [Setting; 9] = {
    use Setting::*;
    [Water, Food, BikeShops, Cycleways, Names, Paths, Passes, Relief, Woods]
};
pub const LAYER_SETS: [(&str, &str, &[Setting]); 3] = {
    use Setting::*;
    [
        ("Simple", "Roads, water and passes, to be read at a glance.", &[Water, Cycleways, Names, Passes]),
        ("Road", "With places to stop, woods and fields.", &[Water, Food, BikeShops, Cycleways, Names, Passes, Woods]),
        ("Everything", "With paths, tracks and hills, for gravel and hiking.", &LAYERS),
    ]
};
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Settings(u32);

impl Default for Settings {
    fn default() -> Self {
        let mut s = Self(0);
        use Setting::*;
        [Sound, AutoLight, AutoZoom, Bends, Log, Water, Food, Names, BikeShops, Woods, Passes, Cycleways, Calls, Messages, PhoneSound].into_iter().for_each(|x| s.toggle(x));
        s
    }
}

impl Settings {
    /// Which of the sets of layers is chosen, if it is one of them.
    pub fn layer_set(&self) -> Option<usize> {
        LAYER_SETS.iter().position(|s| LAYERS.iter().all(|l| self.on(*l) == s.2.contains(l)))
    }
    pub fn use_layers(&mut self, set: usize) {
        if let Some(s) = LAYER_SETS.get(set) {
            LAYERS.iter().for_each(|l| self.set(*l, s.2.contains(l)));
        }
    }
    /// All off.
    pub fn none() -> Self {
        Self(0)
    }
    pub fn on(&self, s: Setting) -> bool {
        s.available() && self.0 & 1 << s as u32 != 0
    }
    pub fn toggle(&mut self, s: Setting) {
        if s.available() {
            self.0 ^= 1 << s as u32;
        }
    }
    pub fn set(&mut self, s: Setting, on: bool) {
        if self.on(s) != on {
            self.toggle(s);
        }
    }
    fn mask() -> u32 {
        KEPT.iter().filter(|s| s.available()).fold(0, |m, s| m | 1 << *s as u32)
    }
    fn profile_mask() -> u32 {
        PROFILE.iter().fold(0, |m, s| m | 1 << *s as u32)
    }
    /// The switches that belong to a profile, and taking them over from one.
    pub fn profile(&self) -> u32 {
        self.0 & Self::profile_mask()
    }
    pub fn take_profile(&mut self, s: u32) {
        self.0 = self.0 & !Self::profile_mask() | s & Self::profile_mask();
    }
    pub fn kept(&self) -> u32 {
        self.0 & Self::mask()
    }
    pub fn restore(&mut self, kept: u32) {
        self.0 = self.0 & !Self::mask() | kept & Self::mask();
    }
}

/// Measured by whoever owns the screen, in microseconds.
#[derive(Clone, Copy, Default, Debug)]
pub struct FrameTimes {
    pub draw_us: u32,
    pub send_us: u32,
    /// Free memory in KB: fast internal, and external.
    pub free: Option<(u32, u32)>,
}

/// Smooths the frame times enough to read.
#[derive(Default)]
pub struct Meter {
    draw: f32,
    send: f32,
    /// Time between frames; only meaningful when frames follow each other.
    gap: f32,
    last_ms: Option<u32>,
    pub free: Option<(u32, u32)>,
}

impl Meter {
    pub fn add(&mut self, t: FrameTimes, now: u32) {
        let ease = |old: f32, new: f32| if old == 0.0 { new } else { old + (new - old) * 0.2 };
        self.draw = ease(self.draw, t.draw_us as f32 / 1000.0);
        self.send = ease(self.send, t.send_us as f32 / 1000.0);
        if let Some(l) = self.last_ms {
            let g = passed(now, l) as f32;
            // A pause while nothing changed is not a slow frame.
            self.gap = if g < 1000.0 { ease(self.gap, g) } else { 0.0 };
        }
        self.last_ms = Some(now);
        self.free = t.free;
    }
    /// Frames a second the unit could keep up, from the work each one takes.
    pub fn possible(&self) -> f32 {
        1000.0 / (self.draw + self.send).max(0.001)
    }
}

/// The developer figures, in a small box on the left of the map.
pub fn draw_overlay(c: &mut Canvas, f: &Fonts, th: &Theme, s: &Settings, m: &Meter, g: &Gauges, fix: &Fix, y: i32) {
    let mut lines: Vec<String> = Vec::new();
    if s.on(Setting::FrameRate) {
        if m.gap > 0.0 {
            lines.push(format!("{:.1} fps now", 1000.0 / m.gap));
        }
        lines.push(format!("{:.1} fps possible", m.possible()));
        lines.push(format!("draw {:.0} + send {:.0} ms", m.draw, m.send));
        if let Some((fast, slow)) = m.free {
            lines.push(format!("free {fast} + {slow} KB"));
        }
    }
    if s.on(Setting::Details) {
        lines.push(format!("{} tiles, {} read", g.tiles, g.tiles_read));
        lines.push(format!("{} shapes, {} pts", g.shapes, g.points));
        lines.push(format!("{:.1} m/px, level {}", g.mpp, g.level));
        lines.push(format!("{} sats, hdop {:.1}", fix.sats, fix.hdop));
        lines.push(match fix.course {
            Some(d) => format!("{:.1} m/s, {:.0}°", fix.speed_mps, d),
            None => format!("{:.1} m/s, no course", fix.speed_mps),
        });
        if let Some(t) = fix.time_s {
            lines.push(format!("{:02}:{:02}:{:02} UTC", t / 3600, t / 60 % 60, t % 60));
        }
        lines.push(format!("fingers {}, most {}", g.fingers.len(), g.most_fingers));
    }
    if lines.is_empty() {
        return;
    }
    let w = lines.iter().map(|l| f.small.width(l)).max().unwrap_or(0) + 10;
    c.rect_a(3, y, w, lines.len() as i32 * 14 + 6, th.panel, 25);
    for (i, l) in lines.iter().enumerate() {
        f.small.draw(c, 8, y + 3 + i as i32 * 14, l, th.panel_text);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_harmless_switches_are_kept() {
        let mut s = Settings::default();
        s.set(Setting::WebPage, true);
        s.set(Setting::Night, true);
        let mut t = Settings::default();
        t.restore(s.kept());
        assert!(t.on(Setting::Night) && !t.on(Setting::WebPage) && t.on(Setting::AutoZoom));
        t.restore(u32::MAX);
        assert!(!t.on(Setting::WebPage) && !t.on(Setting::Demo));
    }

    #[test]
    fn sets_of_layers() {
        let mut s = Settings::default();
        assert_eq!(s.layer_set(), Some(1));
        for i in 0..LAYER_SETS.len() {
            s.set(Setting::NorthUp, true);
            s.use_layers(i);
            assert!(s.layer_set() == Some(i) && s.on(Setting::NorthUp), "nothing but the layers");
        }
        s.toggle(Setting::Food);
        assert_eq!(s.layer_set(), None);
        assert!(LAYERS.iter().all(|l| PROFILE.contains(l)));
    }

    #[test]
    fn the_meter_ignores_pauses() {
        let mut m = Meter::default();
        let t = FrameTimes { draw_us: 40_000, send_us: 10_000, free: None };
        for i in 0..50 {
            m.add(t, i * 100);
        }
        assert!((m.possible() - 20.0).abs() < 0.1 && (m.gap - 100.0).abs() < 0.1);
        m.add(t, 60_000);
        assert_eq!(m.gap, 0.0);
    }
}
