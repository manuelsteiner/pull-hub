"""Parser for scenarios.txt (shared with core/tests/stopper_scenarios.rs)."""

from dataclasses import dataclass, field
from pathlib import Path
import struct

# Characteristic short ids (telemetry fork of AcaiaArduinoBLE, FORK.md).
CHARS = {"goal": 0xFF11, "status": 0xFF12, "time": 0xFF13, "yield": 0xFF14, "link": 0xFF15, "manual": 0xFF16}
WORD = {"time", "yield"}  # uint16 little-endian; the rest are uint8


def encode(char: str, value: int) -> bytes:
    """Bytes as the ShotStopper sends them."""
    return struct.pack("<H", value) if char in WORD else struct.pack("<B", value)


@dataclass
class Scenario:
    name: str
    valve: tuple = (0, 0)
    updates: list = field(default_factory=list)  # (ms, char, value)

    @property
    def length_ms(self) -> int:
        return max([self.valve[1]] + [t for t, _, _ in self.updates])


def _num(s: str) -> int:
    return int(s, 16) if s.startswith("0x") else int(s)


def load(path: Path) -> dict:
    out, cur = {}, None
    for n, raw in enumerate(path.read_text().splitlines(), 1):
        line = raw.strip()
        if not line or line.startswith("#"):
            continue
        w = line.split()
        if w[0] == "scenario" and len(w) == 2:
            cur = Scenario(w[1])
        elif w[0] == "end" and cur:
            out[cur.name], cur = cur, None
        elif w[0] == "valve" and cur and len(w) == 3:
            cur.valve = (_num(w[1]), _num(w[2]))
        elif cur and len(w) == 3 and w[1] in CHARS:
            cur.updates.append((_num(w[0]), w[1], _num(w[2])))
        else:
            raise ValueError(f"{path}:{n}: cannot parse {raw!r}")
    if cur:
        raise ValueError(f"{path}: scenario {cur.name} has no 'end'")
    return out
