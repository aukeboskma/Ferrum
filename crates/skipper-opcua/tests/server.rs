//! Against a real OPC UA server in this process.

mod common;

use common::{id, Options, TestServer, PASSWORD, USER};
use opcua::types::{DataValue, StatusCode, Variant};
use skipper_core::{BadReason, DataType, Quality, Sample, Value};
use skipper_driver::{DeviceError, Driver, LinkState, ScanGroup, TagDef, TagUpdate};
use skipper_opcua::browse::Browser;
use skipper_opcua::connect::discover;
use skipper_opcua::driver::UaAddress;
use skipper_opcua::{ConnectError, Identity, Security, UaConfig, UaDriver, UaLink};
use std::collections::HashMap;
use std::sync::{Arc, OnceLock};
use std::time::Duration;
use tokio::sync::broadcast::Receiver;

const ALL: Options = Options {
    trust_all: true,
    max_read: 0,
    port: 0,
};

fn identity() -> Arc<Identity> {
    static ONE: OnceLock<Arc<Identity>> = OnceLock::new();
    ONE.get_or_init(|| Arc::new(Identity::make().expect("identity")))
        .clone()
}

fn address(symbol: &str, data_type: DataType) -> UaAddress {
    UaAddress {
        node: id(symbol),
        data_type,
    }
}

fn config(link: UaLink, tags: &[(&str, &str, DataType)]) -> UaConfig {
    let mut c = UaConfig::new("PLC1", link);
    c.reconnect_min = Duration::from_millis(200);
    c.reconnect_max = Duration::from_millis(400);
    c.groups.push(ScanGroup {
        name: "fast".into(),
        interval: Duration::from_millis(50),
        tags: tags
            .iter()
            .map(|(n, a, t)| TagDef {
                name: n.to_string(),
                address: address(a, *t),
            })
            .collect(),
    });
    c
}

async fn secure(s: &TestServer) -> UaLink {
    let mut l = UaLink::new(s.addr.to_string());
    l.security = Security::Encrypt;
    l.identity = Some(identity());
    let offer = discover(&l).await.expect("discover");
    l.server_certificate = offer.certificate.map(|c| c.thumbprint);
    assert!(l.server_certificate.is_some());
    l
}

type Rx = Receiver<Arc<Vec<TagUpdate>>>;

/// Wait until every tag has what `ok` wants, by its last update.
async fn until(
    rx: &mut Rx,
    ok: impl Fn(&HashMap<String, Sample>) -> bool,
) -> HashMap<String, Sample> {
    let mut now = HashMap::new();
    let wait = async {
        loop {
            for u in rx.recv().await.expect("driver runs").iter() {
                now.insert(u.tag.to_string(), u.sample.clone());
            }
            if ok(&now) {
                break;
            }
        }
    };
    if tokio::time::timeout(Duration::from_secs(20), wait)
        .await
        .is_err()
    {
        panic!("not in time: {now:?}");
    }
    now
}

fn has(tag: &str, v: Value) -> impl Fn(&HashMap<String, Sample>) -> bool + '_ {
    move |m| {
        m.get(tag)
            .is_some_and(|s| s.quality.is_good() && s.value.as_ref() == Some(&v))
    }
}

