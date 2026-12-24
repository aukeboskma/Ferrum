//! Deploying and undeploying selected objects. Needs SKIPPER_TEST_PG; skipped otherwise.

use skipper_config::{Changes, ConfigStore, Kind};
use skipper_model::partial::{Op, Refused, Selection};
use skipper_model::{Attribute, Device, DeviceKind, EquipmentLevel, Instance, Template};

async fn store(name: &str) -> Option<ConfigStore> {
    let base = std::env::var("SKIPPER_TEST_PG").ok()?;
    let schema = format!("p_{name}_{}", std::process::id());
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

fn plc(name: &str, address: &str) -> Device {
    Device {
        name: name.into(),
        kind: DeviceKind::S7 {
            address: address.into(),
            rack: 0,
            slot: 2,
            pdu_size: None,
        },
        scan_groups: Default::default(),
        enabled: true,
    }
}

fn pump() -> Template {
    Template::new("Pump", EquipmentLevel::ControlModule)
        .param("db")
        .attr(Attribute::new("Running", skipper_core::DataType::Bool).io("DB{db}.DBX0.0"))
}

fn object(name: &str, device: &str, db: u32) -> Instance {
    Instance::new(name, "Pump")
        .on_device(device)
        .param("db", db)
}

fn select(op: Op, instances: &[&str], devices: &[&str]) -> Selection {
    let list = |l: &[&str]| l.iter().map(|n| n.to_string()).collect();
    Selection {
        op,
        instances: list(instances),
        templates: Vec::new(),
        devices: list(devices),
        below: true,
    }
}

async fn save(s: &ConfigStore, changes: Changes) {
    s.save(&changes, "eng", None).await.expect("save");
}

async fn running(s: &ConfigStore, node: &str) -> Vec<String> {
    let m = s.deployed(node).await.expect("deployed");
    let mut l: Vec<String> = (m.instances.iter())
        .map(|i| format!("{} {}", i.name, i.version))
        .collect();
    l.extend(m.devices.iter().map(|d| d.name.clone()));
    l
}

#[tokio::test]
async fn a_selection_goes_to_all_nodes_and_leaves_the_rest() {
    let Some(s) = store("nodes").await else {
        return;
    };
    for n in ["plc-1", "plc-2"] {
        s.register_node(n).await.expect("register");
    }
    save(
        &s,
        Changes {
            templates: vec![pump()],
            instances: vec![object("P101", "PLC1", 1), object("P102", "PLC1", 2)],
            devices: vec![plc("PLC1", "192.0.2.1")],
            ..Default::default()
        },
    )
    .await;
    s.deploy("plc-1", "eng", None, false).await.expect("deploy");

    // Both change, and there is a new one on a new PLC that belongs to the other node.
    save(
        &s,
        Changes {
            instances: vec![
                object("P101", "PLC1", 11),
                object("P102", "PLC1", 12),
                object("P201", "PLC2", 1),
            ],
            devices: vec![plc("PLC1", "192.0.2.9"), plc("PLC2", "192.0.2.2")],
            ..Default::default()
        },
    )
    .await;
    let to = [("PLC2".to_string(), "plc-2".to_string())].into();
    s.assign(&to).await.expect("assign").expect("accepted");

    // Looking changes nothing.
    let sel = select(Op::Deploy, &["P101", "P201"], &[]);
    let before = s.latest_deployment("plc-1").await.expect("latest");
    let look = s
        .deploy_selected("plc-1", &sel, "eng", None, None, false)
        .await
        .expect("look")
        .expect("accepted");
    assert_eq!(look.plan.steps.len(), 2);
    assert_eq!(look.nodes, ["plc-1", "plc-2"]);
    assert_eq!(s.latest_deployment("plc-1").await.expect("latest"), before);

    let agreed = serde_json::to_value(&look).expect("json");
    s.deploy_selected("plc-1", &sel, "eng", Some("two"), Some(&agreed), true)
        .await
        .expect("deploy")
        .expect("accepted");
    for n in ["plc-1", "plc-2"] {
        assert_eq!(
            running(&s, n).await,
            ["P101 1.0.1", "P102 1.0.0", "P201 1.0.0", "PLC1", "PLC2"]
        );
        let p = s.deployed_placement(n).await.expect("placement");
        let p = p.expect("deployed");
        assert_eq!((p.owner("PLC1"), p.owner("PLC2")), ("plc-1", "plc-2"));
    }
    // The changed address of the PLC waits: it was not selected.
    let live = s.deployed("plc-1").await.expect("deployed");
    assert_eq!(live.devices[0], plc("PLC1", "192.0.2.1"));

    // The same plan twice: the second one is about something else by now.
    let again = s
        .deploy_selected("plc-1", &sel, "eng", None, Some(&agreed), true)
        .await
        .expect("again");
    assert_eq!(again, Err(Refused::Changed));

    // Nothing left to do: no new deployment.
    let latest = s.latest_deployment("plc-1").await.expect("latest");
    let nothing = s
        .deploy_selected("plc-1", &sel, "eng", None, None, true)
        .await
        .expect("nothing")
        .expect("accepted");
    assert!(nothing.plan.is_empty() && nothing.taken.is_empty());
    assert_eq!(s.latest_deployment("plc-1").await.expect("latest"), latest);

    // A full deploy brings the rest.
    s.deploy("plc-2", "eng", None, false).await.expect("deploy");
    let m = s.deployed("plc-1").await.expect("deployed");
    assert_eq!(m, s.configured().await.expect("configured"));
}

#[tokio::test]
async fn undeploy_and_deploy_again() {
    let Some(s) = store("undeploy").await else {
        return;
    };
    save(
        &s,
        Changes {
            templates: vec![pump()],
            instances: vec![object("P101", "PLC1", 1), object("P102", "PLC1", 2)],
            devices: vec![plc("PLC1", "192.0.2.1")],
            ..Default::default()
        },
    )
    .await;
    s.deploy("n", "eng", None, false).await.expect("deploy");
    // Deleted, and still running: that can only be undeployed.
    save(
        &s,
        Changes {
            delete_instances: vec!["P102".into()],
            ..Default::default()
        },
    )
    .await;
    let go = async |sel: Selection| {
        s.deploy_selected("n", &sel, "eng", None, None, true)
            .await
            .expect("deploy")
    };
    assert_eq!(
        go(select(Op::Deploy, &["P102"], &[])).await,
        Err(Refused::Unknown {
            names: vec!["P102".into()]
        })
    );
    assert_eq!(
        go(select(Op::Undeploy, &["P102"], &["PLC1"])).await,
        Err(Refused::DeviceInUse {
            device: "PLC1".into(),
            names: vec!["P101".into()]
        })
    );
    go(select(Op::Undeploy, &["P102"], &[])).await.expect("ok");
    assert_eq!(running(&s, "n").await, ["P101 1.0.0", "PLC1"]);
    go(select(Op::Undeploy, &["P101"], &["PLC1"]))
        .await
        .expect("ok");
    assert!(running(&s, "n").await.is_empty());
    // Still in the configuration, with its history; the PLC comes back along with it.
    let h = s.history(Kind::Instance, "P101").await.expect("history");
    assert_eq!(h.len(), 1);
    go(select(Op::Deploy, &["P101"], &[])).await.expect("ok");
    assert_eq!(running(&s, "n").await, ["P101 1.0.0", "PLC1"]);
}
