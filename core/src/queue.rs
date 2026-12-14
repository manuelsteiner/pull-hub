//! Offline shot queue: shots are saved on the hub at once and uploaded when
//! the server is reachable (spec: "Shots save immediately with the bean on
//! screen; picking a bean afterwards is a correction").
//!
//! The queue holds operations in order: `Create` (POST /hub/shots) and
//! `SetBean` (PATCH /hub/shots/{id}). A correction to a shot that has not been
//! uploaded yet is folded into its `Create`. The queue encodes to a small
//! versioned binary blob; the firmware stores that blob in flash through
//! [`QueueStore`].

use std::fmt;

use crate::curve::CurveData;
use crate::reed::Ms;

/// Client-generated shot id: 15 characters `[a-z0-9]` (the PocketBase id format).
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ShotId(String);

impl ShotId {
    pub const LEN: usize = 15;

    /// From 16 random bytes (the firmware uses the hardware RNG).
    pub fn from_random(bytes: [u8; 16]) -> ShotId {
        let mut n = u128::from_le_bytes(bytes);
        let alphabet = b"abcdefghijklmnopqrstuvwxyz0123456789";
        let s: String = (0..Self::LEN)
            .map(|_| {
                let c = alphabet[(n % 36) as usize] as char;
                n /= 36;
                c
            })
            .collect();
        ShotId(s)
    }

    /// Parse an id received from elsewhere (validates the format).
    pub fn parse(s: &str) -> Option<ShotId> {
        (s.len() == Self::LEN && s.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())).then(|| ShotId(s.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for ShotId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// How a shot ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StoppedBy {
    /// The ShotStopper reached the target weight.
    Stopper,
    /// The paddle went back (no brew-by-weight, or before the latch).
    Paddle,
    /// "Hold to stop" on the hub (a shot started from the hub).
    Hub,
}

/// Who started the shot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShotSource {
    /// "Start" on the hub (a remote shot).
    Hub,
    /// The paddle on the machine.
    Paddle,
}

impl ShotSource {
    pub fn name(self) -> &'static str {
        match self {
            ShotSource::Hub => "hub",
            ShotSource::Paddle => "paddle",
        }
    }
}

