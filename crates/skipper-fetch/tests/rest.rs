//! Against a web service in this process.

use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Redirect, Response};
use axum::routing::get;
use axum::{Json, Router};
use serde_json::json;
use skipper_core::{BadReason, DataType, Quality, Value};
use skipper_driver::{DeviceError, Driver, LinkState, ScanGroup, TagDef, TagUpdate};
use skipper_fetch::{Client, Data, Fault, FetchConfig, FetchDriver};
use skipper_model::fetch::{FetchAddress, Request, RestAuth, RestSettings, Source, Tls};
use std::net::SocketAddr;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::broadcast::Receiver;

#[derive(Default)]
struct Site {
    asked: AtomicU32,
    mode: AtomicU32,
}

const KEY: &str = "k3y";

async fn stock(State(s): State<Arc<Site>>) -> Response {
    let n = s.asked.fetch_add(1, Ordering::SeqCst);
    match s.mode.load(Ordering::SeqCst) {
        1 => (StatusCode::INTERNAL_SERVER_ERROR, "database is away").into_response(),
        2 => StatusCode::UNAUTHORIZED.into_response(),
        _ => Json(json!({
            "asked": n,
            "tanks": [{ "name": "TA100100", "level": 41.5 }, { "name": "TA100200", "level": null }]
        }))
        .into_response(),
    }
}

async fn secret(h: HeaderMap) -> Response {
    let get = |n: &str| {
        h.get(n)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_string()
    };
    // "u:k3y"
    let basic = get("authorization") == "Basic dTprM3k=";
    if basic || get("authorization") == format!("Bearer {KEY}") || get("x-key") == KEY {
        return Json(json!([1, 2, 3])).into_response();
    }
    StatusCode::UNAUTHORIZED.into_response()
}

fn router(site: Arc<Site>) -> Router {
    Router::new()
        .route("/api/stock", get(stock))
        .route("/api/secret", get(secret))
        .route("/api/page", get(|| async { "<html>hello</html>" }))
        .route(
            "/api/away",
            get(|| async { Redirect::temporary("http://192.0.2.1/") }),
        )
        .route(
            "/api/large",
            get(|| async { format!("\"{}\"", "x".repeat(6_000_000)) }),
        )
        .route(
            "/api/slow",
            get(|| async {
                tokio::time::sleep(Duration::from_secs(20)).await;
                "1"
            }),
        )
        .with_state(site)
}

async fn serve(site: Arc<Site>) -> SocketAddr {
    let l = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let at = l.local_addr().expect("address");
    tokio::spawn(async move { axum::serve(l, router(site)).await });
    at
}

fn settings(address: String) -> RestSettings {
    let request = |n: &str| Request {
        name: n.into(),
        text: format!("/{n}"),
        ..Default::default()
    };
    RestSettings {
        address,
        timeout_ms: 500,
        requests: ["stock", "page", "slow"].map(request).into(),
        ..Default::default()
    }
}

#[tokio::test]
async fn answers_and_refusals() {
    let at = serve(Default::default()).await;
    let mut c = Client::new(&Source::Rest(settings(format!("http://{at}/api/"))));
    let Ok(Data::Json(j)) = c.fetch("stock").await else {
        panic!("no answer")
    };
    assert_eq!(j["tanks"][0]["level"], json!(41.5));
    for (path, fault, text) in [
        ("/page", Fault::Answer, "not JSON"),
        ("/none", Fault::Answer, "404"),
        ("/away", Fault::Answer, "another address: http://192.0.2.1/"),
        ("/large", Fault::Answer, "larger"),
        ("/slow", Fault::Timeout, "in time"),
        ("/secret", Fault::Login, "401"),
    ] {
        let e = c.fetch(path).await.expect_err(path);
        assert_eq!(e.fault, fault, "{path}: {e}");
        assert!(e.text.contains(text), "{path}: {e}");
    }
    let mut none = Client::new(&Source::Rest(settings("http://127.0.0.1:1".into())));
    let e = none.fetch("/").await.expect_err("nobody there");
    assert_eq!(e.fault, Fault::Unreachable, "{e}");
}

#[tokio::test]
async fn logins() {
    let at = serve(Default::default()).await;
    for (auth, user) in [
        (RestAuth::Basic, "u"),
        (RestAuth::Bearer, ""),
        (RestAuth::Header, "X-Key"),
    ] {
        let mut s = settings(format!("http://{at}/api"));
        (s.auth, s.user, s.password) = (auth, user.into(), KEY.into());
        let mut c = Client::new(&Source::Rest(s.clone()));
        assert!(c.fetch("/secret").await.is_ok(), "{auth:?}");
        s.password = "wrong".into();
        let mut c = Client::new(&Source::Rest(s));
        let e = c.fetch("/secret").await.expect_err("wrong key");
        assert_eq!(e.fault, Fault::Login, "{auth:?}");
    }
}

#[tokio::test]
async fn certificates() {
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    let own = rcgen::generate_simple_self_signed(vec!["localhost".into()]).expect("certificate");
    let (cert, key) = (own.cert.pem(), own.key_pair.serialize_pem());
    let tls = axum_server::tls_rustls::RustlsConfig::from_pem(cert.clone().into(), key.into());
    let tls = tls.await.expect("tls");
    let l = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
    l.set_nonblocking(true).expect("listener");
    let port = l.local_addr().expect("address").port();
    let app = router(Default::default()).into_make_service();
    tokio::spawn(async move { axum_server::from_tcp_rustls(l, tls).serve(app).await });

    let mut s = settings(format!("https://localhost:{port}/api"));
    let ask = |s: RestSettings| async move { Client::new(&Source::Rest(s)).fetch("stock").await };
    let e = ask(s.clone()).await.expect_err("unknown certificate");
    assert_eq!(e.fault, Fault::Tls, "{e}");
    s.ca_pem = "nonsense".into();
    let e = ask(s.clone()).await.expect_err("no certificate");
    assert_eq!(e.fault, Fault::Settings, "{e}");
    s.ca_pem = cert;
    ask(s.clone()).await.expect("trusted certificate");
    s.address = format!("https://127.0.0.1:{port}/api");
    let e = ask(s.clone()).await.expect_err("another name");
    assert_eq!(e.fault, Fault::Tls, "{e}");
    s.tls = Tls::Unchecked;
    ask(s).await.expect("not checked");
}

