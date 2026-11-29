//! Settings in NVS (namespace "pull"): survive deep sleep and updates.

use esp_idf_svc::nvs::{EspDefaultNvsPartition, EspNvs, NvsDefault};
use esp_idf_svc::sys::EspError;
use log::warn;

pub struct Settings {
    nvs: EspNvs<NvsDefault>,
}

impl Settings {
    pub fn open(part: EspDefaultNvsPartition) -> Result<Settings, EspError> {
        Ok(Settings { nvs: EspNvs::new(part, "pull", true)? })
    }

    pub fn get_u32(&self, key: &str) -> Option<u32> {
        self.nvs.get_u32(key).unwrap_or_else(|e| {
            warn!("nvs get {key}: {e}");
            None
        })
    }

    pub fn set_u32(&mut self, key: &str, v: u32) {
        if self.get_u32(key) != Some(v) {
            if let Err(e) = self.nvs.set_u32(key, v) {
                warn!("nvs set {key}: {e}");
            }
        }
    }

    pub fn get_str(&self, key: &str) -> Option<String> {
        let mut buf = [0u8; 256];
        match self.nvs.get_str(key, &mut buf) {
            Ok(v) => v.map(str::to_owned),
            Err(e) => {
                warn!("nvs get {key}: {e}");
                None
            }
        }
    }

    pub fn set_str(&mut self, key: &str, v: &str) {
        if self.get_str(key).as_deref() != Some(v) {
            if let Err(e) = self.nvs.set_str(key, v) {
                warn!("nvs set {key}: {e}");
            }
        }
    }

    pub fn remove(&mut self, key: &str) {
        let _ = self.nvs.remove(key);
    }
}

pub const LATCH_MS: &str = "latch_ms";
pub const BRIGHTNESS: &str = "brightness";
/// Appearance: 0 dark, 1 light, 2 auto.
pub const THEME: &str = "theme";
/// Location for Auto, "lat,lon" in degrees.
pub const LOCATION: &str = "location";
/// EXPERIMENT: sound volume 0..100 (system center, console `vol`).
pub const VOLUME: &str = "volume";
/// EXPERIMENT: 1 = sound muted (the level is kept).
pub const MUTED: &str = "muted";
/// Test board: 1 = Bluetooth stays off (console `ble off`), so a second hub on
/// the bench never takes the ShotStopper's connection from the real one.
pub const BLE_OFF: &str = "ble_off";
/// Automatic power off: minutes asleep before the hub switches off, 0 =
/// never (Settings page, console `autooff`; absent: `AUTO_OFF_DEFAULT`).
pub const AUTO_OFF: &str = "auto_off";
/// Automatic sleep: seconds idle on the ready screen, 0 = never (Settings
/// page; absent: `IDLE_SLEEP_DEFAULT`).
pub const IDLE_SLEEP: &str = "idle_sleep";
/// The done screen compares with the bag's previous shot: 0 = off (Settings
/// page; absent: on).
pub const COMPARE: &str = "compare";
/// The done screen draws the shot's weight and flow: 0 = off (Settings page;
/// absent: on).
pub const CURVE: &str = "curve";
/// Console `powertest`: run the sleep-current steps from the next power-on.
pub const POWERTEST: &str = "powertest";
/// The Micra's Bluetooth token, the server's copy (`docs/micra.md`).
pub const MICRA_TOKEN: &str = "micra_token";
/// Debug: 1 = the ready screen never sleeps on its own (console `awake`).
pub const STAY_AWAKE: &str = "stay_awake";
/// The hub's time zone as a POSIX TZ rule from the server (summer time
/// included); preferred to TZ_OFFSET.
pub const TZ_RULE: &str = "tz_rule";
/// Local time offset from the server (seconds, stored as the bits of an i32).
pub const TZ_OFFSET: &str = "tz_offset";
