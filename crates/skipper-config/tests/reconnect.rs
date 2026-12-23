//! Needs SKIPPER_TEST_PG; skipped otherwise.
use skipper_config::ConfigStore;
use std::time::Duration;

#[tokio::test]
async fn works_again_after_the_connection_was_lost() {
    let Ok(base) = std::env::var("SKIPPER_TEST_PG") else {
        return;
    };
    let schema = format!("r_{}", std::process::id());
    let (c, conn) = tokio_postgres::connect(&base, tokio_postgres::NoTls)
        .await
        .expect("connect");
    tokio::spawn(conn);
    c.batch_execute(&format!(
        "DROP SCHEMA IF EXISTS {schema} CASCADE; CREATE SCHEMA {schema};"
    ))
    .await
    .expect("schema");
    // The application name lets the test end only the connections of this store.
    let s = ConfigStore::connect(&format!(
        "{base} application_name={schema} options='-csearch_path={schema}'"
    ))
    .await
    .expect("store");
    assert_eq!(s.latest_deployment("n").await.expect("before"), None);

    let ended = c
        .execute(
            "SELECT pg_terminate_backend(pid) FROM pg_stat_activity WHERE application_name = $1",
            &[&schema],
        )
        .await
        .expect("terminate");
    assert_eq!(ended, 1, "the store has one connection");

    // The lost connection is an error, not a wait.
    let first = tokio::time::timeout(Duration::from_millis(500), s.latest_deployment("n"))
        .await
        .expect("fails at once");
    assert!(first.is_err());

    let mut back = false;
    for _ in 0..50 {
        tokio::time::sleep(Duration::from_millis(200)).await;
        if s.latest_deployment("n").await.is_ok() {
            back = true;
            break;
        }
    }
    assert!(back, "the store connects again by itself");

    // A store that is dropped also closes its connection and does not come back.
    drop(s);
    tokio::time::sleep(Duration::from_millis(1500)).await;
    let left: i64 = c
        .query_one(
            "SELECT count(*) FROM pg_stat_activity WHERE application_name = $1",
            &[&schema],
        )
        .await
        .expect("count")
        .get(0);
    assert_eq!(left, 0);
    c.batch_execute(&format!("DROP SCHEMA {schema} CASCADE"))
        .await
        .expect("clean up");
}
