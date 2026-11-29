//! Bench wake test: the hub sleeps 3 s and wakes by itself `n` times and
//! counts its panics in RTC memory (kept through deep sleep and the panic
//! restart), so a test runs without any USB traffic (which changes how often
//! the start-up crash in BOARD-TODO shows). Console `autocycle <n>` starts it,
//! `boot` reports, `autocycle stop` ends it.

use std::sync::atomic::{AtomicU32, Ordering::Relaxed};

use esp_idf_svc::sys;

const MAGIC: u32 = 0x5055_4c4c;

#[link_section = ".rtc_noinit"]
static ARMED: AtomicU32 = AtomicU32::new(0);
#[link_section = ".rtc_noinit"]
static LEFT: AtomicU32 = AtomicU32::new(0);
#[link_section = ".rtc_noinit"]
static BOOTS: AtomicU32 = AtomicU32::new(0);
#[link_section = ".rtc_noinit"]
static PANICS: AtomicU32 = AtomicU32::new(0);
#[link_section = ".rtc_noinit"]
static OTHER: AtomicU32 = AtomicU32::new(0);

fn armed() -> bool {
    ARMED.load(Relaxed) == MAGIC
}

/// Count this boot (call once, early).
pub fn on_boot() {
    if !armed() {
        return;
    }
    BOOTS.fetch_add(1, Relaxed);
    // SAFETY: plain ESP-IDF call.
    let r = unsafe { sys::esp_reset_reason() };
    if r == sys::esp_reset_reason_t_ESP_RST_PANIC {
        PANICS.fetch_add(1, Relaxed);
    } else if r != sys::esp_reset_reason_t_ESP_RST_DEEPSLEEP {
        OTHER.fetch_add(1, Relaxed);
    }
}

pub fn start(cycles: u32) {
    LEFT.store(cycles, Relaxed);
    BOOTS.store(0, Relaxed);
    PANICS.store(0, Relaxed);
    OTHER.store(0, Relaxed);
    ARMED.store(MAGIC, Relaxed);
}

pub fn stop() {
    LEFT.store(0, Relaxed);
}

/// One more cycle to go: take it (the caller sleeps with a timer).
pub fn take_cycle() -> bool {
    if !armed() || LEFT.load(Relaxed) == 0 {
        return false;
    }
    LEFT.fetch_sub(1, Relaxed);
    true
}

pub fn report() -> String {
    if !armed() {
        return "autocycle: not started".into();
    }
    format!(
        "autocycle: {} boots, {} panics, {} other resets, {} cycles left",
        BOOTS.load(Relaxed),
        PANICS.load(Relaxed),
        OTHER.load(Relaxed),
        LEFT.load(Relaxed)
    )
}

/// The UI thread's task, to report its stack (console `stack`).
static UI_TASK: std::sync::atomic::AtomicPtr<core::ffi::c_void> = std::sync::atomic::AtomicPtr::new(core::ptr::null_mut());

/// Call on the UI thread.
pub fn set_ui_task() {
    // SAFETY: plain FreeRTOS call.
    let t = unsafe { sys::xTaskGetCurrentTaskHandle() };
    UI_TASK.store(t.cast(), Relaxed);
}

/// The UI thread's stack that was never used (bytes), the low-water mark.
pub fn ui_stack_free() -> Option<u32> {
    let t = UI_TASK.load(Relaxed);
    if t.is_null() {
        return None;
    }
    // SAFETY: the UI task lives for the program's lifetime; plain FreeRTOS call.
    Some(unsafe { sys::uxTaskGetStackHighWaterMark(t.cast()) })
}

/// Threads whose stack the soak test watches, then ESP-IDF's own tasks
/// (found by name): the Bluetooth host, Wi-Fi, lwIP, the event loop, timers.
pub const STACK_TASKS: [&str; 11] = ["net", "sse", "ble", "micra", "reed", "console", "nimble_host", "wifi", "tiT", "sys_evt", "esp_timer"];
/// How many of [`STACK_TASKS`] register themselves (the rest are found by name).
const OWN_TASKS: usize = 6;

static TASKS: [std::sync::atomic::AtomicPtr<core::ffi::c_void>; OWN_TASKS] =
    [const { std::sync::atomic::AtomicPtr::new(core::ptr::null_mut()) }; OWN_TASKS];

/// Registered while alive: dropping it (the thread ends) forgets the task, so
/// its stack is never read after FreeRTOS freed it.
pub struct TaskGuard(Option<usize>);

impl Drop for TaskGuard {
    fn drop(&mut self) {
        if let Some(i) = self.0 {
            TASKS[i].store(core::ptr::null_mut(), Relaxed);
        }
    }
}

/// Call first thing on one of the [`STACK_TASKS`] threads; keep the guard.
pub fn register_task(name: &str) -> TaskGuard {
    let i = STACK_TASKS[..OWN_TASKS].iter().position(|n| *n == name);
    if let Some(i) = i {
        // SAFETY: plain FreeRTOS call.
        let t = unsafe { sys::xTaskGetCurrentTaskHandle() };
        TASKS[i].store(t.cast(), Relaxed);
    }
    TaskGuard(i)
}

/// Stack never used (bytes) per [`STACK_TASKS`] entry; `None`: not running.
/// ESP-IDF's tasks run for the program's lifetime once created.
pub fn task_stacks() -> [Option<u32>; STACK_TASKS.len()] {
    let mut out = [None; STACK_TASKS.len()];
    for (i, name) in STACK_TASKS.iter().enumerate() {
        let t: sys::TaskHandle_t = if i < OWN_TASKS {
            TASKS[i].load(Relaxed).cast()
        } else {
            let c = std::ffi::CString::new(*name).unwrap_or_default();
            // SAFETY: plain FreeRTOS lookup with a valid C string.
            unsafe { sys::xTaskGetHandle(c.as_ptr()) }
        };
        if !t.is_null() {
            // SAFETY: a live task (own ones unregister before they end).
            out[i] = Some(unsafe { sys::uxTaskGetStackHighWaterMark(t) });
        }
    }
    out
}
