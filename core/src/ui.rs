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
    /// The Micra reports an empty tank (it will not brew).
    pub no_water: bool,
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
    /// Started from the hub (hold to start): the ShotStopper holds the
    /// machine from second 0, so no paddle guard; "Stopping at 36 g" at once,
    /// and holding the clock stops the shot.
    Remote,
    /// Started from another device. Show the clock without a stop control.
    Observed,
}

/// A cleaning program on the Clean page (spec "Clean"). Defaults from La
/// Marzocco's home guide; all within the ShotStopper's limits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CleanProgram {
    /// 2 s of water through the empty group.
    Flush,
    /// Blind basket, water only: 5 x 10 s on, 10 s off.
    Backflush,
    /// Blind basket with detergent: 8 x 10 s on, 10 s off.
    DetergentBackflush,
}

impl CleanProgram {
    pub fn on_s(self) -> u8 {
        match self {
            CleanProgram::Flush => 2,
            _ => 10,
        }
    }

    pub fn off_s(self) -> u8 {
        match self {
            CleanProgram::Flush => 0,
            _ => 10,
        }
    }

    pub fn cycles(self) -> u8 {
        match self {
            CleanProgram::Flush => 1,
            CleanProgram::Backflush => 5,
            CleanProgram::DetergentBackflush => 8,
        }
    }

    /// From the start to the end of the last "on" phase (no pause after it).
    pub fn total_ms(self) -> u32 {
        let (on, off, n) = (u32::from(self.on_s()), u32::from(self.off_s()), u32::from(self.cycles()));
        (n * on + (n - 1) * off) * 1000
    }
}

/// Why a hub start did not happen, shown for a few seconds in the ready
/// screen's bottom slot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Notice {
    /// The ShotStopper is busy (a run is active or just ended).
    Busy,
    PaddleOn,
    NoScale,
    ManualArmed,
    /// Refused for bad arguments (a hub bug).
    Refused,
    /// No answer within a few seconds (BLE trouble).
    NoAnswer,
    /// Accepted, but the valve never opened: the machine is in standby or off.
    NoWater,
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
    /// The sleep that installs a downloaded update.
    Installing { version: String },
    PoweringOff,
}

/// The Info page's cards, in order; rows of one card come together.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InfoCard {
    Hub,
    Network,
    Devices,
}

impl InfoCard {
    pub const ALL: [InfoCard; 3] = [InfoCard::Hub, InfoCard::Network, InfoCard::Devices];

    pub fn title(self) -> &'static str {
        match self {
            InfoCard::Hub => "Hub",
            InfoCard::Network => "Network",
            InfoCard::Devices => "Devices",
        }
    }
}

/// One row of the read-only Info page ("Server", "pull.local").
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InfoRow {
    pub card: InfoCard,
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
    /// On battery, charging over USB, or charged and resting on USB.
    pub power: Power,
    /// A downloaded update waiting to be installed ("Update 0.3.2 ready" and an "Install now" button).
    pub update_ready: Option<String>,
    pub rows: Vec<InfoRow>,
    /// Show the Clean tile (the ShotStopper takes remote runs).
    pub clean: bool,
    /// A Micra is set up (the server sent its token). The system center's
    /// first tile is Machine either way; its page leads to cleaning.
    pub machine: bool,
}

/// Where the hub's power comes from, for the battery line.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Power {
    #[default]
    Battery,
    Charging,
    /// On USB, the charger done (or resting).
    Charged,
}

/// The Micra as the Machine page shows it.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct MachineView {
    pub link: crate::micra::LinkState,
    pub status: crate::micra::MicraStatus,
    /// Pre-brewing / pre-infusion through the server; `None`: no La Marzocco
    /// login there (the page leaves it out).
    pub pre: Option<crate::preext::PreExtraction>,
}

/// The Micra in the status row (not a problem, so not amber; "No water" is
/// a problem and lives in [`Problems`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MachineLine {
    /// Coffee boiler below its target: "Heating 47 → 93 °C" (whole °C), crema.
    Heating { current: u16, target: u16 },
    /// Just reached its target: a moment of green "Ready", then it folds away.
    Ready,
    /// In standby: the ready screen gives way to the standby screen (the
    /// drop, the coffee boiler cooling, "Micra in standby", hold to wake).
    /// `current`: the boiler's last reading (whole °C), if the Micra gave one.
    Standby { current: Option<u16> },
}

/// How far a backflush kind is from due (the server counts, `GET /hub/state`
/// `machine.care`): the Clean page's lines and the Machine page's Cleaning row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CareLine {
    pub due: bool,
    /// Shots (true) or days, one unit per machine.
    pub shots: bool,
    /// Since the last one, and left until due (0 when due).
    pub since: u32,
    pub left: u32,
    /// The interval.
    pub every: u32,
}

