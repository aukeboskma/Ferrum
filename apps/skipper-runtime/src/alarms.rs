//! Alarm page, alarm banner and what they need.
//!
//! | Route                       | Role     | What                                              |
//! |-----------------------------|----------|---------------------------------------------------|
//! | `GET /alarms`               | viewer   | Alarm page: current, shelved and history          |
//! | `GET /alarms.js`            | viewer   | `window.SkipperAlarms`: live list, table, dialogs  |
//! | `GET /alarm-classes.js`     | viewer   | Dialog for the priority classes                   |
//! | `GET /alarm-line.js`        | viewer   | Alarm banner for the operator screens             |
//! | `GET /alarm-scale.js`       | viewer   | Old import files to the priorities 1 to 999       |
//! | `GET /alarm-shelving.js`    | viewer   | Dialog to switch shelving on or off               |
//! | `GET /alarm-visuals.js`     | viewer   | Alarm line, alarm list, area tree, pop-up         |
//! | `GET /api/alarms`           | viewer   | Alarm list (`?shelved=true`: with shelved alarms) |
//! | `GET /api/alarms/ws`        | viewer   | WebSocket with the list and its changes ([`feed`]) |
//! | `POST /api/alarms/ack`      | operator | Acknowledge one alarm or `items`; audited         |
//! | `POST /api/alarms/shelve`   | operator | Hide `items` for a while, with a reason; audited  |
//! | `POST /api/alarms/unshelve` | operator | Show `items` again; audited                       |
//! | `GET /api/alarms/history`   | viewer   | Journal with filters, newest first, in pages      |
//! | `GET /api/alarms/occurrences` | viewer | The same, with one row per alarm                  |
//! | `GET /api/alarms/occurrences/{id}` | viewer | The events of one alarm                      |

pub mod classes;
pub mod feed;
pub mod shelving;

use crate::api::{identify, require, ApiState, Live};
use crate::auth::Role;
use crate::roles::{Scope, Watch};
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::json;
use skipper_alarms::journal::Filter;
use skipper_alarms::{Event, Transition};
use skipper_audit::{AuditEvent, Category};
use std::sync::Arc;
use tokio::sync::broadcast;
use tracing::warn;

type St = Arc<ApiState>;

/// Longest time an alarm can be shelved. Longer means the alarm itself must change.
const MAX_SHELVE_HOURS: i64 = 7 * 24;
const MAX_ITEMS: usize = 10_000;
const MAX_REASON: usize = 500;

pub fn routes() -> Router<St> {
    Router::new()
        .route("/alarms", get(page))
        .route(
            "/alarms.js",
            get(|| script(include_str!("../web/alarms.js"))),
        )
        .route(
            "/alarm-line.js",
            get(|| script(include_str!("../web/alarm-line.js"))),
        )
        .route(
            "/alarm-classes.js",
            get(|| script(include_str!("../web/alarm-classes.js"))),
        )
        .route(
            "/alarm-scale.js",
            get(|| script(include_str!("../web/alarm-scale.js"))),
        )
        .route(
            "/alarm-shelving.js",
            get(|| script(include_str!("../web/alarm-shelving.js"))),
        )
        .route(
            "/alarm-visuals.js",
            get(|| script(include_str!("../web/alarm-visuals.js"))),
        )
        .merge(classes::routes())
        .merge(shelving::routes())
        .route("/api/alarms", get(list))
        .route("/api/alarms/ws", get(ws))
        .route("/api/alarms/ack", post(ack))
        .route("/api/alarms/shelve", post(shelve))
        .route("/api/alarms/unshelve", post(unshelve))
        .route("/api/alarms/history", get(history))
        .route("/api/alarms/occurrences", get(occurrences))
        .route("/api/alarms/occurrences/{id}", get(occurrence))
}

async fn script(text: &'static str) -> Response {
    let headers = [
        (header::CONTENT_TYPE, "text/javascript; charset=utf-8"),
        (header::CACHE_CONTROL, "no-cache"),
    ];
    (headers, text).into_response()
}

/// The user, when they have the right `function`.
fn may(st: &ApiState, headers: &HeaderMap, function: &str) -> Result<String, Response> {
    let user = require(st, headers, Role::Viewer)?;
    match identify(st, headers) {
        Some((_, role)) if crate::rights::allowed(st, &user, role, function) => Ok(user),
        _ => Err((StatusCode::FORBIDDEN, format!("no right for `{function}`")).into_response()),
    }
}

