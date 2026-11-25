//! Over-the-air updates (milestone 8) with automatic rollback.
//!
//! - Download in the background while idle (`net`): the signed manifest from
//!   the update host (`pull_core::update`), then the image into the other OTA
//!   slot; verify size and SHA-256, `esp_ota_end` without changing the boot slot.
//! - Only a higher build is installed, never one that was rolled back once.
//! - Install when going to sleep (or on "Install now"): set the boot slot and
//!   restart. The new image boots in PENDING_VERIFY and runs a self-test:
//!   display, Wi-Fi and BLE must come up within 90 s, then it marks itself
//!   valid. Otherwise it marks itself invalid and the bootloader rolls back.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use esp_idf_svc::ota::EspOta;
use esp_idf_svc::sys::{self, EspError};
use log::{info, warn};
use sha2::{Digest, Sha256};

use crate::settings::Settings;

pub const READY_VERSION: &str = "ota_ready";
/// Build of the downloaded image (with `READY_VERSION`).
pub const READY_BUILD: &str = "ota_ready_b";
/// Build being installed; still set at the next boot only if it was rolled back.
const TRYING: &str = "ota_trying";
/// A build that was rolled back once: never installed again.
pub const BLOCKED: &str = "ota_blocked";
pub const AFTER_INSTALL: &str = "ota_after";
pub const UPDATED_TO: &str = "updated_to";
pub const SELF_TEST_MS: u64 = 90_000;
/// A download waits while the screen was touched this recently...
const TOUCH_QUIET_MS: u32 = 3_000;
/// ...but never longer than this at a time (the server keeps the connection).
const PAUSE_MAX_MS: u32 = 20_000;

/// Set by the subsystems the self-test waits for.
pub static DISPLAY_OK: AtomicBool = AtomicBool::new(false);
pub static WIFI_OK: AtomicBool = AtomicBool::new(false);
pub static BLE_OK: AtomicBool = AtomicBool::new(false);

/// The release signing key's public half (`keys/hub-ota.pub.pem`).
pub const PUBLIC_KEY: &str = include_str!("../../keys/hub-ota.pub.pem");

pub fn version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

/// `[package.metadata.ota] build` in Cargo.toml: goes up with every release.
pub fn build() -> u32 {
    env!("PULL_BUILD").parse().expect("PULL_BUILD")
}

/// At boot: a build we tried to install that is not running was rolled back
/// (self-test failed, or it crashed before marking itself valid). Block it.
pub fn note_rollback(settings: &mut Settings) {
    let Some(tried) = settings.get_u32(TRYING) else { return };
    if tried != build() {
        warn!("OTA: build {tried} was rolled back, blocked");
        settings.set_u32(BLOCKED, tried);
        settings.remove(TRYING);
    }
}

pub fn blocked(settings: &Settings) -> Option<u32> {
    settings.get_u32(BLOCKED)
}

/// The running image has not been confirmed yet (first boot after an update).
pub fn pending_verify() -> bool {
    let mut state: sys::esp_ota_img_states_t = 0;
    // SAFETY: plain ESP-IDF queries.
    unsafe {
        let running = sys::esp_ota_get_running_partition();
        sys::esp_ota_get_state_partition(running, &mut state) == sys::ESP_OK
            && state == sys::esp_ota_img_states_t_ESP_OTA_IMG_PENDING_VERIFY
    }
}

pub fn self_test_passed() -> bool {
    DISPLAY_OK.load(Ordering::SeqCst) && WIFI_OK.load(Ordering::SeqCst) && BLE_OK.load(Ordering::SeqCst)
}

pub fn mark_valid(settings: &mut Settings) {
    settings.remove(TRYING);
    match EspOta::new().and_then(|mut o| o.mark_running_slot_valid()) {
        Ok(()) => info!("OTA: image {} marked valid", version()),
        Err(e) => warn!("OTA: mark valid failed: {e}"),
    }
}

pub fn rollback() -> ! {
    warn!("OTA: self-test failed, rolling back");
    // SAFETY: plain ESP-IDF call; reboots into the previous image.
    unsafe { sys::esp_ota_mark_app_invalid_rollback_and_reboot() };
    // Only returns if there is no previous image to roll back to.
    unsafe { sys::esp_restart() }
}

/// Write `body` (the app image) into the update slot and verify it. `busy`
/// aborts the download (a shot started). Does not change the boot slot.
pub fn download(
    mut body: impl FnMut(&mut [u8]) -> Result<usize, String>,
    size: u64,
    sha256_hex: &str,
    busy: &AtomicBool,
    touched_at: &AtomicU32,
) -> Result<(), String> {
    let mut ota = EspOta::new().map_err(|e| e.to_string())?;
    // Erase sector by sector while writing: erasing the whole 7 MB slot up
    // front blocks a CPU long enough to trip the task watchdog.
    let mut update = ota.initiate_update_with_known_size(sys::OTA_WITH_SEQUENTIAL_WRITES as usize).map_err(|e| e.to_string())?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 4096];
    let mut total = 0u64;
    loop {
        if busy.load(Ordering::SeqCst) {
            return Err("aborted: hub busy".into()); // dropping `update` aborts it
        }
        // Erasing and writing flash stalls both cores (and so the UI): wait
        // while the screen is in use, at most 20 s at a time so the server
        // does not drop the connection.
        let mut waited = 0;
        while waited < PAUSE_MAX_MS && (crate::reed::now_ms() as u32).wrapping_sub(touched_at.load(Ordering::Relaxed)) < TOUCH_QUIET_MS {
            std::thread::sleep(std::time::Duration::from_millis(100));
            waited += 100;
        }
        let n = body(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        update.write(&buf[..n]).map_err(|e| e.to_string())?;
        total += n as u64;
    }
    let digest = hasher.finalize();
    let hex: String = digest.iter().map(|b| format!("{b:02x}")).collect();
    if total != size || !hex.eq_ignore_ascii_case(sha256_hex) {
        return Err(format!("image check failed: {total} bytes (want {size}), sha256 {hex}"));
    }
    update.finish().map_err(|e| e.to_string())?;
    info!("OTA: {total} bytes written and verified");
    Ok(())
}

/// Activate the downloaded image and restart into its self-test.
/// `after`: "sleep" (installed while going to sleep) or "wake" (Install now).
pub fn install(settings: &mut Settings, after: &str) -> Result<(), EspError> {
    // SAFETY: plain ESP-IDF calls on the partition table.
    unsafe {
        let next = sys::esp_ota_get_next_update_partition(core::ptr::null());
        if next.is_null() {
            return Err(EspError::from_infallible::<{ sys::ESP_ERR_NOT_FOUND }>());
        }
        sys::esp!(sys::esp_ota_set_boot_partition(next))?;
    }
    settings.set_str(AFTER_INSTALL, after);
    if let Some(b) = settings.get_u32(READY_BUILD) {
        settings.set_u32(TRYING, b);
    }
    settings.remove(READY_VERSION);
    settings.remove(READY_BUILD);
    info!("OTA: installing, restart ({after} afterwards)");
    // SAFETY: plain ESP-IDF call.
    unsafe { sys::esp_restart() }
}
