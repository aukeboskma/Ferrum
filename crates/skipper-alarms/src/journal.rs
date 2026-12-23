//! Alarm journal: every transition in PostgreSQL (in the historian database).
//!
//! Next to the journal (`alarm_event`, append-only) the table `alarm_current`
//! holds one row per alarm that is in the alarm list. It is updated in the same
//! transaction as the journal, so a node that takes over (redundancy) or
//! restarts can rebuild the alarm list with [`open_alarms`] instead of raising
//! every active alarm again and losing the acknowledgements. `alarm_shelf` does the
//! same for the shelved alarms ([`shelves`]).

use crate::{AlarmState, Event, Phase, Shelf, Transition};
use chrono::{DateTime, Utc};
use serde::Serialize;
use skipper_core::alarm::MAX_PRIORITY;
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
    (
        3,
        r#"
    ALTER TABLE alarm_event ADD COLUMN reason text, ADD COLUMN until timestamptz;
    CREATE TABLE alarm_shelf (
        tag       text NOT NULL,
        alarm     text NOT NULL,
        priority  smallint NOT NULL,
        message   text NOT NULL,
        user_name text NOT NULL,
        reason    text NOT NULL,
        since     timestamptz NOT NULL,
        until     timestamptz NOT NULL,
        PRIMARY KEY (tag, alarm)
    );
    "#,
    ),
    (
        4,
        r#"
    -- The node that evaluates the alarm, when several nodes share this database.
    ALTER TABLE alarm_current ADD COLUMN node text;
    ALTER TABLE alarm_shelf ADD COLUMN node text;
    "#,
    ),
];

pub async fn migrate(client: &mut Client) -> Result<(), tokio_postgres::Error> {
    let tx = client.transaction().await?;
    tx.execute("SELECT pg_advisory_xact_lock(7_202_612)", &[])
        .await?;
    tx.batch_execute(
        "CREATE TABLE IF NOT EXISTS skipper_schema (
            component text NOT NULL, version integer NOT NULL,
            applied_at timestamptz NOT NULL DEFAULT now(), PRIMARY KEY (component, version))",
    )
    .await?;
    let current: i32 = tx
        .query_one(
            "SELECT coalesce(max(version), 0) FROM skipper_schema WHERE component = 'alarms'",
            &[],
        )
        .await?
        .get(0);
    for (version, sql) in MIGRATIONS.iter().filter(|(v, _)| *v > current) {
        tx.batch_execute(sql).await?;
        tx.execute(
            "INSERT INTO skipper_schema (component, version) VALUES ('alarms', $1)",
            &[version],
        )
        .await?;
    }
    crate::priorities::migrate(&tx).await?;
    crate::occurrence::migrate(&tx).await?;
    tx.commit().await
}

fn smallint(priority: u16) -> i16 {
    i16::try_from(priority).unwrap_or(i16::MAX)
}

