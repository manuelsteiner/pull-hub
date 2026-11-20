//! Minimal I2C master bus on the ESP-IDF `i2c_master` driver (the new driver,
//! which the LCD/touch components also use; mixing it with the legacy driver
//! is not allowed).

use esp_idf_svc::sys::{self, esp, EspError};

const TIMEOUT_MS: i32 = 50;

pub struct Bus {
    handle: sys::i2c_master_bus_handle_t,
}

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
        Ok(Self { handle })
    }

    /// Addresses 0x08..=0x77 that ACK.
    pub fn scan(&self) -> Vec<u8> {
        (0x08..=0x77u8)
            // SAFETY: the bus handle is valid for the lifetime of self.
            .filter(|&a| unsafe { sys::i2c_master_probe(self.handle, a as u16, TIMEOUT_MS) } == sys::ESP_OK)
            .collect()
    }

    /// Write `data` to the device at `addr` (7-bit), 400 kHz.
    pub fn write(&self, addr: u8, data: &[u8]) -> Result<(), EspError> {
        let dev_cfg = sys::i2c_device_config_t {
            dev_addr_length: sys::i2c_addr_bit_len_t_I2C_ADDR_BIT_LEN_7,
            device_address: addr as u16,
            scl_speed_hz: 400_000,
            ..Default::default()
        };
        let mut dev = core::ptr::null_mut();
        // SAFETY: valid bus handle and config; the device is removed again below.
        esp!(unsafe { sys::i2c_master_bus_add_device(self.handle, &dev_cfg, &mut dev) })?;
        let res = esp!(unsafe { sys::i2c_master_transmit(dev, data.as_ptr(), data.len(), TIMEOUT_MS) });
        unsafe { sys::i2c_master_bus_rm_device(dev) };
        res
    }
}

impl Drop for Bus {
    fn drop(&mut self) {
        // SAFETY: handle came from i2c_new_master_bus and all devices were removed.
        unsafe { sys::i2c_del_master_bus(self.handle) };
    }
}
