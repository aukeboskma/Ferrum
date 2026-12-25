//! Whether operators can shelve alarms at all. Standard is no.
//!
//! | Route                      | Role     | What                                         |
//! |----------------------------|----------|----------------------------------------------|
//! | `GET /api/alarms/shelving` | viewer   | `{"on": bool}`                               |
//! | `PUT /api/alarms/shelving` | engineer | Switch it on or off; audited                 |
//!
//! The switch is in the configuration database, with an own entry (`alarm_shelving`) in
//! `skipper_schema`. Every node reads it every [`crate::users::REFRESH`] and tells its
//! screens about a change.
//!
//! Off also ends the shelving of every alarm: without the list of shelved alarms nobody
//! would see that they are hidden. Each node does that for its own alarms, every time it
//! reads that the switch is off, so also after a restart or a switch-over. While the switch
//! cannot be read, the last known position stays and nothing comes off the shelf.

use super::is_standby;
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
use std::sync::atomic::Ordering;
use std::sync::Arc;
use tokio_postgres::Client;
use tracing::{info, warn};

type St = Arc<ApiState>;

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
struct Switch {
    on: bool,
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
        CREATE TABLE IF NOT EXISTS alarm_shelving (
            only_row   boolean PRIMARY KEY DEFAULT true CHECK (only_row),
            enabled    boolean NOT NULL,
            changed_at timestamptz NOT NULL DEFAULT now(),
            changed_by text NOT NULL
        );
        COMMENT ON TABLE alarm_shelving IS 'Can operators shelve alarms? No row: no';
        INSERT INTO skipper_schema (component, version) VALUES ('alarm_shelving', 1)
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

/// The switch, and who set it.
async fn read(c: &Client) -> anyhow::Result<(bool, Option<String>)> {
    let row = c
        .query_opt("SELECT enabled, changed_by FROM alarm_shelving", &[])
        .await?;
    Ok(row.map_or((false, None), |r| (r.get(0), Some(r.get(1)))))
}

/// Use this position from now on, and tell the open screens when it differs. Returns how
/// many alarms came off the shelf; `by` is who switched it off.
fn apply(live: &Live, on: bool, by: Option<&str>) -> usize {
    if live.alarm_feed.shelving.swap(on, Ordering::Relaxed) != on {
        let msg = json!({ "shelving": on }).to_string();
        let _ = live.alarm_feed.tx.send(msg.into());
    }
    // A screen server has a copy: the node that has the alarms ends it there too. A standby
    // server does this when it becomes active.
    if on || live.screen.get().is_some() || is_standby(live) {
        return 0;
    }
    let ended = live.alarms.lock().map(|mut e| e.end_shelves(by));
    let ended = ended.unwrap_or_default();
    let count = ended.len();
    if count > 0 {
        info!(
            count,
            "shelving of alarms is off: shelved alarms are back in the list"
        );
    }
    live.emit(ended);
    count
}

pub fn spawn_refresh(st: St) {
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(crate::users::REFRESH);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let mut client: Option<Client> = None;
        let mut warned = false;
        loop {
            tick.tick().await;
            let Some(conn) = &st.config_conn else {
                // Nowhere to switch it on.
                apply(&st.live, false, None);
                continue;
            };
            let result = async {
                let c = match client.take().filter(|c| !c.is_closed()) {
                    Some(c) => c,
                    None => connect(conn).await?,
                };
                let switch = read(&c).await?;
                anyhow::Ok((c, switch))
            }
            .await;
            match result {
                Ok((c, (on, by))) => {
                    client = Some(c);
                    apply(&st.live, on, by.as_deref());
                    warned = false;
                }
                Err(e) if !warned => {
                    warn!(error = %e, "alarm shelving switch not read; the last known position stays");
                    warned = true;
                }
                Err(_) => {}
            }
        }
    });
}

