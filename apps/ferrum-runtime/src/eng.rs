//! Engineering API: edit templates, instances and devices, and deploy, from the browser.
//!
//! Everything here needs the `engineer` role and a configuration database. Saves and
//! deployments are audited exactly like the `ferrum` command line tool does.
//!
//! | Route                       | What                                                   |
//! |-----------------------------|--------------------------------------------------------|
//! | `GET /eng`                  | Engineering screen                                     |
//! | `GET /api/eng/model`        | Configured model plus the versions deployed to a node  |
//! | `POST /api/eng/preview`     | Validate changes; returns the versions a save would give |
//! | `POST /api/eng/save`        | Validate and save changes (new object versions)        |
//! | `GET /api/eng/tags`         | Resolved tags (PLC addresses) of one configured instance |
//! | `GET /api/eng/plan`         | Deploy plan: configured vs. deployed                   |
//! | `POST /api/eng/deploy`      | Deploy the configured model to a node                  |
//! | `GET /api/eng/history`      | All versions of one object                             |
//! | `GET /api/eng/deployments`  | Latest deployments of a node                           |

use crate::api::{require, ApiState};
use crate::auth::Role;
use axum::extract::{Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use ferrum_audit::{AuditEvent, Category};
use ferrum_config::{Changes, ConfigError, ConfigStore, Kind, Saved};
use ferrum_model::resolve::{resolve_instance, Resolver};
use serde::Deserialize;
use serde_json::json;
use std::collections::BTreeMap;
use std::sync::Arc;

type St = Arc<ApiState>;

pub fn routes() -> Router<St> {
    Router::new()
        .route("/eng", get(page))
        .route("/api/eng/model", get(model))
        .route("/api/eng/preview", post(preview))
        .route("/api/eng/save", post(save))
        .route("/api/eng/tags", get(tags))
        .route("/api/eng/plan", get(plan))
        .route("/api/eng/deploy", post(deploy))
        .route("/api/eng/history", get(history))
        .route("/api/eng/deployments", get(deployments))
}

/// Check the role and that a configuration database is configured.
fn engineer(st: &ApiState, headers: &HeaderMap) -> Result<(String, Arc<ConfigStore>), Response> {
    let user = require(st, headers, Role::Engineer)?;
    match &st.config {
        Some(c) => Ok((user, c.clone())),
        None => Err((
            StatusCode::NOT_FOUND,
            Json(json!({ "errors": ["this runtime has no [config_db]; engineering is not available"] })),
        )
            .into_response()),
    }
}

/// Map a configuration error to a response the screen can show.
fn fail(e: ConfigError) -> Response {
    match e {
        ConfigError::Invalid(errs) => (
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(json!({ "errors": errs.iter().map(|e| e.to_string()).collect::<Vec<_>>() })),
        )
            .into_response(),
        ConfigError::NotFound { .. } => (
            StatusCode::NOT_FOUND,
            Json(json!({ "errors": [e.to_string()] })),
        )
            .into_response(),
        other => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "errors": [other.to_string()] })),
        )
            .into_response(),
    }
}

async fn page(State(st): State<St>, headers: HeaderMap) -> Response {
    if let Err(r) = require(&st, &headers, Role::Engineer) {
        return r;
    }
    Html(include_str!("../web/eng.html")).into_response()
}

#[derive(Deserialize)]
struct NodeQ {
    node: Option<String>,
}

async fn model(State(st): State<St>, headers: HeaderMap, Query(q): Query<NodeQ>) -> Response {
    let (_, store) = match engineer(&st, &headers) {
        Ok(x) => x,
        Err(r) => return r,
    };
    let node = q.node.unwrap_or_else(|| st.node.clone());
    let configured = match store.configured().await {
        Ok(m) => m,
        Err(e) => return fail(e),
    };
    let deployed = match store.deployed(&node).await {
        Ok(m) => m,
        Err(e) => return fail(e),
    };
    let versions =
        |names: Vec<(String, String)>| -> BTreeMap<String, String> { names.into_iter().collect() };
    // Devices carry their version only in the database history; the screen compares content.
    Json(json!({
        "node": node,
        "model": configured,
        "deployed": {
            "templates": versions(deployed.templates.iter().map(|t| (t.name.clone(), t.version.to_string())).collect()),
            "instances": versions(deployed.instances.iter().map(|i| (i.name.clone(), i.version.to_string())).collect()),
            "devices": deployed.devices,
        },
    }))
    .into_response()
}

#[derive(Deserialize)]
struct SaveReq {
    #[serde(default)]
    changes: Changes,
    #[serde(default)]
    comment: Option<String>,
}

async fn preview(State(st): State<St>, headers: HeaderMap, Json(req): Json<SaveReq>) -> Response {
    let (_, store) = match engineer(&st, &headers) {
        Ok(x) => x,
        Err(r) => return r,
    };
    match store.preview(&req.changes).await {
        Ok(saved) => Json(json!({ "saved": saved })).into_response(),
        Err(e) => fail(e),
    }
}

async fn save(State(st): State<St>, headers: HeaderMap, Json(req): Json<SaveReq>) -> Response {
    let (user, store) = match engineer(&st, &headers) {
        Ok(x) => x,
        Err(r) => return r,
    };
    let comment = req.comment.as_deref().filter(|c| !c.trim().is_empty());
    match store.save(&req.changes, &user, comment).await {
        Ok(saved) => {
            audit_saved(&st, &saved, &user, comment).await;
            Json(json!({ "saved": saved })).into_response()
        }
        Err(e) => {
            if !matches!(e, ConfigError::Invalid(_)) {
                st.audit
                    .record(AuditEvent::new(Category::Engineering, "save", &user).failed(&e))
                    .await;
            }
            fail(e)
        }
    }
}

