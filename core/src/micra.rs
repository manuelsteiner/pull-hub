//! The La Marzocco Linea Micra over Bluetooth (`docs/micra.md`): the
//! characteristics, the answers it gives and the commands it takes. No
//! transport: the firmware's `micra` thread visits the machine (connect, sign
//! in, read or send, disconnect) and hands the results to the hub.
//!
//! Formats from pylamarzocco (`clients/_bluetooth.py` and its tests, MIT) and
//! Apollo 2 (`src/core/micra_link.cpp`, MIT); the mode and boilers answers were
//! seen on our Micra (firmware 1.17, 2026-11-26).

use serde::Deserialize;
use serde_json::Value;

/// Advertised name: "MICRA_<serial>".
pub const NAME_PREFIX: &str = "MICRA";
/// Write a value's name (plus NUL) here, wait [`READ_SETTLE_MS`], read the answer here.
pub const READ: &str = "0a0b7847-e12b-09a8-b04b-8e0922a9abab";
/// Commands: JSON plus NUL; the answer is read back from here.
pub const COMMAND: &str = "0b0b7847-e12b-09a8-b04b-8e0922a9abab";
/// Only present in pairing mode (then the others are missing).
pub const CONFIG_SEED: &str = "0c0b7847-e12b-09a8-b04b-8e0922a9abab";
/// The token (UTF-8, no NUL); reads [`AUTH_OK`] once accepted.
pub const AUTH: &str = "0d0b7847-e12b-09a8-b04b-8e0922a9abab";
pub const AUTH_OK: u8 = 0x01;
/// The machine swaps its answer in after this long.
pub const READ_SETTLE_MS: u64 = 150;
/// A request that has not answered by then has stalled (Apollo 2 drops the
/// link after 5 s rather than wait out NimBLE's 30 s).
pub const STALL_MS: u64 = 5_000;

/// What a visit reads, in order.
pub const READS: [&str; 4] = ["machineMode", "boilers", "tankStatus", "smartStandBy"];

/// Coffee boiler target in tenths of a °C: the Micra's range (La Marzocco's
/// cloud reports 80-100 °C for it, 2026-11-28) and the step per tap.
pub const COFFEE_MIN: u16 = 800;
pub const COFFEE_MAX: u16 = 1000;
pub const COFFEE_STEP: u16 = 5;

