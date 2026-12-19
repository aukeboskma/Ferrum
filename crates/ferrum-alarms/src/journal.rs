//! Alarm journal: every transition in PostgreSQL (in the historian database).
//!
//! Next to the journal (`alarm_event`, append-only) the table `alarm_current`
//! holds one row per alarm that is in the alarm list. It is updated in the same
//! transaction as the journal, so a node that takes over (redundancy) or
//! restarts can rebuild the alarm list with [`open_alarms`] instead of raising
//! every active alarm again and losing the acknowledgements.

use crate::{AlarmState, Event, Phase, Transition};
use chrono::{DateTime, Utc};
use serde::Serialize;
use std::sync::Arc;
use tokio_postgres::Client;

const MIGRATIONS: &[(i32, &str)] = &[
    (
        1,
        r#"
    CREATE TABLE alarm_event (
        id        bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
        ts        timestamptz NOT NULL,
        tag       text NOT NULL,
        alarm     text NOT NULL,
        event     text NOT NULL,
        priority  smallint NOT NULL,
        message   text NOT NULL,
        value     text,
        user_name text
    );
    CREATE INDEX alarm_event_ts ON alarm_event (ts);
    CREATE INDEX alarm_event_tag ON alarm_event (tag, ts);
    "#,
    ),
    (
        2,
        r#"
    CREATE TABLE alarm_current (
        tag        text NOT NULL,
        alarm      text NOT NULL,
        phase      text NOT NULL,
        priority   smallint NOT NULL,
        message    text NOT NULL,
        value      text,
        raised_at  timestamptz NOT NULL,
        changed_at timestamptz NOT NULL,
        acked_by   text,
        PRIMARY KEY (tag, alarm)
    );
    -- Fill it from the journal once (installations from before this table).
    INSERT INTO alarm_current (tag, alarm, phase, priority, message, value, raised_at, changed_at, acked_by)
    SELECT l.tag, l.alarm,
           CASE l.event WHEN 'raised' THEN 'active_unacked' WHEN 'acked' THEN 'active_acked' ELSE 'returned_unacked' END,
           l.priority, l.message, l.value,
           coalesce((SELECT max(r.ts) FROM alarm_event r WHERE r.tag = l.tag AND r.alarm = l.alarm AND r.event = 'raised'), l.ts),
           l.ts,
           CASE WHEN l.event = 'acked' THEN l.user_name END
      FROM (SELECT DISTINCT ON (tag, alarm) * FROM alarm_event ORDER BY tag, alarm, id DESC) l
     WHERE l.event <> 'normal';
    "#,
    ),
];

pub async fn migrate(client: &mut Client) -> Result<(), tokio_postgres::Error> {
    let tx = client.transaction().await?;
    tx.execute("SELECT pg_advisory_xact_lock(7_202_612)", &[])
        .await?;
    tx.batch_execute(
        "CREATE TABLE IF NOT EXISTS ferrum_schema (
            component text NOT NULL, version integer NOT NULL,
            applied_at timestamptz NOT NULL DEFAULT now(), PRIMARY KEY (component, version))",
    )
    .await?;
    let current: i32 = tx
        .query_one(
            "SELECT coalesce(max(version), 0) FROM ferrum_schema WHERE component = 'alarms'",
            &[],
        )
        .await?
        .get(0);
    for (version, sql) in MIGRATIONS.iter().filter(|(v, _)| *v > current) {
        tx.batch_execute(sql).await?;
        tx.execute(
            "INSERT INTO ferrum_schema (component, version) VALUES ('alarms', $1)",
            &[version],
        )
        .await?;
    }
    tx.commit().await
}

