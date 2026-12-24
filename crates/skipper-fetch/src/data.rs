//! An answer, and the values in it.

use chrono::{DateTime, Local, NaiveDate, NaiveDateTime, NaiveTime, Timelike};
use serde::Serialize;
use serde_json::Value as Json;
use skipper_core::{DataType, Value};
use skipper_model::fetch::Step;

/// Rows from a database.
#[derive(Debug, Clone, PartialEq, Default, Serialize)]
pub struct Table {
    pub columns: Vec<String>,
    pub rows: Vec<Vec<Json>>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(untagged)]
pub enum Data {
    Json(Json),
    Table(Table),
}

impl Data {
    /// The value at a path. The error says at which step it went wrong.
    pub fn find(&self, path: &[Step]) -> Result<Json, String> {
        match self {
            Data::Json(j) => find(j, path),
            Data::Table(t) => t.find(path),
        }
    }

    pub fn value(&self, path: &[Step], ty: DataType) -> Result<Value, String> {
        convert(&self.find(path)?, ty)
    }
}

fn find(answer: &Json, path: &[Step]) -> Result<Json, String> {
    let mut at = answer;
    for step in path {
        let list = || {
            at.as_array()
                .ok_or_else(|| "this is not a list".to_string())
        };
        at = match step {
            Step::Field(name) => match at {
                Json::Object(o) => o.get(name).ok_or_else(|| format!("there is no `{name}`"))?,
                Json::Array(_) => {
                    return Err(format!(
                        "`{name}` is asked of a list: say which one, as in [0]"
                    ))
                }
                _ => return Err(format!("there is no `{name}`")),
            },
            Step::Index(n) => list()?
                .get(*n)
                .ok_or_else(|| format!("the list has no [{n}]"))?,
            Step::Where(name, value) => list()?
                .iter()
                .find(|e| e.get(name).is_some_and(|v| same(v, value)))
                .ok_or_else(|| format!("nothing with {name}={value}"))?,
            Step::Count => return Ok(list()?.len().into()),
            Step::Last(_) => return Err("this request does not run on command".into()),
        };
    }
    Ok(at.clone())
}

impl Table {
    fn column(&self, name: &str) -> Result<usize, String> {
        let exact = self.columns.iter().position(|c| c == name);
        let loose = || {
            let same = |c: &String| c.to_lowercase() == name.to_lowercase();
            self.columns.iter().position(same)
        };
        exact
            .or_else(loose)
            .ok_or_else(|| format!("there is no column `{name}`"))
    }

    /// `column` is of the first row; without a column it is the first one.
    fn find(&self, path: &[Step]) -> Result<Json, String> {
        let (row, rest) = match path {
            [Step::Count] => return Ok(self.rows.len().into()),
            [Step::Index(n), rest @ ..] => (self.rows.get(*n), rest),
            [Step::Where(name, value), rest @ ..] => {
                let c = self.column(name)?;
                (self.rows.iter().find(|r| same(&r[c], value)), rest)
            }
            _ => (self.rows.first(), path),
        };
        let column = match rest {
            [] => 0,
            [Step::Field(name)] => self.column(name)?,
            _ => return Err("a row has columns only".into()),
        };
        let row = row.ok_or("there is no such row")?;
        row.get(column)
            .cloned()
            .ok_or_else(|| "the answer has no columns".into())
    }
}

/// Whether a value is the one that is looked for, however it is written.
fn same(v: &Json, wanted: &str) -> bool {
    match v {
        Json::String(s) => s.trim() == wanted.trim(),
        Json::Bool(b) => b.to_string() == wanted.trim(),
        Json::Number(n) => {
            n.to_string() == wanted.trim()
                || wanted
                    .trim()
                    .parse()
                    .ok()
                    .is_some_and(|w: f64| n.as_f64() == Some(w))
        }
        _ => false,
    }
}

/// A value of the answer as the data type of the tag. Never a value that is a little
/// different: what does not fit is an error.
pub fn convert(v: &Json, ty: DataType) -> Result<Value, String> {
    let wrong = || {
        let mut text: String = v.to_string().chars().take(60).collect();
        if text.len() < v.to_string().len() {
            text.push('…');
        }
        format!("{text} is not a {ty}")
    };
    let text = match v {
        Json::Null => return Err("it is empty".into()),
        Json::Array(_) => return Err("this is a list, not a value".into()),
        Json::Object(_) => return Err("this is a group of values, not a value".into()),
        Json::String(s) => s.trim().to_string(),
        Json::Bool(b) => b.to_string(),
        Json::Number(n) => match n.as_f64() {
            // 12.0 is an integer too.
            Some(f) if n.is_f64() && f.fract() == 0.0 && f.abs() < 1e15 => format!("{f:.0}"),
            _ => n.to_string(),
        },
    };
    Ok(match ty {
        DataType::Real => {
            let f = text.parse::<f32>().ok().filter(|f| f.is_finite());
            Value::Real(f.ok_or_else(wrong)?)
        }
        DataType::String(n) => {
            let length = text.chars().count();
            if length > usize::from(n) {
                return Err(format!("the text has {length} characters, more than {ty}"));
            }
            Value::String(text)
        }
        DataType::Date => Value::Date(moment(&text).ok_or_else(wrong)?.date()),
        DataType::DateTime => Value::DateTime(moment(&text).ok_or_else(wrong)?),
        DataType::TimeOfDay if text.contains(':') => {
            let t = ["%H:%M:%S%.f", "%H:%M"]
                .iter()
                .find_map(|f| NaiveTime::parse_from_str(&text, f).ok())
                .ok_or_else(wrong)?;
            Value::TimeOfDay(t.num_seconds_from_midnight() * 1000 + t.nanosecond() / 1_000_000)
        }
        // The other side wrote `true` where a number is asked, or the other way round.
        _ => Value::parse_as(&text, ty).map_err(|_| wrong())?,
    })
}

