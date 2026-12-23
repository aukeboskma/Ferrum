//! Heavy load on the simulated PLCs, switched by an engineer, with the figures that show
//! how the server copes. Only in a simulation environment, see [`crate::simplc::load`].
//!
//! | Route                       | Role     | What                                          |
//! |-----------------------------|----------|-----------------------------------------------|
//! | `GET /simulation`           | viewer   | The screen                                    |
//! | `GET /api/simulation/load`  | viewer   | Load that runs, counters and use per core     |
//! | `POST /api/simulation/load` | engineer | Start (settings) or stop (`null`); audited    |

use crate::api::{require, ApiState};
use crate::auth::Role;
use crate::simplc::load::{Settings, MAX_MINUTES};
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use serde_json::json;
use skipper_audit::{AuditEvent, Category};
use std::sync::atomic::Ordering::Relaxed;
use std::sync::Arc;

type St = Arc<ApiState>;

pub fn routes() -> Router<St> {
    Router::new()
        .route("/simulation", get(page))
        .route("/api/simulation/load", get(status).post(switch))
}

async fn page(State(st): State<St>, headers: HeaderMap) -> Response {
    if let Err(r) = require(&st, &headers, Role::Viewer) {
        return r;
    }
    Html(include_str!("../web/simulation.html")).into_response()
}

/// Busy and total time of each core since the server started, from `/proc/stat`. The
/// screen takes the difference between two answers. Empty where that file does not exist.
fn cores(stat: &str) -> Vec<(u64, u64)> {
    stat.lines()
        .filter_map(|l| {
            let mut f = l.split_ascii_whitespace();
            // "cpu" without a number is the sum of all cores.
            f.next()?
                .strip_prefix("cpu")
                .filter(|n| !n.is_empty())?
                .parse::<u32>()
                .ok()?;
            // user, nice, system, idle, iowait, irq, softirq, steal
            let t: Vec<u64> = f.take(8).filter_map(|v| v.parse().ok()).collect();
            let total = t.iter().sum::<u64>();
            Some((total - t.get(3)? - t.get(4)?, total))
        })
        .collect()
}

async fn status(State(st): State<St>, headers: HeaderMap) -> Response {
    if let Err(r) = require(&st, &headers, Role::Viewer) {
        return r;
    }
    let l = &st.live;
    let historian = l.diagnostics.historian.get().map(|h| {
        let h = h.borrow();
        json!({ "connected": h.connected, "written": h.written, "buffered": h.buffered,
                "dropped": h.dropped, "spool_bytes": h.spool_bytes })
    });
    let overruns: u64 = l
        .drivers
        .read()
        .map(|d| d.values().map(|d| d.status().borrow().overruns).sum())
        .unwrap_or_default();
    // One read of a small file in memory, no disk.
    let cores = cores(&std::fs::read_to_string("/proc/stat").unwrap_or_default());
    Json(json!({
        "simulation": l.simulation,
        "can_switch": l.simulation && require(&st, &headers, Role::Engineer).is_ok(),
        "run": l.load.current(),
        "max_minutes": MAX_MINUTES,
        "ts_ms": chrono::Utc::now().timestamp_millis(),
        "tags": l.tags.read().map(|t| t.len()).unwrap_or_default(),
        "changes": l.changes.load(Relaxed),
        "overruns": overruns,
        "historian": historian,
        "cores": cores,
    }))
    .into_response()
}

async fn switch(
    State(st): State<St>,
    headers: HeaderMap,
    Json(settings): Json<Option<Settings>>,
) -> Response {
    let user = match require(&st, &headers, Role::Engineer) {
        Ok(u) => u,
        Err(r) => return r,
    };
    if !st.live.simulation {
        return (StatusCode::CONFLICT, "only in a simulation environment").into_response();
    }
    if settings.is_some_and(|s| !s.valid()) {
        return (
            StatusCode::BAD_REQUEST,
            format!("percent must be 1 to 100 and minutes 1 to {MAX_MINUTES}"),
        )
            .into_response();
    }
    let action = match settings {
        Some(s) => {
            st.live.load.start(s);
            "simulation_load_start"
        }
        None => {
            st.live.load.stop();
            "simulation_load_stop"
        }
    };
    st.audit
        .record(
            AuditEvent::new(Category::Engineering, action, user)
                .object("simulation")
                .details(json!(settings)),
        )
        .await;
    status(State(st), headers).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{headers, state};

    #[test]
    fn busy_time_per_core() {
        let s = "cpu  30 0 30 140 0 0 0 0 0 0\ncpu0 10 0 10 70 10 0 0 0 5 0\ncpu1 20 0 20 60 0 0 0 0 0 0\nintr 5\n";
        assert_eq!(cores(s), [(20, 100), (40, 100)]);
        assert!(cores("").is_empty());
    }

    #[tokio::test]
    async fn refused_outside_a_simulation_and_for_viewers() {
        let st = state(String::new());
        let on = Json(Some(Settings {
            percent: 100,
            minutes: 5,
            alarms: false,
        }));
        let r = switch(State(st.clone()), headers("viewer"), on).await;
        assert_eq!(r.status(), StatusCode::FORBIDDEN);
        let r = switch(State(st.clone()), headers("engineer"), on).await;
        assert_eq!(r.status(), StatusCode::CONFLICT);
        assert!(st.live.load.current().is_none());
    }
}
