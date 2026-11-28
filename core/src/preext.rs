//! Pre-brewing and pre-infusion on the Micra (`docs/micra.md`, "Pre-infusion").
//! Not over Bluetooth: the server holds the La Marzocco login and talks to
//! their cloud (`docs/hub-api.md`, `machine.pre_extraction` and
//! `PUT /hub/machine/pre-extraction`). Times are tenths of a second.
//!
//! Parsed through f64 (the Xtensa LLVM cannot build serde_json's f32 path).

use serde::Deserialize;

/// Off, water on then a pause (pre-brewing), or one soak (pre-infusion).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PreMode {
    Disabled,
    PreBrewing,
    PreInfusion,
}

impl PreMode {
    pub const ALL: [PreMode; 3] = [PreMode::Disabled, PreMode::PreBrewing, PreMode::PreInfusion];

    fn name(self) -> &'static str {
        match self {
            PreMode::Disabled => "Disabled",
            PreMode::PreBrewing => "PreBrewing",
            PreMode::PreInfusion => "PreInfusion",
        }
    }

    fn bit(self) -> u8 {
        1 << PreMode::ALL.iter().position(|m| *m == self).unwrap_or(0)
    }

    fn parse(s: &str) -> Option<PreMode> {
        PreMode::ALL.into_iter().find(|m| m.name() == s)
    }
}

/// Why the server could not read or change it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PreError {
    /// The La Marzocco login failed.
    SignIn,
    /// The account has to accept La Marzocco's privacy policy (app or web).
    Policy,
    /// The La Marzocco cloud did not answer.
    Unreachable,
    /// The Micra is not connected to the La Marzocco cloud.
    Offline,
    /// The cloud refused the change, or it did not show within 10 s.
    Rejected,
    /// The server itself could not be reached (from the hub).
    Server,
}

impl PreError {
    pub fn parse(s: &str) -> PreError {
        match s {
            "signin" => PreError::SignIn,
            "policy" => PreError::Policy,
            "unreachable" => PreError::Unreachable,
            "offline" => PreError::Offline,
            _ => PreError::Rejected,
        }
    }

    /// Not a problem: the machine is just switched off (shown calmly).
    pub fn is_off(self) -> bool {
        self == PreError::Offline
    }

    /// One short line for the Machine page.
    pub fn text(self) -> &'static str {
        match self {
            PreError::SignIn => "La Marzocco sign-in failed",
            PreError::Policy => "Accept La Marzocco's privacy policy",
            PreError::Unreachable => "La Marzocco cloud not reachable",
            PreError::Offline => "Micra is off",
            PreError::Rejected => "Not taken, try again",
            PreError::Server => "Server not reachable",
        }
    }
}

/// A time and its limits (tenths of a second).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Secs {
    pub value: u16,
    pub min: u16,
    pub max: u16,
}

impl Secs {
    /// One step up or down, kept in the limits.
    pub fn step(self, up: bool, step: u16) -> u16 {
        let v = if up { self.value.saturating_add(step) } else { self.value.saturating_sub(step) };
        v.clamp(self.min, self.max)
    }
}

/// What the server knows (`machine.pre_extraction`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PreExtraction {
    pub mode: Option<PreMode>,
    /// Pre-brewing: water on (`in`), then a pause (`out`).
    pub prebrew_in: Option<Secs>,
    pub prebrew_out: Option<Secs>,
    /// Pre-infusion: one soak.
    pub preinfusion: Option<Secs>,
    /// The step of all times (1 = 0.1 s).
    pub step: u16,
    /// The modes this machine offers (bit 1 << the index in [`PreMode::ALL`]);
    /// 0: not said (older servers), go by the limits.
    pub offered: u8,
    pub error: Option<PreError>,
}

#[derive(Deserialize)]
struct RawTimes {
    #[serde(rename = "in", default)]
    in_: Option<f64>,
    #[serde(default)]
    out: Option<f64>,
}

#[derive(Deserialize)]
struct RawLimits {
    #[serde(rename = "in", default)]
    in_: Option<(f64, f64)>,
    #[serde(default)]
    out: Option<(f64, f64)>,
}

#[derive(Deserialize, Default)]
struct RawAllLimits {
    #[serde(default)]
    prebrew: Option<RawLimits>,
    #[serde(default)]
    preinfusion: Option<RawLimits>,
}

