//! Bench soak test "a day of coffee" (console `soak <days>`): the hub runs
//! sessions like real use, by itself, without USB. Each wake is one session,
//! picked by a seed: bean swipes (bag images), often a simulated shot with the
//! done screen and its save, sometimes the system center (Settings with a
//! theme switch, the rebuild that once overflowed the UI stack; Machine; Info),
//! rarely the setup hotspot; then the BOOT-button sleep with its animation and
//! a timer wake into the next session. Inert unless started, like `autocycle`
//! (the tested image is the shipped one); it stops by itself.
//!
//! Measured per session, kept in RTC memory through deep sleep and panic
//! restarts: internal RAM (lowest since boot, largest block), PSRAM, the UI
//! and main stacks' low-water marks and those of the other threads and
//! ESP-IDF's tasks (`diag::STACK_TASKS`), the slowest UI step and the steps
//! under 30 frames/s, the wake latency, warnings and errors in
//! the log, panics and other resets, and internal RAM per session for the
//! trend (a leak). Console `soak report`; at the end the report goes into the
//! hub log and the log to the server (pull-web, hub logs).
//!
//! The simulated shots are saved like real ones (the dev board is on
//! staging). The theme it switches is put back at the end.
//!
//! Battery run (console `soak battery`, 2026-11-30): the same machinery as a
//! long test of the battery. Two to three sessions a day (a timer wake every
//! 7-11 h), each like a coffee: a few swipes, a simulated shot, sometimes the
//! Machine or Info page, then 30 s of nothing and the sleep (an idle sleep,
//! whatever the hub's own automatic sleep is set to). No
//! theme switches, no hotspot. It never connects to a ShotStopper (it would
//! set the real one's target) and never visits the Micra (the kitchen hub
//! uses both); the ShotStopper scan still runs, as for a hub out of range.
//! Each wake sends a log (reason `battery`) with the table of every session
//! so far (battery voltage and percent before sleep, time awake), so the run
//! is read on the server without USB; it goes on until the battery is empty.

use std::sync::atomic::{AtomicU16, AtomicU32, AtomicU8, Ordering::Relaxed};

use esp_idf_svc::sys;

/// Sessions per "day" (about 20 minutes of bench time).
pub const SESSIONS_PER_DAY: u32 = 30;
/// Asleep between sessions.
pub const GAP_S: u32 = 4;
/// Pass limits. Internal RAM: the first overnight run (570 sessions,
/// 2026-11-29) had 29-30 KB at the lowest in ordinary sessions and 18 KB
/// (largest block 17 KB) while the hotspot ran, 60 times without a failure;
/// the limits sit a few KB under that, to catch a regression.
const MIN_STACK_FREE: u32 = 4 * 1024;
/// The other tasks' stacks (crate::diag::STACK_TASKS): ESP-IDF's own are
/// small by design (esp_timer 3.5 KB), so the limit is a margin, not a size.
const MIN_TASK_STACK_FREE: u32 = 1024;
const MIN_INTERNAL_KB: u32 = 24;
const MIN_HOTSPOT_KB: u32 = 14;

const MAGIC: u32 = 0x534f_414b;
/// `MODE` of a battery run.
const BATTERY: u32 = 0x4241_5454;
/// A battery run's sessions (it ends when the battery does).
const BATTERY_SESSIONS: u32 = 10_000;
/// Asleep between a battery run's sessions: 7-11 h, 2-3 sessions a day.
const BATTERY_GAP_S: (u32, u32) = (7 * 3600, 11 * 3600);
/// A battery run's session sleeps this long after its last step (an idle sleep).
const BATTERY_IDLE_MS: u64 = 30_000;
/// Sessions kept in the battery table (more than a full battery's worth).
const BATTERY_ROWS: usize = 64;
const TREND_LEN: usize = 256;

