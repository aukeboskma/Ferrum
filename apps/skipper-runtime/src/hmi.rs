//! Graphic process displays: layered screens, symbols and faceplates.
//!
//! Four kinds of HMI documents live in the configuration database, each with its
//! own SemVer history:
//!
//! * `display`   – a process screen: layers (P&ID, tanks/lines/machines, values, …)
//!   and freely placed elements bound to objects and attributes;
//! * `symbol`    – a reusable graphic (valve, tank, pump, …) built from shapes, with
//!   state rules on attributes of the object it is bound to;
//! * `faceplate` – the operating window of an object: values, Hand/Auto, open/close,
//!   phase commands (start, stop, pause, …), all configured per template;
//! * `layout`    – fixed areas around the displays, see [`crate::hmi_layout`].
//!
//! Saving creates a new version; the step is computed like for engineering objects
//! (an element, layer or control removed = MAJOR, added = MINOR, otherwise PATCH).
//! Operators only see *released* versions, so an engineer can keep working on a
//! screen without disturbing the control room. Save and release are audited.
//!
//! The documents are JSON; the server checks the structure that the screens rely
//! on (unique ids, elements on an existing layer, known element types, size
//! limits) and leaves the rest to the editor, so details (for example how a valve
//! menu works) can grow without a schema migration.
//!
//! | Route                     | Role     | What                                          |
//! |---------------------------|----------|-----------------------------------------------|
//! | `GET /hmi`                | viewer   | Process display viewer                        |
//! | `GET /hmi/nav.js`         | viewer   | Viewer navigation: area tabs, history, popups |
//! | `GET /hmi/edit`           | engineer | Display, symbol and faceplate editor          |
//! | `GET /hmi/edit-assist.js` | engineer | Editor guides while dragging, automatic draft |
//! | `GET /hmi/edit-period.js` | engineer | Editor fields of time picker, history, web    |
//! | `GET /hmi/edit-script.js` | engineer | Editor script fields with live check          |
//! | `GET /hmi/edit-shell.js`  | engineer | Editor workbench: menus, toolbars, panels     |
//! | `GET /hmi/edit-test.js`   | engineer | Editor test values (draw without a PLC)       |
//! | `GET /hmi/expr.js`        | viewer   | Formulas in displays (conditions, values)     |
//! | `GET /hmi/script.js`      | viewer   | Display scripts: on click, on open and close  |
//! | `GET /hmi/render.js`      | viewer   | Shared drawing code of viewer and editor      |
//! | `GET /hmi/faceplates-cm.js` | viewer | Read-only faceplates of control modules       |
//! | `GET /hmi/cip.js`    | viewer    | CIP circuits in the faceplate of a unit         |
//! | `GET /hmi/unit.js`   | viewer    | Faceplate of production units and its controls   |
//! | `GET /hmi/tagnames.js`    | viewer   | Viewer button that shows tag names            |
//! | `GET /hmi/symbols.js`     | viewer   | Symbol library (valves, pumps, tanks, ...)    |
//! | `GET /hmi/period.js`      | viewer   | Time picker and alarm history for a display   |
//! | `GET /hmi/pipes.js`       | viewer   | Interrupted pipes at crossings      |
//! | `GET /hmi/web.js`         | viewer   | Web page element in a display                 |
//! | `GET /hmi/symbols-pm.js`  | viewer   | Symbols in block style              |
//! | `GET /api/hmi/list`       | viewer   | Documents with released (and latest) version  |
//! | `GET /api/hmi/doc`        | viewer   | One document; drafts only for engineers       |
//! | `GET /api/hmi/library`    | viewer   | All released symbols and faceplates           |
//! | `GET /api/hmi/history`    | engineer | All versions of one document                  |
//! | `POST /api/hmi/save`      | engineer | Save a new version; audited                   |
//! | `POST /api/hmi/release`   | engineer | Release a version to operators; audited       |
//!
//! `list`, `doc` and `library` take `?package=` for whoever tests one ([`crate::packages`]).
//!
//! The tables have their own entry (`hmi`) in `skipper_schema`.

use crate::api::{require, ApiState};
use crate::auth::Role;
use crate::roles::Scope;
use axum::extract::{Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use semver::Version;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use skipper_audit::{AuditEvent, Category};
use std::collections::BTreeSet;
use std::sync::Arc;
use tokio_postgres::{Client, GenericClient};
use tracing::info;

type St = Arc<ApiState>;

/// Largest document accepted (a display with an embedded P&ID image fits easily).
pub const MAX_DOC_BYTES: usize = 8 * 1024 * 1024;
/// Most elements on one display.
pub const MAX_ELEMENTS: usize = 20_000;

const MIGRATIONS: &[(i32, &str)] = &[
    (
        1,
        r#"
    CREATE TABLE hmi_doc (
        kind      text NOT NULL CHECK (kind IN ('display', 'symbol', 'faceplate')),
        name      text NOT NULL,
        major     integer NOT NULL,
        minor     integer NOT NULL,
        patch     integer NOT NULL,
        doc       jsonb NOT NULL,
        comment   text,
        saved_by  text NOT NULL,
        saved_at  timestamptz NOT NULL DEFAULT now(),
        PRIMARY KEY (kind, name, major, minor, patch)
    );
    COMMENT ON TABLE hmi_doc IS 'Every saved version of a process display, symbol or faceplate';
    CREATE TABLE hmi_release (
        kind        text NOT NULL,
        name        text NOT NULL,
        version     text NOT NULL,
        released_by text NOT NULL,
        released_at timestamptz NOT NULL DEFAULT now(),
        PRIMARY KEY (kind, name)
    );
    COMMENT ON TABLE hmi_release IS 'Version of each HMI document that operators see';
    "#,
    ),
    (2, crate::hmi_manage::SCHEMA),
    (3, crate::hmi_layout::SCHEMA),
    (4, crate::packages::SCHEMA),
    (5, crate::notices::SCHEMA),
];

pub async fn migrate(client: &mut Client) -> Result<(), tokio_postgres::Error> {
    let tx = client.transaction().await?;
    tx.execute("SELECT pg_advisory_xact_lock(7_202_614)", &[])
        .await?;
    tx.batch_execute(
        "CREATE TABLE IF NOT EXISTS skipper_schema (
            component  text NOT NULL,
            version    integer NOT NULL,
            applied_at timestamptz NOT NULL DEFAULT now(),
            PRIMARY KEY (component, version)
        )",
    )
    .await?;
    let current: i32 = tx
        .query_one(
            "SELECT coalesce(max(version), 0) FROM skipper_schema WHERE component = 'hmi'",
            &[],
        )
        .await?
        .get(0);
    for (version, sql) in MIGRATIONS.iter().filter(|(v, _)| *v > current) {
        info!(version, "applying hmi migration");
        tx.batch_execute(sql).await?;
        tx.execute(
            "INSERT INTO skipper_schema (component, version) VALUES ('hmi', $1)",
            &[version],
        )
        .await?;
    }
    tx.commit().await
}

