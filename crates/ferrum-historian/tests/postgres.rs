//! Integration tests. They need a PostgreSQL server; set FERRUM_TEST_PG, e.g.
//! `FERRUM_TEST_PG="host=127.0.0.1 user=ferrum password=ferrum dbname=ferrum_test"`.
//! Without it the tests are skipped.

use chrono::{Duration as CDuration, TimeZone, Utc};
use ferrum_core::{BadReason, Quality, Sample, Value};
use ferrum_historian::{reader, Historian, HistorianConfig};
use std::sync::Arc;
use std::time::Duration;

/// A fresh schema per test so tests can run in parallel.
async fn test_db(name: &str) -> Option<String> {
    let base = std::env::var("FERRUM_TEST_PG").ok()?;
    let schema = format!("t_{name}_{}", std::process::id());
    let c = ferrum_historian::connect(&base).await.expect("connect");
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

    let c = ferrum_historian::connect(&conn).await.expect("connect");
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
    let mut c = ferrum_historian::connect(&conn).await.expect("connect");
    ferrum_historian::schema::migrate(&mut c)
        .await
        .expect("first");
    ferrum_historian::schema::migrate(&mut c)
        .await
        .expect("second");
    let n: i64 = c
        .query_one(
            "SELECT count(*) FROM ferrum_schema WHERE component='historian'",
            &[],
        )
        .await
        .expect("q")
        .get(0);
    assert_eq!(n, 2, "one row per migration, applied once");
}
