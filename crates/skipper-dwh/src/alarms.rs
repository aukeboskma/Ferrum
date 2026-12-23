//! Alarm occurrences (`fact_alarm`) from the alarm journal.
//!
//! The journal in the history database already groups the events of one alarm:
//! `alarm_occurrence` has one row per time an alarm came in, with the times it was cleared,
//! acknowledged and over (`ended_at`). This module copies those rows and adds the context
//! of the data warehouse: tag, unit and the batch that was running.
//!
//! Rows of `alarm_occurrence` change after they are written (the clear and the
//! acknowledgement come later), so every run also reads again the occurrences that are not
//! over yet in `fact_alarm`.

use chrono::{DateTime, Utc};
use tokio_postgres::types::ToSql;
use tokio_postgres::Client;

/// Within this window before an alarm comes in, this many earlier occurrences of the same
/// alarm make it chattering (ISA-18.2).
pub const CHATTER_WINDOW_S: f64 = 60.0;
pub const CHATTER_COUNT: i64 = 3;

const PAGE: i64 = 5000;

const SELECT: &str = "
    SELECT o.id, o.tag, o.alarm, o.priority, o.message, o.raised_at, o.cleared_at, o.acked_at,
           o.acked_by, o.ended_at,
           o.ack_event IS NOT NULL AND EXISTS
               (SELECT 1 FROM alarm_occurrence x WHERE x.ack_event = o.ack_event AND x.id <> o.id),
           EXISTS (SELECT 1 FROM alarm_event e WHERE e.occurrence = o.id AND e.event = 'shelved'),
           (SELECT count(*) FROM alarm_occurrence c
             WHERE c.tag = o.tag AND c.alarm = o.alarm AND c.id <> o.id
               AND c.raised_at >= o.raised_at - make_interval(secs => $1)
               AND c.raised_at <= o.raised_at) >= $2
      FROM alarm_occurrence o";

/// Load new and still open occurrences. Returns the number of rows added or changed; 0 when the
/// history database has no alarm journal (yet).
pub async fn load(hist: &Client, dwh: &mut Client) -> Result<usize, tokio_postgres::Error> {
    let exists: bool = hist
        .query_one("SELECT to_regclass('alarm_occurrence') IS NOT NULL", &[])
        .await?
        .get(0);
    if !exists {
        return Ok(0);
    }
    let open: Vec<i64> = dwh
        .query(
            "SELECT occurrence_id FROM fact_alarm WHERE ended_at IS NULL",
            &[],
        )
        .await?
        .iter()
        .map(|r| r.get(0))
        .collect();
    let mut total = 0;
    if !open.is_empty() {
        let rows = hist
            .query(
                &format!("{SELECT} WHERE o.id = ANY($3)"),
                &[&CHATTER_WINDOW_S, &CHATTER_COUNT, &open],
            )
            .await?;
        total += write(dwh, &rows, None).await?;
    }
    loop {
        let last: i64 = dwh
            .query_opt(
                "SELECT last_id FROM load_state WHERE source = 'alarms'",
                &[],
            )
            .await?
            .map_or(0, |r| r.get(0));
        let rows = hist
            .query(
                &format!("{SELECT} WHERE o.id > $3 ORDER BY o.id LIMIT {PAGE}"),
                &[&CHATTER_WINDOW_S, &CHATTER_COUNT, &last],
            )
            .await?;
        let Some(next) = rows.last().map(|r| r.get::<_, i64>(0)) else {
            break;
        };
        total += write(dwh, &rows, Some(next)).await?;
        if (rows.len() as i64) < PAGE {
            break;
        }
    }
    Ok(total)
}

