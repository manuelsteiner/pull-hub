//! PULL hub firmware: wiring between the hardware, the hub logic
//! (`pull_core::hub`) and the view (`pull_ui`). Threads: UI (LVGL), reed,
//! BLE, net (Wi-Fi, API, hotspot, OTA), SSE, console; this main loop owns the
//! hub and turns its actions into hardware, network and UI calls.

mod audio;
mod bags;
mod ble;
mod micra;
mod board;
mod console;
mod diag;
mod display;
mod i2c;
mod logs;
mod net;
mod ota;
mod power;
mod powertest;
mod reed;
mod settings;
mod soak;
mod store;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender, TryRecvError};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use esp_idf_svc::eventloop::EspSystemEventLoop;
use esp_idf_svc::hal::peripherals::Peripherals;
use esp_idf_svc::nvs::EspDefaultNvsPartition;
use esp_idf_svc::sys;
use log::{info, warn};
use pull_core::button::Press;
use pull_core::hub::{Action, Hub, HubConfig, Input, StopperStatus, SystemStatus};
use pull_core::tz::TzRule;
use pull_core::reed::{ShotKind, ValveEvent};
use pull_core::ui::{ThemeMode, UiCommand, UiEvent};

use board::Board;
use net::{NetCmd, NetEvent, Shared};
use power::Wake;
use reed::now_ms;
use settings::Settings;

const TICK_MS: u64 = 50;
const PMU_POLL_MS: u64 = 1_000;
/// A battery run sends its table this long after a wake (Wi-Fi is up by then).
const BATTERY_LOG_AFTER_MS: u64 = 20_000;
/// Before sleep, the longest wait for queued shots to reach the server.
const FLUSH_WAIT_MS: u64 = 3_000;
/// Set when the expander's INT pin is wired to GPIO18 (wake on motion).
const MOTION_WIRE: bool = false;

struct App {
    hub: Hub,
    board: Board,
    settings: Settings,
    ui: Sender<UiCommand>,
    valve_tx: Sender<ValveEvent>,
    /// The hub's input channel, for the console's simulated scale samples.
    sim_tx: Sender<Input>,
    ble: Sender<ble::BleCmd>,
    micra: Sender<micra::MicraMsg>,
    net: Sender<NetCmd>,
    shared: Arc<Shared>,
    status: SystemStatus,
    battery: Option<u8>,
    /// USB and the charger, as last sent to the hub.
    power: Option<pull_core::ui::Power>,
    /// Last wall clock (monotonic ms, Unix s), for error times on the Info page.
    wall: Option<(u64, i64)>,
    /// First boot after an update: deadline and what to do once it passed.
    self_test: Option<(u64, String)>,
    wake: Wake,
    /// The RTC was set from the network since boot.
    rtc_synced: bool,
    /// The offset last given to the hub (to notice summer time switching).
    tz_sent: Option<i64>,
    /// BOOT while awake: a short press sleeps, a long one asks to power off (as PWR).
    boot_button: power::BootButton,
    /// EXPERIMENT: sound, and the problems last heard (new ones sound).
    audio: audio::Audio,
    problems_heard: pull_core::ui::Problems,
    /// When the last ShotStopper write was handed to the BLE thread.
    ble_write_at: u64,
}

fn main() {
    sys::link_patches();
    logs::init();

    let wake = power::wake_cause();
    diag::on_boot();
    soak::on_boot();
    power::cpu_scaling();
    if let Some(ms) = power::boot_latency_ms() {
        info!("boot latency: {ms} ms from the wake to the app clock");
    }
    let pending = ota::pending_verify();
    info!("PULL hub {} (wake: {wake:?}{})", ota::version(), if pending { ", new image: self-test" } else { "" });

    let peripherals = Peripherals::take().expect("peripherals");
    let sysloop = EspSystemEventLoop::take().expect("event loop");
    let nvs = EspDefaultNvsPartition::take().expect("nvs partition");
    let mut settings = Settings::open(nvs.clone()).expect("nvs namespace");
    ota::note_rollback(&mut settings);

    let mut board = match Board::init() {
        Ok(b) => b,
        Err(e) => {
            // Without the I2C bus nothing works; keep the console alive for diagnosis.
            warn!("board init failed: {e}");
            if pending {
                ota::rollback();
            }
            let (tx, rx) = channel();
            console::start(tx);
            loop {
                if let Ok(l) = rx.recv() {
                    warn!("board init failed, ignoring '{l}'");
                }
            }
        }
    };

    if power::auto_off_due() {
        auto_off(&mut board, &settings);
    }
    log_ram("board");
    let (ui, ui_events) = display::start(board.is_v2(), board.bus.raw());
    log_ram("display");
    if pending {
        let _ = ui.send(UiCommand::Brightness(0)); // the self-test runs with the screen dark
    }
    let (valve_tx, valve_rx) = channel();
    reed::start(valve_tx.clone(), wake == Wake::Reed);
    let (console_tx, console_rx) = channel();
    console::start(console_tx);
    let (input_tx, input_rx) = channel();
    let sim_tx = input_tx.clone();
    let (ble, micra) = if settings.get_u32(settings::BLE_OFF) == Some(1) {
        warn!("Bluetooth off (console: ble on)");
        std::mem::forget(input_tx); // keeps the hub's input channel open
        (channel().0, channel().0)
    } else {
        // NimBLE starts here, once: esp32-nimble's `BLEDevice::take` is a
        // `static mut` Lazy, so two threads taking it first at once race
        // ("Lazy instance has previously been poisoned").
        esp32_nimble::BLEDevice::take();
        let token = settings.get_str(settings::MICRA_TOKEN).filter(|t| !t.is_empty());
        let micra = micra::start(token, input_tx.clone());
        (ble::start(input_tx), micra)
    };
    log_ram("BLE");
    let (queue, care) = store::open();
    let shared = Arc::new(Shared { queue, care, busy: AtomicBool::new(false), cancel: AtomicBool::new(false) });
    let (net_tx, net_rx) = channel();
    let net = net::start(peripherals.modem, sysloop, nvs, shared.clone(), net_tx);
    log_ram("net");

    let mut seed = [0u8; 8];
    // SAFETY: fills the buffer from the hardware RNG.
    unsafe { sys::esp_fill_random(seed.as_mut_ptr().cast(), seed.len()) };
    let hub = Hub::new(HubConfig::default(), seed);
    let status = SystemStatus { firmware: ota::version().into(), ..Default::default() };
    let self_test = pending.then(|| (now_ms() + ota::SELF_TEST_MS, settings.get_str(ota::AFTER_INSTALL).unwrap_or_else(|| "wake".into())));
    let volume = app_volume(&settings);
    let muted = settings.get_u32(settings::MUTED) == Some(1);
    let audio = audio::Audio::start(board.bus.raw(), if muted { 0 } else { volume });
    let _ = ui.send(UiCommand::Volume { level: volume, muted });
    let _ = ui.send(UiCommand::AutoOff(auto_off_choice(auto_off_minutes(&settings))));
    let _ = ui.send(UiCommand::IdleSleep(idle_sleep_seconds(&settings)));
    let _ = ui.send(UiCommand::Compare(settings.get_u32(settings::COMPARE) != Some(0)));
    let _ = ui.send(UiCommand::ShowCurve(settings.get_u32(settings::CURVE) != Some(0)));
    let mut app = App {
        hub,
        board,
        settings,
        ui,
        valve_tx,
        sim_tx,
        ble,
        micra,
        net,
        shared,
        status,
        battery: None,
        power: None,
        wall: None,
        self_test,
        wake,
        rtc_synced: false,
        tz_sent: None,
        boot_button: power::BootButton::new(),
        audio,
        problems_heard: Default::default(),
        ble_write_at: 0,
    };
    if app.self_test.is_none() {
        app.boot();
    }
    app.run(valve_rx, ui_events, console_rx, input_rx, net_rx);
}

