//! Packages: changes to several visuals that are tested, approved and published together.
//!
//! | Route                             | Right                 | What                                    |
//! |-----------------------------------|-----------------------|-----------------------------------------|
//! | `GET /packages`                   | viewer                | The screen                              |
//! | `GET /hmi/package.js`             | viewer                | Test mode and refresh of the displays   |
//! | `GET /hmi/edit-package.js`        | engineer              | Editor: save into a package             |
//! | `GET /api/packages`               | one of the three      | All packages, own rights                |
//! | `POST /api/packages`              | `package.edit`        | New package                             |
//! | `GET /api/packages/{id}`          | one of the three      | Visuals with their changes, history     |
//! | `PUT /api/packages/{id}`          | `package.edit`        | Title, message and visuals              |
//! | `POST /api/packages/{id}/items`   | `package.edit`        | Add one visual                          |
//! | `GET /api/packages/{id}/test`     | one of the three      | What the test mode shows in its bar     |
//! | `POST /api/packages/{id}/status`  | see [`Action::right`] | Submit, approve, publish, roll back ... |
//! | `PUT /api/packages/settings`      | engineer              | Approval by somebody else or not        |
//!
//! Every visual has one line of versions and one released version ([`crate::hmi`]). A package
//! names visuals; while it is open their newest versions count, from the moment it goes for
//! approval those are fixed. Who tests a package gets its versions laid over the released ones
//! (the database function `hmi_released`), with live values; everybody else sees no difference.
//! Publishing moves all released versions and leaves the message for the operators
//! ([`crate::notices`]) in one transaction; rolling back does the opposite.
//!
//! Objects and templates are not in a package: one runtime talks to a PLC with one version of
//! an object, so there is nothing to test next to production. A deployment does leave a
//! message ([`crate::notices::deployed`]).

mod changes;
mod store;

