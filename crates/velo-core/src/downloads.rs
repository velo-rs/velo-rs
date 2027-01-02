//! Schedules downloads of maps, heights and fonts, and reports what has arrived from a computer.
use crate::net::{Request, Whole, Wifi};
use crate::online::Plan;
use crate::pages::Page;
use crate::storage::SquareState;
use crate::ui::App;
use alloc::{boxed::Box, string::String, vec::Vec};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Auxiliary {
    Heights,
    Letters,
    Release,
}

/// So many squares may wait for their turn. Each of them was asked for by hand.
const MOST_WAITING: usize = 4;
/// So often a download is begun again by itself without getting any further.
const MOST_TRIES: u32 = 4;

/// The download of all of a region: how it is going, and when its present part began, with how many kilobytes.
pub(crate) struct Getting {
    pub w: Whole,
    began: u32,
    from: u32,
    /// What is left, once that can be told.
    pub minutes: Option<u32>,
}
/// Maps from a computer. Kilobytes so far, and all.
pub(crate) struct Arriving {
    pub kb: (u32, u32),
    began: u32,
    from: u32,
    pub minutes: Option<u32>,
}
impl Arriving {
    pub fn percent(&self) -> usize {
        (self.kb.0 as u64 * 100 / self.kb.1.max(1) as u64) as usize
    }
}
/// How long the rest takes, when `got` took so many milliseconds. Not before that can be told.
fn minutes_left(took: u32, got: u32, rest: u32) -> Option<u32> {
    (took > 20_000 && got > 1000).then(|| (took as u64 * rest as u64 / got as u64 / 60_000) as u32 + 1)
}