#[link_section = ".rtc_noinit"]
static ARMED: AtomicU32 = AtomicU32::new(0);
/// [`BATTERY`] for a battery run, anything else for the soak test.
#[link_section = ".rtc_noinit"]
static MODE: AtomicU32 = AtomicU32::new(0);
/// The battery table, one row per session (a ring): Unix seconds at its
/// end; battery mV << 16 | percent << 8 (255: unknown); seconds awake.
#[link_section = ".rtc_noinit"]
static BATTERY_TABLE: [[AtomicU32; 3]; BATTERY_ROWS] = [const { [const { AtomicU32::new(0) }; 3] }; BATTERY_ROWS];
#[link_section = ".rtc_noinit"]
static LEFT: AtomicU32 = AtomicU32::new(0);
#[link_section = ".rtc_noinit"]
static DONE: AtomicU32 = AtomicU32::new(0);
#[link_section = ".rtc_noinit"]
static SEED: AtomicU32 = AtomicU32::new(0);
/// The stored theme before the run (put back at the end).
#[link_section = ".rtc_noinit"]
static THEME_BEFORE: AtomicU32 = AtomicU32::new(0);
/// The end was reported (the report logged and sent, the theme put back).
#[link_section = ".rtc_noinit"]
static REPORTED: AtomicU32 = AtomicU32::new(0);
#[link_section = ".rtc_noinit"]
static BOOTS: AtomicU32 = AtomicU32::new(0);
#[link_section = ".rtc_noinit"]
static PANICS: AtomicU32 = AtomicU32::new(0);
#[link_section = ".rtc_noinit"]
static OTHER: AtomicU32 = AtomicU32::new(0);
#[link_section = ".rtc_noinit"]
static WARNINGS: AtomicU32 = AtomicU32::new(0);
#[link_section = ".rtc_noinit"]
static MIN_INTERNAL: AtomicU32 = AtomicU32::new(0);
/// Internal RAM low in the hotspot sessions (the others in `MIN_INTERNAL`).
#[link_section = ".rtc_noinit"]
static MIN_HOTSPOT: AtomicU32 = AtomicU32::new(0);
#[link_section = ".rtc_noinit"]
static MIN_BLOCK: AtomicU32 = AtomicU32::new(0);
#[link_section = ".rtc_noinit"]
static MIN_PSRAM: AtomicU32 = AtomicU32::new(0);
#[link_section = ".rtc_noinit"]
static MIN_UI_STACK: AtomicU32 = AtomicU32::new(0);
#[link_section = ".rtc_noinit"]
static MIN_MAIN_STACK: AtomicU32 = AtomicU32::new(0);
/// Lowest free stack per `crate::diag::STACK_TASKS` entry (u32::MAX: never seen).
#[link_section = ".rtc_noinit"]
static MIN_TASKS: [AtomicU32; crate::diag::STACK_TASKS.len()] = [const { AtomicU32::new(0) }; crate::diag::STACK_TASKS.len()];
/// The slowest UI loop step (ms) and the steps under 30 frames/s, over the run.
#[link_section = ".rtc_noinit"]
static MAX_STEP_MS: AtomicU32 = AtomicU32::new(0);
#[link_section = ".rtc_noinit"]
static SLOW_STEPS: AtomicU32 = AtomicU32::new(0);
#[link_section = ".rtc_noinit"]
static MAX_WAKE_MS: AtomicU32 = AtomicU32::new(0);
/// The slow steps by `pull_ui::SLOW_PLACES`.
#[link_section = ".rtc_noinit"]
static SLOW_BY_PLACE: [AtomicU32; 9] = [const { AtomicU32::new(0) }; 9];
#[link_section = ".rtc_noinit"]
static SHOTS: AtomicU32 = AtomicU32::new(0);
#[link_section = ".rtc_noinit"]
static THEMES: AtomicU32 = AtomicU32::new(0);
#[link_section = ".rtc_noinit"]
static HOTSPOTS: AtomicU32 = AtomicU32::new(0);
/// Internal RAM low-water mark (KB) per session, the last `TREND_LEN`
/// (a ring), for the trend.
#[link_section = ".rtc_noinit"]
static TREND: [AtomicU16; TREND_LEN] = [const { AtomicU16::new(0) }; TREND_LEN];
/// What each session did besides swipes and the shot (`KIND_*`), the same
/// ring.
#[link_section = ".rtc_noinit"]
static KIND: [AtomicU8; TREND_LEN] = [const { AtomicU8::new(0) }; TREND_LEN];
/// The reset reasons of the other resets (ESP-IDF codes), the first few.
#[link_section = ".rtc_noinit"]
static RESETS: [AtomicU8; 8] = [const { AtomicU8::new(0) }; 8];
/// The first few warnings and errors, as text (zero-padded).
#[link_section = ".rtc_noinit"]
static WARNING_TEXT: [[AtomicU8; WARNING_LEN]; WARNINGS_KEPT] =
    [const { [const { AtomicU8::new(0) }; WARNING_LEN] }; WARNINGS_KEPT];
