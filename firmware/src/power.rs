//! Deep sleep and wake-up (milestone 3): EXT1, all sources active low
//! (ANY_LOW): reed switch GPIO17, touch interrupt GPIO21, BOOT GPIO0, and
//! GPIO18 when the expander's INT pin is wired to it (wake on motion).

use std::sync::atomic::{AtomicU32, Ordering::Relaxed};

use esp_idf_svc::sys;
use log::info;
use pull_core::button::{Button, Press};
use pull_core::hub::WakeCause;

pub const REED_GPIO: i32 = 17;
pub const TOUCH_INT_GPIO: i32 = 21;
pub const BOOT_GPIO: i32 = 0;
pub const MOTION_GPIO: i32 = 18;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wake {
    PowerOn,
    Reed,
    Touch,
    Boot,
    Motion,
    Other(u32),
}

impl Wake {
    pub fn cause(self) -> WakeCause {
        match self {
            Wake::Reed => WakeCause::Reed,
            Wake::Touch | Wake::Motion => WakeCause::Touch,
            Wake::Boot => WakeCause::BootButton,
            Wake::PowerOn | Wake::Other(_) => WakeCause::PowerOn,
        }
    }
}

/// Why the chip started.
pub fn wake_cause() -> Wake {
    // SAFETY: plain ESP-IDF queries.
    let cause = unsafe { sys::esp_sleep_get_wakeup_cause() };
    if cause != sys::esp_sleep_source_t_ESP_SLEEP_WAKEUP_EXT1 {
        return if cause == sys::esp_sleep_source_t_ESP_SLEEP_WAKEUP_UNDEFINED { Wake::PowerOn } else { Wake::Other(cause) };
    }
    // SAFETY: plain ESP-IDF query.
    let mask = unsafe { sys::esp_sleep_get_ext1_wakeup_status() };
    let hit = |gpio: i32| mask & (1u64 << gpio) != 0;
    if hit(REED_GPIO) {
        Wake::Reed
    } else if hit(TOUCH_INT_GPIO) {
        Wake::Touch
    } else if hit(BOOT_GPIO) {
        Wake::Boot
    } else if hit(MOTION_GPIO) {
        Wake::Motion
    } else {
        Wake::Other(cause)
    }
}

/// The BOOT button while awake (active low, pulled up): short and long
/// presses, timed in `pull_core::button` (the press that woke the hub may
/// still be held at start-up and does not count).
pub struct BootButton {
    button: Button,
}

/// Held this long: like PWR's long press ("Slide to power off").
const LONG_MS: u64 = 1500;

impl BootButton {
    pub fn new() -> BootButton {
        // SAFETY: plain ESP-IDF GPIO calls on the BOOT pin (an input only).
        unsafe {
            sys::gpio_set_direction(BOOT_GPIO, sys::gpio_mode_t_GPIO_MODE_INPUT);
            sys::gpio_set_pull_mode(BOOT_GPIO, sys::gpio_pull_mode_t_GPIO_PULLUP_ONLY);
        }
        BootButton { button: Button::new(LONG_MS, Self::down()) }
    }

    fn down() -> bool {
        // SAFETY: plain ESP-IDF GPIO read.
        unsafe { sys::gpio_get_level(BOOT_GPIO) == 0 }
    }

    /// A finished short press or a long press reached, at `now` (ms).
    pub fn poll(&mut self, now: u64) -> Option<Press> {
        self.button.sample(now, Self::down())
    }
}

/// When a timer sleep began (RTC µs, two halves) and how long it was set for:
/// kept through deep sleep, so a timer wake can measure how long the chip took
/// from the wake to the app's clock (`boot_latency_ms`).
#[link_section = ".rtc_noinit"]
static SLEEP_AT_HI: AtomicU32 = AtomicU32::new(0);
#[link_section = ".rtc_noinit"]
static SLEEP_AT_LO: AtomicU32 = AtomicU32::new(0);
#[link_section = ".rtc_noinit"]
static SLEEP_FOR_S: AtomicU32 = AtomicU32::new(0);

/// Set before a sleep whose timer is the automatic power-off (any other
/// value: the timer was something else, or the chip lost power).
#[link_section = ".rtc_noinit"]
static AUTO_OFF: AtomicU32 = AtomicU32::new(0);
const AUTO_OFF_ARMED: u32 = 0x4F46_4621;

/// The next sleep's timer is the automatic power-off (or not).
pub fn arm_auto_off(on: bool) {
    AUTO_OFF.store(if on { AUTO_OFF_ARMED } else { 0 }, Relaxed);
}

/// This boot is the automatic power-off's timer running out. Call once,
/// early: it disarms.
pub fn auto_off_due() -> bool {
    let armed = AUTO_OFF.swap(0, Relaxed) == AUTO_OFF_ARMED;
    // SAFETY: plain ESP-IDF query.
    armed && unsafe { sys::esp_sleep_get_wakeup_cause() } == sys::esp_sleep_source_t_ESP_SLEEP_WAKEUP_TIMER
}

/// The last `boot_latency_ms` result (console `boot`).
pub static LAST_LATENCY_MS: AtomicU32 = AtomicU32::new(0);

