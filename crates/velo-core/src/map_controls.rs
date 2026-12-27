//! Map controls share a single layout for painting, label clearance and touch.
use crate::faces::{inside, Box4};
use crate::font::Fonts;
use crate::geo::sin_cos_deg;
use crate::icons::{self, Icon, Size};
use crate::raster::{mix, Canvas, P};
use crate::theme::Theme;

const SIDE: i32 = 44;
pub(crate) const GUTTER: i32 = SIDE + 4;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Button {
    North,
    Layers,
    Closer,
    Farther,
    Locate,
    Restore,
    /// Leaves a map that was opened from a page.
    Back,
    /// All of the way that the map is about.
    Whole,
}

#[derive(Clone, Copy)]
pub(crate) struct Controls {
    pub area: Box4,
    locate: bool,
    expanded: bool,
    flat: bool,
    /// A long message leaves too little of a small map for any button. They are back as soon as it goes away.
    bare: bool,
    cue: bool,
    back: bool,
    way: bool,
}

impl Controls {
    pub fn fits((_, _, w, h): Box4) -> bool {
        w >= 160 && h >= 150
    }

    /// `alert`: where the message at the bottom begins, if there is one.
    pub fn new((x, y, w, h): Box4, locate: bool, expanded: bool, alert: Option<i32>) -> Self {
        // The bottom message has priority over the map while it's on screen.
        let active = Self::fits((x, y, w, h));
        let h = match alert {
            Some(top) if active => h.min(top - y - 2),
            _ => h,
        };
        let bare = active && h < 2 * SIDE + 8;
        Self {
            area: (x, y, w, h),
            locate,
            expanded,
            flat: active && !bare && !Self::fits((x, y, w, h)),
            bare,
            cue: false,
            back: false,
            way: false,
        }
    }

    pub fn with_cue(mut self, cue: bool) -> Self {
        self.cue = cue;
        self
    }

    /// On a map that was opened from a page, and whether it is about a way.
    pub fn on_page(mut self, back: bool, way: bool) -> Self {
        (self.back, self.way) = (back, way);
        self
    }

    pub fn cue_area(&self) -> Option<Box4> {
        (!self.flat && !self.bare).then_some(self.area)
    }

    /// The centre for panning and the rider position both stay above a temporary row of controls.
    pub fn anchor(&self, heading_up: bool) -> P {
        let (x, y, w, h) = self.area;
        let h = if self.flat { h - SIDE } else { h };
        let offset = if heading_up {
            (h * 73 / 100).min(h - 18) as f32
        } else {
            h as f32 / 2.0
        };
        P::new(x as f32 + w as f32 / 2.0, y as f32 + offset)
    }

    pub fn targets(&self) -> impl Iterator<Item = (Button, Box4)> {
        use Button::*;
        let (x, y, w, h) = self.area;
        let bare = self.bare;
        // A temporary alert can leave only 100 pixels. Use one horizontal
        // row below the compass and cue until the message goes away.
        let flat = self.flat;
        let s = if flat { SIDE.min(w / 4) } else { SIDE };
        let right = x + w - s;
        let bottom = y + h - s;
        let up = |col: i32, row: i32| (x + col * s, bottom - row * s, s, s);
        [
            (!self.cue).then_some((North, (x + w - SIDE, y, SIDE, SIDE))),
            Some((Layers, up(0, 0))),
            Some((
                Closer,
                if flat {
                    (right - s, bottom, s, s)
                } else {
                    (right, bottom - s, s, s)
                },
            )),
            Some((Farther, (right, bottom, s, s))),
            self.locate
                .then_some((if self.way { Whole } else { Locate }, if flat { up(1, 0) } else { up(0, 1) })),
            self.expanded.then_some((Restore, up(0, 2))),
            // Below a turn, if there is room for it: the strip at the top leads back as well.
            (self.back && !flat && (!self.cue || h > 230)).then_some((Back, (x, if self.cue { y + 56 } else { y }, s, s))),
        ]
        .into_iter()
        .flatten()
        .filter(move |_| !bare)
    }

    pub fn hit(&self, at: P) -> Option<Button> {
        self.targets()
            .find(|(_, b)| inside(*b, at))
            .map(|(button, _)| button)
    }

    /// A short map message can share a row with the recenter or restore button.
    pub fn message_left(&self, top: i32, height: i32) -> i32 {
        let (x, y, _, _) = self.area;
        self.targets()
            .filter(|(_, (_, t, _, h))| *t < y + top + height && *t + *h > y + top)
            .filter(|(button, _)| {
                !matches!(button, Button::North | Button::Closer | Button::Farther)
            })
            .map(|(_, (l, _, w, _))| l + w - x)
            .max()
            .unwrap_or(0)
    }

