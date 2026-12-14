# Hub API

Served by pull-web (`~/Projects/pull-web`, production :8091, staging :8092); the
PocketBase stand-in in `backend/pb_hooks/hub.pb.js` implements the same contract for
local tests. Every route needs `Authorization: Bearer <token>`: pull-web makes one under
Settings, Hubs, New token (the stand-in: `pocketbase hub-add <name> [tz_offset_s]`);
it is shown once, only its sha256 is stored.
Times are Unix seconds, durations tenths of a second, weights tenths of a gram.

## GET /hub/state

Optional header `X-Firmware-Version: 0.1.0` (stored on the hub record).
Optional headers with the latest battery reading: `X-Battery: 87` (percent, 0-100, no
unit) and `X-Power: battery | charging | charged`; each is left out without a reading.
Servers that do not know them ignore them.

```json
{
  "version": "9f11211cba361089",
  "server_time": 1795192232,
  "tz_offset_s": 3600,
  "tz": "CET-1CEST,M3.5.0,M10.5.0/3",
  "beans": [
    {"id": "…", "name": "Gatomboya", "origin": "Kenya, washed", "target_g": 36,
     "added_at": 1795100000, "last_pulled_at": 1795150000,
     "roast_date": "2026-11-20", "rest_days": [10, 21],
     "image": "/hub/beans/…/image?v=gatomboya_cut_x1.png"}
  ],
  "pick": {"bean_id": "…", "at": 1795158000},
  "machine": {"id": "…", "name": "Micra", "model": "LINEA MICRA", "serial": "MR000000",
              "ble_token": "<64 characters>"}
}
```

`tz` is the hub's time zone as a POSIX TZ rule (summer time included; `core/src/tz.rs`
has the supported form). The hub works the local offset out from it, also when summer
time starts or ends while the server is away. Empty: the hub uses `tz_offset_s`, a fixed
offset. pull-web sets it with the hub (the stand-in: `pocketbase hub-tz <name> "<rule>"`).

`beans` are the non-archived bags; `last_pulled_at` is the latest shot with
that bean on any hub (`null` if never pulled). `pick` is the phone's pick for
this hub or `null`. `version` changes whenever this content changes.
`server_time` doubles as the hub's clock until SNTP runs. Maps to
`core::hub::Input::{Beans, WallClock}`.

`machine` is the espresso machine this hub is assigned to (with no assignment: the only
machine when there is exactly one), or `null`. `ble_token` is the machine's Bluetooth token
(64 printable ASCII characters) or `null` while unset; see `docs/micra.md`. A new or removed
token changes `version`. The hub only reads it: there is no endpoint to send it back. The
firmware keeps a copy in NVS (`micra_token`) for its Bluetooth visits (`HubState::micra_token`).

`machine.pre_extraction` (pull-web, 2026-11-28) is pre-brewing / pre-infusion as pull-web last
read it from La Marzocco's cloud (it holds the La Marzocco login; the hub never talks to the
cloud), or `null` without a login there:

```json
{"mode": "Disabled", "modes": ["PreBrewing", "Disabled"],
 "prebrew": {"in": 5.0, "out": 5.0}, "preinfusion": null,
 "limits": {"prebrew": {"in": [1, 9], "out": [1, 9]}, "preinfusion": null},
 "step": 0.1, "error": null, "at": 1795861189}
```

`mode`: `PreBrewing` (pump on for `in` s, then a pause of `out` s), `PreInfusion` (line pressure
for `out` s; plumbed-in machines only) or `Disabled`. `modes`: what this machine offers. Values
and limits come from La Marzocco. `error`: `null`, `signin`, `policy`, `unreachable`, or
`offline` (the machine is switched off: not an error, the last values stay; the hub shows them
dimmed). Read every 3 min and after a change; `at` does not change `version`. Parsed by
`core::preext` (`HubState::pre_extraction`).

`PUT /hub/machine/pre-extraction` with any of `{"mode", "prebrew": {"in", "out"}, "preinfusion":
{"out"}}` (times only for the mode active after the change) answers 200 with the new object once
La Marzocco shows it (up to 10 s), 400 `{"error": "inactive_mode" | "range"}`, 409 `not_configured`,
or 502 with `signin | policy | unreachable | offline | rejected | timeout`. The hub sends it from
the net thread, not queued (`Action::PreExtraction`, answered with `Input::PreExtractionSet` or
`Input::PreExtractionFailed`).

