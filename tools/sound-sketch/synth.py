"""PULL sound sketches (design/pull-design-spec.md, "Idea for later: sound").
Writes the WAVs into the current directory. Needs numpy.

PULL sound mockups: 16 kHz mono 16-bit (the board's ES8311 format).
Fundamentals stay >= 880 Hz: a tiny speaker has no bass."""
import numpy as np, wave, sys
SR = 16000

def t(d): return np.arange(int(d * SR)) / SR

def env(n, attack=0.003, decay=0.25):
    x = np.arange(n) / SR
    return np.minimum(x / attack, 1) * np.exp(-x / decay)

def bell(f, dur=1.2, decay=0.35, amp=1.0):
    x = t(dur); out = np.zeros_like(x)
    # glassy partials; higher ones die faster
    for k, a in [(1, 1), (2.76, .22), (5.4, .06)]:
        if f * k < SR / 2 - 500:
            out += a * np.sin(2 * np.pi * f * k * x) * env(len(x), 0.004, decay / k ** .7)
    return amp * out

def drop(f0, f1, dur=0.18, amp=1.0):
    # water-drop "plip": exponential pitch glide, fast decay
    x = t(dur); glide = 0.045
    f = np.where(x < glide, f0 * (f1 / f0) ** (x / glide), f1)
    ph = 2 * np.pi * np.cumsum(f) / SR
    return amp * np.sin(ph) * env(len(x), 0.002, 0.045)

def tick(f=2200, amp=1.0):
    x = t(0.06)
    return amp * np.sin(2 * np.pi * f * x) * env(len(x), 0.001, 0.012)

def swell(f, dur=1.6, amp=1.0):
    # soft tone that grows with the outline draw, then fades
    x = t(dur); e = np.sin(np.pi * np.clip(x / dur, 0, 1)) ** 2
    return amp * (np.sin(2 * np.pi * f * x) + .15 * np.sin(2 * np.pi * 2 * f * x)) * e

def mix(length, parts):
    out = np.zeros(int(length * SR))
    for at, s in parts:
        s = s * np.minimum(1, (len(s) - np.arange(len(s))) / (0.08 * SR))  # no click at the end
        i = int(at * SR); n = min(len(s), len(out) - i)
        out[i:i + n] += s[:n]
    return out

def save(name, x, peak_db):
    x = x / (np.abs(x).max() or 1) * 10 ** (peak_db / 20)
    with wave.open(name, "wb") as w:
        w.setnchannels(1); w.setsampwidth(2); w.setframerate(SR)
        w.writeframes((x * 32767).astype("<i2").tobytes())

A5, C6, E6, G6, A6 = 880, 1046.5, 1318.5, 1568, 1760
# Wake (timed to the animation: outline 0-1.4 s, crema curve from 0.8 s, PULL at 1.0 s)
save("wake-a-drop.wav",  mix(3.05, [(0.0, drop(1100, 1750)), (1.0, bell(E6, amp=.35))]), -9)
save("wake-b-bells.wav", mix(3.05, [(0.0, bell(A5, amp=.8)), (0.8, bell(E6, amp=.6))]), -9)
save("wake-c-plip.wav",  mix(3.05, [(0.0, drop(1100, 1750))]), -9)
save("wake-d-swell.wav", mix(3.05, [(0.0, swell(A5, 1.8, .6)), (0.8, swell(E6, 1.4, .35))]), -12)
# Shot: paddle can go back (cold shot latches at 3.0 s)
save("latch-tick.wav",   mix(6.55, [(3.0, tick()), (3.11, tick(amp=.7))]), -6)
# Done: target reached, then the countdown drains and the hub sleeps (fade from ~7.0 s)
save("done-chime.wav",   mix(8.45, [(0.05, bell(E6, amp=.8)), (0.19, bell(A6, amp=.7)), (7.0, drop(1600, 1000, amp=.25))]), -6)
save("done-plip.wav",    mix(8.45, [(0.05, drop(1100, 1750)), (0.2, drop(1300, 2100, amp=.8)), (7.0, drop(1600, 1000, amp=.25))]), -6)
# Problem during a shot (Stopper lost): falling minor third, softer
save("problem.wav",      mix(1.6, [(0.05, bell(G6, amp=.6, decay=.25)), (0.25, bell(E6, amp=.6, decay=.3))]), -9)
