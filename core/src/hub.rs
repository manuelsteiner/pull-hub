//! The hub's state machine: inputs from the hardware, BLE, network and the
//! view come in, [`Action`]s for the firmware and [`UiCommand`]s for the view
//! go out. No hardware, no clocks of its own: every input carries `now`.
//!
//! States: off, sleeping (animation, then deep sleep), wake, ready, shot,
//! flush, done, clean (a hub-started flush or backflush) and clean done. The
//! system center and Wi-Fi setup are overlays on ready.
//!
//! Remote runs (ShotStopper FF17/FF18, spec "start shots, flushes and
//! backflushes from the hub"): the hub asks, the ShotStopper decides and
//! drives the machine; every run ends on its own there. A refusal or no
//! answer brings the ready screen back with a notice. Cleaning runs are never
//! logged as shots; a remote shot is logged like any other.
//!
//! Rules from the spec's "Behaviour rules":
//! - The reed switch beats everything: from any state a paddle pull starts
//!   the shot clock. Only "off" (after a PWR long press) ignores it.
//! - Warnings inform, they never block a shot.
//! - Shots save immediately with the bean on screen; picking a bean
//!   afterwards is a correction.
//! - After a shot, the pulled bean becomes the new default unless the phone
//!   picked another.

use std::collections::BTreeMap;
use std::sync::Arc;

use crate::bag::BagImage;
use crate::beans::{local_day, Bean, Carousel, PhonePick, Unix};
use crate::curve::{Curve, CurveData};
use crate::queue::{CareKind, CareRecord, ShotId, ShotRecord, ShotSource, StoppedBy};
use crate::reed::{Ms, ShotKind, ValveEvent};
use crate::stopper::{Refusal, RemoteCmd, RemoteReply, RunSource, RunState, UpdateStatus};
use crate::micra::{LinkState, MicraCmd, MicraStatus};
use crate::ui::{CleanProgram, MachineLine, MachineView, Notice};
/// How often Auto looks at the sun (a switch lands within this of sunrise/sunset).
const THEME_CHECK_MS: Ms = 30_000;
/// A positive temperature to whole degrees. Not `f32::round`: the Xtensa
/// LLVM cannot select the `[-1.0, 1.0]` constant pool it turned into here
/// (the same bug as in `ui/src/raster.rs`).
fn whole(t: f32) -> u16 {
    (t.max(0.0) + 0.5) as u16
}

/// "Ready" stays this long in the status row once the Micra has heated up.
const MICRA_READY_MS: Ms = 3_500;
/// A Micra reading this old or newer at the pull goes with the shot (the
/// hub reads it every 10 s while awake, never during a shot).
pub const BOILER_FRESH_MS: Ms = 30_000;

/// The coffee boiler counts as heating while this far (°C) below its target.
const MICRA_HEATING_MARGIN: f32 = 1.5;

use crate::ui::{BeanCard, BottomLine, CarouselPos, Direction, HotspotInfo, InfoCard, InfoRow, Problems, SaveState, ShotMode, ShotPhase, SystemInfo, UiCommand, UiEvent};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HubConfig {
    /// Ready screen without interaction for this long: sleep.
    pub idle_sleep_ms: Ms,
    /// How long "FLUSH, Not logged" stays (spec: 1.6 s).
    pub flush_show_ms: Ms,
    /// Latch time before any shot was measured (spec: 3 s).
    pub default_latch_ms: u32,
    /// Wi-Fi setup hotspot stops after this (spec: 5 minutes).
    pub hotspot_ms: Ms,
    /// Give up on a hotspot that has not reported `Up` by then.
    pub hotspot_start_ms: Ms,
    /// "Slide to power off" goes away untouched after this.
    pub power_confirm_ms: Ms,
    /// Below this battery level the wake and sleep screens warn.
    pub low_battery_percent: u8,
    /// Target used when there are no beans.
    pub default_target_g: u16,
    /// A remote start without an answer from the ShotStopper this long: give up.
    pub remote_answer_ms: Ms,
    /// A remote shot whose valve has not opened this long: the machine is
    /// off or in standby; stop it.
    pub remote_valve_ms: Ms,
    /// After a boot, a link that has not reported yet is not shown as a
    /// problem for this long (Wi-Fi, the first request, a full BLE scan).
    pub link_grace_ms: Ms,
    /// An update download behind the sleep animation that has not ended by
    /// then is given up.
    pub download_max_ms: Ms,
}

impl Default for HubConfig {
    fn default() -> Self {
        Self {
            idle_sleep_ms: 60_000,
            flush_show_ms: 1_600,
            default_latch_ms: 3_000,
            hotspot_ms: 300_000,
            hotspot_start_ms: 20_000,
            power_confirm_ms: 10_000,
            low_battery_percent: 15,
            default_target_g: 36,
            remote_answer_ms: 3_000,
            remote_valve_ms: 4_000,
            link_grace_ms: 15_000,
            download_max_ms: 300_000,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WakeCause {
    /// Power on or reset.
    PowerOn,
    /// The reed switch woke it: a shot is already running.
    Reed,
    Touch,
    BootButton,
}

/// ShotStopper status characteristic (0xFF12).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StopperStatus {
    Idle,
    Brewing,
    Latched,
    Stopped,
    Completed,
}

impl StopperStatus {
    pub fn from_raw(v: u8) -> Option<Self> {
        Some(match v {
            0 => Self::Idle,
            1 => Self::Brewing,
            2 => Self::Latched,
            3 => Self::Stopped,
            4 => Self::Completed,
            _ => return None,
        })
    }
}

/// What is reachable right now.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Links {
    /// BLE connection to the ShotStopper.
    pub stopper: bool,
    /// The ShotStopper's scale (link bit 0).
    pub scale: bool,
    /// The backend.
    pub server: bool,
}

impl Links {
    fn problems(&self) -> Problems {
        Problems { stopper_missing: !self.stopper, scale_missing: !self.scale, server_offline: !self.server, no_water: false }
    }
}

/// Facts only the firmware knows, for the system center's Info page.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SystemStatus {
    pub firmware: String,
    /// Downloaded and verified, waiting for "Install now" or the next sleep.
    pub update_ready: Option<String>,
    /// SSID and RSSI when connected.
    pub wifi: Option<(String, i8)>,
    pub address: Option<String>,
    /// Backend host shown when it is reachable ("pull.local").
    pub server_host: String,
    /// Last server error and when it happened (Unix seconds).
    pub server_error: Option<(String, Unix)>,
    pub queued_shots: usize,
}

