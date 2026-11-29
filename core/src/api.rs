//! The hub API (docs/hub-api.md) as pure functions: JSON in and out, the
//! status-code mapping for the offline queue and the SSE line parser. The
//! firmware only moves bytes over HTTP. Updates: `update`.

use serde::{Deserialize, Serialize};

use crate::beans::{Bean, PhonePick, Unix};
use crate::queue::{Op, StoppedBy};

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct StateBean {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub origin: String,
    pub target_g: u16,
    #[serde(default)]
    pub added_at: Option<Unix>,
    #[serde(default)]
    pub last_pulled_at: Option<Unix>,
    /// The bag's most recent shot time (tenths of a second).
    #[serde(default)]
    pub last_shot_ds: Option<u32>,
    /// Path of the bag image (`/hub/beans/{id}/image?v=…`); changes with every
    /// upload, `None` without one.
    #[serde(default)]
    pub image: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct StatePick {
    pub bean_id: String,
    #[serde(default)]
    pub at: Option<Unix>,
}

/// `GET /hub/state`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct HubState {
    pub version: String,
    pub server_time: Unix,
    #[serde(default)]
    pub tz_offset_s: i64,
    /// POSIX TZ rule (`crate::tz`), e.g. "CET-1CEST,M3.5.0,M10.5.0/3"; empty:
    /// use `tz_offset_s` (fixed, no summer time).
    #[serde(default)]
    pub tz: String,
    pub beans: Vec<StateBean>,
    #[serde(default)]
    pub pick: Option<StatePick>,
    /// The espresso machine this hub is assigned to (`docs/hub-api.md`).
    #[serde(default)]
    pub machine: Option<StateMachine>,
    /// "Get logs" on the server (unix seconds), or null: the hub sends its
    /// log once per new value (`POST /hub/logs`, `docs/hub-api.md`).
    #[serde(default)]
    pub logs_wanted: Option<Unix>,
}

#[derive(Clone, PartialEq, Eq, Deserialize)]
pub struct StateMachine {
    /// The Micra's Bluetooth token (`docs/micra.md`); never logged.
    #[serde(default)]
    pub ble_token: Option<String>,
    /// Pre-brewing / pre-infusion through the server (`crate::preext`), kept
    /// raw here (`HubState` is `Eq`; the numbers are floats).
    #[serde(default)]
    pub pre_extraction: serde_json::Value,
}

/// Never prints the token.
impl std::fmt::Debug for StateMachine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(if self.ble_token.is_some() { "StateMachine { ble_token: <set> }" } else { "StateMachine { ble_token: None }" })
    }
}

impl HubState {
    pub fn parse(json: &[u8]) -> Result<HubState, serde_json::Error> {
        serde_json::from_slice(json)
    }

    /// The Micra's token, if the server has one: printable ASCII, not empty.
    pub fn micra_token(&self) -> Option<String> {
        let t = self.machine.as_ref()?.ble_token.as_deref()?.trim();
        (!t.is_empty() && t.len() <= 128 && t.bytes().all(|b| (0x21..0x7f).contains(&b))).then(|| t.to_owned())
    }

    /// Pre-brewing / pre-infusion, if the server has a La Marzocco login.
    pub fn pre_extraction(&self) -> Option<crate::preext::PreExtraction> {
        crate::preext::PreExtraction::from_json(&self.machine.as_ref()?.pre_extraction)
    }

    pub fn beans(&self) -> Vec<Bean> {
        self.beans
            .iter()
            .map(|b| Bean {
                id: b.id.clone(),
                name: b.name.clone(),
                origin: b.origin.clone(),
                target_g: b.target_g,
                added_at: b.added_at.unwrap_or(0),
                last_pulled_at: b.last_pulled_at,
                last_shot_ds: b.last_shot_ds,
            })
            .collect()
    }

    /// (bean id, image path) for every bean with a bag image.
    pub fn images(&self) -> Vec<(String, String)> {
        self.beans.iter().filter_map(|b| Some((b.id.clone(), b.image.clone()?))).collect()
    }