use crate::api::{identify, require, ApiState};
use crate::auth::Role;
use crate::hmi::DocKind;
use axum::extract::{Path, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{json, Value};
use skipper_audit::{AuditEvent, Category};
use skipper_model::Confirm;
use std::collections::BTreeSet;
use std::sync::Arc;
use tokio_postgres::Client;

pub use store::{holding, renamed};

type St = Arc<ApiState>;

/// Migration 4 of the `hmi` tables.
pub const SCHEMA: &str = include_str!("packages/schema.sql");

const EDIT: &str = "package.edit";
const APPROVE: &str = "package.approve";
const TEST: &str = "package.test";

const MAX_ITEMS: usize = 500;

pub fn routes() -> Router<St> {
    Router::new()
        .route("/packages", get(page))
        .route("/hmi/package.js", get(viewer_js))
        .route("/hmi/edit-package.js", get(editor_js))
        .route("/api/packages", get(list).post(create))
        .route("/api/packages/settings", put(settings))
        .route("/api/packages/{id}", get(detail).put(save))
        .route("/api/packages/{id}/items", post(add))
        .route("/api/packages/{id}/test", get(test))
        .route("/api/packages/{id}/status", post(status))
}

/// Why something is refused. The screens translate `code` (`packages.err.<code>`).
#[derive(Debug)]
pub struct Fail {
    status: StatusCode,
    code: &'static str,
    /// What it is about: the name of a visual.
    name: String,
    msg: String,
}

impl Fail {
    fn new(status: StatusCode, code: &'static str, name: &str, msg: impl Into<String>) -> Fail {
        Fail {
            status,
            code,
            name: name.to_string(),
            msg: msg.into(),
        }
    }
    fn bad(code: &'static str, name: &str, msg: impl Into<String>) -> Fail {
        Fail::new(StatusCode::BAD_REQUEST, code, name, msg)
    }
    fn conflict(code: &'static str, name: &str, msg: impl Into<String>) -> Fail {
        Fail::new(StatusCode::CONFLICT, code, name, msg)
    }
    fn unknown() -> Fail {
        Fail::new(StatusCode::NOT_FOUND, "unknown", "", "unknown package")
    }
}

impl From<tokio_postgres::Error> for Fail {
    fn from(e: tokio_postgres::Error) -> Fail {
        tracing::warn!(error = %e, "packages");
        let why = e
            .as_db_error()
            .map_or_else(|| e.to_string(), |d| d.message().to_string());
        Fail::new(StatusCode::INTERNAL_SERVER_ERROR, "", "", why)
    }
}

impl IntoResponse for Fail {
    fn into_response(self) -> Response {
        let body = json!({ "errors": [self.msg], "code": self.code, "name": self.name });
        (self.status, Json(body)).into_response()
    }
}

/// The answer when a visual of a package is released or removed on its own.
pub fn held(name: &str, package: &str) -> Response {
    Fail::conflict(
        "held",
        &format!("{name} ({package})"),
        format!("'{name}' is in package '{package}': publish the package, or take it out first"),
    )
    .into_response()
}

type Answer = Result<Json<Value>, Response>;

fn has(st: &ApiState, headers: &HeaderMap, functions: &[&str]) -> bool {
    identify(st, headers).is_some_and(|(u, r)| {
        functions
            .iter()
            .any(|f| crate::rights::allowed(st, &u, r, f))
    })
}

/// The user, if they have one of the rights.
fn may(st: &ApiState, headers: &HeaderMap, functions: &[&str]) -> Result<String, Response> {
    let user = require(st, headers, Role::Operator)?;
    if has(st, headers, functions) {
        return Ok(user);
    }
    let f = functions.join("`, `");
    Err(Fail::new(
        StatusCode::FORBIDDEN,
        "no_right",
        "",
        format!("no right for `{f}`"),
    )
    .into_response())
}

const ANY: &[&str] = &[EDIT, APPROVE, TEST];

/// The package to show visuals of ([`crate::hmi`]): checks that this user may test it now.
pub async fn testing(
    st: &ApiState,
    headers: &HeaderMap,
    c: &Client,
    package: Option<i64>,
) -> Result<Option<i64>, Response> {
    let Some(id) = package else { return Ok(None) };
    may(st, headers, ANY)?;
    let p = store::head(c, id).await.map_err(Fail::into_response)?;
    if store::active(&p) {
        return Ok(Some(id));
    }
    Err(Fail::new(StatusCode::GONE, "finished", "", "this package is finished").into_response())
}

fn other_person(st: &ApiState, setting: bool) -> bool {
    setting || st.rights.confirm(APPROVE) >= Confirm::Second
}

fn js(st: &ApiState, headers: &HeaderMap, role: Role, text: &'static str) -> Response {
    match require(st, headers, role) {
        Ok(_) => (
            [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
            text,
        )
            .into_response(),
        Err(r) => r,
    }
}

async fn viewer_js(State(st): State<St>, headers: HeaderMap) -> Response {
    let text = include_str!("../web/hmi-package.js");
    js(&st, &headers, Role::Viewer, text)
}

async fn editor_js(State(st): State<St>, headers: HeaderMap) -> Response {
    let text = include_str!("../web/hmi-edit-package.js");
    js(&st, &headers, Role::Engineer, text)
}

async fn page(State(st): State<St>, headers: HeaderMap) -> Response {
    match require(&st, &headers, Role::Viewer) {
        Ok(_) => Html(include_str!("../web/packages.html")).into_response(),
        Err(r) => r,
    }
}

async fn list(State(st): State<St>, headers: HeaderMap) -> Answer {
    may(&st, &headers, ANY)?;
    let c = crate::hmi::client(&st).await?;
    let packages = store::list(&c).await.map_err(Fail::into_response)?;
    let setting = store::four_eyes(&c).await.map_err(Fail::into_response)?;
    let engineer = identify(&st, &headers).is_some_and(|x| x.1 >= Role::Engineer);
    Ok(Json(json!({
        "packages": packages,
        "can": {
            "edit": has(&st, &headers, &[EDIT]),
            "approve": has(&st, &headers, &[APPROVE]),
            "settings": engineer,
        },
        "simulation": st.live.simulation,
        "four_eyes": setting,
        "four_eyes_forced": st.rights.confirm(APPROVE) >= Confirm::Second,
    })))
}

fn title(s: &str) -> Result<String, Response> {
    let s = s.trim();
    if s.is_empty() || s.chars().count() > 120 {
        return Err(
            Fail::bad("title", "", "a title of 1-120 characters is required").into_response(),
        );
    }
    Ok(s.to_string())
}

#[derive(Deserialize)]
struct NewReq {
    title: String,
}

async fn create(State(st): State<St>, headers: HeaderMap, Json(req): Json<NewReq>) -> Answer {
    let user = may(&st, &headers, &[EDIT])?;
    let title = title(&req.title)?;
    let mut c = crate::hmi::client(&st).await?;
    let id = store::create(&mut c, &user, &title)
        .await
        .map_err(Fail::into_response)?;
    let e = AuditEvent::new(Category::Engineering, "package_created", &user)
        .object(format!("package:{id}"))
        .details(json!({ "title": title }));
    st.audit.record(e).await;
    Ok(Json(json!({ "id": id })))
}

/// Objects and tags that this runtime does not know: they have to be deployed first.
fn undeployed(st: &ApiState, items: &[store::Item]) -> BTreeSet<String> {
    let objects: BTreeSet<String> = st
        .live
        .objects
        .read()
        .map(|o| o.iter().map(|x| x.name.clone()).collect())
        .unwrap_or_default();
    let Ok(tags) = st.live.tags.read() else {
        return BTreeSet::new();
    };
    // Nothing is deployed, or this server is still starting.
    if objects.is_empty() && tags.is_empty() {
        return BTreeSet::new();
    }
    let known = |object: &str| {
        objects.contains(object)
            || tags
                .keys()
                .any(|t| t.strip_prefix(object).is_some_and(|r| r.starts_with('.')))
    };
    let mut out = BTreeSet::new();
    for n in items.iter().map(|i| &i.needs) {
        out.extend(n.objects.iter().filter(|o| !known(o)).cloned());
        for t in n.tags.iter().filter(|t| !tags.contains_key(*t)) {
            let object = t.rsplit_once('.').map_or(t.as_str(), |x| x.0);
            out.insert(if known(object) {
                t.clone()
            } else {
                object.to_string()
            });
        }
    }
    out
}

async fn detail(State(st): State<St>, headers: HeaderMap, Path(id): Path<i64>) -> Answer {
    may(&st, &headers, ANY)?;
    let c = crate::hmi::client(&st).await?;
    let found = async {
        let head = store::head(&c, id).await?;
        let items = store::items(&c, &head).await?;
        let missing = store::unreleased(&c).await?;
        Ok::<_, Fail>((head, items, missing, store::events(&c, id).await?))
    }
    .await;
    let (head, items, missing, events) = found.map_err(Fail::into_response)?;
    let (mut visuals, mut objects) = (BTreeSet::new(), BTreeSet::new());
    if store::active(&head) {
        objects = undeployed(&st, &items);
        for (kind, name) in items.iter().flat_map(|i| &i.needs.visuals) {
            let here = items.iter().any(|i| i.kind == *kind && i.name == *name);
            if !here && missing.contains(&(kind.to_string(), name.clone())) {
                visuals.insert((*kind, name.clone()));
            }
        }
    }
    let visuals: Vec<Value> = visuals
        .iter()
        .map(|(kind, name)| json!({ "kind": kind, "name": name }))
        .collect();
    Ok(Json(json!({
        "package": head, "items": items, "events": events,
        "missing": { "visuals": visuals, "objects": objects },
    })))
}

async fn test(State(st): State<St>, headers: HeaderMap, Path(id): Path<i64>) -> Answer {
    may(&st, &headers, ANY)?;
    let c = crate::hmi::client(&st).await?;
    testing(&st, &headers, &c, Some(id)).await?;
    let head = store::head(&c, id).await.map_err(Fail::into_response)?;
    let items = store::items(&c, &head).await.map_err(Fail::into_response)?;
    let items: Vec<Value> = items
        .iter()
        .map(|i| json!({ "kind": i.kind, "name": i.name, "title": i.title, "version": i.to }))
        .collect();
    Ok(Json(json!({
        "id": id, "title": head.title, "status": head.status, "rev": head.rev, "items": items,
        "simulation": st.live.simulation,
    })))
}

#[derive(Deserialize)]
pub struct ItemReq {
    kind: DocKind,
    name: String,
    /// What changes for the operators, for this visual.
    #[serde(default)]
    note: Option<String>,
}

#[derive(Deserialize)]
pub struct SaveReq {
    /// Number of the package as it was opened.
    rev: i32,
    title: String,
    message: String,
    #[serde(default)]
    important: bool,
    items: Vec<ItemReq>,
}

async fn save(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<i64>,
    Json(mut req): Json<SaveReq>,
) -> Answer {
    let user = may(&st, &headers, &[EDIT])?;
    req.title = title(&req.title)?;
    req.message = req.message.trim().to_string();
    let long = |s: &str, most: usize| s.chars().count() > most;
    if req.items.len() > MAX_ITEMS
        || long(&req.message, 4000)
        || req
            .items
            .iter()
            .any(|i| i.note.as_deref().is_some_and(|n| long(n, 1000)))
    {
        return Err(Fail::bad(
            "too_long",
            "",
            "the package or one of its texts is too long",
        )
        .into_response());
    }
    let mut c = crate::hmi::client(&st).await?;
    store::save(&mut c, id, &user, &req)
        .await
        .map_err(Fail::into_response)?;
    let names: Vec<_> = req
        .items
        .iter()
        .map(|i| format!("{}/{}", i.kind.as_str(), i.name))
        .collect();
    let e = AuditEvent::new(Category::Engineering, "package_changed", &user)
        .object(format!("package:{id}"))
        .details(json!({ "title": req.title, "message": req.message, "visuals": names }));
    st.audit.record(e).await;
    Ok(Json(json!({ "ok": true })))
}

async fn add(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<i64>,
    Json(req): Json<ItemReq>,
) -> Answer {
    let user = may(&st, &headers, &[EDIT])?;
    let mut c = crate::hmi::client(&st).await?;
    store::add(&mut c, id, &user, &req)
        .await
        .map_err(Fail::into_response)?;
    let e = AuditEvent::new(Category::Engineering, "package_changed", &user)
        .object(format!("package:{id}"))
        .details(json!({ "added": format!("{}/{}", req.kind.as_str(), req.name) }));
    st.audit.record(e).await;
    Ok(Json(json!({ "ok": true })))
}

/// A step in the life of a package.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    /// Fixes the versions.
    Submit,
    /// Back to open, by whoever works on it.
    Recall,
    /// Asks for the own password.
    Approve,
    /// Back to open, with a reason.
    Reject,
    /// To the operators.
    Publish,
    /// Operators get back what they had, with a reason.
    Rollback,
    /// Go on with a package that was rolled back.
    Reopen,
    Discard,
    Comment,
    TestedOk,
    TestedBad,
}

impl Action {
    fn right(self) -> &'static [&'static str] {
        match self {
            Action::Submit | Action::Recall | Action::Reopen | Action::Discard => &[EDIT],
            Action::Approve | Action::Reject => &[APPROVE],
            // Approved already; choosing the moment is for either of them.
            Action::Publish | Action::Rollback => &[EDIT, APPROVE],
            Action::Comment | Action::TestedOk | Action::TestedBad => ANY,
        }
    }
    fn from(self) -> &'static [&'static str] {
        match self {
            Action::Submit => &["open"],
            Action::Recall => &["in_review", "approved"],
            Action::Approve => &["in_review"],
            Action::Reject => &["in_review", "approved"],
            Action::Publish => &["approved"],
            Action::Rollback => &["published"],
            Action::Reopen => &["rolled_back"],
            Action::Discard | Action::TestedOk | Action::TestedBad => {
                &["open", "in_review", "approved"]
            }
            Action::Comment => &["open", "in_review", "approved", "published", "rolled_back"],
        }
    }
    fn to(self) -> Option<&'static str> {
        match self {
            Action::Submit => Some("in_review"),
            Action::Recall | Action::Reject | Action::Reopen => Some("open"),
            Action::Approve => Some("approved"),
            Action::Publish => Some("published"),
            Action::Rollback => Some("rolled_back"),
            Action::Discard => Some("discarded"),
            Action::Comment | Action::TestedOk | Action::TestedBad => None,
        }
    }
    fn remark(self) -> bool {
        self.to().is_none()
    }
    fn needs_reason(self) -> bool {
        matches!(
            self,
            Action::Reject | Action::Rollback | Action::Comment | Action::TestedBad
        )
    }
    fn name(self) -> &'static str {
        match self {
            Action::Submit => "submitted",
            Action::Recall => "recalled",
            Action::Approve => "approved",
            Action::Reject => "rejected",
            Action::Publish => "published",
            Action::Rollback => "rolled_back",
            Action::Reopen => "reopened",
            Action::Discard => "discarded",
            Action::Comment => "comment",
            Action::TestedOk => "tested_ok",
            Action::TestedBad => "tested_bad",
        }
    }
}

