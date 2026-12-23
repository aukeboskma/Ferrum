//! Topic names and JSON payloads.
//!
//! Kept small and flat on purpose, so that a camera system or any other simple
//! consumer can pick a field without knowing Skipper:
//!
//! ```json
//! {"v":72.1,"q":"good","t":"2026-12-18T11:40:00.123Z","u":"°C"}
//! ```

use chrono::{DateTime, SecondsFormat, Utc};
use serde_json::{json, Value as Json};
use skipper_alarms::{AlarmState, Phase, Transition};
use skipper_core::{Quality, Sample, Value};

/// Make one topic level safe: no `/`, `+`, `#`, control characters or spaces.
pub fn level(s: &str) -> String {
    let out: String = s
        .chars()
        .map(|c| match c {
            '/' | '+' | '#' | ' ' => '_',
            c if c.is_control() => '_',
            c => c,
        })
        .collect();
    if out.is_empty() {
        "_".into()
    } else {
        out
    }
}

/// Join a prefix and levels into a topic. Levels that contain `/` are split.
pub fn topic<'a>(prefix: &str, levels: impl IntoIterator<Item = &'a str>) -> String {
    let mut t: Vec<String> = prefix
        .split('/')
        .filter(|p| !p.is_empty())
        .map(level)
        .collect();
    for l in levels {
        t.extend(l.split('/').filter(|p| !p.is_empty()).map(level));
    }
    t.join("/")
}

pub fn time(ts: DateTime<Utc>) -> String {
    ts.to_rfc3339_opts(SecondsFormat::Millis, true)
}

/// A process value as plain JSON (numbers as numbers, REAL without float noise).
pub fn value(v: &Value) -> Json {
    match v {
        Value::Bool(b) => json!(b),
        Value::Byte(x) => json!(x),
        Value::Word(x) => json!(x),
        Value::DWord(x) => json!(x),
        Value::Int(x) => json!(x),
        Value::DInt(x) => json!(x),
        // f32 -> shortest decimal text -> f64, so 72.1 stays 72.1 (not 72.09999847).
        Value::Real(x) => x
            .to_string()
            .parse::<f64>()
            .ok()
            .and_then(serde_json::Number::from_f64)
            .map_or(Json::Null, Json::Number),
        Value::Char(c) => json!(c.to_string()),
        Value::String(s) => json!(s),
        Value::S5Time(ms) | Value::TimeOfDay(ms) => json!(ms),
        Value::Time(ms) => json!(ms),
        Value::Date(d) => json!(d.to_string()),
        Value::DateTime(d) => json!(d.format("%Y-%m-%dT%H:%M:%S%.3f").to_string()),
    }
}

/// `good`, `uncertain`, `initial` or `bad`, plus the reason when bad.
fn quality(q: &Quality) -> (&'static str, Option<Json>) {
    match q {
        Quality::Good => ("good", None),
        Quality::Uncertain => ("uncertain", None),
        Quality::Initial => ("initial", None),
        Quality::Bad(r) => ("bad", serde_json::to_value(r).ok()),
    }
}

