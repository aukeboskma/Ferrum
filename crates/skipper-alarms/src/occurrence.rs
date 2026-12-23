//! One row per alarm: the events in the journal that belong together.
//!
//! Every time an alarm is raised it gets a number, a row in `alarm_occurrence`. Its other
//! events (cleared, acknowledged, shelved, normal) carry the same number in
//! `alarm_event.occurrence`, and the row holds the times, so a report needs no joins.
//!
//! The database does this itself, with a trigger on `alarm_event`. So it does not matter
//! which node writes an event, or that it comes from the spool after an outage. The rules:
//!
//! * raised again before anyone acknowledged it: a new number. One acknowledgement then
//!   counts for all of them; the event has the number of the last one, the rows of the others
//!   point at that event with `ack_event`;
//! * raised while it is still active (a node that took over without the alarm list): the same
//!   alarm, no new number;
//! * `ended_at` is when it was over for the operators: gone and acknowledged, or removed
//!   from the model.

use crate::journal::{Filter, JournalEntry, ENTRY};
use chrono::{DateTime, Utc};
use serde::Serialize;
use tokio_postgres::{Client, Transaction};

const SCHEMA: &str = r#"
    CREATE TABLE alarm_occurrence (
        id         bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
        tag        text NOT NULL,
        alarm      text NOT NULL,
        priority   smallint NOT NULL,
        message    text NOT NULL,
        value      text,
        raised_at  timestamptz NOT NULL,
        cleared_at timestamptz,
        acked_at   timestamptz,
        acked_by   text,
        ended_at   timestamptz,
        ack_event  bigint,
        active_for  interval GENERATED ALWAYS AS (cleared_at - raised_at) STORED,
        unacked_for interval GENERATED ALWAYS AS (acked_at - raised_at) STORED
    );
    CREATE INDEX alarm_occurrence_open ON alarm_occurrence (tag, alarm, id) WHERE ended_at IS NULL;
    CREATE INDEX alarm_occurrence_raised ON alarm_occurrence (raised_at, id);
    CREATE INDEX alarm_occurrence_tag ON alarm_occurrence (tag, raised_at);
    COMMENT ON TABLE alarm_occurrence IS 'One row per time that an alarm came in, made from alarm_event';
    COMMENT ON COLUMN alarm_occurrence.cleared_at IS 'The condition was over';
    COMMENT ON COLUMN alarm_occurrence.ended_at IS 'Gone and acknowledged; NULL: still in the alarm list';
    COMMENT ON COLUMN alarm_occurrence.ack_event IS 'alarm_event.id of the acknowledgement, which can be shared by several rows';
    COMMENT ON COLUMN alarm_occurrence.active_for IS 'From raised to cleared';
    COMMENT ON COLUMN alarm_occurrence.unacked_for IS 'From raised to acknowledged';
    ALTER TABLE alarm_event ADD COLUMN occurrence bigint;
    COMMENT ON COLUMN alarm_event.occurrence IS 'alarm_occurrence.id: events with the same number belong together';

    CREATE FUNCTION alarm_event_occurrence(e alarm_event) RETURNS bigint LANGUAGE plpgsql AS $$
    DECLARE
        o alarm_occurrence;
        n bigint;
    BEGIN
        SELECT * INTO o FROM alarm_occurrence
         WHERE tag = e.tag AND alarm = e.alarm AND ended_at IS NULL ORDER BY id DESC LIMIT 1;
        n := o.id;
        CASE e.event
        WHEN 'raised' THEN
            IF n IS NULL OR o.cleared_at IS NOT NULL THEN
                INSERT INTO alarm_occurrence (tag, alarm, priority, message, value, raised_at)
                VALUES (e.tag, e.alarm, e.priority, e.message, e.value, e.ts) RETURNING id INTO n;
            END IF;
        WHEN 'cleared' THEN
            UPDATE alarm_occurrence SET cleared_at = e.ts WHERE id = n AND cleared_at IS NULL;
        WHEN 'acked' THEN
            UPDATE alarm_occurrence SET acked_at = e.ts, acked_by = e.user_name, ack_event = e.id
             WHERE tag = e.tag AND alarm = e.alarm AND ended_at IS NULL AND acked_at IS NULL;
            -- The earlier ones are gone already, so now they are over.
            UPDATE alarm_occurrence SET ended_at = e.ts
             WHERE tag = e.tag AND alarm = e.alarm AND ended_at IS NULL AND id < n;
        WHEN 'normal' THEN
            UPDATE alarm_occurrence SET ended_at = e.ts
             WHERE tag = e.tag AND alarm = e.alarm AND ended_at IS NULL;
        ELSE
            NULL;
        END CASE;
        RETURN n;
    END $$;

    -- What is in the journal already.
    DO $$
    DECLARE e alarm_event;
    BEGIN
        FOR e IN SELECT * FROM alarm_event ORDER BY id LOOP
            UPDATE alarm_event SET occurrence = alarm_event_occurrence(e) WHERE id = e.id;
        END LOOP;
    END $$;
    CREATE INDEX alarm_event_occurrence_idx ON alarm_event (occurrence);

    CREATE FUNCTION alarm_event_number() RETURNS trigger LANGUAGE plpgsql AS $$
    BEGIN
        NEW.occurrence := alarm_event_occurrence(NEW);
        RETURN NEW;
    END $$;
    CREATE TRIGGER alarm_event_number BEFORE INSERT ON alarm_event
        FOR EACH ROW EXECUTE FUNCTION alarm_event_number();
