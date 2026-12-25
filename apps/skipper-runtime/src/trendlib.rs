//! Trend library, notes and operator actions for the trend tool.
//!
//! | Route                               | Role     | What                                           |
//! |-------------------------------------|----------|------------------------------------------------|
//! | `GET /api/trend/sets`               | viewer   | Saved trends: your own and the shared ones     |
//! | `POST /api/trend/sets`              | viewer   | Save a trend (shared needs operator); audited  |
//! | `PUT /api/trend/sets/{id}`          | viewer   | Change a trend (owner, or engineer if shared)  |
//! | `DELETE /api/trend/sets/{id}`       | viewer   | Delete a trend (same rule); audited            |
//! | `GET /api/trend/notes`              | viewer   | Notes in a window                              |
//! | `POST /api/trend/notes`             | operator | Add a note at a time (or period); audited      |
//! | `DELETE /api/trend/notes/{id}`      | operator | Remove a note (author or engineer); audited    |
//! | `GET /api/trend/actions`            | viewer   | Operator actions on the pens from the audit log |
//!
//! Saved trends live in the configuration database so they follow the user to every
//! workstation and can be shared; notes live in the history database next to the
//! samples they explain and are kept as long as the history (they are never deleted,
//! only marked as removed).

use crate::api::{identify, require, ApiState};
use crate::auth::Role;
use crate::roles::Scope;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, put};
use axum::{Json, Router};
use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::{json, Value};
use skipper_audit::{AuditEvent, AuditQuery, Category};
use std::sync::Arc;
use tokio_postgres::Client;
use tracing::{info, warn};

type St = Arc<ApiState>;

pub fn routes() -> Router<St> {
    Router::new()
        .route("/api/trend/sets", get(list_sets).post(create_set))
        .route("/api/trend/sets/{id}", put(update_set).delete(delete_set))
        .route("/api/trend/notes", get(list_notes).post(create_note))
        .route("/api/trend/notes/{id}", delete(delete_note))
        .route("/api/trend/actions", get(actions))
}

/// Create or upgrade a component's tables, recorded in `skipper_schema`.
pub(crate) async fn migrate(
    client: &mut Client,
    component: &str,
    lock: i64,
    migrations: &[(i32, &str)],
) -> Result<(), tokio_postgres::Error> {
    let tx = client.transaction().await?;
    tx.execute("SELECT pg_advisory_xact_lock($1)", &[&lock])
        .await?;
    tx.batch_execute(
        "CREATE TABLE IF NOT EXISTS skipper_schema (
            component  text NOT NULL,
            version    integer NOT NULL,
            applied_at timestamptz NOT NULL DEFAULT now(),
            PRIMARY KEY (component, version)
        )",
    )
    .await?;
    let current: i32 = tx
        .query_one(
            "SELECT coalesce(max(version), 0) FROM skipper_schema WHERE component = $1",
            &[&component],
        )
        .await?
        .get(0);
    for (version, sql) in migrations.iter().filter(|(v, _)| *v > current) {
        info!(component, version, "applying migration");
        tx.batch_execute(sql).await?;
        tx.execute(
            "INSERT INTO skipper_schema (component, version) VALUES ($1, $2)",
            &[&component, version],
        )
        .await?;
    }
    tx.commit().await
}

const SET_MIGRATIONS: &[(i32, &str)] = &[(
    1,
    r#"
    CREATE TABLE trend_set (
        id         bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
        name       text NOT NULL,
        folder     text NOT NULL DEFAULT '',
        owner      text NOT NULL,
        shared     boolean NOT NULL DEFAULT false,
        definition jsonb NOT NULL,
        changed_by text NOT NULL,
        changed_at timestamptz NOT NULL DEFAULT now()
    );
    CREATE UNIQUE INDEX trend_set_name ON trend_set (owner, folder, name);
    COMMENT ON TABLE trend_set IS 'Saved trends of the trend tool (pens, window, options)';
    "#,
)];

