//! Needs SKIPPER_TEST_PG; skipped otherwise.

use skipper_config::checkout::{Need, ObjectRef};
use skipper_config::{Changes, ConfigError, ConfigStore, Kind};
use skipper_core::DataType;
use skipper_model::{Attribute, EquipmentLevel as L, Instance, Template};

async fn store() -> Option<ConfigStore> {
    let base = std::env::var("SKIPPER_TEST_PG").ok()?;
    let schema = format!("c_checkout_{}", std::process::id());
    let (c, conn) = tokio_postgres::connect(&base, tokio_postgres::NoTls)
        .await
        .expect("connect");
    tokio::spawn(conn);
    c.batch_execute(&format!(
        "DROP SCHEMA IF EXISTS {schema} CASCADE; CREATE SCHEMA {schema};"
    ))
    .await
    .expect("schema");
    Some(
        ConfigStore::connect(&format!("{base} options='-csearch_path={schema}'"))
            .await
            .expect("store"),
    )
}

fn tank(attributes: &[&str]) -> Changes {
    let mut t = Template::new("Tank", L::Unit);
    for a in attributes {
        t = t.attr(Attribute::new(*a, DataType::Real));
    }
    Changes {
        templates: vec![t],
        ..Default::default()
    }
}

fn object(name: &str, description: &str) -> Changes {
    let mut i = Instance::new(name, "Tank");
    i.description = description.into();
    Changes {
        instances: vec![i],
        ..Default::default()
    }
}

fn inst(name: &str) -> ObjectRef {
    ObjectRef {
        kind: Kind::Instance,
        name: name.into(),
    }
}

async fn description(s: &ConfigStore, name: &str) -> String {
    let m = s.configured().await.expect("model");
    let i = m.instances.iter().find(|i| i.name == name);
    i.expect("object").description.clone()
}

#[tokio::test]
async fn one_engineer_at_a_time() {
    let Some(s) = store().await else { return };
    s.save(&tank(&["PV"]), "anna", None).await.expect("save");
    for n in ["TA1", "TA2"] {
        // New objects need no check-out.
        s.save_with(&object(n, "first"), "anna", None, Need::CheckedOut)
            .await
            .expect("new");
    }

    // Without a check-out nothing changes.
    let r = s
        .save_with(&object("TA1", "x"), "anna", None, Need::CheckedOut)
        .await;
    assert!(matches!(r, Err(ConfigError::NotCheckedOut(n)) if n == ["TA1"]));

    s.check_out(&[inst("TA1")], "anna").await.expect("out");
    s.check_out(&[inst("TA1")], "anna").await.expect("again");
    // All or nothing: TA2 stays free.
    let r = s.check_out(&[inst("TA2"), inst("TA1")], "ben").await;
    assert!(matches!(r, Err(ConfigError::CheckedOut(l)) if l == [("TA1".into(), "anna".into())]));
    assert_eq!(s.checkouts().await.expect("list").len(), 1);
    let r = s.check_out(&[inst("TA9")], "ben").await;
    assert!(matches!(r, Err(ConfigError::NotFound { .. })));

    // Nobody else changes, deletes or gives it back, not with an import either.
    let delete = Changes {
        delete_instances: vec!["TA1".into()],
        ..Default::default()
    };
    for c in [&object("TA1", "ben"), &delete] {
        let r = s.save(c, "ben", None).await;
        assert!(matches!(r, Err(ConfigError::CheckedOut(_))));
    }
    assert!(s.check_in(&[inst("TA1")], "ben").await.is_err());
    assert!(s.undo_checkout(&[inst("TA1")], "ben", None).await.is_err());

    // A new template version reaches the object all the same.
    let saved = s.save(&tank(&["PV", "SP"]), "ben", None).await;
    assert!(saved.expect("template").iter().any(|x| x.name == "TA1"));
    assert!(!s.checkouts().await.expect("list")[0].changed);

    // Undo puts back what was saved since; the new attribute stays.
    s.save_with(&object("TA1", "second"), "anna", None, Need::CheckedOut)
        .await
        .expect("save");
    assert!(s.checkouts().await.expect("list")[0].changed);
    let saved = s.undo_checkout(&[inst("TA1")], "anna", None).await;
    assert_eq!(saved.expect("undo").len(), 1);
    assert_eq!(description(&s, "TA1").await, "first");
    assert!(s.checkouts().await.expect("list").is_empty());

    // Taking over: the first one can no longer save.
    s.check_out(&[inst("TA1")], "anna").await.expect("out");
    let from = s.override_checkout(&[inst("TA1")], "ben").await;
    assert_eq!(
        from.expect("over"),
        [("TA1".to_string(), "anna".to_string())]
    );
    let r = s
        .save_with(&object("TA1", "late"), "anna", None, Need::CheckedOut)
        .await;
    assert!(matches!(r, Err(ConfigError::CheckedOut(_))));
    s.save_with(&object("TA1", "ben"), "ben", None, Need::CheckedOut)
        .await
        .expect("save");
    s.check_in(&[inst("TA1")], "ben").await.expect("in");
    assert_eq!(description(&s, "TA1").await, "ben");

    // A deleted object is nobody's.
    s.check_out(&[inst("TA1")], "ben").await.expect("out");
    s.save(&delete, "ben", None).await.expect("delete");
    assert!(s.checkouts().await.expect("list").is_empty());
}