/// Setup hotspot events from the firmware.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HotspotEvent {
    /// The access point is up.
    Up { ssid: String, password: String },
    /// A phone joined or left.
    Phone(bool),
    /// The phone saved new Wi-Fi settings: the hotspot can stop.
    Saved,
    /// The access point did not start.
    Failed,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Input {
    /// Started (from deep sleep or power-on).
    Boot { cause: WakeCause, battery_percent: Option<u8>, updated_to: Option<String> },
    /// Wall clock became known (SNTP or RTC): Unix seconds at `now`.
    WallClock { unix: Unix, tz_offset_s: i64 },
    /// From the reed detector.
    Valve(ValveEvent),
    /// Regular tick (every 50 ms is enough for the 100 ms clock).
    Tick,
    Stopper(StopperStatus),
    /// Yield from the ShotStopper (0.1 g; `None` for 0xFFFF).
    StopperYield(Option<u16>),
    /// FF1A: one weight sample of the running shot (see `crate::curve`).
    StopperSample { seq: u16, t: u16, w: i16 },
    Links(Links),
    /// BLE link to the ShotStopper and whether it can stop at weight
    /// (from [`crate::stopper::StopperClient`]).
    StopperLink { connected: bool, scale: bool },
    /// Backend reachable.
    Server(bool),
    Beans { beans: Vec<Bean>, pick: Option<PhonePick> },
    /// A bean's bag image arrived (from the cache at boot or the server);
    /// `None` when it was removed.
    BagImage { bean_id: String, image: Option<Arc<BagImage>> },
    /// Measured latch time loaded from NVS at boot.
    LatchMs(u32),
    Battery(u8),
    /// USB and the charger, from the PMU (on every change).
    Power(crate::ui::Power),
    /// Debug: the ready screen never sleeps on its own (console `awake`).
    StayAwake(bool),
    /// The stored automatic sleep at boot: seconds idle, 0 = never.
    IdleSleep(u16),
    /// The stored Compare setting at boot (the done screen's difference to
    /// the bag's previous shot).
    Compare(bool),
    /// The stored Pull curve setting at boot (the done screen's trendline).
    ShowCurve(bool),
    /// BOOT or a short PWR press (awake): sleep now, from the ready screen.
    SleepButton,
    /// The update download asked for with `Action::DownloadUpdate` ended
    /// (true: written and verified).
    UpdateDownloaded(bool),
    /// Firmware facts for the Info page (send when they change).
    Status(SystemStatus),
    Hotspot(HotspotEvent),
    /// Queued shots were uploaded after the server came back.
    Synced(u32),
    Ui(UiEvent),
    PowerLongPress,
    /// Brightness in percent (stored setting at boot, or the console).
    Brightness(u8),
    /// Appearance setting (stored at boot, or the console).
    ThemeMode(crate::ui::ThemeMode),
    /// Where the hub is (degrees north, east), for Auto's sunrise and sunset.
    Location { lat: f64, lon: f64 },
    /// The ShotStopper's "manual next shot" (FF16): whether it has it, and
    /// whether an arm is still pending (false once a manual shot used it).
    StopperManual { available: bool, armed: bool },
    /// The ShotStopper takes remote commands (FF17/FF18 there).
    StopperRemote { available: bool },
    /// The answer to the last `Action::Remote`.
    RemoteReply(RemoteReply),
    /// FF18 changed (who runs what, which phase).
    StopperRun(RunState),
    /// FF19: the ShotStopper's own update (`None`: disconnected or not there).
    StopperUpdate(Option<UpdateStatus>),
    /// A visit read the Micra (`docs/micra.md`).
    Micra(MicraStatus),
    /// How the link to the Micra stands (sent when it changes).
    MicraLink(LinkState),
    /// Pre-brewing / pre-infusion as the server has it (`GET /hub/state`, or
    /// its answer to a change); `None`: no La Marzocco login there.
    PreExtraction(Option<crate::preext::PreExtraction>),
    /// The server took a change: this is the new state.
    PreExtractionSet(crate::preext::PreExtraction),
    /// How far the backflushes are from due (`GET /hub/state`, `machine.care`).
    Care(crate::ui::CareView),
    /// A change of it did not go through.
    PreExtractionFailed(crate::preext::PreError),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    Ui(UiCommand),
    /// Queue (and persist) a new shot.
    SaveShot(ShotRecord),
    /// Queue (and persist) a completed cleaning run for the care log.
    SaveCare(crate::queue::CareRecord),
    /// Correct the bean of a saved shot.
    SetShotBean { id: ShotId, bean_id: Option<String> },
    /// The final yield of a saved shot arrived.
    SetShotYield { id: ShotId, yield_dg: u16 },
    /// A saved shot's weight curve is complete (it ends with the final yield).
    SetShotCurve { id: ShotId, curve: CurveData },
    /// Write the target to the ShotStopper (0xFF11, whole grams).
    SetStopperGoal(u8),
    /// Store the measured latch time in NVS.
    StoreLatchMs(u32),
    /// Store the brightness (percent) in NVS.
    StoreBrightness(u8),
    /// Store the appearance setting in NVS.
    StoreThemeMode(crate::ui::ThemeMode),
    /// Arm or disarm the ShotStopper's manual next shot (FF16).
    SetStopperManual(bool),
    /// Send a command to the ShotStopper (FF17).
    Remote(RemoteCmd),
    /// Send a command to the Micra (its next visit, at once).
    Micra(MicraCmd),
    /// Change pre-brewing / pre-infusion through the server (not queued:
    /// answered with `Input::PreExtraction` or `Input::PreExtractionFailed`).
    PreExtraction(crate::preext::PreChange),
    StartHotspot,
    StopHotspot,
    /// Download the available update now (the sleep animation waits on its
    /// full drop); answered with `Input::UpdateDownloaded`.
    DownloadUpdate,
    /// Stop a running download (the hub is in use again).
    CancelDownload,
    /// Restart into the downloaded update; `wake`: come up afterwards
    /// ("Install now"), else go back to sleep.
    InstallUpdate { wake: bool },
    DeepSleep,
    PowerOff,
}

#[derive(Debug, Clone, PartialEq)]
struct Shot {
    start: Ms,
    mode: ShotMode,
    target_g: u16,
    bean_id: Option<String>,
    latched_at: Option<Ms>,
    stopper_stopped: bool,
    tenths: u32,
    wall_start: Option<Unix>,
    /// Manual shot: the paddle ends it, the ShotStopper does not.
    manual: bool,
    /// Started from the hub.
    remote: Option<RemoteShot>,
}

#[derive(Debug, Clone, PartialEq)]
struct RemoteShot {
    sent_at: Ms,
    accepted: bool,
    valve_seen: bool,
    /// Held to stop (the person ended it, not the weight).
    stopped: bool,
}

#[derive(Debug, Clone, PartialEq)]
struct CleanRun {
    program: CleanProgram,
    sent_at: Ms,
    accepted: bool,
    /// The ShotStopper reported this run in FF18.
    seen: bool,
    cycle: u8,
    on: bool,
    /// When the shown phase ends (hub clock; FF18 moves it on).
    phase_end: Ms,
    /// "Hold to stop" was held.
    stopping: bool,
    /// Started elsewhere (another device, or before a hub restart): shown, not logged here.
    observed: bool,
}

#[derive(Debug, Clone, PartialEq)]
enum State {
    /// Before the first input.
    Booting,
    Wake,
    Ready,
    Shot(Shot),
    Flush { until: Ms },
    Done { id: ShotId },
    Clean(CleanRun),
    /// The backflush done screen (back to ready when its countdown runs out).
    CleanDone { program: CleanProgram, stopped: bool, observed: bool },
    /// Going to sleep with an update: the sleep animation holds on its full
    /// drop while the update downloads; `wake`: "Install now" (come up after).
    Downloading { wake: bool, since: Ms },
    /// Sleep animation running; then deep sleep, power off or update.
    Sleeping { after: AfterSleep },
    /// Deep sleep requested; nothing happens until the next boot.
    Asleep,
    Off,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AfterSleep {
    DeepSleep,
    PowerOff,
    InstallUpdate { wake: bool },
}

pub struct Hub {
    cfg: HubConfig,
    state: State,
    links: Links,
    /// Which links have reported since the boot (the others are unknown).
    reported: Links,
    /// Unknown links count as problems from then on.
    grace_until: Ms,
    /// The problems the view shows.
    shown: Problems,
    /// Debug: no idle sleep on the ready screen.
    stay_awake: bool,
    power: crate::ui::Power,
    /// The automatic sleep is set to never (Settings).
    idle_never: bool,
    /// The done screen compares with the bag's previous shot (Settings).
    compare: bool,
    /// The done screen draws the shot's weight and flow (Settings).
    show_curve: bool,
    /// "Slide to power off" shows until then (PWR held 1.5 s on the ready screen).
    power_confirm_until: Option<Ms>,
    beans: Vec<Bean>,
    pick: Option<PhonePick>,
    /// Bag images by bean id.
    bags: BTreeMap<String, Arc<BagImage>>,
    carousel: Option<Carousel>,
    /// Selected carousel index.
    index: usize,
    latch_ms: u32,
    yield_dg: Option<u16>,
    /// The ShotStopper's weight curve of the current or last shot.
    curve: Curve,
    /// The yield (the curve's end) came before the shot was saved.
    curve_ready: bool,
    battery: Option<u8>,
    /// (monotonic ms, Unix s) pair and time zone, once known.
    wall: Option<(Ms, Unix, i64)>,
    last_activity: Ms,
    system_center_open: bool,
    hotspot_until: Option<Ms>,
    /// `None` until the stored mode arrives: no theme goes out before it, so
    /// a boot sends one theme, the right one.
    theme_mode: Option<crate::ui::ThemeMode>,
    /// (lat, lon) for Auto.
    location: (f64, f64),
    /// The theme the view shows.
    theme_shown: Option<crate::ui::Theme>,
    next_theme_check: Ms,
    /// The ShotStopper offers manual shots (FF16).
    manual_available: bool,
    /// The next shot is manual: no latch, no stop at weight.
    manual_armed: bool,
    /// The ShotStopper takes remote commands.
    remote_available: bool,
    /// FF18 reported an externally started shot before the valve event.
    observing_remote_shot: bool,
    stopper_update: Option<UpdateStatus>,
    /// What the ready screen was last told about "hold to start".
    hold_shown: Option<bool>,
    /// SSID, password and phone state once the access point is up.
    hotspot: Option<(String, String, bool)>,
    status: SystemStatus,
    rng: u64,
    /// Time of the input being handled.
    now: Ms,
    /// The last saved shot, until the next one starts (for the late yield).
    last_shot: Option<ShotId>,
    /// The Micra as the last visit (and the commands since) left it.
    micra: MachineView,
    /// When the Micra's state last came in (for the shot's boiler temperature).
    micra_at: Option<Ms>,
    /// What the status row says about it, and when "Ready" folds away.
    micra_line: Option<MachineLine>,
    /// The backflushes' due state as last shown.
    care: crate::ui::CareView,
    micra_ready_until: Option<Ms>,
    /// Pre-extraction as the server last said, and whether a change is out.
    pre_server: Option<crate::preext::PreExtraction>,
    pre_pending: bool,
}

impl Hub {
    /// `seed`: random bytes for shot ids (hardware RNG on the board).
    pub fn new(cfg: HubConfig, seed: [u8; 8]) -> Hub {
        let latch_ms = cfg.default_latch_ms;
        Hub {
            cfg,
            state: State::Booting,
            links: Links::default(),
            reported: Links::default(),
            grace_until: 0,
            shown: Links::default().problems(),
            stay_awake: false,
            power: crate::ui::Power::Battery,
            idle_never: false,
            compare: true,
            show_curve: true,
            power_confirm_until: None,
            beans: Vec::new(),
            pick: None,
            bags: BTreeMap::new(),
            carousel: None,
            index: 0,
            latch_ms,
            yield_dg: None,
            curve: Curve::new(),
            curve_ready: false,
            battery: None,
            wall: None,
            last_activity: 0,
            system_center_open: false,
            hotspot_until: None,
            theme_mode: None,
            location: crate::sun::VIENNA,
            // Not known: the view starts in the theme it showed last (the
            // firmware keeps it through deep sleep), so the first is always sent.
            theme_shown: None,
            next_theme_check: 0,
            manual_available: false,
            manual_armed: false,
            remote_available: false,
            observing_remote_shot: false,
            stopper_update: None,
            hold_shown: None,
            hotspot: None,
            status: SystemStatus::default(),
            rng: u64::from_le_bytes(seed) | 1,
            now: 0,
            last_shot: None,
            micra: MachineView::default(),
            micra_at: None,
            micra_line: None,
            care: Default::default(),
            pre_server: None,
            pre_pending: false,
            micra_ready_until: None,
        }
    }

