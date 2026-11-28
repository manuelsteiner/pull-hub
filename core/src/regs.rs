//! Register maps and pure decode/encode helpers for the board's I2C chips.
//! No I/O here: the firmware drivers read and write bytes, this module
//! turns them into values (tested on the host). Sources: XPowersLib
//! (AXP2101), SensorLib (QMI8658, PCF85063), the TCA9554 datasheet and Waveshare's BSP.

/// TCA9554 I/O expander at 0x20.
/// CST820 touch controller at 0x15 (the CST816S register sheet applies).
pub mod cst820 {
    pub const ADDR: u8 = 0x15;
    /// Non-zero: never drops to its low-power scan. Ours come with 1: about
    /// 1.6 mA scanning all through deep sleep; 0 scans at a few µA and still
    /// wakes the hub on a touch.
    pub const DIS_AUTO_SLEEP: u8 = 0xFE;
}

pub mod tca9554 {
    pub const ADDR: u8 = 0x20;
    pub const REG_INPUT: u8 = 0x00;
    pub const REG_OUTPUT: u8 = 0x01;
    pub const REG_CONFIG: u8 = 0x03;

    pub const LCD_RESET: u8 = 1 << 0;
    pub const DSI_PWR_EN: u8 = 1 << 1;
    pub const TP_RESET: u8 = 1 << 2;
    pub const RTC_INT: u8 = 1 << 3;
    pub const SYS_OUT: u8 = 1 << 4;
    pub const AXP_IRQ: u8 = 1 << 5;
    pub const QMI_INT1: u8 = 1 << 6;
    pub const SD_CS: u8 = 1 << 7;

    /// Pins we drive; the rest are inputs (config bit 1 = input).
    pub const OUTPUTS: u8 = LCD_RESET | DSI_PWR_EN | TP_RESET | SD_CS;
    pub const CONFIG: u8 = !OUTPUTS;
}

/// AXP2101 power management at 0x34.
pub mod axp2101 {
    pub const ADDR: u8 = 0x34;
    pub const STATUS1: u8 = 0x00;
    pub const STATUS2: u8 = 0x01;
    pub const COMMON_CONFIG: u8 = 0x10;
    /// Bit 1: holding PWR past the OFFLEVEL time acts in hardware; bit 0:
    /// 1 = restart, 0 = power off (XPowersLib `enableLongPressShutdown`,
    /// `setLongPressRestart`).
    pub const PWROFF_EN: u8 = 0x22;
    /// Rail switches: DCDC1-5 (bits 0-4); ALDO1-4, BLDO1-2, CPUSLDO, DLDO1
    /// (bits 0-7); DLDO2 (bit 0).
    pub const DC_ONOFF: u8 = 0x80;
    pub const LDO_ONOFF0: u8 = 0x90;
    pub const LDO_ONOFF1: u8 = 0x91;
    /// ALDO1: the codec's analog side and the microphone (A3V3).
    pub const ALDO1: u8 = 1 << 0;
    /// The rails the Waveshare 1.8 board does not connect (schematic): all
    /// on from the factory, about 0.7 mA asleep (PPK2, 2026-11-27).
    pub const UNUSED_DCDCS: u8 = 0b0000_1110;
    pub const UNUSED_LDOS0: u8 = 0b1111_1110;
    pub const UNUSED_LDOS1: u8 = 0b0000_0001;
    /// Bit 3: fuel gauge; bit 1: battery charging (XPowersLib
    /// `enableCellbatteryCharge`); bit 0: watchdog. 0x0A from the factory.
    pub const CHARGE_GAUGE_WDT_CTRL: u8 = 0x18;
    pub const GAUGE: u8 = 1 << 3;
    pub const IRQ_LEVEL_CTRL: u8 = 0x27;
    pub const ADC_CHANNEL_CTRL: u8 = 0x30;
    pub const ADC_BATT_H: u8 = 0x34;
    pub const ADC_BATT_L: u8 = 0x35;
    pub const INTEN1: u8 = 0x40;
    pub const INTSTS1: u8 = 0x48;
    pub const TS_PIN_CTRL: u8 = 0x50;
    pub const IPRECHG_SET: u8 = 0x61;
    pub const ICC_CHG_SET: u8 = 0x62;
    pub const ITERM_CHG_SET: u8 = 0x63;
    pub const CV_CHG_VOL_SET: u8 = 0x64;
    pub const BAT_DET_CTRL: u8 = 0x68;
    pub const BAT_PERCENT: u8 = 0xA4;

