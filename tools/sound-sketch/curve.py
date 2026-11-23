"""Sound for the crema curve only, the logo's last little stroke (design spec,
"Idea for later: sound"). The outline stays silent.

Wake: the curve draws 0.8-1.8 s (ease). Sleep: it undraws 0.3-1.1 s after
the sleep starts; the clips here start 0.6 s before the sleep, so 0.9-1.7 s.
Writes curve-<variant>-wake.wav and -sleep.wav. Needs numpy. 16 kHz mono."""
import numpy as np, wave

SR = 16000
E6, A6 = 1318.5, 1760.0


def tl(d):
    return np.arange(int(d * SR)) / SR


def fade_end(s, ms=10):
    n = int(ms * SR / 1000)
    s[-n:] *= np.linspace(1, 0, n)
    return s


def modal(f, modes, dur, amp=1.0):
    t = tl(dur)
    s = sum(g * np.sin(2 * np.pi * f * r * t) * np.exp(-t / d) for r, g, d in modes if f * r < 7700)
    return amp * fade_end(s * np.minimum(t / 0.001, 1))


def glint(f=3100, amp=1.0):  # a tiny high porcelain tap, like light catching
    return modal(f, [(1, 1, .06), (2.32, .3, .02)], .25, amp)


def bell(f, amp=1.0):  # the done chime's bell, shorter
    return modal(f, [(1, 1, .22), (2.76, .2, .08)], .7, amp)


def tock(f=1100, amp=1.0):  # wood, "clicks into place"
    return modal(f, [(1, 1, .02), (3.9, .3, .006)], .08, amp)


def plip(f0, f1, amp=1.0):
    t = tl(.16)
    f = np.where(t < .04, f0 * (f1 / f0) ** (t / .04), f1)
    return amp * fade_end(np.sin(2 * np.pi * np.cumsum(f) / SR) * np.minimum(t / .002, 1) * np.exp(-t / .04))


def stroke(t0, t1, f0, f1, amp=1.0):
    """A pure sine drawn with the curve: pitch follows the ease, volume swells
    and fades with it. No noise, no echo."""
    t = tl(t1 - t0 + .3)
    x = np.clip(t / (t1 - t0), 0, 1)
    e = x * x * (3 - 2 * x)  # the curve's ease
    f = f0 * (f1 / f0) ** e
    env = np.sin(np.pi * np.clip(t / (t1 - t0 + .3), 0, 1)) ** 2
    return amp * np.sin(2 * np.pi * np.cumsum(f) / SR) * env


def mix(length, parts):
    out = np.zeros(int(length * SR))
    for at, s in parts:
        i = int(at * SR)
        n = min(len(s), len(out) - i)
        out[i:i + n] += s[:n]
    return out


def save(name, x, peak_db=-12):
    x = x / (np.abs(x).max() or 1) * 10 ** (peak_db / 20)
    with wave.open(name + ".wav", "wb") as w:
        w.setnchannels(1)
        w.setsampwidth(2)
        w.setframerate(SR)
        w.writeframes((x * 32767).astype("<i2").tobytes())


W, S = 3.05, 3.6  # clip lengths: wake, sleep
W0, W1 = 0.8, 1.8  # curve draws
S0, S1 = 0.9, 1.7  # curve undraws (sleep clip)
variants = {
    # A glint as the curve completes / as it starts to go.
    "glint": ([(W1 - .05, glint())], [(S0, glint(2900, .8))]),
    # The drop lands as the curve completes; sleep: a falling plip as it is gone.
    "plip": ([(W1 - .05, plip(1100, 1750))], [(S1 - .05, plip(1750, 1100, .8))]),
    # A sine drawn with the curve, rising; sleep: falling.
    "stroke": ([(W0, stroke(W0, W1, E6, A6))], [(S0, stroke(S0, S1, A6, E6, .8))]),
    # The done chime's two notes spread over the curve: start and end.
    "notes": ([(W0, bell(E6, .7)), (W1 - .05, bell(A6, .6))], [(S0, bell(A6, .5)), (S1 - .05, bell(E6, .45))]),
    # A wood tock as the curve clicks into place; sleep: a lower one as it starts.
    "tock": ([(W1 - .05, tock())], [(S0, tock(850, .8))]),
}
for name, (wake, sleep) in variants.items():
    save(f"curve-{name}-wake", mix(W, wake))
    save(f"curve-{name}-sleep", mix(S, sleep))
