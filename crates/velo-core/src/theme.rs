//! Colours. Two palettes: one for daylight, one for the dark. The map is a quiet ground with plain grey roads, so that the
//! only strong line on it is the route. Cycleways have a colour of their own, and what is not paved has another.
use crate::map::Class;
use crate::raster::{mix, rgb, Color};

/// To write on bright colours, by day and by night.
pub const DARK: Color = rgb(0x0C0E12);

#[derive(Clone)]
pub struct Theme {
    pub night: bool,
    /// Green for readings and status icons, independent of the map's cycleways.
    pub positive: Color,
    /// A navigation banner is always lettered in white, even when the map line is light.
    pub detour_banner: Color,
    pub land: Color,
    /// Where there is no map.
    pub nowhere: Color,
    urban: Color,
    grass: Color,
    forest: Color,
    rock: Color,
    glacier: Color,
    water: Color,
    stream: Color,
    /// Lines of equal height, and how strongly the hills are shaded, in 32nds.
    pub contour: Color,
    pub relief: f32,
    pub rail: Color,
    pub path: Color,
    pub track: Color,
    /// Drives. From here on, the more important a road is, the darker it is by day, and the brighter at night.
    service: Color,
    minor: Color,
    pub cycleway: Color,
    tertiary: Color,
    secondary: Color,
    primary: Color,
    trunk: Color,
    motorway: Color,
    pub label: Color,
    pub halo: Color,
    pub nature_label: Color,
    pub shield: Color,
    pub shield_text: Color,
    pub route: Color,
    /// The arrowheads in it.
    pub route_mark: Color,
    pub route_edge: Color,
    /// A way back to the route, or to a place.
    pub detour: Color,
    pub trail: Color,
    /// The roads of earlier rides.
    pub ridden: Color,
    /// The arrow at the next turn.
    pub turn: Color,
    pub rider: Color,
    pub panel: Color,
    pub panel_text: Color,
    pub panel_dim: Color,
    pub accent: Color,
    pub alert: Color,
    /// The figures and the pages: light by day, dark at night.
    pub card: Color,
    pub card_text: Color,
    pub card_dim: Color,
    pub card_accent: Color,
    /// The fine lines between the cells.
    pub gap: Color,
    /// Behind the groups of a list.
    pub page: Color,
    /// The strip at the top.
    pub bar: Color,
    pub bar_text: Color,
    pub bar_dim: Color,
    /// The buttons on the map, and what is on them.
    pub knob: Color,
    pub knob_text: Color,
    /// The next turn.
    pub banner: Color,
}

pub const DAY: Theme = Theme {
    night: false,
    positive: rgb(0x00643D),
    detour_banner: rgb(0x005AA4),
    land: rgb(0xF4F3EF),
    nowhere: rgb(0xD6D9DE),
    urban: rgb(0xEAE8E3),
    grass: rgb(0xE3EED6),
    forest: rgb(0xCDE3BE),
    rock: rgb(0xE2DED7),
    glacier: rgb(0xE2F2FA),
    water: rgb(0x9CCBEA),
    stream: rgb(0x6BAEDB),
    contour: rgb(0x9C6B3C),
    relief: 17.0,
    rail: rgb(0x8E8E98),
    path: rgb(0xA67F67),
    track: rgb(0xA08A62),
    service: rgb(0xB8BEC4),
    minor: rgb(0x9CA5AE),
    cycleway: rgb(0x287655),
    tertiary: rgb(0x858F9B),
    secondary: rgb(0x707D8C),
    primary: rgb(0x5C6A7B),
    trunk: rgb(0x5C6A7B),
    motorway: rgb(0xB98F87),
    label: rgb(0x20242B),
    halo: rgb(0xFFFFFF),
    nature_label: rgb(0x6A4424),
    shield: rgb(0xFFFFFF),
    shield_text: rgb(0x3A424E),
    route: rgb(0x5A1FC8),
    route_mark: rgb(0xFFFFFF),
    route_edge: rgb(0xFFFFFF),
    detour: rgb(0x005AA4),
    trail: rgb(0xA58BD6),
    ridden: rgb(0x101010),
    turn: rgb(0xFFD21F),
    rider: rgb(0x0A5BD8),
    panel: rgb(0x101010),
    panel_text: rgb(0xFFFFFF),
    panel_dim: rgb(0xA5A5A5),
    accent: rgb(0x4DB2F0),
    alert: rgb(0xAA1810),
    card: rgb(0xFFFFFF),
    card_text: rgb(0x090909),
    card_dim: rgb(0x424242),
    card_accent: rgb(0xB51212),
    gap: rgb(0x929699),
    page: rgb(0xFFFFFF),
    bar: rgb(0xFFFFFF),
    bar_text: rgb(0x090909),
    bar_dim: rgb(0x424242),
    knob: rgb(0xFFFFFF),
    knob_text: rgb(0x090909),
    banner: rgb(0x121212),
};

