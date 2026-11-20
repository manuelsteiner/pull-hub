//! Reed switch on GPIO17 (milestone 4): sampled at 1 kHz in its own thread,
//! falling edges go through `pull_core::reed::ReedDetector` (100 Hz pulses,
//! 40 ms gap = closed, debounce, under 8 s = flush); valve events go to the
//! main loop.

use std::sync::mpsc::Sender;
use std::time::Duration;

use esp_idf_svc::sys;
use pull_core::reed::{ReedConfig, ReedDetector, ValveEvent};

use crate::power::REED_GPIO;

/// Milliseconds since boot (the same clock as the hub's `now`).
pub fn now_ms() -> u64 {
    // SAFETY: plain ESP-IDF call.
    (unsafe { sys::esp_timer_get_time() } / 1000) as u64
}

/// Start sampling. `woke_on_reed`: the first pulse already woke the chip.
pub fn start(tx: Sender<ValveEvent>, woke_on_reed: bool) {
    std::thread::Builder::new()
        .name("reed".into())
        .stack_size(4096)
        .spawn(move || {
            // SAFETY: plain GPIO configuration of a pin nothing else uses.
            unsafe {
                sys::rtc_gpio_deinit(REED_GPIO); // after deep sleep the pin is still an RTC GPIO
                let cfg = sys::gpio_config_t {
                    pin_bit_mask: 1u64 << REED_GPIO,
                    mode: sys::gpio_mode_t_GPIO_MODE_INPUT,
                    pull_up_en: sys::gpio_pullup_t_GPIO_PULLUP_ENABLE,
                    pull_down_en: sys::gpio_pulldown_t_GPIO_PULLDOWN_DISABLE,
                    intr_type: sys::gpio_int_type_t_GPIO_INTR_DISABLE,
                    ..Default::default()
                };
                sys::gpio_config(&cfg);
            }
            let mut det = ReedDetector::new(ReedConfig::default());
            if woke_on_reed {
                det.assume_open(now_ms());
            }
            let mut last_high = true;
            loop {
                // SAFETY: reading a configured input.
                let high = unsafe { sys::gpio_get_level(REED_GPIO) } != 0;
                let t = now_ms();
                let ev = if last_high && !high { det.pulse(t) } else { det.poll(t) };
                last_high = high;
                if let Some(e) = ev {
                    if tx.send(e).is_err() {
                        return;
                    }
                }
                std::thread::sleep(Duration::from_millis(1));
            }
        })
        .expect("spawn reed thread");
}