impl App {
    fn input(&mut self, i: Input) {
        if let Input::WallClock { unix, .. } = &i {
            self.wall = Some((now_ms(), *unix));
        }
        let actions = self.hub.handle(now_ms(), i);
        for a in actions {
            self.act(a);
        }
        self.shared.busy.store(self.hub.is_shot_running(), Ordering::SeqCst);
        micra::SHOT_RUNNING.store(self.hub.is_shot_running(), Ordering::Relaxed);
    }

    /// System time (kept through deep sleep) or else the RTC (kept through
    /// power-off); `None` after a cold start with a flat RTC.
    fn clock_at_boot(&self) -> Option<i64> {
        let sys_now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
        if sys_now >= pull_core::regs::pcf85063::VALID_FROM {
            return Some(sys_now);
        }
        match self.board.rtc.read() {
            Ok(Some(t)) => {
                set_system_time(t);
                info!("clock from the RTC: {t}");
                Some(t)
            }
            Ok(None) => {
                warn!("RTC not set; no wall clock until Wi-Fi");
                None
            }
            Err(e) => {
                warn!("RTC read failed: {e}");
                None
            }
        }
    }

    /// Local offset at `unix`: from the stored time zone rule (summer time
    /// included), else the server's fixed offset.
    fn tz_offset(&self, unix: i64) -> i64 {
        let rule = self.settings.get_str(settings::TZ_RULE).and_then(|r| TzRule::parse(&r));
        match rule {
            Some(r) => r.offset_at(unix),
            None => self.settings.get_u32(settings::TZ_OFFSET).map_or(0, |v| i64::from(v as i32)),
        }
    }

    /// Tell the hub the wall clock with the offset that applies now.
    fn send_wall_clock(&mut self, unix: i64) {
        let tz = self.tz_offset(unix);
        self.tz_sent = Some(tz);
        self.input(Input::WallClock { unix, tz_offset_s: tz });
    }

    /// Once a minute: summer time starts or ends without the server.
    fn check_tz(&mut self) {
        let Some((ms, unix)) = self.wall else { return };
        let now = unix + ((now_ms() - ms) / 1000) as i64;
        if self.tz_sent.is_some_and(|t| t != self.tz_offset(now)) {
            info!("time zone: offset now {} s", self.tz_offset(now));
            self.send_wall_clock(now);
        }
    }

    /// The server or SNTP told the time: keep the system clock and the RTC on it.
    fn clock_from_network(&mut self, unix: i64, tz_offset_s: i64) {
        self.settings.set_u32(settings::TZ_OFFSET, tz_offset_s as i32 as u32);
        let sys_now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
        let off = (sys_now - unix).abs() > 2;
        if off {
            set_system_time(unix);
        }
        // Once per boot, and whenever the clock had drifted.
        if off || !self.rtc_synced {
            match self.board.rtc.write(unix) {
                Ok(()) => self.rtc_synced = true,
                Err(e) => warn!("RTC write failed: {e}"),
            }
        }
    }

    fn boot(&mut self) {
        if let Some(unix) = self.clock_at_boot() {
            self.send_wall_clock(unix);
        }
        if let Some(ms) = self.settings.get_u32(settings::LATCH_MS) {
            self.input(Input::LatchMs(ms));
        }
        let bright = self.settings.get_u32(settings::BRIGHTNESS).map_or(pull_core::ui::BRIGHTNESS_DEFAULT, |v| v.min(100) as u8);
        self.input(Input::Brightness(bright));
        if let Some((lat, lon)) = self.settings.get_str(settings::LOCATION).and_then(|s| pull_core::setup::parse_location(&s)) {
            self.input(Input::Location { lat, lon });
        }
        let mode = self.settings.get_u32(settings::THEME).map_or(ThemeMode::Dark, ThemeMode::from_u32);
        self.input(Input::ThemeMode(mode));
        // Beans and bags from the last state, until the server answers.
        for (bean_id, image) in bags::load() {
            self.input(Input::BagImage { bean_id, image: Some(image) });
        }
        if let Some(st) = bags::load_state() {
            self.input(Input::Beans { beans: st.beans(), pick: st.pick() });
        }
        self.poll_pmu();
        self.update_queue_count();
        self.input(Input::Status(self.status.clone()));
        // "Updated to x.y.z" once, on the first wake after an update.
        let updated_to = self.settings.get_str(ota::UPDATED_TO);
        if updated_to.is_some() {
            self.settings.remove(ota::UPDATED_TO);
        }
        if self.settings.get_u32(settings::STAY_AWAKE) == Some(1) {
            info!("stay awake: on (console: awake off)");
            self.input(Input::StayAwake(true));
        }
        self.input(Input::IdleSleep(idle_sleep_seconds(&self.settings)));
        self.input(Input::Compare(self.settings.get_u32(settings::COMPARE) != Some(0)));
        self.input(Input::ShowCurve(self.settings.get_u32(settings::CURVE) != Some(0)));
        self.input(Input::Boot { cause: self.wake.cause(), battery_percent: self.battery, updated_to });
    }

