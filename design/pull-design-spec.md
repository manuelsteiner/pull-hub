# PULL hub: design spec

Companion to `pull-hub-prototype.html` (interactive prototype of every state). The prototype is the reference for behaviour and motion. This file gives exact values and the rules behind them, so the LVGL build can match it without guessing.

## Canvas and scale

- Prototype screen: 240 × 292 px (inside a 6 px bezel, 30 px corner radius).
- Real display: 368 × 448 px AMOLED.
- **Scale factor: 1.53.** Multiply every size, position and font size in the prototype by 1.53 and round. Example: the 56 px numbers become 86 px, 12 px labels become 18 px.
- The case has rounded corners; keep content at least 20 px (real) from the screen edges.

## Colors

| Token | Hex | Use |
|---|---|---|
| background | `#000000` | Always pure black in the dark theme (AMOLED pixels off); see "Light palette" |
| text | `#F2EEE7` | Primary text, logo outline, paddle outline |
| muted | `#8C877F` | Secondary text, units, hints, countdown drop outline, target weight when brew-by-weight is off |
| dim | `#5F5C57` | Tertiary notes ("Not logged", "Syncs when the server is back") |
| track | `#1F1E1D` | Empty countdown drop track |
| hairline | `#2E2D2B` | Grab bars, pogo hint arcs, pill borders, paddle base |
| crema | `#C9A97A` | The running shot (drop icon), logo inner curve |
| green | `#A9C9A4` | Ready, saved, "safe to let go" (paddle released) |
| amber | `#E3A65B` | **Problems only** (status-row icons for missing Stopper, scale or server; low battery) |

Rules: amber never appears unless something needs attention. Green means "confirmed" (saved on the server, connected, latched). A shot saved only on the hub uses a muted checkmark, not green.

## Typography