/// The Micra's steam levels 1-3 as steam boiler targets (°C): over Bluetooth
/// steam is set by temperature. Confirmed 2026-11-28: La Marzocco's cloud read
/// each of these, set over Bluetooth, as Level1, Level2 and Level3.
pub const STEAM_LEVELS: [u16; 3] = [126, 128, 131];

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Boiler {
    /// °C now.
    pub current: f32,
    /// °C aimed at.
    pub target: f32,
    pub enabled: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StandbyMode {
    /// Minutes counted from switching on.
    PowerOn,
    /// Minutes counted from the last shot.
    LastBrewing,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SmartStandby {
    pub enabled: bool,
    pub minutes: u16,
    pub mode: StandbyMode,
}

/// The machine as one visit found it. Values it did not answer stay `None`.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct MicraStatus {
    /// Brewing mode (on) or standby.
    pub on: Option<bool>,
    pub coffee: Option<Boiler>,
    pub steam: Option<Boiler>,
    /// `tankStatus`: true = has water (checked 2026-11-28 with the tank out).
    pub water: Option<bool>,
    pub standby: Option<SmartStandby>,
}

impl MicraStatus {
    /// Store one answer of [`READS`] (`name`, raw bytes as read).
    pub fn take(&mut self, name: &str, raw: &[u8]) {
        match name {
            "machineMode" => self.on = parse_mode(raw),
            "boilers" => {
                if let Some((coffee, steam)) = parse_boilers(raw) {
                    self.coffee = coffee;
                    self.steam = steam;
                }
            }
            "tankStatus" => self.water = parse_bool(raw),
            "smartStandBy" => self.standby = parse_standby(raw),
            _ => {}
        }
    }

    /// The steam level (1-3) closest to the steam target.
    pub fn steam_level(&self) -> Option<u8> {
        self.steam.map(|s| steam_level(s.target))
    }
}

/// The answer up to its NUL (the machine pads, sometimes with garbage after).
pub fn answer(raw: &[u8]) -> &[u8] {
    raw.split(|b| *b == 0).next().unwrap_or(&[])
}

fn json(raw: &[u8]) -> Option<Value> {
    serde_json::from_slice(answer(raw)).ok()
}

/// `"BrewingMode"` (on; also `"EcoMode"`) or `"StandBy"`.
pub fn parse_mode(raw: &[u8]) -> Option<bool> {
    match json(raw)?.as_str()? {
        "BrewingMode" | "EcoMode" => Some(true),
        "StandBy" => Some(false),
        _ => None,
    }
}

/// `true`, `false`, `"true"` or `"false"`.
pub fn parse_bool(raw: &[u8]) -> Option<bool> {
    match json(raw)? {
        Value::Bool(b) => Some(b),
        Value::String(s) if s == "true" => Some(true),
        Value::String(s) if s == "false" => Some(false),
        _ => None,
    }
}

/// Temperatures as `f64`: serde_json's `f32` path makes the Xtensa LLVM fail
/// ("Cannot select" a `[-1.0, 1.0]` float constant pool, see `ui/src/raster.rs`).
#[derive(Deserialize)]
struct RawBoiler {
    id: String,
    #[serde(rename = "isEnabled", default = "yes")]
    enabled: bool,
    target: f64,
    current: f64,
}

fn yes() -> bool {
    true
}

/// `[{"id":"SteamBoiler","isEnabled":true,"target":131,"current":45},
///   {"id":"CoffeeBoiler1",...}]`: (coffee, steam).
pub fn parse_boilers(raw: &[u8]) -> Option<(Option<Boiler>, Option<Boiler>)> {
    let list: Vec<RawBoiler> = serde_json::from_slice(answer(raw)).ok()?;
    let find = |id: &str| {
        list.iter().find(|b| b.id == id).map(|b| Boiler { current: b.current as f32, target: b.target as f32, enabled: b.enabled })
    };
    Some((find("CoffeeBoiler1"), find("SteamBoiler")))
}

/// `{"mode":"PowerOn","minutes":42,"enabled":"true"}` (`enabled` comes as a
/// bool or a string).
pub fn parse_standby(raw: &[u8]) -> Option<SmartStandby> {
    let v = json(raw)?;
    let mode = match v.get("mode")?.as_str()? {
        "PowerOn" => StandbyMode::PowerOn,
        "LastBrewing" => StandbyMode::LastBrewing,
        _ => return None,
    };
    let minutes = u16::try_from(v.get("minutes")?.as_u64()?).ok()?;
    let enabled = match v.get("enabled")? {
        Value::Bool(b) => *b,
        Value::String(s) => s == "true",
        _ => return None,
    };
    Some(SmartStandby { enabled, minutes, mode })
}

/// A command's answer: `{"id":"…","message":"Success","status":"success"}`.
pub fn reply_ok(raw: &[u8]) -> bool {
    json(raw).and_then(|v| v.get("status")?.as_str().map(|s| s == "success")).unwrap_or(false)
}

/// The level (1-3) whose temperature is closest to `target`.
pub fn steam_level(target: f32) -> u8 {
    let mut best = (0, f32::MAX);
    for (i, t) in STEAM_LEVELS.iter().enumerate() {
        let d = (*t as f32 - target).abs();
        if d < best.1 {
            best = (i, d);
        }
    }
    best.0 as u8 + 1
}

/// Something the hub asks the machine to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MicraCmd {
    /// On (brewing mode) or standby.
    Power(bool),
    /// Coffee boiler target in tenths of a °C (clamped to the range, rounded to the step).
    Coffee(u16),
    /// Steam boiler on or off.
    Steam(bool),
    /// Steam level 1-3.
    SteamLevel(u8),
    SmartStandby(SmartStandby),
}

