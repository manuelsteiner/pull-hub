"""Sounds that stand in for haptics (touch) and for things that happened
(design spec, "Idea for later: sound"). Wake and sleep stay silent.

Every family builds the same vocabulary from one struck sound, like a
watch's taptic patterns (success = two rising, failure = three falling):

    tap       a touch landed (tile, button, a bean settling in the carousel)
    detent    a threshold crossed (system center pulled far enough to open)
    bump      the end of the bean list (rubber band)
    on / off  manual shot armed / disarmed
    success   shot done at the target
    latch     the paddle can go back
    problem   a problem appeared (Stopper, scale, server)
    resolved  the problem is gone
    synced    queued shots uploaded

Writes <family>-<sound>.wav and <family>-scene-<scenario>.wav (timed to the
trial frames) into the current directory. Needs numpy. 16 kHz mono 16-bit.
"""
import numpy as np, wave

SR = 16000
rng = np.random.default_rng(11)


def tl(d):
    return np.arange(int(d * SR)) / SR


def fade_end(s, ms=6):
    n = min(len(s), int(ms * SR / 1000))
    s[-n:] *= np.linspace(1, 0, n)
    return s


def modal(f, modes, dur, noise=0.0, drop=0.0):
    """Struck object: decaying partials (ratio, gain, decay s). `drop` bends
    the pitch down a little at the start (a thump rather than a ring)."""
    t = tl(dur)
    bend = 1 + drop * np.exp(-t / 0.006)
    s = np.zeros_like(t)
    for r, g, d in modes:
        if f * r < SR / 2 - 300:
            s += g * np.sin(2 * np.pi * np.cumsum(f * r * bend) / SR) * np.exp(-t / d)
    if noise:
        s += noise * rng.standard_normal(len(t)) * np.exp(-t / 0.0015)
    return fade_end(s * np.minimum(t / 0.0005, 1))


def plip(f, dur=0.14):
    t = tl(dur)
    f0 = f * 0.63
    fr = np.where(t < 0.035, f0 * (f / f0) ** (t / 0.035), f)
    return fade_end(np.sin(2 * np.pi * np.cumsum(fr) / SR) * np.minimum(t / 0.002, 1) * np.exp(-t / 0.035))


# family: (hit(f) -> samples, base f, success interval)
FAMILIES = {
    # A thump: a few cycles of a damped sine with a slight pitch drop, the
    # nearest a small speaker gets to a taptic engine.
    "taptic": (lambda f: modal(f, [(1, 1, .010), (2.0, .15, .004)], .06, drop=.25), 900, 1.5),
    # A small wooden detent.
    "wood": (lambda f: modal(f, [(1, 1, .018), (3.9, .35, .006)], .08, noise=.05), 1300, 1.5),
    # A spoon on a cup.
    "porcelain": (lambda f: modal(f, [(1, 1, .09), (2.32, .5, .05), (4.25, .25, .025), (6.63, .12, .015)], .3, noise=.12), 2300, 1.12),
    # Water drops: the logo's motif.
    "drop": (lambda f: plip(f), 1750, 1.33),
    # The first sketches: soft glass bell (done chime), dry ticks for touch.
    "bell": (lambda f: modal(f, [(1, 1, .25), (2.76, .22, .09), (5.4, .06, .04)], .8), 1318.5, 1.335),
}


def place(length, parts):
    out = np.zeros(int(length * SR))
    for at, s, amp in parts:
        i = int(at * SR)
        n = min(len(s), len(out) - i)
        out[i:i + n] += amp * s[:n]
    return out


def vocabulary(hit, b, up, touch=None, tb=None):
    """Each sound as (offset s, samples, gain) parts. `touch`/`tb` take the
    touch sounds from another family (a mix)."""
    if touch is None:
        touch, tb = hit, b
        if hit is FAMILIES["bell"][0]:
            touch = lambda f: modal(f * 1.8, [(1, 1, .006), (2.7, .4, .003)], .03, noise=.2)
    return {
        "tap": [(0, touch(tb), .8)],
        "detent": [(0, touch(tb * 1.3), .5)],
        "bump": [(0, touch(tb * .65), .7), (.06, touch(tb * .65), .45)],
        "on": [(0, touch(tb * 1.25), .8)],
        "off": [(0, touch(tb * .8), .8)],
        "success": [(0, hit(b), .8), (.13, hit(b * up), .75)],
        "latch": [(0, hit(b * 1.1), .7)],
        "problem": [(0, hit(b * 1.2), .6), (.1, hit(b), .55), (.2, hit(b * .8), .5)],
        "resolved": [(0, hit(b * .9), .5), (.1, hit(b * 1.2), .5)],
        "synced": [(0, hit(b * 1.4), .45)],
    }


# Trial scenarios: (length s, [(time s, sound)]), times from ui/examples/trial.rs.
SCENES = {
    # Short drag springs back (silent), two swipes settle (release), the last rubber-bands.
    "carousel-drag": (7.55, [(4.5, "tap"), (5.5, "tap"), (6.5, "bump")]),
    # Pulled past the threshold, Info, Back, Setup.
    "system-center": (14.85, [(3.59, "detent"), (5.0, "tap"), (7.0, "tap"), (8.0, "tap")]),
    "manual": (7.55, [(3.5, "on"), (6.0, "off")]),
    "shot-warm": (7.35, [(3.3, "latch")]),
    "done": (8.45, [(0.05, "success")]),
    # Stopper lost, server lost, both back, 3 shots synced.
    "status-row": (17.55, [(3.5, "problem"), (8.5, "problem"), (13.0, "resolved"), (14.1, "synced")]),
}


def save(name, x, peak):
    x = x / (np.abs(x).max() or 1) * peak
    with wave.open(name + ".wav", "wb") as w:
        w.setnchannels(1)
        w.setsampwidth(2)
        w.setframerate(SR)
        w.writeframes((x * 32767).astype("<i2").tobytes())


# Common loudness: touches quieter than events (peak gain relative to full scale).
LEVEL = {"tap": .25, "detent": .2, "bump": .25, "on": .25, "off": .25,
         "success": .5, "latch": .45, "problem": .45, "resolved": .35, "synced": .3}

# Mixes: touches from the first family, events from the second.
MIXES = {"taptic+drop": ("taptic", "drop")}

sets = {fam: vocabulary(hit, b, up) for fam, (hit, b, up) in FAMILIES.items()}
for name, (t, e) in MIXES.items():
    hit, b, up = FAMILIES[e]
    sets[name] = vocabulary(hit, b, up, FAMILIES[t][0], FAMILIES[t][1])

for fam, voc in sets.items():
    for name, parts in voc.items():
        save(f"{fam}-{name}", place(0.9, [(.05 + o, s, g) for o, s, g in parts]), LEVEL[name])
    for scene, (length, cues) in SCENES.items():
        parts = []
        for at, name in cues:
            peak = max(np.abs(place(0.9, voc[name])).max(), 1e-9)
            parts += [(at + o, s, g * LEVEL[name] / peak) for o, s, g in voc[name]]
        x = place(length, parts)
        with wave.open(f"{fam}-scene-{scene}.wav", "wb") as w:
            w.setnchannels(1)
            w.setsampwidth(2)
            w.setframerate(SR)
            w.writeframes((np.clip(x, -1, 1) * 32767).astype("<i2").tobytes())
