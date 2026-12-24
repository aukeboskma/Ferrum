//! The driver against a device in the same process ([`common`]).

mod common;

use common::{oid, Agent, V};
use skipper_core::{Quality, Value};
use skipper_driver::{DeviceError, Driver, LinkState};
use skipper_snmp::driver::{ScanGroup, TagDef};
use skipper_snmp::settings::Version;
use skipper_snmp::value::Raw;
use skipper_snmp::{DriverConfig, Health, Session, SnmpDriver, SnmpError, SnmpSettings};
use std::collections::HashMap;
use std::time::Duration;
use tokio::sync::watch;
use tokio::time::timeout;

fn settings(a: &Agent) -> SnmpSettings {
    let mut s = SnmpSettings::new(a.addr.to_string());
    s.community = "secret".into();
    s.timeout_ms = 150;
    s.health_s = 2;
    s
}

async fn agent() -> Agent {
    Agent::start("127.0.0.1:0", "secret").await
}

async fn until(h: &mut watch::Receiver<Health>, f: impl Fn(&Health) -> bool) -> Health {
    let r = timeout(Duration::from_secs(12), h.wait_for(|h| f(h))).await;
    let h = r.expect("in time").expect("running");
    h.clone()
}

fn kinds(h: &Health) -> Vec<(&str, &str)> {
    h.problems
        .iter()
        .map(|p| (p.kind, p.what.as_str()))
        .collect()
}

#[tokio::test]
async fn reading_in_both_versions() {
    let a = agent().await;
    a.switch("sw1", 24);
    for version in [Version::V1, Version::V2c] {
        let mut set = settings(&a);
        set.version = version;
        let mut s = Session::connect(&set).await.expect("connect");
        // More than fits in one question, with some that are not there.
        let mut ask: Vec<Vec<u64>> = (1..=24)
            .map(|i| oid(&format!("ifOperStatus.{i}")))
            .collect();
        ask.insert(3, oid("ifOperStatus.99"));
        ask.push(oid("upsBatteryStatus.0"));
        let r = s.get(&ask).await.expect("get");
        assert_eq!(r.len(), 26);
        assert_eq!((&r[0], &r[1]), (&Raw::Int(1), &Raw::Int(2)));
        assert_eq!((&r[3], &r[25]), (&Raw::Missing, &Raw::Missing));
        assert_eq!(r[4], Raw::Int(2), "port 4");
        let names = s
            .walk(&oid("1.3.6.1.2.1.31.1.1.1.1"), 100)
            .await
            .expect("walk");
        assert_eq!(names.len(), 25, "only this column");
        let few = s
            .walk(&oid("1.3.6.1.2.1.31.1.1.1.1"), 5)
            .await
            .expect("walk");
        assert_eq!(few.len(), 5);
    }
}

#[tokio::test]
async fn a_lost_message_is_asked_again() {
    let a = agent().await;
    a.ups("ups1");
    let mut s = Session::connect(&settings(&a)).await.expect("connect");
    a.lose(2);
    let r = s.get(&[oid("upsOutputSource.0")]).await;
    assert_eq!(r, Ok(vec![Raw::Int(3)]));
    a.silent(true);
    let r = s.get(&[oid("upsOutputSource.0")]).await;
    assert_eq!(r, Err(SnmpError::Silent));
    let mut wrong = settings(&a);
    wrong.community = "public".into();
    a.silent(false);
    let mut s = Session::connect(&wrong).await.expect("connect");
    assert_eq!(s.get(&[oid("sysName.0")]).await, Err(SnmpError::Silent));
}

#[tokio::test]
async fn state_of_a_switch() {
    let a = agent().await;
    a.switch("sw1", 8);
    a.set("ifAlias.3", V::Text("PLC1"));
    let mut set = settings(&a);
    set.ports = "3, p5, 77".into();
    // No tags at all.
    let d = SnmpDriver::spawn(DriverConfig::new("SW1", set));
    let mut h = d.health();
    let first = until(&mut h, |h| h.reachable).await;
    assert_eq!((first.role, first.name.as_str()), ("switch", "sw1"));
    assert_eq!(first.ports.len(), 8, "only what has a plug");
    assert_eq!(first.unknown_ports, ["77"]);
    assert!(first.problems.is_empty(), "{:?}", first.problems);
    assert!(first.ports[2].watched && first.ports[4].watched && !first.ports[0].watched);

    let second = until(&mut h, |h| {
        h.ports.first().is_some_and(|p| p.in_mbit.is_some())
    })
    .await;
    let speed = second.ports[2].in_mbit.unwrap_or(0.0);
    assert!(
        (speed - 6.0).abs() < 0.6,
        "750 kB/s is 6 Mbit/s, not {speed}"
    );

    // A port that is watched, and one that is not.
    a.set("ifOperStatus.3", V::Int(2));
    a.set("ifOperStatus.1", V::Int(2));
    let down = until(&mut h, |h| !h.problems.is_empty()).await;
    assert_eq!(kinds(&down), [("port_down", "P3")]);
    assert_eq!(down.problems[0].text, "PLC1");

    a.silent(true);
    let gone = until(&mut h, |h| !h.reachable).await;
    assert_eq!(kinds(&gone), [("net_silent", "")]);
    assert_eq!(gone.ports.len(), 8, "what was known stays");
    a.silent(false);
    a.restart();
    let back = until(&mut h, |h| h.reachable).await;
    assert_eq!(
        (back.restarts, kinds(&back)),
        (1, vec![("port_down", "P3")])
    );
    d.shutdown().await;
}

