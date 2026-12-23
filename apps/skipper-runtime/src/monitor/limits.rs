//! Limits and system alarms on the page *System*.
//!
//! | Route                       | Role     | What                                          |
//! |-----------------------------|----------|-----------------------------------------------|
//! | `GET /system-alarms.js`     | viewer   | Dialog for the limits and system alarms       |
//! | `GET /api/system/settings`  | viewer   | Limits, limits per VM, system alarms          |
//! | `PUT /api/system/settings`  | engineer | Change them; audited                          |
//! | `GET /api/system/alarms`    | viewer   | System alarms now and what happened to them   |

use super::{unavailable, with_db, St, CONN};
use crate::api::require;
use crate::auth::Role;
use axum::extract::State;
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use serde_json::json;
use skipper_audit::{AuditEvent, Category};
use skipper_monitor::settings::{self, Settings, KINDS};

pub fn routes() -> Router<St> {
    Router::new()
        .route("/system-alarms.js", get(script))
        .route("/api/system/settings", get(read).put(save))
        .route("/api/system/alarms", get(alarms))
}

async fn script() -> Response {
    (
        [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
        include_str!("../../web/system-alarms.js"),
    )
        .into_response()
}

async fn read(State(st): State<St>, h: HeaderMap) -> Response {
    if let Err(r) = require(&st, &h, Role::Viewer) {
        return r;
    }
    let may_change = require(&st, &h, Role::Engineer).is_ok();
    with_db(|c| async move {
        let r = async {
            let s = settings::load(&c).await?;
            let changed = settings::changed(&c).await?;
            let nodes: Vec<serde_json::Value> = c
                .query("SELECT node, role FROM mon_node ORDER BY node", &[])
                .await?
                .iter()
                .map(|r| json!({ "node": r.get::<_, String>(0), "role": r.get::<_, String>(1) }))
                .collect();
            let first = Settings::default();
            Ok(json!({
                "settings": s,
                "first": first,
                "kinds": KINDS.iter().map(|(k, _, _)| k).collect::<Vec<_>>(),
                "changed_by": changed.as_ref().map(|c| &c.0),
                "changed_at": changed.as_ref().map(|c| c.1),
                "nodes": nodes,
                "may_change": may_change,
            }))
        }
        .await;
        (c, r)
    })
    .await
}

async fn save(State(st): State<St>, h: HeaderMap, Json(new): Json<Settings>) -> Response {
    let user = match require(&st, &h, Role::Engineer) {
        Ok(u) => u,
        Err(r) => return r,
    };
    let new = new.complete();
    if let Err(e) = new.check() {
        return (StatusCode::BAD_REQUEST, e).into_response();
    }
    if CONN.get().is_none() {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "no_monitor" })),
        )
            .into_response();
    }
    let by = user.clone();
    let stored = new.clone();
    let mut old = None;
    let r = with_db(|c| async {
        let r = async {
            old = Some(settings::load(&c).await?);
            settings::save(&c, &stored, &by).await?;
            Ok(json!({ "ok": true }))
        }
        .await;
        (c, r)
    })
    .await;
    if let Some(old) = old.filter(|_| r.status().is_success()) {
        let e = AuditEvent::new(Category::Engineering, "system_settings", user)
            .object("system".to_string())
            .change(Some(json!(old)), Some(json!(new)));
        st.audit.record(e).await;
    }
    r
}

async fn alarms(State(st): State<St>, h: HeaderMap) -> Response {
    if let Err(r) = require(&st, &h, Role::Viewer) {
        return r;
    }
    if CONN.get().is_none() {
        return unavailable("no monitor database");
    }
    with_db(|c| async move {
        let r = super::alarms::overview(&c).await;
        (c, r)
    })
    .await
}
