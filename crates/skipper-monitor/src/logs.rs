//! The technical logs of all VMs together, for the page *Logs*.
//!
//! The agent on every VM reads the journal of systemd and writes it here with [`write`].
//! The position in the journal (its cursor) goes in the same transaction as the lines, so
//! after an outage of this database, or a restart of the agent, no line is missing and none
//! is there twice: the journal of the VM itself is the buffer.

use chrono::{DateTime, Utc};
use serde_json::Value as Json;
use tokio_postgres::types::ToSql;
use tokio_postgres::{Client, Error};

/// One line of a log.
#[derive(Debug, Clone, PartialEq)]
pub struct Line {
    pub ts: DateTime<Utc>,
    /// The service (`skipper-runtime`), or the program when it is not a service (`sudo`).
    pub source: String,
    /// As in syslog: 0-2 critical, 3 error, 4 warning, 5-7 information.
    pub priority: i16,
    pub pid: Option<i32>,
    pub message: String,
}

/// How far the log of a VM has been read.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Position {
    pub cursor: Option<String>,
    pub last_ts: Option<DateTime<Utc>>,
}

pub async fn position(c: &Client, node: &str) -> Result<Position, Error> {
    let r = c
        .query_opt(
            "SELECT cursor, last_ts FROM mon_log_state WHERE node = $1",
            &[&node],
        )
        .await?;
    Ok(r.map_or_else(Position::default, |r| Position {
        cursor: r.get(0),
        last_ts: r.get(1),
    }))
}

/// Add lines and move the position, all or nothing. Without lines it only tells that the
/// agent still follows the log, or with `error` why it cannot.
pub async fn write(
    c: &mut Client,
    node: &str,
    lines: &[Line],
    at: &Position,
    error: Option<&str>,
) -> Result<(), Error> {
    let tx = c.transaction().await?;
    // What a crash of the database takes is read again from the journal, so this need not
    // wait for the disk nor for a copy of the database.
    tx.batch_execute("SET LOCAL synchronous_commit = off")
        .await?;
    if !lines.is_empty() {
        let ts: Vec<_> = lines.iter().map(|l| l.ts).collect();
        let source: Vec<_> = lines.iter().map(|l| l.source.as_str()).collect();
        let priority: Vec<_> = lines.iter().map(|l| l.priority).collect();
        let pid: Vec<_> = lines.iter().map(|l| l.pid).collect();
        let message: Vec<_> = lines.iter().map(|l| l.message.as_str()).collect();
        tx.execute(
            "INSERT INTO mon_log (node, ts, source, priority, pid, message)
             SELECT $1, t.ts, t.source, t.priority, t.pid, t.message
               FROM unnest($2::timestamptz[], $3::text[], $4::smallint[], $5::int[], $6::text[])
                    WITH ORDINALITY AS t(ts, source, priority, pid, message, n)
              ORDER BY t.n",
            &[&node, &ts, &source, &priority, &pid, &message],
        )
        .await?;
        tx.execute(
            "INSERT INTO mon_log_source (node, source, last_ts)
             SELECT $1, source, max(ts) FROM unnest($2::text[], $3::timestamptz[]) AS t(source, ts)
              GROUP BY source
             ON CONFLICT (node, source) DO UPDATE SET last_ts = EXCLUDED.last_ts",
            &[&node, &source, &ts],
        )
        .await?;
    }
    tx.execute(
        "INSERT INTO mon_log_state (node, cursor, last_ts, reported_at, error)
         VALUES ($1, $2, $3, now(), $4)
         ON CONFLICT (node) DO UPDATE SET cursor = EXCLUDED.cursor, last_ts = EXCLUDED.last_ts,
           reported_at = now(), error = EXCLUDED.error",
        &[&node, &at.cursor, &at.last_ts, &error],
    )
    .await?;
    tx.commit().await
}

/// Delete lines older than `days`, and of this VM the oldest beyond `max_lines`.
pub async fn purge(c: &Client, node: &str, days: u32, max_lines: u32) -> Result<(), Error> {
    let days = i32::try_from(days.max(1)).unwrap_or(i32::MAX);
    // Of every VM, also of one that is gone. Agents that do this at the same time skip what
    // another one has in hand.
    c.execute(
        "DELETE FROM mon_log WHERE id IN (
           SELECT id FROM mon_log WHERE ts < now() - make_interval(days => $1) FOR UPDATE SKIP LOCKED)",
        &[&days],
    )
    .await?;
    c.execute(
        "DELETE FROM mon_log WHERE node = $1 AND ts < (
           SELECT ts FROM mon_log WHERE node = $1 ORDER BY ts DESC OFFSET $2 LIMIT 1)",
        &[&node, &i64::from(max_lines.max(1) - 1)],
    )
    .await?;
    c.execute(
        "DELETE FROM mon_log_source WHERE node = $1 AND last_ts < now() - make_interval(days => $2)",
        &[&node, &days],
    )
    .await?;
    Ok(())
}

