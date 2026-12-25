//! Reference batches: a good batch that others are compared with.
//!
//! | Route                                 | Role     | What                                      |
//! |---------------------------------------|----------|-------------------------------------------|
//! | `GET /batch-reference.js`             | viewer   | Finding and comparing, for the screens    |
//! | `GET /api/batches/references`         | viewer   | All of them                               |
//! | `PUT /api/batches/references`         | engineer | Pin a finished batch; audited             |
//! | `DELETE /api/batches/references/{id}` | engineer | Let go of one; audited                    |
//!
//! There is at most one for a unit with a product and a recipe; without a product or recipe it
//! is for all of them. A screen takes the one that fits a batch best. Only which batch it is
//! gets stored, in the configuration database: its values stay in the history like those of
//! any other batch.

use super::{gather, internal, Run};
use crate::api::{require, ApiState};
use crate::auth::Role;
use axum::extract::{Path, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get};
use axum::{Json, Router};
use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::{json, Value};
use skipper_audit::{AuditEvent, Category};
use std::sync::Arc;
use tokio_postgres::{Client, Row};

type St = Arc<ApiState>;

const MAX_NOTE: usize = 500;

const MIGRATIONS: &[(i32, &str)] = &[(
    1,
    r#"
    CREATE TABLE batch_reference (
        id       bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
        unit     text NOT NULL,
        product  text NOT NULL DEFAULT '',
        recipe   text NOT NULL DEFAULT '',
        batch_id text NOT NULL,
        started  timestamptz NOT NULL,
        ended    timestamptz NOT NULL,
        note     text NOT NULL DEFAULT '',
        set_by   text NOT NULL,
        set_at   timestamptz NOT NULL DEFAULT now(),
        UNIQUE (unit, product, recipe)
    );
    COMMENT ON TABLE batch_reference IS 'Good batches that others are compared with';
    COMMENT ON COLUMN batch_reference.product IS 'Only for batches of this product; empty: of all';
    COMMENT ON COLUMN batch_reference.recipe IS 'Only for batches with this recipe; empty: with all';
    "#,
)];

pub fn routes() -> Router<St> {
    Router::new()
        .route("/batch-reference.js", get(script))
        .route("/api/batches/references", get(list).put(pin))
        .route("/api/batches/references/{id}", delete(let_go))
}

