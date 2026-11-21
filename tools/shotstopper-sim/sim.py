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

Runs in the pull-dev container against the host's BlueZ through the mounted
system bus socket:

    DBUS_SYSTEM_BUS_ADDRESS=unix:path=/run/host-dbus/system_bus_socket \\
        ~/.cache/pull-sim-venv/bin/python sim.py

Commands: normal | flush | dropout | manual | link <n> | status <n> | goal <g> | arm <0|1> | show | help | quit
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

import scenarios

log = logging.getLogger("sim")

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
    def __init__(self, server: BlessServer, base16: bool, with_manual: bool = True):
        self.server = server
        self.base16 = base16
        self.with_manual = with_manual
        self.service = uuid(0x0FFE, base16)
        self.values = {"goal": 36, "status": 0, "time": 0, "yield": 0, "link": 0, "manual": 0}
        self.in_shot = False
        self.manual_written_during_shot = False
        self.task = None
        self.t0 = time.monotonic()

    def u(self, char: str) -> str:
        return uuid(scenarios.CHARS[char], self.base16)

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
        self.server.read_request_func = self.on_read
        self.server.write_request_func = self.on_write

    def stamp(self) -> str:
        return f"{time.monotonic() - self.t0:8.3f}"

    def name_of(self, char_uuid) -> str:
        short = int(str(char_uuid)[-4:], 16)
        return next(n for n, s in scenarios.CHARS.items() if s == short)

    def on_read(self, characteristic, **_):
        name = self.name_of(characteristic.uuid)
        log.info("%s read  %-6s -> %d", self.stamp(), name, self.values[name])
        return characteristic.value

    def on_write(self, characteristic, value, **_):
        name = self.name_of(characteristic.uuid)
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
                log.info("%s valve %s", self.stamp(), "OPEN (paddle left)" if v else "CLOSED")
            elif char == "manual" and self.manual_written_during_shot:
                log.info("%s manual stays %d (written during the shot)", self.stamp(), self.values["manual"])
            else:
                self.set(char, v)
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
        elif cmd == "arm" and len(args) == 1 and ss.with_manual:
            ss.set("manual", 1 if args[0] == "1" else 0)
        elif cmd == "goal" and len(args) == 1:
            ss.values["goal"] = int(args[0])
            ss.server.get_characteristic(ss.u("goal")).value = bytearray([int(args[0])])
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
    args = ap.parse_args()
    logging.basicConfig(level=logging.INFO, format="%(message)s")

    all_scenarios = scenarios.load(args.scenarios)
    server = BlessServer(name=args.name, adapter=args.adapter)
    ss = ShotStopper(server, args.uuid16, with_manual=not args.no_manual)
    await ss.setup()
    await server.start()
    log.info("advertising as %r, service %s", args.name, ss.service)
    # Like the firmware: the scale shows up about a second after boot.
    await asyncio.sleep(1)
    ss.set("link", 3)
    if args.play:
        ss.task = asyncio.create_task(ss.play(all_scenarios[args.play]))
    try:
        await repl(ss, all_scenarios)
    finally:
        await server.stop()


if __name__ == "__main__":
    asyncio.run(main())
