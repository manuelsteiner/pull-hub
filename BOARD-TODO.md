# Waiting for the board

The step-by-step plan with console commands and expected results is
`docs/board-test-plan.md`. Open questions only the board can answer:

- [x] Factory backup verified (before anything is flashed): `backup/`, 2026-11-25.
- [x] Board revision: V2 (CO5300, CST820).
- [x] Second board (2026-11-27): same chip (ESP32-S3 v0.2, 16 MB), MAC 44:bd:8d:78:ab:cc,
  Waveshare demo; factory backup `backup/board2-factory-2026-11-27.bin` (read twice, identical).
  V2 like the hub. Runs test builds (0.1.26-dev.1 by cable, 2026-11-27) with Bluetooth off
  (`ble off`) and the update folder `hub/dev` (`updates https://…/hub/dev`).
- [ ] Frame rate of the shot release phase and the system center (UI decision gate).
- [ ] Frame rate while the bag slides and turns into the grams (ready screen).
- [ ] Touch orientation (BSP: no swap, no mirror) and CST820 behaviour when idle.
      2026-11-25: touches read larger than drawn, growing toward the bottom
      right (console `touches`, finger taps): appearance (300, 244) read
      (348, 259), mute (300, 304) read (339, 340), volume knob (179, 304) read
      (189, 346), brightness knob (~247, 244) read (277, 274); a press into the
      bottom-right corner read exactly (367, 447), the controller's limit (no
      clamping in the driver). Looks like a scale of ~1.1 cut off at the edge,
      which would leave the bottom and right ~10 % hard to reach. Next: a
      calibration test (targets at known spots, tapped one by one) before
      correcting anything in `pull_touch_read`.
- [x] Wake from deep sleep by touch and by BOOT (top button, right side): works (2026-11-25).
- [ ] Weight curve (build 26 + the ShotStopper's FF1A release): after a shot the log says
  "shot curve: x of y samples" and `/pull/shots` on the backend shows the curve with
  "x of y samples". Check a manual (paddle) shot too, and that auto-stop still hits the target.
- [ ] **Start-up crash about 1.2 s after a wake from deep sleep** (open, 2026-11-27).
  Same spot in builds 24, 25 and 26: a word on the main task's stack, always at the
  same depth, is overwritten while the main task is inside a log call (a Double
  exception, or a LoadProhibited on the garbage). The overwritten words are the
  callee's own data ("muted", formatting arguments), so it looks like a register
  window save area being clobbered, not a stray pointer. The hub restarts in ~1 s.
  Bench numbers (timer wakes, diagnostic build with `firmware/sdkconfig.debug`):
  with the PC reading the console 1 crash per 36, 120 and 134 wakes; without BLE
  1 in 3; with no USB traffic at all (`autocycle 150`) 0 in 151. Ruled out: BLE,
  stack overflow (stack watchpoint, 3 of 16 KB used), heap overruns (poisoning),
  the LittleFS mount, the USB driver keeping pointers, direct stores into the
  caller's save area in the disassembly. Crash dumps: `backup/coredump/`. Next: a
  long `autocycle` run without USB (does it happen in the kitchen?), then JTAG
  with a watchpoint on the hit address.
- [x] Display race before sleep (2026-11-27): the main task switched the panel
  off while the display thread drew ("Cannot acquire bus", once a hang that kept
  the hub awake). Now one SPI user at a time (`s_lcd` in `pull_board.c`).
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
- [ ] Setup hotspot started while the home Wi-Fi is out of reach (station
      connect attempts stopped first, fixed in build 20): QR shows, a phone
      joins, "Starting hotspot" gives way within a second or two.
- [ ] PWR hard reset (PMU, build 21): held 6 s with the firmware hung (console
      `hang`) the board restarts. Also: holding PWR
      past the 1.5 s power-off, does the PMU switch straight back on?
