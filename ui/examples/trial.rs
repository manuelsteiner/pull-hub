//! Headless trial renderer: no window, no X. A virtual clock drives LVGL,
//! the display flush callback fills a framebuffer, and every 50 ms (20 fps)
//! the framebuffer is written as PNG into ui/trial-frames/<scenario>/.
//!
//!   cargo run -p pull-ui --example trial -- <scenario>
//!   scenarios: wake-lines, wake-vector, shot-warm, cold-shot, cold-late, carousel, done, done-swipe,
//!              system-center, idle-sleep, status-row, carousel-drag, bag, hold-start, hold-refused, machine, clean,
//!              clean-flush, setup-offline, setup-failed, battery, info, machine-page (these run the real hub), all

use std::{cell::RefCell, fs, path::PathBuf, rc::Rc, sync::{atomic::{AtomicU32, AtomicU8, Ordering}, Arc}};

use lv_bevy_ecs::functions::lv_timer_handler;
use pull_core::bag::{self, BagImage};
use pull_core::beans::{Bean, PhonePick};
use pull_core::hub::{Action, HotspotEvent, Hub, HubConfig, Input, Links, StopperStatus, SystemStatus, WakeCause};
use pull_core::reed::{ShotKind, ValveEvent};
use pull_core::stopper::{Refusal, RemoteCmd, RemoteReply, RunKind, RunPhase, RunSource, RunState, UpdateState, UpdateStatus};
use pull_core::ui::{BeanCard, CarouselPos, Direction, Problems, SaveState, ShotMode, ShotPhase, UiCommand};
use pull_ui::{lvx, platform, screens::logo::Renderer, theme, Ui};

static NOW: AtomicU32 = AtomicU32::new(0);
/// Each scenario starts where the previous one ended (time never goes backwards,
/// as on the device); frame names use the time within the scenario.
static BASE: AtomicU32 = AtomicU32::new(0);
/// When the stand-in firmware's hotspot comes up after `StartHotspot` (ms;
/// `u32::MAX`: never).
static HOTSPOT_UP_MS: AtomicU32 = AtomicU32::new(300);
const W: usize = theme::W as usize;
const H: usize = theme::H as usize;
/// The Settings page's Setup row, with the list scrolled to its end.
const SETUP_Y: i32 = 315;

fn setup() -> Rc<RefCell<Vec<u16>>> {
    let fb = Rc::new(RefCell::new(vec![0u16; W * H]));
    let fbc = fb.clone();
    // Same display path as the firmware; 1/10 screen partial buffer.
    let cfg = platform::DisplayConfig { buffer_lines: H / 10, swap_bytes: false, even_areas: true, log_fps: false, render_lines: 0 };
    platform::init(cfg, || NOW.load(Ordering::Relaxed), None, move |r, px| {
        let mut fb = fbc.borrow_mut();
        let w = r.w as usize;
        for (i, &p) in px.iter().enumerate() {
            let (x, y) = (r.x as usize + i % w, r.y as usize + i / w);
            if x < W && y < H {
                fb[y * W + x] = p;
            }
        }
    });
    fb
}

fn write_png(fb: &[u16], path: &PathBuf) {
    write_png_lit(fb, path, 255);
}

/// `panel`: the panel brightness (0x51 value). Light output is taken as
/// linear in it, so pixels are scaled by (panel/255)^(1/2.2) in sRGB.
fn write_png_lit(fb: &[u16], path: &PathBuf, panel: u8) {
    let gain = (f32::from(panel) / 255.0).powf(1.0 / 2.2);
    let lit = |v: u16| (f32::from(v) * gain).round() as u8;
    let mut rgb = Vec::with_capacity(W * H * 3);
    for &p in fb {
        let (r, g, b) = ((p >> 11) & 0x1F, (p >> 5) & 0x3F, p & 0x1F);
        rgb.extend_from_slice(&[lit((r * 527 + 23) >> 6), lit((g * 259 + 33) >> 6), lit((b * 527 + 23) >> 6)]);
    }
    let file = fs::File::create(path).unwrap();
    let mut enc = png::Encoder::new(std::io::BufWriter::new(file), W as u32, H as u32);
    enc.set_color(png::ColorType::Rgb);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header().unwrap().write_image_data(&rgb).unwrap();
}

/// A scripted scenario: commands at fixed times, frames every 50 ms until `end`.
fn play(fb: &Rc<RefCell<Vec<u16>>>, ui: &mut Ui, name: &str, end: u32, script: Vec<(u32, UiCommand)>) {
    let out = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("trial-frames").join(format!("{name}{}", suffix()));
    let _ = fs::remove_dir_all(&out);
    fs::create_dir_all(&out).unwrap();
    let mut script = script.into_iter().peekable();
    let mut frame = 0;
    let base = BASE.load(Ordering::Relaxed);
    // Step in 10 ms so commands land on time; capture every 50 ms.
    for t in (0..=end).step_by(10) {
        let at = base + t;
        NOW.store(at, Ordering::Relaxed);
        while let Some((_, cmd)) = script.next_if(|(when, _)| *when <= t) {
            ui.handle(at, cmd);
        }
        ui.update(at);
        for e in ui.take_events() {
            println!("{name} {t:5} ms: event {e:?}");
        }
        let t_render = std::time::Instant::now();
        lv_timer_handler();
        if std::env::var_os("TRIAL_TIME").is_some() {
            let us = t_render.elapsed().as_micros();
            if us > 300 {
                println!("{name} {t:5} ms: render {us} us");
            }
        }
        if t % 50 == 0 {
            lvx::refresh_now();
            write_png(&fb.borrow(), &out.join(format!("{frame:04}_{t:05}ms.png")));
            frame += 1;
        }
    }
    BASE.store(base + end + 1_000, Ordering::Relaxed);
    println!("{name}: {frame} frames -> {}", out.display());
}

