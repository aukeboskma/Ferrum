//! The receiving driver against a real Mosquitto broker. Skipped when `mosquitto` is not
//! installed (set `SKIPPER_MQTT_TEST_REQUIRE=1` to fail instead).

#![allow(clippy::unwrap_used)]

use rumqttc::{AsyncClient, MqttOptions, QoS};
use skipper_core::{BadReason, DataType, Quality, Sample, Value};
use skipper_driver::{DeviceError, Driver, LinkState, ScanGroup, TagDef, TagUpdate};
use skipper_mqtt::receive::listen::listen;
use skipper_mqtt::receive::{MqttDriver, ReceiveConfig, ReceiveLink, Source};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::broadcast::Receiver;

struct Broker(Child);

impl Drop for Broker {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// The other tests need Mosquitto on the machine.
fn installed() -> bool {
    let there = Command::new("mosquitto").arg("-h").output().is_ok();
    assert!(
        there || std::env::var("SKIPPER_MQTT_TEST_REQUIRE").is_err(),
        "mosquitto not installed"
    );
    there
}

fn dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("skipper-receive-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn free_port() -> u16 {
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    l.local_addr().unwrap().port()
}

/// Mosquitto on this port; ready means that its log says so.
fn start(dir: &Path, port: u16, conf: &str) -> Broker {
    let (file, log) = (dir.join("mosquitto.conf"), dir.join("mosquitto.log"));
    std::fs::write(&file, format!("listener {port} 127.0.0.1\n{conf}")).unwrap();
    for _ in 0..20 {
        let mut child = Command::new("mosquitto")
            .arg("-c")
            .arg(&file)
            .stdout(Stdio::null())
            .stderr(std::fs::File::create(&log).unwrap())
            .spawn()
            .unwrap();
        for _ in 0..200 {
            if std::fs::read_to_string(&log).is_ok_and(|l| l.contains(" running")) {
                return Broker(child);
            }
            if child.try_wait().unwrap().is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let _ = child.kill();
        std::thread::sleep(Duration::from_millis(100));
    }
    panic!("{}", std::fs::read_to_string(&log).unwrap_or_default());
}

const OPEN: &str = "allow_anonymous true\npersistence false\n";

/// A sensor: a client that only publishes.
fn sensor(port: u16) -> AsyncClient {
    let mut o = MqttOptions::new(format!("sensor-{port}"), "127.0.0.1", port);
    o.set_max_packet_size(4 << 20, 4 << 20);
    let (client, mut events) = AsyncClient::new(o, 100);
    tokio::spawn(async move { while events.poll().await.is_ok() {} });
    client
}

async fn send(c: &AsyncClient, topic: &str, retain: bool, payload: &str) {
    c.publish(topic, QoS::AtLeastOnce, retain, payload)
        .await
        .unwrap();
}

fn link(port: u16) -> ReceiveLink {
    ReceiveLink {
        address: format!("127.0.0.1:{port}"),
        ..Default::default()
    }
}

fn source(topic: &str, field: &str, data_type: DataType) -> Source {
    Source {
        topic: topic.into(),
        field: (!field.is_empty()).then(|| field.into()),
        data_type,
    }
}

fn config(link: ReceiveLink, tags: &[(&str, Source)]) -> ReceiveConfig {
    let mut c = ReceiveConfig::new("BROKER1", link);
    c.reconnect_max = Duration::from_millis(500);
    c.groups = vec![ScanGroup {
        name: "default".into(),
        interval: Duration::from_secs(1),
        tags: tags
            .iter()
            .map(|(n, s)| TagDef::new(*n, s.clone()))
            .collect(),
    }];
    c
}

type Updates = Receiver<Arc<Vec<TagUpdate>>>;

/// Wait until a tag gets this value and quality.
async fn until(rx: &mut Updates, tag: &str, value: Option<Value>, quality: Quality) -> Sample {
    let mut seen = Vec::new();
    let found = tokio::time::timeout(Duration::from_secs(15), async {
        loop {
            for u in rx.recv().await.unwrap().iter() {
                if &*u.tag == tag && u.sample.value == value && u.sample.quality == quality {
                    return u.sample.clone();
                }
                seen.push(u.clone());
            }
        }
    });
    let found = found.await;
    found.unwrap_or_else(|_| panic!("{tag} never became {value:?} {quality}; seen: {seen:#?}"))
}

async fn connected(d: &MqttDriver) {
    let mut st = d.status();
    let up = st.wait_for(|s| matches!(s.state, LinkState::Connected { .. }));
    let up = tokio::time::timeout(Duration::from_secs(10), up).await;
    up.expect("connected in time").unwrap();
}

const COMM: Quality = Quality::Bad(BadReason::CommFailure);
const DEVICE: Quality = Quality::Bad(BadReason::DeviceFailure);

#[tokio::test(flavor = "multi_thread")]
async fn values_from_sensors() {
    if !installed() {
        return;
    }
    let port = free_port();
    let _broker = start(&dir("values"), port, OPEN);
    let sensor = sensor(port);
    send(&sensor, "hall1/tank", true, r#"{"temp":21.5,"door":"off"}"#).await;
    // Kept by the broker before anybody listens.
    tokio::time::sleep(Duration::from_millis(300)).await;

    let temp = source("hall1/tank", "temp", DataType::Real);
    let d = MqttDriver::spawn(config(
        link(port),
        &[
            ("T.PV", temp.clone()),
            ("T.Door", source("hall1/tank", "door", DataType::Bool)),
            ("C.Event", source("cam/1/event", "", DataType::String(40))),
            ("C.Never", source("cam/2/event", "", DataType::Bool)),
        ],
    ));
    let mut rx = d.subscribe();
    until(&mut rx, "T.PV", Some(Value::Real(21.5)), Quality::Good).await;
    assert_eq!(d.read(vec![temp.clone()]).await, [Ok(Value::Real(21.5))]);

    // Part of the fields: the other one stays as it is.
    send(&sensor, "hall1/tank", true, r#"{"door":"on"}"#).await;
    until(&mut rx, "T.Door", Some(Value::Bool(true)), Quality::Good).await;
    assert_eq!(d.read(vec![temp.clone()]).await, [Ok(Value::Real(21.5))]);
    // Nonsense: bad, with the last value; good again with the next message.
    send(&sensor, "hall1/tank", false, r#"{"temp":"broken"}"#).await;
    until(&mut rx, "T.PV", Some(Value::Real(21.5)), DEVICE).await;
    assert!(d.read(vec![temp]).await[0].is_err());
    send(&sensor, "hall1/tank", false, r#"{"temp":22}"#).await;
    until(&mut rx, "T.PV", Some(Value::Real(22.0)), Quality::Good).await;
    let mut status = d.status();
    let told = status.wait_for(|s| s.item_errors == 1);
    let told = tokio::time::timeout(Duration::from_secs(5), told).await;
    assert!(matches!(told, Ok(Ok(_))));

    // Events in quick succession: none is lost, in order, each at its own time.
    for i in 0..300 {
        send(&sensor, "cam/1/event", false, &format!("event {i}")).await;
    }
    let mut events: Vec<Sample> = Vec::new();
    while events.len() < 300 {
        let batch = tokio::time::timeout(Duration::from_secs(10), rx.recv()).await;
        let batch = batch.unwrap().unwrap();
        events.extend(
            batch
                .iter()
                .filter(|u| &*u.tag == "C.Event" && u.sample.value.is_some())
                .map(|u| u.sample.clone()),
        );
    }
    for (i, e) in events.iter().enumerate() {
        assert_eq!(e.value, Some(Value::String(format!("event {i}"))));
    }
    assert!(events.windows(2).all(|w| w[0].timestamp < w[1].timestamp));

    // A large message on a topic of ours does not break the connection.
    let picture = "x".repeat(2 << 20);
    send(&sensor, "cam/1/event", false, &picture).await;
    let start = Some(Value::String("x".repeat(40)));
    until(&mut rx, "C.Event", start, Quality::Good).await;
    assert_eq!(d.status().borrow().connects, 1);

    let e = d.write_tag("T.PV", Value::Real(1.0)).await;
    assert!(matches!(e, Err(DeviceError::Refused(_))));
    d.shutdown().await;
    until(
        &mut rx,
        "T.PV",
        Some(Value::Real(22.0)),
        Quality::Bad(BadReason::OutOfService),
    )
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn broker_and_sensor_fall_silent() {
    if !installed() {
        return;
    }
    let (port, dir) = (free_port(), dir("silent"));
    let broker = start(&dir, port, OPEN);
    let mut l = link(port);
    l.silence = Some(Duration::from_secs(5));
    let d = MqttDriver::spawn(config(
        l,
        &[
            ("A.PV", source("a", "", DataType::Real)),
            ("B.PV", source("b", "", DataType::Real)),
        ],
    ));
    let mut rx = d.subscribe();
    connected(&d).await;
    // Nothing kept and nothing sent: no value yet, and after a while that is a fault.
    until(&mut rx, "B.PV", None, Quality::Initial).await;
    let one = sensor(port);
    send(&one, "a", false, "1").await;
    until(&mut rx, "A.PV", Some(Value::Real(1.0)), Quality::Good).await;
    until(&mut rx, "B.PV", None, COMM).await;
    // A sensor that stops.
    until(&mut rx, "A.PV", Some(Value::Real(1.0)), COMM).await;
    send(&one, "a", false, "1").await;
    until(&mut rx, "A.PV", Some(Value::Real(1.0)), Quality::Good).await;

    // The broker goes away and comes back without what it knew.
    drop(broker);
    until(&mut rx, "A.PV", Some(Value::Real(1.0)), COMM).await;
    let _broker = start(&dir, port, OPEN);
    until(&mut rx, "A.PV", Some(Value::Real(1.0)), Quality::Uncertain).await;
    let two = sensor(port);
    send(&two, "a", false, "2").await;
    until(&mut rx, "A.PV", Some(Value::Real(2.0)), Quality::Good).await;
    assert_eq!(d.status().borrow().connects, 2);
}

/// A private CA and a certificate for `localhost`.
fn certificates(dir: &Path) {
    let run = |args: &str| {
        let out = Command::new("openssl")
            .args(args.split_whitespace())
            .current_dir(dir)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    };
    std::fs::write(dir.join("san.ext"), "subjectAltName=DNS:localhost\n").unwrap();
    run("req -x509 -newkey rsa:2048 -nodes -days 2 -subj /CN=TestCA -keyout ca.key -out ca.crt");
    run("req -newkey rsa:2048 -nodes -subj /CN=localhost -keyout server.key -out server.csr");
    run("x509 -req -in server.csr -CA ca.crt -CAkey ca.key -CAcreateserial -days 2 -extfile san.ext -out server.crt");
}

#[tokio::test(flavor = "multi_thread")]
async fn login_tls_and_listening() {
    if !installed() {
        return;
    }
    let (port, dir) = (free_port(), dir("tls"));
    certificates(&dir);
    let made = Command::new("mosquitto_passwd")
        .args(["-b", "-c"])
        .arg(dir.join("passwd"))
        .args(["skipper", "right"])
        .status()
        .unwrap();
    assert!(made.success());
    let at = dir.display();
    // Started by root, Mosquitto continues as another user, who must be able to read these.
    let conf = format!(
        "user root\ncafile {at}/ca.crt\ncertfile {at}/server.crt\nkeyfile {at}/server.key\nallow_anonymous false\npassword_file {at}/passwd\n"
    );
    let _broker = start(&dir, port, &conf);
    let good = ReceiveLink {
        address: format!("localhost:{port}"),
        tls: true,
        ca: std::fs::read_to_string(dir.join("ca.crt")).unwrap(),
        user: Some(("skipper".into(), "right".into())),
        ..Default::default()
    };
    let short = Duration::from_millis(1500);
    let code = |l: ReceiveLink| async move { listen(&l, "#", short).await.unwrap_err().code };

    let mut l = good.clone();
    l.user = Some(("skipper".into(), "wrong".into()));
    assert_eq!(code(l).await, "login");
    let mut l = good.clone();
    l.ca = String::new();
    assert_eq!(code(l).await, "tls", "an unknown CA");
    let mut l = good.clone();
    l.address = format!("127.0.0.1:{port}");
    assert_eq!(code(l).await, "tls", "the certificate is for another name");
    let mut l = good.clone();
    l.tls = false;
    assert_eq!(code(l).await, "closed", "no TLS on a TLS port");
    let mut l = good.clone();
    l.address = format!("localhost:{}", free_port());
    assert_eq!(code(l).await, "unreachable");

    let d = MqttDriver::spawn(config(
        good.clone(),
        &[("A.PV", source("a/b", "", DataType::Real))],
    ));
    connected(&d).await;
    let mut o = MqttOptions::new("tls-sensor", "localhost", port);
    o.set_credentials("skipper", "right");
    let tls = skipper_mqtt::tls_config(good.ca.as_bytes(), None).unwrap();
    o.set_transport(rumqttc::Transport::tls_with_config(
        rumqttc::TlsConfiguration::Rustls(Arc::new(tls)),
    ));
    let (sensor, mut events) = AsyncClient::new(o, 10);
    tokio::spawn(async move { while events.poll().await.is_ok() {} });
    let mut rx = d.subscribe();
    send(&sensor, "a/b", true, "7").await;
    until(&mut rx, "A.PV", Some(Value::Real(7.0)), Quality::Good).await;
    send(&sensor, "c", true, r#"{"x":{"on":true}}"#).await;

    let heard = listen(&good, "#", short).await.unwrap();
    let topics: Vec<_> = heard.topics.iter().map(|t| t.topic.as_str()).collect();
    assert_eq!(topics, ["a/b", "c"]);
    assert_eq!(heard.topics[1].values[0].field, "x.on");
    let heard = listen(&good, "a/#", short).await.unwrap();
    assert_eq!(heard.topics.len(), 1);
}