impl StoppedBy {
    /// How the shot ended: "auto" at the target weight, "manual" by the
    /// paddle or "Hold to stop".
    pub fn ended(self) -> &'static str {
        match self {
            StoppedBy::Stopper => "auto",
            StoppedBy::Paddle | StoppedBy::Hub => "manual",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShotRecord {
    pub id: ShotId,
    /// Wall-clock start (Unix seconds), if the clock was set.
    pub started_at: Option<i64>,
    /// Shot time in tenths of a second.
    pub duration_ds: u32,
    /// Yield in tenths of a gram, if the scale reported one.
    pub yield_dg: Option<u16>,
    pub target_g: Option<u16>,
    pub bean_id: Option<String>,
    pub stopped_by: StoppedBy,
    /// Who started the shot; `None` in records from firmware before 0.1.64
    /// (those go out with `stopped_by` only).
    pub source: Option<ShotSource>,
    /// Pre-brewing as the machine had it (`None`: off or not known). The
    /// duration still runs from the paddle: the server works out first drops
    /// after the pause and shades the phases in the charts.
    pub pre_brew: Option<PreBrew>,
    /// The Micra's coffee boiler at the pull (its last reading, from at most
    /// [`crate::hub::BOILER_FRESH_MS`] before; it is not read during a shot).
    pub boiler: Option<BoilerTemp>,
}

/// A cleaning run the hub completed (`POST /hub/care`): the server keeps a
/// care log per machine and counts when the next backflush is due.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CareKind {
    Flush,
    /// With water.
    Backflush,
    /// With detergent.
    Detergent,
}

impl CareKind {
    pub fn name(self) -> &'static str {
        match self {
            CareKind::Flush => "flush",
            CareKind::Backflush => "backflush",
            CareKind::Detergent => "detergent",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CareRecord {
    /// Same form as a shot id (15 lowercase letters and digits).
    pub id: ShotId,
    pub kind: CareKind,
    /// Wall-clock end (Unix seconds), if the clock was set.
    pub at: Option<i64>,
    pub cycles: u8,
    pub duration_s: u16,
}

/// Coffee boiler temperatures, tenths of a °C.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BoilerTemp {
    pub current_dc: u16,
    pub target_dc: u16,
}

/// Pre-brewing times, tenths of a second: water on, then the pause.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PreBrew {
    pub in_ds: u16,
    pub out_ds: u16,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Op {
    Create(ShotRecord),
    SetBean { id: ShotId, bean_id: Option<String> },
    /// The final yield arrived after the shot was saved.
    SetYield { id: ShotId, yield_dg: u16 },
    /// The shot's weight curve (sent after the shot, see `crate::curve`).
    SetCurve { id: ShotId, curve: CurveData },
    /// A completed cleaning run (tag 7). The firmware keeps these in their own
    /// queue file, never with the shots: firmware older than 0.1.49 cannot read
    /// tag 7, and after a rollback it must still read its shot queue.
    Care(CareRecord),
}

impl Op {
    pub fn shot_id(&self) -> &ShotId {
        match self {
            Op::Create(r) => &r.id,
            Op::SetBean { id, .. } | Op::SetYield { id, .. } | Op::SetCurve { id, .. } => id,
            Op::Care(c) => &c.id,
        }
    }
}

/// Where the encoded queue lives (a LittleFS file on the board).
pub trait QueueStore {
    type Error: fmt::Debug;
    fn load(&mut self) -> Result<Option<Vec<u8>>, Self::Error>;
    fn save(&mut self, data: &[u8]) -> Result<(), Self::Error>;
}

/// Retry delays after failed uploads: 5 s doubling up to 5 min.
const BACKOFF_MIN_MS: Ms = 5_000;
const BACKOFF_MAX_MS: Ms = 300_000;

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Queue {
    ops: Vec<Op>,
    /// Consecutive failed uploads (for the backoff).
    failures: u32,
    retry_at: Ms,
}

impl Queue {
    /// Most shots we keep offline. When full, the oldest operation is dropped
    /// (a week of heavy use is about 100 shots).
    pub const CAPACITY: usize = 500;

    pub fn new() -> Queue {
        Queue::default()
    }

    pub fn len(&self) -> usize {
        self.ops.len()
    }

    pub fn is_empty(&self) -> bool {
        self.ops.is_empty()
    }

    /// Shots waiting for upload (for the Info page's "Queued shots").
    pub fn queued_shots(&self) -> usize {
        self.ops.iter().filter(|o| matches!(o, Op::Create(_))).count()
    }

    pub fn push_shot(&mut self, r: ShotRecord) {
        self.push(Op::Create(r));
    }

    pub fn push_care(&mut self, c: CareRecord) {
        self.push(Op::Care(c));
    }

    /// Correct the bean of a shot. Folded into the shot's `Create` if that has
    /// not been uploaded; otherwise replaces an earlier queued correction.
    pub fn set_bean(&mut self, id: &ShotId, bean_id: Option<String>) {
        for op in self.ops.iter_mut() {
            match op {
                Op::Create(r) if &r.id == id => {
                    r.bean_id = bean_id;
                    return;
                }
                Op::SetBean { id: i, bean_id: b } if i == id => {
                    *b = bean_id;
                    return;
                }
                _ => {}
            }
        }
        self.push(Op::SetBean { id: id.clone(), bean_id });
    }

    /// Record the final yield. Folded into the unsent `Create` if there is one.
    pub fn set_yield(&mut self, id: &ShotId, yield_dg: u16) {
        for op in self.ops.iter_mut() {
            match op {
                Op::Create(r) if &r.id == id => {
                    r.yield_dg = Some(yield_dg);
                    return;
                }
                Op::SetYield { id: i, yield_dg: y } if *i == *id => {
                    *y = yield_dg;
                    return;
                }
                _ => {}
            }
        }
        self.push(Op::SetYield { id: id.clone(), yield_dg });
    }