impl App<'_> {
    /// Fetches a square, or puts it in the queue. Every square is one download that the user asked for.
    pub fn get_square(&mut self, s: (u32, u32), now: u32) {
        if self.loading(s) || self.queue.contains(&s) {
            return;
        }
        if self.progress.is_some() {
            if self.queue.len() < MOST_WAITING {
                self.queue.push_back(s);
            } else {
                self.say("Too many map squares waiting", now);
            }
        } else {
            let plan = Plan::square(s);
            let plan = if let SquareState::Part(n) = self.square_state(s) { plan.rest(n as usize) } else { plan };
            self.fetching = Some(s);
            self.download(plan);
        }
        self.dirty = true;
    }
    pub(crate) fn open_whole(&mut self, id: String) {
        self.open_page(Page::Whole(id));
        self.fetch_for_page();
    }
    /// How much all of a region would be.
    pub fn ask_size(&mut self, id: String) {
        self.whole_size = None;
        self.send(Request::WholeSize(id));
    }
    /// Fetches all of a region. It is one download that the user asked for, of one file made for that.
    pub fn get_whole(&mut self, id: String, update: bool, now: u32) {
        if self.progress.is_some() {
            return self.say("Another download is running", now);
        }
        self.progress = Some((0, 0, 0));
        self.getting = Some(Getting { w: Whole { id: id.clone(), ..Whole::default() }, began: now, from: 0, minutes: None });
        self.send(Request::Whole { id, update });
        self.dirty = true;
    }
    /// Looks for newer maps, region by region.
    pub fn update_all(&mut self, now: u32) {
        if self.progress.is_some() {
            return self.say("Another download is running", now);
        }
        let Some(s) = &self.storage else { return };
        // A country whose regions are on the list themselves need not be asked for as well.
        let single = |r: &&crate::storage::RegionFile| r.parts.1 == 0;
        let listed: alloc::collections::BTreeSet<(u32, u32)> = s.regions.iter().filter(single).flat_map(|r| r.squares.iter().copied()).collect();
        let v: Vec<String> = s.regions.iter().filter(|r| s.here(&r.id, &r.squares).iter().any(|q| single(r) || !listed.contains(q))).map(|r| r.id.clone()).collect();
        self.updates = v.into();
        if let Some(id) = self.updates.pop_front() {
            self.get_whole(id, true, now);
        }
    }
    /// The heights for all maps that are here without them.
    pub fn get_heights(&mut self, now: u32) {
        if self.progress.is_some() {
            return self.say("Another download is running", now);
        }
        (self.progress, self.auxiliary) = (Some((0, 0, 0)), Some(Auxiliary::Heights));
        self.send(Request::Heights);
        self.dirty = true;
    }
    /// Goes on with what a restart or a lost connection has interrupted, unless it never gets any further.
    pub(crate) fn step_downloads(&mut self, now: u32) {
        let due = |t: u32| now.wrapping_sub(t) < u32::MAX / 2;
        if !self.resume_at.is_some_and(due) || self.progress.is_some() || !matches!(self.wifi, Wifi::Online(_)) {
            return;
        }
        self.resume_at = None;
        let job = self.storage.as_ref().and_then(|s| s.job.clone());
        if let Some(j) = job.filter(|j| j.tries < MOST_TRIES) {
            self.get_whole(j.id, j.update, now);
            self.say("Map download resumed", now);
        }
    }
    pub(crate) fn on_whole(&mut self, w: Whole, now: u32) {
        let Some(g) = self.getting.as_mut().filter(|g| g.w.id == w.id) else { return };
        if g.w.part != w.part || g.w.kb.1 != w.kb.1 {
            (g.began, g.from) = (now, w.kb.0);
        }
        let (took, got, rest) = (now.wrapping_sub(g.began), w.kb.0.saturating_sub(g.from), w.kb.1.saturating_sub(w.kb.0));
        g.minutes = minutes_left(took, got, rest);
        self.progress = Some((w.kb.0 as usize, w.kb.1 as usize, 0));
        g.w = w;
    }
    pub(crate) fn on_arriving(&mut self, kb: Option<(u32, u32)>, now: u32) {
        let Some(kb) = kb else {
            if let Some(a) = self.arriving.take() {
                self.say(&if a.kb.0 >= a.kb.1 { "All maps received".into() } else { say!("Maps stopped at {}%", a.percent()) }, now);
                // What has arrived is there, also if there is no more of it.
                self.request_storage();
            }
            return;
        };
        let a = self.arriving.get_or_insert(Arriving { kb, began: now, from: kb.0, minutes: None });
        if a.kb.1 != kb.1 {
            (a.began, a.from) = (now, kb.0);
        }
        a.kb = kb;
        a.minutes = minutes_left(now.wrapping_sub(a.began), kb.0.saturating_sub(a.from), kb.1.saturating_sub(kb.0));
    }
    /// How far a download is, or what a computer is sending, in percent.
    pub(crate) fn coming(&self) -> Option<usize> {
        self.progress.map(|(d, t, _)| d * 100 / t.max(1)).or_else(|| self.arriving.as_ref().map(|a| a.percent()))
    }
    pub(crate) fn download(&mut self, plan: Plan) {
        self.progress = Some((plan.skipped, plan.skipped + plan.tiles.len(), 0));
        self.send(Request::Download(Box::new(plan)));
    }

    pub(crate) fn finish_download(&mut self, result: Result<String, String>, now: u32) {
        let Some((done, total, _)) = self.progress.take() else { return };
        self.fetching = None;
        self.request_storage();
        if self.getting.take().is_some() {
            if let Some(id) = self.updates.pop_front() {
                return self.get_whole(id, true, now);
            }
            if result.is_err() {
                self.resume_at = Some(now.wrapping_add(60_000));
            }
            if matches!(self.pages.last().map(|p| &p.page), Some(Page::Whole(_))) {
                self.fetch_for_page();
            }
            self.say(result.as_ref().unwrap_or_else(|e| e), now);
        } else if let Some(what) = self.auxiliary.take() {
            self.chinese_next &= result.is_ok();
            match &result {
                // The next that happens is its installation.
                Ok(_) if what == Auxiliary::Release => {}
                r => self.say(r.as_ref().unwrap_or_else(|e| e), now),
            }
        } else {
            match result {
                Ok(name) => {
                    let percent = done * 100 / total.max(1);
                    let title = if crate::storage::square_of(&name).is_some() { name.rsplit_once(' ').map_or("", |n| n.0) } else { &name };
                    let message = if done == total && total > 0 { say!("{} is ready", title) } else { say!("{}: {}% is here", title, percent) };
                    self.say(&message, now);
                }
                Err(why) => {
                    self.queue.clear();
                    return self.say(&why, now);
                }
            }
        }
        if let Some(square) = self.queue.pop_front() {
            self.get_square(square, now);
        }
    }

    pub fn stop_download(&mut self) {
        self.queue.clear();
        self.updates.clear();
        self.send(Request::StopDownload);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::net::NetEvent;
    use crate::ui::tests::requests;

    #[test]
    fn a_square_with_one_tile_missing_is_still_incomplete() {
        let mut a = App::new(Vec::new(), None);
        let plan = Plan::square((264, 181));
        let total = plan.tiles.len();
        a.download(plan);
        a.on_net(NetEvent::Progress { done: total - 1, total, bytes: 42 }, 1000);
        a.on_net(NetEvent::Finished(Ok("Town".into())), 1001);
        assert_eq!(a.message.unwrap().0, "Town: 99% is here");
    }

    #[test]
    fn queued_maps_follow_a_font_or_height_download() {
        let letters: fn(&mut App, u32) = |a, now| a.get_letters(crate::pages::For::Messages, now);
        for start in [letters, |a, now| a.get_heights(now)] {
            let mut app = App::new(Vec::new(), None);
            start(&mut app, 0);
            let square = (265, 181);
            app.get_square(square, 500);
            app.get_square(square, 600);
            assert_eq!(app.queue.len(), 1);
            requests(&mut app);

            app.on_net(NetEvent::Finished(Ok("Done".into())), 1000);
            let pending = requests(&mut app);
            assert!(matches!(&pending[..], [Request::LookAtStorage, Request::Download(plan)] if plan.square == Some(square)));
            assert!(app.queue.is_empty() && app.auxiliary.is_none() && app.loading(square));

            app.get_square((266, 181), 1500);
            app.stop_download();
            app.on_net(NetEvent::Finished(Err("Stopped".into())), 2000);
            assert_eq!(requests(&mut app), [Request::StopDownload, Request::LookAtStorage]);
            assert!(app.queue.is_empty() && !app.downloading());
        }
    }
}
