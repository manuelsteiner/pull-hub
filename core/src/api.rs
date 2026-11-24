//! The hub API (docs/hub-api.md) as pure functions: JSON in and out, the
//! status-code mapping for the offline queue, the SSE line parser and the
//! version comparison for OTA. The firmware only moves bytes over HTTP.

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
    pub beans: Vec<StateBean>,
    #[serde(default)]
    pub pick: Option<StatePick>,
    #[serde(default)]
    pub firmware: Option<String>,
}

impl HubState {
    pub fn parse(json: &[u8]) -> Result<HubState, serde_json::Error> {
        serde_json::from_slice(json)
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

/// `GET /hub/firmware` (200).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Firmware {
    pub version: String,
    pub sha256: String,
    pub size: u64,
    #[serde(default)]
    pub notes: String,
    pub download: String,
}

impl Firmware {
    pub fn parse(json: &[u8]) -> Result<Firmware, serde_json::Error> {
        serde_json::from_slice(json)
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

/// "0.3.10" > "0.3.9"; non-numeric parts compare as 0.
pub fn is_newer(candidate: &str, current: &str) -> bool {
    let parse = |v: &str| -> Vec<u64> { v.trim_start_matches('v').split(['.', '-', '+']).map(|p| p.parse().unwrap_or(0)).collect() };
    let (a, b) = (parse(candidate), parse(current));
    for i in 0..a.len().max(b.len()) {
        let (x, y) = (a.get(i).copied().unwrap_or(0), b.get(i).copied().unwrap_or(0));
        if x != y {
            return x > y;
        }
    }
    false
}

/// Host part of a server URL ("http://pull.local:8090" -> "pull.local").
pub fn host_of(url: &str) -> String {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    rest.split(['/', ':']).next().unwrap_or("").to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::queue::{ShotId, ShotRecord};

    #[test]
    fn parses_the_documented_state() {
        let json = br#"{"version":"9f11","server_time":1795192232,"tz_offset_s":3600,
            "beans":[{"id":"b1","name":"Gatomboya","origin":"Kenya, washed","target_g":36,"added_at":1795100000,"last_pulled_at":null,
                      "image":"/hub/beans/b1/image?v=gatomboya_cut_x1.png"},
                     {"id":"b2","name":"Kigeyo","origin":"","target_g":38,"added_at":1795100000,"last_pulled_at":null,"image":null}],
            "pick":{"bean_id":"b1","at":1795158000},"firmware":"0.2.0"}"#;
        let s = HubState::parse(json).unwrap();
        assert_eq!(s.tz_offset_s, 3600);
        let b = s.beans();
        assert_eq!((b[0].name.as_str(), b[0].target_g, b[0].last_pulled_at), ("Gatomboya", 36, None));
        assert_eq!(s.pick(), Some(PhonePick { bean_id: "b1".into(), at: 1795158000 }));
        assert_eq!(s.firmware.as_deref(), Some("0.2.0"));
        assert_eq!(s.images(), vec![("b1".to_owned(), "/hub/beans/b1/image?v=gatomboya_cut_x1.png".to_owned())]);
    }

    #[test]
    fn tolerates_missing_optional_fields() {
        let s = HubState::parse(br#"{"version":"x","server_time":1,"beans":[],"pick":null}"#).unwrap();
        assert!(s.beans.is_empty() && s.pick.is_none() && s.firmware.is_none());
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
        }));
        assert_eq!(r.method, Method::Post);
        assert_eq!(r.path, "/hub/shots");
        let v: serde_json::Value = serde_json::from_str(&r.body).unwrap();
        assert_eq!(v["id"], "abcdefghij12345");
        assert_eq!(v["yield_dg"], serde_json::Value::Null);
        assert_eq!(v["stopped_by"], "stopper");
        let p = request(&Op::SetYield { id: id.clone(), yield_dg: 362 });
        assert_eq!((p.method, p.path.as_str(), p.body.as_str()), (Method::Patch, "/hub/shots/abcdefghij12345", r#"{"yield_dg":362}"#));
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
    fn versions() {
        assert!(is_newer("0.3.10", "0.3.9"));
        assert!(is_newer("1.0.0", "0.9.9"));
        assert!(!is_newer("0.3.1", "0.3.1"));
        assert!(!is_newer("0.3.0", "0.3.1"));
        assert!(is_newer("v0.4", "0.3.9"));
        assert_eq!(host_of("http://pull.local:8090/x"), "pull.local");
        assert_eq!(host_of("https://10.0.0.2"), "10.0.0.2");
    }
}