/// After a timer wake: milliseconds from the wake to the app clock's zero
/// (`reed::now_ms`), i.e. what a paddle wake loses before the hub can count.
pub fn boot_latency_ms() -> Option<u64> {
    // SAFETY: plain ESP-IDF calls.
    let (cause, rtc_now, app_us) = unsafe {
        (sys::esp_sleep_get_wakeup_cause(), sys::board::pull_rtc_time_us(), sys::esp_timer_get_time() as u64)
    };
    let secs = SLEEP_FOR_S.swap(0, Relaxed);
    if cause != sys::esp_sleep_source_t_ESP_SLEEP_WAKEUP_TIMER || secs == 0 {
        return None;
    }
    let at = (u64::from(SLEEP_AT_HI.load(Relaxed)) << 32) | u64::from(SLEEP_AT_LO.load(Relaxed));
    let woke = at + u64::from(secs) * 1_000_000;
    let ms = rtc_now.checked_sub(woke)?.checked_sub(app_us)? / 1000;
    LAST_LATENCY_MS.store(ms as u32, Relaxed);
    Some(ms)
}

/// Set just before Wi-Fi stops for deep sleep: connections dropping then
/// (the SSE stream) are expected, not worth a warning.
pub static GOING_TO_SLEEP: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// ESP-IDF requires Wi-Fi stopped before deep sleep: otherwise its task may be
/// switching the radio off at the same moment (an interrupt watchdog in
/// esp_phy_disable, 2026-11-27). The stop can also hang while the net thread
/// is inside a request (seen once: it never returned after "lmac stop hw
/// txq"), so it runs on its own thread and the hub sleeps after 1 s at most.
fn stop_wifi() {
    GOING_TO_SLEEP.store(true, Relaxed);
    let (tx, rx) = std::sync::mpsc::channel();
    let spawned = std::thread::Builder::new().name("wifi-stop".into()).stack_size(4096).spawn(move || {
        // SAFETY: plain ESP-IDF call; harmless when Wi-Fi was never started.
        let rc = unsafe { sys::esp_wifi_stop() };
        let _ = tx.send(rc);
    });
    if spawned.is_err() {
        return;
    }
    match rx.recv_timeout(std::time::Duration::from_secs(1)) {
        Ok(rc) if rc != sys::ESP_OK => info!("Wi-Fi stop: {rc}"),
        Ok(_) => {}
        Err(_) => log::warn!("Wi-Fi stop did not return within 1 s: sleeping anyway"),
    }
}

/// Enter deep sleep; does not return. Call `Board::prepare_sleep` first.
pub fn deep_sleep(motion_wire: bool) -> ! {
    deep_sleep_for(motion_wire, None)
}

/// The CPU runs at 240 MHz while there is work and drops to 80 MHz when every
/// task waits (the UI sleeps most of each frame): about -4 mA awake (PPK2,
/// 2026-11-27). The drivers hold the clock up while they need it.
pub fn cpu_scaling() {
    cpu_min(80);
}

/// The lowest CPU clock the scaling may pick (80, 160 or 240 MHz; console `cpu`).
pub fn cpu_min(mhz: i32) {
    let c = sys::esp_pm_config_t { max_freq_mhz: 240, min_freq_mhz: mhz, light_sleep_enable: false };
    // SAFETY: plain ESP-IDF call with a valid config that outlives it.
    let rc = unsafe { sys::esp_pm_configure((&c as *const sys::esp_pm_config_t).cast()) };
    if rc != sys::ESP_OK {
        log::warn!("CPU clock scaling: {rc}");
    }
}

/// Deep sleep that also wakes after `timer_s` seconds (console `sleep <s>`, for
/// repeating sleep and wake on the bench).
pub fn deep_sleep_for(motion_wire: bool, timer_s: Option<u32>) -> ! {
    let mut pins = vec![REED_GPIO, TOUCH_INT_GPIO, BOOT_GPIO];
    if motion_wire {
        pins.push(MOTION_GPIO);
    }
    let mask = pins.iter().fold(0u64, |m, p| m | (1u64 << p));
    info!("deep sleep, wake on GPIO {pins:?} (any low){}", timer_s.map(|s| format!(" or after {s} s")).unwrap_or_default());
    // SAFETY: plain ESP-IDF calls; the pins are RTC-capable on the ESP32-S3.
    unsafe {
        if crate::powertest::ISOLATE.load(Relaxed) {
            sys::esp_sleep_config_gpio_isolate();
        }
        if crate::powertest::NO_RTC_PERIPH.load(Relaxed) && timer_s.is_some() {
            sys::esp_sleep_pd_config(sys::esp_sleep_pd_domain_t_ESP_PD_DOMAIN_RTC_PERIPH, sys::esp_sleep_pd_option_t_ESP_PD_OPTION_OFF);
        } else {
            // Keep the RTC pull-ups on during sleep (the reed switch pulls to ground).
            sys::esp_sleep_pd_config(sys::esp_sleep_pd_domain_t_ESP_PD_DOMAIN_RTC_PERIPH, sys::esp_sleep_pd_option_t_ESP_PD_OPTION_ON);
            for &p in &pins {
                sys::rtc_gpio_pullup_en(p);
                sys::rtc_gpio_pulldown_dis(p);
            }
            sys::esp_sleep_enable_ext1_wakeup_io(mask, sys::esp_sleep_ext1_wakeup_mode_t_ESP_EXT1_WAKEUP_ANY_LOW);
        }
        if let Some(s) = timer_s {
            sys::esp_sleep_enable_timer_wakeup(u64::from(s) * 1_000_000);
        }
        stop_wifi();
        let now = sys::board::pull_rtc_time_us();
        SLEEP_AT_HI.store((now >> 32) as u32, Relaxed);
        SLEEP_AT_LO.store(now as u32, Relaxed);
        SLEEP_FOR_S.store(timer_s.unwrap_or(0), Relaxed);
        sys::esp_deep_sleep_start();
    }
}
