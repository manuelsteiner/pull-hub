//! Board bring-up and the I2C chips: TCA9554 expander, AXP2101 PMU,
//! QMI8658 IMU, PCF85063 RTC, plus revision detection. Register values come from
//! `pull_core::regs` (host-tested); this file only moves bytes.

use std::sync::Arc;
use std::thread;
use std::time::Duration;

use esp_idf_svc::sys::{self, EspError};
use log::{info, warn};
use pull_core::board::{self as facts, BoardRevision};
use pull_core::regs::{axp2101 as axp, cst820 as cst, pcf85063 as rtc, qmi8658 as qmi, tca9554 as tca};

use crate::i2c::Bus;

pub const I2C_PORT: i32 = 0;
pub const I2C_SDA: i32 = 15;
pub const I2C_SCL: i32 = 14;

/// Charge limits from the brief: 4.1 V, about 100 mA.
const CHARGE_MV: u16 = 4100;
const CHARGE_MA: u16 = 100;
/// Long press on PWR (spec: 1.5 s, then sleep animation and power off).
const LONG_PRESS_MS: u16 = 1500;
/// Held this long, the PMU power-cycles the board on its own: a hard reset
/// that works with the firmware hung (a healthy hub is off well before).
const HARD_RESET_MS: u16 = 6000;

pub struct Expander {
    bus: Arc<Bus>,
    out: u8,
}

impl Expander {
    /// Configure outputs and release resets with power on (Waveshare's
    /// `board_variant.c` sequence: resets low first, then everything high).
    pub fn init(bus: Arc<Bus>) -> Result<Expander, EspError> {
        bus.write_reg(tca::ADDR, tca::REG_CONFIG, tca::CONFIG)?;
        bus.write_reg(tca::ADDR, tca::REG_OUTPUT, tca::SD_CS)?;
        thread::sleep(Duration::from_millis(20));
        bus.write_reg(tca::ADDR, tca::REG_OUTPUT, tca::OUTPUTS)?;
        thread::sleep(Duration::from_millis(150));
        Ok(Expander { bus, out: tca::OUTPUTS })
    }

    pub fn set(&mut self, pins: u8, high: bool) -> Result<(), EspError> {
        self.out = if high { self.out | pins } else { self.out & !pins };
        self.bus.write_reg(tca::ADDR, tca::REG_OUTPUT, self.out)
    }

