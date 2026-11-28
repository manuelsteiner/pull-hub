#include "pull_board.h"

#include <stdarg.h>
#include <stdio.h>
#include <string.h>

#include "driver/spi_master.h"
#include "esp_check.h"
#include "esp_heap_caps.h"
#include "esp_lcd_co5300.h"
#include "esp_lcd_panel_io.h"
#include "esp_lcd_panel_ops.h"
#include "esp_lcd_touch_cst816s.h"
#include "esp_lcd_touch_ft5x06.h"
#include "driver/i2s_std.h"
#include "driver/gpio.h"
#include "esp_codec_dev.h"
#include "esp_codec_dev_defaults.h"
#include "esp_littlefs.h"
#include "esp_rtc_time.h"
#include "esp_log.h"
#include "esp_attr.h"
#include "freertos/FreeRTOS.h"
#include "freertos/semphr.h"

static const char *TAG = "pull_board";

#define LCD_HOST SPI2_HOST
#define LCD_H_RES 368
#define LCD_V_RES 448
#define LCD_CS 12
#define LCD_PCLK 11
#define LCD_D0 4
#define LCD_D1 5
#define LCD_D2 6
#define LCD_D3 7
#define V2_X_GAP 0x10
#define TOUCH_I2C_HZ 400000

/* Init sequence from Waveshare's BSP (both revisions), without its display-on
 * (0x29): the panel memory holds noise (a green screen) until the first frame,
 * so pull_display_init() clears it to black first and switches on after. */
static const co5300_lcd_init_cmd_t lcd_init_cmds[] = {
    {0xFE, (uint8_t[]){0x00}, 1, 0},
    {0xC4, (uint8_t[]){0x80}, 1, 0},
    {0x3A, (uint8_t[]){0x55}, 1, 0},
    {0x35, (uint8_t[]){0x00}, 1, 0},
    {0x53, (uint8_t[]){0x20}, 1, 0},
    {0x51, (uint8_t[]){0xFF}, 1, 0},
    {0x63, (uint8_t[]){0xFF}, 1, 0},
    {0x2A, (uint8_t[]){0x00, 0x00, 0x01, 0x6F}, 4, 0},
    {0x2B, (uint8_t[]){0x00, 0x00, 0x01, 0xBF}, 4, 0},
    {0x11, (uint8_t[]){0x00}, 0, 100},
};

static esp_lcd_panel_io_handle_t s_io;
static esp_lcd_panel_handle_t s_panel;
static SemaphoreHandle_t s_done; /* given by the DMA interrupt per color transfer */
static bool s_pending;           /* a color transfer is in flight */
static uint16_t *s_buf[2];       /* internal DMA buffers; LVGL renders into them */
static size_t s_dma_pixels;      /* pixels per buffer */
static esp_lcd_touch_handle_t s_touch;
/* The display thread draws and sets the brightness; the main task switches the
 * panel off before deep sleep. One SPI transaction at a time (the driver refuses
 * a second one while a polling transaction runs). */
static SemaphoreHandle_t s_lcd;
/* Set before the panel goes off for deep sleep: draws stop taking the lock, so
 * the main task gets it (the display thread runs at a higher priority on the
 * other core and would take it again for the next frame first). */
static volatile bool s_off;

static bool IRAM_ATTR on_trans_done(esp_lcd_panel_io_handle_t io, esp_lcd_panel_io_event_data_t *edata, void *ctx)
{
    BaseType_t woken = pdFALSE;
    xSemaphoreGiveFromISR(s_done, &woken);
    return woken == pdTRUE;
}

