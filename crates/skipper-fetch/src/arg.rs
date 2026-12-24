//! The values that go along with a request, see [`skipper_model::procedure`].

use chrono::{NaiveDate, NaiveTime, Timelike};
use serde_json::{json, Value as Json};
use skipper_core::{Sample, Value};
use skipper_model::procedure::Piece;
use std::fmt::Write;
use std::sync::Arc;

/// Finds the current value of a tag.
pub type Lookup = Arc<dyn Fn(&str) -> Option<Sample> + Send + Sync>;

/// A value as a database takes it.
#[derive(Debug, Clone, PartialEq)]
pub enum Arg {
    Null,
    Bool(bool),
    Int(i64),
    Float(f64),
    Text(String),
    /// Apart from a text, because SQL Server reads `2026-03-01` in a text as 3 January when
    /// the language of the login is another one.
    Date(NaiveDate),
}

impl Arg {
    pub fn from_json(v: &Json) -> Result<Arg, String> {
        Ok(match v {
            Json::Null => Arg::Null,
            Json::Bool(b) => Arg::Bool(*b),
            Json::Number(n) => match n.as_i64() {
                Some(i) => Arg::Int(i),
                None => Arg::Float(n.as_f64().ok_or("this number is too large")?),
            },
            Json::String(s) => match NaiveDate::parse_from_str(s, "%Y-%m-%d") {
                Ok(d) if s.len() == 10 => Arg::Date(d),
                _ => Arg::Text(s.clone()),
            },
            Json::Array(_) | Json::Object(_) => return Err("this is not one value".into()),
        })
    }

    /// As text: PostgreSQL makes it the type that it needs, and a path takes nothing else.
    pub(crate) fn text(&self) -> Option<String> {
        Some(match self {
            Arg::Null => return None,
            Arg::Bool(b) => b.to_string(),
            Arg::Int(i) => i.to_string(),
            Arg::Float(f) => f.to_string(),
            Arg::Text(s) => s.clone(),
            Arg::Date(d) => d.to_string(),
        })
    }
}

/// The value of a tag as JSON. A whole number stays one, times are ISO 8601 and a duration
/// is in milliseconds. `None` for a number that is none.
pub fn plain(v: &Value) -> Option<Json> {
    Some(match v {
        Value::Bool(b) => json!(b),
        Value::Byte(v) => json!(v),
        Value::Word(v) => json!(v),
        Value::DWord(v) => json!(v),
        Value::Int(v) => json!(v),
        Value::DInt(v) => json!(v),
        // By way of text, so 0.1 does not become 0.10000000149.
        Value::Real(v) => json!(v
            .to_string()
            .parse::<f64>()
            .ok()
            .filter(|v| v.is_finite())?),
        Value::Char(c) => json!(c.to_string()),
        Value::String(s) => json!(s),
        Value::S5Time(ms) => json!(ms),
        Value::Time(ms) => json!(ms),
        Value::Date(d) => json!(d.to_string()),
        Value::TimeOfDay(ms) => {
            let t =
                NaiveTime::from_num_seconds_from_midnight_opt(ms / 1000, ms % 1000 * 1_000_000)?;
            json!(t.format("%H:%M:%S%.3f").to_string())
        }
        Value::DateTime(t) => {
            // Three decimals at most: an old `datetime` of SQL Server refuses more.
            let part = if t.nanosecond() == 0 { "" } else { "%.3f" };
            json!(t.format(&format!("%Y-%m-%dT%H:%M:%S{part}")).to_string())
        }
    })
}

/// A text with its values filled in: part of the text, or a value.
#[derive(Debug, Clone, PartialEq)]
pub enum Filled {
    Text(String),
    Value(Arg),
}

