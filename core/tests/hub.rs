//! Hub scenarios, driven like the firmware drives it: reed pulses through the
//! real detector, ticks every 10 ms, BLE and UI events at given times.

use pull_core::beans::{Bean, PhonePick};
use pull_core::hub::{Action, Hub, HubConfig, Input, Links, StopperStatus, WakeCause};
use pull_core::queue::{ShotSource, StoppedBy};
use pull_core::reed::{Ms, ReedConfig, ReedDetector};
use pull_core::ui::{BottomLine, Direction, SaveState, ShotMode, ShotPhase, UiCommand, UiEvent};

const DAY: i64 = 86_400;
const NOW_UNIX: i64 = 20_000 * DAY + 8 * 3600;

struct Sim {
    hub: Hub,
    reed: ReedDetector,
    t: Ms,
    log: Vec<(Ms, Action)>,
}

impl Sim {
    fn new() -> Sim {
        Sim { hub: Hub::new(HubConfig::default(), [7; 8]), reed: ReedDetector::new(ReedConfig::default()), t: 0, log: Vec::new() }
    }

    fn send(&mut self, input: Input) -> Vec<Action> {
        let out = self.hub.handle(self.t, input);
        self.log.extend(out.iter().cloned().map(|a| (self.t, a)));
        out
    }

    /// Advance to `until`, ticking every 10 ms; `pulses` = 100 Hz reed pulses while true.
    fn run(&mut self, until: Ms, pulses: bool) {
        while self.t < until {
            self.t += 10;
            let ev = if pulses { self.reed.pulse(self.t) } else { self.reed.poll(self.t) };
            if let Some(e) = ev {
                self.send(Input::Valve(e));
            }
            self.send(Input::Tick);
        }
    }

    /// UI commands without the system center refreshes and the "hold to
    /// start" flag that follow many changes.
    fn screen_ui(&self) -> Vec<UiCommand> {
        self.ui().into_iter().filter(|c| !matches!(c, UiCommand::SystemInfo(_) | UiCommand::HoldToStart(_))).collect()
    }

    fn ui(&self) -> Vec<UiCommand> {
        self.log.iter().filter_map(|(_, a)| if let Action::Ui(c) = a { Some(c.clone()) } else { None }).collect()
    }

    fn actions(&self) -> Vec<Action> {
        self.log.iter().map(|(_, a)| a.clone()).filter(|a| !matches!(a, Action::Ui(_))).collect()
    }

    /// The done countdown runs out (back to ready), then the ready screen's
    /// idle timeout puts the hub to sleep with the sleep animation.
    fn done_then_sleep(&mut self) {
        self.send(Input::Ui(UiEvent::CountdownFinished));
        let t = self.t;
        self.run(t + 60_010, false);
        self.send(Input::Ui(UiEvent::SleepFinished));
    }

    fn clear(&mut self) {
        self.log.clear();
    }

    /// Boot by touch with everything connected and the prototype's beans.
    fn ready() -> Sim {
        let mut s = Sim::new();
        s.send(Input::WallClock { unix: NOW_UNIX, tz_offset_s: 0 });
        s.send(Input::Links(Links { stopper: true, scale: true, server: true }));
        s.send(Input::Beans { beans: beans(), pick: Some(PhonePick { bean_id: "gatomboya".into(), at: NOW_UNIX - 600 }) });
        s.send(Input::Boot { cause: WakeCause::Touch, battery_percent: Some(64), updated_to: None });
        s.run(2_800, false);
        s.send(Input::Ui(UiEvent::WakeFinished));
        s
    }
}

fn bean(id: &str, name: &str, g: u16, added_days: i64, pulled_days: Option<i64>) -> Bean {
    Bean {
        id: id.into(),
        name: name.into(),
        origin: "Origin".into(),
        target_g: g,
        added_at: NOW_UNIX - added_days * DAY,
        last_pulled_at: pulled_days.map(|d| NOW_UNIX - d * DAY),
        last_shot_ds: None,
        roast_date: None,
        rest_days: None,
    }
}

/// `b` roasted on `date` with a rest window of `rest` days.
fn roasted(b: Bean, date: &str, rest: [i64; 2]) -> Bean {
    Bean { roast_date: Some(date.into()), rest_days: Some(rest), ..b }
}

/// The prototype's bags on day 20000 (2024-10-04), left to right: two new
/// bags (Hartume ready, Paraíso in 2 days), then the opened ones by how long
/// they have been ready (Kigeyo has no roast date).
fn beans() -> Vec<Bean> {
    vec![
        roasted(bean("paraiso", "Finca El Paraíso", 38, 2, None), "2024-09-22", [14, 28]),
        roasted(bean("hartume", "Hartume", 40, 1, None), "2024-09-20", [7, 21]),
        roasted(bean("gatomboya", "Gatomboya", 36, 20, Some(5)), "2024-09-04", [10, 30]),
        roasted(bean("santa", "Santa Bárbara", 34, 25, Some(1)), "2024-09-14", [10, 30]),
        bean("kigeyo", "Kigeyo", 38, 30, Some(3)),
    ]
}

#[test]
fn wake_shows_ready_with_the_phone_pick_and_sets_the_goal() {
    let s = Sim::ready();
    let ui = s.screen_ui();
    assert!(ui.contains(&UiCommand::Wake { line: None }));
    match ui.last().unwrap() {
        UiCommand::Ready { bean, pos, problems } => {
            assert_eq!(bean.name, "Gatomboya");
            assert_eq!(bean.tag, "PICKED");
            assert_eq!((pos.index, pos.count, pos.anchor), (2, 5, 2));
            assert!(problems.auto_stop());
        }
        other => panic!("{other:?}"),
    }
    assert!(s.actions().contains(&Action::SetStopperGoal(36)));
}

