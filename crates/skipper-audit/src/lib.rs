//! # skipper-audit
//!
//! The audit trail: who did what, when, from where, and with what result.
//! Operator writes, alarm acknowledgements, logins, deploys of objects (with
//! their versions) all end up here.
//!
//! It lives in its **own database**, separate from the historian, so it can
//! have its own retention, backup and access rights.
//!
//! Integrity:
//!
//! * The table is append-only: a trigger rejects `UPDATE` and `DELETE`.
//! * Every row carries a SHA-256 hash over its content and the hash of the
//!   previous row. [`AuditLog::verify`] recomputes the chain, so tampering
//!   (even by someone who disabled the trigger) is detected.
//! * Grant the Skipper service account only `INSERT` and `SELECT` on the table.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value as Json;
use thiserror::Error;
use tokio::sync::{MappedMutexGuard, Mutex, MutexGuard};
use tokio_postgres::Client;
use tracing::info;

/// Broad kind of event, used for filtering.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Category {
    /// An operator changed something in the process (setpoint, start/stop, mode).
    OperatorAction,
    /// Alarm acknowledged, shelved, ...
    Alarm,
    /// Engineering change: object created, changed, deployed, deleted.
    Engineering,
    /// Login, logout, failed login, rights changed.
    Security,
    /// Service start/stop, failover, driver connect/disconnect.
    System,
    /// Batch / recipe events (ISA-88).
    Batch,
    /// Scripts: compile errors, failed writes, host restarts.
    Script,
}

impl Category {
    pub fn as_str(&self) -> &'static str {
        match self {
            Category::OperatorAction => "operator_action",
            Category::Alarm => "alarm",
            Category::Engineering => "engineering",
            Category::Security => "security",
            Category::System => "system",
            Category::Batch => "batch",
            Category::Script => "script",
        }
    }

    fn parse(s: &str) -> Category {
        match s {
            "operator_action" => Category::OperatorAction,
            "alarm" => Category::Alarm,
            "engineering" => Category::Engineering,
            "security" => Category::Security,
            "batch" => Category::Batch,
            "script" => Category::Script,
            _ => Category::System,
        }
    }
}

/// One audit event. Build with [`AuditEvent::new`] and the `with_*` helpers.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AuditEvent {
    pub ts: DateTime<Utc>,
    pub category: Category,
    /// What happened, e.g. `write`, `ack`, `deploy`, `login`.
    pub action: String,
    pub user: String,
    /// Workstation or client the action came from.
    pub station: Option<String>,
    /// Object (e.g. `P101`) or tag the action was about.
    pub object: Option<String>,
    pub attribute: Option<String>,
    pub old_value: Option<Json>,
    pub new_value: Option<Json>,
    /// Comment / reason entered by the user.
    pub comment: Option<String>,
    /// `success`, or `failure: <reason>`.
    pub outcome: String,
    pub details: Option<Json>,
}

impl AuditEvent {
    pub fn new(category: Category, action: impl Into<String>, user: impl Into<String>) -> Self {
        Self {
            ts: Utc::now(),
            category,
            action: action.into(),
            user: user.into(),
            station: None,
            object: None,
            attribute: None,
            old_value: None,
            new_value: None,
            comment: None,
            outcome: "success".into(),
            details: None,
        }
    }

    pub fn station(mut self, s: impl Into<String>) -> Self {
        self.station = Some(s.into());
        self
    }
    pub fn object(mut self, o: impl Into<String>) -> Self {
        self.object = Some(o.into());
        self
    }
    pub fn attribute(mut self, a: impl Into<String>) -> Self {
        self.attribute = Some(a.into());
        self
    }
    pub fn change(mut self, old: Option<Json>, new: Option<Json>) -> Self {
        self.old_value = old;
        self.new_value = new;
        self
    }
    pub fn comment(mut self, c: impl Into<String>) -> Self {
        self.comment = Some(c.into());
        self
    }
    pub fn failed(mut self, reason: impl std::fmt::Display) -> Self {
        self.outcome = format!("failure: {reason}");
        self
    }
    pub fn details(mut self, d: Json) -> Self {
        self.details = Some(d);
        self
    }
}

