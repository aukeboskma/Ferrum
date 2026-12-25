//! Daily backup of parameters: attributes marked `parameter` in their template.
//!
//! | Route                               | Role     | What                                          |
//! |-------------------------------------|----------|-----------------------------------------------|
//! | `GET /parameters`                   | viewer   | The screen                                    |
//! | `GET /api/parameters`               | viewer   | Schedule, latest backups, number of parameters |
//! | `GET /api/parameters/changes`       | viewer   | Differences found (`q`, `source`, `backup`)   |
//! | `GET /api/parameters/values`        | viewer   | Values in one backup (`backup`, `q`)          |
//! | `POST /api/parameters/run`          | engineer | Back up now; audited                          |
//! | `PUT /api/parameters/settings`      | engineer | Time of the daily backup; audited             |
//!
//! Add `format=csv` to `changes` and `values` for a file. Every node backs up its own PLCs; a
//! screen server shows those of all nodes, one at a time (`node`, otherwise the default node).
//!
//! The PLC is the master: this module only reads. A backup takes the current value of
//! every parameter and compares it with the last value that was read before. Each
//! difference becomes a row in `param_change`. `param_value` holds a value once, from
//! the backup in which it first appeared, so an unchanged parameter takes no space and
//! every backup can still be shown in full.
//!
//! Writes done through Skipper are noted in `param_write`. A difference whose new value
//! is the last one Skipper wrote is attributed to that user or script; anything else was
//! changed outside Skipper (STEP 7, another panel, the PLC program).