    /// Most curves kept unsent: the whole queue is rewritten on every change,
    /// and a curve is ~1 KB. Past this the oldest curve goes, never a shot.
    pub const MAX_CURVES: usize = 20;

    /// Queue a shot's weight curve (after its `Create`).
    pub fn set_curve(&mut self, id: &ShotId, curve: CurveData) {
        let curves = self.ops.iter().filter(|o| matches!(o, Op::SetCurve { .. })).count();
        if curves >= Self::MAX_CURVES {
            if let Some(i) = self.ops.iter().position(|o| matches!(o, Op::SetCurve { .. })) {
                self.ops.remove(i);
            }
        }
        self.push(Op::SetCurve { id: id.clone(), curve });
    }

    fn push(&mut self, op: Op) {
        if self.ops.len() >= Self::CAPACITY {
            self.ops.remove(0);
        }
        self.ops.push(op);
    }

    /// The next operation to send, if it is time.
    pub fn next(&self, now: Ms) -> Option<&Op> {
        (now >= self.retry_at).then(|| self.ops.first()).flatten()
    }

    /// The server accepted the first operation (2xx; a repeated POST of the
    /// same shot answers 200, see docs/hub-api.md).
    pub fn ack(&mut self) {
        if !self.ops.is_empty() {
            self.ops.remove(0);
        }
        self.failures = 0;
        self.retry_at = 0;
    }

    /// The upload failed (network or 5xx): back off.
    pub fn failed(&mut self, now: Ms) {
        self.failures = self.failures.saturating_add(1);
        let shift = (self.failures - 1).min(16);
        let delay = (BACKOFF_MIN_MS << shift).min(BACKOFF_MAX_MS);
        self.retry_at = now + delay;
    }

    /// The server rejected the first operation for good (400, 404, 409):
    /// drop it so it does not block the rest.
    pub fn reject(&mut self) {
        self.ack();
    }

    /// Retry right away (the server came back).
    pub fn retry_now(&mut self) {
        self.retry_at = 0;
    }

    // ---- persistence ----

    const MAGIC: &'static [u8; 4] = b"PLQ1";

    pub fn encode(&self) -> Vec<u8> {
        let mut w = Writer(Vec::new());
        w.0.extend_from_slice(Self::MAGIC);
        w.u32(self.ops.len() as u32);
        for op in &self.ops {
            match op {
                Op::Create(r) => {
                    // Tag 5 only with pre-brewing, 6 (with a flags byte) only with
                    // the boiler or the source, so a queue without them stays
                    // readable by older firmware (a rollback). The source is
                    // two flag bits with no bytes after them: firmware that
                    // knows tag 6 (0.1.5x on) ignores bits it does not know.
                    w.u8(match (r.pre_brew, r.boiler, r.source) {
                        (_, Some(_), _) | (_, _, Some(_)) => 6,
                        (Some(_), None, None) => 5,
                        (None, None, None) => 1,
                    });
                    w.str(r.id.as_str());
                    w.opt_i64(r.started_at);
                    w.u32(r.duration_ds);
                    w.opt_u16(r.yield_dg);
                    w.opt_u16(r.target_g);
                    w.opt_str(r.bean_id.as_deref());
                    w.u8(match r.stopped_by {
                        StoppedBy::Stopper => 0,
                        StoppedBy::Paddle => 1,
                        StoppedBy::Hub => 2,
                    });
                    if r.boiler.is_some() || r.source.is_some() {
                        w.u8(u8::from(r.pre_brew.is_some())
                            | if r.boiler.is_some() { FLAG_BOILER } else { 0 }
                            | match r.source {
                                Some(ShotSource::Hub) => FLAG_SOURCE | FLAG_SOURCE_HUB,
                                Some(ShotSource::Paddle) => FLAG_SOURCE,
                                None => 0,
                            });
                    }
                    if let Some(p) = r.pre_brew {
                        w.u16(p.in_ds);
                        w.u16(p.out_ds);
                    }
                    if let Some(b) = r.boiler {
                        w.u16(b.current_dc);
                        w.u16(b.target_dc);
                    }
                }
                Op::SetBean { id, bean_id } => {
                    w.u8(2);
                    w.str(id.as_str());
                    w.opt_str(bean_id.as_deref());
                }
                Op::SetYield { id, yield_dg } => {
                    w.u8(3);
                    w.str(id.as_str());
                    w.u16(*yield_dg);
                }
                Op::SetCurve { id, curve } => {
                    w.u8(4);
                    w.str(id.as_str());
                    w.u16(curve.total);
                    w.u16(curve.samples.len() as u16);
                    for &(t, wt) in &curve.samples {
                        w.u16(t);
                        w.u16(wt as u16);
                    }
                }
                Op::Care(c) => {
                    w.u8(7);
                    w.str(c.id.as_str());
                    w.u8(match c.kind {
                        CareKind::Flush => 0,
                        CareKind::Backflush => 1,
                        CareKind::Detergent => 2,
                    });
                    w.opt_i64(c.at);
                    w.u8(c.cycles);
                    w.u16(c.duration_s);
                }
            }
        }
        w.0
    }

