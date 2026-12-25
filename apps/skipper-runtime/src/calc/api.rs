//! Formulas in the trend tool.
//!
//! | Route                       | Role     | What                                            |
//! |-----------------------------|----------|-------------------------------------------------|
//! | `GET /trend-calc.js`        | viewer   | The formula window of the trend tool            |
//! | `POST /api/trend/calc`      | viewer   | A formula as a pen, calculated for this request |
//! | `POST /api/trend/calc/save` | engineer | Keep a formula as a calculated tag; audited     |

use super::store;
use crate::api::{require, ApiState};
use crate::auth::Role;
use crate::eng::{audit_saved, engineer, fail};
use crate::roles::Scope;
use axum::extract::State;
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::json;
use skipper_analytics::time::{grid, SECOND};
use skipper_analytics::{Formula, Outcome, Series};
use skipper_config::Changes;
use skipper_core::DataType;
use skipper_model::{
    Attribute, AttributeOverride, Calc, EquipmentLevel, Instance, TagRole, Template,
};
use std::collections::BTreeMap;
use std::sync::Arc;
use tokio::sync::Semaphore;

type St = Arc<ApiState>;

/// Different tags in one formula.
const MAX_TAGS: usize = 16;
/// Stored values for one request, over all its tags.
const MAX_VALUES: usize = store::MAX_VALUES;
/// Requests that read a whole period at the same time.
static BUSY: Semaphore = Semaphore::const_new(2);

/// Template of the objects that are made from the trend tool.
pub const TEMPLATE: &str = "Calculation";
/// Its attribute.
pub const ATTRIBUTE: &str = "Value";
/// The same for a condition that gives events.
pub const EVENT_TEMPLATE: &str = "EventCondition";
pub const EVENT_ATTRIBUTE: &str = "Active";

pub fn routes() -> Router<St> {
    Router::new()
        .route("/trend-calc.js", get(script))
        .route("/api/trend/calc", post(calculate))
        .route("/api/trend/calc/save", post(save))
        .merge(super::page::routes())
        .merge(super::events_page::routes())
}

async fn script(State(st): State<St>, headers: HeaderMap) -> Response {
    if let Err(r) = require(&st, &headers, Role::Viewer) {
        return r;
    }
    (
        [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
        include_str!("../../web/trend-calc.js"),
    )
        .into_response()
}

#[derive(Deserialize)]
struct Ask {
    formula: String,
    from: DateTime<Utc>,
    to: DateTime<Utc>,
    /// Plot width in pixels: that many results.
    #[serde(default = "default_width")]
    width: u32,
}

fn default_width() -> u32 {
    1200
}

pub(super) fn refuse(msg: impl Into<String>) -> Response {
    (
        StatusCode::UNPROCESSABLE_ENTITY,
        Json(json!({ "errors": [msg.into()] })),
    )
        .into_response()
}

pub(super) fn away(e: tokio_postgres::Error) -> Response {
    (StatusCode::SERVICE_UNAVAILABLE, e.to_string()).into_response()
}

/// The answer looks like a pen of `GET /api/trend/data`.
async fn calculate(State(st): State<St>, headers: HeaderMap, Json(q): Json<Ask>) -> Response {
    if let Err(r) = require(&st, &headers, Role::Viewer) {
        return r;
    }
    if q.to <= q.from {
        return refuse("to must be after from");
    }
    let formula = match Formula::parse(&q.formula) {
        Ok(f) => f,
        Err(e) => return refuse(e.to_string()),
    };
    let scope = Scope::asking(&st, &headers);
    if let Some(t) = formula.tags().iter().find(|t| !scope.sees_tag(t)) {
        return refuse(crate::trend::not_visible(t));
    }
    match points(&st, formula, &q).await {
        Ok((step, list)) => {
            let ms = |t: i64| t.div_euclid(1000);
            // A line holds until the next point, so equal ones in between say nothing.
            let mut points: Vec<serde_json::Value> = Vec::new();
            let mut last: Option<Outcome> = None;
            for (t, o) in &list {
                if last != Some(*o) {
                    points.push(json!({ "t": ms(*t), "v": o.value, "s": null, "g": o.value.is_some() && !o.uncertain }));
                    last = Some(*o);
                }
            }
            Json(json!({
                "from": q.from.timestamp_millis(),
                "to": q.to.timestamp_millis(),
                "step_ms": ms(step),
                "series": {
                    "mode": "raw", "text": false, "truncated": false, "before": null,
                    "count": list.len(), "points": points,
                },
            }))
            .into_response()
        }
        Err(r) => r,
    }
}

/// The results over the window, and the time between them.
async fn points(
    st: &ApiState,
    formula: Formula,
    q: &Ask,
) -> Result<(i64, Vec<(i64, Outcome)>), Response> {
    let names: Vec<&str> = formula.tags().iter().map(String::as_str).collect();
    if names.len() > MAX_TAGS {
        return Err(refuse(format!(
            "a formula has at most {MAX_TAGS} tags here"
        )));
    }
    let c = skipper_historian::connect(&st.historian_conn)
        .await
        .map_err(away)?;
    let ids = store::ids(&c, &names).await.map_err(away)?;
    if let Some(n) = names.iter().find(|n| !ids.contains_key(**n)) {
        return Err(refuse(format!("tag `{n}` is not in the history")));
    }
    for n in &names {
        let last = skipper_historian::reader::last_before(&c, n, q.to)
            .await
            .map_err(away)?;
        if last.is_some_and(|l| l.value_text.is_some()) {
            return Err(refuse(format!("tag `{n}` is a text, not a number")));
        }
    }
    let (from, to) = (
        q.from.timestamp_micros(),
        q.to.min(Utc::now()).timestamp_micros(),
    );
    let width = i64::from(q.width.clamp(100, 4000));
    // Whole seconds, so that the results stay where they are when the window moves.
    let step = ((q.to.timestamp_micros() - from) / width).max(SECOND);
    let step = (step + SECOND - 1) / SECOND * SECOND;
    let at: Vec<i64> = grid(from - step, to, step).collect();
    let _one = BUSY.acquire().await;
    let mut series = Vec::with_capacity(names.len());
    let mut total = 0;
    for (n, back) in names.iter().zip(formula.back()) {
        let id = ids[*n];
        let first = from - step - back;
        let rows = if *back == 0 {
            store::sampled(&c, id, &at).await
        } else {
            store::read(&c, &[(id, first)], to, true)
                .await
                .map(|mut r| r.remove(&id).unwrap_or_default())
        }
        .map_err(away)?;
        total += rows.len();
        if total > MAX_VALUES {
            return Err(refuse(
                "too many stored values for this period: choose a shorter one, in the trend or in the formula",
            ));
        }
        let silences = store::silences(&c, first, to).await;
        let mut s = Series::default();
        store::fill(&mut s, &rows, &silences);
        series.push(s);
    }
    let tz = super::zone();
    tokio::task::spawn_blocking(move || {
        let refs: Vec<&Series> = series.iter().collect();
        let list = at
            .iter()
            .map(|t| (*t, formula.eval(*t, tz, &refs)))
            .collect();
        (step, list)
    })
    .await
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response())
}