esp_err_t pull_display_init(bool v2, int max_lines)
{
    s_done = xSemaphoreCreateBinary();
    s_lcd = xSemaphoreCreateMutex();
    s_dma_pixels = (size_t)LCD_H_RES * (size_t)max_lines;
    for (int i = 0; i < 2; i++) s_buf[i] = heap_caps_malloc(s_dma_pixels * 2, MALLOC_CAP_DMA | MALLOC_CAP_INTERNAL);
    if (!s_done || !s_lcd || !s_buf[0] || !s_buf[1]) return ESP_ERR_NO_MEM;

    const spi_bus_config_t bus = CO5300_PANEL_BUS_QSPI_CONFIG(LCD_PCLK, LCD_D0, LCD_D1, LCD_D2, LCD_D3, s_dma_pixels * 2);
    ESP_RETURN_ON_ERROR(spi_bus_initialize(LCD_HOST, &bus, SPI_DMA_CH_AUTO), TAG, "spi bus");
    const esp_lcd_panel_io_spi_config_t io_cfg = CO5300_PANEL_IO_QSPI_CONFIG(LCD_CS, on_trans_done, NULL);
    ESP_RETURN_ON_ERROR(esp_lcd_new_panel_io_spi((esp_lcd_spi_bus_handle_t)LCD_HOST, &io_cfg, &s_io), TAG, "panel io");

    co5300_vendor_config_t vendor = {
        .init_cmds = lcd_init_cmds,
        .init_cmds_size = sizeof(lcd_init_cmds) / sizeof(lcd_init_cmds[0]),
        .flags = { .use_qspi_interface = 1 },
    };
    const esp_lcd_panel_dev_config_t panel_cfg = {
        .reset_gpio_num = -1, /* reset is on the TCA9554 (EXIO0) */
        .rgb_ele_order = LCD_RGB_ELEMENT_ORDER_RGB,
        .bits_per_pixel = 16,
        .vendor_config = &vendor,
    };
    ESP_RETURN_ON_ERROR(esp_lcd_new_panel_co5300(s_io, &panel_cfg, &s_panel), TAG, "panel");
    ESP_RETURN_ON_ERROR(esp_lcd_panel_reset(s_panel), TAG, "reset");
    ESP_RETURN_ON_ERROR(esp_lcd_panel_init(s_panel), TAG, "init");
    ESP_RETURN_ON_ERROR(esp_lcd_panel_set_gap(s_panel, v2 ? V2_X_GAP : 0, 0), TAG, "gap");
    /* Black panel memory before the display goes on (see lcd_init_cmds). */
    memset(s_buf[0], 0, s_dma_pixels * 2);
    for (int y = 0; y < LCD_V_RES; y += max_lines) {
        const int y2 = y + max_lines < LCD_V_RES ? y + max_lines : LCD_V_RES;
        ESP_RETURN_ON_ERROR(esp_lcd_panel_draw_bitmap(s_panel, 0, y, LCD_H_RES, y2, s_buf[0]), TAG, "clear");
        if (xSemaphoreTake(s_done, pdMS_TO_TICKS(200)) != pdTRUE) return ESP_ERR_TIMEOUT;
    }
    ESP_RETURN_ON_ERROR(esp_lcd_panel_disp_on_off(s_panel, true), TAG, "on");
    ESP_LOGI(TAG, "display ready (%s, x gap %d)", v2 ? "V2 CO5300" : "V1 SH8601", v2 ? V2_X_GAP : 0);
    return ESP_OK;
}

uint16_t *pull_display_buffer(int i)
{
    return (i == 0 || i == 1) ? s_buf[i] : NULL;
}

size_t pull_display_buffer_pixels(void)
{
    return s_dma_pixels;
}

esp_err_t pull_display_wait(void)
{
    if (!s_pending) return ESP_OK;
    s_pending = false;
    return xSemaphoreTake(s_done, pdMS_TO_TICKS(200)) == pdTRUE ? ESP_OK : ESP_ERR_TIMEOUT;
}