/// Fill in the values of tags. `error`: what to say when a value is missing.
pub(crate) fn fill(
    pieces: &[Piece],
    object: Option<&str>,
    lookup: &Lookup,
) -> Result<Vec<Filled>, String> {
    let one = |p: &Piece| {
        let p = match p {
            Piece::Text(t) => return Ok(Filled::Text(t.clone())),
            Piece::Value(p) => p,
        };
        if p.name == skipper_model::procedure::Name::Object {
            return Ok(Filled::Value(
                object.map_or(Arg::Null, |o| Arg::Text(o.into())),
            ));
        }
        let tag = p
            .name
            .tag(object)
            .ok_or(format!("nobody gives `{}`", p.name))?;
        let good = lookup(&tag).filter(|s| s.quality.is_good());
        match good.and_then(|s| plain(s.value.as_ref()?)) {
            Some(v) => Arg::from_json(&v).map(Filled::Value),
            None if p.optional => Ok(Filled::Value(Arg::Null)),
            None => Err(format!("`{tag}` has no good value now")),
        }
    };
    pieces.iter().map(one).collect()
}

/// The text with a mark per value (`@P1`, `$1`), and the values.
pub(crate) fn marked<'a>(filled: &'a [Filled], mark: &str) -> (String, Vec<&'a Arg>) {
    let (mut text, mut args) = (String::new(), Vec::new());
    for f in filled {
        match f {
            Filled::Text(t) => text.push_str(t),
            Filled::Value(a) => {
                args.push(a);
                let _ = write!(text, "{mark}{}", args.len());
            }
        }
    }
    (text, args)
}

/// The path of a web service. A value is one part of it, whatever characters it has.
pub(crate) fn path(filled: &[Filled]) -> String {
    let mut out = String::new();
    for f in filled {
        match f {
            Filled::Text(t) => out.push_str(t),
            Filled::Value(a) => {
                for b in a.text().unwrap_or_default().bytes() {
                    if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'~') {
                        out.push(char::from(b));
                    } else {
                        let _ = write!(out, "%{b:02X}");
                    }
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use skipper_model::procedure::pieces;

    #[test]
    fn values_of_tags() {
        let day = NaiveDate::from_ymd_opt(2026, 3, 1).expect("date");
        for (v, want) in [
            (Value::DInt(1_234_567_890), json!(1_234_567_890)),
            (Value::Real(0.1), json!(0.1)),
            (Value::Word(255), json!(255)),
            (Value::Date(day), json!("2026-03-01")),
            (Value::TimeOfDay(45_000_500), json!("12:30:00.500")),
            (
                Value::DateTime(day.and_hms_opt(12, 0, 5).expect("time")),
                json!("2026-03-01T12:00:05"),
            ),
        ] {
            assert_eq!(plain(&v), Some(want));
        }
        assert_eq!(plain(&Value::Real(f32::NAN)), None);
        assert_eq!(Arg::from_json(&json!("2026-03-01")), Ok(Arg::Date(day)));
        assert_eq!(Arg::from_json(&json!(5.0)), Ok(Arg::Float(5.0)));
        assert!(Arg::from_json(&json!([1])).is_err());
    }

    #[test]
    fn filled_in() {
        let lookup: Lookup = Arc::new(|t| {
            let now = chrono::Utc::now();
            match t {
                "PL1.Batch" => Some(Sample::good(Value::String("B 1/2'; DROP".into()), now)),
                "PL1.N" => Some(Sample::good(Value::Int(3), now)),
                _ => None,
            }
        });
        let f = |t: &str, sql| fill(&pieces(t, sql).expect("text"), Some("PL1"), &lookup);
        let sql = f("EXEC p {me.Batch}, {PL1.N}, {me}, {me.Gone?}", true).expect("values");
        let (text, args) = marked(&sql, "@P");
        assert_eq!(text, "EXEC p @P1, @P2, @P3, @P4");
        let want = [
            Arg::Text("B 1/2'; DROP".into()),
            Arg::Int(3),
            Arg::Text("PL1".into()),
            Arg::Null,
        ];
        assert_eq!(args, want.iter().collect::<Vec<_>>());
        let e = f("{me.Gone}", true).expect_err("no value");
        assert!(e.contains("PL1.Gone"), "{e}");
        let url = path(&f("/b/{me.Batch}?n={me.N}", false).expect("values"));
        assert_eq!(url, "/b/B%201%2F2%27%3B%20DROP?n=3");
        // Not a way up.
        let up = [
            Filled::Text("/a/".into()),
            Filled::Value(Arg::Text("..".into())),
        ];
        assert_eq!(path(&up), "/a/%2E%2E");
    }
}
