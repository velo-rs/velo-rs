//! What the unit says with its buzzer. The co-processor knows 28 tones and nothing else, not even how loud. Each
//! thing has the tone that the stock firmware plays for it, or for what comes nearest: the calls to its buzzer were
//! looked up in it. Some tones are silent on this model, although it plays them: the openvelo project has recorded all
//! of them on a CC700 Pro.
use crate::dev::Setting;
use crate::net::Request;
use crate::ui::App;

/// Tones that cannot be heard on a CC700 Pro.
pub const SILENT: [u8; 5] = [19, 24, 25, 26, 27];

/// In order of urgency: of two at the same time, the later one in this list is heard.
///
/// What the rider has just done themselves gets no more than a click. What can wait has one tone for all of it. The way
/// has its own, and only what cannot wait beeps several times.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Sound {
    /// The answer to a press: paused, going on, sound switched on.
    Tap,
    /// Laps, reminders, questions, and messages on the iPhone.
    Note,
    /// Somebody calls the iPhone.
    Ring,
    /// A way was found, and it is time to look at it.
    Found,
    /// The first position after the start.
    Fix,
    /// The ride begins.
    Go,
    /// The ride is over and kept.
    Done,
    /// Whether to switch off, or that it is about to.
    Off,
    Arrived,
    Turn,
    TurnNow,
    Bend,
    BendNow,
    /// Off the route, or against its direction.
    Lost,
    /// A car comes from behind, or one that is fast.
    Car,
    CarFast,
}
impl Sound {
    pub const ALL: [Sound; 16] = {
        use Sound::*;
        [Tap, Note, Ring, Found, Fix, Go, Done, Off, Arrived, Turn, TurnNow, Bend, BendNow, Lost, Car, CarFast]
    };
    /// The tones, one after the other. 0 is a click, 11 and 12 two beeps, 5 and 15 three.
    pub fn tones(self) -> &'static [u8] {
        match self {
            Sound::Tap => &[0],
            Sound::Note => &[8],
            Sound::Ring => &[9],
            Sound::Found => &[4],
            Sound::Fix => &[23],
            Sound::Go => &[6],
            Sound::Done => &[3],
            Sound::Off => &[7],
            Sound::Arrived => &[2],
            Sound::Turn => &[1],
            Sound::TurnNow => &[1, 1],
            Sound::Bend => &[11],
            Sound::BendNow => &[5],
            Sound::Lost => &[20],
            Sound::Car => &[12],
            Sound::CarFast => &[15],
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Sound::Tap => "pause and go on",
            Sound::Note => "laps, reminders, messages",
            Sound::Ring => "a call on the iPhone",
            Sound::Found => "a way was found",
            Sound::Fix => "the GPS has a position",
            Sound::Go => "the ride begins",
            Sound::Done => "the ride is saved",
            Sound::Off => "switching off",
            Sound::Arrived => "you are there",
            Sound::Turn => "a turn is near",
            Sound::TurnNow => "turn now",
            Sound::Bend => "a sharp bend",
            Sound::BendNow => "too fast for the bend",
            Sound::Lost => "off the route",
            Sound::Car => "a car behind (radar)",
            Sound::CarFast => "a fast car behind (radar)",
        }
    }
    /// What a tone is used for, for the list of tones on the web page.
    pub fn of(tone: u8) -> Option<&'static str> {
        Self::ALL.iter().find(|s| s.tones()[0] == tone).map(|s| s.name()).or(SILENT.contains(&tone).then_some("silent"))
    }
}

impl<'a> App<'a> {
    pub(crate) fn play(&mut self, s: Sound) {
        self.saver.said = true;
        if self.settings.on(Setting::Sound) {
            self.send(Request::Play(s));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn different_things_sound_different() {
        for (i, a) in Sound::ALL.iter().enumerate() {
            assert!(a.tones().iter().all(|t| *t < 28 && !SILENT.contains(t)) && !a.name().is_empty());
            assert!(Sound::ALL[..i].iter().all(|b| b < a && b.tones() != a.tones()), "{a:?}");
        }
        assert_eq!((Sound::Tap.tones(), Sound::of(0), Sound::of(1), Sound::of(26), Sound::of(16)), (&[0u8][..], Some("pause and go on"), Some("a turn is near"), Some("silent"), None));
    }
}