use crate::api::{require, ApiState, Live};
use crate::auth::Role;
use crate::roles::Scope;
use crate::Audit;
use axum::extract::{Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::json;
use skipper_audit::{AuditEvent, Category};
use skipper_core::Value;
use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc;
use tokio_postgres::Client;
use tracing::{info, warn};

type St = Arc<ApiState>;

/// How long a scheduled backup waits for parameters that have no good value yet
/// (just started, PLC reconnecting) before it is taken without them.
const WAIT_FOR_VALUES: Duration = Duration::from_secs(600);
const LOCK: i64 = 7_202_630;

pub fn routes() -> Router<St> {
    Router::new()
        .route("/parameters", get(page))
        .route("/api/parameters", get(state))
        .route("/api/parameters/changes", get(changes))
        .route("/api/parameters/values", get(values))
        .route("/api/parameters/run", post(run_now))
        .route("/api/parameters/settings", put(put_settings))
}

const MIGRATIONS: &[(i32, &str)] = &[(
    1,
    r#"
    CREATE TABLE param_settings (
        node       text PRIMARY KEY,
        enabled    boolean NOT NULL DEFAULT true,
        at_time    time NOT NULL DEFAULT '02:00',
        time_zone  text NOT NULL DEFAULT current_setting('TimeZone'),
        changed_by text,
        changed_at timestamptz
    );
    CREATE TABLE param_backup (
        id         bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
        node       text NOT NULL,
        ts         timestamptz NOT NULL DEFAULT now(),
        kind       text NOT NULL,
        started_by text NOT NULL,
        parameters integer NOT NULL DEFAULT 0,
        unread     integer NOT NULL DEFAULT 0,
        added      integer NOT NULL DEFAULT 0,
        removed    integer NOT NULL DEFAULT 0,
        changed    integer NOT NULL DEFAULT 0
    );
    CREATE INDEX param_backup_node ON param_backup (node, ts DESC);
    CREATE TABLE param_value (
        node      text NOT NULL,
        tag       text NOT NULL,
        backup_id bigint NOT NULL REFERENCES param_backup,
        value     text,
        address   text NOT NULL,
        PRIMARY KEY (node, tag, backup_id)
    );
    CREATE TABLE param_unread (
        backup_id bigint NOT NULL REFERENCES param_backup,
        tag       text NOT NULL,
        PRIMARY KEY (backup_id, tag)
    );
    CREATE TABLE param_change (
        id          bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
        backup_id   bigint NOT NULL REFERENCES param_backup,
        node        text NOT NULL,
        ts          timestamptz NOT NULL,
        previous_ts timestamptz,
        tag         text NOT NULL,
        address     text NOT NULL,
        description text NOT NULL,
        unit        text NOT NULL,
        old_value   text NOT NULL,
        new_value   text NOT NULL,
        source      text NOT NULL,
        changed_by  text,
        written_at  timestamptz
    );
    CREATE INDEX param_change_ts ON param_change (node, ts DESC);
    CREATE INDEX param_change_tag ON param_change (node, tag, ts DESC);
    CREATE TABLE param_write (
        id        bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
        node      text NOT NULL,
        ts        timestamptz NOT NULL,
        tag       text NOT NULL,
        value     text NOT NULL,
        user_name text NOT NULL
    );
    CREATE INDEX param_write_tag ON param_write (node, tag, ts DESC);
    COMMENT ON TABLE param_backup IS 'One row per parameter backup';
    COMMENT ON TABLE param_value IS 'Parameter values, stored in the backup where they first appear; NULL = no longer configured';
    COMMENT ON TABLE param_unread IS 'Parameters without a good value during a backup';
    COMMENT ON TABLE param_change IS 'Differences between a backup and the previous one; source = skipper, outside or address';
    COMMENT ON TABLE param_write IS 'Parameters written through Skipper, to attribute differences';
    "#,
)];

pub async fn connect(conn: &str) -> anyhow::Result<Client> {
    let mut c = skipper_historian::connect(conn).await?;
    crate::trendlib::migrate(&mut c, "parambackup", LOCK, MIGRATIONS).await?;
    Ok(c)
}

/// Text form in which values are stored and compared.
pub fn text(v: &Value) -> String {
    v.to_string().trim_matches('\'').to_string()
}

// ---------- writes through Skipper ----------

/// A parameter written through Skipper.
#[derive(Debug)]
pub struct Write {
    pub tag: String,
    pub value: String,
    pub by: String,
    pub ts: DateTime<Utc>,
}

/// Store writes as they come; keeps them in memory while the database is down.
fn spawn_writes(conn: String, node: String, mut rx: mpsc::UnboundedReceiver<Write>) {
    tokio::spawn(async move {
        let mut db: Option<Client> = None;
        while let Some(w) = rx.recv().await {
            loop {
                if db.as_ref().is_none_or(Client::is_closed) {
                    db = match connect(&conn).await {
                        Ok(c) => Some(c),
                        Err(e) => {
                            warn!(error = %e, "parameter write not stored yet; retrying");
                            None
                        }
                    };
                }
                if let Some(c) = &db {
                    let done = c
                        .execute(
                            "INSERT INTO param_write (node, ts, tag, value, user_name)
                             VALUES ($1, $2, $3, $4, $5)",
                            &[&node, &w.ts, &w.tag, &w.value, &w.by],
                        )
                        .await;
                    match done {
                        Ok(_) => break,
                        Err(e) => {
                            warn!(error = %e, "parameter write not stored yet; retrying");
                            db = None;
                        }
                    }
                }
                tokio::time::sleep(Duration::from_secs(5)).await;
            }
        }
    });
}

// ---------- the backup itself ----------

/// A parameter as it is now. `value` is `None` without a good value from the PLC.
#[derive(Debug, Clone, PartialEq)]
pub struct Current {
    pub address: String,
    pub description: String,
    pub unit: String,
    pub value: Option<String>,
}

fn current(live: &Live) -> BTreeMap<String, Current> {
    let mut out: BTreeMap<String, Current> = live
        .tags
        .read()
        .map(|tags| {
            tags.values()
                .filter(|t| t.parameter)
                .map(|t| {
                    let c = Current {
                        address: t.address.clone(),
                        description: t.description.clone(),
                        unit: t.unit.clone().unwrap_or_default(),
                        value: None,
                    };
                    (t.name.clone(), c)
                })
                .collect()
        })
        .unwrap_or_default();
    if let Ok(values) = live.values.read() {
        for (tag, c) in &mut out {
            c.value = values
                .get(tag.as_str())
                .filter(|s| s.quality.is_good())
                .and_then(|s| s.value.as_ref().map(text));
        }
    }
    out
}

/// The last stored state of a parameter.
#[derive(Debug, Clone, PartialEq)]
struct Stored {
    value: Option<String>,
    address: String,
}

/// What a backup has to write.
#[derive(Debug, Default, PartialEq)]
struct Diff {
    /// Rows for `param_value`: tag, value (`None` = no longer configured), address.
    store: Vec<(String, Option<String>, String)>,
    /// Tag, old value, new value, whether the address is another one than before.
    changed: Vec<(String, String, String, bool)>,
    unread: Vec<String>,
    added: usize,
    removed: usize,
}

fn compare(now: &BTreeMap<String, Current>, before: &HashMap<String, Stored>) -> Diff {
    let mut d = Diff::default();
    for (tag, c) in now {
        let Some(value) = &c.value else {
            d.unread.push(tag.clone());
            continue;
        };
        let row = (tag.clone(), Some(value.clone()), c.address.clone());
        match before.get(tag) {
            Some(Stored {
                value: Some(old),
                address,
            }) => {
                let moved = *address != c.address;
                if old != value {
                    d.changed
                        .push((tag.clone(), old.clone(), value.clone(), moved));
                }
                if old != value || moved {
                    d.store.push(row);
                }
            }
            _ => {
                d.added += 1;
                d.store.push(row);
            }
        }
    }
    for (tag, s) in before {
        if s.value.is_some() && !now.contains_key(tag) {
            d.removed += 1;
            d.store.push((tag.clone(), None, s.address.clone()));
        }
    }
    d
}

#[derive(Debug, Clone, Serialize)]
pub struct Summary {
    pub id: i64,
    pub parameters: usize,
    pub unread: usize,
    pub added: usize,
    pub removed: usize,
    pub changed: usize,
}

const DUE: &str = "
    WITH s AS (
        SELECT enabled, at_time, time_zone, now() AT TIME ZONE time_zone AS local
        FROM param_settings WHERE node = $1
    ), slot AS (
        SELECT enabled, (date_trunc('day', local) + at_time
            - CASE WHEN local::time >= at_time THEN interval '0' ELSE interval '1 day' END
            ) AT TIME ZONE time_zone AS last,
            (date_trunc('day', local) + at_time
            + CASE WHEN local::time >= at_time THEN interval '1 day' ELSE interval '0' END
            ) AT TIME ZONE time_zone AS next
        FROM s
    )
    SELECT enabled AND NOT EXISTS (
        SELECT 1 FROM param_backup
        WHERE node = $1 AND kind = 'schedule' AND ts >= slot.last), next, enabled
    FROM slot";

async fn ensure_settings(c: &Client, node: &str) -> Result<(), tokio_postgres::Error> {
    c.execute(
        "INSERT INTO param_settings (node) VALUES ($1) ON CONFLICT DO NOTHING",
        &[&node],
    )
    .await
    .map(|_| ())
}

/// Is the daily backup still to be made? Also true when its time passed while the
/// runtime was down.
async fn due(c: &Client, node: &str) -> Result<bool, tokio_postgres::Error> {
    ensure_settings(c, node).await?;
    Ok(c.query_one(DUE, &[&node]).await?.get(0))
}

/// Take a backup. `user` is `None` for the daily one. Returns `None` when another node
/// just made the daily backup.
async fn backup(
    c: &mut Client,
    node: &str,
    user: Option<&str>,
    now: &BTreeMap<String, Current>,
) -> Result<Option<Summary>, tokio_postgres::Error> {
    let tx = c.transaction().await?;
    tx.execute("SELECT pg_advisory_xact_lock($1)", &[&LOCK])
        .await?;
    if user.is_none() && !tx.query_one(DUE, &[&node]).await?.get::<_, bool>(0) {
        return Ok(None);
    }
    let before: HashMap<String, Stored> = tx
        .query(
            "SELECT DISTINCT ON (tag) tag, value, address FROM param_value
             WHERE node = $1 ORDER BY tag, backup_id DESC",
            &[&node],
        )
        .await?
        .iter()
        .map(|r| {
            let s = Stored {
                value: r.get(1),
                address: r.get(2),
            };
            (r.get(0), s)
        })
        .collect();
    let d = compare(now, &before);
    let n = |x: usize| i32::try_from(x).unwrap_or(i32::MAX);
    // clock_timestamp: now() is the start of the transaction, before the lock.
    let row = tx
        .query_one(
            "INSERT INTO param_backup
                (node, ts, kind, started_by, parameters, unread, added, removed, changed)
             VALUES ($1, clock_timestamp(), $2, $3, $4, $5, $6, $7, $8) RETURNING id, ts",
            &[
                &node,
                &if user.is_some() { "manual" } else { "schedule" },
                &user.unwrap_or("skipper-runtime"),
                &n(now.len()),
                &n(d.unread.len()),
                &n(d.added),
                &n(d.removed),
                &n(d.changed.len()),
            ],
        )
        .await?;
    let (id, ts): (i64, DateTime<Utc>) = (row.get(0), row.get(1));

    let tags: Vec<&str> = d.store.iter().map(|s| s.0.as_str()).collect();
    let vals: Vec<Option<&str>> = d.store.iter().map(|s| s.1.as_deref()).collect();
    let addrs: Vec<&str> = d.store.iter().map(|s| s.2.as_str()).collect();
    tx.execute(
        "INSERT INTO param_value (node, tag, backup_id, value, address)
         SELECT $1, t, $2, v, a FROM unnest($3::text[], $4::text[], $5::text[]) AS x(t, v, a)",
        &[&node, &id, &tags, &vals, &addrs],
    )
    .await?;
    tx.execute(
        "INSERT INTO param_unread (backup_id, tag) SELECT $1, unnest($2::text[])",
        &[&id, &d.unread],
    )
    .await?;

    let col = |f: fn(&(String, String, String, bool)) -> &str| -> Vec<&str> {
        d.changed.iter().map(f).collect()
    };
    let info = |f: fn(&Current) -> &str| -> Vec<&str> {
        d.changed
            .iter()
            .map(|c| now.get(&c.0).map_or("", f))
            .collect()
    };
    let moved: Vec<bool> = d.changed.iter().map(|c| c.3).collect();
    // A write counts from an hour before the previous backup: the value may not have
    // been read back yet when that backup was made.
    tx.execute(
        "INSERT INTO param_change (backup_id, node, ts, previous_ts, tag, address,
                description, unit, old_value, new_value, source, changed_by, written_at)
         SELECT $1, $2, $3, p.ts, x.tag, x.address, x.description, x.unit, x.old, x.new,
                CASE WHEN w.value = x.new THEN 'skipper' WHEN x.moved THEN 'address' ELSE 'outside' END,
                CASE WHEN w.value = x.new THEN w.user_name END,
                CASE WHEN w.value = x.new THEN w.ts END
         FROM unnest($4::text[], $5::text[], $6::text[], $7::text[], $8::text[], $9::text[], $10::bool[])
              AS x(tag, old, new, address, description, unit, moved)
         LEFT JOIN LATERAL (
              SELECT b.ts FROM param_backup b
              WHERE b.node = $2 AND b.id < $1
                AND NOT EXISTS (SELECT 1 FROM param_unread u WHERE u.backup_id = b.id AND u.tag = x.tag)
              ORDER BY b.id DESC LIMIT 1) p ON true
         LEFT JOIN LATERAL (
              SELECT value, user_name, ts FROM param_write
              WHERE node = $2 AND tag = x.tag AND ts > p.ts - interval '1 hour'
              ORDER BY ts DESC LIMIT 1) w ON true",
        &[
            &id,
            &node,
            &ts,
            &col(|c| &c.0),
            &col(|c| &c.1),
            &col(|c| &c.2),
            &info(|c| &c.address),
            &info(|c| &c.description),
            &info(|c| &c.unit),
            &moved,
        ],
    )
    .await?;
    tx.commit().await?;
    Ok(Some(Summary {
        id,
        parameters: now.len(),
        unread: d.unread.len(),
        added: d.added,
        removed: d.removed,
        changed: d.changed.len(),
    }))
}