#[derive(Deserialize)]
struct Raw {
    #[serde(default)]
    mode: Option<String>,
    #[serde(default)]
    prebrew: Option<RawTimes>,
    #[serde(default)]
    preinfusion: Option<RawTimes>,
    #[serde(default)]
    limits: Option<RawAllLimits>,
    #[serde(default)]
    step: Option<f64>,
    #[serde(default)]
    modes: Option<Vec<String>>,
    #[serde(default)]
    error: Option<String>,
}

fn tenths(s: f64) -> u16 {
    (s.max(0.0) * 10.0 + 0.5) as u16
}

fn secs(v: Option<f64>, lim: Option<(f64, f64)>) -> Option<Secs> {
    let (lo, hi) = lim?;
    let (min, max, v) = (tenths(lo), tenths(hi), tenths(v?));
    (min <= max).then_some(Secs { value: v.clamp(min, max), min, max })
}

impl PreExtraction {
    /// From `machine.pre_extraction` (`None` for `null` or something unreadable).
    pub fn from_json(v: &serde_json::Value) -> Option<PreExtraction> {
        if v.is_null() {
            return None;
        }
        let r: Raw = serde_json::from_value(v.clone()).ok()?;
        let lim = r.limits.unwrap_or_default();
        let (pb_lim, pi_lim) = (lim.prebrew.as_ref(), lim.preinfusion.as_ref());
        Some(PreExtraction {
            mode: r.mode.as_deref().and_then(PreMode::parse),
            prebrew_in: secs(r.prebrew.as_ref().and_then(|t| t.in_), pb_lim.and_then(|l| l.in_)),
            prebrew_out: secs(r.prebrew.as_ref().and_then(|t| t.out), pb_lim.and_then(|l| l.out)),
            preinfusion: secs(r.preinfusion.as_ref().and_then(|t| t.out), pi_lim.and_then(|l| l.out)),
            step: r.step.map_or(1, tenths).max(1),
            offered: r.modes.iter().flatten().filter_map(|m| PreMode::parse(m)).fold(0, |b, m| b | m.bit()),
            error: r.error.as_deref().map(PreError::parse),
        })
    }

    /// The modes this machine offers, in [`PreMode::ALL`] order (a Micra on
    /// its tank: no pre-infusion, that works on line pressure). Without the
    /// server's list: pre-infusion when its time can be set.
    pub fn modes(&self) -> Vec<PreMode> {
        let infuse = self.preinfusion.is_some_and(|s| s.max > 0);
        PreMode::ALL
            .into_iter()
            .filter(|m| if self.offered != 0 { self.offered & m.bit() != 0 } else { *m != PreMode::PreInfusion || infuse })
            .collect()
    }

    /// The change applied ahead of the server's answer (the page shows it at once).
    pub fn with(mut self, c: PreChange) -> PreExtraction {
        let set = |s: &mut Option<Secs>, v: u16| {
            if let Some(s) = s {
                s.value = v.clamp(s.min, s.max);
            }
        };
        match c {
            PreChange::Mode(m) => self.mode = Some(m),
            PreChange::Prebrew { in_, out } => {
                set(&mut self.prebrew_in, in_);
                set(&mut self.prebrew_out, out);
            }
            PreChange::Preinfusion(v) => set(&mut self.preinfusion, v),
        }
        self.error = None;
        self
    }
}

/// A change the hub asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PreChange {
    Mode(PreMode),
    /// Pre-brewing times (only while pre-brewing is the mode).
    Prebrew { in_: u16, out: u16 },
    /// The pre-infusion time (only while pre-infusion is the mode).
    Preinfusion(u16),
}

fn s(t: u16) -> String {
    format!("{}.{}", t / 10, t % 10)
}