/// A stored event with its id.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct StoredEvent {
    pub id: i64,
    pub recorded_at: DateTime<Utc>,
    #[serde(flatten)]
    pub event: AuditEvent,
}

#[derive(Debug, Error)]
pub enum AuditError {
    #[error("audit database: {0}")]
    Db(#[from] tokio_postgres::Error),
}

/// Filter for [`AuditLog::query`].
#[derive(Debug, Clone, Default)]
pub struct AuditQuery {
    pub from: Option<DateTime<Utc>>,
    pub to: Option<DateTime<Utc>>,
    pub user: Option<String>,
    pub object: Option<String>,
    pub category: Option<Category>,
    pub limit: i64,
}

const MIGRATIONS: &[(i32, &str)] = &[(
    1,
    r#"
    CREATE TABLE audit_event (
        id          bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
        ts          timestamptz NOT NULL,
        recorded_at timestamptz NOT NULL DEFAULT clock_timestamp(),
        category    text NOT NULL,
        action      text NOT NULL,
        user_name   text NOT NULL,
        station     text,
        object      text,
        attribute   text,
        old_value   jsonb,
        new_value   jsonb,
        comment     text,
        outcome     text NOT NULL,
        details     jsonb,
        prev_hash   bytea,
        hash        bytea NOT NULL
    );
    CREATE INDEX audit_event_ts ON audit_event (ts);
    CREATE INDEX audit_event_object ON audit_event (object, ts);
    CREATE INDEX audit_event_user ON audit_event (user_name, ts);

    -- Canonical text that is hashed. Unit separator (0x1F) between fields, NULL as a fixed marker.
    CREATE FUNCTION audit_payload(ts timestamptz, category text, action text, user_name text, station text,
                                  object text, attribute text, old_value jsonb, new_value jsonb,
                                  comment text, outcome text, details jsonb)
    RETURNS text LANGUAGE sql IMMUTABLE AS $$
        SELECT array_to_string(ARRAY[
            (extract(epoch FROM ts) * 1000000)::bigint::text,
            category, action, user_name,
            coalesce(station, E'\x01'), coalesce(object, E'\x01'), coalesce(attribute, E'\x01'),
            coalesce(old_value::text, E'\x01'), coalesce(new_value::text, E'\x01'),
            coalesce(comment, E'\x01'), outcome, coalesce(details::text, E'\x01')
        ], E'\x1f')
    $$;

    CREATE FUNCTION audit_event_append_only() RETURNS trigger LANGUAGE plpgsql AS $$
    BEGIN
        RAISE EXCEPTION 'audit_event is append-only';
    END $$;
    CREATE TRIGGER audit_event_no_update BEFORE UPDATE OR DELETE ON audit_event
        FOR EACH ROW EXECUTE FUNCTION audit_event_append_only();
    CREATE TRIGGER audit_event_no_truncate BEFORE TRUNCATE ON audit_event
        FOR EACH STATEMENT EXECUTE FUNCTION audit_event_append_only();
    "#,
)];

/// Connection to the audit database.
pub struct AuditLog {
    conn: String,
    /// `None` until connected, and again after the connection was lost:
    /// every call reconnects when needed.
    client: Mutex<Option<Client>>,
}

impl AuditLog {
    /// Connect and create/upgrade the schema.
    pub async fn connect(conn: &str) -> Result<AuditLog, AuditError> {
        let log = AuditLog::lazy(conn);
        drop(log.client().await?);
        Ok(log)
    }

    /// A log that connects on first use (and reconnects after a lost
    /// connection), so a runtime can start while the audit database is down.
    pub fn lazy(conn: &str) -> AuditLog {
        AuditLog {
            conn: conn.to_string(),
            client: Mutex::new(None),
        }
    }

    /// Whether the last call had a working connection.
    pub async fn is_connected(&self) -> bool {
        self.client
            .lock()
            .await
            .as_ref()
            .is_some_and(|c| !c.is_closed())
    }

