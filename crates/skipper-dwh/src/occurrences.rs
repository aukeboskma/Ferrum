//! Events with their reasons (`fact_event`) from the `event` table of the history database.
//!
//! An event changes after it was written: it ends, someone gives the reason, or late values
//! correct it. The history marks every change with a time (`changed`), so a run reads what
//! changed since the last one, and the events that are still going on.

use chrono::{DateTime, Duration, Utc};
use tokio_postgres::{Client, Error};

/// Read this much again: a change can be stored a little after its time.
const OVERLAP_MIN: i64 = 5;

/// Returns the number of rows added, changed or removed; 0 when the history database has no
/// events (yet).
pub async fn load(hist: &Client, dwh: &mut Client) -> Result<usize, Error> {
    let exists: bool = hist
        .query_one("SELECT to_regclass('event') IS NOT NULL", &[])
        .await?
        .get(0);
    if !exists {
        return Ok(0);
    }
    let last: Option<DateTime<Utc>> = dwh
        .query_opt(
            "SELECT watermark FROM load_state WHERE source = 'occurrences'",
            &[],
        )
        .await?
        .and_then(|r| r.get(0));
    let since = last.map(|t| t - Duration::minutes(OVERLAP_MIN));
    let rows = hist
        .query(
            "SELECT e.id, t.name, e.began, e.ended, r.grp, r.reason, e.comment, e.filled_by, e.changed,
                    NOT e.dropped AND coalesce(e.ended, now()) - e.began >= make_interval(secs => e.min_s)
               FROM event e JOIN tag t ON t.id = e.tag_id LEFT JOIN event_reason r ON r.id = e.reason_id
              WHERE $1::timestamptz IS NULL OR e.changed >= $1 OR e.ended IS NULL",
            &[&since],
        )
        .await?;
    let tx = dwh.transaction().await?;
    let mut changed = 0;
    let mut newest = last;
    for r in &rows {
        let id: i64 = r.get(0);
        newest = newest.max(Some(r.get(8)));
        if !r.get::<_, bool>(9) {
            changed += tx
                .execute("DELETE FROM fact_event WHERE event_id = $1", &[&id])
                .await?;
            continue;
        }
        let tag: String = r.get(1);
        let group = r.get::<_, Option<String>>(4).filter(|g| !g.is_empty());
        let comment = Some(r.get::<_, String>(6)).filter(|c| !c.is_empty());
        changed += tx
            .execute(
                "INSERT INTO fact_event (event_id, tag, began, ended, reason_group, reason, comment, filled_by)
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8)
                 ON CONFLICT (event_id) DO UPDATE SET
                     tag = $2, began = $3, ended = $4, reason_group = $5, reason = $6, comment = $7, filled_by = $8
                 WHERE (fact_event.tag, fact_event.began, fact_event.ended, fact_event.reason_group,
                        fact_event.reason, fact_event.comment, fact_event.filled_by)
                       IS DISTINCT FROM ($2, $3, $4, $5, $6, $7, $8)",
                &[
                    &id,
                    &tag,
                    &r.get::<_, DateTime<Utc>>(2),
                    &r.get::<_, Option<DateTime<Utc>>>(3),
                    &group,
                    &r.get::<_, Option<String>>(5),
                    &comment,
                    &r.get::<_, Option<String>>(7),
                ],
            )
            .await?;
    }
    if newest != last {
        tx.execute(
            "INSERT INTO load_state (source, watermark) VALUES ('occurrences', $1)
             ON CONFLICT (source) DO UPDATE SET watermark = $1, updated_at = now()",
            &[&newest],
        )
        .await?;
    }
    tx.commit().await?;
    Ok(changed as usize)
}
