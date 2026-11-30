# The Micra over Bluetooth

The La Marzocco Linea Micra can be read and controlled over Bluetooth with a per-machine
token. Protocol reference: Apollo 2 (github.com/mlsorensen/Apollo2, `src/core/micra_link.cpp`,
MIT) and pylamarzocco. `tools/micra/status.py` reads it from the PC (read-only).

Decided 2026-11-26. Built 2026-11-28 (not tried on the machine yet): `core/src/micra.rs`
(protocol, parsing, commands), the hub's handling in `core/src/hub.rs`, the visits in
`firmware/src/micra.rs`, the Machine page in `ui/src/screens/machine.rs`.

## Where things live

| What | Home | Why |
|---|---|---|
| Wi-Fi, server URL, hub token, update host | the hub (`secrets.rs` default, setup page) | needed before the backend is reachable; only the hub needs them |
| Coffee temperature, steam on and level, smart standby | the Micra itself | it stores them; hub and phone read and write the machine, nobody keeps a copy that could disagree |
| Micra BLE token | the backend (a machine record) | every controller (hub, iOS app) needs the same value, and the Micra does not hand it out |
| Pre-brewing / pre-infusion | the Micra, through La Marzocco's cloud | not over Bluetooth; pull-web holds the La Marzocco login and reads and writes it (`docs/hub-api.md`, `machine.pre_extraction`); this Micra on its tank offers Off and pre-brewing only (pre-infusion needs line pressure) |
| La Marzocco login | the backend (write-only) | one place to fix when La Marzocco changes their app's sign-in; never on the hub or phone |

The hub fetches the token like the bean data (`machine.ble_token` in `GET /hub/state`,
`docs/hub-api.md`; built in pull-web, 2026-11-26) and keeps a copy in NVS (works offline and after a
restart without Wi-Fi). `secrets.rs` only gives a starting value during development. The iOS app
fetches it at runtime after signing in; it is not part of the app. The token only changes when
the Micra is paired again.

Fetching the token from La Marzocco's cloud needs a La Marzocco Home app account with a password
(not the shop account): Apollo 2's `tools/lmtoken`, run with stdin from `/dev/null` so it can
never re-provision (that re-pairs the machine).

## Sharing the one connection

The Micra accepts one Bluetooth client. Nobody holds it: hub and phone connect, read or send,
and disconnect (1-2 s each).

- Hub awake: a visit about every 10 s (sooner right after a command). Asleep: none. None
  during a shot (nothing to show then).
- A visit first scans 2 s for the Micra's advertisement and connects only when it was seen
  (esp32-nimble's connect waits 30 s for a machine that is not there, and the ShotStopper
  could not scan meanwhile). One scan at a time (`ble::SCAN_LOCK`). The address is kept
  in RTC memory through deep sleep.
- Phone: the same, only while its machine screen is open.
- A collision just retries a second later. The La Marzocco app gets in between.
- The hub has a second NimBLE connection for it (`CONFIG_BT_NIMBLE_MAX_CONNECTIONS=2`).
- Not built: Apollo 2's 5 s watchdog for a stalled request (NimBLE's own GATT timeout is
  30 s). If visits hang on the board, add it.

## On the hub

- **Status row** (problems only): "No water" (amber, tank icon; the Micra will not brew
  without water).
- **Ready screen's bottom line** (changed 2026-11-28: where the action is, and it keeps the
  status row for problems): "Heating 47 → 93 °C" (crema, thermometer), then a moment of
  green "Ready" (check) and the usual hint again.
- **Standby screen** (2026-11-30, `design/mockups/standby.html`, G): in standby the ready
  screen's bean column gives way to the drop at rest (dim), the coffee boiler's last reading
  big and dim (it falls as it cools; no number without a reading) and "Micra in standby";
  the bottom line says "Hold to wake". Holding draws the drop like the wake animation
  (outline over the dim drop, 44 px prototype wide, then the crema curve, 0.9 s; let go early and
  it unwinds; no fill disc), the number warms to crema, the finished drop stays 1 s, the hub switches the Micra on, and the bean column
  comes back with "Heating 40 → 93 °C". Swipes and the target tap do nothing meanwhile; the
  status row, the system center and sleep are as usual.
- **No hold to start** while it heats, is in standby or has no water (no shot then anyway).
- **System center**: the Clean tile becomes **Machine** (Micra outline icon, same line style)
  once the server has a token. Its page (the cleaning rows did not fit under five machine
  rows, so Cleaning is a row that opens the Clean page; Back there returns here):

  ```
  MACHINE
  Heating 47 → 93 °C               the link or the machine's state
    Power                  [ Off | On ]
    Coffee           −   93.0 °C   +   0.5 °C per tap, sent 1 s after the last tap (no held repeats yet)
    Steam                  [ Off | On ]
    Steam level         ( 1 | 2 | 3 )  muted while steam is off, still settable
    Standby after          30 min  ›   a tap steps through off, 15, 30, 45, 60, 90, 120 min
    Cleaning                        ›
            [ Back ]
  ```

- **Not automatic**: the Micra is never switched on just because the hub woke (every touch would
  heat it). Temperature per bean stays manual; maybe later a quiet hint ("Suggests 94 °C · Set").
- **Info page**: a Micra row: "not set up", "not found", "token rejected", "pairing mode:
  restart it", "standby", or "on, 47 → 93 °C".

## Protocol notes

- Characteristics: state `0a0b7847-…`, command `0b0b7847-…`, auth `0d0b7847-…`, shot counter
  `0e0b7847-…` (notifications), pairing-mode seed `0c0b7847-…` (all `…-e12b-09a8-b04b-8e0922a9abab`).
- Sign in: write the token (UTF-8, no NUL) to auth. Read a value: write its name plus NUL to
  state, wait about 150 ms, read state (JSON). Names: `machineMode`, `boilers`, `tankStatus`,
  `isPlumbedIn`, `smartStandBy`, `machineCapabilities`.
- Commands (JSON plus NUL to command): `MachineChangeMode` (`BrewingMode` / `StandBy`),
  `SettingBoilerTarget` (`CoffeeBoiler1` / `SteamBoiler`, value), `SettingBoilerEnable`,
  `SettingSmartStandby`.
- Sign-in check: after the token, the auth characteristic reads `0x01` (pylamarzocco tries 10
  times, 50 ms apart). A command's answer is read back from the command characteristic:
  `{"id":…,"message":"Success","status":"success"}`. Answers end at a NUL (sometimes with
  garbage after it).
- Micra steam is set by level (pylamarzocco `Level1-3`); over BLE it is a steam boiler target
  temperature: 126 / 128 / 131 °C = Level1 / Level2 / Level3 (`micra::STEAM_LEVELS`; each set over
  Bluetooth and read back as that level from La Marzocco's cloud, 2026-11-28). `tankStatus`
  true = has water (checked with the tank out the same day). Still to see: whether the level
  sticks while the steam boiler is off.

## Order

1. Hub reads the Micra: status row, no-water icon, Info row.
2. One harmless command from the PC (ask first), then the Machine menu.
3. Smart standby row.
4. iOS app (other thread) with the same short visits and the token from the backend.
5. Schedules (hub timer wake), maybe.
