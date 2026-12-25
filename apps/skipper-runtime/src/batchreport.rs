//! Batch report: what happened in one batch, on screen and as PDF.
//!
//! | Route                         | Role   | What                                             |
//! |-------------------------------|--------|--------------------------------------------------|
//! | `GET /batches`                | viewer | Page: list of batches and the report of one      |
//! | `GET /api/batches`            | viewer | Batches in a period, or found by id or product   |
//! | `GET /api/batches/report`     | viewer | Everything about one batch                       |
//! | `GET /api/batches/report.pdf` | viewer | The same as PDF, see [`pdf`]                     |
//!
//! [`reference`] keeps which batches others are compared with.
//!
//! Nothing is stored for a report. It is put together from `batch_event` (steps and
//! holds), the alarm journal, the audit trail, the notes and the samples, all of which are
//! append-only or keep their history. A source that cannot be read is named in `warnings`:
//! an empty list must mean that nothing happened, not that nobody could look.
//!
//! A PLC can use a batch id again. One *run* goes from a batch `start` to the next `start`
//! of the same id in the same unit, and a report is always about one run.

pub(crate) mod gather;
mod pdf;
mod reference;
mod scope;

use crate::api::{require, ApiState};
use crate::auth::Role;
use crate::roles::Scope;
use crate::trend::{Span, StepSpan};
use axum::extract::{Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::sync::Arc;
use tracing::warn;

type St = Arc<ApiState>;

/// Batches in one answer of `/api/batches`.
const LIST_LIMIT: i64 = 200;

pub fn routes() -> Router<St> {
    Router::new()
        .route("/batches", get(page))
        .route("/api/batches", get(list))
        .route("/api/batches/report", get(report_json))
        .route("/api/batches/report.pdf", get(report_pdf))
        .merge(reference::routes())
}

/// One run of a batch in a unit, without its details.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Run {
    pub unit: String,
    pub batch_id: String,
    pub work_id: Option<String>,
    pub product: Option<String>,
    pub recipe: Option<String>,
    pub recipe_version: Option<String>,
    pub start: i64,
    /// `None` while it runs.
    pub end: Option<i64>,
    /// `running`, `done`, `aborted`, or `no_end`: the unit started another batch and the
    /// end of this one was never recorded.
    pub status: &'static str,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Step {
    #[serde(flatten)]
    pub span: StepSpan,
    pub text: Option<String>,
    pub phase: Option<String>,
}