    fn act(&mut self, a: Action) {
        match a {
            Action::Ui(c) => {
                if let Some(s) = audio::for_command(&c, &mut self.problems_heard) {
                    self.audio.play(s);
                }
                display::note(&c);
                let _ = self.ui.send(c);
            }
            Action::SaveShot(r) => {
                info!("shot saved: {} ({} ds)", r.id, r.duration_ds);
                store::with(&self.shared.queue, |q| q.push_shot(r));
                self.update_queue_count();
            }
            Action::SaveCare(c) => {
                info!("care log: {} ({} cycles, {} s)", c.kind.name(), c.cycles, c.duration_s);
                store::with_care(&self.shared.care, |q| q.push_care(c));
            }
            Action::SetShotBean { id, bean_id } => store::with(&self.shared.queue, |q| q.set_bean(&id, bean_id)),
            Action::SetShotYield { id, yield_dg } => store::with(&self.shared.queue, |q| q.set_yield(&id, yield_dg)),
            Action::SetShotCurve { id, curve } => {
                info!("shot curve: {} of {} samples", curve.samples.len(), curve.total);
                store::with(&self.shared.queue, |q| q.set_curve(&id, curve));
            }
            Action::SetStopperGoal(g) => {
                let _ = self.ble.send(ble::BleCmd::SetGoal(g));
            }
            Action::SetStopperManual(on) => {
                info!("manual next shot: {on}");
                let _ = self.ble.send(ble::BleCmd::SetManual(on));
                self.ble_write_at = now_ms();
            }
            Action::Micra(cmd) => {
                info!("Micra: {cmd:?}");
                let _ = self.micra.send(micra::MicraMsg::Cmd(cmd));
            }
            Action::Remote(cmd) => {
                info!("remote: {cmd:?}");
                let _ = self.ble.send(ble::BleCmd::Remote(cmd));
                self.ble_write_at = now_ms();
            }
            Action::StoreLatchMs(ms) => self.settings.set_u32(settings::LATCH_MS, ms),
            Action::StoreBrightness(p) => self.settings.set_u32(settings::BRIGHTNESS, p.into()),
            Action::StoreThemeMode(m) => {
                info!("theme: {} (stored)", m.label());
                self.settings.set_u32(settings::THEME, m.to_u32());
            }
            Action::StartHotspot => {
                let _ = self.net.send(NetCmd::StartHotspot);
            }
            Action::StopHotspot => {
                let _ = self.net.send(NetCmd::StopHotspot);
            }
            Action::DownloadUpdate => {
                let _ = self.net.send(NetCmd::DownloadUpdate);
            }
            Action::PreExtraction(c) => {
                info!("pre-extraction: {c:?}");
                let _ = self.net.send(NetCmd::PreExtraction(c));
            }
            Action::CancelDownload => {
                info!("OTA: download cancelled, the hub is in use");
                self.shared.cancel.store(true, Ordering::SeqCst);
            }
            Action::InstallUpdate { wake } => self.install(if wake { "wake" } else { "sleep" }),
            Action::DeepSleep => self.sleep(),
            Action::PowerOff => {
                info!("power off");
                match &self.board.pmu {
                    Some(p) => {
                        if let Err(e) = p.power_off() {
                            warn!("power off failed: {e}; deep sleep instead");
                            self.sleep();
                        }
                    }
                    None => self.sleep(),
                }
            }
        }
    }

    fn install(&mut self, after: &str) {
        if self.status.update_ready.is_none() {
            return;
        }
        if let Err(e) = ota::install(&mut self.settings, after) {
            warn!("OTA install failed: {e}");
        }
    }

    /// Deep sleep, with the automatic power-off's timer when it is on. (An
    /// update installs before: the hub downloads it behind the sleep
    /// animation and asks for `InstallUpdate`.)
    fn sleep(&mut self) {
        // Bench soak test: this sleep ends a session; the next wakes on a timer.
        if soak::session_due() {
            if soak::battery() {
                let unix = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
                let (mv, percent) = match self.board.pmu.as_ref().map(|p| p.status()) {
                    Some(Ok(s)) => (s.battery_mv, s.percent),
                    _ => (0, None),
                };
                soak::note_battery(unix, mv, percent, (now_ms() / 1000) as u32);
            }
            soak::end_session();
            self.soak_finish();
            if soak::session_due() {
                power::arm_auto_off(false);
                return self.sleep_for(Some(soak::gap_s()));
            }
        }
        let m = auto_off_minutes(&self.settings);
        power::arm_auto_off(m > 0);
        self.sleep_for((m > 0).then(|| m * 60));
    }

    /// After the soak test's last session (once): the theme back, the report
    /// into the log and the log to the server.
    fn soak_finish(&mut self) {
        let Some(theme) = soak::take_finish() else { return };
        self.settings.set_u32(settings::THEME, theme);
        self.input(Input::ThemeMode(ThemeMode::from_u32(theme)));
        for line in soak::report().lines() {
            info!("{line}");
        }
        let _ = self.net.send(NetCmd::SendLogs("soak".into()));
    }

    /// One step of the soak test's session.
    fn soak_step(&mut self, step: soak::Step) {
        match step {
            soak::Step::Drag { x1, y1, x2, y2, steps } => display::drag_line(x1, y1, x2, y2, steps),
            soak::Step::Shot(secs) => self.sim_valve(secs),
            // The last session stays awake to send the report (the idle
            // timeout sleeps afterwards); the others sleep like BOOT.
            soak::Step::End if soak::last_session() => {
                soak::end_session();
                self.soak_finish();
            }
            soak::Step::End => self.input(Input::SleepButton),
        }
    }