    pub fn is_shot_running(&self) -> bool {
        matches!(self.state, State::Shot(_))
    }

    pub fn state_name(&self) -> &'static str {
        match self.state {
            State::Booting => "booting",
            State::Wake => "wake",
            State::Ready => "ready",
            State::Shot(_) => "shot",
            State::Flush { .. } => "flush",
            State::Done { .. } => "done",
            State::Clean(_) => "clean",
            State::CleanDone { .. } => "clean done",
            State::Downloading { .. } => "downloading",
            State::Sleeping { .. } => "sleeping",
            State::Asleep => "asleep",
            State::Off => "off",
        }
    }

    pub fn handle(&mut self, now: Ms, input: Input) -> Vec<Action> {
        self.now = now;
        let mut out = Vec::new();
        match input {
            Input::Boot { cause, battery_percent, updated_to } => self.boot(now, cause, battery_percent, updated_to, &mut out),
            Input::WallClock { unix, tz_offset_s } => {
                let before = self.card();
                self.wall = Some((now, unix, tz_offset_s));
                self.update_theme(now, &mut out);
                // Ready days need today: a clock that arrives while awake
                // reorders the carousel, keeping the selected bag.
                self.rebuild_since(before, now, &mut out);
            }
            Input::Valve(ValveEvent::Opened { at }) => self.valve_opened(now, at, &mut out),
            Input::Valve(ValveEvent::Closed { opened_at, at, kind }) => self.valve_closed(now, at - opened_at, kind, &mut out),
            Input::Tick => {
                self.tick(now, &mut out);
                if now >= self.next_theme_check {
                    self.update_theme(now, &mut out);
                }
            }
            Input::Stopper(s) => self.stopper(now, s, &mut out),
            Input::StopperYield(y) => self.stopper_yield(y, &mut out),
            Input::StopperSample { seq, t, w } => self.curve.push(seq, t, w),
            Input::Links(l) => {
                self.reported = Links { stopper: true, scale: true, server: true };
                self.set_links(now, l, &mut out);
            }
            Input::StopperLink { connected, scale } => {
                self.reported.stopper = true;
                self.reported.scale = true;
                let l = Links { stopper: connected, scale: connected && scale, ..self.links };
                self.set_links(now, l, &mut out);
            }
            Input::Server(up) => {
                self.reported.server = true;
                let l = Links { server: up, ..self.links };
                self.set_links(now, l, &mut out);
            }
            Input::Beans { beans, pick } => {
                // A new pick (web or phone) moves the ready screen to it; the
                // same pick again keeps whatever card was swiped to.
                let new_pick = pick.is_some() && pick != self.pick;
                self.beans = beans;
                self.pick = pick;
                let before = self.card();
                self.rebuild_with(before, new_pick, now, &mut out);
            }
            Input::BagImage { bean_id, image } => {
                let before = self.card();
                match image {
                    Some(i) => self.bags.insert(bean_id, i),
                    None => self.bags.remove(&bean_id),
                };
                self.rebuild_since(before, now, &mut out);
            }
            Input::LatchMs(ms) => self.latch_ms = ms,
            Input::Brightness(p) => out.push(Action::Ui(UiCommand::Brightness(p.clamp(crate::ui::BRIGHTNESS_MIN, 100)))),
            Input::ThemeMode(m) => {
                self.theme_mode = Some(m);
                out.push(Action::Ui(UiCommand::ThemeMode(m)));
                self.update_theme(now, &mut out);
            }
            Input::StopperManual { available, armed } => {
                self.manual_available = available;
                if self.manual_armed && !armed {
                    self.set_manual(false, false, &mut out);
                }
            }
            Input::StopperRemote { available } => {
                self.remote_available = available;
                if !available {
                    self.observing_remote_shot = false;
                }
                self.push_system_info(&mut out);
                self.show_hold(&mut out);
            }
            Input::StopperUpdate(u) => {
                self.stopper_update = u;
                self.push_system_info(&mut out);
            }
            Input::Micra(s) => {
                self.micra.status = s;
                self.micra_at = Some(now);
                self.micra.link = LinkState::Ok;
                self.micra_changed(now, &mut out);
            }
            Input::PreExtractionSet(p) => {
                self.pre_pending = false;
                self.pre_server = Some(p);
                self.micra.pre = Some(p);
                out.push(Action::Ui(UiCommand::Machine(self.micra)));
            }
            Input::Care(c) => self.set_care(c, &mut out),
            Input::PreExtraction(p) => {
                self.pre_server = p;
                // A state read while a change is out still has the old values.
                if !self.pre_pending && self.micra.pre != p {
                    self.micra.pre = p;
                    out.push(Action::Ui(UiCommand::Machine(self.micra)));
                }
            }
            Input::PreExtractionFailed(e) => {
                // Back to what the server has, with why.
                self.pre_pending = false;
                self.micra.pre = self.pre_server.map(|p| crate::preext::PreExtraction { error: Some(e), ..p });
                out.push(Action::Ui(UiCommand::Machine(self.micra)));
            }
            Input::MicraLink(l) => {
                if l != self.micra.link {
                    self.micra.link = l;
                    if l != LinkState::Ok {
                        self.micra.status = MicraStatus::default();
                        self.micra_at = None;
                    }
                    self.micra_changed(now, &mut out);
                }
            }
            Input::RemoteReply(r) => self.remote_reply(now, r, &mut out),
            Input::StopperRun(r) => self.stopper_run(now, r, &mut out),
            Input::Location { lat, lon } => {
                self.location = (lat, lon);
                self.update_theme(now, &mut out);
            }
            // A short press while "Slide to power off" shows cancels it (as on a phone).
            Input::SleepButton if self.power_confirm_until.is_some() => self.cancel_power_confirm(&mut out),
            Input::SleepButton => match self.state {
                State::Ready => {
                    self.system_center_open = false;
                    self.stop_hotspot(&mut out);
                    self.go_to_sleep(now, &mut out);
                }
                // BOOT while the update downloads: the hub is wanted, stop it.
                State::Downloading { .. } => {
                    out.push(Action::CancelDownload);
                    self.enter_ready(now, &mut out);
                }
                _ => {}
            },
            Input::UpdateDownloaded(ok) => self.handle_download_end(now, ok, &mut out),
            Input::StayAwake(on) => {
                self.stay_awake = on;
                self.last_activity = now;
            }
            Input::IdleSleep(s) => self.set_idle_sleep(s),
            Input::Compare(on) => self.compare = on,
            Input::ShowCurve(on) => self.show_curve = on,
            Input::Battery(p) => {
                if self.battery != Some(p) {
                    self.battery = Some(p);
                    self.push_system_info(&mut out);
                }
            }
            Input::Power(p) => {
                if self.power != p {
                    self.power = p;
                    self.push_system_info(&mut out);
                }
            }
            Input::Status(st) => {
                if st != self.status {
                    self.status = st;
                    self.push_system_info(&mut out);
                }
            }
            Input::Hotspot(ev) => self.hotspot_event(now, ev, &mut out),
            Input::Synced(n) => {
                if n > 0 && self.state == State::Ready {
                    out.push(Action::Ui(UiCommand::SyncToast { count: n }));
                }
            }
            Input::Ui(e) => self.ui_event(now, e, &mut out),
            // Like a phone: ask first ("Slide to power off"), and only on the
            // ready screen. During a shot, cleaning or anything else it is
            // ignored; a hung hub still has the PMU's 6 s hard reset.
            Input::PowerLongPress => {
                if self.state == State::Ready && self.power_confirm_until.is_none() {
                    self.power_confirm_until = Some(now + self.cfg.power_confirm_ms);
                    self.last_activity = now;
                    out.push(Action::Ui(UiCommand::PowerConfirm(true)));
                }
            }
        }
        // Anything that leaves the ready screen (a shot, a cleaning run, sleep) takes it away.
        if self.power_confirm_until.is_some() && self.state != State::Ready {
            self.cancel_power_confirm(&mut out);
        }
        // Going to sleep or off disarms: a manual shot is for the shot you are about to pull.
        if self.manual_armed && matches!(self.state, State::Sleeping { .. } | State::Asleep | State::Off) {
            let mut disarm = Vec::new();
            self.set_manual(false, true, &mut disarm);
            // Before a DeepSleep / PowerOff in the same batch, so the write goes out first.
            let at = out.iter().position(|a| matches!(a, Action::DeepSleep | Action::PowerOff)).unwrap_or(out.len());
            out.splice(at..at, disarm);
        }
        out
    }

