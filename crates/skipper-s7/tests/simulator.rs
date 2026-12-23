//! End-to-end tests against the `snap7-server` PLC simulator.

use skipper_core::{BadReason, Quality, Value};
use skipper_s7::{
    DriverConfig, LinkConfig, LinkState, S7Address, S7Driver, ScanGroup, TagDef, TagUpdate,
};
use snap7_server::{DataStore, S7Server, ServerConfig};
use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::broadcast;

async fn start_plc(addr: &str, store: DataStore) -> SocketAddr {
    let server = S7Server::bind(ServerConfig {
        bind_addr: addr.parse().expect("addr"),
        max_connections: 8,
    })
    .await
    .expect("bind");
    let addr = server.local_addr().expect("local addr");
    tokio::spawn(server.serve(store));
    addr
}

fn a(s: &str) -> S7Address {
    s.parse().expect("address")
}

fn config(addr: SocketAddr, tags: &[(&str, &str)]) -> DriverConfig {
    let mut cfg = DriverConfig::new("SIM", LinkConfig::new(addr, 0, 2));
    cfg.reconnect_min = Duration::from_millis(50);
    cfg.reconnect_max = Duration::from_millis(200);
    cfg.groups.push(ScanGroup {
        name: "fast".into(),
        interval: Duration::from_millis(50),
        tags: tags.iter().map(|(n, ad)| TagDef::new(*n, a(ad))).collect(),
    });
    cfg
}

/// Collect updates until `pred` holds for the latest sample per tag, or time out.
async fn wait_for(
    rx: &mut broadcast::Receiver<Arc<Vec<TagUpdate>>>,
    state: &mut HashMap<String, TagUpdate>,
    pred: impl Fn(&HashMap<String, TagUpdate>) -> bool,
) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while !pred(state) {
        let batch = tokio::time::timeout_at(deadline, rx.recv())
            .await
            .expect("timed out waiting for updates")
            .expect("recv");
        for u in batch.iter() {
            state.insert(u.tag.to_string(), u.clone());
        }
    }
}

fn val(state: &HashMap<String, TagUpdate>, tag: &str) -> Option<Value> {
    state.get(tag).and_then(|u| {
        u.sample
            .quality
            .is_good()
            .then(|| u.sample.value.clone())
            .flatten()
    })
}

#[tokio::test]
async fn polls_and_publishes_changes() {
    let store = DataStore::new();
    store.write_bytes(10, 0, &[0b0000_0101, 0x00, 0x04, 0xD2]); // bits, INT 1234 at 2
    store.write_bytes(10, 4, &21.5f32.to_be_bytes());
    store.write_bytes(10, 100, &[8, 4, b'T', b'A', b'N', b'K']);
    store.write_area(0x83, 0, 10, &[0x12, 0x34]); // MW10
    let addr = start_plc("127.0.0.1:0", store.clone()).await;

    let driver = S7Driver::spawn(config(
        addr,
        &[
            ("bit0", "DB10.DBX0.0"),
            ("bit1", "DB10.DBX0.1"),
            ("int", "DB10.DBW2:INT"),
            ("real", "DB10.DBD4:REAL"),
            ("name", "DB10.DBB100:STRING[8]"),
            ("mw", "MW10"),
        ],
    ));
    let mut rx = driver.subscribe();
    let mut st = HashMap::new();
    wait_for(&mut rx, &mut st, |s| {
        s.len() == 6 && s.values().all(|u| u.sample.quality.is_good())
    })
    .await;
    assert_eq!(val(&st, "bit0"), Some(Value::Bool(true)));
    assert_eq!(val(&st, "bit1"), Some(Value::Bool(false)));
    assert_eq!(val(&st, "int"), Some(Value::Int(1234)));
    assert_eq!(val(&st, "real"), Some(Value::Real(21.5)));
    assert_eq!(val(&st, "name"), Some(Value::String("TANK".into())));
    assert_eq!(val(&st, "mw"), Some(Value::Word(0x1234)));

    // The PLC changes a value: only that tag is published.
    store.write_bytes(10, 4, &22.0f32.to_be_bytes());
    let batch = tokio::time::timeout(Duration::from_secs(5), rx.recv())
        .await
        .expect("timeout")
        .expect("recv");
    assert_eq!(batch.len(), 1);
    assert_eq!(&*batch[0].tag, "real");
    assert_eq!(batch[0].sample.value, Some(Value::Real(22.0)));

    let status = driver.status().borrow().clone();
    assert!(matches!(status.state, LinkState::Connected { .. }));
    assert!(status.cycles > 0);
    driver.shutdown().await;
}