    /// Bench: one change of the awake test (powertest.rs, AWAKE_STEPS).
    fn awake_step(&mut self, k: u32) {
        info!("powertest awake step {k}: {}", powertest::AWAKE_STEPS.get(k as usize).unwrap_or(&"?"));
        self.input(Input::StayAwake(true));
        let cpu = |max: i32, min: i32| {
            let c = sys::esp_pm_config_t { max_freq_mhz: max, min_freq_mhz: min, light_sleep_enable: false };
            // SAFETY: plain ESP-IDF call with a valid config that outlives it.
            let rc = unsafe { sys::esp_pm_configure((&c as *const sys::esp_pm_config_t).cast()) };
            info!("CPU {max}/{min} MHz: {rc}");
        };
        match k {
            1 => self.audio.set_volume(0),
            2 => self.input(Input::ThemeMode(ThemeMode::Light)),
            3 => cpu(80, 80),
            _ => {}
        }
    }

    fn sleep_for(&mut self, timer_s: Option<u32>) {
        // Give a BLE write sent just now (disarming a manual shot) time to go out.
        let since = now_ms().saturating_sub(self.ble_write_at);
        if since < 500 {
            thread::sleep(Duration::from_millis(500 - since));
        }
        self.flush_queue();
        self.board.prepare_sleep(MOTION_WIRE);
        thread::sleep(Duration::from_millis(50)); // let the log drain
        power::deep_sleep_for(MOTION_WIRE, timer_s);
    }

    /// Before sleep: a shot still waiting to go up gets up to
    /// [`FLUSH_WAIT_MS`] to reach the server (the net thread uploads it), so
    /// it is there now, not on the next wake. Only with Wi-Fi up and an
    /// upload due (not while backing off after a failure); the queue is in
    /// flash either way, nothing is lost by sleeping.
    fn flush_queue(&mut self) {
        let due = |q: &store::SharedQueue| q.lock().map(|q| q.next(now_ms()).is_some()).unwrap_or(false);
        if !ota::WIFI_OK.load(Ordering::SeqCst) || !due(&self.shared.queue) {
            return;
        }
        let until = now_ms() + FLUSH_WAIT_MS;
        while now_ms() < until && due(&self.shared.queue) {
            thread::sleep(Duration::from_millis(100));
        }
        let left = self.shared.queue.lock().map(|q| q.len()).unwrap_or(0);
        info!("sleep: queue {}", if left == 0 { "sent".to_string() } else { format!("{left} left for the next wake") });
    }

    fn update_queue_count(&mut self) {
        let n = self.shared.queue.lock().map(|q| q.queued_shots()).unwrap_or(0);
        if n != self.status.queued_shots {
            self.status.queued_shots = n;
            self.input(Input::Status(self.status.clone()));
        }
    }

    fn net_event(&mut self, e: NetEvent) {
        match e {
            NetEvent::Input(i) => {
                if let Input::WallClock { unix, tz_offset_s } = i {
                    self.clock_from_network(unix, tz_offset_s);
                    // The rule, if the server sent one, beats its fixed offset.
                    self.send_wall_clock(unix);
                    return;
                }
                let synced = matches!(i, Input::Synced(_));
                self.input(i);
                if synced {
                    self.update_queue_count();
                }
                return;
            }
            NetEvent::Wifi { ssid, rssi, ip } => {
                self.status.wifi = ssid.map(|s| (s, rssi));
                self.status.address = ip;
            }
            NetEvent::Server { host, error } => {
                self.status.server_host = host;
                let unix = self.wall.map(|(ms, u)| u + ((now_ms() - ms) / 1000) as i64).unwrap_or(0);
                self.status.server_error = error.map(|e| (e, unix));
            }
            NetEvent::SntpSynced => {
                // The system clock is right now; tell the hub (with the last known offset) and the RTC.
                let unix = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
                let tz = self.settings.get_u32(settings::TZ_OFFSET).map_or(0, |v| i64::from(v as i32));
                self.clock_from_network(unix, tz);
                self.send_wall_clock(unix);
                return;
            }
            NetEvent::MicraToken(t) => {
                // Kept in NVS (works without the server after a restart); never logged.
                let stored = self.settings.get_str(settings::MICRA_TOKEN).filter(|s| !s.is_empty());
                if stored != t {
                    match &t {
                        Some(v) => self.settings.set_str(settings::MICRA_TOKEN, v),
                        None => self.settings.remove(settings::MICRA_TOKEN),
                    }
                    let _ = self.micra.send(micra::MicraMsg::Token(t));
                }
                return;
            }
            NetEvent::TimeZone(rule) => {
                if self.settings.get_str(settings::TZ_RULE).unwrap_or_default() != rule {
                    if !rule.is_empty() && TzRule::parse(&rule).is_none() {
                        warn!("time zone rule from the server not understood: {rule:?}");
                    }
                    info!("time zone rule: {rule:?}");
                    self.settings.set_str(settings::TZ_RULE, &rule);
                }
            }
            NetEvent::UpdateDownloaded(ok) => {
                self.input(Input::UpdateDownloaded(ok));
                return;
            }
            NetEvent::UpdateAvailable(v) => {
                info!("OTA: {v} available (downloads and installs at the next sleep)");
                self.status.update_ready = Some(v);
            }
        }
        self.update_queue_count();
        self.input(Input::Status(self.status.clone()));
    }

