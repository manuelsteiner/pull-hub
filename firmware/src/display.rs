//! UI thread start-up: the CO5300/SH8601 panel and the touch controller
//! through the `pull_board` C component; LVGL itself lives in `pull-ui`.
//! The firmware never touches LVGL types.

use std::sync::mpsc::{Receiver, Sender};

use esp_idf_svc::sys;
use log::{error, info};
use pull_core::ui::{UiCommand, UiEvent};
use pull_ui::platform::{self, DisplayConfig, Rect};

/// Partial render buffer: 44 of 448 lines (even, ~1/10 screen, 32 KB).
const LINES: usize = 44;

pub fn start(v2: bool, i2c_bus: sys::i2c_master_bus_handle_t) -> (Sender<UiCommand>, Receiver<UiEvent>) {
    let bus = i2c_bus as usize; // raw handle crosses into the UI thread
    let cfg = DisplayConfig { buffer_lines: LINES, swap_bytes: true, even_areas: true, log_fps: true };
    platform::spawn(cfg, 48 * 1024, move || {
        // SAFETY: plain C calls into our board component, on the UI thread only.
        let rc = unsafe { sys::board::pull_display_init(v2, LINES as i32) };
        if rc != sys::ESP_OK {
            error!("display init failed: {rc}");
        } else {
            crate::ota::DISPLAY_OK.store(true, std::sync::atomic::Ordering::SeqCst);
        }
        // SAFETY: the bus handle stays valid for the program's lifetime (Board keeps it).
        let rc = unsafe { sys::board::pull_touch_init(bus as *mut _, v2) };
        if rc != sys::ESP_OK {
            error!("touch init failed: {rc}");
        }
        info!("UI thread: display and touch started");
        let flush = |a: Rect, px: &[u16]| {
            let (x2, y2) = (a.x + a.w as i32 - 1, a.y + a.h as i32 - 1);
            // SAFETY: `px` holds w*h pixels and outlives the blocking call.
            let rc = unsafe { sys::board::pull_display_draw(a.x, a.y, x2, y2, px.as_ptr()) };
            if rc != sys::ESP_OK {
                error!("flush {a:?} failed: {rc}");
            }
        };
        let touch = || {
            let (mut x, mut y) = (0u16, 0u16);
            // SAFETY: plain C call with two out-pointers.
            unsafe { sys::board::pull_touch_read(&mut x, &mut y) }.then_some((x as i32, y as i32))
        };
        let backlight = |level: u8| {
            // SAFETY: plain C call on the UI thread, between flushes.
            let rc = unsafe { sys::board::pull_display_brightness(level) };
            if rc != sys::ESP_OK {
                error!("brightness {level} failed: {rc}");
            }
        };
        (flush, touch, backlight)
    })
}
