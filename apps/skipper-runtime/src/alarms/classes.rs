//! Priority classes: which priorities (1 to 999) get which colour and name.
//!
//! | Route                     | Role     | What                                          |
//! |---------------------------|----------|-----------------------------------------------|
//! | `GET /api/alarms/classes` | viewer   | The classes, most urgent first                |
//! | `PUT /api/alarms/classes` | engineer | Replace them; audited                         |
//!
//! They are in the configuration database, with an own entry (`alarm_classes`) in
//! `skipper_schema`. Every node reads them every [`crate::users::REFRESH`] and tells its
//! screens about a change. Without a configuration database the standard classes apply.

use crate::api::{require, ApiState, Live};
use crate::auth::Role;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use serde_json::json;
use skipper_audit::{AuditEvent, Category};
use skipper_core::alarm::MAX_PRIORITY;
use std::sync::Arc;
use tokio_postgres::Client;
use tracing::warn;

type St = Arc<ApiState>;

const MAX_CLASSES: usize = 8;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Class {
    /// Last priority of the class; it starts after the previous class.
    pub to: u16,
    /// `#rrggbb`
    pub color: String,
    /// Own name, for example "Product safety". Empty: the screens show the range.
    #[serde(default)]
    pub name: String,
}

pub fn standard() -> Vec<Class> {
    [
        (250, "#d4202a"),
        (500, "#e8780c"),
        (750, "#e6c700"),
        (MAX_PRIORITY, "#2f6fb5"),
    ]
    .map(|(to, color)| Class {
        to,
        color: color.into(),
        name: String::new(),
    })
    .into()
}

fn check(list: &[Class]) -> Result<(), &'static str> {
    if list.is_empty() || list.len() > MAX_CLASSES {
        return Err("1 to 8 classes");
    }
    if list[0].to < 1 || list.windows(2).any(|w| w[0].to >= w[1].to) {
        return Err("the limits must go up");
    }
    if list.last().is_none_or(|c| c.to != MAX_PRIORITY) {
        return Err("the last class must end at 999");
    }
    let color = |c: &str| {
        c.strip_prefix('#')
            .is_some_and(|h| h.len() == 6 && h.bytes().all(|b| b.is_ascii_hexdigit()))
    };
    if !list.iter().all(|c| color(&c.color)) {
        return Err("a color is #rrggbb");
    }
    if list.iter().any(|c| c.name.chars().count() > 40) {
        return Err("a name has at most 40 characters");
    }
    Ok(())
}

/// The priorities of the classes with these numbers (1 = most urgent class).
pub fn priorities(list: &[Class], numbers: &[usize]) -> Vec<i16> {
    let mut from = 0;
    let mut out = Vec::new();
    for (i, c) in list.iter().enumerate() {
        if numbers.contains(&(i + 1)) {
            out.extend((from + 1..=c.to).filter_map(|p| i16::try_from(p).ok()));
        }
        from = c.to;
    }
    out
}

pub async fn migrate(client: &mut Client) -> Result<(), tokio_postgres::Error> {
    let tx = client.transaction().await?;
    tx.execute("SELECT pg_advisory_xact_lock(7_202_619)", &[])
        .await?;
    tx.batch_execute(
        "CREATE TABLE IF NOT EXISTS skipper_schema (
            component  text NOT NULL,
            version    integer NOT NULL,
            applied_at timestamptz NOT NULL DEFAULT now(),
            PRIMARY KEY (component, version)
        );
        CREATE TABLE IF NOT EXISTS alarm_class (
            only_row   boolean PRIMARY KEY DEFAULT true CHECK (only_row),
            classes    jsonb NOT NULL,
            changed_at timestamptz NOT NULL DEFAULT now(),
            changed_by text NOT NULL
        );
        COMMENT ON TABLE alarm_class IS 'Alarm priority classes: limits, colours and names';
        INSERT INTO skipper_schema (component, version) VALUES ('alarm_classes', 1)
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

async fn read(c: &Client) -> anyhow::Result<Vec<Class>> {
    let row = c.query_opt("SELECT classes FROM alarm_class", &[]).await?;
    let list = match row {
        Some(r) => serde_json::from_value(r.get(0))?,
        None => standard(),
    };
    check(&list).map_err(anyhow::Error::msg)?;
    Ok(list)
}

/// Use `list` from now on, and tell the open screens when it differs.
fn apply(live: &Live, list: Vec<Class>) {
    if *live.alarm_feed.classes() != list {
        let msg = json!({ "classes": list }).to_string();
        live.alarm_feed.set_classes(list);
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
                let list = read(&c).await?;
                anyhow::Ok((c, list))
            }
            .await;
            match result {
                Ok((c, list)) => {
                    client = Some(c);
                    apply(&st.live, list);
                    warned = false;
                }
                Err(e) if !warned => {
                    warn!(error = %e, "alarm classes not read; the last known ones stay");
                    warned = true;
                }
                Err(_) => {}
            }
        }
    });
}

pub fn routes() -> Router<St> {
    Router::new().route("/api/alarms/classes", get(list).put(save))
}

async fn list(State(st): State<St>, headers: HeaderMap) -> Response {
    if let Err(r) = require(&st, &headers, Role::Viewer) {
        return r;
    }
    Json(st.live.alarm_feed.classes().as_ref()).into_response()
}

async fn save(State(st): State<St>, headers: HeaderMap, Json(new): Json<Vec<Class>>) -> Response {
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
            "INSERT INTO alarm_class (classes, changed_by) VALUES ($1, $2)
             ON CONFLICT (only_row) DO UPDATE
                SET classes = $1, changed_by = $2, changed_at = now()",
            &[&json!(new), &user],
        )
        .await?;
        anyhow::Ok(())
    }
    .await;
    if let Err(e) = stored {
        return (StatusCode::SERVICE_UNAVAILABLE, e.to_string()).into_response();
    }
    let old = st.live.alarm_feed.classes();
    apply(&st.live, new.clone());
    st.audit
        .record(
            AuditEvent::new(Category::Engineering, "alarm_classes_changed", &user)
                .details(json!({ "from": old.as_ref(), "to": new })),
        )
        .await;
    Json(json!({ "ok": true })).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn limits_must_cover_the_scale() {
        assert_eq!(check(&standard()), Ok(()));
        let change = |f: fn(&mut Vec<Class>)| {
            let mut l = standard();
            f(&mut l);
            check(&l).is_err()
        };
        assert!(change(|l| l.clear()));
        assert!(change(|l| l[3].to = 900));
        assert!(change(|l| l[1].to = 250));
        assert!(change(|l| l[0].to = 0));
        assert!(change(|l| l[0].color = "red; }".into()));
    }

    #[test]
    fn priorities_of_a_class() {
        let p = priorities(&standard(), &[2, 4]);
        assert_eq!((p.first(), p.last()), (Some(&251), Some(&999)));
        assert!(p.contains(&500) && !p.contains(&501) && !p.contains(&250));
    }
}