    fn poll_pmu(&mut self) {
        let Some(pmu) = &self.board.pmu else { return };
        match pmu.status() {
            Ok(s) => {
                if s.percent != self.battery {
                    self.battery = s.percent;
                    if let Some(p) = s.percent {
                        self.input(Input::Battery(p));
                    }
                }
                use pull_core::regs::axp2101::Charge;
                use pull_core::ui::Power;
                let power = match (s.vbus, s.charge) {
                    (false, _) => Power::Battery,
                    (true, Charge::Charging) => Power::Charging,
                    (true, _) => Power::Charged,
                };
                if self.power != Some(power) {
                    self.power = Some(power);
                    self.input(Input::Power(power));
                }
                net::set_battery(s.percent, Some(power));
            }
            Err(e) => warn!("PMU status: {e}"),
        }
        match self.board.pmu.as_ref().map(|p| p.events()) {
            Some(Ok(ev)) => {
                if ev.long_press {
                    info!("PWR long press");
                    self.input(Input::PowerLongPress);
                } else if ev.short_press {
                    // Like a phone's side button: a short press sleeps (as BOOT).
                    // Waking with PWR needs the expander INT wire (GPIO18).
                    info!("PWR short press");
                    self.input(Input::SleepButton);
                }
                if ev.vbus_in || ev.vbus_out || ev.charge_done {
                    info!("PMU events: {ev:?}");
                }
            }
            Some(Err(e)) => warn!("PMU events: {e}"),
            None => {}
        }
    }

    /// First boot after an update: wait for display, Wi-Fi and BLE.
    fn check_self_test(&mut self) {
        let Some((deadline, after)) = self.self_test.clone() else { return };
        if ota::self_test_passed() {
            ota::mark_valid(&mut self.settings);
            self.settings.set_str(ota::UPDATED_TO, ota::version());
            self.settings.remove(ota::AFTER_INSTALL);
            self.self_test = None;
            if after == "sleep" {
                info!("self-test passed, back to sleep");
                self.sleep();
            }
            self.boot(); // restores the stored brightness
        } else if now_ms() >= deadline {
            ota::rollback();
        }
    }

    fn run(&mut self, valve_rx: Receiver<ValveEvent>, ui_events: Receiver<UiEvent>, console_rx: Receiver<String>, inputs: Receiver<Input>, net: Receiver<NetEvent>) {
        let mut next_tick = now_ms();
        let mut next_pmu = now_ms() + PMU_POLL_MS;
        let mut next_tz = now_ms() + 60_000;
        let mut diag_checked = false;
        let mut powertest_checked = false;
        let soak_start = now_ms();
        let mut soak_steps = if soak::session_due() { soak::session() } else { Vec::new() };
        if !soak_steps.is_empty() {
            info!("soak: session with {} steps", soak_steps.len());
        }
        self.soak_finish(); // a run that ended in a sleep: report it now
        // A battery run: the table so far to the server, once Wi-Fi is up.
        let mut battery_log_at = soak::battery().then(|| now_ms() + BATTERY_LOG_AFTER_MS);
        let mut awake_step_until = None;
        loop {
            if !powertest_checked && now_ms() > powertest::AWAKE_MS.min(powertest::AWAKE_SETTLE_MS) {
                powertest_checked = true;
                match powertest::next(&mut self.settings, self.wake == Wake::PowerOn) {
                    Some((powertest::Mode::Sleep, k)) => {
                        powertest::apply(&mut self.board, k);
                        self.sleep_for(Some(powertest::SLEEP_S));
                    }
                    Some((powertest::Mode::Awake, k)) => {
                        self.awake_step(k);
                        awake_step_until = Some(now_ms() + powertest::AWAKE_HOLD_MS);
                    }
                    None => {}
                }
            }
            if awake_step_until.is_some_and(|t| now_ms() > t) {
                self.sleep_for(Some(3));
            }
            if battery_log_at.is_some_and(|t| now_ms() >= t) {
                battery_log_at = None;
                for line in soak::report().lines() {
                    info!("{line}");
                }
                let _ = self.net.send(NetCmd::SendLogs("battery".into()));
            }
            while soak_steps.first().is_some_and(|(at, _)| now_ms() >= soak_start + at) {
                let (_, step) = soak_steps.remove(0);
                self.soak_step(step);
            }
            if !diag_checked && now_ms() > 5_000 {
                diag_checked = true;
                if diag::take_cycle() {
                    self.sleep_for(Some(3));
                }
            }
            self.check_self_test();
            while let Ok(e) = valve_rx.try_recv() {
                info!("valve: {e:?}");
                self.input(Input::Valve(e));
            }
            loop {
                match ui_events.try_recv() {
                    // A touch during the dark self-test after an update: come
                    // up when it passes instead of going back to sleep.
                    Ok(UiEvent::Touched) if matches!(&self.self_test, Some((_, after)) if after == "sleep") => {
                        info!("touched during the self-test: waking up after it");
                        if let Some((_, after)) = &mut self.self_test {
                            *after = "wake".into();
                        }
                    }
                    Ok(e) => {
                        if let Some(s) = audio::for_event(&e) {
                            self.audio.play(s);
                        }
                        self.sound_setting(&e);
                        if let UiEvent::AutoOffSet(m) = e {
                            info!("automatic power off: {}", if m == 0 { "never".to_string() } else { format!("after {m} min asleep") });
                            self.settings.set_u32(settings::AUTO_OFF, u32::from(m));
                        }
                        if let UiEvent::CompareSet(on) = e {
                            info!("compare with the last shot: {}", if on { "on" } else { "off" });
                            self.settings.set_u32(settings::COMPARE, u32::from(on));
                        }
                        if let UiEvent::ShowCurveSet(on) = e {
                            info!("pull curve: {}", if on { "on" } else { "off" });
                            self.settings.set_u32(settings::CURVE, u32::from(on));
                        }
                        if let UiEvent::IdleSleepSet(s) = e {
                            info!("automatic sleep: {}", if s == 0 { "never".to_string() } else { format!("after {s} s idle") });
                            self.settings.set_u32(settings::IDLE_SLEEP, u32::from(s));
                        }
                        self.input(Input::Ui(e));
                    }
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => panic!("UI thread ended"),
                }
            }
            while let Ok(i) = inputs.try_recv() {
                self.input(i);
            }
            while let Ok(e) = net.try_recv() {
                self.net_event(e);
            }
            while let Ok(line) = console_rx.try_recv() {
                self.console(&line);
            }
            let t = now_ms();
            if t >= next_tick {
                next_tick = t + TICK_MS;
                self.input(Input::Tick);
            }
            if t >= next_pmu {
                next_pmu = t + PMU_POLL_MS;
                self.poll_pmu();
            }
            match self.boot_button.poll(t) {
                Some(Press::Short) => {
                    info!("BOOT short press: sleep");
                    self.input(Input::SleepButton);
                }
                Some(Press::Long) => {
                    info!("BOOT long press");
                    self.input(Input::PowerLongPress);
                }
                None => {}
            }
            if t >= next_tz {
                next_tz = t + 60_000;
                self.check_tz();
            }
            thread::sleep(Duration::from_millis(10));
        }
    }