/// Right to acknowledge alarms (function `alarm.ack`).
fn may_ack(st: &ApiState, headers: &HeaderMap) -> Result<String, Response> {
    may(st, headers, "alarm.ack")
}

/// Right to shelve alarms and to end it (function `alarm.shelve`).
fn may_shelve(st: &ApiState, headers: &HeaderMap) -> Result<String, Response> {
    may(st, headers, "alarm.shelve")
}

async fn page(State(st): State<St>, headers: HeaderMap) -> Response {
    if let Err(r) = require(&st, &headers, Role::Viewer) {
        return r;
    }
    Html(include_str!("../web/alarms.html")).into_response()
}

#[derive(Deserialize)]
struct ListQ {
    #[serde(default)]
    shelved: bool,
}

async fn list(State(st): State<St>, headers: HeaderMap, Query(q): Query<ListQ>) -> Response {
    if let Err(r) = require(&st, &headers, Role::Viewer) {
        return r;
    }
    let scope = Scope::asking(&st, &headers);
    if q.shelved {
        let mut rows = feed::rows(&st.live);
        feed::limit(&scope, &mut rows);
        return Json(rows).into_response();
    }
    Json(visible(&st.live, &scope)).into_response()
}

/// The alarm list, as far as somebody may see it.
pub fn visible(live: &Live, scope: &Scope) -> Vec<skipper_alarms::AlarmState> {
    let mut list = live.alarm_list();
    list.retain(|a| scope.sees_tag(&a.tag));
    list
}

async fn ws(State(st): State<St>, headers: HeaderMap, upgrade: WebSocketUpgrade) -> Response {
    let user = match require(&st, &headers, Role::Viewer) {
        Ok(u) => u,
        Err(r) => return r,
    };
    let watch = Watch::new(st.clone(), user);
    let standby = is_standby(&st.live);
    let known = identify(&st, &headers).is_some();
    let can = json!({ "can": {
        "ack": known && !standby && may_ack(&st, &headers).is_ok(),
        "shelve": known && !standby && may_shelve(&st, &headers).is_ok(),
    }, "classes": st.live.alarm_feed.classes().as_ref(), "shelving": st.live.alarm_feed.shelving() });
    upgrade.on_upgrade(move |socket| stream(st, socket, can.to_string(), watch))
}

async fn stream(st: St, mut socket: WebSocket, can: String, mut watch: Watch) {
    if socket.send(Message::Text(can.into())).await.is_err() {
        return;
    }
    // Subscribe first: a change between the two arrives twice instead of never.
    let mut rx = st.live.alarm_feed.tx.subscribe();
    let mut msg = Some(feed::full(&st.live));
    let mut look = tokio::time::interval(std::time::Duration::from_secs(2));
    loop {
        if let Some(m) = msg.take() {
            let m = feed::limited(watch.scope(), &m);
            if socket.send(Message::Text(m.as_ref().into())).await.is_err() {
                return;
            }
        }
        tokio::select! {
            r = rx.recv() => match r {
                Ok(m) => msg = Some(m),
                Err(broadcast::error::RecvError::Lagged(_)) => {
                    rx = rx.resubscribe();
                    msg = Some(feed::full(&st.live));
                }
                Err(_) => return,
            },
            _ = look.tick() => if watch.changed() {
                msg = Some(feed::full(&st.live));
            },
            m = socket.recv() => if matches!(m, Some(Ok(Message::Close(_))) | None | Some(Err(_))) {
                return;
            },
        }
    }
}

fn is_standby(live: &Live) -> bool {
    live.role.read().is_ok_and(|r| *r == "standby")
}

#[derive(Deserialize)]
struct Item {
    tag: String,
    alarm: String,
}

/// One alarm (`tag`, `alarm`) or several (`items`).
#[derive(Deserialize)]
struct AckReq {
    #[serde(flatten)]
    one: Option<Item>,
    #[serde(default)]
    items: Vec<Item>,
    #[serde(default)]
    comment: Option<String>,
}

#[derive(Deserialize)]
struct ShelveReq {
    items: Vec<Item>,
    #[serde(default)]
    reason: String,
    until: Option<DateTime<Utc>>,
    minutes: Option<i64>,
}

