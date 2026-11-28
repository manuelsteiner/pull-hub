# Board test plan

Everything below is written and compiles, but none of it has run on the
board. Work through it in order; each step names the console command
(`espflash monitor`, type and Enter) and what you should see.

## 0. Before anything is written to the board

1. `espflash board-info` shows an ESP32-S3 with 16 MB flash and 8 MB PSRAM.
2. Factory backup (milestone 0): read the whole flash twice, compare SHA-256,
   write `backup/RESTORE.md`. **Nothing else until this is verified.**

## 1. First flash (milestone 1)

1. Fill in `firmware/src/secrets.rs` (copy `secrets.example.rs`): Wi-Fi, server
   URL, token from pull-web (Settings, Hubs, New token). Without it the hub runs offline.
2. `cd /work/firmware && cargo run --release` (writes the ESP-IDF bootloader
   with rollback, our partition table, the app to `ota_0`). No erase.
3. Log: `PULL hub 0.1.0 (wake: PowerOn)`, both I2C scans, `Board revision: V…`.
   Tell me which revision.
4. `scan`: AXP2101 0x34, QMI8658 0x6B, PCF85063 0x51, ES8311 0x18, TCA9554 0x20,
   touch 0x15 (V2) or 0x38 (V1).
5. The wake animation plays, then the ready screen ("No beans yet" offline).
   Colours right (byte order)? Picture aligned (V2 x gap 16)? No tearing
   lines at 2 px boundaries (rounder)?
6. Log line `UI: … frames/s` during animations: that is milestone 1's number.
   Pull the system center down a few times for a heavy case.
7. Touch: drag the carousel, pull down from the top edge. If the axes are
   swapped or mirrored, note how (the BSP uses none).
8. Brightness: drag the slider in the system center from end to end. 10 % should
   still be readable in a dim kitchen, 100 % in daylight; if the low end is
   too dark or too bright, change `BRIGHTNESS_MIN` or `panel_level` in
   `core/src/ui.rs`. Sleep and wake: the setting is kept (`brightness` in NVS).
   `bright 30` sets it from the console without storing it.
9. Appearance: tap the round button next to the slider: Light (the panel dims, comes
   back light, the system center stays open), Auto, Dark. Sleep and wake:
   kept. Auto: `location 48.2082,16.3738`, `theme auto`; around sunset the
   ready screen turns dark within 30 s. Setup page QR in light: scans with
   the iPhone camera. Setup page Location: pick a city, save: log
   `location set: …`.

## 2. Power (milestone 2)

1. `pmu`: battery mV and %, VBUS, charge state. Plug and unplug USB: log
   `PMU events` with vbus_in/vbus_out.
2. Hold PWR 1.5 s on the ready screen: "Slide to power off"; slide it: "Powering off"
   animation, then off. PWR turns it on again. Cancel, a short press or 10 s close it.
   The same with BOOT held 1.5 s; a short BOOT press sleeps when let go.
   A short PWR press sleeps, like BOOT (waking with PWR needs the expander INT wire).
   Hold PWR 6 s on a hung hub (or with the firmware stopped): the PMU restarts the
   board by itself (hard reset).
3. Info page: Battery row matches `pmu`.

## 3. Sleep (milestone 3)

1. `sleep`: display off, log `deep sleep, wake on GPIO [17, 21, 0]`.
2. Wake with BOOT, then with a touch: log `wake: Boot` / `wake: Touch`.
   Passed 2026-11-25 (build 7): BOOT is the top button on the right side;
   touch wakes reliably (short taps too).
3. Sleep current with the USB meter (battery charging off: measure on battery
   if possible). If it is high, try `imu-off` first and check `exio` before
   sleeping (a stuck expander interrupt shows as a 0 bit).
4. With the expander INT wired to GPIO18: set `MOTION_WIRE` in `main.rs`,
   `sleep motion`, tap the case: `wake: Motion`.

## 4. Reed switch (milestone 4)

1. Without the machine: `sim shot 25` and `sim flush` drive the whole path.
2. On the machine: pull the paddle; log `valve: Opened`, the shot clock runs;
   paddle back: `valve: Closed … Shot`. A short pull is a flush.
3. If pulses are missed or a shot ends early, note it: `close_gap_ms` (40) and
   the 1 kHz sampling are the knobs.
4. Sleep, then pull the paddle: wakes straight into the shot clock (`wake: Reed`).

## 5. ShotStopper (milestone 5)

1. Start the simulator (`tools/shotstopper-sim`), the hub connects: log
   `BLE: ShotStopper at …`; Info page: Stopper "telemetry on", Scale connected.
2. Swipe beans: simulator logs `write goal <- N g`.
3. Simulator `normal` while `sim shot 30` runs on the hub: latch at 3 s, paddle
   swing, done screen, yield 36.2 g appears about 3 s later.
4. Simulator `dropout`: amber scale icon, shot saved without yield.
5. Manual next shot: tap the target weight; it turns muted, hint "Manual:
   stop with the paddle", simulator logs `write manual <- 1`. Simulator
   `normal` with `sim shot 31`: no latch, plain clock, saved as stopped by
   the paddle with target 36 and the yield; FF16 back to 0, the ready screen
   is normal again. Tap twice: armed and disarmed. Arm, let it sleep: the
   simulator logs `write manual <- 0`. Simulator `--no-manual`: tapping the
   target does nothing.