static esp_err_t display_draw_locked(int x1, int y1, int x2, int y2, const uint16_t *pixels)
{
    const size_t n = (size_t)(x2 - x1 + 1) * (size_t)(y2 - y1 + 1);
    if (n > s_dma_pixels) return ESP_ERR_INVALID_SIZE;
    /* The previous transfer reads the other buffer (or the copy below): let it finish. */
    ESP_RETURN_ON_ERROR(pull_display_wait(), TAG, "previous draw");
    const bool ours = pixels == s_buf[0] || pixels == s_buf[1];
    if (!ours) memcpy(s_buf[0], pixels, n * 2);
    ESP_RETURN_ON_ERROR(esp_lcd_panel_draw_bitmap(s_panel, x1, y1, x2 + 1, y2 + 1, ours ? pixels : s_buf[0]), TAG, "draw");
    s_pending = true;
    /* Pixels from elsewhere went through s_buf[0]: finish before it is reused. */
    return ours ? ESP_OK : pull_display_wait();
}

esp_err_t pull_display_draw(int x1, int y1, int x2, int y2, const uint16_t *pixels)
{
    if (!s_panel) return ESP_ERR_INVALID_STATE;
    if (s_off) return ESP_OK; /* going to sleep: the frame is not needed */
    xSemaphoreTake(s_lcd, portMAX_DELAY);
    const esp_err_t err = display_draw_locked(x1, y1, x2, y2, pixels);
    xSemaphoreGive(s_lcd);
    return err;
}

esp_err_t pull_display_brightness(uint8_t level)
{
    if (!s_io) return ESP_ERR_INVALID_STATE;
    /* QSPI command framing used by the CO5300 driver: 0x02 << 24 | cmd << 8. */
    const int cmd = (0x02 << 24) | (0x51 << 8);
    xSemaphoreTake(s_lcd, portMAX_DELAY);
    const esp_err_t err = esp_lcd_panel_io_tx_param(s_io, cmd, &level, 1);
    xSemaphoreGive(s_lcd);
    return err;
}

static esp_err_t display_on_locked(bool on)
{
    ESP_RETURN_ON_ERROR(pull_display_wait(), TAG, "last draw");
    if (!on) ESP_RETURN_ON_ERROR(esp_lcd_panel_disp_on_off(s_panel, false), TAG, "off");
    ESP_RETURN_ON_ERROR(esp_lcd_panel_disp_sleep(s_panel, !on), TAG, "sleep");
    if (on) ESP_RETURN_ON_ERROR(esp_lcd_panel_disp_on_off(s_panel, true), TAG, "on");
    return ESP_OK;
}

esp_err_t pull_display_on(bool on)
{
    if (!s_panel) return ESP_ERR_INVALID_STATE;
    if (!on) s_off = true;
    xSemaphoreTake(s_lcd, portMAX_DELAY);
    const esp_err_t err = display_on_locked(on);
    xSemaphoreGive(s_lcd);
    if (on) s_off = false;
    return err;
}

esp_err_t pull_touch_init(i2c_master_bus_handle_t bus, bool v2)
{
    const esp_lcd_touch_config_t cfg = {
        .x_max = LCD_H_RES,
        .y_max = LCD_V_RES,
        .rst_gpio_num = -1,  /* TCA9554 EXIO2 */
        .int_gpio_num = -1,  /* GPIO21 is used for deep-sleep wake; we poll */
        .levels = { .reset = 0, .interrupt = 0 },
        .flags = { .swap_xy = 0, .mirror_x = 0, .mirror_y = 0 },
    };
    esp_lcd_panel_io_handle_t tp_io = NULL;
    esp_lcd_panel_io_i2c_config_t io_cfg;
    if (v2) {
        esp_lcd_panel_io_i2c_config_t c = ESP_LCD_TOUCH_IO_I2C_CST816S_CONFIG();
        io_cfg = c;
    } else {
        esp_lcd_panel_io_i2c_config_t c = ESP_LCD_TOUCH_IO_I2C_FT5x06_CONFIG();
        io_cfg = c;
    }
    io_cfg.scl_speed_hz = TOUCH_I2C_HZ;
    ESP_RETURN_ON_ERROR(esp_lcd_new_panel_io_i2c(bus, &io_cfg, &tp_io), TAG, "touch io");
    esp_err_t err = v2 ? esp_lcd_touch_new_i2c_cst816s(tp_io, &cfg, &s_touch) : esp_lcd_touch_new_i2c_ft5x06(tp_io, &cfg, &s_touch);
    ESP_RETURN_ON_ERROR(err, TAG, "touch");
    ESP_LOGI(TAG, "touch ready (%s)", v2 ? "CST820" : "FT3168");
    return ESP_OK;
}

