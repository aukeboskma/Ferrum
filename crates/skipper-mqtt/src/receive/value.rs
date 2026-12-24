//! From a message to the value of a tag.

use super::Source;
use serde_json::Value as Json;
use skipper_core::{DataType, Value};

/// What a message holds for a tag.
#[derive(Debug, Clone, PartialEq)]
pub enum Found {
    Value(Value),
    /// The message does not have this field.
    Absent,
    /// The field is there, but it is not a value of the type of the tag.
    Unusable(String),
}

/// A message; as JSON it is read once, whatever the number of tags in it.
pub struct Message<'a> {
    payload: &'a [u8],
    json: Option<Option<Json>>,
}

impl<'a> Message<'a> {
    pub fn new(payload: &'a [u8]) -> Self {
        Message {
            payload,
            json: None,
        }
    }

    fn json(&mut self) -> Option<&Json> {
        let payload = self.payload;
        self.json
            .get_or_insert_with(|| serde_json::from_slice(payload).ok())
            .as_ref()
    }

    pub fn find(&mut self, s: &Source) -> Found {
        let r = match &s.field {
            Some(path) => match self.json() {
                None => Err("the message is not JSON".to_string()),
                Some(j) => match field(j, path) {
                    None => return Found::Absent,
                    Some(v) => from_json(v, s.data_type),
                },
            },
            None => match std::str::from_utf8(self.payload) {
                Err(_) => Err("the message is not text".to_string()),
                Ok(t) if t.trim().is_empty() => Err("the message is empty".to_string()),
                Ok(t) if matches!(s.data_type, DataType::String(_)) => from_text(t, s.data_type),
                Ok(t) => match self.json() {
                    Some(j) => from_json(j, s.data_type),
                    None => from_text(t, s.data_type),
                },
            },
        };
        r.map_or_else(Found::Unusable, Found::Value)
    }
}

/// The value at `path`. A name may contain dots itself, so every way to split is tried,
/// the longest name first.
pub fn field<'j>(j: &'j Json, path: &str) -> Option<&'j Json> {
    match j {
        Json::Object(o) => {
            if let Some(v) = o.get(path) {
                return Some(v);
            }
            path.rmatch_indices('.')
                .find_map(|(at, _)| field(o.get(&path[..at])?, &path[at + 1..]))
        }
        Json::Array(a) => match path.split_once('.') {
            Some((n, rest)) => field(a.get(n.parse::<usize>().ok()?)?, rest),
            None => a.get(path.parse::<usize>().ok()?),
        },
        _ => None,
    }
}

fn from_json(j: &Json, ty: DataType) -> Result<Value, String> {
    match j {
        Json::Null => Err("there is no value (null)".into()),
        Json::String(s) => from_text(s, ty),
        Json::Bool(b) => match ty {
            DataType::Bool => Ok(Value::Bool(*b)),
            DataType::String(_) => from_text(&b.to_string(), ty),
            _ => number(f64::from(u8::from(*b)), ty),
        },
        Json::Number(n) => match (ty, n.as_f64()) {
            (DataType::String(_), _) => from_text(&n.to_string(), ty),
            (_, Some(f)) => number(f, ty),
            (_, None) => Err(format!("{n} is not a usable number")),
        },
        Json::Array(_) | Json::Object(_) => match ty {
            DataType::String(_) => from_text(&j.to_string(), ty),
            _ => Err("this is a group of fields, not one value; choose a field in it".into()),
        },
    }
}

/// A number as the type of the tag. Decimals are rounded for a type without them.
fn number(f: f64, ty: DataType) -> Result<Value, String> {
    let err = || format!("{f} does not fit {ty}");
    if !f.is_finite() {
        return Err(err());
    }
    // f64 holds every 32-bit integer exactly.
    fn whole<T: TryFrom<i64>>(f: f64) -> Option<T> {
        T::try_from(f.round() as i64).ok()
    }
    match ty {
        DataType::Bool => Some(Value::Bool(f != 0.0)),
        DataType::Byte => whole(f).map(Value::Byte),
        DataType::Word => whole(f).map(Value::Word),
        DataType::DWord => whole(f).map(Value::DWord),
        DataType::Int => whole(f).map(Value::Int),
        DataType::DInt => whole(f).map(Value::DInt),
        DataType::Real => Some(f as f32).filter(|r| r.is_finite()).map(Value::Real),
        DataType::S5Time => whole(f).map(Value::S5Time),
        DataType::Time => whole(f).map(Value::Time),
        DataType::TimeOfDay => whole(f).map(Value::TimeOfDay),
        DataType::Char | DataType::String(_) | DataType::Date | DataType::DateTime => None,
    }
    .ok_or_else(err)
}