6. Then the real ShotStopper (it accepts two clients: the hub and the app),
   including one manual shot on the Micra.
7. Remote runs, first against the simulator (FF17/FF18 on by default):
   the ready screen shows "Move paddle or hold to start"; hold anywhere about
   0.9 s (a moka disc fills the screen): simulator logs
   `write command <- 01 00 00 00`, the shot screen shows "36 g or hold to stop"
   with no paddle swing; hold anywhere again (red fill): `02 00 00 00`, saved with `stopped_by` "hub". Simulator `paddle 1`, hold again: the
   ready screen says "Move the paddle back first" in amber for 4 s.
   System center: a Clean tile first; Flush, both backflushes (prep page,
   hold to start), the cycle drops and phases follow the simulator's FF18;
   none of it is logged as a shot. `--no-remote`: holding does nothing, no Clean tile.
   The console's `remote <shot|stop|flush|backflush|detergent>` does the same
   without touching the screen.
8. The ShotStopper's own update (FF19), against the simulator: start it with
   `--build 12 --update staged`; Info, Stopper row: "build 12", then
   "downloading 10%" ... "100%", then "build 13 at power-on". `update
   wifi-failed`: "Wi-Fi failed" with an amber dot. `update current`, then
   `normal` within 2 s: "aborted, in use". `--no-update`: the row shows
   "telemetry on" as before.
9. The real ShotStopper on the `ota` firmware (it contains `remote-start`; its own bench plan in
   the fork's `local/remote-start-summary.md` first; flashing it needs a yes):
   a hub shot with the cup on the scale, a flush, a water backflush in the
   blind basket, and one with the hub switched off mid-run (the ShotStopper
   finishes it; the hub shows it again when it wakes during the run).

## 6. UI decision gate (milestone 6)

Frame rate from step 1.6 and the feel of the shot screen on the real panel.
If under ~30 frames/s: async flush with two buffers first (docs/ui-decision.md).

## 7. Network and setup (milestone 7)

0. Bags: log `bag for <id>: WxH` for each bean with a `hub_image`. Wake: the
   bag shows, then turns into the grams; swipe: smooth while the bag slides
   and fades (note the frame rate in the log). Deep sleep with Wi-Fi off
   (stop the router or the server): after the wake the beans and bags are
   there at once (from `/q/state.json` and `/q/bags/`), not "No beans yet".

1. Log `Wi-Fi: connected`, then the beans from the server on the ready screen.
2. Change a bean in pull-web: the hub updates within a second or two (SSE).
3. Take the board's server away (the dev board: stop pull-web's staging instance, or
   block the NUC): amber cloud icon; pull a shot: "Saved on hub"; `queue` shows it;
   bring it back: "1 shot synced", the shot shows in pull-web.
4. System center, Setup: QR code; join with the phone, the form opens (captive
   portal); "Device connected"; save: the hub uses the new settings.
   The network list fills within a few seconds (log `scan: N network(s)`);
   "Scan again" works and the phone stays connected to PULL-setup while the
   hub scans (it leaves its channel briefly). Check the page in both the
   iPhone and Android captive-portal windows.
5. Clock: after Wi-Fi, `clock` shows system time and the RTC agreeing. Hold
   PWR to power off, unplug Wi-Fi (or stop the router), power on, pull a
   shot: log `clock from the RTC`, and once the server is back the shot's
   `started_at` is the real time, not the upload time.

## 8. OTA (milestone 8)

Process: `docs/updates.md`. Needs the update host set (setup page or
`UPDATES_URL`); a local `python3 -m http.server` serving
`firmware/target/ota/` works as one (`http://<NUC LAN IP>:8000`).

1. Raise `build` (and `version`) in `firmware/Cargo.toml`, then
   `tools/ota-release.sh image` and `tools/ota-release.sh sign`; upload.
2. Within 6 h, right after saving the setup page, or after a restart: log
   `OTA: host has build 2 …`, then `OTA: … written and verified`; Info page
   "Firmware 0.1.0, 0.1.1 ready"; menu "Install now". `ota` on the console
   shows the build and the blocked build.
3. Let it sleep: it restarts dark, self-tests, sleeps; next wake shows
   "Updated to 0.1.1".
4. "Install now": sleep animation, restart, wake with "Updated to".
5. Rollback: publish an image that cannot start Wi-Fi (wrong server is not
   enough; e.g. a build with the Wi-Fi thread disabled): after 90 s it reboots
   into the previous version, logs `OTA: build N was rolled back, blocked`, and
   does not download that build again (`ota` shows it as blocked).
6. A manifest with one changed byte (e.g. the version) is refused:
   `update check: manifest signature does not verify`, nothing downloads.
7. HTTP fallback: with an `https://` update host that has no TLS on the
   machine, the log shows the HTTPS failure, then the manifest over HTTP.
8. ShotStopper on the `ota` firmware: the Info page's Stopper row shows
   `build N`, and `build N+1 at power-on` once it staged an update.