    /// ICC_CHG_SET codes: 0..=3 are 0/25/50/75 mA, from 4 on 100 mA + 25 mA steps up to 200 mA.
    pub fn charge_current_code(ma: u16) -> u8 {
        match ma {
            0..=12 => 0,
            13..=37 => 1,
            38..=62 => 2,
            63..=87 => 3,
            _ => (4 + (ma.min(200) - 100) / 25) as u8,
        }
    }

    /// CV_CHG_VOL_SET codes: 1 = 4.0 V, 2 = 4.1 V, 3 = 4.2 V (XPowersLib `CHG_VOL_4V1` = 2).
    pub fn charge_voltage_code(mv: u16) -> u8 {
        match mv {
            0..=4049 => 1,
            4050..=4149 => 2,
            _ => 3,
        }
    }

    /// Battery voltage in mV from the 13-bit ADC (high 5 bits + low 8).
    pub fn battery_mv(h: u8, l: u8) -> u16 {
        (((h & 0x1F) as u16) << 8) | l as u16
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum Charge {
        Standby,
        Charging,
        Discharging,
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct Status {
        pub battery_present: bool,
        pub vbus_good: bool,
        pub charge: Charge,
    }

    pub fn status(status1: u8, status2: u8) -> Status {
        let charge = match status2 >> 5 {
            1 => Charge::Charging,
            2 => Charge::Discharging,
            _ => Charge::Standby,
        };
        Status { battery_present: status1 & (1 << 3) != 0, vbus_good: status1 & (1 << 5) != 0, charge }
    }

    /// Interrupt enable/status bits we use (24 bits over INTEN1..3 / INTSTS1..3).
    pub const IRQ_PKEY_LONG: u32 = 1 << 10;
    pub const IRQ_PKEY_SHORT: u32 = 1 << 11;
    pub const IRQ_VBUS_REMOVE: u32 = 1 << 14;
    pub const IRQ_VBUS_INSERT: u32 = 1 << 15;
    pub const IRQ_CHG_START: u32 = 1 << 19;
    pub const IRQ_CHG_DONE: u32 = 1 << 20;
    pub const IRQ_USED: u32 = IRQ_PKEY_LONG | IRQ_PKEY_SHORT | IRQ_VBUS_REMOVE | IRQ_VBUS_INSERT | IRQ_CHG_START | IRQ_CHG_DONE;

    /// The three INTEN bytes for a 24-bit mask.
    pub fn irq_bytes(mask: u32) -> [u8; 3] {
        [mask as u8, (mask >> 8) as u8, (mask >> 16) as u8]
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
    pub struct Events {
        pub long_press: bool,
        pub short_press: bool,
        pub vbus_in: bool,
        pub vbus_out: bool,
        pub charge_started: bool,
        pub charge_done: bool,
    }

    pub fn events(sts: [u8; 3]) -> Events {
        let m = sts[0] as u32 | (sts[1] as u32) << 8 | (sts[2] as u32) << 16;
        Events {
            long_press: m & IRQ_PKEY_LONG != 0,
            short_press: m & IRQ_PKEY_SHORT != 0,
            vbus_in: m & IRQ_VBUS_INSERT != 0,
            vbus_out: m & IRQ_VBUS_REMOVE != 0,
            charge_started: m & IRQ_CHG_START != 0,
            charge_done: m & IRQ_CHG_DONE != 0,
        }
    }

    /// IRQ_LEVEL_CTRL bits 5:4: long-press time 1 s, 1.5 s, 2 s, 2.5 s.
    pub fn long_press_code(ms: u16) -> u8 {
        match ms {
            0..=1249 => 0,
            1250..=1749 => 1,
            1750..=2249 => 2,
            _ => 3,
        }
    }

    /// IRQ_LEVEL_CTRL bits 3:2 (OFFLEVEL): the hardware long press, 4, 6, 8 or 10 s.
    pub fn off_level_code(ms: u16) -> u8 {
        match ms {
            0..=4999 => 0,
            5000..=6999 => 1,
            7000..=8999 => 2,
            _ => 3,
        }
    }
}

/// QMI8658 IMU at 0x6B.
pub mod qmi8658 {
    pub const ADDR: u8 = 0x6B;
    pub const CTRL1: u8 = 0x02;
    pub const CTRL2: u8 = 0x03;
    pub const CTRL7: u8 = 0x08;
    pub const CTRL9: u8 = 0x0A;
    pub const CAL1_L: u8 = 0x0B;
    pub const CAL1_H: u8 = 0x0C;
    pub const STATUS_INT: u8 = 0x2D;
    pub const RESET: u8 = 0x60;
    pub const RST_RESULT: u8 = 0x4D;

    pub const RESET_VALUE: u8 = 0xB0;
    pub const RST_DONE: u8 = 0x80;
    pub const CTRL9_DONE: u8 = 0x80;
    pub const CMD_ACK: u8 = 0x00;
    pub const CMD_WRITE_WOM: u8 = 0x08;
    /// CTRL1 bit 6: register address auto-increment; bit 3: INT1 enable; bit 0: sensors off.
    pub const CTRL1_ADDR_AI: u8 = 1 << 6;
    pub const CTRL1_INT1_EN: u8 = 1 << 3;
    pub const CTRL1_SENSOR_DISABLE: u8 = 1 << 0;

    /// CTRL2 for wake on motion: 8 g range, low-power accel ODR (3, 11 or 21 Hz).
    pub fn wom_ctrl2(odr_hz: u8) -> u8 {
        let odr = match odr_hz {
            0..=3 => 0x0F,
            4..=11 => 0x0E,
            _ => 0x0D,
        };
        (0x02 << 4) | odr
    }

    /// CAL1_H for wake on motion on INT1 (initial level high) with a blanking time (samples, 0..=63).
    pub fn wom_cal1_h(blanking: u8) -> u8 {
        (0x02 << 6) | (blanking & 0x3F)
    }
}

/// PCF85063 real-time clock at 0x51: keeps UTC across power-off, so shots
/// logged offline after a cold start still get a start time.
pub mod pcf85063 {
    pub const ADDR: u8 = 0x51;
    pub const CTRL1: u8 = 0x00;
    /// CTRL1: bit 5 STOP, bit 1 12-hour mode (we use 24 h).
    pub const CTRL1_STOP: u8 = 1 << 5;
    pub const CTRL1_12H: u8 = 1 << 1;
    /// Seconds .. years, read and written as one 7-byte burst.
    pub const SECONDS: u8 = 0x04;
    /// Seconds register bit 7: the oscillator stopped, the time is not valid.
    const OS: u8 = 1 << 7;

    /// Earliest time we accept as set (2025-01-01), anything before is a reset clock.
    pub const VALID_FROM: i64 = 1_735_689_600;

    fn bcd(v: u8) -> Option<u32> {
        let (hi, lo) = (v >> 4, v & 0x0F);
        (hi < 10 && lo < 10).then_some(u32::from(hi * 10 + lo))
    }

    fn to_bcd(v: u32) -> u8 {
        ((v / 10) << 4 | (v % 10)) as u8
    }

    /// Days since 1970-01-01 for a civil date (H. Hinnant's algorithm).
    fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
        let y = if m <= 2 { y - 1 } else { y };
        let era = y.div_euclid(400);
        let yoe = y - era * 400;
        let mp = i64::from((m + 9) % 12);
        let doy = (153 * mp + 2) / 5 + i64::from(d) - 1;
        let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
        era * 146_097 + doe - 719_468
    }

    fn civil_from_days(z: i64) -> (i64, u32, u32) {
        let z = z + 719_468;
        let era = z.div_euclid(146_097);
        let doe = z - era * 146_097;
        let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
        let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
        (yoe + era * 400 + i64::from(m <= 2), m, d)
    }

    /// Unix seconds from registers 0x04..=0x0A, or `None` when the oscillator
    /// stopped (battery ran flat) or the contents make no sense.
    pub fn decode(r: [u8; 7]) -> Option<i64> {
        if r[0] & OS != 0 {
            return None;
        }
        let (s, min, h) = (bcd(r[0] & 0x7F)?, bcd(r[1] & 0x7F)?, bcd(r[2] & 0x3F)?);
        let (d, m, y) = (bcd(r[3] & 0x3F)?, bcd(r[5] & 0x1F)?, bcd(r[6])?);
        if s > 59 || min > 59 || h > 23 || !(1..=31).contains(&d) || !(1..=12).contains(&m) {
            return None;
        }
        let days = days_from_civil(2000 + i64::from(y), m, d);
        let unix = days * 86_400 + i64::from(h * 3600 + min * 60 + s);
        (unix >= VALID_FROM).then_some(unix)
    }

    /// Registers 0x04..=0x0A for Unix seconds (UTC; years 2000-2099).
    /// Writing the seconds also clears the oscillator-stop flag.
    pub fn encode(unix: i64) -> [u8; 7] {
        let days = unix.div_euclid(86_400);
        let secs = unix.rem_euclid(86_400) as u32;
        let (y, m, d) = civil_from_days(days);
        let weekday = (days + 4).rem_euclid(7) as u8; // 1970-01-01 was a Thursday; 0 = Sunday
        [
            to_bcd(secs % 60),
            to_bcd(secs / 60 % 60),
            to_bcd(secs / 3600),
            to_bcd(d),
            weekday,
            to_bcd(m),
            to_bcd((y - 2000).rem_euclid(100) as u32),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn axp2101_charge_settings() {
        assert_eq!(axp2101::charge_current_code(100), 4); // XPowersLib CHG_CUR_100MA = 4
        assert_eq!(axp2101::charge_current_code(200), 8);
        assert_eq!(axp2101::charge_current_code(50), 2);
        assert_eq!(axp2101::charge_voltage_code(4100), 2); // CHG_VOL_4V1 = 2
        assert_eq!(axp2101::charge_voltage_code(4200), 3);
        assert_eq!(axp2101::long_press_code(1500), 1); // IRQ_TIME_1S5 = 1
        assert_eq!(axp2101::off_level_code(4000), 0); // XPOWERS_POWEROFF_4S = 0
        assert_eq!(axp2101::off_level_code(6000), 1);
        assert_eq!(axp2101::off_level_code(10_000), 3);
    }

    #[test]
    fn axp2101_decoding() {
        assert_eq!(axp2101::battery_mv(0xEF, 0x68), 0x0F68); // high bits masked to 5
        let s = axp2101::status(0b0010_1000, 0b0010_0000);
        assert_eq!(s, axp2101::Status { battery_present: true, vbus_good: true, charge: axp2101::Charge::Charging });
        assert_eq!(axp2101::status(0, 0b0100_0000).charge, axp2101::Charge::Discharging);
        let e = axp2101::events([0, 0b0000_0100, 0b0001_0000]);
        assert!(e.long_press && e.charge_done && !e.short_press);
        assert_eq!(axp2101::irq_bytes(axp2101::IRQ_USED), [0x00, 0xCC, 0x18]);
    }

    #[test]
    fn qmi8658_wom_bytes() {
        assert_eq!(qmi8658::wom_ctrl2(11), 0x2E);
        assert_eq!(qmi8658::wom_cal1_h(0x20), 0xA0);
    }

    #[test]
    fn tca9554_config_keeps_inputs() {
        assert_eq!(tca9554::CONFIG & tca9554::AXP_IRQ, tca9554::AXP_IRQ);
        assert_eq!(tca9554::CONFIG & tca9554::DSI_PWR_EN, 0);
    }

    #[test]
    fn rtc_round_trip_and_known_dates() {
        use super::pcf85063::*;
        // 2026-11-21 14:05:09 UTC, a Saturday.
        let t = 1_795_269_909;
        let r = encode(t);
        assert_eq!(r, [0x09, 0x05, 0x14, 0x21, 6, 0x11, 0x26]);
        assert_eq!(decode(r), Some(t));
        // Leap day and the turn of a year.
        for t in [1_835_481_599, 1_835_481_600, 1_798_761_599, 1_798_761_600, VALID_FROM] {
            assert_eq!(decode(encode(t)), Some(t), "{t}");
        }
    }

    #[test]
    fn rtc_rejects_a_stopped_or_unset_clock() {
        use super::pcf85063::*;
        let mut r = encode(1_795_269_909);
        r[0] |= 0x80;
        assert_eq!(decode(r), None, "oscillator stopped");
        assert_eq!(decode([0, 0, 0, 1, 6, 1, 0]), None, "2000-01-01 is a reset clock");
        assert_eq!(decode([0x5A, 0, 0, 1, 0, 1, 0x26]), None, "not BCD");
    }
}