/// Store transitions (in order) in the journal and update `alarm_current` and
/// `alarm_shelf`, in one transaction. `node` is the node that evaluates these alarms.
pub async fn write(
    client: &mut Client,
    items: &[Transition],
    node: &str,
) -> Result<(), tokio_postgres::Error> {
    if items.is_empty() {
        return Ok(());
    }
    let tx = client.transaction().await?;
    let ts: Vec<DateTime<Utc>> = items.iter().map(|t| t.ts).collect();
    let tag: Vec<String> = items.iter().map(|t| t.tag.to_string()).collect();
    let alarm: Vec<String> = items.iter().map(|t| t.alarm.clone()).collect();
    let event: Vec<String> = items.iter().map(|t| t.event.as_str().to_string()).collect();
    let prio: Vec<i16> = items.iter().map(|t| smallint(t.priority)).collect();
    let msg: Vec<String> = items.iter().map(|t| t.message.clone()).collect();
    let val: Vec<Option<String>> = items.iter().map(|t| t.value.clone()).collect();
    let user: Vec<Option<String>> = items.iter().map(|t| t.user.clone()).collect();
    let reason: Vec<Option<String>> = items.iter().map(|t| t.reason.clone()).collect();
    let until: Vec<Option<DateTime<Utc>>> = items.iter().map(|t| t.until).collect();
    tx.execute(
            "INSERT INTO alarm_event (ts, tag, alarm, event, priority, message, value, user_name, reason, until)
             SELECT * FROM unnest($1::timestamptz[], $2::text[], $3::text[], $4::text[], $5::int2[], $6::text[], $7::text[], $8::text[], $9::text[], $10::timestamptz[])",
            &[&ts, &tag, &alarm, &event, &prio, &msg, &val, &user, &reason, &until],
        )
        .await?;
    for t in items {
        let tag = t.tag.as_ref();
        let prio = smallint(t.priority);
        match t.event {
            Event::Raised => {
                tx.execute(
                    "INSERT INTO alarm_current (tag, alarm, phase, priority, message, value, raised_at, changed_at, node)
                     VALUES ($1, $2, 'active_unacked', $3, $4, $5, $6, $6, $7)
                     ON CONFLICT (tag, alarm) DO UPDATE
                        SET phase = 'active_unacked', priority = $3, message = $4, value = $5, changed_at = $6, node = $7",
                    &[&tag, &t.alarm, &prio, &t.message, &t.value, &t.ts, &node],
                )
                .await?;
            }
            Event::Cleared => {
                tx.execute(
                    "UPDATE alarm_current
                        SET phase = CASE WHEN phase = 'active_unacked' THEN 'returned_unacked' ELSE phase END,
                            value = $3, changed_at = $4, node = $5
                      WHERE tag = $1 AND alarm = $2",
                    &[&tag, &t.alarm, &t.value, &t.ts, &node],
                )
                .await?;
            }
            Event::Acked => {
                tx.execute(
                    "UPDATE alarm_current
                        SET phase = CASE WHEN phase = 'active_unacked' THEN 'active_acked' ELSE phase END,
                            acked_by = $3, changed_at = $4, node = $5
                      WHERE tag = $1 AND alarm = $2",
                    &[&tag, &t.alarm, &t.user, &t.ts, &node],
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
            Event::Shelved => {
                let user = t.user.as_deref().unwrap_or_default();
                let reason = t.reason.as_deref().unwrap_or_default();
                let until = t.until.unwrap_or(t.ts);
                tx.execute(
                    "INSERT INTO alarm_shelf (tag, alarm, priority, message, user_name, reason, since, until, node)
                     VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)
                     ON CONFLICT (tag, alarm) DO UPDATE
                        SET priority = $3, message = $4, user_name = $5, reason = $6, since = $7, until = $8, node = $9",
                    &[&tag, &t.alarm, &prio, &t.message, &user, &reason, &t.ts, &until, &node],
                )
                .await?;
            }
            Event::Unshelved => {
                tx.execute(
                    "DELETE FROM alarm_shelf WHERE tag = $1 AND alarm = $2",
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
/// With each alarm the node that wrote it (`None`: from before there were several).
pub async fn open_alarms(
    client: &Client,
) -> Result<Vec<(AlarmState, Option<String>)>, tokio_postgres::Error> {
    let rows = client
        .query(
            "SELECT tag, alarm, phase, priority, message, value, raised_at, changed_at, acked_by,
                    (SELECT count(*) FROM alarm_occurrence o
                      WHERE o.tag = c.tag AND o.alarm = c.alarm AND o.ended_at IS NULL),
                    node
               FROM alarm_current c",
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
            let state = AlarmState {
                tag: Arc::from(r.get::<_, &str>(0)),
                alarm: r.get(1),
                phase,
                priority: u16::try_from(r.get::<_, i16>(3)).unwrap_or(MAX_PRIORITY),
                message: r.get(4),
                message_i18n: Default::default(),
                value: r.get(5),
                raised_at: r.get(6),
                changed_at: r.get(7),
                acked_by: r.get(8),
                shelved_until: None,
                count: u32::try_from(r.get::<_, i64>(9)).unwrap_or(1).max(1),
            };
            Some((state, r.get(10)))
        })
        .collect())
}

/// The shelved alarms as stored by [`write`], for [`crate::AlarmEngine::restore_shelves`].
/// Those whose time is over are included; the engine ends them, so the journal shows it.
pub async fn shelves(
    client: &Client,
) -> Result<Vec<(Shelf, Option<String>)>, tokio_postgres::Error> {
    let rows = client
        .query(
            "SELECT tag, alarm, priority, message, user_name, reason, since, until, node FROM alarm_shelf",
            &[],
        )
        .await?;
    Ok(rows
        .iter()
        .map(|r| {
            let shelf = Shelf {
                tag: Arc::from(r.get::<_, &str>(0)),
                alarm: r.get(1),
                priority: u16::try_from(r.get::<_, i16>(2)).unwrap_or(MAX_PRIORITY),
                message: r.get(3),
                by: r.get(4),
                reason: r.get(5),
                since: r.get(6),
                until: r.get(7),
            };
            (shelf, r.get(8))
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
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub until: Option<DateTime<Utc>>,
}

pub(crate) const ENTRY: &str =
    "id, ts, tag, alarm, event, priority, message, value, user_name, reason, until";

pub(crate) fn entry(r: &tokio_postgres::Row) -> JournalEntry {
    JournalEntry {
        id: r.get(0),
        ts: r.get(1),
        tag: r.get(2),
        alarm: r.get(3),
        event: r.get(4),
        priority: r.get(5),
        message: r.get(6),
        value: r.get(7),
        user: r.get(8),
        reason: r.get(9),
        until: r.get(10),
    }
}

/// What to show of the journal. Every field that is `None` does not filter.
#[derive(Debug, Clone, Default)]
pub struct Filter {
    pub from: Option<DateTime<Utc>>,
    pub to: Option<DateTime<Utc>>,
    /// Only these tags.
    pub tags: Option<Vec<String>>,
    /// Regular expression on the tag.
    pub tag_regex: Option<String>,
    pub priorities: Option<Vec<i16>>,
    pub events: Option<Vec<String>>,
    /// Text in the tag, the alarm name, the message, the user or the reason.
    pub text: Option<String>,
    /// Tags that match `text` in another way, e.g. by a translated message.
    pub text_tags: Vec<String>,
    /// Continue after this entry (its time and id).
    pub before: Option<(DateTime<Utc>, i64)>,
    pub limit: i64,
}

impl Filter {
    /// `text` as a pattern for ILIKE.
    pub(crate) fn like(&self) -> Option<String> {
        self.text.as_deref().map(|t| {
            let t = t
                .replace('\\', "\\\\")
                .replace('%', "\\%")
                .replace('_', "\\_");
            format!("%{t}%")
        })
    }
}

/// Filtered journal, newest first.
pub async fn history(
    client: &Client,
    f: &Filter,
) -> Result<Vec<JournalEntry>, tokio_postgres::Error> {
    let like = f.like();
    let (before_ts, before_id) = (f.before.map(|b| b.0), f.before.map_or(0, |b| b.1));
    let rows = client
        .query(
            &format!(
                "SELECT {ENTRY} FROM alarm_event
                  WHERE ($1::timestamptz IS NULL OR ts >= $1) AND ($2::timestamptz IS NULL OR ts < $2)
                    AND ($3::text[] IS NULL OR tag = ANY($3)) AND ($4::text IS NULL OR tag ~ $4)
                    AND ($5::int2[] IS NULL OR priority = ANY($5)) AND ($6::text[] IS NULL OR event = ANY($6))
                    AND ($7::text IS NULL OR tag ILIKE $7 OR alarm ILIKE $7 OR message ILIKE $7
                         OR user_name ILIKE $7 OR reason ILIKE $7 OR tag = ANY($8))
                    AND ($9::timestamptz IS NULL OR (ts, id) < ($9, $10::int8))
                  ORDER BY ts DESC, id DESC LIMIT $11"
            ),
            &[
                &f.from,
                &f.to,
                &f.tags,
                &f.tag_regex,
                &f.priorities,
                &f.events,
                &like,
                &f.text_tags,
                &before_ts,
                &before_id,
                &f.limit,
            ],
        )
        .await?;
    Ok(rows.iter().map(entry).collect())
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
            &format!(
                "SELECT {ENTRY} FROM alarm_event
              WHERE ($1::timestamptz IS NULL OR ts >= $1) AND ($2::timestamptz IS NULL OR ts < $2)
                AND ($3::text IS NULL OR tag = $3)
              ORDER BY id DESC LIMIT $4"
            ),
            &[&from, &to, &tag, &limit],
        )
        .await?;
    Ok(rows.iter().map(entry).collect())
}