#[derive(Debug, Clone, Default)]
pub struct Filter {
    pub node: Option<String>,
    pub source: Option<String>,
    /// This severe or worse: 2 critical, 3 error, 4 warning. `None` = everything.
    pub priority: Option<i16>,
    pub from: Option<DateTime<Utc>>,
    pub to: Option<DateTime<Utc>>,
    /// See [`words`].
    pub text: Option<String>,
    /// Only lines before this one (paging back).
    pub before: Option<(DateTime<Utc>, i64)>,
    pub limit: i64,
}

/// The parts of a search: every word has to be there, `"two words"` stay together and
/// `-word` must not be there. As patterns for `ILIKE`: (with, without).
pub fn words(text: &str) -> (Vec<String>, Vec<String>) {
    let (mut with, mut without) = (Vec::new(), Vec::new());
    let mut rest = text.trim_start();
    while !rest.is_empty() {
        let (not, r) = match rest.strip_prefix('-') {
            Some(r) if !r.is_empty() && !r.starts_with(char::is_whitespace) => (true, r),
            _ => (false, rest),
        };
        let (word, r) = match r.strip_prefix('"') {
            Some(q) => q.split_once('"').unwrap_or((q, "")),
            None => r.split_once(char::is_whitespace).unwrap_or((r, "")),
        };
        if !word.trim().is_empty() {
            let mut p = String::from("%");
            for ch in word.chars() {
                if matches!(ch, '%' | '_' | '\\') {
                    p.push('\\');
                }
                p.push(ch);
            }
            p.push('%');
            if not { &mut without } else { &mut with }.push(p);
        }
        rest = r.trim_start();
    }
    (with, without)
}

/// Newest lines first.
pub async fn read(c: &Client, f: &Filter) -> Result<Json, Error> {
    let (with, without) = words(f.text.as_deref().unwrap_or(""));
    let (before_ts, before_id) = f.before.unzip();
    let params: [&(dyn ToSql + Sync); 10] = [
        &f.node,
        &f.source,
        &f.priority,
        &f.from,
        &f.to,
        &with,
        &without,
        &before_ts,
        &before_id,
        &f.limit.clamp(1, 20_000),
    ];
    let r = c
        .query_one(
            "SELECT coalesce(json_agg(t), '[]'::json) FROM (
               SELECT id, ts, node, source, priority, pid, message FROM mon_log
                WHERE ($1::text IS NULL OR node = $1)
                  AND ($2::text IS NULL OR source = $2)
                  AND ($3::smallint IS NULL OR priority <= $3)
                  AND ($4::timestamptz IS NULL OR ts >= $4)
                  AND ($5::timestamptz IS NULL OR ts < $5)
                  AND (cardinality($6::text[]) = 0 OR message ILIKE ALL ($6))
                  AND (cardinality($7::text[]) = 0 OR NOT message ILIKE ANY ($7))
                  AND ($8::timestamptz IS NULL OR (ts, id) < ($8, $9::bigint))
                ORDER BY ts DESC, id DESC LIMIT $10) t",
            &params,
        )
        .await?;
    Ok(r.get(0))
}

/// For the filters: every VM with how fresh its log is, and the sources per VM.
pub async fn sources(c: &Client) -> Result<Json, Error> {
    let r = c
        .query_one(
            "SELECT json_build_object(
               'nodes', (SELECT coalesce(json_agg(t ORDER BY t.node), '[]'::json) FROM (
                  SELECT node, s.last_ts, s.error, s.node IS NOT NULL AS sends,
                         extract(epoch FROM now() - s.reported_at)::float8 AS age_s,
                         extract(epoch FROM now() - n.reported_at)::float8 AS agent_age_s
                    FROM mon_node n FULL JOIN mon_log_state s USING (node)) t),
               'sources', (SELECT coalesce(json_agg(t ORDER BY t.source, t.node), '[]'::json) FROM (
                  SELECT node, source FROM mon_log_source) t))",
            &[],
        )
        .await?;
    Ok(r.get(0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_search_in_parts() {
        let v = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(
            words(r#" lease -"PLC 1"  100% "not renewed" -x_y"#),
            (
                v(&["%lease%", r"%100\%%", "%not renewed%"]),
                v(&["%PLC 1%", r"%x\_y%"])
            )
        );
        assert_eq!(words("a - b"), (v(&["%a%", "%-%", "%b%"]), v(&[])));
        assert_eq!(words(r#""open"#), (v(&["%open%"]), v(&[])));
        assert_eq!(words("  "), (v(&[]), v(&[])));
    }
}