#[tokio::test]
async fn state_of_a_ups() {
    let a = agent().await;
    a.ups("ups1");
    let d = SnmpDriver::spawn(DriverConfig::new("UPS1", settings(&a)));
    let mut h = d.health();
    let ok = until(&mut h, |h| h.reachable).await;
    assert_eq!(ok.role, "ups");
    assert!(ok.ports.is_empty() && ok.problems.is_empty());
    let ups = ok.ups.expect("ups");
    assert_eq!((ups.source, ups.battery), ("normal", "normal"));
    assert_eq!((ups.charge_pct, ups.load_pct), (Some(100.0), Some(34.0)));

    a.mains(false);
    let on = until(&mut h, |h| !h.problems.is_empty()).await;
    assert_eq!(kinds(&on), [("on_battery", "")]);
    assert_eq!(on.problems[0].text, "87 %, 39 min");
    a.set("upsEstimatedChargeRemaining.0", V::Int(12));
    a.set("upsAlarmDescr.1", V::Oid("1.3.6.1.2.1.33.1.6.3.2"));
    a.set("upsAlarmDescr.2", V::Oid("1.3.6.1.2.1.33.1.6.3.8"));
    let low = until(&mut h, |h| h.problems.len() > 1).await;
    assert_eq!(
        kinds(&low),
        [
            ("on_battery", ""),
            ("battery_low", ""),
            ("ups_fault", "overload")
        ]
    );
    a.mains(true);
    a.remove("upsAlarmDescr.1");
    a.remove("upsAlarmDescr.2");
    until(&mut h, |h| h.problems.is_empty()).await;

    // One without the standard table says so.
    let b = agent().await;
    b.set("sysName.0", V::Text("other"));
    let mut set = settings(&b);
    set.role = skipper_snmp::settings::Role::Ups;
    let d = SnmpDriver::spawn(DriverConfig::new("UPS2", set));
    let h = until(&mut d.health(), |h| h.reachable).await;
    assert!(h.no_ups_data && h.ups.is_none());
}

#[tokio::test]
async fn tags() {
    let a = agent().await;
    a.switch("sw1", 4);
    let mut c = DriverConfig::new("SW1", settings(&a));
    let tag = |n: &str, t: &str| TagDef::new(n, t.parse().expect("address"));
    c.groups = vec![ScanGroup {
        name: "default".into(),
        interval: Duration::from_secs(1),
        tags: vec![
            tag("P1.Up", "snmp:ifOperStatus.1:BOOL"),
            tag("P2.Up", "snmp:ifOperStatus.2(=1)"),
            tag("Name", "snmp:1.3.6.1.2.1.1.5.0:STRING[20]"),
            tag("P1.In", "snmp:ifHCInOctets.1(rate*8)"),
            tag("None", "snmp:upsOutputSource.0:INT"),
        ],
    }];
    let d = SnmpDriver::spawn(c);
    let mut rx = d.subscribe();
    let mut seen = HashMap::new();
    while seen.len() < 5 {
        let batch = timeout(Duration::from_secs(8), rx.recv()).await;
        for u in batch.expect("in time").expect("running").iter() {
            seen.insert(u.tag.to_string(), u.sample.clone());
        }
    }
    assert!(matches!(
        d.status().borrow().state,
        LinkState::Connected { .. }
    ));
    assert_eq!(seen["P1.Up"].value, Some(Value::Bool(true)));
    assert_eq!(seen["P2.Up"].value, Some(Value::Bool(false)));
    assert_eq!(seen["Name"].value, Some(Value::String("sw1".into())));
    assert!(matches!(seen["None"].quality, Quality::Bad(_)));
    let Some(Value::Real(bits)) = seen["P1.In"].value else {
        panic!("{:?}", seen["P1.In"])
    };
    assert!((bits - 2e6).abs() < 2e5, "{bits}");

    let r = d
        .read(vec!["snmp:sysName.0:STRING".parse().expect("address")])
        .await;
    assert_eq!(r, [Ok(Value::String("sw1".into()))]);
    let w = d.write_tag("P1.Up", Value::Bool(false)).await;
    assert!(matches!(w, Err(DeviceError::Refused(_))));

    a.silent(true);
    let mut bad = 0;
    while bad < 4 {
        let batch = timeout(Duration::from_secs(8), rx.recv()).await;
        let batch = batch.expect("in time").expect("running");
        bad += batch.iter().filter(|u| !u.sample.quality.is_good()).count();
    }
    d.shutdown().await;
}
