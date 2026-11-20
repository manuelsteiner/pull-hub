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
}

impl Char {
    pub const ALL: [Char; 5] = [Char::Goal, Char::Status, Char::Time, Char::Yield, Char::Link];
    /// Read after every connect, in this order (status last, so a shot in
    /// progress is reported with the link state already known).
    pub const READ_ON_CONNECT: [Char; 4] = [Char::Goal, Char::Link, Char::Yield, Char::Status];
    pub const NOTIFY: [Char; 4] = [Char::Status, Char::Time, Char::Yield, Char::Link];

    pub fn id(self) -> u16 {
        match self {
            Char::Goal => 0xFF11,
            Char::Status => 0xFF12,
            Char::Time => 0xFF13,
            Char::Yield => 0xFF14,
            Char::Link => 0xFF15,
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
        let mut ops: Vec<BleOp> = Char::NOTIFY.into_iter().map(BleOp::Subscribe).collect();
        ops.extend(Char::READ_ON_CONNECT.into_iter().map(BleOp::Read));
        Outcome { inputs: vec![self.link_input()], ops }
    }

    pub fn disconnected(&mut self) -> Outcome {
        self.connected = false;
        self.link = LinkBits::default();
        self.device_goal = None;
        self.last_status = None;
        Outcome { inputs: vec![self.link_input()], ops: vec![] }
    }

    fn link_input(&self) -> Input {
        Input::StopperLink { connected: self.connected, scale: self.can_stop() }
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
        assert_eq!(&o.ops[..4], &Char::NOTIFY.map(BleOp::Subscribe));
        assert_eq!(&o.ops[4..], &Char::READ_ON_CONNECT.map(BleOp::Read));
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
}
