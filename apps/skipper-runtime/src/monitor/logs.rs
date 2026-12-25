//! The page *Logs*: the technical logs of all VMs together ([`skipper_monitor::logs`]).
//!
//! | Route                          | Role     | What                                        |
//! |--------------------------------|----------|---------------------------------------------|
//! | `GET /logs`                    | engineer | The page                                    |
//! | `GET /api/system/logs`         | engineer | Lines, newest first, with filters           |
//! | `GET /api/system/logs/sources` | engineer | VMs, how fresh their log is, their services |
//! | `GET /api/system/logs/file`    | engineer | The same lines as a text file, oldest first |

use super::{unavailable, St, CONN};
use crate::api::require;
use crate::auth::Role;
use axum::extract::{Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::{json, Value as Jv};
use skipper_monitor::logs::{self, Filter};
use std::fmt::Write;
use std::sync::Arc;
use std::time::Duration;
use tokio_postgres::error::SqlState;
use tokio_postgres::Client;

pub fn routes() -> Router<St> {
    Router::new()
        .route("/logs", get(page))
        .route("/api/system/logs", get(lines))
        .route("/api/system/logs/sources", get(sources))
        .route("/api/system/logs/file", get(file))
}

/// A search through many lines can take a while, so it has a connection of its own: the
/// page System and the alarms do not wait for it.
static CLIENT: tokio::sync::Mutex<Option<Arc<Client>>> = tokio::sync::Mutex::const_new(None);
const MAX_FILE_LINES: i64 = 20_000;

async fn client() -> Result<Arc<Client>, Response> {
    let Some(conn) = CONN.get() else {
        let body = Json(json!({ "error": "no_monitor" }));
        return Err((StatusCode::NOT_FOUND, body).into_response());
    };
    let mut slot = CLIENT.lock().await;
    if let Some(c) = slot.as_ref().filter(|c| !c.is_closed()) {
        return Ok(c.clone());
    }
    let open = async {
        let (c, connection) = skipper_pg::connect(conn).await?;
        tokio::spawn(connection);
        c.batch_execute("SET statement_timeout = '15s'").await?;
        Ok::<_, tokio_postgres::Error>(Arc::new(c))
    };
    match tokio::time::timeout(Duration::from_secs(5), open).await {
        Ok(Ok(c)) => {
            *slot = Some(c.clone());
            Ok(c)
        }
        Ok(Err(e)) => Err(unavailable(&e.to_string())),
        Err(_) => Err(unavailable("monitor database does not answer")),
    }
}

fn failed(e: &tokio_postgres::Error) -> Response {
    if e.code() == Some(&SqlState::QUERY_CANCELED) {
        let body = Json(json!({ "error": "too_much" }));
        return (StatusCode::UNPROCESSABLE_ENTITY, body).into_response();
    }
    unavailable(&e.to_string())
}

async fn page(State(st): State<St>, h: HeaderMap) -> Response {
    if let Err(r) = require(&st, &h, Role::Engineer) {
        return r;
    }
    Html(include_str!("../../web/logs.html")).into_response()
}

async fn sources(State(st): State<St>, h: HeaderMap) -> Response {
    if let Err(r) = require(&st, &h, Role::Engineer) {
        return r;
    }
    let c = match client().await {
        Ok(c) => c,
        Err(r) => return r,
    };
    match logs::sources(&c).await {
        Ok(v) => Json(v).into_response(),
        Err(e) => failed(&e),
    }
}

#[derive(Deserialize)]
pub(crate) struct LogsQ {
    pub(crate) node: Option<String>,
    source: Option<String>,
    severity: Option<String>,
    from: Option<DateTime<Utc>>,
    to: Option<DateTime<Utc>>,
    q: Option<String>,
    before_ts: Option<DateTime<Utc>>,
    before_id: Option<i64>,
    limit: Option<i64>,
}

impl LogsQ {
    fn filter(self) -> Filter {
        let set = |s: Option<String>| s.filter(|s| !s.is_empty());
        Filter {
            node: set(self.node),
            source: set(self.source),
            priority: match self.severity.as_deref() {
                Some("critical") => Some(2),
                Some("error") => Some(3),
                Some("warning") => Some(4),
                _ => None,
            },
            from: self.from,
            to: self.to,
            text: set(self.q),
            before: self.before_ts.zip(self.before_id),
            limit: self.limit.unwrap_or(200),
        }
    }
}

pub(crate) async fn lines(State(st): State<St>, h: HeaderMap, Query(q): Query<LogsQ>) -> Response {
    if let Err(r) = require(&st, &h, Role::Engineer) {
        return r;
    }
    let c = match client().await {
        Ok(c) => c,
        Err(r) => return r,
    };
    let mut f = q.filter();
    f.limit = f.limit.clamp(1, 2000);
    match logs::read(&c, &f).await {
        Ok(v) => Json(v).into_response(),
        Err(e) => failed(&e),
    }
}

fn severity(priority: i64) -> &'static str {
    match priority {
        ..=2 => "CRITICAL",
        3 => "ERROR",
        4 => "WARNING",
        _ => "INFO",
    }
}

/// Oldest first, as in a log file.
fn as_text(lines: &Jv) -> String {
    let mut out = String::new();
    for l in lines.as_array().into_iter().flatten().rev() {
        let s = |k: &str| l[k].as_str().unwrap_or("");
        let ts = DateTime::parse_from_rfc3339(s("ts")).map_or_else(
            |_| s("ts").to_string(),
            |t| {
                t.with_timezone(&Utc)
                    .format("%Y-%m-%dT%H:%M:%S%.6fZ")
                    .to_string()
            },
        );
        let sev = severity(l["priority"].as_i64().unwrap_or(6));
        let message = s("message").replace('\n', "\n    ");
        let _ = writeln!(out, "{ts} {} {} {sev} {message}", s("node"), s("source"));
    }
    out
}

async fn file(State(st): State<St>, h: HeaderMap, Query(q): Query<LogsQ>) -> Response {
    if let Err(r) = require(&st, &h, Role::Engineer) {
        return r;
    }
    let c = match client().await {
        Ok(c) => c,
        Err(r) => return r,
    };
    let mut f = q.filter();
    f.limit = MAX_FILE_LINES;
    match logs::read(&c, &f).await {
        Ok(v) => (
            [
                (header::CONTENT_TYPE, "text/plain; charset=utf-8"),
                (
                    header::CONTENT_DISPOSITION,
                    "attachment; filename=\"skipper-logs.txt\"",
                ),
            ],
            as_text(&v),
        )
            .into_response(),
        Err(e) => failed(&e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_text_file_reads_from_old_to_new() {
        let v = json!([
            { "ts": "2026-12-24T10:00:01+00:00", "node": "plc-1a", "source": "sudo", "priority": 3, "message": "b\nc" },
            { "ts": "2026-12-24T11:00:00.5+01:00", "node": "conf-1", "source": "x", "priority": 6, "message": "a" }
        ]);
        assert_eq!(
            as_text(&v),
            "2026-12-24T10:00:00.500000Z conf-1 x INFO a\n2026-12-24T10:00:01.000000Z plc-1a sudo ERROR b\n    c\n"
        );
    }
}