#[derive(Deserialize)]
struct StatusReq {
    action: Action,
    /// The package as the user saw it.
    rev: i32,
    #[serde(default)]
    comment: String,
    #[serde(default)]
    password: Option<String>,
}

async fn status(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<i64>,
    Json(req): Json<StatusReq>,
) -> Answer {
    let action = req.action;
    let user = may(&st, &headers, action.right())?;
    let comment = req.comment.trim();
    if comment.chars().count() > 2000 {
        return Err(Fail::bad("too_long", "", "the comment is too long").into_response());
    }
    if comment.is_empty() && action.needs_reason() {
        return Err(Fail::bad("reason", "", "a reason is required").into_response());
    }
    let mut c = crate::hmi::client(&st).await?;
    let result = async {
        if action == Action::Approve {
            let pw = req.password.as_deref().unwrap_or_default();
            if pw.is_empty() {
                return Err(Fail::bad("password", "", "your password is required"));
            }
            crate::operate::signature(&st, &user, pw)
                .await
                .map_err(|(s, m)| Fail::new(s, "", "", m))?;
        }
        let other = other_person(&st, store::four_eyes(&c).await?);
        store::act(&mut c, id, &user, action, req.rev, comment, other).await
    }
    .await;
    let mut e = AuditEvent::new(
        Category::Engineering,
        format!("package_{}", action.name()),
        &user,
    )
    .object(format!("package:{id}"));
    if !comment.is_empty() {
        e = e.comment(comment);
    }
    match result {
        Ok(done) => {
            let mut events = vec![e.details(json!({ "title": done.title }))];
            let via = json!({ "package": id });
            events.extend(done.released.into_iter().map(|(visual, old, new)| {
                AuditEvent::new(Category::Engineering, "hmi_release", &user)
                    .object(visual)
                    .change(old.map(Value::from), new.map(Value::from))
                    .details(via.clone())
            }));
            st.audit.record_many(events).await;
            crate::notices::changed().await;
            Ok(Json(json!({ "ok": true })))
        }
        Err(f) => {
            st.audit.record(e.failed(&f.msg)).await;
            Err(f.into_response())
        }
    }
}

#[derive(Deserialize)]
struct Settings {
    four_eyes: bool,
}

async fn settings(State(st): State<St>, headers: HeaderMap, Json(req): Json<Settings>) -> Answer {
    let user = require(&st, &headers, Role::Engineer)?;
    let c = crate::hmi::client(&st).await?;
    let old = store::set_four_eyes(&c, &user, req.four_eyes)
        .await
        .map_err(Fail::into_response)?;
    let e = AuditEvent::new(Category::Security, "package_setting", &user)
        .object("package:four_eyes")
        .change(Some(json!(old)), Some(json!(req.four_eyes)));
    st.audit.record(e).await;
    Ok(Json(json!({ "ok": true })))
}

#[cfg(test)]
mod tests;
