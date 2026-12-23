//! The `batch_event` table. It lives in the history database, next to the
//! samples it gives context to.

use tokio_postgres::Client;
use tracing::info;

/// Ordered migrations. Never edit one that has shipped; add a new one.
const MIGRATIONS: &[(i32, &str)] = &[(
    1,
    r#"
    CREATE TABLE batch_event (
        id             bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
        ts             timestamptz NOT NULL,
        unit           text NOT NULL,
        work_id        text,
        batch_id       text NOT NULL,
        level          text NOT NULL
                       CHECK (level IN ('batch', 'unit_procedure', 'operation', 'phase', 'step')),
        element        text NOT NULL,
        step_no        integer,
        event          text NOT NULL
                       CHECK (event IN ('start', 'end', 'hold', 'restart', 'abort')),
        product        text,
        recipe         text,
        recipe_version text,
        source         text NOT NULL,
        written_at     timestamptz NOT NULL DEFAULT now()
    );
    CREATE INDEX batch_event_ts ON batch_event (ts);
    CREATE INDEX batch_event_batch ON batch_event (batch_id, ts);
    CREATE INDEX batch_event_work ON batch_event (work_id, ts);
    COMMENT ON TABLE batch_event IS 'ISA-88 batch events per unit (skipper-events)';
    "#,
)];

/// Create or upgrade the schema. Safe to call at every start and from several
/// processes at once.
pub async fn migrate(client: &mut Client) -> Result<(), tokio_postgres::Error> {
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
            "SELECT coalesce(max(version), 0) FROM skipper_schema WHERE component = 'events'",
            &[],
        )
        .await?
        .get(0);
    for (version, sql) in MIGRATIONS.iter().filter(|(v, _)| *v > current) {
        info!(version, "applying events migration");
        tx.batch_execute(sql).await?;
        tx.execute(
            "INSERT INTO skipper_schema (component, version) VALUES ('events', $1)",
            &[version],
        )
        .await?;
    }
    tx.commit().await
}
