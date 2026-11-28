# Firmware updates

The hub and the ShotStopper get their updates from the same static update host, in the same
format (the ShotStopper's side: AcaiaArduinoBLE `FORK.md`, "Updates over Wi-Fi"). The update
host is separate from the API server: it only serves files.

```
<update host>/hub/manifest.json
<update host>/hub/hub-<version>.bin
<update host>/shotstopper/...
```

There is no channel folder: `manifest.json` always points to the one current image.

A test board gets its own folder through the update setting: a bare host means `<host>/hub/`,
a URL with a path is the folder itself. Set the test board to
`https://updates.example.com/hub/dev` and it fetches `/hub/dev/manifest.json` (setup page, or
console `updates <url>`). Test builds go into `hub/dev/` first.

Versions are plain `x.y.z` (each part 0-999), and every image published is a new version:
the channels (`hub/dev` on staging, `hub/` on production) tell test and release apart, not
the version. `tools/ota-release.sh image dev` makes a debug build of the same version for
`hub/dev` (memory checks of `firmware/sdkconfig.debug`, its ELF kept in `backup/elf/` for
decoding crash dumps); a release afterwards needs the next version.
A test board on the bench can keep
Bluetooth off (console `ble off`), so it never takes the ShotStopper's connection from the hub in
use. To promote one, copy the same two files into `hub/` (`.bin` first): the
signature covers the file name, not the folder, so it stays valid.

## Manifest

```json
{
  "product": "hub",
  "version": "0.3.2",
  "build": 3002,
  "file": "hub-0.3.2.bin",
  "size": 1234567,
  "sha256": "<64 hex, lowercase>",
  "sig": "<hex of the DER ECDSA signature>",
  "notes": "optional, not signed"
}
```

- `build` is the version as a number, three digits per part: 0.3.2 -> 3002, 0.1.36 -> 1036
  (`pull_core::update::build_number`, the same rule in `tools/ota-release.sh`); nobody
  counts builds by hand. The hub installs only a build higher than its own, only one that
  matches its version, and never one it rolled back once. Builds up to 0.1.35 were counted by
  hand (up to 36), so the first computed one (0.1.36 = 1036) is higher than all of them.
  Everything people see shows the version ("Update 0.3.2 ready", "Updated to 0.3.2").
- `file` is a plain file name in the same folder (`[A-Za-z0-9._-]`).
- `sig` is ECDSA P-256 / SHA-256 over `product|build|version|file|size|sha256`, with the values
  exactly as in the manifest. The hub checks it against `keys/hub-ota.pub.pem` (compiled in)
  before downloading, then checks the image's size and SHA-256 before it switches slots. Unknown
  fields are ignored.
- The hub has its own key pair, separate from the ShotStopper's, so neither key can sign the
  other product's firmware. The private key lives at `~/.config/pull-ota/hub-ota.key.pem` and in
  the password manager, never in the repo.

The signature, not the connection, makes an image trusted. So the hub tries HTTPS first (ESP-IDF
certificate bundle) and falls back to plain HTTP when HTTPS fails to connect, and the update host
is a setting, not a constant: any host or mirror serving signed files works.

## The update host setting

- Setup page (system center, Setup): "Update host", e.g. `https://updates.example.com`
  (`/hub/` is added), or a folder URL such as `https://updates.example.com/hub/dev`.
- First boot: `UPDATES_URL` in `firmware/src/secrets.rs`. It is also copied on a later boot when
  no update host is stored yet (hubs set up before the setting existed).
- Empty: no update checks.

## On the hub

1. Every 6 h while idle (no shot), and right after the setup page saved, `net` fetches the
   manifest, verifies it and compares builds. Only the manifest: nothing is written to flash
   while the hub is in use (flash writes stall both cores, and the UI with them). The system
   center shows "Install update x.y.z".
2. When the hub goes to sleep (idle, BOOT) or on "Install update", the sleep animation starts
   with "Installing x.y.z" and holds on its full drop while the image downloads into the other
   OTA slot and its size and SHA-256 are checked. A touch, BOOT or a shot cancels it and
   brings the ready screen back; a failed download goes to sleep without installing. The next
   sleep tries again.
3. The animation plays on, the boot slot is switched, restart.
4. The new build boots in PENDING_VERIFY and runs the self-test (display, Wi-Fi and BLE within
   90 s), then marks itself valid. Otherwise it marks itself invalid and the bootloader goes back
   to the previous build.
5. A build that was being installed but is not the one running at the next boot was rolled back
   (failed self-test or crash). It is blocked (NVS `ota_blocked`) and never downloaded again;
   publish a higher build instead.

## Releasing

1. Raise `version` in `firmware/Cargo.toml`, commit.
2. In `pull-dev`: `tools/ota-release.sh image` (release build, app image without bootloader), or `image dev` for a test build.
3. Where the private key is: `tools/ota-release.sh sign [key.pem]`. It checks that the key
   matches `keys/hub-ota.pub.pem`, signs, verifies the signature with the public key and writes
   `firmware/target/ota/hub/{manifest.json, hub-<version>.bin}` and prints the upload
   commands.
4. To pull-web (it stores every build and serves `<host>/hub/manifest.json` and
   `<host>/hub/dev/…` itself). The dev board takes its updates from staging's dev channel
   (`http://192.168.100.11:8092/hub/dev`), the kitchen hub from production's main channel
   (`http://192.168.100.11:8091`); production has no dev channel. A release goes to the dev
   board first: `tools/ota-release.sh upload dev http://192.168.100.11:8092`, then
   `tools/ota-release.sh upload main` (production)
   (`upload` alone only stores it). A build stored earlier is served from a channel with
   `tools/ota-release.sh serve main <version>` (dev to main without a second upload). A
   channel never goes back to a lower build: hubs only install higher ones. The key is a
   pull-web firmware upload key (Settings, Firmware, Upload keys), in
   `~/.config/pull-ota/pull-web-<host>-<port>.key` or `$PULL_FIRMWARE_KEY`; production
   (8091) and staging (8092) each have their own store; the key "ota-release.sh" was copied
   to both (2026-11-28), so revoking it means revoking it on each. The hubs no longer use
   the old web.lan update folder (the ShotStopper still does).

New key pair (only if the old one is lost; every hub then needs a cable flash with the new
public key):

```sh
umask 077; mkdir -p ~/.config/pull-ota
openssl ecparam -name prime256v1 -genkey -noout -out ~/.config/pull-ota/hub-ota.key.pem
openssl ec -in ~/.config/pull-ota/hub-ota.key.pem -pubout -out keys/hub-ota.pub.pem
```

## The ShotStopper's updates

The ShotStopper updates itself at power-on, without the hub. The hub reads its status (FF19)
and shows it in the Info page's Stopper row: its version ("3.3.2"; "build 7" for the old
hand-counted builds; "3.3.3, old host" when pull-web was unreachable and it fell back to the old
host), "3.3.4 at power-on" once a new one is staged, "downloading 40%", or what went wrong ("Wi-Fi failed", "no server", ...).