fn tag(name: &str, address: &str) -> TagDef<FetchAddress> {
    let ty = if address.ends_with("asked") {
        DataType::DInt
    } else {
        DataType::Real
    };
    TagDef::new(name, FetchAddress::new(address, Some(ty)).expect(address))
}

fn start(source: Result<Source, String>, tags: Vec<TagDef<FetchAddress>>) -> FetchDriver {
    let mut c = FetchConfig::new("LAB", source);
    c.retry = (Duration::from_millis(100), Duration::from_millis(200));
    c.retry_login = c.retry;
    c.groups = vec![ScanGroup {
        name: "default".into(),
        interval: Duration::from_secs(1),
        tags,
    }];
    FetchDriver::spawn(c)
}

async fn next(rx: &mut Receiver<Arc<Vec<TagUpdate>>>) -> Vec<(String, Option<Value>, Quality)> {
    let b = tokio::time::timeout(Duration::from_secs(5), rx.recv()).await;
    let b = b.expect("in time").expect("updates");
    let one = |u: &TagUpdate| (u.tag.to_string(), u.sample.value.clone(), u.sample.quality);
    b.iter().map(one).collect()
}

#[tokio::test]
async fn tags_follow_the_answers() {
    let site = Arc::new(Site::default());
    let at = serve(site.clone()).await;
    let source = Source::Rest(settings(format!("http://{at}/api")));
    let d = start(
        Ok(source),
        vec![
            tag("A", "rest:stock#asked"),
            tag("L", "rest:stock#tanks[name=TA100100].level"),
            tag("E", "rest:stock#tanks[name=TA100200].level"),
            tag("P", "rest:page#x"),
        ],
    );
    let mut rx = d.subscribe();
    let failure = Quality::Bad(BadReason::DeviceFailure);
    let first = next(&mut rx).await;
    assert_eq!(first[0], ("A".into(), Some(Value::DInt(0)), Quality::Good));
    assert_eq!(
        first[1],
        ("L".into(), Some(Value::Real(41.5)), Quality::Good)
    );
    assert_eq!(first[2], ("E".into(), None, failure));
    assert_eq!(first[3], ("P".into(), None, failure));
    // One request for three tags, and only what changed.
    let second = next(&mut rx).await;
    assert_eq!(second, [("A".into(), Some(Value::DInt(1)), Quality::Good)]);
    assert!(matches!(
        d.status().borrow().state,
        LinkState::Connected { .. }
    ));

    // Refused: bad, with the last value, and the reason on the diagnostics page.
    site.mode.store(1, Ordering::SeqCst);
    let third = next(&mut rx).await;
    assert_eq!(third[1], ("L".into(), Some(Value::Real(41.5)), failure));
    tokio::time::sleep(Duration::from_millis(50)).await;
    let state = d.status().borrow().state.clone();
    assert!(matches!(state, LinkState::Disconnected { .. }), "{state:?}");
    let shown = format!("{state:?}");
    assert!(
        shown.contains("not JSON") || shown.contains("database is away"),
        "{shown}"
    );
    site.mode.store(2, Ordering::SeqCst);
    let fourth = next(&mut rx).await;
    assert_eq!(fourth[0].2, Quality::Bad(BadReason::NotConnected));
    assert_eq!(fourth.len(), 4);
    let read = vec![tag("A", "rest:stock#asked").address];
    assert_eq!(d.read(read.clone()).await, [Err(DeviceError::NotConnected)]);
    site.mode.store(0, Ordering::SeqCst);
    let fifth = next(&mut rx).await;
    assert_eq!(
        (fifth[1].1.clone(), fifth[1].2),
        (Some(Value::Real(41.5)), Quality::Good)
    );
    assert_eq!(d.status().borrow().connects, 2);

    assert!(matches!(
        d.read(read.clone()).await[..],
        [Ok(Value::DInt(_))]
    ));
    let r = d.write(vec![(read[0].clone(), Value::DInt(1))]).await;
    assert!(matches!(r[..], [Err(DeviceError::Refused(_))]));
}

#[tokio::test]
async fn it_stops_during_a_slow_request() {
    let at = serve(Default::default()).await;
    let mut s = settings(format!("http://{at}/api"));
    s.timeout_ms = 15_000;
    let d = start(Ok(Source::Rest(s)), vec![tag("S", "rest:slow")]);
    let mut status = d.status();
    tokio::time::sleep(Duration::from_millis(200)).await;
    d.shutdown().await;
    let stopped = status.wait_for(|s| s.state == LinkState::Stopped);
    let stopped = tokio::time::timeout(Duration::from_secs(1), stopped).await;
    assert!(stopped.is_ok());
}

#[tokio::test]
async fn a_password_that_cannot_be_read_is_shown() {
    let d = start(Err("password: no key".into()), vec![tag("S", "rest:slow")]);
    let mut status = d.status();
    let wrong = status.wait_for(|s| {
        matches!(&s.state, LinkState::Disconnected { error, .. } if error == "password: no key")
    });
    let wrong = tokio::time::timeout(Duration::from_secs(2), wrong).await;
    assert!(wrong.is_ok());
}
