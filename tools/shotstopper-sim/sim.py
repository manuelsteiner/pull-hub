"""ShotStopper BLE simulator (telemetry fork of AcaiaArduinoBLE).

Advertises as "shotStopper" with service 0x0FFE and the characteristics
FF11 (goal, read/write), FF12-FF15 (status, time, yield, link; read +
notify) and FF16 (manual next shot; read/write/notify), in ArduinoBLE's
128-bit form 00000000-0000-0000-0000-00000000ffxx. Plays the scripted shots
from scenarios.txt on command.

FF16 like the fork: read when a shot starts; a manual shot has no latch
(status 2 is dropped from the script) and FF16 goes back to 0 at its end,
unless the hub wrote FF16 during that shot. Use `--no-manual` to act like
older firmware without FF16.

FF17/FF18 (remote runs) like the fork's `remote-start` branch: FF17 takes
`op a b c`, FF18 reports the run and the answer (refusal and a counter that
moves on every command). Timed runs open the "valve" in their on phases; a
remote shot plays the normal scenario without the latch. `paddle 1` makes
the next start answer "paddle on". A paddle shot shows in FF18 as source 1
(kind 0 until the latch, then 1). `--no-remote` drops FF17/FF18.

FF19 (its own update over Wi-Fi) like the fork's `ota` branch: a check
3 s after start-up that ends as `--update` says (default "current"),
`update <outcome>` runs another one. A scenario or a remote run during a
check or download aborts it ("the machine wins"). `--no-update` drops FF19.

Runs in the pull-dev container against the host's BlueZ through the mounted
system bus socket:

    DBUS_SYSTEM_BUS_ADDRESS=unix:path=/run/host-dbus/system_bus_socket \\
        ~/.cache/pull-sim-venv/bin/python sim.py

Commands: normal | flush | dropout | manual | link <n> | status <n> | goal <g> | arm <0|1> | paddle <0|1> | update [outcome] | show | help | quit
"""

import argparse
import asyncio
import logging
import sys
import time
from pathlib import Path

from dbus_fast.auth import UID_NOT_SPECIFIED, AuthExternal

import bless.backends.bluezdbus.server as bluez_server
from bless import BlessServer, GATTAttributePermissions, GATTCharacteristicProperties

import remote
import scenarios
import update

log = logging.getLogger("sim")

# FF17 (write only), FF18 (7 bytes) and FF19 (18 bytes): not in scenarios.txt.
REMOTE_CHARS = {"command": 0xFF17, "run": 0xFF18, "update": 0xFF19}
UPDATE_START_DELAY_S = 3  # like UPDATE_START_DELAY_MS in ota.h
SCENARIOS = {}

# The host's dbus-daemon sees the container's uid mapped (1000 -> 1001000),
# so do not claim a uid in AUTH EXTERNAL: let the daemon use the socket's
# peer credentials.
_MessageBus = bluez_server.MessageBus
bluez_server.MessageBus = lambda **kw: _MessageBus(auth=AuthExternal(UID_NOT_SPECIFIED), **kw)


def uuid(short: int, base16: bool) -> str:
    if base16:
        return f"0000{short:04x}-0000-1000-8000-00805f9b34fb"
    return f"00000000-0000-0000-0000-00000000{short:04x}"


