//! ShotStopper BLE protocol, as implemented by the telemetry fork
//! (github.com/manuelsteiner/AcaiaArduinoBLE, `FORK.md`).
//!
//! Service `0x0FFE`, characteristics:
//!
//! | UUID   | Type       | Meaning |
//! |--------|------------|---------|
//! | FF11   | u8         | Goal weight in grams (read/write) |
//! | FF12   | u8         | Status: 0 idle, 1 brewing, 2 latched, 3 stopped, 4 completed |
//! | FF13   | u16 LE     | Extraction time in 0.1 s, written at the end |
//! | FF14   | u16 LE     | Final yield in 0.1 g, 3 s after the end; 0xFFFF if the scale left first |
//! | FF15   | u8         | Bit 0 scale connected, bit 1 ready to stop at weight |
//! | FF16   | u8         | Manual next shot: 1 = no latch, no stop at weight (read/write/notify) |
//! | FF17   | 4 bytes    | Remote command `op, a, b, c` (write only), see [`RemoteCmd`] |
//! | FF18   | 7 bytes    | Run state (read/notify), see [`RunState`] |
//! | FF19   | 18 or 24 bytes | Its own update over Wi-Fi (read/notify), see [`UpdateStatus`] |
//! | FF1A   | 6 bytes    | Weight sample during a shot (notify): `seq` u16, `t` u16 0.1 s, `w` i16 0.1 g, see `crate::curve` |
//!
//! FF16 (fork commit 2655697) is read when a shot starts, RAM only, and goes
//! back to 0 (notified) when a manual shot ends. Older firmware lacks it: then
//! manual shots are simply not offered.
//!
//! FF17/FF18 (fork branch `remote-start`) let the hub start a shot, a flush
//! or a backflush. Only offered when FF18 is there. Every FF17 write bumps
//! FF18's counter (byte 6), accepted or refused, so the hub sees the answer
//! to each command even when nothing else changes.
//!
//! FF19 (fork branch `ota`): the ShotStopper updates itself; the hub only
//! shows the state on the Info page.
//!
//! ArduinoBLE turns `"0xFFxx"` into the 128-bit UUID
//! `00000000-0000-0000-0000-00000000ffxx`; match by the last 16 bits.
//! Telemetry characteristics notify only on changes, so after every
//! (re)connect the client reads them once.
//!
//! The hub sees the scale as present only when the stopper is connected, has
//! the scale (bit 0) and is ready to stop at weight (bit 1).
//!
//! This module is transport-free: the firmware's NimBLE code reports
//! connections and values, and performs the [`BleOp`]s returned here.

use crate::hub::{Input, StopperStatus};

pub const NAME: &str = "shotStopper";
pub const SERVICE: u16 = 0x0FFE;

/// 128-bit form used by the ShotStopper (ArduinoBLE): `00000000-0000-0000-0000-00000000xxxx`.
pub fn uuid128(short: u16) -> [u8; 16] {
    let mut u = [0u8; 16];
    u[14..].copy_from_slice(&short.to_be_bytes());
    u
}

/// Format as the usual UUID string.
pub fn uuid128_str(short: u16) -> String {
    format!("00000000-0000-0000-0000-00000000{short:04x}")
}

/// The 16-bit id of a 128-bit UUID (big-endian bytes), if it belongs to the
/// ShotStopper's scheme (all zero but the last two bytes) or to the
/// Bluetooth base UUID `0000xxxx-0000-1000-8000-00805f9b34fb`.
pub fn short_id(uuid: &[u8; 16]) -> Option<u16> {
    const BASE_TAIL: [u8; 12] = [0x00, 0x00, 0x10, 0x00, 0x80, 0x00, 0x00, 0x80, 0x5f, 0x9b, 0x34, 0xfb];
    if uuid[..14].iter().all(|b| *b == 0) {
        Some(u16::from_be_bytes([uuid[14], uuid[15]]))
    } else if uuid[..2] == [0, 0] && uuid[4..] == BASE_TAIL {
        Some(u16::from_be_bytes([uuid[2], uuid[3]]))
    } else {
        None
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Char {
    Goal,
    Status,
    Time,
    Yield,
    Link,
    Manual,
    /// FF17, write only.
    Command,
    /// FF18.
    Run,
    /// FF19.
    Update,
    /// FF1A: weight samples during a shot (notify only).
    Sample,
}

impl Char {
    pub const ALL: [Char; 10] = [Char::Goal, Char::Status, Char::Time, Char::Yield, Char::Link, Char::Manual, Char::Command, Char::Run, Char::Update, Char::Sample];
    /// Read after every connect, in this order (status last, so a shot in
    /// progress is reported with the link state already known).
    pub const READ_ON_CONNECT: [Char; 7] = [Char::Goal, Char::Link, Char::Manual, Char::Run, Char::Update, Char::Yield, Char::Status];
    pub const NOTIFY: [Char; 8] = [Char::Status, Char::Time, Char::Yield, Char::Link, Char::Manual, Char::Run, Char::Update, Char::Sample];
    /// Characteristics older firmware may not have (not an error when missing).
    pub fn optional(self) -> bool {
        matches!(self, Char::Manual | Char::Command | Char::Run | Char::Update | Char::Sample)
    }

    pub fn id(self) -> u16 {
        match self {
            Char::Goal => 0xFF11,
            Char::Status => 0xFF12,
            Char::Time => 0xFF13,
            Char::Yield => 0xFF14,
            Char::Link => 0xFF15,
            Char::Manual => 0xFF16,
            Char::Command => 0xFF17,
            Char::Run => 0xFF18,
            Char::Update => 0xFF19,
            Char::Sample => 0xFF1A,
        }
    }

    pub fn from_id(id: u16) -> Option<Char> {
        Char::ALL.into_iter().find(|c| c.id() == id)
    }
}

/// Link characteristic bits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct LinkBits {
    pub scale: bool,
    pub ready: bool,
}

impl LinkBits {
    pub fn from_byte(b: u8) -> LinkBits {
        LinkBits { scale: b & 0x01 != 0, ready: b & 0x02 != 0 }
    }
}

/// An FF17 command. The ShotStopper refuses (never clamps) anything outside
/// its limits; [`RemoteCmd::valid`] checks the same limits on the hub.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RemoteCmd {
    /// A shot that stops at FF11's goal weight (needs the scale).
    Shot,
    /// Stop the hub's run (never a paddle run).
    Stop,
    Flush { on_s: u8 },
    Backflush { detergent: bool, on_s: u8, off_s: u8, cycles: u8 },
}