#[tokio::test]
async fn writes_reach_the_plc_and_are_read_back() {
    let store = DataStore::new();
    let addr = start_plc("127.0.0.1:0", store.clone()).await;
    let driver = S7Driver::spawn(config(
        addr,
        &[("sp", "DB20.DBD0:REAL"), ("cnt", "DB20.DBW4:INT")],
    ));
    let mut rx = driver.subscribe();
    let mut st = HashMap::new();
    wait_for(&mut rx, &mut st, |s| {
        s.len() == 2 && s.values().all(|u| u.sample.quality.is_good())
    })
    .await;

    assert_eq!(driver.write_tag("sp", Value::Real(65.5)).await, Ok(()));
    assert_eq!(store.read_bytes(20, 0, 4), 65.5f32.to_be_bytes().to_vec());
    wait_for(&mut rx, &mut st, |s| {
        val(s, "sp") == Some(Value::Real(65.5))
    })
    .await;

    let r = driver
        .write(vec![
            (a("DB20.DBW4:INT"), Value::Int(-7)),
            (a("DB21.DBB0:STRING[4]"), Value::String("ok".into())),
        ])
        .await;
    assert_eq!(r, vec![Ok(()), Ok(())]);
    assert_eq!(store.read_bytes(21, 0, 4), vec![4, 2, b'o', b'k']);

    // Type errors are caught before anything is sent.
    assert!(driver.write_tag("cnt", Value::Real(1.5)).await.is_err());
    assert!(driver.write_tag("nope", Value::Int(1)).await.is_err());

    let r = driver
        .read(vec![a("DB20.DBW4:INT"), a("DB21.DBB0:STRING[4]")])
        .await;
    assert_eq!(r, vec![Ok(Value::Int(-7)), Ok(Value::String("ok".into()))]);
    driver.shutdown().await;
}

#[tokio::test]
async fn reports_bad_quality_until_the_plc_comes_up() {
    // Reserve a port, release it, and start the PLC there later.
    let probe = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
    let addr = probe.local_addr().expect("addr");
    drop(probe);

    let driver = S7Driver::spawn(config(addr, &[("x", "DB1.DBW0")]));
    let mut rx = driver.subscribe();
    let mut st = HashMap::new();
    wait_for(&mut rx, &mut st, |s| {
        s.get("x").map(|u| u.sample.quality) == Some(Quality::Bad(BadReason::NotConnected))
    })
    .await;
    assert!(driver.write_tag("x", Value::Word(1)).await.is_err());

    let store = DataStore::new();
    store.write_bytes(1, 0, &[0, 42]);
    start_plc(&addr.to_string(), store).await;
    wait_for(&mut rx, &mut st, |s| val(s, "x") == Some(Value::Word(42))).await;
    driver.shutdown().await;
}

#[tokio::test]
async fn many_tags_are_batched_into_few_jobs() {
    let store = DataStore::new();
    for db in 1..=5u16 {
        for i in 0..200u32 {
            store.write_bytes(db, i * 2, &(i as u16).to_be_bytes());
        }
    }
    let addr = start_plc("127.0.0.1:0", store).await;
    let tags: Vec<(String, String)> = (1..=5u16)
        .flat_map(|db| {
            (0..200u32).map(move |i| (format!("DB{db}_{i}"), format!("DB{db}.DBW{}", i * 2)))
        })
        .collect();
    let refs: Vec<(&str, &str)> = tags
        .iter()
        .map(|(n, ad)| (n.as_str(), ad.as_str()))
        .collect();
    let driver = S7Driver::spawn(config(addr, &refs));
    let mut rx = driver.subscribe();
    let mut st = HashMap::new();
    wait_for(&mut rx, &mut st, |s| {
        s.len() == 1000 && s.values().all(|u| u.sample.quality.is_good())
    })
    .await;
    assert_eq!(val(&st, "DB3_123"), Some(Value::Word(123)));
    let status = driver.status().borrow().clone();
    // 1000 tags = 5 x 400 bytes; with a 960 byte PDU that is a handful of jobs per cycle, not 1000.
    assert!(status.jobs / status.cycles.max(1) <= 5, "{status:?}");
    driver.shutdown().await;
}

#[tokio::test]
async fn diagnostics_refresh_for_unchanged_values() {
    let memory = DataStore::new();
    memory.write_bytes(10, 0, &[0, 7]);
    let addr = start_plc("127.0.0.1:0", memory).await;
    let driver = S7Driver::spawn(config(addr, &[("P.SP", "DB10.DBW0:INT")]));
    let mut status = driver.status();
    tokio::time::timeout(Duration::from_secs(5), async {
        let mut first = None;
        loop {
            status.changed().await.expect("status");
            let s = status.borrow().clone();
            let Some(group) = s.scan_groups.first() else {
                continue;
            };
            if let Some(ts) = group.last_good {
                if let Some(before) = first {
                    if ts > before {
                        assert_eq!(group.requested_interval_ms, 50);
                        assert!(group.actual_interval_ms.is_some());
                        break;
                    }
                } else {
                    first = Some(ts);
                }
            }
        }
    })
    .await
    .expect("successful scans");
    driver.shutdown().await;
}
