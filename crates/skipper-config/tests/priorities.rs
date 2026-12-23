//! Needs SKIPPER_TEST_PG; skipped otherwise.

use skipper_config::{Changes, ConfigStore};
use skipper_core::alarm::{AlarmDef, Condition};
use skipper_core::DataType;
use skipper_model::{Attribute, EquipmentLevel, Template};

#[tokio::test]
async fn stored_priorities_are_converted_once() {
    let Ok(base) = std::env::var("SKIPPER_TEST_PG") else {
        return;
    };
    let schema = format!("c_prio_{}", std::process::id());
    let (c, conn) = tokio_postgres::connect(&base, tokio_postgres::NoTls)
        .await
        .expect("connect");
    tokio::spawn(conn);
    c.batch_execute(&format!(
        "DROP SCHEMA IF EXISTS {schema} CASCADE; CREATE SCHEMA {schema}; SET search_path = {schema};"
    ))
    .await
    .expect("schema");
    let conn = format!("{base} options='-csearch_path={schema}'");
    let store = ConfigStore::connect(&conn).await.expect("store");
    let alarm = AlarmDef {
        name: "HI".into(),
        condition: Condition::Above { limit: 8.0 },
        priority: 2,
        message: String::new(),
        message_i18n: Default::default(),
        deadband: 0.0,
    };
    let changes = Changes {
        templates: vec![Template::new("Tank", EquipmentLevel::Unit)
            .attr(Attribute::new("Level", DataType::Real).alarm(alarm))],
        ..Default::default()
    };
    store.save(&changes, "anna", None).await.expect("save");
    // As a database from before the change.
    c.execute(
        "DELETE FROM skipper_schema WHERE component = 'alarm_priorities'",
        &[],
    )
    .await
    .expect("old");
    for _ in 0..2 {
        let store = ConfigStore::connect(&conn).await.expect("store");
        let m = store.configured().await.expect("model");
        assert_eq!(m.templates[0].attributes[0].alarms[0].priority, 300);
    }
}