async fn write(
    dwh: &mut Client,
    rows: &[tokio_postgres::Row],
    last_id: Option<i64>,
) -> Result<usize, tokio_postgres::Error> {
    let tx = dwh.transaction().await?;
    let mut ids = Vec::with_capacity(rows.len());
    let mut changed = 0;
    for r in rows {
        let id: i64 = r.get(0);
        let tag: String = r.get(1);
        let alarm: String = r.get(2);
        let priority: i16 = r.get(3);
        let message: String = r.get(4);
        let raised: DateTime<Utc> = r.get(5);
        let cleared: Option<DateTime<Utc>> = r.get(6);
        let acked: Option<DateTime<Utc>> = r.get(7);
        let acked_by: Option<String> = r.get(8);
        let ended: Option<DateTime<Utc>> = r.get(9);
        let shared: bool = r.get(10);
        let shelved: bool = r.get(11);
        let chattering: bool = r.get(12);
        let secs = |t: Option<DateTime<Utc>>| {
            t.map(|t| ((t - raised).num_milliseconds() as f64 / 1000.0) as f32)
        };
        let params: [&(dyn ToSql + Sync); 16] = [
            &id,
            &tag,
            &alarm,
            &priority,
            &message,
            &raised,
            &cleared,
            &acked,
            &acked_by,
            &ended,
            &secs(cleared),
            &secs(acked),
            &shared,
            &shelved,
            &chattering,
            &tag.split('.').next().unwrap_or_default(),
        ];
        changed += tx.execute(
            "INSERT INTO fact_alarm (occurrence_id, tag_key, tag, alarm, priority, message, unit_name,
                                     raised_at, cleared_at, acked_at, acked_by, ended_at,
                                     active_s, unacked_s, shared_ack, shelved, chattering)
             SELECT $1, t.tag_key, $2, $3, $4, $5, coalesce(t.unit_name, t.object_name, $16),
                    $6, $7, $8, $9, $10, $11, $12, $13, $14, $15
               FROM (SELECT 1) one LEFT JOIN dim_tag t ON t.tag_name = $2
             ON CONFLICT (occurrence_id) DO UPDATE SET
                 tag_key = excluded.tag_key, unit_name = excluded.unit_name,
                 priority = excluded.priority, message = excluded.message,
                 cleared_at = excluded.cleared_at, acked_at = excluded.acked_at,
                 acked_by = excluded.acked_by, ended_at = excluded.ended_at,
                 active_s = excluded.active_s, unacked_s = excluded.unacked_s,
                 shared_ack = excluded.shared_ack, shelved = excluded.shelved,
                 chattering = excluded.chattering
             WHERE (fact_alarm.tag_key, fact_alarm.unit_name, fact_alarm.cleared_at,
                    fact_alarm.acked_at, fact_alarm.acked_by, fact_alarm.ended_at,
                    fact_alarm.shared_ack, fact_alarm.shelved, fact_alarm.chattering)
                   IS DISTINCT FROM
                   (excluded.tag_key, excluded.unit_name, excluded.cleared_at, excluded.acked_at,
                    excluded.acked_by, excluded.ended_at, excluded.shared_ack, excluded.shelved,
                    excluded.chattering)",
            &params,
        )
        .await?;
        ids.push(id);
    }
    link_batches(&tx, &ids).await?;
    if let Some(last) = last_id {
        tx.execute(
            "INSERT INTO load_state (source, last_id) VALUES ('alarms', $1)
             ON CONFLICT (source) DO UPDATE SET last_id = $1, updated_at = now()",
            &[&last],
        )
        .await?;
    }
    tx.commit().await?;
    Ok(changed as usize)
}

/// The batch that was running on the alarm's unit when it came in.
async fn link_batches<C: tokio_postgres::GenericClient>(
    c: &C,
    ids: &[i64],
) -> Result<(), tokio_postgres::Error> {
    c.execute(
        "UPDATE fact_alarm a SET batch_key =
                (SELECT b.batch_key FROM dim_batch b
                  WHERE b.unit = a.unit_name AND b.start_ts <= a.raised_at
                    AND (b.end_ts IS NULL OR b.end_ts > a.raised_at)
                  ORDER BY b.start_ts DESC LIMIT 1)
          WHERE a.occurrence_id = ANY($1)",
        &[&ids],
    )
    .await?;
    Ok(())
}

/// Link alarms that came in during batches that the loader learned about only later
/// (batch events arrive after the alarm was loaded).
pub async fn relink_batches<C: tokio_postgres::GenericClient>(
    dwh: &C,
    since: DateTime<Utc>,
) -> Result<u64, tokio_postgres::Error> {
    dwh.execute(
        "UPDATE fact_alarm a SET batch_key = b.batch_key
           FROM dim_batch b
          WHERE a.batch_key IS NULL AND a.raised_at >= $1
            AND b.unit = a.unit_name AND b.start_ts <= a.raised_at
            AND (b.end_ts IS NULL OR b.end_ts > a.raised_at)",
        &[&since],
    )
    .await
}

/// After the model changed: alarms take the unit of their tag again, and with it the batch.
pub(crate) async fn relink_units<C: tokio_postgres::GenericClient>(
    c: &C,
) -> Result<(), tokio_postgres::Error> {
    let n = c
        .execute(
            "UPDATE fact_alarm a SET tag_key = t.tag_key,
                    unit_name = coalesce(t.unit_name, t.object_name), batch_key = NULL
               FROM dim_tag t
              WHERE t.tag_name = a.tag
                AND (a.unit_name IS DISTINCT FROM coalesce(t.unit_name, t.object_name)
                     OR a.tag_key IS DISTINCT FROM t.tag_key)",
            &[],
        )
        .await?;
    if n > 0 {
        relink_batches(c, DateTime::<Utc>::UNIX_EPOCH).await?;
    }
    Ok(())
}