    async fn client(&self) -> Result<MappedMutexGuard<'_, Client>, AuditError> {
        let mut g = self.client.lock().await;
        if g.as_ref().is_none_or(|c| c.is_closed()) {
            *g = None;
            let (mut client, connection) = skipper_pg::connect(&self.conn).await?;
            tokio::spawn(async move {
                if let Err(e) = connection.await {
                    tracing::warn!(error = %e, "audit database connection closed");
                }
            });
            migrate(&mut client).await?;
            *g = Some(client);
        }
        Ok(MutexGuard::map(g, |c| match c {
            Some(c) => c,
            None => unreachable!("connected above"),
        }))
    }

    /// Append an event. Returns its id. The call returns only after the row is committed.
    pub async fn record(&self, e: &AuditEvent) -> Result<i64, AuditError> {
        let mut c = self.client().await?;
        let tx = c.transaction().await?;
        // One writer at a time keeps the hash chain linear.
        tx.execute("SELECT pg_advisory_xact_lock(7_202_613)", &[])
            .await?;
        let row = tx
            .query_one(
                "WITH prev AS (SELECT hash FROM audit_event ORDER BY id DESC LIMIT 1)
                 INSERT INTO audit_event (ts, category, action, user_name, station, object, attribute,
                                          old_value, new_value, comment, outcome, details, prev_hash, hash)
                 SELECT $1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, (SELECT hash FROM prev),
                        sha256(coalesce((SELECT hash FROM prev), ''::bytea)
                               || convert_to(audit_payload($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12), 'UTF8'))
                 RETURNING id",
                &[
                    &e.ts,
                    &e.category.as_str(),
                    &e.action,
                    &e.user,
                    &e.station,
                    &e.object,
                    &e.attribute,
                    &e.old_value,
                    &e.new_value,
                    &e.comment,
                    &e.outcome,
                    &e.details,
                ],
            )
            .await?;
        tx.commit().await?;
        let id: i64 = row.get(0);
        info!(id, user = %e.user, action = %e.action, object = ?e.object, outcome = %e.outcome, "audit");
        Ok(id)
    }

    /// Record many events in one transaction (a bulk import saves thousands of objects;
    /// one commit per event would take minutes). The hash chain is the same as when
    /// they are recorded one by one. Returns the ids in order.
    pub async fn record_many(&self, events: &[AuditEvent]) -> Result<Vec<i64>, AuditError> {
        if events.is_empty() {
            return Ok(Vec::new());
        }
        let mut c = self.client().await?;
        let tx = c.transaction().await?;
        tx.execute("SELECT pg_advisory_xact_lock(7_202_613)", &[])
            .await?;
        let st = tx
            .prepare(
                "WITH prev AS (SELECT hash FROM audit_event ORDER BY id DESC LIMIT 1)
                 INSERT INTO audit_event (ts, category, action, user_name, station, object, attribute,
                                          old_value, new_value, comment, outcome, details, prev_hash, hash)
                 SELECT $1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, (SELECT hash FROM prev),
                        sha256(coalesce((SELECT hash FROM prev), ''::bytea)
                               || convert_to(audit_payload($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12), 'UTF8'))
                 RETURNING id",
            )
            .await?;
        let mut ids = Vec::with_capacity(events.len());
        for e in events {
            let row = tx
                .query_one(
                    &st,
                    &[
                        &e.ts,
                        &e.category.as_str(),
                        &e.action,
                        &e.user,
                        &e.station,
                        &e.object,
                        &e.attribute,
                        &e.old_value,
                        &e.new_value,
                        &e.comment,
                        &e.outcome,
                        &e.details,
                    ],
                )
                .await?;
            ids.push(row.get(0));
        }
        tx.commit().await?;
        info!(count = ids.len(), user = %events[0].user, action = %events[0].action, "audit (batch)");
        Ok(ids)
    }

