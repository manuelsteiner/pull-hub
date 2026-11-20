mod display;
mod i2c;

use std::{thread, time::Duration};

use esp_idf_svc::sys;
use log::{info, warn};
use pull_core::board::{self, BoardRevision};

// Shared I2C bus: SCL GPIO14, SDA GPIO15.
const I2C_PORT: i32 = 0;
const I2C_SDA: i32 = 15;
const I2C_SCL: i32 = 14;

// TCA9554 registers and pins.
const TCA_REG_OUTPUT: u8 = 0x01;
const TCA_REG_CONFIG: u8 = 0x03;
const EXIO_LCD_RESET: u8 = 1 << 0;
const EXIO_DSI_PWR_EN: u8 = 1 << 1;
const EXIO_TP_RESET: u8 = 1 << 2;
const EXIO_SD_CS: u8 = 1 << 7;
const TCA_OUTPUTS: u8 = EXIO_LCD_RESET | EXIO_DSI_PWR_EN | EXIO_TP_RESET | EXIO_SD_CS;

fn main() {
    sys::link_patches();
    esp_idf_svc::log::EspLogger::initialize_default();

    info!("PULL hub {} says hello", env!("CARGO_PKG_VERSION"));

    if let Err(e) = scan_bus() {
        warn!("I2C scan failed: {e}");
    }

    let (ui, events) = display::start();
    let _ = ui.send(pull_core::ui::UiCommand::Wake { line: None });

    loop {
        while let Ok(e) = events.try_recv() {
            info!("UI event: {e:?}");
        }
        thread::sleep(Duration::from_millis(100));
    }
}

fn scan_bus() -> Result<(), sys::EspError> {
    let bus = i2c::Bus::new(I2C_PORT, I2C_SDA, I2C_SCL)?;

    log_scan("before reset release", &bus.scan());

    // The touch controller only answers once its reset (EXIO2) is released.
    // Sequence from Waveshare's board_variant.c: pins as outputs, hold
    // resets low, then drive everything high.
    bus.write(board::ADDR_EXPANDER, &[TCA_REG_CONFIG, !TCA_OUTPUTS])?;
    bus.write(board::ADDR_EXPANDER, &[TCA_REG_OUTPUT, EXIO_SD_CS])?;
    thread::sleep(Duration::from_millis(20));
    bus.write(board::ADDR_EXPANDER, &[TCA_REG_OUTPUT, TCA_OUTPUTS])?;
    thread::sleep(Duration::from_millis(150));

    let found = bus.scan();
    log_scan("after reset release", &found);

    match BoardRevision::from_scan(&found) {
        Some(rev) => info!("Board revision: {}", rev.description()),
        None => warn!("Board revision: unknown (no touch controller at 0x15 or 0x38)"),
    }
    Ok(())
}

fn log_scan(label: &str, found: &[u8]) {
    info!("I2C scan {label}: {} device(s)", found.len());
    for &addr in found {
        info!("  0x{addr:02X}  {}", board::device_name(addr).unwrap_or("unknown"));
    }
}
