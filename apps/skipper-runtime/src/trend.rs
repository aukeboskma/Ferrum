//! Trend tool: page and API.
//!
//! | Route                    | Role   | What                                                  |
//! |--------------------------|--------|-------------------------------------------------------|
//! | `GET /trend`             | viewer | Trend screen                                          |
//! | `GET /trend-embed.js`    | viewer | Compact trend for faceplates and process displays     |
//! | `GET /trend-keys.js`     | viewer | Arrow keys of the trend tool                          |
//! | `GET /trend-objects.js`  | viewer | Object picker of the trend tool                       |
//! | `GET /trend-runs.js`     | viewer | Phase timeline of the trend tool                      |
//! | `GET /trend-xy.js`       | viewer | Two pens against each other                           |
//! | `GET /api/trend/tags`    | viewer | Every historised tag with its kind (how to draw it)   |
//! | `GET /api/trend/data`    | viewer | Several pens in one call, sized to the screen width   |
//! | `GET /api/trend/batches` | viewer | Batches and their steps from `batch_event`            |
//! | `GET /api/trend/alarms`  | viewer | Alarm journal entries in a window                     |
//! | `GET /api/trend/context` | viewer | Step texts, phases, phase views, unit templates       |
//! | `PUT /api/trend/steptext`| engineer | Set a step text and phase; audited                  |
//! | `PUT /api/trend/phaseview`| engineer | Set the pens of a phase; audited                   |
//! | `GET /api/trend/missing` | viewer | Step numbers seen in batches without a text           |
//!
//! The historian logs with a deadband: a value is only stored when it changed
//! enough. A stored value therefore holds until the next one, and the trend draws a
//! step line. Every pen comes with the last value *before* the window, so a valve
//! that opened yesterday is drawn as open from the left edge instead of as a gap.
//!
//! Long periods are reduced on the server to one envelope (first, last, min, max)
//! per screen column, so a peak of one second in a month is still visible and the
//! browser never receives more points than it can draw.

