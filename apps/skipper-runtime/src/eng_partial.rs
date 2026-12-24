//! `/api/eng/deploy/objects`: deploy or undeploy what is selected in the development
//! environment, see `docs/ontwikkelomgeving.md`.

use crate::eng::{engineer, fail, St, BODY_LIMIT};
use axum::extract::{DefaultBodyLimit, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{json, Value};
use skipper_audit::{AuditEvent, Category};
use skipper_model::partial::{Op, Selection};

pub fn routes() -> Router<St> {
    Router::new()
        .route("/api/eng/deploy/objects", post(deploy))
        .layer(DefaultBodyLimit::max(BODY_LIMIT))
}

#[derive(Deserialize)]
struct Req {
    #[serde(flatten)]
    selection: Selection,
    #[serde(default)]
    comment: Option<String>,
    /// The plan that was shown, to go ahead with it. Without it nothing is deployed.
    #[serde(default)]
    agreed: Option<Value>,
}

/// The names for the audit trail: the whole list is in the details.
fn names(s: &Selection) -> String {
    let all: Vec<&str> = (s.instances.iter())
        .chain(&s.templates)
        .chain(&s.devices)
        .map(String::as_str)
        .collect();
    match all.len() {
        0..=5 => all.join(", "),
        n => format!("{}, … ({n})", all[..5].join(", ")),
    }
}

async fn deploy(State(st): State<St>, headers: HeaderMap, Json(req): Json<Req>) -> Response {
    let (user, store) = match engineer(&st, &headers) {
        Ok(x) => x,
        Err(r) => return r,
    };
    let s = &req.selection;
    let node = st.deploy_node.clone();
    let comment = req.comment.as_deref().filter(|c| !c.trim().is_empty());
    let go = req.agreed.is_some();
    let done = store
        .deploy_selected(&node, s, &user, comment, req.agreed.as_ref(), go)
        .await;
    let event = || {
        let action = match s.op {
            Op::Deploy => "deploy",
            Op::Undeploy => "undeploy",
        };
        let mut e = AuditEvent::new(Category::Engineering, action, &user).object(names(s));
        if let Some(c) = comment {
            e = e.comment(c);
        }
        e
    };
    match done {
        Ok(Ok(p)) => {
            if go {
                let details = json!({ "node": node, "selection": s, "result": p });
                st.audit.record(event().details(details)).await;
            }
            Json(p).into_response()
        }
        Ok(Err(r)) => {
            if go {
                let why = serde_json::to_string(&r).unwrap_or_default();
                st.audit.record(event().failed(why)).await;
            }
            (StatusCode::CONFLICT, Json(r)).into_response()
        }
        Err(e) => {
            if go {
                st.audit.record(event().failed(&e)).await;
            }
            fail(e)
        }
    }
}
