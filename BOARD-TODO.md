# Waiting for the board

The step-by-step plan with console commands and expected results is
`docs/board-test-plan.md`. Open questions only the board can answer:

- [x] Factory backup verified (before anything is flashed): `backup/`, 2026-11-25.
- [x] Board revision: V2 (CO5300, CST820).
- [x] Second board (2026-11-27): same chip (ESP32-S3 v0.2, 16 MB), MAC 44:bd:8d:78:ab:cc,
  Waveshare demo; factory backup `backup/board2-factory-2026-11-27.bin` (read twice, identical).
  V2 like the hub. Runs test builds (0.1.26-dev.1 by cable, 2026-11-27) with Bluetooth off
  (`ble off`) and the update folder `hub/dev` (`updates https://…/hub/dev`).
- [x] **Soak test "a day of coffee"** (built 2026-11-28, the release test since; runs 1-8 below) (planned 2026-11-28, after ShotStopper 3.3.4 and hub
  0.1.37), to replace the 300 wake cycles as the release test. Built into every firmware but
  inert, like `autocycle` (the tested image is the shipped one); console `soak <days>` starts
  it, it stops by itself. Each session, picked by a seed: wake, bean swipes (bag decode), a
  simulated shot with the done screen and the save (sometimes offline: queue, then sync),
  sometimes Settings with a theme switch (the rebuild), Machine and Info pages, rarely the
  hotspot and an update check, then idle, sleep animation, timer sleep to the next session. With
  the ShotStopper simulator on the NUC's adapter for BLE. Measured: internal RAM free and largest
  block, PSRAM, lowest free stack per task, frame time, wake latency, log errors, panics and
  other resets; per session and min/max over the run, plus the trend (a leak). Report: console
  `soak report` and a hub log to pull-web at the end. Pass: 0 panics, every task >= 4 KB stack
  free, internal RAM >= 24 KB (>= 14 KB while the hotspot runs; measured 29 and 18), no downward trend. ~30 sessions a
  "day" (~20 min); 3 days per release, overnight for big changes. The real paddle and the Micra
  stay a short manual check.
  - Run 1 (2026-11-28, dev board, 0.1.37 cable build, battery + USB, BLE on, Micra off):
    PASSED, 30 sessions (21 shots, 10 theme switches, 0 hotspots), 32 boots, 0 panics,
    3 other resets (1 was the console reading the report), 35 warnings; internal RAM low
    30 KB (largest block 23 KB), PSRAM low 5490 KB, UI stack free low 20104 B, main 8744 B,
    slowest wake 731 ms, trend 33 -> 32 KB. Open: internal RAM right at the limit, the two
    unexplained resets, the warnings' text. The report now names the reset reasons, the first
    warnings and the session with the least RAM; every 15th session opens the hotspot.
  - Run 2: overnight, `soak 19`, 2026-11-28 23:38 CET to about 07:40: 570 sessions (438 shots,
    133 theme switches, 60 hotspots), 589 boots, 0 panics; the 3 other resets were all the
    console (USB). UI stack free low 19992 B, main 8744 B, slowest wake 732 ms, PSRAM low
    5490 KB, internal RAM trend 30 -> 29 KB (no leak). Internal RAM low 18 KB (largest block
    17 KB) in hotspot sessions (the first at session 6), 29-30 KB otherwise: the old 30 KB
    limit failed it, but the hotspot worked all 60 times. The limits are now measured ones:
    24 KB in ordinary sessions, 14 KB with the hotspot. The 663 warnings were almost all
    "SSE: ESP_FAIL" at each sleep (Wi-Fi stopping cuts the event stream); that is logged as
    info now.
  - Run 3 (0.1.40) stopped early (the user pulled a shot). Run 4, 0.1.42, 2026-11-29 12:13 CET,
    `soak 1`: PASSED, 30 sessions (20 shots, 5 theme switches, 3 hotspots), 0 panics, 2 other
    resets (both the console), 10 warnings (35 in run 1: the SSE drop at sleep is info now);
    internal RAM low 30 KB (21 KB with the hotspot), largest block 22 KB, UI stack free 19296 B,
    main 8720 B, slowest wake 732 ms, trend 31 -> 30 KB. The report reached staging ("hub logs
    received hub=dev reason=soak", 12:39). Released to production. Open: "Wi-Fi: connect
    failed: ESP_ERR_WIFI_NOT_STARTED" three times and the SSE warnings left. Two causes
    possible, both handled since (untested on the board): the net thread tried to reconnect
    while another thread stopped Wi-Fi for deep sleep (it now idles once the sleep starts),
    and the hotspot's way back to station mode could leave the driver stopped (it now
    starts it again). Check with the next soak run: those warnings should be gone.
  - Run 5, 0.1.44, 2026-11-29 13:15 CET: PASSED, 30 sessions (21 shots, 7 theme switches, 4
    hotspots), 0 panics, 1 other reset (the console), 2 warnings (the Wi-Fi fixes worked: no
    more "connect failed: NOT_STARTED"; one SSE drop left, and "RTC write failed:
    ESP_ERR_TIMEOUT" once: the clock chip write over I2C timed out, retried at the next time
    update). Internal RAM low 30 KB (20 KB with the hotspot), largest block 21 KB; UI stack
    free 19488 B, main 8832 B; slowest wake 732 ms; trend 31 -> 29 KB. New measurements,
    stack free low (B): net 8764, sse 4836, ble 8724, micra 6020, reed 2904, console 4580,
    nimble_host 5256, wifi 3224, tiT 1436 (lwIP, 3 KB stack: the tightest, still above the
    1 KB limit; left as it is, about half of it free, TLS runs in the caller's thread), sys_evt
    2116, esp_timer 2976. UI: slowest step 1518 ms (most likely a theme
    rebuild: worth a look, it is a visible freeze), 5673 steps under 30 frames/s, 189 a
    session (out of roughly 2500 frames; where they come from needs `uislow` on the board).
    Report reached staging at 13:42:40 CET (the watcher missed it: journalctl --since in the
    UTC container needs UTC times).
  - Follow-up 2026-11-29: the 1.5 s step was the theme rebuild (board log: building every
    screen 1.0-1.1 s, the first frame in the new theme ~0.33 s). The system center was 0.83-0.94
    s of the build (Settings 0.23, Info 0.14-0.22, Machine 0.19, its 38 icons ~7 ms each), and
    every wake paid the same before its first frame. Settings, Machine and Info are now built on
    first use, or one at a time once the ready screen has held still 1.5 s. After: theme switch
    0.6 s (rebuild 0.41 s), first frame after boot at 1.86 s instead of 2.63 s. An idle build
    is one step of up to 0.4 s on a still ready screen. Logged now: "theme: rebuilt in", "UI
    step took" (over 250 ms), "UI: first frame drawn".
  - Run 6, 0.1.45, 2026-11-29 18:20 UTC: PASSED, 30 sessions (22 shots, 7 theme switches, 4
    hotspots), 0 panics; 30 console resets (the serial logger stayed attached and resets the
    board at every reconnect, so no deep-sleep wakes this run). Internal RAM 30 -> 30 KB, 18 KB
    with the hotspot; slowest UI step 823 ms (a theme switch on the Settings page, which builds
    that page at once). Found: every wake in light (or Auto by day) built the screens in dark
    and then again (0.4 s); the UI now starts in the theme it showed last (RTC memory, checked
    on the board). One I2C timeout, a PMU read at 8.1 s, during the first idle page build
    (the RTC write timeout of run 5 was also ~8 s in): every I2C transfer is now tried once
    more after a timeout (logged "I2C 0x..: timed out, trying again"), and idle builds wait
    until 12 s after the wake.
  - Run 7, 0.1.46 then 0.1.47 (the dev board updated itself from staging mid-run), 2026-11-29
    19:08 UTC, logger detached (real deep-sleep wakes): PASSED, 30 sessions (24 shots, 6 theme
    switches, 7 hotspots), 0 panics, 2 other resets (console, the update's restart), slowest wake
    733 ms, internal RAM 30 -> 30 KB (20 KB with the hotspot), no I2C timeout, 6 SSE drops
    (more hotspot sessions this run). 0.1.47 fixes what 0.1.46 got wrong: the hub took the view
    to start dark and never sent dark at boot, so a board that last showed light stayed light
    with the setting on Dark; it now sends nothing until the stored mode is known, then always
    the first theme (test `a_boot_sends_only_the_stored_modes_theme`). 0.1.47 to production.
  - Run 8, 0.1.47 + slow steps by screen, 2026-11-29 19:48 UTC: PASSED (23 shots, 3 theme
    switches, 2 hotspots, 0 panics). The ~200 steps under 30 frames/s a session: wake 917, ready
    2050, shot 188, done 2143, system center 831. Done (~93 a shot): the countdown drop (25 px)
    was drawn every frame from ~300 segments of 0.2 px, 20-35 ms of update a frame. Logo paths
    are now thinned to 0.5 px and the drop and the check redraw only on change: done screen
    update ~3 ms, slow frames from the shot's end to ready 180 -> 30 (console `uislow`, one
    simulated 25 s shot). What is left, by `uislow`: the cross-fades between screens (6-9 frames
    of 40-57 ms each, LVGL blending two full screens, 164864 px) and the wake/sleep logo (22 ms
    of drawing a frame plus ~40 ms LVGL). Both would need design changes (shorter or no
    cross-fade; LVGL lines instead of the vector logo).
    Ready screen (console `swipe`, 2026-11-29): a bean swipe is ~22 frames of ~40 ms (update
    4-5 ms, LVGL ~35 ms blending the moving bag image, ARGB from PSRAM, ~60k px). Possible:
    blend the bag onto the background once so LVGL only copies it (anything under the bag,
    such as the hold fill, would then show a box). Left as is: the swipe, the wake and the
    sleep look fine on the board (user, 2026-11-29).
  - Run 9, 0.1.48, PASSED (0.1.48 to production). 0.1.49 (chime, compare, sections, care
    log) was aborted at 21:28 UTC for 0.1.50, which puts the cleaning runs in their own queue
    file.
  - Run 10, 0.1.50, 2026-11-29 21:35 UTC, logger detached: PASSED, 30 sessions (21 shots, 4
    theme switches, 2 hotspots), 0 panics, 1 other reset (console), 2 SSE drops, slowest wake
    737 ms, internal RAM 32 -> 32 KB (low 30 KB, also with the hotspot), slowest step 863 ms.
    Steps under 30 frames/s: 129 a session (run 8: ~200): wake 806, ready 1764, shot 148,
    done 215, system center 927. 0.1.50 to production 2026-11-29 22:05 UTC. Staging soak
    shots from 21:28 UTC and the interim firmware files: handed to the pull-web thread.
  - Pull curve (0.1.51/0.1.52, 2026-11-29, `uislow` + `sim shot 28`, which now sends made-up
    scale samples): drawing both lines every frame with the vector canvas cost 24-35 ms of
    update a frame (0.1.51, staging only); as `lv_line` LVGL redrew 80-110k px a frame (45-55
    ms). 0.1.52 draws them once into a canvas and widens a clip: ~25 ms frames while it draws
    in (update ~10 ms, mostly the countdown drop, LVGL 11-15 ms for 5-19k px).
  - Run 11, 0.1.52, 2026-11-29 23:00 UTC, logger detached: PASSED, 30 sessions (25 shots, 5
    theme switches, 2 hotspots), 0 panics, 1 other reset (console), slowest wake 740 ms,
    internal RAM 32 -> 31 KB (low 30 KB), PSRAM low 5152 KB (run 10: 5454). Steps under 30
    frames/s: 151 a session; done 511 for 25 shots (~20 a shot, run 10: ~10), the rest as
    run 10. 0.1.52 to production 2026-11-30 (staging soak run 11 passed).
  - 0.1.53 (standby screen) to staging and production 2026-11-30 at the user's request,
    before the bench check of the standby screen and without a soak run.
  - Standby on the kitchen hub works (wake, heating). The number lagged: standby showed 81,
    the first reading after switching on 78; the user saw 93 for a while before. 0.1.54
    (same day) logs `Micra: <mode>, coffee boiler x / y °C` on each change, to see whether
    the Micra refreshes its standby reading only now and then.
    Settled 2026-11-30 without the log: the number moves (93, 84, 81, 80 over the evening), just
    with a lag; the user is fine with that, so it stays. The log line stays too (cheap).
  - 0.1.56 (same day, staging and production): "Get logs" counts as answered only once the
    server took the log (913d2f3); the kitchen hub's open request should arrive by itself.
  - 0.1.57 (2026-12-01, **production only**; staging's hub/dev still serves 0.1.56 because of
    the battery run): wake-to-app offset 696 -> 731 ms (median of 8 measured wakes, 727-750);
    esp32-nimble lines only from errors and NimBLE's tag from warnings (the 64 KB log covered
    only 5 minutes); the ShotStopper update line names running, staged and blocked versions.
  - 0.1.58-0.1.60 (2026-12-04, staging hub/dev and production serve 0.1.60): a shot or cleaning
    run another device started on the ShotStopper (FF18 hub-sourced, not sent by this hub) is
    shown only: no stop, no rinse offer, never saved or put in the care log (whoever started
    it saves it). Known limits: two devices starting at the same instant; a hub restart
    mid-run; a shot from elsewhere that ends before the woken hub reconnects is saved as a
    paddle shot.
  - 0.1.61-0.1.62 (2026-12-09, staging hub/dev and production serve 0.1.62, the same release
    image on both): care runs go to `/api/v1/machines/{id}/care/runs`; every request carries
    `X-Battery` and `X-Power` from the last PMU poll, for pull-web's hub battery display.
  - [x] Dev board on 0.1.62, staging shows its battery (79%, 2026-12-09 16:13).
  - 0.1.63 (2026-12-09, staging hub/dev and production, the same image; 0.1.62 cleared from
    both): a new pick from the web or phone moves the awake ready screen to it (before, only
    a reboot did) and sets the stopper's goal; the same pick again keeps a swiped card. The
    pick's tag says PICKED instead of FROM YOUR PHONE.
  - [ ] Check that both hubs installed 0.1.63 (the kitchen hub skips 0.1.62) and that the
    kitchen hub's battery shows on production.
  - 0.1.64 (2026-12-14, staging hub/dev and production, the same image; 0.1.63 cleared from
    both): POST /hub/shots carries `source` (hub, paddle) and `ended` (auto, manual) next to
    `stopped_by`, so pull-web knows who started a shot that stopped at the weight. Queued in
    two spare bits of tag 6's flags byte: 0.1.63 still reads the queue after a rollback (the
    shots go out without a source).
  - [ ] Check that both hubs installed 0.1.64 and that a hub shot stopped at the weight
    shows "Source: Hub" on production (and a paddle shot "Paddle").
  - 0.1.65 (2026-12-14, staging hub/dev and production, the same image; 0.1.64 cleared from
    both): the bean carousel uses the Pull app's order. New bags left of the middle, opened
    bags right, the readiest of each next to the middle (roast_date + rest_days from
    /hub/state), undated bags at the ends; the centre is only the starting index.
  - [ ] Check that both hubs installed 0.1.65 and that the kitchen hub's carousel matches the
    app's order, with the last pulled bag (or the pick) in the centre.
  - [ ] Check on the dev board (charge it, power on with PWR; it installs 0.1.60 from hub/dev)
    that a log now covers far more than 5 minutes.
  - [ ] Hub crash 2026-12-01 10:48 (0.1.56, nimble_host, LoadProhibited): the Micra switch cut
    the ShotStopper while the hub connected; the session failed, `ble.rs` dropped its
    `BLEClient`, and NimBLE's late disconnect event ran `BLEClient::handle_gap_event` on the
    freed client (decoded with a rebuilt 0.1.56 ELF, `backup/elf/`). Fix: one client per
    thread, reused (ble.rs and micra.rs), bench-tested on the dev board with the ShotStopper
    switched off mid-connect. After the battery run, not before (no bench board until then).
  - [ ] Log requests on 2026-12-01 ~12:04 and 12:09 waited for the 5-minute poll although the
    server showed the hub online: the SSE link looks alive to the server but stalled. Check
    the SSE read timeout/reconnect in net.rs.
  - Afternoon 2026-12-01, standby experiment on the kitchen hub with ShotStopper 3.3.8: scale
    off in standby, Micra woken, scale on again: the ShotStopper reconnected by itself and a
    hub shot through an empty basket stopped at weight (35.6 g, ~5 s). The morning's two ~2 s
    pulls were ShotStopper 3.3.4 holding a scale link that sent nothing (fixed in 3.3.5+). A
    loose reed contact also showed up (hub start stopped at 4 s, "No water"); reseated.
  - Afterwards: delete the simulated shots on staging (hub "dev"), run 1 from 22:55 to
    23:30 CET and run 2 from 23:38 to its end (via the pull-web thread).
