//! The memory of a script, to look at and to empty; and the files of the script editor.
//!
//! | Route                               | Role     | What                                      |
//! |-------------------------------------|----------|-------------------------------------------|
//! | `GET /api/scripts/memory?script=`    | viewer   | `state` as stored after its last run      |
//! | `DELETE /api/scripts/memory?script=` | engineer | Empty it while the script runs; audited   |

use crate::api::{require, ApiState};
use crate::auth::Role;
use axum::extract::{Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{json, Value};
use skipper_audit::{AuditEvent, Category};
use std::sync::Arc;

type St = Arc<ApiState>;

pub fn routes() -> Router<St> {
    Router::new()
        .route(
            "/script-memory.js",
            get(|| js(include_str!("../../web/script-memory.js"))),
        )
        .route(
            "/script-editor.js",
            get(|| js(include_str!("../../web/script-editor.js"))),
        )
        .route(
            "/eng/scripts.js",
            get(|| js(include_str!("../../web/eng-scripts.js"))),
        )
        .route("/api/scripts/memory", get(show).delete(empty))
}

async fn js(text: &'static str) -> Response {
    let headers = [
        (header::CONTENT_TYPE, "text/javascript; charset=utf-8"),
        (header::CACHE_CONTROL, "no-cache"),
    ];
    (headers, text).into_response()
}

#[derive(Deserialize)]
struct Which {
    script: String,
}

async fn show(State(st): State<St>, headers: HeaderMap, Query(q): Query<Which>) -> Response {
    if let Err(r) = require(&st, &headers, Role::Viewer) {
        return r;
    }
    if !crate::roles::Scope::asking(&st, &headers).sees_tag(&q.script) {
        return (StatusCode::FORBIDDEN, "not visible for your role").into_response();
    }
    match super::memory::stored(&st.historian_conn, &q.script).await {
        Ok(found) => {
            let (state, changed_at) = found.map_or((None, None), |(s, t)| (s, Some(t)));
            let state: Value = state
                .and_then(|s| serde_json::from_str(&s).ok())
                .unwrap_or_else(|| json!({}));
            Json(json!({ "state": state, "changed_at": changed_at })).into_response()
        }
        Err(e) => (StatusCode::SERVICE_UNAVAILABLE, e.to_string()).into_response(),
    }
}

async fn empty(State(st): State<St>, headers: HeaderMap, Query(q): Query<Which>) -> Response {
    let user = match require(&st, &headers, Role::Engineer) {
        Ok(u) => u,
        Err(r) => return r,
    };
    let done = match st.live.screen.get() {
        _ if st.live.script_memory.forget(&q.script) => Ok(()),
        Some(s) => s.forget_script(&q.script).await,
        None => Err(crate::link::Refusal::unavailable(
            "this script does not run on this server now",
        )),
    };
    let event = AuditEvent::new(Category::Script, "empty_memory", &user).object(&q.script);
    match done {
        Ok(()) => {
            st.audit.record(event).await;
            StatusCode::NO_CONTENT.into_response()
        }
        Err(r) => {
            st.audit.record(event.failed(&r.error)).await;
            let status = StatusCode::from_u16(r.status).unwrap_or(StatusCode::BAD_GATEWAY);
            (status, r.error).into_response()
        }
    }
}
