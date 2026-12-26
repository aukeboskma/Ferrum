//! The engines on the dashboard, and forced switch-overs.
//!
//! An engine is one Skipper runtime: a PLC server, a script server or a screen server. Two
//! of them with the same group are a pair, one active and one standby. Each reports its
//! health (`mon_component`, component `runtime`) and what it reads (component `engine`:
//! PLCs, their scan groups and the objects in them).
//!
//! A forced switch-over is a row in `mon_command`. The active server of the pair takes it,
//! checks that the standby is there, and stops cleanly: the standby takes over at once and
//! systemd starts the server again, as the standby.

use serde_json::{json, Value as Json};
use tokio_postgres::Client;

/// How long a request waits for the active server to take it.
pub const WAIT_S: f64 = 30.0;

async fn rows(c: &Client, sql: &str) -> Result<Json, tokio_postgres::Error> {
    let q = format!("SELECT coalesce(json_agg(t), '[]'::json) FROM ({sql}) t");
    Ok(c.query_one(&q, &[]).await?.get(0))
}

/// Everything the dashboard shows: VMs, engines, what they read, recent switch-overs.
pub async fn overview(c: &Client) -> Result<Json, tokio_postgres::Error> {
    let nodes = rows(
        c,
        "SELECT node, role, version, interval_s, extract(epoch FROM now() - reported_at)::float8 AS age_s,
                data->'health' AS health, data->'machine'->'cpu' AS cpu, data->'machine'->'mem_pct' AS mem,
                data->'machine'->'disk_max_pct' AS disk, data->'services_up' AS services_up,
                data->'services_expected' AS services_expected, data->'problems' AS problems,
                data->'postgres'->'connections' AS db_used, data->'postgres'->'max_connections' AS db_max
           FROM mon_node ORDER BY node",
    )
    .await?;
    let engines = rows(
        c,
        "SELECT node, health, summary, version, interval_s,
                extract(epoch FROM now() - reported_at)::float8 AS age_s, data
           FROM mon_component WHERE component = 'runtime' ORDER BY node",
    )
    .await?;
    let layouts = rows(
        c,
        "SELECT node, extract(epoch FROM now() - reported_at)::float8 AS age_s, data
           FROM mon_component WHERE component = 'engine'",
    )
    .await?;
    let switches = rows(
        c,
        "SELECT ts, node, kind, cause, message, object AS grp FROM mon_event
          WHERE kind IN ('switchover', 'fencing', 'scripts_fencing', 'handover', 'forced_switch')
            AND ts > now() - interval '7 days' ORDER BY ts DESC LIMIT 200",
    )
    .await?;
    let commands = rows(
        c,
        "SELECT id, grp, requested_by, requested_at, taken_by, taken_at, result,
                extract(epoch FROM now() - requested_at)::float8 AS age_s
           FROM mon_command WHERE requested_at > now() - interval '1 day' ORDER BY id DESC LIMIT 50",
    )
    .await?;
    let now: chrono::DateTime<chrono::Utc> = c.query_one("SELECT now()", &[]).await?.get(0);
    Ok(json!({
        "now": now, "nodes": nodes, "engines": engines, "layouts": layouts,
        "switches": switches, "commands": commands,
    }))
}

/// The members of a pair as they report now: (VM, role, seconds since the report).
pub async fn members(
    c: &Client,
    group: &str,
) -> Result<Vec<(String, String, f64)>, tokio_postgres::Error> {
    Ok(c.query(
        "SELECT node, coalesce(data->>'role', ''),
                    extract(epoch FROM now() - reported_at)::float8 - interval_s
               FROM mon_component
              WHERE component = 'runtime' AND data->>'group' = $1",
        &[&group],
    )
    .await?
    .iter()
    .map(|r| (r.get(0), r.get(1), r.get(2)))
    .collect())
}

/// Why a pair cannot switch over now; `None` when it can.
pub fn refuse(members: &[(String, String, f64)]) -> Option<&'static str> {
    // A report is late after two more rounds.
    let fresh = |r: &(String, String, f64)| r.2 < 10.0;
    let active = members
        .iter()
        .filter(|m| m.1 == "active" && fresh(m))
        .count();
    let standby = members
        .iter()
        .filter(|m| m.1 == "standby" && fresh(m))
        .count();
    match (active, standby) {
        (0, _) => Some("no_active"),
        (_, 0) => Some("no_standby"),
        (1, 1) => None,
        _ => Some("not_a_pair"),
    }
}

/// Ask for a switch-over; one at a time per pair.
pub async fn request(
    c: &Client,
    group: &str,
    by: &str,
) -> Result<Option<i64>, tokio_postgres::Error> {
    let open = c
        .query_opt(
            "SELECT id FROM mon_command
              WHERE grp = $1 AND taken_at IS NULL AND requested_at > now() - make_interval(secs => $2)",
            &[&group, &WAIT_S],
        )
        .await?;
    if open.is_some() {
        return Ok(None);
    }
    let r = c
        .query_one(
            "INSERT INTO mon_command (grp, action, requested_by) VALUES ($1, 'switch', $2) RETURNING id",
            &[&group, &by],
        )
        .await?;
    Ok(Some(r.get(0)))
}

/// Take the open request for `group`, if there is one: (id, who asked).
pub async fn take(
    c: &Client,
    group: &str,
    me: &str,
) -> Result<Option<(i64, String)>, tokio_postgres::Error> {
    // What nobody took in time is over.
    c.execute(
        "UPDATE mon_command SET taken_at = now(), result = 'expired'
          WHERE grp = $1 AND taken_at IS NULL AND requested_at <= now() - make_interval(secs => $2)",
        &[&group, &WAIT_S],
    )
    .await?;
    Ok(c
        .query_opt(
            "UPDATE mon_command SET taken_by = $2, taken_at = now()
              WHERE id = (SELECT id FROM mon_command WHERE grp = $1 AND taken_at IS NULL ORDER BY id LIMIT 1)
             RETURNING id, requested_by",
            &[&group, &me],
        )
        .await?
        .map(|r| (r.get(0), r.get(1))))
}

pub async fn done(c: &Client, id: i64, result: &str) -> Result<(), tokio_postgres::Error> {
    c.execute(
        "UPDATE mon_command SET result = $2 WHERE id = $1",
        &[&id, &result],
    )
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(node: &str, role: &str, late: f64) -> (String, String, f64) {
        (node.into(), role.into(), late)
    }

    #[test]
    fn only_a_pair_with_a_fresh_standby_switches() {
        assert_eq!(
            refuse(&[m("a", "active", 0.0), m("b", "standby", 1.0)]),
            None
        );
        assert_eq!(
            refuse(&[m("a", "active", 0.0), m("b", "standby", 60.0)]),
            Some("no_standby")
        );
        assert_eq!(refuse(&[m("a", "active", 0.0)]), Some("no_standby"));
        assert_eq!(
            refuse(&[m("a", "standby", 0.0), m("b", "standby", 0.0)]),
            Some("no_active")
        );
        assert_eq!(refuse(&[]), Some("no_active"));
    }
}
