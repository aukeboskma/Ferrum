//! Integration tests. They need a PostgreSQL server; set SKIPPER_TEST_PG, e.g.
//! `SKIPPER_TEST_PG="host=127.0.0.1 user=skipper password=skipper dbname=skipper_test"`.
//! Without it the tests are skipped.

use chrono::{Duration as CDuration, TimeZone, Utc};
use skipper_core::{BadReason, Quality, Sample, Value};
use skipper_historian::{reader, Historian, HistorianConfig};
use std::sync::Arc;
use std::time::Duration;

/// A fresh schema per test so tests can run in parallel.
async fn test_db(name: &str) -> Option<String> {
    let base = std::env::var("SKIPPER_TEST_PG").ok()?;
    let schema = format!("t_{name}_{}", std::process::id());
    let c = skipper_historian::connect(&base).await.expect("connect");
    c.batch_execute(&format!(
        "DROP SCHEMA IF EXISTS {schema} CASCADE; CREATE SCHEMA {schema};"
    ))
    .await
    .expect("schema");
    Some(format!("{base} options='-csearch_path={schema}'"))
}

#[tokio::test]
async fn writes_and_reads_history() {
    let Some(conn) = test_db("rw").await else {
        return;
    };
    let h = Historian::start(HistorianConfig::new(conn.clone()));
    let t0 = Utc
        .with_ymd_and_hms(2026, 12, 17, 12, 0, 0)
        .single()
        .expect("time");
    let tt: Arc<str> = Arc::from("TT101.PV");
    let name: Arc<str> = Arc::from("TANK1.Name");
    let mut items = Vec::new();
    for i in 0..600 {
        items.push((
            tt.clone(),
            Sample::good(Value::Real(i as f32), t0 + CDuration::seconds(i)),
        ));
    }
    items.push((name.clone(), Sample::good(Value::String("Melk".into()), t0)));
    items.push((
        tt.clone(),
        Sample::bad(
            Some(Value::Real(599.0)),
            Quality::Bad(BadReason::CommFailure),
            t0 + CDuration::seconds(600),
        ),
    ));
    h.record_many(items).await;
    h.flush().await;
    let stats = h.stats().borrow().clone();
    assert_eq!(stats.written, 602, "{stats:?}");

    let c = skipper_historian::connect(&conn).await.expect("connect");
    let pts = reader::raw(&c, "TT101.PV", t0, t0 + CDuration::hours(1), 10_000)
        .await
        .expect("raw");
    assert_eq!(pts.len(), 601);
    assert_eq!(pts[10].value_num, Some(10.0));
    assert_eq!(pts[600].quality, Quality::Bad(BadReason::CommFailure));
    let txt = reader::raw(&c, "TANK1.Name", t0, t0 + CDuration::hours(1), 10)
        .await
        .expect("raw");
    assert_eq!(txt[0].value_text.as_deref(), Some("'Melk'"));

    let agg = reader::aggregate(
        &c,
        "TT101.PV",
        t0,
        t0 + CDuration::hours(1),
        Duration::from_secs(60),
    )
    .await
    .expect("agg");
    assert_eq!(agg.len(), 11);
    assert_eq!(agg[0].min, Some(0.0));
    assert_eq!(agg[0].max, Some(59.0));
    assert_eq!(agg[0].last, Some(59.0));
    assert_eq!(agg[10].good, 0);
    assert_eq!(agg[10].count, 1);
}

#[tokio::test]
async fn buffers_while_database_is_down() {
    let Some(conn) = test_db("down").await else {
        return;
    };
    // Point at a closed port first.
    let mut cfg = HistorianConfig::new("host=127.0.0.1 port=1 user=x dbname=x connect_timeout=1");
    cfg.flush_interval = Duration::from_millis(50);
    let h = Historian::start(cfg);
    h.record(Arc::from("X"), Sample::good(Value::Int(1), Utc::now()))
        .await;
    h.flush().await;
    let s = h.stats().borrow().clone();
    assert!(!s.connected);
    assert_eq!(s.buffered, 1);
    assert!(s.last_error.is_some());
    let _ = conn;
}

#[tokio::test]
async fn migration_is_idempotent() {
    let Some(conn) = test_db("mig").await else {
        return;
    };
    let mut c = skipper_historian::connect(&conn).await.expect("connect");
    skipper_historian::schema::migrate(&mut c)
        .await
        .expect("first");
    skipper_historian::schema::migrate(&mut c)
        .await
        .expect("second");
    let n: i64 = c
        .query_one(
            "SELECT count(*) FROM skipper_schema WHERE component='historian'",
            &[],
        )
        .await
        .expect("q")
        .get(0);
    assert_eq!(n, 2, "one row per migration, applied once");
}