"#;

/// Has its own entry in `skipper_schema`.
pub(crate) async fn migrate(tx: &Transaction<'_>) -> Result<(), tokio_postgres::Error> {
    let new = tx
        .execute(
            "INSERT INTO skipper_schema (component, version) VALUES ('alarm_occurrences', 1)
             ON CONFLICT DO NOTHING",
            &[],
        )
        .await?;
    if new > 0 {
        tx.batch_execute(SCHEMA).await?;
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Occurrence {
    pub id: i64,
    pub tag: String,
    pub alarm: String,
    pub priority: i16,
    pub message: String,
    pub value: Option<String>,
    pub raised_at: DateTime<Utc>,
    pub cleared_at: Option<DateTime<Utc>>,
    pub acked_at: Option<DateTime<Utc>>,
    pub acked_by: Option<String>,
    pub ended_at: Option<DateTime<Utc>>,
}

/// The alarms that were in the list during the period of the filter, newest first. The
/// filter on `events` does not apply; `before` is the time and number of the last one.
pub async fn list(client: &Client, f: &Filter) -> Result<Vec<Occurrence>, tokio_postgres::Error> {
    let like = f.like();
    let (before_ts, before_id) = (f.before.map(|b| b.0), f.before.map_or(0, |b| b.1));
    let rows = client
        .query(
            "SELECT id, tag, alarm, priority, message, value, raised_at, cleared_at, acked_at, acked_by, ended_at
               FROM alarm_occurrence
              WHERE ($1::timestamptz IS NULL OR ended_at IS NULL OR ended_at >= $1)
                AND ($2::timestamptz IS NULL OR raised_at < $2)
                AND ($3::text[] IS NULL OR tag = ANY($3)) AND ($4::text IS NULL OR tag ~ $4)
                AND ($5::int2[] IS NULL OR priority = ANY($5))
                AND ($6::text IS NULL OR tag ILIKE $6 OR alarm ILIKE $6 OR message ILIKE $6
                     OR acked_by ILIKE $6 OR tag = ANY($7))
                AND ($8::timestamptz IS NULL OR (raised_at, id) < ($8, $9::int8))
              ORDER BY raised_at DESC, id DESC LIMIT $10",
            &[
                &f.from,
                &f.to,
                &f.tags,
                &f.tag_regex,
                &f.priorities,
                &like,
                &f.text_tags,
                &before_ts,
                &before_id,
                &f.limit,
            ],
        )
        .await?;
    Ok(rows
        .iter()
        .map(|r| Occurrence {
            id: r.get(0),
            tag: r.get(1),
            alarm: r.get(2),
            priority: r.get(3),
            message: r.get(4),
            value: r.get(5),
            raised_at: r.get(6),
            cleared_at: r.get(7),
            acked_at: r.get(8),
            acked_by: r.get(9),
            ended_at: r.get(10),
        })
        .collect())
}

/// The events of one alarm, oldest first, with an acknowledgement that it shares.
pub async fn events(client: &Client, id: i64) -> Result<Vec<JournalEntry>, tokio_postgres::Error> {
    let rows = client
        .query(
            &format!(
                "SELECT {ENTRY} FROM alarm_event
                  WHERE occurrence = $1
                     OR id = (SELECT ack_event FROM alarm_occurrence WHERE id = $1)
                  ORDER BY id"
            ),
            &[&id],
        )
        .await?;
    Ok(rows.iter().map(crate::journal::entry).collect())
}
