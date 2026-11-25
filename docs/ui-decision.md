# UI decision: Rust with lv_bevy_ecs

Status: provisional pass, 2026-11-20. The board has not arrived, so the last gate is the frame rate on the real panel (milestone 6).

## Outcome

Keep the UI in Rust on `lv_bevy_ecs` without its ECS. All three trial effects match the prototype closely, the crate cross-compiles for `xtensa-esp32s3-espidf`, and our UI code has four `unsafe` blocks, all in one file. The drop logo does not use LVGL's vector API. We draw it with a small rasterizer of our own, which replaced tiny-skia after the Xtensa compiler crashed on tiny-skia.

The C + LVGL fallback is not needed now. The interface (`pull_core::ui::UiCommand` and `UiEvent`) has no LVGL types in it, so the fallback stays open if the board disappoints.

## Versions (pinned)

| Piece | Version |
|---|---|
| `lv_bevy_ecs` | `=0.12.0`, `default-features = false` (no `bevy_ecs`) |
| `lightvgl-sys` | 9.5.5, via lv_bevy_ecs |
| LVGL | 9.5.0, vendored by lightvgl-sys, built with `cc` |
| Font | Inter 4.1 (OFL), `tnum` frozen in, Latin subset, rendered by LVGL's `tiny_ttf` |
| Rust host / esp toolchain | 1.100.0 / 1.97.0 (espup 0.19) |

Version 0.12.0 has no `no_ecs` feature any more. ECS became the opt-in `ecs` feature, so "no ECS" now means `default-features = false`.

## The three effects

Frames are in `ui/trial-frames/` (20 fps, `cargo run --release -p pull-ui --example trial -- all`). Side-by-side sheets against the prototype are in `docs/ui-trial/`. I captured the prototype frames in a browser with a virtual clock that pauses every CSS animation at the same millisecond as the LVGL frame.

1. **Shot screen, warm path.** It matches. The paddle sits at 35°, swings to -35° with the overshoot curve over 700 ms, and peaks near -45° before it settles. The label turns green over 400 ms. 1.6 s later the paddle fades and shrinks while the clock grows from 0.45 to full size over 900 ms. The clock uses tabular digits with "s" on the baseline. The one visible difference is the typeface. The browser shows its system font; the board uses Inter. The cold path (woke on the reed switch) shows "Timing", then the mini paddle hint when the Stopper reports brewing, swings it green on the latch and fades to "Stopping at" 1.5 s later; when the Stopper only reconnects after the latch it goes straight to "Stopping at" (`cold-shot`, `cold-late` frames).
2. **Drop logo draw-in and countdown drain.** It works, with SVG-exact dash-offset timing. I tried the options in the order you gave.
   - The LVGL vector API with ThorVG does not link. `lightvgl-sys` compiles only `.c` files and ThorVG is C++, so `tvg_*` symbols are missing. Making it work means compiling ThorVG ourselves. Its 45 sources come to about 200 KB of code at `-Os` before section garbage collection.
   - A growing polyline drawn with `lv_line` works and looks acceptable. LVGL's software line renderer uses whole pixels and whole widths, so the 2.3 px outline becomes 2 px and curves wobble a little. Compare `ui/trial-frames/wake-lines` with `wake-vector`.
   - A growing polyline drawn by our own anti-aliased rasterizer into an LVGL canvas is the one we use. It handles sub-pixel widths, the filled paddle wedge (the black fill hides the cap ribs, as in the SVG) and the 1.5 px countdown stroke. Pre-rendered frames were not needed.
3. **Bean carousel.** It matches. The name slides 44 px and fades over 180 ms with ease-in, the new card comes in over 340 ms with ease-out, tag and origin move at 0.55x, and the weight counts over 320 ms with ease-out cubic. (Later changed: the whole column, weight and bag included, now moves as one card; see the design spec.) The page dots resize, and the anchor shows as a hollow ring. The done screen uses the same motion (`common::Slide`) for a bean correction after a shot: only the name slides, the yield prefix stays, and the countdown restarts (`done-swipe` frames).

All timing comes from `ui/src/motion.rs`, a CSS-exact `cubic-bezier` solver. LVGL's own animations are not used. The UI sets object properties every frame and LVGL retains and renders the objects. This makes host frames deterministic and identical to the board, and the curves have unit tests.

## Pass criteria

| Criterion | Result |
|---|---|
| Effects reproduce the prototype | Yes, all three. See the deviations below. |
| Readable, little `unsafe` | Yes. Four `unsafe` blocks, all in `ui/src/lvx.rs` (font loading, text width, refresh-now), each with a SAFETY note. Screens are safe Rust. `core/` has `#![forbid(unsafe_code)]`. |
| Builds for `xtensa-esp32s3-espidf` | Yes, compile only. The app image is 1,001,776 bytes (13.7% of a 7 MB OTA slot). The skeleton without UI was 463,344, so the UI costs about 538 KB, of which LVGL with all widgets enabled is the bulk and the fonts are 67 KB. |
| LVGL 9.5 with the board's display stack | Plausible, with two caveats below. |

## Caveats, honestly