/// Start the daily backup and the registration of writes.
pub fn spawn(live: Arc<Live>, conn: String, node: String, audit: Arc<Audit>) {
    let (tx, rx) = mpsc::unbounded_channel();
    let _ = live.param_writes.set(tx);
    spawn_writes(conn.clone(), node.clone(), rx);
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_secs(30));
        let mut waiting: Option<tokio::time::Instant> = None;
        let mut failed = false;
        loop {
            tick.tick().await;
            let now = current(&live);
            if now.is_empty() || live.role.read().is_ok_and(|r| *r == "standby") {
                waiting = None;
                continue;
            }
            let res: anyhow::Result<()> = async {
                let mut c = connect(&conn).await?;
                if !due(&c, &node).await? {
                    waiting = None;
                    return Ok(());
                }
                let since = *waiting.get_or_insert_with(tokio::time::Instant::now);
                if now.values().any(|c| c.value.is_none()) && since.elapsed() < WAIT_FOR_VALUES {
                    return Ok(());
                }
                if let Some(s) = backup(&mut c, &node, None, &now).await? {
                    done(&audit, "skipper-runtime", &node, &s).await;
                }
                waiting = None;
                Ok(())
            }
            .await;
            // Log a failure once, not every 30 seconds.
            match res {
                Err(e) if !failed => {
                    failed = true;
                    warn!(error = %e, "parameter backup failed; will keep retrying");
                }
                Err(_) => {}
                Ok(()) => failed = false,
            }
        }
    });
}