/// Store-and-forward: samples recorded while the database is unreachable go to
/// disk, survive a restart of the writer, and reach the database once it is back.
#[tokio::test]
async fn spools_to_disk_and_forwards_after_restart() {
    let Some(conn) = test_db("spool").await else {
        return;
    };
    let dir = std::env::temp_dir().join(format!("skipper-hist-spool-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let t0 = Utc
        .with_ymd_and_hms(2026, 12, 18, 8, 0, 0)
        .single()
        .expect("time");
    let tag: Arc<str> = Arc::from("FT200.PV");

    // 1. Database unreachable, tiny memory buffer: everything ends up in the spool.
    let mut cfg = HistorianConfig::new("host=127.0.0.1 port=1 user=x dbname=x connect_timeout=1");
    cfg.buffer_limit = 100;
    cfg.flush_interval = Duration::from_millis(50);
    cfg.spool_dir = Some(dir.clone());
    let h = Historian::start(cfg);
    let items: Vec<_> = (0..1000)
        .map(|i| {
            (
                tag.clone(),
                Sample::good(Value::Real(i as f32), t0 + CDuration::seconds(i)),
            )
        })
        .collect();
    h.record_many(items).await;
    h.flush().await;
    let st = h.stats().borrow().clone();
    assert_eq!(st.dropped, 0, "{st:?}");
    assert_eq!(st.spooled, 1000, "{st:?}");
    assert!(st.spool_bytes > 0, "{st:?}");
    drop(h);
    tokio::time::sleep(Duration::from_millis(200)).await;

    // 2. New writer (runtime restarted) with a working database: the spool drains.
    let mut cfg = HistorianConfig::new(conn.clone());
    cfg.spool_dir = Some(dir.clone());
    cfg.batch_size = 300;
    let h = Historian::start(cfg);
    h.record(
        tag.clone(),
        Sample::good(Value::Real(-1.0), t0 + CDuration::seconds(5000)),
    )
    .await;
    for _ in 0..10 {
        h.flush().await;
    }
    let st = h.stats().borrow().clone();
    assert_eq!(st.forwarded, 1000, "{st:?}");
    assert_eq!(st.written, 1001, "{st:?}");

    let c = skipper_historian::connect(&conn).await.expect("connect");
    let pts = reader::raw(&c, "FT200.PV", t0, t0 + CDuration::hours(2), 10_000)
        .await
        .expect("raw");
    assert_eq!(pts.len(), 1001);
    assert_eq!(pts[999].value_num, Some(999.0));
    let _ = std::fs::remove_dir_all(&dir);
}

/// Several connections write at once: every sample arrives exactly once, and new tags get
/// one id.
#[tokio::test(flavor = "multi_thread")]
async fn parallel_writers_store_every_sample_once() {
    let most = write_in_parallel("par", false).await;
    assert!(most.is_none_or(|n| (2..=4).contains(&n)), "{most:?}");
}

/// The server ends all connections while they are writing: nothing is lost.
#[tokio::test(flavor = "multi_thread")]
async fn parallel_writers_survive_a_database_restart() {
    write_in_parallel("parkill", true).await;
}

/// Returns the largest number of connections seen; `None` without a database.
async fn write_in_parallel(name: &str, kill: bool) -> Option<usize> {
    const ROUNDS: i64 = 100;
    let conn = test_db(name).await?;
    let app = format!("skipper_{name}_{}", std::process::id());
    let dir = std::env::temp_dir().join(&app);
    let _ = std::fs::remove_dir_all(&dir);
    let mut cfg = HistorianConfig::new(format!("{conn} application_name={app}"));
    cfg.batch_size = 500;
    cfg.writers = 4;
    cfg.spool_dir = Some(dir.clone());
    cfg.drain_batches_per_flush = 1000;
    let h = Historian::start(cfg);
    let admin = skipper_historian::connect(&conn).await.expect("connect");
    let t0 = Utc::now();
    for round in 0..ROUNDS {
        let items: Vec<_> = (0..1000)
            .map(|i| {
                let ts = t0 + CDuration::milliseconds(round);
                (
                    Arc::from(format!("T{i}.PV")),
                    Sample::good(Value::Real(round as f32), ts),
                )
            })
            .collect();
        h.record_many(items).await;
        if kill && round == ROUNDS / 2 {
            while h.stats().borrow().written == 0 {
                tokio::time::sleep(Duration::from_millis(1)).await;
            }
            admin
                .execute(
                    "SELECT pg_terminate_backend(pid) FROM pg_stat_activity WHERE application_name = $1",
                    &[&app],
                )
                .await
                .expect("terminate");
        }
    }
    let (mut stats, mut most) = (h.stats().borrow().clone(), 0);
    for _ in 0..40 {
        h.flush().await;
        stats = h.stats().borrow().clone();
        most = most.max(stats.writers);
        if stats.buffered == 0 && stats.spool_bytes == 0 && stats.written >= 100_000 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    assert_eq!((stats.written, stats.dropped), (100_000, 0), "{stats:?}");
    let row = admin
        .query_one(
            "SELECT count(*), count(DISTINCT (tag_id, ts)), (SELECT count(*) FROM tag) FROM sample",
            &[],
        )
        .await
        .expect("count");
    let n: (i64, i64, i64) = (row.get(0), row.get(1), row.get(2));
    assert_eq!(n, (100_000, 100_000, 1000));
    let _ = std::fs::remove_dir_all(&dir);
    Some(most)
}
