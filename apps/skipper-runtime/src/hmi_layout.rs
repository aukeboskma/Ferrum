//! Screen layouts: fixed areas (menu, submenu) around the process displays, see
//! `docs/screen-layout.md`. A layout is an HMI document of kind `layout` (see
//! [`crate::hmi`]), so it has versions, a release and an audit trail like a display:
//!
//! ```json
//! { "title": "Control room", "default": true, "width": 1920, "height": 1000,
//!   "areas": [
//!     { "id": "top", "size": 80, "display": "Menu" },
//!     { "id": "bottom", "size": 60, "by_area": [{ "area": "Tanks", "display": "Tank menu" }] } ] }
//! ```
//!
//! | Route                | Role     | What                                      |
//! |----------------------|----------|-------------------------------------------|
//! | `GET /hmi/layout`    | engineer | Page to set up the layouts                |
//! | `GET /hmi/layout.js` | viewer   | The fixed areas in the viewer             |

use crate::api::{require, ApiState};
use crate::auth::Role;
use axum::extract::State;
use axum::http::{header, HeaderMap};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::get;
use axum::Router;
use serde_json::Value;
use std::collections::BTreeSet;
use std::sync::Arc;

type St = Arc<ApiState>;

/// Migration 3 of the `hmi` tables.
pub const SCHEMA: &str = "
    ALTER TABLE hmi_doc DROP CONSTRAINT hmi_doc_kind_check;
    ALTER TABLE hmi_doc ADD CONSTRAINT hmi_doc_kind_check
        CHECK (kind IN ('display', 'symbol', 'faceplate', 'layout'));
";

/// Smallest fixed area, and what must be left for the displays.
const MIN_AREA: f64 = 10.0;
const MIN_MIDDLE: f64 = 200.0;

pub fn routes() -> Router<St> {
    Router::new()
        .route("/hmi/layout", get(page))
        .route("/hmi/layout.js", get(script))
}

async fn page(State(st): State<St>, headers: HeaderMap) -> Response {
    if let Err(r) = require(&st, &headers, Role::Engineer) {
        return r;
    }
    Html(include_str!("../web/hmi-layout.html")).into_response()
}

async fn script(State(st): State<St>, headers: HeaderMap) -> Response {
    if let Err(r) = require(&st, &headers, Role::Viewer) {
        return r;
    }
    (
        [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
        include_str!("../web/hmi-layout.js"),
    )
        .into_response()
}

fn text<'a>(v: &'a Value, key: &str) -> &'a str {
    v.get(key).and_then(Value::as_str).unwrap_or("").trim()
}

