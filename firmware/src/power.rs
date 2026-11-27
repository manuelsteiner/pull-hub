//! Deep sleep and wake-up (milestone 3): EXT1, all sources active low
//! (ANY_LOW): reed switch GPIO17, touch interrupt GPIO21, BOOT GPIO0, and
//! GPIO18 when the expander's INT pin is wired to it (wake on motion).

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

/// Enter deep sleep; does not return. Call `Board::prepare_sleep` first.
pub fn deep_sleep(motion_wire: bool) -> ! {
    deep_sleep_for(motion_wire, None)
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
        // Keep the RTC pull-ups on during sleep (the reed switch pulls to ground).
        sys::esp_sleep_pd_config(sys::esp_sleep_pd_domain_t_ESP_PD_DOMAIN_RTC_PERIPH, sys::esp_sleep_pd_option_t_ESP_PD_OPTION_ON);
        for &p in &pins {
            sys::rtc_gpio_pullup_en(p);
            sys::rtc_gpio_pulldown_dis(p);
        }
        sys::esp_sleep_enable_ext1_wakeup_io(mask, sys::esp_sleep_ext1_wakeup_mode_t_ESP_EXT1_WAKEUP_ANY_LOW);
        if let Some(s) = timer_s {
            sys::esp_sleep_enable_timer_wakeup(u64::from(s) * 1_000_000);
        }
        // ESP-IDF requires Wi-Fi stopped before deep sleep: otherwise its task
        // may be switching the radio off at the same moment (an interrupt
        // watchdog in esp_phy_disable, 2026-11-27). Harmless when not started.
        let _ = sys::esp_wifi_stop();
        sys::esp_deep_sleep_start();
    }
}
