"""The ShotStopper's own update over Wi-Fi (FF19), as the fork's branch `ota`
implements it (AcaiaArduinoBLE FORK.md "Updates over Wi-Fi", ota.h). Pure
logic, no Bluetooth: sim.py drives it, test_update.py checks it.

FF19, 24 bytes little endian (3.3.3 on; the 18-byte form of 3.3.1 is gone):
running build (4), staged build (4), blocked build (4), state, progress,
flags, 0, free heap (4), min free heap (4). Builds come from the version,
three digits per part (3.3.4 = 3003004)."""

from dataclasses import dataclass
import struct

(NOT_RUN, CHECKING, DOWNLOADING, STAGED, CURRENT, NO_WIFI, WIFI_FAILED, SERVER,
 BAD_MANIFEST, DOWNLOAD_FAILED, ABORTED, LOW_MEMORY, SKIPPED) = range(13)
NAMES = ["not-run", "checking", "downloading", "staged", "current", "no-wifi", "wifi-failed", "server",
         "bad-manifest", "download-failed", "aborted", "low-memory", "skipped"]
FLAG_WIFI_SET, FLAG_HTTPS, FLAG_IMPROV_BLE = 0x01, 0x02, 0x04

# How a power-on check ends, for the `update <outcome>` command: the states a
# check can finish in (staged is played with a download in between).
OUTCOMES = {n: s for s, n in enumerate(NAMES) if s not in (NOT_RUN, CHECKING, DOWNLOADING)}


@dataclass
class Status:
    running: int = 3_003_004
    staged: int = 0
    blocked: int = 0
    state: int = NOT_RUN
    progress: int = 0
    flags: int = FLAG_WIFI_SET | FLAG_IMPROV_BLE
    free_heap: int = 142_000
    min_free_heap: int = 98_000

    def encode(self) -> bytes:
        return struct.pack("<IIIBBBBII", self.running, self.staged, self.blocked, self.state,
                           self.progress, self.flags, 0, self.free_heap, self.min_free_heap)


def check_steps(outcome: int, build: int) -> list:
    """(ms after the check starts, field changes) of one power-on check that
    ends in `outcome`. A staged build downloads in 10 % steps first."""
    steps = [(0, {"state": CHECKING, "progress": 0})]
    if outcome == NO_WIFI:
        return [(0, {"state": NO_WIFI})]  # no credentials: the firmware does not even start
    if outcome == STAGED:
        steps.append((2_000, {"state": DOWNLOADING, "progress": 0}))
        steps += [(2_000 + p * 50, {"progress": p}) for p in range(10, 101, 10)]
        steps.append((7_500, {"state": STAGED, "staged": build + 1}))
        return steps
    steps.append((2_000, {"state": outcome}))
    return steps


def can_abort(state: int) -> bool:
    """The machine wins: a run aborts a check or a download in progress."""
    return state in (CHECKING, DOWNLOADING)