class ShotStopper:
    def __init__(self, server: BlessServer, base16: bool, with_manual: bool = True, with_remote: bool = True,
                 with_update: bool = True, build: int = 1):
        self.server = server
        self.base16 = base16
        self.with_manual = with_manual
        self.with_remote = with_remote
        self.run = remote.Run()
        self.paddle_on = False
        self.remote_task = None
        self.with_update = with_update
        self.up = update.Status(running=build)
        self.update_task = None
        self.service = uuid(0x0FFE, base16)
        self.values = {"goal": 36, "status": 0, "time": 0, "yield": 0, "link": 0, "manual": 0}
        self.in_shot = False
        self.manual_written_during_shot = False
        self.task = None
        self.t0 = time.monotonic()

    def u(self, char: str) -> str:
        return uuid(REMOTE_CHARS.get(char) or scenarios.CHARS[char], self.base16)

    async def setup(self):
        await self.server.add_new_service(self.service)
        rw = GATTCharacteristicProperties.read | GATTCharacteristicProperties.write
        rn = GATTCharacteristicProperties.read | GATTCharacteristicProperties.notify
        rwn = rw | GATTCharacteristicProperties.notify
        perm_rw = GATTAttributePermissions.readable | GATTAttributePermissions.writeable
        for name in scenarios.CHARS:
            if name == "manual" and not self.with_manual:
                continue
            props, perms = {"goal": (rw, perm_rw), "manual": (rwn, perm_rw)}.get(name, (rn, GATTAttributePermissions.readable))
            value = bytearray(scenarios.encode(name, self.values[name]))
            await self.server.add_new_characteristic(self.service, self.u(name), props, value, perms)
        if self.with_remote:
            w = GATTCharacteristicProperties.write
            await self.server.add_new_characteristic(self.service, self.u("command"), w, bytearray(4), GATTAttributePermissions.writeable)
            await self.server.add_new_characteristic(self.service, self.u("run"), rn, bytearray(self.run.encode()), GATTAttributePermissions.readable)
        if self.with_update:
            await self.server.add_new_characteristic(self.service, self.u("update"), rn, bytearray(self.up.encode()), GATTAttributePermissions.readable)
        self.server.read_request_func = self.on_read
        self.server.write_request_func = self.on_write

    def stamp(self) -> str:
        return f"{time.monotonic() - self.t0:8.3f}"

    def name_of(self, char_uuid) -> str:
        short = int(str(char_uuid)[-4:], 16)
        return next(n for n, s in {**scenarios.CHARS, **REMOTE_CHARS}.items() if s == short)

    def on_read(self, characteristic, **_):
        name = self.name_of(characteristic.uuid)
        shown = bytes(characteristic.value).hex(" ") if name in ("run", "update") else self.values[name]
        log.info("%s read  %-6s -> %s", self.stamp(), name, shown)
        return characteristic.value

    def on_write(self, characteristic, value, **_):
        name = self.name_of(characteristic.uuid)
        if name == "command":
            self.command(bytes(value))
            return
        if name not in ("goal", "manual") or len(value) != 1:
            log.warning("%s ignored write to %s: %s", self.stamp(), name, bytes(value).hex())
            return
        if name == "manual":
            v = 1 if value[0] == 1 else 0
            characteristic.value = bytearray([v])
            self.values["manual"] = v
            self.manual_written_during_shot = self.in_shot
            log.info("%s write manual <- %d (next shot %s)", self.stamp(), v, "manual" if v else "auto")
            return
        characteristic.value = value
        self.values["goal"] = value[0]
        log.info("%s write goal   <- %d g (stored)", self.stamp(), value[0])

    def set(self, name: str, v: int):
        # Like setStatus()/setLink() in the firmware, status, link and manual
        # notify only on change; time and yield notify on every write.
        if name in ("status", "link", "manual") and self.values[name] == v:
            return
        self.values[name] = v
        ch = self.server.get_characteristic(self.u(name))
        ch.value = bytearray(scenarios.encode(name, v))
        self.server.update_value(self.service, self.u(name))
        log.info("%s notify %-6s = %s", self.stamp(), name, f"0x{v:04x}" if v == 0xFFFF else v)

    # ---- remote runs (FF17/FF18) ----

    def publish(self):
        ch = self.server.get_characteristic(self.u("run"))
        ch.value = bytearray(self.run.encode())
        self.server.update_value(self.service, self.u("run"))
        log.info("%s notify run    = %s", self.stamp(), self.run.encode().hex(" "))

    def command(self, cmd: bytes):
        self.run.seq = (self.run.seq + 1) & 0xFF
        log.info("%s write command <- %s", self.stamp(), cmd.hex(" "))
        if cmd[:1] == bytes([remote.STOP]):
            self.run.refusal = remote.NONE
            if self.remote_task and not self.remote_task.done():
                self.remote_task.cancel()
                log.info("%s remote stop", self.stamp())
            self.publish()
            return
        running = (self.remote_task is not None and not self.remote_task.done()) or (self.task is not None and not self.task.done())
        ready = self.values["link"] & 2 != 0
        why = remote.check(cmd, running=running, paddle_on=self.paddle_on, scale_ready=ready, manual=self.values["manual"] == 1)
        self.run.refusal = why
        if why:
            log.info("%s refused: %d", self.stamp(), why)
            self.publish()
            return
        self.abort_update()
        self.remote_task = asyncio.create_task(self.remote_shot() if cmd[0] == remote.SHOT else self.timed(*cmd))

    async def remote_shot(self):
        """The normal scenario without the latch, started by the hub."""
        sc = SCENARIOS["normal"]
        self.run.source, self.run.kind, self.run.phase = remote.SRC_HUB, remote.SHOT, remote.ON
        self.publish()
        start = time.monotonic()
        events = [(sc.valve[0], "valve", 1), (sc.valve[1], "valve", 0)] + [u for u in sc.updates if not (u[1] == "status" and u[2] == 2)]
        try:
            for at, char, v in sorted(events, key=lambda e: e[0]):
                await asyncio.sleep(max(0, start + at / 1000 - time.monotonic()))
                if char == "valve":
                    log.info("%s valve %s", self.stamp(), "OPEN (hub shot)" if v else "CLOSED")
                    if not v:
                        self.end_run()
                else:
                    self.set(char, v)
        except asyncio.CancelledError:
            log.info("%s valve CLOSED (stopped)", self.stamp())
            self.set("time", int((time.monotonic() - start) * 10))
            self.set("status", 3)
            self.end_run()
            await asyncio.sleep(3)
            self.set("yield", 200)
            self.set("status", 4)

    async def timed(self, op, a, b, c):
        start = time.monotonic()
        self.run.source, self.run.kind = remote.SRC_HUB, op
        self.run.cycles = 1 if op == remote.FLUSH else c
        try:
            for at, phase, cycle in remote.phases(op, a, b, c):
                await asyncio.sleep(max(0, start + at / 1000 - time.monotonic()))
                if phase == remote.IDLE:
                    break
                self.run.phase, self.run.cycle = phase, cycle
                log.info("%s valve %s", self.stamp(), "OPEN" if phase == remote.ON else "CLOSED")
                self.publish()
        except asyncio.CancelledError:
            pass
        log.info("%s valve CLOSED", self.stamp())
        self.end_run()

    def end_run(self):
        self.run.source, self.run.kind, self.run.phase, self.run.cycle, self.run.cycles = remote.SRC_NONE, 0, remote.IDLE, 0, 0
        self.publish()

    # ---- its own update (FF19) ----

    def set_update(self, **changes):
        # Like publishUpdateStatus(): notify when bytes 0-9 change (the heap
        # bytes stay put here, so heap-only notifications never happen).
        old = self.up.encode()[:16]
        for k, v in changes.items():
            setattr(self.up, k, v)
        if not self.with_update or self.up.encode()[:16] == old:
            return
        ch = self.server.get_characteristic(self.u("update"))
        ch.value = bytearray(self.up.encode())
        self.server.update_value(self.service, self.u("update"))
        u = self.up
        log.info("%s notify update = build %d staged %d blocked %d %s %d%%", self.stamp(), u.running, u.staged,
                 u.blocked, update.NAMES[u.state], u.progress)

    def start_update(self, outcome: int):
        if self.update_task and not self.update_task.done():
            self.update_task.cancel()
        if outcome == update.STAGED and self.up.staged:
            outcome = update.CURRENT  # one staged build per power-on: the firmware does not check again
        self.update_task = asyncio.create_task(self.check(outcome))

    async def check(self, outcome: int):
        start = time.monotonic()
        try:
            for at, changes in update.check_steps(outcome, self.up.running):
                await asyncio.sleep(max(0, start + at / 1000 - time.monotonic()))
                self.set_update(**changes)
        except asyncio.CancelledError:
            pass

    def abort_update(self):
        """The machine wins: a run stops a check or download in progress."""
        if self.with_update and update.can_abort(self.up.state):
            if self.update_task:
                self.update_task.cancel()
            log.info("%s update aborted, the machine is in use", self.stamp())
            self.set_update(state=update.ABORTED)

    def paddle_run(self, kind: int | None):
        """FF18 for a paddle shot: source 1, kind 0 until the latch; None = over."""
        if not self.with_remote:
            return
        if kind is None:
            self.end_run()
        else:
            self.run.source, self.run.kind, self.run.phase = remote.SRC_PADDLE, kind, remote.ON
            self.publish()

    async def play(self, sc: scenarios.Scenario):
        manual = self.values["manual"] == 1
        log.info("%s ---- %s (%.1f s)%s", self.stamp(), sc.name, sc.length_ms / 1000, " MANUAL" if manual else "")
        start = time.monotonic()
        updates = sc.updates
        if manual:
            # Like the fork: no latch; FF16 back to 0 when the shot ends.
            updates = [u for u in updates if not (u[1] == "status" and u[2] == 2) and u[1] != "manual"]
            updates.append((sc.valve[1], "manual", 0))
        elif not self.with_manual:
            updates = [u for u in updates if u[1] != "manual"]
        events = [(sc.valve[0], "valve", 1), (sc.valve[1], "valve", 0)] + updates
        for at, char, v in sorted(events, key=lambda e: e[0]):
            delay = start + at / 1000 - time.monotonic()
            if delay > 0:
                await asyncio.sleep(delay)
            if char == "valve":
                self.in_shot = bool(v)
                if v:
                    self.manual_written_during_shot = False
                    self.abort_update()
                log.info("%s valve %s", self.stamp(), "OPEN (paddle left)" if v else "CLOSED")
                self.paddle_run(0 if v else None)
            elif char == "manual" and self.manual_written_during_shot:
                log.info("%s manual stays %d (written during the shot)", self.stamp(), self.values["manual"])
            else:
                self.set(char, v)
                if char == "status" and v == 2:
                    self.paddle_run(remote.SHOT)  # latched: now it is a shot
        log.info("%s ---- %s done", self.stamp(), sc.name)


