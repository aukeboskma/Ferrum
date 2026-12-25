//! Phase timeline of the trend tool: when a phase of a unit was active, from its state word.
//!
//! | Route                    | Role   | What                                                  |
//! |--------------------------|--------|-------------------------------------------------------|
//! | `GET /api/trend/phases`  | viewer | Active periods of the phases of some units            |
//!
//! A phase is found by its state tag in the historian: `<unit>_<phase>.State` (a phase
//! object) or `<unit>.<phase>_State` / `<unit>.<phase>_PL` (an attribute of the unit). The
//! state word has one bit per state (Idle 512, Running 1024, Complete 2048, Held 4096,
//! Aborted 8192, Stopped 16384; plus 128 while operated). A phase is active from the first
//! Running until it is neither Running nor Held; the state it then goes to is the result.
//! A period that was already running at the start of the window gets its real start from
//! the history before the window.

use crate::api::{require, ApiState};
use crate::auth::Role;
use crate::roles::Scope;
use axum::extract::{Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

type St = Arc<ApiState>;

const MAX_UNITS: usize = 16;
const MAX_SAMPLES: i64 = 20_000;

pub fn routes() -> Router<St> {
    Router::new().route("/api/trend/phases", get(phases))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PhaseState {
    Running,
    Held,
    /// Not active; the name of the state, if it is a known one.
    Off(Option<&'static str>),
}

fn decode(v: f64) -> PhaseState {
    let w = v as i64;
    if w & 1024 != 0 {
        PhaseState::Running
    } else if w & 4096 != 0 {
        PhaseState::Held
    } else if w & 2048 != 0 {
        PhaseState::Off(Some("complete"))
    } else if w & 8192 != 0 {
        PhaseState::Off(Some("aborted"))
    } else if w & 16384 != 0 {
        PhaseState::Off(Some("stopped"))
    } else if w & 512 != 0 {
        PhaseState::Off(Some("idle"))
    } else {
        PhaseState::Off(None)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Span {
    pub start: i64,
    pub end: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Run {
    pub start: i64,
    /// `None` while still active.
    pub end: Option<i64>,
    /// State after the run: complete, aborted, stopped, idle.
    pub result: Option<&'static str>,
    pub holds: Vec<Span>,
}

/// Active periods from `(time ms, state word)` samples, oldest first. The first sample
/// may lie before the window (the value in force at its start).
fn runs(samples: &[(i64, f64)]) -> Vec<Run> {
    let mut out: Vec<Run> = Vec::new();
    let mut cur: Option<Run> = None;
    for &(t, v) in samples {
        match decode(v) {
            PhaseState::Running | PhaseState::Held => {
                let held = decode(v) == PhaseState::Held;
                let run = cur.get_or_insert_with(|| Run {
                    start: t,
                    end: None,
                    result: None,
                    holds: Vec::new(),
                });
                let open_hold = run.holds.last().is_some_and(|h| h.end.is_none());
                if held && !open_hold {
                    run.holds.push(Span {
                        start: t,
                        end: None,
                    });
                } else if !held && open_hold {
                    if let Some(h) = run.holds.last_mut() {
                        h.end = Some(t);
                    }
                }
            }
            PhaseState::Off(result) => {
                if let Some(mut run) = cur.take() {
                    run.end = Some(t);
                    run.result = result;
                    if let Some(h) = run.holds.last_mut() {
                        h.end.get_or_insert(t);
                    }
                    out.push(run);
                }
            }
        }
    }
    out.extend(cur);
    out
}

/// Phase name and state tag of every phase of `unit` in the catalog. A phase object
/// (`<unit>_<phase>.State`) wins over the same phase as a unit attribute.
fn phase_tags<'a>(unit: &str, names: impl Iterator<Item = &'a str>) -> Vec<(String, String)> {
    let mut objects: Vec<(String, String)> = Vec::new();
    let mut attrs: Vec<(String, String)> = Vec::new();
    for n in names {
        if let Some(rest) = n.strip_prefix(unit) {
            if let Some(phase) = rest
                .strip_prefix('_')
                .and_then(|r| r.strip_suffix(".State"))
            {
                if !phase.is_empty() && !phase.contains('.') && !phase.ends_with("_Xfer") {
                    objects.push((phase.to_string(), n.to_string()));
                }
            } else if let Some(attr) = rest.strip_prefix('.') {
                if let Some(phase) = attr
                    .strip_suffix("_State")
                    .or_else(|| attr.strip_suffix("_PL"))
                {
                    if !phase.is_empty() && !phase.contains('.') {
                        attrs.push((phase.to_string(), n.to_string()));
                    }
                }
            }
        }
    }
    for a in attrs {
        if !objects.iter().any(|o| o.0 == a.0) {
            objects.push(a);
        }
    }
    objects.sort();
    objects
}

#[derive(Deserialize)]
struct Q {
    units: String,
    from: DateTime<Utc>,
    to: DateTime<Utc>,
}

#[derive(Serialize)]
struct PhaseOut {
    unit: String,
    phase: String,
    tag: String,
    runs: Vec<Run>,
}

async fn phases(State(st): State<St>, headers: HeaderMap, Query(q): Query<Q>) -> Response {
    if let Err(r) = require(&st, &headers, Role::Viewer) {
        return r;
    }
    let scope = Scope::asking(&st, &headers);
    let units: Vec<&str> = q
        .units
        .split(',')
        .map(str::trim)
        .filter(|u| !u.is_empty())
        .take(MAX_UNITS)
        .collect();
    let client = match skipper_historian::connect(&st.historian_conn).await {
        Ok(c) => c,
        Err(e) => return (StatusCode::SERVICE_UNAVAILABLE, e.to_string()).into_response(),
    };
    let result = async {
        let catalog = skipper_historian::reader::catalog(&client).await?;
        let mut out = Vec::new();
        for unit in &units {
            for (phase, tag) in phase_tags(unit, catalog.iter().map(|t| t.name.as_str())) {
                if !scope.sees_tag(&tag) {
                    continue;
                }
                let samples = samples(&client, &tag, q.from, q.to).await?;
                let list: Vec<Run> = runs(&samples)
                    .into_iter()
                    .filter(|r| r.end.is_none_or(|e| e > q.from.timestamp_millis()))
                    .collect();
                out.push(PhaseOut {
                    unit: unit.to_string(),
                    phase,
                    tag,
                    runs: list,
                });
            }
        }
        Ok::<_, tokio_postgres::Error>(out)
    }
    .await;
    match result {
        Ok(out) => Json(out).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

/// Good samples of a state tag in the window, preceded by the samples from the start of the
/// run that was active at `from` (or the last value before `from`).
async fn samples(
    client: &tokio_postgres::Client,
    tag: &str,
    from: DateTime<Utc>,
    to: DateTime<Utc>,
) -> Result<Vec<(i64, f64)>, tokio_postgres::Error> {
    // Last moment before the window at which the phase was not active.
    let off: Option<DateTime<Utc>> = client
        .query_opt(
            "SELECT s.ts FROM sample s JOIN tag t ON t.id = s.tag_id
              WHERE t.name = $1 AND s.ts < $2 AND s.value_num IS NOT NULL
                AND (s.value_num::bigint & 5120) = 0
              ORDER BY s.ts DESC LIMIT 1",
            &[&tag, &from],
        )
        .await?
        .map(|r| r.get(0));
    let since = match off {
        Some(t) => t,
        None => from - chrono::Duration::days(30),
    };
    let rows = client
        .query(
            "SELECT s.ts, s.value_num FROM sample s JOIN tag t ON t.id = s.tag_id
              WHERE t.name = $1 AND s.ts >= $2 AND s.ts < $3 AND s.value_num IS NOT NULL
              ORDER BY s.ts LIMIT $4",
            &[&tag, &since, &to, &MAX_SAMPLES],
        )
        .await?;
    Ok(rows
        .iter()
        .map(|r| (r.get::<_, DateTime<Utc>>(0).timestamp_millis(), r.get(1)))
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runs_with_hold_and_result() {
        let s = [
            (0, 512.0),
            (10, 1152.0),
            (20, 4224.0),
            (30, 1152.0),
            (40, 2048.0),
            (50, 512.0),
            (60, 1152.0),
        ];
        let r = runs(&s);
        assert_eq!(r.len(), 2);
        assert_eq!(
            (r[0].start, r[0].end, r[0].result),
            (10, Some(40), Some("complete"))
        );
        assert_eq!(
            r[0].holds,
            vec![Span {
                start: 20,
                end: Some(30)
            }]
        );
        assert_eq!((r[1].start, r[1].end), (60, None));
    }

    #[test]
    fn aborted_while_held_closes_the_hold() {
        let r = runs(&[(0, 1152.0), (5, 4224.0), (9, 8192.0)]);
        assert_eq!(r[0].result, Some("aborted"));
        assert_eq!(r[0].holds[0].end, Some(9));
    }

    #[test]
    fn finds_phase_objects_and_attributes() {
        let names = [
            "WW100100.Prod_State",
            "WW100100.Ster_PL",
            "WW100100_Prod.State",
            "WW100100_CIP.State",
            "WW100100_PL100101_Xfer.State",
            "WW1001000.Prod_State",
            "WW100100.TT01.PV",
        ];
        let p = phase_tags("WW100100", names.iter().copied());
        assert_eq!(
            p,
            vec![
                ("CIP".into(), "WW100100_CIP.State".into()),
                ("Prod".into(), "WW100100_Prod.State".into()),
                ("Ster".into(), "WW100100.Ster_PL".into()),
            ]
        );
    }
}