    /// Arm or disarm the manual next shot. `tell_stopper`: write FF16 (not
    /// needed when the ShotStopper itself reported the arm as spent).
    fn set_manual(&mut self, on: bool, tell_stopper: bool, out: &mut Vec<Action>) {
        if self.manual_armed == on {
            return;
        }
        self.manual_armed = on;
        if tell_stopper {
            out.push(Action::SetStopperManual(on));
        }
        if matches!(self.state, State::Ready) {
            out.push(Action::Ui(UiCommand::Manual(on)));
        }
        self.show_hold(out);
    }

    /// Remote shots need the ShotStopper's FF17, auto-stop (a hub shot ends
    /// at the weight) and no manual arm.
    fn hold_to_start(&self) -> bool {
        // Not on a Micra that is heating, in standby or out of water: no shot then.
        let cold = matches!(self.machine_line(), Some(MachineLine::Heating { .. } | MachineLine::Standby { .. }));
        let dry = self.problems_at(self.now).no_water;
        self.remote_available && !self.observing_remote_shot && self.links.problems().auto_stop() && !self.manual_armed && !cold && !dry
    }

    /// Tell the ready screen whether it offers "hold to start", when that changed.
    fn show_hold(&mut self, out: &mut Vec<Action>) {
        if self.state != State::Ready {
            return;
        }
        let h = self.hold_to_start();
        if self.hold_shown != Some(h) {
            self.hold_shown = Some(h);
            out.push(Action::Ui(UiCommand::HoldToStart(h)));
        }
    }

    // ---- remote runs ----

    fn notice(r: Refusal) -> Notice {
        match r {
            Refusal::Busy => Notice::Busy,
            Refusal::PaddleOn => Notice::PaddleOn,
            Refusal::NoScale => Notice::NoScale,
            Refusal::ManualArmed => Notice::ManualArmed,
            Refusal::BadArguments => Notice::Refused,
        }
    }

    /// A remote start did not happen: back to ready, saying why.
    fn remote_failed(&mut self, now: Ms, n: Notice, out: &mut Vec<Action>) {
        self.enter_ready(now, out);
        out.push(Action::Ui(UiCommand::Notice(n)));
    }

    fn remote_reply(&mut self, now: Ms, r: RemoteReply, out: &mut Vec<Action>) {
        let failed = match r {
            RemoteReply::Accepted => None,
            RemoteReply::Refused(x) => Some(Self::notice(x)),
            RemoteReply::NotSent => Some(Notice::NoAnswer),
        };
        match &mut self.state {
            State::Shot(Shot { remote: Some(rs), .. }) if !rs.accepted && !rs.valve_seen => match failed {
                None => {
                    rs.accepted = true;
                    self.show_remote_shot(now, out);
                }
                Some(n) => self.remote_failed(now, n, out),
            },
            State::Clean(c) if !c.accepted && !c.seen => match failed {
                None => c.accepted = true,
                Some(n) => self.remote_failed(now, n, out),
            },
            // A stop, or an answer that came too late: nothing to do.
            _ => {}
        }
    }

    /// The shot screen for an accepted remote shot (or one whose valve opened first).
    fn show_remote_shot(&mut self, now: Ms, out: &mut Vec<Action>) {
        if let State::Shot(shot) = &self.state {
            out.push(Action::Ui(UiCommand::ShotStart { mode: shot.mode, target_g: shot.target_g }));
            self.tick(now, out);
        }
    }

    fn program_of(r: &RunState) -> Option<CleanProgram> {
        use crate::stopper::RunKind;
        match r.kind {
            RunKind::Flush => Some(CleanProgram::Flush),
            RunKind::WaterBackflush => Some(CleanProgram::Backflush),
            RunKind::DetergentBackflush => Some(CleanProgram::DetergentBackflush),
            _ => None,
        }
    }

    fn stopper_run(&mut self, now: Ms, r: RunState, out: &mut Vec<Action>) {
        use crate::stopper::{RunKind, RunPhase};
        let local = matches!(self.state, State::Shot(Shot { remote: Some(_), .. }));
        self.observing_remote_shot = !local && r.source == RunSource::Hub
            && r.kind == RunKind::Shot && r.phase == RunPhase::WaterOn;
        self.show_hold(out);
        if self.observing_remote_shot {
            if let State::Shot(shot) = &mut self.state {
                if shot.mode != ShotMode::Observed {
                    shot.mode = ShotMode::Observed;
                    shot.tenths = u32::MAX;
                    out.push(Action::Ui(UiCommand::ShotStart { mode: shot.mode, target_g: shot.target_g }));
                    self.tick(now, out);
                }
            }
        }
        let hub_clean = r.source == RunSource::Hub && Self::program_of(&r).is_some();
        match &mut self.state {
            State::Clean(c) => {
                if hub_clean {
                    let first = !c.seen;
                    c.seen = true;
                    c.accepted = true;
                    let on = r.phase != RunPhase::Pause;
                    let cycle = r.cycle.max(1);
                    if (cycle, on) != (c.cycle, c.on) || first {
                        c.cycle = cycle;
                        c.on = on;
                        let s = if on { c.program.on_s() } else { c.program.off_s() };
                        c.phase_end = now + Ms::from(s) * 1000;
                        out.push(Action::Ui(UiCommand::CleanPhase { cycle, on, ms_left: u32::from(s) * 1000 }));
                    }
                } else if c.seen || c.accepted {
                    // The run is over (last cycle, or stopped).
                    let (program, stopped) = (c.program, c.stopping || c.cycle < c.program.cycles());
                    self.clean_finished(now, program, stopped, out);
                }
            }
            // A cleaning run started elsewhere (another device, or before a hub restart): show it.
            State::Ready if hub_clean => {
                if let Some(p) = Self::program_of(&r) {
                    self.start_clean_screen(now, p, true, out);
                    self.stopper_run(now, r, out);
                }
            }
            _ => {}
        }
    }

    /// The cleaning screen for `p` (cycle 1, water on).
    fn start_clean_screen(&mut self, now: Ms, p: CleanProgram, accepted: bool, out: &mut Vec<Action>) {
        self.system_center_open = false;
        self.stop_hotspot(out);
        let on_ms = Ms::from(p.on_s()) * 1000;
        let observed = accepted; // only a run found in FF18 starts out accepted
        self.state = State::Clean(CleanRun { program: p, sent_at: now, accepted, seen: false, cycle: 1, on: true, phase_end: now + on_ms, stopping: false, observed });
        out.push(Action::Ui(UiCommand::CleanRun { program: p, observed }));
        out.push(Action::Ui(UiCommand::CleanPhase { cycle: 1, on: true, ms_left: on_ms as u32 }));
    }

    fn start_clean(&mut self, now: Ms, p: CleanProgram, out: &mut Vec<Action>) {
        let cmd = match p {
            CleanProgram::Flush => RemoteCmd::Flush { on_s: p.on_s() },
            _ => RemoteCmd::Backflush { detergent: p == CleanProgram::DetergentBackflush, on_s: p.on_s(), off_s: p.off_s(), cycles: p.cycles() },
        };
        out.push(Action::Remote(cmd));
        self.start_clean_screen(now, p, false, out);
    }

    fn clean_finished(&mut self, now: Ms, program: CleanProgram, stopped: bool, out: &mut Vec<Action>) {
        self.last_activity = now;
        // A run that went to the end goes into the care log; one stopped early does not,
        // nor one started elsewhere (whoever started it logs it).
        if let (State::Clean(c @ CleanRun { observed: false, .. }), false) = (&self.state, stopped) {
            let kind = match program {
                CleanProgram::Flush => CareKind::Flush,
                CleanProgram::Backflush => CareKind::Backflush,
                CleanProgram::DetergentBackflush => CareKind::Detergent,
            };
            let duration_s = (now.saturating_sub(c.sent_at) / 1000).min(Ms::from(u16::MAX)) as u16;
            let id = self.next_id();
            out.push(Action::SaveCare(CareRecord { id, kind, at: self.wall_at(now), cycles: program.cycles(), duration_s }));
            // Not due any more, at once (the server's count follows when it has the run).
            let mut care = self.care;
            let reset = |l: &mut Option<crate::ui::CareLine>| {
                if let Some(l) = l {
                    *l = crate::ui::CareLine { due: false, since: 0, left: l.every, ..*l };
                }
            };
            if kind != CareKind::Flush {
                reset(&mut care.backflush);
            }
            if kind == CareKind::Detergent {
                reset(&mut care.detergent);
            }
            self.set_care(care, out);
        }
        let observed = matches!(self.state, State::Clean(CleanRun { observed: true, .. }));
        if program == CleanProgram::Flush {
            // No done screen: back to the Clean page (to ready after one from elsewhere).
            self.enter_ready(now, out);
            if !observed {
                self.system_center_open = true;
                out.push(Action::Ui(UiCommand::ShowClean));
            }
            return;
        }
        self.state = State::CleanDone { program, stopped, observed };
        out.push(Action::Ui(UiCommand::CleanDone { program, stopped, observed }));
    }