impl RemoteCmd {
    pub const MAX_ON_S: u8 = 15;
    pub const MAX_OFF_S: u8 = 30;
    pub const MAX_CYCLES: u8 = 10;

    pub fn bytes(self) -> [u8; 4] {
        match self {
            RemoteCmd::Shot => [1, 0, 0, 0],
            RemoteCmd::Stop => [2, 0, 0, 0],
            RemoteCmd::Flush { on_s } => [3, on_s, 0, 0],
            RemoteCmd::Backflush { detergent, on_s, off_s, cycles } => [if detergent { 4 } else { 5 }, on_s, off_s, cycles],
        }
    }

    pub fn valid(self) -> bool {
        let on = |s: u8| (1..=Self::MAX_ON_S).contains(&s);
        match self {
            RemoteCmd::Shot | RemoteCmd::Stop => true,
            RemoteCmd::Flush { on_s } => on(on_s),
            RemoteCmd::Backflush { on_s, off_s, cycles, .. } => on(on_s) && (1..=Self::MAX_OFF_S).contains(&off_s) && (1..=Self::MAX_CYCLES).contains(&cycles),
        }
    }
}

/// Who owns the current run (FF18 byte 0).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RunSource {
    #[default]
    None,
    Paddle,
    Hub,
}

/// What is running (FF18 byte 1). A paddle run is `None` until it latches.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RunKind {
    #[default]
    None,
    Shot,
    Flush,
    DetergentBackflush,
    WaterBackflush,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RunPhase {
    #[default]
    Idle,
    WaterOn,
    Pause,
}

/// Why the ShotStopper refused a command (FF18 byte 5).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// A run is active, or a hub run just ended and the paddle has not read open yet.
    Busy,
    PaddleOn,
    NoScale,
    ManualArmed,
    BadArguments,
}

/// FF18 run state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct RunState {
    pub source: RunSource,
    pub kind: RunKind,
    pub phase: RunPhase,
    /// Current cycle from 1 (flush 1, shot 0).
    pub cycle: u8,
    pub cycles: u8,
    /// The answer to the last command: `None` = accepted (or nothing sent yet).
    pub refusal: Option<Refusal>,
    /// +1 per FF17 write, wrapping.
    pub seq: u8,
}

impl RunState {
    /// The same run, ignoring the command answer fields.
    fn same_run(&self, o: &RunState) -> bool {
        (self.source, self.kind, self.phase, self.cycle, self.cycles) == (o.source, o.kind, o.phase, o.cycle, o.cycles)
    }
}

/// The ShotStopper's answer to a command, from the FF18 counter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RemoteReply {
    Accepted,
    Refused(Refusal),
    /// Not connected, or the ShotStopper has no FF17.
    NotSent,
}

/// A decoded characteristic value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Value {
    Goal(u8),
    Status(StopperStatus),
    /// Tenths of a second.
    Time(u16),
    /// Tenths of a gram; `None` for 0xFFFF.
    Yield(Option<u16>),
    Link(LinkBits),
    /// FF16: the next shot is manual.
    Manual(bool),
    Run(RunState),
    Update(UpdateStatus),
    /// FF1A: sample number, time (0.1 s), weight (0.1 g).
    Sample { seq: u16, t: u16, w: i16 },
}

