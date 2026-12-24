//! The data warehouse schema (database `skipper_dwh`, component `dwh`).
//!
//! A star schema: narrow fact tables with numbers, dimension tables with the
//! context (which tag, which batch, which unit). The `rpt` schema holds the
//! views that reports (Power BI, Excel, Skipper screens) use; tables may
//! change, the views are the stable contract and carry a version.

use tokio_postgres::Client;
use tracing::info;

/// Version of the `rpt` views (SemVer). Raise it when a view changes.
pub const RPT_VERSION: &str = "1.2.0";

/// Ordered migrations. Never edit one that has shipped; add a new one.
const MIGRATIONS: &[(i32, &str)] = &[
    (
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
    ),
    (2, MIGRATION_2),
    (3, MIGRATION_3),
];

/// Phase 2: model context, equipment, alarms, time and shifts.
const MIGRATION_2: &str = r#"
    ALTER TABLE dim_tag
        ADD COLUMN kind_source text NOT NULL DEFAULT 'default'
            CHECK (kind_source IN ('model', 'manual', 'default')),
        ADD COLUMN unit_name text;
    -- Kinds that differ from the default for the data type were set by hand in phase 1.
    UPDATE dim_tag SET kind_source = 'manual'
     WHERE kind <> CASE WHEN data_type = 'BOOL' THEN 'digital'
                        WHEN data_type IN ('STRING', 'CHAR') THEN 'identity' ELSE 'analog' END;
    CREATE INDEX dim_tag_unit ON dim_tag (unit_name);
    CREATE INDEX dim_tag_name ON dim_tag (tag_name);
    COMMENT ON COLUMN dim_tag.kind_source IS
        'model: role of the attribute in the deployed model; manual: set with skipper-dwh kind; default: by data type';
    COMMENT ON COLUMN dim_tag.unit_name IS 'Nearest ISA-88 unit above the tag''s object in the model';

    CREATE TABLE model_tag (
        tag_name  text PRIMARY KEY,
        kind      text,
        unit_name text
    );
    COMMENT ON TABLE model_tag IS 'Kind and unit of each tag of the deployed model (replaced on every deployment)';

    CREATE TABLE dim_equipment (
        equipment_key bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
        name          text NOT NULL,
        template      text NOT NULL,
        level         text NOT NULL,
        parent        text,
        area          text,
        process_cell  text,
        unit          text,
        version       text NOT NULL,
        valid_from    timestamptz NOT NULL,
        valid_to      timestamptz
    );
    CREATE UNIQUE INDEX dim_equipment_current ON dim_equipment (name) WHERE valid_to IS NULL;
    COMMENT ON TABLE dim_equipment IS
        'ISA-95 equipment hierarchy, one row per instance version (slowly changing dimension type 2)';

    CREATE TABLE fact_alarm (
        occurrence_id bigint PRIMARY KEY,
        tag_key       integer REFERENCES dim_tag,
        tag           text NOT NULL,
        alarm         text NOT NULL,
        priority      smallint NOT NULL,
        message       text NOT NULL,
        unit_name     text,
        raised_at     timestamptz NOT NULL,
        cleared_at    timestamptz,
        acked_at      timestamptz,
        acked_by      text,
        ended_at      timestamptz,
        active_s      real,
        unacked_s     real,
        shared_ack    boolean NOT NULL DEFAULT false,
        shelved       boolean NOT NULL DEFAULT false,
        chattering    boolean NOT NULL DEFAULT false,
        batch_key     bigint REFERENCES dim_batch
    );
    CREATE INDEX fact_alarm_raised ON fact_alarm (raised_at);
    CREATE INDEX fact_alarm_open ON fact_alarm (occurrence_id) WHERE ended_at IS NULL;
    COMMENT ON TABLE fact_alarm IS 'One row per alarm occurrence (alarm_occurrence in the history database); priority 1 = most urgent .. 999';

    CREATE TABLE shift_def (
        name       text NOT NULL,
        start_time time NOT NULL,
        end_time   time NOT NULL,
        weekdays   smallint[] NOT NULL,
        valid_from timestamptz NOT NULL,
        valid_to   timestamptz
    );
    CREATE UNIQUE INDEX shift_def_current ON shift_def (name) WHERE valid_to IS NULL;
    COMMENT ON TABLE shift_def IS 'Shifts in local time; weekdays (1 = Monday) on which the shift starts';

    CREATE TABLE dim_time (
        hour        timestamptz PRIMARY KEY,
        date        date NOT NULL,
        iso_year    integer NOT NULL,
        iso_week    integer NOT NULL,
        month       integer NOT NULL,
        weekday     integer NOT NULL,
        hour_of_day integer NOT NULL,
        shift       text
    );
    COMMENT ON TABLE dim_time IS 'One row per loaded hour; date, week and hour in the plant''s time zone';
"#;

/// Events with a reason.
const MIGRATION_3: &str = r#"
    CREATE TABLE fact_event (
        event_id     bigint PRIMARY KEY,
        tag          text NOT NULL,
        began        timestamptz NOT NULL,
        ended        timestamptz,
        reason_group text,
        reason       text,
        comment      text,
        filled_by    text
    );
    CREATE INDEX fact_event_began ON fact_event (began);
    COMMENT ON TABLE fact_event IS 'One row per event (event in the history database), such as a stop; ended is empty while it goes on';
"#;

