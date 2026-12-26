//! `sim mapmem DATA.vpak`: what the map takes in memory at every scale, in places all over it.
use crate::{frame, fuzz::Dice, memory};
use velo_core::geo::Pt;
use velo_core::map::Map;
use velo_core::nmea::Fix;
use velo_core::ui::App;
use velo_core::{SCREEN_H, SCREEN_W};

pub fn run(open: impl Fn() -> Map<'static>, seed: u64, n: u32) {
    let b = open().bounds;
    let mut px = vec![0u16; SCREEN_W * SCREEN_H];
    for mpp in [1.5f32, 2.5, 4.0, 7.0, 7.9, 13.0, 24.0, 39.0, 48.0, 95.0] {
        let mut dice = Dice(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
        memory::start();
        let mut app = App::new(vec![open()], None);
        app.set_both(crate::both);
        app.set_scale(mpp);
        memory::peak();
        let (mut peak, mut tiles) = (0, 0);
        for i in 0..n {
            let p = Pt::new(b.x0 + dice.roll((b.x1 - b.x0) as u32) as i32, b.y0 + dice.roll((b.y1 - b.y0) as u32) as i32);
            app.on_fix(Fix { pos: Some(p), speed_mps: 6.0, course: Some(dice.roll(360) as f32), sats: 14, hdop: 0.8, ..Default::default() }, i * 1000);
            frame(&mut app, &mut px, i * 1000);
            peak = peak.max(memory::peak());
            tiles = tiles.max(app.map_bytes());
        }
        println!("{mpp:5} m: at most {:5} KB in all, {:5} KB of it tiles that are kept", peak >> 10, tiles >> 10);
    }
}
