//! Needs SKIPPER_TEST_PG; skipped otherwise.

use semver::Version;
use skipper_config::{Changes, ConfigStore, Kind};
use skipper_core::DataType;
use skipper_model::deploy::DeployStep;
use skipper_model::{Attribute, Device, DeviceKind, EquipmentLevel as L, Instance, Template};

async fn store(name: &str) -> Option<ConfigStore> {
    let base = std::env::var("SKIPPER_TEST_PG").ok()?;
    let schema = format!("c_{name}_{}", std::process::id());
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

fn pomp() -> Template {
    Template::new("Pomp", L::ControlModule)
        .param("db")
        .param("base")
        .attr(
            Attribute::new("Running", DataType::Bool)
                .io("DB{db}.DBX{base}.0")
                .historize(),
        )
        .attr(
            Attribute::new("Speed", DataType::Real)
                .io("DB{db}.DBD{base+2}")
                .writable(),
        )
}

fn plc() -> Device {
    Device {
        name: "PLC1".into(),
        kind: DeviceKind::S7 {
            address: "127.0.0.1".into(),
            rack: 0,
            slot: 2,
            pdu_size: None,
        },
        scan_groups: [("default".to_string(), 1000)].into(),
        enabled: true,
    }
}

fn v(s: &str) -> Version {
    Version::parse(s).expect("version")
}

#[tokio::test]
async fn versions_deploys_and_running_state() {
    let Some(s) = store("vdr").await else { return };
    let pumps: Vec<Instance> = (0..100)
        .map(|n| {
            Instance::new(format!("P{}", 100 + n), "Pomp")
                .on_device("PLC1")
                .param("db", 10)
                .param("base", n * 10)
        })
        .collect();
    let saved = s
        .save(
            &Changes {
                templates: vec![pomp()],
                instances: pumps,
                devices: vec![plc()],
                ..Default::default()
            },
            "auke",
            Some("eerste opzet"),
        )
        .await
        .expect("save");
    assert_eq!(saved.len(), 102);

    // First deploy: everything added.
    let p = s
        .deploy("node1", "auke", None, false)
        .await
        .expect("deploy");
    assert_eq!(
        p.steps
            .iter()
            .filter(|s| matches!(s, DeployStep::Add { .. }))
            .count(),
        100
    );

    // Saving the same thing again changes nothing.
    let again = s
        .save(
            &Changes {
                templates: vec![pomp()],
                ..Default::default()
            },
            "auke",
            None,
        )
        .await
        .expect("save");
    assert!(again.is_empty(), "{again:?}");

    // Adding an attribute to the template: template minor bump, and every instance minor bump.
    let t2 = pomp().attr(Attribute::new("Fault", DataType::Bool).io("DB{db}.DBX{base}.1"));
    let saved = s
        .save(
            &Changes {
                templates: vec![t2],
                ..Default::default()
            },
            "auke",
            Some("storingsbit"),
        )
        .await
        .expect("save");
    let tpl = saved
        .iter()
        .find(|x| x.kind == Kind::Template)
        .expect("template saved");
    assert_eq!(tpl.to, v("1.1.0"));
    assert_eq!(
        saved
            .iter()
            .filter(|x| x.kind == Kind::Instance && x.to == v("1.1.0"))
            .count(),
        100
    );

    // Moving one pump: patch.
    let moved = Instance::new("P100", "Pomp")
        .on_device("PLC1")
        .param("db", 11)
        .param("base", 0);
    let saved = s
        .save(
            &Changes {
                instances: vec![moved],
                ..Default::default()
            },
            "auke",
            None,
        )
        .await
        .expect("save");
    assert_eq!(saved[0].to, v("1.1.1"));
    assert!(saved[0].details.iter().any(|d| d.contains("DB11")));

    let plan = s
        .deploy("node1", "auke", None, true)
        .await
        .expect("dry run");
    assert!(plan.steps.iter().any(|st| matches!(st, DeployStep::Change { instance, to, .. } if instance == "P100" && *to == v("1.1.1"))));
    assert_eq!(
        s.deployed("node1").await.expect("deployed").instances[0].version,
        v("1.0.0"),
        "dry run must not deploy"
    );
    s.deploy("node1", "auke", Some("storingsbits"), false)
        .await
        .expect("deploy");
    assert_eq!(s.deployments("node1", 10).await.expect("list").len(), 2);

    // History of P100: 1.1.1, 1.1.0, 1.0.0.
    let h = s.history(Kind::Instance, "P100").await.expect("history");
    assert_eq!(
        h.iter().map(|x| x.version.to_string()).collect::<Vec<_>>(),
        vec!["1.1.1", "1.1.0", "1.0.0"]
    );

    // Runtime reports what runs.
    s.report_running(
        "node1",
        &[
            (Kind::Instance, "P100".into(), v("1.1.1")),
            (Kind::Instance, "P101".into(), v("1.1.0")),
        ],
    )
    .await
    .expect("report");
    let r = s.running("node1").await.expect("running");
    assert_eq!(r.len(), 2);
    assert_eq!(r[0].version, v("1.1.1"));

    // Delete: history keeps it.
    let saved = s
        .save(
            &Changes {
                delete_instances: vec!["P199".into()],
                ..Default::default()
            },
            "auke",
            None,
        )
        .await
        .expect("delete");
    assert!(saved[0].deleted);
    assert_eq!(s.configured().await.expect("model").instances.len(), 99);
    assert_eq!(
        s.history(Kind::Instance, "P199").await.expect("h")[0].version,
        v("2.0.0")
    );
}

#[tokio::test]
async fn invalid_changes_are_rejected() {
    let Some(s) = store("inv").await else { return };
    s.save(
        &Changes {
            templates: vec![pomp()],
            devices: vec![plc()],
            ..Default::default()
        },
        "auke",
        None,
    )
    .await
    .expect("save");
    let missing_param = Instance::new("P1", "Pomp").on_device("PLC1").param("db", 1);
    let err = s
        .save(
            &Changes {
                instances: vec![missing_param],
                ..Default::default()
            },
            "auke",
            None,
        )
        .await;
    assert!(err.is_err());
    assert!(s.configured().await.expect("model").instances.is_empty());
}

#[tokio::test]
async fn preview_reports_versions_without_saving() {
    let Some(s) = store("prev").await else { return };
    let base = Changes {
        templates: vec![pomp()],
        devices: vec![plc()],
        instances: vec![Instance::new("P1", "Pomp")
            .on_device("PLC1")
            .param("db", 1)
            .param("base", 0)],
        ..Default::default()
    };
    s.save(&base, "auke", None).await.expect("save");
    let changed = pomp().attr(Attribute::new("Current", DataType::Real).io("DB{db}.DBD{base+6}"));
    let p = s
        .preview(&Changes {
            templates: vec![changed],
            ..Default::default()
        })
        .await
        .expect("preview");
    let t = p
        .iter()
        .find(|x| x.kind == Kind::Template)
        .expect("template");
    assert_eq!(
        (t.from.clone(), t.to.clone()),
        (Some(v("1.0.0")), v("1.1.0"))
    );
    assert!(p
        .iter()
        .any(|x| x.kind == Kind::Instance && x.name == "P1" && x.to == v("1.1.0")));
    // Nothing written.
    let m = s.configured().await.expect("model");
    assert_eq!(m.templates[0].version, v("1.0.0"));
    assert_eq!(m.templates[0].attributes.len(), 2);
    assert_eq!(
        s.history(Kind::Template, "Pomp")
            .await
            .expect("history")
            .len(),
        1
    );
    // Invalid changes are reported, not saved.
    let bad = s
        .preview(&Changes {
            instances: vec![Instance::new("P2", "Pomp").param("db", 1)],
            ..Default::default()
        })
        .await;
    assert!(bad.is_err());
}

#[tokio::test]
async fn a_deleted_name_can_be_used_again() {
    let Some(s) = store("again").await else {
        return;
    };
    let all = Changes {
        templates: vec![pomp()],
        devices: vec![plc()],
        instances: vec![Instance::new("P1", "Pomp")
            .on_device("PLC1")
            .param("db", 1)
            .param("base", 0)],
        ..Default::default()
    };
    let none = Changes {
        delete_templates: vec!["Pomp".into()],
        delete_instances: vec!["P1".into()],
        delete_devices: vec!["PLC1".into()],
        ..Default::default()
    };
    for version in ["1.0.0", "3.0.0", "5.0.0"] {
        let preview = s.preview(&all).await.expect("preview");
        let saved = s.save(&all, "eng", None).await.expect("save");
        assert_eq!(preview.len(), saved.len());
        assert!(preview.iter().chain(&saved).all(|x| x.to == v(version)));
        let m = s.configured().await.expect("model");
        assert_eq!(m.templates[0].version, v(version));
        assert_eq!(m.instances[0].version, v(version));
        s.save(&none, "eng", None).await.expect("delete");
    }
}