/// Report views, replaced on every start (they hold no data).
const VIEWS: &str = r#"
    CREATE SCHEMA IF NOT EXISTS rpt;

    CREATE OR REPLACE VIEW rpt.tag_hour AS
    SELECT t.tag_name, t.object_name, t.attribute, t.eng_unit, t.kind, f.bucket AS hour,
           f.avg, f.min, f.max, f.first, f.last, f.good_pct, f.samples,
           CASE WHEN t.kind = 'flow' THEN f.tw_sum / 3600 END AS volume,
           CASE WHEN t.kind = 'counter' THEN f.increase END AS increase,
           CASE WHEN t.kind = 'digital' THEN f.tw_sum / 3600 END AS on_hours,
           CASE WHEN t.kind = 'digital' THEN f.transitions END AS switchings,
           t.unit_name, e.area, e.process_cell, d.date, d.iso_week, d.shift
      FROM fact_tag_1h f JOIN dim_tag t USING (tag_key)
      LEFT JOIN dim_equipment e ON e.name = t.object_name AND e.valid_to IS NULL
      LEFT JOIN dim_time d ON d.hour = f.bucket;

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

    CREATE OR REPLACE VIEW rpt.equipment AS
    SELECT name, template, level, parent, area, process_cell, unit, version, valid_from
      FROM dim_equipment WHERE valid_to IS NULL;

    CREATE OR REPLACE VIEW rpt.alarm AS
    SELECT a.occurrence_id, a.tag, a.alarm, a.priority, a.message, a.unit_name AS unit,
           e.area, e.process_cell, a.raised_at, a.cleared_at, a.acked_at, a.acked_by, a.ended_at,
           a.active_s, a.unacked_s, a.shared_ack, a.shelved, a.chattering,
           b.batch_id, b.work_id, b.product, d.date, d.iso_week, d.shift
      FROM fact_alarm a
      LEFT JOIN dim_batch b USING (batch_key)
      LEFT JOIN dim_equipment e ON e.name = a.unit_name AND e.valid_to IS NULL
      LEFT JOIN dim_time d ON d.hour = date_trunc('hour', a.raised_at, 'UTC');

    -- The batch is the one that ran on the unit when the event began.
    CREATE OR REPLACE VIEW rpt.event AS
    SELECT f.event_id, f.tag, u.unit, e.area, e.process_cell, f.began, f.ended,
           extract(epoch FROM f.ended - f.began)::double precision AS duration_s,
           f.reason_group, f.reason, f.comment, f.filled_by,
           b.batch_id, b.work_id, b.product, d.date, d.iso_week, d.shift
      FROM fact_event f
      LEFT JOIN dim_tag t ON t.tag_name = f.tag
      CROSS JOIN LATERAL
           (SELECT coalesce(t.unit_name, t.object_name, split_part(f.tag, '.', 1)) AS unit) u
      LEFT JOIN LATERAL
           (SELECT batch_id, work_id, product FROM dim_batch
             WHERE unit = u.unit AND start_ts <= f.began AND (end_ts IS NULL OR end_ts > f.began)
             ORDER BY start_ts DESC LIMIT 1) b ON true
      LEFT JOIN dim_equipment e ON e.name = u.unit AND e.valid_to IS NULL
      LEFT JOIN dim_time d ON d.hour = date_trunc('hour', f.began, 'UTC');

    -- ISA-18.2 per hour and unit: alarms in, the busiest fixed 10-minute window, alarms
    -- still in the list at the end of the hour, chattering ones and the time to acknowledge.
    CREATE OR REPLACE VIEW rpt.alarm_kpi_hour AS
    WITH units AS (SELECT DISTINCT coalesce(unit_name, '') AS unit FROM fact_alarm),
    raised AS (
        SELECT date_trunc('hour', raised_at, 'UTC') AS hour, coalesce(unit_name, '') AS unit,
               count(*) AS n, count(*) FILTER (WHERE chattering) AS chattering,
               avg(unacked_s) AS avg_unacked_s
          FROM fact_alarm GROUP BY 1, 2),
    windows AS (
        SELECT date_trunc('hour', w, 'UTC') AS hour, unit, max(n) AS peak
          FROM (SELECT to_timestamp(floor(extract(epoch FROM raised_at) / 600) * 600) AS w,
                       coalesce(unit_name, '') AS unit, count(*) AS n
                  FROM fact_alarm GROUP BY 1, 2) x
         GROUP BY 1, 2)
    SELECT t.hour, nullif(u.unit, '') AS unit, coalesce(r.n, 0) AS raised,
           coalesce(w.peak, 0) AS peak_10min,
           (SELECT count(*) FROM fact_alarm a
             WHERE coalesce(a.unit_name, '') = u.unit AND a.raised_at < t.hour + interval '1 hour'
               AND (a.ended_at IS NULL OR a.ended_at >= t.hour + interval '1 hour')) AS standing,
           coalesce(r.chattering, 0) AS chattering, r.avg_unacked_s,
           t.date, t.iso_week, t.shift
      FROM dim_time t CROSS JOIN units u
      LEFT JOIN raised r ON r.hour = t.hour AND r.unit = u.unit
      LEFT JOIN windows w ON w.hour = t.hour AND w.unit = u.unit;

    -- A batch counts in the shift in which it started.
    CREATE OR REPLACE VIEW rpt.batch_shift AS
    SELECT b.product, d.date, d.iso_week, d.shift, count(*) AS batches,
           count(*) FILTER (WHERE b.status = 'done') AS done,
           sum(extract(epoch FROM b.end_ts - b.start_ts)) / 3600 AS hours
      FROM dim_batch b JOIN dim_time d ON d.hour = date_trunc('hour', b.start_ts, 'UTC')
     GROUP BY b.product, d.date, d.iso_week, d.shift;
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
