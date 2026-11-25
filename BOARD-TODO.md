# Waiting for the board

The step-by-step plan with console commands and expected results is
`docs/board-test-plan.md`. Open questions only the board can answer:

- [x] Factory backup verified (before anything is flashed): `backup/`, 2026-11-25.
- [x] Board revision: V2 (CO5300, CST820).
- [ ] Frame rate of the shot release phase and the system center (UI decision gate).
- [ ] Frame rate while the bag slides and turns into the grams (ready screen).
- [ ] Touch orientation (BSP: no swap, no mirror) and CST820 behaviour when idle.
- [x] Wake from deep sleep by touch and by BOOT (top button, right side): works (2026-11-25).
- [ ] Sleep current; whether the touch controller should sleep too (then touch cannot wake).
- [ ] Reed pulse timing on the Micra (close gap 40 ms, 1 kHz sampling).
- [ ] **Remove the no-reed fallback once the reed switch is fitted.** Added
      2026-11-25 so shots could be tested before the reed arrived: with the
      setting `no_reed` (console `reed off`), the ShotStopper's status stands
      in for the brew valve (`core/src/no_reed.rs`). When the reed works:
      console `reed on`, then delete `core/src/no_reed.rs`, `App::no_reed` and
      `ble_input`'s routing in `firmware/src/main.rs`, `settings::NO_REED`,
      the `reed` console command and the `no_reed_*` tests in
      `core/tests/remote.rs`. Why the reed matters: it sees the valve itself,
      so the hub times every run, also with the scale or ShotStopper off; it
      wakes the hub when the paddle is pulled; and a hub-started shot is
      stopped after 4 s when no water flows (machine off or in standby).
      Without it, such a shot runs until the ShotStopper's own limit. The
      ShotStopper stays in charge of the machine either way, so the fallback
      is not unsafe, only blind.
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
