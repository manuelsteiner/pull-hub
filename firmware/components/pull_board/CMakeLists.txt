idf_component_register(
    SRCS "pull_board.c"
    INCLUDE_DIRS "include"
    REQUIRES esp_lcd driver esp_driver_spi esp_driver_i2c esp_driver_i2s esp_driver_gpio
)