pub const NIGHT: Theme = Theme {
    night: true,
    positive: rgb(0x5DDB98),
    detour_banner: rgb(0x063E6D),
    land: rgb(0x14171C),
    nowhere: rgb(0x07080A),
    urban: rgb(0x1D2026),
    grass: rgb(0x1A231C),
    forest: rgb(0x16281B),
    rock: rgb(0x24262A),
    glacier: rgb(0x26323A),
    water: rgb(0x173A55),
    stream: rgb(0x22587F),
    contour: rgb(0x8A7354),
    relief: 13.0,
    rail: rgb(0x5A5E68),
    path: rgb(0x7D6350),
    track: rgb(0x70664F),
    service: rgb(0x454D57),
    minor: rgb(0x5B6471),
    cycleway: rgb(0x55A87D),
    tertiary: rgb(0x6B7581),
    secondary: rgb(0x7C8793),
    primary: rgb(0x939DA9),
    trunk: rgb(0x939DA9),
    motorway: rgb(0x8A6A66),
    label: rgb(0xE7EAF0),
    halo: rgb(0x0C0E12),
    nature_label: rgb(0xD9B48F),
    shield: rgb(0x262A31),
    shield_text: rgb(0xC9CFD8),
    route: rgb(0xC9B0FF),
    route_mark: rgb(0x1B0F3A),
    route_edge: rgb(0x0C0E12),
    detour: rgb(0x3FA9F0),
    trail: rgb(0x7A66A8),
    ridden: rgb(0xF2F4F7),
    turn: rgb(0xFFD21F),
    rider: rgb(0x4C9BFF),
    panel: rgb(0x080808),
    panel_text: rgb(0xF2F4F7),
    panel_dim: rgb(0xB5B5B5),
    accent: rgb(0x4DB2F0),
    alert: rgb(0x99180F),
    card: rgb(0x101010),
    card_text: rgb(0xF2F4F7),
    card_dim: rgb(0xBBBCBC),
    card_accent: rgb(0xFF806D),
    gap: rgb(0x62676B),
    page: rgb(0x101010),
    bar: rgb(0x080808),
    bar_text: rgb(0xF2F4F7),
    bar_dim: rgb(0xB5B5B5),
    knob: rgb(0x202020),
    knob_text: rgb(0xF2F4F7),
    banner: rgb(0x161616),
};

impl Theme {
    /// The colours for the pages: like the cards, light by day.
    pub fn paper(&self) -> Theme {
        Theme { panel: self.card, panel_text: self.card_text, panel_dim: self.card_dim, accent: self.card_accent, ..self.clone() }
    }
    /// A yellow that can be read on the strip at the top.
    pub fn primary_ink(&self) -> Color {
        if self.night { self.turn } else { rgb(0x8C5100) }
    }
    /// A tile or key on a page. At night a neutral grey of its own: mixed, it would turn green on a screen of 16 bits.
    pub fn tile(&self) -> Color {
        if self.night { rgb(0x202020) } else { mix(self.card, self.card_text, 3) }
    }
    /// Emphasise a tile without putting a large white rectangle on a dark screen.
    pub fn strong_tile(&self) -> (Color, Color) {
        if self.night { (rgb(0x424242), self.card_text) } else { (self.card_text, self.card) }
    }

