# Waiting for the board

The step-by-step plan with console commands and expected results is
`docs/board-test-plan.md`. Open questions only the board can answer:

- [ ] Factory backup verified (before anything is flashed).
- [ ] Board revision (V1 SH8601/FT3168 or V2 CO5300/CST820).
- [ ] Frame rate of the shot release phase and the system center (UI decision gate).
- [ ] Frame rate while the bag slides and turns into the grams (ready screen).
- [ ] Touch orientation (BSP: no swap, no mirror) and CST820 behaviour when idle.
- [x] Wake from deep sleep by touch and by BOOT (top button, right side): works (2026-11-25).
- [ ] Sleep current; whether the touch controller should sleep too (then touch cannot wake).
- [ ] Reed pulse timing on the Micra (close gap 40 ms, 1 kHz sampling).
- [ ] BLE against the simulator, then the real ShotStopper.
- [ ] Remote runs (hold to start, Clean): simulator first, then the
      ShotStopper on the `ota` firmware (contains `remote-start`; a reflash: ask first).
- [ ] Hold pill and cleaning screen frame rate (the pill redraws its canvas
      every frame while held).
- [ ] Wi-Fi + BLE coexistence during a shot (telemetry latency).
- [ ] OTA install, self-test and rollback; signed manifest from the update
      host, HTTPS with the certificate bundle and the HTTP fallback, the
      blocked build after a rollback (board-test-plan 8).
- [ ] The ShotStopper's FF19 update status on the Info page (the same `ota`
      firmware as the remote runs).
- [ ] RTC keeps time through power-off (PCF85063 runs from the battery rail?).
- [ ] Brightness range: is 10 % readable, is 100 % needed?
- [ ] Which edge the USB-C port is on (decides the screen orientation).