async fn failed(link: UaLink) -> String {
    let d = UaDriver::spawn(config(link, &[]));
    let mut st = d.status();
    let wait = st.wait_for(|s| matches!(s.state, LinkState::Disconnected { .. }));
    let state = tokio::time::timeout(Duration::from_secs(20), wait).await;
    let state = state.expect("in time").expect("runs").state.clone();
    d.shutdown().await;
    match state {
        LinkState::Disconnected { error, .. } => error,
        _ => unreachable!(),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn reads_and_writes_encrypted_with_a_user() {
    let s = TestServer::start(ALL).await;
    let mut link = secure(&s).await;
    link.user = Some((USER.into(), PASSWORD.into()));
    let started =
        chrono::NaiveDate::from_ymd_opt(2026, 12, 24).and_then(|d| d.and_hms_opt(4, 30, 15));
    let started = started.expect("time");
    let tags = [
        ("Running", DataType::Bool, Value::Bool(true)),
        ("Speed", DataType::Real, Value::Real(1450.5)),
        ("Hours", DataType::Real, Value::Real(12.25)),
        ("Mode", DataType::Int, Value::Int(-3)),
        ("Status", DataType::Word, Value::Word(0xBEEF)),
        ("Count", DataType::DInt, Value::DInt(100_000)),
        ("Name", DataType::String(20), Value::String("Pump 1".into())),
        ("Delay", DataType::Time, Value::Time(2500)),
        ("Started", DataType::DateTime, Value::DateTime(started)),
    ];
    let symbols: Vec<String> = tags
        .iter()
        .map(|t| format!("'DB_Motor'.'{}'", t.0))
        .collect();
    let list: Vec<_> = tags
        .iter()
        .zip(&symbols)
        .map(|(t, s)| (t.0, s.as_str(), t.1))
        .collect();
    let d = UaDriver::spawn(config(link, &list));
    let mut rx = d.subscribe();
    let now = until(&mut rx, |m| {
        m.len() == tags.len() && m.values().all(|s| s.quality.is_good())
    })
    .await;
    for (n, _, v) in &tags {
        assert_eq!(now[*n].value.as_ref(), Some(v), "{n}");
    }

    // Written in the type of the server, and read back right away.
    let later = started + chrono::Duration::days(1);
    for (n, v) in [
        ("Speed", Value::Real(20.5)),
        ("Hours", Value::Real(0.1)),
        ("Mode", Value::Int(7)),
        ("Status", Value::Word(1)),
        ("Name", Value::String("Pump 2".into())),
        ("Started", Value::DateTime(later)),
    ] {
        d.write_tag(n, v.clone()).await.expect(n);
        until(&mut rx, has(n, v)).await;
    }
    // The server says no, and what it means.
    let e = d
        .write_tag("Running", Value::Bool(false))
        .await
        .expect_err("read only");
    assert!(
        matches!(&e, DeviceError::Refused(t) if t.contains("written") || t.contains("rights")),
        "{e}"
    );
    let e = d.write_tag("Nothing", Value::Bool(false)).await;
    assert_eq!(e, Err(DeviceError::UnknownTag("Nothing".into())));

    // Outside the scan groups, also a write to a node that was never read.
    let start = address("'DB_Motor'.'Start'", DataType::Bool);
    let w = d.write(vec![
        (start.clone(), Value::Bool(true)),
        (address("'No'", DataType::Int), Value::Int(1)),
    ]);
    let w = w.await;
    assert_eq!(w[0], Ok(()));
    assert!(w[1].is_err());
    let r = d
        .read(vec![
            address("'No'.'x'", DataType::Int),
            address("nonsense", DataType::Int),
            start,
        ])
        .await;
    assert!(
        matches!(&r[0], Err(DeviceError::Refused(t)) if t.contains("does not exist")),
        "{r:?}"
    );
    assert!(matches!(&r[1], Err(DeviceError::Refused(_))));
    assert_eq!(r[2], Ok(Value::Bool(true)));

    // A change in the PLC arrives.
    s.set("'DB_Motor'.'Count'", 5i32);
    until(&mut rx, has("Count", Value::DInt(5))).await;
    d.shutdown().await;
    until(&mut rx, |m| {
        m.get("Speed")
            .is_some_and(|s| s.quality == Quality::Bad(BadReason::OutOfService))
    })
    .await;
    s.kill().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn one_bad_tag_does_not_hurt_the_others() {
    let s = TestServer::start(ALL).await;
    let link = UaLink::new(s.addr.to_string());
    let d = UaDriver::spawn(config(
        link,
        &[
            ("Good", "'DB_Motor'.'Mode'", DataType::Int),
            ("Unknown", "'DB_Motor'.'Nope'", DataType::Int),
            ("Wrong", "'DB_Motor'.'Name'", DataType::Int),
            ("Nonsense", "ns=x;s=1", DataType::Int),
            ("Last", "'DB_Motor'.'Count'", DataType::DInt),
        ],
    ));
    let mut rx = d.subscribe();
    let m = until(&mut rx, |m| m.len() == 5).await;
    assert_eq!(m["Good"].value, Some(Value::Int(-3)));
    assert_eq!(m["Last"].value, Some(Value::DInt(100_000)));
    assert_eq!(m["Unknown"].quality, Quality::Bad(BadReason::DeviceFailure));
    assert_eq!(m["Wrong"].quality, Quality::Bad(BadReason::ConfigError));
    assert_eq!(m["Nonsense"].quality, Quality::Bad(BadReason::ConfigError));

    // The quality of the server comes along; the last value stays.
    let mut v = DataValue::new_now(Variant::Int16(4));
    v.status = Some(StatusCode::UncertainLastUsableValue);
    s.set_data("'DB_Motor'.'Mode'", v);
    let m = until(&mut rx, |m| m.contains_key("Good")).await;
    assert_eq!(
        (m["Good"].value.clone(), m["Good"].quality),
        (Some(Value::Int(4)), Quality::Uncertain)
    );
    let mut v = DataValue::new_now(Variant::Int16(0));
    v.status = Some(StatusCode::BadNoCommunication);
    s.set_data("'DB_Motor'.'Mode'", v);
    let m = until(&mut rx, |m| m.contains_key("Good")).await;
    assert_eq!(m["Good"].quality, Quality::Bad(BadReason::CommFailure));
    assert_eq!(m["Good"].value, Some(Value::Int(4)));
    d.shutdown().await;
    s.kill().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn keeps_to_the_limits_of_the_server() {
    let s = TestServer::start(Options {
        max_read: 40,
        ..ALL
    })
    .await;
    let names: Vec<(String, String)> = (0..250)
        .map(|i| (format!("V{i}"), format!("'DB_Many'.'V'[{i}]")))
        .collect();
    let tags: Vec<_> = names
        .iter()
        .map(|(n, a)| (n.as_str(), a.as_str(), DataType::DInt))
        .collect();
    let d = UaDriver::spawn(config(UaLink::new(s.addr.to_string()), &tags));
    let mut rx = d.subscribe();
    let m = until(&mut rx, |m| m.len() == 250).await;
    for i in 0..250 {
        assert_eq!(m[&format!("V{i}")].value, Some(Value::DInt(i)));
    }
    d.shutdown().await;
    s.kill().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn comes_back_after_the_plc_was_away() {
    let s = TestServer::start(ALL).await;
    let link = secure(&s).await;
    let d = UaDriver::spawn(config(
        link,
        &[("Mode", "'DB_Motor'.'Mode'", DataType::Int)],
    ));
    let mut rx = d.subscribe();
    until(&mut rx, has("Mode", Value::Int(-3))).await;
    let port = s.addr.port();
    let pki = s.kill().await;
    let m = until(&mut rx, |m| {
        m.get("Mode").is_some_and(|s| !s.quality.is_good())
    })
    .await;
    assert_eq!(m["Mode"].quality, Quality::Bad(BadReason::CommFailure));
    assert_eq!(m["Mode"].value, Some(Value::Int(-3)), "last value stays");
    assert_eq!(
        d.write_tag("Mode", Value::Int(1)).await.expect_err("away"),
        DeviceError::NotConnected
    );
    let s = TestServer::start_in(Options { port, ..ALL }, pki).await;
    s.set("'DB_Motor'.'Mode'", 9i16);
    until(&mut rx, has("Mode", Value::Int(9))).await;
    assert_eq!(d.status().borrow().connects, 2);
    d.shutdown().await;
    s.kill().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn says_why_it_cannot_connect() {
    let s = TestServer::start(ALL).await;
    let good = secure(&s).await;

    let mut l = good.clone();
    l.server_certificate = None;
    let e = failed(l).await;
    assert!(
        e.contains("not approved yet")
            && e.contains(good.server_certificate.as_deref().expect("x")),
        "{e}"
    );

    let mut l = good.clone();
    l.server_certificate = Some("00".repeat(32));
    assert!(failed(l).await.contains("another certificate"));

    let mut l = good.clone();
    l.user = Some((USER.into(), "wrong".into()));
    let e = failed(l).await;
    assert!(e.contains("password"), "{e}");

    let mut l = good.clone();
    (l.security, l.user) = (Security::None, Some((USER.into(), PASSWORD.into())));
    assert_eq!(failed(l).await, ConnectError::PasswordInClear.to_string());

    let mut l = good.clone();
    l.address = "127.0.0.1:1".into();
    let e = failed(l).await;
    assert!(e.to_lowercase().contains("connection refused"), "{e}");
    s.kill().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_server_that_does_not_know_skipper_yet() {
    let s = TestServer::start(Options {
        trust_all: false,
        ..ALL
    })
    .await;
    let link = secure(&s).await;
    let e = failed(link.clone()).await;
    assert_eq!(e, ConnectError::NotTrusted.to_string());
    // What an engineer does in TIA Portal.
    let trusted = s.pki.join("trusted");
    std::fs::create_dir_all(&trusted).expect("dir");
    let rejected = std::fs::read_dir(s.pki.join("rejected"))
        .expect("rejected")
        .next();
    let rejected = rejected.expect("one").expect("file");
    assert_eq!(
        std::fs::read(rejected.path()).expect("read"),
        identity().certificate
    );
    std::fs::rename(rejected.path(), trusted.join(rejected.file_name())).expect("move");
    let b = Browser::open(&link).await.expect("trusted now");
    b.close().await;
    s.kill().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn shows_what_a_server_has() {
    let s = TestServer::start(ALL).await;
    let link = secure(&s).await;
    let offer = discover(&link).await.expect("discover");
    assert_eq!(offer.server, "PLC_1 of the test");
    let old = offer
        .endpoints
        .iter()
        .find(|e| e.policy == "Basic128Rsa15")
        .expect("old");
    assert!(!old.usable);
    assert!(offer
        .endpoints
        .iter()
        .any(|e| e.usable && e.security == Security::Encrypt && e.user_name));

    let b = Browser::open(&link).await.expect("open");
    let top = b.children(None).await.expect("top").children;
    let plc = top.iter().find(|c| c.name == "PLC_1").expect("plc");
    assert!(!plc.variable);
    let l = b.children(Some(&plc.address)).await.expect("plc").children;
    let dbs = b
        .children(Some(&l[0].address))
        .await
        .expect("blocks")
        .children;
    let db = dbs.iter().find(|c| c.name == "DB_Motor").expect("db");
    let tags = b.children(Some(&db.address)).await.expect("tags").children;
    let get = |n: &str| {
        tags.iter()
            .find(|c| c.name == n)
            .unwrap_or_else(|| panic!("{n}"))
    };
    let speed = get("Speed");
    assert_eq!(speed.address, id("'DB_Motor'.'Speed'"));
    assert_eq!(
        (speed.data_type, speed.writable),
        (Some(DataType::Real), true)
    );
    assert_eq!(speed.value.as_deref(), Some("1450.5"));
    assert!(!get("Running").writable);
    assert_eq!(get("Started").data_type, Some(DataType::DateTime));
    let many = dbs.iter().find(|c| c.name == "DB_Many").expect("many");
    assert_eq!(
        b.children(Some(&many.address))
            .await
            .expect("many")
            .children
            .len(),
        250
    );
    assert!(b.children(Some("ns=3;s=nope")).await.is_err());
    b.close().await;
    s.kill().await;
}