/// Sum of the first `TREND_EDGE` sessions' internal RAM (KB).
#[link_section = ".rtc_noinit"]
static FIRST_SUM: AtomicU32 = AtomicU32::new(0);
/// The session with the least internal RAM: KB, number (from 1), kind.
#[link_section = ".rtc_noinit"]
static LOWEST_KB: AtomicU32 = AtomicU32::new(0);
#[link_section = ".rtc_noinit"]
static LOWEST_AT: AtomicU32 = AtomicU32::new(0);
#[link_section = ".rtc_noinit"]
static LOWEST_KIND: AtomicU32 = AtomicU32::new(0);
/// Sessions averaged at each end of the trend.
const TREND_EDGE: usize = 8;
const WARNINGS_KEPT: usize = 6;
const WARNING_LEN: usize = 72;

const KIND_NONE: u8 = 0;
const KIND_SETTINGS: u8 = 1;
const KIND_MACHINE: u8 = 2;
const KIND_INFO: u8 = 3;
const KIND_HOTSPOT: u8 = 4;
/// Every this many sessions one opens the hotspot, whatever the dice say.
const HOTSPOT_EVERY: u32 = 15;

fn kind_name(k: u8) -> &'static str {
    match k {
        KIND_SETTINGS => "Settings, theme",
        KIND_MACHINE => "Machine",
        KIND_INFO => "Info",
        KIND_HOTSPOT => "hotspot",
        _ => "swipes and shot only",
    }
}

fn reset_name(r: u8) -> String {
    let r = u32::from(r);
    let name = match r {
        x if x == sys::esp_reset_reason_t_ESP_RST_POWERON => "power-on",
        x if x == sys::esp_reset_reason_t_ESP_RST_SW => "software",
        x if x == sys::esp_reset_reason_t_ESP_RST_BROWNOUT => "brownout",
        x if x == sys::esp_reset_reason_t_ESP_RST_USB => "USB (console)",
        x if x == sys::esp_reset_reason_t_ESP_RST_EXT => "external pin",
        x if x == sys::esp_reset_reason_t_ESP_RST_JTAG => "JTAG",
        _ => "",
    };
    if name.is_empty() { format!("reason {r}") } else { name.into() }
}

pub fn armed() -> bool {
    ARMED.load(Relaxed) == MAGIC
}

/// Console `soak <days>`: from the next session on (the caller sleeps).
pub fn start(days: u32, seed: u32, theme_before: u32) {
    for c in MIN_TASKS.iter() {
        c.store(u32::MAX, Relaxed);
    }
    for c in SLOW_BY_PLACE.iter() {
        c.store(0, Relaxed);
    }
    for c in [&BOOTS, &PANICS, &OTHER, &WARNINGS, &MAX_STEP_MS, &SLOW_STEPS, &MAX_WAKE_MS, &DONE, &SHOTS, &THEMES, &HOTSPOTS, &FIRST_SUM, &LOWEST_AT, &LOWEST_KIND] {
        c.store(0, Relaxed);
    }
    for c in [&MIN_INTERNAL, &MIN_HOTSPOT, &MIN_BLOCK, &MIN_PSRAM, &MIN_UI_STACK, &MIN_MAIN_STACK, &LOWEST_KB] {
        c.store(u32::MAX, Relaxed);
    }
    for t in &TREND {
        t.store(0, Relaxed);
    }
    for k in KIND.iter().chain(&RESETS).chain(WARNING_TEXT.iter().flatten()) {
        k.store(0, Relaxed);
    }
    LEFT.store(days.max(1) * SESSIONS_PER_DAY, Relaxed);
    REPORTED.store(0, Relaxed);
    SEED.store(seed | 1, Relaxed);
    THEME_BEFORE.store(theme_before, Relaxed);
    MODE.store(0, Relaxed);
    ARMED.store(MAGIC, Relaxed);
}