    /// Timeouts and the local phase clock while the ShotStopper is out of reach.
    fn tick_remote(&mut self, now: Ms, out: &mut Vec<Action>) {
        let (answer_ms, valve_ms) = (self.cfg.remote_answer_ms, self.cfg.remote_valve_ms);
        let stopper = self.links.stopper;
        match &mut self.state {
            State::Shot(Shot { remote: Some(rs), .. }) if !rs.valve_seen => {
                if !rs.accepted && now >= rs.sent_at + answer_ms {
                    out.push(Action::Remote(RemoteCmd::Stop));
                    self.remote_failed(now, Notice::NoAnswer, out);
                } else if rs.accepted && now >= rs.sent_at + valve_ms {
                    out.push(Action::Remote(RemoteCmd::Stop));
                    self.remote_failed(now, Notice::NoWater, out);
                }
            }
            State::Clean(c) => {
                if !c.accepted && !c.seen && now >= c.sent_at + answer_ms {
                    out.push(Action::Remote(RemoteCmd::Stop));
                    self.remote_failed(now, Notice::NoAnswer, out);
                } else if !stopper && now >= c.phase_end {
                    // Out of reach: the ShotStopper runs the program on its own;
                    // follow it on the hub's clock until it is back.
                    let p = c.program;
                    if c.on && c.cycle >= p.cycles() {
                        let stopped = c.stopping;
                        self.clean_finished(now, p, stopped, out);
                    } else {
                        if c.on {
                            c.on = false;
                        } else {
                            c.cycle += 1;
                            c.on = true;
                        }
                        let s = if c.on { p.on_s() } else { p.off_s() };
                        c.phase_end += Ms::from(s) * 1000;
                        let left = c.phase_end.saturating_sub(now) as u32;
                        out.push(Action::Ui(UiCommand::CleanPhase { cycle: c.cycle, on: c.on, ms_left: left }));
                    }
                }
            }
            _ => {}
        }
    }

    // ---- inputs ----

    fn boot(&mut self, now: Ms, cause: WakeCause, battery: Option<u8>, updated_to: Option<String>, out: &mut Vec<Action>) {
        self.battery = battery;
        self.last_activity = now;
        self.grace_until = now + self.cfg.link_grace_ms;
        self.shown = self.problems_at(now);
        if cause == WakeCause::Reed {
            // Woke on the paddle: the shot is already running, since the wake.
            // The clock counts from the wake (firmware: `reed::now_ms`), so the
            // shot began at 0, not when the hub got this far (~1 s later).
            self.start_shot(now, 0, true, false, out);
            return;
        }
        self.state = State::Wake;
        let line = match (self.low_battery(), updated_to) {
            (Some(p), _) => Some(BottomLine::LowBattery { percent: p }),
            (None, Some(v)) => Some(BottomLine::Updated { version: v }),
            (None, None) => None,
        };
        out.push(Action::Ui(UiCommand::Wake { line }));
    }

    fn set_links(&mut self, now: Ms, l: Links, out: &mut Vec<Action>) {
        if l != self.links {
            // The screen changes (status row, hold pill): activity.
            self.last_activity = now;
            self.links = l;
            self.update_shown(now, out);
            self.push_system_info(out);
            self.show_hold(out);
        } else {
            // A first report of an unchanged link can still end its grace.
            self.update_shown(now, out);
        }
    }

    /// The coffee boiler at a pull at `start`: the last reading, if the
    /// machine was on and the reading at most [`BOILER_FRESH_MS`] old.
    fn boiler_at(&self, start: Ms) -> Option<crate::queue::BoilerTemp> {
        let at = self.micra_at?;
        let s = &self.micra.status;
        if self.micra.link != LinkState::Ok || s.on == Some(false) || start.saturating_sub(at) > BOILER_FRESH_MS {
            return None;
        }
        let b = s.coffee?;
        let dc = |c: f32| (c * 10.0).round().clamp(0.0, f32::from(u16::MAX)) as u16;
        Some(crate::queue::BoilerTemp { current_dc: dc(b.current), target_dc: dc(b.target) })
    }

    /// Pre-brewing as the server last read it, if it is on.
    fn pre_brew_now(&self) -> Option<crate::queue::PreBrew> {
        let p = self.micra.pre?;
        if p.mode != Some(crate::preext::PreMode::PreBrewing) {
            return None;
        }
        Some(crate::queue::PreBrew { in_ds: p.prebrew_in?.value, out_ds: p.prebrew_out?.value })
    }

    /// The Micra's state or link changed: the Machine page, the status row
    /// (no water, heating) and the Info row follow.
    fn micra_changed(&mut self, now: Ms, out: &mut Vec<Action>) {
        out.push(Action::Ui(UiCommand::Machine(self.micra)));
        self.update_shown(now, out);
        let line = self.machine_line();
        match (self.micra_line, line) {
            // Heated up: a moment of "Ready", then nothing.
            (Some(MachineLine::Heating { .. }), None) if self.micra.status.on == Some(true) => {
                self.micra_ready_until = Some(now + MICRA_READY_MS);
                self.set_micra_line(Some(MachineLine::Ready), out);
            }
            (Some(MachineLine::Ready), None) => {}
            _ => {
                self.micra_ready_until = None;
                self.set_micra_line(line, out);
            }
        }
        self.push_system_info(out);
        self.show_hold(out);
    }

    /// Heating or standby (Ready is a moment after heating, see `micra_changed`).
    fn machine_line(&self) -> Option<MachineLine> {
        if self.micra.link != LinkState::Ok {
            return None;
        }
        let s = &self.micra.status;
        match (s.on, s.coffee) {
            (Some(false), c) => Some(MachineLine::Standby { current: c.map(|c| whole(c.current)) }),
            (Some(true), Some(c)) if c.current + MICRA_HEATING_MARGIN < c.target => {
                Some(MachineLine::Heating { current: whole(c.current), target: whole(c.target) })
            }
            _ => None,
        }
    }

    fn set_care(&mut self, c: crate::ui::CareView, out: &mut Vec<Action>) {
        if c != self.care {
            self.care = c;
            out.push(Action::Ui(UiCommand::Care(c)));
        }
    }

    fn set_micra_line(&mut self, line: Option<MachineLine>, out: &mut Vec<Action>) {
        if line != self.micra_line {
            self.micra_line = line;
            out.push(Action::Ui(UiCommand::MachineLine(line)));
        }
    }

    /// The problems to show: a link that has not reported since the boot is
    /// unknown, not missing, until the grace period ends (no "Server
    /// offline" flash at every wake while Wi-Fi connects).
    fn problems_at(&self, now: Ms) -> Problems {
        let mut p = self.links.problems();
        // TO CHECK which way round tankStatus is (docs/micra.md).
        p.no_water = self.micra.link == LinkState::Ok && self.micra.status.water == Some(false);
        if now < self.grace_until {
            p.stopper_missing &= self.reported.stopper;
            p.scale_missing &= self.reported.scale;
            p.server_offline &= self.reported.server;
        }
        p
    }

    fn update_shown(&mut self, now: Ms, out: &mut Vec<Action>) {
        let p = self.problems_at(now);
        if p != self.shown {
            self.shown = p;
            out.push(Action::Ui(UiCommand::Problems(p)));
        }
    }

    /// Keep the view's system center filled, so it shows current lines while
    /// it is being pulled down (before `SystemCenterOpened`).
    fn push_system_info(&self, out: &mut Vec<Action>) {
        if matches!(self.state, State::Ready) {
            out.push(Action::Ui(UiCommand::SystemInfo(self.system_info())));
        }
    }

    fn hotspot_event(&mut self, now: Ms, ev: HotspotEvent, out: &mut Vec<Action>) {
        let Some(until) = self.hotspot_until else { return };
        match ev {
            HotspotEvent::Up { ssid, password } => self.hotspot = Some((ssid, password, false)),
            HotspotEvent::Phone(c) => {
                if let Some(h) = &mut self.hotspot {
                    h.2 = c;
                }
            }
            HotspotEvent::Saved | HotspotEvent::Failed => {
                self.stop_hotspot(out);
                return;
            }
        }
        if let Some((ssid, password, phone)) = &self.hotspot {
            let ends_in_s = (until.saturating_sub(now) / 1000) as u32;
            let info = HotspotInfo { ssid: ssid.clone(), password: password.clone(), phone_connected: *phone, ends_in_s };
            out.push(Action::Ui(UiCommand::Hotspot(Some(info))));
        }
    }

