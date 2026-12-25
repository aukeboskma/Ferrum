//! Theme colours of the process displays: one colour per meaning, e.g. `active`.
//!
//! | Route               | Role     | What                                            |
//! |---------------------|----------|-------------------------------------------------|
//! | `GET /hmi/theme.js` | viewer   | The names and defaults, with the colours in use |
//! | `GET /hmi/edit-theme.js` | engineer | Editor: choose, change and convert colours |
//! | `GET /api/theme`    | viewer   | The colours that differ from the defaults       |
//! | `PUT /api/theme`    | engineer | Replace them; audited                           |
//!
//! A display refers to a colour as `@active`. The names and defaults are in
//! `web/hmi-theme.js`; the configuration database only has what an engineer changed or added,
//! with an own entry (`theme`) in `skipper_schema`. Every node reads it every
//! [`crate::users::REFRESH`] and tells its screens about a change.

use crate::api::{require, ApiState, Live};
use crate::auth::Role;
use axum::extract::State;
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use serde_json::json;
use skipper_audit::{AuditEvent, Category};
use std::collections::BTreeMap;
use std::sync::{Arc, RwLock};
use tokio_postgres::Client;
use tracing::warn;

type St = Arc<ApiState>;

/// Name to `#rrggbb`.
pub type Colors = BTreeMap<String, String>;

const MAX_COLORS: usize = 100;

/// The colours in use on this node.
#[derive(Default)]
pub struct Current(RwLock<Arc<Colors>>);

impl Current {
    fn get(&self) -> Arc<Colors> {
        self.0.read().map(|c| c.clone()).unwrap_or_default()
    }
}

fn check(colors: &Colors) -> Result<(), &'static str> {
    if colors.len() > MAX_COLORS {
        return Err("at most 100 colors");
    }
    let name = |n: &str| {
        n.len() <= 30
            && n.starts_with(|c: char| c.is_ascii_lowercase())
            && n.bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
    };
    if !colors.keys().all(|n| name(n)) {
        return Err("a name has a-z, 0-9 and _, starts with a letter, at most 30 characters");
    }
    let color = |c: &str| {
        c.strip_prefix('#')
            .is_some_and(|h| h.len() == 6 && h.bytes().all(|b| b.is_ascii_hexdigit()))
    };
    if !colors.values().all(|c| color(c)) {
        return Err("a color is #rrggbb");
    }
    Ok(())
}

pub async fn migrate(client: &mut Client) -> Result<(), tokio_postgres::Error> {
    let tx = client.transaction().await?;
    tx.execute("SELECT pg_advisory_xact_lock(7_202_641)", &[])
        .await?;
    tx.batch_execute(
        "CREATE TABLE IF NOT EXISTS skipper_schema (
            component  text NOT NULL,
            version    integer NOT NULL,
            applied_at timestamptz NOT NULL DEFAULT now(),
            PRIMARY KEY (component, version)
        );
        CREATE TABLE IF NOT EXISTS theme (
            only_row   boolean PRIMARY KEY DEFAULT true CHECK (only_row),
            colors     jsonb NOT NULL,
            changed_at timestamptz NOT NULL DEFAULT now(),
            changed_by text NOT NULL
        );
        COMMENT ON TABLE theme IS 'Colours of the process displays per meaning';
        INSERT INTO skipper_schema (component, version) VALUES ('theme', 1)
            ON CONFLICT DO NOTHING;",
    )
    .await?;
    tx.commit().await
}

async fn connect(conn: &str) -> anyhow::Result<Client> {
    let mut c = skipper_historian::connect(conn).await?;
    migrate(&mut c).await?;
    Ok(c)
}

async fn read(c: &Client) -> anyhow::Result<Colors> {
    let row = c.query_opt("SELECT colors FROM theme", &[]).await?;
    let colors = match row {
        Some(r) => serde_json::from_value(r.get(0))?,
        None => Colors::new(),
    };
    check(&colors).map_err(anyhow::Error::msg)?;
    Ok(colors)
}

/// Use `colors` from now on, and tell the open screens when they differ.
fn apply(live: &Live, colors: Colors) {
    if *live.theme.get() != colors {
        let msg = json!({ "theme": colors }).to_string();
        if let Ok(mut c) = live.theme.0.write() {
            *c = Arc::new(colors);
        }
        let _ = live.alarm_feed.tx.send(msg.into());
    }
}