/// The stand-in ShotStopper's answer to the next start (0 = accept, else a refusal code).
static REFUSE: AtomicU8 = AtomicU8::new(0);
/// Its cleaning phases last this long (the real ones 10 s), so the trial stays short.
const FAKE_PHASE_MS: u32 = 1_500;

/// What the stand-in ShotStopper does after a remote command at `t`: inputs for the hub, with times.
/// `open`: when the valve of a running remote shot opened (for a stop).
fn fake_stopper(cmd: RemoteCmd, t: u32, open: &mut Option<u32>) -> Vec<(u32, Input)> {
    let run = |source, kind, phase, cycle, cycles| Input::StopperRun(RunState { source, kind, phase, cycle, cycles, refusal: None, seq: 0 });
    let idle = || run(RunSource::None, RunKind::None, RunPhase::Idle, 0, 0);
    let refusal = match REFUSE.load(Ordering::Relaxed) {
        2 => Some(Refusal::PaddleOn),
        3 => Some(Refusal::NoScale),
        1 => Some(Refusal::Busy),
        _ => None,
    };
    if let (Some(r), false) = (refusal, cmd == RemoteCmd::Stop) {
        return vec![(t + 80, Input::RemoteReply(RemoteReply::Refused(r)))];
    }
    let mut out = vec![(t + 80, Input::RemoteReply(RemoteReply::Accepted))];
    match cmd {
        RemoteCmd::Shot => {
            out.push((t + 80, run(RunSource::Hub, RunKind::Shot, RunPhase::WaterOn, 0, 0)));
            out.push((t + 90, Input::Stopper(StopperStatus::Brewing)));
            out.push((t + 150, Input::Valve(ValveEvent::Opened { at: (t + 150) as u64 })));
            *open = Some(t + 150);
        }
        RemoteCmd::Stop => {
            if let Some(o) = open.take() {
                let at = t + 120;
                out.push((at, Input::Valve(ValveEvent::Closed { opened_at: o as u64, at: at as u64, kind: ShotKind::Shot })));
                out.push((at, Input::Stopper(StopperStatus::Stopped)));
            }
            out.push((t + 80, idle()));
        }
        RemoteCmd::Flush { on_s } => {
            out.push((t + 80, run(RunSource::Hub, RunKind::Flush, RunPhase::WaterOn, 1, 1)));
            out.push((t + 80 + u32::from(on_s) * 1000, idle()));
        }
        RemoteCmd::Backflush { detergent, cycles, .. } => {
            let kind = if detergent { RunKind::DetergentBackflush } else { RunKind::WaterBackflush };
            let mut at = t + 80;
            for c in 1..=cycles {
                out.push((at, run(RunSource::Hub, kind, RunPhase::WaterOn, c, cycles)));
                at += FAKE_PHASE_MS;
                if c < cycles {
                    out.push((at, run(RunSource::Hub, kind, RunPhase::Pause, c, cycles)));
                    at += FAKE_PHASE_MS;
                }
            }
            out.push((at, idle()));
        }
    }
    out
}

/// A scripted step for the hub-driven scenarios.
enum Step {
    /// An input to the hub (as the firmware would send it).
    Hub(Input),
    /// A finger moving in a straight line from `a` to `b` over `ms`, then lifting.
    Drag { a: (i32, i32), b: (i32, i32), ms: u32 },
    Tap((i32, i32)),
}

/// A drag in progress: start time, from, to, duration.
type Finger = (u32, (i32, i32), (i32, i32), u32);