/// Console `soak battery`: a battery run from the next session on.
pub fn start_battery(seed: u32, theme_before: u32) {
    start(1, seed, theme_before);
    LEFT.store(BATTERY_SESSIONS, Relaxed);
    MODE.store(BATTERY, Relaxed);
}

/// A battery run is going (no ShotStopper, no Micra, the battery table).
pub fn battery() -> bool {
    session_due() && MODE.load(Relaxed) == BATTERY
}

/// Asleep until the next session.
pub fn gap_s() -> u32 {
    if !battery() {
        return GAP_S;
    }
    let n = DONE.load(Relaxed);
    let mut r = Rng((SEED.load(Relaxed) ^ n.wrapping_mul(0x85eb_ca6b)) | 1);
    r.next();
    r.range(BATTERY_GAP_S.0, BATTERY_GAP_S.1)
}

/// A battery run's session ends: its row in the table (before
/// [`end_session`], which counts it).
pub fn note_battery(unix: i64, mv: u16, percent: Option<u8>, awake_s: u32) {
    if !battery() {
        return;
    }
    let row = &BATTERY_TABLE[DONE.load(Relaxed) as usize % BATTERY_ROWS];
    row[0].store(unix.max(0) as u32, Relaxed);
    row[1].store(u32::from(mv) << 16 | u32::from(percent.unwrap_or(255)) << 8, Relaxed);
    row[2].store(awake_s, Relaxed);
    log::info!("battery: session {}, {mv} mV, {} %, awake {awake_s} s", DONE.load(Relaxed) + 1, percent.map_or("?".into(), |p| p.to_string()));
}

/// The battery table as text: hours since the first session's end, then
/// each session's battery and time awake.
fn battery_table() -> String {
    let n = DONE.load(Relaxed) as usize;
    let first = n.saturating_sub(BATTERY_ROWS);
    let t0 = if n > 0 { BATTERY_TABLE[first % BATTERY_ROWS][0].load(Relaxed) } else { 0 };
    let mut out = format!("battery run: {n} sessions, {} shots; first row at Unix {t0}\n  session    hours     mV    %   awake\n", SHOTS.load(Relaxed));
    for i in first..n {
        let row = &BATTERY_TABLE[i % BATTERY_ROWS];
        let (t, v, a) = (row[0].load(Relaxed), row[1].load(Relaxed), row[2].load(Relaxed));
        let pct = (v >> 8) & 0xff;
        let pct = if pct == 255 { "?".to_string() } else { pct.to_string() };
        let h = f64::from(t.saturating_sub(t0)) / 3600.0;
        out.push_str(&format!("  {:>7} {:>8.1} {:>6} {:>4} {:>5} s\n", i + 1, h, v >> 16, pct, a));
    }
    out
}

pub fn stop() {
    LEFT.store(0, Relaxed);
}

/// Count this boot (call once, early).
pub fn on_boot() {
    if !armed() {
        return;
    }
    BOOTS.fetch_add(1, Relaxed);
    // SAFETY: plain ESP-IDF call.
    let r = unsafe { sys::esp_reset_reason() };
    if crate::logs::after_crash() {
        PANICS.fetch_add(1, Relaxed);
    } else if r != sys::esp_reset_reason_t_ESP_RST_DEEPSLEEP {
        let n = OTHER.fetch_add(1, Relaxed) as usize;
        if let Some(slot) = RESETS.get(n) {
            slot.store(r as u8, Relaxed);
        }
    }
}

/// A warning or error was logged (the hub's own logger); the first few are
/// kept as text for the report.
pub fn note_warning(r: &log::Record) {
    if !(armed() && LEFT.load(Relaxed) > 0) {
        return;
    }
    let n = WARNINGS.fetch_add(1, Relaxed) as usize;
    if let Some(slot) = WARNING_TEXT.get(n) {
        let text = format!("{} {}: {}", r.level(), r.target(), r.args());
        for (i, b) in slot.iter().enumerate() {
            b.store(text.as_bytes().get(i).copied().unwrap_or(0), Relaxed);
        }
    }
}

