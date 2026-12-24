//! Checking out objects in the engineering screens, see `docs/ontwikkelomgeving.md`.
//!
//! | Route                     | What                                                   |
//! |---------------------------|--------------------------------------------------------|
//! | `GET /eng/checkout.js`    | The buttons in the editor, which is read-only without   |
//! | `GET /ide/checkout.js`    | The menu and marks in the trees                        |
//! | `GET /api/eng/checkouts`  | Who has checked out what                               |
//! | `POST /api/eng/checkout`  | Check out, check in, undo or take over; audited        |

use crate::eng::{audit_saved, engineer, fail, St, BODY_LIMIT};
use axum::extract::{DefaultBodyLimit, State};
use axum::http::{header, HeaderMap};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{json, Value};
use skipper_audit::{AuditEvent, Category};
use skipper_config::checkout::ObjectRef;

pub fn routes() -> Router<St> {
    Router::new()
        .route(
            "/eng/checkout.js",
            get(|| js(include_str!("../web/eng-checkout.js"))),
        )
        .route(
            "/ide/checkout.js",
            get(|| js(include_str!("../web/ide-checkout.js"))),
        )
        .route("/api/eng/checkouts", get(list))
        .route("/api/eng/checkout", post(change))
        .layer(DefaultBodyLimit::max(BODY_LIMIT))
}

async fn js(code: &'static str) -> Response {
    let kind = [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")];
    (kind, code).into_response()
}

async fn list(State(st): State<St>, headers: HeaderMap) -> Response {
    let (user, store) = match engineer(&st, &headers) {
        Ok(x) => x,
        Err(r) => return r,
    };
    match store.checkouts().await {
        Ok(l) => Json(json!({ "user": user, "checkouts": l })).into_response(),
        Err(e) => fail(e),
    }
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Op {
    Out,
    In,
    Undo,
    Override,
}

#[derive(Debug, Deserialize)]
struct Req {
    op: Op,
    objects: Vec<ObjectRef>,
    #[serde(default)]
    comment: Option<String>,
}

async fn change(State(st): State<St>, headers: HeaderMap, Json(req): Json<Req>) -> Response {
    let (user, store) = match engineer(&st, &headers) {
        Ok(x) => x,
        Err(r) => return r,
    };
    let (objects, comment) = (&req.objects, req.comment.as_deref());
    let mut from = Vec::new();
    let done = match req.op {
        Op::Out => store.check_out(objects, &user).await,
        Op::In => store.check_in(objects, &user).await,
        Op::Override => store
            .override_checkout(objects, &user)
            .await
            .map(|l| from = l),
        Op::Undo => match store.undo_checkout(objects, &user, comment).await {
            Ok(saved) => {
                audit_saved(&st, &saved, &user, comment).await;
                Ok(())
            }
            Err(e) => Err(e),
        },
    };
    if let Err(e) = done {
        return fail(e);
    }
    let action = match req.op {
        Op::Out => "check_out",
        Op::In => "check_in",
        Op::Undo => "undo_check_out",
        Op::Override => "override_check_out",
    };
    let events = objects
        .iter()
        .map(|o| {
            let e = AuditEvent::new(Category::Engineering, action, &user)
                .object(o.name.clone())
                .attribute(o.kind.as_str());
            match from.iter().find(|(name, _)| *name == o.name) {
                Some((_, by)) => e.change(Some(Value::from(by.as_str())), Some(json!(user))),
                None => e,
            }
        })
        .collect();
    st.audit.record_many(events).await;
    list(State(st), headers).await
}
