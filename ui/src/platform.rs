//! Display, tick and thread setup, so the firmware never touches LVGL types.
//! The caller provides a flush function that receives plain RGB565 pixels.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::Instant;

use lv_bevy_ecs::display::{Display, DrawBuffer};
use lv_bevy_ecs::functions::{lv_init, lv_tick_set_cb};
use lv_bevy_ecs::support::LvRgb565;

use crate::screens::logo::Renderer;
use crate::{theme, Ui, UiCommand, UiEvent};

/// Microseconds spent in `Ui::update` and in `lv_timer_handler` (render and
/// flush), summed by `run` for the frame-rate log.
pub(crate) static UPDATE_US: AtomicU32 = AtomicU32::new(0);
pub(crate) static HANDLER_US: AtomicU32 = AtomicU32::new(0);
/// The last frame's flushed pixels and flush time (bench, `SLOW_LOG`).
static FRAME_PX: AtomicU32 = AtomicU32::new(0);
static FRAME_FLUSH_US: AtomicU32 = AtomicU32::new(0);
static FRAME_DONE: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(true);

/// Pixels flushed and flush time of the last whole frame.
pub(crate) fn frame_area() -> (u32, u32) {
    (FRAME_PX.load(Ordering::Relaxed), FRAME_FLUSH_US.load(Ordering::Relaxed))
}

/// Log this many of the next invalidated areas (a debugging aid: what
/// makes LVGL redraw when nothing should change).
pub static LOG_INVALIDATED: AtomicU32 = AtomicU32::new(0);

/// Log this many of the next touch-downs and taps (where the controller
/// says the finger is; a debugging aid for hit areas).
pub static LOG_TOUCHES: AtomicU32 = AtomicU32::new(0);

/// A screen area being flushed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: u32,
    pub h: u32,
}

pub struct DisplayConfig {
    /// Lines in the partial render buffer (host only; the board passes its own buffers).
    pub buffer_lines: usize,
    /// Swap the two bytes of each pixel (SPI/QSPI panels expect big-endian RGB565).
    pub swap_bytes: bool,
    /// Align flush areas to even start / odd end coordinates (CO5300, SH8601).
    pub even_areas: bool,
    /// Log the frame rate every 5 s while frames are drawn.
    pub log_fps: bool,
    /// With the board's DMA buffers: LVGL renders this many lines at a time
    /// into a buffer of its own (PSRAM) and the pieces are copied into the DMA
    /// buffers (`lvx::register_staged`); 0: render straight into them.
    pub render_lines: usize,
}

/// Two render buffers in DMA-capable RAM, owned by the display driver.
pub type Buffers = (&'static mut [u16], &'static mut [u16]);

/// Frame rate and where the time goes, logged every 5 s.
struct Stats {
    on: bool,
    frames: u32,
    since: Instant,
    pixels: u64,
    flush_us: u64,
}

impl Stats {
    fn new(on: bool) -> Stats {
        Stats { on, frames: 0, since: Instant::now(), pixels: 0, flush_us: 0 }
    }

    fn record(&mut self, area: Rect, flush_us: u64, last: bool) {
        // Per frame (for slow-frame logs): restart the sums after a last area.
        if FRAME_DONE.swap(last, Ordering::Relaxed) {
            FRAME_PX.store(0, Ordering::Relaxed);
            FRAME_FLUSH_US.store(0, Ordering::Relaxed);
        }
        FRAME_PX.fetch_add(area.w * area.h, Ordering::Relaxed);
        FRAME_FLUSH_US.fetch_add(flush_us as u32, Ordering::Relaxed);
        self.pixels += u64::from(area.w) * u64::from(area.h);
        self.flush_us += flush_us;
        if !self.on || !last {
            return;
        }
        self.frames += 1;
        let dt = self.since.elapsed();
        if dt.as_secs() < 5 {
            return;
        }
        let n = self.frames;
        let per = |us: u64| us as f32 / 1000.0 / n as f32;
        let update = u64::from(UPDATE_US.swap(0, Ordering::Relaxed));
        let handler = u64::from(HANDLER_US.swap(0, Ordering::Relaxed));
        log::info!(
            "UI: {:.1} frames/s; per frame: {} px, update {:.1} ms, LVGL {:.1} ms (of it in flush {:.1})",
            n as f32 / dt.as_secs_f32(),
            self.pixels / u64::from(n),
            per(update),
            per(handler),
            per(self.flush_us)
        );
        *self = Stats::new(true);
    }
}