/// One time that an alarm came up. Times outside the batch are left out, except `raised`.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Alarm {
    pub tag: String,
    pub alarm: String,
    pub priority: i16,
    pub message: String,
    pub value: Option<String>,
    pub raised: i64,
    pub cleared: Option<i64>,
    pub acked: Option<i64>,
    pub acked_by: Option<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Action {
    pub t: i64,
    pub user: String,
    /// Who confirmed it as the second person.
    pub second: Option<String>,
    pub station: Option<String>,
    pub tag: String,
    pub action: String,
    pub old: Option<Value>,
    pub new: Option<Value>,
    pub unit: Option<String>,
    pub comment: Option<String>,
    /// Why it failed; `None` when it succeeded.
    pub failed: Option<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Note {
    pub t: i64,
    pub end: Option<i64>,
    pub tag: Option<String>,
    pub text: String,
    pub user: String,
}

/// Pens that share one axis.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Chart {
    pub unit: Option<String>,
    pub tags: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Report {
    #[serde(flatten)]
    pub run: Run,
    pub unit_description: String,
    /// End of the batch, or now while it runs: the end of every list and trend.
    pub to: i64,
    pub steps: Vec<Step>,
    pub holds: Vec<Span>,
    /// Other batches of the same work order.
    pub same_work: Vec<Run>,
    pub alarms: Vec<Alarm>,
    pub actions: Vec<Action>,
    pub notes: Vec<Note>,
    pub charts: Vec<Chart>,
    /// Template of the unit; the choice of pens can be saved for it.
    pub template: Option<String>,
    /// What could not be read or was cut off, as keys below `batch.warn` in the catalogue.
    pub warnings: Vec<&'static str>,
}

async fn page(State(st): State<St>, headers: HeaderMap) -> Response {
    if let Err(r) = require(&st, &headers, Role::Viewer) {
        return r;
    }
    Html(include_str!("../web/batches.html")).into_response()
}

fn internal(e: impl std::fmt::Display) -> Response {
    warn!(error = %e, "batch report failed");
    (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response()
}

#[derive(Deserialize)]
struct ListQ {
    from: DateTime<Utc>,
    to: DateTime<Utc>,
    unit: Option<String>,
    /// Part of a batch id, work id or product. Searches all batches, not only the period.
    search: Option<String>,
}

async fn list(State(st): State<St>, headers: HeaderMap, Query(q): Query<ListQ>) -> Response {
    if let Err(r) = require(&st, &headers, Role::Viewer) {
        return r;
    }
    let client = match skipper_historian::connect(&st.historian_conn).await {
        Ok(c) => c,
        Err(e) => return (StatusCode::SERVICE_UNAVAILABLE, e.to_string()).into_response(),
    };
    let text = |s: &Option<String>| {
        let s = s.as_deref().map(str::trim).unwrap_or_default();
        (!s.is_empty()).then(|| s.to_string())
    };
    let find = gather::Find {
        from: q.from,
        to: q.to,
        unit: text(&q.unit),
        search: text(&q.search),
        limit: LIST_LIMIT + 1,
    };
    match gather::runs(&client, &find).await {
        Ok(mut runs) => {
            let more = runs.len() as i64 > LIST_LIMIT;
            runs.truncate(LIST_LIMIT as usize);
            let scope = Scope::asking(&st, &headers);
            runs.retain(|r| scope.sees(&r.unit));
            Json(json!({ "batches": runs, "more": more })).into_response()
        }
        Err(e) => internal(e),
    }
}

#[derive(Deserialize)]
pub struct ReportQ {
    unit: String,
    batch: String,
    /// Start of the run in ms; without it the last run with this batch id.
    start: Option<i64>,
    /// Comma-separated pens instead of the saved or usual ones.
    tags: Option<String>,
    lang: Option<String>,
    /// Time zone of the reader (IANA name), for the PDF.
    tz: Option<String>,
}

async fn report_json(
    State(st): State<St>,
    headers: HeaderMap,
    Query(q): Query<ReportQ>,
) -> Response {
    if let Err(r) = require(&st, &headers, Role::Viewer) {
        return r;
    }
    match gather::report(&st, &Scope::asking(&st, &headers), &q).await {
        Ok(r) => Json(r).into_response(),
        Err(r) => r,
    }
}

async fn report_pdf(
    State(st): State<St>,
    headers: HeaderMap,
    Query(q): Query<ReportQ>,
) -> Response {
    let user = match require(&st, &headers, Role::Viewer) {
        Ok(u) => u,
        Err(r) => return r,
    };
    let zone: chrono_tz::Tz = match q.tz.as_deref().map(str::parse) {
        Some(Ok(z)) => z,
        Some(Err(_)) => return (StatusCode::BAD_REQUEST, "unknown time zone").into_response(),
        None => chrono_tz::UTC,
    };
    let report = match gather::report(&st, &Scope::asking(&st, &headers), &q).await {
        Ok(r) => r,
        Err(r) => return r,
    };
    let curves = match gather::curves(&st, &report).await {
        Ok(c) => c,
        Err(e) => return internal(e),
    };
    let lang = q.lang.as_deref().or(st.i18n.default_language());
    let Some((lang, catalogue)) = st
        .i18n
        .resolve(lang.unwrap_or("en"))
        .or_else(|| st.i18n.resolve("en"))
    else {
        return internal("no English catalogue");
    };
    let name = file_name(&report.run, &zone);
    let made = pdf::Made {
        by: user,
        at: Utc::now(),
        zone,
        node: st.node.clone(),
    };
    // Laying out a long report takes a while; keep the live screens going.
    let bytes = tokio::task::spawn_blocking(move || {
        pdf::render(
            &report,
            &curves,
            &pdf::Texts::new(&lang, &catalogue, zone),
            &made,
        )
    })
    .await;
    match bytes {
        Ok(Ok(b)) => (
            [
                (header::CONTENT_TYPE, "application/pdf".to_string()),
                (
                    header::CONTENT_DISPOSITION,
                    format!("attachment; filename=\"{name}\""),
                ),
            ],
            b,
        )
            .into_response(),
        Ok(Err(e)) => internal(e),
        Err(e) => internal(e),
    }
}

/// `batch_WW100100_12345_20270104-0615.pdf`, safe for every file system and header.
fn file_name(run: &Run, zone: &chrono_tz::Tz) -> String {
    let safe = |s: &str| -> String {
        s.chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '-' {
                    c
                } else {
                    '_'
                }
            })
            .collect()
    };
    let start = DateTime::from_timestamp_millis(run.start).unwrap_or_default();
    format!(
        "batch_{}_{}_{}.pdf",
        safe(&run.unit),
        safe(&run.batch_id),
        start.with_timezone(zone).format("%Y%m%d-%H%M")
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_names_are_safe() {
        let run = Run {
            unit: "WW100100".into(),
            batch_id: "B/1\"\r\n é".into(),
            work_id: None,
            product: None,
            recipe: None,
            recipe_version: None,
            start: 1_798_783_200_000,
            end: None,
            status: "running",
        };
        assert_eq!(
            file_name(&run, &chrono_tz::Europe::Amsterdam),
            "batch_WW100100_B_1______20270101-0700.pdf"
        );
    }
}