/// Play a scenario through the real hub and the view: hub actions become UI
/// commands, UI events go back to the hub, touches feed `Ui::touch`.
fn play_hub(fb: &Rc<RefCell<Vec<u16>>>, ui: &mut Ui, name: &str, end: u32, script: Vec<(u32, Step)>) {
    let out = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("trial-frames").join(format!("{name}{}", suffix()));
    let _ = fs::remove_dir_all(&out);
    fs::create_dir_all(&out).unwrap();
    let mut hub = Hub::new(HubConfig::default(), [5; 8]);
    let mut script = script.into_iter().peekable();
    let mut finger: Option<Finger> = None;
    let mut pending: Vec<(u32, Input)> = Vec::new();
    let mut frame = 0;
    let mut panel = 255u8;
    let base = BASE.load(Ordering::Relaxed);
    let mut open: Option<u32> = None;
    let mut apply = |hub: &mut Hub, ui: &mut Ui, t: u32, input: Input, pending: &mut Vec<(u32, Input)>| {
        // Valve times are absolute, like the reed detector's.
        let input = match input {
            Input::Valve(ValveEvent::Opened { at }) => Input::Valve(ValveEvent::Opened { at: at + u64::from(base) }),
            Input::Valve(ValveEvent::Closed { opened_at, at, kind }) => Input::Valve(ValveEvent::Closed { opened_at: opened_at + u64::from(base), at: at + u64::from(base), kind }),
            i => i,
        };
        for a in hub.handle((base + t) as u64, input) {
            match a {
                Action::Ui(c) => ui.handle(base + t, c),
                // Stand-in firmware: the hotspot comes up 300 ms later.
                Action::StartHotspot => match HOTSPOT_UP_MS.load(Ordering::Relaxed) {
                    u32::MAX => println!("{name} {t:5} ms: firmware action StartHotspot (never comes up)"),
                    d => pending.push((t + d, Input::Hotspot(HotspotEvent::Up { ssid: "PULL-setup".into(), password: "k7m2x9qa".into() }))),
                },
                // Stand-in firmware: the update downloads in 3 s.
                Action::DownloadUpdate => {
                    println!("{name} {t:5} ms: firmware action DownloadUpdate");
                    pending.push((t + 3000, Input::UpdateDownloaded(true)));
                }
                Action::Remote(cmd) => {
                    println!("{name} {t:5} ms: remote {cmd:?}");
                    pending.extend(fake_stopper(cmd, t, &mut open));
                }
                other => println!("{name} {t:5} ms: firmware action {other:?}"),
            }
        }
    };
    for t in (0..=end).step_by(10) {
        let abs = base + t;
        NOW.store(abs, Ordering::Relaxed);
        while let Some((_, step)) = script.next_if(|(at, _)| *at <= t) {
            match step {
                Step::Hub(i) => apply(&mut hub, ui, t, i, &mut pending),
                Step::Drag { a, b, ms } => finger = Some((t, a, b, ms)),
                Step::Tap(p) => {
                    ui.touch(abs, Some(p));
                    ui.touch(abs, None);
                }
            }
        }
        let due: Vec<Input> = pending.iter().filter(|(at, _)| *at <= t).map(|(_, i)| i.clone()).collect();
        pending.retain(|(at, _)| *at > t);
        for i in due {
            apply(&mut hub, ui, t, i, &mut pending);
        }
        if let Some((t0, a, b, ms)) = finger {
            if t <= t0 + ms {
                let p = (t - t0) as f32 / ms.max(1) as f32;
                let at = (a.0 + ((b.0 - a.0) as f32 * p) as i32, a.1 + ((b.1 - a.1) as f32 * p) as i32);
                ui.touch(abs, Some(at));
            } else {
                ui.touch(abs, None);
                finger = None;
            }
        }
        apply(&mut hub, ui, t, Input::Tick, &mut pending);
        ui.update(abs);
        for e in ui.take_events() {
            println!("{name} {t:5} ms: ui event {e:?}");
            apply(&mut hub, ui, t, Input::Ui(e), &mut pending);
        }
        if let Some(l) = ui.take_backlight() {
            panel = l;
        }
        let t_render = std::time::Instant::now();
        lv_timer_handler();
        if std::env::var_os("TRIAL_TIME").is_some() {
            let us = t_render.elapsed().as_micros();
            if us > 300 {
                println!("{name} {t:5} ms: render {us} us");
            }
        }
        if t % 50 == 0 {
            lvx::refresh_now();
            write_png_lit(&fb.borrow(), &out.join(format!("{frame:04}_{t:05}ms.png")), panel);
            frame += 1;
        }
    }
    BASE.store(base + end + 1_000, Ordering::Relaxed);
    println!("{name}: {frame} frames -> {}", out.display());
}

/// `b` roasted on `date` with a rest window of `rest` days (the carousel
/// orders by ready day, `pull_core::beans`).
fn roasted(b: Bean, date: &str, rest: [i64; 2]) -> Bean {
    Bean { roast_date: Some(date.into()), rest_days: Some(rest), ..b }
}

/// The hub's view of the prototype beans (Gatomboya picked on the phone).
fn hub_beans() -> Input {
    let now = 1_795_150_000i64;
    let b = |id: &str, name: &str, origin: &str, g: u16, added: i64, pulled: Option<i64>| Bean {
        id: id.into(),
        name: name.into(),
        origin: origin.into(),
        target_g: g,
        added_at: now - added * 86_400,
        last_pulled_at: pulled.map(|d| now - d * 86_400),
        last_shot_ds: Some(277),
        roast_date: None,
        rest_days: None,
    };
    Input::Beans {
        beans: vec![
            // Ready in 2 days, ready 7 days ago; opened ready 20 and 10 days ago, undated.
            roasted(b("paraiso", "Finca El Paraíso", "Colombia, thermal shock", 38, 2, None), "2026-11-08", [14, 28]),
            roasted(b("hartume", "Hartume", "Ethiopia, natural", 40, 1, None), "2026-11-06", [7, 21]),
            roasted(b("gatomboya", "Gatomboya", "Kenya, washed", 36, 20, Some(5)), "2026-10-21", [10, 30]),
            roasted(b("santa", "Santa Bárbara", "Colombia, washed", 34, 25, Some(1)), "2026-10-31", [10, 30]),
            b("kigeyo", "Kigeyo", "Rwanda, washed", 38, 30, Some(3)),
        ],
        pick: Some(PhonePick { bean_id: "gatomboya".into(), at: now - 600 }),
    }
}

/// Bag images for the `bag` scenario: `ui/trial-bags/<id>.png` (git-ignored;
/// any cutout PNG), else a plain drawn bag in `rgb`.
fn trial_bag(id: &str, rgb: [u8; 3]) -> Arc<BagImage> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("trial-bags").join(format!("{id}.png"));
    if let Ok(img) = fs::read(&path).map_err(|e| e.to_string()).and_then(|b| bag::decode_png(&b).map_err(|e| e.to_string())) {
        return Arc::new(img);
    }
    // A stand-up pouch: rounded rectangle with a lighter label band.
    let (w, h) = (76usize, 104usize);
    let mut bgra = Vec::with_capacity(w * h * 4);
    for y in 0..h {
        for x in 0..w {
            let (dx, dy) = ((x as f32 - 37.5).abs() - 30.0, (y as f32 - 51.5).abs() - 44.0);
            let d = dx.max(0.0).hypot(dy.max(0.0)) - 8.0 + dx.max(dy).min(0.0);
            let a = (0.5 - d).clamp(0.0, 1.0);
            let label = (60..80).contains(&y) && (14..62).contains(&x);
            let c = if label { [240, 236, 228] } else { rgb };
            bgra.extend_from_slice(&[c[2], c[1], c[0], (a * 255.0) as u8]);
        }
    }
    Arc::new(BagImage { w: w as u16, h: h as u16, bgra })
}

