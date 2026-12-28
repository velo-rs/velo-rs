//! The ST7789 panel on the 8-bit parallel bus, and its backlight.
use crate::board::*;
use esp_idf_svc::sys::*;
use std::ptr::null_mut;
use std::sync::atomic::{AtomicPtr, AtomicU32, Ordering::Relaxed};
use velo_core::{SCREEN_H, SCREEN_W};

/// Rows per transfer: 19,200 bytes, the size already proven on this panel.
const ROWS: usize = 40;

pub struct Display {
    panel: esp_lcd_panel_handle_t,
    done: QueueHandle_t,
}

/// Where the backlight is going, and where it is, in 1023rds. Only `glide` below moves it.
static GOAL: AtomicU32 = AtomicU32::new(0);
static LEVEL: AtomicU32 = AtomicU32::new(0);
const GLIDE_US: u64 = 10_000;

/// Runs a hundred times a second while the light changes, however long a picture takes to draw, so that it never jumps.
static TIMER: AtomicPtr<esp_timer> = AtomicPtr::new(null_mut());
unsafe extern "C" fn glide(_: *mut core::ffi::c_void) {
    let (now, goal) = (LEVEL.load(Relaxed), GOAL.load(Relaxed));
    if now == goal {
        esp_timer_stop(TIMER.load(Relaxed));
    } else {
        let next = velo_core::light::glide(now, goal);
        LEVEL.store(next, Relaxed);
        ledc_set_duty(ledc_mode_t_LEDC_LOW_SPEED_MODE, ledc_channel_t_LEDC_CHANNEL_0, next);
        ledc_update_duty(ledc_mode_t_LEDC_LOW_SPEED_MODE, ledc_channel_t_LEDC_CHANNEL_0);
    }
}

unsafe extern "C" fn sent(_: esp_lcd_panel_io_handle_t, _: *mut esp_lcd_panel_io_event_data_t, ctx: *mut core::ffi::c_void) -> bool {
    let mut woken: BaseType_t = 0;
    xQueueGiveFromISR(ctx as QueueHandle_t, &mut woken);
    woken != 0
}

impl Display {
    pub fn new() -> Result<Self, EspError> {
        // SAFETY: plain ESP-IDF set-up calls; every config struct lives until its call returns, and the
        // semaphore is never freed.
        unsafe {
            let done = xQueueGenericCreate(1, 0, 3); // a binary semaphore
            if done.is_null() {
                return Err(EspError::from_infallible::<ESP_ERR_NO_MEM>());
            }
            // Dark until there is something to show.
            esp!(ledc_timer_config(&ledc_timer_config_t {
                speed_mode: ledc_mode_t_LEDC_LOW_SPEED_MODE,
                duty_resolution: ledc_timer_bit_t_LEDC_TIMER_10_BIT,
                timer_num: ledc_timer_t_LEDC_TIMER_0,
                freq_hz: 20_000,
                clk_cfg: soc_periph_ledc_clk_src_legacy_t_LEDC_AUTO_CLK,
                ..Default::default()
            }))?;
            esp!(ledc_channel_config(&ledc_channel_config_t {
                gpio_num: LCD_BACKLIGHT,
                speed_mode: ledc_mode_t_LEDC_LOW_SPEED_MODE,
                channel: ledc_channel_t_LEDC_CHANNEL_0,
                timer_sel: ledc_timer_t_LEDC_TIMER_0,
                duty: 0,
                ..Default::default()
            }))?;
            let mut timer: esp_timer_handle_t = null_mut();
            esp!(esp_timer_create(&esp_timer_create_args_t { callback: Some(glide), name: c"light".as_ptr(), skip_unhandled_events: true, ..Default::default() }, &mut timer))?;
            TIMER.store(timer, Relaxed);
            let high = [LCD_AUX[0], LCD_AUX[1], LCD_RD];
            esp!(gpio_config(&gpio_config_t {
                pin_bit_mask: high.iter().fold(0, |m, p| m | 1u64 << p),
                mode: gpio_mode_t_GPIO_MODE_OUTPUT,
                ..Default::default()
            }))?;
            for p in high {
                esp!(gpio_set_level(p, 1))?;
            }

            let mut bus: esp_lcd_i80_bus_handle_t = null_mut();
            let mut cfg = esp_lcd_i80_bus_config_t {
                dc_gpio_num: LCD_DC,
                wr_gpio_num: LCD_WR,
                clk_src: soc_periph_lcd_clk_src_t_LCD_CLK_SRC_DEFAULT,
                bus_width: 8,
                max_transfer_bytes: SCREEN_W * ROWS * 2,
                ..Default::default()
            };
            cfg.data_gpio_nums = [-1; 16];
            cfg.data_gpio_nums[..8].copy_from_slice(&LCD_DATA);
            esp!(esp_lcd_new_i80_bus(&cfg, &mut bus))?;

            let mut io: esp_lcd_panel_io_handle_t = null_mut();
            let mut cfg = esp_lcd_panel_io_i80_config_t {
                cs_gpio_num: LCD_CS,
                pclk_hz: LCD_CLOCK_HZ,
                trans_queue_depth: 10,
                on_color_trans_done: Some(sent),
                user_ctx: done as *mut _,
                lcd_cmd_bits: 8,
                lcd_param_bits: 8,
                ..Default::default()
            };
            cfg.dc_levels.set_dc_data_level(1);
            // The panel wants the high byte of each pixel first.
            cfg.flags.set_swap_color_bytes(1);
            esp!(esp_lcd_new_panel_io_i80(bus, &cfg, &mut io))?;

            let mut panel: esp_lcd_panel_handle_t = null_mut();
            let mut cfg = esp_lcd_panel_dev_config_t { reset_gpio_num: -1, bits_per_pixel: 16, ..Default::default() };
            cfg.__bindgen_anon_1.rgb_ele_order = lcd_rgb_element_order_t_LCD_RGB_ELEMENT_ORDER_RGB;
            esp!(esp_lcd_new_panel_st7789(io, &cfg, &mut panel))?;
            esp!(esp_lcd_panel_reset(panel))?;
            esp!(esp_lcd_panel_init(panel))?;
            tune(io)?;
            esp!(esp_lcd_panel_invert_color(panel, true))?;
            esp!(esp_lcd_panel_disp_on_off(panel, true))?;
            Ok(Self { panel, done })
        }
    }

