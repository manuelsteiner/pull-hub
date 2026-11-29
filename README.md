# PULL shot hub

Firmware for the PULL shot timer (Waveshare ESP32-S3-Touch-AMOLED-1.8) in Rust on ESP-IDF.

## Dev container

Host: Arch Linux + Incus. Everything builds in the container `pull-dev` (Debian 13).

| Host | Container |
|---|---|
| `~/Projects/pull-hub` | `/work` |
| `~/.local/share/pull-toolchains/{espressif,rustup,cargo}` | `/home/dev/.{espressif,rustup,cargo}` |

The host's system D-Bus socket is mounted at `/run/host-dbus/system_bus_socket` for the ShotStopper simulator (see `tools/shotstopper-sim/README.md`).

USB: an Incus `unix-hotplug` device (`vendorid=303a`, `mode=0666`) passes the board's native USB (`303a:1001`) through as `/dev/ttyACM0`, also after resets and in download mode. If the board does not show up, hold BOOT while plugging it in.

```sh
incus start pull-dev
incus exec pull-dev --user 1000 --group 1000 --cwd /work --env HOME=/home/dev -- bash -l
```

The shell loads Rust (`~/.cargo/env`) and the Xtensa toolchain (`~/.cargo/export-esp.sh`). ESP-IDF v5.5.6 lives in `~/.espressif/esp-idf/v5.5.6`; `get_idf` loads it for `idf.py`.

### Rebuilding the container

The toolchains live on the host, so a fresh container only needs the packages and the user:

```sh
incus launch images:debian/13 pull-dev -d root,size=15GiB
incus config device add pull-dev work disk source=$HOME/Projects/pull-hub path=/work shift=true
for d in espressif rustup cargo; do
  incus config device add pull-dev tc-$d disk source=$HOME/.local/share/pull-toolchains/$d path=/home/dev/.$d shift=true
done
incus config device add pull-dev esp-usb unix-hotplug vendorid=303a mode=0666
incus config device add pull-dev host-dbus disk source=/run/dbus/system_bus_socket path=/run/host-dbus/system_bus_socket
incus exec pull-dev -- sh -c 'apt-get update && apt-get install -y git curl ca-certificates build-essential pkg-config libudev-dev python3 python3-venv python3-pip cmake ninja-build sudo flex bison gperf ccache libffi-dev libssl-dev dfu-util libusb-1.0-0 clang libclang-dev'
incus exec pull-dev -- sh -c 'useradd -M -u 1000 -s /bin/bash -G dialout,plugdev dev; cp /etc/skel/.bashrc /etc/skel/.profile /home/dev/; chown dev:dev /home/dev /home/dev/.bashrc /home/dev/.profile'
incus exec pull-dev -- sh -c 'printf "\n. \"\$HOME/.cargo/env\"\n. \"\$HOME/.cargo/export-esp.sh\"\nalias get_idf=\". \$HOME/.espressif/esp-idf/v5.5.6/export.sh\"\n" >> /home/dev/.bashrc'
```

## Layout

