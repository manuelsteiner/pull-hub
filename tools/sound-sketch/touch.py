"""Interaction sounds instead of intros (design spec, "Idea for later: sound").
Writes the WAVs into the current directory, timed to the trial scenarios
(`carousel-drag`, `manual`, `theme`, `done`, `cold-shot`). Needs numpy.
16 kHz mono 16-bit, the board's format.

Two families, both short and dry (no tails, nothing tonal to hum along to):
- porcelain: a spoon tapping a cup (inharmonic modes, ~2.3 kHz), for the
  moments that matter: done (two taps), latch (one light tap), problem
  (a damped, lower knock).
- tock: a 5-10 ms click with a little body, like a dial's detent (wood or
  dry), for touches: a bean settling in the carousel, arming the manual shot,
  the appearance button. Higher for "on", lower for "off"; a dull double knock
  at the end of the carousel."""
import numpy as np, wave

SR = 16000
rng = np.random.default_rng(3)

def tail(s, ms=8):  # fade the last few ms so nothing clicks at the end
    n = int(ms * SR / 1000); s[-n:] *= np.linspace(1, 0, n); return s

def modal(f, modes, dur, amp=1.0, noise=0.0):
    """Struck object: sum of decaying sines (ratio, gain, decay s), plus an
    optional noise burst for the strike."""
    t = np.arange(int(dur * SR)) / SR; s = np.zeros_like(t)
    for r, g, d in modes:
        if f * r < SR / 2 - 300:
            s += g * np.sin(2 * np.pi * f * r * t + rng.uniform(0, 6.28)) * np.exp(-t / d)
    if noise:
        s += noise * rng.standard_normal(len(t)) * np.exp(-t / 0.002)
    s *= np.minimum(t / 0.0005, 1)
    return amp * tail(s)

PORCELAIN = [(1, 1, .09), (2.32, .5, .05), (4.25, .25, .025), (6.63, .12, .015)]
WOOD = [(1, 1, .018), (3.9, .35, .006)]
DRY = [(1, 1, .006), (2.7, .4, .003)]

def cup(f=2300, amp=1.0):   return modal(f, PORCELAIN, .35, amp, noise=.15)
def knock(f=900, amp=1.0):  return modal(f, [(1, 1, .03), (2.32, .3, .012)], .12, amp, noise=.1)
def wood(f=1500, amp=1.0):  return modal(f, WOOD, .08, amp, noise=.05)
def dry(f=2600, amp=1.0):   return modal(f, DRY, .03, amp, noise=.2)

def mix(length, parts):
    out = np.zeros(int(length * SR))
    for at, s in parts:
        i = int(at * SR); n = min(len(s), len(out) - i); out[i:i + n] += s[:n]
    return out

def save(name, x, peak_db):
    x = x / (np.abs(x).max() or 1) * 10 ** (peak_db / 20)
    with wave.open(name + ".wav", "wb") as w:
        w.setnchannels(1); w.setsampwidth(2); w.setframerate(SR)
        w.writeframes((x * 32767).astype("<i2").tobytes())

# Carousel (`carousel-drag`): a short drag springs back (silent), two swipes
# settle on the next bean (one tock each, on release), the last swipe
# rubber-bands at the end (a dull double knock).
for name, tock in (("wood", wood), ("dry", dry)):
    save(f"carousel-{name}", mix(7.55, [
        (4.5, tock()), (5.5, tock()),
        (6.5, tock(f=(1500 if name == "wood" else 2600) * .6, amp=.6)),
        (6.56, tock(f=(1500 if name == "wood" else 2600) * .6, amp=.4)),
    ]), -12)
    # Manual (`manual`): tap the target to arm (higher), tap again to disarm (lower).
    base = 1500 if name == "wood" else 2600
    save(f"manual-{name}", mix(7.55, [(3.5, tock(f=base * 1.25)), (6.0, tock(f=base * .8))]), -12)
    # Appearance button (`theme`): three taps, one tock each.
    save(f"theme-{name}", mix(9.85, [(4.5, tock()), (6.0, tock()), (7.0, tock())]), -12)

# Porcelain family: done (two taps, like a toast), latch (one light tap),
# problem (a damped knock, lower, twice).
save("done-porcelain", mix(8.45, [(0.05, cup()), (0.2, cup(2450, .8))]), -6)
save("latch-porcelain", mix(6.55, [(3.0, cup(2600, .7))]), -8)
save("problem-knock", mix(1.0, [(0.05, knock()), (0.22, knock(820, .8))]), -8)
