"""Export one sound set from haptic.py as raw PCM for the firmware (EXPERIMENT,
design spec "Idea for later: sound"): firmware/sounds/<name>.pcm, 16 kHz
mono signed 16-bit little endian, leading and trailing silence trimmed,
each at haptic.py's loudness. The firmware embeds them (src/audio.rs).

    python3 tools/sound-sketch/export.py [mix]     # default: taptic+drop

Needs numpy. Run from the repository root.
"""
import contextlib
import io
import os
import sys
from pathlib import Path

import numpy as np

HERE = Path(__file__).resolve().parent
OUT = HERE.parent.parent / "firmware" / "sounds"
mix = sys.argv[1] if len(sys.argv) > 1 else "taptic+drop"

# haptic.py writes its WAVs into the current directory when imported: run
# it in a scratch directory, keep only its functions and tables.
sys.path.insert(0, str(HERE))
cwd = os.getcwd()
scratch = OUT.parent / "target" / "sound-sketch"
scratch.mkdir(parents=True, exist_ok=True)
os.chdir(scratch)
with contextlib.redirect_stdout(io.StringIO()):
    import haptic as h
os.chdir(cwd)

voc = h.sets[mix]
OUT.mkdir(parents=True, exist_ok=True)
for name, parts in voc.items():
    x = h.place(0.9, parts)
    x = x / (np.abs(x).max() or 1) * h.LEVEL[name]
    loud = np.nonzero(np.abs(x) > 1e-3)[0]
    x = x[: loud[-1] + 1] if len(loud) else x[:1]
    pcm = (np.clip(x, -1, 1) * 32767).astype("<i2").tobytes()
    (OUT / f"{name}.pcm").write_bytes(pcm)
    print(f"{name:9} {len(x) / h.SR * 1000:5.0f} ms  {len(pcm):6} bytes")