    pub fn pick(&self) -> Option<PhonePick> {
        self.pick.as_ref().map(|p| PhonePick { bean_id: p.bean_id.clone(), at: p.at.unwrap_or(0) })
    }
}

#[derive(Serialize)]
struct ShotBody<'a> {
    id: &'a str,
    started_at: Option<i64>,
    duration_ds: u32,
    yield_dg: Option<u16>,
    target_g: Option<u16>,
    bean_id: Option<&'a str>,
    stopped_by: &'static str,
    /// Seconds: `{"in": 1.5, "out": 3.0}`; left out when off or not known.
    #[serde(skip_serializing_if = "Option::is_none")]
    pre_brew: Option<serde_json::Value>,
    /// °C: `{"current": 92.5, "target": 93.0}`; left out when not known.
    #[serde(skip_serializing_if = "Option::is_none")]
    boiler: Option<serde_json::Value>,
}

/// An HTTP request for a queued operation: method, path, JSON body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    pub method: Method,
    pub path: String,
    pub body: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Method {
    Post,
    Patch,
}

pub fn request(op: &Op) -> Request {
    match op {
        Op::Create(r) => {
            let body = ShotBody {
                id: r.id.as_str(),
                started_at: r.started_at,
                duration_ds: r.duration_ds,
                yield_dg: r.yield_dg,
                target_g: r.target_g,
                bean_id: r.bean_id.as_deref(),
                stopped_by: match r.stopped_by {
                    StoppedBy::Stopper => "stopper",
                    StoppedBy::Paddle => "paddle",
                    StoppedBy::Hub => "hub",
                },
                pre_brew: r.pre_brew.map(|p| serde_json::json!({ "in": f64::from(p.in_ds) / 10.0, "out": f64::from(p.out_ds) / 10.0 })),
                boiler: r.boiler.map(|b| serde_json::json!({ "current": f64::from(b.current_dc) / 10.0, "target": f64::from(b.target_dc) / 10.0 })),
            };
            Request { method: Method::Post, path: "/hub/shots".into(), body: serde_json::to_string(&body).unwrap_or_default() }
        }
        Op::SetBean { id, bean_id } => Request {
            method: Method::Patch,
            path: format!("/hub/shots/{id}"),
            body: serde_json::json!({ "bean_id": bean_id }).to_string(),
        },
        Op::SetYield { id, yield_dg } => Request {
            method: Method::Patch,
            path: format!("/hub/shots/{id}"),
            body: serde_json::json!({ "yield_dg": yield_dg }).to_string(),
        },
        // `samples_total`: how many the ShotStopper sent, so the server can
        // show "x of y" (lost over Bluetooth otherwise).
        Op::SetCurve { id, curve } => Request {
            method: Method::Patch,
            path: format!("/hub/shots/{id}"),
            body: serde_json::json!({ "samples": curve.samples, "samples_total": curve.total }).to_string(),
        },
    }
}

/// What the queue does with a response (docs/hub-api.md).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// 2xx: done.
    Ack,
    /// 400, 404, 409: the server will never accept it; drop it.
    Reject,
    /// 401/403: the token is wrong; keep the shot, stop syncing.
    Unauthorized,
    /// Network error, 5xx, anything else: retry with back-off.
    Retry,
}

pub fn outcome(status: Option<u16>) -> Outcome {
    match status {
        Some(200..=299) => Outcome::Ack,
        Some(400 | 404 | 409 | 422) => Outcome::Reject,
        Some(401 | 403) => Outcome::Unauthorized,
        _ => Outcome::Retry,
    }
}

/// Server-sent events: feed lines, get the `data` of each `state` event.
#[derive(Debug, Default)]
pub struct Sse {
    event: Option<String>,
    data: String,
}

