//! The central I/O list: every PLC address once, under a tag name that attributes link to
//! (see `skipper_model::io`).
//!
//! | Route                       | What                                                    |
//! |-----------------------------|---------------------------------------------------------|
//! | `GET /io`                   | The screen; `?embed=1` without header, `?object=X` opens the attributes of X |
//! | `GET /io-grid.js`           | Spreadsheet table of that screen                        |
//! | `GET /io-picker.js`         | Tag picker for address fields on other screens          |
//! | `GET /api/eng/io`           | The list, and the I/O of every attribute of every object |
//! | `GET /api/eng/io/search`    | Tags matching a few words                               |
//! | `POST /api/eng/io/lookup`   | The tags with the given names                           |
//! | `POST /api/eng/io/import`   | STEP 7, CSV or Excel files -> tags; saves nothing       |
//! | `POST /api/eng/io/save`     | Save tags and links (`dry_run`: only check); audited    |
//!
//! Everything needs the `engineer` role and a configuration database.

use crate::api::{require, ApiState};
use crate::auth::Role;
use crate::eng::{engineer, fail, BODY_LIMIT};
use crate::io_import;
use axum::extract::{DefaultBodyLimit, Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{json, Value};
use skipper_audit::{AuditEvent, Category};
use skipper_config::io::{IoChanges, IoSaved, Rename};
use skipper_config::{Changes, ConfigError, Kind};
use skipper_model::deploy::Model;
use skipper_model::io::{link_pattern, wanted};
use skipper_model::resolve::{resolve_instance, ModelError, Resolver};
use skipper_model::{IoPoint, ResolvedTag};
use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

type St = Arc<ApiState>;

/// Most tags in one search result.
const MAX_SEARCH: i64 = 200;
/// Up to this many changed tags each get their own line in the audit trail; a bigger
/// import is recorded in blocks, with every old and new value in the details.
const AUDIT_EACH: usize = 1000;
const AUDIT_BLOCK: usize = 500;

pub fn routes() -> Router<St> {
    Router::new()
        .route("/io", get(page))
        .route("/io-grid.js", get(grid_js))
        .route("/io-picker.js", get(picker_js))
        .route("/api/eng/io", get(overview))
        .route("/api/eng/io/search", get(search))
        .route("/api/eng/io/lookup", post(lookup))
        .route("/api/eng/io/import", post(import))
        .route("/api/eng/io/save", post(save))
        .layer(DefaultBodyLimit::max(BODY_LIMIT))
}

async fn page(State(st): State<St>, headers: HeaderMap) -> Response {
    if let Err(r) = require(&st, &headers, Role::Engineer) {
        return r;
    }
    Html(include_str!("../web/io.html")).into_response()
}

fn script(st: &ApiState, headers: &HeaderMap, code: &'static str) -> Response {
    if let Err(r) = require(st, headers, Role::Engineer) {
        return r;
    }
    (
        [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
        code,
    )
        .into_response()
}

async fn grid_js(State(st): State<St>, headers: HeaderMap) -> Response {
    script(&st, &headers, include_str!("../web/io-grid.js"))
}

async fn picker_js(State(st): State<St>, headers: HeaderMap) -> Response {
    script(&st, &headers, include_str!("../web/io-picker.js"))
}

/// Address without its data type, always in English notation, to compare addresses.
fn canonical(a: &skipper_s7::S7Address) -> String {
    let s = a.to_string();
    s.split(':').next().unwrap_or_default().to_string()
}

/// The list and all attributes, as arrays: there can be hundreds of thousands of lines.
fn overview_json(model: &Model, points: &[IoPoint]) -> Result<Value, ModelError> {
    let r = Resolver::new(&model.templates, &model.instances)?;
    let mut missing: HashMap<(usize, String), String> = HashMap::new();
    for w in wanted(&model.templates, &model.instances)? {
        missing.insert((w.instance, w.attribute), w.tag);
    }
    let mut attributes = Vec::new();
    for (n, i) in model.instances.iter().enumerate() {
        for t in resolve_instance(&r, i)? {
            let own = i.overrides.get(&t.attribute).and_then(|o| o.io.as_deref());
            let wanted = missing.remove(&(n, t.attribute.clone()));
            let state = match (&t, &wanted) {
                (
                    ResolvedTag {
                        io_tag: Some(_), ..
                    },
                    _,
                ) => "linked",
                (_, Some(_)) => "missing",
                (
                    ResolvedTag {
                        address: Some(_), ..
                    },
                    _,
                ) => "direct",
                // Disconnected on purpose, on this object.
                _ if own.is_some_and(|o| o.trim().is_empty()) => "off",
                _ => "none",
            };
            attributes.push(json!([
                t.instance,
                t.attribute,
                t.data_type.to_string(),
                state,
                t.io_tag.or(wanted).unwrap_or_default(),
                t.address.as_ref().and(t.device),
                t.address.as_ref().map(canonical),
                i.template,
                t.description,
                own.is_some(),
                own.is_some_and(|o| link_pattern(o).is_none()),
            ]));
        }
    }
    let points: Vec<Value> = points
        .iter()
        .map(|p| {
            json!([
                p.name,
                p.device,
                p.address,
                p.data_type.to_string(),
                p.description,
                p.parsed().as_ref().map(canonical).unwrap_or_default(),
            ])
        })
        .collect();
    let devices: Vec<&str> = model.devices.iter().map(|d| d.name.as_str()).collect();
    Ok(json!({ "devices": devices, "points": points, "attributes": attributes }))
}

async fn overview(State(st): State<St>, headers: HeaderMap) -> Response {
    let (_, store) = match engineer(&st, &headers) {
        Ok(x) => x,
        Err(r) => return r,
    };
    let model = match store.configured().await {
        Ok(m) => m,
        Err(e) => return fail(e),
    };
    let points = match store.io_points().await {
        Ok(p) => p,
        Err(e) => return fail(e),
    };
    match overview_json(&model, &points) {
        Ok(v) => Json(v).into_response(),
        Err(e) => fail(ConfigError::Invalid(vec![e])),
    }
}

/// As the screens use it: the data type spelled as in STEP 7.
fn show(p: &IoPoint) -> Value {
    json!({
        "name": p.name, "device": p.device, "address": p.address,
        "type": p.data_type.to_string(), "description": p.description,
    })
}

#[derive(Deserialize)]
struct SearchQ {
    #[serde(default)]
    q: String,
    limit: Option<i64>,
}

async fn search(State(st): State<St>, headers: HeaderMap, Query(q): Query<SearchQ>) -> Response {
    let (_, store) = match engineer(&st, &headers) {
        Ok(x) => x,
        Err(r) => return r,
    };
    let limit = q.limit.unwrap_or(50).clamp(1, MAX_SEARCH);
    match store.io_search(&q.q, limit).await {
        Ok(l) => Json(l.iter().map(show).collect::<Vec<_>>()).into_response(),
        Err(e) => fail(e),
    }
}

#[derive(Deserialize)]
struct LookupReq {
    names: Vec<String>,
}

async fn lookup(State(st): State<St>, headers: HeaderMap, Json(q): Json<LookupReq>) -> Response {
    let (_, store) = match engineer(&st, &headers) {
        Ok(x) => x,
        Err(r) => return r,
    };
    match store.io_lookup(&q.names).await {
        Ok(l) => Json(l.iter().map(show).collect::<Vec<_>>()).into_response(),
        Err(e) => fail(e),
    }
}

fn bad(msg: impl Into<String>) -> Response {
    (
        StatusCode::BAD_REQUEST,
        Json(json!({ "errors": [msg.into()] })),
    )
        .into_response()
}

#[derive(Deserialize)]
struct ImportReq {
    files: Vec<File>,
    #[serde(default)]
    options: io_import::Options,
}

#[derive(Deserialize)]
struct File {
    name: String,
    /// Content, base64 encoded.
    data: String,
}

async fn import(State(st): State<St>, headers: HeaderMap, Json(req): Json<ImportReq>) -> Response {
    use base64::Engine;
    if let Err(r) = engineer(&st, &headers) {
        return r;
    }
    let mut files = Vec::with_capacity(req.files.len());
    for f in req.files {
        match base64::engine::general_purpose::STANDARD.decode(f.data.trim()) {
            Ok(b) => files.push((f.name, b)),
            Err(e) => return bad(format!("{}: {e}", f.name)),
        }
    }
    // A STEP 7 source of tens of megabytes takes seconds: keep that off the async threads.
    let parsed = tokio::task::spawn_blocking(move || io_import::parse(&files, &req.options)).await;
    match parsed {
        Ok(p) => Json(json!({
            "points": p.points.iter().map(show).collect::<Vec<_>>(),
            "dbs": p.dbs, "operands": p.operands,
            "problems": p.problems, "problem_count": p.problem_count,
        }))
        .into_response(),
        Err(e) => bad(e.to_string()),
    }
}

/// A line of the list as the screen sends it, with the data type in STEP 7 spelling.
#[derive(Deserialize)]
struct PointReq {
    name: String,
    device: String,
    address: String,
    #[serde(rename = "type")]
    data_type: String,
    #[serde(default)]
    description: String,
}

/// The I/O of one attribute of one object.
#[derive(Deserialize)]
struct LinkReq {
    object: String,
    attribute: String,
    /// `@TAG`, an address, empty = disconnected, or `null` = as on the template.
    io: Option<String>,
}

#[derive(Deserialize)]
struct SaveReq {
    #[serde(default)]
    upsert: Vec<PointReq>,
    #[serde(default)]
    delete: Vec<String>,
    #[serde(default)]
    rename: Vec<Rename>,
    #[serde(default)]
    links: Vec<LinkReq>,
    #[serde(default)]
    comment: Option<String>,
    #[serde(default)]
    dry_run: bool,
}

/// Set the `io` of attributes in a copy of the objects that have them.
fn relink(model: Model, links: Vec<LinkReq>) -> Result<Changes, String> {
    let mut by_object: BTreeMap<String, Vec<LinkReq>> = BTreeMap::new();
    for l in links {
        by_object.entry(l.object.clone()).or_default().push(l);
    }
    let mut out = Changes::default();
    for mut i in model.instances {
        let Some(links) = by_object.remove(&i.name) else {
            continue;
        };
        for l in links {
            let o = i.overrides.entry(l.attribute.clone()).or_default();
            o.io = l.io;
            if *o == Default::default() {
                i.overrides.remove(&l.attribute);
            }
        }
        out.instances.push(i);
    }
    match by_object.keys().next() {
        Some(o) => Err(format!("object `{o}` does not exist")),
        None => Ok(out),
    }
}

async fn save(State(st): State<St>, headers: HeaderMap, Json(req): Json<SaveReq>) -> Response {
    let (user, store) = match engineer(&st, &headers) {
        Ok(x) => x,
        Err(r) => return r,
    };
    let mut errors = Vec::new();
    let mut upsert = Vec::with_capacity(req.upsert.len());
    for p in req.upsert {
        match p.data_type.parse() {
            Ok(data_type) => upsert.push(IoPoint {
                name: p.name,
                device: p.device,
                address: p.address,
                data_type,
                description: p.description,
            }),
            Err(e) => errors.push(format!("I/O tag `{}`: {e}", p.name)),
        }
    }
    if !errors.is_empty() {
        return (
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(json!({ "errors": errors })),
        )
            .into_response();
    }
    let mut changes = if req.links.is_empty() {
        Changes::default()
    } else {
        let model = match store.configured().await {
            Ok(m) => m,
            Err(e) => return fail(e),
        };
        match relink(model, req.links) {
            Ok(c) => c,
            Err(e) => return bad(e),
        }
    };
    changes.io = IoChanges {
        upsert,
        delete: req.delete,
        rename: req.rename,
    };
    let renamed = changes.io.rename.len();
    let comment = req.comment.as_deref().filter(|c| !c.trim().is_empty());
    match store
        .save_with_io(&changes, &user, comment, req.dry_run)
        .await
    {
        Ok((saved, io)) => {
            if !req.dry_run {
                audit_saved(&st, &io, &user, comment).await;
                crate::eng::audit_saved(&st, &saved, &user, comment).await;
            }
            let objects = saved.iter().filter(|s| s.kind == Kind::Instance).count();
            // A renamed tag is in the list twice: the old name goes, the new one comes.
            let tags = io.len().saturating_sub(renamed);
            Json(json!({ "tags": tags, "objects": objects })).into_response()
        }
        Err(e) => {
            if !req.dry_run && !matches!(e, ConfigError::Invalid(_)) {
                st.audit
                    .record(AuditEvent::new(Category::Engineering, "save", &user).failed(&e))
                    .await;
            }
            fail(e)
        }
    }
}

/// Record what changed in the I/O list.
pub async fn audit_saved(st: &ApiState, saved: &[IoSaved], user: &str, comment: Option<&str>) {
    let line = |p: &IoPoint| {
        format!(
            "{} {}:{} {}",
            p.device, p.address, p.data_type, p.description
        )
        .trim_end()
        .to_string()
    };
    let mut events = Vec::new();
    if saved.len() <= AUDIT_EACH {
        for s in saved {
            let action = if s.new.is_none() { "delete" } else { "save" };
            events.push(
                AuditEvent::new(Category::Engineering, action, user)
                    .object(s.name.clone())
                    .attribute("io")
                    .change(
                        s.old.as_ref().map(|p| json!(line(p))),
                        s.new.as_ref().map(|p| json!(line(p))),
                    ),
            );
        }
    } else {
        for block in saved.chunks(AUDIT_BLOCK) {
            let tags: Vec<Value> = block
                .iter()
                .map(|s| json!([s.name, s.old.as_ref().map(line), s.new.as_ref().map(line)]))
                .collect();
            events.push(
                AuditEvent::new(Category::Engineering, "save", user)
                    .object(format!(
                        "{} ... {}",
                        block[0].name,
                        block[block.len() - 1].name
                    ))
                    .attribute("io")
                    .details(json!({ "count": block.len(), "tags": tags })),
            );
        }
    }
    if let Some(c) = comment {
        events = events.into_iter().map(|e| e.comment(c)).collect();
    }
    st.audit.record_many(events).await;
}

#[cfg(test)]
mod tests {
    use super::*;
    use skipper_core::DataType;
    use skipper_model::{Attribute, EquipmentLevel, Instance, Template};

    fn model() -> Model {
        let bool = |n: &str| Attribute::new(n, DataType::Bool);
        let mut i = Instance::new("YV1", "Valve").on_device("PLC1");
        i.overrides.insert(
            "Off".into(),
            skipper_model::AttributeOverride {
                io: Some(String::new()),
                ..Default::default()
            },
        );
        i.io_links.insert(
            "Open".into(),
            skipper_model::IoLink {
                tag: "YV1.Open".into(),
                device: "PLC2".into(),
                address: "A1.0:BOOL".into(),
            },
        );
        Model {
            templates: vec![Template::new("Valve", EquipmentLevel::ControlModule)
                .attr(bool("Open").io("@{name}.Open"))
                .attr(bool("Closed").io("@{name}.Closed"))
                .attr(bool("Direct").io("DB1.DBX0.0"))
                .attr(bool("Off").io("DB1.DBX0.1"))
                .attr(bool("Local"))],
            instances: vec![i],
            devices: vec![],
        }
    }

    #[test]
    fn states_of_attributes() {
        let v = overview_json(&model(), &[]).unwrap_or_else(|e| panic!("{e}"));
        let rows: Vec<String> = v["attributes"]
            .as_array()
            .map(|a| {
                a.iter()
                    .map(|r| format!("{} {} {} {} {}", r[1], r[3], r[4], r[5], r[6]))
                    .collect()
            })
            .unwrap_or_default();
        assert_eq!(
            rows,
            [
                r#""Open" "linked" "YV1.Open" "PLC2" "QX1.0""#,
                r#""Closed" "missing" "YV1.Closed" null null"#,
                r#""Direct" "direct" "" "PLC1" "DB1.DBX0.0""#,
                r#""Off" "off" "" null null"#,
                r#""Local" "none" "" null null"#,
            ]
        );
    }

    #[test]
    fn relink_sets_and_clears_overrides() {
        let link = |a: &str, io: Option<&str>| LinkReq {
            object: "YV1".into(),
            attribute: a.into(),
            io: io.map(str::to_string),
        };
        let c = relink(model(), vec![link("Off", None), link("Local", Some("@X"))])
            .unwrap_or_else(|e| panic!("{e}"));
        let o = &c.instances[0].overrides;
        assert_eq!(o.len(), 1, "back to the template leaves nothing behind");
        assert_eq!(o["Local"].io.as_deref(), Some("@X"));
        let mut other = link("Off", None);
        other.object = "Nope".into();
        assert!(relink(model(), vec![other]).is_err());
    }
}