    /// The system center's lines and Info rows (prototype `t-info`).
    pub fn system_info(&self) -> SystemInfo {
        let st = &self.status;
        let (_, tz) = self.today();
        let hhmm = |t: Unix| {
            let m = (t + tz).rem_euclid(86_400) / 60;
            format!("{:02}:{:02}", m / 60, m % 60)
        };
        let row = |card: InfoCard, label: &str, value: String, ok: Option<bool>| InfoRow { card, label: label.into(), value, ok };
        let firmware = match &st.update_ready {
            Some(v) => format!("{}, {} ready", st.firmware, v),
            None => st.firmware.clone(),
        };
        let wifi = match &st.wifi {
            Some((ssid, rssi)) => format!("{ssid}, \u{2212}{} dBm", rssi.unsigned_abs()),
            None => "not connected".into(),
        };
        let server = if self.links.server {
            row(InfoCard::Network, "Server", st.server_host.clone(), Some(true))
        } else {
            let v = match &st.server_error {
                Some((e, t)) => format!("{e} at {}", hhmm(*t)),
                None => "not reachable".into(),
            };
            row(InfoCard::Network, "Server", v, Some(false))
        };
        let battery = match (self.battery, self.power) {
            (None, _) => "none".into(),
            (Some(p), crate::ui::Power::Battery) => format!("{p}%"),
            (Some(p), crate::ui::Power::Charging) => format!("{p}%, charging"),
            (Some(p), crate::ui::Power::Charged) => format!("{p}%, on USB"),
        };
        // Its own update (FF19) when it reports one: "build 3 at power-on".
        let stopper = match (self.links.stopper, &self.stopper_update) {
            (false, _) => "not found".into(),
            (true, Some(u)) => u.text(),
            (true, None) => "telemetry on".into(),
        };
        SystemInfo {
            battery_percent: self.battery,
            battery_low: self.low_battery().is_some(),
            power: self.power,
            update_ready: st.update_ready.clone(),
            rows: vec![
                row(InfoCard::Hub, "Firmware", firmware, None),
                row(InfoCard::Hub, "Battery", battery, None),
                row(InfoCard::Hub, "Queued shots", st.queued_shots.to_string(), None),
                row(InfoCard::Network, "Wi-Fi", wifi, None),
                server,
                row(InfoCard::Network, "Address", st.address.clone().unwrap_or_else(|| "none".into()), None),
                row(InfoCard::Devices, "Stopper", stopper, Some(self.links.stopper)),
                row(InfoCard::Devices, "Scale", if self.links.scale { "connected".into() } else { "not found".into() }, Some(self.links.scale)),
                row(InfoCard::Devices, "Micra", self.micra_text(), (self.micra.link != LinkState::NoToken).then_some(self.micra.link == LinkState::Ok)),
            ],
            clean: self.remote_available,
            machine: self.micra.link != LinkState::NoToken,
        }
    }

    /// The Info page's Micra line.
    fn micra_text(&self) -> String {
        let s = &self.micra.status;
        match self.micra.link {
            LinkState::NoToken => "not set up".into(),
            LinkState::NotFound => "not found".into(),
            LinkState::TokenRejected => "token rejected".into(),
            LinkState::PairingMode => "pairing mode: restart it".into(),
            LinkState::Ok => match (s.on, s.coffee) {
                (Some(false), _) => "standby".into(),
                (_, Some(c)) => format!("on, {} \u{2192} {} \u{b0}C", whole(c.current), whole(c.target)),
                _ => "connected".into(),
            },
        }
    }

    /// The ShotStopper reports the yield 3 s after the shot ended, when the
    /// shot is already saved: attach it to that shot.
    fn stopper_yield(&mut self, y: Option<u16>, out: &mut Vec<Action>) {
        if let State::Shot(_) = self.state {
            self.yield_dg = y;
            self.curve_ready = true; // attached once the shot is saved
            return;
        }
        // The curve ends with the yield: attach it to the saved shot (a flush
        // has none, so its curve is dropped).
        match (self.last_shot.clone(), self.curve.take()) {
            (Some(id), Some(curve)) => out.push(Action::SetShotCurve { id, curve }),
            _ => {}
        }
        if let (Some(id), Some(y)) = (self.last_shot.clone(), y) {
            out.push(Action::SetShotYield { id, yield_dg: y });
            if matches!(self.state, State::Done { .. }) {
                out.push(Action::Ui(UiCommand::ShotYield { yield_dg: y }));
            }
        }
    }

    fn valve_opened(&mut self, now: Ms, at: Ms, out: &mut Vec<Action>) {
        if matches!(self.state, State::Downloading { .. }) {
            out.push(Action::CancelDownload); // the machine wins
        }
        match &mut self.state {
            State::Shot(Shot { remote: Some(rs), .. }) => {
                let first = !rs.valve_seen && !rs.accepted;
                rs.valve_seen = true;
                if first {
                    // The valve beat the answer: the shot is on.
                    self.show_remote_shot(now, out);
                }
            }
            // The valve of a hub cleaning run.
            State::Off | State::Shot(_) | State::Clean(_) => {}
            // Woke from sleep or still in the wake animation: cold start.
            State::Booting | State::Asleep | State::Wake => self.start_shot(now, at, true, false, out),
            _ => self.start_shot(now, at, false, false, out),
        }
    }

    fn start_shot(&mut self, now: Ms, at: Ms, cold: bool, remote: bool, out: &mut Vec<Action>) {
        self.system_center_open = false;
        self.stop_hotspot(out);
        let manual = self.manual_armed;
        let auto = self.links.problems().auto_stop() && !manual;
        let mode = match (remote, auto, cold) {
            (true, _, _) => ShotMode::Remote,
            (false, _, _) if self.observing_remote_shot => ShotMode::Observed,
            (false, false, _) => ShotMode::TimingOnly,
            (false, true, true) => ShotMode::Cold,
            (false, true, false) => ShotMode::Warm,
        };
        let bean = self.selected();
        let target_g = bean.map_or(self.cfg.default_target_g, |b| b.target_g);
        let shot = Shot {
            start: at,
            mode,
            target_g,
            bean_id: bean.map(|b| b.id.clone()),
            latched_at: None,
            stopper_stopped: false,
            tenths: u32::MAX,
            wall_start: self.wall_at(at),
            manual,
            remote: remote.then_some(RemoteShot { sent_at: now, accepted: false, valve_seen: false, stopped: false }),
        };
        self.yield_dg = None;
        self.curve_ready = false;
        self.last_shot = None;
        self.state = State::Shot(shot);
        // A remote shot shows once the ShotStopper accepted it (the ready
        // screen stays, with the pill full, for the ~0.1 s that takes).
        if !remote {
            out.push(Action::Ui(UiCommand::ShotStart { mode, target_g }));
            self.tick(now, out);
        }
    }

    fn valve_closed(&mut self, now: Ms, duration: Ms, kind: ShotKind, out: &mut Vec<Action>) {
        let State::Shot(shot) = &self.state else { return };
        let shot = shot.clone();
        self.last_activity = now;
        if shot.mode == ShotMode::Observed {
            self.curve.take();
            self.curve_ready = false;
            self.last_shot = None;
            self.enter_ready(now, out);
            return;
        }
        if shot.manual {
            // One shot only (the ShotStopper resets FF16 too; this covers a missed shot).
            self.set_manual(false, true, out);
        }
        if kind == ShotKind::Flush {
            self.state = State::Flush { until: now + self.cfg.flush_show_ms };
            out.push(Action::Ui(UiCommand::Flush));
            return;
        }
        let id = self.next_id();
        let tenths = (duration / 100) as u32;
        let record = ShotRecord {
            id: id.clone(),
            started_at: shot.wall_start,
            duration_ds: tenths,
            yield_dg: self.yield_dg,
            target_g: Some(shot.target_g),
            bean_id: shot.bean_id.clone(),
            stopped_by: match &shot.remote {
                // "Hold to stop" on the hub.
                Some(rs) if rs.stopped => StoppedBy::Hub,
                Some(_) => StoppedBy::Stopper,
                None if !shot.manual && (shot.latched_at.is_some() || shot.stopper_stopped) => StoppedBy::Stopper,
                None => StoppedBy::Paddle,
            },
            source: Some(if shot.remote.is_some() { ShotSource::Hub } else { ShotSource::Paddle }),
            pre_brew: self.pre_brew_now(),
            boiler: self.boiler_at(shot.start),
        };
        // The bag's previous shot, to compare with; then this one is its last.
        let mut prev_tenths = None;
        if let Some(b) = shot.bean_id.as_ref().and_then(|bid| self.beans.iter_mut().find(|b| &b.id == bid)) {
            prev_tenths = b.last_shot_ds.filter(|_| self.compare);
            b.last_shot_ds = Some(tenths);
        }
        // The pulled bean becomes the default (until the phone picks another).
        if let (Some(bid), Some(t)) = (&shot.bean_id, shot.wall_start.or_else(|| self.wall_at(now))) {
            if let Some(b) = self.beans.iter_mut().find(|b| &b.id == bid) {
                b.last_pulled_at = Some(t);
            }
        }
        out.push(Action::SaveShot(record));
        // The trendline from the samples so far (the curve itself goes on
        // until the yield, with the drips).
        let curve = if self.show_curve { self.curve.view(tenths) } else { None };
        if std::mem::take(&mut self.curve_ready) {
            if let Some(curve) = self.curve.take() {
                out.push(Action::SetShotCurve { id: id.clone(), curve });
            }
        }
        self.last_shot = Some(id.clone());
        let bean_name = self.selected().map_or_else(String::new, |b| b.name.clone());
        let saved = if self.links.server { SaveState::Server } else { SaveState::HubOnly };
        out.push(Action::Ui(UiCommand::Done { tenths, yield_dg: self.yield_dg, bean_name, saved, prev_tenths, curve }));
        self.state = State::Done { id };
    }

    fn cancel_power_confirm(&mut self, out: &mut Vec<Action>) {
        if self.power_confirm_until.take().is_some() {
            out.push(Action::Ui(UiCommand::PowerConfirm(false)));
        }
    }