    /// EXPERIMENT: the system center's volume slider and mute button. The
    /// slider's release plays the done sound as a preview (so does unmuting).
    fn sound_setting(&mut self, e: &UiEvent) {
        let (level, muted) = match *e {
            UiEvent::VolumeSet(v) => (v, false),
            UiEvent::MuteSet(m) => (app_volume(&self.settings), m),
            _ => return,
        };
        info!("sound: volume {level}{}", if muted { ", muted" } else { "" });
        self.settings.set_u32(settings::VOLUME, u32::from(level));
        self.settings.set_u32(settings::MUTED, u32::from(muted));
        if matches!(e, UiEvent::VolumeSet(_)) {
            // Moving the slider unmutes, as on a phone.
            let _ = self.ui.send(UiCommand::Volume { level, muted: false });
        }
        self.audio.set_volume(if muted { 0 } else { level });
        if !muted {
            self.audio.play(audio::Sound::Success);
        }
    }

    fn console(&mut self, line: &str) {
        let words: Vec<&str> = line.split_whitespace().collect();
        match words.as_slice() {
            ["help"] => println!("{}", console::HELP),
            ["status"] => println!("state {}, battery {:?}\n{:#?}", self.hub.state_name(), self.battery, self.status),
            ["scan"] => {
                for a in self.board.bus.scan() {
                    println!("0x{a:02X} {}", pull_core::board::device_name(a).unwrap_or("unknown"));
                }
            }
            ["touch", "regs"] => {
                let _ = powertest::touch_low_power(&mut self.board, 3, None);
                println!("{}", powertest::touch_regs(&self.board));
            }
            ["touch", "standby"] => println!("{:?}", powertest::touch_standby(&mut self.board)),
            ["touchlp", win, freq] => match (win.parse(), freq.parse()) {
                (Ok(w), Ok(f)) => println!("{:?}", powertest::touch_low_power(&mut self.board, w, Some(f))),
                _ => println!("touchlp <win 0-3> <freq 1-255>"),
            },
            ["pmu", "regs"] => println!("{}", powertest::pmu_regs(&self.board)),
            ["powertest", "awake"] => {
                powertest::arm(&mut self.settings, powertest::Mode::Awake);
                println!("powertest awake: runs from the next power-on ({} steps, {} s each)", powertest::AWAKE_STEPS.len(), (powertest::AWAKE_SETTLE_MS + powertest::AWAKE_HOLD_MS) / 1000 + 4);
            }
            ["powertest"] => {
                powertest::arm(&mut self.settings, powertest::Mode::Sleep);
                println!("powertest: runs from the next power-on ({} steps, {} s awake + {} s asleep each)", powertest::STEPS.len(), powertest::AWAKE_MS / 1000, powertest::SLEEP_S);
            }
            ["pmu"] => match self.board.pmu.as_ref().map(|p| p.status()) {
                Some(Ok(s)) => println!("battery {} mV, {:?} %, VBUS {}, {:?}", s.battery_mv, s.percent, s.vbus, s.charge),
                Some(Err(e)) => println!("PMU error: {e}"),
                None => println!("no PMU"),
            },
            ["exio"] => match self.board.expander.read_inputs() {
                Ok(v) => println!("expander inputs {v:08b} (bit5 AXP_IRQ, bit6 QMI_INT1, bit4 PWR)"),
                Err(e) => println!("expander error: {e}"),
            },
            ["bright", n] => match n.parse::<u8>() {
                Ok(v) if v <= 100 => self.input(Input::Brightness(v)),
                _ => println!("bright <10-100> (percent, not stored)"),
            },
            ["imu-off"] => println!("{:?}", self.board.imu.power_down()),
            ["wom"] => println!("{:?}", self.board.imu.wake_on_motion(48)),
            ["sleep"] => self.sleep(),
            ["sleep", s] if s.parse::<u32>().is_ok() => self.sleep_for(s.parse().ok()),
            ["sleep", "motion"] => {
                self.board.prepare_sleep(true);
                power::deep_sleep(true);
            }
            ["off"] => self.act(Action::PowerOff),
            // Test for the PMU's hard reset: the main loop stops (so PWR's
            // 1.5 s press goes unanswered); hold PWR 6 s.
            ["hang"] => {
                println!("main loop stopped: hold PWR 6 s for the PMU's hard reset");
                loop {
                    thread::sleep(Duration::from_secs(1));
                }
            }
            ["sim", "shot", s] => self.sim_valve(s.parse().unwrap_or(25)),
            ["sim", "flush"] => self.sim_valve(3),
            // Bench without a ShotStopper: offer hold to start (the start
            // then gets no answer, as with Bluetooth off).
            ["cpu", m @ ("80" | "160" | "240")] => {
                power::cpu_min(m.parse().unwrap_or(80));
                println!("CPU clock at least {m} MHz");
            }
            ["uislow", rest @ ..] => {
                let n: u32 = rest.first().and_then(|n| n.parse().ok()).unwrap_or(20);
                pull_ui::SLOW_LOG.store(n, Ordering::Relaxed);
                println!("logging the next {n} frames of 25 ms or more");
            }
            ["sim", "remote"] => {
                self.input(Input::StopperLink { connected: true, scale: true });
                self.input(Input::StopperRemote { available: true });
            }
            ["sim", "stopper", n] => match n.parse::<u8>().ok().and_then(StopperStatus::from_raw) {
                Some(st) => self.input(Input::Stopper(st)),
                None => println!("sim stopper <0-4>"),
            },
            // The same events the screen sends: the hub decides, then writes FF17.
            ["remote", what] => {
                use pull_core::ui::{CleanProgram, UiEvent};
                let e = match *what {
                    "shot" => Some(UiEvent::HoldStart),
                    "stop" => Some(UiEvent::HoldStop),
                    "flush" => Some(UiEvent::CleanStart(CleanProgram::Flush)),
                    "backflush" => Some(UiEvent::CleanStart(CleanProgram::Backflush)),
                    "detergent" => Some(UiEvent::CleanStart(CleanProgram::DetergentBackflush)),
                    _ => None,
                };
                match e {
                    Some(e) => self.input(Input::Ui(e)),
                    None => println!("remote <shot|stop|flush|backflush|detergent>"),
                }
            }
            ["wifi"] => println!("wifi {:?}, address {:?}, server '{}' error {:?}", self.status.wifi, self.status.address, self.status.server_host, self.status.server_error),
            ["queue"] => {
                let q = self.shared.queue.lock().map(|q| (q.len(), q.queued_shots())).unwrap_or((0, 0));
                println!("queue: {} operation(s), {} shot(s) not uploaded", q.0, q.1);
            }
            ["ble"] => println!("{}", self.hub.system_info().rows.iter().filter(|r| r.label == "Stopper" || r.label == "Scale").map(|r| format!("{}: {}", r.label, r.value)).collect::<Vec<_>>().join(", ")),
            ["ble", v @ ("on" | "off")] => {
                self.settings.set_u32(settings::BLE_OFF, u32::from(*v == "off"));
                println!("Bluetooth {v} from the next wake (stored)");
            }
            ["updates", url] if url.starts_with("http://") || url.starts_with("https://") => {
                self.settings.set_str(net::KEY_UPDATES, url.trim_end_matches('/'));
                println!("update host {url} from the next wake (stored)");
            }
            ["clock"] => self.clock(),
            ["crash"] => panic!("console crash test"),
            ["stack"] => {
                match diag::ui_stack_free() {
                    Some(b) => println!("UI thread: {b} of {} KB stack never used", display::UI_STACK / 1024),
                    None => println!("UI thread: not started"),
                }
                let others: Vec<String> =
                    diag::STACK_TASKS.iter().zip(diag::task_stacks()).filter_map(|(n, f)| f.map(|f| format!("{n} {f}"))).collect();
                println!("never used (B): {}", others.join(", "));
            }
            // SAFETY: plain ESP-IDF call.
            ["boot"] => println!(
                "boot: wake {:?}, reset reason {}, up {} ms, wake-to-app {} ms (timer wakes); {}",
                self.wake,
                unsafe { sys::esp_reset_reason() },
                now_ms(),
                power::LAST_LATENCY_MS.load(std::sync::atomic::Ordering::Relaxed),
                diag::report()
            ),
            ["soak"] | ["soak", "report"] => println!("{}", soak::report()),
            ["soak", "battery"] => {
                // SAFETY: plain ESP-IDF call.
                let seed = unsafe { sys::esp_random() };
                let theme = self.settings.get_u32(settings::THEME).unwrap_or(0);
                soak::start_battery(seed, theme);
                println!("soak: battery run, 2-3 sessions a day until the battery is empty; no ShotStopper, no Micra; unplug USB now");
                self.sleep_for(Some(2));
            }
            ["soak", "stop"] => {
                soak::stop();
                println!("{}", soak::report());
            }
            ["soak", days] => match days.parse::<u32>() {
                Ok(d) if d > 0 => {
                    // SAFETY: plain ESP-IDF call.
                    let seed = unsafe { sys::esp_random() };
                    let theme = self.settings.get_u32(settings::THEME).unwrap_or(0);
                    soak::start(d, seed, theme);
                    println!("soak: {} sessions ({d} day(s)), seed {seed}; ask with 'soak report' (no USB needed)", d * soak::SESSIONS_PER_DAY);
                    self.sleep_for(Some(2));
                }
                _ => println!("soak <days> | soak report | soak stop"),
            },
            ["autocycle", "stop"] => {
                diag::stop();
                println!("{}", diag::report());
            }
            ["autocycle", n] => match n.parse() {
                Ok(n) => {
                    diag::start(n);
                    println!("autocycle: {n} cycles (no USB needed); ask with 'boot'");
                    // This boot's check (5 s after the wake) has passed: take the
                    // first cycle now, or it would wait for the next wake.
                    if diag::take_cycle() {
                        self.sleep_for(Some(3));
                    }
                }
                Err(_) => println!("autocycle <n> | autocycle stop"),
            },
            ["audio"] => println!("audio: {}", self.audio.status),
            ["sound", name] => match audio::Sound::from_name(name) {
                Some(s) => self.audio.play(s),
                None => println!("sounds: {}", audio::Sound::ALL.map(audio::Sound::name).join(" ")),
            },
            ["vol", n] => match n.parse::<u8>() {
                Ok(v) if v <= 100 => {
                    self.sound_setting(&UiEvent::VolumeSet(v));
                    println!("volume {v} (stored)");
                }
                _ => println!("vol <0-100>"),
            },
            // Bench: any number of minutes (the Settings page offers 0/10/30/60).
            ["autooff", m] if m.parse::<u32>().is_ok() => {
                let m: u32 = m.parse().unwrap_or(0);
                self.settings.set_u32(settings::AUTO_OFF, m);
                let _ = self.ui.send(UiCommand::AutoOff(auto_off_choice(m)));
                println!("automatic power off after {m} min asleep (0 = never, stored)");
            }
            ["awake", v @ ("on" | "off")] => {
                let on = *v == "on";
                self.settings.set_u32(settings::STAY_AWAKE, u32::from(on));
                self.input(Input::StayAwake(on));
                println!("stay awake {v} (stored)");
            }
            ["touches", n] => pull_ui::platform::LOG_TOUCHES.store(n.parse().unwrap_or(20), std::sync::atomic::Ordering::Relaxed),
            ["inval", n] => pull_ui::platform::LOG_INVALIDATED.store(n.parse().unwrap_or(20), std::sync::atomic::Ordering::Relaxed),
            ["swipe", x1, x2, y, steps] => match (x1.parse(), x2.parse(), y.parse(), steps.parse()) {
                (Ok(x1), Ok(x2), Ok(y), Ok(n)) => display::drag_line(x1, y, x2, y, n),
                _ => println!("swipe <x1> <x2> <y> <steps>"),
            },
            ["drag", x, y1, y2, steps] => match (x.parse(), y1.parse(), y2.parse(), steps.parse()) {
                (Ok(x), Ok(y1), Ok(y2), Ok(n)) => display::drag(x, y1, y2, n),
                _ => println!("drag <x> <y1> <y2> <steps>"),
            },
            ["theme", t] => match *t {
                "dark" => self.input(Input::ThemeMode(ThemeMode::Dark)),
                "light" => self.input(Input::ThemeMode(ThemeMode::Light)),
                "auto" => self.input(Input::ThemeMode(ThemeMode::Auto)),
                _ => println!("theme <dark|light|auto> (not stored)"),
            },
            ["location", l] => match pull_core::setup::parse_location(l) {
                Some((lat, lon)) => {
                    self.settings.set_str(settings::LOCATION, &format!("{lat},{lon}"));
                    self.input(Input::Location { lat, lon });
                }
                None => println!("location <lat,lon> e.g. location 48.2082,16.3738"),
            },
            ["ota"] => {
                let pending = ota::pending_verify();
                let blocked = ota::blocked(&self.settings);
                let blocked = blocked.map(pull_core::update::version_of);
                println!("running {} (pending verify: {pending}), update ready: {:?}, blocked: {blocked:?}", ota::version(), self.status.update_ready);
            }
            _ => println!("unknown command '{line}' (try help)"),
        }
    }

