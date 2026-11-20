# PULL shot hub

Firmware for the PULL shot timer (Waveshare ESP32-S3-Touch-AMOLED-1.8) in Rust on ESP-IDF.

## Dev container

Host: Arch Linux + Incus. Everything builds in the container `pull-dev` (Debian 13).

| Host | Container |
|---|---|
| `~/Projects/pull-hub` | `/work` |
| `~/.local/share/pull-toolchains/{espressif,rustup,cargo}` | `/home/dev/.{espressif,rustup,cargo}` |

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
incus exec pull-dev -- sh -c 'apt-get update && apt-get install -y git curl ca-certificates build-essential pkg-config libudev-dev python3 python3-venv python3-pip cmake ninja-build sudo flex bison gperf ccache libffi-dev libssl-dev dfu-util libusb-1.0-0 clang libclang-dev'
incus exec pull-dev -- sh -c 'useradd -M -u 1000 -s /bin/bash -G dialout,plugdev dev; cp /etc/skel/.bashrc /etc/skel/.profile /home/dev/; chown dev:dev /home/dev /home/dev/.bashrc /home/dev/.profile'
incus exec pull-dev -- sh -c 'printf "\n. \"\$HOME/.cargo/env\"\n. \"\$HOME/.cargo/export-esp.sh\"\nalias get_idf=\". \$HOME/.espressif/esp-idf/v5.5.6/export.sh\"\n" >> /home/dev/.bashrc'
```

## Build, flash, monitor

_Filled in with milestone 1._

## Restore the factory firmware

_Filled in with milestone 0 (see `backup/RESTORE.md`, git-ignored)._
