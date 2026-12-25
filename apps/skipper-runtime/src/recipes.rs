//! Recipe management: master recipes with versions and approval.
//!
//! | Route                               | Right             | What                                      |
//! |-------------------------------------|-------------------|-------------------------------------------|
//! | `GET /recipes`                      | viewer            | The screen                                |
//! | `GET /api/recipes`                  | viewer            | Recipes, places in the PLC, own rights    |
//! | `GET /api/recipes/{id}`             | viewer            | One recipe: versions and history          |
//! | `GET /api/recipes/{id}/plc`         | viewer            | A version next to the values in the PLC   |
//! | `GET /api/recipes/export`           | viewer            | All recipes, or `?ids=1,2`, as a file     |
//! | `POST /api/recipes`                 | `recipe.edit`     | New recipe with a first draft             |
//! | `PUT /api/recipes/{id}`             | `recipe.edit`     | Save the draft, or start one              |
//! | `POST /api/recipes/import`          | `recipe.edit`     | Drafts from an exported file              |
//! | `POST /api/recipes/from-plc`        | `recipe.edit`     | Drafts from what is in the PLC            |
//! | `POST /api/recipes/{id}/status`     | see [`Action`]    | Submit, approve, reject, withdraw, ...    |
//! | `POST /api/recipes/{id}/download`   | `recipe.download` | Change set that puts it in the PLC        |
//! | `PUT /api/recipes/settings`         | engineer          | Approval by somebody else or not          |
//!
//! ISA-88: a recipe here is a *master recipe* for one unit, with a header, a formula and a
//! procedure ([`definition`]). A version is a draft, goes for approval, and after that never
//! changes any more; the database refuses it too. At most one version is approved: the next
//! one takes its place.
//!
//! The recipes are in the configuration database, so each environment has its own; the file
//! of the export takes them to another one. What is in the PLC is compared all the time
//! ([`plc`]), but writing goes through a change set ([`crate::parameter_sets`]) and only in a
//! simulation environment.

mod definition;
mod plc;
mod store;

pub use store::migrate;

