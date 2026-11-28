# ShotStopper simulator

A BLE peripheral that behaves like a ShotStopper running the telemetry fork of
AcaiaArduinoBLE (`FORK.md` there): name `shotStopper`, service `0x0FFE`,
FF11 goal weight (read/write), FF12 status, FF13 time, FF14 yield and FF15
link (read + notify), all in ArduinoBLE's 128-bit form
`00000000-0000-0000-0000-00000000ffxx`. It plays the shots in
`scenarios.txt`, the same file `core/tests/stopper_scenarios.rs` plays through
the hub's protocol logic.

It runs in `pull-dev` and uses the NUC's adapter through the host's system bus
(the `host-dbus` device mounts `/run/dbus/system_bus_socket` at
`/run/host-dbus/system_bus_socket`). No host D-Bus policy change is needed:
BlueZ's default policy lets anyone register a GATT application and an
advertisement. The simulator authenticates without a uid (the container's uid
is mapped on the host), so the daemon uses the socket's peer credentials.

## Run

```sh
python3 -m venv ~/.cache/pull-sim-venv && ~/.cache/pull-sim-venv/bin/pip install -r requirements.txt
export DBUS_SYSTEM_BUS_ADDRESS=unix:path=/run/host-dbus/system_bus_socket
~/.cache/pull-sim-venv/bin/python sim.py              # then type: normal, flush, dropout, manual, show, quit
~/.cache/pull-sim-venv/bin/python sim.py --play normal
~/.cache/pull-sim-venv/bin/python -m unittest         # scenario parser, remote runs and FF19, no Bluetooth needed
```

Commands: `normal`, `flush`, `dropout`, `manual` (scenarios), `link <n>`,
`status <n>`, `time <n>`, `yield <n>`, `goal <g>`, `arm <0|1>` (FF16 as if
the hub wrote it), `paddle <0|1>`, `update [outcome]`, `show`, `quit`. Like the firmware, status, link and manual
notify only on change; the scale "connects" (link 3) a second after start.
`--uuid16` switches to Bluetooth base UUIDs.

FF16 (manual next shot) follows the fork: read when a scenario starts; while
it is 1 the script's latch (status 2) is dropped and FF16 goes back to 0 when
the valve closes, unless the hub wrote FF16 during that shot. `--no-manual`
acts like firmware before FF16 (the characteristic is missing).

FF17/FF18 (remote runs, the fork's `remote-start` branch) are there unless
`--no-remote`: FF17 takes `op a b c` (1 shot, 2 stop, 3 flush, 4 detergent
backflush, 5 water backflush), FF18 notifies the run state and the answer
(refusal and a counter that moves on every command). The limits and the
order of the refusals follow `handleCommand()` (`remote.py`, tested by
`test_remote.py`). A timed run logs the valve opening in its on phases; a
remote shot plays `normal` without the latch; `paddle 1` makes the next start
answer "paddle on". A paddle shot shows in FF18 too: source 1, kind 0 until
the latch (status 2), then 1.

FF19 (its own update over Wi-Fi, the fork's `ota` branch) is there unless
`--no-update`: 24 bytes, running build (`--build`, default 3003004 = 3.3.4), staged and
blocked build, state, progress, flags and two fixed heap values (`update.py`,
tested by `test_update.py`). Like the firmware, a check starts 3 s after
start-up; it ends as `--update` says (default `current`). `update <outcome>`
runs another check: `staged` downloads in 10 % steps and stages build + 1,
the others (`current`, `no-wifi`, `wifi-failed`, `server`, `bad-manifest`,
`download-failed`, `aborted`, `low-memory`, `skipped`) end after 2 s.
`update` alone prints the state. A scenario or a remote run started during
a check or a download aborts it (state `aborted`), as on the machine.
FF19 notifies only when its first 16 bytes change (not for the heap).

## Check with a phone

nRF Connect (Android/iOS): scan, find `shotStopper` (the name is in the scan
response, the 128-bit service UUID in the advertisement), connect, enable
notifications on FF12-FF15, then type `normal` in the simulator: status goes
1, 2 (at 3 s), 3 (28.6 s, with time 0x011E = 286), 4 with yield 0x016A = 362.
Writing FF11 shows `write goal <- N g` in the log.

The NUC has one adapter, and BlueZ cannot connect to its own advertisement,
so a host-side client would need a second adapter. The hub's protocol logic is
tested in-process against the same scenarios instead.