fn refuse(live: &Live, items: &[Item]) -> Option<Response> {
    if is_standby(live) {
        let e = "this node is standby; use the active node";
        return Some((StatusCode::SERVICE_UNAVAILABLE, e).into_response());
    }
    if items.is_empty() || items.len() > MAX_ITEMS {
        return Some((StatusCode::BAD_REQUEST, "no alarms, or too many").into_response());
    }
    None
}

/// Audit event for a transition by a user.
/// A change by a user of some alarms.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Change {
    /// Tag and alarm.
    pub items: Vec<(String, String)>,
    pub by: String,
    pub what: What,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum What {
    Ack,
    Shelve {
        reason: String,
        until: DateTime<Utc>,
    },
    Unshelve,
}

/// Carry a change out on the alarms of this server.
pub fn change(live: &Live, c: &Change) -> Vec<Transition> {
    let mut out = Vec::new();
    if let Ok(mut e) = live.alarms.lock() {
        for (tag, alarm) in &c.items {
            match &c.what {
                What::Ack => out.extend(e.ack(tag, alarm, &c.by)),
                What::Shelve { reason, until } => {
                    out.extend(e.shelve(tag, alarm, &c.by, reason, *until));
                }
                What::Unshelve => out.extend(e.unshelve(tag, alarm, &c.by)),
            }
        }
    }
    live.emit(out.clone());
    out
}

/// Carry a change out, here or on the servers that have the alarms, and record it.
async fn carry_out(
    st: &ApiState,
    headers: &HeaderMap,
    c: Change,
    comment: Option<&str>,
) -> Response {
    let (action, user) = match c.what {
        What::Ack => ("ack", c.by.clone()),
        What::Shelve { .. } => ("shelve", c.by.clone()),
        What::Unshelve => ("unshelve", c.by.clone()),
    };
    // Only where the role may operate. The others are done, like with a server that is away.
    let scope = Scope::of(st, &user);
    let (items, elsewhere): (Vec<_>, Vec<_>) = c
        .items
        .into_iter()
        .partition(|(t, _)| scope.operates_tag(t));
    // System alarms are in the monitor database, the same for every server.
    let (system, items) = crate::monitor::alarms::split(items);
    let c = Change { items, ..c };
    let what = c.what.clone();
    let (mut done, mut refused) = match st.live.screen.get() {
        _ if c.items.is_empty() => (Vec::new(), None),
        Some(s) => s.change_alarms(c).await,
        None => (change(&st.live, &c), None),
    };
    match (&what, system.is_empty()) {
        (_, true) => {}
        (What::Ack, false) => match crate::monitor::alarms::ack(st, &system, &user).await {
            Ok(t) => done.extend(t),
            Err(e) => {
                refused = Some(crate::link::Refusal {
                    status: 503,
                    error: e,
                })
            }
        },
        (_, false) => {
            let error = "system alarms cannot be shelved".to_string();
            refused = Some(crate::link::Refusal { status: 400, error });
        }
    }
    if let (Some((tag, _)), None) = (elsewhere.first(), &refused) {
        let places = st.live.alarm_feed.places();
        let error = Scope::refusal(places.object(tag));
        refused = Some(crate::link::Refusal { status: 403, error });
    }
    // Acknowledging an alarm that is over also makes it normal: one event is enough.
    let events: Vec<AuditEvent> = done
        .iter()
        .filter(|t| t.event != Event::Normal)
        .map(|t| {
            let ev = audit(headers, action, &user, t);
            match comment {
                Some(c) => ev.comment(c.to_string()),
                None => ev,
            }
        })
        .collect();
    let count = events.len();
    // Its own task: thousands of events take seconds, and a browser that goes away in the
    // meantime must not cancel them.
    let trail = st.audit.clone();
    tokio::spawn(async move { trail.record_many(events).await });
    match refused {
        // The others are done, but the user must know about these.
        Some(r) => {
            let status = StatusCode::from_u16(r.status).unwrap_or(StatusCode::BAD_GATEWAY);
            (status, r.error).into_response()
        }
        None if count == 0 && action == "ack" => {
            (StatusCode::NOT_FOUND, "no unacknowledged alarm").into_response()
        }
        None if count == 0 => (StatusCode::NOT_FOUND, "no such alarm").into_response(),
        None => Json(json!({ "ok": true, "count": count })).into_response(),
    }
}

fn pairs(items: Vec<Item>) -> Vec<(String, String)> {
    items.into_iter().map(|i| (i.tag, i.alarm)).collect()
}

