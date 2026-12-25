//! Screen with the events: when they were, how long, and why.
//!
//! | Route                     | Role     | What                                              |
//! |---------------------------|----------|---------------------------------------------------|
//! | `GET /events`             | viewer   | Screen: list, and the time per reason             |
//! | `GET /trend-events.js`    | viewer   | Their rows in the trend tool                      |
//! | `GET /api/events`         | viewer   | Events in a period                                |
//! | `PUT /api/events/{id}`    | operator | Choose the reason, and a comment; audited         |
//! | `PUT /api/events/reasons` | engineer | Change a list of reasons; audited                 |

use super::api::{away, refuse};
use super::events::VISIBLE;
use crate::api::{identify, require, ApiState};
use crate::auth::Role;
use crate::roles::Scope;
use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{get, put};
use axum::{Json, Router};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::json;
use skipper_analytics::Formula;
use skipper_audit::{AuditEvent, Category};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use tokio_postgres::{Client, Error};

type St = Arc<ApiState>;

/// Events in one answer.
const MAX_LIST: i64 = 5000;
/// Characters of a comment or a reason.
const MAX_TEXT: usize = 500;
const MAX_REASONS: usize = 200;

pub fn routes() -> Router<St> {
    Router::new()
        .route("/events", get(page))
        .route("/trend-events.js", get(script))
        .route("/api/events", get(list))
        .route("/api/events/reasons", put(change_reasons))
        .route("/api/events/{id}", put(fill_in))
}

async fn page(State(st): State<St>, headers: HeaderMap) -> Response {
    if let Err(r) = require(&st, &headers, Role::Viewer) {
        return r;
    }
    Html(include_str!("../../web/events.html")).into_response()
}