- [x] Frame rate of the shot release phase and the system center (UI decision gate):
      measured 2026-11-29 (soak split by screen, `uislow`); the done screen fixed, the rest fine
      on the board (run 8 above).
- [x] Frame rate while the bag slides and turns into the grams (ready screen): ~25 frames/s
      during a swipe, looks fine (2026-11-29, run 8 above).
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
- [x] Weight curve (2026-11-27: 4 shots, all samples, stopper stops on target) (build 26 + the ShotStopper's FF1A release): after a shot the log says
  "shot curve: x of y samples" and `/pull/shots` on the backend shows the curve with
  "x of y samples". Check a manual (paddle) shot too, and that auto-stop still hits the target.
- [x] **Start-up crash about 1.2 s after a wake from deep sleep: fixed in 0.1.30**
  (2026-11-27). Builds 24 to 28 at opt-level "s": the Xtensa LLVM backend realigns the stack
  pointer for over-aligned locals (the cache-padded parts of `std::sync::mpsc` channels) with a
  plain `add a1` instead of MOVSP, in 12 functions (`main`, `net::start`, `ble::start`,
  `Audio::start`, `mpsc::channel<…>`, ...). An interrupt that spills register windows right then
  writes register values over live stack data or reloads garbage: Double exception or
  LoadProhibited at the crash sites, all in those functions. Known bug: esp-rs/rust#284,
  espressif/llvm-project#140. Fix: opt-level 2 (no realignment; `tools/check-realign.sh`, run by
  `ota-release.sh image`, finds 0). Bench before: 1 crash per 3 to 134 wakes with USB traffic.
  Test board: build 29 crashed once in 95 wakes, but differently (interrupt watchdog: Wi-Fi was
  still switching the radio off while the hub went to sleep); since build 30 Wi-Fi is stopped
  before deep sleep. Confirmed: release 0.1.30 (build 31) on the test board, 400 wakes with USB
  traffic, 0 crashes (2026-11-27). 0.1.29-dev (build 30) for hub/dev. Crash dumps: `backup/coredump/`.
