//! Bench sleep-current experiment for the PPK2 (no USB data while it runs):
//! console `powertest` arms it (stored), then the board is moved to the PPK2.
//! From the power-on boot on, each wake stays awake 8 s (a marker in the
//! recording), switches off one more part than the step before, and sleeps
//! 20 s on a timer. The drop at each step is that part's sleep current.
//! After the last step it disarms itself. Rails it switches off come back at
//! the next power cycle (the PMU loses its state with the power).

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
use std::thread;
use std::time::Duration;

use log::info;
use pull_core::regs::{axp2101 as axp, tca9554 as tca};

use crate::board::Board;
use crate::settings::{self, Settings};

/// Stays awake this long each wake, then sleeps this long.
pub const AWAKE_MS: u64 = 8_000;
pub const SLEEP_S: u32 = 20;


/// What each step adds to the normal sleep (step 0). Rounds 1-3
/// (2026-11-27) found the codec, its rail, the unused PMU rails and the touch
/// controller's scan; `Board::prepare_sleep` now does those.
pub const STEPS: [&str; 3] = [
    "the normal sleep",
    "touch sleep command (no touch wake)",
    "touch reset held low",
];

/// Read by `power::deep_sleep_for`.
pub static ISOLATE: AtomicBool = AtomicBool::new(false);
pub static NO_RTC_PERIPH: AtomicBool = AtomicBool::new(false);

const TOUCH: u8 = 0x15;

#[link_section = ".rtc_noinit"]
static STEP: AtomicU32 = AtomicU32::new(0);
#[link_section = ".rtc_noinit"]
static MAGIC: AtomicU32 = AtomicU32::new(0);
const RUNNING: u32 = 0x5057_5254;

/// Awake current, one change per wake (each wake starts clean): it settles
/// AWAKE_SETTLE_MS, holds the change AWAKE_HOLD_MS, then sleeps 3 s as the
/// marker. Applied by `App::awake_step` (main.rs). Round 1 (2026-11-27, 5 V
/// USB, dark ready screen 102.5 mA): brightness 100 % 0, 10 % -1.5, light
/// theme +39, display off -6, Wi-Fi off -2, UI 30 fps -3, 10 fps -7.5 mA.
/// Round 2 (103.6 mA): CPU 240/80 -4, 160/80 -7.5, 80 -10.5, 240/80 with UI
/// 30 fps -8.5, 240/80 light theme +35 mA. Round 3 (cumulative, 103.2 mA):
/// display unpowered -6, and Wi-Fi off -2, and CPU 80 MHz -9, and UI 1 fps
/// -6: 80 mA left. Round 4: one change each.
pub const AWAKE_STEPS: [&str; 5] = [
    "the ready screen as it is",
    "audio off (codec standby, amplifier off, its rail off)",
    "CPU 240/80 with automatic light sleep",
    "IMU powered down",
    "audio off, CPU 240/80 with light sleep, UI 30 frames/s",
];
pub const AWAKE_SETTLE_MS: u64 = 10_000;
pub const AWAKE_HOLD_MS: u64 = 20_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Sleep,
    Awake,
}

/// Console `powertest [awake]`: run from the next power-on.
pub fn arm(s: &mut Settings, mode: Mode) {
    s.set_u32(settings::POWERTEST, if mode == Mode::Awake { 2 } else { 1 });
}

/// The step to do at this wake, if a test runs (call once, after the
/// AWAKE_MS marker). `None` when no test runs or it has finished.
pub fn next(s: &mut Settings, power_on: bool) -> Option<(Mode, u32)> {
    let armed = s.get_u32(settings::POWERTEST);
    if power_on && armed.is_some() {
        STEP.store(0, Relaxed);
        MAGIC.store(RUNNING, Relaxed);
    }
    if MAGIC.load(Relaxed) != RUNNING {
        return None;
    }
    let mode = if armed == Some(2) { Mode::Awake } else { Mode::Sleep };
    let n = if mode == Mode::Awake { AWAKE_STEPS.len() } else { STEPS.len() };
    let k = STEP.fetch_add(1, Relaxed);
    if k as usize >= n {
        MAGIC.store(0, Relaxed);
        s.remove(settings::POWERTEST);
        info!("powertest: done");
        return None;
    }
    Some((mode, k))
}

