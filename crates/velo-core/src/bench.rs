//! Times the building blocks of a picture, on whatever this runs on. Started from the web page.
use crate::font::Fonts;
use crate::dev::Setting;
use crate::geo::Pt;
use crate::raster::{Canvas, P};
use crate::theme::DAY;
use crate::ui::{App, SCALES};
use crate::{SCREEN_H, SCREEN_W};
use alloc::{format, string::String, vec, vec::Vec};
use core::hint::black_box;

/// What a processor can count while it works: a clock only says how long that takes, not what it waits for.
pub struct Counter {
    /// Chooses what to count from now on, and says what that is, as long as there is something.
    pub choose: fn(usize) -> Option<&'static str>,
    pub read: fn() -> u32,
}

/// The map as it is on the screen, at every scale. The first picture of each has to read its tiles. Says nothing about
/// where it is.
pub fn views(app: &mut App, px: &mut [u16], clock: fn() -> u32, now: u32, count: Option<Counter>, mut say: impl FnMut(String)) {
    let before = (app.scale(), app.settings);
    // The hills are work of their own: once for each scale without them, and twice more with them.
    for (s, hills) in SCALES.map(|s| (s, false)).into_iter().chain([(SCALES[2], true), (SCALES[5], true)]) {
        app.set_scale(s);
        app.settings.set(Setting::Relief, hills);
        let ms = [0; 3].map(|_| {
            let t = clock();
            app.draw(&mut Canvas::new(px, SCREEN_W, SCREEN_H), now);
            clock().wrapping_sub(t) as f32 / 1000.0
        });
        let with = if hills { " with hills" } else { "" };
        say(format!("bench map at {s} m/px{with}: {:.1} ms, then {:.1} ms; {}", ms[0], ms[2], app.stages()));
        // The same once more for everything there is to count, by one processor alone.
        let mut why = String::new();
        if let Some(c) = &count {
            let (both, timer) = (app.map.both.take(), app.map.timer.replace(c.read));
            for name in (0..).map_while(c.choose) {
                app.draw(&mut Canvas::new(px, SCREEN_W, SCREEN_H), now);
                why += &format!("; {name} {:?}", app.map.stages.map(|n| n / 1000));
            }
            (app.map.both, app.map.timer) = (both, timer);
        }
        say(format!("bench its {}{why}", app.drawn()));
    }
    app.set_scale(before.0);
    app.settings = before.1;
}

/// Calls `say` with one line per measurement. `clock` counts microseconds.
pub fn run(px: &mut [u16], clock: fn() -> u32, mut say: impl FnMut(String)) {
    let fonts = Fonts::load();
    let mut c = Canvas::new(px, SCREEN_W, SCREEN_H);
    let mut time = |name: &str, times: u32, f: &mut dyn FnMut(&mut Canvas, u32)| {
        let t = clock();
        (0..times).for_each(|i| f(&mut c, i));
        let us = clock().wrapping_sub(t);
        say(format!("bench {name}: {:.2} us", us as f32 / times as f32));
    };
    time("clear", 20, &mut |c, i| c.clear(i as u16));
    let at = |i: u32| P::new(20.0 + (i % 180) as f32, 20.0 + (i % 250) as f32);
    let seg = |i: u32, l: f32| (at(i), P::new(at(i).x + l * 0.8, at(i).y + l * 0.6));
    for (name, len, width) in [("dot 1.4", 2.5, 1.4), ("line 8 x 1.4", 8.0, 1.4), ("line 8 x 4", 8.0, 4.0), ("line 8 x 8", 8.0, 8.0), ("line 40 x 4", 40.0, 4.0), ("line 40 x 8", 40.0, 8.0)] {
        time(name, 300, &mut |c, i| {
            let (a, b) = seg(i, len);
            c.line(a, b, width, 0x1234, 32);
        });
    }
    for (name, len, width) in [("stroke 8 x 1.4", 8.0, 1.4), ("stroke 8 x 4", 8.0, 4.0), ("stroke 40 x 4", 40.0, 4.0), ("stroke 40 x 8", 40.0, 8.0)] {
        time(name, 300, &mut |c, i| {
            let (a, b) = seg(i, len);
            c.stroke(a, b, width, 0x1234, 32);
        });
    }
    time("line off the screen", 300, &mut |c, i| c.line(P::new(-90.0, i as f32), P::new(-40.0, i as f32), 4.0, 1, 32));
    let ring: Vec<P> = (0..200).map(|i| { let a = i as f32 * 0.031_416; P::new(120.0 + 90.0 * libm::cosf(a) + (i % 7) as f32, 160.0 + 90.0 * libm::sinf(a)) }).collect();
    time("area, 200 points, 25000 px", 20, &mut |c, i| c.polygon(core::iter::once(&ring[..]), i as u16, true));
    time("make a name", 20, &mut |_, _| {
        black_box(fonts.small.label("Rue de la Paix"));
    });
    let l = fonts.small.label("Rue de la Paix");
    time("draw a name, level", 20, &mut |c, _| l.draw(c, 120.0, 100.0, (0.0, 1.0), 0, 0xffff));
    time("draw a name, turned", 20, &mut |c, _| l.draw(c, 120.0, 100.0, (0.5, 0.866), 0, 0xffff));
    time("text, 20 letters", 20, &mut |c, _| {
        fonts.text.draw(c, 5, 5, "Chemin des Batteries", DAY.label);
    });
    time("big number", 20, &mut |c, _| {
        fonts.digits[3].draw(c, 5, 250, "24", DAY.label);
    });
    time("scale of a place", 50, &mut |_, i| {
        black_box(Pt::new(500_000_000 + i as i32, 300_000_000).metres_per_unit());
    });
    let mut big = vec![0u32; 256 * 1024];
    time("write 1 MB external", 2, &mut |_, i| big.fill(i));
    time("read 1 MB external", 2, &mut |_, _| {
        black_box(big.iter().fold(0u32, |a, b| a.wrapping_add(*b)));
    });
    time("small allocation", 300, &mut |_, i| {
        black_box(vec![0u8; 16 + (i as usize & 63)]);
    });
    time("sort 2000 numbers", 5, &mut |_, i| {
        let mut v: Vec<u32> = (0..2000u32).map(|k| k.wrapping_mul(2_654_435_761).rotate_left(i)).collect();
        v.sort_unstable();
        black_box(&v);
    });
}
