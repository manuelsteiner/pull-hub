//! The narrow interface between the logic and the view.
//!
//! The logic sends [`UiCommand`]s ("show ready with this bean", "shot clock
//! 12.4 s", "latched", "saved"), the view sends [`UiEvent`]s back ("swipe left",
//! "pull-down opened"). Nothing here knows about LVGL; the view (`pull-ui`)
//! runs in its own thread and only exchanges these values over a channel.
//!
//! All times are in milliseconds, weights in tenths of a gram, durations of a
//! shot in tenths of a second, matching the ShotStopper's units.

/// A bean as the view shows it. Ordering and selection live in the logic.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BeanCard {
    /// Small caps tag, e.g. "FROM YOUR PHONE", "NEW BAG", "PULLED YESTERDAY".
    pub tag: String,
    pub name: String,
    /// Origin line, e.g. "Kenya, washed".
    pub origin: String,
    /// Target yield in whole grams.
    pub target_g: u16,
    /// The bag, shown in the target's slot before the grams.
    pub bag: Option<std::sync::Arc<crate::bag::BagImage>>,
}

/// Position in the bean carousel, for the page dots.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CarouselPos {
    pub index: u8,
    pub count: u8,
    /// The centre card (phone pick or last pulled), drawn as a hollow ring.
    pub anchor: u8,
}

/// Which way a carousel move goes. `Next` = the user swiped left.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    Prev,
    Next,
}

/// Problems shown in the status row (only problems are ever shown).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Problems {
    pub stopper_missing: bool,
    pub scale_missing: bool,
    pub server_offline: bool,
}

impl Problems {
    /// Without Stopper and scale there is no brew-by-weight.
    pub fn auto_stop(&self) -> bool {
        !self.stopper_missing && !self.scale_missing
    }
}

/// How a shot started, which decides the shot screen's behaviour.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShotMode {
    /// Hub awake, Stopper and scale connected: paddle guard animation.
    Warm,
    /// Woke from sleep on the reed switch: plain clock, mini paddle hint later.
    Cold,
    /// No brew-by-weight: plain clock, "Timing".
    TimingOnly,
}

/// Phase reported by the ShotStopper (or the latch-time fallback).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShotPhase {
    Brewing,
    Latched,
}

/// Where a finished shot was saved.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SaveState {
    Server,
    HubOnly,
}

/// One line at the bottom of the wake and sleep screens.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BottomLine {
    LowBattery { percent: u8 },
    Updated { version: String },
    PoweringOff,
}

/// One row of the read-only Info page ("Server", "pull.local").
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InfoRow {
    pub label: String,
    pub value: String,
    /// Green (ok) or amber (problem) dot before the value; `None` = no dot.
    pub ok: Option<bool>,
}

/// Content of the system center (menu lines and the Info page).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SystemInfo {
    pub battery_percent: Option<u8>,
    pub battery_low: bool,
    /// A downloaded update waiting to be installed ("Update 0.3.2 ready" and an "Install now" button).
    pub update_ready: Option<String>,
    pub rows: Vec<InfoRow>,
}

/// The Wi-Fi setup hotspot (Setup page).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HotspotInfo {
    pub ssid: String,
    pub password: String,
    pub phone_connected: bool,
    /// Seconds until the hotspot stops on its own.
    pub ends_in_s: u32,
}

/// Logic -> view.
#[derive(Debug, Clone, PartialEq)]
pub enum UiCommand {
    /// Wake animation (logo draws in), optional bottom line.
    Wake { line: Option<BottomLine> },
    /// Ready screen with the bean in the centre of the carousel.
    Ready { bean: BeanCard, pos: CarouselPos, problems: Problems },
    /// Carousel moved (after a swipe, or the logic picked another bean).
    ShowBean { bean: BeanCard, pos: CarouselPos, dir: Direction },
    /// Status row changed.
    Problems(Problems),
    /// The reed switch opened: shot clock from 0.0 s.
    ShotStart { mode: ShotMode, target_g: u16 },
    /// Shot clock, in tenths of a second (sent every 100 ms).
    ShotClock { tenths: u32 },
    /// ShotStopper status changed.
    ShotPhase(ShotPhase),
    /// Under 8 s: "FLUSH, Not logged".
    Flush,
    /// Shot finished and saved.
    Done { tenths: u32, yield_dg: Option<u16>, bean_name: String, saved: SaveState },
    /// The ShotStopper reported the final yield (about 3 s after the end).
    ShotYield { yield_dg: u16 },
    /// Sleep animation (logo undraws), optional bottom line.
    Sleep { line: Option<BottomLine> },
    /// System center content (sent when it opens and when it changes).
    SystemInfo(SystemInfo),
    /// Hotspot state for the Setup page; `None` when it stopped.
    Hotspot(Option<HotspotInfo>),
    /// Queued shots were uploaded: "3 shots synced".
    SyncToast { count: u32 },
    /// Screen brightness in percent (`0` = dark, for the post-update self-test).
    Brightness(u8),
    /// Colour theme to show now (the logic resolves Auto).
    Theme(Theme),
    /// The appearance setting, for the system center's button.
    ThemeMode(ThemeMode),
    /// The next shot is manual (sent after `Ready` when it is armed, and on
    /// every change): target muted, hint "Manual: stop with the paddle".
    Manual(bool),
}