/// Kind of HMI document.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DocKind {
    Display,
    Symbol,
    Faceplate,
    Layout,
}

impl DocKind {
    pub fn as_str(self) -> &'static str {
        match self {
            DocKind::Display => "display",
            DocKind::Symbol => "symbol",
            DocKind::Faceplate => "faceplate",
            DocKind::Layout => "layout",
        }
    }
}

/// Element types a display (or symbol) may contain.
const ELEMENT_TYPES: &[&str] = &[
    "rect",
    "ellipse",
    "line",
    "text",
    "image",
    "symbol",
    "value",
    "bar",
    "button",
    "menu",
    "card",
    "trend",
    "alarm_areas",
    "alarm_history",
    "alarm_line",
    "alarm_list",
    "system_engines",
    "system_nodes",
    "time_range",
    "web",
];
/// Element types allowed inside a symbol.
const SYMBOL_SHAPES: &[&str] = &["rect", "ellipse", "line", "text"];
/// Control types a faceplate section may contain.
const CONTROL_TYPES: &[&str] = &[
    "value",
    "state",
    "batchtable",
    "buttons",
    "setpoint",
    "phase",
    "phaselist",
    "interlocks",
    "notes",
    "parameters",
    "routes",
    "synoptic",
    "unitboard",
    "alarms",
    "trend",
    "text",
];

/// Check a name: what operators see in lists and what links refer to.
pub fn check_name(name: &str) -> Result<(), String> {
    let ok = !name.is_empty()
        && name.len() <= 80
        && name
            .chars()
            .all(|c| c.is_alphanumeric() || " _-.+()&/".contains(c))
        && !name.starts_with(' ')
        && !name.ends_with(' ');
    if ok {
        Ok(())
    } else {
        Err(format!(
            "naam '{name}' ongeldig: 1–80 tekens, letters, cijfers, spatie en _-.+()&/"
        ))
    }
}

fn str_of<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v.get(key).and_then(Value::as_str)
}

fn array<'a>(doc: &'a Value, key: &str, errs: &mut Vec<String>) -> &'a [Value] {
    match doc.get(key) {
        Some(Value::Array(a)) => a,
        None => &[],
        Some(_) => {
            errs.push(format!("'{key}' moet een lijst zijn"));
            &[]
        }
    }
}

/// Check a list of elements (display elements or symbol shapes).
/// Parameter types of a symbol and names that are placeholders of their own.
const PARAM_TYPES: &[&str] = &["attr", "tag", "text", "number", "color"];
const PARAM_RESERVED: &[&str] = &[
    "object",
    "description",
    "value",
    "unit",
    "letters",
    "number",
    "label",
    "tag",
    "count",
];

/// `params` of a symbol: unique names (letters, digits, `_`), known types.
fn check_params(doc: &Value, errs: &mut Vec<String>) {
    let Some(ps) = doc.get("params") else { return };
    let Some(ps) = ps.as_array() else {
        errs.push("'params' moet een lijst zijn".into());
        return;
    };
    let mut seen = BTreeSet::new();
    for p in ps {
        let name = str_of(p, "name").unwrap_or("");
        let ok = name
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
            && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
        if !ok || PARAM_RESERVED.contains(&name) {
            errs.push(format!("parameter '{name}': ongeldige naam"));
        } else if !seen.insert(name) {
            errs.push(format!("parameter '{name}' komt meer dan eens voor"));
        }
        if let Some(t) = str_of(p, "type") {
            if !PARAM_TYPES.contains(&t) {
                errs.push(format!("parameter '{name}': onbekend type '{t}'"));
            }
        }
    }
}

/// Animation types an element may carry (see `animate` in web/hmi-render.js).
const ANIM_TYPES: &[&str] = &[
    "color", "gradient", "blink", "fillpct", "move", "rotate", "tooltip", "enable",
];

fn check_elements(
    list: &[Value],
    allowed: &[&str],
    layers: Option<&BTreeSet<&str>>,
    ids: &mut BTreeSet<String>,
    errs: &mut Vec<String>,
) {
    for (i, e) in list.iter().enumerate() {
        let Some(id) = str_of(e, "id").filter(|s| !s.is_empty()) else {
            errs.push(format!("element {} heeft geen id", i + 1));
            continue;
        };
        if !ids.insert(id.to_string()) {
            errs.push(format!("id '{id}' komt meer dan eens voor"));
        }
        match str_of(e, "type") {
            Some(t) if allowed.contains(&t) => {}
            Some(t) => errs.push(format!("element '{id}': onbekend type '{t}'")),
            None => errs.push(format!("element '{id}' heeft geen type")),
        }
        if let Some(layers) = layers {
            match str_of(e, "layer") {
                Some(l) if layers.contains(l) => {}
                Some(l) => errs.push(format!("element '{id}' staat op onbekende laag '{l}'")),
                None => errs.push(format!("element '{id}' staat op geen laag")),
            }
        }
        for k in ["x", "y", "w", "h"] {
            if let Some(v) = e.get(k) {
                if !v.as_f64().is_some_and(f64::is_finite) {
                    errs.push(format!("element '{id}': '{k}' moet een getal zijn"));
                }
            }
        }
        if let Some(anim) = e.get("anim") {
            match anim.as_array() {
                Some(list) => {
                    for a in list {
                        match str_of(a, "type") {
                            Some(t) if ANIM_TYPES.contains(&t) => {}
                            Some(t) => {
                                errs.push(format!("element '{id}': onbekende animatie '{t}'"))
                            }
                            None => errs.push(format!("element '{id}': animatie zonder type")),
                        }
                    }
                }
                None => errs.push(format!("element '{id}': 'anim' moet een lijst zijn")),
            }
        }
        if let Some(href) = str_of(e, "href") {
            // Only embedded raster or SVG images: an <image> never runs scripts,
            // and nothing is fetched from elsewhere.
            let ok = [
                "data:image/png;base64,",
                "data:image/jpeg;base64,",
                "data:image/svg+xml;base64,",
            ]
            .iter()
            .any(|p| href.starts_with(p));
            if !ok {
                errs.push(format!(
                    "element '{id}': afbeelding moet een ingesloten PNG, JPEG of SVG zijn"
                ));
            }
        }
        if str_of(e, "type") == Some("menu") {
            crate::hmi_menu::check(id, e, errs);
        }
        if str_of(e, "type") == Some("web") {
            if let Err(why) = crate::hmi_web::check_url(str_of(e, "url").unwrap_or("")) {
                errs.push(format!("element '{id}': webpagina: {why}"));
            }
        }
    }
}

