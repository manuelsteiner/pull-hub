//! Display, tick and thread setup, so the firmware never touches LVGL types.
//! The caller provides a flush function that receives plain RGB565 pixels.

use std::sync::mpsc::{channel, Receiver, Sender};

use embedded_graphics::pixelcolor::{IntoStorage, Rgb565};
use lv_bevy_ecs::display::{Display, DrawBuffer};
use lv_bevy_ecs::functions::{lv_init, lv_tick_set_cb};
use lv_bevy_ecs::support::LvRgb565;

use crate::screens::logo::Renderer;
use crate::{theme, Ui, UiCommand, UiEvent};

/// A screen area being flushed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: u32,
    pub h: u32,
}

pub struct DisplayConfig {
    /// Lines in the partial render buffer (the board: 1/10 screen in internal RAM).
    pub buffer_lines: usize,
    /// Swap the two bytes of each pixel (SPI/QSPI panels expect big-endian RGB565).
    pub swap_bytes: bool,
    /// Align flush areas to even start / odd end coordinates (CO5300, SH8601).
    pub even_areas: bool,
    /// Log the frame rate every 5 s while frames are drawn.
    pub log_fps: bool,
}

/// `lv_init`, tick source and the display. Must run on the UI thread.
/// `flush` returns once the pixels are on their way and the slice may be reused.
pub fn init(cfg: DisplayConfig, tick: impl Fn() -> u32 + 'static, mut flush: impl FnMut(Rect, &[u16]) + 'static) {
    lv_init();
    lv_tick_set_cb(tick);
    let (w, h) = (theme::W as usize, theme::H as usize);
    let mut display = Display::new(w, h);
    if cfg.even_areas {
        crate::lvx::add_even_rounder(&mut display);
    }
    let mut scratch: Vec<u16> = Vec::with_capacity(w * cfg.buffer_lines);
    let swap = cfg.swap_bytes;
    let log_fps = cfg.log_fps;
    let mut frames = 0u32;
    let mut since = std::time::Instant::now();
    display.register(DrawBuffer::<LvRgb565>::new(w, cfg.buffer_lines), move |r| {
        scratch.clear();
        scratch.extend(r.colors.iter().map(|&c| {
            let v = Rgb565::from(c).into_storage();
            if swap { v.swap_bytes() } else { v }
        }));
        let rect = Rect { x: r.rectangle.top_left.x, y: r.rectangle.top_left.y, w: r.rectangle.size.width, h: r.rectangle.size.height };
        flush(rect, &scratch);
        if log_fps && r.display.flush_is_last() {
            frames += 1;
            let dt = since.elapsed();
            if dt.as_secs() >= 5 {
                log::info!("UI: {:.1} frames/s", frames as f32 / dt.as_secs_f32());
                frames = 0;
                since = std::time::Instant::now();
            }
        }
    });
}

/// Start the UI thread (LVGL lives only there). Returns the command sender and
/// the event receiver. `make_io` runs on the UI thread and builds the flush
/// function, the touch reader and the backlight setter (so they may own
/// non-`Send` driver handles). The touch reader returns `Some((x, y))` while a
/// finger is down; the backlight setter takes the panel's 0x51 value.
pub fn spawn<M, F, T, B>(cfg: DisplayConfig, stack: usize, make_io: M) -> (Sender<UiCommand>, Receiver<UiEvent>)
where
    M: FnOnce() -> (F, T, B) + Send + 'static,
    F: FnMut(Rect, &[u16]) + 'static,
    T: FnMut() -> Option<(i32, i32)> + 'static,
    B: FnMut(u8) + 'static,
{
    let (cmd_tx, cmd_rx) = channel();
    let (ev_tx, ev_rx) = channel();
    std::thread::Builder::new()
        .name("ui".into())
        .stack_size(stack)
        .spawn(move || {
            let t0 = std::time::Instant::now();
            let now = move || t0.elapsed().as_millis() as u32;
            let (flush, touch, backlight) = make_io();
            init(cfg, now, flush);
            let ui = Ui::new(Renderer::Vector);
            crate::run(ui, cmd_rx, ev_tx, now, touch, backlight);
        })
        .expect("spawn ui thread");
    (cmd_tx, ev_rx)
}