/// Words that devices send for on and off; `online` and `offline` tell whether a device is
/// there.
pub fn switch(s: &str) -> Option<bool> {
    let s = s.trim().to_ascii_lowercase();
    match s.as_str() {
        "on" | "true" | "yes" | "online" => Some(true),
        "off" | "false" | "no" | "offline" => Some(false),
        _ => None,
    }
}

fn from_text(s: &str, ty: DataType) -> Result<Value, String> {
    if let DataType::String(n) = ty {
        // Longer texts are cut off.
        return Ok(Value::String(s.chars().take(n.into()).collect()));
    }
    let s = s.trim();
    if ty == DataType::Bool {
        if let Some(b) = switch(s) {
            return Ok(Value::Bool(b));
        }
    }
    if ty == DataType::DateTime {
        // The clock time as written; an offset or Z behind it does not move it.
        if let Ok(t) = chrono::DateTime::parse_from_rfc3339(s) {
            return Ok(Value::DateTime(t.naive_local()));
        }
    }
    if let Some(v) = s.parse().ok().and_then(|f| number(f, ty).ok()) {
        return Ok(v);
    }
    match Value::parse_as(s, ty) {
        Ok(Value::Real(r)) if !r.is_finite() => Err(format!("`{s}` is not a number")),
        r => r.map_err(|_| {
            let short: String = s.chars().take(40).collect();
            format!("`{short}` is not a value of type {ty}")
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn get(payload: &str, field: &str, data_type: DataType) -> Found {
        Message::new(payload.as_bytes()).find(&Source {
            topic: "t".into(),
            field: (!field.is_empty()).then(|| field.to_string()),
            data_type,
        })
    }

    #[test]
    fn plain_messages() {
        for (text, ty, v) in [
            ("21.5", DataType::Real, Value::Real(21.5)),
            (" 21,5\n", DataType::Real, Value::Real(21.5)),
            ("\"21.5\"", DataType::Real, Value::Real(21.5)),
            ("21.6", DataType::Int, Value::Int(22)),
            ("-3", DataType::DInt, Value::DInt(-3)),
            ("ON", DataType::Bool, Value::Bool(true)),
            ("offline", DataType::Bool, Value::Bool(false)),
            ("0", DataType::Bool, Value::Bool(false)),
            ("true", DataType::Int, Value::Int(1)),
            ("21.50", DataType::String(20), Value::String("21.50".into())),
            ("abcdef", DataType::String(3), Value::String("abc".into())),
        ] {
            assert_eq!(get(text, "", ty), Found::Value(v), "{text} as {ty}");
        }
        for (text, ty) in [
            ("", DataType::Real),
            ("40000", DataType::Int),
            ("-1", DataType::Word),
            ("1e999", DataType::Real),
            ("nan", DataType::Real),
            ("open", DataType::Bool),
            ("{\"a\":1}", DataType::Real),
            ("null", DataType::Real),
        ] {
            let f = get(text, "", ty);
            assert!(matches!(f, Found::Unusable(_)), "{text} as {ty}: {f:?}");
        }
        let picture = Message::new(&[0xff, 0xd8, 0xff]).find(&Source {
            topic: "t".into(),
            field: None,
            data_type: DataType::String(20),
        });
        assert!(matches!(picture, Found::Unusable(_)));
    }

    #[test]
    fn fields() {
        let m = r#"{"temp":21.5,"battery":null,"sensors":[{"v":1},{"v":"7"}],
                    "em:0":{"act.power":812.4},"zone":{"person":true}}"#;
        let real = DataType::Real;
        assert_eq!(get(m, "temp", real), Found::Value(Value::Real(21.5)));
        assert_eq!(get(m, "sensors.1.v", real), Found::Value(Value::Real(7.0)));
        assert_eq!(
            get(m, "em:0.act.power", real),
            Found::Value(Value::Real(812.4))
        );
        assert_eq!(
            get(m, "zone.person", DataType::Bool),
            Found::Value(Value::Bool(true))
        );
        assert_eq!(
            get(m, "zone", DataType::String(80)),
            Found::Value(Value::String(r#"{"person":true}"#.into()))
        );
        assert_eq!(get(m, "humidity", real), Found::Absent);
        assert_eq!(get(m, "sensors.2.v", real), Found::Absent);
        assert!(matches!(get(m, "battery", real), Found::Unusable(_)));
        assert!(matches!(get(m, "sensors", real), Found::Unusable(_)));
        assert!(matches!(get("21.5", "temp", real), Found::Absent));
        assert!(matches!(get("hello", "temp", real), Found::Unusable(_)));
    }

    #[test]
    fn date_and_time_as_written() {
        let t = chrono::NaiveDate::from_ymd_opt(2026, 12, 24).and_then(|d| d.and_hms_opt(4, 30, 0));
        let t = t.map(Value::DateTime).map(Found::Value);
        for text in ["2026-12-24T04:30:00Z", "2026-12-24T04:30:00+01:00"] {
            assert_eq!(Some(get(text, "", DataType::DateTime)), t);
        }
    }
}
