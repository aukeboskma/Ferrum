//! From four alarm priorities to the scale of 1 to 999, once per database.

use skipper_core::alarm::from_four_priorities;
use tokio_postgres::Transaction;

/// Has its own entry in `skipper_schema`. A new database has no rows, so nothing changes there.
pub async fn migrate(tx: &Transaction<'_>) -> Result<(), tokio_postgres::Error> {
    let new = tx
        .execute(
            "INSERT INTO skipper_schema (component, version) VALUES ('alarm_priorities', 1)
             ON CONFLICT DO NOTHING",
            &[],
        )
        .await?;
    if new == 0 {
        return Ok(());
    }
    let to = |p: u16| from_four_priorities(p);
    for table in ["alarm_event", "alarm_current", "alarm_shelf"] {
        tx.batch_execute(&format!(
            "UPDATE {table} SET priority = CASE priority
                 WHEN 1 THEN {} WHEN 2 THEN {} WHEN 3 THEN {} ELSE {} END
              WHERE priority BETWEEN 1 AND 4",
            to(1),
            to(2),
            to(3),
            to(4)
        ))
        .await?;
    }
    Ok(())
}
