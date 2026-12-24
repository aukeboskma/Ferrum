//! `history()` and `history_stats()` in a script: logged values of a tag.
//!
//! The script waits for the answer, and that time does not count for its time-out.

use crate::api::Live;
use chrono::{DateTime, Duration, NaiveDate, NaiveDateTime, NaiveTime, TimeZone, Utc};
use chrono_tz::Tz;
use serde_json::{json, Value as Json};
use skipper_analytics::Series;
use skipper_core::DataType;
use skipper_historian::reader::{last_before, raw, HistoryPoint};
use tokio_postgres::Client;

/// Values that `history()` gives at most.
const MOST: i64 = 100_000;
/// Values that `history_stats()` looks at.
const MOST_STATS: i64 = 500_000;
const PATIENCE: std::time::Duration = std::time::Duration::from_secs(30);

/// The connection of one script host, made at the first question.
pub struct Reader {
    conn: Option<String>,
    client: tokio::sync::Mutex<Option<Client>>,
}

impl Reader {
    pub fn new(conn: Option<String>) -> Reader {
        Reader {
            conn,
            client: Default::default(),
        }
    }

    pub async fn answer(&self, live: &Live, msg: &Json) -> Json {
        let answer = tokio::time::timeout(PATIENCE, self.ask(live, msg)).await;
        let error = match answer {
            Ok(Ok(a)) => return a,
            Ok(Err(e)) => e,
            Err(_) => {
                // The question may still be running on the old connection.
                *self.client.lock().await = None;
                format!("no answer within {} s", PATIENCE.as_secs())
            }
        };
        json!({ "op": "answer", "error": error })
    }

    async fn ask(&self, live: &Live, msg: &Json) -> Result<Json, String> {
        let q = Question::read(msg, Utc::now(), crate::calc::zone())?;
        let t = live
            .tags
            .read()
            .ok()
            .and_then(|t| t.get(&q.tag).map(|t| (t.data_type, t.historize)));
        match t {
            None => return Err(format!("there is no tag `{}`", q.tag)),
            Some((_, false)) => return Err(format!("`{}` is not logged", q.tag)),
            Some(_) => {}
        }
        let mut client = self.client.lock().await;
        if client.as_ref().is_none_or(|c| c.is_closed()) {
            let conn = self.conn.as_ref().ok_or("no history database")?;
            let c = skipper_historian::connect(conn).await;
            let c = c.map_err(|e| format!("history database unavailable: {e}"))?;
            let limit = format!("SET statement_timeout = {}", PATIENCE.as_millis());
            c.batch_execute(&limit).await.map_err(|e| e.to_string())?;
            *client = Some(c);
        }
        let c = client.as_ref().ok_or("no history database")?;
        let found = points(c, &q).await;
        let points = found.map_err(|e| format!("history database: {e}"))?;
        if points.len() as i64 > q.limit {
            return Err(format!(
                "`{}` has more than {} values in this period: ask a shorter one",
                q.tag, q.limit
            ));
        }
        Ok(match q.stats {
            true => stats(&q, &points),
            false => rows(&points, t.map(|t| t.0)),
        })
    }
}

/// The values in the period, and first the one that already held when it began.
async fn points(c: &Client, q: &Question) -> Result<Vec<HistoryPoint>, tokio_postgres::Error> {
    let mut out = Vec::new();
    if let Some(mut p) = last_before(c, &q.tag, q.from).await? {
        p.ts = q.from;
        out.push(p);
    }
    out.extend(raw(c, &q.tag, q.from, q.to, q.limit + 1).await?);
    if out.len() > 1 && out[1].ts == q.from {
        out.remove(0);
    }
    Ok(out)
}

#[derive(Debug, PartialEq)]
struct Question {
    tag: String,
    from: DateTime<Utc>,
    to: DateTime<Utc>,
    limit: i64,
    stats: bool,
}

/// Seconds since 1970, or a date and time; without a zone it is the clock of the plant.
fn moment(v: &Json, tz: Tz) -> Result<Option<DateTime<Utc>>, String> {
    let wrong = || format!("{v} is not a time");
    let text = match v {
        Json::Null => return Ok(None),
        Json::Number(n) => {
            let us = n.as_f64().map(|s| (s * 1e6) as i64);
            let t = us.and_then(DateTime::from_timestamp_micros);
            return t.map(Some).ok_or_else(wrong);
        }
        other => other.as_str().ok_or_else(wrong)?,
    };
    if let Ok(t) = DateTime::parse_from_rfc3339(text) {
        return Ok(Some(t.to_utc()));
    }
    let text = text.replacen(' ', "T", 1);
    let known = ["%Y-%m-%dT%H:%M:%S%.f", "%Y-%m-%dT%H:%M"];
    let read = |f: &&str| NaiveDateTime::parse_from_str(&text, f).ok();
    let local = known.iter().find_map(read).or_else(|| {
        let day = text.parse::<NaiveDate>().ok()?;
        Some(day.and_time(NaiveTime::MIN))
    });
    let t = local.and_then(|l| tz.from_local_datetime(&l).earliest());
    t.map(|t| Some(t.to_utc())).ok_or_else(wrong)
}