use crate::api::{identify, require, ApiState};
use crate::auth::Role;
use crate::roles::{Access, Scope};
use axum::extract::{DefaultBodyLimit, Path, Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use definition::Definition;
use serde::{Deserialize, Serialize};
use serde_json::json;
use skipper_audit::{AuditEvent, Category};
use skipper_model::Confirm;
use std::sync::Arc;
use tokio_postgres::Client;

type St = Arc<ApiState>;

const EDIT: &str = "recipe.edit";
const APPROVE: &str = "recipe.approve";
const DOWNLOAD: &str = "recipe.download";

/// Marks an exported file.
const FORMAT: &str = "recipes/1";

pub fn routes() -> Router<St> {
    Router::new()
        .route("/recipes", get(page))
        .route("/api/recipes", get(list).post(create))
        .route("/api/recipes/export", get(export))
        .route(
            "/api/recipes/import",
            post(import).layer(DefaultBodyLimit::max(16 * 1024 * 1024)),
        )
        .route("/api/recipes/from-plc", post(from_plc))
        .route("/api/recipes/settings", put(settings))
        .route("/api/recipes/{id}", get(detail).put(save))
        .route("/api/recipes/{id}/plc", get(in_plc))
        .route("/api/recipes/{id}/status", post(status))
        .route("/api/recipes/{id}/download", post(download))
}

/// Why something is refused.
#[derive(Debug)]
struct Fail(StatusCode, String);

impl Fail {
    fn bad(msg: impl Into<String>) -> Fail {
        Fail(StatusCode::BAD_REQUEST, msg.into())
    }
    fn conflict(msg: impl Into<String>) -> Fail {
        Fail(StatusCode::CONFLICT, msg.into())
    }
}

impl From<tokio_postgres::Error> for Fail {
    fn from(e: tokio_postgres::Error) -> Fail {
        tracing::warn!(error = %e, "recipes");
        let why = e
            .as_db_error()
            .map_or_else(|| e.to_string(), |d| d.message().to_string());
        Fail(StatusCode::INTERNAL_SERVER_ERROR, why)
    }
}

impl From<serde_json::Error> for Fail {
    fn from(e: serde_json::Error) -> Fail {
        Fail(StatusCode::INTERNAL_SERVER_ERROR, e.to_string())
    }
}

impl IntoResponse for Fail {
    fn into_response(self) -> Response {
        (self.0, self.1).into_response()
    }
}

type Answer = Result<Json<serde_json::Value>, Response>;

async fn connect(st: &ApiState) -> Result<Client, Response> {
    let unavailable = |e: String| (StatusCode::SERVICE_UNAVAILABLE, e).into_response();
    let Some(conn) = &st.config_conn else {
        return Err(unavailable(
            "no configuration database ([config_db]) configured".into(),
        ));
    };
    let mut c = skipper_historian::connect(conn)
        .await
        .map_err(|e| unavailable(e.to_string()))?;
    store::migrate(&mut c)
        .await
        .map_err(|e| unavailable(e.to_string()))?;
    Ok(c)
}

fn has(st: &ApiState, headers: &HeaderMap, function: &str) -> bool {
    identify(st, headers).is_some_and(|(u, r)| crate::rights::allowed(st, &u, r, function))
}

/// The user, if they have the right.
fn may(st: &ApiState, headers: &HeaderMap, function: &str) -> Result<String, Response> {
    let user = require(st, headers, Role::Operator)?;
    if has(st, headers, function) {
        Ok(user)
    } else {
        Err(Fail(StatusCode::FORBIDDEN, format!("no right for `{function}`")).into_response())
    }
}

/// The scope of who asks, when they may work on the recipes of this unit (`Operate`) or look
/// at them (`View`).
fn at_unit(st: &ApiState, headers: &HeaderMap, unit: &str, need: Access) -> Result<(), Response> {
    let has = Scope::asking(st, headers).object(unit);
    if has >= need {
        return Ok(());
    }
    Err(match has {
        Access::None => Fail(StatusCode::NOT_FOUND, "unknown recipe".into()),
        _ => Fail(StatusCode::FORBIDDEN, Scope::refusal(unit)),
    }
    .into_response())
}

/// The same for a recipe that exists.
async fn at_recipe(
    st: &ApiState,
    headers: &HeaderMap,
    c: &Client,
    id: i64,
    need: Access,
) -> Result<(), Response> {
    let unit = store::unit(c, id).await.map_err(Fail::into_response)?;
    at_unit(st, headers, &unit, need)
}

/// Approval by somebody who did not work on the version: the setting of this page, or a
/// second person as the minimum confirmation on the rights page.
fn other_person(st: &ApiState, setting: bool) -> bool {
    setting || st.rights.confirm(APPROVE) >= Confirm::Second
}

async fn audit(st: &ApiState, user: &str, action: &str, object: &str, details: serde_json::Value) {
    let e = AuditEvent::new(Category::Batch, action, user)
        .object(format!("recipe:{object}"))
        .details(details);
    st.audit.record(e).await;
}

async fn page(State(st): State<St>, headers: HeaderMap) -> Response {
    match require(&st, &headers, Role::Viewer) {
        Ok(_) => Html(include_str!("../web/recipes.html")).into_response(),
        Err(r) => r,
    }
}

async fn list(State(st): State<St>, headers: HeaderMap) -> Answer {
    require(&st, &headers, Role::Viewer)?;
    let c = connect(&st).await?;
    let mut slots = plc::slots(&st.live);
    let mut recipes = store::list(&c).await.map_err(Fail::into_response)?;
    let scope = Scope::asking(&st, &headers);
    slots.retain(|unit, _| scope.sees(unit));
    recipes.retain(|r| scope.sees(&r.unit));
    for r in &mut recipes {
        let place = r
            .slot
            .and_then(|n| slots.get(&r.unit).and_then(|s| s.get(&n)));
        if let (Some(d), Some(slot)) = (&r.approved_definition, place) {
            let (differ, known) = plc::summary(&plc::compare(&st.live, d, slot));
            r.plc = Some(json!({ "differ": differ, "known": known }));
        }
    }
    let units: Vec<_> = slots
        .iter()
        .map(|(unit, s)| {
            let places: Vec<_> = s
                .iter()
                .map(|(n, slot)| {
                    json!({ "slot": n, "parameters": slot.tags.len(), "empty": plc::empty(&st.live, slot) })
                })
                .collect();
            json!({ "unit": unit, "slots": places })
        })
        .collect();
    let setting = store::four_eyes(&c).await.map_err(Fail::into_response)?;
    let engineer = identify(&st, &headers).is_some_and(|x| x.1 >= Role::Engineer);
    Ok(Json(json!({
        "recipes": recipes,
        "units": units,
        "can": {
            "edit": has(&st, &headers, EDIT),
            "approve": has(&st, &headers, APPROVE),
            "download": st.live.simulation && has(&st, &headers, DOWNLOAD),
            "settings": engineer,
        },
        "simulation": st.live.simulation,
        "four_eyes": setting,
        "four_eyes_forced": st.rights.confirm(APPROVE) >= Confirm::Second,
    })))
}

async fn detail(State(st): State<St>, headers: HeaderMap, Path(id): Path<i64>) -> Answer {
    require(&st, &headers, Role::Viewer)?;
    let c = connect(&st).await?;
    at_recipe(&st, &headers, &c, id, Access::View).await?;
    let r = store::detail(&c, id).await.map_err(Fail::into_response)?;
    Ok(Json(json!(r)))
}

#[derive(Deserialize)]
struct NewRecipe {
    name: String,
    unit: String,
    #[serde(default)]
    slot: Option<i32>,
    #[serde(default)]
    definition: Definition,
}

impl NewRecipe {
    fn check(&mut self) -> Result<(), Fail> {
        self.name = self.name.trim().to_string();
        self.unit = self.unit.trim().to_string();
        for (what, s) in [("name", &self.name), ("unit", &self.unit)] {
            if s.is_empty() || s.len() > 120 {
                return Err(Fail::bad(format!("a {what} of 1-120 bytes is required")));
            }
        }
        if self.slot.is_some_and(|n| !(0..=9999).contains(&n)) {
            return Err(Fail::bad("the place in the PLC must be 0-9999"));
        }
        self.definition
            .check()
            .map_err(|e| Fail::bad(format!("{}: {e}", self.name)))
    }
    fn object(&self) -> String {
        format!("{}/{}", self.unit, self.name)
    }
}

async fn create(
    State(st): State<St>,
    headers: HeaderMap,
    Json(mut req): Json<NewRecipe>,
) -> Answer {
    let user = may(&st, &headers, EDIT)?;
    req.check().map_err(Fail::into_response)?;
    at_unit(&st, &headers, &req.unit, Access::Operate)?;
    let mut c = connect(&st).await?;
    let id = store::create(&mut c, &user, &req)
        .await
        .map_err(Fail::into_response)?;
    audit(
        &st,
        &user,
        "recipe_created",
        &req.object(),
        json!({ "slot": req.slot, "definition": req.definition }),
    )
    .await;
    Ok(Json(json!({ "id": id })))
}

#[derive(Deserialize)]
struct SaveReq {
    /// Number of the draft as it was opened; `None` starts a new draft.
    #[serde(default)]
    rev: Option<i32>,
    #[serde(flatten)]
    recipe: NewRecipe,
}

async fn save(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<i64>,
    Json(mut req): Json<SaveReq>,
) -> Answer {
    let user = may(&st, &headers, EDIT)?;
    req.recipe.check().map_err(Fail::into_response)?;
    let mut c = connect(&st).await?;
    at_recipe(&st, &headers, &c, id, Access::Operate).await?;
    at_unit(&st, &headers, &req.recipe.unit, Access::Operate)?;
    let (version, old) = store::save(&mut c, id, &user, req.rev, &req.recipe)
        .await
        .map_err(Fail::into_response)?;
    let e = AuditEvent::new(Category::Batch, "recipe_changed", &user)
        .object(format!("recipe:{}", req.recipe.object()))
        .change(Some(old), Some(json!(req.recipe.definition)))
        .details(json!({ "version": version, "slot": req.recipe.slot }));
    st.audit.record(e).await;
    Ok(Json(json!({ "ok": true, "version": version })))
}

/// A step in the life of a version.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Action {
    /// Draft to in review. Right `recipe.edit`, as for the next two.
    Submit,
    /// In review back to draft.
    Recall,
    /// Delete the draft.
    Discard,
    /// In review to approved; asks for the own password. Right `recipe.approve`, as below.
    Approve,
    /// In review back to draft, with a reason.
    Reject,
    /// Approved to withdrawn, with a reason: not to be used any more.
    Withdraw,
}