fn ready_name(s: &Sim) -> String {
    match s.screen_ui().last() {
        Some(UiCommand::Ready { bean, .. } | UiCommand::ShowBean { bean, .. }) => bean.name.clone(),
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_new_pick_moves_the_ready_screen_to_it() {
    // Picked on the web while the hub is awake: no reboot needed.
    let mut s = Sim::ready();
    s.clear();
    s.send(Input::Beans { beans: beans(), pick: Some(PhonePick { bean_id: "hartume".into(), at: NOW_UNIX - 60 }) });
    assert_eq!(ready_name(&s), "Hartume");
    match s.screen_ui().last() {
        Some(UiCommand::Ready { bean, pos, .. }) => {
            assert_eq!(bean.tag, "PICKED");
            assert_eq!(pos.index, pos.anchor);
        }
        other => panic!("{other:?}"),
    }
    assert!(s.actions().contains(&Action::SetStopperGoal(40)));
}

#[test]
fn the_same_pick_again_keeps_the_swiped_card() {
    let mut s = Sim::ready();
    s.send(Input::Ui(UiEvent::SwipeLeft));
    let swiped = ready_name(&s);
    assert_ne!(swiped, "Gatomboya");
    s.send(Input::Beans { beans: beans(), pick: Some(PhonePick { bean_id: "gatomboya".into(), at: NOW_UNIX - 600 }) });
    assert_eq!(ready_name(&s), swiped);
}

#[test]
fn the_wall_clock_reorders_by_ready_day_and_keeps_the_bag() {
    // Awake before the clock is known: only the ties order (roast date).
    let mut s = Sim::new();
    s.send(Input::Links(Links { stopper: true, scale: true, server: true }));
    let mut b = beans();
    b[0].rest_days = Some([1, 28]); // Paraíso ready 11 days ago, so readier than Hartume
    s.send(Input::Beans { beans: b, pick: Some(PhonePick { bean_id: "paraiso".into(), at: NOW_UNIX - 600 }) });
    s.send(Input::Boot { cause: WakeCause::Touch, battery_percent: Some(64), updated_to: None });
    s.run(2_800, false);
    s.send(Input::Ui(UiEvent::WakeFinished));
    let pos = |s: &Sim| match s.screen_ui().last() {
        Some(UiCommand::Ready { bean, pos, .. }) => (bean.name.clone(), pos.index, pos.anchor),
        other => panic!("{other:?}"),
    };
    // Hartume (roasted 09-20) is older than Paraíso (09-22): nearer the middle.
    assert_eq!(pos(&s), ("Finca El Paraíso".into(), 0, 0));
    s.send(Input::WallClock { unix: NOW_UNIX, tz_offset_s: 0 });
    assert_eq!(pos(&s), ("Finca El Paraíso".into(), 1, 1));
}

#[test]
fn a_pick_older_than_the_last_shot_does_not_move_the_screen() {
    // Santa Bárbara was pulled a day ago; a pick from before that lost.
    let mut s = Sim::ready();
    s.send(Input::Ui(UiEvent::SwipeLeft));
    let swiped = ready_name(&s);
    s.send(Input::Beans { beans: beans(), pick: Some(PhonePick { bean_id: "hartume".into(), at: NOW_UNIX - 2 * DAY }) });
    assert_eq!(ready_name(&s), swiped);
}

#[test]
fn links_that_have_not_reported_yet_are_not_problems_during_the_grace_period() {
    // A wake with nothing known: Wi-Fi and the first request take seconds.
    let mut s = Sim::new();
    s.send(Input::Boot { cause: WakeCause::Touch, battery_percent: None, updated_to: None });
    s.run(2_800, false);
    s.send(Input::Ui(UiEvent::WakeFinished));
    match s.screen_ui().last().unwrap() {
        UiCommand::Ready { problems, .. } => assert_eq!(*problems, Default::default(), "nothing known yet: no problems"),
        other => panic!("{other:?}"),
    }
    s.run(8_000, false);
    s.send(Input::Server(true));
    s.clear();
    // The ShotStopper never answered: missing once the grace period is over.
    s.run(14_900, false);
    assert!(!s.screen_ui().iter().any(|c| matches!(c, UiCommand::Problems(_))));
    s.run(15_100, false);
    match s.screen_ui().last() {
        Some(UiCommand::Problems(p)) => assert!(p.stopper_missing && p.scale_missing && !p.server_offline, "{p:?}"),
        other => panic!("{other:?}"),
    }
}

#[test]
fn the_boot_button_sleeps_from_the_ready_screen_only() {
    let mut s = Sim::ready();
    s.clear();
    s.send(Input::SleepButton);
    assert!(s.screen_ui().iter().any(|c| matches!(c, UiCommand::Sleep { .. })));
    s.send(Input::Ui(UiEvent::SleepFinished));
    assert!(s.actions().contains(&Action::DeepSleep));

    // Not during a shot.
    let mut s = Sim::ready();
    let t = s.t;
    s.run(t + 1_000, true);
    s.clear();
    s.send(Input::SleepButton);
    assert!(!s.screen_ui().iter().any(|c| matches!(c, UiCommand::Sleep { .. })));
}

#[test]
fn stay_awake_keeps_the_ready_screen_up() {
    let mut s = Sim::ready();
    s.send(Input::StayAwake(true));
    s.clear();
    s.run(130_000, false);
    assert!(!s.screen_ui().iter().any(|c| matches!(c, UiCommand::Sleep { .. })));
    s.send(Input::StayAwake(false));
    s.run(200_000, false);
    assert!(s.screen_ui().iter().any(|c| matches!(c, UiCommand::Sleep { .. })));
}

#[test]
fn touches_and_link_changes_restart_the_idle_timeout() {
    let mut s = Sim::ready();
    let t0 = s.t;
    s.run(t0 + 50_000, false);
    s.send(Input::Ui(UiEvent::Touched));
    s.run(t0 + 100_000, false);
    s.send(Input::StopperLink { connected: false, scale: false });
    s.clear();
    s.run(t0 + 155_000, false);
    assert!(!s.screen_ui().iter().any(|c| matches!(c, UiCommand::Sleep { .. })), "60 s after the last change");
    s.run(t0 + 161_000, false);
    assert!(s.screen_ui().iter().any(|c| matches!(c, UiCommand::Sleep { .. })));
}

#[test]
fn the_automatic_sleep_setting_sets_the_idle_timeout_or_never() {
    let mut s = Sim::ready();
    let t0 = s.t;
    s.send(Input::Ui(UiEvent::IdleSleepSet(30)));
    s.clear();
    s.run(t0 + 29_000, false);
    assert!(!s.screen_ui().iter().any(|c| matches!(c, UiCommand::Sleep { .. })), "before 30 s");
    s.run(t0 + 31_000, false);
    assert!(s.screen_ui().iter().any(|c| matches!(c, UiCommand::Sleep { .. })), "after 30 s");

    let mut s = Sim::ready();
    s.send(Input::IdleSleep(0));
    s.clear();
    s.run(s.t + 3_600_000, false);
    assert!(!s.screen_ui().iter().any(|c| matches!(c, UiCommand::Sleep { .. })), "never");
}

#[test]
fn a_link_reporting_a_failure_shows_at_once() {
    let mut s = Sim::new();
    s.send(Input::Boot { cause: WakeCause::Touch, battery_percent: None, updated_to: None });
    s.run(1_000, false);
    s.send(Input::Server(false));
    assert!(matches!(s.screen_ui().last(), Some(UiCommand::Problems(p)) if p.server_offline && !p.stopper_missing));
}

#[test]
fn warm_shot_latches_saves_and_sleeps_after_the_countdown() {
    let mut s = Sim::ready();
    s.clear();
    // 28 s shot; the ShotStopper latches at 3.0 s and stops it at the end.
    let start = s.t;
    s.run(start + 3_000, true);
    s.send(Input::Stopper(StopperStatus::Latched));
    s.run(start + 28_000, true);
    s.send(Input::StopperYield(Some(362)));
    s.send(Input::Stopper(StopperStatus::Completed));
    s.run(start + 28_200, false);

    let ui = s.ui();
    assert_eq!(ui[0], UiCommand::ShotStart { mode: ShotMode::Warm, target_g: 36 });
    // The clock counts in tenths, once per change, starting at 0.0.
    let clocks: Vec<u32> = ui.iter().filter_map(|c| if let UiCommand::ShotClock { tenths } = c { Some(*tenths) } else { None }).collect();
    assert_eq!(clocks.first(), Some(&0));
    assert!(clocks.windows(2).all(|w| w[1] == w[0] + 1), "clock skips or repeats");
    assert!(ui.contains(&UiCommand::ShotPhase(ShotPhase::Latched)));
    let done = ui.iter().find_map(|c| if let UiCommand::Done { tenths, yield_dg, bean_name, saved, .. } = c { Some((*tenths, *yield_dg, bean_name.clone(), *saved)) } else { None });
    assert_eq!(done, Some((279, Some(362), "Gatomboya".into(), SaveState::Server)));

    let actions = s.actions();
    let latch = actions.iter().find_map(|a| if let Action::StoreLatchMs(ms) = a { Some(*ms) } else { None }).unwrap();
    assert!((2_990..=3_010).contains(&latch), "latch {latch}");
    let saved = actions.iter().find_map(|a| if let Action::SaveShot(r) = a { Some(r.clone()) } else { None }).unwrap();
    assert_eq!(saved.duration_ds, 279);
    assert_eq!(saved.bean_id.as_deref(), Some("gatomboya"));
    assert_eq!(saved.stopped_by, StoppedBy::Stopper);
    assert_eq!((saved.source, saved.stopped_by.ended()), (Some(ShotSource::Paddle), "auto"));
    assert_eq!(saved.yield_dg, Some(362));
    assert_eq!(saved.started_at, Some(NOW_UNIX + 2));
    assert_eq!(saved.id.as_str().len(), 15);

    // The countdown goes back to ready; sleep comes from there, animated.
    s.clear();
    s.send(Input::Ui(UiEvent::CountdownFinished));
    assert!(matches!(s.screen_ui().as_slice(), [UiCommand::Ready { .. }, ..]));
    assert!(!s.actions().contains(&Action::DeepSleep));
    s.clear();
    let t = s.t;
    s.run(t + 60_010, false);
    assert_eq!(s.ui(), vec![UiCommand::Sleep { line: None }]);
    s.send(Input::Ui(UiEvent::SleepFinished));
    assert_eq!(s.actions(), vec![Action::DeepSleep]);
}

#[test]
fn a_flush_is_not_logged_and_returns_to_ready() {
    let mut s = Sim::ready();
    s.clear();
    let start = s.t;
    s.run(start + 4_000, true);
    s.run(start + 4_100, false);
    assert!(s.ui().contains(&UiCommand::Flush));
    assert!(!s.actions().iter().any(|a| matches!(a, Action::SaveShot(_))));
    s.run(start + 4_100 + 1_600, false);
    assert!(matches!(s.screen_ui().last(), Some(UiCommand::Ready { .. })));
}

#[test]
fn no_scale_means_timing_only_and_a_paddle_stop() {
    let mut s = Sim::ready();
    s.send(Input::Links(Links { stopper: true, scale: false, server: true }));
    assert!(matches!(s.screen_ui().last(), Some(UiCommand::Problems(p)) if p.scale_missing));
    s.clear();
    let start = s.t;
    s.run(start + 25_000, true);
    s.run(start + 25_100, false);
    assert_eq!(s.ui()[0], UiCommand::ShotStart { mode: ShotMode::TimingOnly, target_g: 36 });
    let saved = s.actions().into_iter().find_map(|a| if let Action::SaveShot(r) = a { Some(r) } else { None }).unwrap();
    assert_eq!(saved.stopped_by, StoppedBy::Paddle);
    assert_eq!((saved.source, saved.stopped_by.ended()), (Some(ShotSource::Paddle), "manual"));
}

#[test]
fn bluetooth_lost_mid_shot_swings_after_the_stored_latch_time() {
    let mut s = Sim::ready();
    s.send(Input::LatchMs(2_600));
    s.clear();
    let start = s.t;
    s.run(start + 1_000, true);
    s.send(Input::Links(Links { stopper: false, scale: false, server: true }));
    s.run(start + 2_590, true);
    assert!(!s.ui().contains(&UiCommand::ShotPhase(ShotPhase::Latched)));
    s.run(start + 2_620, true);
    assert!(s.ui().contains(&UiCommand::ShotPhase(ShotPhase::Latched)));
    // A fallback latch is not a measurement.
    assert!(!s.actions().iter().any(|a| matches!(a, Action::StoreLatchMs(_))));
}

#[test]
fn server_offline_saves_on_the_hub() {
    let mut s = Sim::ready();
    s.send(Input::Links(Links { stopper: true, scale: true, server: false }));
    s.clear();
    let start = s.t;
    s.run(start + 20_000, true);
    s.run(start + 20_100, false);
    assert!(s.ui().iter().any(|c| matches!(c, UiCommand::Done { saved: SaveState::HubOnly, .. })));
    assert!(s.actions().iter().any(|a| matches!(a, Action::SaveShot(_))));
}

#[test]
fn swiping_moves_the_bean_and_the_goal() {
    let mut s = Sim::ready();
    s.clear();
    s.send(Input::Ui(UiEvent::SwipeLeft));
    let ui = s.ui();
    match &ui[0] {
        UiCommand::ShowBean { bean, pos, dir } => {
            assert_eq!(bean.name, "Santa Bárbara");
            assert_eq!(bean.tag, "PULLED YESTERDAY");
            assert_eq!(pos.index, 3);
            assert_eq!(*dir, Direction::Next);
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(s.actions(), vec![Action::SetStopperGoal(34)]);
    // At the right end nothing happens (the view rubber-bands).
    s.send(Input::Ui(UiEvent::SwipeLeft));
    s.clear();
    s.send(Input::Ui(UiEvent::SwipeLeft));
    assert!(s.log.is_empty());
    // The shot uses the bean on screen.
    let start = s.t;
    s.run(start + 20_000, true);
    s.run(start + 20_100, false);
    assert_eq!(s.ui()[0], UiCommand::ShotStart { mode: ShotMode::Warm, target_g: 38 });
}

#[test]
fn swipe_on_done_corrects_the_shot() {
    let mut s = Sim::ready();
    let start = s.t;
    s.run(start + 20_000, true);
    s.run(start + 20_100, false);
    let id = s.actions().into_iter().find_map(|a| if let Action::SaveShot(r) = a { Some(r.id) } else { None }).unwrap();
    s.clear();
    s.send(Input::Ui(UiEvent::SwipeRight));
    assert!(matches!(&s.ui()[0], UiCommand::ShowBean { bean, .. } if bean.name == "Hartume"));
    assert_eq!(s.actions(), vec![Action::SetShotBean { id, bean_id: Some("hartume".into()) }]);
}

#[test]
fn the_pulled_bean_becomes_the_default() {
    let mut s = Sim::ready();
    s.send(Input::Ui(UiEvent::SwipeLeft)); // Santa Bárbara
    s.send(Input::Ui(UiEvent::SwipeLeft)); // Kigeyo
    let start = s.t;
    s.run(start + 20_000, true);
    s.run(start + 20_100, false);
    s.done_then_sleep();
    // Next wake: Kigeyo is in the centre, the old phone pick is older than the pull.
    s.clear();
    s.t += 60_000;
    s.send(Input::Boot { cause: WakeCause::Touch, battery_percent: Some(60), updated_to: None });
    s.send(Input::Ui(UiEvent::WakeFinished));
    match s.screen_ui().last().unwrap() {
        UiCommand::Ready { bean, .. } => {
            assert_eq!(bean.name, "Kigeyo");
            assert_eq!(bean.tag, "PULLED TODAY");
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn reed_beats_everything_but_off() {
    // During the wake animation: cold start.
    let mut s = Sim::new();
    s.send(Input::Links(Links { stopper: true, scale: true, server: true }));
    s.send(Input::Boot { cause: WakeCause::Touch, battery_percent: None, updated_to: None });
    s.clear();
    s.run(500, true);
    assert_eq!(s.ui()[0], UiCommand::ShotStart { mode: ShotMode::Cold, target_g: 36 });

    // During the sleep animation and with the system center open: warm start.
    let mut s = Sim::ready();
    s.send(Input::Ui(UiEvent::SystemCenterOpened));
    s.send(Input::Ui(UiEvent::TileTapped(pull_core::ui::Tile::Setup)));
    s.clear();
    let start = s.t;
    s.run(start + 200, true);
    assert_eq!(s.actions(), vec![Action::StopHotspot]);
    // The Setup page closes, then the shot clock starts.
    assert_eq!(s.ui()[0], UiCommand::Hotspot(None));
    assert!(matches!(s.ui()[1], UiCommand::ShotStart { mode: ShotMode::Warm, .. }));

    // Off (after a PWR long press) ignores the reed switch.
    let mut s = Sim::ready();
    s.send(Input::PowerLongPress);
    s.send(Input::Ui(UiEvent::PowerOffConfirmed));
    assert!(s.ui().contains(&UiCommand::Sleep { line: Some(BottomLine::PoweringOff) }));
    s.send(Input::Ui(UiEvent::SleepFinished));
    assert!(s.actions().contains(&Action::PowerOff));
    s.clear();
    let start = s.t;
    s.run(start + 2_000, true);
    assert!(s.ui().is_empty());
}

mod power_off {
    use super::*;

    #[test]
    fn a_long_press_asks_first_then_slides_off() {
        let mut s = Sim::ready();
        s.clear();
        s.send(Input::PowerLongPress);
        assert_eq!(s.ui(), vec![UiCommand::PowerConfirm(true)]);
        assert!(s.actions().is_empty());
        s.clear();
        s.send(Input::Ui(UiEvent::PowerOffConfirmed));
        assert_eq!(s.ui(), vec![UiCommand::PowerConfirm(false), UiCommand::Sleep { line: Some(BottomLine::PoweringOff) }]);
        s.clear();
        s.send(Input::Ui(UiEvent::SleepFinished));
        assert!(s.actions().contains(&Action::PowerOff));
    }

    #[test]
    fn cancel_a_short_press_or_ten_quiet_seconds_take_it_away() {
        let gone = |s: &Sim| s.ui() == vec![UiCommand::PowerConfirm(false)] && s.actions().is_empty();
        let mut s = Sim::ready();
        s.send(Input::PowerLongPress);
        s.clear();
        s.send(Input::Ui(UiEvent::PowerOffCancelled));
        assert!(gone(&s));
        // A short press (PWR or BOOT) cancels instead of sleeping.
        s.send(Input::PowerLongPress);
        s.clear();
        s.send(Input::SleepButton);
        assert!(gone(&s));
        // Untouched.
        s.send(Input::PowerLongPress);
        s.clear();
        let t = s.t;
        s.run(t + 9_000, false);
        assert!(s.ui().is_empty());
        s.run(t + 10_010, false);
        assert!(gone(&s));
    }

    #[test]
    fn ignored_during_a_shot_and_a_shot_takes_it_away() {
        let mut s = Sim::ready();
        let t = s.t;
        s.run(t + 1_000, true); // shot running
        s.clear();
        s.send(Input::PowerLongPress);
        assert!(s.ui().iter().all(|c| !matches!(c, UiCommand::PowerConfirm(_) | UiCommand::Sleep { .. })));
        // Asked on the ready screen, then the paddle: the shot wins.
        let mut s = Sim::ready();
        s.send(Input::PowerLongPress);
        s.clear();
        let t = s.t;
        s.run(t + 200, true);
        assert!(s.ui().contains(&UiCommand::PowerConfirm(false)));
        assert!(s.ui().iter().any(|c| matches!(c, UiCommand::ShotStart { .. })));
    }
}

#[test]
fn the_done_screen_gets_the_bags_previous_shot_time() {
    let prev = |s: &Sim| s.ui().iter().find_map(|c| if let UiCommand::Done { prev_tenths, .. } = c { Some(*prev_tenths) } else { None });
    let mut s = Sim::ready();
    // From the server: the bag's last shot took 27.7 s.
    let mut b = beans();
    b[2].last_shot_ds = Some(277);
    s.send(Input::Beans { beans: b, pick: Some(PhonePick { bean_id: "gatomboya".into(), at: NOW_UNIX - 600 }) });
    s.clear();
    let start = s.t;
    s.run(start + 20_000, true);
    s.run(start + 20_100, false);
    assert_eq!(prev(&s), Some(Some(277)));
    let first = s.ui().iter().find_map(|c| if let UiCommand::Done { tenths, .. } = c { Some(*tenths) } else { None }).unwrap();
    // Back to ready; the next shot compares with this one, before the server knows it.
    s.send(Input::Ui(UiEvent::CountdownFinished));
    s.clear();
    let start = s.t;
    s.run(start + 22_000, true);
    s.run(start + 22_100, false);
    assert_eq!(prev(&s), Some(Some(first)));
}

#[test]
fn woken_by_the_reed_switch_starts_a_cold_shot_at_once() {
    let mut s = Sim::new();
    s.send(Input::Links(Links { stopper: false, scale: false, server: false }));
    s.reed.assume_open(0);
    s.send(Input::Boot { cause: WakeCause::Reed, battery_percent: Some(50), updated_to: None });
    // No stopper yet: timing only, the clock runs from the wake-up (t = 0).
    assert_eq!(s.ui()[0], UiCommand::ShotStart { mode: ShotMode::TimingOnly, target_g: 36 });
    s.run(15_000, true);
    s.run(15_100, false);
    assert!(s.ui().iter().any(|c| matches!(c, UiCommand::Done { tenths: 150, .. })));
}

#[test]
fn a_paddle_wake_counts_the_boot_time_too() {
    // The hub gets going ~1.3 s after the wake; the shot started at the wake (0).
    let mut s = Sim::new();
    s.send(Input::Links(Links { stopper: false, scale: false, server: false }));
    s.reed.assume_open(0);
    s.run(1_300, true);
    s.send(Input::Boot { cause: WakeCause::Reed, battery_percent: Some(50), updated_to: None });
    s.run(15_000, true);
    s.run(15_100, false);
    assert!(s.ui().iter().any(|c| matches!(c, UiCommand::Done { tenths: 150, .. })), "{:?}", s.ui());
}

#[test]
fn idle_ready_sleeps_with_the_low_battery_line() {
    let mut s = Sim::ready();
    s.send(Input::Battery(12));
    s.clear();
    let t = s.t;
    s.run(t + 59_990, false);
    assert!(s.ui().is_empty());
    s.run(t + 60_010, false);
    assert_eq!(s.ui(), vec![UiCommand::Sleep { line: Some(BottomLine::LowBattery { percent: 12 }) }]);
    s.send(Input::Ui(UiEvent::SleepFinished));
    assert_eq!(s.actions(), vec![Action::DeepSleep]);
}

#[test]
fn system_center_and_hotspot_keep_it_awake_until_the_hotspot_times_out() {
    let mut s = Sim::ready();
    s.send(Input::Ui(UiEvent::SystemCenterOpened));
    s.send(Input::Ui(UiEvent::TileTapped(pull_core::ui::Tile::Setup)));
    assert!(s.actions().contains(&Action::StartHotspot));
    s.send(Input::Hotspot(pull_core::hub::HotspotEvent::Up { ssid: "PULL-setup".into(), password: "k7m2x9qa".into() }));
    s.clear();
    let t = s.t;
    s.run(t + 200_000, false);
    assert!(s.ui().is_empty(), "slept while the system center was open");
    s.send(Input::Ui(UiEvent::SystemCenterClosed));
    s.run(t + 300_010, false);
    assert!(s.actions().contains(&Action::StopHotspot));
}

#[test]
fn wake_line_prefers_low_battery_over_update() {
    let mut s = Sim::new();
    s.send(Input::Boot { cause: WakeCause::Touch, battery_percent: Some(9), updated_to: Some("0.3.2".into()) });
    assert_eq!(s.ui(), vec![UiCommand::Wake { line: Some(BottomLine::LowBattery { percent: 9 }) }]);
    let mut s = Sim::new();
    s.send(Input::Boot { cause: WakeCause::BootButton, battery_percent: Some(80), updated_to: Some("0.3.2".into()) });
    assert_eq!(s.ui(), vec![UiCommand::Wake { line: Some(BottomLine::Updated { version: "0.3.2".into() }) }]);
}

mod manual_shot {
    use super::*;

    fn armed() -> Sim {
        let mut s = Sim::ready();
        s.send(Input::StopperManual { available: true, armed: false });
        s.clear();
        s.send(Input::Ui(UiEvent::TargetTapped));
        assert_eq!(s.actions(), vec![Action::SetStopperManual(true)]);
        assert_eq!(s.ui(), vec![UiCommand::Manual(true)]);
        s.clear();
        s
    }

    #[test]
    fn not_offered_without_ff16() {
        let mut s = Sim::ready();
        s.clear();
        s.send(Input::Ui(UiEvent::TargetTapped));
        assert!(s.actions().is_empty() && s.ui().is_empty());
    }

    #[test]
    fn a_manual_shot_times_like_no_auto_stop_keeps_the_target_and_disarms() {
        let mut s = armed();
        let start = s.t;
        // The ShotStopper does not latch; the paddle goes back at 31 s.
        s.run(start + 31_000, true);
        s.send(Input::StopperYield(Some(388)));
        s.send(Input::Stopper(StopperStatus::Stopped));
        s.run(start + 31_200, false);
        let ui = s.ui();
        assert_eq!(ui[0], UiCommand::ShotStart { mode: ShotMode::TimingOnly, target_g: 36 });
        assert!(!ui.contains(&UiCommand::ShotPhase(ShotPhase::Latched)), "no latch fallback either");
        let saved = s.actions().into_iter().find_map(|a| if let Action::SaveShot(r) = a { Some(r) } else { None }).unwrap();
        assert_eq!(saved.stopped_by, StoppedBy::Paddle);
        assert_eq!(saved.target_g, Some(36));
        assert_eq!(saved.yield_dg, Some(388));
        assert!(s.actions().contains(&Action::SetStopperManual(false)));
        // The next shot is a normal one again.
        s.done_then_sleep();
        s.clear();
        s.send(Input::Boot { cause: WakeCause::Touch, battery_percent: Some(64), updated_to: None });
        s.run(s.t + 2_800, false);
        s.send(Input::Ui(UiEvent::WakeFinished));
        assert!(!s.ui().contains(&UiCommand::Manual(true)));
    }

    #[test]
    fn tap_again_or_sleep_disarms() {
        let mut s = armed();
        s.send(Input::Ui(UiEvent::TargetTapped));
        assert_eq!(s.actions(), vec![Action::SetStopperManual(false)]);
        assert_eq!(s.ui(), vec![UiCommand::Manual(false)]);

        let mut s = armed();
        let t = s.t;
        s.run(t + 5 * 60_000, false); // idle: the sleep animation starts
        assert!(s.actions().contains(&Action::SetStopperManual(false)));
    }

    #[test]
    fn spent_by_the_stopper_updates_the_screen() {
        let mut s = armed();
        s.send(Input::StopperManual { available: true, armed: false });
        assert!(s.actions().is_empty(), "nothing to write back");
        assert_eq!(s.ui(), vec![UiCommand::Manual(false)]);
    }

    #[test]
    fn stays_armed_across_a_new_ready_screen() {
        let mut s = armed();
        s.send(Input::Ui(UiEvent::SwipeLeft));
        s.send(Input::Beans { beans: beans(), pick: None });
        let ui = s.ui();
        if let Some(i) = ui.iter().rposition(|c| matches!(c, UiCommand::Ready { .. })) {
            assert_eq!(ui.get(i + 1), Some(&UiCommand::Manual(true)));
        }
    }
}

mod system_center {
    use super::*;
    use pull_core::hub::{HotspotEvent, SystemStatus};
    use pull_core::ui::{HotspotInfo, InfoCard, InfoRow, Tile};

    fn status() -> SystemStatus {
        SystemStatus {
            firmware: "0.3.1".into(),
            update_ready: Some("0.3.2".into()),
            wifi: Some(("HomeNet".into(), -61)),
            address: Some("192.168.1.47".into()),
            server_host: "pull.local".into(),
            // 05:41 UTC on the same day (NOW_UNIX is 08:00 UTC).
            server_error: Some(("timeout".into(), NOW_UNIX - 8 * 3600 + 5 * 3600 + 41 * 60)),
            queued_shots: 2,
        }
    }

    fn info(s: &Sim) -> pull_core::ui::SystemInfo {
        s.ui().into_iter().rev().find_map(|c| if let UiCommand::SystemInfo(i) = c { Some(i) } else { None }).expect("SystemInfo")
    }

    #[test]
    fn opening_sends_the_info_rows() {
        let mut s = Sim::ready();
        s.send(Input::WallClock { unix: NOW_UNIX, tz_offset_s: 3600 });
        s.send(Input::Status(status()));
        s.send(Input::Server(false));
        s.send(Input::Battery(64));
        s.clear();
        s.send(Input::Ui(UiEvent::SystemCenterOpened));
        let i = info(&s);
        assert_eq!(i.update_ready.as_deref(), Some("0.3.2"));
        assert_eq!((i.battery_percent, i.battery_low), (Some(64), false));
        let row = |l: &str| i.rows.iter().find(|r| r.label == l).cloned().unwrap();
        assert_eq!(row("Firmware").value, "0.3.1, 0.3.2 ready");
        assert_eq!(row("Wi-Fi").value, "HomeNet, \u{2212}61 dBm");
        // 05:41 UTC is 06:41 at UTC+1.
        assert_eq!(row("Server"), InfoRow { card: InfoCard::Network, label: "Server".into(), value: "timeout at 06:41".into(), ok: Some(false) });
        assert_eq!(row("Stopper").ok, Some(true));
        assert_eq!(row("Queued shots").value, "2");
        assert_eq!(row("Address").value, "192.168.1.47");
        // While open, changes are pushed again.
        s.clear();
        s.send(Input::Server(true));
        let i = info(&s);
        assert_eq!(i.rows.iter().find(|r| r.label == "Server").unwrap().value, "pull.local");
    }

    #[test]
    fn charging_shows_in_the_info_and_hides_the_low_battery_warning() {
        use pull_core::ui::Power;
        let mut s = Sim::ready();
        s.send(Input::Battery(10));
        s.send(Input::Ui(UiEvent::SystemCenterOpened));
        assert!(info(&s).battery_low);
        s.clear();
        s.send(Input::Power(Power::Charging));
        let i = info(&s);
        assert_eq!((i.power, i.battery_low), (Power::Charging, false));
        assert_eq!(i.rows.iter().find(|r| r.label == "Battery").unwrap().value, "10%, charging");
    }

    fn installing() -> Option<BottomLine> {
        Some(BottomLine::Installing { version: "0.3.2".into() })
    }

    /// Idle with an update available: the sleep animation holds on its full
    /// drop ("Installing 0.3.2") while the update downloads, then plays on;
    /// the update installs after it and the hub sleeps again.
    #[test]
    fn the_idle_sleep_downloads_behind_the_held_animation_then_installs() {
        let mut s = Sim::ready();
        s.send(Input::Status(status()));
        s.clear();
        let t = s.t;
        s.run(t + 61_000, false);
        assert_eq!(s.ui(), vec![UiCommand::Sleep { line: installing() }, UiCommand::SleepWait(true)]);
        assert_eq!(s.actions(), vec![Action::DownloadUpdate]);
        s.clear();
        s.send(Input::UpdateDownloaded(true));
        assert_eq!(s.ui(), vec![UiCommand::SleepWait(false)]);
        s.send(Input::Ui(UiEvent::SleepFinished));
        assert_eq!(s.actions(), vec![Action::InstallUpdate { wake: false }]);
    }

    #[test]
    fn a_failed_download_still_sleeps() {
        let mut s = Sim::ready();
        s.send(Input::Status(status()));
        let t = s.t;
        s.run(t + 61_000, false);
        s.clear();
        s.send(Input::UpdateDownloaded(false));
        assert_eq!(s.ui(), vec![UiCommand::SleepWait(false)]);
        s.send(Input::Ui(UiEvent::SleepFinished));
        assert_eq!(s.actions(), vec![Action::DeepSleep]);
    }

    #[test]
    fn a_touch_or_boot_during_the_download_stops_it_and_wakes() {
        for wake in [Input::Ui(UiEvent::Touched), Input::SleepButton] {
            let mut s = Sim::ready();
            s.send(Input::Status(status()));
            let t = s.t;
            s.run(t + 61_000, false);
            s.clear();
            s.send(wake);
            assert_eq!(s.actions().first(), Some(&Action::CancelDownload));
            assert!(matches!(s.screen_ui().last(), Some(UiCommand::Ready { .. })));
            // A late answer changes nothing.
            s.clear();
            s.send(Input::UpdateDownloaded(true));
            assert!(s.actions().is_empty() && s.ui().is_empty());
            assert_eq!(s.hub.state_name(), "ready");
        }
    }

    #[test]
    fn a_shot_during_the_download_stops_it() {
        let mut s = Sim::ready();
        s.send(Input::Status(status()));
        let t = s.t;
        s.run(t + 61_000, false);
        s.clear();
        let t = s.t;
        s.run(t + 500, true);
        assert!(s.actions().contains(&Action::CancelDownload));
        assert_eq!(s.hub.state_name(), "shot");
    }

    #[test]
    fn install_now_downloads_then_installs_and_wakes() {
        let mut s = Sim::ready();
        s.send(Input::Status(status()));
        s.send(Input::Ui(UiEvent::SystemCenterOpened));
        s.clear();
        s.send(Input::Ui(UiEvent::InstallUpdateTapped));
        assert_eq!(s.ui(), vec![UiCommand::Sleep { line: installing() }, UiCommand::SleepWait(true)]);
        s.send(Input::UpdateDownloaded(true));
        s.send(Input::Ui(UiEvent::SleepFinished));
        assert_eq!(s.actions(), vec![Action::DownloadUpdate, Action::InstallUpdate { wake: true }]);

        // Failed: back to the ready screen, nothing installed.
        let mut s = Sim::ready();
        s.send(Input::Status(status()));
        s.send(Input::Ui(UiEvent::InstallUpdateTapped));
        s.clear();
        s.send(Input::UpdateDownloaded(false));
        assert!(matches!(s.screen_ui().last(), Some(UiCommand::Ready { .. })));
        assert!(!s.actions().iter().any(|a| matches!(a, Action::InstallUpdate { .. })));
    }

    #[test]
    fn install_now_without_an_update_does_nothing() {
        let mut s = Sim::ready();
        s.send(Input::Ui(UiEvent::SystemCenterOpened));
        s.clear();
        s.send(Input::Ui(UiEvent::InstallUpdateTapped));
        assert!(s.log.is_empty());
    }

    #[test]
    fn hotspot_flow() {
        let mut s = Sim::ready();
        s.send(Input::Ui(UiEvent::SystemCenterOpened));
        s.clear();
        s.send(Input::Ui(UiEvent::TileTapped(Tile::Setup)));
        assert_eq!(s.actions(), vec![Action::StartHotspot]);
        s.t += 1_000;
        s.send(Input::Hotspot(HotspotEvent::Up { ssid: "PULL-setup".into(), password: "k7m2x9qa".into() }));
        let hs = |s: &Sim| s.ui().into_iter().rev().find_map(|c| if let UiCommand::Hotspot(h) = c { Some(h) } else { None }).unwrap();
        assert_eq!(hs(&s), Some(HotspotInfo { ssid: "PULL-setup".into(), password: "k7m2x9qa".into(), phone_connected: false, ends_in_s: 299 }));
        s.send(Input::Hotspot(HotspotEvent::Phone(true)));
        assert!(hs(&s).unwrap().phone_connected);
        s.clear();
        s.send(Input::Hotspot(HotspotEvent::Saved));
        assert_eq!(hs(&s), None);
        assert_eq!(s.actions(), vec![Action::StopHotspot]);
    }

    #[test]
    fn a_hotspot_that_fails_or_never_comes_up_is_given_up() {
        let hs = |s: &Sim| s.ui().into_iter().rev().find_map(|c| if let UiCommand::Hotspot(h) = c { Some(h) } else { None });
        // The firmware says it failed.
        let mut s = Sim::ready();
        s.send(Input::Ui(UiEvent::SystemCenterOpened));
        s.send(Input::Ui(UiEvent::TileTapped(Tile::Setup)));
        s.clear();
        s.send(Input::Hotspot(HotspotEvent::Failed));
        assert_eq!(hs(&s), Some(None));
        assert_eq!(s.actions(), vec![Action::StopHotspot]);
        // No word at all: given up after 20 s, not after the 5 minutes.
        let mut s = Sim::ready();
        s.send(Input::Ui(UiEvent::SystemCenterOpened));
        s.send(Input::Ui(UiEvent::TileTapped(Tile::Setup)));
        s.clear();
        let t = s.t;
        s.run(t + 19_000, false);
        assert!(s.actions().is_empty());
        s.run(t + 20_010, false);
        assert_eq!(s.actions(), vec![Action::StopHotspot]);
        assert_eq!(hs(&s), Some(None));
    }

    #[test]
    fn sync_toast_only_on_the_ready_screen() {
        let mut s = Sim::ready();
        s.clear();
        s.send(Input::Synced(3));
        assert_eq!(s.ui(), vec![UiCommand::SyncToast { count: 3 }]);
        let t = s.t;
        s.run(t + 1_000, true); // shot running
        s.clear();
        s.send(Input::Synced(2));
        assert!(s.ui().is_empty());
    }

    #[test]
    fn brightness_is_shown_and_stored_within_limits() {
        let mut s = Sim::ready();
        s.clear();
        s.send(Input::Brightness(3));
        assert_eq!(s.ui(), vec![UiCommand::Brightness(pull_core::ui::BRIGHTNESS_MIN)]);
        s.clear();
        s.send(Input::Ui(UiEvent::BrightnessSet(60)));
        assert_eq!(s.actions(), vec![Action::StoreBrightness(60)]);
        assert!(s.ui().is_empty(), "the slider already shows it");
    }

    #[test]
    fn theme_mode_fixed_and_auto_by_the_sun() {
        use pull_core::ui::{Theme, ThemeMode};
        // Vienna, 2026-11-21: sunrise about 06:20 UTC, sunset 15:15 UTC.
        let noon = 1_795_219_200 + 8 * 3600; // 08:00 UTC
        let night = noon + 11 * 3600; // 19:00 UTC
        let themes = |s: &Sim| s.ui().into_iter().filter(|c| matches!(c, UiCommand::Theme(_) | UiCommand::ThemeMode(_))).collect::<Vec<_>>();

        let mut s = Sim::ready();
        s.clear();
        s.send(Input::ThemeMode(ThemeMode::Light));
        assert_eq!(themes(&s), vec![UiCommand::ThemeMode(ThemeMode::Light), UiCommand::Theme(Theme::Light)]);
        s.clear();
        s.send(Input::Ui(UiEvent::ThemeModeSet(ThemeMode::Auto)));
        assert!(s.actions().contains(&Action::StoreThemeMode(ThemeMode::Auto)));
        s.send(Input::WallClock { unix: night, tz_offset_s: 3600 });
        assert_eq!(themes(&s), vec![UiCommand::Theme(Theme::Dark)], "after sunset");
        s.clear();
        // Next morning: the regular check switches to light.
        s.send(Input::WallClock { unix: noon + 86_400, tz_offset_s: 3600 });
        assert_eq!(themes(&s), vec![UiCommand::Theme(Theme::Light)]);
        s.clear();
        s.send(Input::Ui(UiEvent::ThemeModeSet(ThemeMode::Light)));
        assert!(themes(&s).is_empty(), "already light");
    }

    #[test]
    fn a_boot_sends_only_the_stored_modes_theme() {
        use pull_core::ui::{Theme, ThemeMode};
        // As the firmware boots: the clock (RTC), the location, then the stored mode.
        // Only that mode's theme goes out: a first "dark" from the default mode
        // would build the screens once more on every wake in light.
        let noon = 1_795_219_200 + 8 * 3600; // Vienna, 08:00 UTC
        let themes = |s: &Sim| s.ui().into_iter().filter(|c| matches!(c, UiCommand::Theme(_))).collect::<Vec<_>>();
        for (mode, want) in [(ThemeMode::Light, Theme::Light), (ThemeMode::Auto, Theme::Light), (ThemeMode::Dark, Theme::Dark)] {
            let mut s = Sim::new();
            s.send(Input::WallClock { unix: noon, tz_offset_s: 3600 });
            s.send(Input::Location { lat: 48.2, lon: 16.37 });
            s.send(Input::ThemeMode(mode));
            assert_eq!(themes(&s), vec![UiCommand::Theme(want)], "{mode:?}");
        }
    }

    #[test]
    fn auto_switches_on_its_own_at_sunset() {
        use pull_core::ui::{Theme, ThemeMode};
        let mut s = Sim::ready();
        let t0 = s.t;
        // 15:10 UTC in Vienna on 2026-11-21, a few minutes before sunset.
        s.send(Input::WallClock { unix: 1_795_219_200 + 15 * 3600 + 600, tz_offset_s: 3600 });
        s.send(Input::ThemeMode(ThemeMode::Auto));
        s.clear();
        s.run(t0 + 20 * 60_000, false);
        let themes: Vec<_> = s.ui().into_iter().filter(|c| matches!(c, UiCommand::Theme(_))).collect();
        assert_eq!(themes, vec![UiCommand::Theme(Theme::Dark)]);
    }
}

mod bag_images {
    use super::*;
    use pull_core::bag::BagImage;
    use std::sync::Arc;

    fn img() -> Arc<BagImage> {
        Arc::new(BagImage { w: 1, h: 1, bgra: vec![0, 0, 0, 255] })
    }

    #[test]
    fn the_selected_beans_image_rides_on_its_card() {
        let mut s = Sim::ready();
        s.clear();
        s.send(Input::BagImage { bean_id: "gatomboya".into(), image: Some(img()) });
        match s.screen_ui().last() {
            Some(UiCommand::Ready { bean, .. }) => assert_eq!(bean.bag, Some(img())),
            other => panic!("{other:?}"),
        }
        // Another bean's image changes nothing on screen until it is selected.
        s.clear();
        s.send(Input::BagImage { bean_id: "santa".into(), image: Some(img()) });
        assert!(s.screen_ui().is_empty());
        s.send(Input::Ui(UiEvent::SwipeLeft));
        match s.screen_ui().last() {
            Some(UiCommand::ShowBean { bean, .. }) => assert_eq!((bean.name.as_str(), bean.bag.is_some()), ("Santa Bárbara", true)),
            other => panic!("{other:?}"),
        }
        // Removed: the card goes back to text only.
        s.clear();
        s.send(Input::BagImage { bean_id: "santa".into(), image: None });
        match s.screen_ui().last() {
            Some(UiCommand::Ready { bean, .. }) => assert_eq!(bean.bag, None),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn images_before_the_beans_are_kept() {
        // At boot the cache delivers images, then the cached state; order must not matter.
        let mut s = Sim::new();
        s.send(Input::BagImage { bean_id: "gatomboya".into(), image: Some(img()) });
        s.send(Input::WallClock { unix: NOW_UNIX, tz_offset_s: 0 });
        s.send(Input::Links(Links { stopper: true, scale: true, server: true }));
        s.send(Input::Beans { beans: beans(), pick: Some(PhonePick { bean_id: "gatomboya".into(), at: NOW_UNIX - 600 }) });
        s.send(Input::Boot { cause: WakeCause::Touch, battery_percent: Some(64), updated_to: None });
        s.run(2_800, false);
        s.send(Input::Ui(UiEvent::WakeFinished));
        match s.screen_ui().last() {
            Some(UiCommand::Ready { bean, .. }) => assert!(bean.bag.is_some()),
            other => panic!("{other:?}"),
        }
    }
}

mod weight_curve {
    use super::*;

    fn curve_of(s: &Sim) -> Option<pull_core::curve::CurveData> {
        s.actions().into_iter().find_map(|a| if let Action::SetShotCurve { curve, .. } = a { Some(curve) } else { None })
    }

    /// A shot with FF1A samples every 100 ms (the first one still the cup).
    fn shot(s: &mut Sim, ms: Ms, lost: &[u16]) {
        let start = s.t;
        s.send(Input::StopperSample { seq: 0, t: 0, w: 3260 });
        let mut seq = 1;
        while s.t < start + ms {
            let t = s.t + 100;
            s.run(t, true);
            if !lost.contains(&seq) {
                s.send(Input::StopperSample { seq, t: seq, w: (seq as i16).saturating_sub(40).max(0) });
            }
            seq += 1;
        }
        let t = s.t + 200;
        s.run(t, false);
    }

    #[test]
    fn the_curve_follows_the_yield_and_counts_what_was_lost() {
        let mut s = Sim::ready();
        s.clear();
        shot(&mut s, 28_000, &[50, 51]);
        let id = s.actions().into_iter().find_map(|a| if let Action::SaveShot(r) = a { Some(r.id) } else { None }).unwrap();
        assert!(curve_of(&s).is_none(), "not before the yield");
        s.send(Input::StopperSample { seq: 281, t: 281, w: 370 }); // the drip
        s.send(Input::StopperYield(Some(372)));
        let a = s.actions();
        let (cid, c) = a.iter().find_map(|a| if let Action::SetShotCurve { id, curve } = a { Some((id.clone(), curve.clone())) } else { None }).unwrap();
        assert_eq!(cid, id);
        assert_eq!(c.samples.first(), Some(&(1, 0)), "the pre-tare sample is dropped");
        assert_eq!(c.total, 281);
        assert_eq!(c.samples.len(), 279);
    }

    #[test]
    fn the_done_screen_gets_the_trendline_unless_off_or_full_of_holes() {
        let curve = |s: &Sim| s.ui().into_iter().find_map(|c| if let UiCommand::Done { curve, .. } = c { Some(curve) } else { None });
        let mut s = Sim::ready();
        s.clear();
        shot(&mut s, 28_000, &[50, 51]);
        let c = curve(&s).expect("a done screen").expect("a trendline");
        assert_eq!(c.weight.len(), pull_core::curve::VIEW_POINTS);
        assert!(*c.weight.last().unwrap() > 200, "the weight at the end");
        // A third of the samples lost: no trendline.
        s.send(Input::Ui(UiEvent::CountdownFinished));
        s.clear();
        let lost: Vec<u16> = (1..300).filter(|q| q % 3 == 0).collect();
        shot(&mut s, 28_000, &lost);
        assert_eq!(curve(&s), Some(None));
        // Off in Settings.
        s.send(Input::Ui(UiEvent::CountdownFinished));
        s.send(Input::Ui(UiEvent::ShowCurveSet(false)));
        s.clear();
        shot(&mut s, 28_000, &[]);
        assert_eq!(curve(&s), Some(None));
    }

    #[test]
    fn a_yield_before_the_save_attaches_at_the_save() {
        let mut s = Sim::ready();
        s.clear();
        let start = s.t;
        s.send(Input::StopperSample { seq: 0, t: 0, w: 0 });
        s.run(start + 20_000, true);
        s.send(Input::StopperSample { seq: 1, t: 1, w: 5 });
        s.send(Input::StopperYield(Some(360)));
        assert!(curve_of(&s).is_none());
        s.run(start + 20_200, false);
        assert_eq!(curve_of(&s).map(|c| c.samples.len()), Some(2));
    }

    #[test]
    fn a_flush_has_no_curve() {
        let mut s = Sim::ready();
        s.clear();
        shot(&mut s, 4_000, &[]);
        s.send(Input::StopperYield(Some(20)));
        assert!(curve_of(&s).is_none());
        // ... and its samples don't end up on the next shot.
        s.clear();
        let t = s.t + 2_000;
        s.run(t, false);
        shot(&mut s, 25_000, &[]);
        s.send(Input::StopperYield(Some(360)));
        assert_eq!(curve_of(&s).map(|c| c.total), Some(250));
    }

    #[test]
    fn a_paddle_flush_after_a_shot_leaves_that_shot_alone() {
        // The ShotStopper sends a curve and a yield for a paddle flush too.
        let mut s = Sim::ready();
        shot(&mut s, 25_000, &[]);
        s.send(Input::StopperYield(Some(360)));
        let t = s.t + 5_000;
        s.run(t, false);
        s.clear();
        shot(&mut s, 3_000, &[]);
        s.send(Input::StopperYield(Some(15)));
        let a = s.actions();
        assert!(curve_of(&s).is_none(), "no curve for the flush");
        assert!(!a.iter().any(|a| matches!(a, Action::SetShotYield { .. })), "the shot keeps its yield: {a:?}");
    }
}

mod micra {
    use super::*;
    use pull_core::micra::{Boiler, LinkState, MicraCmd, MicraStatus};
    use pull_core::ui::MachineLine;

    fn status(on: bool, coffee: f32, water: bool) -> MicraStatus {
        MicraStatus {
            on: Some(on),
            coffee: Some(Boiler { current: coffee, target: 93.0, enabled: true }),
            steam: Some(Boiler { current: 120.0, target: 128.0, enabled: true }),
            water: Some(water),
            standby: None,
        }
    }

    fn lines(s: &Sim) -> Vec<Option<MachineLine>> {
        s.ui().into_iter().filter_map(|c| if let UiCommand::MachineLine(l) = c { Some(l) } else { None }).collect()
    }

    #[test]
    fn heating_then_a_moment_of_ready_then_nothing() {
        let mut s = Sim::ready();
        s.clear();
        s.send(Input::Micra(status(true, 47.0, true)));
        s.run(s.t + 10_000, false);
        s.send(Input::Micra(status(true, 92.0, true)));
        s.run(s.t + 3_000, false);
        s.send(Input::Micra(status(true, 93.0, true)));
        let l = lines(&s);
        assert_eq!(l[0], Some(MachineLine::Heating { current: 47, target: 93 }));
        assert_eq!(*l.last().unwrap(), Some(MachineLine::Ready));
        s.run(s.t + 4_000, false);
        assert_eq!(*lines(&s).last().unwrap(), None);
    }

    #[test]
    fn already_hot_says_nothing_and_standby_says_so() {
        let mut s = Sim::ready();
        s.clear();
        s.send(Input::Micra(status(true, 93.0, true)));
        assert!(lines(&s).is_empty());
        s.send(Input::Micra(status(false, 60.0, true)));
        assert_eq!(lines(&s), vec![Some(MachineLine::Standby { current: Some(60) })]);
        // The standby screen shows the boiler cooling.
        s.send(Input::Micra(status(false, 58.6, true)));
        assert_eq!(*lines(&s).last().unwrap(), Some(MachineLine::Standby { current: Some(59) }));
        // Out of reach: nothing to say any more.
        s.send(Input::MicraLink(LinkState::NotFound));
        assert_eq!(*lines(&s).last().unwrap(), None);
    }

    #[test]
    fn an_empty_tank_is_a_problem() {
        let mut s = Sim::ready();
        s.clear();
        s.send(Input::Micra(status(true, 93.0, false)));
        assert!(s.ui().iter().any(|c| matches!(c, UiCommand::Problems(p) if p.no_water)));
        s.send(Input::Micra(status(true, 93.0, true)));
        assert!(matches!(s.ui().iter().rev().find(|c| matches!(c, UiCommand::Problems(_))), Some(UiCommand::Problems(p)) if !p.no_water));
    }

    #[test]
    fn machine_page_commands_go_out_and_show_at_once() {
        let mut s = Sim::ready();
        s.send(Input::Micra(status(false, 60.0, true)));
        s.clear();
        s.send(Input::Ui(UiEvent::Machine(MicraCmd::Power(true))));
        s.send(Input::Ui(UiEvent::Machine(MicraCmd::Coffee(945))));
        assert_eq!(s.actions(), vec![Action::Micra(MicraCmd::Power(true)), Action::Micra(MicraCmd::Coffee(945))]);
        let last = s.ui().into_iter().rev().find_map(|c| if let UiCommand::Machine(v) = c { Some(v) } else { None }).unwrap();
        assert_eq!(last.status.on, Some(true));
        assert_eq!(last.status.coffee.map(|c| c.target), Some(94.5));
    }

    fn pre() -> pull_core::preext::PreExtraction {
        use pull_core::preext::{PreExtraction, PreMode, Secs};
        PreExtraction {
            mode: Some(PreMode::PreInfusion),
            prebrew_in: Some(Secs { value: 20, min: 10, max: 90 }),
            prebrew_out: Some(Secs { value: 30, min: 10, max: 90 }),
            preinfusion: Some(Secs { value: 40, min: 10, max: 250 }),
            step: 1,
            offered: 0,
            error: None,
        }
    }

    fn last_view(s: &Sim) -> pull_core::ui::MachineView {
        s.ui().into_iter().rev().find_map(|c| if let UiCommand::Machine(v) = c { Some(v) } else { None }).unwrap()
    }

    #[test]
    fn pre_infusion_changes_show_at_once_and_fall_back_on_failure() {
        use pull_core::preext::{PreChange, PreError};
        let mut s = Sim::ready();
        s.send(Input::PreExtraction(Some(pre())));
        assert_eq!(last_view(&s).pre, Some(pre()));
        s.clear();
        s.send(Input::Ui(UiEvent::PreExtraction(PreChange::Preinfusion(60))));
        assert_eq!(s.actions(), vec![Action::PreExtraction(PreChange::Preinfusion(60))]);
        assert_eq!(last_view(&s).pre.unwrap().preinfusion.unwrap().value, 60);
        // A state read from before the change does not undo it on the page.
        s.send(Input::PreExtraction(Some(pre())));
        assert_eq!(last_view(&s).pre.unwrap().preinfusion.unwrap().value, 60);
        s.send(Input::PreExtractionFailed(PreError::Offline));
        let v = last_view(&s).pre.unwrap();
        assert_eq!((v.preinfusion.unwrap().value, v.error), (40, Some(PreError::Offline)));
    }

    #[test]
    fn a_shot_keeps_the_pre_brew_setting() {
        use pull_core::preext::PreMode;
        let mut s = Sim::ready();
        s.send(Input::PreExtraction(Some(pull_core::preext::PreExtraction { mode: Some(PreMode::PreBrewing), ..pre() })));
        s.clear();
        let start = s.t;
        s.run(start + 25_000, true);
        s.run(start + 25_100, false);
        let saved = s.actions().into_iter().find_map(|a| if let Action::SaveShot(r) = a { Some(r) } else { None }).unwrap();
        assert_eq!(saved.pre_brew, Some(pull_core::queue::PreBrew { in_ds: 20, out_ds: 30 }));
        // Off: nothing saved with the next shot.
        s.send(Input::PreExtraction(Some(pull_core::preext::PreExtraction { mode: Some(PreMode::Disabled), ..pre() })));
        s.clear();
        let start = s.t + 5_000;
        s.run(start, false);
        s.run(start + 25_000, true);
        s.run(start + 25_100, false);
        let saved = s.actions().into_iter().find_map(|a| if let Action::SaveShot(r) = a { Some(r) } else { None }).unwrap();
        assert_eq!(saved.pre_brew, None);
    }

    #[test]
    fn a_shot_keeps_the_boiler_temperature_from_just_before_the_pull() {
        use pull_core::queue::BoilerTemp;
        let saved = |s: &Sim| s.actions().into_iter().find_map(|a| if let Action::SaveShot(r) = a { Some(r) } else { None }).unwrap();
        let mut s = Sim::ready();
        s.send(Input::Micra(status(true, 92.54, true)));
        s.clear();
        let start = s.t;
        s.run(start + 25_000, true);
        s.run(start + 25_100, false);
        assert_eq!(saved(&s).boiler, Some(BoilerTemp { current_dc: 925, target_dc: 930 }));
        // A reading older than 30 s at the pull: left out.
        s.clear();
        let start = s.t + 31_000;
        s.run(start, false);
        s.run(start + 25_000, true);
        s.run(start + 25_100, false);
        assert_eq!(saved(&s).boiler, None);
        // In standby: left out.
        s.send(Input::Micra(status(false, 60.0, true)));
        s.clear();
        let start = s.t + 1_000;
        s.run(start, false);
        s.run(start + 25_000, true);
        s.run(start + 25_100, false);
        assert_eq!(saved(&s).boiler, None);
    }

    #[test]
    fn no_pre_infusion_without_a_login() {
        use pull_core::preext::PreChange;
        let mut s = Sim::ready();
        s.clear();
        s.send(Input::Ui(UiEvent::PreExtraction(PreChange::Preinfusion(60))));
        assert!(s.actions().is_empty());
    }

    #[test]
    fn the_info_page_and_the_machine_tile_follow_the_link() {
        let mut s = Sim::ready();
        let info = s.hub.system_info();
        assert!(!info.machine);
        assert!(info.rows.iter().any(|r| r.label == "Micra" && r.value == "not set up" && r.ok.is_none()));
        s.send(Input::MicraLink(LinkState::TokenRejected));
        let info = s.hub.system_info();
        assert!(info.machine);
        assert!(info.rows.iter().any(|r| r.label == "Micra" && r.value == "token rejected" && r.ok == Some(false)));
        s.send(Input::Micra(status(true, 47.0, true)));
        let info = s.hub.system_info();
        assert!(info.rows.iter().any(|r| r.label == "Micra" && r.value == "on, 47 \u{2192} 93 \u{b0}C" && r.ok == Some(true)));
    }

    #[test]
    fn no_hold_to_start_while_it_heats_or_sleeps() {
        let mut s = Sim::ready();
        s.send(Input::StopperRemote { available: true });
        let hold = |s: &Sim| s.ui().into_iter().rev().find_map(|c| if let UiCommand::HoldToStart(h) = c { Some(h) } else { None });
        assert_eq!(hold(&s), Some(true));
        s.send(Input::Micra(status(true, 47.0, true)));
        assert_eq!(hold(&s), Some(false));
        s.send(Input::Micra(status(true, 93.0, true)));
        assert_eq!(hold(&s), Some(true));
        s.send(Input::Micra(status(false, 93.0, true)));
        assert_eq!(hold(&s), Some(false));
        s.send(Input::Micra(status(true, 93.0, true)));
        assert_eq!(hold(&s), Some(true));
        s.send(Input::Micra(status(true, 93.0, false)));
        assert_eq!(hold(&s), Some(false), "no water");
    }
}
