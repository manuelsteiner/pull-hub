#!/usr/bin/env python3
"""Read-only look at a La Marzocco Linea Micra over Bluetooth.

Finds the Micra, signs in with its BLE token, reads machine mode, water tank, boilers and
the Device Information strings, and disconnects. It never writes to the command
characteristic (0b...): the only writes are the sign-in (token) and the names
of the values asked for, as the La Marzocco app does.

The protocol follows Apollo 2 (github.com/mlsorensen/Apollo2,
src/core/micra_link.cpp, MIT) and pylamarzocco.

    pip install bleak
    python3 tools/micra/status.py [--token-file ~/.config/pull-micra/ble-token]

The Micra accepts one Bluetooth client: close the La Marzocco app first.
"""

import argparse
import asyncio
import json
import os
import sys

from bleak import BleakClient, BleakScanner

READ = "0a0b7847-e12b-09a8-b04b-8e0922a9abab"  # ask (write name) / answer (read)
AUTH = "0d0b7847-e12b-09a8-b04b-8e0922a9abab"  # token, raw UTF-8, no NUL
CONFIG_SEED = "0c0b7847-e12b-09a8-b04b-8e0922a9abab"  # only in pairing mode
DIS = {"manufacturer": "2a29", "model": "2a24", "serial": "2a25", "firmware": "2a26", "software": "2a28"}


def full(short):
    return f"0000{short}-0000-1000-8000-00805f9b34fb"


async def ask(client, name):
    await client.write_gatt_char(READ, name.encode() + b"\0", response=True)
    await asyncio.sleep(0.15)  # the machine swaps in its answer
    raw = bytes(await client.read_gatt_char(READ)).rstrip(b"\0")
    try:
        return json.loads(raw)
    except ValueError:
        return raw  # not JSON: token rejected, or an unknown name


async def main():
    p = argparse.ArgumentParser()
    p.add_argument("--token-file", default=os.path.expanduser("~/.config/pull-micra/ble-token"))
    p.add_argument("--scan", type=float, default=15.0, help="seconds to look for the Micra")
    a = p.parse_args()
    token = open(a.token_file).read().strip()

    print(f"looking for the Micra ({a.scan:.0f} s)...")
    dev = await BleakScanner.find_device_by_filter(
        lambda d, ad: (d.name or ad.local_name or "").upper().startswith("MICRA"), timeout=a.scan
    )
    if dev is None:
        sys.exit("not found: is it on, nearby, and the app closed?")
    print(f"found {dev.name} ({dev.address}), connecting...")

    async with BleakClient(dev, timeout=20.0) as client:
        uuids = {c.uuid for s in client.services for c in s.characteristics}
        if AUTH not in uuids:
            if CONFIG_SEED in uuids:
                sys.exit("the Micra is in pairing mode: switch it off and on again")
            sys.exit("the Micra's characteristics are missing")
        await client.write_gatt_char(AUTH, token.encode(), response=True)
        for k, short in DIS.items():
            try:
                print(f"{k:>12}: {bytes(await client.read_gatt_char(full(short))).decode(errors='replace').strip(chr(0))}")
            except Exception as e:  # not every unit has every string
                print(f"{k:>12}: ({e})")
        for name in ("machineMode", "tankStatus", "isPlumbedIn", "smartStandBy", "machineCapabilities"):
            print(f"{name:>12}: {await ask(client, name)}")
        boilers = await ask(client, "boilers")
        if isinstance(boilers, list):
            for b in boilers:
                extra = "" if b.get("isEnabled", True) else " (off)"
                print(f"{b.get('id', '?'):>12}: {b.get('current')} °C, target {b.get('target')} °C{extra}")
        else:
            print(f"{'boilers':>12}: {boilers!r} (not JSON: token rejected?)")
    print("disconnected")


asyncio.run(main())