/// Check the structure of a document. Returns all problems found.
pub fn validate(kind: DocKind, doc: &Value) -> Result<(), Vec<String>> {
    let mut errs = Vec::new();
    if !doc.is_object() {
        return Err(vec!["document moet een JSON-object zijn".into()]);
    }
    let mut ids = BTreeSet::new();
    match kind {
        DocKind::Display => {
            let layers = array(doc, "layers", &mut errs);
            if layers.is_empty() {
                errs.push("een procesbeeld heeft minstens één laag".into());
            }
            let mut layer_ids = BTreeSet::new();
            for (i, l) in layers.iter().enumerate() {
                match str_of(l, "id").filter(|s| !s.is_empty()) {
                    Some(id) => {
                        if !layer_ids.insert(id) || !ids.insert(id.to_string()) {
                            errs.push(format!("laag-id '{id}' komt meer dan eens voor"));
                        }
                    }
                    None => errs.push(format!("laag {} heeft geen id", i + 1)),
                }
                if str_of(l, "name").is_none_or(|n| n.trim().is_empty()) {
                    errs.push(format!("laag {} heeft geen naam", i + 1));
                }
            }
            let elements = array(doc, "elements", &mut errs);
            if elements.len() > MAX_ELEMENTS {
                errs.push(format!("meer dan {MAX_ELEMENTS} elementen"));
            }
            check_elements(
                elements,
                ELEMENT_TYPES,
                Some(&layer_ids),
                &mut ids,
                &mut errs,
            );
            for k in ["width", "height"] {
                if !doc
                    .get(k)
                    .and_then(Value::as_f64)
                    .is_some_and(|v| (10.0..=20_000.0).contains(&v))
                {
                    errs.push(format!("'{k}' moet tussen 10 en 20000 liggen"));
                }
            }
        }
        DocKind::Layout => crate::hmi_layout::check(doc, &mut errs),
        DocKind::Symbol => {
            let shapes = array(doc, "shapes", &mut errs);
            if shapes.is_empty() {
                errs.push("een symbool heeft minstens één vorm".into());
            }
            check_elements(shapes, SYMBOL_SHAPES, None, &mut ids, &mut errs);
            check_params(doc, &mut errs);
            for (i, s) in array(doc, "states", &mut errs).iter().enumerate() {
                if str_of(s, "name").is_none_or(|n| n.trim().is_empty()) {
                    errs.push(format!("toestand {} heeft geen naam", i + 1));
                }
            }
        }
        DocKind::Faceplate => {
            // `header`: controls above the tabs.
            let header = doc
                .get("header")
                .and_then(Value::as_array)
                .map_or(&[][..], Vec::as_slice);
            let sections = array(doc, "sections", &mut errs)
                .iter()
                .map(|s| array(s, "controls", &mut errs))
                .collect::<Vec<_>>();
            for (i, controls) in std::iter::once(header).chain(sections).enumerate() {
                for c in controls {
                    let Some(id) = str_of(c, "id").filter(|s| !s.is_empty()) else {
                        errs.push(format!("sectie {i}: bediening zonder id"));
                        continue;
                    };
                    if !ids.insert(id.to_string()) {
                        errs.push(format!("id '{id}' komt meer dan eens voor"));
                    }
                    match str_of(c, "type") {
                        Some(t) if CONTROL_TYPES.contains(&t) => {}
                        other => errs.push(format!(
                            "bediening '{id}': onbekend type '{}'",
                            other.unwrap_or("")
                        )),
                    }
                }
            }
        }
    }
    if errs.is_empty() {
        Ok(())
    } else {
        Err(errs)
    }
}

/// Every `id` anywhere in the document (layers, elements, shapes, controls, …).
fn ids_of(v: &Value, out: &mut BTreeSet<String>) {
    match v {
        Value::Object(m) => {
            if let Some(Value::String(id)) = m.get("id") {
                out.insert(id.clone());
            }
            m.values().for_each(|x| ids_of(x, out));
        }
        Value::Array(a) => a.iter().for_each(|x| ids_of(x, out)),
        _ => {}
    }
}

/// Next version: something removed = MAJOR, something added = MINOR, else PATCH.
/// `None` when nothing changed.
pub fn next_version(prev: Option<(&Version, &Value)>, doc: &Value) -> Option<Version> {
    let Some((v, old)) = prev else {
        return Some(Version::new(1, 0, 0));
    };
    if old == doc {
        return None;
    }
    let (mut a, mut b) = (BTreeSet::new(), BTreeSet::new());
    ids_of(old, &mut a);
    ids_of(doc, &mut b);
    Some(if a.difference(&b).next().is_some() {
        Version::new(v.major + 1, 0, 0)
    } else if b.difference(&a).next().is_some() {
        Version::new(v.major, v.minor + 1, 0)
    } else {
        Version::new(v.major, v.minor, v.patch + 1)
    })
}

fn version_of(row: &tokio_postgres::Row) -> Version {
    let p = |i: usize| u64::try_from(row.get::<_, i32>(i)).unwrap_or(0);
    Version::new(p(0), p(1), p(2))
}

fn parse_version(s: &str) -> Option<(i32, i32, i32)> {
    let v = Version::parse(s).ok()?;
    Some((
        i32::try_from(v.major).ok()?,
        i32::try_from(v.minor).ok()?,
        i32::try_from(v.patch).ok()?,
    ))
}