/// The SQR test beans with their bags (Forever picked on the phone).
fn bag_beans() -> Vec<(u32, Step)> {
    let now = 1_795_150_000i64;
    let b = |id: &str, name: &str, origin: &str, added: i64, pulled: Option<i64>| Bean {
        id: id.into(),
        name: name.into(),
        origin: origin.into(),
        target_g: 36,
        added_at: now - added * 86_400,
        last_pulled_at: pulled.map(|d| now - d * 86_400),
        last_shot_ds: Some(277),
        roast_date: None,
        rest_days: None,
    };
    let mut s: Vec<(u32, Step)> = [("forever", [206, 161, 198]), ("zarza", [222, 96, 60]), ("choco", [214, 70, 120])]
        .into_iter()
        .map(|(id, rgb)| (0, Step::Hub(Input::BagImage { bean_id: id.into(), image: Some(trial_bag(id, rgb)) })))
        .collect();
    s.push((0, Step::Hub(Input::Beans {
        beans: vec![
            b("zarza", "Zarza Bloom", "Colombia, Pacamara", 1, None),
            roasted(b("forever", "Forever", "Peru & Guatemala, blend", 6, Some(1)), "2026-11-10", [7, 21]),
            roasted(b("choco", "Choco Berry Cake", "Colombia, fermented", 6, Some(2)), "2026-11-12", [7, 21]),
        ],
        pick: Some(PhonePick { bean_id: "forever".into(), at: now - 600 }),
    })));
    s
}

fn hub_boot(links: Links) -> Vec<(u32, Step)> {
    // The hub owns the theme; without this it would put the default (Dark) back.
    let mode = if light() { pull_core::ui::ThemeMode::Light } else { pull_core::ui::ThemeMode::Dark };
    vec![
        (0, Step::Hub(Input::ThemeMode(mode))),
        (0, Step::Hub(Input::WallClock { unix: 1_795_150_000, tz_offset_s: 3600 })),
        (0, Step::Hub(Input::Links(links))),
        (0, Step::Hub(hub_beans())),
        (0, Step::Hub(Input::Battery(64))),
        (0, Step::Hub(Input::Status(SystemStatus {
            firmware: "0.3.1".into(),
            update_ready: Some("0.3.2".into()),
            wifi: Some(("HomeNet".into(), -61)),
            address: Some("192.168.1.47".into()),
            server_host: "pull.local".into(),
            server_error: None,
            queued_shots: 0,
        }))),
        (0, Step::Hub(Input::Boot { cause: WakeCause::Touch, battery_percent: Some(64), updated_to: None })),
    ]
}

const ALL_UP: Links = Links { stopper: true, scale: true, server: true };

fn bean(tag: &str, name: &str, origin: &str, g: u16) -> BeanCard {
    BeanCard { tag: tag.into(), name: name.into(), origin: origin.into(), target_g: g, bag: None }
}

/// The prototype's bean list (`const B`), anchor = Gatomboya.
fn beans() -> Vec<BeanCard> {
    vec![
        bean("NEW BAG", "Finca El Paraíso", "Colombia, thermal shock", 38),
        bean("NEW BAG", "Hartume", "Ethiopia, natural", 40),
        bean("PICKED", "Gatomboya", "Kenya, washed", 36),
        bean("PULLED YESTERDAY", "Santa Bárbara", "Colombia, washed", 34),
        bean("PULLED 3 DAYS AGO", "Kigeyo", "Rwanda, washed", 38),
    ]
}

fn pos(i: u8) -> CarouselPos {
    CarouselPos { index: i, count: 5, anchor: 2 }
}

/// `PULL_THEME=light` renders every scenario in the light theme (frames in `<name>-light`).
fn light() -> bool {
    std::env::var("PULL_THEME").is_ok_and(|v| v == "light")
}

fn suffix() -> &'static str {
    if light() { "-light" } else { "" }
}

