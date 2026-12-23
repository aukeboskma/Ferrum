//! The central I/O list. Needs SKIPPER_TEST_PG; skipped otherwise.

use skipper_config::io::{IoChanges, Rename};
use skipper_config::{Changes, ConfigError, ConfigStore};
use skipper_core::DataType;
use skipper_model::{
    Attribute, AttributeOverride, Device, DeviceKind, EquipmentLevel as L, Instance, IoPoint,
    Template,
};

async fn store(name: &str) -> Option<ConfigStore> {
    let base = std::env::var("SKIPPER_TEST_PG").ok()?;
    let schema = format!("io_{name}_{}", std::process::id());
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

fn plc(name: &str) -> Device {
    Device {
        name: name.into(),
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

fn point(name: &str, device: &str, address: &str) -> IoPoint {
    IoPoint {
        name: name.into(),
        device: device.into(),
        address: address.into(),
        data_type: DataType::Bool,
        description: format!("signal {name}"),
    }
}

fn io(io: IoChanges) -> Changes {
    Changes {
        io,
        ..Default::default()
    }
}

/// Two valves; `Open` is linked by a pattern on the template.
fn plant() -> Changes {
    Changes {
        templates: vec![Template::new("Valve", L::ControlModule)
            .attr(Attribute::new("Open", DataType::Bool).io("@{name}.Open"))],
        instances: vec![Instance::new("YV1", "Valve"), Instance::new("YV2", "Valve")],
        devices: vec![plc("PLC1"), plc("PLC2")],
        io: IoChanges {
            upsert: vec![
                point("YV1.Open", "PLC1", "db1.dbx0.0"),
                point("Spare_1", "PLC1", "I1.0"),
            ],
            ..Default::default()
        },
        ..Default::default()
    }
}

async fn address(s: &ConfigStore, object: &str) -> Option<String> {
    let m = s.configured().await.expect("configured");
    let i = m.instances.iter().find(|i| i.name == object)?;
    let l = i.io_links.get("Open")?;
    Some(format!("{} {} {}", l.tag, l.device, l.address))
}

fn message(e: ConfigError) -> String {
    match e {
        ConfigError::Invalid(l) => l
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join("; "),
        other => panic!("{other}"),
    }
}

#[tokio::test]
async fn links_follow_the_list() {
    let Some(s) = store("follow").await else {
        return;
    };
    let saved = s.save(&plant(), "eng", None).await.expect("save");
    let yv2 = saved.iter().find(|x| x.name == "YV2").expect("YV2");
    assert!(
        yv2.details
            .iter()
            .any(|d| d.contains("`YV2.Open` is not in the I/O list")),
        "{yv2:?}"
    );
    assert_eq!(
        address(&s, "YV1").await.as_deref(),
        Some("YV1.Open PLC1 DB1.DBX0.0:BOOL")
    );
    assert_eq!(address(&s, "YV2").await, None);

    // The missing tag arrives, and the other one moves to another PLC: both objects get
    // a new version, and only through the deployment does that go live.
    s.deploy("n", "eng", None, false).await.expect("deploy");
    let (saved, list) = s
        .save_with_io(
            &io(IoChanges {
                upsert: vec![
                    point("YV1.Open", "PLC2", "DB9.DBX0.0"),
                    point("YV2.Open", "PLC1", "DB1.DBX0.1"),
                    // Unchanged: not reported.
                    point("Spare_1", "PLC1", "I1.0"),
                ],
                ..Default::default()
            }),
            "eng",
            None,
            false,
        )
        .await
        .expect("save");
    assert_eq!(saved.len(), 2, "{saved:?}");
    assert!(saved.iter().all(|s| s.to.to_string() == "1.0.1"));
    assert_eq!(list.len(), 2);
    assert_eq!(
        address(&s, "YV1").await.as_deref(),
        Some("YV1.Open PLC2 DB9.DBX0.0:BOOL")
    );
    let live = s.deployed("n").await.expect("deployed");
    assert_eq!(live.instances[0].io_links["Open"].device, "PLC1");
    let plan = s.deploy("n", "eng", None, false).await.expect("deploy");
    assert_eq!(plan.steps.len(), 2);

    // Saving anything else leaves the links alone, whatever the client sends for them.
    let mut i = s.configured().await.expect("configured").instances[0].clone();
    i.io_links.clear();
    let saved = s
        .save(
            &Changes {
                instances: vec![i],
                ..Default::default()
            },
            "eng",
            None,
        )
        .await
        .expect("save");
    assert!(saved.is_empty(), "{saved:?}");
}

#[tokio::test]
async fn rename_and_delete() {
    let Some(s) = store("rename").await else {
        return;
    };
    s.save(&plant(), "eng", None).await.expect("save");

    let e = s
        .save(
            &io(IoChanges {
                delete: vec!["YV1.Open".into(), "Spare_1".into()],
                ..Default::default()
            }),
            "eng",
            None,
        )
        .await
        .expect_err("in use");
    assert!(message(e).contains("used by YV1.Open"));
    assert_eq!(s.io_points().await.expect("list").len(), 2, "nothing saved");

    s.save(
        &io(IoChanges {
            rename: vec![Rename {
                from: "YV1.Open".into(),
                to: "Valve 1 open".into(),
            }],
            delete: vec!["Spare_1".into()],
            ..Default::default()
        }),
        "eng",
        None,
    )
    .await
    .expect("rename");
    assert_eq!(
        address(&s, "YV1").await.as_deref(),
        Some("Valve 1 open PLC1 DB1.DBX0.0:BOOL")
    );
    let names: Vec<String> = s
        .io_points()
        .await
        .expect("list")
        .into_iter()
        .map(|p| p.name)
        .collect();
    assert_eq!(names, ["Valve 1 open"]);

    // Disconnecting the attribute and deleting its tag in one go is fine.
    let mut i = s.configured().await.expect("configured").instances[0].clone();
    i.overrides.insert(
        "Open".into(),
        AttributeOverride {
            io: Some(String::new()),
            ..Default::default()
        },
    );
    s.save(
        &Changes {
            instances: vec![i],
            io: IoChanges {
                delete: vec!["Valve 1 open".into()],
                ..Default::default()
            },
            ..Default::default()
        },
        "eng",
        None,
    )
    .await
    .expect("disconnect and delete");
    assert_eq!(address(&s, "YV1").await, None);
}

#[tokio::test]
async fn refuses_bad_input() {
    let Some(s) = store("bad").await else { return };
    s.save(&plant(), "eng", None).await.expect("save");
    let upsert = |p: Vec<IoPoint>| {
        io(IoChanges {
            upsert: p,
            ..Default::default()
        })
    };
    for (changes, text) in [
        (upsert(vec![point("X", "PLC1", "DB1.DBW0")]), "does not fit"),
        (
            upsert(vec![point("X", "PLC1", "M0.0"), point("X", "PLC1", "M0.1")]),
            "occurs twice",
        ),
        // Linked, so the runtime would need this PLC.
        (
            upsert(vec![point("YV1.Open", "PLC9", "M0.0")]),
            "PLC `PLC9` does not exist",
        ),
        (
            io(IoChanges {
                rename: vec![Rename {
                    from: "Spare_1".into(),
                    to: "YV1.Open".into(),
                }],
                ..Default::default()
            }),
            "already exists",
        ),
        (
            Changes {
                delete_devices: vec!["PLC1".into()],
                ..Default::default()
            },
            "PLC `PLC1` does not exist",
        ),
    ] {
        let m = message(s.preview(&changes).await.expect_err(text));
        assert!(m.contains(text), "{m}");
    }
}

#[tokio::test]
async fn search() {
    let Some(s) = store("search").await else {
        return;
    };
    s.save(&plant(), "eng", None).await.expect("save");
    let names = |l: Vec<IoPoint>| l.into_iter().map(|p| p.name).collect::<Vec<_>>();
    assert_eq!(
        names(s.io_search("yv1 signal", 10).await.expect("search")),
        ["YV1.Open"]
    );
    assert_eq!(
        names(s.io_search("e_1", 10).await.expect("search")),
        ["Spare_1"]
    );
    assert!(s.io_search("_v", 10).await.expect("search").is_empty());
    assert_eq!(s.io_search("", 1).await.expect("search").len(), 1);
}
