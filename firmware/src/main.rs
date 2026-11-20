//! PULL hub firmware: wiring between the hardware, the hub logic
//! (`pull_core::hub`) and the view (`pull_ui`). See README for the console.

mod ble;
mod board;
mod console;
mod display;
mod i2c;
mod power;
mod reed;
mod settings;

use std::sync::mpsc::{channel, Receiver, Sender, TryRecvError};
use std::thread;
use std::time::Duration;

use esp_idf_svc::nvs::EspDefaultNvsPartition;
use esp_idf_svc::sys;
use log::{info, warn};
use pull_core::hub::{Action, Hub, HubConfig, Input, StopperStatus, SystemStatus};
use pull_core::reed::{ShotKind, ValveEvent};
use pull_core::ui::{UiCommand, UiEvent};

use board::Board;
use power::Wake;
use reed::now_ms;
use settings::Settings;

const TICK_MS: u64 = 50;
const PMU_POLL_MS: u64 = 1_000;
/// Set when the expander's INT pin is wired to GPIO18 (wake on motion).
const MOTION_WIRE: bool = false;

struct App {
    hub: Hub,
    board: Board,
    settings: Settings,
    ui: Sender<UiCommand>,
    valve_tx: Sender<ValveEvent>,
    ble: Sender<ble::BleCmd>,
    status: SystemStatus,
    battery: Option<u8>,
}

fn main() {
    sys::link_patches();
    esp_idf_svc::log::EspLogger::initialize_default();

    let wake = power::wake_cause();
    info!("PULL hub {} (wake: {wake:?})", env!("CARGO_PKG_VERSION"));

    let nvs = EspDefaultNvsPartition::take().expect("nvs partition");
    let settings = Settings::open(nvs.clone()).expect("nvs namespace");

    let board = match Board::init() {
        Ok(b) => b,
        Err(e) => {
            // Without the I2C bus nothing works; keep the console alive for diagnosis.
            warn!("board init failed: {e}");
            let (tx, rx) = channel();
            console::start(tx);
            loop {
                if let Ok(l) = rx.recv() {
                    warn!("board init failed, ignoring '{l}'");
                }
            }
        }
    };

    let (ui, ui_events) = display::start(board.is_v2(), board.bus.raw());
    let (valve_tx, valve_rx) = channel();
    reed::start(valve_tx.clone(), wake == Wake::Reed);
    let (console_tx, console_rx) = channel();
    console::start(console_tx);
    let (input_tx, input_rx) = channel();
    let ble = ble::start(input_tx.clone());

    let mut seed = [0u8; 8];
    // SAFETY: fills the buffer from the hardware RNG.
    unsafe { sys::esp_fill_random(seed.as_mut_ptr().cast(), seed.len()) };
    let hub = Hub::new(HubConfig::default(), seed);
    let status = SystemStatus { firmware: env!("CARGO_PKG_VERSION").into(), server_host: String::new(), ..Default::default() };
    let mut app = App { hub, board, settings, ui, valve_tx, ble, status, battery: None };
    app.boot(wake);
    app.run(valve_rx, ui_events, console_rx, input_rx);
}

impl App {
    fn input(&mut self, i: Input) {
        let actions = self.hub.handle(now_ms(), i);
        for a in actions {
            self.act(a);
        }
    }

    fn boot(&mut self, wake: Wake) {
        if let Some(ms) = self.settings.get_u32(settings::LATCH_MS) {
            self.input(Input::LatchMs(ms));
        }
        self.poll_pmu();
        self.input(Input::Status(self.status.clone()));
        self.input(Input::Boot { cause: wake.cause(), battery_percent: self.battery, updated_to: None });
    }

    fn act(&mut self, a: Action) {
        match a {
            Action::Ui(c) => {
                let _ = self.ui.send(c);
            }
            Action::StoreLatchMs(ms) => self.settings.set_u32(settings::LATCH_MS, ms),
            Action::SetStopperGoal(g) => {
                let _ = self.ble.send(ble::BleCmd::SetGoal(g));
            }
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
            // Filled in by the BLE, network and OTA parts.
            other => info!("action (not wired yet): {other:?}"),
        }
    }

    fn sleep(&mut self) {
        self.board.prepare_sleep(MOTION_WIRE);
        thread::sleep(Duration::from_millis(50)); // let the log drain
        power::deep_sleep(MOTION_WIRE);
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
            }
            Err(e) => warn!("PMU status: {e}"),
        }
        match self.board.pmu.as_ref().map(|p| p.events()) {
            Some(Ok(ev)) => {
                if ev.long_press {
                    info!("PWR long press");
                    self.input(Input::PowerLongPress);
                }
                if ev.vbus_in || ev.vbus_out || ev.charge_done {
                    info!("PMU events: {ev:?}");
                }
            }
            Some(Err(e)) => warn!("PMU events: {e}"),
            None => {}
        }
    }

    fn run(&mut self, valve_rx: Receiver<ValveEvent>, ui_events: Receiver<UiEvent>, console_rx: Receiver<String>, inputs: Receiver<Input>) {
        let mut next_tick = now_ms();
        let mut next_pmu = now_ms() + PMU_POLL_MS;
        loop {
            while let Ok(e) = valve_rx.try_recv() {
                info!("valve: {e:?}");
                self.input(Input::Valve(e));
            }
            loop {
                match ui_events.try_recv() {
                    Ok(e) => self.input(Input::Ui(e)),
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => panic!("UI thread ended"),
                }
            }
            // From the BLE (and later network) threads.
            while let Ok(i) = inputs.try_recv() {
                self.input(i);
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
            thread::sleep(Duration::from_millis(10));
        }
    }

    fn console(&mut self, line: &str) {
        let words: Vec<&str> = line.split_whitespace().collect();
        match words.as_slice() {
            ["help"] => println!("{}", console::HELP),
            ["status"] => println!("state {}, battery {:?}, {:?}", self.hub.state_name(), self.battery, self.status),
            ["scan"] => {
                let found = self.board.bus.scan();
                for a in found {
                    println!("0x{a:02X} {}", pull_core::board::device_name(a).unwrap_or("unknown"));
                }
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
                Ok(v) => display::brightness(v),
                Err(_) => println!("bright <0-255>"),
            },
            ["imu-off"] => println!("{:?}", self.board.imu.power_down()),
            ["wom"] => println!("{:?}", self.board.imu.wake_on_motion(48)),
            ["sleep"] => self.sleep(),
            ["sleep", "motion"] => {
                self.board.prepare_sleep(true);
                power::deep_sleep(true);
            }
            ["off"] => self.act(Action::PowerOff),
            ["sim", "shot", s] => self.sim_valve(s.parse().unwrap_or(25)),
            ["sim", "flush"] => self.sim_valve(3),
            ["sim", "stopper", n] => match n.parse::<u8>().ok().and_then(StopperStatus::from_raw) {
                Some(st) => self.input(Input::Stopper(st)),
                None => println!("sim stopper <0-4>"),
            },
            _ => println!("unknown command '{line}' (try help)"),
        }
    }

    /// Fake a valve opening for `secs` (no machine needed).
    fn sim_valve(&mut self, secs: u64) {
        let tx = self.valve_tx.clone();
        thread::spawn(move || {
            let at = now_ms();
            let _ = tx.send(ValveEvent::Opened { at });
            thread::sleep(Duration::from_secs(secs));
            let end = now_ms();
            let kind = if end - at < 8_000 { ShotKind::Flush } else { ShotKind::Shot };
            let _ = tx.send(ValveEvent::Closed { opened_at: at, at: end, kind });
        });
    }
}