/// A session is due at this wake.
pub fn session_due() -> bool {
    armed() && LEFT.load(Relaxed) > 0
}

/// Once, after the last session: the theme stored before the run (to put
/// back); the caller then logs [`report`] and sends the log.
pub fn take_finish() -> Option<u32> {
    if !armed() || LEFT.load(Relaxed) > 0 || REPORTED.swap(MAGIC, Relaxed) == MAGIC {
        return None;
    }
    Some(THEME_BEFORE.load(Relaxed))
}

/// The session's last step comes next (it ends the run).
pub fn last_session() -> bool {
    armed() && LEFT.load(Relaxed) == 1
}

/// One step of a session, `at` ms after it starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// A finger from (x1, y1) to (x2, y2), one sample per UI frame.
    Drag { x1: i32, y1: i32, x2: i32, y2: i32, steps: u32 },
    /// The valve open this many seconds (a shot from 8 s on).
    Shot(u64),
    /// Take the measurements and sleep (BOOT button, from the ready screen).
    End,
}

fn tap(x: i32, y: i32) -> Step {
    Step::Drag { x1: x, y1: y, x2: x, y2: y, steps: 2 }
}

/// Small xorshift: the session's choices.
struct Rng(u32);

impl Rng {
    fn next(&mut self) -> u32 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.0 = x;
        x
    }
    /// True with `percent` % chance.
    fn chance(&mut self, percent: u32) -> bool {
        self.next() % 100 < percent
    }
    fn range(&mut self, lo: u32, hi: u32) -> u32 {
        lo + self.next() % (hi - lo + 1)
    }
}

