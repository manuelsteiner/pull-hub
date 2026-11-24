"""Remote runs (FF17 command, FF18 run state) as the fork's branch `remote-start`
implements them (AcaiaArduinoBLE FORK.md, shotStopper.ino `handleCommand()`).
Pure logic, no Bluetooth: sim.py drives it, test_remote.py checks it."""

from dataclasses import dataclass

MAX_ON_S, MAX_OFF_S, MAX_CYCLES = 15, 30, 10
SHOT, STOP, FLUSH, DETERGENT, WATER = 1, 2, 3, 4, 5
NONE, BUSY, PADDLE_ON, NO_SCALE, MANUAL, BAD_ARGS = 0, 1, 2, 3, 4, 5
SRC_NONE, SRC_PADDLE, SRC_HUB = 0, 1, 2
IDLE, ON, PAUSE = 0, 1, 2


@dataclass
class Run:
    """FF18 fields."""
    source: int = SRC_NONE
    kind: int = 0
    phase: int = IDLE
    cycle: int = 0
    cycles: int = 0
    refusal: int = NONE
    seq: int = 0

    def encode(self) -> bytes:
        return bytes([self.source, self.kind, self.phase, self.cycle, self.cycles, self.refusal, self.seq])


def check(cmd: bytes, *, running: bool, paddle_on: bool, scale_ready: bool, manual: bool) -> int:
    """The refusal for a start command (0 = accepted), in the fork's order."""
    if len(cmd) != 4:
        return BAD_ARGS
    op, a, b, c = cmd
    timed = op in (FLUSH, DETERGENT, WATER)
    ok = op == SHOT or (timed and 1 <= a <= MAX_ON_S and (op == FLUSH or (1 <= b <= MAX_OFF_S and 1 <= c <= MAX_CYCLES)))
    if not ok:
        return BAD_ARGS
    if running:
        return BUSY
    if paddle_on:
        return PADDLE_ON
    if op == SHOT and not scale_ready:
        return NO_SCALE
    if op == SHOT and manual:
        return MANUAL
    return NONE


def phases(op: int, a: int, b: int, c: int) -> list:
    """(start_ms, phase, cycle) of a timed run, then (end_ms, IDLE, 0).
    A backflush ends after the last "on" phase (no trailing pause)."""
    cycles = 1 if op == FLUSH else c
    out, t = [], 0
    for n in range(1, cycles + 1):
        out.append((t, ON, n))
        t += a * 1000
        if n < cycles:
            out.append((t, PAUSE, n))
            t += b * 1000
    out.append((t, IDLE, 0))
    return out
