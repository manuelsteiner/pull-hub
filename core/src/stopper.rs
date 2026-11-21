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
//!
//! FF16 (fork commit 2655697) is read when a shot starts, RAM only, and goes
//! back to 0 (notified) when a manual shot ends. Older firmware lacks it: then
//! manual shots are simply not offered.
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
}

impl Char {
    pub const ALL: [Char; 6] = [Char::Goal, Char::Status, Char::Time, Char::Yield, Char::Link, Char::Manual];
    /// Read after every connect, in this order (status last, so a shot in
    /// progress is reported with the link state already known).
    pub const READ_ON_CONNECT: [Char; 5] = [Char::Goal, Char::Link, Char::Manual, Char::Yield, Char::Status];
    pub const NOTIFY: [Char; 5] = [Char::Status, Char::Time, Char::Yield, Char::Link, Char::Manual];
    /// Characteristics older firmware may not have (not an error when missing).
    pub fn optional(self) -> bool {
        self == Char::Manual
    }

    pub fn id(self) -> u16 {
        match self {
            Char::Goal => 0xFF11,
            Char::Status => 0xFF12,
            Char::Time => 0xFF13,
            Char::Yield => 0xFF14,
            Char::Link => 0xFF15,
            Char::Manual => 0xFF16,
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
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DecodeError {
    Length { expected: usize, got: usize },
    UnknownStatus(u8),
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
        Outcome { inputs: vec![self.link_input(), self.manual_input()], ops: vec![] }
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
}