impl Question {
    fn read(msg: &Json, now: DateTime<Utc>, tz: Tz) -> Result<Question, String> {
        let to = moment(&msg["end"], tz)?.unwrap_or(now).min(now);
        let from = match moment(&msg["start"], tz)? {
            Some(t) => t,
            None => {
                let s = msg["back_s"].as_f64().filter(|s| *s > 0.0 && *s < 1e10);
                let s = s.ok_or("how far back? For example hours=8")?;
                to - Duration::milliseconds((s * 1000.0) as i64)
            }
        };
        if from >= to {
            return Err("the period ends before it begins".into());
        }
        let stats = msg["stats"] == true;
        let limit = msg["limit"].as_i64().unwrap_or(MOST).clamp(1, MOST);
        Ok(Question {
            tag: msg["tag"].as_str().unwrap_or_default().to_string(),
            from,
            to,
            limit: if stats { MOST_STATS } else { limit },
            stats,
        })
    }
}

fn rows(points: &[HistoryPoint], t: Option<DataType>) -> Json {
    let tz = crate::calc::zone();
    let value = |p: &HistoryPoint| match (p.value_num, &p.value_text) {
        (Some(v), _) => match t {
            Some(DataType::Bool) => json!(v != 0.0),
            Some(DataType::Real) | None => json!(v),
            Some(_) => json!(v as i64),
        },
        // Text is stored between quotes.
        (None, Some(s)) => json!(s.trim_matches('\'')),
        (None, None) => Json::Null,
    };
    let rows: Vec<Json> = points
        .iter()
        .map(|p| {
            let at = p.ts.with_timezone(&tz).to_rfc3339();
            json!([at, value(p), p.quality.is_good()])
        })
        .collect();
    json!({ "op": "answer", "columns": ["time", "value", "good"], "rows": rows })
}

fn stats(q: &Question, points: &[HistoryPoint]) -> Json {
    let mut s = Series::default();
    for p in points {
        let v = p.value_num.filter(|_| p.quality.is_good());
        s.push(p.ts.timestamp_micros(), v);
    }
    let (from, to) = (q.from.timestamp_micros(), q.to.timestamp_micros());
    let sums = s.sums(from, to);
    let extremes = s.extremes(from, to);
    let good = |p: &&HistoryPoint| p.quality.is_good() && p.value_num.is_some();
    json!({
        "op": "answer",
        "columns": ["average", "minimum", "maximum", "first", "last", "increase", "starts", "on_seconds", "good_seconds"],
        "rows": [[
            (sums.known > 0.0).then_some(sums.integral / sums.known),
            extremes.map(|e| e.0),
            extremes.map(|e| e.1),
            points.iter().find(good).and_then(|p| p.value_num),
            points.iter().rev().find(good).and_then(|p| p.value_num),
            sums.increase,
            sums.starts as i64,
            sums.on,
            sums.known,
        ]],
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use skipper_core::Quality;

    fn at(s: &str) -> DateTime<Utc> {
        s.parse().unwrap_or_else(|e| panic!("{e}"))
    }

    const TZ: Tz = chrono_tz::Europe::Amsterdam;

    #[test]
    fn periods() {
        let now = at("2026-12-24T12:00:00Z");
        let q = |m: Json| Question::read(&m, now, TZ).map(|q| (q.from, q.to));
        let eight = q(json!({ "back_s": 8 * 3600 }));
        assert_eq!(eight, Ok((at("2026-12-24T04:00:00Z"), now)));
        // Without a zone: the clock of the plant.
        let day = q(json!({ "start": "2026-12-23", "end": "2026-12-24 06:30" }));
        let want = (at("2026-12-22T23:00:00Z"), at("2026-12-24T05:30:00Z"));
        assert_eq!(day, Ok(want));
        let zone = q(json!({ "start": "2026-12-24T11:00:00+00:00", "end": 1_800_000_000 }));
        assert_eq!(zone, Ok((at("2026-12-24T11:00:00Z"), now)));
        assert!(q(json!({})).is_err_and(|e| e.contains("hours=8")));
        assert!(q(json!({ "start": "yesterday" })).is_err());
        assert!(q(json!({ "start": "2027-01-01" })).is_err());
    }

    #[test]
    fn weighed_by_time() {
        let q = Question {
            tag: "T1.PV".into(),
            from: at("2026-12-24T00:00:00Z"),
            to: at("2026-12-24T04:00:00Z"),
            limit: 10,
            stats: true,
        };
        let p = |t: &str, v: f64, quality| HistoryPoint {
            ts: at(&format!("2026-12-24T{t}:00Z")),
            value_num: Some(v),
            value_text: None,
            quality,
        };
        // 0 for one hour, 10 for one, unknown for one, 20 for one.
        let points = [
            p("00:00", 0.0, Quality::Good),
            p("01:00", 10.0, Quality::Good),
            p("02:00", 10.0, Quality::Uncertain),
            p("03:00", 20.0, Quality::Good),
        ];
        let want = json!([[10.0, 0.0, 20.0, 0.0, 20.0, 20.0, 1, 7200.0, 10800.0]]);
        assert_eq!(stats(&q, &points)["rows"], want);
        let r = rows(&points[1..3], Some(DataType::Int));
        assert_eq!(r["rows"][0], json!(["2026-12-24T02:00:00+01:00", 10, true]));
        assert_eq!(r["rows"][1][2], false);
        assert_eq!(
            rows(&points[..1], Some(DataType::Bool))["rows"][0][1],
            false
        );
        let nothing = json!([[null, null, null, null, null, 0.0, 0, 0.0, 0.0]]);
        assert_eq!(stats(&q, &[])["rows"], nothing);
    }
}
