#pragma once
/*
 * PULL UI: the only interface between the Rust logic and the LVGL view.
 * Skeleton only; the message and event types are designed together with the
 * screens (step 4).
 */
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

/* Bumped when the interface changes, so Rust can check it at boot. */
#define UI_API_VERSION 1u

uint32_t ui_api_version(void);

#ifdef __cplusplus
}
#endif
