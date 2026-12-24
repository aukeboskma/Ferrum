//! Requests with values of tags, and tags with the result of a request that runs on command.

use axum::extract::Path;
use axum::routing::get;
use axum::{Json, Router};
use serde_json::json;
use skipper_core::{DataType, Sample, Value};
use skipper_driver::{Driver, LinkState, ScanGroup, TagDef};
use skipper_fetch::{Data, Fault, FetchConfig, FetchDriver, FetchError, Ran, Table};
use skipper_model::fetch::{FetchAddress, Request, RestSettings, Source, SqlSettings};
use skipper_model::procedure::Run;
use std::collections::HashMap;
use std::sync::{Arc, RwLock};
use std::time::Duration;

fn tag(name: &str, address: &str, ty: DataType) -> TagDef<FetchAddress> {
    TagDef::new(name, FetchAddress::new(address, Some(ty)).expect(address))
}

fn group(tags: Vec<TagDef<FetchAddress>>) -> Vec<ScanGroup<FetchAddress>> {
    vec![ScanGroup {
        name: "default".into(),
        interval: Duration::from_secs(1),
        tags,
    }]
}

/// Collect updates until `done` finds what it wants.
async fn until(d: &FetchDriver, done: impl Fn(&HashMap<String, Sample>) -> bool) {
    let mut rx = d.subscribe();
    let mut seen = HashMap::new();
    let wait = async {
        while !done(&seen) {
            for u in rx.recv().await.expect("updates").iter() {
                seen.insert(u.tag.to_string(), u.sample.clone());
            }
        }
    };
    let r = tokio::time::timeout(Duration::from_secs(8), wait).await;
    assert!(r.is_ok(), "{seen:?}");
}

#[tokio::test]
async fn each_object_asks_with_its_own_values() {
    let app = Router::new().route(
        "/{line}/{batch}",
        get(|Path((line, batch)): Path<(String, String)>| async move {
            Json(json!({ "text": format!("{line}={batch}") }))
        }),
    );
    let l = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let at = l.local_addr().expect("address");
    tokio::spawn(async move { axum::serve(l, app).await });

    let now = Arc::new(RwLock::new(HashMap::from([("PL1.Batch", "a/b c")])));
    let source = Source::Rest(RestSettings {
        address: format!("http://{at}"),
        timeout_ms: 1000,
        requests: vec![Request {
            name: "order".into(),
            text: "/{me}/{me.Batch}".into(),
            run: None,
        }],
        ..Default::default()
    });
    let mut c = FetchConfig::new("LAB", Ok(source));
    let values = now.clone();
    c.values = Arc::new(move |t| {
        let v = values.read().ok()?.get(t)?.to_string();
        Some(Sample::good(Value::String(v), chrono::Utc::now()))
    });
    let text = DataType::String(40);
    c.groups = group(vec![
        tag("PL1.Order", "rest:order@PL1#text", text),
        tag("PL2.Order", "rest:order@PL2#text", text),
    ]);
    let d = FetchDriver::spawn(c);
    let is = |s: &HashMap<String, Sample>, tag: &str, want: &str| {
        let v = s.get(tag).filter(|s| s.quality.is_good());
        v.and_then(|s| s.value.clone()) == Some(Value::String(want.into()))
    };
    until(&d, |s| {
        is(s, "PL1.Order", "PL1=a/b c") && s.get("PL2.Order").is_some_and(|s| !s.quality.is_good())
    })
    .await;
    // Another value: the next scan asks with it.
    now.write()
        .expect("lock")
        .extend([("PL1.Batch", "2"), ("PL2.Batch", "3")]);
    until(&d, |s| {
        is(s, "PL1.Order", "PL1=2") && is(s, "PL2.Order", "PL2=3")
    })
    .await;
    d.shutdown().await;
}

#[tokio::test]
async fn results_go_to_their_tags() {
    let source = Source::Sql(SqlSettings {
        address: "127.0.0.1:1".into(),
        requests: vec![Request {
            name: "report".into(),
            text: "EXEC report {me}".into(),
            run: Some(Run::default()),
        }],
        ..Default::default()
    });
    let mut c = FetchConfig::new("ERP", Ok(source));
    c.groups = group(vec![
        tag("PL1.Number", "sql:report@PL1#number", DataType::DInt),
        tag("PL2.Number", "sql:report@PL2#number", DataType::DInt),
        tag("PL1.Ok", "sql:report@PL1#ok()", DataType::Bool),
        tag("PL1.Error", "sql:report@PL1#error()", DataType::String(10)),
        tag("PL1.Time", "sql:report@PL1#time()", DataType::DateTime),
        tag("Any.Ok", "sql:report#ok()", DataType::Bool),
    ]);
    let d = FetchDriver::spawn(c);
    // Nothing to read, but it does look whether the database is there.
    let mut status = d.status();
    let away = |s: &skipper_driver::DriverStatus| matches!(s.state, LinkState::Disconnected { .. });
    let r = tokio::time::timeout(Duration::from_secs(5), status.wait_for(away)).await;
    r.expect("in time").expect("status");

    let ran = |object: &str, result| Ran {
        request: "report".into(),
        object: Some(object.into()),
        result,
    };
    let table = Table {
        columns: vec!["number".into()],
        rows: vec![vec![json!(42)]],
    };
    let good = |s: &HashMap<String, Sample>, tag: &str| {
        s.get(tag)
            .filter(|s| s.quality.is_good())
            .and_then(|s| s.value.clone())
    };
    let (a, b) = tokio::join!(
        until(&d, |s| {
            assert!(!s.contains_key("PL2.Number"), "of another object");
            good(s, "PL1.Number") == Some(Value::DInt(42))
                && good(s, "PL1.Ok") == Some(Value::Bool(true))
                && good(s, "PL1.Error") == Some(Value::String(String::new()))
                && good(s, "PL1.Time").is_some()
                && good(s, "Any.Ok") == Some(Value::Bool(true))
        }),
        d.ran(ran("PL1", Ok(Data::Table(table)))),
    );
    let _ = (a, b);
    let e = FetchError {
        fault: Fault::Answer,
        text: "no such batch".into(),
    };
    tokio::join!(
        until(&d, |s| {
            let kept = s
                .get("PL1.Number")
                .is_some_and(|s| !s.quality.is_good() && s.value == Some(Value::DInt(42)));
            kept && good(s, "PL1.Ok") == Some(Value::Bool(false))
                && good(s, "PL1.Error") == Some(Value::String("no such ba".into()))
        }),
        d.ran(ran("PL1", Err(e))),
    );
    d.shutdown().await;
}