    /// Reading the input port clears the expander's interrupt.
    pub fn read_inputs(&self) -> Result<u8, EspError> {
        self.bus.read_reg(tca::ADDR, tca::REG_INPUT)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PmuStatus {
    pub battery_mv: u16,
    pub percent: Option<u8>,
    pub vbus: bool,
    pub charge: axp::Charge,
}

pub struct Pmu {
    bus: Arc<Bus>,
}

impl Pmu {
    pub fn init(bus: Arc<Bus>) -> Result<Pmu, EspError> {
        let a = axp::ADDR;
        // The board has no battery thermistor: TS pin as plain input, no TS ADC.
        bus.update_reg(a, axp::TS_PIN_CTRL, 0x1F, 0x10)?;
        // ADC: battery (bit 0) and VBUS (bit 2) on, TS (bit 1) off.
        bus.update_reg(a, axp::ADC_CHANNEL_CTRL, 0b0000_0111, 0b0000_0101)?;
        bus.update_reg(a, axp::BAT_DET_CTRL, 0x01, 0x01)?;
        // The gauge is on from the factory; a bench sleep step switches it off.
        bus.update_reg(a, axp::CHARGE_GAUGE_WDT_CTRL, axp::GAUGE, axp::GAUGE)?;
        // Charging: 50 mA precharge, 100 mA constant current, 25 mA termination, 4.1 V.
        bus.update_reg(a, axp::IPRECHG_SET, 0x0F, 2)?;
        bus.update_reg(a, axp::ICC_CHG_SET, 0x1F, axp::charge_current_code(CHARGE_MA))?;
        bus.update_reg(a, axp::ITERM_CHG_SET, 0x0F, 1)?;
        bus.update_reg(a, axp::CV_CHG_VOL_SET, 0x07, axp::charge_voltage_code(CHARGE_MV))?;
        // Long press at 1.5 s.
        bus.update_reg(a, axp::IRQ_LEVEL_CTRL, 0x30, axp::long_press_code(LONG_PRESS_MS) << 4)?;
        // Hard reset at 6 s: restart (not power off) in hardware.
        bus.update_reg(a, axp::IRQ_LEVEL_CTRL, 0x0C, axp::off_level_code(HARD_RESET_MS) << 2)?;
        bus.update_reg(a, axp::PWROFF_EN, 0x03, 0x03)?;
        // Rails: the unused ones off for good, ALDO1 (codec, microphone) on;
        // `prepare_sleep` switches ALDO1 off.
        bus.update_reg(a, axp::DC_ONOFF, axp::UNUSED_DCDCS, 0)?;
        bus.update_reg(a, axp::LDO_ONOFF0, axp::UNUSED_LDOS0 | axp::ALDO1, axp::ALDO1)?;
        bus.update_reg(a, axp::LDO_ONOFF1, axp::UNUSED_LDOS1, 0)?;
        // Interrupts: only the ones we poll; clear anything pending.
        for (i, b) in axp::irq_bytes(axp::IRQ_USED).into_iter().enumerate() {
            bus.write_reg(a, axp::INTEN1 + i as u8, b)?;
            bus.write_reg(a, axp::INTSTS1 + i as u8, 0xFF)?;
        }
        info!("PMU: charge {} mA up to {} mV, long press {} ms, hard reset {} ms", CHARGE_MA, CHARGE_MV, LONG_PRESS_MS, HARD_RESET_MS);
        Ok(Pmu { bus })
    }

    pub fn status(&self) -> Result<PmuStatus, EspError> {
        let a = axp::ADDR;
        let s = axp::status(self.bus.read_reg(a, axp::STATUS1)?, self.bus.read_reg(a, axp::STATUS2)?);
        let (mv, percent) = if s.battery_present {
            let mv = axp::battery_mv(self.bus.read_reg(a, axp::ADC_BATT_H)?, self.bus.read_reg(a, axp::ADC_BATT_L)?);
            (mv, Some(self.bus.read_reg(a, axp::BAT_PERCENT)?.min(100)))
        } else {
            (0, None)
        };
        Ok(PmuStatus { battery_mv: mv, percent, vbus: s.vbus_good, charge: s.charge })
    }

    /// Pending power-key, VBUS and charger events (cleared by reading).
    pub fn events(&self) -> Result<axp::Events, EspError> {
        let a = axp::ADDR;
        let mut sts = [0u8; 3];
        for (i, b) in sts.iter_mut().enumerate() {
            *b = self.bus.read_reg(a, axp::INTSTS1 + i as u8)?;
        }
        for (i, b) in sts.iter().enumerate() {
            if *b != 0 {
                self.bus.write_reg(a, axp::INTSTS1 + i as u8, *b)?;
            }
        }
        Ok(axp::events(sts))
    }

    /// Software power off (only PWR turns it back on).
    pub fn power_off(&self) -> Result<(), EspError> {
        self.bus.update_reg(axp::ADDR, axp::COMMON_CONFIG, 0x01, 0x01)
    }
}

pub struct Imu {
    bus: Arc<Bus>,
}

impl Imu {
    pub fn new(bus: Arc<Bus>) -> Imu {
        Imu { bus }
    }

    fn reset(&self) -> Result<(), EspError> {
        let a = qmi::ADDR;
        self.bus.write_reg(a, qmi::RESET, qmi::RESET_VALUE)?;
        thread::sleep(Duration::from_millis(2)); // NAKs while resetting
        for _ in 0..50 {
            if let Ok(v) = self.bus.read_reg(a, qmi::RST_RESULT) {
                if v != 0xFF && v & qmi::RST_DONE != 0 {
                    return self.bus.update_reg(a, qmi::CTRL1, qmi::CTRL1_ADDR_AI, qmi::CTRL1_ADDR_AI);
                }
            }
            thread::sleep(Duration::from_millis(10));
        }
        Err(EspError::from_infallible::<{ sys::ESP_ERR_TIMEOUT }>())
    }

    fn command(&self, cmd: u8) -> Result<(), EspError> {
        let a = qmi::ADDR;
        self.bus.write_reg(a, qmi::CTRL9, cmd)?;
        let wait = |done: bool| {
            for _ in 0..100 {
                if let Ok(s) = self.bus.read_reg(a, qmi::STATUS_INT) {
                    if (s & qmi::CTRL9_DONE != 0) == done {
                        return true;
                    }
                }
                thread::sleep(Duration::from_millis(1));
            }
            false
        };
        let ok = wait(true);
        self.bus.write_reg(a, qmi::CTRL9, qmi::CMD_ACK)?;
        if ok && wait(false) {
            Ok(())
        } else {
            Err(EspError::from_infallible::<{ sys::ESP_ERR_TIMEOUT }>())
        }
    }

    /// Accelerometer and gyro off, internal oscillator off (lowest power).
    pub fn power_down(&self) -> Result<(), EspError> {
        self.bus.write_reg(qmi::ADDR, qmi::CTRL7, 0x00)?;
        self.bus.update_reg(qmi::ADDR, qmi::CTRL1, qmi::CTRL1_SENSOR_DISABLE, qmi::CTRL1_SENSOR_DISABLE)
    }

    /// Wake on motion on INT1 (SensorLib's sequence): `threshold_mg` in mg,
    /// low-power accel at about 11 Hz. INT1 reaches the ESP32 only through
    /// the expander (EXIO6) and a wire from its INT pin to GPIO18.
    pub fn wake_on_motion(&self, threshold_mg: u8) -> Result<(), EspError> {
        let a = qmi::ADDR;
        self.reset()?;
        self.bus.update_reg(a, qmi::CTRL7, 0x01, 0x00)?;
        self.bus.write_reg(a, qmi::CTRL2, qmi::wom_ctrl2(11))?;
        self.bus.write_reg(a, qmi::CAL1_L, threshold_mg)?;
        self.bus.write_reg(a, qmi::CAL1_H, qmi::wom_cal1_h(0x20))?;
        self.command(qmi::CMD_WRITE_WOM)?;
        self.bus.update_reg(a, qmi::CTRL7, 0x01, 0x01)?;
        self.bus.update_reg(a, qmi::CTRL1, qmi::CTRL1_INT1_EN, qmi::CTRL1_INT1_EN)
    }
}

/// PCF85063 real-time clock (UTC).
pub struct Rtc {
    bus: Arc<Bus>,
}

impl Rtc {
    /// Unix seconds, or `None` when the clock was never set or lost power.
    pub fn read(&self) -> Result<Option<i64>, EspError> {
        let mut r = [0u8; 7];
        self.bus.write_read(rtc::ADDR, &[rtc::SECONDS], &mut r)?;
        Ok(rtc::decode(r))
    }

    /// Set the clock (running, 24-hour mode). Tried twice: the bus is shared
    /// with touch, PMU, codec and IMU, and one write in a soak run timed out
    /// (2026-11-29).
    pub fn write(&self, unix: i64) -> Result<(), EspError> {
        self.write_once(unix).or_else(|e| {
            info!("RTC write failed ({e}), trying again");
            thread::sleep(Duration::from_millis(20));
            self.write_once(unix)
        })
    }

    fn write_once(&self, unix: i64) -> Result<(), EspError> {
        self.bus.update_reg(rtc::ADDR, rtc::CTRL1, rtc::CTRL1_STOP | rtc::CTRL1_12H, 0)?;
        let mut data = [0u8; 8];
        data[0] = rtc::SECONDS;
        data[1..].copy_from_slice(&rtc::encode(unix));
        self.bus.write(rtc::ADDR, &data)
    }
}

pub struct Board {
    pub bus: Arc<Bus>,
    pub expander: Expander,
    pub revision: Option<BoardRevision>,
    pub pmu: Option<Pmu>,
    pub imu: Imu,
    pub rtc: Rtc,
}

impl Board {
    /// I2C bus, expander (resets released, display powered), revision, PMU.
    pub fn init() -> Result<Board, EspError> {
        let bus = Arc::new(Bus::new(I2C_PORT, I2C_SDA, I2C_SCL)?);
        log_scan("before reset release", &bus.scan());
        let expander = Expander::init(bus.clone())?;
        let found = bus.scan();
        log_scan("after reset release", &found);
        let revision = BoardRevision::from_scan(&found);
        match revision {
            Some(r) => info!("Board revision: {}", r.description()),
            None => warn!("Board revision: unknown (no touch controller at 0x15 or 0x38)"),
        }
        let pmu = match Pmu::init(bus.clone()) {
            Ok(p) => Some(p),
            Err(e) => {
                warn!("PMU init failed: {e}");
                None
            }
        };
        Ok(Board { imu: Imu::new(bus.clone()), rtc: Rtc { bus: bus.clone() }, bus, expander, revision, pmu })
    }

    pub fn is_v2(&self) -> bool {
        self.revision == Some(BoardRevision::V2)
    }

    /// Before deep sleep (milestone 3): display off and unpowered, codec and
    /// amplifier off and unpowered, IMU down (or armed for wake on motion),
    /// pending expander interrupt cleared. The touch controller goes to its
    /// low-power scan (its sleep command would stop touch detection, and touch
    /// wakes the hub). Sleep current 21 -> about 2 mA at 5 V USB (PPK2).
    pub fn prepare_sleep(&mut self, wake_on_motion: bool) {
        // SAFETY: plain C calls into our board component; harmless if not initialised.
        let _ = unsafe { sys::board::pull_display_on(false) };
        if let Err(e) = self.expander.set(tca::DSI_PWR_EN, false) {
            warn!("display power off failed: {e}");
        }
        // SAFETY: plain C call into our board component; harmless without sound.
        let _ = unsafe { sys::board::pull_audio_sleep() };
        if self.pmu.is_some() {
            if let Err(e) = self.bus.update_reg(axp::ADDR, axp::LDO_ONOFF0, axp::ALDO1, 0) {
                warn!("codec rail off failed: {e}");
            }
        }
        if self.is_v2() {
            if let Err(e) = self.bus.write_reg(cst::ADDR, cst::DIS_AUTO_SLEEP, 0) {
                warn!("touch low-power scan failed: {e}");
            }
        }
        let imu = if wake_on_motion { self.imu.wake_on_motion(48) } else { self.imu.power_down() };
        if let Err(e) = imu {
            warn!("IMU low power failed: {e}");
        }
        match self.expander.read_inputs() {
            Ok(v) => info!("expander inputs before sleep: {v:08b}"),
            Err(e) => warn!("expander read failed: {e}"),
        }
    }
}

fn log_scan(label: &str, found: &[u8]) {
    info!("I2C scan {label}: {} device(s)", found.len());
    for &addr in found {
        info!("  0x{addr:02X}  {}", facts::device_name(addr).unwrap_or("unknown"));
    }
}
