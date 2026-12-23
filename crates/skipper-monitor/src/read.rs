//! Queries for the page *System*. Ages are measured on the database clock, so a VM whose
//! clock is off still shows as fresh or stale correctly.

use serde_json::Value as Json;
use tokio_postgres::Client;

async fn rows(
    c: &Client,
    sql: &str,
    params: &[&(dyn tokio_postgres::types::ToSql + Sync)],
) -> Result<Json, tokio_postgres::Error> {
    let q = format!("SELECT coalesce(json_agg(t), '[]'::json) FROM ({sql}) t");
    Ok(c.query_one(&q, params).await?.get(0))
}

/// All VMs with their latest report and the Skipper processes on them.
pub async fn overview(c: &Client) -> Result<Json, tokio_postgres::Error> {
    let nodes = rows(
        c,
        "SELECT node, role, version, interval_s, reported_at,
                extract(epoch FROM now() - reported_at)::float8 AS age_s, data
         FROM mon_node ORDER BY node",
        &[],
    )
    .await?;
    let components = rows(
        c,
        "SELECT node, component, health, summary, version, interval_s, reported_at,
                extract(epoch FROM now() - reported_at)::float8 AS age_s, data
         FROM mon_component ORDER BY node, component",
        &[],
    )
    .await?;
    let counts = rows(
        c,
        "SELECT node, severity, sum(count)::bigint AS n FROM mon_event
         WHERE last_ts > now() - interval '24 hours' GROUP BY node, severity",
        &[],
    )
    .await?;
    let now: chrono::DateTime<chrono::Utc> = c.query_one("SELECT now()", &[]).await?.get(0);
    Ok(
        serde_json::json!({ "now": now, "nodes": nodes, "components": components, "events_24h": counts }),
    )
}

#[derive(Debug, Clone, Default)]
pub struct EventFilter {
    pub node: Option<String>,
    /// `warning` = warnings and worse.
    pub min_severity: Option<String>,
    pub kind: Option<String>,
    /// Words in the message, component or object.
    pub text: Option<String>,
    /// Only events with an id below this one (paging back).
    pub before: Option<i64>,
    pub limit: i64,
    /// Leave out details (tracebacks); for users who may not see them.
    pub without_details: bool,
}

/// Newest events first.
pub async fn events(c: &Client, f: &EventFilter) -> Result<Json, tokio_postgres::Error> {
    let rank = |s: &str| match s {
        "warning" => 1,
        "error" => 2,
        "critical" => 3,
        _ => 0,
    };
    let min = f.min_severity.as_deref().map_or(0, rank);
    let text = f
        .text
        .as_ref()
        .map(|t| format!("%{}%", t.replace(['%', '_'], "")));
    let details = if f.without_details {
        "'{}'::jsonb"
    } else {
        "details"
    };
    let sql = format!(
        "SELECT id, ts, last_ts, count, node, component, kind, severity, cause, message, params,
                {details} AS details, object
         FROM mon_event
         WHERE ($1::text IS NULL OR node = $1)
           AND (CASE severity WHEN 'warning' THEN 1 WHEN 'error' THEN 2 WHEN 'critical' THEN 3 ELSE 0 END) >= $2
           AND ($3::text IS NULL OR kind = $3)
           AND ($4::text IS NULL OR message ILIKE $4 OR component ILIKE $4 OR object ILIKE $4)
           AND ($5::bigint IS NULL OR id < $5)
         ORDER BY ts DESC, id DESC LIMIT $6"
    );
    rows(
        c,
        &sql,
        &[
            &f.node,
            &min,
            &f.kind,
            &text,
            &f.before,
            &f.limit.clamp(1, 1000),
        ],
    )
    .await
}

/// One figure of one VM over the last `minutes`: per interval for up to a day, per minute beyond.
pub async fn trend(
    c: &Client,
    node: &str,
    key: &str,
    minutes: i32,
) -> Result<Json, tokio_postgres::Error> {
    let table = if minutes <= 24 * 60 {
        "mon_sample"
    } else {
        "mon_sample_minute"
    };
    let sql = format!(
        "SELECT ts, (data->>$2)::float8 AS v FROM {table}
         WHERE node = $1 AND ts > now() - make_interval(mins => $3) AND data ? $2
         ORDER BY ts"
    );
    rows(c, &sql, &[&node, &key, &minutes.clamp(1, 366 * 24 * 60)]).await
}