- [x] **0.1.33 boot loop on the kitchen hub** (2026-11-28): it crashed 1.5 to 8 s after every
  boot (stack overflow in "pthread", or the Wi-Fi task's timers corrupted). The UI thread
  overflowed its 48 KB stack in a theme rebuild: Auto turned Light as soon as the clock was
  known, and a rebuild builds a second Ui while the first still exists; with the new Machine
  page each Ui::new needed ~35 KB of stack. The dev board is always Dark, so its 300 wake
  cycles never rebuilt. Fix: the screens (and the Machine page) are boxed, the Ui itself is
  on the heap; the UI stack's peak is now ~19 KB with six theme switches (console `stack`).
  The crackle was the amplifier pin floating through the restarts (switching the amplifier off
  between sounds was tried and reverted: it cut off the first sound). The same release also
  left the setup hotspot without internal RAM (server task, then phones dropped on join);
  fixed with a 36 KB UI stack and 12-line DMA buffers. Wake tests must include Light/Auto
  from now on.
- [x] **The hub at the Micra runs a diagnostic build**: back on release builds since 0.1.30
  (0.1.31 released 2026-11-27 after 300 wake cycles on the dev board; 0.1.33 on 2026-11-28 after
  300: 303 boots, 0 panics, 1 other reset = the USB reset when the port was opened to read it;
  it crash-looped on the kitchen hub in Light, see below; 0.1.34 on 2026-11-28 after 300 in
  Light: 302 boots, 0 panics; 0.1.35 the same day: 303 boots, 0 panics in Light, UI stack 20 KB free; 0.1.36 (first computed
  build, 1036, installed over the air from 36 on staging): 303 boots, 0 panics).
- [x] Display race before sleep (2026-11-27): the main task switched the panel
  off while the display thread drew ("Cannot acquire bus", once a hang that kept
  the hub awake). Now one SPI user at a time (`s_lcd` in `pull_board.c`).
- [ ] Sleep current (PPK2, `tools/ppk2/record.py`, CSVs in `backup/power/`; console
  `powertest` runs bench steps by itself, `firmware/src/powertest.rs`). At 5 V into USB-C,
  no battery, 2026-11-27: asleep 21 mA -> 1.95 mA, awake with the screen on ~102 mA.
  Found: codec and amplifier on (-16 mA, e620828); the CST820 came with auto standby off
  (0xFE = 1), so it scanned at 1.6 mA all through sleep (now 0 before sleep, touch still
  wakes, -2 mA); every PMU rail on from the factory though only DCDC1 and ALDO1 are
  connected (-0.7 mA); ALDO1 off asleep (-0.2 mA). No effect: RTC clock output, charger and
  gauge, PMU ADC, ESP pad isolation, ESP RTC peripherals, display reset line, touch scan
  rate. With the PMU powered off the board still drew 1.3-3.3 mA on USB (charger probing
  for the missing battery), so most of the 1.95 mA is probably the USB input path. Next:
  the battery connector at 3.8 V; battery 302025, 150 mAh.
  On the battery connector at 3.8 V (PPK2, no USB, 2026-11-28, 0.1.33 build 34 cable build,
  `backup/power/batt-dark.csv`): powered off (PMU) 0.09 mA; asleep 0.94 mA, flat over 8 min,
  no wakes (small 2-3 mA blips only); awake, dark ready screen 123-138 mA (= the same ~0.5 W
  as 102 mA at 5 V); boot and Wi-Fi up to ~200 mA for 10 s. So on battery the USB input
  path's ~1 mA is gone. Estimate with 10 min awake a day: ~45 mAh a day (half awake, half
  asleep), ~3 days on 150 mAh; with auto power off after a while asleep, ~25 mAh a day,
  ~6 days. Note: on battery alone the board starts only with PWR, and any break in the supply
  (a new PPK2 session) powers it off. Sleep steps on the battery (450bf35): PMU gauge, ADC and
  battery detection off, touch sleep command: no change; touch reset held low: worse.
  Schematic: T1 (BSS138) pulls SYS_OUT (R11 10k to 3V3, read only by the unused EXIO4) to
  ground whenever PWR is not pressed: ~0.33 mA all the time. Only removing R11 or T1 saves it
  (not planned). The panel's VCI and VDDIO sit on 3V3 (it gets the sleep command; DSI_PWR_EN
  is only its enable). Nothing else found for the firmware to switch off.
  Idea (2026-11-28): auto power off after N min asleep (a timer wake that powers off
  through the PMU; then only PWR wakes it, not the paddle or touch). With 10 min awake a
  day: at 1.95 mA asleep ~2.4 -> ~8 days, at 0.5 mA ~5 -> ~8.5, at 0.2 mA ~7.5 -> ~9.
  Built 2026-11-28 (Settings: Never / 10 / 30 / 60 min, default 60; console `autooff <min>`;
  on USB it slept on instead; since 2026-11-29 it switches off on USB too, Never keeps a hub wakeable). Estimate with two sessions a day: ~3.4 days -> ~5.5 days.
  Bench on the battery connector with `autooff 1` (`backup/power/batt-autooff.csv`): awake 71 s,
  asleep 59 s at 0.92 mA, the timer wake 1.1 s at ~47 mA, then off at 0.09 mA. Not yet seen:
  the USB case (the console's reconnect resets the board, so it cannot be watched there).
  Checked on USB 2026-11-29 (0.1.44, default 60 min, asleep from ~13:43 after soak run 5):
  the PMU stayed off with USB plugged in. The port was gone, a tap did nothing, PWR started it.
  If it ever restarts at once, the firmware sleeps again after 2 s (logged "did not happen").
  Awake (same setup, dark ready screen ~102 mA): the powered codec 13 mA (only closing it
  saves that, and a closed ES8311 needs hundreds of ms to play again: closed only when
  muted); light theme +39 mA; CPU 240/80 scaling on (-4); display, Wi-Fi, brightness, IMU,
  light sleep small. Details in `firmware/src/powertest.rs`. The system center may hesitate
  a moment with the CPU scaling (80 -> 240 MHz): if it shows, try 160 MHz minimum.
- [x] Reed switch on the Micra: works on the kitchen hub, paddle shots time from it
      (2026-11-29). The pulse timing itself (close gap 40 ms, 1 kHz sampling) was never measured.
- [ ] **The Micra over Bluetooth** (built 2026-11-28, `docs/micra.md`), on a board near the
  machine with the La Marzocco app closed, read-only first. 2026-11-28 on the dev board (pull-web
  test instance, `PULL_SECRETS_FILE=backup/secrets-dev.rs PULL_FORCE_SERVER=1`): found as
  MICRA_MR028257, token from the server, sign-in, the four reads, heating -> Ready on the ready
  screen and no hold to start meanwhile, "No water" with the tank out (and its sounds): all fine.
  A boot loop fixed on the way (two first `BLEDevice::take` at once, fab0dcf). Commands, the
  same day, each and back: coffee 93.0 -> 93.5 -> 93.0, steam level 1/2/3, standby 45/30 min,
  steam off/on, power standby/on: all taken ("success"). La Marzocco's cloud read 126 °C as
  Level1, 128 °C as Level2 and 131 °C as Level3. A command right after a visit failed to connect (0xFFFF) and went out 12 s
  later: now 1.5 s between a disconnect and the next connect, a retry after 2 s. Still open: steam level temperatures (switch levels in the La Marzocco app and read the
  steam target over Bluetooth; the cloud only knows Level1-3), the Machine page on the panel
  (looked fine to the user), pre-brewing changes from the hub (reads fine; this Micra offers
  Off and pre-brewing only):
  - the token arrives from the server (Info: "not set up" turns into the machine's state);
  - visits: "MICRA_…" found in the 2 s scan, sign-in reads 0x01, the four reads parse
    (log `Micra: …`); none during a shot; the ShotStopper link unaffected;
  - [x] `tankStatus` with an empty tank (true = has water), steam levels 1-3 against their
    temperatures (126 / 128 / 131 °C, confirmed through the cloud 2026-11-28);
  - then the commands, one at a time (ask first: they switch the machine): power, coffee
    target, steam on/off, steam level, smart standby;
  - heating on the ready screen's bottom line, Ready, standby; no hold to start then;
  - [x] the standby screen (2026-11-30, trial `standby`; on the kitchen hub since 0.1.53):
    the boiler reading in standby falls as it cools, with a lag of a few degrees; hold to
    wake switches it on and the beans come back with "Heating";
  - Machine page frame rate and touch areas.
- [x] **No-reed fallback removed** (2026-11-29): the reed switch works on the kitchen hub
      (paddle shots time from it). Gone: `core/src/no_reed.rs`, the routing in
      `firmware/src/main.rs`, `settings::NO_REED`, the `reed` console command and its tests.
      A leftover NVS key `no_reed` is ignored.
- [x] BLE against the simulator, then the real ShotStopper (daily use since 2026-11-27: stops
      on target, weight curves complete).
- [x] Remote runs, hold to start: in daily use on the ShotStopper's `ota` firmware (shots
      started on the hub, 2026-11-28 on).
- [ ] Remote runs, Clean (flush, backflushes) on the real machine: built and run in the
      simulator and the trials; not yet confirmed on the Micra.
- [x] Hold to fill frame rate on the panel (2026-11-28, console `uislow N`): a full frame took
      ~70 ms in 22-line strips and 180 ms with the disc's two soft rings. Now LVGL renders the
      whole screen in one pass into PSRAM (copied to the panel through the DMA buffers) and the
      disc is solid without rings: ~45 ms full, ~75 ms while it grows (the user: "okay"). CPU
      clock and LVGL's -O2 were not it. Further: cheaper large circles, overlap the copy.
- [x] Wi-Fi + BLE coexistence during a shot: weight curves complete with Wi-Fi up (4 of 4
      shots on 2026-11-27, every shot since).
- [x] OTA install and self-test, signed manifest: every release since 0.1.20; the dev board
      updated itself from staging during soak run 7 (2026-11-29).
- [ ] OTA rollback (a build that fails its self-test) and the blocked build after it, HTTPS
      with the certificate bundle and the HTTP fallback (board-test-plan 8).
- [x] The ShotStopper's FF19 update status on the Info page: the Stopper row shows the
      versions and the update state (0.1.37 on).
- [x] **Battery run** (dev board, `soak battery`, c80c496 cable build = 0.1.56 plus the run):
  started 2026-11-30 23:27 CET at 100 % (4051 mV), USB unplugged after session 1. A session
  like a coffee every 7-11 h (swipes, a simulated shot saved to staging, sometimes Machine or
  Info, 30 s idle, sleep; ~80 s awake), no ShotStopper connection, no Micra visits. Each wake
  sends the battery table to staging (hub logs, reason `battery`). Runs until the battery is
  empty; expected ~4-5 days. No hub/dev release meanwhile (the board would install it).
  Result: 10 sessions over 59.3 h; last wake 2026-12-03 11:53 at 3312 mV, 9 %, then nothing,
  so it ran out between 59 h and the next due session (~66-70 h): close to 3 days on 150 mAh. Readings
  (h, mV, %): 0 4048 100; 7.0 3795 79; 17.1 3702 66; 24.5 3629 54; 31.9 3530 23;
  40.4 3457 18; 48.8 3482 16; 57.2 3360 13; 59.2 3303 11; 59.3 3312 9. Sessions 9 and 10 came
  minutes apart: Manuel woke it by hand once, so one of them is that wake. Over ~60 h, ~150 mAh means ~2.5 mA average, but
  the bench measured less asleep: compare with the PPK2 figures above before trusting it.
- [ ] Real-use battery life: the hub on the Micra will show it (no separate power-off run,
  agreed with the app thread). Sleep current on the battery is still worth a PPK2 check.
- [ ] RTC keeps time through power-off (PCF85063 runs from the battery rail?).
- [ ] Brightness range: is 10 % readable, is 100 % needed?
- [ ] Which edge the USB-C port is on (decides the screen orientation).
- [ ] Setup hotspot started while the home Wi-Fi is out of reach (station
      connect attempts stopped first, fixed in build 20): QR shows, a phone
      joins, "Starting hotspot" gives way within a second or two.
- [ ] PWR hard reset (PMU, build 21): held 6 s with the firmware hung (console
      `hang`) the board restarts. Also: holding PWR
      past the 1.5 s power-off, does the PMU switch straight back on?