    /// Route segment and its direction marks. The same pair labels numbered climbs.
    pub fn slope(&self, step: u8) -> (Color, Color) {
        if self.night {
            let fill = [rgb(0x9AA5B0), rgb(0x40B570), rgb(0xF2C230), rgb(0xF08A24), rgb(0xF04E41), rgb(0xFF629C)];
            (fill[step.min(5) as usize], DARK)
        } else {
            (crate::climbs::steep_color(step), if step >= 4 { self.card } else { DARK })
        }
    }

    /// Keep the digits the same colour as the slope crosses a threshold.
    /// Only the narrow edge uses the full route colour.
    pub fn grade_background(&self, step: u8) -> Color {
        if step < 2 { self.card } else { mix(self.card, self.slope(step).0, if self.night { 5 } else { 3 }) }
    }

    pub fn fill(&self, c: Class) -> Color {
        match c {
            Class::Urban => self.urban,
            Class::Grass => self.grass,
            Class::Forest => self.forest,
            Class::Rock => self.rock,
            Class::Glacier => self.glacier,
            Class::Water => self.water,
            Class::Stream | Class::River => self.stream,
            Class::Rail => self.rail,
            Class::Path => self.path,
            Class::Track => self.track,
            Class::Service => self.service,
            Class::Cycleway => self.cycleway,
            Class::Tertiary => self.tertiary,
            Class::Secondary => self.secondary,
            Class::Primary => self.primary,
            Class::Trunk => self.trunk,
            Class::Motorway => self.motorway,
            _ => self.minor,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Compare the actual 5/6/5 channels, after the display palette has been rounded.
    fn luminance(c: Color) -> f64 {
        let linear = |v: f64| if v <= 0.04045 { v / 12.92 } else { libm::pow((v + 0.055) / 1.055, 2.4) };
        let r = linear((c >> 11) as f64 / 31.0);
        let g = linear(((c >> 5) & 63) as f64 / 63.0);
        let b = linear((c & 31) as f64 / 31.0);
        r * 0.2126 + g * 0.7152 + b * 0.0722
    }

    fn contrast(bg: Color, fg: Color, minimum: f64) {
        let (a, b) = (luminance(bg), luminance(fg));
        let ratio = (a.max(b) + 0.05) / (a.min(b) + 0.05);
        assert!(ratio >= minimum, "RGB565 {bg:04x} and {fg:04x} give {ratio:.2}, need {minimum}");
    }

    #[test]
    fn readings_and_navigation_remain_legible_across_grades() {
        for th in [DAY, NIGHT] {
            for step in 0..=5 {
                let bg = th.grade_background(step);
                contrast(bg, th.card_text, 12.0);
                contrast(bg, th.card_dim, 7.0);
                // Keep the field quiet when a changing grade crosses a threshold.
                assert!((luminance(bg) - luminance(th.card)).abs() < if th.night { 0.04 } else { 0.24 });
                let (fill, arrow) = th.slope(step);
                contrast(fill, arrow, 4.5);
            }
            for bg in [th.banner, th.detour_banner, th.alert, th.panel] {
                contrast(bg, th.panel_text, 7.0);
            }
            contrast(th.turn, DARK, 7.0);
            contrast(th.banner, th.turn, 7.0);
            contrast(th.route, th.route_mark, 7.0);
            contrast(th.detour, th.route_mark, 7.0);
            contrast(th.rider, th.route_edge, 4.5);
            contrast(th.halo, th.label, 7.0);
            contrast(th.shield, th.shield_text, 7.0);
            contrast(th.knob, th.knob_text, 7.0);
            contrast(th.knob, th.card_accent, 4.5);
        }
    }

    #[test]
    fn status_controls_and_settings_keep_contrast_on_both_themes() {
        for th in [DAY, NIGHT] {
            for ink in [th.bar_text, th.bar_dim, th.primary_ink(), th.card_accent, th.positive] {
                contrast(th.bar, ink, 4.5);
            }
            for bg in [th.card, mix(th.card, th.card_text, 3), mix(th.card, th.card_text, 4)] {
                contrast(bg, th.card_text, 7.0);
                contrast(bg, th.card_dim, 4.5);
                contrast(bg, th.card_accent, 4.5);
            }
            let (tile, ink) = th.strong_tile();
            contrast(tile, ink, 7.0);
            contrast(th.panel, th.panel_dim, 4.5);
            contrast(th.panel, th.accent, 4.5);
        }
    }
}