    /// Decode a stored queue. Corrupt or unknown data gives an error, so the
    /// caller can keep the bytes aside instead of silently losing shots.
    pub fn decode(data: &[u8]) -> Result<Queue, DecodeError> {
        let mut r = Reader { d: data, i: 0 };
        if r.take(4)? != Self::MAGIC {
            return Err(DecodeError::BadHeader);
        }
        let n = r.u32()? as usize;
        let mut ops = Vec::with_capacity(n.min(Self::CAPACITY));
        for _ in 0..n {
            let tag = r.u8()?;
            let op = match tag {
                1 | 5 | 6 => {
                    let mut rec = ShotRecord {
                    id: r.id()?,
                    started_at: r.opt_i64()?,
                    duration_ds: r.u32()?,
                    yield_dg: r.opt_u16()?,
                    target_g: r.opt_u16()?,
                    bean_id: r.opt_str()?,
                    stopped_by: match r.u8()? {
                        0 => StoppedBy::Stopper,
                        1 => StoppedBy::Paddle,
                        2 => StoppedBy::Hub,
                        _ => return Err(DecodeError::Invalid),
                    },
                    source: None,
                    pre_brew: None,
                    boiler: None,
                    };
                    let flags = match tag {
                        5 => 1,
                        6 => r.u8()?,
                        _ => 0,
                    };
                    if flags & 1 != 0 {
                        rec.pre_brew = Some(PreBrew { in_ds: r.u16()?, out_ds: r.u16()? });
                    }
                    if flags & FLAG_SOURCE != 0 {
                        rec.source = Some(if flags & FLAG_SOURCE_HUB != 0 { ShotSource::Hub } else { ShotSource::Paddle });
                    }
                    if flags & FLAG_BOILER != 0 {
                        rec.boiler = Some(BoilerTemp { current_dc: r.u16()?, target_dc: r.u16()? });
                    }
                    Op::Create(rec)
                }
                2 => Op::SetBean { id: r.id()?, bean_id: r.opt_str()? },
                3 => Op::SetYield { id: r.id()?, yield_dg: r.u16()? },
                4 => {
                    let id = r.id()?;
                    let total = r.u16()?;
                    let n = r.u16()? as usize;
                    if n > crate::curve::MAX_SAMPLES {
                        return Err(DecodeError::Invalid);
                    }
                    let mut samples = Vec::with_capacity(n);
                    for _ in 0..n {
                        samples.push((r.u16()?, r.u16()? as i16));
                    }
                    Op::SetCurve { id, curve: CurveData { samples, total } }
                }
                7 => {
                    let id = r.id()?;
                    let kind = match r.u8()? {
                        0 => CareKind::Flush,
                        1 => CareKind::Backflush,
                        2 => CareKind::Detergent,
                        _ => return Err(DecodeError::Invalid),
                    };
                    Op::Care(CareRecord { id, kind, at: r.opt_i64()?, cycles: r.u8()?, duration_s: r.u16()? })
                }
                _ => return Err(DecodeError::Invalid),
            };
            ops.push(op);
        }
        if r.i != data.len() {
            return Err(DecodeError::Invalid);
        }
        Ok(Queue { ops, failures: 0, retry_at: 0 })
    }