async def repl(ss: ShotStopper, all_scenarios: dict):
    loop = asyncio.get_running_loop()
    print(__doc__.strip().splitlines()[-1])
    while True:
        line = await loop.run_in_executor(None, sys.stdin.readline)
        if not line:
            return
        w = line.split()
        if not w:
            continue
        cmd, args = w[0], w[1:]
        if cmd in ("quit", "exit"):
            return
        if cmd in all_scenarios:
            if ss.task and not ss.task.done():
                print("a scenario is still running")
                continue
            ss.task = asyncio.create_task(ss.play(all_scenarios[cmd]))
        elif cmd in ("link", "status", "time", "yield") and len(args) == 1:
            ss.set(cmd, int(args[0], 0))
        elif cmd == "paddle" and len(args) == 1:
            ss.paddle_on = args[0] == "1"
            print("paddle", "on (remote starts are refused)" if ss.paddle_on else "off")
        elif cmd == "arm" and len(args) == 1 and ss.with_manual:
            ss.set("manual", 1 if args[0] == "1" else 0)
        elif cmd == "goal" and len(args) == 1:
            ss.values["goal"] = int(args[0])
            ss.server.get_characteristic(ss.u("goal")).value = bytearray([int(args[0])])
        elif cmd == "update" and len(args) <= 1 and ss.with_update:
            if args and args[0] in update.OUTCOMES:
                ss.start_update(update.OUTCOMES[args[0]])
            else:
                print("update", update.NAMES[ss.up.state], ss.up, "| outcomes:", " ".join(update.OUTCOMES))
        elif cmd == "show":
            print(ss.values, "connected:", await ss.server.is_connected())
        else:
            print(__doc__.strip().splitlines()[-1], "| scenarios:", " ".join(sorted(all_scenarios)))


