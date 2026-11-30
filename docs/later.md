# Later

Ideas talked through with the user and kept for a possible later version.
Nothing here is planned or designed yet. pull-web keeps its own list
(its `docs/open-questions.md`, "Later").

## Hub

- **Live weight curve on the shot screen.** Decided against for now
  (2026-11-29): the screen is small, and the curve matters most afterwards,
  to compare shots, which pull-web does. If it comes back, the phone app's
  mockup is the starting point (`pull-app-notes.md`, "Later": a thin crema
  line growing under the clock, fixed 0-35 s axis). Watch the frame rate:
  the shot screen shares the CPU with LVGL's full-screen fades.
  After the shot the done screen draws the curve as a trendline (Pull
  curve, 2026-11-29; design spec, Done).
- **Bag image composited onto the background.** A bean swipe runs at about
  25 frames/s because LVGL blends the bag's alpha channel every frame
  (BOARD-TODO, run 8). Looks fine on the board; the fix is in BOARD-TODO
  if it ever stops looking fine.
- **Curves for runs the hub didn't start** (for the watch and iPad apps,
  decided 2026-11-30, `pull-app-notes.md`, "A watch-started shot while the
  watch sleeps"). Whoever starts a shot owns it; a watch that drops to
  wrist-down can't follow FF1A at 10 Hz. The hub is connected for the whole
  run, so it uploads the samples of runs it saw but didn't start (start,
  duration, samples; no shot record), and pull-web attaches them to the
  owner's record like a held rating. pull-web's side is live (24411a2):
  `POST /hub/runs`, see its docs/api.md, "Curves from a hub that only
  watched" (`ended` is `auto` or `manual` only). The hub side waits for
  the go on the watch and iPad work.
- **A standby screen** in place of the ready screen while the Micra is in
  standby (2026-11-30, mockups in progress).

## ShotStopper

- **Scale battery warning.** The Acaia scale reports its battery level; the
  fork could pass it on (a new characteristic or a byte in an existing one)
  and the hub could show "Scale battery low" in the problem row. Low
  priority: the scale's battery lasts a long time.

## pull-web (kept here so the whole picture is in one place)

- **Grind suggestion** per bean ("last 3 shots ran long, try finer").
  Open: how to tell a deliberate change (dialling in, a taste adjustment)
  from drift, what counts as within margin, and whether to name finer or
  coarser only or real clicks (the grinders all have numbered settings).
- **Export**: CSV, maybe Beanconqueror's format.

## Infrastructure

- **The final domains**: pull-web behind its public name, the update host
  proxied to it, staging names to decide.
