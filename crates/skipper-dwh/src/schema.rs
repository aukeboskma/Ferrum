//! The data warehouse schema (database `skipper_dwh`, component `dwh`).
//!
//! A star schema: narrow fact tables with numbers, dimension tables with the
//! context (which tag, which batch, which unit). The `rpt` schema holds the
//! views that reports (Power BI, Excel, Skipper screens) use; tables may
//! change, the views are the stable contract and carry a version.

use tokio_postgres::Client;
use tracing::info;

/// Version of the `rpt` views (SemVer). Raise it when a view changes.
pub const RPT_VERSION: &str = "1.0.0";

/// Ordered migrations. Never edit one that has shipped; add a new one.
const MIGRATIONS: &[(i32, &str)] = &[(
    1,
    r#"
    CREATE TABLE load_state (
        source     text PRIMARY KEY,
        watermark  timestamptz,
        last_id    bigint NOT NULL DEFAULT 0,
        updated_at timestamptz NOT NULL DEFAULT now()
    );
    COMMENT ON TABLE load_state IS 'How far skipper-dwh has loaded each source';

    CREATE TABLE dim_tag (
        tag_key       integer GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
        hist_tag_id   integer NOT NULL UNIQUE,
        tag_name      text NOT NULL,
        object_name   text,
        attribute     text,
        data_type     text,
        eng_unit      text,
        kind          text NOT NULL DEFAULT 'analog'
                      CHECK (kind IN ('analog', 'flow', 'counter', 'digital', 'state', 'identity')),
        role          text GENERATED ALWAYS AS
                      (CASE WHEN kind IN ('state', 'identity') THEN 'dimension' ELSE 'fact' END) STORED,
        minute_detail boolean NOT NULL DEFAULT false,
        created_at    timestamptz NOT NULL DEFAULT now()
    );
    CREATE INDEX dim_tag_object ON dim_tag (object_name);
    COMMENT ON COLUMN dim_tag.kind IS
        'analog: average; flow: average + volume; counter: increase; digital: on-time + switchings; state/identity: dimension, never averaged';

    CREATE TABLE fact_tag_1h (
        tag_key     integer NOT NULL REFERENCES dim_tag,
        bucket      timestamptz NOT NULL,
        avg         double precision,
        min         double precision,
        max         double precision,
        first       double precision,
        last        double precision,
        samples     integer NOT NULL,
        good_pct    real NOT NULL,
        tw_sum      double precision NOT NULL,
        good_secs   real NOT NULL,
        increase    double precision NOT NULL,
        transitions integer NOT NULL,
        PRIMARY KEY (tag_key, bucket)
    );
    CREATE INDEX fact_tag_1h_bucket ON fact_tag_1h (bucket);
    CREATE TABLE fact_tag_1m (LIKE fact_tag_1h INCLUDING ALL);
    COMMENT ON TABLE fact_tag_1h IS 'Time-weighted aggregates per tag per hour (all numeric fact tags)';
    COMMENT ON TABLE fact_tag_1m IS 'Time-weighted aggregates per tag per minute (tags with minute_detail)';

    CREATE TABLE dim_batch (
        batch_key      bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
        batch_id       text NOT NULL,
        unit           text NOT NULL,
        work_id        text,
        product        text,
        recipe         text,
        recipe_version text,
        start_ts       timestamptz NOT NULL,
        end_ts         timestamptz,
        status         text NOT NULL DEFAULT 'running'
                       CHECK (status IN ('running', 'done', 'aborted')),
        holds          integer NOT NULL DEFAULT 0,
        UNIQUE (batch_id, unit, start_ts)
    );
    CREATE INDEX dim_batch_work ON dim_batch (work_id);
    CREATE INDEX dim_batch_start ON dim_batch (start_ts);
    COMMENT ON TABLE dim_batch IS 'One row per batch per unit; work_id is the ISA-95 work order, batch_id the ISA-88 batch';

    CREATE TABLE fact_step (
        step_key   bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
        batch_key  bigint NOT NULL REFERENCES dim_batch,
        unit       text NOT NULL,
        level      text NOT NULL,
        element    text NOT NULL,
        step_no    integer,
        start_ts   timestamptz NOT NULL,
        end_ts     timestamptz,
        duration_s real,
        stats_at   timestamptz,
        UNIQUE (batch_key, level, element, start_ts)
    );
    CREATE INDEX fact_step_open ON fact_step (end_ts) WHERE stats_at IS NULL;

    CREATE TABLE fact_step_tag (
        step_key    bigint NOT NULL REFERENCES fact_step ON DELETE CASCADE,
        tag_key     integer NOT NULL REFERENCES dim_tag,
        avg         double precision,
        min         double precision,
        max         double precision,
        first       double precision,
        last        double precision,
        samples     integer NOT NULL,
        good_pct    real NOT NULL,
        tw_sum      double precision NOT NULL,
        good_secs   real NOT NULL,
        increase    double precision NOT NULL,
        transitions integer NOT NULL,
        PRIMARY KEY (step_key, tag_key)
    );
    COMMENT ON TABLE fact_step_tag IS 'Time-weighted aggregates of the unit''s fact tags over one step of a batch';
    "#,
)];

