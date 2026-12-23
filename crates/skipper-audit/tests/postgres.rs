//! Needs SKIPPER_TEST_PG (see skipper-historian tests); skipped otherwise.

use serde_json::json;
use skipper_audit::{AuditEvent, AuditLog, AuditQuery, Category};

async fn test_db(name: &str) -> Option<String> {
    let base = std::env::var("SKIPPER_TEST_PG").ok()?;
    let schema = format!("a_{name}_{}", std::process::id());
    let (c, conn) = tokio_postgres::connect(&base, tokio_postgres::NoTls)
        .await
        .expect("connect");
    tokio::spawn(conn);
    c.batch_execute(&format!(
        "DROP SCHEMA IF EXISTS {schema} CASCADE; CREATE SCHEMA {schema};"
    ))
    .await
    .expect("schema");
    Some(format!("{base} options='-csearch_path={schema}'"))
}

#[tokio::test]
async fn records_queries_and_verifies() {
    let Some(conn) = test_db("rqv").await else {
        return;
    };
    let log = AuditLog::connect(&conn).await.expect("connect");
    let id1 = log
        .record(
            &AuditEvent::new(Category::OperatorAction, "write", "auke")
                .station("HMI-01")
                .object("TT101")
                .attribute("SP")
                .change(Some(json!(60.0)), Some(json!(65.5)))
                .comment("product wissel"),
        )
        .await
        .expect("record");
    let id2 = log
        .record(&AuditEvent::new(Category::Security, "login", "auke").failed("wrong password"))
        .await
        .expect("record");
    assert!(id2 > id1);

    let all = log.query(&AuditQuery::default()).await.expect("query");
    assert_eq!(all.len(), 2);
    assert_eq!(all[0].event.outcome, "failure: wrong password");
    let by_obj = log
        .query(&AuditQuery {
            object: Some("TT101".into()),
            ..Default::default()
        })
        .await
        .expect("query");
    assert_eq!(by_obj.len(), 1);
    assert_eq!(by_obj[0].event.new_value, Some(json!(65.5)));

    assert_eq!(log.verify().await.expect("verify"), None);
}

#[tokio::test]
async fn rejects_changes_and_detects_tampering() {
    let Some(conn) = test_db("tamper").await else {
        return;
    };
    let log = AuditLog::connect(&conn).await.expect("connect");
    for i in 0..3 {
        log.record(
            &AuditEvent::new(Category::OperatorAction, "write", "op").object(format!("P{i}")),
        )
        .await
        .expect("record");
    }
    let (c, cn) = tokio_postgres::connect(&conn, tokio_postgres::NoTls)
        .await
        .expect("connect");
    tokio::spawn(cn);
    assert!(c
        .execute("UPDATE audit_event SET user_name = 'x'", &[])
        .await
        .is_err());
    assert!(c.execute("DELETE FROM audit_event", &[]).await.is_err());

    // Someone with superuser rights bypasses the trigger: the hash chain still catches it.
    c.batch_execute(
        "ALTER TABLE audit_event DISABLE TRIGGER audit_event_no_update;
         UPDATE audit_event SET user_name = 'someone_else' WHERE object = 'P1';
         ALTER TABLE audit_event ENABLE TRIGGER audit_event_no_update;",
    )
    .await
    .expect("tamper");
    let bad = log.verify().await.expect("verify");
    let p1: i64 = c
        .query_one("SELECT id FROM audit_event WHERE object = 'P1'", &[])
        .await
        .expect("q")
        .get(0);
    assert_eq!(bad, Some(p1));
}