fn main() {
    let which = std::env::args().nth(1).unwrap_or_else(|| "all".into());
    let fb = setup();
    // One renderer per process (screens are built once).
    let renderer = if which == "wake-lines" { Renderer::Lines } else { Renderer::Vector };
    let mut ui = Ui::new(renderer);
    if light() {
        ui.handle(0, UiCommand::Theme(pull_core::ui::Theme::Light));
    }
    let b = beans();
    let ready = UiCommand::Ready { bean: b[2].clone(), pos: pos(2), problems: Problems::default() };
    let run = |n: &str| which == n || which == "all";

    if which == "wake-lines" || run("wake-vector") {
        let name = if which == "wake-lines" { "wake-lines" } else { "wake-vector" };
        play(&fb, &mut ui, name, 3000, vec![(0, UiCommand::Wake { line: None })]);
    }
    if run("sleep") {
        // Wake, the ready screen, then the idle sleep from there (the crema
        // undraws from 0.3 s after the sleep starts).
        play(&fb, &mut ui, "sleep", 7600, vec![
            (0, UiCommand::Wake { line: None }),
            (2800, ready.clone()),
            (4600, UiCommand::Sleep { line: None }),
        ]);
    }
    if run("shot-warm") {
        // Ready, then the paddle at 300 ms; ShotStopper latches at 3.0 s.
        let start = 300;
        let mut s = vec![(0, ready.clone()), (start, UiCommand::ShotStart { mode: ShotMode::Warm, target_g: 36 })];
        for i in 1..=70u32 {
            s.push((start + i * 100, UiCommand::ShotClock { tenths: i }));
        }
        s.push((start + 3000, UiCommand::ShotPhase(ShotPhase::Latched)));
        s.sort_by_key(|(t, _)| *t);
        play(&fb, &mut ui, "shot-warm", start + 7000, s);
    }
    if run("cold-shot") || run("cold-late") {
        for (name, phases) in [
            ("cold-shot", vec![(1800, ShotPhase::Brewing), (3000, ShotPhase::Latched)]),
            ("cold-late", vec![(4000, ShotPhase::Latched)]),
        ] {
            if !run(name) {
                continue;
            }
            // Woke on the reed switch: no wake animation, the clock runs from 0.
            let mut s = vec![(0, UiCommand::ShotStart { mode: ShotMode::Cold, target_g: 36 })];
            for i in 1..=70u32 {
                s.push((i * 100, UiCommand::ShotClock { tenths: i }));
            }
            s.extend(phases.into_iter().map(|(t, p)| (t, UiCommand::ShotPhase(p))));
            s.sort_by_key(|(t, _)| *t);
            play(&fb, &mut ui, name, 6500, s);
        }
    }
    if run("done-swipe") {
        play(&fb, &mut ui, "done-swipe", 9000, vec![
            (0, UiCommand::Done { tenths: 286, yield_dg: None, bean_name: "Gatomboya".into(), saved: SaveState::HubOnly, prev_tenths: None, curve: None }),
            (3000, UiCommand::ShotYield { yield_dg: 362 }),
            (4000, UiCommand::ShowBean { bean: b[3].clone(), pos: pos(3), dir: Direction::Next }),
        ]);
    }
    if run("system-center") {
        let mut s = hub_boot(ALL_UP);
        s.extend([
            // Pull down from the top edge and let go past 70 px: opens.
            (3500, Step::Drag { a: (184, 20), b: (184, 330), ms: 400 }),
            // Settings: brightness down a step, then back to the menu.
            (4000, Step::Tap((184, 145))), // Settings tile
            (4500, Step::Tap((66, 245))),  // Brightness −
            (4900, Step::Tap((184, 402))), // Back
            // The ShotStopper staged its own update (FF19): the Stopper row says so.
            (3000, Step::Hub(Input::StopperUpdate(Some(UpdateStatus { running: 12, staged: Some(13), blocked: None, state: UpdateState::Staged, progress: 100 })))),
            (5400, Step::Tap((295, 145))), // Info tile
            (7000, Step::Tap((184, 415))), // Back
            (8000, Step::Tap((184, 145))), // Settings tile
            (8400, Step::Drag { a: (184, 400), b: (184, 100), ms: 300 }), // scroll to the end
            (8800, Step::Drag { a: (184, 400), b: (184, 100), ms: 300 }), // the list is longer than one drag
            (9200, Step::Tap((60, SETUP_Y))), // Setup row (left of Back)
            (10500, Step::Hub(Input::Hotspot(HotspotEvent::Phone(true)))),
            // Push up on the Setup page: closes and stops the hotspot.
            (12500, Step::Drag { a: (184, 300), b: (184, 60), ms: 300 }),
        ]);
        play_hub(&fb, &mut ui, "system-center", 14_800, s);
    }
    for (name, up_ms, end) in [("setup-offline", 3000, 10_000), ("setup-failed", u32::MAX, 27_000)] {
        if !run(name) {
            continue;
        }
        // No Wi-Fi: no wall clock, no server, no links; open Setup. The
        // hotspot comes up slowly, or never (the hub gives up after 20 s).
        HOTSPOT_UP_MS.store(up_ms, Ordering::Relaxed);
        let mode = if light() { pull_core::ui::ThemeMode::Light } else { pull_core::ui::ThemeMode::Dark };
        let s = vec![
            (0, Step::Hub(Input::ThemeMode(mode))),
            (0, Step::Hub(Input::Status(SystemStatus { firmware: "0.1.18".into(), ..Default::default() }))),
            (0, Step::Hub(Input::Boot { cause: WakeCause::Touch, battery_percent: None, updated_to: None })),
            (3500, Step::Drag { a: (184, 20), b: (184, 330), ms: 400 }),
            (4500, Step::Tap((184, 145))), // Settings tile
            (4900, Step::Drag { a: (184, 400), b: (184, 100), ms: 300 }), // scroll to the end
            (5300, Step::Drag { a: (184, 400), b: (184, 100), ms: 300 }), // the list is longer than one drag
            (5700, Step::Tap((60, SETUP_Y))), // Setup row (left of Back)
            (9000, Step::Hub(Input::Hotspot(HotspotEvent::Phone(true)))),
        ];
        play_hub(&fb, &mut ui, name, end, s);
        HOTSPOT_UP_MS.store(300, Ordering::Relaxed);
    }
    if run("power-off") {
        // A 1.5 s press on PWR (the PMU's long-press interrupt).
        // "Slide to power off": a short slide springs back, the second one
        // goes all the way.
        let mut s = hub_boot(ALL_UP);
        s.extend([
            (3500, Step::Hub(Input::PowerLongPress)),
            (5000, Step::Drag { a: (60, 131), b: (180, 133), ms: 400 }),
            (6500, Step::Drag { a: (60, 131), b: (340, 133), ms: 600 }),
        ]);
        play_hub(&fb, &mut ui, "power-off", 11_000, s);
    }
    if run("hotspot-saved") {
        // Setup page, the phone joins and saves: the hotspot stops and the
        // system center closes straight to the ready screen (no menu flash).
        let mut s = hub_boot(ALL_UP);
        s.extend([
            (3500, Step::Drag { a: (184, 20), b: (184, 330), ms: 400 }),
            (4500, Step::Tap((184, 145))), // Settings tile
            (4900, Step::Drag { a: (184, 400), b: (184, 100), ms: 300 }), // scroll to the end
            (5300, Step::Drag { a: (184, 400), b: (184, 100), ms: 300 }), // the list is longer than one drag
            (5700, Step::Tap((60, SETUP_Y))), // Setup row (left of Back)
            (6500, Step::Hub(Input::Hotspot(HotspotEvent::Phone(true)))),
            (9000, Step::Hub(Input::Hotspot(HotspotEvent::Saved))),
        ]);
        play_hub(&fb, &mut ui, "hotspot-saved", 11_000, s);
    }
    if run("battery") {
        // The system center's battery line: on battery, charging, charged, low.
        let mut s = hub_boot(ALL_UP);
        s.extend([
            (3500, Step::Drag { a: (184, 20), b: (184, 330), ms: 400 }),
            (4500, Step::Hub(Input::Power(pull_core::ui::Power::Charging))),
            (5500, Step::Hub(Input::Battery(100))),
            (5600, Step::Hub(Input::Power(pull_core::ui::Power::Charged))),
            (6500, Step::Hub(Input::Power(pull_core::ui::Power::Battery))),
            (6600, Step::Hub(Input::Battery(12))),
        ]);
        play_hub(&fb, &mut ui, "battery", 7_500, s);
    }
    if run("info") {
        // The Info page (the system center's Info tile).
        let mut s = hub_boot(ALL_UP);
        s.extend([
            (3500, Step::Drag { a: (184, 20), b: (184, 330), ms: 400 }),
            (4500, Step::Tap((295, 145))),
            (6000, Step::Drag { a: (184, 380), b: (184, 120), ms: 300 }),
        ]);
        play_hub(&fb, &mut ui, "info", 8_000, s);
    }
    if run("machine-page") {
        let mut s = hub_boot(ALL_UP);
        s.extend([
            (3500, Step::Drag { a: (184, 20), b: (184, 330), ms: 400 }),
            (4500, Step::Tap((75, 145))),
        ]);
        play_hub(&fb, &mut ui, "machine-page", 6_000, s);
    }
    if run("theme") {
        let mut s = hub_boot(ALL_UP);
        s.extend([
            (3500, Step::Drag { a: (184, 20), b: (184, 330), ms: 400 }),
            (4300, Step::Tap((184, 145))), // Settings tile
            // The Appearance tile: Light, Auto, Dark.
            (5200, Step::Tap((100, 108))),
            (6700, Step::Tap((100, 108))),
            (7700, Step::Tap((100, 108))),
            (9200, Step::Drag { a: (184, 300), b: (184, 60), ms: 300 }),
        ]);
        play_hub(&fb, &mut ui, "theme", 10_500, s);
    }
    if run("manual") {
        let mut s = hub_boot(ALL_UP);
        s.extend([
            (2900, Step::Hub(Input::StopperManual { available: true, armed: false })),
            // Tap the target weight: manual next shot; tap again: back to auto.
            (3500, Step::Tap((184, 290))),
            (6000, Step::Tap((184, 290))),
        ]);
        play_hub(&fb, &mut ui, "manual", 7_500, s);
    }
    if run("bag") {
        // Wake: the bag, then the grams. Swipe twice (each bag shows, then
        // turns into its grams), hold a drag (the bag waits), tap the slot
        // (straight to the grams).
        let mut s = hub_boot(ALL_UP);
        s.extend(bag_beans());
        s.extend([
            (5200, Step::Drag { a: (260, 220), b: (80, 222), ms: 300 }),
            (7200, Step::Drag { a: (100, 220), b: (290, 222), ms: 300 }),
            (7700, Step::Drag { a: (100, 220), b: (290, 222), ms: 300 }),
            (9800, Step::Drag { a: (200, 220), b: (150, 222), ms: 900 }),
            (12000, Step::Drag { a: (100, 220), b: (290, 222), ms: 300 }),
            (12500, Step::Tap((184, 290))),
        ]);
        s.sort_by_key(|(t, _)| *t);
        play_hub(&fb, &mut ui, "bag", 14_000, s);
    }
    if run("idle-sleep") {
        // The ready screen's idle timeout, the sleep animation, then deep
        // sleep (the hub must get SleepFinished from the view).
        play_hub(&fb, &mut ui, "idle-sleep", 70_000, hub_boot(ALL_UP));
    }
    if run("status-row") {
        let mut s = hub_boot(ALL_UP);
        s.extend([
            (3500, Step::Hub(Input::StopperLink { connected: false, scale: false })),
            (8500, Step::Hub(Input::Server(false))),
            (13000, Step::Hub(Input::StopperLink { connected: true, scale: true })),
            (14000, Step::Hub(Input::Server(true))),
            (14100, Step::Hub(Input::Synced(3))),
        ]);
        play_hub(&fb, &mut ui, "status-row", 17_500, s);
    }
    if run("hold-start") {
        // The ShotStopper takes remote starts: hold anywhere (0.9 s fills the screen),
        // the shot runs; holding anywhere again stops it.
        REFUSE.store(0, Ordering::Relaxed);
        let mut s = hub_boot(ALL_UP);
        s.extend([
            (2900, Step::Hub(Input::StopperRemote { available: true })),
            // Let go early once (it runs back), then hold it full.
            (3600, Step::Drag { a: (120, 330), b: (120, 330), ms: 450 }),
            (4400, Step::Drag { a: (120, 330), b: (120, 330), ms: 1100 }),
            // Let go early once, then hold anywhere: the shot stops (grey).
            (8000, Step::Drag { a: (240, 250), b: (240, 250), ms: 350 }),
            (9000, Step::Drag { a: (240, 250), b: (240, 250), ms: 1100 }),
        ]);
        play_hub(&fb, &mut ui, "hold-start", 13_000, s);
    }
    if run("hold-refused") {
        // The paddle is on: the ShotStopper refuses, the ready screen says why.
        REFUSE.store(2, Ordering::Relaxed);
        let mut s = hub_boot(ALL_UP);
        s.extend([
            (2900, Step::Hub(Input::StopperRemote { available: true })),
            (3600, Step::Drag { a: (184, 393), b: (184, 393), ms: 1100 }),
            // Manual next shot: the pill gives way to the text, and back.
            (10000, Step::Tap((184, 290))),
            (12000, Step::Tap((184, 290))),
        ]);
        s.push((9900, Step::Hub(Input::StopperManual { available: true, armed: false })));
        s.sort_by_key(|(t, _)| *t);
        play_hub(&fb, &mut ui, "hold-refused", 14_000, s);
        REFUSE.store(0, Ordering::Relaxed);
    }
    if run("clean") {
        // System center, Clean, Backflush with detergent, hold to start; the
        // stand-in runs each phase for 1.5 s. Then the water backflush from the
        // done screen, stopped with "Hold to stop".
        REFUSE.store(0, Ordering::Relaxed);
        let mut s = hub_boot(ALL_UP);
        s.extend([
            (2900, Step::Hub(Input::StopperRemote { available: true })),
            (2920, Step::Hub(Input::Care(pull_core::ui::CareView {
                backflush: Some(pull_core::ui::CareLine { due: true, shots: true, since: 22, left: 0, every: 20 }),
                detergent: Some(pull_core::ui::CareLine { due: false, shots: true, since: 22, left: 38, every: 60 }),
            }))),
            (3500, Step::Drag { a: (184, 20), b: (184, 330), ms: 400 }),
            (4800, Step::Tap((74, 150))),   // Machine tile
            (5300, Step::Drag { a: (184, 400), b: (184, 40), ms: 250 }),  // to the end of the list
            (6000, Step::Tap((184, 300))),  // Cleaning
            (7000, Step::Tap((184, 314))),  // With detergent
            (8200, Step::Drag { a: (230, 250), b: (230, 250), ms: 1100 }),  // hold anywhere
            // 8 cycles: done at about 9.1 + 22.5 s.
            (34000, Step::Drag { a: (150, 230), b: (150, 230), ms: 1100 }),
            (38500, Step::Drag { a: (184, 300), b: (184, 300), ms: 1100 }),
        ]);
        play_hub(&fb, &mut ui, "clean", 48_000, s);
    }
    if run("machine") {
        // The Micra heats up, the system center's Machine page: coffee +0.5
        // three times (one command a second later), power off, the list
        // scrolled to pre-infusion (pre-brew, water +), standby, cleaning, back.
        REFUSE.store(0, Ordering::Relaxed);
        let micra = |on: bool, coffee: f32, water: bool| {
            Input::Micra(pull_core::micra::MicraStatus {
                on: Some(on),
                coffee: Some(pull_core::micra::Boiler { current: coffee, target: 93.0, enabled: true }),
                steam: Some(pull_core::micra::Boiler { current: 120.0, target: 128.0, enabled: true }),
                water: Some(water),
                standby: Some(pull_core::micra::SmartStandby { enabled: true, minutes: 30, mode: pull_core::micra::StandbyMode::LastBrewing }),
            })
        };
        let secs = |value, min, max| Some(pull_core::preext::Secs { value, min, max });
        let pre = pull_core::preext::PreExtraction {
            mode: Some(pull_core::preext::PreMode::PreInfusion),
            prebrew_in: secs(20, 10, 90),
            prebrew_out: secs(30, 10, 90),
            preinfusion: secs(40, 10, 250),
            step: 1,
            offered: 0,
            error: None,
        };
        let mut s = hub_boot(ALL_UP);
        s.extend([
            (2900, Step::Hub(Input::StopperRemote { available: true })),
            (2950, Step::Hub(Input::PreExtraction(Some(pre)))),
            (3000, Step::Hub(micra(true, 47.0, true))),
            (5000, Step::Hub(micra(true, 80.0, true))),
            (6500, Step::Hub(micra(true, 93.0, true))),
            (10500, Step::Hub(micra(true, 93.0, false))),
            (12500, Step::Hub(micra(true, 93.0, true))),
            (13000, Step::Drag { a: (184, 20), b: (184, 330), ms: 400 }),
            (14000, Step::Tap((74, 150))),   // Machine tile
            (15000, Step::Tap((302, 245))),  // coffee +
            (15300, Step::Tap((302, 245))),
            (15600, Step::Tap((302, 245))),
            (17200, Step::Tap((100, 128))),  // power off
            (18000, Step::Hub(micra(true, 93.0, true))),
            (19000, Step::Drag { a: (184, 340), b: (184, 140), ms: 300 }),  // scroll down (the title goes with it)
            (20500, Step::Tap((184, 105))),  // pre-brew
            (21200, Step::Tap((322, 156))),  // water +
            (22000, Step::Drag { a: (184, 340), b: (184, 40), ms: 250 }),   // to the end
            (24000, Step::Drag { a: (184, 140), b: (184, 340), ms: 300 }),  // back up a bit
        ]);
        play_hub(&fb, &mut ui, "machine", 26_000, s);
    }
    if run("standby") {
        // The Micra in standby: the standby screen, the boiler cooling. A
        // swipe does nothing, a short hold springs back, a full hold wakes it
        // (the stand-in Micra reports on and heating), then Ready.
        REFUSE.store(0, Ordering::Relaxed);
        let micra = |on: bool, coffee: f32| {
            Input::Micra(pull_core::micra::MicraStatus {
                on: Some(on),
                coffee: Some(pull_core::micra::Boiler { current: coffee, target: 93.0, enabled: true }),
                steam: Some(pull_core::micra::Boiler { current: 60.0, target: 128.0, enabled: true }),
                water: Some(true),
                standby: Some(pull_core::micra::SmartStandby { enabled: true, minutes: 30, mode: pull_core::micra::StandbyMode::LastBrewing }),
            })
        };
        let mut s = hub_boot(ALL_UP);
        s.extend([
            (2900, Step::Hub(Input::StopperRemote { available: true })),
            (3000, Step::Hub(micra(false, 41.4))),
            (5000, Step::Drag { a: (260, 250), b: (80, 252), ms: 300 }),
            (6500, Step::Hub(micra(false, 40.2))),
            (7000, Step::Drag { a: (184, 300), b: (184, 300), ms: 500 }),
            (9000, Step::Drag { a: (184, 300), b: (184, 300), ms: 1100 }),
            (11000, Step::Hub(micra(true, 47.0))),
            (13000, Step::Hub(micra(true, 70.0))),
            (15000, Step::Hub(micra(true, 93.0))),
        ]);
        play_hub(&fb, &mut ui, "standby", 20_000, s);
    }
    if run("clean-flush") {
        let mut s = hub_boot(ALL_UP);
        s.extend([
            (2900, Step::Hub(Input::StopperRemote { available: true })),
            (3500, Step::Drag { a: (184, 20), b: (184, 330), ms: 400 }),
            (4800, Step::Tap((74, 150))),   // Clean tile
            (6300, Step::Tap((184, 127))),  // Flush
        ]);
        play_hub(&fb, &mut ui, "clean-flush", 11_000, s);
    }
    if run("carousel-drag") {
        let mut s = hub_boot(ALL_UP);
        s.extend([
            // A short drag springs back; past the right end it rubber-bands.
            (3200, Step::Drag { a: (200, 220), b: (150, 222), ms: 250 }),
            (4200, Step::Drag { a: (200, 220), b: (60, 222), ms: 300 }), // swipe left -> Santa Bárbara
            (5200, Step::Drag { a: (200, 220), b: (60, 222), ms: 300 }), // swipe left -> Kigeyo
            (6200, Step::Drag { a: (200, 220), b: (80, 222), ms: 300 }), // at the end: rubber band
        ]);
        play_hub(&fb, &mut ui, "carousel-drag", 7_500, s);
    }
    if run("carousel") {
        play(&fb, &mut ui, "carousel", 2000, vec![
            (0, ready.clone()),
            (300, UiCommand::ShowBean { bean: b[3].clone(), pos: pos(3), dir: Direction::Next }),
            (1300, UiCommand::ShowBean { bean: b[2].clone(), pos: pos(2), dir: Direction::Prev }),
        ]);
    }
    if run("done") {
        // The countdown empties at 7.1 s; the logic answers with the ready screen.
        // The trendline from a made-up shot, as the hub cuts it at the end.
        let mut c = pull_core::curve::Curve::new();
        pull_core::curve::sample_shot(286).into_iter().for_each(|(q, t, w)| c.push(q, t, w));
        let curve = c.view(286);
        play(&fb, &mut ui, "done", 8400, vec![
            (0, UiCommand::Done { tenths: 286, yield_dg: Some(362), bean_name: "Gatomboya".into(), saved: SaveState::Server, prev_tenths: Some(277), curve }),
            (7110, ready.clone()),
        ]);
    }
    if run("shot-done") {
        // For sharing: a shot's clock from 20.0 s (latched; the paddle hint is
        // gone by 25 s, cut the frames there), then the done screen with the
        // pull curve, then back to ready.
        let mut c = pull_core::curve::Curve::new();
        pull_core::curve::sample_shot(286).into_iter().for_each(|(q, t, w)| c.push(q, t, w));
        let curve = c.view(286);
        let mut s = vec![
            (0, UiCommand::ShotStart { mode: ShotMode::Warm, target_g: 36 }),
            (0, UiCommand::ShotPhase(ShotPhase::Latched)),
        ];
        for i in 200..=286u32 {
            s.push(((i - 200) * 100, UiCommand::ShotClock { tenths: i }));
        }
        let done = 8800;
        s.push((done, UiCommand::Done { tenths: 286, yield_dg: Some(362), bean_name: "Gatomboya".into(), saved: SaveState::Server, prev_tenths: Some(277), curve }));
        s.push((done + 7110, ready.clone()));
        s.sort_by_key(|(t, _)| *t);
        play(&fb, &mut ui, "shot-done", done + 8400, s);
    }
}