impl Action {
    fn right(self) -> &'static str {
        match self {
            Action::Submit | Action::Recall | Action::Discard => EDIT,
            Action::Approve | Action::Reject | Action::Withdraw => APPROVE,
        }
    }
    fn name(self) -> &'static str {
        match self {
            Action::Submit => "submitted",
            Action::Recall => "recalled",
            Action::Discard => "discarded",
            Action::Approve => "approved",
            Action::Reject => "rejected",
            Action::Withdraw => "withdrawn",
        }
    }
}

#[derive(Deserialize)]
struct StatusReq {
    action: Action,
    /// The version as the user saw it.
    version_id: i64,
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
    let user = may(&st, &headers, req.action.right())?;
    let comment = req.comment.trim();
    if comment.len() > 2000 {
        return Err(Fail::bad("the comment is too long").into_response());
    }
    if comment.is_empty() && matches!(req.action, Action::Reject | Action::Withdraw) {
        return Err(Fail::bad("a reason is required").into_response());
    }
    let mut c = connect(&st).await?;
    at_recipe(&st, &headers, &c, id, Access::Operate).await?;
    let result = async {
        if req.action == Action::Approve {
            let pw = req.password.as_deref().unwrap_or_default();
            if pw.is_empty() {
                return Err(Fail::bad("your password is required"));
            }
            crate::operate::signature(&st, &user, pw)
                .await
                .map_err(|(s, m)| Fail(s, m))?;
        }
        let other = other_person(&st, store::four_eyes(&c).await?);
        store::act(&mut c, id, &user, &req, comment, other).await
    }
    .await;
    let mut e = AuditEvent::new(
        Category::Batch,
        format!("recipe_{}", req.action.name()),
        &user,
    );
    if !comment.is_empty() {
        e = e.comment(comment);
    }
    match result {
        Ok(done) => {
            e = e
                .object(format!("recipe:{}", done.object))
                .details(json!({ "version": done.version, "id": id }));
            st.audit.record(e).await;
            Ok(Json(json!({ "ok": true, "gone": done.gone })))
        }
        Err(f) => {
            e = e.object(format!("recipe:{id}")).failed(&f.1);
            st.audit.record(e).await;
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
    let c = connect(&st).await?;
    let old = store::set_four_eyes(&c, &user, req.four_eyes)
        .await
        .map_err(Fail::into_response)?;
    let e = AuditEvent::new(Category::Security, "recipe_setting", &user)
        .object("recipe:four_eyes")
        .change(Some(json!(old)), Some(json!(req.four_eyes)));
    st.audit.record(e).await;
    Ok(Json(json!({ "ok": true })))
}

// ---------- PLC ----------

#[derive(Deserialize)]
struct VersionQuery {
    version_id: i64,
}

async fn in_plc(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<i64>,
    Query(q): Query<VersionQuery>,
) -> Answer {
    require(&st, &headers, Role::Viewer)?;
    let c = connect(&st).await?;
    at_recipe(&st, &headers, &c, id, Access::View).await?;
    let v = store::version(&c, id, q.version_id)
        .await
        .map_err(Fail::into_response)?;
    let slots = plc::slots(&st.live);
    let slot = v.slot.and_then(|n| slots.get(&v.unit)?.get(&n));
    Ok(Json(json!({
        "found": slot.is_some(),
        "rows": slot.map(|s| plc::compare(&st.live, &v.definition, s)).unwrap_or_default(),
    })))
}

#[derive(Deserialize)]
struct DownloadReq {
    version_id: i64,
    reason: String,
}

/// Makes the change set; the user looks at the preview there and executes it.
async fn download(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<i64>,
    Json(req): Json<DownloadReq>,
) -> Response {
    match proposal(&st, &headers, id, &req).await {
        Ok((reason, changes)) => crate::parameter_sets::propose(st, headers, reason, changes).await,
        Err(r) => r,
    }
}

async fn proposal(
    st: &ApiState,
    headers: &HeaderMap,
    id: i64,
    req: &DownloadReq,
) -> Result<(String, Vec<(String, String)>), Response> {
    may(st, headers, DOWNLOAD)?;
    // Also when somebody made the attributes writable for a real PLC.
    if !st.live.simulation {
        return Err(Fail(
            StatusCode::FORBIDDEN,
            "a recipe goes to the PLC in a simulation environment only".into(),
        )
        .into_response());
    }
    if req.reason.trim().is_empty() {
        return Err(Fail::bad("a reason is required").into_response());
    }
    let c = connect(st).await?;
    at_recipe(st, headers, &c, id, Access::Operate).await?;
    let v = store::version(&c, id, req.version_id)
        .await
        .map_err(Fail::into_response)?;
    if v.status != "approved" {
        return Err(Fail::conflict("only an approved version goes to the PLC").into_response());
    }
    let slots = plc::slots(&st.live);
    let slot = v
        .slot
        .and_then(|n| slots.get(&v.unit)?.get(&n))
        .ok_or_else(|| Fail::bad("this recipe has no place in the PLC").into_response())?;
    let changes = plc::to_write(&plc::compare(&st.live, &v.definition, slot))
        .map_err(|e| Fail::conflict(e).into_response())?;
    if changes.is_empty() {
        return Err(Fail::conflict("the PLC already has these values").into_response());
    }
    let reason = format!("{}/{} {}: {}", v.unit, v.name, v.version, req.reason.trim());
    Ok((reason, changes))
}

#[derive(Deserialize)]
struct FromPlc {
    unit: String,
    slots: Vec<i32>,
}

async fn from_plc(State(st): State<St>, headers: HeaderMap, Json(req): Json<FromPlc>) -> Answer {
    let user = may(&st, &headers, EDIT)?;
    let slots = plc::slots(&st.live);
    let mut recipes = Vec::new();
    for n in &req.slots {
        let slot = slots
            .get(&req.unit)
            .and_then(|s| s.get(n))
            .ok_or_else(|| Fail::bad(format!("{} has no recipe {n}", req.unit)).into_response())?;
        let parameters =
            plc::read(&st.live, slot).map_err(|e| Fail::conflict(e).into_response())?;
        recipes.push(NewRecipe {
            name: format!("Recipe {n:02}"),
            unit: req.unit.clone(),
            slot: Some(*n),
            definition: Definition {
                parameters,
                ..Default::default()
            },
        });
    }
    take_in(&st, &headers, &user, recipes, "plc").await
}

// ---------- file ----------

#[derive(Serialize, Deserialize)]
struct File {
    format: String,
    recipes: Vec<FileRecipe>,
}

#[derive(Serialize, Deserialize)]
struct FileRecipe {
    name: String,
    unit: String,
    #[serde(default)]
    slot: Option<i32>,
    /// Where it came from. An import always starts a draft.
    #[serde(default)]
    version: Option<String>,
    definition: Definition,
}

#[derive(Deserialize)]
struct ExportQuery {
    #[serde(default)]
    ids: String,
}

/// The approved version of each recipe, or the latest when none is approved.
async fn export(
    State(st): State<St>,
    headers: HeaderMap,
    Query(q): Query<ExportQuery>,
) -> Result<Response, Response> {
    require(&st, &headers, Role::Viewer)?;
    let ids: Vec<i64> = q
        .ids
        .split(',')
        .filter_map(|s| s.trim().parse().ok())
        .collect();
    let c = connect(&st).await?;
    let scope = Scope::asking(&st, &headers);
    let mut recipes = store::export(&c, &ids).await.map_err(Fail::into_response)?;
    recipes.retain(|r| scope.sees(&r.unit));
    let file = File {
        format: FORMAT.into(),
        recipes,
    };
    Ok((
        [(
            header::CONTENT_DISPOSITION,
            "attachment; filename=\"recipes.json\"",
        )],
        Json(file),
    )
        .into_response())
}

async fn import(State(st): State<St>, headers: HeaderMap, Json(file): Json<File>) -> Answer {
    let user = may(&st, &headers, EDIT)?;
    if file.format != FORMAT {
        return Err(Fail::bad("this is not a file with recipes").into_response());
    }
    let recipes = file
        .recipes
        .into_iter()
        .map(|r| NewRecipe {
            name: r.name,
            unit: r.unit,
            slot: r.slot,
            definition: r.definition,
        })
        .collect();
    take_in(&st, &headers, &user, recipes, "file").await
}

/// Store recipes from elsewhere as drafts, all or none.
async fn take_in(
    st: &ApiState,
    headers: &HeaderMap,
    user: &str,
    mut recipes: Vec<NewRecipe>,
    via: &str,
) -> Answer {
    if recipes.is_empty() || recipes.len() > 2000 {
        return Err(Fail::bad("1-2000 recipes at a time").into_response());
    }
    for r in &mut recipes {
        r.check().map_err(Fail::into_response)?;
        at_unit(st, headers, &r.unit, Access::Operate)?;
    }
    let mut c = connect(st).await?;
    let done = store::take_in(&mut c, user, &recipes, via)
        .await
        .map_err(Fail::into_response)?;
    for (i, what) in done.iter().enumerate() {
        if *what == store::Taken::New || *what == store::Taken::Changed {
            audit(
                st,
                user,
                "recipe_imported",
                &recipes[i].object(),
                json!({ "via": via, "definition": recipes[i].definition }),
            )
            .await;
        }
    }
    let count = |w| done.iter().filter(|d| **d == w).count();
    let busy: Vec<_> = done
        .iter()
        .zip(&recipes)
        .filter(|(d, _)| **d == store::Taken::Busy)
        .map(|(_, r)| r.object())
        .collect();
    Ok(Json(json!({
        "new": count(store::Taken::New),
        "changed": count(store::Taken::Changed),
        "same": count(store::Taken::Same),
        "busy": busy,
    })))
}

#[cfg(test)]
mod tests;