async fn latest(
    c: &impl GenericClient,
    kind: DocKind,
    name: &str,
) -> Result<Option<(Version, Value)>, tokio_postgres::Error> {
    let row = c
        .query_opt(
            "SELECT major, minor, patch, doc FROM hmi_doc WHERE kind = $1 AND name = $2
             ORDER BY major DESC, minor DESC, patch DESC LIMIT 1",
            &[&kind.as_str(), &name],
        )
        .await?;
    Ok(row.map(|r| (version_of(&r), r.get(3))))
}

/// What operators see, or with `package` what its testers see ([`crate::packages`]).
async fn released(
    c: &Client,
    kind: DocKind,
    name: &str,
    package: Option<i64>,
) -> Result<Option<(Version, Value)>, tokio_postgres::Error> {
    let row = c
        .query_opt(
            "SELECT d.major, d.minor, d.patch, d.doc FROM hmi_released($3) r
             JOIN hmi_doc d ON d.kind = r.kind AND d.name = r.name
              AND format('%s.%s.%s', d.major, d.minor, d.patch) = r.version
             WHERE r.kind = $1 AND r.name = $2",
            &[&kind.as_str(), &name, &package],
        )
        .await?;
    Ok(row.map(|r| (version_of(&r), r.get(3))))
}

pub fn routes() -> Router<St> {
    Router::new()
        .route("/hmi", get(viewer))
        .route("/hmi/nav.js", get(nav_js))
        .route("/hmi/edit-assist.js", get(editor_assist_js))
        .route("/hmi/edit-period.js", get(editor_period_js))
        .route("/hmi/edit-script.js", get(editor_script_js))
        .route("/hmi/edit-shell.js", get(editor_shell_js))
        .route("/hmi/edit-test.js", get(editor_test_js))
        .route("/hmi/edit", get(editor))
        .route("/hmi/period.js", get(period_js))
        .route("/hmi/pipes.js", get(pipes_js))
        .route("/hmi/expr.js", get(expr_js))
        .route("/hmi/script.js", get(script_js))
        .route("/hmi/render.js", get(render_js))
        .route("/hmi/draw.js", get(draw_js))
        .route("/hmi/live.js", get(live_js))
        .route("/hmi/faceplates-cm.js", get(faceplates_cm_js))
        .route("/hmi/cip.js", get(cip_js))
        .route("/hmi/unit.js", get(unit_js))
        .route("/hmi/symbols.js", get(symbols_js))
        .route("/hmi/tagnames.js", get(tagnames_js))
        .route("/hmi/symbols-pm.js", get(symbols_pm_js))
        .route("/hmi/web.js", get(web_js))
        .route("/api/hmi/list", get(list))
        .route("/api/hmi/doc", get(doc))
        .route("/api/hmi/library", get(library))
        .route("/api/hmi/history", get(history))
        .route("/api/hmi/save", post(save))
        .route("/api/hmi/release", post(release))
}

pub fn err(status: StatusCode, msg: impl Into<String>) -> Response {
    (status, Json(json!({ "errors": [msg.into()] }))).into_response()
}

pub fn db_err(e: tokio_postgres::Error) -> Response {
    err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string())
}

pub async fn client(st: &ApiState) -> Result<Client, Response> {
    let Some(conn) = &st.config_conn else {
        return Err(err(
            StatusCode::SERVICE_UNAVAILABLE,
            "geen configuratiedatabase ([config_db]) ingesteld; procesbeelden zijn niet beschikbaar",
        ));
    };
    let mut c = skipper_historian::connect(conn)
        .await
        .map_err(|e| err(StatusCode::SERVICE_UNAVAILABLE, e.to_string()))?;
    migrate(&mut c).await.map_err(db_err)?;
    Ok(c)
}

async fn viewer(State(st): State<St>, headers: HeaderMap) -> Response {
    if let Err(r) = require(&st, &headers, Role::Viewer) {
        return r;
    }
    Html(include_str!("../web/hmi.html")).into_response()
}

