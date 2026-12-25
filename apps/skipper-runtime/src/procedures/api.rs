//! The procedures for the screens.
//!
//! | Route                       | Role     | What                                          |
//! |-----------------------------|----------|-----------------------------------------------|
//! | `GET /procedures.js`        | viewer   | Asks for the confirmation and runs one        |
//! | `GET /eng/procedures.js`    | viewer   | That part of the engineering screen           |
//! | `GET /hmi/edit-procedure.js`| viewer   | That part of the display editor               |
//! | `GET /api/procedures`       | viewer   | All of them, and which values they want       |
//! | `POST /api/procedures/run`  | operator | Run one, with the right that it needs         |
//!
//! Role, right and confirmation are the same as for a command to a PLC
//! ([`crate::operate`]).

use super::{event, run, Call, Failure};
use crate::api::{identify, require, ApiState};
use crate::auth::Role;
use crate::operate::{authorize, Sign};
use axum::extract::State;
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{json, Value};
use skipper_audit::Category;
use skipper_model::procedure::Name;
use std::collections::BTreeMap;
use std::sync::Arc;

type St = Arc<ApiState>;

pub fn routes() -> Router<St> {
    Router::new()
        .route(
            "/procedures.js",
            get(|| js(include_str!("../../web/procedures.js"))),
        )
        .route(
            "/eng/procedures.js",
            get(|| js(include_str!("../../web/eng-procedures.js"))),
        )
        .route(
            "/hmi/edit-procedure.js",
            get(|| js(include_str!("../../web/hmi-edit-procedure.js"))),
        )
        .route("/api/procedures", get(list))
        .route("/api/procedures/run", post(start))
}

async fn js(text: &'static str) -> Response {
    let headers = [
        (header::CONTENT_TYPE, "text/javascript; charset=utf-8"),
        (header::CACHE_CONTROL, "no-cache"),
    ];
    (headers, text).into_response()
}

async fn list(State(st): State<St>, headers: HeaderMap) -> Response {
    if let Err(r) = require(&st, &headers, Role::Viewer) {
        return r;
    }
    let all = st.live.procedures.all();
    let all = all.iter().map(|p| {
        let params = p.params();
        let given = params.iter().filter_map(|p| match &p.name {
            Name::Given(n) => Some(json!({ "name": n, "optional": p.optional })),
            _ => None,
        });
        json!({
            "name": p.name,
            "given": given.collect::<Vec<_>>(),
            "object": params.iter().any(|p| p.name.needs_object()),
            "writes": p.run.writes,
            "function": p.run.function,
            "confirm": p.run.confirm,
        })
    });
    Json(all.collect::<Vec<_>>()).into_response()
}

#[derive(Deserialize)]
pub(super) struct RunReq {
    procedure: String,
    #[serde(default)]
    object: Option<String>,
    #[serde(default)]
    values: BTreeMap<String, Value>,
    /// Where the operator started it.
    #[serde(default)]
    via: Option<String>,
    #[serde(default)]
    comment: Option<String>,
    #[serde(flatten)]
    sign: Sign,
}

pub(super) async fn start(
    State(st): State<St>,
    headers: HeaderMap,
    Json(req): Json<RunReq>,
) -> Response {
    let Some((user, role)) = identify(&st, &headers) else {
        return (StatusCode::UNAUTHORIZED, "login required").into_response();
    };
    let p = match st.live.procedures.get(&req.procedure) {
        Ok(p) => p,
        Err(f) => return refused(&f),
    };
    let mut call = Call {
        procedure: req.procedure,
        object: req.object.filter(|o| !o.is_empty()),
        values: req.values,
        by: user.clone(),
    };
    let wrong = |e: String| Err(Failure::new(StatusCode::BAD_REQUEST, e));
    let known = |o: &String| {
        let objects = st.live.objects.read();
        objects.is_ok_and(|l| l.iter().any(|x| x.name == *o))
    };
    let mut second = None;
    let function = p.run.function.as_str();
    let result = match authorize(
        &st,
        &user,
        role,
        function,
        // Without an object it is about the plant as a whole.
        Some(call.object.as_deref().unwrap_or_default()),
        p.run.confirm,
        req.sign,
    )
    .await
    {
        Err(r) if r.need.is_some() => {
            // Not an attempt yet: the screen asks and comes back.
            let body = json!({ "need": r.need, "error": r.error });
            return (r.status, Json(body)).into_response();
        }
        Err(r) => Err(Failure::new(r.status, r.error)),
        Ok(s) => {
            second = s;
            match (&call.object, p.check_given(&call.values)) {
                (_, Err(e)) => wrong(e),
                (Some(o), _) if !known(o) => wrong(format!("there is no object `{o}`")),
                _ => run(&st.live, &mut call).await,
            }
        }
    };
    let mut e = event(Category::OperatorAction, &call, &result).station(
        headers
            .get("x-forwarded-for")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("web"),
    );
    if let Some(d) = e.details.as_mut() {
        d["function"] = json!(function);
        if let Some(v) = req.via.filter(|v| !v.trim().is_empty()) {
            d["via"] = json!(v.chars().take(200).collect::<String>());
        }
        if let Some(s) = second {
            d["second"] = json!(s);
        }
    }
    if let Some(c) = req.comment.filter(|c| !c.trim().is_empty()) {
        e = e.comment(c);
    }
    st.audit.record(e).await;
    match result {
        Ok(a) => Json(a).into_response(),
        Err(f) => refused(&f),
    }
}

fn refused(f: &Failure) -> Response {
    let status = StatusCode::from_u16(f.status).unwrap_or(StatusCode::BAD_GATEWAY);
    (status, f.error.clone()).into_response()
}