    fn tick(&mut self, now: Ms, out: &mut Vec<Action>) {
        if self.power_confirm_until.is_some_and(|t| now >= t) {
            self.cancel_power_confirm(out);
        }
        if self.micra_ready_until.is_some_and(|t| now >= t) {
            self.micra_ready_until = None;
            self.set_micra_line(None, out);
        }
        // The grace period may just have ended: unknown links become problems.
        self.update_shown(now, out);
        // A download that never answers: give up, sleep anyway.
        if let State::Downloading { since, .. } = self.state {
            if now.saturating_sub(since) >= self.cfg.download_max_ms {
                out.push(Action::CancelDownload);
                self.handle_download_end(now, false, out);
            }
        }
        match &mut self.state {
            State::Shot(shot) => {
                let tenths = (now.saturating_sub(shot.start) / 100) as u32;
                let shown = shot.remote.as_ref().is_none_or(|r| r.accepted || r.valve_seen);
                if shown && tenths != shot.tenths {
                    shot.tenths = tenths;
                    out.push(Action::Ui(UiCommand::ShotClock { tenths }));
                }
                // Bluetooth down during a warm shot: swing the paddle after
                // the latch time measured on the last shot.
                if shot.mode == ShotMode::Warm
                    && shot.latched_at.is_none()
                    && !self.links.stopper
                    && now.saturating_sub(shot.start) >= self.latch_ms as Ms
                {
                    shot.latched_at = Some(now);
                    out.push(Action::Ui(UiCommand::ShotPhase(ShotPhase::Latched)));
                }
                if shot.remote.is_some() {
                    self.tick_remote(now, out);
                }
            }
            State::Flush { until } if now >= *until => {
                self.enter_ready(now, out);
            }
            State::Clean(_) => self.tick_remote(now, out),
            State::Ready => {
                if let Some(t) = self.hotspot_until {
                    let never_up = self.hotspot.is_none() && now + self.cfg.hotspot_ms >= t + self.cfg.hotspot_start_ms;
                    if now >= t || never_up {
                        self.stop_hotspot(out);
                    }
                }
                let never = self.stay_awake || self.idle_never;
                let idle = !never && now.saturating_sub(self.last_activity) >= self.cfg.idle_sleep_ms;
                if idle && !self.system_center_open && self.hotspot_until.is_none() && self.power_confirm_until.is_none() {
                    self.go_to_sleep(now, out);
                }
            }
            _ => {}
        }
    }

    fn stopper(&mut self, now: Ms, s: StopperStatus, out: &mut Vec<Action>) {
        let State::Shot(shot) = &mut self.state else { return };
        if shot.mode == ShotMode::Observed {
            return;
        }
        match s {
            StopperStatus::Brewing => out.push(Action::Ui(UiCommand::ShotPhase(ShotPhase::Brewing))),
            StopperStatus::Latched if shot.latched_at.is_none() => {
                shot.latched_at = Some(now);
                let measured = now.saturating_sub(shot.start).min(u32::MAX as Ms) as u32;
                self.latch_ms = measured;
                out.push(Action::StoreLatchMs(measured));
                out.push(Action::Ui(UiCommand::ShotPhase(ShotPhase::Latched)));
            }
            StopperStatus::Stopped | StopperStatus::Completed => shot.stopper_stopped = true,
            _ => {}
        }
    }

    /// The automatic sleep: seconds idle on the ready screen, 0 = never.
    fn set_idle_sleep(&mut self, s: u16) {
        self.idle_never = s == 0;
        if s > 0 {
            self.cfg.idle_sleep_ms = Ms::from(s) * 1000;
        }
    }

    fn ui_event(&mut self, now: Ms, e: UiEvent, out: &mut Vec<Action>) {
        self.last_activity = now;
        // Touching the slider keeps it up.
        if let Some(t) = &mut self.power_confirm_until {
            *t = (*t).max(now + self.cfg.power_confirm_ms);
        }
        match (&self.state, e) {
            (State::Ready, UiEvent::PowerOffConfirmed) if self.power_confirm_until.is_some() => {
                self.cancel_power_confirm(out);
                self.system_center_open = false;
                self.stop_hotspot(out);
                self.state = State::Sleeping { after: AfterSleep::PowerOff };
                out.push(Action::Ui(UiCommand::Sleep { line: Some(BottomLine::PoweringOff) }));
            }
            (_, UiEvent::PowerOffCancelled) => self.cancel_power_confirm(out),
            (_, UiEvent::PreExtraction(c)) => {
                if let Some(p) = self.micra.pre {
                    out.push(Action::PreExtraction(c));
                    self.pre_pending = true;
                    self.micra.pre = Some(p.with(c));
                    out.push(Action::Ui(UiCommand::Machine(self.micra)));
                }
            }
            (_, UiEvent::Machine(cmd)) => {
                out.push(Action::Micra(cmd));
                // Shown at once; the next visit confirms (or corrects) it.
                let st = &mut self.micra.status;
                match cmd {
                    MicraCmd::Power(on) => st.on = Some(on),
                    MicraCmd::Coffee(t) => {
                        if let Some(b) = &mut st.coffee {
                            b.target = f32::from(crate::micra::coffee_target(t)) / 10.0;
                        }
                    }
                    MicraCmd::Steam(on) => {
                        if let Some(b) = &mut st.steam {
                            b.enabled = on;
                        }
                    }
                    MicraCmd::SteamLevel(l) => {
                        if let Some(b) = &mut st.steam {
                            b.target = f32::from(crate::micra::STEAM_LEVELS[usize::from(l.clamp(1, 3) - 1)]);
                        }
                    }
                    MicraCmd::SmartStandby(sb) => st.standby = Some(sb),
                }
                self.micra_changed(now, out);
            }
            (State::Wake, UiEvent::WakeFinished) => self.enter_ready(now, out),
            (&State::Sleeping { after }, UiEvent::SleepFinished) => {
                let (action, state) = match after {
                    AfterSleep::DeepSleep => (Action::DeepSleep, State::Asleep),
                    AfterSleep::PowerOff => (Action::PowerOff, State::Off),
                    // The firmware reboots into the new image.
                    AfterSleep::InstallUpdate { wake } => (Action::InstallUpdate { wake }, State::Asleep),
                };
                out.push(action);
                self.state = state;
            }
            // Back to ready (next shot, hold button); sleep only comes from
            // there, after the idle timeout, with the sleep animation.
            (State::Done { .. } | State::CleanDone { .. }, UiEvent::CountdownFinished) => self.enter_ready(now, out),
            (State::Ready, UiEvent::HoldStart) if self.hold_to_start() => {
                out.push(Action::Remote(RemoteCmd::Shot));
                self.start_shot(now, now, false, true, out);
            }
            (State::Shot(Shot { remote: Some(_), .. }), UiEvent::HoldStop) => {
                if let State::Shot(Shot { remote: Some(rs), .. }) = &mut self.state {
                    rs.stopped = true;
                }
                out.push(Action::Remote(RemoteCmd::Stop));
            }
            // Only a run the hub started stops from here; one from elsewhere stops there.
            (State::Clean(CleanRun { observed: false, .. }), UiEvent::HoldStop) => {
                if let State::Clean(c) = &mut self.state {
                    c.stopping = true;
                }
                out.push(Action::Remote(RemoteCmd::Stop));
            }
            (State::Ready, UiEvent::CleanStart(p)) if self.remote_available && !self.observing_remote_shot => self.start_clean(now, p, out),
            // "Hold to backflush with water" after the detergent backflush.
            (State::CleanDone { program: CleanProgram::DetergentBackflush, stopped: false, observed: false }, UiEvent::CleanStart(CleanProgram::Backflush)) if self.remote_available => {
                self.start_clean(now, CleanProgram::Backflush, out)
            }
            (State::Ready, UiEvent::SwipeLeft) => {
                self.swipe(Direction::Next, out);
            }
            (State::Ready, UiEvent::SwipeRight) => {
                self.swipe(Direction::Prev, out);
            }
            (State::Done { id }, UiEvent::SwipeLeft | UiEvent::SwipeRight) => {
                let id = id.clone();
                let dir = if e == UiEvent::SwipeLeft { Direction::Next } else { Direction::Prev };
                if self.swipe(dir, out) {
                    let bean_id = self.selected().map(|b| b.id.clone());
                    out.push(Action::SetShotBean { id, bean_id });
                }
            }
            (State::Ready, UiEvent::SystemCenterOpened) => {
                self.system_center_open = true;
                out.push(Action::Ui(UiCommand::SystemInfo(self.system_info())));
            }
            (State::Ready, UiEvent::InstallUpdateTapped) if self.status.update_ready.is_some() => {
                self.system_center_open = false;
                self.stop_hotspot(out);
                self.start_download(now, true, out);
            }
            // In use again while the update downloads: stop it, back to ready.
            (State::Downloading { .. }, UiEvent::Touched) => {
                out.push(Action::CancelDownload);
                self.enter_ready(now, out);
            }
            (_, UiEvent::SystemCenterClosed) => self.system_center_open = false,
            (State::Ready, UiEvent::TileTapped(crate::ui::Tile::Setup)) => {
                self.hotspot_until = Some(now + self.cfg.hotspot_ms);
                out.push(Action::StartHotspot);
            }
            (_, UiEvent::StopHotspotTapped) => self.stop_hotspot(out),
            // The view already shows it; only persist.
            (_, UiEvent::IdleSleepSet(s)) => self.set_idle_sleep(s),
            (_, UiEvent::CompareSet(on)) => self.compare = on,
            (_, UiEvent::ShowCurveSet(on)) => self.show_curve = on,
            (_, UiEvent::BrightnessSet(p)) => out.push(Action::StoreBrightness(p.clamp(crate::ui::BRIGHTNESS_MIN, 100))),
            // Manual next shot: only where auto-stop would happen otherwise.
            (State::Ready, UiEvent::TargetTapped) if self.manual_armed || (self.manual_available && self.links.problems().auto_stop()) => {
                let on = !self.manual_armed;
                self.set_manual(on, true, out);
            }
            (_, UiEvent::ThemeModeSet(m)) => {
                self.theme_mode = Some(m);
                out.push(Action::StoreThemeMode(m));
                self.update_theme(now, out);
            }
            _ => {}
        }
    }

