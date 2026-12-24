//! Screen with all calculated tags, to calculate them over the past.
//!
//! | Route                          | Role     | What                                          |
//! |--------------------------------|----------|-----------------------------------------------|
//! | `GET /calc`                    | engineer | Screen: the calculated tags                   |
//! | `GET /api/calc`                | engineer | The tags, since when, and their last fill     |
//! | `POST /api/calc/fill`          | engineer | Calculate a tag from a moment on; audited     |
//! | `POST /api/calc/fill/{id}/stop` | engineer | Stop that; audited                           |

use super::api::{away, refuse};
use crate::api::{require, ApiState};
use crate::auth::Role;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::json;
use skipper_analytics::Formula;
use skipper_audit::{AuditEvent, Category};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use tokio_postgres::Client;

type St = Arc<ApiState>;

pub fn routes() -> Router<St> {
    Router::new()
        .route("/calc", get(page))
        .route("/api/calc", get(list))
        .route("/api/calc/fill", post(fill))
        .route("/api/calc/fill/{id}/stop", post(stop))
}

async fn page(State(st): State<St>, headers: HeaderMap) -> Response {
    if let Err(r) = require(&st, &headers, Role::Engineer) {
        return r;
    }
    Html(include_str!("../../web/calc.html")).into_response()
}

struct Tag {
    id: i32,
    formula: String,
    every_s: i32,
    since: DateTime<Utc>,
    /// Calculated tags in the formula.
    uses: Vec<String>,
}

/// The tags that are calculated now.
async fn tags(c: &Client) -> Result<BTreeMap<String, Tag>, tokio_postgres::Error> {
    // Not there before something was calculated for the first time.
    let there = c
        .query_one("SELECT to_regclass('calc_fill') IS NOT NULL", &[])
        .await?;
    if !there.get::<_, bool>(0) {
        return Ok(BTreeMap::new());
    }
    let rows = c
        .query(
            "SELECT t.name, f.tag_id, f.formula, f.every_s, f.since
               FROM calc_formula f JOIN tag t ON t.id = f.tag_id WHERE f.ended IS NULL",
            &[],
        )
        .await?;
    let names: BTreeSet<String> = rows.iter().map(|r| r.get(0)).collect();
    Ok(rows
        .iter()
        .map(|r| {
            let formula: String = r.get(2);
            let uses = Formula::parse(&formula)
                .map(|f| f.tags().to_vec())
                .unwrap_or_default()
                .into_iter()
                .filter(|n| names.contains(n))
                .collect();
            let tag = Tag {
                id: r.get(1),
                formula,
                every_s: r.get(3),
                since: r.get(4),
                uses,
            };
            (r.get(0), tag)
        })
        .collect())
}

async fn list(State(st): State<St>, headers: HeaderMap) -> Response {
    if let Err(r) = require(&st, &headers, Role::Engineer) {
        return r;
    }
    let read = async {
        let c = skipper_historian::connect(&st.historian_conn).await?;
        let tags = tags(&c).await?;
        let mut fills = BTreeMap::new();
        if !tags.is_empty() {
            let rows = c
                .query(
                    "SELECT DISTINCT ON (tag_id) tag_id, id, state, asked, begun, at, stop, problem, by_user, made, ended
                       FROM calc_fill ORDER BY tag_id, id DESC",
                    &[],
                )
                .await?;
            for r in &rows {
                let ms = |i| {
                    r.get::<_, Option<DateTime<Utc>>>(i)
                        .map(|t| t.timestamp_millis())
                };
                fills.insert(
                    r.get::<_, i32>(0),
                    json!({
                        "id": r.get::<_, i64>(1), "state": r.get::<_, String>(2),
                        "asked": ms(3), "begun": ms(4), "at": ms(5),
                        "stop": r.get::<_, bool>(6), "problem": r.get::<_, Option<String>>(7),
                        "by": r.get::<_, String>(8), "made": ms(9), "ended": ms(10),
                    }),
                );
            }
        }
        Ok::<_, tokio_postgres::Error>((tags, fills))
    };
    match read.await {
        Ok((tags, fills)) => {
            let list: Vec<_> = tags
                .iter()
                .map(|(name, t)| {
                    json!({
                        "tag": name, "formula": t.formula, "every_s": t.every_s,
                        "since": t.since.timestamp_millis(), "uses": t.uses,
                        "fill": fills.get(&t.id),
                    })
                })
                .collect();
            Json(json!({ "now": Utc::now().timestamp_millis(), "tags": list })).into_response()
        }
        Err(e) => away(e),
    }
}

