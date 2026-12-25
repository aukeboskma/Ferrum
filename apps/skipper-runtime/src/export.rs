//! Export to Excel (`.xlsx`).
//!
//! | Route                          | Role     | What                                       |
//! |--------------------------------|----------|--------------------------------------------|
//! | `GET /export.js`               | -        | `window.SkipperExport`: button and dialogs  |
//! | `GET /api/export/trend.xlsx`   | viewer   | Values of tags in a period                 |
//! | `GET /api/export/alarms.xlsx`  | viewer   | Alarm history, filters as on the alarm page |
//! | `GET /api/export/batches.xlsx` | viewer   | Batches in a period                        |
//! | `GET /api/export/occurrences.xlsx` | viewer | Events with their reasons in a period    |
//! | `GET /api/export/audit.xlsx`   | engineer | Audit trail in a period                    |
//!
//! With `rows`, the answer is not a file but the first rows as JSON, for the screen `/query`
//! ([`query`]).
//!
//! Every request has `lang` and `tz`: the texts and times are those of the reader. Times and
//! numbers are real Excel times and numbers. Texts are always written as text, so a value
//! that starts with `=` is never a formula. The last sheet says who made it, when, and
//! whether something did not fit.

pub(crate) mod book;
mod events;
mod query;
pub(crate) mod series;