pub fn spawn_refresh(st: St) {
    let Some(conn) = st.config_conn.clone() else {
        return;
    };
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(crate::users::REFRESH);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let mut client: Option<Client> = None;
        let mut warned = false;
        loop {
            tick.tick().await;
            let result = async {
                let c = match client.take().filter(|c| !c.is_closed()) {
                    Some(c) => c,
                    None => connect(&conn).await?,
                };
                let colors = read(&c).await?;
                anyhow::Ok((c, colors))
            }
            .await;
            match result {
                Ok((c, colors)) => {
                    client = Some(c);
                    apply(&st.live, colors);
                    warned = false;
                }
                Err(e) if !warned => {
                    warn!(error = %e, "theme colours not read; the last known ones stay");
                    warned = true;
                }
                Err(_) => {}
            }
        }
    });
}

pub fn routes() -> Router<St> {
    Router::new()
        .route("/hmi/theme.js", get(script))
        .route("/hmi/edit-theme.js", get(edit_script))
        .route("/api/theme", get(list).put(save))
}

/// The colours come with the script, so that a display never shows other colours first.
async fn script(State(st): State<St>, headers: HeaderMap) -> Response {
    if let Err(r) = require(&st, &headers, Role::Viewer) {
        return r;
    }
    let colors = json!(st.live.theme.get().as_ref());
    let js = include_str!("../web/hmi-theme.js");
    (
        [
            (header::CONTENT_TYPE, "text/javascript; charset=utf-8"),
            (header::CACHE_CONTROL, "no-store"),
        ],
        format!("{js}\nwindow.SkipperTheme.set({colors});\n"),
    )
        .into_response()
}

async fn edit_script(State(st): State<St>, headers: HeaderMap) -> Response {
    if let Err(r) = require(&st, &headers, Role::Engineer) {
        return r;
    }
    (
        [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
        include_str!("../web/hmi-edit-theme.js"),
    )
        .into_response()
}

async fn list(State(st): State<St>, headers: HeaderMap) -> Response {
    if let Err(r) = require(&st, &headers, Role::Viewer) {
        return r;
    }
    Json(st.live.theme.get().as_ref()).into_response()
}

async fn save(State(st): State<St>, headers: HeaderMap, Json(new): Json<Colors>) -> Response {
    let user = match require(&st, &headers, Role::Engineer) {
        Ok(u) => u,
        Err(r) => return r,
    };
    if let Err(e) = check(&new) {
        return (StatusCode::BAD_REQUEST, e).into_response();
    }
    let Some(conn) = &st.config_conn else {
        let e = "no configuration database ([config_db]) configured";
        return (StatusCode::SERVICE_UNAVAILABLE, e).into_response();
    };
    let stored = async {
        let c = connect(conn).await?;
        c.execute(
            "INSERT INTO theme (colors, changed_by) VALUES ($1, $2)
             ON CONFLICT (only_row) DO UPDATE
                SET colors = $1, changed_by = $2, changed_at = now()",
            &[&json!(new), &user],
        )
        .await?;
        anyhow::Ok(())
    }
    .await;
    if let Err(e) = stored {
        return (StatusCode::SERVICE_UNAVAILABLE, e.to_string()).into_response();
    }
    let old = st.live.theme.get();
    apply(&st.live, new.clone());
    st.audit
        .record(
            AuditEvent::new(Category::Engineering, "theme_changed", &user)
                .details(json!({ "from": old.as_ref(), "to": new })),
        )
        .await;
    Json(json!({ "ok": true })).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_colors() {
        let ok = |n: &str, c: &str| check(&Colors::from([(n.into(), c.into())])).is_ok();
        assert!(ok("active", "#52a56d"));
        assert!(ok("product_2", "#ABCDEF"));
        assert!(!ok("Active", "#52a56d"));
        assert!(!ok("", "#52a56d"));
        assert!(!ok("a:red;}", "#52a56d"));
        assert!(!ok("active", "red;}"));
        assert!(!ok("active", "#52a56"));
    }
}
