//! What was typed after `sim`, and the unit that most commands work with.
use crate::*;

pub const USAGE: &str = "sim live|shot|climb|bends|ride|replay|selftest|bench DATA.vpak [OUT] [--at KM | --pos LAT,LON] [--course DEG] [--speed KMH] [--mpp M] [--north] [--night] [--dev] [--page NAME] [--press left,right,power,hold-left,hold-right] [--idea N] [--grid 2:Speed/4:Map] [--body] [--waiting] [--set Option=N,...] [--profile N] [--act Action,...] [--ridden KM] [--with MORE.vpak] [--control] [--online] [--gps] [--port N] [--off M] [--down] [--every S]";

/// The data lives as long as the program, as it does on the unit.
pub fn read(p: &str) -> Result<&'static [u8], String> {
    Ok(Box::leak(std::fs::read(p).map_err(|e| format!("{p}: {e}"))?.into_boxed_slice()))
}
/// The map in a file.
fn map_in(p: &str) -> Result<Map<'static>, String> {
    Ok(pack::Pack::open(read(p)?).ok().and_then(|p| p.part(pack::MAP)).and_then(|m| Map::open(m).ok()).ok_or("no map")?)
}

/// The command and all that follows it.
pub struct Args(pub Vec<String>);
impl Args {
    pub fn word(&self, i: usize) -> Result<&str, String> {
        self.0.get(i).map(|s| s.as_str()).ok_or(USAGE.into())
    }
    pub fn command(&self) -> &str {
        self.0.first().map_or("", |s| s)
    }
    /// What follows `--name`.
    pub fn get(&self, k: &str) -> Option<&str> {
        self.0.iter().position(|v| v == k).and_then(|i| self.0.get(i + 1)).map(|s| s.as_str())
    }
    pub fn num(&self, k: &str) -> Option<f32> {
        self.get(k).and_then(|v| v.parse().ok())
    }
    pub fn has(&self, k: &str) -> bool {
        self.0.iter().any(|v| v == k)
    }
    /// `--name LATITUDE,LONGITUDE`
    pub fn place(&self, k: &str) -> Option<Pt> {
        let (a, b) = self.get(k)?.split_once(',')?;
        Some(Pt::from_lat_lon(a.parse().ok()?, b.parse().ok()?))
    }
    pub fn seed(&self) -> u64 {
        self.get("--seed").and_then(|v| v.parse().ok()).unwrap_or(1)
    }
    pub fn n(&self, or: u32) -> u32 {
        self.num("--n").map_or(or, |n| n as u32)
    }
    pub fn lean(&self) -> velo_core::roads::Lean {
        velo_core::roads::Lean::ALL[self.num("--lean").unwrap_or(0.0) as usize % 3]
    }
    pub fn map(&self) -> Result<Map<'static>, String> {
        map_in(self.word(1)?)
    }
    /// All map files that come first.
    pub fn atlas(&self) -> Result<Atlas<'static>, String> {
        self.0[1..].iter().take_while(|f| !f.starts_with("--")).map(|f| map_in(f)).collect::<Result<_, _>>().map(Atlas::new)
    }
    /// The maps and the route of the first file, or with the route of `--route`; `--down` goes down again what it goes up.
    pub fn maps_and_route(&self) -> Result<(Vec<Map<'static>>, Option<Route>), String> {
        let name = self.0.get(1).filter(|n| !n.starts_with("--"));
        if name.is_none() && self.command() != "live" {
            return Err(USAGE.into());
        }
        let (mut maps, mut route) = (vec![], None);
        for p in name.map(|s| s.as_str()).into_iter().chain(self.get("--with")) {
            let pack = pack::Pack::open(read(p)?).map_err(|e| format!("{p}: {e:?}"))?;
            maps.extend(pack.part(pack::MAP).and_then(|m| Map::open(m).ok()));
            route = route.or(pack.part(pack::ROUTE).and_then(Route::decode));
        }
        if let Some(f) = self.get("--route") {
            route = Route::decode(read(f)?);
        }
        Ok((maps, route.map(|r| if self.has("--down") { r.reversed() } else { r })))
    }
}

/// The unit as a command wants it: its app, its picture, the route, and how fast it is ridden.
pub struct Unit {
    pub app: App<'static>,
    pub px: Vec<u16>,
    pub route: Option<Route>,
    pub speed: f32,
}
impl Unit {
    pub fn new(a: &Args, maps: Vec<Map<'static>>, route: Option<Route>) -> Result<Self, String> {
        let route = route.map(|r| if a.has("--climbs") { three_climbs(r) } else { r });
        let mut app = App::new(maps, route.clone());
        let store = |f| library::Library::new(f, |_| Some((4 << 30, 3 << 30)));
        if let Some(l) = a.get("--heights").map(store) {
            app.set_heights(l.heights());
        }
        // All the maps of a folder, as on the unit.
        if let Some(l) = a.get("--maps").map(store) {
            app.set_maps(l.atlas(), l.heights());
        }
        // The roads of the rides in a folder, all in one go.
        if let Some(l) = a.get("--roads").map(store) {
            while l.add_ridden()?.0 > 0 {}
            app.set(Setting::Ridden, true);
            app.set_ridden(l.ridden());
        }
        if let Some(m) = a.num("--mpp") {
            app.set_scale(m);
        }
        app.set(Setting::NorthUp, a.has("--north"));
        app.set(Setting::Night, a.has("--night"));
        if a.has("--dev") {
            for s in [Setting::FrameRate, Setting::Details] {
                app.set(s, true);
            }
        }
        if let Some(n) = a.num("--profile") {
            app.use_profile(n as usize);
        }
        for (o, v) in a.get("--set").unwrap_or("").split(',').filter_map(|x| x.split_once('=')) {
            if let Some(s) = velo_core::dev::PROFILE.into_iter().find(|s| format!("{s:?}") == o) {
                app.set(s, v != "0");
                continue;
            }
            let o = velo_core::setup::Opt::ALL.iter().find(|x| format!("{x:?}") == o).ok_or(format!("no option {o}"))?;
            app.set_opt(*o, v.parse().map_err(|_| USAGE)?);
        }
        Ok(Self { app, px: vec![0u16; SCREEN_W * SCREEN_H], route, speed: a.num("--speed").unwrap_or(24.0) / 3.6 })
    }
    pub fn route(&self) -> Result<Route, String> {
        self.route.clone().ok_or("this file has no route".into())
    }
    pub fn fix(&self, pos: Pt, course: f32) -> Fix {
        fix(pos, course, self.speed)
    }
}
pub fn fix(pos: Pt, course: f32, speed_mps: f32) -> Fix {
    Fix { pos: Some(pos), speed_mps, course: Some(course), sats: 14, hdop: 0.8, alt_m: Some(640.0), time_s: Some(36_000), day: Some(20_649) }
}
