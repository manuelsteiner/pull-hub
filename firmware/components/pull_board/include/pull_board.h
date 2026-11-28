#pragma once
/*
 * Display and touch glue for the PULL hub (Waveshare ESP32-S3-Touch-AMOLED-1.8).
 * Mirrors Waveshare's BSP 2.0.3 (CO5300 driver for both panels, V2 x gap 16,
 * CST816S driver for the V2's CST820 at 0x15, FT5x06 for the V1's FT3168 at 0x38).
 * Called from Rust through esp-idf-sys bindings (module `board`).
 */
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>
#include "esp_err.h"
#include "driver/i2c_master.h"

#ifdef __cplusplus
extern "C" {
#endif

/* QSPI panel on SPI2 (CS 12, CLK 11, D0-D3 4-7). Expander outputs (LCD reset,
 * display power) must be high before. Allocates two internal DMA buffers of
 * `max_lines` full-width lines each (the tallest flush area). */
esp_err_t pull_display_init(bool v2, int max_lines);
/* The two DMA buffers (i = 0, 1) and their size in pixels. LVGL renders into them. */
uint16_t *pull_display_buffer(int i);
size_t pull_display_buffer_pixels(void);
/* Send RGB565 pixels (already byte-swapped) for x1..x2, y1..y2 inclusive.
 * Waits for the previous transfer first. Pixels in one of the two buffers are
 * sent without a copy and the call returns while DMA runs (the caller renders
 * into the other buffer meanwhile); other pixels are copied and sent before it
 * returns. Coordinates must be even/odd aligned. */
esp_err_t pull_display_draw(int x1, int y1, int x2, int y2, const uint16_t *pixels);
/* Wait until the last transfer has finished. */
esp_err_t pull_display_wait(void);
/* 0..255 (command 0x51). */
esp_err_t pull_display_brightness(uint8_t level);
/* Display on/off (sleep in/out); the expander cuts its power before deep sleep. */
esp_err_t pull_display_on(bool on);

/* Touch on the shared I2C bus (already created by Rust). */
esp_err_t pull_touch_init(i2c_master_bus_handle_t bus, bool v2);
/* Current touch point, if a finger is down. */
bool pull_touch_read(uint16_t *x, uint16_t *y);
/* Low-power mode before deep sleep. */
esp_err_t pull_touch_sleep(void);

/* Sound (EXPERIMENT): ES8311 codec on the shared I2C bus, I2S0 (MCLK 16,
 * BCLK 9, WS 45, DOUT 8), speaker amplifier on GPIO46; pins as Waveshare's
 * BSP. 16 kHz mono 16-bit. `volume` 0..100. */
esp_err_t pull_audio_init(i2c_master_bus_handle_t bus, int volume);
esp_err_t pull_audio_volume(int volume);
/* Play signed 16-bit mono samples; blocks until they are queued to I2S. */
esp_err_t pull_audio_play(const int16_t *samples, size_t count);
/* Codec closed (muted): the next sound opens it again, 300 ms late. */
esp_err_t pull_audio_close(void);
/* Before deep sleep: closed, and the amplifier enable held low. */
esp_err_t pull_audio_sleep(void);

/* Mount LittleFS from partition `label` at `base` (formatted if blank). */
esp_err_t pull_fs_mount(const char *base, const char *label);

/* RTC time in microseconds: keeps counting through deep sleep and resets
 * (esp_rtc_get_time_us, not in the Rust bindings). */
uint64_t pull_rtc_time_us(void);

/* Logs for the server (docs/hub-api.md, POST /hub/logs): the last 64 KB of
 * log text in PSRAM, and its last 2 KB also in RTC memory, which a crash
 * restart keeps. Init once, early: ESP-IDF's own lines are copied from then
 * on (esp_log_set_vprintf); the Rust logger appends its lines itself. */
esp_err_t pull_log_init(void);
void pull_log_append(const char *text, size_t len);
/* The buffered log, oldest first; the newest `cap` bytes when it is longer. */
size_t pull_log_read(char *out, size_t cap);
/* The RTC tail as the last boot left it (before a crash restart), or 0. */
size_t pull_log_prev_tail(char *out, size_t cap);

#ifdef __cplusplus
}
#endif