impl MicraCmd {
    /// The JSON to write (the caller adds the NUL).
    pub fn json(&self) -> String {
        let p = match *self {
            MicraCmd::Power(on) => {
                return format!(r#"{{"name":"MachineChangeMode","parameter":{{"mode":"{}"}}}}"#, if on { "BrewingMode" } else { "StandBy" })
            }
            MicraCmd::Coffee(t) => {
                let t = coffee_target(t);
                format!(r#""identifier":"CoffeeBoiler1","value":{}.{}"#, t / 10, t % 10)
            }
            MicraCmd::Steam(on) => return format!(r#"{{"name":"SettingBoilerEnable","parameter":{{"identifier":"SteamBoiler","state":{on}}}}}"#),
            MicraCmd::SteamLevel(l) => {
                let t = STEAM_LEVELS[usize::from(l.clamp(1, 3) - 1)];
                format!(r#""identifier":"SteamBoiler","value":{t}"#)
            }
            MicraCmd::SmartStandby(s) => {
                let mode = match s.mode {
                    StandbyMode::PowerOn => "PowerOn",
                    StandbyMode::LastBrewing => "LastBrewing",
                };
                return format!(
                    r#"{{"name":"SettingSmartStandby","parameter":{{"minutes":{},"mode":"{mode}","enabled":{}}}}}"#,
                    s.minutes, s.enabled
                );
            }
        };
        format!(r#"{{"name":"SettingBoilerTarget","parameter":{{{p}}}}}"#)
    }
}

/// A coffee target the machine takes (tenths of a °C): in range, on the 0.5 °C grid.
pub fn coffee_target(t: u16) -> u16 {
    (t.clamp(COFFEE_MIN, COFFEE_MAX) + COFFEE_STEP / 2) / COFFEE_STEP * COFFEE_STEP
}

/// How the link to the Micra stands (Info page, logs).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LinkState {
    /// No machine or no token from the server yet.
    #[default]
    NoToken,
    /// Looking for it, or the last visit could not connect.
    NotFound,
    /// The machine said no to the token (paired again since?).
    TokenRejected,
    /// In pairing mode: it needs switching off and on.
    PairingMode,
    /// The last visit read it.
    Ok,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_answers_pylamarzocco_documents() {
        let mut s = MicraStatus::default();
        s.take("machineMode", b"\"BrewingMode\"\0\0garbage");
        s.take("boilers", br#"[{"id":"SteamBoiler","isEnabled":true,"target":131,"current":45},{"id":"CoffeeBoiler1","isEnabled":true,"target":94,"current":65}]"#);
        s.take("tankStatus", b"\"true\"");
        s.take("smartStandBy", br#"{"mode":"PowerOn","minutes":42,"enabled":"true"}"#);
        assert_eq!(s.on, Some(true));
        assert_eq!(s.coffee, Some(Boiler { current: 65.0, target: 94.0, enabled: true }));
        assert_eq!(s.steam.map(|b| (b.target, b.enabled)), Some((131.0, true)));
        assert_eq!(s.water, Some(true));
        assert_eq!(s.standby, Some(SmartStandby { enabled: true, minutes: 42, mode: StandbyMode::PowerOn }));
        assert_eq!(s.steam_level(), Some(3));
    }

    #[test]
    fn standby_and_odd_answers() {
        assert_eq!(parse_mode(b"\"StandBy\""), Some(false));
        assert_eq!(parse_mode(b"\0"), None); // a rejected token reads empty
        assert_eq!(parse_bool(b"false"), Some(false));
        assert_eq!(parse_boilers(b"nonsense"), None);
        assert_eq!(parse_standby(br#"{"mode":"LastBrewing","minutes":30,"enabled":false}"#).map(|s| (s.mode, s.enabled)), Some((StandbyMode::LastBrewing, false)));
    }

    #[test]
    fn commands_match_pylamarzocco() {
        assert_eq!(MicraCmd::Power(true).json(), r#"{"name":"MachineChangeMode","parameter":{"mode":"BrewingMode"}}"#);
        assert_eq!(MicraCmd::Power(false).json(), r#"{"name":"MachineChangeMode","parameter":{"mode":"StandBy"}}"#);
        assert_eq!(MicraCmd::Coffee(933).json(), r#"{"name":"SettingBoilerTarget","parameter":{"identifier":"CoffeeBoiler1","value":93.5}}"#);
        assert_eq!(MicraCmd::Steam(false).json(), r#"{"name":"SettingBoilerEnable","parameter":{"identifier":"SteamBoiler","state":false}}"#);
        assert_eq!(MicraCmd::SteamLevel(2).json(), r#"{"name":"SettingBoilerTarget","parameter":{"identifier":"SteamBoiler","value":128}}"#);
        let s = SmartStandby { enabled: true, minutes: 42, mode: StandbyMode::PowerOn };
        assert_eq!(MicraCmd::SmartStandby(s).json(), r#"{"name":"SettingSmartStandby","parameter":{"minutes":42,"mode":"PowerOn","enabled":true}}"#);
        assert!(reply_ok(br#"{"id":"test-id","message":"Success","status":"success"}"#));
        assert!(!reply_ok(b"\0"));
    }

    #[test]
    fn coffee_targets_stay_in_range_on_the_grid() {
        assert_eq!(coffee_target(700), COFFEE_MIN);
        assert_eq!(coffee_target(1200), COFFEE_MAX);
        assert_eq!(coffee_target(932), 930);
        assert_eq!(MicraCmd::Coffee(930).json(), r#"{"name":"SettingBoilerTarget","parameter":{"identifier":"CoffeeBoiler1","value":93.0}}"#);
        assert_eq!(steam_level(128.0), 2);
        assert_eq!(steam_level(125.0), 1);
    }
}
