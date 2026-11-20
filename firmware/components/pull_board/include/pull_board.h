#pragma once
/*
 * Display and touch glue for the PULL hub (Waveshare ESP32-S3-Touch-AMOLED-1.8).
 * Mirrors Waveshare's BSP 2.0.3 (CO5300 driver for both panels, V2 x gap 16,
 * CST816S driver for the V2's CST820 at 0x15, FT5x06 for the V1's FT3168 at 0x38).
 * Called from Rust through esp-idf-sys bindings (module `board`).
 */
#include <stdbool.h>
#include <stdint.h>
#include "esp_err.h"
#include "driver/i2c_master.h"

#ifdef __cplusplus
extern "C" {
#endif

/* QSPI panel on SPI2 (CS 12, CLK 11, D0-D3 4-7). Expander outputs (LCD reset,
 * display power) must be high before. `max_lines` = tallest flush area. */
esp_err_t pull_display_init(bool v2, int max_lines);
/* Send RGB565 pixels (already byte-swapped) for x1..x2, y1..y2 inclusive and
 * wait until the DMA transfer has finished. Coordinates must be even/odd aligned. */
esp_err_t pull_display_draw(int x1, int y1, int x2, int y2, const uint16_t *pixels);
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

/* Mount LittleFS from partition `label` at `base` (formatted if blank). */
esp_err_t pull_fs_mount(const char *base, const char *label);

#ifdef __cplusplus
}
#endif