/// The done screen's trendline of the shot (no axes: each line is scaled to
/// its own maximum), at evenly spaced times from the start to the end.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PullCurve {
    /// Weight in the cup, 0.1 g.
    pub weight: Vec<u16>,
    /// Flow, 0.01 g/s, smoothed.
    pub flow: Vec<u16>,
}

/// Water and detergent backflush; `None`: not tracked (no interval set).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct CareView {
    pub backflush: Option<CareLine>,
    pub detergent: Option<CareLine>,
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
    /// `prev_tenths`: the time of the bag's previous shot, to compare with
    /// (halfway through the countdown the time turns into the difference).
    /// `curve`: the weight and flow trendline (Settings: Pull curve; `None`
    /// when off or when the ShotStopper's samples have too many holes).
    Done { tenths: u32, yield_dg: Option<u16>, bean_name: String, saved: SaveState, prev_tenths: Option<u32>, curve: Option<PullCurve> },
    /// The ShotStopper reported the final yield (about 3 s after the end).
    ShotYield { yield_dg: u16 },
    /// Sleep animation (logo undraws), optional bottom line.
    Sleep { line: Option<BottomLine> },
    /// Hold the sleep animation on its first frame (the drop still full)
    /// while an update downloads (true), or let it play on (false).
    SleepWait(bool),
    /// "Slide to power off" over everything (true), or away again (false).
    PowerConfirm(bool),
    /// System center content (sent when it opens and when it changes).
    SystemInfo(SystemInfo),
    /// Hotspot state for the Setup page; `None` when it stopped.
    Hotspot(Option<HotspotInfo>),
    /// Queued shots were uploaded: "3 shots synced".
    SyncToast { count: u32 },
    /// Screen brightness in percent (`0` = dark, for the post-update self-test).
    Brightness(u8),
    /// EXPERIMENT (sound): the stored volume and mute, for the system
    /// center's volume row. Sent by the firmware, not the logic.
    Volume { level: u8, muted: bool },
    /// Colour theme to show now (the logic resolves Auto).
    Theme(Theme),
    /// The appearance setting, for the system center's button.
    ThemeMode(ThemeMode),
    /// The automatic power-off setting in minutes asleep (0 = never), for
    /// the Settings page. Sent by the firmware, not the logic.
    AutoOff(u16),
    /// The automatic sleep setting in seconds idle on the ready screen (0 =
    /// never), for the Settings page. Sent by the firmware.
    IdleSleep(u16),
    /// How far the backflushes are from due (on every change).
    Care(CareView),
    /// The done screen compares the time with the bag's previous shot (the
    /// Settings page's Compare tile). Sent by the firmware.
    Compare(bool),
    /// The done screen draws the shot's weight and flow (the Settings page's
    /// Pull curve tile). Sent by the firmware.
    ShowCurve(bool),
    /// The next shot is manual (sent after `Ready` when it is armed, and on
    /// every change): target muted, hint "Manual: stop with the paddle".
    Manual(bool),
    /// The ready screen offers "Move paddle or hold to start" (the
    /// ShotStopper takes remote starts, auto-stop is there, manual is off).
    /// Sent after `Ready` and on every change.
    HoldToStart(bool),
    /// A hub start did not happen; the ready screen says why.
    Notice(Notice),
    /// A cleaning run started: its screen with cycle 1, water on. `observed`:
    /// started elsewhere (another device), shown without "Hold to stop".
    CleanRun { program: CleanProgram, observed: bool },
    /// The cleaning run's phase: cycle (from 1), water on or pause, and the
    /// time left in it (the view counts down).
    CleanPhase { cycle: u8, on: bool, ms_left: u32 },
    /// The run ended (`stopped`: ended before the last cycle). `observed`: started
    /// elsewhere, so no "Hold to backflush with water" (that device offers it).
    CleanDone { program: CleanProgram, stopped: bool, observed: bool },
    /// Open the system center on the Clean page (after a flush).
    ShowClean,
    /// The Micra's state for the Machine page (on every change).
    Machine(MachineView),
    /// The Micra in the status row; `None`: nothing to say.
    MachineLine(Option<MachineLine>),
}

