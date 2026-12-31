//! What the pages of this ride and of saved rides say.
use super::*;

impl App<'_> {
    pub(super) fn this_ride_page(&self) -> Vec<Row> {
        let u = self.units();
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
        v.push(button("Back to start", start.is_some(), Act::Seek(Aim::Place(start.unwrap_or_default(), crate::saved::BEGAN.into()))));
        v
    }
    pub(super) fn end_ride_page(&self) -> Vec<Row> {
        let u = self.units();
        let r = &self.ride;
        let mut v = vec![head(&say!("{} in {}", u.length(r.metres), span(r.moving_ms)))];
        if self.storage.is_none() {
            self.paragraph(&mut v, "Storage unavailable. Cannot save this ride.");
        } else if r.metres < crate::record::MIN_SAVE_M {
            self.paragraph(&mut v, &say!("Ride at least {} to save.", u.distance(crate::record::MIN_SAVE_M)));
        } else {
            v.push(main("Save ride", true, Act::Do(Action::Finish)));
        }
        v.push(button("Cancel", true, Act::Back));
        if self.own_ride() {
            v.push(go("Discard ride", String::new(), Page::DiscardRide));
        }
        v
    }
    pub(super) fn discard_ride_page(&self) -> Vec<Row> {
        let u = self.units();
        let mut v = vec![text(say!("{} in {}", u.length(self.ride.metres), span(self.ride.moving_ms))), text(FOR_GOOD)];
        answers(&mut v, "Keep ride", "Discard ride", self.own_ride(), Act::EndRide(false));
        v
    }
    pub(super) fn rides_page(&self) -> Vec<Row> {
        let u = self.units();
        let Some(s) = &self.storage else { return vec![text("Storage unavailable.")] };
        let mut v = Vec::new();
        if s.rides.is_empty() {
            v.push(text("No saved rides."));
        }
        if s.stock_rides > 0 {
            v.push(main(&if s.stock_rides == 1 { "Copy 1 stock ride".into() } else { say!("Copy {} stock rides", s.stock_rides) }, true, Act::TakeRides));
        }
        if !s.rides.is_empty() {
            v.push(go("Totals", String::new(), Page::Totals));
        }
        v.extend(s.rides.iter().map(|r| two(&day_of(&r.name), say!("{}, {}, {} up", u.length(r.metres), span(r.moving_ms), u.height(r.climbed)), Page::RideFile(r.name.clone()))));
        self.paragraph(&mut v, "To save rides as FIT files, open Settings > Web page.");
        v
    }
    pub(super) fn ride_file_page(&self, name: &str) -> Vec<Row> {
        let u = self.units();
        let Some(r) = self.storage.iter().flat_map(|s| &s.rides).find(|r| r.name == *name) else {
            return vec![text("Ride unavailable.")];
        };
        let mut v = vec![head(&day_of(name))];
        let story = self.story.as_ref().filter(|s| s.name == *name);
        match story.map(|s| &s.what) {
            Some(Ok(t)) => self.story_rows(&mut v, t, button("Repeat ride", true, Act::RideAgain(name.into()))),
            s => {
                v.push(text(s.map_or("Reading it…", |s| s.as_ref().err().map_or("", |e| e))));
                v.extend(crate::story::grid(&[vec![("Distance", u.length(r.metres)), ("Riding time", span(r.moving_ms))], vec![("Climbed", u.height(r.climbed))]]));
                v.push(button("Repeat ride", true, Act::RideAgain(name.into())));
            }
        }
        v.push(go("Delete ride", String::new(), Page::DeleteRide(name.into())));
        v
    }
    pub(super) fn delete_ride_page(&self, name: &str) -> Vec<Row> {
        let u = self.units();
        let mut v = vec![text(day_of(name)), text(FOR_GOOD)];
        if let Some(r) = self.storage.iter().flat_map(|s| &s.rides).find(|r| r.name == *name) {
            v.insert(1, text(say!("{} in {}", u.length(r.metres), span(r.moving_ms))));
        }
        answers(&mut v, "Cancel", "Delete ride", true, Act::DeleteRide(name.into()));
        v
    }
}
