//! Board facts that can be checked without touching hardware: the expected
//! I2C devices and how to tell the two board revisions apart.

/// TCA9554 I/O expander.
pub const ADDR_EXPANDER: u8 = 0x20;
/// CST820 touch (V2 boards).
pub const ADDR_TOUCH_CST820: u8 = 0x15;
/// FT3168 touch (V1 boards).
pub const ADDR_TOUCH_FT3168: u8 = 0x38;

/// Expected devices on the shared I2C bus (SCL GPIO14, SDA GPIO15).
pub const KNOWN_DEVICES: &[(u8, &str)] = &[
    (ADDR_TOUCH_CST820, "CST820 touch (V2)"),
    (0x18, "ES8311 audio codec"),
    (ADDR_EXPANDER, "TCA9554 I/O expander"),
    (0x34, "AXP2101 power management"),
    (ADDR_TOUCH_FT3168, "FT3168 touch (V1)"),
    (0x51, "PCF85063 RTC"),
    (0x6B, "QMI8658 IMU"),
];

/// Name of a known device at `addr`, if any.
pub fn device_name(addr: u8) -> Option<&'static str> {
    KNOWN_DEVICES
        .iter()
        .find(|(a, _)| *a == addr)
        .map(|(_, name)| *name)
}

/// The two hardware revisions of the Waveshare ESP32-S3-Touch-AMOLED-1.8.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BoardRevision {
    /// SH8601 display, FT3168 touch at 0x38.
    V1,
    /// CO5300 display, CST820 touch at 0x15.
    V2,
}

impl BoardRevision {
    /// Detect the revision from the addresses that answered an I2C scan.
    /// The touch reset must be released (expander EXIO2 high) before the scan.
    /// Returns `None` if neither touch controller answered.
    pub fn from_scan(found: &[u8]) -> Option<Self> {
        if found.contains(&ADDR_TOUCH_CST820) {
            Some(Self::V2)
        } else if found.contains(&ADDR_TOUCH_FT3168) {
            Some(Self::V1)
        } else {
            None
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Self::V1 => "V1 (SH8601 display, FT3168 touch)",
            Self::V2 => "V2 (CO5300 display, CST820 touch)",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_v2_from_cst820() {
        let scan = [0x15, 0x18, 0x20, 0x34, 0x51, 0x6B];
        assert_eq!(BoardRevision::from_scan(&scan), Some(BoardRevision::V2));
    }

    #[test]
    fn detects_v1_from_ft3168() {
        let scan = [0x18, 0x20, 0x34, 0x38, 0x51, 0x6B];
        assert_eq!(BoardRevision::from_scan(&scan), Some(BoardRevision::V1));
    }

    #[test]
    fn unknown_without_touch() {
        assert_eq!(BoardRevision::from_scan(&[0x20, 0x34]), None);
    }

    #[test]
    fn names_known_devices() {
        assert_eq!(device_name(0x34), Some("AXP2101 power management"));
        assert_eq!(device_name(0x77), None);
    }
}
