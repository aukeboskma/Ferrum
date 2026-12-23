//! Database schema and migrations for the historian.

use tokio_postgres::Client;
use tracing::{info, warn};

/// Ordered migrations. Never edit one that has shipped; add a new one.
const MIGRATIONS: &[(i32, &str)] = &[
    (
        1,
        r#"
    CREATE TABLE tag (
        id          integer GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
        name        text NOT NULL UNIQUE,
        data_type   text,
        unit        text,
        description text,
        created_at  timestamptz NOT NULL DEFAULT now()
    );
    CREATE TABLE sample (
        tag_id     integer NOT NULL,
        ts         timestamptz NOT NULL,
        value_num  double precision,
        value_text text,
        quality    smallint NOT NULL
    );
    CREATE INDEX sample_tag_ts ON sample (tag_id, ts DESC);
    COMMENT ON COLUMN sample.quality IS 'skipper_core::Quality::code(): 0 good, 1 uncertain, 2 initial, 10..14 bad';
    "#,
    ),
    (
        2,
        r#"
    CREATE TABLE backfill_range (
        id         bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
        ts_from    timestamptz NOT NULL,
        ts_to      timestamptz NOT NULL,
        samples    bigint NOT NULL,
        written_at timestamptz NOT NULL DEFAULT now()
    );
    COMMENT ON TABLE backfill_range IS
        'Time ranges into which samples were written late (e.g. buffered during an outage). Consumers such as skipper-dwh recompute these ranges.';
    "#,
    ),
];

/// Whether TimescaleDB is in use for the `sample` table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Storage {
    Timescale,
    Postgres,
}

/// Create or upgrade the schema. Safe to call at every start, also from two
/// nodes at once (an advisory lock serialises them).
pub async fn migrate(client: &mut Client) -> Result<Storage, tokio_postgres::Error> {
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
            "SELECT coalesce(max(version), 0) FROM skipper_schema WHERE component = 'historian'",
            &[],
        )
        .await?
        .get(0);
    for (version, sql) in MIGRATIONS.iter().filter(|(v, _)| *v > current) {
        info!(version, "applying historian migration");
        tx.batch_execute(sql).await?;
        tx.execute(
            "INSERT INTO skipper_schema (component, version) VALUES ('historian', $1)",
            &[version],
        )
        .await?;
    }
    tx.commit().await?;
    Ok(enable_timescale(client).await)
}

/// Turn `sample` into a compressed hypertable when TimescaleDB is installed.
async fn enable_timescale(client: &Client) -> Storage {
    let available = client
        .query_opt(
            "SELECT 1 FROM pg_available_extensions WHERE name = 'timescaledb'",
            &[],
        )
        .await
        .ok()
        .flatten()
        .is_some();
    if !available {
        return Storage::Postgres;
    }
    let sql = r#"
        CREATE EXTENSION IF NOT EXISTS timescaledb;
        SELECT create_hypertable('sample', 'ts', chunk_time_interval => interval '1 day',
                                 if_not_exists => true, migrate_data => true);
        ALTER TABLE sample SET (timescaledb.compress, timescaledb.compress_segmentby = 'tag_id',
                                timescaledb.compress_orderby = 'ts DESC');
        SELECT add_compression_policy('sample', interval '7 days', if_not_exists => true);
    "#;
    match client.batch_execute(sql).await {
        Ok(()) => Storage::Timescale,
        Err(e) => {
            warn!(error = %e, "TimescaleDB is available but could not be enabled; using plain PostgreSQL");
            Storage::Postgres
        }
    }
}
