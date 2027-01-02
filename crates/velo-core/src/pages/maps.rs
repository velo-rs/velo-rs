//! What the pages of the maps say: what is there, what can be downloaded, and what can be deleted.
use crate::lang::num;
use super::*;

impl App<'_> {
    pub(super) fn maps_page(&self) -> Vec<Row> {
        let percent = self.progress.map(|(d, t, _)| crate::units::percent(d * 100 / t.max(1)));
        let Some(s) = &self.storage else { return vec![text("Storage unavailable.")] };
        let used = s.total.saturating_sub(s.free);
        let mut v = vec![row("Storage", say!("{} free", size(s.free)), Kind::Progress(used as f32 / s.total.max(1) as f32), Act::Open(Page::Storage))];
        if let Some(p) = &percent {
            let waiting = self.queue.len() + self.updates.len();
            let more = if waiting == 0 { String::new() } else { say!(", {} waiting", waiting) };
            let page = self.getting.as_ref().map_or(Page::Download, |g| Page::Whole(g.w.id.clone()));
            v.push(go("Downloading", format!("{p}{more}"), page));
        }
        if let Some(a) = &self.arriving {
            let left = a.minutes.map_or(String::new(), |m| say!(", {} min", m));
            v.push(go("Receiving", format!("{}{left}", crate::units::percent(a.percent())), Page::Web));
        }
        if !s.maps.is_empty() || !s.regions.is_empty() {
            v.push(head("Downloaded"));
        }
        v.extend(self.regions_in("").map(|r| two("", self.region_state(r), Page::Region(r.id.clone())).named(&r.name)));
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
    pub(super) fn add_maps_page(&self) -> Vec<Row> {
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
            v.push(go("Route maps", if n == 0 { "Downloaded".into() } else { say!("{} missing", n) }, Page::RouteMaps));
        }
        v.push(go("Country or region", String::new(), Page::Regions(String::new())));
        self.wifi_row(&mut v);
        v.push(head("From a computer"));
        v.push(go("By Wi-Fi", String::new(), Page::Web));
        v.push(go("By USB cable", String::new(), Page::Cable));
        self.paragraph(&mut v, "For large regions, prepare the maps on a computer to save time.");
        v
    }
    pub(super) fn route_maps_page(&self) -> Vec<Row> {
        let percent = self.progress.map(|(d, t, _)| crate::units::percent(d * 100 / t.max(1)));
        let Some(n) = &self.nav else { return vec![text("No active route.")] };
        let missing = self.route_squares();
        let mut v = vec![line(n.route.name.clone())];
        if self.progress.is_some() {
            v.push(go("Downloading", percent.clone().unwrap_or_default(), Page::Maps));
        }
        self.wifi_row(&mut v);
        if missing.is_empty() {
            v.push(text("All maps of this route are here."));
        } else {
            v.push(row("Download corridor", self.along_text(), Kind::Main(self.along_plan().is_some() && self.wifi_ready()), Act::AlongRoute));
            self.paragraph(&mut v, &say!("Covers {} km on each side. Download full maps for longer detours.", num(CORRIDOR_KM, 0)));
            v.push(head("Full maps"));
            v.extend(missing.iter().map(|s| go(&self.square_title(*s), if self.queue.contains(s) { "Waiting" } else { "" }.into(), Page::Square(*s))));
        }
        v
    }
    pub(super) fn regions_page(&self, parent: &str) -> Vec<Row> {
        let mut v = Vec::new();
        if self.regions.is_empty() {
            self.wifi_row(&mut v);
            v.push(text(self.region_note.clone().unwrap_or("Reading the list…".into())));
            self.paragraph(&mut v, "Connect to Wi-Fi once to save the region list.");
            return v;
        }
        if let Some(r) = self.regions.iter().find(|r| r.id == *parent && !r.parent.is_empty()) {
            v.push(go(&say!("All of {}", r.name), String::new(), Page::Region(r.id.clone())));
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
    pub(super) fn region_page(&self, id: &str) -> Vec<Row> {
        if self.outline.as_ref().is_some_and(|o| o.id == *id) {
            return vec![];
        }
        let mut v = Vec::new();
        self.wifi_row(&mut v);
        v.push(text(self.region_note.clone().unwrap_or("Reading the outline…".into())));
        v
    }
    pub(super) fn region_more_page(&self, id: &str) -> Vec<Row> {
        let squares = self.region_squares(id);
        let (here, all) = (self.squares_here(id, squares), squares.len());
        let sum = self.storage.as_ref().and_then(|s| s.sum(id));
        let own = sum.map_or(0, |s| s.goes);
        let complete = self.region_complete(id, squares);
        let mut v = vec![info("Map squares", say!("{} of {}", here, all))];
        if let Some((n, of)) = self.region_parts(id) {
            v.insert(0, info("Complete regions", say!("{} of {}", n, of)));
        }
        if let Some(d) = sum.map(|s| s.oldest).filter(|d| *d > 0 && *d < u32::MAX) {
            v.push(info("Oldest map", month(d)));
        }
        if !complete {
            v.push(go(if self.region_begun(id, squares) { "Resume download" } else { "Download region" }, String::new(), Page::Whole(id.into())));
        }
        if here > 0 {
            v.push(button("Check for updates", self.progress.is_none() && self.wifi_ready(), Act::GetWhole(id.into(), true)));
        }
        self.wifi_row(&mut v);
        let inner = self.regions_in(id).count();
        if own > 0 {
            v.push(go(if inner > 0 { "Delete all maps" } else { "Delete maps" }, size(own), Page::DeleteRegions(vec![id.into()])));
            if inner > 1 {
                v.push(go("Delete some regions", String::new(), Page::PickRegions(id.into())));
            }
        } else if sum.is_some() {
            v.push(button("Remove from list", true, Act::ForgetRegion(id.into())));
        }
        if inner > 0 {
            v.push(head("Regions"));
            v.extend(self.regions_in(id).map(|r| two("", self.region_state(r), Page::Region(r.id.clone())).named(&r.name)));
        }
        v
    }
    pub(super) fn pick_regions_page(&self, of: &str) -> Vec<Row> {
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
            n => say!("Delete {}", count(n, "region")),
        };
        let bytes: u64 = if ids.is_empty() { 0 } else { s.only_of(&ids).iter().map(|m| m.bytes).sum() };
        let ready = !ids.is_empty() && self.progress.is_none();
        v.push(row(&label, if self.progress.is_some() { "Wait".into() } else if bytes > 0 { size(bytes) } else { String::new() }, Kind::Main(ready), Act::Open(Page::DeleteRegions(ids))));
        v
    }
    pub(super) fn delete_regions_page(&self, ids: &[String]) -> Vec<Row> {
        let Some(s) = &self.storage else { return vec![text("Storage unavailable.")] };
        let maps = s.only_of(ids);
        let all = maps.len() == s.maps.len();
        let mut v = vec![head(&format!("{}, {}", if all { say!("All {}", count(maps.len(), "map")) } else { count(maps.len(), "map") }, size(maps.iter().map(|m| m.bytes).sum())))];
        let names = ids.iter().map(|id| s.regions.iter().find(|r| r.id == *id).map_or("Single maps", |r| &r.name));
        const FEW: usize = 5;
        let shown = if ids.len() > FEW { FEW - 1 } else { FEW };
        v.extend(names.take(shown).map(|n| info(n, String::new())));
        if ids.len() > shown {
            v.push(info(&say!("and {} more", ids.len() - shown), String::new()));
        }
        answers(&mut v, "Cancel", "Delete maps", self.progress.is_none(), Act::DeleteRegions(ids.to_vec()));
        self.paragraph(&mut v, if all { "Navigation needs maps. Your saved routes and rides will stay." } else { "Maps shared with other regions will stay." });
        v
    }
    pub(super) fn whole_region_page(&self, id: &str) -> Vec<Row> {
        let mut v = Vec::new();
        if let Some((w, minutes)) = self.getting.as_ref().filter(|g| g.w.id == *id).map(|g| (&g.w, g.minutes)) {
            if w.kb.1 == 0 {
                v.push(text(if w.details { "Reading more details…" } else { "Asking the server…" }));
            } else {
                v.push(row(&say!("{} of {} MB", w.kb.0 / 1000, w.kb.1.div_ceil(1000)), format!("{}%", w.kb.0 as u64 * 100 / w.kb.1 as u64), Kind::Progress(w.kb.0 as f32 / w.kb.1 as f32), Act::None));
                v.push(info("Map squares", say!("{} of {}", w.squares.0, w.squares.1)));
            }
            if w.relief.1 > 0 {
                v.push(info("Elevation", say!("{} of {}", w.relief.0, w.relief.1)));
            }
            if w.part.1 > 1 {
                v.push(info("Part", say!("{} of {}", w.part.0, w.part.1)));
                v.push(line(w.name.clone()));
            }
            if let Some(m) = minutes {
                v.push(info(if w.part.1 > 1 { "Time for this part" } else { "Time left" }, if m < 60 { say!("{} min", m) } else { format!("{}:{:02} h", m / 60, m % 60) }));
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
            v.push(info("Complete regions", say!("{} of {}", n, of)));
        }
        v.push(info("Map squares", say!("{} of {}", here, all)));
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
        v.push(row(what, note, Kind::Main(self.wifi_ready() && note.is_empty()), Act::GetWhole(id.into(), complete)));
        self.paragraph(&mut v, "Geofabrik sends the full region even for a partial download. You can stop and resume later.");
        v
    }
    pub(super) fn square_page(&self, s: (u32, u32)) -> Vec<Row> {
        let files = self.storage.as_ref().map_or(vec![], |x| x.square(s));
        let state = self.square_state(s);
        let [lat, lon] = extent(s);
        let mut v = vec![text(self.square_title(s))];
        let waiting = self.queue.contains(&s);
        if self.loading(s) {
            let (d, t, b) = self.progress.unwrap_or_default();
            v.push(row(&say!("{} of {} tiles", d, t), size(b as u64), Kind::Progress(d as f32 / t.max(1) as f32), Act::None));
            v.push(button("Stop download", true, Act::StopDownload));
        } else {
            self.wifi_row(&mut v);
            let what = match state {
                SquareState::Missing => "Download",
                SquareState::Part(_) => "Resume download",
                SquareState::Here => "Download again",
            };
            let note = if self.storage.is_none() { "No storage" } else if waiting { "Waiting" } else { "" };
            v.push(row(what, note, Kind::Main(self.wifi_ready() && note.is_empty()), Act::GetSquare(s)));
        }
        if !files.is_empty() {
            v.push(info("Size", size(files.iter().map(|m| m.bytes).sum())));
            v.push(info("Map date", day(files[0].date)));
            v.push(go("Delete map", String::new(), Page::DeleteSquare(s)));
        }
        v.push(info("Latitude", lat));
        v.push(info("Longitude", lon));
        self.paragraph(&mut v, "A map square is about 55 km wide and takes 5 to 40 MB.");
        v
    }
    pub(super) fn delete_square_page(&self, s: (u32, u32)) -> Vec<Row> {
        let mut v = vec![text(self.square_title(s))];
        answers(&mut v, "Cancel", "Delete map", !self.loading(s), Act::DeleteSquare(s));
        v
    }
    pub(super) fn single_maps_page(&self) -> Vec<Row> {
        let maps = self.storage.iter().flat_map(|s| s.single());
        let mut v: Vec<Row> = maps
            .map(|m| match m.square {
                Some(s) => two(m.title(), format!("{}, {}", size(m.bytes), month(m.date)), Page::Square(s)),
                None => two("", size(m.bytes), Page::Map(m.name.clone())).named(&m.name),
            })
            .collect();
        if v.is_empty() {
            v.push(text("No maps downloaded."));
        }
        v
    }
    pub(super) fn map_file_page(&self, name: &str) -> Vec<Row> {
        let Some(m) = self.storage.iter().flat_map(|s| &s.maps).find(|m| m.name == *name) else {
            return vec![text("Map unavailable.")];
        };
        let mut v = vec![line(m.name.clone())];
        if m.km.0 > 0.0 {
            v.push(info("Area", say!("{} x {} km", num(m.km.0, 0), num(m.km.1, 0))));
            v.push(info("Map date", day(m.date)));
        } else {
            v.push(text("This map cannot be opened."));
        }
        v.push(info("Size", size(m.bytes)));
        v.push(go("Delete map", String::new(), Page::DeleteMap(m.name.clone())));
        v
    }
    pub(super) fn delete_map_page(&self, name: &str) -> Vec<Row> {
        let mut v = vec![text(name)];
        answers(&mut v, "Cancel", "Delete map", true, Act::DeleteMap(name.into()));
        v
    }
    pub(super) fn download_page(&self) -> Vec<Row> {
        match self.progress {
            Some((done, total, bytes)) => {
                let what = match self.auxiliary {
                    Some(Auxiliary::Letters) => "More letters".into(),
                    Some(Auxiliary::Release) => "Update".into(),
                    Some(Auxiliary::Heights) => say!("Elevation: {} of {}", done, total),
                    None => say!("{} of {} tiles", done, total),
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
            return say!("Missing, {}", count(r.squares.len(), "square"));
        }
        let what = if sum.complete { "Downloaded".into() } else { say!("{} of {}", sum.here, r.squares.len()) };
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
            Some(p) => say!("{} tiles", p.tiles.len()),
            None => "Too long".into(),
        }
    }

    /// What has to do with maps and their downloads.
    pub(super) fn perform_maps(&mut self, a: Act, now: u32) {
        match a {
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
            Act::GetLetters(what) => self.get_letters(what, now),
            Act::CheckRelease => self.check_release(),
            Act::GetRelease => self.want_release(now),
            Act::DeleteLetters => self.send(Request::DeleteLetters),
            Act::DeleteMap(n) => {
                self.send(Request::DeleteMaps(vec![n]));
                // Past the page of the map, which is gone.
                self.back(false);
                self.back(false);
            }
            Act::DeleteStockMap(n) => {
                self.send(Request::DeleteStockMap(n));
                self.back(false);
            }
            other => self.perform_unit(other, now),
        }
    }
}

/// "Dec 2026"
fn month(date: u32) -> String {
    let (_, m, y) = calendar(date);
    say!("{} {}", month_name(m), y)
}
/// "14 Dec 2026"
fn day(date: u32) -> String {
    let (d, m, y) = calendar(date);
    say!("{} {} {}", d, month_name(m), y)
}
fn month_name(m: u32) -> &'static str {
    tr(MONTHS[(m as usize).clamp(1, 12) - 1])
}
/// "1 map", "12 maps".
fn count(n: usize, what: &str) -> String {
    match (what, n) {
        ("map", 1) => say!("1 map"),
        ("map", _) => say!("{} maps", n),
        ("region", 1) => say!("1 region"),
        ("region", _) => say!("{} regions", n),
        (_, 1) => say!("1 square"),
        _ => say!("{} squares", n),
    }
}