    /// Recompute the hash chain. Returns the id of the first row that does not match, or `None` if intact.
    pub async fn verify(&self) -> Result<Option<i64>, AuditError> {
        let c = self.client().await?;
        let row = c
            .query_opt(
                "SELECT id FROM (
                    SELECT id, hash, prev_hash, lag(hash) OVER (ORDER BY id) AS lag_hash,
                           audit_payload(ts, category, action, user_name, station, object, attribute,
                                         old_value, new_value, comment, outcome, details) AS payload
                      FROM audit_event) x
                 WHERE prev_hash IS DISTINCT FROM lag_hash
                    OR hash <> sha256(coalesce(lag_hash, ''::bytea) || convert_to(payload, 'UTF8'))
                 ORDER BY id LIMIT 1",
                &[],
            )
            .await?;
        Ok(row.map(|r| r.get(0)))
    }

    /// The last successful event with this action of each of these objects.
    pub async fn latest(
        &self,
        action: &str,
        objects: &[String],
    ) -> Result<Vec<StoredEvent>, AuditError> {
        let c = self.client().await?;
        // One step in the index on (object, ts) per object, however long the trail is.
        let rows = c
            .query(
                "SELECT e.id, e.recorded_at, e.ts, e.category, e.action, e.user_name, e.station,
                        e.object, e.attribute, e.old_value, e.new_value, e.comment, e.outcome, e.details
                   FROM unnest($1::text[]) AS o(name)
                  CROSS JOIN LATERAL (
                        SELECT * FROM audit_event
                         WHERE object = o.name AND action = $2 AND outcome = 'success'
                         ORDER BY ts DESC LIMIT 1) e",
                &[&objects, &action],
            )
            .await?;
        Ok(rows.iter().map(stored).collect())
    }

    /// Newest first.
    pub async fn query(&self, q: &AuditQuery) -> Result<Vec<StoredEvent>, AuditError> {
        let c = self.client().await?;
        let limit = if q.limit <= 0 { 1000 } else { q.limit };
        let cat = q.category.map(|c| c.as_str().to_string());
        let rows = c
            .query(
                "SELECT id, recorded_at, ts, category, action, user_name, station, object, attribute,
                        old_value, new_value, comment, outcome, details
                   FROM audit_event
                  WHERE ($1::timestamptz IS NULL OR ts >= $1)
                    AND ($2::timestamptz IS NULL OR ts < $2)
                    AND ($3::text IS NULL OR user_name = $3)
                    AND ($4::text IS NULL OR object = $4)
                    AND ($5::text IS NULL OR category = $5)
                  ORDER BY id DESC
                  LIMIT $6",
                &[&q.from, &q.to, &q.user, &q.object, &cat, &limit],
            )
            .await?;
        Ok(rows.iter().map(stored).collect())
    }
}

fn stored(r: &tokio_postgres::Row) -> StoredEvent {
    StoredEvent {
        id: r.get(0),
        recorded_at: r.get(1),
        event: AuditEvent {
            ts: r.get(2),
            category: Category::parse(r.get(3)),
            action: r.get(4),
            user: r.get(5),
            station: r.get(6),
            object: r.get(7),
            attribute: r.get(8),
            old_value: r.get(9),
            new_value: r.get(10),
            comment: r.get(11),
            outcome: r.get(12),
            details: r.get(13),
        },
    }
}

async fn migrate(client: &mut Client) -> Result<(), tokio_postgres::Error> {
    let tx = client.transaction().await?;
    tx.execute("SELECT pg_advisory_xact_lock(7_202_612)", &[])
        .await?;
    tx.batch_execute(
        "CREATE TABLE IF NOT EXISTS skipper_schema (
            component  text NOT NULL,
            version    integer NOT NULL,
            applied_at timestamptz NOT NULL DEFAULT now(),
            PRIMARY KEY (component, version)
        )",
    )
    .await?;
    let current: i32 = tx
        .query_one(
            "SELECT coalesce(max(version), 0) FROM skipper_schema WHERE component = 'audit'",
            &[],
        )
        .await?
        .get(0);
    for (version, sql) in MIGRATIONS.iter().filter(|(v, _)| *v > current) {
        tx.batch_execute(sql).await?;
        tx.execute(
            "INSERT INTO skipper_schema (component, version) VALUES ('audit', $1)",
            &[version],
        )
        .await?;
    }
    tx.commit().await
}