impl Sse {
    /// One line (without the newline). Returns `Some(data)` when an event ends.
    pub fn line(&mut self, line: &str) -> Option<(String, String)> {
        let line = line.strip_suffix('\r').unwrap_or(line);
        if line.is_empty() {
            let ev = self.event.take().unwrap_or_else(|| "message".into());
            let data = core::mem::take(&mut self.data);
            return (!data.is_empty()).then_some((ev, data));
        }
        if line.starts_with(':') {
            return None; // comment / ping
        }
        let (field, value) = line.split_once(':').map_or((line, ""), |(f, v)| (f, v.strip_prefix(' ').unwrap_or(v)));
        match field {
            "event" => self.event = Some(value.to_owned()),
            "data" => {
                if !self.data.is_empty() {
                    self.data.push('\n');
                }
                self.data.push_str(value);
            }
            _ => {}
        }
        None
    }
}

/// Host part of a server URL ("http://pull.local:8090" -> "pull.local").
pub fn host_of(url: &str) -> String {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    rest.split(['/', ':']).next().unwrap_or("").to_owned()
}

#[cfg(test)]
mod tests {

    #[test]
    fn logs_wanted_is_read_and_optional() {
        let with = br#"{"version":"v","server_time":1,"beans":[],"logs_wanted":1795873125}"#;
        assert_eq!(HubState::parse(with).unwrap().logs_wanted, Some(1795873125));
        let without = br#"{"version":"v","server_time":1,"beans":[],"logs_wanted":null}"#;
        assert_eq!(HubState::parse(without).unwrap().logs_wanted, None);
        let old = br#"{"version":"v","server_time":1,"beans":[]}"#;
        assert_eq!(HubState::parse(old).unwrap().logs_wanted, None);
    }

    use super::*;
    use crate::queue::{ShotId, ShotRecord};