fn audit(headers: &HeaderMap, action: &str, user: &str, t: &Transition) -> AuditEvent {
    let station = headers
        .get("x-forwarded-for")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("web");
    let mut details = json!({ "message": t.message, "priority": t.priority });
    if let Some(u) = t.until {
        details["until"] = json!(u);
    }
    AuditEvent::new(Category::Alarm, action, user)
        .station(station.to_string())
        .object(t.tag.to_string())
        .attribute(t.alarm.clone())
        .details(details)
}

async fn ack(State(st): State<St>, headers: HeaderMap, Json(mut req): Json<AckReq>) -> Response {
    let user = match may_ack(&st, &headers) {
        Ok(u) => u,
        Err(r) => return r,
    };
    req.items.extend(req.one.take());
    if let Some(r) = refuse(&st.live, &req.items) {
        return r;
    }
    let comment = req.comment.filter(|c| !c.trim().is_empty());
    let change = Change {
        items: pairs(req.items),
        by: user,
        what: What::Ack,
    };
    carry_out(&st, &headers, change, comment.as_deref()).await
}

/// When the shelving ends, or why the request is refused.
fn shelve_until(req: &ShelveReq, now: DateTime<Utc>) -> Result<DateTime<Utc>, &'static str> {
    if req.reason.trim().is_empty() {
        return Err("a reason is required");
    }
    if req.reason.chars().count() > MAX_REASON {
        return Err("the reason is too long");
    }
    let max = now + chrono::Duration::hours(MAX_SHELVE_HOURS);
    let until = match (req.until, req.minutes) {
        (Some(u), None) => u,
        (None, Some(m)) if (1..=MAX_SHELVE_HOURS * 60).contains(&m) => {
            now + chrono::Duration::minutes(m)
        }
        (None, Some(_)) => return Err("the end must be within 7 days"),
        _ => return Err("give an end time: `until` or `minutes`"),
    };
    if until <= now {
        return Err("the end time has passed");
    }
    // A minute of slack for a clock that differs a little.
    if until > max + chrono::Duration::minutes(1) {
        return Err("the end must be within 7 days");
    }
    Ok(until)
}

async fn shelve(State(st): State<St>, headers: HeaderMap, Json(req): Json<ShelveReq>) -> Response {
    let user = match may_shelve(&st, &headers) {
        Ok(u) => u,
        Err(r) => return r,
    };
    if let Some(r) = refuse(&st.live, &req.items) {
        return r;
    }
    if !st.live.alarm_feed.shelving() {
        let e = "shelving is switched off; an engineer can switch it on (page Alarms)";
        return (StatusCode::CONFLICT, e).into_response();
    }
    let until = match shelve_until(&req, Utc::now()) {
        Ok(u) => u,
        Err(e) => return (StatusCode::BAD_REQUEST, e).into_response(),
    };
    let reason = req.reason.trim().to_string();
    let change = Change {
        items: pairs(req.items),
        by: user,
        what: What::Shelve {
            reason: reason.clone(),
            until,
        },
    };
    carry_out(&st, &headers, change, Some(&reason)).await
}

#[derive(Deserialize)]
struct UnshelveReq {
    items: Vec<Item>,
}

async fn unshelve(
    State(st): State<St>,
    headers: HeaderMap,
    Json(req): Json<UnshelveReq>,
) -> Response {
    let user = match may_shelve(&st, &headers) {
        Ok(u) => u,
        Err(r) => return r,
    };
    if let Some(r) = refuse(&st.live, &req.items) {
        return r;
    }
    let change = Change {
        items: pairs(req.items),
        by: user,
        what: What::Unshelve,
    };
    carry_out(&st, &headers, change, None).await
}

#[derive(Deserialize)]
pub struct HistoryQ {
    pub from: Option<DateTime<Utc>>,
    pub to: Option<DateTime<Utc>>,
    /// Text in the tag, alarm, message (any language), user or reason.
    pub q: Option<String>,
    /// This object and everything below it.
    pub object: Option<String>,
    /// First four digits of the tag number, see [`section_regex`].
    pub section: Option<String>,
    /// Priorities, comma-separated, e.g. `100,500`.
    pub priority: Option<String>,
    /// Numbers of priority classes, comma-separated, e.g. `1,2` ([`classes`]).
    pub class: Option<String>,
    /// Comma-separated, e.g. `raised,acked`.
    pub event: Option<String>,
    /// Next page: time and id of the last entry so far.
    pub before: Option<DateTime<Utc>>,
    pub before_id: Option<i64>,
    pub limit: Option<i64>,
}

