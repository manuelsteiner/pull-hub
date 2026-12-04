//! PULL hub view: LVGL 9.5 through lv_bevy_ecs (no ECS).
//!
//! The view only talks through [`UiCommand`] and [`UiEvent`] from
//! `pull_core::ui`. All motion is computed here in Rust ([`motion`]) from the
//! prototype's CSS values; LVGL retains the objects and renders them.
//! LVGL is used from one thread only: the one that owns [`Ui`].

pub mod fonts;
pub mod gesture;
pub mod lvx;
pub mod motion;
pub mod path;
pub mod platform;
pub mod raster;
pub mod screens;
pub mod theme;

use std::sync::mpsc::{Receiver, Sender, TryRecvError};
use std::time::Duration;

use lv_bevy_ecs::functions::{lv_timer_handler, NextTimerPeriod};
pub use pull_core::ui::{UiCommand, UiEvent};
use pull_core::ui::{BeanCard, CarouselPos, Direction, HotspotInfo, Problems, SystemInfo, Theme};

use fonts::Fonts;
use gesture::{Gestures, Touch};
use lvx::Node;
use motion::{Ease, Tween};
use screens::{
    clean::{CleanDoneScreen, CleanScreen},
    done::DoneScreen,
    flush::FlushScreen,
    logo::Renderer,
    power::PowerConfirm,
    ready::{HoldDone, ReadyScreen},
    shot::ShotScreen,
    system::{Page, SystemCenter, PULL_ZONE_PX},
    wake::WakeScreen,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Screen {
    Black,
    Wake,
    Ready,
    Shot,
    Flush,
    Done,
    /// A flush or backflush started from the hub.
    Clean,
    CleanDone,
}

const SCREENS: [Screen; 7] = [Screen::Wake, Screen::Ready, Screen::Shot, Screen::Flush, Screen::Done, Screen::Clean, Screen::CleanDone];
/// Screen cross-fade (spec: 500 ms).
const FADE_MS: u32 = 500;
/// Theme switch: the panel dims to dark, the UI is built again, it comes back.
const DIP_DOWN_MS: u32 = 160;
const DIP_UP_MS: u32 = 280;

/// What the current touch controls (decided when the finger goes down).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TouchMode {
    /// Pulling the system center down (or pushing it back up).
    Sheet { was_open: bool },
    /// Dragging the bean carousel (ready) or the bean name (done).
    Carousel,
    /// On the Machine or Settings page's list: a drag scrolls it.
    List,
    /// Holding a hold pill.
    Hold(HoldTarget),
    /// On the power-off knob (true) or elsewhere while it shows (false):
    /// nothing under it takes the touch.
    Power(bool),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HoldTarget {
    /// "Hold to start" on a backflush prep page.
    Prep,
    /// Anywhere on a remote shot (stops it).
    ShotStop,
    /// Anywhere while cleaning (stops it).
    CleanStop,
    /// "Hold to backflush with water" after the detergent backflush.
    CleanNext,
}

/// The screens are boxed: the UI thread builds a second Ui during a theme
/// rebuild, and with the screens inline that overflowed its 48 KB stack
/// (0.1.33 on the kitchen hub, 2026-11-28).
pub struct Ui {
    _root: Node,
    /// Background-coloured cover between the screens and the system center:
    /// dims the screen behind the sheet (a plain fill; dimming the screen
    /// itself would render it into a layer at every frame).
    shade: Node,
    wake: Box<WakeScreen>,
    ready: Box<ReadyScreen>,
    shot: Box<ShotScreen>,
    flush: Box<FlushScreen>,
    done: Box<DoneScreen>,
    clean: Box<CleanScreen>,
    clean_done: Box<CleanDoneScreen>,
    system: Box<SystemCenter>,
    power: Box<PowerConfirm>,
    current: Screen,
    fades: [Tween; 7],
    events: Vec<UiEvent>,
    gestures: Gestures,
    touch_mode: Option<TouchMode>,
    /// Carousel position (from `Ready`/`ShowBean`), for the rubber band on the done screen.
    pos: CarouselPos,
    /// Panel brightness (0x51 value) not yet sent to the panel.
    backlight: Option<u8>,
    renderer: Renderer,
    /// Brightness in percent (what the slider shows).
    brightness: u8,
    /// What the ready screen and the system center show, to build them again
    /// after a theme switch.
    last_ready: Option<(BeanCard, CarouselPos, Problems)>,
    last_info: Option<SystemInfo>,
    /// The Micra's state and status line, to build them again after a theme switch.
    last_machine: (pull_core::ui::MachineView, Option<pull_core::ui::MachineLine>),
    last_hotspot: Option<HotspotInfo>,
    /// A theme switch in progress: (start, new theme, rebuilt yet).
    dip: Option<(u32, Theme, bool)>,
    /// A theme asked for while a shot or the done screen shows: applied at the next wake.
    pending_theme: Option<Theme>,
    /// The system center builds its pages that wait no sooner than this:
    /// while the ready screen holds still (see [`IDLE_BUILD_MS`]).
    build_after: u32,
}

/// The ready screen held still this long (no screen change, no touch): the
/// system center builds one of its waiting pages, then waits this long again.
/// A build takes 0.15 to 0.25 s on the board; on a still screen nothing shows.
const IDLE_BUILD_MS: u32 = 1_500;
/// Not before this long after the wake: Wi-Fi, the clock and the update check
/// are done by then (both I2C timeouts seen in soak runs came about 8 s in,
/// once during such a build).
const IDLE_BUILD_FIRST_MS: u32 = 12_000;

impl Ui {
    /// Build every screen. Call after `lv_init()` and display registration.
    pub fn new(renderer: Renderer) -> Ui {
        let fonts = Fonts::load();
        let mut root = Node::screen();
        let mut ui = Ui {
            wake: Box::new(WakeScreen::new(&mut root, &fonts, renderer)),
            ready: Box::new(ReadyScreen::new(&mut root, &fonts)),
            shot: Box::new(ShotScreen::new(&mut root, &fonts)),
            flush: Box::new(FlushScreen::new(&mut root, &fonts)),
            done: Box::new(DoneScreen::new(&mut root, &fonts)),
            clean: Box::new(CleanScreen::new(&mut root, &fonts)),
            clean_done: Box::new(CleanDoneScreen::new(&mut root, &fonts)),
            // Above every screen, below the system center.
            shade: Node::rect(&mut root, 0, 0, theme::W, theme::H, 0, theme::color::BG),
            // Created last: drawn above every screen.
            system: Box::new(SystemCenter::new(&mut root, &fonts)),
            // Over the system center too.
            power: Box::new(PowerConfirm::new(&mut root, &fonts)),
            _root: root,
            current: Screen::Black,
            fades: [Tween::hold(0.0); 7],
            events: Vec::new(),
            gestures: Gestures::new(),
            touch_mode: None,
            pos: CarouselPos { index: 0, count: 1, anchor: 0 },
            backlight: None,
            renderer,
            brightness: pull_core::ui::BRIGHTNESS_DEFAULT,
            last_ready: None,
            last_info: None,
            last_machine: Default::default(),
            last_hotspot: None,
            dip: None,
            pending_theme: None,
            build_after: 0,
        };
        for s in SCREENS {
            let n = ui.node(s);
            n.set_opa(0.0);
            n.set_hidden(true);
            // The system center scales the screen behind it around the centre.
            n.set_pivot(theme::W / 2, theme::H / 2);
        }
        ui.shade.set_opa(0.0);
        ui.shade.set_hidden(true);
        ui
    }

    fn node(&mut self, s: Screen) -> &mut Node {
        match s {
            Screen::Wake => &mut self.wake.root,
            Screen::Ready => &mut self.ready.root,
            Screen::Shot => &mut self.shot.root,
            Screen::Flush => &mut self.flush.root,
            Screen::Done => &mut self.done.root,
            Screen::Clean => &mut self.clean.root,
            Screen::CleanDone => &mut self.clean_done.root,
            Screen::Black => unreachable!("black has no node"),
        }
    }

    /// Cross-fade to `to`. `instant` skips the fade (first screen after boot).
    fn switch(&mut self, now: u32, to: Screen, instant: bool) {
        let dur = if instant { 0 } else { FADE_MS };
        for (i, s) in SCREENS.into_iter().enumerate() {
            let target = if s == to { 1.0 } else { 0.0 };
            self.fades[i] = self.fades[i].retarget(now, target, dur, Ease::Ease);
            if s == to {
                self.node(s).set_hidden(false);
            }
        }
        self.current = to;
        self.build_after = now + IDLE_BUILD_MS;
    }

    pub fn current(&self) -> Screen {
        self.current
    }

    /// Index into [`SLOW_PLACES`]: the system center while it shows at all,
    /// else the current screen.
    fn place(&self, now: u32) -> usize {
        if self.system.progress(now) > 0.0 {
            return 8;
        }
        match self.current {
            Screen::Black => 0,
            Screen::Wake => 1,
            Screen::Ready => 2,
            Screen::Shot => 3,
            Screen::Flush => 4,
            Screen::Done => 5,
            Screen::Clean => 6,
            Screen::CleanDone => 7,
        }
    }

    fn close_system_center(&mut self, now: u32) {
        if let Some(e) = self.system.close_now(now) {
            self.events.push(e);
        }
        self.touch_mode = None;
    }

    pub fn handle(&mut self, now: u32, cmd: UiCommand) {
        match cmd {
            UiCommand::Wake { line } => {
                if let Some(t) = self.pending_theme.take() {
                    self.rebuild(now, t);
                }
                self.wake.wake(now, line);
                self.switch(now, Screen::Wake, true);
            }
            UiCommand::Sleep { line } => {
                self.close_system_center(now);
                self.wake.sleep(now, line);
                // After "Slide to power off": straight in under the fading
                // slider, without the ready screen showing through again.
                let covered = self.power.covers(now);
                self.switch(now, Screen::Wake, covered);
            }
            UiCommand::SleepWait(held) => self.wake.hold(now, held),
            UiCommand::PowerConfirm(on) => {
                self.power.show(now, on);
                // A finger on the screen below lets go of whatever it held.
                if on {
                    if let Some(TouchMode::Hold(h)) = self.touch_mode.take() {
                        self.hold(now, h, None);
                    }
                    self.ready.hold_release(now);
                }
            }
            UiCommand::Ready { bean, pos, problems } => {
                let fresh_wake = self.current == Screen::Wake;
                self.last_ready = Some((bean.clone(), pos, problems));
                self.pos = pos;
                self.ready.show(now, bean, pos, problems);
                if fresh_wake {
                    // Existing problems show their words once more on every wake.
                    self.ready.status.announce_all(now);
                }
                self.switch(now, Screen::Ready, self.current == Screen::Black);
            }
            UiCommand::ShowBean { bean, pos, dir } => {
                if let Some(r) = &mut self.last_ready {
                    (r.0, r.1) = (bean.clone(), pos);
                }
                self.pos = pos;
                match self.current {
                    // After a shot the swipe corrects the bean of the saved shot.
                    Screen::Done => self.done.go(now, &bean.name, dir),
                    _ => self.ready.go(now, bean, pos, dir),
                }
            }
            UiCommand::Problems(p) => {
                if let Some(r) = &mut self.last_ready {
                    r.2 = p;
                }
                self.ready.set_problems(now, p)
            }
            UiCommand::ShotStart { mode, target_g } => {
                // Pulling the paddle closes the system center instantly.
                self.close_system_center(now);
                self.shot.start(now, mode, target_g);
                self.switch(now, Screen::Shot, false);
            }
            UiCommand::ShotClock { tenths } => self.shot.clock(tenths),
            UiCommand::ShotPhase(p) => self.shot.phase(now, p),
            UiCommand::Flush => {
                self.flush.show(now);
                self.switch(now, Screen::Flush, false);
            }
            UiCommand::ShotYield { yield_dg } => self.done.set_yield(yield_dg),
            UiCommand::Done { tenths, yield_dg, bean_name, saved, prev_tenths, curve } => {
                self.done.show(now, tenths, yield_dg, &bean_name, saved, prev_tenths, curve);
                self.switch(now, Screen::Done, false);
            }
            UiCommand::SystemInfo(info) => {
                self.system.set_info(&info);
                self.last_info = Some(info);
            }
            UiCommand::Hotspot(h) => {
                self.system.set_hotspot(now, h.clone());
                self.last_hotspot = h;
            }
            UiCommand::SyncToast { count } => self.ready.status.toast(now, count),
            UiCommand::Brightness(p) => {
                if p > 0 {
                    self.system.set_brightness(p);
                }
                self.brightness = p;
                self.backlight = Some(pull_core::ui::panel_level(p));
            }
            UiCommand::Theme(t) => self.set_theme(now, t),
            UiCommand::ThemeMode(m) => self.system.set_theme_mode(m),
            UiCommand::Volume { level, muted } => self.system.set_volume(level, muted),
            UiCommand::AutoOff(m) => self.system.set_auto_off(m),
            UiCommand::IdleSleep(s) => self.system.set_idle_sleep(s),
            UiCommand::Compare(on) => self.system.set_compare(on),
            UiCommand::ShowCurve(on) => self.system.set_curve(on),
            UiCommand::Care(c) => self.system.set_care(c),
            UiCommand::Manual(on) => self.ready.set_manual(now, on),
            UiCommand::HoldToStart(on) => self.ready.set_hold(now, on),
            UiCommand::Notice(n) => self.ready.notice(now, n),
            UiCommand::CleanRun { program, observed } => {
                self.close_system_center(now);
                self.clean.start(now, program, observed);
                self.switch(now, Screen::Clean, false);
            }
            UiCommand::CleanPhase { cycle, on, ms_left } => self.clean.set_phase(now, cycle, on, ms_left),
            UiCommand::CleanDone { program, stopped, observed } => {
                self.clean_done.show(now, program, stopped, observed);
                self.switch(now, Screen::CleanDone, false);
            }
            UiCommand::ShowClean => self.system.open_on(now, Page::Clean),
            UiCommand::Machine(v) => {
                self.system.set_machine(v);
                self.last_machine.0 = v;
            }
            UiCommand::MachineLine(l) => {
                self.ready.set_machine(now, l);
                self.last_machine.1 = l;
            }
        }
    }

    fn carousel_at_end(&self, dx: i32) -> bool {
        (dx > 0 && self.pos.index == 0) || (dx < 0 && self.pos.index + 1 >= self.pos.count)
    }

    /// One touch sample: `Some((x, y))` while a finger is down, `None` after.
    pub fn touch(&mut self, now: u32, sample: Option<(i32, i32)>) {
        if sample.is_some() {
            self.build_after = now + IDLE_BUILD_MS;
        }
        let Some(t) = self.gestures.sample(sample) else { return };
        if matches!(t, Touch::Down { .. } | Touch::Release { .. } | Touch::Tap { .. }) {
            self.events.push(UiEvent::Touched);
        }
        if matches!(t, Touch::Down { .. } | Touch::Tap { .. }) && platform::LOG_TOUCHES.load(std::sync::atomic::Ordering::Relaxed) > 0 {
            platform::LOG_TOUCHES.fetch_sub(1, std::sync::atomic::Ordering::Relaxed);
            log::info!("touch {t:?}");
        }
        let h = theme::H as f32;
        match t {
            Touch::Down { x, y } if self.power.is_up() => self.touch_mode = Some(TouchMode::Power(self.power.knob_hit(x, y))),
            Touch::Drag { dx, .. } if matches!(self.touch_mode, Some(TouchMode::Power(_))) => {
                if self.touch_mode == Some(TouchMode::Power(true)) {
                    self.power.slide(dx);
                }
            }
            Touch::Release { .. } | Touch::Tap { .. } if matches!(self.touch_mode, Some(TouchMode::Power(_))) => {
                if let Touch::Tap { x, y } = t {
                    if self.power.cancel_hit(x, y) {
                        self.events.push(UiEvent::PowerOffCancelled);
                    }
                }
                if self.touch_mode == Some(TouchMode::Power(true)) && self.power.release(now) {
                    self.events.push(UiEvent::PowerOffConfirmed);
                }
                self.touch_mode = None;
            }
            Touch::Down { x, y } => {
                self.touch_mode = if self.system.prep_hold_hit(x, y) {
                    Some(TouchMode::Hold(HoldTarget::Prep))
                } else if self.system.list_hit(x, y) {
                    Some(TouchMode::List)
                } else if self.system.is_open() {
                    // Push up closes it from every page; taps still reach the buttons.
                    Some(TouchMode::Sheet { was_open: true })
                } else if self.current == Screen::Ready && y < PULL_ZONE_PX {
                    Some(TouchMode::Sheet { was_open: false })
                } else if matches!(self.current, Screen::Ready | Screen::Done) {
                    // Hold to start: anywhere on the ready screen (a swipe lets go).
                    if self.current == Screen::Ready {
                        self.ready.hold_press(now, x, y);
                    }
                    Some(TouchMode::Carousel)
                } else if self.current == Screen::Shot && self.shot.stoppable() {
                    Some(TouchMode::Hold(HoldTarget::ShotStop))
                } else if self.current == Screen::Clean && self.clean.stoppable() {
                    Some(TouchMode::Hold(HoldTarget::CleanStop))
                } else if self.current == Screen::CleanDone && self.clean_done.offers_next() {
                    Some(TouchMode::Hold(HoldTarget::CleanNext))
                } else {
                    None
                };
                if let Some(TouchMode::Hold(h)) = self.touch_mode {
                    self.hold(now, h, Some((x, y)));
                }
            }
            // A finger that wanders off is not a hold any more.
            Touch::Drag { dy, .. } if matches!(self.touch_mode, Some(TouchMode::Hold(_))) => {
                if let Some(TouchMode::Hold(target)) = self.touch_mode.take() {
                    self.hold(now, target, None);
                    // On the prep page the drag pushes the system center, as on the other pages.
                    if target == HoldTarget::Prep {
                        self.touch_mode = Some(TouchMode::Sheet { was_open: true });
                        self.system.drag(now, 1.0 + dy.min(0) as f32 / h);
                    }
                }
            }
            Touch::Drag { dy, .. } if self.touch_mode == Some(TouchMode::List) => {
                if self.system.list_drag(now, dy, false) {
                    // Pushed up at the end of the list: close like the other pages.
                    self.touch_mode = Some(TouchMode::Sheet { was_open: true });
                    self.system.drag(now, 1.0 + dy.min(0) as f32 / h);
                }
            }
            Touch::Drag { dx, dy } => match self.touch_mode {
                Some(TouchMode::Sheet { was_open: false }) => self.system.drag(now, dy.max(0) as f32 / h),
                Some(TouchMode::Sheet { was_open: true }) => self.system.drag(now, 1.0 + dy.min(0) as f32 / h),
                Some(TouchMode::Carousel) if self.current == Screen::Ready => {
                    self.ready.hold_release(now);
                    self.ready.drag(dx);
                }
                Some(TouchMode::Carousel) if self.current == Screen::Done => {
                    let end = self.carousel_at_end(dx);
                    self.done.drag(dx, end);
                }
                _ => {}
            },
            Touch::Release { .. } | Touch::Tap { .. } if matches!(self.touch_mode, Some(TouchMode::Hold(_))) => {
                if let Some(TouchMode::Hold(h)) = self.touch_mode.take() {
                    self.hold(now, h, None);
                }
            }
            Touch::Release { dx, dy } => {
                // A swipe to the right on a system center page goes back.
                let swipe_back = matches!(self.touch_mode, Some(TouchMode::Sheet { was_open: true } | TouchMode::List))
                    && dx as f32 / theme::SCALE > screens::common::SWIPE_MIN
                    && dy.abs() * 2 < dx;
                match self.touch_mode {
                    Some(TouchMode::Sheet { .. }) => {
                        let page = self.system.page();
                        if let Some(e) = self.system.release(now, dy) {
                            // Leaving the Setup page means the same as "Stop hotspot".
                            if e == UiEvent::SystemCenterClosed && page == Page::Setup {
                                self.events.push(UiEvent::StopHotspotTapped);
                            }
                            self.events.push(e);
                        }
                    }
                    Some(TouchMode::List) => _ = self.system.list_drag(now, dy, true),
                    Some(TouchMode::Carousel) => {
                        // A swipe that would change the bean, but the list ends here.
                        let far = dx.abs() as f32 / theme::SCALE > screens::common::SWIPE_MIN;
                        let past_end = far && self.carousel_at_end(dx) && (self.current == Screen::Done || (self.current == Screen::Ready && !self.ready.in_standby()));
                        let swipe = match self.current {
                            Screen::Ready => self.ready.release(now, dx),
                            Screen::Done => {
                                let end = self.carousel_at_end(dx);
                                self.done.release(now, dx, end)
                            }
                            _ => None,
                        };
                        match swipe {
                            Some(Direction::Next) => self.events.push(UiEvent::SwipeLeft),
                            Some(Direction::Prev) => self.events.push(UiEvent::SwipeRight),
                            None if past_end => self.events.push(UiEvent::ListEnd),
                            None => {}
                        }
                    }
                    _ => {}
                }
                if swipe_back {
                    if let Some(e) = self.system.back(now) {
                        self.events.push(e);
                    }
                }
                self.touch_mode = None;
            }
            Touch::Tap { x, y } => {
                // A hold that got far enough is not a tap on the target any more.
                let short = self.current != Screen::Ready || self.ready.hold_release(now);
                if short && !self.system.is_open() && self.current == Screen::Ready && self.ready.target_hit(x, y) && !self.ready.skip_bag(now) {
                    self.events.push(UiEvent::TargetTapped);
                }
                if self.system.is_open() {
                    if let Some(e) = self.system.tap(now, x, y) {
                        if let UiEvent::BrightnessSet(p) = e {
                            self.brightness = p;
                            self.backlight = Some(pull_core::ui::panel_level(p));
                        }
                        self.events.push(e);
                    }
                }
                self.touch_mode = None;
            }
        }
    }

    /// Press (at the finger) or let go (`None`) of a hold target.
    fn hold(&mut self, now: u32, h: HoldTarget, at: Option<(i32, i32)>) {
        let down = at.is_some();
        let (x, y) = at.unwrap_or_default();
        match (h, down) {
            (HoldTarget::Prep, d) => {
                if let Some(f) = self.system.prep_hold() {
                    if d {
                        f.press(now, x, y);
                    } else {
                        f.release(now);
                    }
                }
            }
            (HoldTarget::ShotStop, true) => self.shot.stop.press(now, x, y),
            (HoldTarget::ShotStop, false) => _ = self.shot.stop.release(now),
            (HoldTarget::CleanStop, true) => self.clean.stop.press(now, x, y),
            (HoldTarget::CleanStop, false) => _ = self.clean.stop.release(now),
            (HoldTarget::CleanNext, true) => self.clean_done.next.press(now, x, y),
            (HoldTarget::CleanNext, false) => _ = self.clean_done.next.release(now),
        }
    }

    /// Advance all animations to `now` (ms). Call before `lv_timer_handler`.
    pub fn update(&mut self, now: u32) {
        self.update_dip(now);
        if now >= self.build_after.max(IDLE_BUILD_FIRST_MS) && self.current == Screen::Ready && self.system.progress(now) <= 0.0 && self.dip.is_none() && self.system.build_one() {
            self.build_after = now + IDLE_BUILD_MS;
        }
        self.power.update(now);
        if let Some(e) = self.system.update(now) {
            self.events.push(e);
        }
        let sheet = self.system.progress(now);
        // Behind the system center: dim by 80 % (prototype `setSheet`).
        self.shade.set_hidden(sheet <= 0.0);
        self.shade.set_opa(0.8 * sheet);
        for (i, s) in SCREENS.into_iter().enumerate() {
            let o = self.fades[i].at(now);
            let visible = o > 0.0 || s == self.current;
            if !visible {
                self.node(s).set_hidden(true);
                continue;
            }
            // Behind the system center: scaled down (prototype `setSheet`).
            let behind = s == self.current && sheet > 0.0;
            let n = self.node(s);
            n.set_opa(o);
            n.set_scale(if behind { 1.0 - BEHIND_SHRINK * sheet } else { 1.0 });
            match s {
                Screen::Wake => {
                    if self.wake.update(now) {
                        // The sleep animation runs on this screen too: it decides.
                        self.events.push(if self.wake.is_sleep() { UiEvent::SleepFinished } else { UiEvent::WakeFinished });
                    }
                }
                // Covered by the sheet: its breathing hint pauses (invisible
                // under the shade, and every change would redraw the screen).
                Screen::Ready if behind => {}
                Screen::Ready => {
                    match self.ready.update(now) {
                        _ if self.current != Screen::Ready => {}
                        Some(HoldDone::Start) => self.events.push(UiEvent::HoldStart),
                        // Hold to wake on the standby screen: switch the Micra on.
                        Some(HoldDone::Wake) => self.events.push(UiEvent::Machine(pull_core::micra::MicraCmd::Power(true))),
                        None => {}
                    }
                }
                Screen::Shot => {
                    if self.shot.stop_done(now) {
                        self.events.push(UiEvent::HoldStop);
                    }
                    self.shot.update(now);
                }
                Screen::Clean => {
                    if self.clean.update(now) && self.current == Screen::Clean {
                        self.events.push(UiEvent::HoldStop);
                    }
                }
                Screen::CleanDone => {
                    if let Some(e) = self.clean_done.update(now) {
                        if self.current == Screen::CleanDone {
                            self.events.push(e);
                        }
                    }
                }
                Screen::Flush => self.flush.update(now),
                Screen::Done => {
                    if self.done.update(now) {
                        self.events.push(UiEvent::CountdownFinished);
                    }
                }
                Screen::Black => {}
            }
        }
    }

    /// Switch the colour theme: at once before anything shows, with a short
    /// dip of the panel on the ready screen, at the next wake otherwise.
    fn set_theme(&mut self, now: u32, t: Theme) {
        if t == theme::color::theme() && self.dip.is_none() {
            self.pending_theme = None;
            return;
        }
        match self.current {
            Screen::Black => self.rebuild(now, t),
            Screen::Ready => self.dip = Some((now, t, false)),
            _ => self.pending_theme = Some(t),
        }
    }

    fn update_dip(&mut self, now: u32) {
        let Some((start, t, rebuilt)) = self.dip else { return };
        let level = f32::from(pull_core::ui::panel_level(self.brightness));
        let dt = now.saturating_sub(start);
        let f = if dt < DIP_DOWN_MS {
            1.0 - Ease::Out.apply(dt as f32 / DIP_DOWN_MS as f32)
        } else {
            if !rebuilt {
                self.rebuild(now, t);
                self.dip = Some((start, t, true));
            }
            Ease::Out.apply(((dt - DIP_DOWN_MS) as f32 / DIP_UP_MS as f32).min(1.0))
        };
        self.backlight = Some((level * f).round() as u8);
        if dt >= DIP_DOWN_MS + DIP_UP_MS {
            self.dip = None;
            self.backlight = Some(level as u8);
        }
    }

    /// Build every screen again in theme `t` and restore what was showing
    /// (the ready screen with the system center open, or nothing yet).
    fn rebuild(&mut self, now: u32, t: Theme) {
        let current = self.current;
        let sheet_open = self.system.is_open();
        // The theme is set on the Settings page: come back to it there.
        let page = self.system.page();
        let t0 = std::time::Instant::now();
        lvx::clear_screen();
        theme::color::set_theme(t);
        let mut fresh = Ui::new(self.renderer);
        let built = t0.elapsed();
        fresh.backlight = self.backlight.take();
        fresh.brightness = self.brightness;
        fresh.system.set_brightness(self.brightness.max(pull_core::ui::BRIGHTNESS_MIN));
        fresh.system.set_theme_mode(self.system.theme_mode());
        fresh.system.set_volume(self.system.volume(), self.system.muted());
        fresh.system.set_auto_off(self.system.auto_off());
        fresh.system.set_idle_sleep(self.system.idle_sleep());
        fresh.system.set_compare(self.system.compare());
        fresh.system.set_curve(self.system.curve());
        fresh.system.set_care(self.system.care());
        fresh.events = core::mem::take(&mut self.events);
        fresh.pos = self.pos;
        fresh.dip = self.dip;
        if let Some(info) = self.last_info.take() {
            fresh.system.set_info(&info);
            fresh.last_info = Some(info);
        }
        if let Some(h) = self.last_hotspot.take() {
            fresh.system.set_hotspot(now, Some(h.clone()));
            fresh.last_hotspot = Some(h);
        }
        fresh.last_ready = self.last_ready.take();
        let (view, line) = self.last_machine;
        fresh.system.set_machine(view);
        fresh.ready.set_machine(now, line);
        fresh.last_machine = (view, line);
        if current == Screen::Ready {
            if let Some((bean, pos, problems)) = fresh.last_ready.clone() {
                fresh.ready.show(now, bean, pos, problems);
            }
            fresh.ready.set_manual(now, self.ready.manual());
            fresh.ready.set_hold(now, self.ready.hold());
            fresh.switch(now, Screen::Ready, true);
            if sheet_open {
                fresh.system.open_on(now, page);
            }
        }
        if self.power.is_up() {
            fresh.power.show(now, true);
        }
        // The old screens' widgets are gone; dropping them now frees their buffers.
        let t1 = std::time::Instant::now();
        *self = fresh;
        log::info!("theme: rebuilt in {} ms (new screens {} ms, old ones freed in {} ms)", t0.elapsed().as_millis(), built.as_millis(), t1.elapsed().as_millis());
    }

    pub fn take_events(&mut self) -> Vec<UiEvent> {
        core::mem::take(&mut self.events)
    }

    /// A new panel brightness (0x51 value) to apply, if it changed.
    pub fn take_backlight(&mut self) -> Option<u8> {
        self.backlight.take()
    }
}

/// The UI thread's loop on the device: commands in, events out, touch in,
/// LVGL ticks. `now` returns milliseconds (the clock LVGL's tick uses).
/// `backlight` sets the panel brightness (0x51 value), on this thread so it
/// never interleaves with a flush.
/// How much the screen behind the system center shrinks when the sheet is
/// fully open (the prototype: 0.06, to 0.94).
const BEHIND_SHRINK: f32 = 0.0;

/// The UI loop's frame period (LVGL's refresh period, `LV_DEF_REFR_PERIOD`).
const FRAME_MS: u32 = 16;

/// Bench: log the next this many frames that take 25 ms or more (where the
/// time goes); console `uislow N`.
pub static SLOW_LOG: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// Bench (awake current): a longer frame period than LVGL asks for; 0 = off.
pub static MIN_FRAME_MS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// The slowest UI loop step since start (µs): touch, update and LVGL's
/// render of one frame. For the bench soak test.
pub static SLOWEST_STEP_US: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
/// UI loop steps since start that took [`SLOW_STEP_US`] or longer (under
/// 30 frames/s; a theme rebuild is one).
pub static SLOW_STEPS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
pub const SLOW_STEP_US: u32 = 33_000;
/// Where those slow steps happened: the screen showing, or the system center
/// over it (the last entry). For the bench soak test.
pub const SLOW_PLACES: [&str; 9] = ["black", "wake", "ready", "shot", "flush", "done", "clean", "clean done", "system center"];
pub static SLOW_BY_PLACE: [std::sync::atomic::AtomicU32; 9] = [const { std::sync::atomic::AtomicU32::new(0) }; 9];
/// A step this long is a visible freeze: always logged, with where it went.
const VERY_SLOW_STEP_US: u32 = 250_000;

pub fn run(
    mut ui: Box<Ui>,
    rx: Receiver<UiCommand>,
    tx: Sender<UiEvent>,
    now: impl Fn() -> u32,
    mut touch: impl FnMut() -> Option<(i32, i32)>,
    mut backlight: impl FnMut(u8),
) {
    let mut first = true;
    loop {
        let t0 = std::time::Instant::now();
        loop {
            match rx.try_recv() {
                Ok(cmd) => ui.handle(now(), cmd),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => return,
            }
        }
        ui.touch(now(), touch());
        ui.update(now());
        let t1 = std::time::Instant::now();
        if let Some(level) = ui.take_backlight() {
            backlight(level);
        }
        for e in ui.take_events() {
            if tx.send(e).is_err() {
                return;
            }
        }
        let next = lv_timer_handler();
        if std::mem::take(&mut first) {
            // How soon the screen shows after a wake (every wake is a boot):
            // the log line's own time stamp.
            log::info!("UI: first frame drawn");
        }
        platform::UPDATE_US.fetch_add((t1 - t0).as_micros() as u32, std::sync::atomic::Ordering::Relaxed);
        platform::HANDLER_US.fetch_add(t1.elapsed().as_micros() as u32, std::sync::atomic::Ordering::Relaxed);
        let total = t0.elapsed().as_micros() as u32;
        SLOWEST_STEP_US.fetch_max(total, std::sync::atomic::Ordering::Relaxed);
        if total >= SLOW_STEP_US {
            SLOW_STEPS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            SLOW_BY_PLACE[ui.place(now())].fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
        if total >= VERY_SLOW_STEP_US {
            log::info!("UI step took {} ms (update {} ms, LVGL {} ms)", total / 1000, (t1 - t0).as_millis(), t1.elapsed().as_millis());
        }
        if total >= 25_000 && SLOW_LOG.load(std::sync::atomic::Ordering::Relaxed) > 0 {
            SLOW_LOG.fetch_sub(1, std::sync::atomic::Ordering::Relaxed);
            let (px, flush_us) = platform::frame_area();
            log::info!("UI slow frame: {} ms (update {} ms, LVGL {} ms, {} px, flush {} ms)", total / 1000, (t1 - t0).as_millis(), t1.elapsed().as_millis(), px, flush_us / 1000);
        }
        // One loop per 16 ms frame: sleep only what is left of it (LVGL may
        // ask for less). At least 1 ms, so lower-priority tasks get the CPU.
        let wait = match next {
            NextTimerPeriod::Ready => 0,
            NextTimerPeriod::AfterMs(ms) => ms.get().min(FRAME_MS),
            NextTimerPeriod::Never => FRAME_MS,
        }
        .max(MIN_FRAME_MS.load(std::sync::atomic::Ordering::Relaxed));
        let spent = t0.elapsed().as_millis() as u32;
        std::thread::sleep(Duration::from_millis(wait.saturating_sub(spent).max(1).into()));
    }
}