    // ---- helpers ----

    /// The theme to show now: fixed, or for Auto light while the sun is up
    /// (dark until the wall clock is known). Sent when it changes.
    fn update_theme(&mut self, now: Ms, out: &mut Vec<Action>) {
        use crate::ui::{Theme, ThemeMode};
        self.next_theme_check = now + THEME_CHECK_MS;
        let Some(mode) = self.theme_mode else { return };
        let theme = match mode {
            ThemeMode::Dark => Theme::Dark,
            ThemeMode::Light => Theme::Light,
            ThemeMode::Auto => match self.wall_at(now) {
                Some(t) if crate::sun::is_day(t, self.location.0, self.location.1) => Theme::Light,
                _ => Theme::Dark,
            },
        };
        if self.theme_shown != Some(theme) {
            self.theme_shown = Some(theme);
            out.push(Action::Ui(UiCommand::Theme(theme)));
        }
    }

    fn enter_ready(&mut self, now: Ms, out: &mut Vec<Action>) {
        self.state = State::Ready;
        self.last_activity = now;
        self.hold_shown = None;
        self.carousel = Carousel::build(&self.beans, self.pick.as_ref(), self.today().0);
        self.index = self.carousel.as_ref().map_or(0, |c| c.anchor);
        let (bean, pos) = self.card();
        if let Some(g) = self.selected().map(|b| b.target_g) {
            out.push(Action::SetStopperGoal(g.min(255) as u8));
        }
        out.push(Action::Ui(UiCommand::Ready { bean, pos, problems: self.shown }));
        if self.manual_armed {
            out.push(Action::Ui(UiCommand::Manual(true)));
        }
        self.show_hold(out);
        self.push_system_info(out);
    }

    /// Rebuild the carousel and show the card again if it differs from `before`.
    fn rebuild_since(&mut self, before: (BeanCard, CarouselPos), now: Ms, out: &mut Vec<Action>) {
        self.rebuild_with(before, false, now, out);
    }

    /// As `rebuild_since`; `follow_pick` moves to the pick when it won the
    /// centre (a shot pulled after it keeps the selection).
    fn rebuild_with(&mut self, before: (BeanCard, CarouselPos), follow_pick: bool, now: Ms, out: &mut Vec<Action>) {
        if self.state != State::Ready {
            return;
        }
        let selected = self.selected().map(|b| b.id.clone());
        self.carousel = Carousel::build(&self.beans, self.pick.as_ref(), self.today().0);
        self.index = match (&self.carousel, selected) {
            (Some(c), _) if follow_pick && c.anchor_from_phone => c.anchor,
            (Some(c), Some(id)) => c.index_of(&id).unwrap_or(c.anchor),
            (Some(c), None) => c.anchor,
            (None, _) => 0,
        };
        let after = self.card();
        if after != before {
            self.last_activity = now;
            // Another bag (a new pick) or a new target: the stopper follows.
            if let Some(g) = self.selected().map(|b| b.target_g) {
                out.push(Action::SetStopperGoal(g.min(255) as u8));
            }
            out.push(Action::Ui(UiCommand::Ready { bean: after.0, pos: after.1, problems: self.shown }));
            if self.manual_armed {
                out.push(Action::Ui(UiCommand::Manual(true)));
            }
            self.hold_shown = None;
            self.show_hold(out);
        }
    }

    /// Move the selection; returns whether it moved.
    fn swipe(&mut self, dir: Direction, out: &mut Vec<Action>) -> bool {
        let Some(c) = &self.carousel else { return false };
        let next = match dir {
            Direction::Next if self.index + 1 < c.len() => self.index + 1,
            Direction::Prev if self.index > 0 => self.index - 1,
            _ => return false, // the view rubber-bands at the ends
        };
        self.index = next;
        let (bean, pos) = self.card();
        let g = bean.target_g;
        out.push(Action::Ui(UiCommand::ShowBean { bean, pos, dir }));
        if self.state == State::Ready {
            out.push(Action::SetStopperGoal(g.min(255) as u8));
        }
        true
    }

    fn selected(&self) -> Option<&Bean> {
        self.carousel.as_ref().and_then(|c| c.beans.get(self.index))
    }

    fn card(&self) -> (BeanCard, CarouselPos) {
        match &self.carousel {
            Some(c) => {
                let (today, tz) = self.today();
                let mut card = c.card(self.index, today, tz);
                card.bag = c.beans.get(self.index).and_then(|b| self.bags.get(&b.id)).cloned();
                (card, c.pos(self.index))
            }
            None => (
                BeanCard {
                    tag: String::new(),
                    name: "No beans yet".into(),
                    origin: "Add a bag on your phone".into(),
                    target_g: self.cfg.default_target_g,
                    bag: None,
                },
                CarouselPos { index: 0, count: 1, anchor: 0 },
            ),
        }
    }

    fn wall_at(&self, at: Ms) -> Option<Unix> {
        self.wall.map(|(m, u, _)| u + (at as i64 - m as i64) / 1000)
    }

    fn today(&self) -> (Option<i64>, i64) {
        match (self.wall, self.wall_at(self.now)) {
            (Some((_, _, tz)), Some(t)) => (Some(local_day(t, tz)), tz),
            _ => (None, 0),
        }
    }

    /// The sleep animation, then deep sleep (installing a ready update).
    /// The sleep animation, then deep sleep. With an update available it
    /// downloads first, behind the held sleep animation (no UI to stall).
    fn go_to_sleep(&mut self, now: Ms, out: &mut Vec<Action>) {
        if self.status.update_ready.is_some() && self.low_battery().is_none() {
            return self.start_download(now, false, out);
        }
        self.state = State::Sleeping { after: AfterSleep::DeepSleep };
        let line = self.sleep_line();
        out.push(Action::Ui(UiCommand::Sleep { line }));
    }

    /// Sleep animation with "Installing x", held on the full drop while the
    /// firmware downloads the update.
    fn start_download(&mut self, now: Ms, wake: bool, out: &mut Vec<Action>) {
        self.state = State::Downloading { wake, since: now };
        let line = self.status.update_ready.clone().map(|version| BottomLine::Installing { version });
        out.push(Action::Ui(UiCommand::Sleep { line }));
        out.push(Action::Ui(UiCommand::SleepWait(true)));
        out.push(Action::DownloadUpdate);
    }

    /// The download ended: play the sleep animation on, then install; failed,
    /// sleep without ("Install now": back to the ready screen).
    fn handle_download_end(&mut self, now: Ms, ok: bool, out: &mut Vec<Action>) {
        let State::Downloading { wake, .. } = self.state else { return };
        if !ok && wake {
            return self.enter_ready(now, out);
        }
        self.state = State::Sleeping { after: if ok { AfterSleep::InstallUpdate { wake } } else { AfterSleep::DeepSleep } };
        out.push(Action::Ui(UiCommand::SleepWait(false)));
    }

    /// The sleep animation's line: low battery first, else the update that
    /// this sleep installs.
    fn sleep_line(&self) -> Option<BottomLine> {
        self.low_battery()
            .map(|p| BottomLine::LowBattery { percent: p })
            .or_else(|| self.status.update_ready.clone().map(|version| BottomLine::Installing { version }))
    }

    fn low_battery(&self) -> Option<u8> {
        // On USB it is charging (or full): nothing to warn about.
        let on_battery = self.power == crate::ui::Power::Battery;
        self.battery.filter(|p| on_battery && *p <= self.cfg.low_battery_percent)
    }

    fn stop_hotspot(&mut self, out: &mut Vec<Action>) {
        if self.hotspot_until.take().is_some() {
            self.hotspot = None;
            out.push(Action::Ui(UiCommand::Hotspot(None)));
            out.push(Action::StopHotspot);
        }
    }

    fn next_id(&mut self) -> ShotId {
        // splitmix64, seeded from the hardware RNG at boot.
        let mut next = || {
            self.rng = self.rng.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let mut z = self.rng;
            z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            z ^ (z >> 31)
        };
        let (a, b) = (next(), next());
        let mut bytes = [0u8; 16];
        bytes[..8].copy_from_slice(&a.to_le_bytes());
        bytes[8..].copy_from_slice(&b.to_le_bytes());
        ShotId::from_random(bytes)
    }
}