/// `lv_init`, tick source and the display. Must run on the UI thread.
/// Without `buffers`, LVGL renders into its own buffer and `flush` must not
/// return before the pixels are sent. With `buffers`, LVGL renders into them
/// alternately and `flush` may return while they are being sent, as long as
/// it first waits for the previous flush (see `lvx::register_double_buffered`).
pub fn init(cfg: DisplayConfig, tick: impl Fn() -> u32 + 'static, buffers: Option<Buffers>, mut flush: impl FnMut(Rect, &[u16]) + 'static) {
    lv_init();
    lv_tick_set_cb(tick);
    let (w, h) = (theme::W as usize, theme::H as usize);
    let mut display = Display::new(w, h);
    if cfg.even_areas {
        crate::lvx::add_even_rounder(&mut display);
    }
    let mut stats = Stats::new(cfg.log_fps);
    if let Some((a, b)) = buffers {
        if cfg.render_lines > 0 {
            // A large render buffer: PSRAM (plain allocations go there first).
            let render: &'static mut [u16] = Box::leak(vec![0u16; w * cfg.render_lines].into_boxed_slice());
            crate::lvx::register_staged(&mut display, render, (a, b), cfg.swap_bytes, move |area, px, last| {
                let t = Instant::now();
                flush(area, px);
                stats.record(area, t.elapsed().as_micros() as u64, last);
            });
            return;
        }
        crate::lvx::register_double_buffered(&mut display, a, b, cfg.swap_bytes, move |area, px, last| {
            let t = Instant::now();
            flush(area, px);
            stats.record(area, t.elapsed().as_micros() as u64, last);
        });
        return;
    }
    let mut scratch: Vec<u16> = Vec::with_capacity(w * cfg.buffer_lines);
    let swap = cfg.swap_bytes;
    display.register(DrawBuffer::<LvRgb565>::new(w, cfg.buffer_lines), move |r| {
        let t = Instant::now();
        let words = crate::lvx::rgb565_words(r.colors);
        scratch.clear();
        if swap {
            scratch.extend(words.iter().map(|v| v.swap_bytes()));
        } else {
            scratch.extend_from_slice(words);
        }
        let area = Rect { x: r.rectangle.top_left.x, y: r.rectangle.top_left.y, w: r.rectangle.size.width, h: r.rectangle.size.height };
        flush(area, &scratch);
        stats.record(area, t.elapsed().as_micros() as u64, r.display.flush_is_last());
    });
}

/// Start the UI thread (LVGL lives only there). Returns the command sender and
/// the event receiver. `make_io` runs on the UI thread and builds the flush
/// function, the touch reader and the backlight setter (so they may own
/// non-`Send` driver handles) and returns the driver's render buffers, if any.
/// The touch reader returns `Some((x, y))` while a finger is down; the
/// backlight setter takes the panel's 0x51 value.
pub fn spawn<M, F, T, B>(cfg: DisplayConfig, stack: usize, make_io: M) -> (Sender<UiCommand>, Receiver<UiEvent>)
where
    M: FnOnce() -> (F, T, B, Option<Buffers>) + Send + 'static,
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
            let (flush, touch, backlight, buffers) = make_io();
            init(cfg, now, buffers, flush);
            // On the heap: a theme rebuild builds a second Ui, and two on
            // the stack overflowed its 48 KB (0.1.33 kitchen hub, 2026-11-28).
            let ui = Box::new(Ui::new(Renderer::Vector));
            crate::run(ui, cmd_rx, ev_tx, now, touch, backlight);
        })
        .expect("spawn ui thread");
    (cmd_tx, ev_rx)
}