/// FF19 byte 6.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpdateState {
    NotRun,
    Checking,
    Downloading,
    /// A new build starts with the next power-on.
    Staged,
    UpToDate,
    NoWifiSet,
    WifiFailed,
    ServerUnreachable,
    BadManifest,
    DownloadFailed,
    /// The machine was used during the check.
    Aborted,
    LowMemory,
    /// The last check crashed, so this power-on skipped it.
    SkippedAfterCrash,
}

impl UpdateState {
    fn from_raw(b: u8) -> Option<UpdateState> {
        use UpdateState::*;
        [NotRun, Checking, Downloading, Staged, UpToDate, NoWifiSet, WifiFailed, ServerUnreachable, BadManifest, DownloadFailed, Aborted, LowMemory, SkippedAfterCrash]
            .get(usize::from(b))
            .copied()
    }

    /// A failure worth an amber dot (not "no Wi-Fi set": that is a choice).
    pub fn failed(self) -> bool {
        use UpdateState::*;
        matches!(self, WifiFailed | ServerUnreachable | BadManifest | DownloadFailed | SkippedAfterCrash)
    }

    pub fn text(self) -> &'static str {
        use UpdateState::*;
        match self {
            NotRun => "not checked",
            Checking => "checking",
            Downloading => "downloading",
            Staged => "at power-on",
            UpToDate => "up to date",
            NoWifiSet => "no Wi-Fi set",
            WifiFailed => "Wi-Fi failed",
            ServerUnreachable => "no server",
            BadManifest => "bad manifest",
            DownloadFailed => "download failed",
            Aborted => "aborted, in use",
            LowMemory => "low memory",
            SkippedAfterCrash => "skipped, crashed",
        }
    }
}

/// FF19: the ShotStopper's own update over Wi-Fi. Two layouts, told apart
/// by length (heap fields left out):
/// - v1, 18 bytes (up to 3.3.1): build, staged, blocked as u16 at 0, 2, 4;
///   state 6, progress 7.
/// - v2, 24 bytes (builds from the version, 3.3.2 = 3003002): build, staged,
///   blocked as u32 at 0, 4, 8; state 12, progress 13, flags 14 (bit 3:
///   pull-web was unreachable, the old host answered instead).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UpdateStatus {
    pub running: u32,
    /// Starts with the next power-on; `None` if there is none.
    pub staged: Option<u32>,
    /// Rolled back once, never installed again.
    pub blocked: Option<u32>,
    pub state: UpdateState,
    /// Download progress in percent.
    pub progress: u8,
    /// The last check fell back to the old update host (v2 flags bit 3).
    pub old_host: bool,
}

impl UpdateStatus {
    /// Info page value (short, it shares the row with "Stopper"): "3.3.2",
    /// "3.3.3 at power-on", "downloading 40%", "Wi-Fi failed".
    pub fn text(&self) -> String {
        use UpdateState::*;
        match (self.state, self.staged) {
            (Staged, Some(b)) => format!("{} at power-on", shown(b)),
            (Downloading, _) => format!("downloading {}%", self.progress),
            (UpToDate | NotRun | NoWifiSet | Staged, _) if self.old_host => format!("{}, old host", shown(self.running)),
            (UpToDate | NotRun | NoWifiSet | Staged, _) => shown(self.running),
            (s, _) => s.text().into(),
        }
    }
}

/// A build as people read it: the version for builds computed from one
/// (`update::build_number`), "build 7" for the old hand-counted ones.
fn shown(build: u32) -> String {
    if build >= 1000 {
        crate::update::version_of(build)
    } else {
        format!("build {build}")
    }
}

