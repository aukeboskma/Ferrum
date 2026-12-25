//! Drawing settings of an object that hold on every display, such as the lines inside a
//! block-style valve and the place of its tag name (see `web/hmi-valve.js`).
//!
//! | Route                    | Role     | Purpose                                         |
//! |--------------------------|----------|-------------------------------------------------|
//! | `GET /hmi/valve.js`      | viewer   | Drawing and settings panel of the valve         |
//! | `GET /api/hmi/objects`   | viewer   | Settings of all objects                         |
//! | `POST /api/hmi/objects`  | engineer | Store the settings of one or more objects; audited |
//!
//! The table has its own entry (`hmi_object`) in `skipper_schema`.

use crate::api::{require, ApiState};
use crate::auth::Role;
use axum::extract::State;
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use skipper_audit::{AuditEvent, Category};
use std::collections::BTreeMap;
use std::sync::Arc;
use tokio_postgres::Client;

type St = Arc<ApiState>;

/// Most objects in one request (an import of a whole plant is split by the caller).
const MAX_OBJECTS: usize = 5000;

const SCHEMA: &str = "
    CREATE TABLE hmi_object (
        object    text PRIMARY KEY,
        config    jsonb NOT NULL,
        saved_by  text NOT NULL,
        saved_at  timestamptz NOT NULL DEFAULT now()
    );
    COMMENT ON TABLE hmi_object IS 'How an object is drawn on every display (valve lines, tag name place)';
";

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
    let done = tx
        .query_opt(
            "SELECT 1 FROM skipper_schema WHERE component = 'hmi_object' AND version = 1",
            &[],
        )
        .await?;
    if done.is_none() {
        tx.batch_execute(SCHEMA).await?;
        tx.execute(
            "INSERT INTO skipper_schema (component, version) VALUES ('hmi_object', 1)",
            &[],
        )
        .await?;
    }
    tx.commit().await
}

/// Settings of one valve, with the bit values of the valve faceplate.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ObjectConfig {
    /// Lines drawn when activated: sum of 1..512.
    pub open: u16,
    /// Lines drawn when deactivated: sum of 1..512.
    pub closed: u16,
    /// "Utility type": sum of 1..128, 0 = a block with lines.
    #[serde(default)]
    pub utility: u8,
    /// Place of the tag name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub h: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub v: Option<i32>,
}

impl ObjectConfig {
    fn check(&self) -> Result<(), String> {
        if self.open > 1023 || self.closed > 1023 {
            return Err("poortwaarde moet tussen 0 en 1023 liggen".into());
        }
        if [self.h, self.v]
            .iter()
            .flatten()
            .any(|p| !(-2000..=2000).contains(p))
        {
            return Err("plek van de tagnaam moet tussen -2000 en 2000 liggen".into());
        }
        Ok(())
    }
}

pub fn routes() -> Router<St> {
    Router::new()
        .route("/hmi/valve.js", get(valve_js))
        .route("/api/hmi/objects", get(list).post(save))
}

fn err(status: StatusCode, msg: impl Into<String>) -> Response {
    (status, Json(json!({ "errors": [msg.into()] }))).into_response()
}

fn db_err(e: tokio_postgres::Error) -> Response {
    err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string())
}

async fn client(st: &ApiState) -> Result<Client, Response> {
    let Some(conn) = &st.config_conn else {
        return Err(err(
            StatusCode::SERVICE_UNAVAILABLE,
            "geen configuratiedatabase ([config_db]) ingesteld",
        ));
    };
    let mut c = skipper_historian::connect(conn)
        .await
        .map_err(|e| err(StatusCode::SERVICE_UNAVAILABLE, e.to_string()))?;
    migrate(&mut c).await.map_err(db_err)?;
    Ok(c)
}