- **Some "safe" binding functions are not sound.** `Line::set_points(&lv_point_precise_t, n)` and `Canvas::set_buffer(Void, ..)` are safe functions, but LVGL keeps the raw pointer. Passing a stack array compiles and then reads freed memory. Our wrappers (`Stroke`, `VCanvas` in `lvx.rs`) own those buffers and never delete their widgets. Any new widget that keeps a pointer needs the same care.
- **The flush is synchronous.** lv_bevy_ecs calls `lv_display_flush_ready` right after our flush closure returns. On the board the closure must block until the QSPI DMA transfer is done, so LVGL cannot render the next stripe while DMA runs. If the frame rate is short, the fix is a hand-written flush callback through `lightvgl-sys` (a few `unsafe` lines in `pull-ui`) that signals `flush_ready` from the `on_color_trans_done` interrupt, with two draw buffers.
- **Even coordinates.** CO5300 and SH8601 want flush areas aligned to 2 px. That needs a rounder on `LV_EVENT_INVALIDATE_AREA`, which lv_bevy_ecs does not wrap for displays. It is another small raw call.
- **Buffers.** `DrawBuffer::new` allocates through LVGL's malloc (libc, so possibly PSRAM). For speed we will want a DMA-capable internal-RAM buffer via `register_raw`. RGB565 byte order for the panel is already handled (`DisplayConfig::swap_bytes`).
- **ESP32 vs ESP32-S3.** The crate's ESP32 example is bare-metal (`esp-hal`, `no_std`), not ESP-IDF with std. The S3 is the same Xtensa LX architecture with the same toolchain, and our build compiles and links on it. Runtime on the S3 is untested until the board arrives.
- **Toolchain bug.** The esp toolchain's Xtensa LLVM (rustc 1.97) crashes on tiny-skia at every optimisation level from 1 up: "Cannot select: XtensaISD::PCREL_WRAPPER" on a `[2 x float]` constant pool, from `if line_cap == Butt { 1.0 } else { 2.0 }` in `hairline.rs`. Turning off SLP vectorisation does not help. Our own code has not triggered it, but any crate with that pattern can. It is worth reporting to `esp-rs/rust`.
- **Bindgen and clang.** Host builds need the system libclang. Espressif's libclang treats x86_64 as 32-bit. Firmware builds need Espressif's. Both are forced in the two `.cargo/config.toml` files. The sysroot goes through `LV_SYSROOT`, as lightvgl-sys documents, not `BINDGEN_EXTRA_CLANG_ARGS` (esp-idf-sys would overwrite that).

## Deviations from the prototype

- **Screen size.** The spec says the prototype screen is 240 x 292 inside a 6 px bezel. In the HTML, `#dev` is 240 x 292 including the bezel (`box-sizing: border-box`), so the real prototype screen is 228 x 280. I followed the spec, scaling 240 x 292 by 1.53. In the prototype the paddle (`left: 75`, 90 wide) is 6 px right of centre; on the board it is centred. Content sits about 5 px lower than in the prototype for the same reason.
- **Typeface.** Inter instead of the system font. It is the nearest open font to SF. The digits 0-9 point at Inter's tabular glyphs (`zero.tf` ...) in the font file, because LVGL's TTF renderer applies no OpenType features. Only the digits: Inter's `tnum` also widens space, hyphen, period and comma, which the prototype applies to number elements only.
- **Line heights.** Line heights come from Inter's metrics, which match CSS `line-height: normal` for Inter. Big numbers emulate `line-height: 1`.

## Also built (beyond the three trial effects)

Status row problem icons with their announce animation, the sync toast, wake and sleep line icons (battery, check), the system center (pull-down sheet with the screen behind scaling to 0.94 and dimming, menu with Setup and Info tiles, battery and update lines, Wi-Fi setup page with QR code, phone status and countdown, read-only Info page) and touch gestures (`ui/src/gesture.rs`: carousel drag with rubber band and spring back, pull-down and push-up with the 70 px snap, taps). The `system-center`, `status-row` and `carousel-drag` trial scenarios run the real `pull_core::hub::Hub` together with the view and scripted touches.

## On the board (2026-11-25)

First measurement: about 7 frames/s everywhere. The frame log (`UI: … frames/s; per frame: … px, update …, LVGL …`) showed why, and these fixed it:

- Every frame redrew the whole screen: LVGL invalidates an object on every style change, even to the same value, and the screens set opacity and scale on full-screen nodes every frame. `lvx::Node` now caches its per-frame properties (position, size, opacity, hidden, translate, scale, radius, background, border) and `Text` its colour and width.
- Pixel conversion through `embedded_graphics::Rgb565` cost 46 ms a frame; the buffer is now read as `u16` and byte-swapped.
- LVGL renders straight into two internal DMA buffers (22 lines each, `lvx::register_double_buffered`); a flush waits only for the previous transfer, so rendering and DMA overlap. No copies.
- The UI loop slept 16 ms after every frame, however long the frame took; it now sleeps what is left of 16 ms. The UI thread runs on core 1 at priority 8.
- The screen behind the system center is no longer scaled (see the design spec) and is dimmed by a background-coloured cover instead of its own opacity; the ready screen's animations pause under the sheet.

Now: idle ready screen about 54 frames/s, wake animation about 30, system-center pull-down about 28 (about 35 ms of work per frame, most of it LVGL rendering about 80,000 px). If more is needed: LVGL's second draw unit on core 0 (`LV_USE_OS`, `LV_DRAW_SW_DRAW_UNIT_CNT 2`). Console helpers: `drag` (a scripted finger) and `inval` (log what LVGL redraws).

## Next steps (with the board)

1. Panel bring-up behind `platform::spawn`'s flush (esp_lcd QSPI for the detected revision), plus the 2 px rounder.
2. Measure the frame rate of the shot screen's release phase (clock layer scale plus paddle raster) and of the carousel. If it is under 30 fps, do the async flush with two buffers first, then trim the clock layer.
3. Turn off unused LVGL widgets in `lv_conf.h` to win back flash.
4. Feed touch into the view as gestures (swipe, pull-down) and map them to `UiEvent`s.