fn decode_update(d: &[u8]) -> Result<UpdateStatus, DecodeError> {
    let u16_at = |i: usize| u32::from(u16::from_le_bytes([d[i], d[i + 1]]));
    let u32_at = |i: usize| u32::from_le_bytes([d[i], d[i + 1], d[i + 2], d[i + 3]]);
    let (builds, state_at) = match d.len() {
        18 => ([u16_at(0), u16_at(2), u16_at(4)], 6),
        24 => ([u32_at(0), u32_at(4), u32_at(8)], 12),
        n => return Err(DecodeError::Length { expected: 24, got: n }),
    };
    let some = |v: u32| (v != 0).then_some(v);
    let raw = d[state_at];
    Ok(UpdateStatus {
        running: builds[0],
        staged: some(builds[1]),
        blocked: some(builds[2]),
        state: UpdateState::from_raw(raw).ok_or(DecodeError::UnknownUpdateState(raw))?,
        progress: d[state_at + 1],
        old_host: d.len() == 24 && d[14] & (1 << 3) != 0,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DecodeError {
    Length { expected: usize, got: usize },
    UnknownStatus(u8),
    /// FF18 byte `index` holds an unknown value.
    UnknownRun { index: usize, value: u8 },
    UnknownUpdateState(u8),
}

fn decode_run(d: &[u8]) -> Result<RunState, DecodeError> {
    let [source, kind, phase, cycle, cycles, refusal, seq] = *d else {
        return Err(DecodeError::Length { expected: 7, got: d.len() });
    };
    let bad = |index: usize, value: u8| DecodeError::UnknownRun { index, value };
    Ok(RunState {
        source: match source {
            0 => RunSource::None,
            1 => RunSource::Paddle,
            2 => RunSource::Hub,
            v => return Err(bad(0, v)),
        },
        kind: match kind {
            0 => RunKind::None,
            1 => RunKind::Shot,
            3 => RunKind::Flush,
            4 => RunKind::DetergentBackflush,
            5 => RunKind::WaterBackflush,
            v => return Err(bad(1, v)),
        },
        phase: match phase {
            0 => RunPhase::Idle,
            1 => RunPhase::WaterOn,
            2 => RunPhase::Pause,
            v => return Err(bad(2, v)),
        },
        cycle,
        cycles,
        refusal: match refusal {
            0 => None,
            1 => Some(Refusal::Busy),
            2 => Some(Refusal::PaddleOn),
            3 => Some(Refusal::NoScale),
            4 => Some(Refusal::ManualArmed),
            5 => Some(Refusal::BadArguments),
            v => return Err(bad(5, v)),
        },
        seq,
    })
}

pub fn decode(c: Char, data: &[u8]) -> Result<Value, DecodeError> {
    let byte = |d: &[u8]| match d {
        [b] => Ok(*b),
        _ => Err(DecodeError::Length { expected: 1, got: d.len() }),
    };
    let word = |d: &[u8]| match d {
        [a, b] => Ok(u16::from_le_bytes([*a, *b])),
        _ => Err(DecodeError::Length { expected: 2, got: d.len() }),
    };
    Ok(match c {
        Char::Goal => Value::Goal(byte(data)?),
        Char::Status => {
            let b = byte(data)?;
            Value::Status(StopperStatus::from_raw(b).ok_or(DecodeError::UnknownStatus(b))?)
        }
        Char::Time => Value::Time(word(data)?),
        Char::Yield => Value::Yield(match word(data)? {
            0xFFFF => None,
            v => Some(v),
        }),
        Char::Link => Value::Link(LinkBits::from_byte(byte(data)?)),
        Char::Manual => Value::Manual(byte(data)? == 1),
        Char::Run => Value::Run(decode_run(data)?),
        Char::Update => Value::Update(decode_update(data)?),
        Char::Sample => match data {
            [a, b, c, d, e, f] => Value::Sample {
                seq: u16::from_le_bytes([*a, *b]),
                t: u16::from_le_bytes([*c, *d]),
                w: i16::from_le_bytes([*e, *f]),
            },
            _ => return Err(DecodeError::Length { expected: 6, got: data.len() }),
        },
        // Write only: never read or notified.
        Char::Command => return Err(DecodeError::Length { expected: 0, got: data.len() }),
    })
}

/// What the firmware's BLE layer should do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BleOp {
    Read(Char),
    Subscribe(Char),
    Write(Char, Vec<u8>),
}

/// The hub's view of one ShotStopper connection.
#[derive(Debug, Clone, Default)]
pub struct StopperClient {
    connected: bool,
    link: LinkBits,
    /// Goal weight the device holds (from a read or our last write).
    device_goal: Option<u8>,
    /// Goal weight the hub wants.
    wanted_goal: Option<u8>,
    last_status: Option<StopperStatus>,
    /// FF16 seen on this connection (newer firmware).
    manual_available: bool,
    /// FF16 as the device holds it (from a read, a notification or our write).
    device_manual: Option<bool>,
    /// Whether the hub wants the next shot manual.
    wanted_manual: bool,
    /// FF18 as last read or notified on this connection (FF17/FF18 there).
    run: Option<RunState>,
    /// A command was written; its answer is the next FF18 counter change.
    pending_seq: Option<u8>,
    /// FF19 as last read or notified on this connection.
    update: Option<UpdateStatus>,
}

/// Inputs for the hub, plus the BLE operations to perform.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Outcome {
    pub inputs: Vec<Input>,
    pub ops: Vec<BleOp>,
}

impl StopperClient {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_connected(&self) -> bool {
        self.connected
    }

    /// Whether the stopper can stop at weight (connected, scale there, ready).
    pub fn can_stop(&self) -> bool {
        self.connected && self.link.scale && self.link.ready
    }

    /// Connected and services discovered: subscribe, then read the current values.
    pub fn connected(&mut self) -> Outcome {
        self.connected = true;
        self.device_goal = None;
        self.last_status = None;
        self.manual_available = false;
        self.device_manual = None;
        self.run = None;
        self.pending_seq = None;
        self.update = None;
        let mut ops: Vec<BleOp> = Char::NOTIFY.into_iter().map(BleOp::Subscribe).collect();
        ops.extend(Char::READ_ON_CONNECT.into_iter().map(BleOp::Read));
        Outcome { inputs: vec![self.link_input()], ops }
    }

    pub fn disconnected(&mut self) -> Outcome {
        self.connected = false;
        self.link = LinkBits::default();
        self.device_goal = None;
        self.last_status = None;
        self.manual_available = false;
        self.device_manual = None;
        let had_remote = self.run.take().is_some();
        let mut inputs = vec![self.link_input(), self.manual_input()];
        if had_remote {
            inputs.push(Input::StopperRemote { available: false });
        }
        if self.pending_seq.take().is_some() {
            inputs.push(Input::RemoteReply(RemoteReply::NotSent));
        }
        if self.update.take().is_some() {
            inputs.push(Input::StopperUpdate(None));
        }
        Outcome { inputs, ops: vec![] }
    }

    /// Whether the ShotStopper takes remote commands (FF18 seen).
    pub fn remote_available(&self) -> bool {
        self.connected && self.run.is_some()
    }

    /// Send an FF17 command (from `Action::Remote`). Its answer comes back as
    /// `Input::RemoteReply` once FF18's counter moves.
    pub fn remote(&mut self, cmd: RemoteCmd) -> Outcome {
        match self.run {
            Some(r) if self.connected && cmd.valid() => {
                self.pending_seq = Some(r.seq);
                Outcome { inputs: vec![], ops: vec![BleOp::Write(Char::Command, cmd.bytes().to_vec())] }
            }
            _ => Outcome { inputs: vec![Input::RemoteReply(RemoteReply::NotSent)], ops: vec![] },
        }
    }

    fn link_input(&self) -> Input {
        Input::StopperLink { connected: self.connected, scale: self.can_stop() }
    }

    fn manual_input(&self) -> Input {
        Input::StopperManual { available: self.manual_available, armed: self.wanted_manual }
    }

    /// The hub wants the next shot manual or not (from `Action::SetStopperManual`).
    pub fn set_manual(&mut self, on: bool) -> Outcome {
        self.wanted_manual = on;
        Outcome { inputs: vec![], ops: self.manual_op().into_iter().collect() }
    }

    fn manual_op(&mut self) -> Option<BleOp> {
        match (self.connected && self.manual_available, self.device_manual) {
            (true, Some(d)) if d != self.wanted_manual => {
                self.device_manual = Some(self.wanted_manual);
                Some(BleOp::Write(Char::Manual, vec![u8::from(self.wanted_manual)]))
            }
            _ => None,
        }
    }

    /// The hub wants this goal weight (from `Action::SetStopperGoal`).
    pub fn set_goal(&mut self, grams: u8) -> Outcome {
        self.wanted_goal = Some(grams);
        Outcome { inputs: vec![], ops: self.goal_op().into_iter().collect() }
    }

    fn goal_op(&mut self) -> Option<BleOp> {
        match (self.connected, self.wanted_goal, self.device_goal) {
            // Only write once the device's value is known and differs:
            // FF11 is persisted in the ShotStopper's EEPROM on every write.
            (true, Some(w), Some(d)) if w != d => {
                self.device_goal = Some(w);
                Some(BleOp::Write(Char::Goal, vec![w]))
            }
            _ => None,
        }
    }

    /// A read result or notification. Unknown characteristics are ignored.
    pub fn value(&mut self, uuid: &[u8; 16], data: &[u8]) -> Result<Outcome, DecodeError> {
        let Some(c) = short_id(uuid).and_then(Char::from_id) else { return Ok(Outcome::default()) };
        let mut out = Outcome::default();
        match decode(c, data)? {
            Value::Goal(g) => {
                self.device_goal = Some(g);
                out.ops.extend(self.goal_op());
            }
            Value::Status(s) => {
                if self.last_status != Some(s) {
                    self.last_status = Some(s);
                    out.inputs.push(Input::Stopper(s));
                }
            }
            Value::Time(_) => {} // the hub times shots with the reed switch
            Value::Yield(y) => out.inputs.push(Input::StopperYield(y)),
            Value::Link(l) => {
                if l != self.link {
                    self.link = l;
                    out.inputs.push(self.link_input());
                }
            }
            Value::Manual(on) => {
                let first = !self.manual_available;
                self.manual_available = true;
                self.device_manual = Some(on);
                // The device dropped an arm (manual shot done, or it restarted):
                // the hub's wish is spent. A stale arm the hub does not want
                // (e.g. the hub slept in between) is cleared by `manual_op`.
                let spent = self.wanted_manual && !on;
                if spent {
                    self.wanted_manual = false;
                }
                out.ops.extend(self.manual_op());
                if first || spent {
                    out.inputs.push(self.manual_input());
                }
            }
            Value::Run(r) => {
                let before = self.run.replace(r);
                if before.is_none() {
                    out.inputs.push(Input::StopperRemote { available: true });
                }
                if let Some(seq) = self.pending_seq {
                    if r.seq != seq {
                        self.pending_seq = None;
                        out.inputs.push(Input::RemoteReply(r.refusal.map_or(RemoteReply::Accepted, RemoteReply::Refused)));
                    }
                }
                if !before.is_some_and(|b| b.same_run(&r)) {
                    out.inputs.push(Input::StopperRun(r));
                }
            }
            Value::Update(u) => {
                if self.update.replace(u) != Some(u) {
                    out.inputs.push(Input::StopperUpdate(Some(u)));
                }
            }
            Value::Sample { seq, t, w } => out.inputs.push(Input::StopperSample { seq, t, w }),
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uuids_match_arduinoble_and_base_forms() {
        assert_eq!(uuid128_str(0x0FFE), "00000000-0000-0000-0000-000000000ffe");
        assert_eq!(short_id(&uuid128(0xFF12)), Some(0xFF12));
        let base: [u8; 16] = [0, 0, 0xff, 0x12, 0, 0, 0x10, 0, 0x80, 0, 0, 0x80, 0x5f, 0x9b, 0x34, 0xfb];
        assert_eq!(short_id(&base), Some(0xFF12));
        let other = [1u8; 16];
        assert_eq!(short_id(&other), None);
    }

    #[test]
    fn decodes_little_endian_and_sentinels() {
        assert_eq!(decode(Char::Time, &[0x1E, 0x01]), Ok(Value::Time(286)));
        assert_eq!(decode(Char::Yield, &[0x6A, 0x01]), Ok(Value::Yield(Some(362))));
        assert_eq!(decode(Char::Yield, &[0xFF, 0xFF]), Ok(Value::Yield(None)));
        assert_eq!(decode(Char::Status, &[2]), Ok(Value::Status(StopperStatus::Latched)));
        assert_eq!(decode(Char::Status, &[9]), Err(DecodeError::UnknownStatus(9)));
        assert_eq!(decode(Char::Link, &[3]), Ok(Value::Link(LinkBits { scale: true, ready: true })));
        assert_eq!(decode(Char::Time, &[1]), Err(DecodeError::Length { expected: 2, got: 1 }));
    }

    #[test]
    fn decodes_a_weight_sample() {
        let d = [7, 0, 0x2C, 0x01, 0xF6, 0xFF];
        assert_eq!(decode(Char::Sample, &d), Ok(Value::Sample { seq: 7, t: 300, w: -10 }));
        assert_eq!(decode(Char::Sample, &d[..4]), Err(DecodeError::Length { expected: 6, got: 4 }));
        let mut c = StopperClient::new();
        c.connected();
        let o = c.value(&uuid128(0xFF1A), &d).unwrap();
        assert_eq!(o.inputs, vec![Input::StopperSample { seq: 7, t: 300, w: -10 }]);
    }

    #[test]
    fn decodes_the_update_status() {
        let mut d = [0u8; 18];
        d[..10].copy_from_slice(&[2, 0, 3, 0, 0, 0, 3, 100, 1, 0]);
        d[10..14].copy_from_slice(&120_000u32.to_le_bytes()); // heap: ignored
        let Value::Update(u) = decode(Char::Update, &d).unwrap() else { panic!() };
        assert_eq!(u, UpdateStatus { running: 2, staged: Some(3), blocked: None, state: UpdateState::Staged, progress: 100, old_host: false });
        assert_eq!(u.text(), "build 3 at power-on");
        d[6] = 6;
        let Value::Update(u) = decode(Char::Update, &d).unwrap() else { panic!() };
        assert!(u.state.failed());
        assert_eq!(u.text(), "Wi-Fi failed");
        d[6] = 13;
        assert_eq!(decode(Char::Update, &d), Err(DecodeError::UnknownUpdateState(13)));
        assert_eq!(decode(Char::Update, &d[..17]), Err(DecodeError::Length { expected: 24, got: 17 }));
    }

    #[test]
    fn decodes_the_24_byte_update_status_with_versions() {
        let mut d = [0u8; 24];
        d[0..4].copy_from_slice(&3_003_002u32.to_le_bytes());
        d[4..8].copy_from_slice(&3_003_003u32.to_le_bytes());
        d[12] = 3; // staged
        d[13] = 100;
        d[16..20].copy_from_slice(&120_000u32.to_le_bytes()); // heap: ignored
        let Value::Update(u) = decode(Char::Update, &d).unwrap() else { panic!() };
        assert_eq!(u, UpdateStatus { running: 3_003_002, staged: Some(3_003_003), blocked: None, state: UpdateState::Staged, progress: 100, old_host: false });
        assert_eq!(u.text(), "3.3.3 at power-on");
        d[12] = 4; // up to date
        let Value::Update(u) = decode(Char::Update, &d).unwrap() else { panic!() };
        assert_eq!(u.text(), "3.3.2");
        d[14] = 1 << 3; // fell back to the old host
        let Value::Update(u) = decode(Char::Update, &d).unwrap() else { panic!() };
        assert_eq!(u.text(), "3.3.2, old host");
    }

    #[test]
    fn update_status_is_reported_on_change_only() {
        let mut c = StopperClient::new();
        c.connected();
        let mut d = [0u8; 18];
        d[0] = 2;
        d[6] = 4;
        let o = c.value(&uuid128(0xFF19), &d).unwrap();
        assert!(matches!(o.inputs[..], [Input::StopperUpdate(Some(UpdateStatus { running: 2, .. }))]));
        d[12] = 9; // only the heap changed
        assert!(c.value(&uuid128(0xFF19), &d).unwrap().inputs.is_empty());
        assert!(c.disconnected().inputs.contains(&Input::StopperUpdate(None)));
    }

    #[test]
    fn connect_subscribes_then_reads() {
        let mut c = StopperClient::new();
        let o = c.connected();
        let n = Char::NOTIFY.len();
        assert_eq!(&o.ops[..n], &Char::NOTIFY.map(BleOp::Subscribe));
        assert_eq!(&o.ops[n..], &Char::READ_ON_CONNECT.map(BleOp::Read));
    }

    #[test]
    fn goal_is_written_only_when_known_and_different() {
        let mut c = StopperClient::new();
        assert!(c.set_goal(36).ops.is_empty()); // not connected
        c.connected();
        assert!(c.set_goal(36).ops.is_empty()); // device value unknown yet
        // Read result 36: nothing to write.
        assert!(c.value(&uuid128(0xFF11), &[36]).unwrap().ops.is_empty());
        assert_eq!(c.set_goal(40).ops, vec![BleOp::Write(Char::Goal, vec![40])]);
        assert!(c.set_goal(40).ops.is_empty());
        // After a reconnect with an old value on the device, write again.
        c.disconnected();
        c.connected();
        assert_eq!(c.value(&uuid128(0xFF11), &[36]).unwrap().ops, vec![BleOp::Write(Char::Goal, vec![40])]);
    }

    #[test]
    fn status_is_deduplicated_and_yield_passed_on() {
        let mut c = StopperClient::new();
        c.connected();
        let s = uuid128(0xFF12);
        assert_eq!(c.value(&s, &[1]).unwrap().inputs, vec![Input::Stopper(StopperStatus::Brewing)]);
        assert!(c.value(&s, &[1]).unwrap().inputs.is_empty());
        assert_eq!(c.value(&uuid128(0xFF14), &[0xFF, 0xFF]).unwrap().inputs, vec![Input::StopperYield(None)]);
    }

    #[test]
    fn can_stop_needs_scale_and_ready() {
        let mut c = StopperClient::new();
        c.connected();
        c.value(&uuid128(0xFF15), &[1]).unwrap();
        assert!(!c.can_stop());
        c.value(&uuid128(0xFF15), &[3]).unwrap();
        assert!(c.can_stop());
        c.disconnected();
        assert!(!c.can_stop());
    }

    #[test]
    fn manual_is_offered_only_with_ff16_and_spent_by_the_device() {
        let m = uuid128(0xFF16);
        let mut c = StopperClient::new();
        c.connected();
        // Older firmware: FF16 never read, arming writes nothing.
        assert!(c.set_manual(true).ops.is_empty());
        c.set_manual(false);
        // Newer firmware: reading 0 makes it available.
        assert_eq!(c.value(&m, &[0]).unwrap().inputs, vec![Input::StopperManual { available: true, armed: false }]);
        assert_eq!(c.set_manual(true).ops, vec![BleOp::Write(Char::Manual, vec![1])]);
        assert!(c.set_manual(true).ops.is_empty());
        // The manual shot ends: the device notifies 0, the arm is spent, nothing is written back.
        let o = c.value(&m, &[0]).unwrap();
        assert!(o.ops.is_empty());
        assert_eq!(o.inputs, vec![Input::StopperManual { available: true, armed: false }]);
    }

    #[test]
    fn a_stale_arm_is_cleared_on_connect() {
        // The hub slept with the stopper still armed: on the next connect it reads 1 but wants 0.
        let mut c = StopperClient::new();
        c.connected();
        let o = c.value(&uuid128(0xFF16), &[1]).unwrap();
        assert_eq!(o.ops, vec![BleOp::Write(Char::Manual, vec![0])]);
        assert_eq!(c.disconnected().inputs[1], Input::StopperManual { available: false, armed: false });
    }

    const RUN: u16 = 0xFF18;

    fn remote_client(seq: u8) -> StopperClient {
        let mut c = StopperClient::new();
        c.connected();
        let o = c.value(&uuid128(RUN), &[0, 0, 0, 0, 0, 0, seq]).unwrap();
        assert_eq!(o.inputs, vec![Input::StopperRemote { available: true }, Input::StopperRun(RunState { seq, ..Default::default() })]);
        c
    }

    #[test]
    fn commands_encode_like_the_fork_and_respect_its_limits() {
        assert_eq!(RemoteCmd::Shot.bytes(), [1, 0, 0, 0]);
        assert_eq!(RemoteCmd::Stop.bytes(), [2, 0, 0, 0]);
        assert_eq!(RemoteCmd::Flush { on_s: 2 }.bytes(), [3, 2, 0, 0]);
        assert_eq!(RemoteCmd::Backflush { detergent: true, on_s: 10, off_s: 10, cycles: 8 }.bytes(), [4, 10, 10, 8]);
        assert_eq!(RemoteCmd::Backflush { detergent: false, on_s: 10, off_s: 10, cycles: 5 }.bytes(), [5, 10, 10, 5]);
        assert!(RemoteCmd::Backflush { detergent: false, on_s: 15, off_s: 30, cycles: 10 }.valid());
        assert!(!RemoteCmd::Flush { on_s: 0 }.valid());
        assert!(!RemoteCmd::Flush { on_s: 16 }.valid());
        assert!(!RemoteCmd::Backflush { detergent: false, on_s: 10, off_s: 31, cycles: 5 }.valid());
        assert!(!RemoteCmd::Backflush { detergent: false, on_s: 10, off_s: 10, cycles: 11 }.valid());
    }

    #[test]
    fn decodes_the_run_state() {
        let r = decode(Char::Run, &[2, 4, 2, 3, 8, 0, 41]).unwrap();
        assert_eq!(r, Value::Run(RunState { source: RunSource::Hub, kind: RunKind::DetergentBackflush, phase: RunPhase::Pause, cycle: 3, cycles: 8, refusal: None, seq: 41 }));
        let Value::Run(r) = decode(Char::Run, &[0, 0, 0, 0, 0, 2, 0]).unwrap() else { panic!() };
        assert_eq!(r.refusal, Some(Refusal::PaddleOn));
        assert_eq!(decode(Char::Run, &[0; 6]), Err(DecodeError::Length { expected: 7, got: 6 }));
        assert_eq!(decode(Char::Run, &[0, 2, 0, 0, 0, 0, 0]), Err(DecodeError::UnknownRun { index: 1, value: 2 }));
    }

    #[test]
    fn remote_needs_ff18_and_a_connection() {
        let mut c = StopperClient::new();
        assert_eq!(c.remote(RemoteCmd::Shot).inputs, vec![Input::RemoteReply(RemoteReply::NotSent)]);
        c.connected();
        // Older firmware: no FF18 read, nothing is written.
        let o = c.remote(RemoteCmd::Flush { on_s: 2 });
        assert!(o.ops.is_empty());
        assert_eq!(o.inputs, vec![Input::RemoteReply(RemoteReply::NotSent)]);
        // An invalid command is never written.
        let mut c = remote_client(0);
        assert!(c.remote(RemoteCmd::Flush { on_s: 20 }).ops.is_empty());
    }

    #[test]
    fn the_counter_answers_each_command() {
        let mut c = remote_client(7);
        assert!(c.remote_available());
        let o = c.remote(RemoteCmd::Backflush { detergent: false, on_s: 10, off_s: 10, cycles: 5 });
        assert_eq!(o.ops, vec![BleOp::Write(Char::Command, vec![5, 10, 10, 5])]);
        // Accepted: counter 8, the run starts in the same notification.
        let o = c.value(&uuid128(RUN), &[2, 5, 1, 1, 5, 0, 8]).unwrap();
        let run = RunState { source: RunSource::Hub, kind: RunKind::WaterBackflush, phase: RunPhase::WaterOn, cycle: 1, cycles: 5, refusal: None, seq: 8 };
        assert_eq!(o.inputs, vec![Input::RemoteReply(RemoteReply::Accepted), Input::StopperRun(run)]);
        // Phase changes without a command: only the run state.
        let o = c.value(&uuid128(RUN), &[2, 5, 2, 1, 5, 0, 8]).unwrap();
        assert_eq!(o.inputs.len(), 1);
        assert!(matches!(o.inputs[0], Input::StopperRun(RunState { phase: RunPhase::Pause, .. })));
        // A refusal that repeats the last one still answers (the counter moves),
        // and the unchanged run is not reported again.
        c.remote(RemoteCmd::Shot);
        let o = c.value(&uuid128(RUN), &[2, 5, 2, 1, 5, 1, 9]).unwrap();
        assert_eq!(o.inputs, vec![Input::RemoteReply(RemoteReply::Refused(Refusal::Busy))]);
        c.remote(RemoteCmd::Shot);
        let o = c.value(&uuid128(RUN), &[2, 5, 2, 1, 5, 1, 10]).unwrap();
        assert_eq!(o.inputs, vec![Input::RemoteReply(RemoteReply::Refused(Refusal::Busy))]);
    }

    #[test]
    fn a_disconnect_drops_the_pending_command_and_the_remote() {
        let mut c = remote_client(0);
        c.remote(RemoteCmd::Shot);
        let o = c.disconnected();
        assert!(o.inputs.contains(&Input::StopperRemote { available: false }));
        assert!(o.inputs.contains(&Input::RemoteReply(RemoteReply::NotSent)));
        assert!(!c.remote_available());
    }
}