bool pull_touch_read(uint16_t *x, uint16_t *y)
{
    if (!s_touch) return false;
    /* The CST820 sleeps between touches and NAKs: treat errors as "no touch". */
    if (esp_lcd_touch_read_data(s_touch) != ESP_OK) return false;
    uint16_t strength = 0;
    uint8_t count = 0;
    return esp_lcd_touch_get_coordinates(s_touch, x, y, &strength, &count, 1) && count > 0;
}

esp_err_t pull_touch_sleep(void)
{
    if (!s_touch) return ESP_ERR_INVALID_STATE;
    return esp_lcd_touch_enter_sleep(s_touch);
}

/* ---- sound (EXPERIMENT) ---- */

#define AUDIO_RATE 16000
#define AUDIO_MCLK 16
#define AUDIO_BCLK 9
#define AUDIO_WS 45
#define AUDIO_DOUT 8
#define AUDIO_PA 46
#define AUDIO_WARMUP_MS 300

static esp_codec_dev_handle_t s_speaker;
static i2s_chan_handle_t s_tx;
/* Open (powered, the amplifier on) while the hub is awake and sound is on: a
 * closed ES8311 takes hundreds of ms to come back, and a short sound right
 * after is lost (2026-11-27). Muted, it closes: 13 mA less awake (PPK2). */
static bool s_open;
static int s_volume;
static const esp_codec_dev_sample_info_t s_fs = { .bits_per_sample = 16, .channel = 1, .sample_rate = AUDIO_RATE };

static esp_err_t audio_open(void);

esp_err_t pull_audio_init(i2c_master_bus_handle_t bus, int volume)
{
    gpio_hold_dis(AUDIO_PA); /* held low through the last deep sleep */
    i2s_chan_handle_t tx = NULL;
    i2s_chan_config_t chan = I2S_CHANNEL_DEFAULT_CONFIG(I2S_NUM_0, I2S_ROLE_MASTER);
    chan.auto_clear = true; /* silence, not the last samples, when the queue runs dry */
    ESP_RETURN_ON_ERROR(i2s_new_channel(&chan, &tx, NULL), TAG, "i2s channel");
    const i2s_std_config_t std = {
        .clk_cfg = I2S_STD_CLK_DEFAULT_CONFIG(AUDIO_RATE),
        .slot_cfg = I2S_STD_PHILIPS_SLOT_DEFAULT_CONFIG(I2S_DATA_BIT_WIDTH_16BIT, I2S_SLOT_MODE_MONO),
        .gpio_cfg = {
            .mclk = AUDIO_MCLK,
            .bclk = AUDIO_BCLK,
            .ws = AUDIO_WS,
            .dout = AUDIO_DOUT,
            .din = I2S_GPIO_UNUSED,
        },
    };
    ESP_RETURN_ON_ERROR(i2s_channel_init_std_mode(tx, &std), TAG, "i2s std");
    s_tx = tx;

    audio_codec_i2s_cfg_t i2s_cfg = { .port = I2S_NUM_0, .tx_handle = tx };
    const audio_codec_data_if_t *data_if = audio_codec_new_i2s_data(&i2s_cfg);
    audio_codec_i2c_cfg_t i2c_cfg = { .port = 0, .addr = ES8311_CODEC_DEFAULT_ADDR, .bus_handle = bus };
    const audio_codec_ctrl_if_t *ctrl_if = audio_codec_new_i2c_ctrl(&i2c_cfg);
    const audio_codec_gpio_if_t *gpio_if = audio_codec_new_gpio();
    if (!data_if || !ctrl_if || !gpio_if) return ESP_ERR_NO_MEM;
    es8311_codec_cfg_t es = {
        .ctrl_if = ctrl_if,
        .gpio_if = gpio_if,
        .codec_mode = ESP_CODEC_DEV_WORK_MODE_DAC,
        .pa_pin = AUDIO_PA,
        .pa_reverted = false,
        .master_mode = false,
        .use_mclk = true,
        .hw_gain = { .pa_voltage = 5.0, .codec_dac_voltage = 3.3 },
    };
    const audio_codec_if_t *codec_if = es8311_codec_new(&es);
    if (!codec_if) return ESP_FAIL;
    esp_codec_dev_cfg_t dev = { .dev_type = ESP_CODEC_DEV_TYPE_OUT, .codec_if = codec_if, .data_if = data_if };
    s_speaker = esp_codec_dev_new(&dev);
    if (!s_speaker) return ESP_FAIL;
    s_volume = volume;
    ESP_RETURN_ON_ERROR(audio_open(), TAG, "codec open");
    if (volume == 0) pull_audio_close();
    ESP_LOGI(TAG, "audio ready (ES8311, %d Hz)", AUDIO_RATE);
    return ESP_OK;
}

