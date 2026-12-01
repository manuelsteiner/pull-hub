//! The hub's log for the server (`POST /hub/logs`, `docs/hub-api.md`): the
//! last 64 KB of log lines in PSRAM and their last 2 KB in RTC memory (kept
//! through a crash restart), in `pull_board`. This logger prints each line
//! as ESP-IDF's does and copies it there; ESP-IDF's own lines are copied by
//! a hook. The server asks with `logs_wanted` in its state; after a crash
//! restart the hub sends once by itself, with the core dump's summary.

use std::io::Write;

use esp_idf_svc::sys;
use log::{Level, LevelFilter, Log, Metadata, Record};
use pull_core::logtext;

struct HubLogger;

static LOGGER: HubLogger = HubLogger;

impl Log for HubLogger {
    fn enabled(&self, m: &Metadata) -> bool {
        // esp32-nimble's own lines (an "unhandled event" and an MTU line on
        // every Micra visit) filled the 64 KB in 5 minutes: errors only.
        // Our ble/micra modules say what matters.
        if m.target().starts_with("esp32_nimble") {
            return m.level() <= Level::Error;
        }
        m.level() <= Level::Info
    }

    fn log(&self, r: &Record) {
        if !self.enabled(r.metadata()) {
            return;
        }
        if r.level() <= Level::Warn {
            crate::soak::note_warning(r);
        }
        let l = match r.level() {
            Level::Error => 'E',
            Level::Warn => 'W',
            Level::Info => 'I',
            Level::Debug => 'D',
            Level::Trace => 'V',
        };
        // SAFETY: plain ESP-IDF call.
        let ms = unsafe { sys::esp_log_timestamp() };
        let line = format!("{l} ({ms}) {}: {}\n", r.target(), r.args());
        let _ = std::io::stdout().lock().write_all(line.as_bytes());
        // SAFETY: the pointer and length describe `line`, alive for the call.
        unsafe { sys::board::pull_log_append(line.as_ptr().cast(), line.len()) };
    }

    fn flush(&self) {}
}

/// Call first thing in main: the buffer, the hook and this logger.
pub fn init() {
    // SAFETY: plain C call into our board component, once at start-up.
    let rc = unsafe { sys::board::pull_log_init() };
    let _ = log::set_logger(&LOGGER);
    log::set_max_level(LevelFilter::Info);
    // NimBLE's host logs every GATT procedure at info: warnings only.
    // SAFETY: plain ESP-IDF call with a NUL-terminated tag.
    unsafe { sys::esp_log_level_set(c"NimBLE".as_ptr(), sys::esp_log_level_t_ESP_LOG_WARN) };
    if rc != sys::ESP_OK {
        log::warn!("log buffer: {rc}; logs for the server stay empty");
    }
}

/// Whether this boot follows a crash (panic or watchdog).
pub fn after_crash() -> bool {
    // SAFETY: plain ESP-IDF call.
    let r = unsafe { sys::esp_reset_reason() };
    matches!(
        r,
        sys::esp_reset_reason_t_ESP_RST_PANIC
            | sys::esp_reset_reason_t_ESP_RST_INT_WDT
            | sys::esp_reset_reason_t_ESP_RST_TASK_WDT
            | sys::esp_reset_reason_t_ESP_RST_WDT
    )
}

/// What the core dump in flash says about the crash, if there is one.
fn core_dump() -> Option<String> {
    // SAFETY: plain ESP-IDF calls; the buffers outlive them.
    unsafe {
        if sys::esp_core_dump_image_check() != sys::ESP_OK {
            return None;
        }
        let mut out = String::new();
        let mut reason = [0u8; 200];
        if sys::esp_core_dump_get_panic_reason(reason.as_mut_ptr().cast(), reason.len()) == sys::ESP_OK {
            let end = reason.iter().position(|b| *b == 0).unwrap_or(reason.len());
            out.push_str(&format!("panic: {}\n", String::from_utf8_lossy(&reason[..end])));
        }
        let mut s = sys::esp_core_dump_summary_t::default();
        if sys::esp_core_dump_get_summary(&mut s) == sys::ESP_OK {
            let task: Vec<u8> = s.exc_task.iter().take_while(|c| **c != 0).copied().collect();
            let bt = &s.exc_bt_info;
            let n = (bt.depth as usize).min(bt.bt.len());
            let frames: Vec<String> = bt.bt[..n].iter().map(|pc| format!("0x{pc:08x}")).collect();
            out.push_str(&format!(
                "task {}, pc 0x{:08x}, exception cause {}, address 0x{:08x}\nbacktrace{}: {}\n",
                String::from_utf8_lossy(&task),
                s.exc_pc,
                s.ex_info.exc_cause,
                s.ex_info.exc_vaddr,
                if bt.corrupted { " (corrupted)" } else { "" },
                frames.join(" ")
            ));
        }
        Some(out)
    }
}

/// The core dump was sent: the next crash may write a new one.
pub fn core_dump_sent() {
    // SAFETY: plain ESP-IDF call.
    unsafe { sys::esp_core_dump_image_erase() };
}

/// The text to send: header, the crash section after a crash restart, then
/// the log. `secrets` are removed wherever they appear.
pub fn collect(reason: &str, secrets: &[&str]) -> Vec<u8> {
    // SAFETY: plain ESP-IDF calls (read-only statistics).
    let (reset, up_ms, internal, block, psram) = unsafe {
        let internal = sys::MALLOC_CAP_INTERNAL | sys::MALLOC_CAP_8BIT;
        (
            sys::esp_reset_reason(),
            sys::esp_log_timestamp(),
            sys::heap_caps_get_free_size(internal),
            sys::heap_caps_get_largest_free_block(internal),
            sys::heap_caps_get_free_size(sys::MALLOC_CAP_SPIRAM),
        )
    };
    let header = format!(
        "PULL hub {}, {reason}\nup {} s, reset reason {reset}\nRAM: internal {} KB free (largest {} KB), PSRAM {} KB free\n",
        crate::ota::version(),
        up_ms / 1000,
        internal / 1024,
        block / 1024,
        psram / 1024
    );
    let crash = after_crash().then(|| {
        let mut c = core_dump().unwrap_or_else(|| "no core dump (it did not fit, or was sent already)\n".into());
        let mut tail = vec![0u8; 2048];
        // SAFETY: `tail` holds 2048 bytes.
        let n = unsafe { sys::board::pull_log_prev_tail(tail.as_mut_ptr().cast(), tail.len()) };
        c.push_str("last lines:\n");
        c.push_str(&String::from_utf8_lossy(&tail[..n]));
        c
    });
    let mut log = vec![0u8; logtext::MAX];
    // SAFETY: `log` holds MAX bytes.
    let n = unsafe { sys::board::pull_log_read(log.as_mut_ptr().cast(), log.len()) };
    log.truncate(n);
    logtext::assemble(&header, crash.as_deref(), &log, secrets)
}
