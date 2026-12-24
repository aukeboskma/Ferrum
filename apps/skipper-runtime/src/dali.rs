//! The part of the engineering screen that makes objects of the groups in a lighting router.
//!
//! | Route                       | What                                             |
//! |-----------------------------|--------------------------------------------------|
//! | `GET /eng/dali.js`          | That part of the engineering screen              |
//! | `POST /api/eng/dali/browse` | Groups and scenes of a router, with their names  |
//!
//! Asking a router needs the `engineer` role and a configuration database. In a simulation
//! environment nothing here reaches a router.

use crate::api::ApiState;
use crate::eng::engineer;
use axum::extract::State;
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde_json::json;
use skipper_model::dali::DaliSettings;
use std::sync::Arc;
use std::time::Duration;

type St = Arc<ApiState>;

/// A building can have hundreds of groups, each with a question of its own.
const LONGEST: Duration = Duration::from_secs(90);

pub fn routes() -> Router<St> {
    Router::new()
        .route("/eng/dali.js", get(js))
        .route("/api/eng/dali/browse", post(browse))
}

async fn js() -> Response {
    let kind = [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")];
    (kind, include_str!("../web/eng-dali.js")).into_response()
}

/// The settings are those on the screen, saved or not.
async fn browse(
    State(st): State<St>,
    headers: HeaderMap,
    Json(settings): Json<DaliSettings>,
) -> Response {
    if let Err(r) = engineer(&st, &headers) {
        return r;
    }
    let failed = |status, code: &str, text: String| {
        (status, Json(json!({ "errors": [text], "code": code }))).into_response()
    };
    if st.live.simulation {
        let e = "a simulation environment never reaches a router";
        return failed(StatusCode::CONFLICT, "simulation", e.into());
    }
    match tokio::time::timeout(LONGEST, skipper_dali::browse(&settings.link())).await {
        Ok(Ok(groups)) => Json(json!({ "groups": groups })).into_response(),
        Ok(Err(e)) => failed(StatusCode::BAD_GATEWAY, "router", e.to_string()),
        Err(_) => {
            let e = format!("not ready within {LONGEST:?}");
            failed(StatusCode::GATEWAY_TIMEOUT, "router", e)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Needs SKIPPER_TEST_PG; skipped otherwise.
    #[tokio::test]
    async fn browsing_is_for_engineers_and_not_from_a_simulation() {
        let Ok(conn) = std::env::var("SKIPPER_TEST_PG") else {
            eprintln!("SKIPPER_TEST_PG not set, skipping");
            return;
        };
        let admin = skipper_historian::connect(&conn).await.expect("connect");
        let fresh = "DROP SCHEMA IF EXISTS t_dali CASCADE; CREATE SCHEMA t_dali";
        admin.batch_execute(fresh).await.expect("schema");
        let conn = format!("{conn} options='-c search_path=t_dali'");
        let mut st = crate::test_support::state(conn.clone());
        let s = Arc::get_mut(&mut st).expect("one owner");
        s.live = crate::api::Live::new(true);
        let store = skipper_config::ConfigStore::connect(&conn).await;
        s.config = Some(Arc::new(store.expect("store")));
        for (role, status) in [
            ("engineer", StatusCode::CONFLICT),
            ("viewer", StatusCode::FORBIDDEN),
        ] {
            let headers = crate::test_support::headers(role);
            let settings = Json(DaliSettings {
                address: "192.0.2.40".into(),
                fade_ms: 700,
                timeout_ms: 3000,
            });
            let r = browse(State(st.clone()), headers, settings).await;
            assert_eq!(r.status(), status);
        }
    }
}