/// Tags like `PV100101`: 2 to 4 letters and 6 digits, of which 4 are the section.
fn section_regex(section: &str) -> Option<String> {
    (section.len() == 4 && section.bytes().all(|b| b.is_ascii_digit()))
        .then(|| format!("^[A-Za-z]{{2,4}}{section}[0-9]{{2}}([^0-9]|$)"))
}

fn text(s: Option<String>) -> Option<String> {
    s.map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

fn split(s: Option<String>) -> Option<Vec<String>> {
    text(s).map(|s| s.split(',').map(|x| x.trim().to_string()).collect())
}

/// The filter of the history, or why the request is refused.
fn filter(st: &ApiState, scope: &Scope, q: HistoryQ) -> Result<Filter, &'static str> {
    let tag_regex = match text(q.section).map(|s| section_regex(&s)) {
        Some(None) => return Err("section: four digits"),
        r => r.flatten(),
    };
    let numbers = split(q.class).map(|c| c.iter().filter_map(|x| x.parse().ok()).collect());
    let priorities = numbers
        .map(|n: Vec<usize>| classes::priorities(&st.live.alarm_feed.classes(), &n))
        .or_else(|| split(q.priority).map(|p| p.iter().filter_map(|x| x.parse().ok()).collect()));
    let mut f = Filter {
        from: q.from,
        to: q.to,
        tag_regex,
        priorities,
        events: split(q.event),
        text: text(q.q),
        before: q.before.zip(q.before_id),
        limit: q.limit.unwrap_or(200).clamp(1, 5000),
        ..Default::default()
    };
    if let Ok(tags) = st.live.tags.read() {
        let alarmed = || tags.values().filter(|t| !t.alarms.is_empty());
        if let Some(object) = text(q.object) {
            let places = st.live.alarm_feed.places();
            let below = alarmed().filter(|t| places.is_below(&t.name, &object));
            f.tags = Some(below.map(|t| t.name.clone()).collect());
        }
        if !scope.everything() {
            let seen = |t: &String| scope.sees_tag(t);
            f.tags = Some(match f.tags.take() {
                Some(tags) => tags.into_iter().filter(seen).collect(),
                None => alarmed().map(|t| t.name.clone()).filter(seen).collect(),
            });
        }
        // The journal has the base language only; find translations by the definition.
        if let Some(text) = f.text.as_ref().map(|t| t.to_lowercase()) {
            f.text_tags = alarmed()
                .filter(|t| {
                    t.alarms
                        .iter()
                        .flat_map(|d| d.message_i18n.values())
                        .any(|m| m.to_lowercase().contains(&text))
                })
                .map(|t| t.name.clone())
                .collect();
        }
    }
    Ok(f)
}

/// The history for an export: at most `limit` rows, as the API gives them. `per_event`: one
/// row per event instead of per alarm.
pub async fn export(
    st: &ApiState,
    scope: &Scope,
    q: HistoryQ,
    per_event: bool,
    limit: i64,
) -> Result<Vec<serde_json::Value>, Response> {
    let mut f = filter(st, scope, q).map_err(|e| (StatusCode::BAD_REQUEST, e).into_response())?;
    f.limit = limit;
    let c = journal(st).await?;
    if per_event {
        described(st, skipper_alarms::journal::history(&c, &f).await)
    } else {
        described(st, skipper_alarms::occurrence::list(&c, &f).await)
    }
}

async fn journal(st: &ApiState) -> Result<tokio_postgres::Client, Response> {
    crate::storage::connect_journal(&st.historian_conn)
        .await
        .ok_or_else(|| {
            let e = "history database unavailable";
            (StatusCode::SERVICE_UNAVAILABLE, e).into_response()
        })
}

