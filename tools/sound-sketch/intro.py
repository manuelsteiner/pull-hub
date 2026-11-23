"""Wake/sleep sketches that follow the drop animation instead of pinging
(design spec, "Idea for later: sound"). Writes wake-*.wav and sleep-*.wav into
the current directory; sleep is the wake played backwards, like the animation.
Needs numpy. 16 kHz mono 16-bit, the board's format.

Wake timing (spec): outline draws 0-1.4 s, crema curve 0.8-1.8 s, "PULL" at
1.0 s, ready at 2.8 s. Every variant ends on E6 + A6, the done chime's
interval, so wake, done and sleep sound like one family."""
import numpy as np, wave

SR = 16000
LEN = 3.05
E6, A6, A5 = 1318.5, 1760.0, 880.0
rng = np.random.default_rng(7)
T = np.arange(int(LEN * SR)) / SR

def smooth(x):  # ease in-out on 0..1
    x = np.clip(x, 0, 1); return x * x * (3 - 2 * x)

def window(t0, t1, fade_in, fade_out):
    """1 between t0 and t1, raised-cosine fades at both ends."""
    up = smooth((T - t0) / fade_in); down = 1 - smooth((T - (t1 - fade_out)) / fade_out)
    return up * down

def glide(f0, f1, t0, t1):
    """Phase of a sine whose pitch moves from f0 to f1 between t0 and t1."""
    f = f0 * (f1 / f0) ** smooth((T - t0) / (t1 - t0))
    return 2 * np.pi * np.cumsum(f) / SR

def bandpass(x, fc, q):
    """Biquad band-pass with a (per-sample) centre frequency."""
    fc = np.broadcast_to(fc, x.shape); y = np.zeros_like(x)
    x1 = x2 = y1 = y2 = 0.0
    for i in range(len(x)):
        w = 2 * np.pi * fc[i] / SR; al = np.sin(w) / (2 * q); c = np.cos(w)
        b0, a0, a1, a2 = al, 1 + al, -2 * c, 1 - al
        y0 = (b0 * x[i] - b0 * x2 - a1 * y1 - a2 * y2) / a0
        x2, x1, y2, y1 = x1, x[i], y1, y0; y[i] = y0
    return y

def reverb(x, decay=0.45, wet=0.35):
    n = int(1.4 * SR); t = np.arange(n) / SR
    ir = rng.standard_normal(n) * np.exp(-t / decay * 3)
    ir = np.convolve(ir, np.ones(4) / 4, "same")  # a little darker
    m = len(x) + n
    y = np.fft.irfft(np.fft.rfft(x, m) * np.fft.rfft(ir, m), m)[:len(x)]
    y *= np.abs(x).max() / (np.abs(y).max() or 1)
    return (1 - wet) * x + wet * y

def plip(at, f0=1100, f1=1750):
    out = np.zeros_like(T); i = int(at * SR); x = np.arange(int(0.18 * SR)) / SR
    f = np.where(x < .045, f0 * (f1 / f0) ** (x / .045), f1)
    s = np.sin(2 * np.pi * np.cumsum(f) / SR) * np.minimum(x / .002, 1) * np.exp(-x / .045)
    s *= np.minimum(1, (x[-1] - x) / .04)  # no click at the end
    out[i:i + len(s)] = s[:len(out) - i]; return out

def chord(t0, amp=1.0):
    """The E6 + A6 settle, soft attack, held into the ready screen."""
    e = window(t0, LEN, 0.5, 1.2)
    return amp * e * (np.sin(2 * np.pi * E6 * T) + .8 * np.sin(2 * np.pi * A6 * T))

def save(name, x, peak_db=-12):
    x = x / (np.abs(x).max() or 1) * 10 ** (peak_db / 20)
    x *= window(0, LEN, 0.01, 0.15)  # no clicks at the edges
    for n, y in ((f"wake-{name}.wav", x), (f"sleep-{name}.wav", x[::-1])):
        with wave.open(n, "wb") as w:
            w.setnchannels(1); w.setsampwidth(2); w.setframerate(SR)
            w.writeframes((y * 32767).astype("<i2").tobytes())

# E, stroke: two soft sines drawn like the pen. The outline's voice glides
# A5 -> E6 while the outline draws; the crema voice joins at 0.8 s and glides
# up to A6. They meet on the done chime's interval and fade into ready.
outline = np.sin(glide(A5, E6, 0.0, 1.4)) * window(0.0, LEN, 0.35, 1.2)
crema = np.sin(glide(E6, A6, 0.8, 1.8)) * window(0.8, LEN, 0.4, 1.2) * .7
save("e-stroke", reverb(outline + crema))

# F, air: a breath of filtered noise that brightens with the stroke (the
# outline drawing), then the chord fades in underneath and stays.
noise = rng.standard_normal(len(T))
air = bandpass(noise, 1200 * (3.0 ** smooth(T / 1.6)), 2.5) * window(0.0, 2.0, 0.5, 0.9)
save("f-air", reverb(air * .9 + chord(0.9, .05)))

# G, bloom: the plip as the drop "lands", its tail blooming into the chord
# while the crema curve draws.
save("g-bloom", reverb(plip(0.0) * .9 + chord(0.7, .25), decay=.7, wet=.5))

# H, fill: a resonance rising like a cup filling, under the outline, settling
# into the chord as "PULL" rises.
fill = bandpass(noise, 900 * (2.0 ** smooth(T / 1.6)), 14) * window(0.0, 1.9, 0.6, 0.6)
save("h-fill", reverb(fill * .5 + chord(1.0, .06)))
