//! Manual entry: values that operators fill in by hand, such as a result of the laboratory
//! that did not come in by itself.
//!
//! | Route             | Role   | What                                                    |
//! |-------------------|--------|---------------------------------------------------------|
//! | `GET /entry`      | viewer | Screen: every value for manual entry                    |
//! | `GET /entry.js`   | viewer | The dialog, also used by the process displays           |
//! | `GET /api/entry`  | viewer | Who last wrote these values, when, and with what remark |
//!
//! Which values these are is in the template ([`skipper_model::Entry`]). Writing goes through
//! `POST /api/write` like every other command ([`crate::operate`]), which checks the right, the
//! limits and the confirmation. The last entry comes from the audit trail; nothing else is kept.

use crate::api::{require, ApiState};
use crate::auth::Role;
use crate::roles::Scope;
use axum::extract::State;
use axum::http::{header, HeaderMap};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use serde_json::json;
use std::sync::Arc;
use tracing::warn;

type St = Arc<ApiState>;

pub fn routes() -> Router<St> {
    Router::new()
        .route("/entry", get(page))
        .route("/entry.js", get(js))
        .route("/api/entry", get(last))
}

async fn page(State(st): State<St>, headers: HeaderMap) -> Response {
    if let Err(r) = require(&st, &headers, Role::Viewer) {
        return r;
    }
    Html(include_str!("../web/entry.html")).into_response()
}

async fn js() -> impl IntoResponse {
    (
        [
            (header::CONTENT_TYPE, "text/javascript; charset=utf-8"),
            (header::CACHE_CONTROL, "no-cache"),
        ],
        include_str!("../web/entry.js"),
    )
}

/// `{"last": {tag: {...}}, "known": bool}`; not `known`: the audit trail cannot be read now,
/// which must not stop anybody from filling in a value.
async fn last(State(st): State<St>, headers: HeaderMap) -> Response {
    if let Err(r) = require(&st, &headers, Role::Viewer) {
        return r;
    }
    let scope = Scope::asking(&st, &headers);
    let tags: Vec<String> = st
        .live
        .tags
        .read()
        .map(|t| {
            t.values()
                .filter(|i| i.operate.as_ref().is_some_and(|o| o.entry.is_some()))
                .filter(|i| scope.sees_tag(&i.name))
                .map(|i| i.name.clone())
                .collect()
        })
        .unwrap_or_default();
    let found = match &st.audit_log {
        Some(log) if !tags.is_empty() => match log.latest("write", &tags).await {
            Ok(list) => Some(list),
            Err(e) => {
                warn!(error = %e, "last manual entries not read");
                None
            }
        },
        Some(_) => Some(Vec::new()),
        None => None,
    };
    let known = found.is_some();
    let last: serde_json::Map<String, serde_json::Value> = found
        .unwrap_or_default()
        .into_iter()
        .filter_map(|e| {
            let e = e.event;
            let v =
                json!({ "ts": e.ts, "user": e.user, "value": e.new_value, "comment": e.comment });
            Some((e.object?, v))
        })
        .collect();
    Json(json!({ "last": last, "known": known })).into_response()
}