async fn script(State(st): State<St>, headers: HeaderMap) -> Response {
    if let Err(r) = require(&st, &headers, Role::Viewer) {
        return r;
    }
    (
        [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
        include_str!("../../web/batch-reference.js"),
    )
        .into_response()
}

fn away(e: impl std::fmt::Display) -> Response {
    (StatusCode::SERVICE_UNAVAILABLE, e.to_string()).into_response()
}

async fn config(st: &ApiState) -> Result<Client, Response> {
    let conn = st.config_conn.as_ref();
    let conn = conn.ok_or_else(|| away("no configuration database ([config_db])"))?;
    let mut c = skipper_historian::connect(conn).await.map_err(away)?;
    crate::trendlib::migrate(&mut c, "batch_reference", 7_202_654, MIGRATIONS)
        .await
        .map_err(internal)?;
    Ok(c)
}

fn row(r: &Row) -> Value {
    let ms = |i| r.get::<_, DateTime<Utc>>(i).timestamp_millis();
    json!({
        "id": r.get::<_, i64>(0), "unit": r.get::<_, String>(1),
        "product": r.get::<_, String>(2), "recipe": r.get::<_, String>(3),
        "batch_id": r.get::<_, String>(4), "start": ms(5), "end": ms(6),
        "note": r.get::<_, String>(7), "by": r.get::<_, String>(8), "set_at": ms(9),
    })
}

const COLUMNS: &str = "id, unit, product, recipe, batch_id, started, ended, note, set_by, set_at";

async fn list(State(st): State<St>, headers: HeaderMap) -> Response {
    if let Err(r) = require(&st, &headers, Role::Viewer) {
        return r;
    }
    if st.config_conn.is_none() {
        return Json(json!([])).into_response();
    }
    let c = match config(&st).await {
        Ok(c) => c,
        Err(r) => return r,
    };
    let sql = format!("SELECT {COLUMNS} FROM batch_reference ORDER BY unit, product, recipe");
    match c.query(&sql, &[]).await {
        Ok(rows) => {
            let mut rows = rows.iter().map(row).collect();
            crate::roles::Scope::asking(&st, &headers).keep(&mut rows, "unit");
            Json(rows).into_response()
        }
        Err(e) => internal(e),
    }
}

#[derive(Deserialize)]
struct Pin {
    unit: String,
    batch: String,
    /// Start of the run in ms.
    start: i64,
    /// Only for batches of the same product, or with the same recipe.
    #[serde(default)]
    product: bool,
    #[serde(default)]
    recipe: bool,
    #[serde(default)]
    note: String,
}

fn name(run: &Run) -> String {
    format!("{} {}", run.unit, run.batch_id)
}

async fn pin(State(st): State<St>, headers: HeaderMap, Json(q): Json<Pin>) -> Response {
    let user = match require(&st, &headers, Role::Engineer) {
        Ok(u) => u,
        Err(r) => return r,
    };
    let refuse = |e: String| (StatusCode::BAD_REQUEST, e).into_response();
    let note = q.note.trim();
    if note.chars().count() > MAX_NOTE {
        return refuse(format!("a note has at most {MAX_NOTE} characters"));
    }
    let history = match skipper_historian::connect(&st.historian_conn).await {
        Ok(c) => c,
        Err(e) => return away(e),
    };
    let run = match gather::run_of(&history, &q.unit, &q.batch, q.start).await {
        Ok(Some(r)) => r,
        Ok(None) => return (StatusCode::NOT_FOUND, "no such batch").into_response(),
        Err(e) => return internal(e),
    };
    // One without a recorded end is no example of how it should go.
    let (Some(end), "done") = (run.end, run.status) else {
        return refuse("only a batch that is done can be a reference".into());
    };
    let only = |wanted: bool, v: &Option<String>| v.clone().filter(|_| wanted).unwrap_or_default();
    let (product, recipe) = (only(q.product, &run.product), only(q.recipe, &run.recipe));
    let time = |ms| DateTime::from_timestamp_millis(ms).unwrap_or_default();
    let mut c = match config(&st).await {
        Ok(c) => c,
        Err(r) => return r,
    };
    let stored = async {
        let tx = c.transaction().await?;
        let old = tx
            .query_opt(
                "SELECT batch_id FROM batch_reference
                  WHERE unit = $1 AND product = $2 AND recipe = $3 FOR UPDATE",
                &[&run.unit, &product, &recipe],
            )
            .await?;
        let new = tx
            .query_one(
                &format!(
                    "INSERT INTO batch_reference (unit, product, recipe, batch_id, started, ended, note, set_by)
                     VALUES ($1, $2, $3, $4, $5, $6, $7, $8)
                     ON CONFLICT (unit, product, recipe) DO UPDATE
                        SET batch_id = $4, started = $5, ended = $6, note = $7, set_by = $8, set_at = now()
                     RETURNING {COLUMNS}"
                ),
                &[
                    &run.unit, &product, &recipe, &run.batch_id, &time(run.start), &time(end),
                    &note, &user,
                ],
            )
            .await?;
        tx.commit().await?;
        Ok::<_, tokio_postgres::Error>((old.map(|r| r.get::<_, String>(0)), row(&new)))
    };
    match stored.await {
        Ok((old, new)) => {
            let e = AuditEvent::new(Category::Engineering, "batch_reference_set", user)
                .object(name(&run))
                .change(old.map(|b| json!(b)), Some(json!(run.batch_id)))
                .details(json!({ "product": product, "recipe": recipe, "note": note }));
            st.audit.record(e).await;
            Json(new).into_response()
        }
        Err(e) => internal(e),
    }
}

async fn let_go(State(st): State<St>, headers: HeaderMap, Path(id): Path<i64>) -> Response {
    let user = match require(&st, &headers, Role::Engineer) {
        Ok(u) => u,
        Err(r) => return r,
    };
    let c = match config(&st).await {
        Ok(c) => c,
        Err(r) => return r,
    };
    let sql = "DELETE FROM batch_reference WHERE id = $1 RETURNING unit, batch_id, product, recipe";
    match c.query_opt(sql, &[&id]).await {
        Ok(Some(r)) => {
            let text = |i| r.get::<_, String>(i);
            let e = AuditEvent::new(Category::Engineering, "batch_reference_removed", user)
                .object(format!("{} {}", text(0), text(1)))
                .change(Some(json!(text(1))), None)
                .details(json!({ "product": text(2), "recipe": text(3) }));
            st.audit.record(e).await;
            Json(json!({})).into_response()
        }
        Ok(None) => StatusCode::NOT_FOUND.into_response(),
        Err(e) => internal(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{body, headers, state};

    const PINNED: &str = "2026-03-02T09:00:00Z";

    /// Needs SKIPPER_TEST_PG; skipped otherwise. Runs in a schema of its own.
    #[tokio::test]
    async fn pinned_replaced_and_let_go() {
        let Ok(base) = std::env::var("SKIPPER_TEST_PG") else {
            eprintln!("SKIPPER_TEST_PG not set, skipping");
            return;
        };
        let mut c = skipper_historian::connect(&base).await.expect("connect");
        let schema = "t_batch_reference";
        c.batch_execute(&format!(
            "DROP SCHEMA IF EXISTS {schema} CASCADE; CREATE SCHEMA {schema}; SET search_path={schema}"
        ))
        .await
        .expect("schema");
        let conn = format!("{base} options='-csearch_path={schema}'");
        skipper_events::schema::migrate(&mut c)
            .await
            .expect("table");
        c.batch_execute(&format!(
            "INSERT INTO batch_event (ts, unit, batch_id, level, element, event, product, source) VALUES
               ('{PINNED}', 'TA100100', 'B1', 'batch', 'B1', 'start', 'Milk', 'test'),
               ('2026-03-02T11:00:00Z', 'TA100100', 'B1', 'batch', 'B1', 'end', 'Milk', 'test'),
               ('2026-03-02T12:00:00Z', 'TA100100', 'B2', 'batch', 'B2', 'start', 'Milk', 'test')"
        ))
        .await
        .expect("events");
        let mut st = state(conn.clone());
        Arc::get_mut(&mut st).expect("one owner").config_conn = Some(conn);
        let start: DateTime<Utc> = PINNED.parse().expect("time");
        let put = async |user: &str, batch: &str, start: i64, product: bool| {
            let q = Pin {
                unit: "TA100100".into(),
                batch: batch.into(),
                start,
                product,
                recipe: true,
                note: String::new(),
            };
            pin(State(st.clone()), headers(user), Json(q)).await
        };
        let start = start.timestamp_millis();
        let r = put("viewer", "B1", start, true).await;
        assert_eq!(r.status(), StatusCode::FORBIDDEN);
        let r = put("engineer", "B2", start + 3 * 3_600_000, true).await;
        assert_eq!(r.status(), StatusCode::BAD_REQUEST, "still running");
        let r = put("engineer", "B1", start + 1, true).await;
        assert_eq!(r.status(), StatusCode::NOT_FOUND);
        let v = body(put("engineer", "B1", start, true).await).await;
        assert_eq!((&v["product"], &v["recipe"]), (&json!("Milk"), &json!("")));
        assert_eq!(v["end"], json!(start + 2 * 3_600_000));
        // Once more replaces it; for every product it is another one.
        body(put("engineer", "B1", start, true).await).await;
        body(put("engineer", "B1", start, false).await).await;
        let all = body(list(State(st.clone()), headers("viewer")).await).await;
        assert_eq!(all.as_array().map(Vec::len), Some(2));
        let id = all[0]["id"].as_i64().expect("id");
        body(let_go(State(st.clone()), headers("engineer"), Path(id)).await).await;
        let r = let_go(State(st.clone()), headers("engineer"), Path(id)).await;
        assert_eq!(r.status(), StatusCode::NOT_FOUND);
        c.batch_execute(&format!("DROP SCHEMA {schema} CASCADE"))
            .await
            .expect("drop");
    }
}