/// Rows of the journal with their object and the translations of the message.
fn described<T: serde::Serialize>(
    st: &ApiState,
    rows: Result<Vec<T>, tokio_postgres::Error>,
) -> Result<Vec<serde_json::Value>, Response> {
    let rows = rows.map_err(|e| {
        warn!(error = %e, "alarm history query failed");
        (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response()
    })?;
    let places = st.live.alarm_feed.places();
    let tags = st.live.tags.read().ok();
    let out: Vec<serde_json::Value> = rows
        .iter()
        .map(|r| {
            let mut v = json!(r);
            let field = |k: &str| v[k].as_str().unwrap_or_default().to_string();
            let (tag, alarm, message) = (field("tag"), field("alarm"), field("message"));
            v["object"] = json!(places.object(&tag));
            let def = tags
                .as_ref()
                .and_then(|t| t.get(tag.as_str()))
                .and_then(|t| t.alarms.iter().find(|d| d.name == alarm));
            if let Some(tr) = def.map(|d| d.translate(&message)) {
                if !tr.is_empty() {
                    v["message_i18n"] = json!(tr);
                }
            }
            v
        })
        .collect();
    Ok(out)
}

fn answer<T: serde::Serialize>(
    st: &ApiState,
    rows: Result<Vec<T>, tokio_postgres::Error>,
) -> Response {
    match described(st, rows) {
        Ok(out) => Json(out).into_response(),
        Err(r) => r,
    }
}

async fn history(State(st): State<St>, headers: HeaderMap, Query(q): Query<HistoryQ>) -> Response {
    if let Err(r) = require(&st, &headers, Role::Viewer) {
        return r;
    }
    let f = match filter(&st, &Scope::asking(&st, &headers), q) {
        Ok(f) => f,
        Err(e) => return (StatusCode::BAD_REQUEST, e).into_response(),
    };
    match journal(&st).await {
        Ok(c) => answer(&st, skipper_alarms::journal::history(&c, &f).await),
        Err(r) => r,
    }
}

/// One row per alarm, see [`skipper_alarms::occurrence`].
async fn occurrences(
    State(st): State<St>,
    headers: HeaderMap,
    Query(q): Query<HistoryQ>,
) -> Response {
    if let Err(r) = require(&st, &headers, Role::Viewer) {
        return r;
    }
    let f = match filter(&st, &Scope::asking(&st, &headers), q) {
        Ok(f) => f,
        Err(e) => return (StatusCode::BAD_REQUEST, e).into_response(),
    };
    match journal(&st).await {
        Ok(c) => answer(&st, skipper_alarms::occurrence::list(&c, &f).await),
        Err(r) => r,
    }
}

async fn occurrence(State(st): State<St>, headers: HeaderMap, Path(id): Path<i64>) -> Response {
    if let Err(r) = require(&st, &headers, Role::Viewer) {
        return r;
    }
    match journal(&st).await {
        Ok(c) => match described(&st, skipper_alarms::occurrence::events(&c, id).await) {
            Ok(mut rows) => {
                Scope::asking(&st, &headers).keep_tags(&mut rows, "tag");
                Json(rows).into_response()
            }
            Err(r) => r,
        },
        Err(r) => r,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ack_takes_one_or_more() {
        let parse = |v| serde_json::from_value::<AckReq>(v).ok();
        let one = parse(json!({ "tag": "A.B", "alarm": "HI", "comment": "x" }));
        assert!(one.is_some_and(|r| r.one.is_some() && r.items.is_empty()));
        let many = parse(json!({ "items": [{ "tag": "A.B", "alarm": "HI" }] }));
        assert!(many.is_some_and(|r| r.one.is_none() && r.items.len() == 1));
    }

    #[test]
    fn shelving_needs_a_reason_and_an_end() {
        let now = Utc::now();
        let req = |reason: &str, minutes, until| ShelveReq {
            items: Vec::new(),
            reason: reason.into(),
            until,
            minutes,
        };
        assert!(shelve_until(&req(" ", Some(5), None), now).is_err());
        assert!(shelve_until(&req("x", None, None), now).is_err());
        assert!(shelve_until(&req("x", Some(0), None), now).is_err());
        assert!(shelve_until(&req("x", Some(i64::MAX), None), now).is_err());
        assert!(shelve_until(&req("x", None, Some(now)), now).is_err());
        let late = now + chrono::Duration::days(8);
        assert!(shelve_until(&req("x", None, Some(late)), now).is_err());
        let end = shelve_until(&req("x", Some(30), None), now);
        assert_eq!(end, Ok(now + chrono::Duration::minutes(30)));
    }

    #[test]
    fn sections() {
        assert!(section_regex("10'0").is_none());
        assert!(section_regex("100").is_none());
        assert_eq!(
            section_regex("1001").as_deref(),
            Some("^[A-Za-z]{2,4}1001[0-9]{2}([^0-9]|$)")
        );
    }
}