    fn clock(&self) {
        let sys_now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
        println!("system {sys_now}, RTC {:?}, hub wall clock known: {}", self.board.rtc.read(), self.wall.is_some());
    }

    /// Fake a valve opening for `secs` (no machine needed).
    fn sim_valve(&mut self, secs: u64) {
        let tx = self.valve_tx.clone();
        let samples = self.sim_tx.clone();
        thread::spawn(move || {
            let at = now_ms();
            let _ = tx.send(ValveEvent::Opened { at });
            // A made-up scale (FF1A) every 0.1 s, so the done screen has a
            // curve; a ShotStopper's own samples would mix in, if one is near.
            for (seq, t, w) in pull_core::curve::sample_shot((secs * 10) as u16) {
                let due = at + u64::from(t) * 100;
                if let Some(wait) = due.checked_sub(now_ms()) {
                    thread::sleep(Duration::from_millis(wait));
                }
                let _ = samples.send(Input::StopperSample { seq, t, w });
            }
            if let Some(wait) = (at + secs * 1000).checked_sub(now_ms()) {
                thread::sleep(Duration::from_millis(wait));
            }
            let end = now_ms();
            let kind = if end - at < 8_000 { ShotKind::Flush } else { ShotKind::Shot };
            let _ = tx.send(ValveEvent::Closed { opened_at: at, at: end, kind });
        });
    }
}

