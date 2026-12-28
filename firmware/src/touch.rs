//! Reads the touch panel about 60 times a second, on its own thread so that a tap during a slow frame is
//! never missed. Less often while nobody touches it: the first finger then waits a moment that nobody feels.
use crate::board::*;
use crate::{now_ms, Event};
use esp_idf_svc::sys::*;
use library::post::Sender;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::Duration;
use velo_core::touch::{fingers, REPORT};
use velo_core::units::passed;
use velo_core::{SCREEN_H, SCREEN_W};

const TIMEOUT_MS: i32 = 50;

/// Between two looks: while somebody uses it, some seconds after the last finger, and while a finger can do nothing.
const LOOK_MS: [u64; 3] = [16, 32, 60];
const USED_MS: u32 = 5000;
static CALM: AtomicBool = AtomicBool::new(false);
/// The glass is locked, or dark. A finger still counts, for the light and for the word on how to unlock it.
pub fn calm(on: bool) {
    CALM.store(on, Relaxed);
}

struct Panel(i2c_master_dev_handle_t);
// SAFETY: the handle is used by one thread only, the one it is moved to.
unsafe impl Send for Panel {}

impl Panel {
    fn new() -> Result<Self, EspError> {
        // SAFETY: ESP-IDF set-up calls with config structs that outlive them.
        unsafe {
            let mut bus: i2c_master_bus_handle_t = std::ptr::null_mut();
            let mut cfg = i2c_master_bus_config_t {
                i2c_port: 0,
                sda_io_num: TOUCH_SDA,
                scl_io_num: TOUCH_SCL,
                glitch_ignore_cnt: 7,
                ..Default::default()
            };
            cfg.__bindgen_anon_1.clk_source = soc_periph_i2c_clk_src_t_I2C_CLK_SRC_DEFAULT;
            cfg.flags.set_enable_internal_pullup(1);
            esp!(i2c_new_master_bus(&cfg, &mut bus))?;
            esp!(i2c_master_probe(bus, TOUCH_ADDR, TIMEOUT_MS))?;
            let mut dev: i2c_master_dev_handle_t = std::ptr::null_mut();
            let cfg = i2c_device_config_t {
                dev_addr_length: i2c_addr_bit_len_t_I2C_ADDR_BIT_LEN_7,
                device_address: TOUCH_ADDR,
                scl_speed_hz: TOUCH_HZ,
                ..Default::default()
            };
            esp!(i2c_master_bus_add_device(bus, &cfg, &mut dev))?;
            Ok(Self(dev))
        }
    }

    fn write(&self, b: &[u8]) -> Result<(), EspError> {
        // SAFETY: the driver copies `b` before returning.
        unsafe { esp!(i2c_master_transmit(self.0, b.as_ptr(), b.len(), TIMEOUT_MS)) }
    }

    fn read(&self) -> Result<[u8; REPORT], EspError> {
        // The stock firmware sends the register twice, once in each byte order. The panel is known to work
        // with exactly that, so it is kept.
        let _ = self.write(&[0x00, 0xd0, 0xd0, 0x00]);
        let (reg, mut b) = ([0xd0u8, 0x00], [0u8; REPORT]);
        // SAFETY: both buffers are valid for the lengths given and outlive the call.
        let r = unsafe { esp!(i2c_master_transmit_receive(self.0, reg.as_ptr(), 2, b.as_mut_ptr(), b.len(), TIMEOUT_MS)) };
        // "Report read": without it the panel keeps giving the old one.
        let _ = self.write(&[0xd0, 0x00, 0xd0, 0x00, 0xab]);
        r.map(|_| b)
    }
}

pub fn start(tx: Sender<Event>) {
    let panel = match Panel::new() {
        Ok(p) => p,
        Err(e) => return crate::log!("touch: no panel at 0x{TOUCH_ADDR:02x} ({e}); the buttons still work"),
    };
    crate::log!("touch: panel found");
    let run = move || {
        let panel = panel;
        let mut last = 0;
        let mut most = 0;
        let mut errors = 0u32;
        let mut used = now_ms();
        loop {
            let pace = if CALM.load(Relaxed) { 2 } else { (passed(now_ms(), used) > USED_MS) as usize };
            std::thread::sleep(Duration::from_millis(LOOK_MS[pace]));
            match panel.read() {
                Ok(b) => {
                    let (p, n) = fingers(&b, SCREEN_W as i32, SCREEN_H as i32);
                    if n > most {
                        most = n;
                        crate::log!("touch: {n} finger(s) seen, report {b:02x?}");
                    }
                    if n > 0 || last > 0 {
                        (last, used) = (n, now_ms());
                        if tx.send(Event::Touch(p, n, now_ms())).is_err() {
                            return;
                        }
                    }
                }
                Err(e) => {
                    errors += 1;
                    if errors.is_power_of_two() {
                        crate::log!("touch: read failed {errors} time(s): {e}");
                    }
                }
            }
        }
    };
    let run = move || {
        crate::priority(crate::INPUT);
        run()
    };
    if let Err(e) = std::thread::Builder::new().stack_size(6144).spawn(run) {
        crate::log!("touch: {e}");
    }
}
