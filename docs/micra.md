# The Micra over Bluetooth (planned)

The La Marzocco Linea Micra can be read and controlled over Bluetooth with a per-machine
token. Protocol reference: Apollo 2 (github.com/mlsorensen/Apollo2, `src/core/micra_link.cpp`,
MIT) and pylamarzocco. `tools/micra/status.py` reads it from the PC (read-only).

Decided 2026-11-26; nothing on the hub is built yet.

## Where things live

| What | Home | Why |
|---|---|---|
| Wi-Fi, server URL, hub token, update host | the hub (`secrets.rs` default, setup page) | needed before the backend is reachable; only the hub needs them |
| Coffee temperature, steam on and level, smart standby | the Micra itself | it stores them; hub and phone read and write the machine, nobody keeps a copy that could disagree |
| Micra BLE token | the backend (a machine record) | every controller (hub, iOS app) needs the same value, and the Micra does not hand it out |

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

- Hub awake: a visit about every 10 s (sooner right after a command). Asleep: none.
- Phone: the same, only while its machine screen is open.
- A collision just retries a second later. The La Marzocco app gets in between.
- The hub needs a second NimBLE connection (`CONFIG_BT_NIMBLE_MAX_CONNECTIONS` is 1 now, for
  the ShotStopper).

## On the hub

- **Status row**: "No water" (amber, tank icon; the Micra will not brew without water).
  "Heating 47 → 93 °C" (crema, thermometer icon, not a problem, so not amber), then a moment of
  green "Ready" and it folds away. Standby: muted "Micra in standby · Turn on".
- **System center**: the Clean tile becomes **Machine** (Micra outline icon, same line style).
  Its page has two headed groups:

  ```
  MACHINE
    Power                     [ On ]
    Coffee        −   93.0 °C   +      0.5 °C per tap, held repeats; sent 1 s after the last tap
    Steam boiler              [ On ]
    Steam level          ( 1 | 2 | 3 ) muted while steam is off, still settable
    Standby after        30 min  ›     the Micra's own smart standby
  CLEANING
    (the existing clean rows)
  ```

- **Not automatic**: the Micra is never switched on just because the hub woke (every touch would
  heat it). Temperature per bean stays manual; maybe later a quiet hint ("Suggests 94 °C · Set").
- **Info page**: a Micra row (firmware, "token from server" / "no token", last error).

## Protocol notes

- Characteristics: state `0a0b7847-…`, command `0b0b7847-…`, auth `0d0b7847-…`, shot counter
  `0e0b7847-…` (notifications), pairing-mode seed `0c0b7847-…` (all `…-e12b-09a8-b04b-8e0922a9abab`).
- Sign in: write the token (UTF-8, no NUL) to auth. Read a value: write its name plus NUL to
  state, wait about 150 ms, read state (JSON). Names: `machineMode`, `boilers`, `tankStatus`,
  `isPlumbedIn`, `smartStandBy`, `machineCapabilities`.
- Commands (JSON plus NUL to command): `MachineChangeMode` (`BrewingMode` / `StandBy`),
  `SettingBoilerTarget` (`CoffeeBoiler1` / `SteamBoiler`, value), `SettingBoilerEnable`,
  `SettingSmartStandby`.
- Micra steam is set by level (pylamarzocco `Level1-3`); over BLE it is a steam boiler target
  temperature. To check: which temperature each level is (128 °C seen), whether the level sticks
  while the boiler is off, and what `tankStatus` true means.

## Order

1. Hub reads the Micra: status row, no-water icon, Info row.
2. One harmless command from the PC (ask first), then the Machine menu.
3. Smart standby row.
4. iOS app (other thread) with the same short visits and the token from the backend.
5. Schedules (hub timer wake), maybe.
