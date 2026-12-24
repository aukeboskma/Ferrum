//! Tables of the `skipper_monitor` database. It is a database of its own, apart from the
//! configuration, history and audit databases: a flood of messages must never slow down
//! the database that decides which server is active.

use tokio_postgres::Client;
use tracing::info;

/// Ordered migrations. Never edit one that has shipped; add a new one.
const MIGRATIONS: &[(i32, &str)] = &[
    (
        1,
        r#"
    -- Latest report of the agent on each VM: machine figures and services.
    CREATE TABLE mon_node (
        node        text PRIMARY KEY,
        role        text NOT NULL,
        version     text NOT NULL,
        interval_s  integer NOT NULL,
        reported_at timestamptz NOT NULL DEFAULT now(),
        data        jsonb NOT NULL
    );
    -- Latest health of each Skipper process (runtime, historian writer, script host, ...).
    CREATE TABLE mon_component (
        node        text NOT NULL,
        component   text NOT NULL,
        health      text NOT NULL CHECK (health IN ('ok', 'degraded', 'fault')),
        summary     text NOT NULL,
        version     text NOT NULL,
        interval_s  integer NOT NULL,
        reported_at timestamptz NOT NULL DEFAULT now(),
        data        jsonb NOT NULL,
        PRIMARY KEY (node, component)
    );
    -- Machine figures over time: one row per VM per interval, and one per minute.
    CREATE TABLE mon_sample (
        node text NOT NULL,
        ts   timestamptz NOT NULL,
        data jsonb NOT NULL
    );
    CREATE INDEX mon_sample_node_ts ON mon_sample (node, ts);
    CREATE TABLE mon_sample_minute (
        node text NOT NULL,
        ts   timestamptz NOT NULL,
        data jsonb NOT NULL
    );
    CREATE INDEX mon_sample_minute_node_ts ON mon_sample_minute (node, ts);
    -- What happened and why: switch-overs, buffering, script errors, services, ...
    CREATE TABLE mon_event (
        id          bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
        ts          timestamptz NOT NULL,
        last_ts     timestamptz NOT NULL,
        count       integer NOT NULL DEFAULT 1,
        node        text NOT NULL,
        component   text NOT NULL,
        kind        text NOT NULL,
        severity    text NOT NULL CHECK (severity IN ('info', 'warning', 'error', 'critical')),
        cause       text,
        message     text NOT NULL,
        params      jsonb NOT NULL DEFAULT '{}',
        details     jsonb NOT NULL DEFAULT '{}',
        object      text,
        fingerprint text,
        bucket      timestamptz
    );
    CREATE INDEX mon_event_ts ON mon_event (ts DESC);
    CREATE INDEX mon_event_node_ts ON mon_event (node, ts DESC);
    -- A message that repeats is one row per hour with a count.
    CREATE UNIQUE INDEX mon_event_repeat ON mon_event (node, fingerprint, bucket)
        WHERE fingerprint IS NOT NULL;
    COMMENT ON TABLE mon_event IS 'System events with their cause (skipper-monitor)';
    "#,
    ),
    (
        2,
        r#"
    -- Limits and system alarms, set on the page System (skipper_monitor::settings).
    CREATE TABLE mon_setting (
        name       text PRIMARY KEY,
        value      jsonb NOT NULL,
        changed_at timestamptz NOT NULL DEFAULT now(),
        changed_by text NOT NULL
    );
    -- Who evaluates the system alarms, and the last event looked at.
    CREATE TABLE mon_lease (
        name   text PRIMARY KEY,
        holder text NOT NULL,
        until  timestamptz NOT NULL,
        cursor bigint NOT NULL DEFAULT 0
    );
    -- System alarms in the alarm list (skipper_monitor::alarms).
    CREATE TABLE mon_alarm (
        node       text NOT NULL,
        what       text NOT NULL,
        kind       text NOT NULL,
        phase      text NOT NULL CHECK (phase IN ('active_unacked', 'active_acked', 'returned_unacked')),
        priority   smallint NOT NULL,
        message    text NOT NULL,
        messages   jsonb NOT NULL DEFAULT '{}',
        params     jsonb NOT NULL DEFAULT '{}',
        raised_at  timestamptz NOT NULL,
        changed_at timestamptz NOT NULL,
        acked_by   text,
        count      integer NOT NULL DEFAULT 1,
        PRIMARY KEY (node, what)
    );
    CREATE TABLE mon_alarm_event (
        id        bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
        ts        timestamptz NOT NULL DEFAULT now(),
        node      text NOT NULL,
        what      text NOT NULL,
        kind      text NOT NULL,
        event     text NOT NULL CHECK (event IN ('raised', 'cleared', 'acked', 'normal')),
        priority  smallint NOT NULL,
        message   text NOT NULL,
        user_name text
    );
    CREATE INDEX mon_alarm_event_ts ON mon_alarm_event (ts);
    COMMENT ON TABLE mon_alarm IS 'System alarms in the alarm list; one runtime evaluates them (mon_lease)';
    "#,
    ),
    (
        3,
        r#"
    -- A forced switch-over asked for on the dashboard; the active server of the pair takes it.
    CREATE TABLE mon_command (
        id           bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
        grp          text NOT NULL,
        action       text NOT NULL CHECK (action IN ('switch')),
        requested_by text NOT NULL,
        requested_at timestamptz NOT NULL DEFAULT now(),
        taken_by     text,
        taken_at     timestamptz,
        result       text
    );
    CREATE INDEX mon_command_open ON mon_command (grp) WHERE taken_at IS NULL;
    "#,
    ),
    (
        4,
        r#"
    -- The logs of all VMs, from their journals (skipper_monitor::logs).
    CREATE TABLE mon_log (
        id       bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
        ts       timestamptz NOT NULL,
        node     text NOT NULL,
        source   text NOT NULL,
        priority smallint NOT NULL,
        pid      integer,
        message  text NOT NULL
    );
    CREATE INDEX mon_log_ts ON mon_log (ts DESC, id DESC);
    CREATE INDEX mon_log_node_ts ON mon_log (node, ts DESC, id DESC);
    -- Warnings and worse are few: found at once between all the others.
    CREATE INDEX mon_log_bad_ts ON mon_log (ts DESC, id DESC) WHERE priority <= 4;
    -- How far the journal of each VM was read, and why not when it cannot be.
    CREATE TABLE mon_log_state (
        node        text PRIMARY KEY,
        cursor      text,
        last_ts     timestamptz,
        reported_at timestamptz NOT NULL DEFAULT now(),
        error       text
    );
    -- What there is to choose from on the page Logs.
    CREATE TABLE mon_log_source (
        node    text NOT NULL,
        source  text NOT NULL,
        last_ts timestamptz NOT NULL,
        PRIMARY KEY (node, source)
    );
    "#,
    ),
];

/// Create or upgrade the schema. Safe to call at every start and from several
/// processes at once.
pub async fn migrate(client: &mut Client) -> Result<(), tokio_postgres::Error> {
    let tx = client.transaction().await?;
    tx.execute("SELECT pg_advisory_xact_lock(7_202_613)", &[])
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
            "SELECT coalesce(max(version), 0) FROM skipper_schema WHERE component = 'monitor'",
            &[],
        )
        .await?
        .get(0);
    for (version, sql) in MIGRATIONS.iter().filter(|(v, _)| *v > current) {
        info!(version, "applying monitor migration");
        tx.batch_execute(sql).await?;
        tx.execute(
            "INSERT INTO skipper_schema (component, version) VALUES ('monitor', $1)",
            &[version],
        )
        .await?;
    }
    tx.commit().await
}