async fn nav_js(State(st): State<St>, headers: HeaderMap) -> Response {
    if let Err(r) = require(&st, &headers, Role::Viewer) {
        return r;
    }
    (
        [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
        include_str!("../web/hmi-nav.js"),
    )
        .into_response()
}

async fn editor(State(st): State<St>, headers: HeaderMap) -> Response {
    if let Err(r) = require(&st, &headers, Role::Engineer) {
        return r;
    }
    Html(include_str!("../web/hmi-edit.html")).into_response()
}

async fn editor_assist_js(State(st): State<St>, headers: HeaderMap) -> Response {
    if let Err(r) = require(&st, &headers, Role::Engineer) {
        return r;
    }
    (
        [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
        include_str!("../web/hmi-edit-assist.js"),
    )
        .into_response()
}

async fn editor_period_js(State(st): State<St>, headers: HeaderMap) -> Response {
    if let Err(r) = require(&st, &headers, Role::Engineer) {
        return r;
    }
    (
        [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
        include_str!("../web/hmi-edit-period.js"),
    )
        .into_response()
}

async fn editor_script_js(State(st): State<St>, headers: HeaderMap) -> Response {
    if let Err(r) = require(&st, &headers, Role::Engineer) {
        return r;
    }
    (
        [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
        include_str!("../web/hmi-edit-script.js"),
    )
        .into_response()
}

async fn editor_test_js(State(st): State<St>, headers: HeaderMap) -> Response {
    if let Err(r) = require(&st, &headers, Role::Engineer) {
        return r;
    }
    (
        [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
        include_str!("../web/hmi-edit-test.js"),
    )
        .into_response()
}

async fn editor_shell_js(State(st): State<St>, headers: HeaderMap) -> Response {
    if let Err(r) = require(&st, &headers, Role::Engineer) {
        return r;
    }
    (
        [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
        include_str!("../web/hmi-edit-shell.js"),
    )
        .into_response()
}

async fn draw_js(State(st): State<St>, headers: HeaderMap) -> Response {
    if let Err(r) = require(&st, &headers, Role::Viewer) {
        return r;
    }
    (
        [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
        include_str!("../web/hmi-draw.js"),
    )
        .into_response()
}

async fn live_js(State(st): State<St>, headers: HeaderMap) -> Response {
    if let Err(r) = require(&st, &headers, Role::Viewer) {
        return r;
    }
    (
        [(header::CONTENT_TYPE, "application/javascript")],
        include_str!("../web/hmi-live.js"),
    )
        .into_response()
}

async fn expr_js(State(st): State<St>, headers: HeaderMap) -> Response {
    if let Err(r) = require(&st, &headers, Role::Viewer) {
        return r;
    }
    (
        [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
        include_str!("../web/hmi-expr.js"),
    )
        .into_response()
}

async fn script_js(State(st): State<St>, headers: HeaderMap) -> Response {
    if let Err(r) = require(&st, &headers, Role::Viewer) {
        return r;
    }
    (
        [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
        include_str!("../web/hmi-script.js"),
    )
        .into_response()
}

async fn tagnames_js(State(st): State<St>, headers: HeaderMap) -> Response {
    if let Err(r) = require(&st, &headers, Role::Viewer) {
        return r;
    }
    (
        [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
        include_str!("../web/hmi-tagnames.js"),
    )
        .into_response()
}

async fn period_js(State(st): State<St>, headers: HeaderMap) -> Response {
    if let Err(r) = require(&st, &headers, Role::Viewer) {
        return r;
    }
    (
        [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
        include_str!("../web/hmi-period.js"),
    )
        .into_response()
}

async fn web_js(State(st): State<St>, headers: HeaderMap) -> Response {
    if let Err(r) = require(&st, &headers, Role::Viewer) {
        return r;
    }
    (
        [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
        include_str!("../web/hmi-web.js"),
    )
        .into_response()
}

async fn render_js(State(st): State<St>, headers: HeaderMap) -> Response {
    if let Err(r) = require(&st, &headers, Role::Viewer) {
        return r;
    }
    (
        [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
        include_str!("../web/hmi-render.js"),
    )
        .into_response()
}

async fn symbols_js(State(st): State<St>, headers: HeaderMap) -> Response {
    if let Err(r) = require(&st, &headers, Role::Viewer) {
        return r;
    }
    (
        [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
        include_str!("../web/hmi-symbols.js"),
    )
        .into_response()
}

async fn faceplates_cm_js(State(st): State<St>, headers: HeaderMap) -> Response {
    if let Err(r) = require(&st, &headers, Role::Viewer) {
        return r;
    }
    (
        [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
        include_str!("../web/hmi-faceplates-cm.js"),
    )
        .into_response()
}

async fn pipes_js(State(st): State<St>, headers: HeaderMap) -> Response {
    if let Err(r) = require(&st, &headers, Role::Viewer) {
        return r;
    }
    (
        [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
        include_str!("../web/hmi-pipes.js"),
    )
        .into_response()
}

async fn cip_js(State(st): State<St>, headers: HeaderMap) -> Response {
    if let Err(r) = require(&st, &headers, Role::Viewer) {
        return r;
    }
    (
        [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
        include_str!("../web/hmi-cip.js"),
    )
        .into_response()
}

async fn unit_js(State(st): State<St>, headers: HeaderMap) -> Response {
    if let Err(r) = require(&st, &headers, Role::Viewer) {
        return r;
    }
    (
        [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
        include_str!("../web/hmi-unit.js"),
    )
        .into_response()
}

async fn symbols_pm_js(State(st): State<St>, headers: HeaderMap) -> Response {
    if let Err(r) = require(&st, &headers, Role::Viewer) {
        return r;
    }
    (
        [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
        include_str!("../web/hmi-symbols-pm.js"),
    )
        .into_response()
}

#[derive(Serialize)]
struct ListEntry {
    kind: DocKind,
    name: String,
    title: String,
    released: Option<String>,
    latest: String,
    saved_by: String,
    saved_at: chrono::DateTime<chrono::Utc>,
    /// Templates it belongs to.
    templates: Vec<String>,
    /// The start screen.
    home: bool,
}

#[derive(Deserialize)]
struct ListQ {
    package: Option<i64>,
}

async fn list(State(st): State<St>, headers: HeaderMap, Query(q): Query<ListQ>) -> Response {
    if let Err(r) = require(&st, &headers, Role::Viewer) {
        return r;
    }
    let engineer = require(&st, &headers, Role::Engineer).is_ok();
    let c = match client(&st).await {
        Ok(c) => c,
        Err(r) => return r,
    };
    let package = match crate::packages::testing(&st, &headers, &c, q.package).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    let scope = Scope::asking(&st, &headers);
    let rows = match c
        .query(
            "SELECT DISTINCT ON (d.kind, d.name) d.kind, d.name, d.major, d.minor, d.patch,
                    coalesce(rd.doc->>'title', d.doc->>'title', d.name), r.version, d.saved_by, d.saved_at,
                    CASE WHEN d.kind = 'faceplate' THEN d.doc->'appliesTo'
                         ELSE jsonb_build_array(d.doc->'template') END,
                    coalesce(rd.doc->'home' = 'true', false),
                    CASE WHEN $2 AND d.kind = 'display' THEN rd.doc END
             FROM hmi_doc d
             LEFT JOIN hmi_released($1) r ON r.kind = d.kind AND r.name = d.name
             LEFT JOIN hmi_doc rd ON rd.kind = r.kind AND rd.name = r.name
              AND format('%s.%s.%s', rd.major, rd.minor, rd.patch) = r.version
             ORDER BY d.kind, d.name, d.major DESC, d.minor DESC, d.patch DESC",
            &[&package, &!scope.everything()],
        )
        .await
    {
        Ok(r) => r,
        Err(e) => return db_err(e),
    };
    let out: Vec<ListEntry> = rows
        .iter()
        .filter_map(|r| {
            let kind = match r.get::<_, &str>(0) {
                "display" => DocKind::Display,
                "symbol" => DocKind::Symbol,
                "layout" => DocKind::Layout,
                _ => DocKind::Faceplate,
            };
            let released: Option<String> = r.get(6);
            // Operators only learn about documents that have been released.
            if !engineer && released.is_none() {
                return None;
            }
            // A display with only objects that somebody may not see is an empty one.
            let shows: Option<Value> = r.get(11);
            if shows.is_some_and(|d| !scope.sees_document(&d)) {
                return None;
            }
            Some(ListEntry {
                kind,
                name: r.get(1),
                title: r.get(5),
                released,
                latest: Version::new(
                    u64::try_from(r.get::<_, i32>(2)).unwrap_or(0),
                    u64::try_from(r.get::<_, i32>(3)).unwrap_or(0),
                    u64::try_from(r.get::<_, i32>(4)).unwrap_or(0),
                )
                .to_string(),
                saved_by: r.get(7),
                saved_at: r.get(8),
                templates: r
                    .get::<_, Option<Value>>(9)
                    .iter()
                    .filter_map(Value::as_array)
                    .flatten()
                    .filter_map(|t| t.as_str().map(String::from))
                    .collect(),
                home: r.get(10),
            })
        })
        .collect();
    Json(json!({ "engineer": engineer, "docs": out })).into_response()
}

#[derive(Deserialize)]
struct DocQ {
    kind: DocKind,
    name: String,
    /// `released` (default), `latest` or an exact version; drafts need the engineer role.
    version: Option<String>,
    /// Test this package: its versions count as released.
    package: Option<i64>,
}

async fn doc(State(st): State<St>, headers: HeaderMap, Query(q): Query<DocQ>) -> Response {
    if let Err(r) = require(&st, &headers, Role::Viewer) {
        return r;
    }
    let engineer = require(&st, &headers, Role::Engineer).is_ok();
    let c = match client(&st).await {
        Ok(c) => c,
        Err(r) => return r,
    };
    let package = match crate::packages::testing(&st, &headers, &c, q.package).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    let want = q.version.as_deref().unwrap_or("released");
    if want != "released" && !engineer {
        return err(
            StatusCode::FORBIDDEN,
            "alleen engineers zien niet-vrijgegeven versies",
        );
    }
    let found = match want {
        "released" => released(&c, q.kind, &q.name, package).await,
        "latest" => latest(&c, q.kind, &q.name).await,
        v => match parse_version(v) {
            Some((ma, mi, pa)) => c
                .query_opt(
                    "SELECT major, minor, patch, doc FROM hmi_doc
                     WHERE kind = $1 AND name = $2 AND major = $3 AND minor = $4 AND patch = $5",
                    &[&q.kind.as_str(), &q.name, &ma, &mi, &pa],
                )
                .await
                .map(|r| r.map(|r| (version_of(&r), r.get(3)))),
            None => return err(StatusCode::BAD_REQUEST, "ongeldige versie"),
        },
    };
    let rel = match released(&c, q.kind, &q.name, package).await {
        Ok(r) => r.map(|(v, _)| v.to_string()),
        Err(e) => return db_err(e),
    };
    let hidden =
        |d: &Value| q.kind == DocKind::Display && !Scope::asking(&st, &headers).sees_document(d);
    match found {
        Ok(Some((_, d))) if hidden(&d) => err(
            StatusCode::FORBIDDEN,
            format!("'{}': not visible for your role", q.name),
        ),
        Ok(Some((v, d))) => Json(json!({
            "kind": q.kind, "name": q.name, "version": v.to_string(), "released": rel, "doc": d
        }))
        .into_response(),
        Ok(None) => err(StatusCode::NOT_FOUND, format!("'{}' niet gevonden", q.name)),
        Err(e) => db_err(e),
    }
}

/// All symbols and faceplates the viewer needs: the released version of each, or
/// for an engineer previewing drafts (`?drafts=1`) the latest.
#[derive(Deserialize)]
struct LibQ {
    drafts: Option<u8>,
    package: Option<i64>,
}

async fn library(State(st): State<St>, headers: HeaderMap, Query(q): Query<LibQ>) -> Response {
    if let Err(r) = require(&st, &headers, Role::Viewer) {
        return r;
    }
    let drafts = q.drafts == Some(1) && require(&st, &headers, Role::Engineer).is_ok();
    let c = match client(&st).await {
        Ok(c) => c,
        Err(r) => return r,
    };
    let package = match crate::packages::testing(&st, &headers, &c, q.package).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    let sql = if drafts {
        "SELECT DISTINCT ON (kind, name) kind, name, major, minor, patch, doc FROM hmi_doc
         WHERE kind IN ('symbol', 'faceplate')
         ORDER BY kind, name, major DESC, minor DESC, patch DESC"
    } else {
        "SELECT d.kind, d.name, d.major, d.minor, d.patch, d.doc FROM hmi_released($1) r
         JOIN hmi_doc d ON d.kind = r.kind AND d.name = r.name
          AND format('%s.%s.%s', d.major, d.minor, d.patch) = r.version
         WHERE r.kind IN ('symbol', 'faceplate')"
    };
    let params: &[&(dyn tokio_postgres::types::ToSql + Sync)] =
        if drafts { &[] } else { &[&package] };
    match c.query(sql, params).await {
        Ok(rows) => {
            let (mut symbols, mut faceplates) = (serde_json::Map::new(), serde_json::Map::new());
            for r in &rows {
                let v = Version::new(
                    u64::try_from(r.get::<_, i32>(2)).unwrap_or(0),
                    u64::try_from(r.get::<_, i32>(3)).unwrap_or(0),
                    u64::try_from(r.get::<_, i32>(4)).unwrap_or(0),
                );
                let mut d: Value = r.get(5);
                if let Some(m) = d.as_object_mut() {
                    m.insert("version".into(), json!(v.to_string()));
                }
                let target = if r.get::<_, &str>(0) == "symbol" {
                    &mut symbols
                } else {
                    &mut faceplates
                };
                target.insert(r.get(1), d);
            }
            Json(json!({ "symbols": symbols, "faceplates": faceplates })).into_response()
        }
        Err(e) => db_err(e),
    }
}

#[derive(Deserialize)]
struct HistQ {
    kind: DocKind,
    name: String,
}

async fn history(State(st): State<St>, headers: HeaderMap, Query(q): Query<HistQ>) -> Response {
    if let Err(r) = require(&st, &headers, Role::Engineer) {
        return r;
    }
    let c = match client(&st).await {
        Ok(c) => c,
        Err(r) => return r,
    };
    match c
        .query(
            "SELECT major, minor, patch, saved_by, saved_at, comment FROM hmi_doc
             WHERE kind = $1 AND name = $2 ORDER BY major DESC, minor DESC, patch DESC",
            &[&q.kind.as_str(), &q.name],
        )
        .await
    {
        Ok(rows) => Json(
            rows.iter()
                .map(|r| {
                    json!({
                        "version": version_of(r).to_string(),
                        "saved_by": r.get::<_, String>(3),
                        "saved_at": r.get::<_, chrono::DateTime<chrono::Utc>>(4),
                        "comment": r.get::<_, Option<String>>(5),
                    })
                })
                .collect::<Vec<_>>(),
        )
        .into_response(),
        Err(e) => db_err(e),
    }
}

#[derive(Deserialize)]
struct SaveReq {
    kind: DocKind,
    name: String,
    doc: Value,
    #[serde(default)]
    comment: Option<String>,
    /// Release the new version right away.
    #[serde(default)]
    release: bool,
}

async fn save(State(st): State<St>, headers: HeaderMap, Json(req): Json<SaveReq>) -> Response {
    let user = match require(&st, &headers, Role::Engineer) {
        Ok(u) => u,
        Err(r) => return r,
    };
    if let Err(e) = check_name(&req.name) {
        return err(StatusCode::UNPROCESSABLE_ENTITY, e);
    }
    let size = req.doc.to_string().len();
    if size > MAX_DOC_BYTES {
        return err(
            StatusCode::PAYLOAD_TOO_LARGE,
            format!(
                "document is {} kB, maximaal {} kB",
                size / 1024,
                MAX_DOC_BYTES / 1024
            ),
        );
    }
    if let Err(errs) = validate(req.kind, &req.doc) {
        return (
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(json!({ "errors": errs })),
        )
            .into_response();
    }
    let mut c = match client(&st).await {
        Ok(c) => c,
        Err(r) => return r,
    };
    let tx = match c.transaction().await {
        Ok(t) => t,
        Err(e) => return db_err(e),
    };
    // Serialise saves of the same document.
    if let Err(e) = tx
        .execute(
            "SELECT pg_advisory_xact_lock(hashtext($1))",
            &[&format!("hmi/{}/{}", req.kind.as_str(), req.name)],
        )
        .await
    {
        return db_err(e);
    }
    let prev = match latest(&tx, req.kind, &req.name).await {
        Ok(p) => p,
        Err(e) => return db_err(e),
    };
    let Some(version) = next_version(prev.as_ref().map(|(v, d)| (v, d)), &req.doc) else {
        return err(
            StatusCode::CONFLICT,
            "geen wijzigingen ten opzichte van de laatste versie",
        );
    };
    let (ma, mi, pa) = match parse_version(&version.to_string()) {
        Some(v) => v,
        None => return err(StatusCode::INTERNAL_SERVER_ERROR, "versie te groot"),
    };
    let comment = req
        .comment
        .as_deref()
        .map(str::trim)
        .filter(|c| !c.is_empty());
    if let Err(e) = tx
        .execute(
            "INSERT INTO hmi_doc (kind, name, major, minor, patch, doc, comment, saved_by)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
            &[
                &req.kind.as_str(),
                &req.name,
                &ma,
                &mi,
                &pa,
                &req.doc,
                &comment,
                &user,
            ],
        )
        .await
    {
        return db_err(e);
    }
    if req.release {
        match crate::packages::holding(&tx, req.kind.as_str(), &req.name).await {
            Ok(None) => {}
            Ok(Some(p)) => return crate::packages::held(&req.name, &p),
            Err(e) => return db_err(e),
        }
        if let Err(e) = put_release(&tx, req.kind, &req.name, &version.to_string(), &user).await {
            return db_err(e);
        }
    }
    if let Err(e) = tx.commit().await {
        return db_err(e);
    }
    let old = prev.as_ref().map(|(v, _)| v.to_string());
    let mut e = AuditEvent::new(Category::Engineering, "hmi_save", &user)
        .object(format!("{}/{}", req.kind.as_str(), req.name))
        .change(old.map(Value::from), Some(json!(version.to_string())))
        .details(json!({ "bytes": size, "released": req.release }));
    if let Some(c) = comment {
        e = e.comment(c);
    }
    st.audit.record(e).await;
    if req.release {
        audit_release(
            &st,
            req.kind,
            &req.name,
            None,
            &version.to_string(),
            &user,
            comment,
        )
        .await;
    }
    Json(json!({ "version": version.to_string(), "released": req.release })).into_response()
}

pub async fn put_release(
    c: &tokio_postgres::Transaction<'_>,
    kind: DocKind,
    name: &str,
    version: &str,
    user: &str,
) -> Result<Option<String>, tokio_postgres::Error> {
    let old = c
        .query_opt(
            "SELECT version FROM hmi_release WHERE kind = $1 AND name = $2",
            &[&kind.as_str(), &name],
        )
        .await?
        .map(|r| r.get::<_, String>(0));
    c.execute(
        "INSERT INTO hmi_release (kind, name, version, released_by) VALUES ($1, $2, $3, $4)
         ON CONFLICT (kind, name) DO UPDATE
         SET version = EXCLUDED.version, released_by = EXCLUDED.released_by, released_at = now()",
        &[&kind.as_str(), &name, &version, &user],
    )
    .await?;
    Ok(old)
}

async fn audit_release(
    st: &ApiState,
    kind: DocKind,
    name: &str,
    old: Option<String>,
    version: &str,
    user: &str,
    comment: Option<&str>,
) {
    let mut e = AuditEvent::new(Category::Engineering, "hmi_release", user)
        .object(format!("{}/{}", kind.as_str(), name))
        .change(old.map(Value::from), Some(json!(version)));
    if let Some(c) = comment {
        e = e.comment(c);
    }
    st.audit.record(e).await;
}

#[derive(Deserialize)]
struct ReleaseReq {
    kind: DocKind,
    name: String,
    version: String,
    #[serde(default)]
    comment: Option<String>,
}

async fn release(
    State(st): State<St>,
    headers: HeaderMap,
    Json(req): Json<ReleaseReq>,
) -> Response {
    let user = match require(&st, &headers, Role::Engineer) {
        Ok(u) => u,
        Err(r) => return r,
    };
    let Some((ma, mi, pa)) = parse_version(&req.version) else {
        return err(StatusCode::BAD_REQUEST, "ongeldige versie");
    };
    let mut c = match client(&st).await {
        Ok(c) => c,
        Err(r) => return r,
    };
    let tx = match c.transaction().await {
        Ok(t) => t,
        Err(e) => return db_err(e),
    };
    match tx
        .query_opt(
            "SELECT 1 FROM hmi_doc WHERE kind = $1 AND name = $2 AND major = $3 AND minor = $4 AND patch = $5",
            &[&req.kind.as_str(), &req.name, &ma, &mi, &pa],
        )
        .await
    {
        Ok(Some(_)) => {}
        Ok(None) => return err(StatusCode::NOT_FOUND, "deze versie bestaat niet"),
        Err(e) => return db_err(e),
    }
    match crate::packages::holding(&tx, req.kind.as_str(), &req.name).await {
        Ok(None) => {}
        Ok(Some(p)) => return crate::packages::held(&req.name, &p),
        Err(e) => return db_err(e),
    }
    let version = Version::new(
        u64::try_from(ma).unwrap_or(0),
        u64::try_from(mi).unwrap_or(0),
        u64::try_from(pa).unwrap_or(0),
    )
    .to_string();
    let old = match put_release(&tx, req.kind, &req.name, &version, &user).await {
        Ok(o) => o,
        Err(e) => return db_err(e),
    };
    if let Err(e) = tx.commit().await {
        return db_err(e);
    }
    let comment = req
        .comment
        .as_deref()
        .map(str::trim)
        .filter(|c| !c.is_empty());
    audit_release(&st, req.kind, &req.name, old, &version, &user, comment).await;
    Json(json!({ "released": version })).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn display() -> Value {
        json!({
            "title": "Ontvangst", "width": 1920, "height": 1080,
            "layers": [{ "id": "pid", "name": "P&ID" }, { "id": "eq", "name": "Tanks" }],
            "elements": [
                { "id": "e1", "type": "symbol", "layer": "eq", "x": 10, "y": 10, "w": 40, "h": 80, "symbol": "Tank", "object": "Tank1" },
                { "id": "e2", "type": "value", "layer": "eq", "x": 60, "y": 10, "tag": "Tank1.Niveau" }
            ]
        })
    }

    #[test]
    fn a_valid_display_passes() {
        assert_eq!(validate(DocKind::Display, &display()), Ok(()));
    }

    #[test]
    fn problems_are_all_reported() {
        let mut d = display();
        d["elements"][1]["id"] = json!("e1");
        d["elements"][0]["layer"] = json!("nope");
        d["elements"]
            .as_array_mut()
            .expect("array")
            .push(json!({ "id": "x", "type": "script", "layer": "eq" }));
        let errs = validate(DocKind::Display, &d).expect_err("invalid");
        assert_eq!(errs.len(), 3, "{errs:?}");
    }

    #[test]
    fn only_embedded_images_are_allowed() {
        let mut d = display();
        d["elements"].as_array_mut().expect("array").push(json!({
            "id": "img", "type": "image", "layer": "pid", "href": "https://example.com/x.png"
        }));
        assert!(validate(DocKind::Display, &d).is_err());
        d["elements"][2]["href"] = json!("data:image/png;base64,iVBORw0KGgo=");
        assert_eq!(validate(DocKind::Display, &d), Ok(()));
    }

    #[test]
    fn symbol_params_need_valid_names() {
        let mut sym = json!({
            "w": 20, "h": 20,
            "shapes": [{ "id": "s1", "type": "rect", "x": 0, "y": 0, "w": 20, "h": 20, "fill": "{Kleur}" }],
            "states": [{ "name": "Aan", "when": [{ "attr": "{Status}", "op": "==", "value": true }], "fill": "#5cb85c" }],
            "params": [{ "name": "Status", "type": "attr", "default": "Draait" }, { "name": "Kleur", "type": "color" }]
        });
        assert_eq!(validate(DocKind::Symbol, &sym), Ok(()));
        sym["params"][1]["name"] = json!("object");
        sym["params"]
            .as_array_mut()
            .expect("array")
            .push(json!({ "name": "Status", "type": "script" }));
        assert_eq!(
            validate(DocKind::Symbol, &sym).expect_err("invalid").len(),
            3
        );
    }

    #[test]
    fn animations_need_known_types() {
        let mut d = display();
        d["elements"][0]["anim"] = json!([
            { "type": "color", "target": "fill", "rules": [] },
            { "type": "rotate", "attr": "Toerental", "min": 0, "max": 1500 }
        ]);
        assert_eq!(validate(DocKind::Display, &d), Ok(()));
        d["elements"][0]["anim"][1]["type"] = json!("script");
        assert_eq!(
            validate(DocKind::Display, &d).expect_err("invalid").len(),
            1
        );
    }

    #[test]
    fn cards_and_line_controls_are_known() {
        let mut d = display();
        d["elements"].as_array_mut().expect("array").push(json!({
            "id": "c", "type": "card", "layer": "eq", "object": "T101",
            "rows": [{ "attr": "Product" }], "level": { "attr": "Niveau" }
        }));
        assert_eq!(validate(DocKind::Display, &d), Ok(()));
        let f = json!({ "tabs": true, "sections": [{ "title": "Fasen", "controls": [
            { "id": "c1", "type": "phaselist", "phases": [] },
            { "id": "c2", "type": "interlocks", "items": [] },
            { "id": "c3", "type": "routes", "pattern": "*_{object}_Xfer" }
        ]}]});
        assert_eq!(validate(DocKind::Faceplate, &f), Ok(()));
    }

    #[test]
    fn faceplate_controls_need_known_types() {
        let f = json!({ "sections": [{ "title": "Bediening", "controls": [
            { "id": "c1", "type": "buttons" }, { "id": "c2", "type": "phase" }, { "id": "c3", "type": "shell" }
        ]}]});
        assert_eq!(
            validate(DocKind::Faceplate, &f).expect_err("invalid").len(),
            1
        );
    }

    #[test]
    fn version_steps_follow_what_changed() {
        let v = Version::new(1, 2, 3);
        let old = display();
        assert_eq!(next_version(None, &old), Some(Version::new(1, 0, 0)));
        assert_eq!(next_version(Some((&v, &old)), &old), None);

        let mut moved = old.clone();
        moved["elements"][0]["x"] = json!(20);
        assert_eq!(
            next_version(Some((&v, &old)), &moved),
            Some(Version::new(1, 2, 4))
        );

        let mut added = old.clone();
        added["elements"]
            .as_array_mut()
            .expect("array")
            .push(json!({ "id": "e3", "type": "text", "layer": "eq" }));
        assert_eq!(
            next_version(Some((&v, &old)), &added),
            Some(Version::new(1, 3, 0))
        );

        let mut removed = old.clone();
        removed["elements"].as_array_mut().expect("array").pop();
        assert_eq!(
            next_version(Some((&v, &old)), &removed),
            Some(Version::new(2, 0, 0))
        );
    }

    #[test]
    fn names_are_checked() {
        assert!(check_name("Ontvangst hal 1").is_ok());
        assert!(check_name("PU-11 (CIP)").is_ok());
        assert!(check_name("").is_err());
        assert!(check_name("<script>").is_err());
        assert!(check_name(" spatie").is_err());
    }
}