fn set_system_time(unix: i64) {
    let tv = sys::timeval { tv_sec: unix as _, tv_usec: 0 };
    // SAFETY: plain libc call with a valid timeval; no timezone argument.
    unsafe { sys::settimeofday(&tv, core::ptr::null()) };
}

/// Free internal RAM (stacks, FreeRTOS objects, DMA, the radios) and its
/// largest block; PSRAM for comparison.
pub fn log_ram(after: &str) {
    let internal = sys::MALLOC_CAP_INTERNAL | sys::MALLOC_CAP_8BIT;
    // SAFETY: read-only heap statistics.
    let (free, block, psram) = unsafe {
        (
            sys::heap_caps_get_free_size(internal),
            sys::heap_caps_get_largest_free_block(internal),
            sys::heap_caps_get_free_size(sys::MALLOC_CAP_SPIRAM),
        )
    };
    info!("RAM after {after}: internal {} KB free (largest {} KB), PSRAM {} KB free", free / 1024, block / 1024, psram / 1024);
}

/// EXPERIMENT: the stored sound volume (default 50: quiet, a kitchen early).
/// Seconds idle before the ready screen sleeps (0 = never).
fn idle_sleep_seconds(settings: &Settings) -> u16 {
    use pull_core::ui::{choice, IDLE_SLEEP_CHOICES, IDLE_SLEEP_DEFAULT};
    settings.get_u32(settings::IDLE_SLEEP).map_or(IDLE_SLEEP_DEFAULT, |v| choice(&IDLE_SLEEP_CHOICES, v, IDLE_SLEEP_DEFAULT))
}

/// A stored power-off value as one of the Settings page's choices.
fn auto_off_choice(minutes: u32) -> u16 {
    use pull_core::ui::{choice, AUTO_OFF_CHOICES, AUTO_OFF_DEFAULT};
    choice(&AUTO_OFF_CHOICES, minutes, AUTO_OFF_DEFAULT)
}

/// Minutes asleep before the automatic power-off (0 = never).
fn auto_off_minutes(settings: &Settings) -> u32 {
    settings.get_u32(settings::AUTO_OFF).unwrap_or(u32::from(pull_core::ui::AUTO_OFF_DEFAULT))
}

/// The automatic power-off's timer ran out: switch off through the PMU, so
/// only PWR starts the hub again, on USB too (a hub that should stay
/// wakeable by the paddle has the setting at Never). Still running after
/// the switch-off (the PMU did not take it): asleep again.
fn auto_off(board: &mut Board, settings: &Settings) -> ! {
    if let Some(p) = &board.pmu {
        info!("automatic power off");
        thread::sleep(Duration::from_millis(50)); // let the log drain
        match p.power_off() {
            Ok(()) => thread::sleep(Duration::from_secs(2)),
            Err(e) => warn!("automatic power off failed: {e}"),
        }
    }
    let m = auto_off_minutes(settings);
    warn!("automatic power off did not happen: asleep again");
    board.prepare_sleep(MOTION_WIRE);
    power::arm_auto_off(m > 0);
    power::deep_sleep_for(MOTION_WIRE, (m > 0).then(|| m * 60));
}

fn app_volume(settings: &Settings) -> u8 {
    settings.get_u32(settings::VOLUME).map_or(50, |v| v.min(100) as u8)
}