    /// Keep a full-size ruler or leave it out if the controls need that space.
    pub fn ruler(&self) -> Option<Box4> {
        let (x, y, w, h) = self.area;
        (!self.flat && !self.bare && w >= 2 * SIDE + 82).then_some((x + SIDE, y + h - 24, w - 2 * SIDE, 24))
    }
}

pub(crate) fn draw(
    c: &mut Canvas,
    th: &Theme,
    f: &Fonts,
    b: Box4,
    button: Button,
    north: bool,
    up: f32,
) {
    use Button::*;
    let (x, y, w, h) = b;
    let (cx, cy) = (x + w / 2, y + h / 2);
    let (bg, ink) = if button == Locate {
        (th.card_accent, th.card)
    } else {
        (th.knob, th.knob_text)
    };
    // A slim keyline keeps the white keys visible over roads and snow.
    c.rect(x + 3, y + 3, w - 6, h - 6, mix(th.knob, th.knob_text, 16));
    c.rect(x + 4, y + 4, w - 8, h - 8, bg);
    let (mx, my) = (cx as f32, cy as f32);
    match button {
        North if north => {
            c.shape(
                &[
                    P::new(mx, my - 13.0),
                    P::new(mx - 6.0, my - 5.0),
                    P::new(mx + 6.0, my - 5.0),
                ],
                th.card_accent,
            );
            f.text.draw_centred(c, cx, cy - 5, "N", ink);
        }
        North => {
            let (s, k) = sin_cos_deg(-up);
            let at = |dx: f32, dy: f32| P::new(mx + dx * k - dy * s, my + dx * s + dy * k);
            for (dy, col) in [(-14.0, th.card_accent), (14.0, ink)] {
                c.shape(&[at(0.0, dy), at(5.5, 0.0), at(-5.5, 0.0)], col);
            }
            c.disc(mx, my, 1.8, bg);
        }
        Layers => icons::draw(c, Icon::Layers, Size::Normal, cx, cy, ink),
        Closer | Farther => {
            c.rect(cx - 10, cy - 2, 20, 4, ink);
            if button == Closer {
                c.rect(cx - 2, cy - 10, 4, 20, ink);
            }
        }
        Locate => icons::draw(c, Icon::Locate, Size::Normal, cx, cy, ink),
        Restore => icons::draw(c, Icon::Shrink, Size::Normal, cx, cy, ink),
        Whole => icons::draw(c, Icon::Expand, Size::Normal, cx, cy, ink),
        Back => c.path([P::new(mx + 4.0, my - 8.0), P::new(mx - 4.0, my), P::new(mx + 4.0, my + 8.0)].into_iter().map(Some), 3.0, ink, 32),
    }
}

/// The whole thumbnail is tappable. Don't sacrifice map space for a full button.
pub(crate) fn expand_mark(c: &mut Canvas, th: &Theme, x: i32, y: i32) {
    c.rect(x - 11, y - 11, 22, 22, th.knob_text);
    icons::draw(c, Icon::Expand, Size::Small, x, y, th.knob);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn controls_clear_each_other_the_turn_and_the_alert() {
        for b in [
            (0, 20, 240, 300),
            (0, 20, 223, 300),
            (0, 87, 240, 183),
            (0, 120, 223, 200),
            (80, 70, 160, 200),
            (0, 170, 160, 150),
            (0, 154, 223, 166),
            (0, 170, 240, 150),
        ] {
            for alert in [None, Some(272), Some(222)] {
                for locate in [false, true] {
                    let controls = Controls::new(b, locate, b.3 == 300, alert);
                    let (x, y, w, h) = controls.area;
                    // All of them or none.
                    let all = 4 + locate as usize + controls.expanded as usize;
                    assert_eq!(controls.targets().count(), if h < 96 { 0 } else { all });
                    assert!(h >= 50 && (h >= 96 || alert == Some(222)));
                    assert!(!Controls::fits(b) || y + h <= alert.unwrap_or(320));
                    if controls.cue_area().is_some() {
                        let with_turn = controls.with_cue(true);
                        assert_eq!(
                            with_turn.hit(P::new((x + w - 22) as f32, (y + 22) as f32)),
                            None
                        );
                        assert!(with_turn
                            .targets()
                            .all(|(button, (_, t, _, _))| button != Button::North && t >= y + 54));
                    }
                    for (key, (l, t, width, height)) in controls.targets() {
                        assert!(width >= 40 && height >= 40);
                        assert!(l >= x && t >= y && l + width <= x + w && t + height <= y + h);
                        for px in [l, l + width / 2, l + width - 1] {
                            for py in [t, t + height / 2, t + height - 1] {
                                assert_eq!(controls.hit(P::new(px as f32, py as f32)), Some(key));
                            }
                        }
                    }
                    for heading in [false, true] {
                        let p = controls.anchor(heading);
                        assert!(inside(controls.area, p) && controls.hit(p).is_none());
                    }
                }
            }
        }
    }
}