pub fn routes() -> Router<St> {
    Router::new().route("/api/alarms/shelving", get(show).put(save))
}

async fn show(State(st): State<St>, headers: HeaderMap) -> Response {
    if let Err(r) = require(&st, &headers, Role::Viewer) {
        return r;
    }
    let on = st.live.alarm_feed.shelving();
    Json(Switch { on }).into_response()
}

async fn save(State(st): State<St>, headers: HeaderMap, Json(new): Json<Switch>) -> Response {
    let user = match require(&st, &headers, Role::Engineer) {
        Ok(u) => u,
        Err(r) => return r,
    };
    let Some(conn) = &st.config_conn else {
        let e = "no configuration database ([config_db]) configured";
        return (StatusCode::SERVICE_UNAVAILABLE, e).into_response();
    };
    let stored = async {
        let c = connect(conn).await?;
        let (old, _) = read(&c).await?;
        c.execute(
            "INSERT INTO alarm_shelving (enabled, changed_by) VALUES ($1, $2)
             ON CONFLICT (only_row) DO UPDATE
                SET enabled = $1, changed_by = $2, changed_at = now()",
            &[&new.on, &user],
        )
        .await?;
        anyhow::Ok(old)
    }
    .await;
    let old = match stored {
        Ok(old) => old,
        Err(e) => return (StatusCode::SERVICE_UNAVAILABLE, e.to_string()).into_response(),
    };
    apply(&st.live, new.on, Some(&user));
    if old != new.on {
        st.audit
            .record(
                AuditEvent::new(Category::Engineering, "alarm_shelving_changed", &user)
                    .details(json!({ "from": old, "to": new.on })),
            )
            .await;
    }
    Json(json!({ "ok": true })).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{Duration, Utc};
    use skipper_core::alarm::{AlarmDef, Condition};
    use skipper_core::{Sample, Value};

    /// A server with one active alarm that is shelved.
    fn shelved() -> Arc<Live> {
        let live = Live::new(false);
        let tag: Arc<str> = Arc::from("PV100101.Storing");
        let def = AlarmDef {
            name: "Storing".into(),
            condition: Condition::Equals { value: true },
            priority: 3,
            message: "Valve fault".into(),
            message_i18n: Default::default(),
            deadband: 0.0,
        };
        if let Ok(mut e) = live.alarms.lock() {
            e.set_definitions([(tag.clone(), vec![def])]);
            e.on_sample(&tag, &Sample::good(Value::Bool(true), Utc::now()));
            let until = Utc::now() + Duration::hours(1);
            assert!(e.shelve(&tag, "Storing", "auke", "test", until).is_some());
        }
        assert!(live.alarm_list().is_empty());
        live
    }

    #[test]
    fn off_until_someone_switches_it_on() {
        assert!(!Live::new(false).alarm_feed.shelving());
    }

    #[test]
    fn off_brings_shelved_alarms_back() {
        let live = shelved();
        let mut rx = live.alarm_tx.subscribe();
        assert_eq!(apply(&live, true, Some("jan")), 0);
        assert!(live.alarm_list().is_empty(), "on: it stays on the shelf");
        assert_eq!(apply(&live, false, Some("jan")), 1);
        assert_eq!(live.alarm_list().len(), 1);
        let t = rx.try_recv().unwrap_or_default();
        assert_eq!(t.len(), 1);
        assert_eq!(t[0].event, skipper_alarms::Event::Unshelved);
        assert_eq!(t[0].user.as_deref(), Some("jan"));
        assert_eq!(apply(&live, false, None), 0);
    }

    #[test]
    fn a_standby_server_leaves_them() {
        let live = shelved();
        if let Ok(mut r) = live.role.write() {
            *r = "standby";
        }
        assert_eq!(apply(&live, false, None), 0);
        if let Ok(mut r) = live.role.write() {
            *r = "active";
        }
        assert_eq!(apply(&live, false, None), 1);
    }
}