#[derive(Deserialize)]
struct Ask {
    tag: String,
    from: DateTime<Utc>,
    /// First the calculated tags in the formula, when they do not go back that far.
    #[serde(default)]
    inputs: bool,
}

/// What to calculate for `tag`, in that order: a tag comes after those that it uses.
fn plan(tags: &BTreeMap<String, Tag>, tag: &str, from: DateTime<Utc>, out: &mut Vec<String>) {
    let Some(t) = tags.get(tag) else { return };
    for u in &t.uses {
        if !out.contains(u) && tags.get(u).is_some_and(|u| u.since > from) {
            plan(tags, u, from, out);
        }
    }
    out.push(tag.to_string());
}

async fn fill(State(st): State<St>, headers: HeaderMap, Json(q): Json<Ask>) -> Response {
    let user = match require(&st, &headers, Role::Engineer) {
        Ok(u) => u,
        Err(r) => return r,
    };
    if q.from >= Utc::now() {
        return refuse("the moment to begin at must be in the past");
    }
    let mut c = match skipper_historian::connect(&st.historian_conn).await {
        Ok(c) => c,
        Err(e) => return away(e),
    };
    let tags = match tags(&c).await {
        Ok(t) => t,
        Err(e) => return away(e),
    };
    if !tags.contains_key(&q.tag) {
        return refuse(format!("`{}` is not calculated", q.tag));
    }
    let names = if q.inputs {
        let mut names = Vec::new();
        plan(&tags, &q.tag, q.from, &mut names);
        names
    } else {
        vec![q.tag.clone()]
    };
    let store = async {
        let tx = c.transaction().await?;
        let mut asked = Vec::new();
        for n in &names {
            let t = &tags[n];
            let made = tx
                .execute(
                    "INSERT INTO calc_fill (tag_id, formula, every_s, asked, by_user)
                     VALUES ($1, $2, $3, $4, $5) ON CONFLICT DO NOTHING",
                    &[&t.id, &t.formula, &t.every_s, &q.from, &user],
                )
                .await?;
            if made == 1 {
                asked.push(n.clone());
            }
        }
        tx.commit().await?;
        Ok::<_, tokio_postgres::Error>(asked)
    };
    let asked = match store.await {
        Ok(a) => a,
        Err(e) => return away(e),
    };
    if !asked.contains(&q.tag) {
        return refuse(format!(
            "`{}` is being calculated over the past already",
            q.tag
        ));
    }
    let events = asked
        .iter()
        .map(|n| {
            AuditEvent::new(Category::Engineering, "calc_fill", &user)
                .object(n.clone())
                .details(json!({ "from": q.from, "formula": tags[n].formula }))
        })
        .collect();
    st.audit.record_many(events).await;
    Json(json!({ "tags": asked })).into_response()
}

async fn stop(State(st): State<St>, headers: HeaderMap, Path(id): Path<i64>) -> Response {
    let user = match require(&st, &headers, Role::Engineer) {
        Ok(u) => u,
        Err(r) => return r,
    };
    let stop = async {
        let c = skipper_historian::connect(&st.historian_conn).await?;
        c.query_opt(
            "UPDATE calc_fill f SET stop = true FROM tag t
              WHERE f.id = $1 AND t.id = f.tag_id AND f.state IN ('waiting', 'running') RETURNING t.name",
            &[&id],
        )
        .await
    };
    match stop.await {
        Ok(Some(r)) => {
            let e = AuditEvent::new(Category::Engineering, "calc_fill_stop", &user)
                .object(r.get::<_, String>(0));
            st.audit.record(e).await;
            Json(json!({})).into_response()
        }
        Ok(None) => StatusCode::NOT_FOUND.into_response(),
        Err(e) => away(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tag_comes_after_the_ones_it_uses() {
        let day = |d: i64| DateTime::from_timestamp(d * 86_400, 0).unwrap_or_default();
        let tag = |since, uses: &[&str]| Tag {
            id: 0,
            formula: String::new(),
            every_s: 10,
            since: day(since),
            uses: uses.iter().map(|u| u.to_string()).collect(),
        };
        let tags = BTreeMap::from([
            ("A".to_string(), tag(10, &[])),
            ("B".to_string(), tag(10, &["A", "Old"])),
            ("C".to_string(), tag(10, &["A", "B"])),
            ("Old".to_string(), tag(1, &[])),
        ]);
        let mut out = Vec::new();
        plan(&tags, "C", day(5), &mut out);
        assert_eq!(out, ["A", "B", "C"]);
    }
}
