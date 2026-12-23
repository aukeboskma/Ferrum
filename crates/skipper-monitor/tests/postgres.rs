//! Needs SKIPPER_TEST_PG; skipped otherwise.
use serde_json::json;
use skipper_monitor::read::{self, EventFilter};
use skipper_monitor::{Event, NodeReport, SampleRow, Severity, Sink, SinkConfig};
use std::time::Duration;

async fn wait_for(c: &tokio_postgres::Client, sql: &str, want: i64) -> i64 {
    let mut n = 0;
    for _ in 0..100 {
        n = c
            .query_one(sql, &[])
            .await
            .map(|r| r.get::<_, i64>(0))
            .unwrap_or(0);
        if n >= want {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    n
}

#[tokio::test]
async fn events_wait_on_disk_and_repeats_are_counted() {
    let Ok(base) = std::env::var("SKIPPER_TEST_PG") else {
        return;
    };
    let schema = format!("mon_{}", std::process::id());
    let (c, conn) = tokio_postgres::connect(&base, tokio_postgres::NoTls)
        .await
        .expect("connect");
    tokio::spawn(conn);
    c.batch_execute(&format!(
        "DROP SCHEMA IF EXISTS {schema} CASCADE; CREATE SCHEMA {schema}; SET search_path = {schema};"
    ))
    .await
    .expect("schema");
    let spool = std::env::temp_dir().join(format!("skipper-monitor-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&spool);

    // The database cannot be reached: the event waits in the spool.
    let mut down = SinkConfig::new("host=127.0.0.1 port=1 user=x dbname=x connect_timeout=1");
    down.spool_dir = Some(spool.clone());
    let sink = Sink::start(down);
    sink.emit(
        Event::new("runtime", "fencing", Severity::Critical, "no lease renewal")
            .cause("timeout")
            .object("pair1"),
    );
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert!(!sink.status().connected);
    drop(sink);
    tokio::time::sleep(Duration::from_millis(1200)).await;

    // Back: the waiting event arrives, then the new ones.
    let mut up = SinkConfig::new(format!("{base} options='-c search_path={schema}'"));
    up.spool_dir = Some(spool.clone());
    let sink = Sink::start(up);
    for _ in 0..3 {
        sink.emit(
            Event::new("script:T1.X", "script_error", Severity::Warning, "boom")
                .repeats("script_error:T1.X:boom"),
        );
    }
    sink.sample(SampleRow {
        node: "plc-1a".into(),
        ts: chrono::Utc::now(),
        data: json!({ "cpu": 12.5 }),
        minute: false,
    });
    sink.node(NodeReport {
        node: "plc-1a".into(),
        role: "plc".into(),
        version: "0".into(),
        interval_s: 10,
        data: json!({ "health": "ok" }),
    });
    let n = wait_for(&c, &format!("SELECT count(*) FROM {schema}.mon_event"), 2).await;
    assert_eq!(n, 2, "the spooled event and one counted row");
    let count = wait_for(&c, &format!("SELECT coalesce(max(count), 0)::bigint FROM {schema}.mon_event WHERE kind = 'script_error'"), 3).await;
    assert_eq!(count, 3);
    assert_eq!(
        wait_for(&c, &format!("SELECT count(*) FROM {schema}.mon_node"), 1).await,
        1
    );

    let events = read::events(
        &c,
        &EventFilter {
            min_severity: Some("error".into()),
            limit: 10,
            ..Default::default()
        },
    )
    .await
    .expect("events");
    assert_eq!(events[0]["kind"], "fencing");
    assert_eq!(events.as_array().map(Vec::len), Some(1));
    let o = read::overview(&c).await.expect("overview");
    assert_eq!(o["nodes"][0]["node"], "plc-1a");
    assert_eq!(
        wait_for(&c, &format!("SELECT count(*) FROM {schema}.mon_sample"), 1).await,
        1
    );
    let t = read::trend(&c, "plc-1a", "cpu", 10).await.expect("trend");
    assert_eq!(t[0]["v"], 12.5);
    c.batch_execute(&format!("DROP SCHEMA {schema} CASCADE"))
        .await
        .expect("drop");
    let _ = std::fs::remove_dir_all(&spool);
}