/// Local time, like the clock of a PLC.
fn moment(text: &str) -> Option<NaiveDateTime> {
    let zoned = DateTime::parse_from_rfc3339(text)
        .or_else(|_| DateTime::parse_from_str(text, "%Y-%m-%d %H:%M:%S%.f%#z"))
        .or_else(|_| DateTime::parse_from_str(text, "%Y-%m-%dT%H:%M:%S%.f%#z"));
    if let Ok(t) = zoned {
        return Some(t.with_timezone(&Local).naive_local());
    }
    let clock = [
        "%Y-%m-%dT%H:%M:%S%.f",
        "%Y-%m-%d %H:%M:%S%.f",
        "%Y-%m-%dT%H:%M",
    ];
    clock
        .iter()
        .find_map(|f| NaiveDateTime::parse_from_str(text, f).ok())
        .or_else(|| {
            let day = NaiveDate::parse_from_str(text, "%Y-%m-%d").ok()?;
            day.and_hms_opt(0, 0, 0)
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use skipper_model::fetch::steps;

    fn at(d: &Data, path: &str) -> Result<Json, String> {
        d.find(&steps(path).expect(path))
    }

    #[test]
    fn values_in_json() {
        let d = Data::Json(json!({
            "tanks": [{"name": "TA100100", "level": 12.5}, {"name": "TA100200", "level": null}],
            "site": {"open": true}
        }));
        assert_eq!(at(&d, "tanks[name=TA100100].level"), Ok(json!(12.5)));
        assert_eq!(at(&d, "tanks[1].name"), Ok(json!("TA100200")));
        assert_eq!(at(&d, "tanks.count()"), Ok(json!(2)));
        assert_eq!(at(&d, "site.open"), Ok(json!(true)));
        for path in [
            "x",
            "tanks.name",
            "tanks[2]",
            "tanks[name=x]",
            "site[0]",
            "site.open.x",
        ] {
            assert!(at(&d, path).is_err(), "{path}");
        }
        assert_eq!(at(&Data::Json(json!(4)), ""), Ok(json!(4)));
    }

    #[test]
    fn values_in_rows() {
        let d = Data::Table(Table {
            columns: vec!["Line".into(), "Product".into()],
            rows: vec![vec![json!(1), json!("A")], vec![json!(2), json!("B")]],
        });
        assert_eq!(at(&d, "product"), Ok(json!("A")));
        assert_eq!(at(&d, "[line=2].Product"), Ok(json!("B")));
        assert_eq!(at(&d, "[1].line"), Ok(json!(2)));
        assert_eq!(at(&d, ""), Ok(json!(1)));
        assert_eq!(at(&d, "count()"), Ok(json!(2)));
        for path in ["x", "[2].line", "[line=3].line", "line.x", "[x=1].line"] {
            assert!(at(&d, path).is_err(), "{path}");
        }
        let none = Data::Table(Table {
            columns: vec!["n".into()],
            rows: vec![],
        });
        assert_eq!(at(&none, "count()"), Ok(json!(0)));
        assert!(at(&none, "n").is_err());
    }

    #[test]
    fn conversions() {
        let ok = |j: Json, ty, v| assert_eq!(convert(&j, ty), Ok(v), "{j}");
        ok(json!(12.0), DataType::Int, Value::Int(12));
        ok(json!("12.50"), DataType::Real, Value::Real(12.5));
        ok(json!(1), DataType::Bool, Value::Bool(true));
        ok(json!("false"), DataType::Bool, Value::Bool(false));
        ok(json!(7), DataType::String(5), Value::String("7".into()));
        ok(
            json!("Crème"),
            DataType::String(5),
            Value::String("Crème".into()),
        );
        ok(
            json!("06:30"),
            DataType::TimeOfDay,
            Value::TimeOfDay(23_400_000),
        );
        let day = NaiveDate::from_ymd_opt(2026, 3, 1).expect("day");
        ok(json!("2026-03-01"), DataType::Date, Value::Date(day));
        let noon = day.and_hms_opt(12, 0, 0).expect("time");
        ok(
            json!("2026-03-01T12:00:00"),
            DataType::DateTime,
            Value::DateTime(noon),
        );
        let local = noon.and_utc().with_timezone(&Local).naive_local();
        for text in [
            "2026-03-01T12:00:00Z",
            "2026-03-01 12:00:00+00",
            "2026-03-01T13:00:00+01:00",
        ] {
            ok(json!(text), DataType::DateTime, Value::DateTime(local));
        }
        for (j, ty) in [
            (json!(null), DataType::Real),
            (json!(12.5), DataType::Int),
            (json!(40000), DataType::Int),
            (json!("1,5"), DataType::Real),
            (json!("abcdef"), DataType::String(5)),
            (json!([1]), DataType::Int),
            (json!(1_700_000_000), DataType::DateTime),
        ] {
            assert!(convert(&j, ty).is_err(), "{j} {ty}");
        }
    }
}