/// Payload of a value topic. Written by hand so the fields keep this order
/// (`v` first), which is easier to read on a camera overlay or in a debugger.
pub fn sample(s: &Sample, unit: Option<&str>) -> Vec<u8> {
    let v = s.value.as_ref().map_or(Json::Null, value);
    let (q, reason) = quality(&s.quality);
    let mut out = format!(r#"{{"v":{v},"q":"{q}""#);
    if let Some(r) = reason {
        out.push_str(&format!(r#","r":{r}"#));
    }
    out.push_str(&format!(r#","t":"{}""#, time(s.timestamp)));
    if let Some(u) = unit {
        out.push_str(&format!(r#","u":{}"#, Json::from(u)));
    }
    out.push('}');
    out.into_bytes()
}

fn phase(p: Phase) -> (&'static str, bool, bool) {
    match p {
        Phase::ActiveUnacked => ("active_unacked", true, false),
        Phase::ActiveAcked => ("active_acked", true, true),
        Phase::ReturnedUnacked => ("returned_unacked", false, false),
    }
}

/// Retained state of one alarm; `None` = the alarm is normal (not in the list).
pub fn alarm_state(tag: &str, alarm: &str, s: Option<&AlarmState>, now: DateTime<Utc>) -> Vec<u8> {
    let j = match s {
        Some(s) => {
            let (state, active, acked) = phase(s.phase);
            let mut j = json!({
                "tag": tag, "alarm": alarm, "state": state, "active": active, "acked": acked,
                "prio": s.priority, "msg": s.message, "value": s.value,
                "raised": time(s.raised_at), "t": time(s.changed_at), "by": s.acked_by,
            });
            if let Some(u) = s.shelved_until {
                j["shelved_until"] = json!(time(u));
            }
            j
        }
        None => json!({
            "tag": tag, "alarm": alarm, "state": "normal", "active": false, "acked": true,
            "t": time(now),
        }),
    };
    j.to_string().into_bytes()
}

/// One alarm transition for the event stream (not retained).
pub fn alarm_event(t: &Transition, topic: &str) -> Vec<u8> {
    json!({
        "tag": t.tag.as_ref(), "alarm": t.alarm, "event": t.event.as_str(), "prio": t.priority,
        "msg": t.message, "value": t.value, "by": t.user, "t": time(t.ts), "topic": topic,
        "reason": t.reason, "until": t.until.map(time),
    })
    .to_string()
    .into_bytes()
}

/// Retained overview: counts and the most urgent alarms, for a simple status tile.
/// Shelved alarms only count under `shelved`.
/// `classes`: highest priority number of each class; `prio` has the count per class.
pub fn alarm_summary(
    all: &[AlarmState],
    classes: &[u16],
    now: DateTime<Utc>,
    max: usize,
) -> Vec<u8> {
    let list: Vec<&AlarmState> = all.iter().filter(|a| a.shelved_until.is_none()).collect();
    let active = list
        .iter()
        .filter(|a| a.phase != Phase::ReturnedUnacked)
        .count();
    let unacked = list
        .iter()
        .filter(|a| a.phase != Phase::ActiveAcked)
        .count();
    let mut from = 0;
    let by_class: serde_json::Map<String, Json> = classes
        .iter()
        .enumerate()
        .map(|(i, to)| {
            let within = from + 1..=*to;
            from = *to;
            let n = list.iter().filter(|a| within.contains(&a.priority)).count();
            ((i + 1).to_string(), json!(n))
        })
        .collect();
    let top: Vec<Json> = list
        .iter()
        .take(max)
        .map(|a| {
            json!({ "tag": a.tag.as_ref(), "alarm": a.alarm, "state": phase(a.phase).0,
                    "prio": a.priority, "msg": a.message, "raised": time(a.raised_at) })
        })
        .collect();
    json!({
        "count": list.len(), "active": active, "unacked": unacked,
        "shelved": all.len() - list.len(),
        "prio": by_class,
        "top": top, "t": time(now),
    })
    .to_string()
    .into_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;
    use skipper_core::quality::BadReason;

    #[test]
    fn topics_are_safe() {
        assert_eq!(
            topic("zuivelfabriek", ["Ontvangst/Tank1", "Level"]),
            "zuivelfabriek/Ontvangst/Tank1/Level"
        );
        assert_eq!(topic("a/b/", ["x+y", "#", ""]), "a/b/x_y/_");
        assert_eq!(level("A B"), "A_B");
    }

    #[test]
    fn sample_payload() {
        let t = DateTime::from_timestamp(1_800_000_000, 123_000_000).unwrap_or_default();
        let s = Sample::good(Value::Real(72.1), t);
        let p = String::from_utf8(sample(&s, Some("°C"))).unwrap_or_default();
        assert_eq!(
            p,
            r#"{"v":72.1,"q":"good","t":"2027-01-15T08:00:00.123Z","u":"°C"}"#
        );
        let bad = Sample::bad(
            Some(Value::Bool(true)),
            Quality::Bad(BadReason::NotConnected),
            t,
        );
        let p = String::from_utf8(sample(&bad, None)).unwrap_or_default();
        assert_eq!(
            p,
            r#"{"v":true,"q":"bad","r":"not_connected","t":"2027-01-15T08:00:00.123Z"}"#
        );
        assert_eq!(value(&Value::Real(f32::NAN)), Json::Null);
    }
}