/// This wake's session. Coordinates as on the screen (ui/examples/trial.rs):
/// pull down from the top edge, the menu tiles, Settings' Theme tile and
/// Setup row, Back. Each part ends on the ready screen.
pub fn session() -> Vec<(u64, Step)> {
    let n = DONE.load(Relaxed);
    let mut r = Rng((SEED.load(Relaxed) ^ n.wrapping_mul(0x9e37_79b9)) | 1);
    r.next();
    let mut s = Vec::new();
    let mut t: u64 = 3_500; // after the wake animation
    let add = |s: &mut Vec<(u64, Step)>, t: &mut u64, step: Step, then_ms: u64| {
        s.push((*t, step));
        *t += then_ms;
    };
    let pull_down = Step::Drag { x1: 184, y1: 4, x2: 184, y2: 300, steps: 20 };
    let push_up = Step::Drag { x1: 184, y1: 300, x2: 184, y2: 4, steps: 20 };
    if MODE.load(Relaxed) == BATTERY {
        // A coffee: swipes, the shot, sometimes a look at Machine or Info,
        // then nothing (the idle sleep ends the session).
        for _ in 0..r.range(1, 3) {
            let (a, b) = if r.chance(60) { (300, 60) } else { (60, 300) };
            add(&mut s, &mut t, Step::Drag { x1: a, y1: 224, x2: b, y2: 224, steps: 12 }, 1_500);
        }
        let secs = u64::from(r.range(25, 34));
        SHOTS.fetch_add(1, Relaxed);
        add(&mut s, &mut t, Step::Shot(secs), secs * 1000 + 16_000);
        let part = r.range(0, 99);
        let kind = match part {
            0..=19 => KIND_MACHINE,
            20..=34 => KIND_INFO,
            _ => KIND_NONE,
        };
        KIND[n as usize % TREND_LEN].store(kind, Relaxed);
        if kind != KIND_NONE {
            add(&mut s, &mut t, pull_down, 1_500);
            add(&mut s, &mut t, if kind == KIND_MACHINE { tap(75, 145) } else { tap(295, 145) }, 2_000);
            add(&mut s, &mut t, push_up, 2_000);
        }
        // Then 30 s of nothing, as the user's idle sleep would, and the
        // sleep (whatever the hub's automatic sleep is set to).
        add(&mut s, &mut t, Step::End, 0);
        if let Some(last) = s.last_mut() {
            last.0 += BATTERY_IDLE_MS;
        }
        return s;
    }
    // Bean swipes, both ways (bag images decode).
    for _ in 0..r.range(1, 4) {
        let (a, b) = if r.chance(60) { (300, 60) } else { (60, 300) };
        add(&mut s, &mut t, Step::Drag { x1: a, y1: 224, x2: b, y2: 224, steps: 12 }, 1_500);
    }
    if r.chance(75) {
        let secs = u64::from(r.range(25, 34));
        SHOTS.fetch_add(1, Relaxed);
        // The shot, the done screen with its countdown, back to ready.
        add(&mut s, &mut t, Step::Shot(secs), secs * 1000 + 16_000);
    }
    let part = if n % HOTSPOT_EVERY == HOTSPOT_EVERY / 2 { 60 } else { r.range(0, 99) };
    let kind = match part {
        0..=24 => KIND_SETTINGS,
        25..=44 => KIND_MACHINE,
        45..=59 => KIND_INFO,
        60..=65 => KIND_HOTSPOT,
        _ => KIND_NONE,
    };
    KIND[n as usize % TREND_LEN].store(kind, Relaxed);
    if part < 25 {
        // Settings, the theme tile once or twice (each a full rebuild).
        THEMES.fetch_add(1, Relaxed);
        add(&mut s, &mut t, pull_down, 1_500);
        add(&mut s, &mut t, tap(184, 145), 1_500);
        for _ in 0..r.range(1, 2) {
            add(&mut s, &mut t, tap(100, 108), 3_000);
        }
        add(&mut s, &mut t, push_up, 2_000);
    } else if part < 45 {
        // Machine page, a scroll.
        add(&mut s, &mut t, pull_down, 1_500);
        add(&mut s, &mut t, tap(75, 145), 1_500);
        add(&mut s, &mut t, Step::Drag { x1: 184, y1: 380, x2: 184, y2: 150, steps: 12 }, 1_500);
        add(&mut s, &mut t, push_up, 2_000);
    } else if part < 60 {
        // Info page.
        add(&mut s, &mut t, pull_down, 1_500);
        add(&mut s, &mut t, tap(295, 145), 2_000);
        add(&mut s, &mut t, push_up, 2_000);
    } else if part < 66 {
        // The setup hotspot (its server needs the most internal RAM), then
        // closing stops it.
        HOTSPOTS.fetch_add(1, Relaxed);
        add(&mut s, &mut t, pull_down, 1_500);
        add(&mut s, &mut t, tap(184, 145), 1_500);
        // Two drags: the Settings list is longer than one.
        add(&mut s, &mut t, Step::Drag { x1: 184, y1: 400, x2: 184, y2: 100, steps: 12 }, 1_000);
        add(&mut s, &mut t, Step::Drag { x1: 184, y1: 400, x2: 184, y2: 100, steps: 12 }, 1_500);
        add(&mut s, &mut t, tap(60, 315), 15_000);
        add(&mut s, &mut t, push_up, 3_000);
    }
    add(&mut s, &mut t, Step::End, 0);
    s
}

fn lower(a: &AtomicU32, v: u32) {
    a.fetch_min(v, Relaxed);
}