static esp_err_t audio_open(void)
{
    if (s_open) return ESP_OK;
    /* The codec's open stops the channel before setting it up: it has to run
     * (else the driver logs "has not been enabled yet"). */
    i2s_channel_enable(s_tx);
    if (esp_codec_dev_open(s_speaker, &s_fs) != ESP_CODEC_DEV_OK) return ESP_FAIL;
    s_open = true;
    if (esp_codec_dev_set_out_vol(s_speaker, s_volume) != ESP_CODEC_DEV_OK) return ESP_FAIL;
    /* Silence while the analog side comes up. */
    static const int16_t silence[AUDIO_RATE * AUDIO_WARMUP_MS / 1000];
    esp_codec_dev_write(s_speaker, (void *)silence, sizeof silence);
    return ESP_OK;
}

esp_err_t pull_audio_volume(int volume)
{
    if (!s_speaker) return ESP_ERR_INVALID_STATE;
    s_volume = volume;
    if (!s_open) return ESP_OK; /* applied at the next open */
    return esp_codec_dev_set_out_vol(s_speaker, volume) == ESP_CODEC_DEV_OK ? ESP_OK : ESP_FAIL;
}

esp_err_t pull_audio_play(const int16_t *samples, size_t count)
{
    if (!s_speaker) return ESP_ERR_INVALID_STATE;
    ESP_RETURN_ON_ERROR(audio_open(), TAG, "codec open");
    return esp_codec_dev_write(s_speaker, (void *)samples, (int)(count * 2)) == ESP_CODEC_DEV_OK ? ESP_OK : ESP_FAIL;
}

esp_err_t pull_audio_close(void)
{
    if (!s_speaker || !s_open) return ESP_OK;
    esp_codec_dev_close(s_speaker); /* ES8311 to standby, amplifier off, I2S stopped */
    s_open = false;
    return ESP_OK;
}

esp_err_t pull_audio_sleep(void)
{
    pull_audio_close();
    gpio_set_direction(AUDIO_PA, GPIO_MODE_OUTPUT);
    gpio_set_level(AUDIO_PA, 0);
    gpio_hold_en(AUDIO_PA);
    gpio_deep_sleep_hold_en(); /* keep the amplifier off while asleep */
    return ESP_OK;
}

esp_err_t pull_fs_mount(const char *base, const char *label)
{
    const esp_vfs_littlefs_conf_t conf = {
        .base_path = base,
        .partition_label = label,
        .format_if_mount_failed = true,
        .dont_mount = false,
    };
    return esp_vfs_littlefs_register(&conf);
}

uint64_t pull_rtc_time_us(void)
{
    return esp_rtc_get_time_us();
}

/* ---- logs for the server ---- */

