//! Needs FERRUM_TEST_PG; skipped otherwise.
use ferrum_alarms::{journal, AlarmEngine};
use ferrum_core::alarm::{AlarmDef, Condition};
use ferrum_core::{Sample, Value};
use std::sync::Arc;

#[tokio::test]
async fn journal_roundtrip() {
    let Ok(base) = std::env::var("FERRUM_TEST_PG") else {
        return;
    };
    let schema = format!("al_{}", std::process::id());
    let (mut c, conn) = tokio_postgres::connect(&base, tokio_postgres::NoTls)
        .await
        .expect("connect");
    tokio::spawn(conn);
    c.batch_execute(&format!("DROP SCHEMA IF EXISTS {schema} CASCADE; CREATE SCHEMA {schema}; SET search_path = {schema};")).await.expect("schema");
    journal::migrate(&mut c).await.expect("migrate");

    let tag: Arc<str> = Arc::from("P101.Storing");
    let mut e = AlarmEngine::new();
    e.set_definitions([(
        tag.clone(),
        vec![AlarmDef {
            name: "Storing".into(),
            condition: Condition::Equals { value: true },
            priority: 1,
            message: "Pomp in storing".into(),
            message_i18n: Default::default(),
            deadband: 0.0,
        }],
    )]);
    let mut t = e.on_sample(&tag, &Sample::good(Value::Bool(true), chrono::Utc::now()));
    t.extend(e.ack("P101.Storing", "Storing", "auke"));
    journal::write(&c, &t).await.expect("write");
    let rows = journal::query(&c, None, None, Some("P101.Storing"), 10)
        .await
        .expect("query");
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].event, "acked");
    assert_eq!(rows[0].user.as_deref(), Some("auke"));
}