async def main():
    ap = argparse.ArgumentParser(description="ShotStopper BLE simulator")
    ap.add_argument("--name", default="shotStopper")
    ap.add_argument("--adapter", default=None, help="BlueZ adapter, e.g. hci0")
    ap.add_argument("--uuid16", action="store_true", help="use Bluetooth base 16-bit UUIDs instead of ArduinoBLE's 128-bit form")
    ap.add_argument("--scenarios", type=Path, default=Path(__file__).with_name("scenarios.txt"))
    ap.add_argument("--play", help="play one scenario after start-up, then keep running")
    ap.add_argument("--no-manual", action="store_true", help="act like firmware before FF16 (no manual next shot)")
    ap.add_argument("--no-remote", action="store_true", help="act like firmware before FF17/FF18 (no remote runs)")
    ap.add_argument("--no-update", action="store_true", help="act like firmware before FF19 (no update over Wi-Fi)")
    ap.add_argument("--build", type=int, default=3_003_004, help="running build in FF19 (3.3.4 = 3003004)")
    ap.add_argument("--update", default="current", choices=sorted(update.OUTCOMES), help="how the power-on update check ends")
    args = ap.parse_args()
    logging.basicConfig(level=logging.INFO, format="%(message)s")

    all_scenarios = scenarios.load(args.scenarios)
    SCENARIOS.update(all_scenarios)
    server = BlessServer(name=args.name, adapter=args.adapter)
    ss = ShotStopper(server, args.uuid16, with_manual=not args.no_manual, with_remote=not args.no_remote,
                     with_update=not args.no_update, build=args.build)
    await ss.setup()
    await server.start()
    log.info("advertising as %r, service %s", args.name, ss.service)
    # Like the firmware: the scale shows up about a second after boot.
    await asyncio.sleep(1)
    ss.set("link", 3)
    if ss.with_update:
        asyncio.get_running_loop().call_later(UPDATE_START_DELAY_S - 1, ss.start_update, update.OUTCOMES[args.update])
    if args.play:
        ss.task = asyncio.create_task(ss.play(all_scenarios[args.play]))
    try:
        await repl(ss, all_scenarios)
    finally:
        await server.stop()


if __name__ == "__main__":
    asyncio.run(main())
