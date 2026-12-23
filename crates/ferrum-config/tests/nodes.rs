//! PLCs spread over nodes. Needs FERRUM_TEST_PG; skipped otherwise.

use ferrum_config::nodes::Refused;
use ferrum_config::{Changes, ConfigStore};
use ferrum_model::{Device, DeviceKind};
use std::time::Duration;

async fn store(name: &str) -> Option<ConfigStore> {
    let base = std::env::var("FERRUM_TEST_PG").ok()?;
    let schema = format!("n_{name}_{}", std::process::id());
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
        scan_groups: Default::default(),
        enabled: true,
    }
}

fn to(device: &str, node: &str) -> std::collections::BTreeMap<String, String> {
    [(device.to_string(), node.to_string())].into()
}

#[tokio::test]
async fn one_deployment_for_all_nodes() {
    let Some(s) = store("deploy").await else {
        return;
    };
    assert_eq!(s.placement().await.expect("placement"), None);
    for n in ["plc-1", "plc-2", "plc-1"] {
        s.register_node(n).await.expect("register");
    }
    let changes = Changes {
        devices: vec![plc("PLC1"), plc("PLC2")],
        ..Default::default()
    };
    s.save(&changes, "eng", None).await.expect("save");
    // A node that is not in the list gets everything, and only that node is deployed.
    s.deploy("test", "eng", None, false).await.expect("deploy");
    assert_eq!(s.deployed_placement("test").await.expect("placement"), None);
    assert_eq!(s.latest_deployment("plc-1").await.expect("latest"), None);

    s.deploy("plc-1", "eng", None, false).await.expect("deploy");
    let p = s
        .deployed_placement("plc-2")
        .await
        .expect("placement")
        .expect("deployed too");
    assert_eq!((p.owner("PLC1"), p.owner("PLC2")), ("plc-1", "plc-1"));
    assert_eq!(s.deployed("plc-2").await.expect("model").devices.len(), 2);

    // Nothing changed: no new deployment. An assignment is a change.
    let before = s.latest_deployment("plc-1").await.expect("latest");
    s.deploy("plc-2", "eng", None, false).await.expect("deploy");
    assert_eq!(s.latest_deployment("plc-1").await.expect("latest"), before);
    s.assign(&to("PLC2", "plc-2"))
        .await
        .expect("assign")
        .expect("accepted");
    s.deploy("plc-2", "eng", None, false).await.expect("deploy");
    assert!(s.latest_deployment("plc-1").await.expect("latest") > before);
    let p = s
        .deployed_placement("plc-1")
        .await
        .expect("placement")
        .expect("deployed too");
    assert_eq!((p.owner("PLC1"), p.owner("PLC2")), ("plc-1", "plc-2"));

    assert_eq!(
        s.assign(&to("PLC1", "nope")).await.expect("assign"),
        Err(Refused::UnknownNode {
            node: "nope".into()
        })
    );
    assert!(matches!(
        s.remove_node("plc-2").await.expect("remove"),
        Err(Refused::HasDevices { .. })
    ));
    assert!(matches!(
        s.remove_node("plc-1").await.expect("remove"),
        Err(Refused::DefaultNode { .. })
    ));
    s.assign(&to("PLC2", "plc-1"))
        .await
        .expect("assign")
        .expect("accepted");
    s.remove_node("plc-2")
        .await
        .expect("remove")
        .expect("accepted");
    assert_eq!(s.nodes().await.expect("nodes").len(), 1);
}

#[tokio::test]
async fn a_plc_is_never_read_by_two_nodes() {
    let Some(s) = store("claim").await else {
        return;
    };
    let ttl = Duration::from_millis(400);
    let both = ["PLC1".to_string(), "PLC2".to_string()];
    let claim = |node: &'static str, devices: &[String]| {
        let (s, devices) = (&s, devices.to_vec());
        async move {
            let blocked = s.claim_devices(node, &devices, ttl).await.expect("claim");
            blocked.into_iter().map(|c| c.device).collect::<Vec<_>>()
        }
    };
    assert!(claim("plc-1", &both).await.is_empty());
    assert_eq!(claim("plc-2", &both[1..]).await, ["PLC2"]);
    // plc-1 lets go of PLC2.
    assert!(claim("plc-1", &both[..1]).await.is_empty());
    assert!(claim("plc-2", &both[1..]).await.is_empty());
    assert_eq!(claim("plc-1", &both).await, ["PLC2"]);
    // A node that is gone keeps its PLCs until the time is over.
    tokio::time::sleep(ttl * 2).await;
    assert!(claim("plc-1", &both).await.is_empty());
}