/// The session's measurements, before it sleeps; counts it done.
pub fn end_session() {
    // SAFETY: plain ESP-IDF and FreeRTOS calls (read-only statistics).
    let (internal_min, block, psram_min, main_stack) = unsafe {
        let caps = sys::MALLOC_CAP_INTERNAL | sys::MALLOC_CAP_8BIT;
        (
            sys::heap_caps_get_minimum_free_size(caps) as u32,
            sys::heap_caps_get_largest_free_block(caps) as u32,
            sys::heap_caps_get_minimum_free_size(sys::MALLOC_CAP_SPIRAM) as u32,
            sys::uxTaskGetStackHighWaterMark(core::ptr::null_mut()),
        )
    };
    let n_now = DONE.load(Relaxed) as usize;
    if KIND[n_now % TREND_LEN].load(Relaxed) == KIND_HOTSPOT {
        lower(&MIN_HOTSPOT, internal_min);
    } else {
        lower(&MIN_INTERNAL, internal_min);
    }
    lower(&MIN_BLOCK, block);
    lower(&MIN_PSRAM, psram_min);
    lower(&MIN_MAIN_STACK, main_stack);
    if let Some(ui) = crate::diag::ui_stack_free() {
        lower(&MIN_UI_STACK, ui);
    }
    MAX_WAKE_MS.fetch_max(crate::power::LAST_LATENCY_MS.load(Relaxed), Relaxed);
    for (slot, free) in MIN_TASKS.iter().zip(crate::diag::task_stacks()) {
        if let Some(f) = free {
            lower(slot, f);
        }
    }
    // The UI's counters start at zero with each boot (one session).
    MAX_STEP_MS.fetch_max(pull_ui::SLOWEST_STEP_US.load(Relaxed) / 1000, Relaxed);
    SLOW_STEPS.fetch_add(pull_ui::SLOW_STEPS.swap(0, Relaxed), Relaxed);
    for (total, now) in SLOW_BY_PLACE.iter().zip(&pull_ui::SLOW_BY_PLACE) {
        total.fetch_add(now.swap(0, Relaxed), Relaxed);
    }
    let n = DONE.fetch_add(1, Relaxed) as usize;
    let kb = (internal_min / 1024).min(u32::from(u16::MAX));
    TREND[n % TREND_LEN].store(kb as u16, Relaxed);
    if n < TREND_EDGE {
        FIRST_SUM.fetch_add(kb, Relaxed);
    }
    if kb < LOWEST_KB.load(Relaxed) {
        LOWEST_KB.store(kb, Relaxed);
        LOWEST_AT.store(n as u32 + 1, Relaxed);
        LOWEST_KIND.store(u32::from(KIND[n % TREND_LEN].load(Relaxed)), Relaxed);
    }
    let _ = LEFT.fetch_update(Relaxed, Relaxed, |l| l.checked_sub(1));
    log::info!(
        "soak: session {} done, internal RAM low {} KB (largest block {} KB), UI stack free {} B",
        n + 1,
        internal_min / 1024,
        block / 1024,
        crate::diag::ui_stack_free().unwrap_or(0)
    );
}

/// Average of the first and the last few sessions' internal RAM (KB).
fn trend() -> Option<(u32, u32)> {
    let n = DONE.load(Relaxed) as usize;
    if n < 2 * TREND_EDGE {
        return None;
    }
    let last: u32 = (n - TREND_EDGE..n).map(|i| u32::from(TREND[i % TREND_LEN].load(Relaxed))).sum();
    Some((FIRST_SUM.load(Relaxed) / TREND_EDGE as u32, last / TREND_EDGE as u32))
}

/// The report: counts, minimums, the trend and whether it passed; a
/// battery run's table first.
pub fn report() -> String {
    if armed() && MODE.load(Relaxed) == BATTERY {
        return format!("{}{}", battery_table(), soak_report());
    }
    soak_report()
}