async fn script(State(st): State<St>, headers: HeaderMap) -> Response {
    if let Err(r) = require(&st, &headers, Role::Viewer) {
        return r;
    }
    (
        [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
        include_str!("../../web/trend-events.js"),
    )
        .into_response()
}

/// Not there before something was calculated for the first time.
async fn there(c: &Client) -> Result<bool, Error> {
    let r = c
        .query_one("SELECT to_regclass('event') IS NOT NULL", &[])
        .await?;
    Ok(r.get(0))
}

#[derive(Debug, Clone, Serialize)]
pub struct Listed {
    id: i64,
    pub tag: String,
    /// What the tag says about itself.
    pub description: String,
    pub began: i64,
    /// `None` while it goes on.
    pub ended: Option<i64>,
    list: String,
    reason_id: Option<i32>,
    pub group: Option<String>,
    pub reason: Option<String>,
    pub comment: String,
    pub by: Option<String>,
    filled_at: Option<i64>,
}

/// Events that were going on in the period, the newest first.
pub async fn read(
    st: &ApiState,
    c: &Client,
    from: DateTime<Utc>,
    to: DateTime<Utc>,
    limit: i64,
) -> Result<Vec<Listed>, Error> {
    if !there(c).await? {
        return Ok(Vec::new());
    }
    let rows = c
        .query(
            &format!(
                "SELECT e.id, t.name, e.began, e.ended, e.list, e.reason_id, r.grp, r.reason,
                        e.comment, e.filled_by, e.filled_at
                   FROM event e JOIN tag t ON t.id = e.tag_id
                   LEFT JOIN event_reason r ON r.id = e.reason_id
                  WHERE {VISIBLE} AND e.began < $2 AND (e.ended IS NULL OR e.ended > $1)
                  ORDER BY e.began DESC LIMIT $3"
            ),
            &[&from, &to, &limit],
        )
        .await?;
    let known = st.live.tags.read().ok();
    let ms = |t: DateTime<Utc>| t.timestamp_millis();
    Ok(rows
        .iter()
        .map(|r| {
            let tag: String = r.get(1);
            let info = known.as_ref().and_then(|k| k.get(&tag));
            Listed {
                id: r.get(0),
                description: info.map(|i| i.description.clone()).unwrap_or_default(),
                tag,
                began: ms(r.get(2)),
                ended: r.get::<_, Option<_>>(3).map(ms),
                list: r.get(4),
                reason_id: r.get(5),
                group: r.get(6),
                reason: r.get(7),
                comment: r.get(8),
                by: r.get(9),
                filled_at: r.get::<_, Option<_>>(10).map(ms),
            }
        })
        .collect())
}

#[derive(Deserialize)]
struct Period {
    from: DateTime<Utc>,
    to: DateTime<Utc>,
    /// Comma-separated: only events of these tags, of their objects, or with a condition that
    /// uses one of them.
    tags: Option<String>,
}

async fn list(State(st): State<St>, headers: HeaderMap, Query(q): Query<Period>) -> Response {
    let Some((_, role)) = identify(&st, &headers) else {
        return StatusCode::UNAUTHORIZED.into_response();
    };
    let answer = async {
        let c = skipper_historian::connect(&st.historian_conn).await?;
        let mut events = read(&st, &c, q.from, q.to, MAX_LIST).await?;
        let cut = events.len() as i64 == MAX_LIST;
        let scope = Scope::asking(&st, &headers);
        events.retain(|e| scope.sees_tag(&e.tag));
        let (mut uses, mut reasons, mut lists) = (BTreeMap::new(), Vec::new(), BTreeSet::new());
        if there(&c).await? {
            uses = conditions(&c).await?;
            uses.retain(|tag, _| scope.sees_tag(tag));
            let rows = c
                .query(
                    "SELECT id, list, grp, reason FROM event_reason WHERE active ORDER BY list, position",
                    &[],
                )
                .await?;
            for r in &rows {
                lists.insert(r.get::<_, String>(1));
                reasons.push(json!({
                    "id": r.get::<_, i32>(0), "list": r.get::<_, String>(1),
                    "group": r.get::<_, String>(2), "reason": r.get::<_, String>(3),
                }));
            }
            let rows = c.query("SELECT DISTINCT list FROM event_tag", &[]).await?;
            lists.extend(rows.iter().map(|r| r.get::<_, String>(0)));
        }
        if let Some(tags) = &q.tags {
            let tags: BTreeSet<&str> = tags.split(',').map(str::trim).collect();
            events.retain(|e| near(&tags, &uses, &e.tag));
        }
        Ok::<_, Error>(json!({
            "now": Utc::now().timestamp_millis(), "events": events, "cut": cut, "uses": uses,
            "reasons": reasons, "lists": lists,
            "may_fill": role >= Role::Operator, "may_change": role >= Role::Engineer,
        }))
    };
    match answer.await {
        Ok(a) => Json(a).into_response(),
        Err(e) => away(e),
    }
}

/// The tags in the condition of each tag that has events.
async fn conditions(c: &Client) -> Result<BTreeMap<String, Vec<String>>, Error> {
    let rows = c
        .query(
            "SELECT DISTINCT ON (f.tag_id) t.name, f.formula
               FROM calc_formula f JOIN tag t ON t.id = f.tag_id
              WHERE EXISTS (SELECT FROM event e WHERE e.tag_id = f.tag_id)
              ORDER BY f.tag_id, f.since DESC",
            &[],
        )
        .await?;
    Ok(rows
        .iter()
        .filter_map(|r| {
            let f = Formula::parse(r.get(1)).ok()?;
            Some((r.get(0), f.tags().to_vec()))
        })
        .collect())
}

/// Does an event tag have to do with one of these: itself, its object or its condition?
fn near(tags: &BTreeSet<&str>, uses: &BTreeMap<String, Vec<String>>, tag: &str) -> bool {
    let object = |t: &str| t.split('.').next().unwrap_or(t).to_string();
    let own = object(tag);
    tags.iter().any(|t| object(t) == own)
        || uses
            .get(tag)
            .is_some_and(|u| u.iter().any(|u| tags.contains(u.as_str())))
}

#[derive(Deserialize)]
struct FillIn {
    reason_id: Option<i32>,
    #[serde(default)]
    comment: String,
}

async fn fill_in(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<i64>,
    Json(q): Json<FillIn>,
) -> Response {
    let user = match require(&st, &headers, Role::Operator) {
        Ok(u) => u,
        Err(r) => return r,
    };
    let comment = q.comment.trim();
    if comment.chars().count() > MAX_TEXT {
        return refuse(format!("a comment has at most {MAX_TEXT} characters"));
    }
    let done = async {
        let mut c = skipper_historian::connect(&st.historian_conn).await?;
        let tx = c.transaction().await?;
        let old = tx
            .query_opt(
                "SELECT t.name, e.began, r.grp, r.reason, e.comment, e.list
                   FROM event e JOIN tag t ON t.id = e.tag_id
                   LEFT JOIN event_reason r ON r.id = e.reason_id
                  WHERE e.id = $1 AND NOT e.dropped FOR UPDATE OF e",
                &[&id],
            )
            .await?;
        let Some(old) = old else {
            return Ok(None);
        };
        if !Scope::of(&st, &user).operates_tag(old.get(0)) {
            return Ok(Some(Err(old.get::<_, String>(0))));
        }
        let new = tx
            .query_opt(
                "SELECT grp, reason FROM event_reason WHERE id = $1 AND list = $2",
                &[&q.reason_id, &old.get::<_, String>(5)],
            )
            .await?;
        if q.reason_id.is_some() && new.is_none() {
            return Ok(None);
        }
        // Emptied again: as if nobody had been there.
        let by = (q.reason_id.is_some() || !comment.is_empty()).then_some(&user);
        tx.execute(
            "UPDATE event SET reason_id = $2, comment = $3, filled_by = $4,
                    filled_at = CASE WHEN $4::text IS NOT NULL THEN now() END, changed = clock_timestamp()
              WHERE id = $1",
            &[&id, &q.reason_id, &comment, &by],
        )
        .await?;
        tx.commit().await?;
        let reason = |group: Option<String>, reason: Option<String>| {
            reason.map(|r| match group.filter(|g| !g.is_empty()) {
                Some(g) => json!(format!("{g}: {r}")),
                None => json!(r),
            })
        };
        let new = new.map_or((None, None), |r| (Some(r.get(0)), Some(r.get(1))));
        Ok::<_, Error>(Some(Ok(AuditEvent::new(
            Category::OperatorAction,
            "event_reason",
            &user,
        )
        .object(old.get::<_, String>(0))
        .change(reason(old.get(2), old.get(3)), reason(new.0, new.1))
        .details(json!({
            "event": id, "began": old.get::<_, DateTime<Utc>>(1),
            "comment": comment, "old_comment": old.get::<_, String>(4),
        })))))
    };
    match done.await {
        Ok(Some(Ok(e))) => {
            st.audit.record(e).await;
            Json(json!({})).into_response()
        }
        Ok(Some(Err(tag))) => (StatusCode::FORBIDDEN, Scope::refusal(&tag)).into_response(),
        Ok(None) => StatusCode::NOT_FOUND.into_response(),
        Err(e) => away(e),
    }
}

#[derive(Deserialize)]
struct Reasons {
    list: String,
    reasons: Vec<Reason>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
struct Reason {
    #[serde(default)]
    group: String,
    reason: String,
}

/// Without spaces around, empty ones and doubles.
fn tidy(list: Vec<Reason>) -> Vec<Reason> {
    let mut out: Vec<Reason> = Vec::new();
    for r in list {
        let r = Reason {
            group: r.group.trim().to_string(),
            reason: r.reason.trim().to_string(),
        };
        if !r.reason.is_empty() && !out.contains(&r) {
            out.push(r);
        }
    }
    out
}

async fn change_reasons(
    State(st): State<St>,
    headers: HeaderMap,
    Json(q): Json<Reasons>,
) -> Response {
    let user = match require(&st, &headers, Role::Engineer) {
        Ok(u) => u,
        Err(r) => return r,
    };
    let reasons = tidy(q.reasons);
    let long = |s: &String| s.chars().count() > MAX_TEXT;
    if reasons.len() > MAX_REASONS || reasons.iter().any(|r| long(&r.reason) || long(&r.group)) {
        return refuse(format!(
            "at most {MAX_REASONS} reasons of {MAX_TEXT} characters"
        ));
    }
    let done = async {
        let mut c = skipper_historian::connect(&st.historian_conn).await?;
        super::store::migrate(&mut c).await?;
        let tx = c.transaction().await?;
        tx.execute(
            "UPDATE event_reason SET active = false WHERE list = $1",
            &[&q.list],
        )
        .await?;
        for (n, r) in (0i32..).zip(&reasons) {
            tx.execute(
                "INSERT INTO event_reason (list, grp, reason, position) VALUES ($1, $2, $3, $4)
                 ON CONFLICT (list, grp, reason) DO UPDATE SET active = true, position = $4",
                &[&q.list, &r.group, &r.reason, &n],
            )
            .await?;
        }
        tx.commit().await
    };
    if let Err(e) = done.await {
        return away(e);
    }
    let e = AuditEvent::new(Category::Engineering, "event_reasons", &user)
        .object(q.list)
        .details(json!({ "reasons": reasons }));
    st.audit.record(e).await;
    Json(json!({})).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn events_near_the_pens_of_a_trend() {
        let uses = BTreeMap::from([("Stop1.Active".into(), vec!["PA100100.Run".into()])]);
        let near = |pen, tag| near(&BTreeSet::from([pen]), &uses, tag);
        assert!(near("PA100100.Run", "Stop1.Active"));
        assert!(near("PA100100.Current", "PA100100.Stopped"));
        assert!(!near("PA100100.Current", "Stop1.Active"));
    }

    #[test]
    fn a_list_of_reasons_is_tidied() {
        let r = |group: &str, reason: &str| Reason {
            group: group.into(),
            reason: reason.into(),
        };
        let list = vec![r(" A ", "x "), r("A", "x"), r("", " "), r("", "x")];
        assert_eq!(tidy(list), [r("A", "x"), r("", "x")]);
    }
}
