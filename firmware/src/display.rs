//! UI thread start-up. LVGL lives only in `pull-ui`'s thread; this module
//! hands it a flush function and gets back the command/event channels.
//!
//! TODO(board): the flush is a placeholder. Once the revision is known
//! (V1 SH8601 / V2 CO5300), it becomes `esp_lcd_panel_draw_bitmap` on the QSPI
//! panel (x/y rounded to even for these controllers), blocking until the
//! DMA-done callback, because lv_bevy_ecs reports `flush_ready` as soon as
//! the flush function returns.

use std::sync::mpsc::{Receiver, Sender};

use pull_core::ui::{UiCommand, UiEvent};
use pull_ui::platform::{self, DisplayConfig, Rect};

pub fn start() -> (Sender<UiCommand>, Receiver<UiEvent>) {
    let cfg = DisplayConfig { buffer_lines: 448 / 10, swap_bytes: true };
    platform::spawn(cfg, 32 * 1024, || {
        let flush = |_area: Rect, _pixels: &[u16]| {
            // TODO(board): esp_lcd_panel_draw_bitmap(panel, x, y, x + w, y + h, pixels)
        };
        let touch = || None;
        (flush, touch)
    })
}