/// View -> logic. Raw gestures are interpreted by the view; meaning by the logic.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UiEvent {
    SwipeLeft,
    SwipeRight,
    SystemCenterOpened,
    SystemCenterClosed,
    TileTapped(Tile),
    /// The "Install now" button in the system center.
    InstallUpdateTapped,
    StopHotspotTapped,
    /// The done-screen countdown ran out (the logic goes back to ready).
    CountdownFinished,
    /// The wake animation finished (the logic decides what comes next).
    WakeFinished,
    /// The sleep animation finished; the screen is black.
    SleepFinished,
    /// The brightness slider was let go at this percentage.
    BrightnessSet(u8),
    /// The appearance button in the system center was tapped: the new setting.
    ThemeModeSet(ThemeMode),
    /// The target weight on the ready screen was tapped (manual next shot on/off).
    TargetTapped,
}

/// The hub's colour theme. Dark is the design; light is the same design on
/// warm paper (spec "Light palette"), chosen in the system center.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Theme {
    #[default]
    Dark,
    Light,
}

/// The appearance setting: a fixed theme, or light from sunrise to sunset.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ThemeMode {
    #[default]
    Dark,
    Light,
    Auto,
}

impl ThemeMode {
    /// The pill cycles Dark, Light, Auto.
    pub fn next(self) -> ThemeMode {
        match self {
            ThemeMode::Dark => ThemeMode::Light,
            ThemeMode::Light => ThemeMode::Auto,
            ThemeMode::Auto => ThemeMode::Dark,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            ThemeMode::Dark => "Dark",
            ThemeMode::Light => "Light",
            ThemeMode::Auto => "Auto",
        }
    }

    /// Stored as a number in NVS.
    pub fn to_u32(self) -> u32 {
        self as u32
    }

    pub fn from_u32(v: u32) -> ThemeMode {
        match v {
            1 => ThemeMode::Light,
            2 => ThemeMode::Auto,
            _ => ThemeMode::Dark,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tile {
    Setup,
    Info,
}

/// Lowest slider position (percent), so the screen never goes black by accident.
pub const BRIGHTNESS_MIN: u8 = 10;
pub const BRIGHTNESS_DEFAULT: u8 = 100;

/// Panel brightness register value (0x51, 0..=255) for a percentage.
/// Squared, so the lower half of the slider has finer steps (perceived
/// brightness is far from linear); 0 % is off, any other value at least 1.
pub fn panel_level(percent: u8) -> u8 {
    let p = u32::from(percent.min(100));
    if p == 0 {
        return 0;
    }
    ((p * p * 255 + 5_000) / 10_000).max(1) as u8
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn panel_level_is_squared_and_never_off_above_zero() {
        assert_eq!(panel_level(0), 0);
        assert_eq!(panel_level(1), 1);
        assert_eq!(panel_level(BRIGHTNESS_MIN), 3);
        assert_eq!(panel_level(50), 64);
        assert_eq!(panel_level(100), 255);
        assert_eq!(panel_level(200), 255);
    }

    #[test]
    fn auto_stop_needs_stopper_and_scale() {
        assert!(Problems::default().auto_stop());
        assert!(!Problems { scale_missing: true, ..Default::default() }.auto_stop());
        assert!(!Problems { stopper_missing: true, ..Default::default() }.auto_stop());
        assert!(Problems { server_offline: true, ..Default::default() }.auto_stop());
    }
}
