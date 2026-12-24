//! Values of tags on their way to the script host and back.

use crate::api::Live;
use serde_json::{json, Map, Value as Json};
use skipper_core::quality::BadReason;
use skipper_core::{Quality, Sample, Value};

/// As a Python value: a whole number stays one, so that `me.Count + 1` can be written back.
pub fn plain(v: &Value) -> Json {
    match v {
        Value::Byte(v) => json!(v),
        Value::Word(v) => json!(v),
        Value::DWord(v) => json!(v),
        Value::Int(v) => json!(v),
        Value::DInt(v) | Value::Time(v) => json!(v),
        Value::S5Time(v) | Value::TimeOfDay(v) => json!(v),
        other => crate::api::plain(other),
    }
}

/// Text form of a JSON value as written by a script, for `Value::parse_as`.
pub fn value_text(v: &Json) -> String {
    let whole = |f: &f64| f.fract() == 0.0 && f.abs() < 1e15;
    match v {
        Json::String(s) => s.clone(),
        // `6.0` is what a calculation gives, and fits in an INT.
        Json::Number(n) if n.is_f64() => match n.as_f64().filter(whole) {
            Some(f) => (f as i64).to_string(),
            None => n.to_string(),
        },
        other => other.to_string(),
    }
}

/// What `quality()` gives in a script.
fn quality(q: &Quality) -> &'static str {
    match q {
        Quality::Good => "good",
        Quality::Uncertain => "uncertain",
        Quality::Initial => "initial",
        Quality::Bad(BadReason::NotConnected) => "not_connected",
        Quality::Bad(BadReason::CommFailure) => "comm_failure",
        Quality::Bad(BadReason::DeviceFailure) => "device_failure",
        Quality::Bad(BadReason::ConfigError) => "config_error",
        Quality::Bad(BadReason::OutOfService) => "out_of_service",
    }
}

/// `q` has only the values that are not good: most of the time none.
pub fn message<'a>(it: impl Iterator<Item = (&'a str, &'a Sample)>) -> Json {
    let (mut v, mut q) = (Map::new(), Map::new());
    for (tag, s) in it {
        v.insert(tag.to_string(), s.value.as_ref().map_or(Json::Null, plain));
        if !s.quality.is_good() {
            q.insert(tag.to_string(), json!(quality(&s.quality)));
        }
    }
    json!({ "op": "values", "v": v, "q": q })
}

pub fn snapshot(live: &Live) -> Json {
    match live.values.read() {
        Ok(v) => message(v.iter().map(|(k, s)| (k.as_ref(), s))),
        Err(_) => message(std::iter::empty()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whole_numbers_stay_whole() {
        assert_eq!(plain(&Value::Int(5)).to_string(), "5");
        assert_eq!(plain(&Value::Real(5.0)).to_string(), "5.0");
        assert_eq!(value_text(&json!(6.0)), "6");
        assert_eq!(value_text(&json!(6.5)), "6.5");
        assert_eq!(value_text(&json!(-7)), "-7");
        assert_eq!(value_text(&json!(true)), "true");
        assert_eq!(value_text(&json!(1e300)), "1e+300");
    }
}
