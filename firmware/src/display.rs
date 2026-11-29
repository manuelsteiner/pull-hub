//! UI thread start-up: the CO5300/SH8601 panel and the touch controller
//! through the `pull_board` C component; LVGL itself lives in `pull-ui`.
//! The firmware never touches LVGL types.

use std::collections::VecDeque;
use std::sync::mpsc::{Receiver, Sender};
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::sync::Mutex;

use esp_idf_svc::sys;
use log::{error, info};
use pull_core::ui::{Theme, UiCommand, UiEvent};
use pull_ui::platform::{self, DisplayConfig, Rect};

/// Scripted touch samples from the console (`drag`), one per UI loop; they
/// win over the touch controller while there are any left.
static FAKE_TOUCH: Mutex<VecDeque<(i32, i32)>> = Mutex::new(VecDeque::new());

/// The theme the UI showed last, kept through deep sleep: the next wake builds
/// its screens in it straight away instead of in dark and then again (0.4 s
/// more before the first frame, 2026-11-29). `THEME_TAG` + 0 dark, + 1 light;
/// anything else (power on) means dark.
#[link_section = ".rtc_noinit"]
static LAST_THEME: AtomicU32 = AtomicU32::new(0);
const THEME_TAG: u32 = 0x5448_4d00;

/// Remember the theme the UI is told to show (call for every command sent).
pub fn note(cmd: &UiCommand) {
    if let UiCommand::Theme(t) = cmd {
        LAST_THEME.store(THEME_TAG + u32::from(*t == Theme::Light), Relaxed);
    }
}

/// Queue a straight drag from (x, y1) to (x, y2) in `steps` samples.
pub fn drag(x: i32, y1: i32, y2: i32, steps: u32) {
    drag_line(x, y1, x, y2, steps);
}

/// A scripted finger from (x1, y1) to (x2, y2), one sample per UI frame.
pub fn drag_line(x1: i32, y1: i32, x2: i32, y2: i32, steps: u32) {
    let mut q = FAKE_TOUCH.lock().unwrap();
    let n = steps.max(1) as i32;
    for i in 0..=n {
        q.push_back((x1 + (x2 - x1) * i / n, y1 + (y2 - y1) * i / n));
    }
}

/// Each of the two DMA buffers: 12 of 448 lines (even, 8.6 KB of internal
/// DMA RAM): one is sent to the panel while the next piece is copied into the
/// other. 22 lines left the setup hotspot without the internal RAM to let a
/// phone join (`m f assoc rsp`, 2026-11-28); the pieces are only copies of the
/// PSRAM render, so smaller ones cost little.
const LINES: usize = 12;
/// LVGL renders the whole screen in one pass into a buffer in PSRAM (330 KB);
/// it is copied to the panel in LINES-line pieces. Measured 2026-11-28: a full
/// screen took ~70 ms in 22-line strips (LVGL walks every object once per
/// strip), ~47 ms in 56-line strips.
const RENDER_LINES: usize = 448;
/// The UI thread's stack. Its peak was ~19 KB with six theme rebuilds once
/// the screens were boxed (console `stack`, 2026-11-28); 48 KB left the setup
/// hotspot's server without the internal RAM for its task.
pub const UI_STACK: usize = 36 * 1024;

pub fn start(v2: bool, i2c_bus: sys::i2c_master_bus_handle_t) -> (Sender<UiCommand>, Receiver<UiEvent>) {
    let bus = i2c_bus as usize; // raw handle crosses into the UI thread
    if LAST_THEME.load(Relaxed) == THEME_TAG + 1 {
        info!("UI: starts in the light theme (the last one shown)");
        pull_ui::theme::color::set_theme(Theme::Light);
    }
    let cfg = DisplayConfig { buffer_lines: LINES, swap_bytes: true, even_areas: true, log_fps: true, render_lines: RENDER_LINES };
    // The UI thread runs on core 1 (Wi-Fi and BLE are pinned to core 0) above
    // the other app threads (priority 5): animations are what the user sees.
    // The pthread config applies to threads created by this one, so restore
    // the default right after.
    // SAFETY: plain ESP-IDF calls with a valid config struct.
    unsafe {
        let mut c = sys::esp_pthread_get_default_config();
        c.prio = 8;
        c.pin_to_core = 1;
        sys::esp_pthread_set_cfg(&c);
    }
    let ui = platform::spawn(cfg, UI_STACK, move || {
        crate::diag::set_ui_task();
        // SAFETY: plain C calls into our board component, on the UI thread only.
        let rc = unsafe { sys::board::pull_display_init(v2, LINES as i32) };
        let buffers = if rc != sys::ESP_OK {
            error!("display init failed: {rc}");
            None
        } else {
            crate::ota::DISPLAY_OK.store(true, std::sync::atomic::Ordering::SeqCst);
            // SAFETY: after a successful init both buffers exist, hold
            // `pixels` u16s each, are never freed and are used by nothing but
            // LVGL (rendering) and the panel driver (sending, via `flush`).
            unsafe {
                let n = sys::board::pull_display_buffer_pixels();
                let (a, b) = (sys::board::pull_display_buffer(0), sys::board::pull_display_buffer(1));
                Some((std::slice::from_raw_parts_mut(a, n), std::slice::from_raw_parts_mut(b, n)))
            }
        };
        // SAFETY: the bus handle stays valid for the program's lifetime (Board keeps it).
        let rc = unsafe { sys::board::pull_touch_init(bus as *mut _, v2) };
        if rc != sys::ESP_OK {
            error!("touch init failed: {rc}");
        }
        info!("UI thread: display and touch started");
        let flush = |a: Rect, px: &[u16]| {
            let (x2, y2) = (a.x + a.w as i32 - 1, a.y + a.h as i32 - 1);
            // SAFETY: `px` holds w*h pixels: one of the two DMA buffers (sent
            // without a copy while LVGL renders into the other; the next draw
            // waits for this one) or, on the host path, a slice copied first.
            let rc = unsafe { sys::board::pull_display_draw(a.x, a.y, x2, y2, px.as_ptr()) };
            if rc != sys::ESP_OK {
                error!("flush {a:?} failed: {rc}");
            }
        };
        let touch = || {
            if let Some(p) = FAKE_TOUCH.lock().unwrap().pop_front() {
                return Some(p);
            }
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
        (flush, touch, backlight, buffers)
    });
    // SAFETY: as above.
    unsafe {
        let c = sys::esp_pthread_get_default_config();
        sys::esp_pthread_set_cfg(&c);
    }
    ui
}