async fn done(audit: &Audit, by: &str, node: &str, s: &Summary) {
    info!(
        parameters = s.parameters,
        unread = s.unread,
        changed = s.changed,
        "parameter backup made"
    );
    audit
        .record(
            AuditEvent::new(Category::System, "parameter_backup", by)
                .object(node)
                .details(json!(s)),
        )
        .await;
}

// ---------- API ----------

fn internal(e: impl std::fmt::Display) -> Response {
    warn!(error = %e, "parameter backup");
    (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response()
}

async fn db(st: &ApiState) -> Result<Client, Response> {
    connect(&st.historian_conn)
        .await
        .map_err(|e| (StatusCode::SERVICE_UNAVAILABLE, e.to_string()).into_response())
}

#[derive(Debug, Default, Deserialize)]
struct NodeQ {
    /// Only on a screen server.
    #[serde(default)]
    node: String,
}

/// The nodes that have parameters to show here.
fn nodes(st: &ApiState) -> Vec<String> {
    let Some(screen) = st.live.screen.get() else {
        return vec![st.node.clone()];
    };
    let p = screen.placement();
    let mut out = vec![p.default_node];
    for n in p.devices.into_values() {
        if !out.contains(&n) {
            out.push(n);
        }
    }
    out[1..].sort_unstable();
    out
}

/// The node that is meant; a server of a node only knows itself.
fn node_of(st: &ApiState, wanted: &str) -> Result<String, Response> {
    let mut all = nodes(st);
    if wanted.is_empty() || st.live.screen.get().is_none() {
        return Ok(all.swap_remove(0));
    }
    all.into_iter()
        .find(|n| n == wanted)
        .ok_or_else(|| (StatusCode::NOT_FOUND, "this node reads no PLCs").into_response())
}

/// The parameters of one node as they are now.
fn current_of(st: &ApiState, node: &str) -> BTreeMap<String, Current> {
    let mut all = current(&st.live);
    if let (Some(screen), Ok(tags)) = (st.live.screen.get(), st.live.tags.read()) {
        let p = screen.placement();
        all.retain(|t, _| tags.get(t).is_some_and(|i| p.owner(&i.device) == node));
    }
    all
}

async fn page(State(st): State<St>, headers: HeaderMap) -> Response {
    if let Err(r) = require(&st, &headers, Role::Viewer) {
        return r;
    }
    Html(include_str!("../web/parameters.html")).into_response()
}

#[derive(Debug, Serialize, Deserialize)]
struct Settings {
    enabled: bool,
    /// `HH:MM`
    time: String,
    /// IANA name, e.g. `Europe/Amsterdam`.
    time_zone: String,
}

async fn settings(c: &Client, node: &str) -> Result<Settings, tokio_postgres::Error> {
    ensure_settings(c, node).await?;
    let r = c
        .query_one(
            "SELECT enabled, to_char(at_time, 'HH24:MI'), time_zone FROM param_settings WHERE node = $1",
            &[&node],
        )
        .await?;
    Ok(Settings {
        enabled: r.get(0),
        time: r.get(1),
        time_zone: r.get(2),
    })
}

async fn state(State(st): State<St>, headers: HeaderMap, Query(q): Query<NodeQ>) -> Response {
    if let Err(r) = require(&st, &headers, Role::Viewer) {
        return r;
    }
    let can_edit = require(&st, &headers, Role::Engineer).is_ok();
    let node = match node_of(&st, &q.node) {
        Ok(n) => n,
        Err(r) => return r,
    };
    let now = current_of(&st, &node);
    let c = match db(&st).await {
        Ok(c) => c,
        Err(r) => return r,
    };
    let res = async {
        let s = settings(&c, &node).await?;
        let next = c.query_one(DUE, &[&node]).await?;
        let backups = c
            .query(
                "SELECT id, ts, kind, started_by, parameters, unread, added, removed, changed
                 FROM param_backup WHERE node = $1 ORDER BY id DESC LIMIT 400",
                &[&node],
            )
            .await?;
        Ok::<_, tokio_postgres::Error>((s, next, backups))
    }
    .await;
    let (s, next, backups) = match res {
        Ok(x) => x,
        Err(e) => return internal(e),
    };
    let backups: Vec<_> = backups
        .iter()
        .map(|r| {
            json!({
                "id": r.get::<_, i64>(0), "ts": r.get::<_, DateTime<Utc>>(1),
                "kind": r.get::<_, String>(2), "by": r.get::<_, String>(3),
                "parameters": r.get::<_, i32>(4), "unread": r.get::<_, i32>(5),
                "added": r.get::<_, i32>(6), "removed": r.get::<_, i32>(7),
                "changed": r.get::<_, i32>(8),
            })
        })
        .collect();
    let next = next
        .get::<_, bool>(2)
        .then(|| next.get::<_, DateTime<Utc>>(1));
    Json(json!({
        "node": node, "nodes": nodes(&st), "settings": s, "next": next, "backups": backups, "can_edit": can_edit,
        "parameters": now.len(), "without_value": now.values().filter(|c| c.value.is_none()).count(),
    }))
    .into_response()
}

#[derive(Deserialize)]
struct ListQ {
    #[serde(default)]
    q: String,
    #[serde(default)]
    source: String,
    backup: Option<i64>,
    #[serde(default)]
    format: String,
    #[serde(default)]
    node: String,
}

impl ListQ {
    /// Substring pattern for LIKE.
    fn like(&self) -> String {
        let q = self.q.trim().replace('\\', "\\\\");
        format!("%{}%", q.replace('%', "\\%").replace('_', "\\_"))
    }
    /// Rows on the screen; a file is complete.
    fn limit(&self) -> i64 {
        if self.format == "csv" {
            i64::MAX
        } else {
            500
        }
    }
}

fn csv(name: &str, head: &str, rows: impl Iterator<Item = Vec<String>>) -> Response {
    // The BOM makes Excel read it as UTF-8.
    let mut out = format!("\u{feff}{head}\r\n");
    for r in rows {
        let cells: Vec<String> = r
            .iter()
            .map(|c| {
                if c.contains([';', '"', '\n', '\r']) {
                    format!("\"{}\"", c.replace('"', "\"\""))
                } else {
                    c.clone()
                }
            })
            .collect();
        out.push_str(&cells.join(";"));
        out.push_str("\r\n");
    }
    (
        [
            (header::CONTENT_TYPE, "text/csv; charset=utf-8".to_string()),
            (
                header::CONTENT_DISPOSITION,
                format!("attachment; filename=\"{name}.csv\""),
            ),
        ],
        out,
    )
        .into_response()
}

async fn changes(State(st): State<St>, headers: HeaderMap, Query(q): Query<ListQ>) -> Response {
    if let Err(r) = require(&st, &headers, Role::Viewer) {
        return r;
    }
    let node = match node_of(&st, &q.node) {
        Ok(n) => n,
        Err(r) => return r,
    };
    let c = match db(&st).await {
        Ok(c) => c,
        Err(r) => return r,
    };
    let rows = c
        .query(
            "SELECT backup_id, ts, previous_ts, tag, address, description, unit, old_value,
                    new_value, source, changed_by, written_at
             FROM param_change
             WHERE node = $1 AND (tag ILIKE $2 OR description ILIKE $2)
               AND ($3 = '' OR source = $3) AND ($4::bigint IS NULL OR backup_id = $4)
             ORDER BY id DESC LIMIT $5",
            &[&node, &q.like(), &q.source, &q.backup, &q.limit()],
        )
        .await;
    let rows = match rows {
        Ok(r) => r,
        Err(e) => return internal(e),
    };
    let scope = Scope::asking(&st, &headers);
    let rows: Vec<_> = rows
        .into_iter()
        .filter(|r| scope.sees_tag(r.get(3)))
        .collect();
    let time = |r: &tokio_postgres::Row, i: usize| r.get::<_, Option<DateTime<Utc>>>(i);
    if q.format == "csv" {
        let iso = |t: Option<DateTime<Utc>>| t.map(|t| t.to_rfc3339()).unwrap_or_default();
        return csv(
            "parameter-changes",
            "found;previous_backup;tag;old;new;unit;source;changed_by;written_at;address;description",
            rows.iter().map(|r| {
                vec![
                    iso(time(r, 1)),
                    iso(time(r, 2)),
                    r.get(3),
                    r.get(7),
                    r.get(8),
                    r.get(6),
                    r.get(9),
                    r.get::<_, Option<String>>(10).unwrap_or_default(),
                    iso(time(r, 11)),
                    r.get(4),
                    r.get(5),
                ]
            }),
        );
    }
    let list: Vec<_> = rows
        .iter()
        .map(|r| {
            json!({
                "backup": r.get::<_, i64>(0), "ts": time(r, 1), "previous_ts": time(r, 2),
                "tag": r.get::<_, String>(3), "address": r.get::<_, String>(4),
                "description": r.get::<_, String>(5), "unit": r.get::<_, String>(6),
                "old": r.get::<_, String>(7), "new": r.get::<_, String>(8),
                "source": r.get::<_, String>(9), "by": r.get::<_, Option<String>>(10),
                "written_at": time(r, 11),
            })
        })
        .collect();
    Json(list).into_response()
}

async fn values(State(st): State<St>, headers: HeaderMap, Query(q): Query<ListQ>) -> Response {
    if let Err(r) = require(&st, &headers, Role::Viewer) {
        return r;
    }
    let Some(id) = q.backup else {
        return (StatusCode::BAD_REQUEST, "backup is required").into_response();
    };
    let c = match db(&st).await {
        Ok(c) => c,
        Err(r) => return r,
    };
    let node = match node_of(&st, &q.node) {
        Ok(n) => n,
        Err(r) => return r,
    };
    // Unread now but known before: the older value, marked. Never read: listed without one.
    let rows = c
        .query(
            "WITH v AS (
                SELECT DISTINCT ON (tag) tag, value, address FROM param_value
                WHERE node = $1 AND backup_id <= $2 ORDER BY tag, backup_id DESC
             ), u AS (SELECT tag FROM param_unread WHERE backup_id = $2)
             SELECT coalesce(v.tag, u.tag), v.value, coalesce(v.address, ''), u.tag IS NOT NULL
             FROM v FULL JOIN u ON u.tag = v.tag
             WHERE (v.value IS NOT NULL OR u.tag IS NOT NULL) AND coalesce(v.tag, u.tag) ILIKE $3
               AND EXISTS (SELECT 1 FROM param_backup WHERE id = $2 AND node = $1)
             ORDER BY 1 LIMIT $4",
            &[&node, &id, &q.like(), &q.limit()],
        )
        .await;
    let rows = match rows {
        Ok(r) => r,
        Err(e) => return internal(e),
    };
    let scope = Scope::asking(&st, &headers);
    let rows: Vec<_> = rows
        .into_iter()
        .filter(|r| scope.sees_tag(r.get(0)))
        .collect();
    let now = current_of(&st, &node);
    let meta = |tag: &str| {
        now.get(tag)
            .map(|c| (c.unit.clone(), c.description.clone()))
            .unwrap_or_default()
    };
    let value = |r: &tokio_postgres::Row| r.get::<_, Option<String>>(1);
    if q.format == "csv" {
        return csv(
            &format!("parameters-{id}"),
            "tag;value;unit;read;address;description",
            rows.iter().map(|r| {
                let tag: String = r.get(0);
                let (unit, description) = meta(&tag);
                let read = if r.get::<_, bool>(3) { "no" } else { "yes" };
                vec![
                    tag,
                    value(r).unwrap_or_default(),
                    unit,
                    read.into(),
                    r.get(2),
                    description,
                ]
            }),
        );
    }
    let list: Vec<_> = rows
        .iter()
        .map(|r| {
            let tag: String = r.get(0);
            let (unit, description) = meta(&tag);
            json!({ "tag": tag, "value": value(r), "address": r.get::<_, String>(2),
                    "unread": r.get::<_, bool>(3), "unit": unit, "description": description })
        })
        .collect();
    Json(list).into_response()
}