/// Store transitions (in order) in the journal and update `alarm_current`, in one transaction.
pub async fn write(client: &mut Client, items: &[Transition]) -> Result<(), tokio_postgres::Error> {
    if items.is_empty() {
        return Ok(());
    }
    let tx = client.transaction().await?;
    let ts: Vec<DateTime<Utc>> = items.iter().map(|t| t.ts).collect();
    let tag: Vec<String> = items.iter().map(|t| t.tag.to_string()).collect();
    let alarm: Vec<String> = items.iter().map(|t| t.alarm.clone()).collect();
    let event: Vec<String> = items.iter().map(|t| t.event.as_str().to_string()).collect();
    let prio: Vec<i16> = items.iter().map(|t| i16::from(t.priority)).collect();
    let msg: Vec<String> = items.iter().map(|t| t.message.clone()).collect();
    let val: Vec<Option<String>> = items.iter().map(|t| t.value.clone()).collect();
    let user: Vec<Option<String>> = items.iter().map(|t| t.user.clone()).collect();
    tx.execute(
            "INSERT INTO alarm_event (ts, tag, alarm, event, priority, message, value, user_name)
             SELECT * FROM unnest($1::timestamptz[], $2::text[], $3::text[], $4::text[], $5::int2[], $6::text[], $7::text[], $8::text[])",
            &[&ts, &tag, &alarm, &event, &prio, &msg, &val, &user],
        )
        .await?;
    for t in items {
        let tag = t.tag.as_ref();
        let prio = i16::from(t.priority);
        match t.event {
            Event::Raised => {
                tx.execute(
                    "INSERT INTO alarm_current (tag, alarm, phase, priority, message, value, raised_at, changed_at)
                     VALUES ($1, $2, 'active_unacked', $3, $4, $5, $6, $6)
                     ON CONFLICT (tag, alarm) DO UPDATE
                        SET phase = 'active_unacked', priority = $3, message = $4, value = $5, changed_at = $6",
                    &[&tag, &t.alarm, &prio, &t.message, &t.value, &t.ts],
                )
                .await?;
            }
            Event::Cleared => {
                tx.execute(
                    "UPDATE alarm_current
                        SET phase = CASE WHEN phase = 'active_unacked' THEN 'returned_unacked' ELSE phase END,
                            value = $3, changed_at = $4
                      WHERE tag = $1 AND alarm = $2",
                    &[&tag, &t.alarm, &t.value, &t.ts],
                )
                .await?;
            }
            Event::Acked => {
                tx.execute(
                    "UPDATE alarm_current
                        SET phase = CASE WHEN phase = 'active_unacked' THEN 'active_acked' ELSE phase END,
                            acked_by = $3, changed_at = $4
                      WHERE tag = $1 AND alarm = $2",
                    &[&tag, &t.alarm, &t.user, &t.ts],
                )
                .await?;
            }
            Event::Normal => {
                tx.execute(
                    "DELETE FROM alarm_current WHERE tag = $1 AND alarm = $2",
                    &[&tag, &t.alarm],
                )
                .await?;
            }
        }
    }
    tx.commit().await
}

/// The alarm list as stored by [`write`]: what a node needs to continue where the previous one stopped.
/// Translated messages are not stored; they come back with the next transition.
pub async fn open_alarms(client: &Client) -> Result<Vec<AlarmState>, tokio_postgres::Error> {
    let rows = client
        .query(
            "SELECT tag, alarm, phase, priority, message, value, raised_at, changed_at, acked_by
               FROM alarm_current",
            &[],
        )
        .await?;
    Ok(rows
        .iter()
        .filter_map(|r| {
            let phase = match r.get::<_, &str>(2) {
                "active_unacked" => Phase::ActiveUnacked,
                "active_acked" => Phase::ActiveAcked,
                "returned_unacked" => Phase::ReturnedUnacked,
                _ => return None,
            };
            Some(AlarmState {
                tag: Arc::from(r.get::<_, &str>(0)),
                alarm: r.get(1),
                phase,
                priority: u8::try_from(r.get::<_, i16>(3)).unwrap_or(u8::MAX),
                message: r.get(4),
                message_i18n: Default::default(),
                value: r.get(5),
                raised_at: r.get(6),
                changed_at: r.get(7),
                acked_by: r.get(8),
            })
        })
        .collect())
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct JournalEntry {
    pub id: i64,
    pub ts: DateTime<Utc>,
    pub tag: String,
    pub alarm: String,
    pub event: String,
    pub priority: i16,
    pub message: String,
    pub value: Option<String>,
    pub user: Option<String>,
}

/// Newest first.
pub async fn query(
    client: &Client,
    from: Option<DateTime<Utc>>,
    to: Option<DateTime<Utc>>,
    tag: Option<&str>,
    limit: i64,
) -> Result<Vec<JournalEntry>, tokio_postgres::Error> {
    let rows = client
        .query(
            "SELECT id, ts, tag, alarm, event, priority, message, value, user_name FROM alarm_event
              WHERE ($1::timestamptz IS NULL OR ts >= $1) AND ($2::timestamptz IS NULL OR ts < $2)
                AND ($3::text IS NULL OR tag = $3)
              ORDER BY id DESC LIMIT $4",
            &[&from, &to, &tag, &limit],
        )
        .await?;
    Ok(rows
        .iter()
        .map(|r| JournalEntry {
            id: r.get(0),
            ts: r.get(1),
            tag: r.get(2),
            alarm: r.get(3),
            event: r.get(4),
            priority: r.get(5),
            message: r.get(6),
            value: r.get(7),
            user: r.get(8),
        })
        .collect())
}