`machine.care` (pull-web, 2026-11-29): how far the backflushes are from due, from the server's
care log. One unit per machine (`shots` or `days`), set on the web; a kind without an interval
is left out (the hub then shows the programs' own lines). Backflush counts from the last
backflush or detergent backflush, detergent from the last detergent one; a flush resets
neither. A new shot or a logged run changes `version`. Parsed by `HubState::care`.

```json
"care": {
  "backflush": {"due": true,  "unit": "shots", "since": 22, "left": 0,  "every": 20, "last_at": 1795900000},
  "detergent": {"due": false, "unit": "shots", "since": 22, "left": 38, "every": 60, "last_at": null}
}
```

`last_pulled_at` and `last_shot_ds` (the bag's most recent shot time, tenths of a second,
2026-11-29) per bean; the done screen compares the next shot of the bag with `last_shot_ds`.

`roast_date` ("YYYY-MM-DD" or null) and `rest_days` ([from, to] days after roasting, or null;
already moved on by the bag's freezer days) order the bean carousel by ready day
(`core/src/beans.rs`). Frozen bags are left out of `beans`.

`image` is the path of the bean's bag cutout (`hub_image`) or `null`. Its
`v` parameter is the file name, which changes with every upload, so the hub
fetches an image only when the path is new.

## GET /hub/beans/{id}/image

The bag cutout fitted into 132 x 112 px (fit inside, as PocketBase's thumb `132x112f`), PNG or
WebP as uploaded; 404 when the bean has none. The hub decodes it with
`core::bag::decode_png` (PNG only), caches it on LittleFS and passes it on as
`Input::BagImage`.

## POST /hub/shots

```json
{"id": "abcdefghij12345", "started_at": 1790000000, "duration_ds": 286,
 "yield_dg": null, "target_g": 36, "bean_id": "…",
 "source": "hub", "ended": "auto", "stopped_by": "stopper"}
```

`id` is the client id from `core::queue::ShotId` (15 chars `[a-z0-9]`).
`started_at`, `yield_dg`, `target_g`, `bean_id` may be `null`.

`source` (firmware 0.1.64 on) is who started the shot: `hub` ("Start" on the hub) or
`paddle`. `ended` is how it ended: `auto` (the ShotStopper at the weight or max time) or
`manual` (the paddle went back, a manual next shot, or "Hold to stop"). Both are left out
for shots queued by older firmware and sent after the update.

`stopped_by` (accepted for older firmware; 0.1.64 still sends it next to `source` and
`ended`, and pull-web takes the new fields when both arrive) is `stopper` (at the weight or
max time), `paddle` (the paddle went back) or `hub` ("Hold to stop" on a shot started from
the hub). With `stopped_by` alone the server stores `ended` and, for `paddle` and `hub`, the
source; `stopper` leaves the source unknown.

`pre_brew` (added 2026-11-28, left out when pre-brewing is off or not known):
`{"in": 1.5, "out": 3.0}`, the machine's pre-brewing seconds (pump on, then the
pause) as the server last read them (`machine.pre_extraction`). `duration_ds`
stays the time from the paddle. The server shows the phases in the charts,
works out first drops after the pause (from the first 1 g rise over the
weight at the pause's end) and mentions 1 g or more that came through during
pre-brewing.

`boiler` (added 2026-11-29, left out when not known): `{"current": 92.5, "target": 93.0}`,
the Micra's coffee boiler in °C at the pull: its last reading, at most 30 s before
(the hub reads it every 10 s while awake and never during a shot), only while the
machine is on. pull-web stores it from 4df62d6 (`boiler_current_c`, `boiler_target_c`)
and shows "Boiler 92.5 °C (target 93.0)"; unknown fields were always ignored (201),
a malformed `boiler` is dropped and the shot still stored.

| Status | Meaning | Queue |
|---|---|---|
| 201 `{"created": true, "bean_missing": false}` | stored | `ack` |
| 200 `{"created": false}` | this hub already sent it | `ack` |
| 400 | malformed | `reject` |
| 409 | id used by another hub | `reject` |
| 401 | bad token | stop syncing, show in Info |
| network error, 5xx | | `failed` (backoff) |

An unknown `bean_id` (deleted bag) is stored without bean and reported as
`"bean_missing": true` instead of failing, so it never blocks the queue.

The server fills in `dose_g` from the bean and `grind` from the last shot
with that bean, or of an earlier bag with the same name and roaster (again
when a PATCH changes the bean). The hub never sends them.

## PATCH /hub/shots/{id}

`{"bean_id": "…" | null}` and/or `{"yield_dg": 362}`. 200, 400 or 404 (not
this hub's shot). Same queue mapping as above.

The weight curve comes the same way, as its own queued operation once the final
yield is in:

```json
{"samples": [[1, 0], [2, 1], [3, 4]], "samples_total": 281}
```

`samples` are `[t, w]`: `t` the ShotStopper's shot clock in 0.1 s (non-decreasing),
`w` the weight in 0.1 g, signed, at about 10 Hz (FF1A, `core/src/curve.rs`); the
samples from before the tare are already dropped. `samples_total` is how many the
ShotStopper produced from the first kept one, so `samples_total - len(samples)` were
lost over Bluetooth. At most 3000 samples. A repeat replaces the curve. A curve the
server can't use never fails the request: the answer is 200 with
`"samples_ignored": true`. Stored in `shot_curves`; the test backend shows them on
`GET /pull/shots` (no login, LAN only).

## POST /api/v1/machines/{id}/care/runs

A cleaning run the hub completed (queued and retried like shots, `Op::Care`):

```json
{"id": "<15 chars [a-z0-9]>", "kind": "flush" | "backflush" | "detergent", "at": 1795990000, "cycles": 5, "duration_s": 50}
```

`{id}` in the path is the machine ID from a live `GET /hub/state`. The hub
keeps runs queued when no machine is assigned or can be resolved. The original
run ID and payload survive retries and upgrades. A 201 or 200 clears the
operation. On 403, 404 or 409 the hub keeps it queued with backoff and refreshes
state. The legacy `POST /hub/care` remains for older firmware and queued records
outside the new route's bounds (1–10 cycles and 1–3600 seconds).

`at` (Unix seconds) may be `null` without a wall clock. The server then uses the
time the run arrives. Only the device that started a completed run logs it.

## POST /hub/logs

The hub's log, so problems can be looked at without a USB cable
(pull-web fd36c97). `Content-Type: text/plain; charset=utf-8`, at most 64 KB
(413 above). Headers `X-Pull-Reason: <reason>` (`request`, `crash`, `soak` for the
bench soak test's report; any `[a-z][a-z-]{0,23}` since 2026-11-29, shown as-is in the
log list; before that only request and crash, and "soak test" was refused),
`X-Pull-Build: <int>`, `X-Pull-Uptime-Ms: <int>`. Answers 201 `{"id"}`; 400 for a malformed reason,
401 without a hub token, 429 `{"error":"rate_limited"}` after 30 uploads from
one hub in an hour (the hub drops it, no retry).

- `request`: `/hub/state` carries `logs_wanted` (unix seconds, set by "Get
  logs" on the hub's page; null otherwise). The hub sends once per new value:
  it stores the value as answered (NVS `logs_at`) only when the server took
  the log (201), and until then tries again at each state fetch, up to 3
  times per boot (an upload cut off by sleep, 2026-11-30, was lost before).
  The upload clears it on the server. A listening hub sees it within seconds
  through `/hub/events`, a sleeping one at its next wake. The log is the
  current boot's: deep sleep is a restart, so what the hub logged before it
  slept is gone (only a crash keeps its last 2 KB). Fetch it while awake.
- `crash`: after a restart by a panic or a watchdog the hub sends once by
  itself, when the server first answers. The text then starts with the core
  dump's summary (panic reason, task, PC, backtrace addresses; decode them
  with the build's ELF) and the last 2 KB of log the crashed boot left in RTC
  memory. The core dump is erased once the server took it.

The text (`core::logtext`): a header (version, build, reason, uptime, reset
reason, free RAM), the crash section, then the last 64 KB of log lines, oldest
first (both ESP-IDF's lines and the firmware's). The hub's Wi-Fi password, hub
token and the Micra's token are replaced by `<removed>` wherever they appear;
the server also blanks machine BLE tokens.

## GET /hub/events

Server-sent events. `event: state` with `{"version": "…"}` when the state
changes (checked every second), `: ping` comments every 15 s, `retry: 3000`.
The stream ends after 10 minutes; reconnect. On a new version, GET /hub/state.

Firmware updates do not go through this API: the hub gets them from the
update host (`docs/updates.md`).