/// Before the timer sleep of step `k`: everything up to and including it.
pub fn apply(b: &mut Board, k: u32) {
    info!("powertest step {k}: {}", STEPS[k as usize]);
    let mut errs = Vec::new();
    let mut ok = |r: Result<(), esp_idf_svc::sys::EspError>, what: &str| {
        if let Err(e) = r {
            errs.push(format!("{what}: {e}"));
        }
    };
    match k {
        1 => ok(touch_reset(b).and_then(|_| b.bus.write_reg(TOUCH, 0xE5, 0x03)), "touch sleep"),
        2 => ok(b.expander.set(tca::TP_RESET, false), "touch reset"),
        _ => {}
    }
    for e in &errs {
        info!("powertest step {k} failed: {e}");
    }
}

/// The touch controller's low-power scan (CST816S register sheet: 0xF6
/// LpScanWin 0-3, 0xF7 LpScanFreq 1-255). It answers only while awake, so
/// reset it first; it goes back to its low-power mode 2 s after.
pub fn touch_low_power(b: &mut Board, win: u8, freq: Option<u8>) -> Result<(), esp_idf_svc::sys::EspError> {
    touch_reset(b)?;
    b.bus.write_reg(TOUCH, 0xF6, win)?;
    if let Some(f) = freq {
        b.bus.write_reg(TOUCH, 0xF7, f)?;
    }
    let r = |reg| b.bus.read_reg(TOUCH, reg).map_or(-1, i32::from);
    info!("touch low power: F5 {} F6 {} F7 {} F9 {}", r(0xF5), r(0xF6), r(0xF7), r(0xF9));
    Ok(())
}

/// Reset the touch controller (it answers for a while after).
fn touch_reset(b: &mut Board) -> Result<(), esp_idf_svc::sys::EspError> {
    b.expander.set(tca::TP_RESET, false)?;
    thread::sleep(Duration::from_millis(20));
    b.expander.set(tca::TP_RESET, true)?;
    thread::sleep(Duration::from_millis(150));
    Ok(())
}

/// Auto standby on (0xFE DisAutoSleep = 0) after 1 s without a touch (0xF9).
pub fn touch_standby(b: &mut Board) -> Result<(), esp_idf_svc::sys::EspError> {
    touch_reset(b)?;
    b.bus.write_reg(TOUCH, 0xFE, 0)?;
    b.bus.write_reg(TOUCH, 0xF9, 1)?;
    info!("touch: {}", touch_regs(b));
    Ok(())
}

/// Console `touch regs`: ID and the low-power registers (reset first).
pub fn touch_regs(b: &Board) -> String {
    let r = |reg: u8| b.bus.read_reg(TOUCH, reg).map_or("--".to_string(), |v| format!("{v:02x}"));
    let ids = format!("A7={} A8={} A9={}", r(0xA7), r(0xA8), r(0xA9));
    let lp: Vec<String> = (0xECu8..=0xFE).map(|reg| format!("{reg:02x}={}", r(reg))).collect();
    format!("{ids} {}", lp.join(" "))
}

/// Console `pmu regs`: the rail switches and voltages.
pub fn pmu_regs(b: &Board) -> String {
    let a = axp::ADDR;
    let r = |reg: u8| b.bus.read_reg(a, reg).map_or("--".to_string(), |v| format!("{v:02x}"));
    let volts: Vec<String> = (0x92..=0x9a).map(|reg| format!("{reg:02x}={}", r(reg))).collect();
    let more: Vec<String> = [0x10u8, 0x12, 0x14, 0x15, 0x16, 0x18, 0x19, 0x1a, 0x24, 0x25, 0x26, 0x27, 0x68, 0x69, 0x81, 0x86, 0xa0]
        .iter()
        .map(|&reg| format!("{reg:02x}={}", r(reg)))
        .collect();
    let rtc = |reg: u8| b.bus.read_reg(0x51, reg).map_or("--".to_string(), |v| format!("{v:02x}"));
    format!(
        "{}; RTC ctrl1 {} ctrl2 {}\nDC on/off 80={} LDO on/off 90={} 91={}; DCDC1-4 V 82={} 83={} 84={} 85={}; LDO V {}; ADC 30={}",
        more.join(" "),
        rtc(0x00),
        rtc(0x01),
        r(axp::DC_ONOFF),
        r(axp::LDO_ONOFF0),
        r(axp::LDO_ONOFF1),
        r(0x82),
        r(0x83),
        r(0x84),
        r(0x85),
        volts.join(" "),
        r(axp::ADC_CHANNEL_CTRL)
    )
}
