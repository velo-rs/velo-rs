//! The unit's wiring. These are facts recorded in the cycling3000 notes: read out of the stock firmware
//! and, except where noted, confirmed on a CC700 Pro. The driver code here is new.

pub const LCD_DC: i32 = 40;
pub const LCD_WR: i32 = 3;
pub const LCD_RD: i32 = 39;
pub const LCD_CS: i32 = 2;
pub const LCD_DATA: [i32; 8] = [4, 38, 5, 48, 6, 47, 7, 11];
pub const LCD_BACKLIGHT: i32 = 45;
/// Driven high before the panel starts, as the stock firmware does. Probably panel power and reset.
pub const LCD_AUX: [i32; 2] = [43, 44];
pub const LCD_CLOCK_HZ: u32 = 15_000_000;

pub const TOUCH_SDA: i32 = 21;
pub const TOUCH_SCL: i32 = 12;
pub const TOUCH_ADDR: u16 = 0x5a;
pub const TOUCH_HZ: u32 = 400_000;

/// The GPS receiver, an Airoha AG3352. It is told only what is in `velo_core::nmea`: to predict orbits, and the time.
pub const GPS_TX: i32 = 1;
pub const GPS_RX: i32 = 0;
pub const GPS_UART: u32 = 0;
/// The nRF co-processor.
pub const NRF_TX: i32 = 42;
pub const NRF_RX: i32 = 41;
/// The emulator has only two that lead anywhere.
pub const NRF_UART: u32 = if cfg!(feature = "emulator") { 1 } else { 2 };
pub const BAUD: i32 = 115_200;

/// The storage chip, four data lines wide. Confirmed on this unit when its contents were copied off.
pub const CHIP_CLK: i32 = 13;
pub const CHIP_CMD: i32 = 14;
pub const CHIP_DATA: [i32; 4] = [16, 17, 18, 15];
/// What the chip can do, and what it does if that fails. The stock firmware uses the slower one; the projects c606-oss
/// and openvelo run the same chips at the faster one, checked with hundreds of megabytes. Every block that goes over
/// the wires has a checksum.
pub const CHIP_KHZ: [u32; 2] = [40_000, 20_000];