impl PreChange {
    /// The body of `PUT /hub/machine/pre-extraction`.
    pub fn json(&self) -> String {
        match *self {
            PreChange::Mode(m) => format!(r#"{{"mode":"{}"}}"#, m.name()),
            PreChange::Prebrew { in_, out } => format!(r#"{{"prebrew":{{"in":{},"out":{}}}}}"#, s(in_), s(out)),
            PreChange::Preinfusion(v) => format!(r#"{{"preinfusion":{{"out":{}}}}}"#, s(v)),
        }
    }
}

/// The server's answer to the PUT: the new state, or why not.
pub fn put_outcome(status: Option<u16>, body: &[u8]) -> Result<PreExtraction, PreError> {
    let v: Option<serde_json::Value> = serde_json::from_slice(body).ok();
    match status {
        Some(200) => v.as_ref().and_then(PreExtraction::from_json).ok_or(PreError::Rejected),
        Some(_) => Err(v
            .as_ref()
            .and_then(|v| v.get("error"))
            .and_then(|e| e.as_str())
            .map_or(PreError::Rejected, PreError::parse)),
        None => Err(PreError::Server),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const STATE: &str = r#"{"mode":"PreInfusion","prebrew":{"in":5.0,"out":5.0},"preinfusion":{"out":4.0},
        "limits":{"prebrew":{"in":[1,9],"out":[1,9]},"preinfusion":{"out":[1,25]}},"step":0.1,"error":null,"at":1795200000}"#;

    fn parse(s: &str) -> Option<PreExtraction> {
        PreExtraction::from_json(&serde_json::from_str(s).unwrap())
    }

    #[test]
    fn reads_the_server_object() {
        let p = parse(STATE).unwrap();
        assert_eq!(p.mode, Some(PreMode::PreInfusion));
        assert_eq!(p.prebrew_in, Some(Secs { value: 50, min: 10, max: 90 }));
        assert_eq!(p.prebrew_out, Some(Secs { value: 50, min: 10, max: 90 }));
        assert_eq!(p.preinfusion, Some(Secs { value: 40, min: 10, max: 250 }));
        assert_eq!(p.step, 1);
        assert_eq!(p.error, None);
    }

    #[test]
    fn null_and_never_read() {
        assert_eq!(parse("null"), None);
        let p = parse(r#"{"mode":null,"prebrew":null,"preinfusion":null,"limits":null,"step":null,"error":"policy","at":null}"#).unwrap();
        assert_eq!((p.mode, p.prebrew_in, p.preinfusion, p.error), (None, None, None, Some(PreError::Policy)));
    }

    #[test]
    fn unknown_mode_is_none_not_a_failure() {
        assert_eq!(parse(r#"{"mode":"Turbo"}"#).unwrap().mode, None);
    }

    #[test]
    fn the_server_says_which_modes() {
        let micra = parse(r#"{"mode":"Disabled","modes":["PreBrewing","Disabled"],"prebrew":{"in":5.0,"out":5.0},"preinfusion":null,
            "limits":{"prebrew":{"in":[1,9],"out":[1,9]},"preinfusion":null},"step":0.1,"error":null,"at":1}"#).unwrap();
        assert_eq!(micra.modes(), vec![PreMode::Disabled, PreMode::PreBrewing]);
        assert_eq!(micra.preinfusion, None);
    }

    #[test]
    fn pre_infusion_only_when_it_can_be_set() {
        assert_eq!(parse(STATE).unwrap().modes().len(), 3);
        let micra = parse(r#"{"mode":"Disabled","prebrew":{"in":5.0,"out":5.0},"preinfusion":{"out":0.0},
            "limits":{"prebrew":{"in":[1.0,9.0],"out":[1.0,9.0]},"preinfusion":{"out":[0.0,0.0]}},"step":0.1}"#).unwrap();
        assert_eq!(micra.modes(), vec![PreMode::Disabled, PreMode::PreBrewing]);
    }

    #[test]
    fn change_bodies() {
        assert_eq!(PreChange::Mode(PreMode::PreBrewing).json(), r#"{"mode":"PreBrewing"}"#);
        assert_eq!(PreChange::Prebrew { in_: 20, out: 35 }.json(), r#"{"prebrew":{"in":2.0,"out":3.5}}"#);
        assert_eq!(PreChange::Preinfusion(120).json(), r#"{"preinfusion":{"out":12.0}}"#);
    }

    #[test]
    fn steps_stay_in_the_limits() {
        let s = Secs { value: 10, min: 10, max: 90 };
        assert_eq!(s.step(false, 1), 10);
        assert_eq!(s.step(true, 1), 11);
        assert_eq!(Secs { value: 90, ..s }.step(true, 1), 90);
    }

    #[test]
    fn put_answers() {
        assert_eq!(put_outcome(Some(200), STATE.as_bytes()).unwrap().preinfusion.unwrap().value, 40);
        assert_eq!(put_outcome(Some(502), br#"{"error":"offline","message":"x"}"#), Err(PreError::Offline));
        assert_eq!(put_outcome(Some(409), br#"{"error":"not_configured"}"#), Err(PreError::Rejected));
        assert_eq!(put_outcome(None, b""), Err(PreError::Server));
    }

    #[test]
    fn optimistic_change() {
        let p = parse(STATE).unwrap().with(PreChange::Preinfusion(300));
        assert_eq!(p.preinfusion.unwrap().value, 250);
        assert_eq!(parse(STATE).unwrap().with(PreChange::Mode(PreMode::Disabled)).mode, Some(PreMode::Disabled));
    }
}
