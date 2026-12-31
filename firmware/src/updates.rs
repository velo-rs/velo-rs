//! New versions that come over the web page or from the internet. Nothing is taken in, and nothing installed, without a yes on the
//! screen.
use crate::*;
use velo_core::consent::Answer;
use web_page::{Permission, Upload};

/// The key that updates have to be signed with; `ota keygen` makes it, and its other half in `keys/`.
pub fn update_key() -> [u8; 32] {
    let hex = include_str!("../ota.pub").trim().as_bytes();
    let mut k = [0; 32];
    for (b, h) in k.iter_mut().zip(hex.chunks_exact(2)) {
        *b = std::str::from_utf8(h).ok().and_then(|h| u8::from_str_radix(h, 16).ok()).unwrap_or(0);
    }
    k
}

impl Unit {
    /// Checks an update and, if it is good, asks the rider about it, unless that has been done.
    #[inline(never)]
    pub fn update(&mut self, mut up: Upload) {
        let checked = match self.app.no_update_now() {
            Some(why) => Err(why),
            None => velo_core::update::check(&mut *up.image, &up.signature, &update_key()),
        };
        let version = match checked {
            Ok(v) => v,
            Err(why) => {
                log!("update refused: {why}");
                HUB.decide(Err(why.into()));
                if up.agreed {
                    self.app.no_release(why);
                    self.app.say("Update not installed", now_ms());
                }
                return self.app.on_net(NetEvent::Update(None), now_ms());
            }
        };
        log!("an update to {version} is here, {} bytes{}", up.image.size(), if up.agreed { "" } else { "; asking on the screen" });
        if !up.agreed {
            self.app.ask_consent(&version, &up.from, now_ms());
        }
        self.offered = Some((up, version));
    }

    /// Installs the update that waits, if that has been answered with yes, and restarts. `show` puts a screen up.
    #[inline(never)]
    pub fn answered(&mut self, mut show: impl FnMut(&mut App<'static>)) {
        let agreed = self.offered.as_ref().is_some_and(|(up, _)| up.agreed);
        let Some(answer) = agreed.then_some(Answer::Yes).or_else(|| self.app.take_consent()) else { return };
        let Some((mut up, version)) = self.offered.take() else { return };
        if let Some(why) = answer.refusal() {
            log!("update to {version}: {why}");
            HUB.decide(Err(why.into()));
            return self.app.on_net(NetEvent::Update(None), now_ms());
        }
        log!("update to {version} accepted on the unit");
        HUB.decide(Ok(format!("accepted {version}")));
        // Time for the answer to get out, and for the page to come back by itself after the restart.
        self.app.set_resume(true);
        self.app.save_ride();
        self.perform();
        let _ = self.net.settle().recv_timeout(Duration::from_secs(5));
        self.app.on_net(NetEvent::Update(Some(100)), now_ms());
        show(&mut self.app);
        std::thread::sleep(Duration::from_millis(600));
        // Erasing old flash can take many times as long as usual.
        guard::busy(120_000);
        match flash::install(&mut *up.image, &up.signature, &update_key()) {
            Ok(()) => {
                log!("installed; restarting");
                std::thread::sleep(Duration::from_millis(300));
                // SAFETY: everything is written; nothing needs closing.
                unsafe { esp_restart() };
            }
            Err(e) => {
                // This copy still runs from memory, so there is another chance as long as it stays on.
                log!("update failed: {e}. Do not turn off the unit; try again.");
                self.app.on_net(NetEvent::Update(None), now_ms());
                self.app.say("Update failed: try again", now_ms());
                HUB.not_installed();
            }
        }
    }
}

/// A question of the web page that waits for an answer on the screen.
#[derive(Default)]
pub struct Asked(Option<Permission>);
impl Asked {
    /// Puts the next one on the screen, and passes on what the rider says to it.
    pub fn step(&mut self, u: &mut Unit, now: u32) {
        if self.0.is_none() && u.offered.is_none() {
            if let Some(p) = HUB.take_permission() {
                if let Some(why) = u.app.no_update_now() {
                    p.decide(Err(why));
                } else if !u.app.web_page_on() {
                    p.decide(Err("the web page is off"));
                } else {
                    u.app.ask_upload(p.page, p.bytes, &p.from, now);
                    self.0 = Some(p);
                }
            }
        }
        if self.0.is_some() {
            if let Some(answer) = u.app.take_consent() {
                let why = answer.refusal().or_else(|| u.app.no_update_now()).or_else(|| (!u.app.web_page_on()).then_some("the web page is off"));
                if let Some(p) = self.0.take() {
                    p.decide(why.map_or(Ok(()), Err));
                }
            }
        }
    }
}
