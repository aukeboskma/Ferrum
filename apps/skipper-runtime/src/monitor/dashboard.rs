//! Dashboard of the VMs and the engines, and the forced switch-over.
//!
//! | Route                              | Role     | What                                        |
//! |------------------------------------|----------|---------------------------------------------|
//! | `GET /dashboard`                   | viewer   | VMs and engines at a glance                 |
//! | `GET /system-visuals.js`           | viewer   | The same as parts for pages and displays    |
//! | `GET /api/system/engines`          | viewer   | VMs, engines, scan groups, switch-overs     |
//! | `POST /api/system/engines/switch`  | engineer | Hand a pair over to its standby; audited    |

use super::{require, with_db, Role, St, CONN};
use axum::extract::State;
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::json;
use skipper_audit::{AuditEvent, Category};
use skipper_monitor::engines;

pub fn routes() -> Router<St> {
    Router::new()
        .route("/dashboard", get(page))
        .route("/system-visuals.js", get(script))
        .route("/api/system/engines", get(overview))
        .route("/api/system/engines/switch", post(switch))
}

async fn page(State(st): State<St>, h: HeaderMap) -> Response {
    if let Err(r) = require(&st, &h, Role::Viewer) {
        return r;
    }
    Html(include_str!("../../web/dashboard.html")).into_response()
}

async fn script() -> Response {
    (
        [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
        include_str!("../../web/system-visuals.js"),
    )
        .into_response()
}

async fn overview(State(st): State<St>, h: HeaderMap) -> Response {
    if let Err(r) = require(&st, &h, Role::Viewer) {
        return r;
    }
    let may_switch = require(&st, &h, Role::Engineer).is_ok();
    with_db(|c| async move {
        let r = engines::overview(&c).await.map(|mut v| {
            v["may_switch"] = json!(may_switch);
            v
        });
        (c, r)
    })
    .await
}

#[derive(Deserialize)]
struct SwitchReq {
    group: String,
}

async fn switch(State(st): State<St>, h: HeaderMap, Json(req): Json<SwitchReq>) -> Response {
    let user = match require(&st, &h, Role::Engineer) {
        Ok(u) => u,
        Err(r) => return r,
    };
    if CONN.get().is_none() {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "no_monitor" })),
        )
            .into_response();
    }
    let (group, by) = (req.group.clone(), user.clone());
    let mut outcome: Option<Result<i64, &'static str>> = None;
    let r = with_db(|c| async {
        let r = async {
            let members = engines::members(&c, &group).await?;
            outcome = Some(match engines::refuse(&members) {
                Some(why) => Err(why),
                None => engines::request(&c, &group, &by).await?.ok_or("busy"),
            });
            Ok(json!({}))
        }
        .await;
        (c, r)
    })
    .await;
    match outcome {
        Some(Ok(id)) => {
            let e = AuditEvent::new(Category::Engineering, "forced_switch", user)
                .object(req.group.clone())
                .details(json!({ "request": id }));
            st.audit.record(e).await;
            Json(json!({ "ok": true, "id": id })).into_response()
        }
        Some(Err(why)) => (StatusCode::CONFLICT, Json(json!({ "error": why }))).into_response(),
        None => r,
    }
}