    pub fn load<S: QueueStore>(store: &mut S) -> Result<Queue, LoadError<S::Error>> {
        match store.load().map_err(LoadError::Store)? {
            None => Ok(Queue::new()),
            Some(bytes) => Queue::decode(&bytes).map_err(LoadError::Decode),
        }
    }

    pub fn save<S: QueueStore>(&self, store: &mut S) -> Result<(), S::Error> {
        store.save(&self.encode())
    }
}

// Tag 6's flags byte: bit 0 pre-brewing (4 bytes follow), bit 1 the boiler
// (4 bytes follow), bit 2 the source is known, bit 3 it was the hub. Bits 2
// and 3 add no bytes, so 0.1.63 and older read the record (without a source).
const FLAG_BOILER: u8 = 2;
const FLAG_SOURCE: u8 = 4;
const FLAG_SOURCE_HUB: u8 = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DecodeError {
    BadHeader,
    Truncated,
    Invalid,
}

#[derive(Debug)]
pub enum LoadError<E> {
    Store(E),
    Decode(DecodeError),
}

struct Writer(Vec<u8>);

impl Writer {
    fn u8(&mut self, v: u8) {
        self.0.push(v);
    }
    fn u16(&mut self, v: u16) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn u32(&mut self, v: u32) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn str(&mut self, s: &str) {
        let b = &s.as_bytes()[..s.len().min(u16::MAX as usize)];
        self.u16(b.len() as u16);
        self.0.extend_from_slice(b);
    }
    fn opt_u16(&mut self, v: Option<u16>) {
        match v {
            Some(v) => {
                self.u8(1);
                self.u16(v);
            }
            None => self.u8(0),
        }
    }
    fn opt_i64(&mut self, v: Option<i64>) {
        match v {
            Some(v) => {
                self.u8(1);
                self.0.extend_from_slice(&v.to_le_bytes());
            }
            None => self.u8(0),
        }
    }
    fn opt_str(&mut self, v: Option<&str>) {
        match v {
            Some(s) => {
                self.u8(1);
                self.str(s);
            }
            None => self.u8(0),
        }
    }
}

struct Reader<'a> {
    d: &'a [u8],
    i: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], DecodeError> {
        let s = self.d.get(self.i..self.i + n).ok_or(DecodeError::Truncated)?;
        self.i += n;
        Ok(s)
    }
    fn u8(&mut self) -> Result<u8, DecodeError> {
        Ok(self.take(1)?[0])
    }
    fn u16(&mut self) -> Result<u16, DecodeError> {
        Ok(u16::from_le_bytes(self.take(2)?.try_into().unwrap_or_default()))
    }
    fn u32(&mut self) -> Result<u32, DecodeError> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap_or_default()))
    }
    fn str(&mut self) -> Result<String, DecodeError> {
        let n = self.u16()? as usize;
        String::from_utf8(self.take(n)?.to_vec()).map_err(|_| DecodeError::Invalid)
    }
    fn id(&mut self) -> Result<ShotId, DecodeError> {
        ShotId::parse(&self.str()?).ok_or(DecodeError::Invalid)
    }
    fn flag(&mut self) -> Result<bool, DecodeError> {
        match self.u8()? {
            0 => Ok(false),
            1 => Ok(true),
            _ => Err(DecodeError::Invalid),
        }
    }
    fn opt_u16(&mut self) -> Result<Option<u16>, DecodeError> {
        Ok(if self.flag()? { Some(self.u16()?) } else { None })
    }
    fn opt_i64(&mut self) -> Result<Option<i64>, DecodeError> {
        Ok(if self.flag()? { Some(i64::from_le_bytes(self.take(8)?.try_into().unwrap_or_default())) } else { None })
    }
    fn opt_str(&mut self) -> Result<Option<String>, DecodeError> {
        Ok(if self.flag()? { Some(self.str()?) } else { None })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(n: u8) -> ShotId {
        ShotId::from_random([n; 16])
    }

    #[test]
    fn the_boiler_survives_a_restart_with_and_without_pre_brewing() {
        let b = Some(BoilerTemp { current_dc: 925, target_dc: 930 });
        let mut q = Queue::default();
        q.push_shot(ShotRecord { boiler: b, ..shot(1, None) });
        q.push_shot(ShotRecord { boiler: b, pre_brew: Some(PreBrew { in_ds: 15, out_ds: 30 }), ..shot(2, None) });
        q.push_shot(shot(3, None));
        let enc = q.encode();
        // Without the boiler the tags stay 1 and 5 (older firmware reads them).
        let back = Queue::decode(&enc).unwrap();
        assert_eq!(back, q);
        let mut plain = Queue::default();
        plain.push_shot(shot(3, None));
        assert_eq!(plain.encode()[8], 1);
    }

    #[test]
    fn pre_brew_survives_a_restart_and_old_queues_still_read() {
        let mut q = Queue::new();
        q.push_shot(ShotRecord { pre_brew: Some(PreBrew { in_ds: 15, out_ds: 30 }), ..shot(1, None) });
        q.push_shot(shot(2, None));
        let bytes = q.encode();
        let back = Queue::decode(&bytes).unwrap();
        assert_eq!(back.encode(), bytes);
        // Without pre-brewing the record is written as before (tag 1).
        let mut old = Queue::new();
        old.push_shot(shot(3, None));
        assert_eq!(old.encode()[8], 1);
    }

    #[test]
    fn curves_round_trip_and_never_crowd_out_shots() {
        let mut q = Queue::new();
        q.push_shot(shot(1, None));
        let c = CurveData { samples: vec![(1, 0), (2, -3), (3, 12)], total: 4 };
        q.set_curve(&id(1), c.clone());
        let d = Queue::decode(&q.encode()).unwrap();
        assert_eq!(d.ops, q.ops);
        for n in 0..(Queue::MAX_CURVES as u8 + 5) {
            q.set_curve(&id(n), c.clone());
        }
        assert_eq!(q.ops.iter().filter(|o| matches!(o, Op::SetCurve { .. })).count(), Queue::MAX_CURVES);
        assert_eq!(q.queued_shots(), 1, "the shot stays");
    }

    fn shot(n: u8, bean: Option<&str>) -> ShotRecord {
        ShotRecord {
            pre_brew: None,
            boiler: None,
            id: id(n),
            started_at: Some(1_790_000_000 + n as i64),
            duration_ds: 286,
            yield_dg: Some(362),
            target_g: Some(36),
            bean_id: bean.map(Into::into),
            stopped_by: StoppedBy::Stopper,
            source: None,
        }
    }

    #[test]
    fn the_source_survives_a_restart() {
        let b = Some(BoilerTemp { current_dc: 925, target_dc: 930 });
        let mut q = Queue::new();
        q.push_shot(ShotRecord { source: Some(ShotSource::Hub), ..shot(1, None) });
        q.push_shot(ShotRecord { source: Some(ShotSource::Paddle), stopped_by: StoppedBy::Paddle, ..shot(2, None) });
        q.push_shot(ShotRecord { source: Some(ShotSource::Paddle), boiler: b, pre_brew: Some(PreBrew { in_ds: 15, out_ds: 30 }), ..shot(3, None) });
        q.push_shot(ShotRecord { source: Some(ShotSource::Hub), boiler: b, ..shot(4, None) });
        let bytes = q.encode();
        assert_eq!(bytes[8], 6, "a source makes it tag 6");
        assert_eq!(Queue::decode(&bytes).unwrap(), q);
    }

    #[test]
    fn a_record_with_a_source_reads_as_before_without_its_bits() {
        // Firmware 0.1.63 and older look only at bits 0 and 1 of tag 6's flags:
        // with bits 2 and 3 cleared, the same bytes decode to the record without
        // a source, nothing left over. That is what a rollback sees.
        let b = Some(BoilerTemp { current_dc: 925, target_dc: 930 });
        let rec = ShotRecord { source: Some(ShotSource::Hub), boiler: b, pre_brew: Some(PreBrew { in_ds: 15, out_ds: 30 }), ..shot(1, Some("b1")) };
        let mut q = Queue::new();
        q.push_shot(rec.clone());
        let mut bytes = q.encode();
        // magic 4, count 4, tag 1, id (2 + 15), started_at 9, duration 4,
        // yield 3, target 3, bean (1 + 2 + 2), stopped_by 1: then the flags.
        let flags = 8 + 1 + 17 + 9 + 4 + 3 + 3 + 5 + 1;
        assert_eq!(bytes[flags], 1 | FLAG_BOILER | FLAG_SOURCE | FLAG_SOURCE_HUB);
        bytes[flags] &= 3;
        let old = Queue::decode(&bytes).unwrap();
        assert_eq!(old.ops, vec![Op::Create(ShotRecord { source: None, ..rec })]);
    }

    #[test]
    fn old_records_decode_without_a_source() {
        let mut q = Queue::new();
        q.push_shot(shot(1, None));
        q.push_shot(ShotRecord { boiler: Some(BoilerTemp { current_dc: 925, target_dc: 930 }), ..shot(2, None) });
        q.push_shot(ShotRecord { pre_brew: Some(PreBrew { in_ds: 15, out_ds: 30 }), ..shot(3, None) });
        let bytes = q.encode();
        // Tags 1, 6 (flags 2) and 5, as 0.1.63 writes them.
        assert_eq!(bytes[8], 1);
        let back = Queue::decode(&bytes).unwrap();
        assert!(back.ops.iter().all(|o| matches!(o, Op::Create(r) if r.source.is_none())));
        assert_eq!(back, q);
    }

    #[test]
    fn ids_are_pocketbase_shaped_and_distinct() {
        let a = ShotId::from_random([1; 16]);
        let b = ShotId::from_random([2; 16]);
        assert_eq!(a.as_str().len(), 15);
        assert!(ShotId::parse(a.as_str()).is_some());
        assert_ne!(a, b);
        assert_eq!(ShotId::parse("ABC"), None);
        assert_eq!(ShotId::parse("abcdefghijklmn_"), None);
    }

    #[test]
    fn correction_folds_into_unsent_shot() {
        let mut q = Queue::new();
        q.push_shot(shot(1, Some("gatomboya")));
        q.set_bean(&id(1), Some("santa".into()));
        assert_eq!(q.len(), 1);
        assert_eq!(q.next(0), Some(&Op::Create(shot(1, Some("santa")))));
    }

    #[test]
    fn correction_after_upload_becomes_a_patch_and_coalesces() {
        let mut q = Queue::new();
        q.push_shot(shot(1, Some("gatomboya")));
        q.ack(); // uploaded
        q.set_bean(&id(1), Some("santa".into()));
        q.set_bean(&id(1), Some("kigeyo".into()));
        assert_eq!(q.len(), 1);
        assert_eq!(q.next(0), Some(&Op::SetBean { id: id(1), bean_id: Some("kigeyo".into()) }));
    }

    #[test]
    fn late_yield_folds_into_unsent_shot_or_becomes_a_patch() {
        let mut q = Queue::new();
        q.push_shot(ShotRecord { yield_dg: None, ..shot(1, None) });
        q.set_yield(&id(1), 361);
        assert!(matches!(q.next(0), Some(Op::Create(r)) if r.yield_dg == Some(361)));
        q.ack();
        q.set_yield(&id(1), 362);
        q.set_yield(&id(1), 363);
        assert_eq!(q.len(), 1);
        assert_eq!(q.next(0), Some(&Op::SetYield { id: id(1), yield_dg: 363 }));
        assert_eq!(q.queued_shots(), 0);
    }

    #[test]
    fn order_is_kept_and_backoff_grows() {
        let mut q = Queue::new();
        q.push_shot(shot(1, None));
        q.push_shot(shot(2, None));
        assert_eq!(q.next(0).map(Op::shot_id), Some(&id(1)));
        q.failed(1_000);
        assert_eq!(q.next(5_999), None);
        assert!(q.next(6_000).is_some());
        q.failed(6_000);
        assert_eq!(q.next(15_999), None); // 10 s
        for _ in 0..20 {
            q.failed(0);
        }
        assert!(q.next(300_000).is_some()); // capped at 5 min
        q.ack();
        assert_eq!(q.next(0).map(Op::shot_id), Some(&id(2)));
        assert_eq!(q.queued_shots(), 1);
    }

    #[test]
    fn retry_now_skips_the_wait() {
        let mut q = Queue::new();
        q.push_shot(shot(1, None));
        q.failed(0);
        assert_eq!(q.next(10), None);
        q.retry_now();
        assert!(q.next(10).is_some());
    }

    #[test]
    fn full_queue_drops_the_oldest() {
        let mut q = Queue::new();
        for n in 0..=Queue::CAPACITY {
            let mut r = shot(0, None);
            r.id = ShotId::from_random((n as u128).to_le_bytes());
            q.push_shot(r);
        }
        assert_eq!(q.len(), Queue::CAPACITY);
        assert_eq!(q.next(0).map(|o| o.shot_id().clone()), Some(ShotId::from_random(1u128.to_le_bytes())));
    }

    #[test]
    fn encode_decode_roundtrip() {
        let mut q = Queue::new();
        q.push_shot(shot(1, Some("gatomboya")));
        q.push_shot(ShotRecord { started_at: None, yield_dg: None, target_g: None, bean_id: None, stopped_by: StoppedBy::Paddle, ..shot(2, None) });
        q.push_shot(ShotRecord { stopped_by: StoppedBy::Hub, ..shot(3, None) });
        q.set_bean(&id(9), None);
        q.set_yield(&id(8), 355);
        q.push_care(CareRecord { id: id(7), kind: CareKind::Detergent, at: Some(1_795_990_000), cycles: 8, duration_s: 150 });
        q.push_care(CareRecord { id: id(6), kind: CareKind::Flush, at: None, cycles: 1, duration_s: 2 });
        let bytes = q.encode();
        assert_eq!(Queue::decode(&bytes), Ok(q.clone()));
        assert_eq!(q.queued_shots(), 3, "care runs are not shots");
    }

    #[test]
    fn corrupt_data_is_an_error() {
        let mut q = Queue::new();
        q.push_shot(shot(1, Some("x")));
        let bytes = q.encode();
        assert_eq!(Queue::decode(&bytes[..bytes.len() - 1]), Err(DecodeError::Truncated));
        assert_eq!(Queue::decode(b"NOPE\0\0\0\0"), Err(DecodeError::BadHeader));
        let mut extra = bytes.clone();
        extra.push(0);
        assert_eq!(Queue::decode(&extra), Err(DecodeError::Invalid));
    }

    #[derive(Default)]
    struct MemStore(Option<Vec<u8>>);

    impl QueueStore for MemStore {
        type Error = ();
        fn load(&mut self) -> Result<Option<Vec<u8>>, ()> {
            Ok(self.0.clone())
        }
        fn save(&mut self, data: &[u8]) -> Result<(), ()> {
            self.0 = Some(data.to_vec());
            Ok(())
        }
    }

    #[test]
    fn load_and_save_through_a_store() {
        let mut store = MemStore::default();
        assert_eq!(Queue::load(&mut store).unwrap(), Queue::new());
        let mut q = Queue::new();
        q.push_shot(shot(3, Some("kigeyo")));
        q.save(&mut store).unwrap();
        assert_eq!(Queue::load(&mut store).unwrap(), q);
    }
}