const NOTE_MIGRATIONS: &[(i32, &str)] = &[(
    1,
    r#"
    CREATE TABLE trend_note (
        id         bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
        ts         timestamptz NOT NULL,
        ts_end     timestamptz,
        tag        text,
        text       text NOT NULL,
        user_name  text NOT NULL,
        created_at timestamptz NOT NULL DEFAULT now(),
        removed_at timestamptz,
        removed_by text
    );
    CREATE INDEX trend_note_ts ON trend_note (ts);
    COMMENT ON TABLE trend_note IS 'Notes placed on the time axis of a trend (shift notes, explanations)';
    "#,
)];

/// Tables for saved trends, in the configuration database.
pub async fn migrate_sets(c: &mut Client) -> Result<(), tokio_postgres::Error> {
    migrate(c, "trendset", 7_202_614, SET_MIGRATIONS).await
}

async fn config_db(st: &ApiState) -> Result<Client, Response> {
    let Some(conn) = &st.config_conn else {
        return Err((
            StatusCode::SERVICE_UNAVAILABLE,
            "no configuration database ([config_db])",
        )
            .into_response());
    };
    let mut c = skipper_historian::connect(conn)
        .await
        .map_err(|e| (StatusCode::SERVICE_UNAVAILABLE, e.to_string()).into_response())?;
    migrate_sets(&mut c).await.map_err(internal)?;
    Ok(c)
}

async fn history_db(st: &ApiState) -> Result<Client, Response> {
    let mut c = skipper_historian::connect(&st.historian_conn)
        .await
        .map_err(|e| (StatusCode::SERVICE_UNAVAILABLE, e.to_string()).into_response())?;
    migrate(&mut c, "trendnote", 7_202_615, NOTE_MIGRATIONS)
        .await
        .map_err(internal)?;
    Ok(c)
}

