//! Needs SKIPPER_TEST_PG; skipped otherwise.
use skipper_config::ConfigStore;
use std::time::Duration;

#[tokio::test]
async fn lease_takeover() {
    let Ok(base) = std::env::var("SKIPPER_TEST_PG") else {
        return;
    };
    let schema = format!("l_{}", std::process::id());
    let (c, conn) = tokio_postgres::connect(&base, tokio_postgres::NoTls)
        .await
        .expect("connect");
    tokio::spawn(conn);
    c.batch_execute(&format!(
        "DROP SCHEMA IF EXISTS {schema} CASCADE; CREATE SCHEMA {schema};"
    ))
    .await
    .expect("schema");
    let s = ConfigStore::connect(&format!("{base} options='-csearch_path={schema}'"))
        .await
        .expect("store");
    let ttl = Duration::from_millis(300);
    assert!(s.lease("lijn1", "a", ttl).await.expect("a"));
    assert!(
        !s.lease("lijn1", "b", ttl).await.expect("b"),
        "b must wait while a renews"
    );
    assert!(s.lease("lijn1", "a", ttl).await.expect("renew"));
    assert_eq!(
        s.lease_holder("lijn1").await.expect("holder").as_deref(),
        Some("a")
    );
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert!(
        s.lease("lijn1", "b", ttl).await.expect("takeover"),
        "expired lease can be taken"
    );
    assert!(!s.lease("lijn1", "a", ttl).await.expect("a again"));
    s.release("lijn1", "b").await.expect("release");
    assert!(s.lease("lijn1", "a", ttl).await.expect("after release"));
}
