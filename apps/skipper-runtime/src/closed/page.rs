//! The only page of a server that shows no screens: its own status, and nothing to change.
//!
//! | Route                    | Role     | What                                               |
//! |--------------------------|----------|----------------------------------------------------|
//! | `GET /server`            | viewer   | The page                                           |
//! | `GET /api/server`        | viewer   | This server, its PLC connections, the databases    |
//! | `GET /api/server/points` | viewer   | Data points with their quality, those of the role  |
//! | `GET /api/server/logs`   | engineer | The log of this machine, see [`logs`]              |

use crate::api::{plain, require, ApiState};
use crate::auth::Role;
use crate::monitor::logs::{self, LogsQ};
use crate::roles::Scope;
use axum::extract::{Query, State};
use axum::http::HeaderMap;
use axum::response::{Html, IntoResponse, Redirect, Response};
use axum::routing::get;
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::json;
use std::sync::Arc;

type St = Arc<ApiState>;

pub const PAGE: &str = "/server";
const MAX_ROWS: usize = 500;

pub fn routes() -> Router<St> {
    Router::new()
        .route(PAGE, get(page))
        .route("/api/server", get(status))
        .route("/api/server/points", get(points))
        .route("/api/server/logs", get(log))
}

async fn page(State(st): State<St>, h: HeaderMap) -> Response {
    if st.closed.is_none() {
        // This server has the screens Diagnostics, Live values and Logs.
        return Redirect::to("/").into_response();
    }
    if let Err(r) = require(&st, &h, Role::Viewer) {
        return r;
    }
    Html(include_str!("../../web/server.html")).into_response()
}

async fn status(State(st): State<St>, h: HeaderMap) -> Response {
    let user = match require(&st, &h, Role::Viewer) {
        Ok(u) => u,
        Err(r) => return r,
    };
    let scope = Scope::of(&st, &user);
    let (mut total, mut good, mut none) = (0, 0, 0);
    if let (Ok(tags), Ok(values)) = (st.live.tags.read(), st.live.values.read()) {
        for name in tags.keys().filter(|n| scope.sees_tag(n)) {
            total += 1;
            match values.get(name.as_str()) {
                Some(s) if s.quality.is_good() => good += 1,
                Some(_) => {}
                None => none += 1,
            }
        }
    }
    let mut out = crate::diagnostics::facts(&st);
    out["machine"] = json!(skipper_monitor::hostname());
    out["user"] = json!(user);
    out["version"] = json!(env!("CARGO_PKG_VERSION"));
    out["deployment"] = json!(st.live.deployment.read().ok().and_then(|d| *d));
    out["points"] =
        json!({ "total": total, "good": good, "bad": total - good - none, "none": none });
    out["screens"] = json!(st.closed.as_ref().map(|c| &c.screens));
    out["logs"] = json!(require(&st, &h, Role::Engineer).is_ok());
    Json(out).into_response()
}

#[derive(Deserialize)]
struct PointsQ {
    /// Words that are all in the name, the PLC, the address or the description.
    #[serde(default)]
    q: String,
    /// Only what has no good value.
    #[serde(default)]
    bad: bool,
    #[serde(default)]
    offset: usize,
    limit: Option<usize>,
}

/// One page of the list: there can be tens of thousands of data points.
async fn points(State(st): State<St>, h: HeaderMap, Query(q): Query<PointsQ>) -> Response {
    let user = match require(&st, &h, Role::Viewer) {
        Ok(u) => u,
        Err(r) => return r,
    };
    let scope = Scope::of(&st, &user);
    let words: Vec<String> = q.q.split_whitespace().map(str::to_lowercase).collect();
    let (Ok(tags), Ok(values)) = (st.live.tags.read(), st.live.values.read()) else {
        return Json(json!({ "found": 0, "rows": [] })).into_response();
    };
    let mut found: Vec<_> = tags
        .values()
        .filter(|t| {
            let sample = values.get(t.name.as_str());
            if q.bad && sample.is_some_and(|s| s.quality.is_good()) || !scope.sees_tag(&t.name) {
                return false;
            }
            words.is_empty() || {
                let text = format!("{} {} {} {}", t.name, t.device, t.address, t.description);
                let text = text.to_lowercase();
                words.iter().all(|w| text.contains(w))
            }
        })
        .collect();
    found.sort_unstable_by(|a, b| a.name.cmp(&b.name));
    let rows: Vec<_> = found
        .iter()
        .skip(q.offset)
        .take(q.limit.unwrap_or(100).clamp(1, MAX_ROWS))
        .map(|t| {
            let s = values.get(t.name.as_str());
            json!({
                "tag": t.name, "device": t.device, "address": t.address, "unit": t.unit,
                "description": t.description, "description_i18n": t.description_i18n,
                "v": s.and_then(|s| s.value.as_ref()).map(plain),
                "q": s.map(|s| s.quality.to_string()),
                "good": s.is_some_and(|s| s.quality.is_good()),
                "ts": s.map(|s| s.timestamp),
            })
        })
        .collect();
    Json(json!({ "found": found.len(), "rows": rows })).into_response()
}

async fn log(st: State<St>, h: HeaderMap, Query(mut q): Query<LogsQ>) -> Response {
    // As the agent on this machine calls itself; `st.node` is the name of the pair.
    q.node = Some(skipper_monitor::hostname());
    logs::lines(st, h, Query(q)).await
}

#[cfg(test)]
pub(super) mod tests {
    pub fn tag(name: &str) -> crate::api::TagInfo {
        crate::api::TagInfo {
            name: name.into(),
            device: "PLC1".into(),
            address: "DB1.DBD0".into(),
            data_type: skipper_core::DataType::Real,
            writable: false,
            internal: false,
            sim_only: false,
            operate: None,
            historize: false,
            publish: false,
            parameter: false,
            unit: None,
            description: String::new(),
            description_i18n: Default::default(),
            alarms: Vec::new(),
            role: None,
        }
    }
}