async fn run_now(State(st): State<St>, headers: HeaderMap, Query(q): Query<NodeQ>) -> Response {
    let user = match require(&st, &headers, Role::Engineer) {
        Ok(u) => u,
        Err(r) => return r,
    };
    if st.live.role.read().is_ok_and(|r| *r == "standby") {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            "this node is standby; use the active node",
        )
            .into_response();
    }
    let node = match node_of(&st, &q.node) {
        Ok(n) => n,
        Err(r) => return r,
    };
    // Without its values everything would count as not read.
    if st.live.screen.get().is_some_and(|s| !s.is_active(&node)) {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            format!("no connection to the active server of {node}"),
        )
            .into_response();
    }
    let now = current_of(&st, &node);
    if now.is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            "no attribute is marked as a parameter in the deployed templates",
        )
            .into_response();
    }
    let mut c = match db(&st).await {
        Ok(c) => c,
        Err(r) => return r,
    };
    match backup(&mut c, &node, Some(&user), &now).await {
        Ok(Some(s)) => {
            done(&st.audit, &user, &node, &s).await;
            Json(s).into_response()
        }
        Ok(None) => StatusCode::NO_CONTENT.into_response(),
        Err(e) => internal(e),
    }
}

async fn put_settings(
    State(st): State<St>,
    headers: HeaderMap,
    Query(q): Query<NodeQ>,
    Json(new): Json<Settings>,
) -> Response {
    let user = match require(&st, &headers, Role::Engineer) {
        Ok(u) => u,
        Err(r) => return r,
    };
    if chrono::NaiveTime::parse_from_str(&new.time, "%H:%M").is_err() {
        return (StatusCode::BAD_REQUEST, "time must be HH:MM").into_response();
    }
    let node = match node_of(&st, &q.node) {
        Ok(n) => n,
        Err(r) => return r,
    };
    let c = match db(&st).await {
        Ok(c) => c,
        Err(r) => return r,
    };
    let res = async {
        let known = c
            .query_opt(
                "SELECT 1 FROM pg_timezone_names WHERE name = $1",
                &[&new.time_zone],
            )
            .await?;
        if known.is_none() {
            return Ok(None);
        }
        let old = settings(&c, &node).await?;
        c.execute(
            "UPDATE param_settings SET enabled = $2, at_time = $3::text::time, time_zone = $4,
                    changed_by = $5, changed_at = now() WHERE node = $1",
            &[&node, &new.enabled, &new.time, &new.time_zone, &user],
        )
        .await?;
        Ok::<_, tokio_postgres::Error>(Some(old))
    }
    .await;
    match res {
        Ok(Some(old)) => {
            st.audit
                .record(
                    AuditEvent::new(Category::Engineering, "parameter_backup_settings", &user)
                        .object(node.clone())
                        .change(Some(json!(old)), Some(json!(new))),
                )
                .await;
            Json(json!({ "ok": true })).into_response()
        }
        Ok(None) => (StatusCode::BAD_REQUEST, "unknown time zone").into_response(),
        Err(e) => internal(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn now(list: &[(&str, &str, Option<&str>)]) -> BTreeMap<String, Current> {
        list.iter()
            .map(|(tag, address, value)| {
                let c = Current {
                    address: (*address).into(),
                    description: "d".into(),
                    unit: "s".into(),
                    value: value.map(str::to_string),
                };
                ((*tag).to_string(), c)
            })
            .collect()
    }

    fn before(list: &[(&str, &str, Option<&str>)]) -> HashMap<String, Stored> {
        list.iter()
            .map(|(tag, address, value)| {
                let s = Stored {
                    value: value.map(str::to_string),
                    address: (*address).into(),
                };
                ((*tag).to_string(), s)
            })
            .collect()
    }

    #[test]
    fn stores_only_what_differs() {
        let b = before(&[
            ("Same", "A1", Some("1")),
            ("Changed", "A2", Some("2")),
            ("Moved", "A3", Some("3")),
            ("Offline", "A4", Some("4")),
            ("Gone", "A5", Some("5")),
            ("GoneBefore", "A6", None),
            ("Back", "A7", None),
        ]);
        let n = now(&[
            ("Same", "A1", Some("1")),
            ("Changed", "A2", Some("20")),
            ("Moved", "B3", Some("30")),
            ("Offline", "A4", None),
            ("Back", "A7", Some("7")),
            ("New", "A8", Some("8")),
        ]);
        let d = compare(&n, &b);
        assert_eq!(
            d.changed,
            [
                ("Changed".into(), "2".into(), "20".into(), false),
                ("Moved".into(), "3".into(), "30".into(), true),
            ]
        );
        // A PLC that is off does not look like a change, nor like a removal.
        assert_eq!(d.unread, ["Offline"]);
        assert_eq!((d.added, d.removed), (2, 1));
        let mut stored: Vec<_> = d.store.iter().map(|s| s.0.as_str()).collect();
        stored.sort_unstable();
        assert_eq!(stored, ["Back", "Changed", "Gone", "Moved", "New"]);
    }

    /// The whole cycle on a real database: `SKIPPER_TEST_DB="host=... dbname=..."`.
    #[tokio::test]
    async fn attributes_changes_in_the_database() {
        let Ok(conn) = std::env::var("SKIPPER_TEST_DB") else {
            return;
        };
        let run = async {
            let mut c = connect(&conn).await?;
            let node = format!("test-{}", std::process::id());
            assert!(due(&c, &node).await?, "never made: due at once");
            let mut n = now(&[
                ("V.Delay", "A1", Some("5")),
                ("V.Limit", "A2", Some("40")),
                ("V.Off", "A3", Some("1")),
            ]);
            let s = backup(&mut c, &node, None, &n).await?;
            assert_eq!(s.map(|s| (s.added, s.changed)), Some((3, 0)));
            assert!(!due(&c, &node).await?);
            assert!(
                backup(&mut c, &node, None, &n).await?.is_none(),
                "a second daily backup is skipped"
            );
            // Delay written by anna, Limit changed in the PLC, Off not readable.
            c.execute(
                "INSERT INTO param_write (node, ts, tag, value, user_name) VALUES
                 ($1, now(), 'V.Delay', '6', 'anna'), ($1, now(), 'V.Limit', '41', 'anna')",
                &[&node],
            )
            .await?;
            for (tag, v) in [
                ("V.Delay", Some("6")),
                ("V.Limit", Some("42")),
                ("V.Off", None),
            ] {
                if let Some(c) = n.get_mut(tag) {
                    c.value = v.map(str::to_string);
                }
            }
            let s = backup(&mut c, &node, Some("bert"), &n).await?;
            assert_eq!(s.map(|s| (s.changed, s.unread)), Some((2, 1)));
            let rows = c
                .query(
                    "SELECT tag, old_value, new_value, source, changed_by FROM param_change
                     WHERE node = $1 ORDER BY tag",
                    &[&node],
                )
                .await?;
            let got: Vec<(String, String, String, String, Option<String>)> = rows
                .iter()
                .map(|r| (r.get(0), r.get(1), r.get(2), r.get(3), r.get(4)))
                .collect();
            let row = |t: &str, o: &str, n: &str, s: &str, by: Option<&str>| {
                let f = |x: &str| x.to_string();
                (f(t), f(o), f(n), f(s), by.map(f))
            };
            assert_eq!(
                got,
                [
                    row("V.Delay", "5", "6", "skipper", Some("anna")),
                    row("V.Limit", "40", "42", "outside", None),
                ]
            );
            anyhow::Ok(())
        };
        if let Err(e) = run.await {
            panic!("{e:#}");
        }
    }
}