#[derive(Deserialize)]
struct Keep {
    /// Of the new object; the tag becomes `<name>.Value`, or `<name>.Active` for events.
    name: String,
    #[serde(flatten)]
    calc: Calc,
    #[serde(default)]
    unit: Option<String>,
    #[serde(default)]
    description: String,
}

fn template() -> Template {
    let mut value = Attribute::new(ATTRIBUTE, DataType::Real);
    value.historize = true;
    value.description = "Result of the formula of this object".into();
    let mut t = Template::new(TEMPLATE, EquipmentLevel::ControlModule).attr(value);
    t.description = "Calculated value, made in the trend tool".into();
    t
}

fn event_template() -> Template {
    let mut active = Attribute::new(EVENT_ATTRIBUTE, DataType::Bool);
    active.historize = true;
    active.role = Some(TagRole::Digital);
    active.description = "The condition of this object is true".into();
    let mut t = Template::new(EVENT_TEMPLATE, EquipmentLevel::ControlModule).attr(active);
    t.description = "Condition that gives events, made in the trend tool".into();
    t
}

async fn save(State(st): State<St>, headers: HeaderMap, Json(k): Json<Keep>) -> Response {
    let (user, store) = match engineer(&st, &headers) {
        Ok(x) => x,
        Err(r) => return r,
    };
    let model = match store.configured().await {
        Ok(m) => m,
        Err(e) => return fail(e),
    };
    let name = k.name.trim().to_string();
    if model.instances.iter().any(|i| i.name == name) {
        return refuse(format!("object `{name}` exists already"));
    }
    let mut changes = Changes::default();
    let (template, attribute) = match k.calc.event {
        Some(_) => (event_template(), EVENT_ATTRIBUTE),
        None => (template(), ATTRIBUTE),
    };
    let mut object = Instance::new(&name, &template.name);
    if !model.templates.iter().any(|t| t.name == template.name) {
        changes.templates.push(template);
    }
    object.description = k.description.trim().to_string();
    let own = AttributeOverride {
        calc: Some(k.calc),
        unit: k
            .unit
            .map(|u| u.trim().to_string())
            .filter(|u| !u.is_empty()),
        description: (!object.description.is_empty()).then(|| object.description.clone()),
        ..Default::default()
    };
    object.overrides = BTreeMap::from([(attribute.to_string(), own)]);
    changes.instances.push(object);
    match store.save(&changes, &user, None).await {
        Ok(saved) => {
            audit_saved(&st, &saved, &user, None).await;
            Json(json!({ "tag": format!("{name}.{attribute}"), "saved": saved })).into_response()
        }
        Err(e) => fail(e),
    }
}
