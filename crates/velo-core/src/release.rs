//! The newest release on the internet: what its list says, and the page that offers it.
//!
//! Beside its files a release has a small list for each build: the version, the sizes, and the signature of the firmware.
//! The list is signed as well. Nobody is asked before the rider opens the page, and nothing is fetched before a yes that only
//! a finger or a button can give (see `consent`). The firmware is checked again when it is here, like any other update.
use crate::consent::{age, Age};
use crate::downloads::Auxiliary;
use crate::icons::Icon;
use crate::lang::tr;
use crate::net::Request;
use crate::pages::{button, go, head, info, main, row, size, text, Act, Kind, Page, Row};
use crate::ui::App;
use crate::update::{signature, Proof, MAX_IMAGE, MAX_PART};
use alloc::{boxed::Box, format, string::String, vec::Vec};

pub const RELEASES: &str = "https://github.com/velo-rs/velo-rs/releases";
pub const VARIANTS: [&str; 2] = ["standard", "developer"];
/// Which of the two builds this is. An update does not turn one into the other.
pub const VARIANT: &str = VARIANTS[crate::dev::ENABLED as usize];
/// The same in the program itself, where the tool that signs it looks for it.
pub const MARK: &str = MARKS[crate::dev::ENABLED as usize];
pub const MARKS: [&str; 2] = ["velo-rs build: standard", "velo-rs build: developer"];
/// No list is longer.
pub const MAX_LIST: usize = 1024;
const FIRST: &str = "velo-rs release 1";
const LAST: &str = "signature ";

pub fn list_name(variant: &str) -> String {
    format!("velo-{variant}.list")
}
/// The firmware and its web page, as they are called in a release.
pub fn file_names(variant: &str) -> [String; 2] {
    ["fw", "page"].map(|f| format!("velo-{f}-{variant}.bin"))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Release {
    pub version: String,
    pub image: u32,
    pub signature: [u8; 64],
    pub page: u32,
}
impl Release {
    /// The list, without its own signature.
    pub fn list(variant: &str, version: &str, image: usize, signature: &str, page: usize) -> String {
        format!("{FIRST}\n{variant} {version}\nfirmware {image} {signature}\npage {page}\n")
    }
    /// The last line of the list. `signature` is that of everything above it.
    pub fn end(signature: &str) -> String {
        format!("{LAST}{signature}\n")
    }
    /// What a list says, if it is ours and for this build. Lines that later versions add are passed over.
    pub fn read(d: &[u8], variant: &str, key: &[u8; 32]) -> Result<Self, &'static str> {
        const BAD: &str = "the list of the release is damaged";
        let t = core::str::from_utf8(d).map_err(|_| BAD)?;
        let at = t.rfind(LAST).ok_or(BAD)?;
        let mut proof = Proof::new(&signature(t[at + LAST.len()..].trim_end()).ok_or(BAD)?, key)?;
        proof.add(&d[..at]);
        proof.good()?;
        let mut lines = t[..at].lines();
        if lines.next() != Some(FIRST) {
            return Err("this release needs a newer version first");
        }
        let find = |name: &str| t[..at].lines().skip(1).find_map(|l| l.strip_prefix(name)?.strip_prefix(' '));
        let version = find(variant).ok_or("the release is for the other build")?;
        // It becomes part of an address.
        if version.is_empty() || version.len() > 20 || !version.bytes().all(|b| b.is_ascii_digit() || b == b'.') {
            return Err(BAD);
        }
        let within = |n: &str, most: usize| n.parse::<u32>().ok().filter(|n| (1..=most as u32).contains(n)).ok_or(BAD);
        let (image, sign) = find("firmware").and_then(|l| l.split_once(' ')).ok_or(BAD)?;
        Ok(Release {
            version: version.into(),
            image: within(image, MAX_IMAGE)?,
            signature: signature(sign).ok_or(BAD)?,
            page: within(find("page").ok_or(BAD)?, MAX_PART)?,
        })
    }
    /// Of both files.
    pub fn bytes(&self) -> u32 {
        self.image + self.page
    }
    /// Where its files are. Not at the newest release: there may be a newer one by the time they are fetched.
    pub fn addresses(&self, releases: &str, variant: &str) -> [String; 2] {
        file_names(variant).map(|f| format!("{releases}/download/v{}/{f}", self.version))
    }
}