use crate::api::{require, ApiState};
use crate::auth::Role;
use crate::batchreport::gather;
use crate::i18n::Texts;
use crate::roles::Scope;
use axum::extract::{Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::Router;
use book::{Cell, Table};
use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::Value;
use series::{How, Point};
use skipper_historian::reader;
use std::sync::Arc;
use tracing::warn;

type St = Arc<ApiState>;

const MAX_PENS: usize = 50;
/// Stored samples per tag.
const MAX_SAMPLES: i64 = 500_000;
/// A sheet holds 1,048,576 rows. Beyond this many cells Excel itself becomes slow.
const MAX_CELLS: usize = 3_000_000;
const MAX_ROWS: usize = 1_000_000;
const MAX_LIST: i64 = 100_000;

pub fn routes() -> Router<St> {
    Router::new()
        .route("/export.js", get(script))
        .route("/api/export/trend.xlsx", get(trend))
        .route("/api/export/alarms.xlsx", get(alarms))
        .route("/api/export/batches.xlsx", get(batches))
        .route("/api/export/occurrences.xlsx", get(events::occurrences))
        .route("/api/export/audit.xlsx", get(audit))
        .merge(query::routes())
}

async fn script() -> Response {
    let headers = [
        (header::CONTENT_TYPE, "text/javascript; charset=utf-8"),
        (header::CACHE_CONTROL, "no-cache"),
    ];
    (headers, include_str!("../web/export.js")).into_response()
}

/// For whom the file is.
#[derive(Deserialize)]
struct Reader {
    lang: Option<String>,
    /// IANA name of the time zone.
    tz: Option<String>,
    /// The first rows as JSON instead of a file.
    rows: Option<usize>,
}

struct Job {
    user: String,
    /// See [`Reader::rows`].
    screen: Option<usize>,
    texts: Texts,
    zone: chrono_tz::Tz,
}

fn job(st: &ApiState, headers: &HeaderMap, r: &Reader, role: Role) -> Result<Job, Response> {
    let user = require(st, headers, role)?;
    let zone = match r.tz.as_deref().map(str::parse) {
        Some(Ok(z)) => z,
        Some(Err(_)) => return Err(bad("unknown time zone")),
        None => chrono_tz::UTC,
    };
    let lang = r.lang.as_deref().or(st.i18n.default_language());
    let texts = Texts::new(&st.i18n, lang.unwrap_or("en"));
    let screen = r.rows.map(|n| n.clamp(1, query::MAX_ROWS));
    Ok(Job {
        user,
        screen,
        texts,
        zone,
    })
}

fn bad(e: &'static str) -> Response {
    (StatusCode::BAD_REQUEST, e).into_response()
}

fn failed(e: impl std::fmt::Display) -> Response {
    warn!(error = %e, "export failed");
    (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response()
}

impl Job {
    fn col(&self, key: &str) -> String {
        self.texts.get(key, &[])
    }

    /// Finish the file: `name` is a key below `export.sheet`, `about` extra lines for the
    /// last sheet.
    async fn answer(
        self,
        st: &ApiState,
        name: &str,
        mut table: Table,
        about: Vec<(String, Cell)>,
    ) -> Response {
        if let Some(n) = self.screen {
            return query::answer(table, n);
        }
        let t = |k: &str| self.texts.get(&format!("export.info.{k}"), &[]);
        let now = Utc::now();
        let mut info = vec![
            (t("made"), Cell::Time(now)),
            (t("by"), Cell::Text(self.user.clone())),
            (t("node"), Cell::Text(st.node.clone())),
            (t("zone"), Cell::Text(self.zone.name().to_string())),
        ];
        info.extend(about);
        info.push((t("rows"), Cell::Number(table.len() as f64)));
        if table.cut {
            info.push((t("cut"), Cell::Empty));
        }
        table.title = self.texts.get(&format!("export.sheet.{name}"), &[]);
        let about = self.texts.get("export.sheet.info", &[]);
        let zone = self.zone;
        // Writing a big file takes seconds; keep the live screens going.
        let made = tokio::task::spawn_blocking(move || book::write(table, &about, info, zone));
        let bytes = match made.await {
            Ok(Ok(b)) => b,
            Ok(Err(e)) => return failed(e),
            Err(e) => return failed(e),
        };
        let stamp = now.with_timezone(&zone).format("%Y%m%d-%H%M");
        let file = format!("attachment; filename=\"{name}_{stamp}.xlsx\"");
        let kind = "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet";
        let headers = [
            (header::CONTENT_TYPE, kind.to_string()),
            (header::CONTENT_DISPOSITION, file),
        ];
        (headers, bytes).into_response()
    }

    fn period(
        &self,
        from: Option<DateTime<Utc>>,
        to: Option<DateTime<Utc>>,
    ) -> Vec<(String, Cell)> {
        let line = |k, t: Option<DateTime<Utc>>| t.map(|t| (self.col(k), Cell::Time(t)));
        [line("export.info.from", from), line("export.info.to", to)]
            .into_iter()
            .flatten()
            .collect()
    }
}

#[derive(Deserialize)]
struct TrendQ {
    /// Comma-separated.
    tags: String,
    from: DateTime<Utc>,
    to: DateTime<Utc>,
    #[serde(default)]
    how: How,
    /// Seconds between the rows, except for every change.
    every: Option<u32>,
}

async fn trend(
    State(st): State<St>,
    headers: HeaderMap,
    Query(r): Query<Reader>,
    Query(q): Query<TrendQ>,
) -> Response {
    let job = match job(&st, &headers, &r, Role::Viewer) {
        Ok(j) => j,
        Err(r) => return r,
    };
    let mut names: Vec<&str> = Vec::new();
    for t in q.tags.split(',').map(str::trim).filter(|t| !t.is_empty()) {
        if !names.contains(&t) {
            names.push(t);
        }
    }
    if names.is_empty() || names.len() > MAX_PENS {
        return bad("choose 1 to 50 tags");
    }
    let scope = Scope::asking(&st, &headers);
    if let Some(t) = names.iter().find(|t| !scope.sees_tag(t)) {
        return (StatusCode::FORBIDDEN, crate::trend::not_visible(t)).into_response();
    }
    let to = q.to.min(Utc::now());
    if q.from >= to {
        return bad("the period is empty");
    }
    let every = i64::from(q.every.unwrap_or(60));
    if !(1..=86_400).contains(&every) {
        return bad("interval: 1 second to 1 day");
    }
    let client = match skipper_historian::connect(&st.historian_conn).await {
        Ok(c) => c,
        Err(e) => return (StatusCode::SERVICE_UNAVAILABLE, e.to_string()).into_response(),
    };
    let how = q.how;
    let limit = job
        .screen
        .unwrap_or(MAX_ROWS.min(MAX_CELLS / (names.len() + 1)));
    let (mut cut, mut to) = (false, to);
    let mut samples = MAX_SAMPLES;
    if let Some(n) = job.screen {
        // Read no more than the rows on the screen need, however long the period is.
        if how == How::Changes {
            samples = n as i64 + 1;
        } else if let Some(end) = series::after(q.from, every, job.zone, n) {
            cut = end < to;
            to = to.min(end);
        }
    }
    let mut pens: Vec<Vec<Point>> = Vec::new();
    for tag in &names {
        let read = async {
            let before = reader::last_before(&client, tag, q.from).await?;
            let rows = reader::raw(&client, tag, q.from, to, samples).await?;
            Ok::<_, tokio_postgres::Error>((before, rows))
        };
        let (before, rows) = match read.await {
            Ok(x) => x,
            Err(e) => return failed(e),
        };
        if rows.len() as i64 == samples {
            cut = true;
            // What came after it was not read, so the rows have to stop here for all tags.
            to = rows.last().map_or(to, |p| p.ts);
        }
        pens.push(before.into_iter().chain(rows).map(Point::from).collect());
    }
    let heads = {
        let known = st.live.tags.read().ok();
        let unit = |tag: &str| known.as_ref()?.get(tag)?.unit.clone();
        let head = |t: &&str| match unit(t).filter(|u| !u.is_empty()) {
            Some(u) => format!("{t} [{u}]"),
            None => t.to_string(),
        };
        std::iter::once(job.col("export.col.time"))
            .chain(names.iter().map(head))
            .collect()
    };
    let zone = job.zone;
    let rows = tokio::task::spawn_blocking(move || {
        series::rows(&pens, (q.from, to), how, (every, zone), limit)
    });
    let (rows, more) = match rows.await {
        Ok(r) => r,
        Err(e) => return failed(e),
    };
    let mut about = job.period(Some(q.from), Some(to));
    let mut way = job.col(match how {
        How::Changes => "export.trend_changes",
        How::Last => "export.trend_last",
        How::Average => "export.trend_avg",
    });
    if how != How::Changes {
        way = format!("{way}: {every} s");
    }
    about.push((job.col("export.info.how"), Cell::Text(way)));
    let table = Table::new(heads, rows, cut || more);
    job.answer(&st, "values", table, about).await
}

#[derive(Deserialize)]
struct PerQ {
    /// `event`: one row per event instead of per alarm.
    per: Option<String>,
}

async fn alarms(
    State(st): State<St>,
    headers: HeaderMap,
    Query(r): Query<Reader>,
    Query(per): Query<PerQ>,
    Query(q): Query<crate::alarms::HistoryQ>,
) -> Response {
    let job = match job(&st, &headers, &r, Role::Viewer) {
        Ok(j) => j,
        Err(r) => return r,
    };
    let mut about = job.period(q.from, q.to);
    let used = [&q.object, &q.section, &q.q, &q.class, &q.event];
    let used: Vec<&str> = used.iter().filter_map(|f| f.as_deref()).collect();
    if !used.is_empty() {
        about.push((job.col("export.info.filter"), Cell::Text(used.join(" · "))));
    }
    let per_event = per.per.as_deref() == Some("event");
    let scope = Scope::asking(&st, &headers);
    let rows = match crate::alarms::export(&st, &scope, q, per_event, MAX_LIST).await {
        Ok(r) => r,
        Err(r) => return r,
    };
    let text = |v: &Value| v.as_str().map_or(Cell::Empty, |s| Cell::Text(s.into()));
    let time = |v: &Value| {
        let t = v
            .as_str()
            .and_then(|s| DateTime::parse_from_rfc3339(s).ok());
        t.map_or(Cell::Empty, |t| Cell::Time(t.to_utc()))
    };
    let message = |v: &Value| {
        let own = v["message_i18n"][&job.texts.lang].as_str();
        own.or(v["message"].as_str())
            .map_or(Cell::Empty, |s| Cell::Text(s.into()))
    };
    let minutes = |v: &Value, from: &str, to: &str| match (time(&v[from]), time(&v[to])) {
        (Cell::Time(a), Cell::Time(b)) => Cell::minutes(a, b),
        _ => Cell::Empty,
    };
    let cols: &[&str] = if per_event {
        &[
            "alarm.col.time",
            "alarm.col.prio",
            "alarm.col.object",
            "export.col.tag",
            "export.col.alarm",
            "alarm.col.message",
            "alarm.col.event",
            "alarm.col.value",
            "alarm.col.by",
            "alarm.reason",
        ]
    } else {
        &[
            "alarm.col.number",
            "alarm.col.prio",
            "alarm.col.object",
            "export.col.tag",
            "export.col.alarm",
            "alarm.col.message",
            "alarm.col.raised",
            "alarm.col.acked",
            "alarm.col.operator",
            "alarm.col.cleared",
            "export.col.minutes",
        ]
    };
    let make = |v: &Value| {
        let number = |k: &str| v[k].as_f64().map_or(Cell::Empty, Cell::Number);
        if per_event {
            let event = v["event"].as_str().unwrap_or_default();
            vec![
                time(&v["ts"]),
                number("priority"),
                text(&v["object"]),
                text(&v["tag"]),
                text(&v["alarm"]),
                message(v),
                Cell::Text(job.col(&format!("alarm.event.{event}"))),
                Cell::value(&v["value"]),
                text(&v["user"]),
                text(&v["reason"]),
            ]
        } else {
            vec![
                number("id"),
                number("priority"),
                text(&v["object"]),
                text(&v["tag"]),
                text(&v["alarm"]),
                message(v),
                time(&v["raised_at"]),
                time(&v["acked_at"]),
                text(&v["acked_by"]),
                time(&v["cleared_at"]),
                minutes(v, "raised_at", "cleared_at"),
            ]
        }
    };
    let cut = rows.len() as i64 == MAX_LIST;
    let out = rows.iter().map(make).collect();
    let table = Table::new(cols.iter().map(|c| job.col(c)).collect(), out, cut);
    let name = if per_event { "events" } else { "alarms" };
    job.answer(&st, name, table, about).await
}

#[derive(Deserialize)]
struct PeriodQ {
    from: DateTime<Utc>,
    to: DateTime<Utc>,
    unit: Option<String>,
    /// As in the list of batches: searches all of them, not only the period.
    search: Option<String>,
}

async fn batches(
    State(st): State<St>,
    headers: HeaderMap,
    Query(r): Query<Reader>,
    Query(q): Query<PeriodQ>,
) -> Response {
    let job = match job(&st, &headers, &r, Role::Viewer) {
        Ok(j) => j,
        Err(r) => return r,
    };
    let client = match skipper_historian::connect(&st.historian_conn).await {
        Ok(c) => c,
        Err(e) => return (StatusCode::SERVICE_UNAVAILABLE, e.to_string()).into_response(),
    };
    let filled = |s: Option<String>| s.map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
    let find = gather::Find {
        from: q.from,
        to: q.to,
        unit: filled(q.unit),
        search: filled(q.search),
        limit: MAX_LIST,
    };
    let runs = match gather::runs(&client, &find).await {
        Ok(r) => r,
        Err(e) => return failed(e),
    };
    let mut about = match find.search {
        Some(_) => Vec::new(),
        None => job.period(Some(q.from), Some(q.to)),
    };
    let used = [&find.unit, &find.search].map(|f| f.as_deref());
    let used: Vec<&str> = used.into_iter().flatten().collect();
    if !used.is_empty() {
        about.push((job.col("export.info.filter"), Cell::Text(used.join(" · "))));
    }
    let cols = [
        "batch.unit",
        "batch.batch",
        "batch.work_id",
        "batch.product",
        "batch.recipe",
        "batch.start",
        "batch.end",
        "export.col.minutes",
        "batch.status",
    ];
    let text = |s: &Option<String>| s.clone().map_or(Cell::Empty, Cell::Text);
    let at = |ms: i64| DateTime::from_timestamp_millis(ms).unwrap_or_default();
    let scope = Scope::asking(&st, &headers);
    let rows: Vec<Vec<Cell>> = runs
        .iter()
        .filter(|b| scope.sees(&b.unit))
        .map(|b| {
            let recipe = match (&b.recipe, &b.recipe_version) {
                (Some(r), Some(v)) => Cell::Text(format!("{r} ({v})")),
                (r, _) => text(r),
            };
            vec![
                Cell::Text(b.unit.clone()),
                Cell::Text(b.batch_id.clone()),
                text(&b.work_id),
                text(&b.product),
                recipe,
                Cell::Time(at(b.start)),
                b.end.map_or(Cell::Empty, |e| Cell::Time(at(e))),
                b.end
                    .map_or(Cell::Empty, |e| Cell::minutes(at(b.start), at(e))),
                Cell::Text(job.col(&format!("batch.state.{}", b.status))),
            ]
        })
        .collect();
    let cut = runs.len() as i64 == MAX_LIST;
    let table = Table::new(cols.iter().map(|c| job.col(c)).collect(), rows, cut);
    job.answer(&st, "batches", table, about).await
}

async fn audit(
    State(st): State<St>,
    headers: HeaderMap,
    Query(r): Query<Reader>,
    Query(q): Query<PeriodQ>,
) -> Response {
    let job = match job(&st, &headers, &r, Role::Engineer) {
        Ok(j) => j,
        Err(r) => return r,
    };
    let Some(log) = &st.audit_log else {
        return (StatusCode::SERVICE_UNAVAILABLE, "no audit database").into_response();
    };
    let query = skipper_audit::AuditQuery {
        from: Some(q.from),
        to: Some(q.to),
        limit: MAX_LIST,
        ..Default::default()
    };
    let events = match log.query(&query).await {
        Ok(e) => e,
        Err(e) => return failed(e),
    };
    let cols = [
        "time",
        "category",
        "action",
        "user",
        "station",
        "object",
        "attribute",
        "old",
        "new",
        "outcome",
        "comment",
    ];
    let text = |s: &Option<String>| s.clone().map_or(Cell::Empty, Cell::Text);
    let value = |v: &Option<Value>| v.as_ref().map_or(Cell::Empty, Cell::value);
    let rows: Vec<Vec<Cell>> = events
        .iter()
        .map(|s| {
            let e = &s.event;
            vec![
                Cell::Time(e.ts),
                Cell::Text(e.category.as_str().into()),
                Cell::Text(e.action.clone()),
                Cell::Text(e.user.clone()),
                text(&e.station),
                text(&e.object),
                text(&e.attribute),
                value(&e.old_value),
                value(&e.new_value),
                Cell::Text(e.outcome.clone()),
                text(&e.comment),
            ]
        })
        .collect();
    let cut = rows.len() as i64 == MAX_LIST;
    let heads = cols.iter().map(|c| job.col(&format!("export.col.{c}")));
    let table = Table::new(heads.collect(), rows, cut);
    let about = job.period(Some(q.from), Some(q.to));
    job.answer(&st, "audit", table, about).await
}

#[cfg(test)]
mod tests;
