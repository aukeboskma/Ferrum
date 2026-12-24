//! The display element `menu` (the menu of the operator screens, `web/hmi-menu.js`): its two
//! script files and the check of its buttons when a display is saved.
//!
//! | Route                   | Role     | Purpose                         |
//! |-------------------------|----------|---------------------------------|
//! | `GET /hmi/menu.js`      | viewer   | The menu on a display           |
//! | `GET /hmi/edit-menu.js` | engineer | Editor fields of the menu       |

use crate::api::{require, ApiState};
use crate::auth::Role;
use axum::extract::State;
use axum::http::{header, HeaderMap};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::Router;
use serde_json::Value;
use std::collections::BTreeSet;
use std::sync::Arc;

type St = Arc<ApiState>;

/// More levels do not fit in the header.
const MAX_LEVELS: usize = 3;

pub fn routes() -> Router<St> {
    Router::new()
        .route("/hmi/menu.js", get(menu_js))
        .route("/hmi/edit-menu.js", get(edit_menu_js))
}

/// Adds what is wrong with the buttons of menu `e` to `errs`, in Dutch.
pub fn check(id: &str, e: &Value, errs: &mut Vec<String>) {
    let mut ids = BTreeSet::new();
    if let Some(items) = e.get("items") {
        check_items(id, items, 1, &mut ids, errs);
    }
}

fn check_items<'a>(
    id: &str,
    items: &'a Value,
    level: usize,
    ids: &mut BTreeSet<&'a str>,
    errs: &mut Vec<String>,
) {
    let Some(list) = items.as_array() else {
        errs.push(format!("menu '{id}': 'items' moet een lijst zijn"));
        return;
    };
    if level > MAX_LEVELS && !list.is_empty() {
        errs.push(format!("menu '{id}': hooguit {MAX_LEVELS} niveaus"));
        return;
    }
    for item in list {
        let text = |k: &str| item.get(k).and_then(Value::as_str);
        let Some(key) = text("id").filter(|s| !s.is_empty()) else {
            errs.push(format!("menu '{id}': knop zonder id"));
            continue;
        };
        if !ids.insert(key) {
            errs.push(format!("menu '{id}': knop '{key}' komt meer dan eens voor"));
        }
        // A target is a display name or a path of this server, never another address.
        if let Some(target) = item.get("target") {
            match target.as_str() {
                None => errs.push(format!("menu '{id}': doel van '{key}' moet tekst zijn")),
                Some(t) if t.starts_with('/') || t.contains(':') => {
                    if let Err(why) = crate::hmi_web::check_url(t) {
                        errs.push(format!("menu '{id}', knop '{key}': {why}"));
                    } else if !t.starts_with('/') {
                        errs.push(format!(
                            "menu '{id}', knop '{key}': alleen een beeld of een scherm van deze server (/…)"
                        ));
                    }
                }
                Some(_) => {}
            }
        }
        if let Some(role) = item.get("for") {
            if !matches!(role.as_str(), Some("" | "operator" | "engineer")) {
                errs.push(format!("menu '{id}', knop '{key}': onbekend recht {role}"));
            }
        }
        if let Some(objects) = item.get("objects") {
            if !objects
                .as_array()
                .is_some_and(|l| l.iter().all(Value::is_string))
            {
                errs.push(format!(
                    "menu '{id}', knop '{key}': 'objects' moet een lijst met namen zijn"
                ));
            }
        }
        if let Some(below) = item.get("items") {
            check_items(id, below, level + 1, ids, errs);
        }
    }
}

async fn menu_js(State(st): State<St>, headers: HeaderMap) -> Response {
    if let Err(r) = require(&st, &headers, Role::Viewer) {
        return r;
    }
    (
        [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
        include_str!("../web/hmi-menu.js"),
    )
        .into_response()
}

async fn edit_menu_js(State(st): State<St>, headers: HeaderMap) -> Response {
    if let Err(r) = require(&st, &headers, Role::Engineer) {
        return r;
    }
    (
        [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
        include_str!("../web/hmi-edit-menu.js"),
    )
        .into_response()
}

#[cfg(test)]
mod tests {
    use super::check;
    use serde_json::json;

    fn errors(items: serde_json::Value) -> Vec<String> {
        let mut errs = Vec::new();
        check("menu1", &json!({ "items": items }), &mut errs);
        errs
    }

    #[test]
    fn accepts_three_levels() {
        let ok = json!([
            { "id": "m1", "text": "Area 1", "target": "Area1", "items": [
                { "id": "m2", "text": "Line 1", "objects": ["TA100100"], "items": [
                    { "id": "m3", "text": "Step 1", "target": "Step1", "for": "operator" } ] } ] },
            { "id": "m4", "text": "Alarms", "target": "/alarms?view=history", "for": "" } ]);
        assert_eq!(errors(ok), Vec::<String>::new());
        assert_eq!(errors(json!([])), Vec::<String>::new());
    }

    #[test]
    fn refuses_wrong_buttons() {
        for bad in [
            json!({}),
            json!([{ "text": "no id" }]),
            json!([{ "id": "m1" }, { "id": "m2", "items": [{ "id": "m1" }] }]),
            json!([{ "id": "m1", "target": "javascript:alert(1)" }]),
            json!([{ "id": "m1", "target": "https://other.example/" }]),
            json!([{ "id": "m1", "target": "//other.example/" }]),
            json!([{ "id": "m1", "target": 5 }]),
            json!([{ "id": "m1", "for": "boss" }]),
            json!([{ "id": "m1", "objects": "TA100100" }]),
            json!([{ "id": "a", "items": [{ "id": "b", "items": [{ "id": "c", "items": [{ "id": "d" }] }] }] }]),
        ] {
            assert_eq!(
                errors(bad.clone()).len(),
                1,
                "{bad}: {:?}",
                errors(bad.clone())
            );
        }
    }
}
