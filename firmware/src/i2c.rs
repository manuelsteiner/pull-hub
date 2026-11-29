//! The shared I2C bus (SCL GPIO14, SDA GPIO15) on ESP-IDF's `i2c_master`
//! driver: touch, AXP2101, RTC, IMU, expander and codec all live here. The
//! touch driver (C) uses the same bus handle, so the legacy driver must not
//! be used anywhere.

use std::collections::HashMap;
use std::sync::Mutex;

use esp_idf_svc::sys::{self, esp, EspError};

const TIMEOUT_MS: i32 = 50;
const SPEED_HZ: u32 = 400_000;

/// Run a transfer, and once more after a timeout. The 50 ms include waiting
/// for the bus, which touch, PMU, RTC, codec and IMU share; two soak runs
/// each had one timeout about 8 s after boot (RTC write, then a PMU read,
/// 2026-11-29). Every transfer here is safe to repeat (register reads,
/// whole-register writes).
fn retry(addr: u8, mut f: impl FnMut() -> Result<(), EspError>) -> Result<(), EspError> {
    match f() {
        Err(e) if e.code() == sys::ESP_ERR_TIMEOUT => {
            log::info!("I2C 0x{addr:02X}: timed out, trying again");
            std::thread::sleep(std::time::Duration::from_millis(5));
            f()
        }
        r => r,
    }
}

pub struct Bus {
    handle: sys::i2c_master_bus_handle_t,
    /// Device handles by 7-bit address (created on first use, kept).
    devs: Mutex<HashMap<u8, usize>>,
}

// SAFETY: the handles are plain pointers owned by the ESP-IDF driver, which
// serialises bus access with its own lock; we never free them while `Bus` lives.
unsafe impl Send for Bus {}
unsafe impl Sync for Bus {}

impl Bus {
    pub fn new(port: i32, sda: i32, scl: i32) -> Result<Self, EspError> {
        let mut cfg = sys::i2c_master_bus_config_t {
            i2c_port: port,
            sda_io_num: sda,
            scl_io_num: scl,
            glitch_ignore_cnt: 7,
            ..Default::default()
        };
        cfg.__bindgen_anon_1.clk_source = sys::soc_periph_i2c_clk_src_t_I2C_CLK_SRC_DEFAULT;
        cfg.flags.set_enable_internal_pullup(1);
        let mut handle = core::ptr::null_mut();
        // SAFETY: cfg is fully initialised; handle is written by the driver.
        esp!(unsafe { sys::i2c_new_master_bus(&cfg, &mut handle) })?;
        Ok(Self { handle, devs: Mutex::new(HashMap::new()) })
    }

    /// The raw handle, for C drivers on the same bus (touch).
    pub fn raw(&self) -> sys::i2c_master_bus_handle_t {
        self.handle
    }

    /// Addresses 0x08..=0x77 that ACK.
    pub fn scan(&self) -> Vec<u8> {
        (0x08..=0x77u8)
            // SAFETY: valid bus handle.
            .filter(|&a| unsafe { sys::i2c_master_probe(self.handle, a as u16, TIMEOUT_MS) } == sys::ESP_OK)
            .collect()
    }

    fn dev(&self, addr: u8) -> Result<sys::i2c_master_dev_handle_t, EspError> {
        let mut devs = self.devs.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(&d) = devs.get(&addr) {
            return Ok(d as sys::i2c_master_dev_handle_t);
        }
        let cfg = sys::i2c_device_config_t {
            dev_addr_length: sys::i2c_addr_bit_len_t_I2C_ADDR_BIT_LEN_7,
            device_address: addr as u16,
            scl_speed_hz: SPEED_HZ,
            ..Default::default()
        };
        let mut dev = core::ptr::null_mut();
        // SAFETY: valid bus handle and config.
        esp!(unsafe { sys::i2c_master_bus_add_device(self.handle, &cfg, &mut dev) })?;
        devs.insert(addr, dev as usize);
        Ok(dev)
    }

    pub fn write(&self, addr: u8, data: &[u8]) -> Result<(), EspError> {
        let dev = self.dev(addr)?;
        // SAFETY: valid device handle; data outlives the blocking call.
        retry(addr, || esp!(unsafe { sys::i2c_master_transmit(dev, data.as_ptr(), data.len(), TIMEOUT_MS) }))
    }

    pub fn write_read(&self, addr: u8, out: &[u8], into: &mut [u8]) -> Result<(), EspError> {
        let dev = self.dev(addr)?;
        // SAFETY: valid device handle; both buffers outlive the blocking call.
        retry(addr, || esp!(unsafe { sys::i2c_master_transmit_receive(dev, out.as_ptr(), out.len(), into.as_mut_ptr(), into.len(), TIMEOUT_MS) }))
    }

    pub fn read_reg(&self, addr: u8, reg: u8) -> Result<u8, EspError> {
        let mut b = [0u8];
        self.write_read(addr, &[reg], &mut b)?;
        Ok(b[0])
    }

    pub fn write_reg(&self, addr: u8, reg: u8, val: u8) -> Result<(), EspError> {
        self.write(addr, &[reg, val])
    }

    /// Read-modify-write: replace the bits in `mask` with `val`.
    pub fn update_reg(&self, addr: u8, reg: u8, mask: u8, val: u8) -> Result<(), EspError> {
        let old = self.read_reg(addr, reg)?;
        self.write_reg(addr, reg, (old & !mask) | (val & mask))
    }
}