/// Problems in a layout document.
pub fn check(doc: &Value, errs: &mut Vec<String>) {
    let size = |key: &str, errs: &mut Vec<String>| {
        let v = doc.get(key).and_then(Value::as_f64).unwrap_or(0.0);
        if !(300.0..=20_000.0).contains(&v) {
            errs.push(format!("'{key}' moet tussen 300 en 20000 liggen"));
        }
        v
    };
    let (width, height) = (size("width", errs), size("height", errs));
    if doc.get("alarm_line").is_some_and(|v| !v.is_boolean()) {
        errs.push("'alarm_line' moet true of false zijn".into());
    }
    let Some(areas) = doc.get("areas").and_then(Value::as_array) else {
        errs.push("'areas' moet een lijst zijn".into());
        return;
    };
    let mut seen = BTreeSet::new();
    let (mut across, mut down) = (0.0, 0.0);
    for a in areas {
        let id = text(a, "id");
        if !["top", "bottom", "left", "right"].contains(&id) {
            errs.push(format!("onbekend vast gebied '{id}'"));
            continue;
        }
        if !seen.insert(id) {
            errs.push(format!("vast gebied '{id}' komt meer dan eens voor"));
        }
        let size = a.get("size").and_then(Value::as_f64).unwrap_or(0.0);
        if size < MIN_AREA {
            errs.push(format!(
                "vast gebied '{id}': de maat moet minstens {MIN_AREA} zijn"
            ));
        }
        *(if ["top", "bottom"].contains(&id) {
            &mut down
        } else {
            &mut across
        }) += size;
        match a.get("by_area") {
            None => {}
            Some(Value::Array(rules)) => {
                for r in rules {
                    if text(r, "area").is_empty() || text(r, "display").is_empty() {
                        errs.push(format!(
                            "vast gebied '{id}': bij elk procesgebied hoort een beeld"
                        ));
                    }
                }
            }
            Some(_) => errs.push(format!("vast gebied '{id}': 'by_area' moet een lijst zijn")),
        }
    }
    if width - across < MIN_MIDDLE || height - down < MIN_MIDDLE {
        errs.push(format!(
            "de vaste gebieden laten minder dan {MIN_MIDDLE} pixels over voor de procesbeelden"
        ));
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use crate::hmi::{next_version, validate, DocKind};
    use serde_json::{json, Value};

    fn layout(areas: Value) -> Value {
        json!({ "width": 1920, "height": 1000, "areas": areas })
    }

    #[test]
    fn a_layout_is_checked() {
        let ok = layout(json!([
            { "id": "top", "size": 80, "display": "Menu" },
            { "id": "bottom", "size": 60, "by_area": [{ "area": "Tanks", "display": "Tank menu" }] }
        ]));
        assert!(validate(DocKind::Layout, &ok).is_ok());
        for bad in [
            json!([{ "id": "middle", "size": 80 }]),
            json!([{ "id": "top", "size": 80 }, { "id": "top", "size": 80 }]),
            json!([{ "id": "top", "size": 0 }]),
            json!([{ "id": "top", "size": 500 }, { "id": "bottom", "size": 400 }]),
            json!([{ "id": "top", "size": 80, "by_area": [{ "area": "Tanks" }] }]),
            json!("top"),
        ] {
            assert!(
                validate(DocKind::Layout, &layout(bad.clone())).is_err(),
                "{bad}"
            );
        }
    }

    #[test]
    fn the_fixed_alarm_line_is_on_or_off() {
        let mut l = layout(json!([]));
        for (value, ok) in [
            (json!(false), true),
            (json!(true), true),
            (json!("no"), false),
        ] {
            l["alarm_line"] = value;
            assert_eq!(validate(DocKind::Layout, &l).is_ok(), ok, "{l}");
        }
    }

    #[test]
    fn removing_an_area_is_a_major_step() {
        let two = layout(json!([{ "id": "top", "size": 80 }, { "id": "bottom", "size": 60 }]));
        let one = layout(json!([{ "id": "top", "size": 80 }]));
        let v = semver::Version::new(1, 0, 0);
        assert_eq!(next_version(Some((&v, &two)), &one).unwrap().major, 2);
    }

    /// Needs SKIPPER_TEST_PG; skipped otherwise. Runs in a schema of its own.
    #[tokio::test]
    async fn the_database_accepts_layouts() {
        let Ok(conn) = std::env::var("SKIPPER_TEST_PG") else {
            return;
        };
        let mut c = skipper_historian::connect(&conn).await.unwrap();
        let schema = format!("hmi_layout_test_{}", std::process::id());
        c.batch_execute(&format!(
            "CREATE SCHEMA {schema}; SET search_path = {schema}"
        ))
        .await
        .unwrap();
        crate::hmi::migrate(&mut c).await.unwrap();
        c.batch_execute(
            "INSERT INTO hmi_doc (kind, name, major, minor, patch, doc, saved_by)
             VALUES ('layout', 'A', 1, 0, 0, '{}', 'x')",
        )
        .await
        .unwrap();
        c.batch_execute(&format!("DROP SCHEMA {schema} CASCADE"))
            .await
            .unwrap();
    }
}