fn soak_report() -> String {
    if !armed() {
        return "soak: not started".into();
    }
    let kb = |a: &AtomicU32| a.load(Relaxed) / 1024;
    let stack = |a: &AtomicU32| match a.load(Relaxed) {
        u32::MAX => "?".to_string(),
        v => format!("{v} B"),
    };
    let (panics, other, done, left) = (PANICS.load(Relaxed), OTHER.load(Relaxed), DONE.load(Relaxed), LEFT.load(Relaxed));
    let trend = trend();
    let mut fails = Vec::new();
    if panics > 0 {
        fails.push(format!("{panics} panics"));
    }
    for (name, a) in [("UI", &MIN_UI_STACK), ("main", &MIN_MAIN_STACK)] {
        let v = a.load(Relaxed);
        if v != u32::MAX && v < MIN_STACK_FREE {
            fails.push(format!("{name} stack {v} B free"));
        }
    }
    for (name, a) in crate::diag::STACK_TASKS.iter().zip(&MIN_TASKS) {
        let v = a.load(Relaxed);
        if v != u32::MAX && v < MIN_TASK_STACK_FREE {
            fails.push(format!("{name} stack {v} B free"));
        }
    }
    if MIN_INTERNAL.load(Relaxed) != u32::MAX && kb(&MIN_INTERNAL) < MIN_INTERNAL_KB {
        fails.push(format!("internal RAM down to {} KB", kb(&MIN_INTERNAL)));
    }
    if MIN_HOTSPOT.load(Relaxed) != u32::MAX && kb(&MIN_HOTSPOT) < MIN_HOTSPOT_KB {
        fails.push(format!("internal RAM down to {} KB with the hotspot", kb(&MIN_HOTSPOT)));
    }
    if let Some((first, last)) = trend {
        if last + 4 < first {
            fails.push(format!("internal RAM trend {first} -> {last} KB"));
        }
    }
    let verdict = match (left, fails.is_empty()) {
        (0, true) => "PASSED".to_string(),
        (0, false) => format!("FAILED: {}", fails.join(", ")),
        (_, true) => "running, fine so far".to_string(),
        (_, false) => format!("running, failing: {}", fails.join(", ")),
    };
    format!(
        "soak: {verdict}\n\
         sessions {done} done, {left} left ({} shots, {} theme switches, {} hotspots); {} boots, {panics} panics, {other} other resets, {} warnings/errors logged\n\
         internal RAM low {} KB ({} with the hotspot), largest block low {} KB, PSRAM low {} KB; stack free low: UI {}, main {}; slowest wake {} ms\n\
         other stacks free low: {}\n\
         UI: slowest step {} ms, {} steps under 30 frames/s ({:.1} a session; theme rebuilds are some): {}\n\
         internal RAM trend (first vs last sessions): {}{}{}{}",
        SHOTS.load(Relaxed),
        THEMES.load(Relaxed),
        HOTSPOTS.load(Relaxed),
        BOOTS.load(Relaxed),
        WARNINGS.load(Relaxed),
        kb(&MIN_INTERNAL),
        match MIN_HOTSPOT.load(Relaxed) {
            u32::MAX => "none".to_string(),
            v => format!("{} KB", v / 1024),
        },
        kb(&MIN_BLOCK),
        kb(&MIN_PSRAM),
        stack(&MIN_UI_STACK),
        stack(&MIN_MAIN_STACK),
        MAX_WAKE_MS.load(Relaxed),
        task_stacks_text(),
        MAX_STEP_MS.load(Relaxed),
        SLOW_STEPS.load(Relaxed),
        SLOW_STEPS.load(Relaxed) as f32 / done.max(1) as f32,
        slow_places(),
        trend.map_or("too few sessions".into(), |(a, b)| format!("{a} -> {b} KB")),
        lowest_session(),
        resets(other),
        warnings(),
    )
}

fn slow_places() -> String {
    let parts: Vec<String> = pull_ui::SLOW_PLACES
        .iter()
        .zip(&SLOW_BY_PLACE)
        .filter_map(|(n, a)| match a.load(Relaxed) {
            0 => None,
            v => Some(format!("{n} {v}")),
        })
        .collect();
    if parts.is_empty() { "none".into() } else { parts.join(", ") }
}

fn task_stacks_text() -> String {
    let parts: Vec<String> = crate::diag::STACK_TASKS
        .iter()
        .zip(&MIN_TASKS)
        .filter_map(|(n, a)| match a.load(Relaxed) {
            u32::MAX => None,
            v => Some(format!("{n} {v}")),
        })
        .collect();
    if parts.is_empty() { "none seen".into() } else { format!("{} B", parts.join(", ")) }
}

/// The session with the least internal RAM, and what it did.
fn lowest_session() -> String {
    match LOWEST_AT.load(Relaxed) {
        0 => String::new(),
        at => format!(
            "\nlowest internal RAM: session {at} ({} KB, {})",
            LOWEST_KB.load(Relaxed),
            kind_name(LOWEST_KIND.load(Relaxed) as u8)
        ),
    }
}

fn resets(other: u32) -> String {
    if other == 0 {
        return String::new();
    }
    let names: Vec<String> = RESETS.iter().take(other as usize).map(|r| reset_name(r.load(Relaxed))).collect();
    format!("\nother resets: {}", names.join(", "))
}

fn warnings() -> String {
    let mut out = String::new();
    for slot in &WARNING_TEXT {
        let bytes: Vec<u8> = slot.iter().map(|b| b.load(Relaxed)).take_while(|&b| b != 0).collect();
        if bytes.is_empty() {
            break;
        }
        out.push_str("\n  ");
        out.push_str(&String::from_utf8_lossy(&bytes));
    }
    if out.is_empty() { out } else { format!("\nfirst warnings:{out}") }
}