/// Report views, replaced on every start (they hold no data).
const VIEWS: &str = r#"
    CREATE SCHEMA IF NOT EXISTS rpt;

    CREATE OR REPLACE VIEW rpt.tag_hour AS
    SELECT t.tag_name, t.object_name, t.attribute, t.eng_unit, t.kind, f.bucket AS hour,
           f.avg, f.min, f.max, f.first, f.last, f.good_pct, f.samples,
           CASE WHEN t.kind = 'flow' THEN f.tw_sum / 3600 END AS volume,
           CASE WHEN t.kind = 'counter' THEN f.increase END AS increase,
           CASE WHEN t.kind = 'digital' THEN f.tw_sum / 3600 END AS on_hours,
           CASE WHEN t.kind = 'digital' THEN f.transitions END AS switchings
      FROM fact_tag_1h f JOIN dim_tag t USING (tag_key);

    CREATE OR REPLACE VIEW rpt.tag_minute AS
    SELECT t.tag_name, t.object_name, t.attribute, t.eng_unit, t.kind, f.bucket AS minute,
           f.avg, f.min, f.max, f.first, f.last, f.good_pct, f.samples,
           CASE WHEN t.kind = 'flow' THEN f.tw_sum / 3600 END AS volume,
           CASE WHEN t.kind = 'counter' THEN f.increase END AS increase,
           CASE WHEN t.kind = 'digital' THEN f.tw_sum / 60 END AS on_minutes
      FROM fact_tag_1m f JOIN dim_tag t USING (tag_key);

    CREATE OR REPLACE VIEW rpt.batch AS
    SELECT b.batch_id, b.work_id, b.unit, b.product, b.recipe, b.recipe_version,
           b.start_ts, b.end_ts, b.status, b.holds,
           extract(epoch FROM b.end_ts - b.start_ts) / 60 AS duration_min,
           (SELECT count(*) FROM fact_step s WHERE s.batch_key = b.batch_key) AS steps
      FROM dim_batch b;

    CREATE OR REPLACE VIEW rpt.batch_step AS
    SELECT b.batch_id, b.work_id, b.unit, b.product, s.level, s.element, s.step_no,
           s.start_ts, s.end_ts, s.duration_s
      FROM fact_step s JOIN dim_batch b USING (batch_key);

    CREATE OR REPLACE VIEW rpt.batch_step_tag AS
    SELECT b.batch_id, b.work_id, b.unit, b.product, s.step_no, s.start_ts, s.end_ts,
           t.tag_name, t.attribute, t.eng_unit, t.kind,
           f.avg, f.min, f.max, f.first, f.last, f.good_pct,
           CASE WHEN t.kind = 'flow' THEN f.tw_sum / 3600 END AS volume,
           CASE WHEN t.kind = 'counter' THEN f.increase END AS increase
      FROM fact_step_tag f
      JOIN fact_step s USING (step_key)
      JOIN dim_batch b USING (batch_key)
      JOIN dim_tag t USING (tag_key);

    -- Per batch and tag, over all its steps: time-weighted, so steps count by duration.
    CREATE OR REPLACE VIEW rpt.batch_tag AS
    SELECT b.batch_id, b.work_id, b.unit, b.product, t.tag_name, t.attribute, t.eng_unit, t.kind,
           sum(f.tw_sum) / nullif(sum(f.good_secs), 0) AS avg,
           min(f.min) AS min, max(f.max) AS max,
           CASE WHEN t.kind = 'flow' THEN sum(f.tw_sum) / 3600 END AS volume,
           CASE WHEN t.kind = 'counter' THEN sum(f.increase) END AS increase
      FROM fact_step_tag f
      JOIN fact_step s USING (step_key)
      JOIN dim_batch b USING (batch_key)
      JOIN dim_tag t USING (tag_key)
     GROUP BY b.batch_id, b.work_id, b.unit, b.product, t.tag_name, t.attribute, t.eng_unit, t.kind;

    CREATE OR REPLACE VIEW rpt.work_order AS
    SELECT work_id, min(product) AS product, count(*) AS batches,
           count(DISTINCT unit) AS units, min(start_ts) AS start_ts, max(end_ts) AS end_ts,
           bool_or(status = 'running') AS running, sum(holds) AS holds
      FROM dim_batch WHERE work_id IS NOT NULL
     GROUP BY work_id;
"#;

/// Create or upgrade the schema and (re)create the report views.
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
            "SELECT coalesce(max(version), 0) FROM skipper_schema WHERE component = 'dwh'",
            &[],
        )
        .await?
        .get(0);
    for (version, sql) in MIGRATIONS.iter().filter(|(v, _)| *v > current) {
        info!(version, "applying data warehouse migration");
        tx.batch_execute(sql).await?;
        tx.execute(
            "INSERT INTO skipper_schema (component, version) VALUES ('dwh', $1)",
            &[version],
        )
        .await?;
    }
    tx.batch_execute(VIEWS).await?;
    tx.batch_execute(&format!(
        "COMMENT ON SCHEMA rpt IS 'Skipper report views, version {RPT_VERSION}'"
    ))
    .await?;
    tx.commit().await?;
    enable_timescale(client).await;
    Ok(())
}

/// With TimescaleDB, the tag facts become compressed hypertables.
async fn enable_timescale(client: &Client) {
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
        return;
    }
    let sql = r#"
        CREATE EXTENSION IF NOT EXISTS timescaledb;
        SELECT create_hypertable('fact_tag_1h', 'bucket', chunk_time_interval => interval '30 days',
                                 if_not_exists => true, migrate_data => true);
        SELECT create_hypertable('fact_tag_1m', 'bucket', chunk_time_interval => interval '1 day',
                                 if_not_exists => true, migrate_data => true);
        ALTER TABLE fact_tag_1h SET (timescaledb.compress, timescaledb.compress_segmentby = 'tag_key');
        ALTER TABLE fact_tag_1m SET (timescaledb.compress, timescaledb.compress_segmentby = 'tag_key');
        SELECT add_compression_policy('fact_tag_1h', interval '90 days', if_not_exists => true);
        SELECT add_compression_policy('fact_tag_1m', interval '7 days', if_not_exists => true);
    "#;
    if let Err(e) = client.batch_execute(sql).await {
        tracing::warn!(error = %e, "TimescaleDB is available but could not be enabled for the data warehouse");
    }
}
