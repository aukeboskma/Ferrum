//! Writing and reading batch events.

use crate::{BatchEvent, EventKind, Level, StoredEvent};
use tokio_postgres::{Client, Row};

/// Insert events in one statement. Returns the number written.
pub async fn insert(client: &Client, events: &[BatchEvent]) -> Result<u64, tokio_postgres::Error> {
    if events.is_empty() {
        return Ok(0);
    }
    let ts: Vec<_> = events.iter().map(|e| e.ts).collect();
    let unit: Vec<&str> = events.iter().map(|e| e.unit.as_str()).collect();
    let work: Vec<Option<&str>> = events.iter().map(|e| e.work_id.as_deref()).collect();
    let batch: Vec<&str> = events.iter().map(|e| e.batch_id.as_str()).collect();
    let level: Vec<&str> = events.iter().map(|e| e.level.as_str()).collect();
    let element: Vec<&str> = events.iter().map(|e| e.element.as_str()).collect();
    let step: Vec<Option<i32>> = events.iter().map(|e| e.step_no).collect();
    let event: Vec<&str> = events.iter().map(|e| e.event.as_str()).collect();
    let product: Vec<Option<&str>> = events.iter().map(|e| e.product.as_deref()).collect();
    let recipe: Vec<Option<&str>> = events.iter().map(|e| e.recipe.as_deref()).collect();
    let version: Vec<Option<&str>> = events.iter().map(|e| e.recipe_version.as_deref()).collect();
    let source: Vec<&str> = events.iter().map(|e| e.source.as_str()).collect();
    client
        .execute(
            "INSERT INTO batch_event (ts, unit, work_id, batch_id, level, element, step_no, event,
                                      product, recipe, recipe_version, source)
             SELECT * FROM unnest($1::timestamptz[], $2::text[], $3::text[], $4::text[], $5::text[],
                                  $6::text[], $7::int4[], $8::text[], $9::text[], $10::text[],
                                  $11::text[], $12::text[])",
            &[
                &ts, &unit, &work, &batch, &level, &element, &step, &event, &product, &recipe,
                &version, &source,
            ],
        )
        .await
}

/// Events with an id above `after_id`, in id order, at most `limit`.
pub async fn read_after(
    client: &Client,
    after_id: i64,
    limit: i64,
) -> Result<Vec<StoredEvent>, tokio_postgres::Error> {
    let rows = client
        .query(
            "SELECT id, ts, unit, work_id, batch_id, level, element, step_no, event,
                    product, recipe, recipe_version, source
               FROM batch_event WHERE id > $1 ORDER BY id LIMIT $2",
            &[&after_id, &limit],
        )
        .await?;
    Ok(rows.iter().filter_map(from_row).collect())
}

fn from_row(r: &Row) -> Option<StoredEvent> {
    let level: String = r.get(5);
    let event: String = r.get(8);
    Some(StoredEvent {
        id: r.get(0),
        event: BatchEvent {
            ts: r.get(1),
            unit: r.get(2),
            work_id: r.get(3),
            batch_id: r.get(4),
            level: Level::parse(&level)?,
            element: r.get(6),
            step_no: r.get(7),
            event: EventKind::parse(&event)?,
            product: r.get(9),
            recipe: r.get(10),
            recipe_version: r.get(11),
            source: r.get(12),
        },
    })
}