use crate::api::{require, ApiState};
use crate::auth::Role;
use crate::roles::Scope;
use axum::extract::{Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{get, put};
use axum::{Json, Router};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use skipper_core::DataType;
use skipper_model::TagRole;
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;
use tracing::warn;

type St = Arc<ApiState>;

/// At most this many pens per request.
const MAX_PENS: usize = 16;
/// Raw samples are sent when a pen has at most this many per screen column.
const RAW_PER_COLUMN: i64 = 2;
/// Hard limit on raw samples per pen (text tags are always sent raw).
const RAW_LIMIT: i64 = 20_000;

pub fn routes() -> Router<St> {
    Router::new()
        .route("/trend", get(page))
        .route("/trend-embed.js", get(embed_js))
        .route("/trend-keys.js", get(keys_js))
        .route("/trend-objects.js", get(objects_js))
        .route("/trend-runs.js", get(runs_js))
        .route("/trend-xy.js", get(xy_js))
        .route("/api/trend/tags", get(tags))
        .route("/api/trend/data", get(data))
        .route("/api/trend/batches", get(batches))
        .route("/api/trend/alarms", get(alarms))
        .route("/api/trend/context", get(context))
        .route("/api/trend/steptext", put(put_steptext))
        .route("/api/trend/phaseview", put(put_phaseview))
        .route("/api/trend/missing", get(missing))
        .merge(crate::calc::api::routes())
        .merge(crate::trendlib::routes())
        .merge(crate::trendphases::routes())
}

async fn page(State(st): State<St>, headers: HeaderMap) -> Response {
    if let Err(r) = require(&st, &headers, Role::Viewer) {
        return r;
    }
    Html(include_str!("../web/trend.html")).into_response()
}

/// Compact trend for faceplates and process displays (`window.SkipperTrend`).
async fn embed_js(State(st): State<St>, headers: HeaderMap) -> Response {
    if let Err(r) = require(&st, &headers, Role::Viewer) {
        return r;
    }
    (
        [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
        include_str!("../web/trend-embed.js"),
    )
        .into_response()
}

/// Arrow keys of the trend tool (`window.TrendKeys`).
async fn keys_js(State(st): State<St>, headers: HeaderMap) -> Response {
    if let Err(r) = require(&st, &headers, Role::Viewer) {
        return r;
    }
    (
        [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
        include_str!("../web/trend-keys.js"),
    )
        .into_response()
}

/// Object picker of the trend tool (`window.TrendObjects`).
async fn objects_js(State(st): State<St>, headers: HeaderMap) -> Response {
    if let Err(r) = require(&st, &headers, Role::Viewer) {
        return r;
    }
    (
        [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
        include_str!("../web/trend-objects.js"),
    )
        .into_response()
}

/// Phase timeline of the trend tool (`window.TrendRuns`).
async fn runs_js(State(st): State<St>, headers: HeaderMap) -> Response {
    if let Err(r) = require(&st, &headers, Role::Viewer) {
        return r;
    }
    (
        [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
        include_str!("../web/trend-runs.js"),
    )
        .into_response()
}

/// XY chart of the trend tool (`window.TrendXY`).
async fn xy_js(State(st): State<St>, headers: HeaderMap) -> Response {
    if let Err(r) = require(&st, &headers, Role::Viewer) {
        return r;
    }
    (
        [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
        include_str!("../web/trend-xy.js"),
    )
        .into_response()
}

/// How the trend tool draws a pen. Same names as `TagRole` and `dim_tag.kind`.
pub fn role_name(r: TagRole) -> &'static str {
    match r {
        TagRole::Analog => "analog",
        TagRole::Flow => "flow",
        TagRole::Counter => "counter",
        TagRole::Digital => "digital",
        TagRole::State => "state",
        TagRole::Identity => "identity",
    }
}

/// Best guess of the kind of a tag that has no role in the model (for instance a
/// tag that is no longer deployed, or one from a `[[plc]]` section). The user can
/// override it per pen.
pub fn guess_kind(name: &str, data_type: Option<&DataType>) -> &'static str {
    match data_type {
        Some(DataType::Bool) => return "digital",
        Some(DataType::String(_)) | Some(DataType::Char) => return "identity",
        _ => {}
    }
    let mut parts: Vec<String> = name.split('.').map(|p| p.to_ascii_lowercase()).collect();
    let last = parts.last().cloned().unwrap_or_default();
    let last = last.as_str();
    // `FT01.TT.PV`: the first segment is the object (FT01 = fermentation tank, not a
    // flow transmitter); the instrument letters are in the segments after it.
    if parts.len() >= 3 {
        parts.remove(0);
    }
    let has = |words: &[&str]| words.iter().any(|w| last.contains(w));
    if has(&[
        "batch", "work", "product", "material", "recipe", "recept", "order", "lot",
    ]) {
        return "identity";
    }
    if has(&[
        "step", "stap", "state", "status", "mode", "toestand", "fase", "phase",
    ]) {
        return "state";
    }
    if matches!(
        last,
        "open"
            | "closed"
            | "dicht"
            | "run"
            | "running"
            | "draait"
            | "on"
            | "off"
            | "aan"
            | "uit"
            | "held"
            | "fault"
            | "storing"
            | "alarm"
            | "auto"
            | "manual"
            | "hand"
            | "local"
            | "ready"
    ) {
        return "digital";
    }
    if has(&["total", "totaal", "count", "teller", "hours", "uren"]) {
        return "counter";
    }
    // ISA-5.1 letters on the instrument segment: FQ = totaliser, F* = flow.
    for p in &parts {
        let p = p.as_str();
        if p.starts_with("fq") {
            return "counter";
        }
        if p.starts_with("ft") || p.starts_with("fic") || p.starts_with("fi") {
            return "flow";
        }
    }
    "analog"
}

#[derive(Serialize, Clone, Default)]
pub(crate) struct TrendTag {
    pub(crate) name: String,
    pub(crate) unit: Option<String>,
    pub(crate) description: Option<String>,
    #[serde(skip_serializing_if = "skipper_core::i18n::Translations::is_empty")]
    pub(crate) description_i18n: skipper_core::i18n::Translations,
    pub(crate) kind: &'static str,
    /// `model` when the kind comes from the template, `guess` otherwise.
    pub(crate) kind_source: &'static str,
    /// Currently deployed on this node (live values available).
    pub(crate) live: bool,
    /// Analog alarm limits, drawn as dashed lines on the pen.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) limits: Vec<Limit>,
}

#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct Limit {
    pub name: String,
    pub value: f64,
    /// `above` or `below`.
    pub side: &'static str,
    pub priority: u16,
}

/// The analog limits of a tag's alarms (discrete alarms have no line).
pub fn limits(alarms: &[skipper_core::alarm::AlarmDef]) -> Vec<Limit> {
    use skipper_core::alarm::Condition;
    alarms
        .iter()
        .filter_map(|a| {
            let (value, side) = match a.condition {
                Condition::Above { limit } => (limit, "above"),
                Condition::Below { limit } => (limit, "below"),
                Condition::Equals { .. } => return None,
            };
            Some(Limit {
                name: a.name.clone(),
                value,
                side,
                priority: a.priority,
            })
        })
        .collect()
}

async fn tags(State(st): State<St>, headers: HeaderMap) -> Response {
    if let Err(r) = require(&st, &headers, Role::Viewer) {
        return r;
    }
    let scope = Scope::asking(&st, &headers);
    let mut tags = catalog(&st).await;
    tags.retain(|name, _| scope.sees_tag(name));
    Json(tags.into_values().collect::<Vec<_>>()).into_response()
}

/// Every historised tag by name: from the history database and from the model.
pub(crate) async fn catalog(st: &ApiState) -> BTreeMap<String, TrendTag> {
    let live = st.live.tags.read().map(|t| t.clone()).unwrap_or_default();
    let mut out: BTreeMap<String, TrendTag> = BTreeMap::new();
    match skipper_historian::connect(&st.historian_conn).await {
        Ok(client) => match skipper_historian::reader::catalog(&client).await {
            Ok(list) => {
                for t in list {
                    // The historian keeps the type as written by the runtime ("BOOL", "REAL").
                    let dt = t.data_type.clone().and_then(|d| {
                        serde_json::from_value::<DataType>(serde_json::Value::String(d)).ok()
                    });
                    out.insert(
                        t.name.clone(),
                        TrendTag {
                            kind: guess_kind(&t.name, dt.as_ref()),
                            kind_source: "guess",
                            name: t.name,
                            unit: t.unit,
                            description: t.description,
                            description_i18n: Default::default(),
                            live: false,
                            limits: Vec::new(),
                        },
                    );
                }
            }
            Err(e) => warn!(error = %e, "trend tag catalog failed"),
        },
        Err(e) => warn!(error = %e, "trend: no history database"),
    }
    for t in live.values().filter(|t| t.historize) {
        let (kind, kind_source) = match t.role {
            Some(r) => (role_name(r), "model"),
            None => (guess_kind(&t.name, Some(&t.data_type)), "guess"),
        };
        out.insert(
            t.name.clone(),
            TrendTag {
                name: t.name.clone(),
                unit: t.unit.clone(),
                description: (!t.description.is_empty()).then(|| t.description.clone()),
                description_i18n: t.description_i18n.clone(),
                kind,
                kind_source,
                live: true,
                limits: limits(&t.alarms),
            },
        );
    }
    out
}

#[derive(Deserialize)]
struct DataQ {
    /// Comma-separated tag names.
    tags: String,
    from: DateTime<Utc>,
    to: DateTime<Utc>,
    /// Plot width in pixels; decides between raw samples and envelopes.
    #[serde(default = "default_width")]
    width: u32,
}

fn default_width() -> u32 {
    1200
}

/// The historian stores strings as the value's display form, `'B000103'`.
pub fn unquote(s: &str) -> &str {
    s.strip_prefix('\'')
        .and_then(|x| x.strip_suffix('\''))
        .unwrap_or(s)
}

fn ms(ts: DateTime<Utc>) -> i64 {
    ts.timestamp_millis()
}

async fn data(State(st): State<St>, headers: HeaderMap, Query(q): Query<DataQ>) -> Response {
    if let Err(r) = require(&st, &headers, Role::Viewer) {
        return r;
    }
    if q.to <= q.from {
        return (StatusCode::BAD_REQUEST, "to must be after from").into_response();
    }
    let names: Vec<&str> = q
        .tags
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .take(MAX_PENS)
        .collect();
    let client = match skipper_historian::connect(&st.historian_conn).await {
        Ok(c) => c,
        Err(e) => return (StatusCode::SERVICE_UNAVAILABLE, e.to_string()).into_response(),
    };
    let width = q.width.clamp(100, 4000) as i64;
    let span = (q.to - q.from).num_milliseconds().max(1);
    let bucket = Duration::from_millis((span / width).max(1) as u64);
    let mut series = Vec::new();
    let scope = Scope::asking(&st, &headers);
    for name in names {
        if !scope.sees_tag(name) {
            return (StatusCode::FORBIDDEN, not_visible(name)).into_response();
        }
        match pen(&client, name, q.from, q.to, width, bucket).await {
            Ok(v) => series.push(v),
            Err(e) => {
                warn!(error = %e, tag = name, "trend query failed");
                return (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response();
            }
        }
    }
    let gaps = crate::collecting::gaps(&client, q.from, q.to).await;
    Json(json!({
        "from": ms(q.from),
        "to": ms(q.to),
        "bucket_ms": bucket.as_millis() as u64,
        "series": series,
        "gaps": gaps.iter().map(|(a, b)| [ms(*a), ms(*b)]).collect::<Vec<_>>(),
    }))
    .into_response()
}

/// Why the history of a tag is not given.
pub(crate) fn not_visible(tag: &str) -> String {
    format!("{tag} is not visible for your role")
}

async fn pen(
    client: &tokio_postgres::Client,
    tag: &str,
    from: DateTime<Utc>,
    to: DateTime<Utc>,
    width: i64,
    bucket: Duration,
) -> Result<Value, tokio_postgres::Error> {
    use skipper_historian::reader;
    let before = reader::last_before(client, tag, from).await?;
    let is_text = before.as_ref().is_some_and(|p| p.value_text.is_some());
    let n = reader::count(client, tag, from, to).await?;
    let raw_ok = n <= width * RAW_PER_COLUMN || is_text;
    let point = |p: &reader::HistoryPoint| json!({ "t": ms(p.ts), "v": p.value_num, "s": p.value_text.as_deref().map(unquote), "g": p.quality.is_good() });
    let before_json = before.as_ref().map(point);
    if raw_ok {
        let rows = reader::raw(client, tag, from, to, RAW_LIMIT).await?;
        let text = is_text || rows.iter().any(|p| p.value_text.is_some());
        return Ok(json!({
            "tag": tag,
            "mode": "raw",
            "text": text,
            "count": n,
            "truncated": n > RAW_LIMIT,
            "before": before_json,
            "points": rows.iter().map(point).collect::<Vec<_>>(),
        }));
    }
    let rows = reader::envelope(client, tag, from, to, bucket).await?;
    Ok(json!({
        "tag": tag,
        "mode": "envelope",
        "text": false,
        "count": n,
        "truncated": false,
        "before": before_json,
        "points": rows.iter().map(|e| json!({
            "t": ms(e.bucket), "f": e.first, "l": e.last, "lo": e.min, "hi": e.max,
            "lt": ms(e.last_ts), "bad": e.not_good,
        })).collect::<Vec<_>>(),
    }))
}

#[derive(Deserialize)]
struct BatchQ {
    from: DateTime<Utc>,
    to: DateTime<Utc>,
    unit: Option<String>,
    /// Find batches by (part of) batch id, work id or product, regardless of time.
    search: Option<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Span {
    pub start: i64,
    pub end: Option<i64>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct StepSpan {
    pub step_no: Option<i32>,
    pub element: String,
    pub start: i64,
    pub end: Option<i64>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Batch {
    pub unit: String,
    pub batch_id: String,
    pub work_id: Option<String>,
    pub product: Option<String>,
    pub recipe: Option<String>,
    pub start: i64,
    pub end: Option<i64>,
    /// `running`, `done` or `aborted`.
    pub status: &'static str,
    pub steps: Vec<StepSpan>,
    pub holds: Vec<Span>,
}

/// One row of `batch_event`, as far as the trend tool needs it.
#[derive(Debug, Clone)]
pub struct Ev {
    pub ts: i64,
    pub unit: String,
    pub work_id: Option<String>,
    pub batch_id: String,
    pub level: String,
    pub element: String,
    pub step_no: Option<i32>,
    pub event: String,
    pub product: Option<String>,
    pub recipe: Option<String>,
}

/// Fold ordered events into batches with their steps and hold periods. Events of a
/// batch that started before the window still count: the query fetches whole
/// batches.
pub fn fold(events: &[Ev]) -> Vec<Batch> {
    let mut map: BTreeMap<(String, String), Batch> = BTreeMap::new();
    for e in events {
        let b = map
            .entry((e.unit.clone(), e.batch_id.clone()))
            .or_insert_with(|| Batch {
                unit: e.unit.clone(),
                batch_id: e.batch_id.clone(),
                work_id: e.work_id.clone(),
                product: e.product.clone(),
                recipe: e.recipe.clone(),
                start: e.ts,
                end: None,
                status: "running",
                steps: Vec::new(),
                holds: Vec::new(),
            });
        b.start = b.start.min(e.ts);
        if b.work_id.is_none() {
            b.work_id.clone_from(&e.work_id);
        }
        if b.product.is_none() {
            b.product.clone_from(&e.product);
        }
        match (e.level.as_str(), e.event.as_str()) {
            ("batch", "end") => {
                b.end = Some(e.ts);
                b.status = "done";
            }
            ("batch", "abort") => {
                b.end = Some(e.ts);
                b.status = "aborted";
            }
            ("batch", "hold") => b.holds.push(Span {
                start: e.ts,
                end: None,
            }),
            ("batch", "restart") => {
                if let Some(h) = b.holds.iter_mut().rev().find(|h| h.end.is_none()) {
                    h.end = Some(e.ts);
                }
            }
            (_, "start") if e.level != "batch" => b.steps.push(StepSpan {
                step_no: e.step_no,
                element: e.element.clone(),
                start: e.ts,
                end: None,
            }),
            (_, "end" | "abort") if e.level != "batch" => {
                if let Some(s) = b
                    .steps
                    .iter_mut()
                    .rev()
                    .find(|s| s.end.is_none() && s.element == e.element)
                {
                    s.end = Some(e.ts);
                }
            }
            _ => {}
        }
    }
    let mut out: Vec<Batch> = map.into_values().collect();
    for b in &mut out {
        // A finished batch closes whatever was left open.
        if let Some(end) = b.end {
            for s in b.steps.iter_mut().filter(|s| s.end.is_none()) {
                s.end = Some(end);
            }
            for h in b.holds.iter_mut().filter(|h| h.end.is_none()) {
                h.end = Some(end);
            }
        }
    }
    out.sort_by_key(|b| b.start);
    out
}

async fn batches(State(st): State<St>, headers: HeaderMap, Query(q): Query<BatchQ>) -> Response {
    if let Err(r) = require(&st, &headers, Role::Viewer) {
        return r;
    }
    let client = match skipper_historian::connect(&st.historian_conn).await {
        Ok(c) => c,
        Err(e) => return (StatusCode::SERVICE_UNAVAILABLE, e.to_string()).into_response(),
    };
    // Whole batches that overlap the window (or match the search), with all their events.
    let search = q
        .search
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| {
            format!(
                "%{}%",
                s.replace('\\', "\\\\")
                    .replace('%', "\\%")
                    .replace('_', "\\_")
            )
        });
    let sql = "WITH b AS (
                 SELECT unit, batch_id FROM batch_event
                  WHERE ($5::text IS NULL AND ts >= $1::timestamptz - interval '7 days' AND ts < $2::timestamptz
                         OR $5::text IS NOT NULL AND (batch_id ILIKE $5 OR work_id ILIKE $5 OR product ILIKE $5))
                    AND ($3::text IS NULL OR unit = $3)
                  GROUP BY unit, batch_id
                 HAVING $5::text IS NOT NULL
                     OR (min(ts) < $2::timestamptz AND (max(ts) >= $1::timestamptz OR NOT bool_or(level = 'batch' AND event IN ('end', 'abort'))))
                  ORDER BY min(ts) DESC
                  LIMIT $4)
               SELECT e.ts, e.unit, e.work_id, e.batch_id, e.level, e.element, e.step_no, e.event, e.product, e.recipe
                 FROM batch_event e JOIN b USING (unit, batch_id)
                ORDER BY e.ts, e.id";
    let limit: i64 = if search.is_some() { 50 } else { 500 };
    let rows = match client
        .query(sql, &[&q.from, &q.to, &q.unit, &limit, &search])
        .await
    {
        Ok(r) => r,
        // No batch_event table yet: no batches.
        Err(e) if e.code() == Some(&tokio_postgres::error::SqlState::UNDEFINED_TABLE) => {
            return Json(Vec::<Batch>::new()).into_response()
        }
        Err(e) => {
            warn!(error = %e, "batch query failed");
            return (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response();
        }
    };
    let scope = Scope::asking(&st, &headers);
    let events: Vec<Ev> = rows
        .iter()
        .filter(|r| scope.sees(r.get(1)))
        .map(|r| Ev {
            ts: ms(r.get(0)),
            unit: r.get(1),
            work_id: r.get(2),
            batch_id: r.get(3),
            level: r.get(4),
            element: r.get(5),
            step_no: r.get(6),
            event: r.get(7),
            product: r.get(8),
            recipe: r.get(9),
        })
        .collect();
    Json(fold(&events)).into_response()
}

#[derive(Deserialize)]
struct AlarmQ {
    from: DateTime<Utc>,
    to: DateTime<Utc>,
}

/// Alarm journal entries in the window, plus those of the day before so that an
/// alarm raised before the window still shows as active from its left edge.
async fn alarms(State(st): State<St>, headers: HeaderMap, Query(q): Query<AlarmQ>) -> Response {
    if let Err(r) = require(&st, &headers, Role::Viewer) {
        return r;
    }
    let client = match skipper_historian::connect(&st.historian_conn).await {
        Ok(c) => c,
        Err(e) => return (StatusCode::SERVICE_UNAVAILABLE, e.to_string()).into_response(),
    };
    let rows = client
        .query(
            "SELECT ts, tag, alarm, event, priority, message, user_name FROM alarm_event
              WHERE ts >= $1::timestamptz - interval '1 day' AND ts < $2::timestamptz
              ORDER BY ts, id LIMIT 20000",
            &[&q.from, &q.to],
        )
        .await;
    let scope = Scope::asking(&st, &headers);
    match rows {
        Ok(rows) => Json(
            rows.iter()
                .filter(|r| scope.sees_tag(r.get(1)))
                .map(|r| {
                    json!({
                        "t": ms(r.get(0)), "tag": r.get::<_, String>(1), "alarm": r.get::<_, String>(2),
                        "event": r.get::<_, String>(3), "priority": r.get::<_, i16>(4),
                        "message": r.get::<_, String>(5), "user": r.get::<_, Option<String>>(6),
                    })
                })
                .collect::<Vec<_>>(),
        )
        .into_response(),
        Err(e) if e.code() == Some(&tokio_postgres::error::SqlState::UNDEFINED_TABLE) => {
            Json(Vec::<Value>::new()).into_response()
        }
        Err(e) => {
            warn!(error = %e, "alarm query failed");
            (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response()
        }
    }
}

pub(crate) async fn config_client(st: &ApiState) -> Result<tokio_postgres::Client, Response> {
    let Some(conn) = &st.config_conn else {
        return Err((
            StatusCode::SERVICE_UNAVAILABLE,
            "no configuration database ([config_db]) configured",
        )
            .into_response());
    };
    let mut c = skipper_historian::connect(conn)
        .await
        .map_err(|e| (StatusCode::SERVICE_UNAVAILABLE, e.to_string()).into_response())?;
    crate::steptext::migrate(&mut c)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response())?;
    Ok(c)
}

/// Languages to try for step texts: the requested one, its parent language, then the
/// runtime's base language (always last: it fixes the phase keys).
pub(crate) fn lang_order(st: &ApiState, requested: Option<&str>) -> Vec<String> {
    let base = st.i18n.base_language().to_string();
    let mut out: Vec<String> = requested
        .and_then(skipper_core::i18n::normalize_lang)
        .map(|l| skipper_core::i18n::lang_chain(&l))
        .unwrap_or_default();
    out.retain(|l| *l != base);
    out.push(base);
    out
}

#[derive(Deserialize)]
struct LangQ {
    lang: Option<String>,
}

/// Everything the trend tool needs to label dimensions: step texts with their
/// phase, phase views, and which template each deployed unit is an instance of.
async fn context(State(st): State<St>, headers: HeaderMap, Query(q): Query<LangQ>) -> Response {
    let user = match require(&st, &headers, Role::Viewer) {
        Ok(u) => u,
        Err(r) => return r,
    };
    let can_edit = require(&st, &headers, Role::Engineer).is_ok();
    let scope = Scope::asking(&st, &headers);
    let templates: BTreeMap<String, String> = st
        .live
        .objects
        .read()
        .map(|o| {
            o.iter()
                .filter(|x| scope.sees(&x.name))
                .map(|x| (x.name.clone(), x.template.clone()))
                .collect()
        })
        .unwrap_or_default();
    let langs = lang_order(&st, q.lang.as_deref());
    let lang = langs.first().cloned().unwrap_or_default();
    let (texts, views, note) = match config_client(&st).await {
        Ok(c) => match (
            crate::steptext::list(&c, &langs, true).await,
            crate::steptext::views(&c).await,
        ) {
            (Ok(t), Ok(v)) => (t, v, None),
            (Err(e), _) | (_, Err(e)) => (Vec::new(), Vec::new(), Some(e.to_string())),
        },
        Err(_) => (
            Vec::new(),
            Vec::new(),
            Some("no configuration database".to_string()),
        ),
    };
    Json(json!({
        "user": user, "can_edit": can_edit && st.config_conn.is_some(), "lang": lang,
        "base_lang": st.i18n.base_language(),
        "templates": templates, "step_texts": texts, "phase_views": views, "note": note,
    }))
    .into_response()
}

async fn put_steptext(
    State(st): State<St>,
    headers: HeaderMap,
    Json(mut t): Json<crate::steptext::StepText>,
) -> Response {
    let user = match require(&st, &headers, Role::Engineer) {
        Ok(u) => u,
        Err(r) => return r,
    };
    let lang = if t.lang.trim().is_empty() {
        Some(st.i18n.base_language().to_string())
    } else {
        skipper_core::i18n::normalize_lang(&t.lang)
    };
    let Some(lang) = lang else {
        return (StatusCode::BAD_REQUEST, "lang is not a language tag").into_response();
    };
    t.lang = lang;
    if t.scope.trim().is_empty() || t.text.chars().count() > 200 {
        return (
            StatusCode::BAD_REQUEST,
            "scope is required and the text has at most 200 characters",
        )
            .into_response();
    }
    let client = match config_client(&st).await {
        Ok(c) => c,
        Err(r) => return r,
    };
    match crate::steptext::put(&client, &t, &user).await {
        Ok(old) => {
            let e = skipper_audit::AuditEvent::new(
                skipper_audit::Category::Engineering,
                "step_text",
                &user,
            )
            .object(format!("{}/{}", t.scope, t.step_no))
            .change(
                old.map(|o| json!({ "text": o.text, "phase": o.phase })),
                (!t.text.trim().is_empty())
                    .then(|| json!({ "text": t.text.trim(), "phase": t.phase })),
            )
            .details(json!({ "lang": t.lang, "via": "trend" }));
            st.audit.record(e).await;
            StatusCode::NO_CONTENT.into_response()
        }
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

async fn put_phaseview(
    State(st): State<St>,
    headers: HeaderMap,
    Json(v): Json<crate::steptext::PhaseView>,
) -> Response {
    let user = match require(&st, &headers, Role::Engineer) {
        Ok(u) => u,
        Err(r) => return r,
    };
    if v.scope.trim().is_empty() || v.phase.trim().is_empty() || v.attributes.len() > MAX_PENS {
        return (StatusCode::BAD_REQUEST, "scope, fase en max. 16 attributen").into_response();
    }
    let client = match config_client(&st).await {
        Ok(c) => c,
        Err(r) => return r,
    };
    match crate::steptext::put_view(&client, &v, &user).await {
        Ok(()) => {
            let e = skipper_audit::AuditEvent::new(
                skipper_audit::Category::Engineering,
                "phase_view",
                &user,
            )
            .object(format!("{}/{}", v.scope, v.phase))
            .change(None, Some(json!(v.attributes)))
            .details(json!({ "via": "trend" }));
            st.audit.record(e).await;
            StatusCode::NO_CONTENT.into_response()
        }
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

#[derive(Deserialize)]
struct MissingQ {
    #[serde(default = "default_days")]
    days: i32,
    lang: Option<String>,
}

fn default_days() -> i32 {
    30
}

/// Step numbers that ran in the last `days` days but have no text: the engineer's
/// worklist. A text for the unit, its template or `*` counts.
async fn missing(State(st): State<St>, headers: HeaderMap, Query(q): Query<MissingQ>) -> Response {
    if let Err(r) = require(&st, &headers, Role::Viewer) {
        return r;
    }
    let hist = match skipper_historian::connect(&st.historian_conn).await {
        Ok(c) => c,
        Err(e) => return (StatusCode::SERVICE_UNAVAILABLE, e.to_string()).into_response(),
    };
    let seen = match hist
        .query(
            "SELECT unit, step_no, count(*)::bigint, max(ts) FROM batch_event
              WHERE step_no IS NOT NULL AND event = 'start' AND ts > now() - make_interval(days => $1)
              GROUP BY unit, step_no ORDER BY unit, step_no",
            &[&q.days.clamp(1, 3660)],
        )
        .await
    {
        Ok(r) => r,
        Err(e) if e.code() == Some(&tokio_postgres::error::SqlState::UNDEFINED_TABLE) => {
            return Json(Vec::<Value>::new()).into_response()
        }
        Err(e) => return (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    };
    let texts = match config_client(&st).await {
        Ok(c) => crate::steptext::list(&c, &lang_order(&st, q.lang.as_deref()), false)
            .await
            .unwrap_or_default(),
        Err(_) => Vec::new(),
    };
    let templates: BTreeMap<String, String> = st
        .live
        .objects
        .read()
        .map(|o| {
            o.iter()
                .map(|x| (x.name.clone(), x.template.clone()))
                .collect()
        })
        .unwrap_or_default();
    let scope = Scope::asking(&st, &headers);
    let out: Vec<Value> = seen
        .iter()
        .filter(|r| scope.sees(r.get(0)))
        .filter_map(|r| {
            let unit: String = r.get(0);
            let step: i32 = r.get(1);
            let tpl = templates.get(&unit);
            let known = texts.iter().any(|t| {
                t.step_no == step && (t.scope == unit || Some(&t.scope) == tpl || t.scope == "*")
            });
            (!known).then(|| {
                json!({ "unit": unit, "step_no": step, "runs": r.get::<_, i64>(2),
                        "last": ms(r.get(3)), "template": tpl })
            })
        })
        .collect();
    Json(out).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guesses_kinds_from_names_and_types() {
        assert_eq!(guess_kind("FT01.TT.PV", None), "analog");
        assert_eq!(guess_kind("PA01.FT.PV", None), "flow");
        assert_eq!(guess_kind("PA01.FQ.Total", None), "counter");
        assert_eq!(guess_kind("FT01.AT.PV", None), "analog");
        assert_eq!(guess_kind("FT101.PV", None), "flow");
        assert_eq!(unquote("'B1'"), "B1");
        assert_eq!(unquote("B1"), "B1");
        assert_eq!(guess_kind("FT01.XV_IN.Open", None), "digital");
        assert_eq!(guess_kind("FT01.Step", None), "state");
        assert_eq!(guess_kind("WW100100.MaterialID", None), "identity");
        assert_eq!(
            guess_kind("WW100100_PL100101_Xfer.Actief", Some(&DataType::Bool)),
            "digital"
        );
        assert_eq!(guess_kind("FT01.BatchId", None), "identity");
        assert_eq!(guess_kind("FT01.WorkId", None), "identity");
        assert_eq!(guess_kind("ONTV.P101.Draait", None), "digital");
        assert_eq!(guess_kind("X.Y", Some(&DataType::Bool)), "digital");
        assert_eq!(guess_kind("X.Y", Some(&DataType::String(20))), "identity");
    }

    fn ev(ts: i64, level: &str, element: &str, event: &str) -> Ev {
        Ev {
            ts,
            unit: "FT01".into(),
            work_id: Some("W1".into()),
            batch_id: "B1".into(),
            level: level.into(),
            element: element.into(),
            step_no: element.parse().ok(),
            event: event.into(),
            product: Some("Yoghurt".into()),
            recipe: None,
        }
    }

    #[test]
    fn folds_events_into_batches() {
        let b = fold(&[
            ev(0, "batch", "B1", "start"),
            ev(0, "step", "10", "start"),
            ev(5, "step", "10", "end"),
            ev(5, "step", "20", "start"),
            ev(6, "batch", "B1", "hold"),
            ev(8, "batch", "B1", "restart"),
            ev(9, "batch", "B1", "end"),
        ]);
        assert_eq!(b.len(), 1);
        let b = &b[0];
        assert_eq!((b.start, b.end, b.status), (0, Some(9), "done"));
        assert_eq!(b.steps.len(), 2);
        assert_eq!(b.steps[0].end, Some(5));
        // Left open by the PLC, closed by the batch end.
        assert_eq!((b.steps[1].step_no, b.steps[1].end), (Some(20), Some(9)));
        assert_eq!(
            b.holds,
            vec![Span {
                start: 6,
                end: Some(8)
            }]
        );
    }

    #[test]
    fn running_batch_stays_open() {
        let b = fold(&[ev(0, "batch", "B1", "start"), ev(1, "step", "10", "start")]);
        assert_eq!(
            (b[0].end, b[0].status, b[0].steps[0].end),
            (None, "running", None)
        );
    }
}