#define LOG_RING (64 * 1024)
#define LOG_TAIL 2048
#define LOG_MAGIC 0x504c4f47u

static char *s_ring;
static size_t s_ring_head;
static bool s_ring_full;
static SemaphoreHandle_t s_log_mx;
static vprintf_like_t s_prev_vprintf;
/* The last 2 KB again in RTC memory: kept through a panic restart. */
static RTC_NOINIT_ATTR char s_tail[LOG_TAIL];
static RTC_NOINIT_ATTR uint32_t s_tail_head;
static RTC_NOINIT_ATTR uint32_t s_tail_full;
static RTC_NOINIT_ATTR uint32_t s_tail_magic;
static char s_prev_tail[LOG_TAIL];
static size_t s_prev_len;

/* Call with s_log_mx held. */
static void ring_put(const char *p, size_t n)
{
    for (size_t i = 0; i < n; i++) {
        s_ring[s_ring_head] = p[i];
        s_ring_head = (s_ring_head + 1) % LOG_RING;
        if (s_ring_head == 0) s_ring_full = true;
        s_tail[s_tail_head] = p[i];
        s_tail_head = (s_tail_head + 1) % LOG_TAIL;
        if (s_tail_head == 0) s_tail_full = 1;
    }
}

/* ESP-IDF's lines: printed as before, and copied (skipped rather than
 * waited for while another task holds the buffer). */
static int log_vprintf(const char *fmt, va_list ap)
{
    va_list copy;
    va_copy(copy, ap);
    int r = s_prev_vprintf(fmt, ap);
    if (s_ring && xSemaphoreTake(s_log_mx, 0) == pdTRUE) {
        static char line[256];
        int n = vsnprintf(line, sizeof line, fmt, copy);
        if (n > 0) ring_put(line, (size_t)n < sizeof line ? (size_t)n : sizeof line - 1);
        xSemaphoreGive(s_log_mx);
    }
    va_end(copy);
    return r;
}

esp_err_t pull_log_init(void)
{
    if (s_ring) return ESP_OK;
    if (s_tail_magic == LOG_MAGIC && s_tail_head < LOG_TAIL) {
        size_t n = 0;
        if (s_tail_full) {
            memcpy(s_prev_tail, s_tail + s_tail_head, LOG_TAIL - s_tail_head);
            n = LOG_TAIL - s_tail_head;
        }
        memcpy(s_prev_tail + n, s_tail, s_tail_head);
        s_prev_len = n + s_tail_head;
    }
    s_tail_magic = LOG_MAGIC;
    s_tail_head = 0;
    s_tail_full = 0;
    s_log_mx = xSemaphoreCreateMutex();
    s_ring = heap_caps_malloc(LOG_RING, MALLOC_CAP_SPIRAM);
    if (!s_log_mx || !s_ring) return ESP_ERR_NO_MEM;
    s_prev_vprintf = esp_log_set_vprintf(log_vprintf);
    return ESP_OK;
}

void pull_log_append(const char *text, size_t len)
{
    if (!s_ring || xSemaphoreTake(s_log_mx, pdMS_TO_TICKS(20)) != pdTRUE) return;
    ring_put(text, len);
    xSemaphoreGive(s_log_mx);
}

size_t pull_log_read(char *out, size_t cap)
{
    if (!s_ring || xSemaphoreTake(s_log_mx, pdMS_TO_TICKS(200)) != pdTRUE) return 0;
    size_t len = s_ring_full ? LOG_RING : s_ring_head;
    size_t skip = len > cap ? len - cap : 0;
    size_t start = s_ring_full ? s_ring_head : 0;
    size_t n = 0;
    for (size_t i = skip; i < len; i++) out[n++] = s_ring[(start + i) % LOG_RING];
    xSemaphoreGive(s_log_mx);
    return n;
}

size_t pull_log_prev_tail(char *out, size_t cap)
{
    size_t n = s_prev_len < cap ? s_prev_len : cap;
    memcpy(out, s_prev_tail + (s_prev_len - n), n);
    return n;
}