| Path | What | Builds with |
|---|---|---|
| `core/` | Hub state machine (`hub`, including remote shots and cleaning runs), ShotStopper BLE protocol with FF17/FF18 remote runs (`stopper`), the La Marzocco Micra's Bluetooth protocol (`micra`, `docs/micra.md`), pre-brewing through the server's La Marzocco connection (`preext`), the log text sent to the server (`logtext`), reed valve detection (`reed`), bean carousel order (`beans`), offline shot queue (`queue`), signed update manifests (`update`), the UI interface (`ui`). No hardware, no `unsafe`. | stable Rust on x86 (`cargo test` in `/work`) |
| `firmware/` | The ESP-IDF binary (separate cargo project, not in the workspace). | `esp` toolchain, `xtensa-esp32s3-espidf` |
| `ui/` | The view: LVGL 9.5 via `lv_bevy_ecs` (no ECS). Talks only through `pull_core::ui::{UiCommand, UiEvent}`. See `docs/ui-decision.md`. | host and esp toolchains |
| `backend/` | The hub API in PocketBase (migrations, JS hooks, tests) for the `pull-pb` container: a local stand-in for tests without pull-web. The hubs' real server is pull-web (`~/Projects/pull-web`, production :8091, staging :8092). See `backend/README.md`, `docs/hub-api.md`. | PocketBase 0.40.6 |
| `design/` | Design spec and HTML prototype (the reference for the UI). | |
| `docs/` | Hub API, updates, the Micra, the board test plan, the UI decision; `later.md` keeps ideas for a later version (live curve on the hub, scale battery, grind suggestion, export, the final domains). | |
| `keys/` | `hub-ota.pub.pem`: the public half of the update signing key (compiled into the firmware). | |
| `tools/` | `ota-release.sh` (signed update release, `docs/updates.md`), `prepare-fonts.sh` (Inter with tabular digits), `shotstopper-sim/` (BLE ShotStopper simulator on the NUC's adapter), `sound-sketch/` (sound ideas as WAVs, see the design spec), `micra/status.py` (read-only look at the Micra over BLE: mode, boilers; token from `~/.config/pull-micra/ble-token`, fetched with Apollo 2's `lmtoken`; plans in `docs/micra.md`), `ppk2/record.py` (current over time with a Nordic PPK2 in source meter mode: VOUT/GND to the hub's USB-C VBUS/GND at 5 V, no battery; `pip install ppk2-api`, in pull-dev `~/.venvs/ppk2`; the PPK2 is passed in with `incus config device add pull-dev ppk2 unix-hotplug vendorid=1915 mode=0666`), `check-realign.sh` (no stack realignment without MOVSP, run by `ota-release.sh`). | Python |

Partitions (`firmware/partitions.csv`, 16 MB): `nvs` 24K, `otadata`, `ota_0` and `ota_1` 7 MB each, `queue` 1 MB (LittleFS, offline shot queue), `coredump` 64K.

## Build, flash, monitor

Inside the container:

```sh
cd /work && cargo test                 # core/ on the host
cd /work/firmware && cargo build --release
```

Render the UI headless (no window, no X) to PNG frames in `ui/trial-frames/`:

```sh
cd /work && cargo run --release -p pull-ui --example trial -- all   # or wake-vector, wake-lines, sleep, shot-warm, carousel, done, hold-start, clean, ...
```

`PULL_THEME=light` renders the light theme into `<scenario>-light`. The `bag`
scenario uses cutout PNGs from `ui/trial-bags/<id>.png` (git-ignored: forever,
zarza, choco) and falls back to a plain drawn bag.

The first firmware build compiles ESP-IDF (a few minutes); later builds take under a minute.

Flash and monitor (release builds; `espflash.toml` adds the partition table and the ESP-IDF bootloader with rollback):

```sh
cd /work/firmware
cargo run --release                    # = espflash flash --monitor
espflash flash --erase-parts otadata target/xtensa-esp32s3-espidf/release/pull-firmware   # after an update over Wi-Fi
espflash monitor                       # monitor only
espflash save-image --chip esp32s3 --merge target/xtensa-esp32s3-espidf/release/pull-firmware /tmp/merged.bin   # offline image
```

espflash writes the app to `ota_0`. Once an update over Wi-Fi has run, the bootloader starts `ota_1` until the OTA data is reset, so flash with `--erase-parts otadata` (second line above) or the board keeps running the old build.

After changing C code in `firmware/components/` (or `sdkconfig.defaults`), `touch firmware/sdkconfig.defaults`: esp-idf-sys only re-runs the ESP-IDF build when that file changes, otherwise the old object files are linked.

Diagnostic build (memory checks that stop at the corrupting write; never for releases): `ESP_IDF_SDKCONFIG_DEFAULTS="$PWD/sdkconfig.defaults;$PWD/sdkconfig.debug" CARGO_PROFILE_RELEASE_DEBUG=line-tables-only cargo build --release` (see `firmware/sdkconfig.debug`). Bench wake tests: console `sleep <s>` (wake by timer) and `autocycle <n>` (repeats by itself without USB traffic, `boot` reports the panics). Power: console `powertest` / `powertest awake` arm a self-running sequence for the PPK2 from the next power-on (one change per step, with sleeps as markers; `firmware/src/powertest.rs` lists the steps and what earlier rounds found), `pmu regs` and `touch regs` dump the PMU's rails and the touch controller's low-power registers.

The partition table is deliberately not set in `sdkconfig.defaults`: esp-idf-sys builds ESP-IDF in a generated project where a relative CSV path does not resolve, and cargo (not ESP-IDF) links the app. espflash applies it at flash time.

## Board day

1. Follow `docs/board-test-plan.md` from the top (backup first).
2. `firmware/src/secrets.rs` (git-ignored, copy `secrets.example.rs`): Wi-Fi,
   `SERVER_URL`, `HUB_TOKEN` (pull-web: Settings, Hubs, New token),
   `UPDATES_URL` (the update host, `docs/updates.md`). A `secrets.rs` copied
   before `UPDATES_URL` existed needs that line added. A bench board on staging
   builds with `PULL_SECRETS_FILE=backup/secrets-dev.rs` instead.
3. The server is pull-web: production `http://192.168.100.11:8091` (the kitchen
   hub), staging `http://192.168.100.11:8092` (the dev board); updates from
   production's main channel and staging's `hub/dev`. The PocketBase stand-in in
   `pull-pb` (:8090, `backend/README.md`) is only for tests without pull-web.
4. Console: `espflash monitor`, then `help` for the test commands.
5. Updates: signed releases on the update host, `tools/ota-release.sh` (raise
   `build` in `firmware/Cargo.toml` first). See `docs/updates.md`.
6. Dark, no touch or BOOT reaction, but `/dev/ttyACM0` is there: the chip is
   in the ROM's download mode (BOOT was down when power came, e.g. while
   plugging in). Deep sleep is different: the USB device disappears. Get out
   with a plain reset, `espflash monitor` (writes nothing), or by holding PWR
   6 s (PMU restart, build 21 and later). Check without resetting:
   `espflash board-info --before no-reset --after no-reset` answers only in
   download mode.

## Restore the factory firmware

_Filled in with milestone 0 (see `backup/RESTORE.md`, git-ignored)._