async fn valve_js(State(st): State<St>, headers: HeaderMap) -> Response {
    if let Err(r) = require(&st, &headers, Role::Viewer) {
        return r;
    }
    (
        [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
        include_str!("../web/hmi-valve.js"),
    )
        .into_response()
}

async fn list(State(st): State<St>, headers: HeaderMap) -> Response {
    if let Err(r) = require(&st, &headers, Role::Viewer) {
        return r;
    }
    let c = match client(&st).await {
        Ok(c) => c,
        Err(r) => return r,
    };
    match c.query("SELECT object, config FROM hmi_object", &[]).await {
        Ok(rows) => {
            let scope = crate::roles::Scope::asking(&st, &headers);
            let objects: serde_json::Map<String, Value> = rows
                .iter()
                .filter(|r| scope.sees(r.get(0)))
                .map(|r| (r.get(0), r.get(1)))
                .collect();
            Json(json!({ "objects": objects })).into_response()
        }
        Err(e) => db_err(e),
    }
}

#[derive(Deserialize)]
struct SaveReq {
    objects: BTreeMap<String, ObjectConfig>,
}

async fn save(State(st): State<St>, headers: HeaderMap, Json(req): Json<SaveReq>) -> Response {
    let user = match require(&st, &headers, Role::Engineer) {
        Ok(u) => u,
        Err(r) => return r,
    };
    if req.objects.len() > MAX_OBJECTS {
        return err(
            StatusCode::PAYLOAD_TOO_LARGE,
            format!("maximaal {MAX_OBJECTS} objecten per keer"),
        );
    }
    match save_objects(&st, &user, &req.objects).await {
        Ok(saved) => Json(json!({ "saved": saved })).into_response(),
        Err(r) => r,
    }
}

/// Check and store settings in one transaction and audit every changed object under `user`.
/// Returns the number of changed objects; when one is invalid, nothing is stored. The caller
/// checks the role.
pub async fn save_objects(
    st: &ApiState,
    user: &str,
    objects: &BTreeMap<String, ObjectConfig>,
) -> Result<usize, Response> {
    let mut errs = Vec::new();
    for (name, cfg) in objects {
        if name.trim().is_empty() || name.len() > 200 {
            errs.push("objectnaam ontbreekt of is te lang".to_string());
        }
        if let Err(e) = cfg.check() {
            errs.push(format!("{name}: {e}"));
        }
    }
    if !errs.is_empty() {
        return Err((
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(json!({ "errors": errs })),
        )
            .into_response());
    }
    let mut c = client(st).await?;
    let events = store(&mut c, user, objects).await.map_err(db_err)?;
    let saved = events.len();
    st.audit.record_many(events).await;
    Ok(saved)
}

/// Write what changed, all or nothing; returns one audit event per changed object.
async fn store(
    c: &mut Client,
    user: &str,
    objects: &BTreeMap<String, ObjectConfig>,
) -> Result<Vec<AuditEvent>, tokio_postgres::Error> {
    let tx = c.transaction().await?;
    let mut events = Vec::new();
    for (name, cfg) in objects {
        let new = json!(cfg);
        let old: Option<Value> = tx
            .query_opt(
                "SELECT config FROM hmi_object WHERE object = $1 FOR UPDATE",
                &[name],
            )
            .await?
            .map(|r| r.get(0));
        if old.as_ref() == Some(&new) {
            continue;
        }
        tx.execute(
            "INSERT INTO hmi_object (object, config, saved_by) VALUES ($1, $2, $3)
             ON CONFLICT (object) DO UPDATE
             SET config = EXCLUDED.config, saved_by = EXCLUDED.saved_by, saved_at = now()",
            &[name, &new, &user],
        )
        .await?;
        events.push(
            AuditEvent::new(Category::Engineering, "hmi_object", user)
                .object(name.clone())
                .change(old, Some(new)),
        );
    }
    tx.commit().await?;
    Ok(events)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checks_the_bit_ranges() {
        let c = |open, h| ObjectConfig {
            open,
            closed: 170,
            utility: 0,
            h,
            v: h,
        };
        assert!(c(1023, Some(5)).check().is_ok());
        assert!(c(1024, None).check().is_err());
        assert!(c(0, Some(9999)).check().is_err());
    }

    #[test]
    fn unset_name_place_stays_out_of_the_json() {
        let r: Result<ObjectConfig, _> = serde_json::from_value(json!({ "open": 3, "closed": 0 }));
        let c = r.unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(json!(c), json!({ "open": 3, "closed": 0, "utility": 0 }));
        let bad: Result<ObjectConfig, _> =
            serde_json::from_value(json!({ "open": 3, "closed": 0, "script": "x" }));
        assert!(bad.is_err());
    }
}
