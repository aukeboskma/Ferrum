//! The screen `/query`: history as a table, without knowing SQL.
//!
//! | Route        | Role   | What                                                     |
//! |--------------|--------|----------------------------------------------------------|
//! | `GET /query` | viewer | Choose what, which tags and which period; shows the table |
//!
//! The table is the first part of the Excel file: the screen asks `/api/export/*.xlsx` with
//! `rows`, so what is on it, who may see it and what is in the file cannot differ.

use super::book::{Cell, Table};
use crate::api::{require, ApiState};
use crate::auth::Role;
use axum::extract::State;
use axum::http::HeaderMap;
use axum::response::{Html, IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use serde_json::{json, Value};
use std::sync::Arc;

/// More than anybody reads on a screen; the rest is for Excel.
pub(super) const MAX_ROWS: usize = 5_000;

pub(super) fn routes() -> Router<Arc<ApiState>> {
    Router::new().route("/query", get(page))
}

async fn page(State(st): State<Arc<ApiState>>, headers: HeaderMap) -> Response {
    if let Err(r) = require(&st, &headers, Role::Viewer) {
        return r;
    }
    Html(include_str!("../../web/query.html")).into_response()
}

/// The first `n` rows. A list was read as for the file, because rows that the user may not see
/// are left out afterwards: reading `n` would then show too few.
///
/// `{"heads": [..], "rows": [[..]], "cut": bool}`; a time is `{"t": milliseconds}`.
pub(super) fn answer(table: Table, n: usize) -> Response {
    let cell = |c: &Cell| match c {
        Cell::Empty => Value::Null,
        Cell::Number(n) if n.is_finite() => json!(n),
        Cell::Number(n) => json!(n.to_string()),
        Cell::Text(t) => json!(t),
        Cell::Time(t) => json!({ "t": t.timestamp_millis() }),
    };
    let rows: Vec<Vec<Value>> = table
        .rows
        .iter()
        .take(n)
        .map(|r| r.iter().map(cell).collect())
        .collect();
    let cut = table.cut || table.rows.len() > n;
    Json(json!({ "heads": table.heads, "rows": rows, "cut": cut })).into_response()
}