/// What is known about the newest release.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub(crate) enum News {
    #[default]
    Nothing,
    Asking,
    Here(Box<Release>),
}

impl App<'_> {
    fn newer(&self) -> Option<&Release> {
        match &self.news {
            News::Here(r) if age(&r.version, &self.version) == Age::Newer => Some(r),
            _ => None,
        }
    }
    pub(crate) fn update_row(&self) -> Row {
        if self.releases {
            go("Check for update", String::new(), Page::Update).with(crate::pages::Mark::Icon(Icon::Download))
        } else {
            // Signed with a key of one's own, it takes nothing that is signed with that of the releases.
            info("Updates", "From your computer".into())
        }
    }
    pub(crate) fn update_page(&self) -> Vec<Row> {
        let mut v = Vec::from([head(&format!("vélo-rs {}", self.version))]);
        if let Some(why) = &self.news_note {
            self.paragraph(&mut v, why);
        }
        if self.auxiliary == Some(Auxiliary::Release) {
            let (done, all, _) = self.progress.unwrap_or_default();
            v.push(row(&crate::units::percent(done * 100 / all.max(1)), "", Kind::Progress(done as f32 / all.max(1) as f32), Act::None));
            v.push(button("Stop download", true, Act::StopDownload));
        } else {
            self.wifi_row(&mut v);
            match &self.news {
                News::Asking => v.push(text("Asking GitHub…")),
                News::Here(r) => match self.newer() {
                    Some(r) => v.push(Row { value: size(r.bytes() as u64), ..main(&say!("Install {}", r.version), self.wifi_ready() && !self.downloading(), Act::GetRelease) }),
                    None => v.push(info("Newest release", r.version.clone())),
                },
                News::Nothing if self.wifi_ready() => v.push(button("Try again", true, Act::CheckRelease)),
                News::Nothing => {}
            }
        }
        let note = match (&self.news, self.newer()) {
            (News::Here(_), None) => "The unit is up to date. It asks GitHub only when you open this page.",
            (_, Some(_)) => "The unit restarts by itself. Rides, maps and settings stay.",
            _ => "The unit asks GitHub only when you open this page.",
        };
        self.paragraph(&mut v, note);
        v
    }
    /// The page is open and there is a connection.
    pub(crate) fn check_release(&mut self) {
        if self.news != News::Asking && self.auxiliary != Some(Auxiliary::Release) {
            (self.news, self.news_note) = (News::Asking, None);
            self.send(Request::Release);
        }
    }
    pub(crate) fn on_release(&mut self, r: Result<Box<Release>, String>) {
        match r {
            Ok(r) => self.news = News::Here(r),
            Err(why) => {
                self.news = News::Nothing;
                self.no_release(&why);
            }
        }
    }
    /// Why the update did not come, or was not installed.
    pub fn no_release(&mut self, why: &str) {
        let mut c = tr(why).chars();
        self.news_note = c.next().map(|f| format!("{}{}{}", f.to_uppercase(), c.as_str(), crate::lang::stop()));
        self.dirty = true;
    }
    /// Opens the page, as from the menu.
    pub fn open_update(&mut self) {
        self.perform(self.update_row(), 0);
    }
    pub fn want_release(&mut self, now: u32) {
        let Some(r) = self.newer().cloned() else { return };
        self.news_note = None;
        match self.no_update_now() {
            Some(why) => self.no_release(why),
            None => self.ask_release(&r.version, r.bytes(), now),
        }
    }
    /// There was a yes.
    pub(crate) fn get_release(&mut self) {
        let Some(r) = self.newer().cloned() else { return };
        if let Some(why) = self.no_update_now() {
            return self.no_release(why);
        }
        (self.progress, self.auxiliary, self.dirty) = (Some((0, r.bytes() as usize / 1000, 0)), Some(Auxiliary::Release), true);
        self.send(Request::GetRelease(Box::new(r)));
    }
}

#[cfg(test)]
mod tests;