    #[test]
    fn parses_the_documented_state() {
        let json = br#"{"version":"9f11","server_time":1795192232,"tz_offset_s":3600,"tz":"CET-1CEST,M3.5.0,M10.5.0/3",
            "beans":[{"id":"b1","name":"Gatomboya","origin":"Kenya, washed","target_g":36,"added_at":1795100000,"last_pulled_at":null,
                      "image":"/hub/beans/b1/image?v=gatomboya_cut_x1.png"},
                     {"id":"b2","name":"Kigeyo","origin":"","target_g":38,"added_at":1795100000,"last_pulled_at":null,"image":null}],
            "pick":{"bean_id":"b1","at":1795158000},"firmware":"0.2.0"}"#;
        let s = HubState::parse(json).unwrap();
        assert_eq!(s.tz_offset_s, 3600);
        assert_eq!(s.tz, "CET-1CEST,M3.5.0,M10.5.0/3");
        let b = s.beans();
        assert_eq!((b[0].name.as_str(), b[0].target_g, b[0].last_pulled_at), ("Gatomboya", 36, None));
        assert_eq!(s.pick(), Some(PhonePick { bean_id: "b1".into(), at: 1795158000 }));
        assert_eq!(s.micra_token(), None);
        // "firmware" (an older backend's update hint) is ignored.
        assert_eq!(s.images(), vec![("b1".to_owned(), "/hub/beans/b1/image?v=gatomboya_cut_x1.png".to_owned())]);
    }

    #[test]
    fn tolerates_missing_optional_fields() {
        let s = HubState::parse(br#"{"version":"x","server_time":1,"beans":[],"pick":null}"#).unwrap();
        assert!(s.beans.is_empty() && s.pick.is_none());
    }

    #[test]
    fn requests_for_queue_ops() {
        let id = ShotId::parse("abcdefghij12345").unwrap();
        let r = request(&Op::Create(ShotRecord {
            id: id.clone(),
            started_at: Some(1790000000),
            duration_ds: 286,
            yield_dg: None,
            target_g: Some(36),
            bean_id: Some("b1".into()),
            stopped_by: StoppedBy::Stopper,
            pre_brew: None,
            boiler: None,
        }));
        assert_eq!(r.method, Method::Post);
        assert_eq!(r.path, "/hub/shots");
        let v: serde_json::Value = serde_json::from_str(&r.body).unwrap();
        assert_eq!(v["id"], "abcdefghij12345");
        assert_eq!(v["yield_dg"], serde_json::Value::Null);
        assert_eq!(v["stopped_by"], "stopper");
        assert!(v.get("pre_brew").is_none());
        assert!(v.get("boiler").is_none());
        let pb = request(&Op::Create(ShotRecord {
            id: id.clone(),
            started_at: None,
            duration_ds: 320,
            yield_dg: None,
            target_g: Some(36),
            bean_id: None,
            stopped_by: StoppedBy::Stopper,
            pre_brew: Some(crate::queue::PreBrew { in_ds: 15, out_ds: 30 }),
            boiler: Some(crate::queue::BoilerTemp { current_dc: 925, target_dc: 930 }),
        }));
        let v: serde_json::Value = serde_json::from_str(&pb.body).unwrap();
        assert_eq!(v["pre_brew"], serde_json::json!({"in": 1.5, "out": 3.0}));
        assert_eq!(v["boiler"], serde_json::json!({"current": 92.5, "target": 93.0}));
        let p = request(&Op::SetYield { id: id.clone(), yield_dg: 362 });
        assert_eq!((p.method, p.path.as_str(), p.body.as_str()), (Method::Patch, "/hub/shots/abcdefghij12345", r#"{"yield_dg":362}"#));
        let p = request(&Op::SetCurve { id: id.clone(), curve: crate::curve::CurveData { samples: vec![(1, 0), (2, -3)], total: 3 } });
        assert_eq!(p.body, r#"{"samples":[[1,0],[2,-3]],"samples_total":3}"#);
        let p = request(&Op::SetBean { id, bean_id: None });
        assert_eq!(p.body, r#"{"bean_id":null}"#);
    }

    #[test]
    fn status_mapping() {
        assert_eq!(outcome(Some(201)), Outcome::Ack);
        assert_eq!(outcome(Some(200)), Outcome::Ack);
        assert_eq!(outcome(Some(409)), Outcome::Reject);
        assert_eq!(outcome(Some(401)), Outcome::Unauthorized);
        assert_eq!(outcome(Some(503)), Outcome::Retry);
        assert_eq!(outcome(None), Outcome::Retry);
    }

    #[test]
    fn sse_events_and_pings() {
        let mut s = Sse::default();
        let mut got = Vec::new();
        for l in ["retry: 3000", "", "event: state", "data: {\"version\":\"a\"}", "", ": ping", "", "event: state", "data: {\"version\":\"b\"}\r", "\r"] {
            got.extend(s.line(l));
        }
        assert_eq!(got, vec![("state".into(), r#"{"version":"a"}"#.into()), ("state".into(), r#"{"version":"b"}"#.into())]);
    }

    #[test]
    fn hosts() {
        assert_eq!(host_of("http://pull.local:8090/x"), "pull.local");
        assert_eq!(host_of("https://10.0.0.2"), "10.0.0.2");
    }

    #[test]
    fn the_micra_token_is_read_and_never_printed() {
        let json = br#"{"version":"1","server_time":1,"beans":[],"machine":{"id":"m1","name":"Micra","ble_token":"AbC123xyz"}}"#;
        let s = HubState::parse(json).unwrap();
        assert_eq!(s.micra_token().as_deref(), Some("AbC123xyz"));
        assert!(!format!("{s:?}").contains("AbC123xyz"));
        let none = br#"{"version":"1","server_time":1,"beans":[],"machine":{"id":"m1","ble_token":null}}"#;
        assert_eq!(HubState::parse(none).unwrap().micra_token(), None);
        let bad = br#"{"version":"1","server_time":1,"beans":[],"machine":{"ble_token":"has space"}}"#;
        assert_eq!(HubState::parse(bad).unwrap().micra_token(), None);
    }
}