/// View -> logic. Raw gestures are interpreted by the view; meaning by the logic.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UiEvent {
    SwipeLeft,
    SwipeRight,
    SystemCenterOpened,
    SystemCenterClosed,
    TileTapped(Tile),
    /// A control on the Machine page (sent when it should go to the Micra).
    Machine(crate::micra::MicraCmd),
    /// The "Install now" button in the system center.
    InstallUpdateTapped,
    StopHotspotTapped,
    /// A swipe past the end of the bean list (the carousel rubber-bands).
    ListEnd,
    /// A finger landed on or left the screen, whatever it did: activity
    /// (the ready screen's idle timeout starts again).
    Touched,
    /// The done-screen countdown ran out (the logic goes back to ready).
    CountdownFinished,
    /// The wake animation finished (the logic decides what comes next).
    WakeFinished,
    /// The sleep animation finished; the screen is black.
    SleepFinished,
    /// The brightness slider was let go at this percentage.
    BrightnessSet(u8),
    /// EXPERIMENT (sound): the volume slider was released at this level.
    VolumeSet(u8),
    /// EXPERIMENT (sound): the mute button was tapped (true: now muted).
    MuteSet(bool),
    /// The appearance button in the system center was tapped: the new setting.
    ThemeModeSet(ThemeMode),
    /// The automatic power-off was changed: minutes asleep (0 = never).
    AutoOffSet(u16),
    /// The automatic sleep was changed: seconds idle (0 = never).
    IdleSleepSet(u16),
    /// The Compare tile was tapped: the new setting.
    CompareSet(bool),
    /// The Pull curve tile was tapped: the new setting.
    ShowCurveSet(bool),
    /// The target weight on the ready screen was tapped (manual next shot on/off).
    TargetTapped,
    /// "Hold to start" on the ready screen filled: start a shot from the hub.
    HoldStart,
    /// Held to stop: the clock of a remote shot, or "Hold to stop" while cleaning.
    HoldStop,
    /// Start a cleaning program (Flush tapped, a prep page's hold filled, or
    /// "Hold to backflush with water" after the detergent backflush).
    CleanStart(CleanProgram),
    /// "Slide to power off" slid to the end.
    PowerOffConfirmed,
    /// "Cancel" under the power-off slider.
    PowerOffCancelled,
    /// Change pre-brewing / pre-infusion (the Machine page).
    PreExtraction(crate::preext::PreChange),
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
    Clean,
    Machine,
    Settings,
    Setup,
    Info,
}

/// Automatic power off: after this many minutes asleep the hub switches
/// itself off (then only PWR starts it). 0 = never. On battery at 3.8 V
/// asleep is 0.88 mA, off 0.09 mA (BOARD-TODO, 2026-11-28).
pub const AUTO_OFF_CHOICES: [u16; 4] = [10, 30, 60, NEVER];
pub const AUTO_OFF_DEFAULT: u16 = 60;

/// Automatic sleep: after this many seconds idle the ready screen sleeps.
/// 0 = never (it stays awake: bench tests, or on USB). Awake costs ~130 mA,
/// so a minute awake is about 2.5 hours asleep.
pub const IDLE_SLEEP_CHOICES: [u16; 5] = [30, 60, 120, 300, NEVER];
pub const IDLE_SLEEP_DEFAULT: u16 = 60;

/// "Never" in a list of choices: the longest, so it comes last.
pub const NEVER: u16 = 0;

/// The next choice up (longer) or down (shorter), for − and + on the
/// Settings page; it stops at the ends. A value that is not a choice comes
/// back as `default`.
pub fn step_choice(choices: &[u16], v: u16, up: bool, default: u16) -> u16 {
    let last = choices.len().saturating_sub(1);
    match choices.iter().position(|&c| c == v) {
        Some(i) if up => choices[(i + 1).min(last)],
        Some(i) => choices[i.saturating_sub(1)],
        None => default,
    }
}

/// A stored value as one of `choices` (`default` if it is none).
pub fn choice(choices: &[u16], v: u32, default: u16) -> u16 {
    choices.iter().copied().find(|&c| u32::from(c) == v).unwrap_or(default)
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
    fn choices_step_to_never_last_and_stop_at_the_ends() {
        let step = |v, up| step_choice(&AUTO_OFF_CHOICES, v, up, AUTO_OFF_DEFAULT);
        assert_eq!(step(10, true), 30);
        assert_eq!(step(60, true), NEVER);
        assert_eq!(step(NEVER, true), NEVER);
        assert_eq!(step(NEVER, false), 60);
        assert_eq!(step(10, false), 10);
        assert_eq!(step(45, true), AUTO_OFF_DEFAULT);
        assert_eq!(step_choice(&IDLE_SLEEP_CHOICES, 300, true, IDLE_SLEEP_DEFAULT), NEVER);
        assert_eq!(step_choice(&IDLE_SLEEP_CHOICES, 30, false, IDLE_SLEEP_DEFAULT), 30);
        assert_eq!(choice(&AUTO_OFF_CHOICES, 30, AUTO_OFF_DEFAULT), 30);
        assert_eq!(choice(&AUTO_OFF_CHOICES, 0, AUTO_OFF_DEFAULT), NEVER);
        assert_eq!(choice(&IDLE_SLEEP_CHOICES, 7, IDLE_SLEEP_DEFAULT), IDLE_SLEEP_DEFAULT);
    }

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

    #[test]
    fn clean_programs_fit_the_stopper_limits() {
        assert_eq!(CleanProgram::Flush.total_ms(), 2_000);
        assert_eq!(CleanProgram::Backflush.total_ms(), 90_000);
        assert_eq!(CleanProgram::DetergentBackflush.total_ms(), 150_000);
    }
}