    /// 0 to 1000. The light gets there within half a second. To be said again and again: should the timer stop in the very
    /// moment in which there is a new goal, the next call starts it.
    pub fn backlight(&mut self, thousandths: u16) {
        let goal = thousandths.min(1000) as u32 * 1023 / 1000;
        GOAL.store(goal, Relaxed);
        let timer = TIMER.load(Relaxed);
        // SAFETY: `new` has made the timer, and nobody deletes it. Starting one that runs only gives an error.
        unsafe {
            if goal != LEVEL.load(Relaxed) && !esp_timer_is_active(timer) {
                esp_timer_start_periodic(timer, GLIDE_US);
            }
        }
    }

    /// Sends a whole frame, and returns when the buffer may be drawn on again.
    pub fn show(&mut self, f: &Frame) {
        for (i, rows) in f.pixels().chunks(SCREEN_W * ROWS).enumerate() {
            let (y0, y1) = ((i * ROWS) as i32, (i * ROWS + rows.len() / SCREEN_W) as i32);
            // SAFETY: `rows` is DMA-capable memory and outlives the transfer, because this waits for it.
            unsafe {
                if esp_lcd_panel_draw_bitmap(self.panel, 0, y0, SCREEN_W as i32, y1, rows.as_ptr() as *const _) == ESP_OK {
                    xQueueSemaphoreTake(self.done, configTICK_RATE_HZ);
                }
            }
        }
    }
}

/// The panel's voltages and its curves of brightness, as the stock firmware on this unit sets them. The controller's own
/// ones suit some other glass.
const TUNING: [(i32, &[u8]); 12] = [
    (0xb2, &[0x0c, 0x0c, 0x00, 0x33, 0x33]),
    (0xb7, &[0x74]),
    (0xbb, &[0x1e]),
    (0xc0, &[0x2c]),
    (0xc2, &[0x01]),
    (0xc3, &[0x10]),
    (0xc4, &[0x20]),
    (0xc6, &[0x0f]),
    (0xd0, &[0xa4, 0xa1]),
    (0xe0, &[0xf0, 0x06, 0x0b, 0x06, 0x07, 0x25, 0x34, 0x44, 0x4a, 0x38, 0x14, 0x13, 0x2e, 0x34]),
    (0xe1, &[0xf0, 0x0c, 0x10, 0x0a, 0x09, 0x06, 0x33, 0x43, 0x49, 0x36, 0x12, 0x14, 0x2a, 0x32]),
    (0xe9, &[0x11, 0x11, 0x03]),
];
fn tune(io: esp_lcd_panel_io_handle_t) -> Result<(), EspError> {
    TUNING.iter().try_for_each(|(c, d)| {
        // SAFETY: the driver sends the bytes before it returns.
        esp!(unsafe { esp_lcd_panel_io_tx_param(io, *c, d.as_ptr() as *const _, d.len()) })
    })
}

/// The picture being drawn, in memory the display hardware can read by itself.
pub struct Frame {
    px: *mut u16,
    pub internal: bool,
}

impl Frame {
    pub fn new() -> Option<Self> {
        let bytes = SCREEN_W * SCREEN_H * 2;
        // Internal memory is several times faster to draw in; external memory works too.
        // SAFETY: allocation only; the result is checked. Zeroed memory is a valid black picture.
        unsafe {
            let fast = heap_caps_aligned_calloc(64, 1, bytes, MALLOC_CAP_INTERNAL | MALLOC_CAP_DMA) as *mut u16;
            if !fast.is_null() {
                return Some(Self { px: fast, internal: true });
            }
            let slow = heap_caps_aligned_calloc(64, 1, bytes, MALLOC_CAP_SPIRAM | MALLOC_CAP_DMA) as *mut u16;
            (!slow.is_null()).then_some(Self { px: slow, internal: false })
        }
    }
    pub fn pixels(&self) -> &[u16] {
        // SAFETY: `px` points to exactly this many initialised pixels, owned by `self`.
        unsafe { std::slice::from_raw_parts(self.px, SCREEN_W * SCREEN_H) }
    }
    pub fn pixels_mut(&mut self) -> &mut [u16] {
        // SAFETY: as above, and `self` is borrowed mutably.
        unsafe { std::slice::from_raw_parts_mut(self.px, SCREEN_W * SCREEN_H) }
    }
}
