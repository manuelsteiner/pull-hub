//! Headless trial renderer: no window, no X. A virtual clock drives LVGL,
//! the display flush callback fills a framebuffer, and every 50 ms (20 fps)
//! the framebuffer is written as PNG into ui/trial-frames/<scenario>/.
//!
//!   cargo run -p pull-ui --example trial -- <scenario>
//!   scenarios: wake-lines, wake-vector, shot-warm, cold-shot, cold-late, carousel, done, done-swipe, all

use std::{cell::RefCell, fs, path::PathBuf, rc::Rc, sync::atomic::{AtomicU32, Ordering}};

use lv_bevy_ecs::functions::lv_timer_handler;
use pull_core::ui::{BeanCard, CarouselPos, Direction, Problems, SaveState, ShotMode, ShotPhase, UiCommand};
use pull_ui::{lvx, platform, screens::logo::Renderer, theme, Ui};

static NOW: AtomicU32 = AtomicU32::new(0);
const W: usize = theme::W as usize;
const H: usize = theme::H as usize;

fn setup() -> Rc<RefCell<Vec<u16>>> {
    let fb = Rc::new(RefCell::new(vec![0u16; W * H]));
    let fbc = fb.clone();
    // Same display path as the firmware; 1/10 screen partial buffer.
    let cfg = platform::DisplayConfig { buffer_lines: H / 10, swap_bytes: false };
    platform::init(cfg, || NOW.load(Ordering::Relaxed), move |r, px| {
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
    let mut rgb = Vec::with_capacity(W * H * 3);
    for &p in fb {
        let (r, g, b) = ((p >> 11) & 0x1F, (p >> 5) & 0x3F, p & 0x1F);
        rgb.extend_from_slice(&[((r * 527 + 23) >> 6) as u8, ((g * 259 + 33) >> 6) as u8, ((b * 527 + 23) >> 6) as u8]);
    }
    let file = fs::File::create(path).unwrap();
    let mut enc = png::Encoder::new(std::io::BufWriter::new(file), W as u32, H as u32);
    enc.set_color(png::ColorType::Rgb);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header().unwrap().write_image_data(&rgb).unwrap();
}

/// A scripted scenario: commands at fixed times, frames every 50 ms until `end`.
fn play(fb: &Rc<RefCell<Vec<u16>>>, ui: &mut Ui, name: &str, end: u32, script: Vec<(u32, UiCommand)>) {
    let out = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("trial-frames").join(name);
    let _ = fs::remove_dir_all(&out);
    fs::create_dir_all(&out).unwrap();
    let mut script = script.into_iter().peekable();
    let mut frame = 0;
    // Step in 10 ms so commands land on time; capture every 50 ms.
    for t in (0..=end).step_by(10) {
        NOW.store(t, Ordering::Relaxed);
        while let Some((_, cmd)) = script.next_if(|(at, _)| *at <= t) {
            ui.handle(t, cmd);
        }
        ui.update(t);
        for e in ui.take_events() {
            println!("{name} {t:5} ms: event {e:?}");
        }
        lv_timer_handler();
        if t % 50 == 0 {
            lvx::refresh_now();
            write_png(&fb.borrow(), &out.join(format!("{frame:04}_{t:05}ms.png")));
            frame += 1;
        }
    }
    println!("{name}: {frame} frames -> {}", out.display());
}

fn bean(tag: &str, name: &str, origin: &str, g: u16) -> BeanCard {
    BeanCard { tag: tag.into(), name: name.into(), origin: origin.into(), target_g: g }
}

/// The prototype's bean list (`const B`), anchor = Gatomboya.
fn beans() -> Vec<BeanCard> {
    vec![
        bean("NEW BAG", "Finca El Paraíso", "Colombia, thermal shock", 38),
        bean("NEW BAG", "Hartume", "Ethiopia, natural", 40),
        bean("FROM YOUR PHONE", "Gatomboya", "Kenya, washed", 36),
        bean("PULLED YESTERDAY", "Santa Bárbara", "Colombia, washed", 34),
        bean("PULLED 3 DAYS AGO", "Kigeyo", "Rwanda, washed", 38),
    ]
}

fn pos(i: u8) -> CarouselPos {
    CarouselPos { index: i, count: 5, anchor: 2 }
}

fn main() {
    let which = std::env::args().nth(1).unwrap_or_else(|| "all".into());
    let fb = setup();
    // One renderer per process (screens are built once).
    let renderer = if which == "wake-lines" { Renderer::Lines } else { Renderer::Vector };
    let mut ui = Ui::new(renderer);
    let b = beans();
    let ready = UiCommand::Ready { bean: b[2].clone(), pos: pos(2), problems: Problems::default() };
    let run = |n: &str| which == n || which == "all";

    if which == "wake-lines" || run("wake-vector") {
        let name = if which == "wake-lines" { "wake-lines" } else { "wake-vector" };
        play(&fb, &mut ui, name, 3000, vec![(0, UiCommand::Wake { line: None })]);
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
            (0, UiCommand::Done { tenths: 286, yield_dg: None, bean_name: "Gatomboya".into(), saved: SaveState::HubOnly }),
            (3000, UiCommand::ShotYield { yield_dg: 362 }),
            (4000, UiCommand::ShowBean { bean: b[3].clone(), pos: pos(3), dir: Direction::Next }),
        ]);
    }
    if run("carousel") {
        play(&fb, &mut ui, "carousel", 2000, vec![
            (0, ready.clone()),
            (300, UiCommand::ShowBean { bean: b[3].clone(), pos: pos(3), dir: Direction::Next }),
            (1300, UiCommand::ShowBean { bean: b[2].clone(), pos: pos(2), dir: Direction::Prev }),
        ]);
    }
    if run("done") {
        play(&fb, &mut ui, "done", 8400, vec![(0, UiCommand::Done {
            tenths: 286,
            yield_dg: Some(362),
            bean_name: "Gatomboya".into(),
            saved: SaveState::Server,
        })]);
    }
}