- One sans-serif family, two weights: regular and medium (500). Tabular numbers for every changing number.
- Prototype sizes (multiply by 1.53): big numbers 56, units next to them 18 (muted, sitting on the number's baseline, not centred), bean name 20 medium, body 12–13, small caps labels 11 with 0.08 em letter spacing, logo word "PULL" 14 with 0.35 em letter spacing.
- Units ("g", "s") always bottom-aligned on the baseline of their number.

## Layout constants (prototype px)

- Status row: top 18, height 16, centred, items separated by 12 px. Empty when everything is fine.
- Bottom hint line: bottom 22, centred, 12 px muted, optional 10–16 px icon left of the text.
- Grab bar for the system center: 26 × 3 px, top 7, hairline color, on the ready screen.
- Done screen: result number lifted 30 px above centre; details start 14 px below centre; countdown drop 16 × 18 px at bottom 14.

## The drop logo

- Outer drop path (64 × 72 viewBox): `M32 6 C32 6 14 30 14 44 a18 18 0 0 0 36 0 C50 30 32 6 32 6 Z`, stroke `text`, 1.5 px at logo size (64 × 72).
- Inner crema curve: `M24 46 a8 8 0 0 0 8 8`, stroke `crema`.
- Outline path length about 150, curve about 14 (for dash-offset animations).
- The drop is the one motif across the UI: wake, sleep, the running-shot icon (10 × 12, crema, breathing) and the done-screen countdown.

## Motion

| Name | Value |
|---|---|
| ease-out (standard) | cubic-bezier(.2, .8, .2, 1) |
| overshoot (paddle, bounce-back) | cubic-bezier(.3, 1.4, .5, 1) |
| screen cross-fade | 500 ms |
| rise-in | opacity 0 → 1 and translateY 6 px → 0, 600 ms, staggered 100–150 ms |
| breathe | opacity .35 ↔ 1, 1.6 s (running-shot drop icon) or 2.6 s (ready hint text) |
| problem announce | fade in 500 ms, icon blinks twice (opacity 1 → .35 → 1, 1.5 s each), word folds away after 3 s (max-width collapse 500 ms ease-out) |

Every motion means something. No decorative animation. Nothing loops on screen except the ready hint and the running-shot drop.

## States

**Wake.** Logo outline draws in (1.4 s), crema curve follows (1 s, starts at 0.8 s), "PULL" rises in at 1 s. Optional bottom line (rises at 1.5 s): low battery (battery icon + "12%, charge soon") takes priority over "Updated to x.y.z" (green check). Then cross-fade to ready after 2.8 s, 3.6 s if a bottom line shows.

**Ready.** Status row (see Problems below; empty when all is fine). Small caps tag explains the bean ("FROM YOUR PHONE", "NEW BAG", "PULLED YESTERDAY"), bean name, origin line, target weight (big number + "g"), page dots, bottom hint "Move the paddle left to start" (breathing).

**Bean carousel (ready and done).** Horizontal only, one fixed order, the same as the Pull app's. It runs outward from the middle, where new bags meet opened bags, so swiping away from the middle either way reaches bags that are ready later. Left of the middle (swipe right): new, never-pulled bags, the readiest next to the middle, bags without a roast date or rest window at the far left. Right of the middle (swipe left): opened bags, the readiest next to the middle, undated ones at the far right. Readier = fewer days until the rest window opens (counted in local days; with the clock unknown no bag has a ready day); ties go nearer the middle by older roast date, older added date, name, id. Frozen bags are not shown (the server leaves them out). The centre card stays in its group and is only where the carousel starts: the phone pick (unless a shot was pulled after it), else the bag pulled last, else the readiest new bag. Page dots: current 6 px text color, others 4 px, the anchor (centre) shown as a hollow 1 px muted ring when not current. Transition: outgoing slides 44 px and fades in 180 ms ease-in; incoming slides in from the other side in 340 ms ease-out. The whole column (tag, name, origin, and the bag or the target weight) moves as one card, the same distance and opacity; only the page dots stay. (Changed during the firmware build: the prototype moved tag and origin at 0.55× and counted the weight to the new value, which looked like separate pieces once the bag joined the column, most visibly in the rubber band.) Past the ends: rubber band at 0.25× drag, spring back with overshoot.

**Problems (status row).** Only problems are shown, never "connected" states (like Apple Watch: the ready screen itself means all is well; details live in the system center's Info page). There are no full-screen warnings.
- Icons, amber, line style matching the UI, in this fixed order left to right: Stopper (the paddle wedge, 12 × 14), scale (rounded rectangle with a dash, 16 × 12), server (cloud with a slash, 16 × 12).
- Calm rule: an icon only moves when something changes. A new problem fades in with its word ("Stopper not found", "Scale not found", "Server offline"), the icon blinks twice, and after 3 s the word folds away. Then the icon stays as a steady amber mark with no animation. When a problem clears, its icon fades out (500 ms).
- On every wake, existing problems show their words once more (same announce animation).
- After a wake, a link that has not reported yet is unknown, not missing: it only shows once it reports a failure, or after 15 s without an answer (Wi-Fi, the first request and a full BLE scan fit in that). Otherwise every wake would flash "Server offline" while Wi-Fi connects.
- When the words would not all fit (20 px from each edge, measured with every word open), the icons stand alone and one shared word follows them: "Connection issues", with the same unfold, blink and fold. In practice two or three problems at once. (Added on the board: three words ran off the right edge.)
- Stopper or scale missing means no brew-by-weight: the target weight turns muted, and the bottom hint changes to "No auto-stop: stop with the paddle". The bean stays visible and swipeable.
- Server offline changes nothing else: shots save on the hub and sync later.
- Manual next shot (added during the firmware build; needs the ShotStopper's FF16): tap the target weight. It stays visible (still the aim) but turns muted, and the hint reads "Manual: stop with the paddle". The next shot runs like "Shot without brew-by-weight" (no latch, no stop at weight); the target is still saved with it, and it counts as stopped by the paddle. One shot only: it disarms after that shot, at sleep, or with another tap. Not offered when auto-stop is unavailable anyway.

**Shot, warm (Stopper and scale connected, hub was awake).**
- Starts on the reed switch. Clock counts up from 0.0 s.
- Guard phase: the paddle drawing sits upper centre in brew position (rotated 35°, pointing left), the clock is small underneath (scale .45, shifted down 54 px). Label: "Keep the paddle left" (no countdown).
- On status 2 (latched) from the ShotStopper: paddle swings to −35° with overshoot (700 ms), label turns green "Move the paddle back".
- 1.6 s later: paddle fades and lifts 10 px while shrinking to .85, the clock grows to full size (900 ms ease-out), label becomes crema drop icon + "Stopping at 36 g".
- Fallback when Bluetooth is down: use the latch time measured on the last shot (default 3 s).

**Paddle drawing (top-down Linea Micra paddle).** 90 × 80 box. Ribbed cap (static, hairline): rect 24 × 15 at (33, 5), radius 3, four ribs. Dotted travel arc radius 38 around pivot (45, 16). Wedge: narrow at the pivot (8 wide), about 17 wide at the front, rounded front corners, chamfer line 7 px from the tip in `#5A5752`. Pivot screw: 2.2 radius circle, muted.

**Shot, cold (woke from sleep on the reed switch).** No guard animation: the clock appears full size after about 0.4 s, already counting from the wake time. Label "Timing" with the drop icon. When the Stopper reconnects and reports brewing, the label becomes a mini paddle (same wedge, 16 px) + "Keep the paddle left"; on latched the mini paddle swings with the same overshoot and the label turns green "Move the paddle back"; 1.5 s later back to drop + "Stopping at 36 g". If the reconnect comes more than about 3 s after the latch, skip the paddle hint and go straight to the target.

**Shot without brew-by-weight (scale or Stopper missing).** Clock full size, label drop + "Timing". Ends when the paddle goes back.

**Flush.** Any shot under 8 s: small caps "FLUSH" and dim "Not logged" for 1.6 s, then back.

**Done.** The final time stays exactly where the clock stopped, then lifts 30 px (800 ms ease-out, starts at 150 ms). Underneath: yield and bean ("36.2 g, Gatomboya", muted; yield only when the ShotStopper reported one), then the saved line: green check drawing in + "Saved" (on the server), or muted check + "Saved on hub" with a dim line "Syncs when the server is back". The bean name is swipeable (same carousel motion); a swipe updates the record and restarts the countdown. Compared with the bag's previous shot (2026-11-29): 4.7 s into the countdown the time fades out (0.15 s) and the difference rises in where it was, same size, muted ("+0.9 s", "−1.2 s"; 0.3 s, like the ready screen's hint), for the rest of the countdown. Not without a previous shot of that bag, not for an identical time, not after a bean swipe (another bag's shot then). The previous time comes from the server (`last_shot_ds` per bean) and the hub keeps it up to date after each shot. Settings → Compare turns it off. Pull curve (2026-11-29): the shot's weight (crema, 1.5 px) and flow (muted, 1 px, smoothed over 2 s) as two lines without axes in a 160 × 42 strip under the saved line (top 192 px), each scaled to its own maximum; with it the time lifts 56 px instead of 30 and the details and the saved line sit 26 px higher, so the strip has room above the countdown drop. The lines draw in from the left, linear in the shot's time (a long pre-infusion shows as a flat start), from 0.7 s to 5.1 s, a small crema dot at the weight line's head while it draws; then they stay whole to the end of the countdown. (On the board: both lines are drawn once into a canvas when the screen shows and a clipping container widens to reveal them, ~25 ms a frame while it draws in; drawing the lines every frame cost 35-55 ms.) Not when too much is missing: more than a fifth of the ShotStopper's samples lost, a gap over 1 s, or no samples near the start or the end (the hub joined mid-shot); the screen then looks as without it. Settings → Pull curve turns it off. Countdown: small drop at the bottom, crema curve drains first (1.2 s from 1.2 s), then the outline unwinds (4.6 s from 2.4 s). When empty, the ready screen cross-fades in (the usual 500 ms, bag morph included), so the next shot starts from there; the hub sleeps only from the ready screen, after its idle timeout, with the sleep animation. (Changed during the firmware build: the countdown used to fade to black and sleep straight away, without the sleep animation.)

**Sleep.** Reverse of wake: "PULL" fades, the crema curve undraws, then the outline. Low battery line fades with it. Used for the idle timeout and, with the bottom text "Powering off", after "Slide to power off".

**Power off.** Holding PWR or BOOT 1.5 s on the ready screen (also with the system center open) asks first, like a phone: "Slide to power off" over everything, a track with a light round knob carrying the power symbol, and "Cancel" at the bottom. Sliding the knob to the end starts the sleep animation with "Powering off" straight under the fading slider. Let go short, it springs back. Cancel, a short press on PWR or BOOT, or 10 s untouched take it away; a shot (the paddle) takes it away and starts as usual. During a shot, cleaning or anything other than the ready screen, the long press is ignored. Held 6 s, the PMU restarts the board in hardware (for a hung hub).

**System center.** On the ready screen, pull down from the top edge only (first ~36 prototype px). The current screen dims while the panel slides down (on the board without the prototype's scale to .94: LVGL renders a scaled screen through a layer, about 120 ms a frame, which made the pull-down run at 6 frames/s; `BEHIND_SHRINK` in `ui/src/lib.rs` brings it back); release past 70 px to open, otherwise it springs back. Contents: small caps "PULL", three tiles (98 × 104, 24 px radius, `#141413` fill, `#2A2927` border): Machine, Settings (cog) and Info (i icon). The Settings page (2026-11-28; it replaced the brightness and volume sliders and the round appearance and mute buttons, which were hard to hit) is a list like the Machine page, in three sections under small caps headers (2026-11-29): Display and sound (Theme, Sound, Brightness, Volume), Shots ("Compare pull times", a full-width tile with a stopwatch: "With the bag's last shot", crema, or "Off": the done screen's difference to the bag's previous shot; "Pull curve", a full-width tile with a curve icon: "Weight and flow" or "Off", the done screen's trendline) and Hub (Automatic sleep, Automatic power off, Setup). The tiles: Theme and Sound side by side as tiles that switch on a tap (Theme cycles Dark, Light, Auto and shows moon, sun or half circle; Sound is crema when on), Brightness and Volume as − value + rows in tens, Automatic sleep as a − value + row (30 s, 1, 2, 5 min, Never; default 1 min; "idle, then asleep", or "stays awake": the ready screen's idle timeout), Automatic power off as a − value + row (10, 30, 60 min, Never, default 60; Never comes last, so + always means longer; "asleep, then off" under the value: after that long asleep the hub switches itself off through the PMU and only PWR starts it again, on USB too since 2026-11-29: a hub that should stay wakeable by the paddle, like one at the machine on USB, is set to Never), and last a Setup row (Wi-Fi icon, "Wi-Fi, server and updates") that opens the Wi-Fi setup page. Then system lines: battery (a grey line battery icon whose bar shows the level, amber when low, a green bolt instead while charging; "Battery 64%", "Battery 12%, charge soon", "Charging, 64%" or "Charged, 100%"; no line without a battery). When an update is ready, one pill (download icon + "Install update 0.3.2") sits apart at the bottom, just above the handle (actions and hints sit at the bottom on the other screens too). Swipe up or 30 s idle closes it, on every page (Info, Clean), except the Setup page while the hotspot runs and a running cleaning program. When the hotspot stops on its own (5 minutes, or the phone saved the settings) it closes straight to the ready screen; a tap on "Stop hotspot" goes back to the Settings page. The hub never sleeps from the system center: it closes to the ready screen first, and the ready screen's idle timeout (Automatic sleep, 60 s by default) plays the sleep animation, so falling asleep always looks the same. Pulling the paddle closes it instantly and goes to the shot.
- Setup: Wi-Fi QR code on a `text`-colored rounded square (the one bright element, needed for scanning), "Join PULL-setup", status line (crema breathing "Waiting for connection", green "Device connected" (any device: phone, tablet or laptop)), countdown "4:59" and a "Stop hotspot" pill. Hotspot stops after 5 minutes or saving.
- Info: a list like Settings and Machine (2026-11-29; it was one column of rows): "INFO" in caps, then three cards in the tile style (320 wide, 22 px radius, 12 apart) with read-only rows inside (muted label left, value right, a hairline between rows): Hub (Firmware, Battery, Queued shots), Network (Wi-Fi, Server, Address) and Devices (Stopper, Scale, Micra). Each card opens with an 18 px line icon and its name in medium text, like the Settings tiles (the hub's display, Wi-Fi, Bluetooth), so the card name never looks like a row label. Rows are 22 px taller than the text. It scrolls under the floating Back pill. Failing items show an amber dot and the last error with a time. The Stopper value shows the ShotStopper's own update when it reports one (FF19, fork branch `ota`): "build 12", "build 13 at power-on" once a new build is staged, "downloading 40%", or the problem ("Wi-Fi failed", "no server"). Kept short, it shares the row with the label. (Added during the firmware build; a menu line was not worth the layout change.)

**Sync toast.** When queued shots upload, the status row fades out and a green pill "3 shots synced" drops in for about 2.5 s, then the status row returns.

## Light palette (added during the firmware build)

Dark is the default and the design. Light is the same design on warm paper,
for the hub (switched in the system center) and for the phone setup page
(follows the phone's setting). Every role stays; light colours are darker
versions of the dark ones, so crema, green and amber keep their meaning.

| Token | Dark | Light | Light contrast on background |
|---|---|---|---|
| background | `#000000` | `#F4F1EA` | |
| text | `#F2EEE7` | `#1C1A17` | 15.4 : 1 |
| muted | `#8C877F` | `#6B665E` | 5.0 : 1 |
| dim | `#5F5C57` | `#8F897F` | 3.1 : 1 (notes only, as in dark) |
| track | `#1F1E1D` | `#E6E1D7` | |
| hairline | `#2E2D2B` | `#D9D3C8` | |
| crema | `#C9A97A` | `#9C7440` | 3.7 : 1 (logo curve, drop icon, focus ring) |
| green | `#A9C9A4` | `#4C7547` | 4.7 : 1 |
| amber | `#E3A65B` | `#A85F16` | 4.3 : 1 |
| paddle chamfer | `#5A5752` | `#A39D93` | |
| page dot (inactive) | `#3A3936` | `#D2CCC1` | |
| tile / card | `#141413` | `#FFFDF8` | |
| tile / card border | `#2A2927` | `#E3DDD2` | |
| list divider | `#1A1918` | `#ECE7DE` | |
| sync toast border | `#2E3A2C` | `#C9D8C5` | |

Hub specifics:
- Switch: the Theme tile on the system center's Settings page. Its icon
  shows the setting: moon (Dark), sun (Light), half-filled circle (Auto); a
  tap cycles them; the theme rebuild comes back to the Settings page. Auto is light from sunrise to
  sunset at the hub's location (sunrise equation, checked every 30 s; dark
  while the time is unknown). The location is set on the phone setup page
  (city list or coordinates; default Vienna). When the theme changes the
  panel dims to dark (160 ms), everything is redrawn in the other theme and
  the panel comes back (280 ms). On a shot or the done screen the change
  waits for the next wake. Stored; kept through sleep.
- Tiles are lighter than the background in both themes (raised).
- The Setup QR code is always dark modules on a light square: the `text`
  square on black, a white tile with a hairline border on paper.
- Fades that go to black in the dark theme (cross-fades, the done screen
  emptying, the screen behind the system center dimming) go to paper.
- Light lights most of the AMOLED's pixels, so it uses noticeably more
  battery than dark.

## Phone setup page (added during the firmware build)

The captive-portal form the phone opens after joining PULL-setup
(`core/src/setup/page.html`). Same type, logo and motion as the hub: the logo
draws in (1.4 s), the crema curve follows (from 0.8 s), "PULL" rises at 1 s,
the form rises in after it. After Save (or an error) the page loads again
with the header already in place: only the new part animates (the green
check draws in from 0.3 s, "Saved" rises in). Wi-Fi and Server sit in cards styled like the
system center tiles (18 px radius). The one main action is a filled pill in
the `text` colour; secondary actions are hairline pills like "Stop hotspot".
A third card, Location, picks the hub's city from a list (or "Coordinates…"
for a typed latitude, longitude) for the Auto appearance. A fourth card, Updates, holds the update host for firmware updates
(`docs/updates.md`), with the hint "Firmware updates are signed, so any
mirror works." It follows the
phone's light or dark setting with the palette above. Input
fields use the background colour, sunk into the card, in both themes.

## The bag while choosing (added during the firmware build)

Agreed and built 2026-11-22 (trial scenario `bag`); the frame rate of the
morph on the board is still to be measured.

- While swiping the carousel, the bean's bag image takes the target weight's
  slot. Tag, name, origin, dots and hint keep their places; only that slot
  changes.
- About 0.8 s after the last swipe, the bag shrinks a little and fades while
  the target ("36 g") fades and grows into place (about 400 ms, the usual ease).
  The settled ready screen is unchanged.
- The bag is at most 112 px tall and 132 px wide (display px), centred on the
  weight row, so it never touches the origin line, the dots or the status row.
- While a finger is on the carousel the bag waits; sliding to a bean with a
  bag fades the old grams out with the texts. A tap on the slot while the bag
  shows skips to the grams (it does not toggle the manual shot).
- Image: the bean's `hub_image`, a cutout of the bag (transparent background),
  uploaded by hand for now; later made by the server from the cover. Beans
  without one show the target straight away. Same image in both themes. The
  hub keeps the images and the last bean list on flash, so the bag shows right
  after a wake, before Wi-Fi is up.
- The same morph plays whenever the ready screen appears (after the wake
  animation, after the system center or a finished shot) and when the phone
  picks another bean, so the bag shows even when the bean has not changed.
- A paddle pull at any point goes straight to the shot, as now. Waking on the
  reed switch skips the ready screen and therefore the bag.
- Idea for later, not built: count the grams during the morph, from the
  previous bean's target to this one's (36 → 40), instead of only fading them
  in. It would bring back the prototype's counting where the slot stands still.
  Left out for now because most beans share the same target, so there would
  rarely be anything to count.

## Behaviour rules

- The reed switch beats everything: from any state (including sleep and the system center) a paddle pull goes straight to the shot clock. Only "off" (after PWR) ignores it.
- A sleep that installs an update (idle, BOOT or "Install update") shows "Installing 0.3.2" with the download icon under the sleep animation, which holds on its full drop while the update downloads (only then: flash writes stall the UI), then plays on. A touch, BOOT or a shot during the download cancels it and the ready screen comes back. A touch during the dark self-test that follows brings the hub up once the test passes, instead of back to sleep.
- Idle sleep: the ready screen sleeps after 60 s without activity. Activity is any touch (also one that does nothing), any UI action and any change of the connections (ShotStopper, scale, server): the screen changed, so the 60 s start again.
- Status row = only problems that affect the next shot (Stopper, scale, server), as icons. Everything about the hub itself (battery, updates, network details) lives in the system center, plus low battery on wake and sleep.
- Warnings inform, they never block a shot.
- Shots save immediately with the bean on screen; picking a bean afterwards is a correction, never a question.
- After a shot, the pulled bean becomes the new default unless the phone picked another.

## The Micra over Bluetooth (decided 2026-11-26, built 2026-11-28)

The plan, the screens and the protocol notes are in `docs/micra.md`; this section keeps
the first look from 2026-11-23 below. In short, on the hub: a **Machine** tile (instead of
Clean once the server has the Micra's token) with its page (power, coffee temperature,
steam, steam level, smart standby, and a Cleaning row to the Clean page); "No water" in
the status row (a problem, amber, tank icon); heating ("Heating 47 → 93 °C", crema,
thermometer), a moment of green "Ready" with the done sound (heard from across the kitchen
after switching the Micra on from the hub), and in standby the standby screen in place of the
bean column (the drop, the boiler cooling, "Micra in standby", hold to wake); no hold to start while it heats, sleeps or has no water.
The Machine page has no mockup yet: rows like the Clean page, controls in the menu's pill
style (`ui/src/screens/machine.rs`, trial scenario `machine`).

### First look (2026-11-23)

Found on 2026-11-23, looked at but not decided. The Linea Micra can be read and
controlled locally over BLE. Sources: Apollo2 (github.com/mlsorensen/Apollo2,
MIT; `src/core/micra_link.cpp`, `tools/lmtoken`), which credits pylamarzocco
for the UUIDs and JSON formats. This is a reverse-engineered protocol, so a
La Marzocco firmware update can break it.

What the machine offers:

- Characteristics (128-bit, the service UUID is not published, so search
  across all services): read `0a0b7847-e12b-09a8-b04b-8e0922a9abab`, command
  `0b0b7847-…`, auth `0d0b7847-…` (same suffix). `0c0b7847-…` only exists in
  pairing mode.
- Auth: the machine's `bleAuthToken`, written raw (UTF-8, no NUL) to the auth
  characteristic. The write always succeeds; a bad token shows up as garbage on
  the next read. `lmtoken` fetches the token once by logging into the La
  Marzocco cloud; after that everything is local. Expiry not documented.
- Reads: write the query name to the read characteristic, wait ~150 ms, read
  it back. `machineMode` → `"BrewingMode"` (on) or standby. `boilers` → JSON
  array with `id` (`CoffeeBoiler1`, `SteamBoiler`), `current`, `target`, and
  `isEnabled` for steam.
- Commands (JSON plus a trailing NUL): `MachineChangeMode` (`BrewingMode` /
  `StandBy`, so it can also switch the machine on), `SettingBoilerTarget`
  (brew with one decimal, steam as an integer), `SettingBoilerEnable` (steam
  on/off).
- Not available: pump, flow, the group, water level. Shot stopping stays with
  the ShotStopper.
- One BLE client at a time; the machine stops advertising while one is
  connected. The hub would connect, read or write, and let go, so the phone
  app can still use Bluetooth. Wi-Fi/cloud control is not affected.

What PULL could do with it, most useful first:

1. Log the brew temperature with each shot (`brew_temp_c`, read at the start
   of the shot), for comparing shots later.
2. Heat-up on the ready screen: while the brew boiler is below target, show
   "heating 84°" in the hint line, like the problem icons. Informs, never
   blocks a shot.
3. Brew temperature per bean: picking a bean sets the boiler target, the way a
   new bag starts from the last grind.
4. Extras: steam on/off and standby from the system center. Switching on by
   schedule needs something awake and in BLE range (the NUC, if it is near the
   machine), not the sleeping hub.

Fit: the hub already coordinates the ShotStopper and the server and knows the
bean, so the Micra link belongs there. NimBLE allows 3 connections by default
and the ShotStopper uses one. Reads first; writes only once reads are reliable.
A first step that needs no board: a read-only probe from the NUC's adapter
(Python, bleak) with the token in a git-ignored file.

## Idea for later: sound (not decided)

Looked at on 2026-11-23; decide on the board. The hub has an ES8311 codec, a
small onboard speaker and a microphone (Waveshare wiki; pins and amplifier
enable not documented there, read them from the schematic). Waveshare's
examples play 16 kHz mono 16-bit PCM.

When sound earns its place (the same rule as motion: it means something):

- Shot finished (stopped at the target): the most useful one, because your
  eyes are on the cup. Plays as the done screen appears.
- The Micra reached its coffee temperature (the green "Ready" after heating): the
  done sound.
- Paddle can go back (cold shot, the hint turns green): a soft double tick.
- Problem during a shot (for example the Stopper lost): a softer falling
  minor third. Informs, never blocks.
- Wake and sleep: silent. The drop animation is the intro and outro; every
  sound tried on it (single chimes, and sketches that followed the stroke,
  including breathy and filling textures) either sounded like a notification
  or made it harsher. Wakes happen many times a day, often early. The
  sketches are in git history (commit 9b718e1, `tools/sound-sketch/intro.py`).
  A sound on the crema curve alone came closest (a falling plip as the curve
  undraws on sleep fit well), but no moment on wake felt as right, and a
  one-sided sound is worse than none. Decided: silent, like a phone or a
  watch. Sketches in git history (commit b15da28, `tools/sound-sketch/curve.py`).
- Silent: the carousel, "Saved", the shot start, screen changes.

One voice for all of it: a water-drop "plip" (the drop is the UI's one motif)
and a soft glass bell, fundamentals at 880 Hz and up (a tiny speaker has no
bass). Sketches: `tools/sound-sketch/synth.py` writes the WAVs (wake A-D,
done chime and done plip, latch tick, problem). Favourites so far: the bell
chime or the two plips for done. `tools/sound-sketch/touch.py` sketches the
other approach, short dry sounds on touch (a tock when a bean settles in the
carousel, on arming the manual shot, on the appearance button; wood or dry)
and a porcelain family (spoon on a cup: two taps for done, one for the latch,
a damped knock for a problem). `tools/sound-sketch/haptic.py` is the fuller
set: sound standing in for haptics (tap, detent when the system center is
pulled far enough, end of the bean list, manual on/off) and for things that
happened (done, latch, problem, back to normal, synced), each in five
families (taptic, wood, porcelain, drop, bell), patterned like a watch's
haptics: success two rising, failure three falling. Mixes take touches
from one family and events from another (`taptic+drop`, the current lean). Judge them on the
board's speaker, not on a computer.

Settings, two options (`design/mockups/system-center-sound.png`: A then B,
dark then light; `system-center-sound-button-states.png`: B's three states):

- A, two sliders (the current lean): the volume row under the brightness row,
  the same slider with a small speaker (one wave) at the low end, centred under
  the sun, and a round mute button at the right end, under the appearance
  button. Mute keeps the level. Releasing the slider plays the done chime once
  as a preview. Fits only with the update change below.
- B, one button: a round sound button in the brightness row, after the
  appearance button (slider, appearance, sound, so the appearance stays next to
  the slider it belongs to). A tap cycles normal / quiet / off; the icon shows
  two waves, one wave, or a cross, like the appearance button's three states.
  Nothing else moves. No in-between volume, so quiet and normal must be tuned
  on the real speaker.

Default: quiet (a kitchen, often early). Stored and kept through sleep, like
the appearance.

**Experiment on the board (2026-11-25, `firmware/src/audio.rs`):** the
`taptic+drop` set, option A built (volume row, mute button, one update pill).
Decided while trying it, like a watch: buttons are silent (tiles, Back,
appearance, install), and so is the system center. Sounds are for events
(done, latch, a problem appearing anywhere, a connection coming back even if
others are still missing, synced), for list movement (a bean settling, the
double bump at the end of the list) and for toggles (manual on/off; the volume
slider and unmuting preview the done sound).

Update line, wanted either way: replace "Update 0.3.2 ready" plus the
separate "Install now" pill with one pill, download icon + "Install update
0.3.2". It says what a tap does and saves a line (about 30 px), which is what
lets option A fit.

## Start shots, flushes and backflushes from the hub (decided, built on branch `remote-runs`)

Looked at on 2026-11-23 against the fork's sketch
(`AcaiaArduinoBLE/examples/shotStopper/shotStopper.ino`, `FORK.md`). The
ShotStopper side is on the fork's branch `remote-start` (reviewed
2026-11-24, not flashed yet); the hub side is built: `core` (protocol,
hub logic, tests in `core/tests/remote.rs`), the simulator, the screens and
the firmware glue. Differences from the plan below, decided while building:

- FF18 has 7 bytes: byte 6 is a command counter (+1 per FF17 write,
  accepted or refused). FF18 notifies on change only, and the write
  response goes out before the ShotStopper handles the command, so without
  it a repeated refusal would be invisible. The hub takes the next counter
  change as the answer to its command.
- A paddle run reports kind 0 until it latches, then 1 (a paddle flush is
  never a "shot" in FF18).
- The shot screen of a remote shot appears once the ShotStopper accepts (or
  the valve opens), about 0.1 s after the pill fills, so a refusal never
  flashes it. Its clock starts at the hold.
- A refusal, no answer within 3 s, or no valve within 4 s of an accepted
  shot (the machine is off or in standby) brings the ready screen back with
  a short amber line in the bottom slot for 4 s: "Move the paddle back
  first", "No scale: start with the paddle", "The Stopper is busy, try
  again", "No answer from the Stopper", "No water: is the machine on?". A
  timeout also sends a stop, in case the start arrived after all.
- A remote shot stops by holding anywhere on the shot screen: a brick red
  disc fills the screen from the finger (see "Hold to fill" below), then the
  stop goes out. The bottom line reads "36 g or hold to stop" (the pair of
  "Move paddle or hold to start"; paddle shots keep "Stopping at 36 g"). (Was
  a hold pill on that line: too small a target.) Such a shot is logged
  with `stopped_by` "hub". Paddle shots cannot be stopped from the hub: the
  fork's stop only ends hub runs.
- While the ShotStopper is out of reach during a backflush, the hub follows
  the program on its own clock and shows the done screen at its end. If the
  hub restarts during a hub cleaning run, the run state read on connect
  shows the cleaning screen again.
- The Clean tile only shows with FF18; three narrower tiles, Clean first.
- Valve openings during a cleaning run never start a shot or the flush
  screen.

Why it should work: the ShotStopper's `OUT` is wired across the paddle switch.
Today it latches `OUT` high about 3 s into a shot and the paddle goes back,
so for the rest of every shot `OUT` alone keeps the Micra brewing. A remote
start is the same thing started earlier: `OUT` high from second 0 with the
paddle never moved. Stopping works as now (`OUT` low at the weight, at max
time, or on command). The hub's reed switch senses the brew solenoid, not the
paddle, so the hub's shot clock works no matter who started the shot.

ShotStopper changes (fork), checked against the sketch:

- How the sketch runs today: `loop()` tries to reach the scale once a second
  (`scale.init()`, a 100 ms scan, longer while connecting) and only calls
  `scaleConnected_task()` when the scale is there. That task holds all paddle
  logic: debounce, start, the latch at `MIN_SHOT_DURATION_S` (3 s) that sets
  `OUT` high, the weight and `MAX_SHOT_DURATION_S` (50 s) stops that set `OUT`
  low. Without a scale the ShotStopper stays out of the way and the paddle
  drives the Micra directly (full manual). That stays as it is.
- New `0xFF17` command (write, 4 bytes `op, a, b, c`): `1` shot (uses FF11's
  goal), `2` stop, `3` flush (`a` seconds), `4` detergent backflush and `5`
  water backflush (`a` s on, `b` s off, `c` cycles). Hard limits on the ShotStopper, whatever the hub
  sends: flush and "on" at most 15 s, "off" at most 30 s, at most 10 cycles.
- New `0xFF18` run state (read + notify, on change only): source (none,
  paddle, hub), kind (shot, flush, detergent backflush, water backflush), phase (idle, water on,
  pause), cycle, cycles, and the last refusal (none, busy, paddle on, no
  scale, manual armed, bad arguments). FF12 to FF16 keep their meaning, so the
  companion app and older hubs are unaffected.
- A remote runner for flush and programs in `loop()` itself, before the scale
  part, so it works without a scale. It drives `OUT` from `millis()`
  deadlines; a slow scale connect can delay the end of a phase by its own
  length (well under a second while scanning, up to the connect timeout while
  connecting), which is fine for cleaning. The paddle logic is skipped while
  it runs.
- A remote shot goes through the existing shot code: refused unless the scale
  is connected and ready (FF15) and manual is off; then `OUT` high,
  `setBrewingState(true)`, latched from the start (no status 2), weight and
  max time stop it as today, `2` stop ends it with a new `ENDTYPE::REMOTE`. Its
  status runs 1, 3, 4 like a flush, with FF18 saying who started it. Losing the
  scale ends it, as it ends a paddle shot today.
- Ownership: a remote start is refused while a run is active or the paddle
  reads on (a plain `digitalRead(in)`, no scale needed). During a remote run
  the paddle input is ignored; when it ends, paddle logic resumes only after
  the input has read open for the debounce window. If the paddle was left on,
  the Micra simply keeps brewing on it and that becomes a paddle run.
- A hub that sleeps or disconnects never matters: every remote run ends on
  its own (weight, time, last cycle).
- About 150 to 200 lines in the sketch; no library changes. The simulator
  (`tools/shotstopper-sim`) and `core` protocol tests get FF17/FF18 first, so
  the hub side can be built and tested before the reflash.

Hub:

- Ready screen: the bottom hint reads "Move paddle or hold to start" (plain
  text, breathing like the other hints; it replaces "Move the paddle left to
  start"), and holding anywhere starts the shot. Hold, not tap: a tap on the
  target already arms the manual shot, and the screen gets touched while
  placing the cup. (Was a pill button on the hint line, 2026-11: too small a
  target; `design/mockups/hold-to-start.html` has those fills.)
- Hold to fill (`ui/src/screens/fill.rs`): nothing for 0.15 s (taps and the
  start of a swipe show nothing), then a disc grows from the finger and covers
  the screen in 0.75 s (ease), under the content. It starts as a faint tint
  and deepens as it spreads, with a soft edge (two fainter rings ahead of
  it). Full, it brightens once (90 ms up, 360 ms back) and fires. Let go or
  move the finger early and it shrinks back in 0.25 s. Start: moka (crema 42 %
  into the background); stop: brick red (`#D9574A`, 42 %). A refused start
  drains it and shows the amber notice. A swipe still moves the carousel, and
  a hold that got past a fifth is no tap on the target. The top pull zone
  still opens the system center. The shot screen then cross-fades in, like
  a warm shot without the paddle swing: the clock in the middle, and
  "36 g or hold to stop" with the breathing drop in the bottom slot.
- Manual shot (tap the target): the hint changes to "Manual: stop with the
  paddle" (it rises in), and back on the second tap. A manual shot is paddle
  only, so holding does nothing then.
- No auto-stop (Stopper or scale missing): the same change to "No auto-stop:
  stop with the paddle". A hub-started shot needs the scale to end on its own,
  so without one the ShotStopper refuses it and the hub does not offer it.
  Flush and both backflushes still work without a scale (they are timed).
- During a remote shot, holding anywhere stops it (red fill, see the
  decisions above).
- Clean (`design/mockups/clean.html`, interactive): a system center tile
  "Clean", first in the row (Clean, Setup, Info; group-head icon; the three
  tiles shrink to 98 × 104 px), or,
  if three in a row feels crowded, a "Clean the machine" pill under the
  battery line (it then shares that slot with "Install update"). The Clean
  page lists Flush (2 s, nothing in the group, into the drip tray),
  Backflush (water only) and Detergent backflush, each with a one-line
  description and a Back pill, like Info. When the server tracks them (its care log, 2026-11-29),
  the backflushes' lines say when they are due instead: "Due · 22 shots since the last" (crema)
  or "In 38 shots" (muted), in shots or days as set for the machine on the web (defaults: every
  20 and 60 shots). The Machine page's Cleaning row then reads "Backflush due" in crema. A run
  that goes to the end is logged (`POST /hub/care`) and its count starts again at once on the
  hub; one stopped early is not logged. The intervals are set on the web and in the app only. A flush clears the
  shower screen; a backflush uses the blind basket so the pressure pushes water
  back through the group and out of the valve. ("Rinse" was dropped as a name:
  it sounds like a flush.)
- Both backflushes first show a prep screen: the blind basket drawn from
  above (with crema detergent specks for the backflush), one sentence
  ("Lock in the blind basket with a quarter teaspoon of detergent."), the
  duration (dim), and Back + "Hold to start" (the same hold pill).
- Running: small caps title, one small drop per cycle (filled crema when done,
  the current one breathing), the seconds left in the phase as the big number,
  and "Water on" (text) or "Pause" (muted) under it. Bottom slot: "Hold to
  stop" (text); holding anywhere fills the screen red and stops the run. A stop is worth it for backflushes
  (1.5 to 2.5 min, and the wrong basket or forgotten detergent happen); a 2 s
  flush has none and shows the breathing drop with "Flushing" instead. (A
  paddle flush is usually quicker: 1 to 2 s, never latched by the ShotStopper,
  never logged by the hub.)
- Done: the green check draws in, "Detergent backflush done" (or "Backflush
  done"), what to do next ("Rinse the blind basket, then backflush with water
  to wash the detergent out." / "Swap back to your basket."). No Done button:
  like a finished shot, the countdown drop at the bottom drains (crema curve,
  then the outline) and the ready screen returns (see "Done goes back to
  ready" below). After the detergent backflush it also
  offers "Hold to backflush with water" above the drop, and the countdown runs
  6 times longer (about 40 s, time to rinse the basket); holding the pill
  pauses it. A 2 s flush has no done screen: it goes back to the Clean page.
- Defaults from La Marzocco's home guide: detergent backflush weekly, about
  1/4 tsp in the blind basket, 8 to 10 s on and off for 8 to 10 cycles, then
  rinse until no suds; water-only backflush daily, 5 to 7 cycles. PULL uses
  8 x 10/10 s with detergent and 5 x 10/10 s with water. The Micra's own app also has a backflush guide
  ("Start Cleaning"); whether that runs over BLE is unknown (not in Apollo2).
- Later, with the server or the future backend: the hub logs every cleaning
  run (kind, time, stopped early or not) like a shot, and the server decides
  what is due and says so in `/hub/state`. By shots since the last one, not by
  days: La Marzocco's daily/weekly schedule assumes daily use, and here it is
  a few shots a week. Starting point (settings on the server, tune later):
  water backflush after about 10 shots, detergent after about 50 shots or two
  months, whichever comes first (coffee oils go rancid over time even with
  few shots). The
  hub shows it quietly: a small crema dot on the Clean tile, and "Due · last
  one 2 days ago" (crema) instead of the description on that row. Not amber:
  amber is for problems that affect the next shot. Maybe also once a day as the
  wake bottom line ("Backflush due"), like "Updated to x.y.z".
- Considered and left out: an automatic flush after a shot, or a flush button
  on the done screen. The portafilter has to come off first, and when that
  happens is unknown (often later, while steaming milk); a button on the done
  screen is gone with its countdown before then. The paddle flush (1 to 2 s)
  already covers it, whenever it suits.
- None of these are logged as shots, which also closes the gap that long
  backflush cycles are logged as shots today.
- Only offered when the ShotStopper reports the new firmware (FF17 present).

To check before building:

- The V3 board: does `IN` read the paddle independently of `OUT`? Very
  likely yes: `IN` is an optocoupler output, and in the serial log of 7
  weight-stopped shots on the Micra no phantom press followed `OUT` going
  low (with `IN` following `OUT` the debounce buffer would have started one
  every time). The fork's bench test 2 confirms it.
- That the Micra starts on an `OUT` closure with the paddle off (it already
  keeps brewing on one after the latch, so this is expected).
- Access: the fork's BLE has no pairing, and up to two clients can connect.
  Anyone in range with a BLE app could start the pump (hot water from an empty
  group). Options: accept remote starts only from a bonded client, or require
  a shared secret with the command (in `secrets.rs` on both sides). At home the
  risk is small, but decide before shipping.
- The machine must be on; in standby a closure does nothing. With the Micra
  BLE idea above the hub could check, or switch it on.

## Done goes back to ready (decided, built)

Raised and decided on 2026-11-23 with the Clean screens; built the same day for the shot's done screen. Today the done screen's countdown
ends with a fade to black and sleep (no sleep animation); only the ready
screen's idle timeout (60 s, `HubConfig::idle_sleep_ms`) plays the sleep
animation. Proposed: every done screen (shot, backflush) ends by
cross-fading to the ready screen, and sleeping happens only from there, after
the idle timeout, always with the sleep animation.

- Consistent: one way to fall asleep, always the same animation; the countdown
  drop means "this closes by itself" everywhere.
- Several shots in a row land on the ready screen with the next bean and the
  hold button (the paddle already works from anywhere, the hold button only
  on ready).
- After a flush from the Clean page, back on ready as well (re-entering Clean
  for another one is fine; flushes are mostly done with the paddle).
- Cost: the hub stays awake up to 60 s longer after each shot (display and
  radios). Negligible here (a few shots a week); a shorter idle timeout right
  after a done screen would be the fallback.
- Code: `UiEvent::CountdownFinished` enters ready in `core/src/hub.rs`; the
  done screen no longer fades itself out (`ui/src/screens/done.rs`).