async fn audit_saved(st: &ApiState, saved: &[Saved], user: &str, comment: Option<&str>) {
    for s in saved {
        let mut e = AuditEvent::new(
            Category::Engineering,
            if s.deleted { "delete" } else { "save" },
            user,
        )
        .object(s.name.clone())
        .attribute(s.kind.as_str())
        .change(
            s.from.as_ref().map(|v| json!(v.to_string())),
            Some(json!(s.to.to_string())),
        )
        .details(json!({ "changes": s.details, "via": "web" }));
        if let Some(c) = comment {
            e = e.comment(c);
        }
        st.audit.record(e).await;
    }
}

#[derive(Deserialize)]
struct InstQ {
    instance: String,
}

async fn tags(State(st): State<St>, headers: HeaderMap, Query(q): Query<InstQ>) -> Response {
    let (_, store) = match engineer(&st, &headers) {
        Ok(x) => x,
        Err(r) => return r,
    };
    let m = match store.configured().await {
        Ok(m) => m,
        Err(e) => return fail(e),
    };
    let Some(inst) = m.instances.iter().find(|i| i.name == q.instance) else {
        return fail(ConfigError::NotFound {
            kind: "instance",
            name: q.instance,
        });
    };
    let r = match Resolver::new(&m.templates, &m.instances) {
        Ok(r) => r,
        Err(e) => return fail(ConfigError::Invalid(vec![e])),
    };
    match resolve_instance(&r, inst) {
        Ok(tags) => {
            let path = r.path(&inst.name);
            let tags: Vec<_> = tags
                .iter()
                .map(|t| {
                    // The topic this tag gets on a node with [mqtt] (prefix from this node).
                    let mqtt_topic = t.publish.then(|| {
                        let prefix = st.mqtt_prefix.as_deref().unwrap_or("ferrum");
                        ferrum_mqtt::payload::topic(prefix, [path.as_str(), t.attribute.as_str()])
                    });
                    json!({
                        "name": t.name, "attribute": t.attribute, "data_type": t.data_type.to_string(),
                        "device": t.device, "address": t.address.as_ref().map(|a| a.to_string()),
                        "access": t.access, "historize": t.historize, "log_deadband": t.log_deadband,
                        "publish": t.publish, "publish_deadband": t.publish_deadband, "mqtt_topic": mqtt_topic,
                        "scan_group": t.scan_group, "unit": t.unit, "alarms": t.alarms.len(),
                    })
                })
                .collect();
            Json(json!({ "path": path, "tags": tags })).into_response()
        }
        Err(e) => fail(ConfigError::Invalid(vec![e])),
    }
}

async fn plan(State(st): State<St>, headers: HeaderMap, Query(q): Query<NodeQ>) -> Response {
    let (_, store) = match engineer(&st, &headers) {
        Ok(x) => x,
        Err(r) => return r,
    };
    let node = q.node.unwrap_or_else(|| st.node.clone());
    match store.deploy(&node, "", None, true).await {
        Ok(p) => Json(json!({ "node": node, "plan": p })).into_response(),
        Err(e) => fail(e),
    }
}

#[derive(Deserialize)]
struct DeployReq {
    node: Option<String>,
    #[serde(default)]
    comment: Option<String>,
}

async fn deploy(State(st): State<St>, headers: HeaderMap, Json(req): Json<DeployReq>) -> Response {
    let (user, store) = match engineer(&st, &headers) {
        Ok(x) => x,
        Err(r) => return r,
    };
    let node = req.node.unwrap_or_else(|| st.node.clone());
    let comment = req.comment.as_deref().filter(|c| !c.trim().is_empty());
    match store.deploy(&node, &user, comment, false).await {
        Ok(p) => {
            let mut e = AuditEvent::new(Category::Engineering, "deploy", &user)
                .object(node.clone())
                .details(serde_json::to_value(&p).unwrap_or_default());
            if let Some(c) = comment {
                e = e.comment(c);
            }
            st.audit.record(e).await;
            let id = store.latest_deployment(&node).await.ok().flatten();
            Json(json!({ "node": node, "deployment": id, "plan": p })).into_response()
        }
        Err(e) => {
            st.audit
                .record(
                    AuditEvent::new(Category::Engineering, "deploy", &user)
                        .object(node.clone())
                        .failed(&e),
                )
                .await;
            fail(e)
        }
    }
}

#[derive(Deserialize)]
struct HistQ {
    kind: String,
    name: String,
}

async fn history(State(st): State<St>, headers: HeaderMap, Query(q): Query<HistQ>) -> Response {
    let (_, store) = match engineer(&st, &headers) {
        Ok(x) => x,
        Err(r) => return r,
    };
    let kind = match q.kind.as_str() {
        "template" => Kind::Template,
        "instance" => Kind::Instance,
        "device" => Kind::Device,
        _ => {
            return (
                StatusCode::BAD_REQUEST,
                "kind must be template, instance or device",
            )
                .into_response()
        }
    };
    match store.history(kind, &q.name).await {
        Ok(h) => Json(h).into_response(),
        Err(e) => fail(e),
    }
}

async fn deployments(State(st): State<St>, headers: HeaderMap, Query(q): Query<NodeQ>) -> Response {
    let (_, store) = match engineer(&st, &headers) {
        Ok(x) => x,
        Err(r) => return r,
    };
    let node = q.node.unwrap_or_else(|| st.node.clone());
    match store.deployments(&node, 20).await {
        Ok(d) => Json(d).into_response(),
        Err(e) => fail(e),
    }
}