fn internal(e: impl std::fmt::Display) -> Response {
    warn!(error = %e, "trend library");
    (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response()
}

fn bad(msg: &'static str) -> Response {
    (StatusCode::BAD_REQUEST, msg).into_response()
}

fn role_of(st: &ApiState, headers: &HeaderMap) -> Role {
    identify(st, headers).map_or(Role::Viewer, |(_, r)| r)
}

// ---------- saved trends ----------

#[derive(Deserialize)]
struct SetReq {
    name: String,
    #[serde(default)]
    folder: String,
    #[serde(default)]
    shared: bool,
    definition: Value,
}

impl SetReq {
    fn check(&self) -> Result<(), Response> {
        let name = self.name.trim();
        if name.is_empty() || name.len() > 120 || self.folder.len() > 120 {
            return Err(bad("name (1-120 characters) and folder (max. 120)"));
        }
        if !self.definition.is_object() || self.definition.to_string().len() > 64 * 1024 {
            return Err(bad("definition must be an object of at most 64 KiB"));
        }
        Ok(())
    }
}

fn set_json(r: &tokio_postgres::Row, user: &str, role: Role) -> Value {
    let owner: String = r.get(3);
    let shared: bool = r.get(4);
    let changed: DateTime<Utc> = r.get(7);
    json!({
        "id": r.get::<_, i64>(0), "name": r.get::<_, String>(1), "folder": r.get::<_, String>(2),
        "owner": owner, "shared": shared, "definition": r.get::<_, Value>(5),
        "changed_by": r.get::<_, String>(6), "changed_at": changed,
        "can_edit": owner == user || (shared && role >= Role::Engineer),
    })
}

const SET_COLS: &str = "id, name, folder, owner, shared, definition, changed_by, changed_at";

async fn list_sets(State(st): State<St>, headers: HeaderMap) -> Response {
    let user = match require(&st, &headers, Role::Viewer) {
        Ok(u) => u,
        Err(r) => return r,
    };
    let role = role_of(&st, &headers);
    let c = match config_db(&st).await {
        Ok(c) => c,
        Err(r) => return r,
    };
    let sql = format!(
        "SELECT {SET_COLS} FROM trend_set WHERE owner = $1 OR shared ORDER BY folder, name, owner"
    );
    match c.query(&sql, &[&user]).await {
        Ok(rows) => Json(
            rows.iter()
                .map(|r| set_json(r, &user, role))
                .collect::<Vec<_>>(),
        )
        .into_response(),
        Err(e) => internal(e),
    }
}

async fn audit_set(st: &ApiState, action: &str, user: &str, name: &str, shared: bool) {
    let e = AuditEvent::new(Category::Engineering, action, user)
        .object(format!("trend:{name}"))
        .details(json!({ "shared": shared, "via": "trend" }));
    st.audit.record(e).await;
}

async fn create_set(State(st): State<St>, headers: HeaderMap, Json(req): Json<SetReq>) -> Response {
    let user = match require(&st, &headers, Role::Viewer) {
        Ok(u) => u,
        Err(r) => return r,
    };
    if let Err(r) = req.check() {
        return r;
    }
    if req.shared && role_of(&st, &headers) < Role::Operator {
        return (
            StatusCode::FORBIDDEN,
            "sharing a trend needs the operator role",
        )
            .into_response();
    }
    let c = match config_db(&st).await {
        Ok(c) => c,
        Err(r) => return r,
    };
    // Saving under an existing name of your own replaces it.
    let res = c
        .query_one(
            "INSERT INTO trend_set (name, folder, owner, shared, definition, changed_by)
             VALUES ($1, $2, $3, $4, $5, $3)
             ON CONFLICT (owner, folder, name) DO UPDATE
               SET shared = EXCLUDED.shared, definition = EXCLUDED.definition,
                   changed_by = EXCLUDED.changed_by, changed_at = now()
             RETURNING id",
            &[
                &req.name.trim(),
                &req.folder.trim(),
                &user,
                &req.shared,
                &req.definition,
            ],
        )
        .await;
    match res {
        Ok(r) => {
            audit_set(&st, "trend_save", &user, req.name.trim(), req.shared).await;
            Json(json!({ "id": r.get::<_, i64>(0) })).into_response()
        }
        Err(e) => internal(e),
    }
}

/// Owner and shared flag of a trend, if the user may change it.
async fn editable(
    c: &Client,
    id: i64,
    user: &str,
    role: Role,
) -> Result<(String, bool, String), Response> {
    let row = c
        .query_opt(
            "SELECT owner, shared, name FROM trend_set WHERE id = $1",
            &[&id],
        )
        .await
        .map_err(internal)?
        .ok_or_else(|| (StatusCode::NOT_FOUND, "no such trend").into_response())?;
    let (owner, shared, name): (String, bool, String) = (row.get(0), row.get(1), row.get(2));
    if owner == user || (shared && role >= Role::Engineer) {
        Ok((owner, shared, name))
    } else {
        Err((
            StatusCode::FORBIDDEN,
            "only the owner (or an engineer, for a shared trend) may change this trend",
        )
            .into_response())
    }
}

async fn update_set(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<i64>,
    Json(req): Json<SetReq>,
) -> Response {
    let user = match require(&st, &headers, Role::Viewer) {
        Ok(u) => u,
        Err(r) => return r,
    };
    if let Err(r) = req.check() {
        return r;
    }
    let role = role_of(&st, &headers);
    if req.shared && role < Role::Operator {
        return (
            StatusCode::FORBIDDEN,
            "sharing a trend needs the operator role",
        )
            .into_response();
    }
    let c = match config_db(&st).await {
        Ok(c) => c,
        Err(r) => return r,
    };
    if let Err(r) = editable(&c, id, &user, role).await {
        return r;
    }
    match c
        .execute(
            "UPDATE trend_set SET name = $2, folder = $3, shared = $4, definition = $5,
                    changed_by = $6, changed_at = now() WHERE id = $1",
            &[
                &id,
                &req.name.trim(),
                &req.folder.trim(),
                &req.shared,
                &req.definition,
                &user,
            ],
        )
        .await
    {
        Ok(_) => {
            audit_set(&st, "trend_save", &user, req.name.trim(), req.shared).await;
            StatusCode::NO_CONTENT.into_response()
        }
        Err(e) if e.code() == Some(&tokio_postgres::error::SqlState::UNIQUE_VIOLATION) => (
            StatusCode::CONFLICT,
            "a trend with this name already exists in this folder",
        )
            .into_response(),
        Err(e) => internal(e),
    }
}

async fn delete_set(State(st): State<St>, headers: HeaderMap, Path(id): Path<i64>) -> Response {
    let user = match require(&st, &headers, Role::Viewer) {
        Ok(u) => u,
        Err(r) => return r,
    };
    let role = role_of(&st, &headers);
    let c = match config_db(&st).await {
        Ok(c) => c,
        Err(r) => return r,
    };
    let (_, shared, name) = match editable(&c, id, &user, role).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    match c
        .execute("DELETE FROM trend_set WHERE id = $1", &[&id])
        .await
    {
        Ok(_) => {
            audit_set(&st, "trend_delete", &user, &name, shared).await;
            StatusCode::NO_CONTENT.into_response()
        }
        Err(e) => internal(e),
    }
}

// ---------- notes ----------

#[derive(Deserialize)]
struct WindowQ {
    from: DateTime<Utc>,
    to: DateTime<Utc>,
    /// Comma-separated tags (for actions).
    #[serde(default)]
    tags: String,
}

async fn list_notes(
    State(st): State<St>,
    headers: HeaderMap,
    Query(q): Query<WindowQ>,
) -> Response {
    let user = match require(&st, &headers, Role::Viewer) {
        Ok(u) => u,
        Err(r) => return r,
    };
    let role = role_of(&st, &headers);
    let c = match history_db(&st).await {
        Ok(c) => c,
        Err(r) => return r,
    };
    let rows = c
        .query(
            "SELECT id, ts, ts_end, tag, text, user_name, created_at FROM trend_note
              WHERE removed_at IS NULL AND ts < $2 AND coalesce(ts_end, ts) >= $1
              ORDER BY ts LIMIT 5000",
            &[&q.from, &q.to],
        )
        .await;
    let scope = Scope::asking(&st, &headers);
    match rows {
        Ok(rows) => Json(
            rows.iter()
                .filter(|r| {
                    r.get::<_, Option<&str>>(3)
                        .is_none_or(|t| scope.sees_tag(t))
                })
                .map(|r| {
                    let author: String = r.get(5);
                    let ts: DateTime<Utc> = r.get(1);
                    let end: Option<DateTime<Utc>> = r.get(2);
                    let created: DateTime<Utc> = r.get(6);
                    json!({
                        "id": r.get::<_, i64>(0), "t": ts.timestamp_millis(),
                        "t_end": end.map(|e| e.timestamp_millis()),
                        "tag": r.get::<_, Option<String>>(3), "text": r.get::<_, String>(4),
                        "user": author, "created_at": created,
                        "can_delete": (author == user && role >= Role::Operator) || role >= Role::Engineer,
                    })
                })
                .collect::<Vec<_>>(),
        )
        .into_response(),
        Err(e) => internal(e),
    }
}

#[derive(Deserialize)]
struct NoteReq {
    ts: DateTime<Utc>,
    #[serde(default)]
    ts_end: Option<DateTime<Utc>>,
    #[serde(default)]
    tag: Option<String>,
    text: String,
}

async fn create_note(
    State(st): State<St>,
    headers: HeaderMap,
    Json(req): Json<NoteReq>,
) -> Response {
    let user = match require(&st, &headers, Role::Operator) {
        Ok(u) => u,
        Err(r) => return r,
    };
    let text = req.text.trim();
    if text.is_empty() || text.len() > 2000 {
        return bad("text: 1 to 2000 characters");
    }
    if req.ts_end.is_some_and(|e| e < req.ts) {
        return bad("the end of a note lies before its start");
    }
    let tag = req.tag.as_deref().map(str::trim).filter(|t| !t.is_empty());
    if let Some(t) = tag.filter(|t| !Scope::of(&st, &user).sees_tag(t)) {
        return (StatusCode::FORBIDDEN, crate::trend::not_visible(t)).into_response();
    }
    let c = match history_db(&st).await {
        Ok(c) => c,
        Err(r) => return r,
    };
    match c
        .query_one(
            "INSERT INTO trend_note (ts, ts_end, tag, text, user_name) VALUES ($1, $2, $3, $4, $5) RETURNING id",
            &[&req.ts, &req.ts_end, &tag, &text, &user],
        )
        .await
    {
        Ok(r) => {
            let id: i64 = r.get(0);
            let mut e = AuditEvent::new(Category::OperatorAction, "note", &user)
                .change(None, Some(json!(text)))
                .details(json!({ "id": id, "ts": req.ts, "ts_end": req.ts_end, "via": "trend" }));
            if let Some(t) = tag {
                e = e.object(t);
            }
            st.audit.record(e).await;
            Json(json!({ "id": id })).into_response()
        }
        Err(e) => internal(e),
    }
}

async fn delete_note(State(st): State<St>, headers: HeaderMap, Path(id): Path<i64>) -> Response {
    let user = match require(&st, &headers, Role::Operator) {
        Ok(u) => u,
        Err(r) => return r,
    };
    let role = role_of(&st, &headers);
    let c = match history_db(&st).await {
        Ok(c) => c,
        Err(r) => return r,
    };
    let row = match c
        .query_opt(
            "SELECT user_name, text, tag FROM trend_note WHERE id = $1 AND removed_at IS NULL",
            &[&id],
        )
        .await
    {
        Ok(Some(r)) => r,
        Ok(None) => return (StatusCode::NOT_FOUND, "no such note").into_response(),
        Err(e) => return internal(e),
    };
    let author: String = row.get(0);
    if author != user && role < Role::Engineer {
        return (
            StatusCode::FORBIDDEN,
            "only the author or an engineer may remove a note",
        )
            .into_response();
    }
    match c
        .execute(
            "UPDATE trend_note SET removed_at = now(), removed_by = $2 WHERE id = $1",
            &[&id, &user],
        )
        .await
    {
        Ok(_) => {
            let mut e = AuditEvent::new(Category::OperatorAction, "note_remove", &user)
                .change(Some(json!(row.get::<_, String>(1))), None)
                .details(json!({ "id": id, "author": author, "via": "trend" }));
            if let Some(t) = row.get::<_, Option<String>>(2) {
                e = e.object(t);
            }
            st.audit.record(e).await;
            StatusCode::NO_CONTENT.into_response()
        }
        Err(e) => internal(e),
    }
}

// ---------- operator actions ----------

/// Operator actions and alarm acknowledgements on the given tags, from the audit log:
/// so a setpoint change shows on the trend exactly where it happened.
async fn actions(State(st): State<St>, headers: HeaderMap, Query(q): Query<WindowQ>) -> Response {
    if let Err(r) = require(&st, &headers, Role::Viewer) {
        return r;
    }
    let Some(log) = &st.audit_log else {
        return Json(Vec::<Value>::new()).into_response();
    };
    let scope = Scope::asking(&st, &headers);
    let mut out = Vec::new();
    for tag in q
        .tags
        .split(',')
        .map(str::trim)
        .filter(|t| !t.is_empty() && scope.sees_tag(t))
        .take(16)
    {
        for cat in [Category::OperatorAction, Category::Alarm] {
            let query = AuditQuery {
                from: Some(q.from),
                to: Some(q.to),
                object: Some(tag.to_string()),
                category: Some(cat),
                limit: 2000,
                ..Default::default()
            };
            match log.query(&query).await {
                Ok(list) => out.extend(list.into_iter().filter(|e| e.event.action != "note").map(|e| {
                    let ev = &e.event;
                    json!({
                        "t": ev.ts.timestamp_millis(), "tag": tag, "category": cat.as_str(),
                        "action": ev.action, "user": ev.user, "old": ev.old_value, "new": ev.new_value,
                        "comment": ev.comment, "outcome": ev.outcome,
                    })
                })),
                Err(e) => return internal(e),
            }
        }
    }
    out.sort_by_key(|v| v["t"].as_i64().unwrap_or(0));
    Json(out).into_response()
}
