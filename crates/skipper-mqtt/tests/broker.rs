//! End-to-end test against a real Mosquitto broker. Skipped when `mosquitto`
//! is not installed (set `SKIPPER_MQTT_TEST_REQUIRE=1` to fail instead).

#![allow(clippy::unwrap_used)]

use chrono::Utc;
use rumqttc::{AsyncClient, Event, MqttOptions, Packet, QoS};
use skipper_alarms::{AlarmEngine, AlarmState};
use skipper_core::alarm::{AlarmDef, Condition};
use skipper_core::{Sample, Value};
use skipper_mqtt::{MqttConfig, Publisher, Sources, TagTopic, TopicPlan};
use skipper_s7::TagUpdate;
use std::collections::{HashMap, HashSet};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::broadcast;

struct Broker(Child, u16);

impl Drop for Broker {
    fn drop(&mut self) {
        let _ = self.0.kill();
    }
}

fn broker() -> Option<Broker> {
    if Command::new("mosquitto").arg("-h").output().is_err() {
        assert!(
            std::env::var("SKIPPER_MQTT_TEST_REQUIRE").is_err(),
            "mosquitto not installed"
        );
        return None;
    }
    let dir = std::env::temp_dir().join(format!("skipper-mqtt-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    Some(start(&dir, "allow_anonymous true\npersistence false\n"))
}

/// Start Mosquitto on a free port with `conf` added to the listener line.
///
/// Ready means that Mosquitto says so in its log. A port that accepts a connection proves
/// nothing: a process forked by the other test holds a copy of the socket that was used to
/// find the free port until it calls exec, and that also keeps the port taken for a moment.
fn start(dir: &std::path::Path, conf: &str) -> Broker {
    let (file, log) = (dir.join("mosquitto.conf"), dir.join("mosquitto.log"));
    for _ in 0..5 {
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .and_then(|l| l.local_addr())
            .unwrap()
            .port();
        std::fs::write(&file, format!("listener {port} 127.0.0.1\n{conf}")).unwrap();
        let child = Command::new("mosquitto")
            .arg("-c")
            .arg(&file)
            .stdout(Stdio::null())
            .stderr(std::fs::File::create(&log).unwrap())
            .spawn()
            .unwrap();
        let mut b = Broker(child, port);
        for _ in 0..200 {
            if std::fs::read_to_string(&log).is_ok_and(|l| l.contains(" running")) {
                return b;
            }
            if b.0.try_wait().unwrap().is_some() {
                break; // port taken after all: try another one
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }
    panic!(
        "broker did not start: {}",
        std::fs::read_to_string(&log).unwrap_or_default()
    );
}

/// Subscribe to everything below `skipper/#` and collect the last message per topic.
async fn listen(port: u16) -> Arc<Mutex<HashMap<String, (String, bool)>>> {
    let seen = Arc::new(Mutex::new(HashMap::new()));
    let mut o = MqttOptions::new("test-listener", "127.0.0.1", port);
    o.set_keep_alive(Duration::from_secs(5));
    let (c, mut ev) = AsyncClient::new(o, 100);
    c.subscribe("skipper/#", QoS::AtLeastOnce).await.unwrap();
    let s = seen.clone();
    let (ack_tx, ack_rx) = tokio::sync::oneshot::channel();
    tokio::spawn(async move {
        let _c = c;
        let mut ack = Some(ack_tx);
        while let Ok(e) = ev.poll().await {
            match e {
                Event::Incoming(Packet::Publish(p)) => {
                    let text = String::from_utf8_lossy(&p.payload).to_string();
                    s.lock().unwrap().insert(p.topic.clone(), (text, p.retain));
                }
                Event::Incoming(Packet::SubAck(_)) => {
                    if let Some(a) = ack.take() {
                        let _ = a.send(());
                    }
                }
                _ => {}
            }
        }
    });
    let _ = tokio::time::timeout(Duration::from_secs(5), ack_rx).await;
    seen
}

fn tag(name: &str, topic: &str, publish: bool, deadband: Option<f64>) -> (Arc<str>, TagTopic) {
    (
        Arc::from(name),
        TagTopic {
            topic: topic.into(),
            publish,
            deadband,
            unit: Some("°C".into()),
        },
    )
}

fn update(t: &str, v: f32) -> TagUpdate {
    TagUpdate {
        device: Arc::from("PLC1"),
        tag: Arc::from(t),
        sample: Sample::good(Value::Real(v), Utc::now()),
    }
}

async fn wait_for(
    seen: &Arc<Mutex<HashMap<String, (String, bool)>>>,
    topic: &str,
    contains: &str,
) -> String {
    for _ in 0..200 {
        if let Some((p, _)) = seen.lock().unwrap().get(topic) {
            if p.contains(contains) {
                return p.clone();
            }
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!(
        "no `{contains}` on {topic}; seen: {:?}",
        seen.lock().unwrap()
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn publishes_values_alarms_and_status() {
    let Some(b) = broker() else {
        eprintln!("mosquitto not installed; skipped");
        return;
    };
    let cfg: MqttConfig = serde_json::from_value(serde_json::json!({
        "host": "127.0.0.1", "port": b.1, "tls": false, "flush_ms": 50,
    }))
    .unwrap();
    let plan: TopicPlan = [
        tag(
            "Tank1.Temp",
            "skipper/Ontvangst/Tank1/Temp",
            true,
            Some(0.5),
        ),
        tag("Tank1.Level", "skipper/Ontvangst/Tank1/Level", false, None),
    ]
    .into_iter()
    .collect();

    let (vtx, _) = broadcast::channel::<Arc<Vec<TagUpdate>>>(64);
    let (atx, _) = broadcast::channel(64);
    let engine = Arc::new(Mutex::new(AlarmEngine::new()));
    engine.lock().unwrap().set_definitions([(
        Arc::from("Tank1.Level"),
        vec![AlarmDef {
            name: "HI".into(),
            condition: Condition::Above { limit: 90.0 },
            priority: 1,
            message: "Tank vol: {value}".into(),
            message_i18n: Default::default(),
            deadband: 0.0,
        }],
    )]);
    let values: Arc<Mutex<HashMap<Arc<str>, Sample>>> = Arc::default();
    let (v2, e2) = (values.clone(), engine.clone());
    let sources = Sources {
        values: vtx.subscribe(),
        alarms: atx.subscribe(),
        snapshot: Arc::new(move || {
            v2.lock()
                .unwrap()
                .iter()
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect()
        }),
        alarm_list: Arc::new(move || -> Vec<AlarmState> { e2.lock().unwrap().list() }),
        alarm_classes: Arc::new(|| vec![250, 500, 750, 999]),
    };
    let seen = listen(b.1).await;
    let known = Arc::new(Mutex::new(HashSet::from(["skipper/Old/Tag".to_string()])));
    let p = Publisher::spawn(cfg, "nodeA".into(), Arc::new(plan), sources, known.clone()).unwrap();
    let status = p.status();
    wait_for(&seen, "skipper/_skipper/node/nodeA", "\"active\"").await;
    wait_for(&seen, "skipper/_skipper/active", "nodeA").await;
    assert_eq!(
        seen.lock()
            .unwrap()
            .get("skipper/Old/Tag")
            .map(|x| x.0.as_str()),
        Some("")
    );

    let send = |u: Vec<TagUpdate>| {
        for x in &u {
            values
                .lock()
                .unwrap()
                .insert(x.tag.clone(), x.sample.clone());
        }
        let tr: Vec<_> = u
            .iter()
            .flat_map(|x| engine.lock().unwrap().on_sample(&x.tag, &x.sample))
            .collect();
        let _ = vtx.send(Arc::new(u));
        if !tr.is_empty() {
            let _ = atx.send(Arc::new(tr));
        }
    };
    send(vec![
        update("Tank1.Temp", 72.1),
        update("Tank1.Level", 50.0),
    ]);
    let v = wait_for(&seen, "skipper/Ontvangst/Tank1/Temp", "72.1").await;
    assert!(v.starts_with(r#"{"v":72.1,"q":"good""#), "{v}");
    // Level is not published (only here for its alarm).
    assert!(!seen
        .lock()
        .unwrap()
        .contains_key("skipper/Ontvangst/Tank1/Level"));

    // Inside the deadband: not sent. Several changes in one flush window: only the last.
    send(vec![update("Tank1.Temp", 72.3)]);
    send(vec![update("Tank1.Temp", 73.0), update("Tank1.Temp", 74.0)]);
    wait_for(&seen, "skipper/Ontvangst/Tank1/Temp", "\"v\":74").await;
    let st = status.borrow().clone();
    assert!(st.suppressed >= 1 && st.coalesced >= 1, "{st:?}");

    // Alarm raised: retained state, event and summary.
    send(vec![update("Tank1.Level", 95.0)]);
    let a = wait_for(
        &seen,
        "skipper/Ontvangst/Tank1/Level/alarm/HI",
        "active_unacked",
    )
    .await;
    assert!(a.contains("Tank vol: 95"), "{a}");
    wait_for(&seen, "skipper/_alarms/events", "raised").await;
    wait_for(&seen, "skipper/_alarms/summary", "\"count\":1").await;
    let tr = engine.lock().unwrap().ack("Tank1.Level", "HI", "auke");
    let _ = atx.send(Arc::new(tr));
    wait_for(
        &seen,
        "skipper/Ontvangst/Tank1/Level/alarm/HI",
        "active_acked",
    )
    .await;
    send(vec![update("Tank1.Level", 40.0)]);
    wait_for(
        &seen,
        "skipper/Ontvangst/Tank1/Level/alarm/HI",
        "\"normal\"",
    )
    .await;
    wait_for(&seen, "skipper/_alarms/summary", "\"count\":0").await;

    // A late subscriber gets the retained value straight away.
    let late = listen_as(b.1, "late").await;
    wait_for(&late, "skipper/Ontvangst/Tank1/Temp", "\"v\":74").await;
    assert!(
        late.lock().unwrap()["skipper/Ontvangst/Tank1/Temp"].1,
        "retained flag"
    );

    p.shutdown().await;
    wait_for(&seen, "skipper/_skipper/node/nodeA", "offline").await;
    assert!(known
        .lock()
        .unwrap()
        .contains("skipper/Ontvangst/Tank1/Temp"));
}

async fn listen_as(port: u16, id: &str) -> Arc<Mutex<HashMap<String, (String, bool)>>> {
    let seen = Arc::new(Mutex::new(HashMap::new()));
    let o = MqttOptions::new(id, "127.0.0.1", port);
    let (c, mut ev) = AsyncClient::new(o, 100);
    c.subscribe("skipper/#", QoS::AtLeastOnce).await.unwrap();
    let s = seen.clone();
    let (ack_tx, ack_rx) = tokio::sync::oneshot::channel();
    tokio::spawn(async move {
        let _c = c;
        let mut ack = Some(ack_tx);
        while let Ok(e) = ev.poll().await {
            match e {
                Event::Incoming(Packet::Publish(p)) => {
                    let text = String::from_utf8_lossy(&p.payload).to_string();
                    s.lock().unwrap().insert(p.topic.clone(), (text, p.retain));
                }
                Event::Incoming(Packet::SubAck(_)) => {
                    if let Some(a) = ack.take() {
                        let _ = a.send(());
                    }
                }
                _ => {}
            }
        }
    });
    let _ = tokio::time::timeout(Duration::from_secs(5), ack_rx).await;
    seen
}

/// TLS with a private CA, a password per consumer and an ACL that makes the
/// consumer read-only, the way the deployment guide sets the broker up.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn tls_with_login_and_read_only_consumer() {
    let have = |b: &str| {
        Command::new("which")
            .arg(b)
            .output()
            .is_ok_and(|o| o.status.success())
    };
    if !(have("mosquitto") && have("openssl") && have("mosquitto_passwd")) {
        eprintln!("mosquitto/openssl not installed; skipped");
        return;
    }
    let dir = std::env::temp_dir().join(format!("skipper-mqtt-tls-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let sh = |cmd: &str| {
        let ok = Command::new("sh")
            .arg("-c")
            .arg(cmd)
            .current_dir(&dir)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .unwrap()
            .success();
        assert!(ok, "{cmd}");
    };
    sh("openssl req -x509 -newkey rsa:2048 -nodes -days 1 -subj /CN=skipper-test-ca -keyout ca.key -out ca.crt");
    sh("openssl req -newkey rsa:2048 -nodes -subj /CN=localhost -keyout server.key -out server.csr");
    sh("printf 'subjectAltName=DNS:localhost,IP:127.0.0.1' > san.ext && openssl x509 -req -in server.csr -CA ca.crt -CAkey ca.key -CAcreateserial -days 1 -extfile san.ext -out server.crt");
    sh("mosquitto_passwd -c -b passwd skipper geheim1 && mosquitto_passwd -b passwd camera geheim2");
    // Mosquitto started as root drops to its own user, which must read these.
    sh("chmod 644 passwd server.key");
    std::fs::write(
        dir.join("acl"),
        "user skipper\ntopic readwrite skipper/#\n\nuser camera\ntopic read skipper/#\n",
    )
    .unwrap();
    let b = start(
        &dir,
        &format!(
            "cafile {d}/ca.crt\ncertfile {d}/server.crt\nkeyfile {d}/server.key\n\
             allow_anonymous false\npassword_file {d}/passwd\nacl_file {d}/acl\npersistence false\n",
            d = dir.display()
        ),
    );
    let port = b.1;

    let cfg: MqttConfig = serde_json::from_value(serde_json::json!({
        "host": "localhost", "port": port, "username": "skipper", "password": "geheim1",
        "ca_file": dir.join("ca.crt"), "flush_ms": 50,
    }))
    .unwrap();
    let plan: TopicPlan = [tag("T.PV", "skipper/T/PV", true, None)]
        .into_iter()
        .collect();
    let (vtx, _) = broadcast::channel::<Arc<Vec<TagUpdate>>>(16);
    let (atx, _) = broadcast::channel(16);
    let p = Publisher::spawn(
        cfg,
        "nodeA".into(),
        Arc::new(plan),
        Sources {
            values: vtx.subscribe(),
            alarms: atx.subscribe(),
            snapshot: Arc::new(Vec::new),
            alarm_list: Arc::new(Vec::new),
            alarm_classes: Arc::new(|| vec![250, 500, 750, 999]),
        },
        Arc::default(),
    )
    .unwrap();
    let status = p.status();
    for _ in 0..100 {
        if status.borrow().connected {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(status.borrow().connected, "{:?}", status.borrow());
    let _ = vtx.send(Arc::new(vec![update("T.PV", 1.5)]));

    // The camera account reads over TLS ...
    let seen = Arc::new(Mutex::new(HashMap::<String, String>::new()));
    let mut o = MqttOptions::new("camera", "localhost", port);
    o.set_credentials("camera", "geheim2");
    let tls = skipper_mqtt::tls_config(&std::fs::read(dir.join("ca.crt")).unwrap(), None).unwrap();
    o.set_transport(rumqttc::Transport::tls_with_config(
        rumqttc::TlsConfiguration::Rustls(Arc::new(tls)),
    ));
    let (c, mut ev) = AsyncClient::new(o, 10);
    c.subscribe("skipper/#", QoS::AtLeastOnce).await.unwrap();
    // ... but what it publishes is dropped by the broker (ACL: read only).
    c.publish("skipper/T/PV", QoS::AtLeastOnce, true, "hacked")
        .await
        .unwrap();
    let s = seen.clone();
    tokio::spawn(async move {
        let _c = c;
        while let Ok(e) = ev.poll().await {
            if let Event::Incoming(Packet::Publish(p)) = e {
                s.lock()
                    .unwrap()
                    .insert(p.topic.clone(), String::from_utf8_lossy(&p.payload).into());
            }
        }
    });
    for _ in 0..100 {
        if seen
            .lock()
            .unwrap()
            .get("skipper/T/PV")
            .is_some_and(|v| v.contains("1.5"))
        {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    tokio::time::sleep(Duration::from_millis(300)).await;
    let v = seen
        .lock()
        .unwrap()
        .get("skipper/T/PV")
        .cloned()
        .unwrap_or_default();
    assert!(v.contains("\"v\":1.5"), "{v}");
    p.shutdown().await;
}

/// The settings are tried before they are used. A message that an account may not publish is
/// dropped by the broker without a word: only one that comes back proves something.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn trying_the_settings_finds_a_missing_right() {
    use skipper_mqtt::trial::trial;
    let have = |b: &str| Command::new(b).arg("--help").output().is_ok();
    if !(have("mosquitto") && have("mosquitto_passwd")) {
        eprintln!("mosquitto not installed; skipped");
        return;
    }
    let dir = std::env::temp_dir().join(format!("skipper-mqtt-trial-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let passwd = dir.join("passwd");
    for (create, user) in [(true, "writer"), (false, "reader"), (false, "blind")] {
        let mut c = Command::new("mosquitto_passwd");
        c.args(create.then_some("-c")).arg("-b").arg(&passwd);
        assert!(c.args([user, "secret"]).output().unwrap().status.success());
    }
    let acl = "user writer\ntopic readwrite skipper/#\n\nuser reader\ntopic read skipper/#\n\n\
               user blind\ntopic write skipper/#\n";
    std::fs::write(dir.join("acl"), acl).unwrap();
    // Mosquitto started as root drops to its own user, which must read these.
    let open = std::os::unix::fs::PermissionsExt::from_mode(0o644);
    std::fs::set_permissions(&passwd, open).unwrap();
    let b = start(
        &dir,
        &format!(
            "allow_anonymous false\npassword_file {d}/passwd\nacl_file {d}/acl\npersistence false\n",
            d = dir.display()
        ),
    );
    let with = |user: &str, password: &str| {
        let mut c = MqttConfig::new("127.0.0.1");
        c.port = Some(b.1);
        c.tls = false;
        c.username = Some(user.into());
        c.password = Some(password.into());
        c
    };
    let code = |r: Result<(), skipper_mqtt::receive::connection::ConnectError>| r.unwrap_err().code;

    trial(&with("writer", "secret")).await.unwrap();
    assert_eq!(code(trial(&with("reader", "secret")).await), "echo");
    assert_eq!(code(trial(&with("blind", "secret")).await), "echo");
    assert_eq!(code(trial(&with("writer", "wrong")).await), "login");
    let mut elsewhere = with("writer", "secret");
    elsewhere.prefix = "plant".into();
    assert_eq!(code(trial(&elsewhere).await), "echo");
    let mut gone = with("writer", "secret");
    gone.port = Some(1);
    assert_eq!(code(trial(&gone).await), "unreachable");
}

/// Two pairs of servers below one prefix: each has its own summary, and the one from before
/// there were several goes away.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn several_pairs_keep_their_own_summary() {
    if Command::new("mosquitto").arg("-h").output().is_err() {
        eprintln!("mosquitto not installed; skipped");
        return;
    }
    let dir = std::env::temp_dir().join(format!("skipper-mqtt-pairs-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let b = start(&dir, "allow_anonymous true\npersistence false\n");
    let run = |group: Option<&str>, node: &str| {
        let mut cfg = MqttConfig::new("127.0.0.1");
        cfg.port = Some(b.1);
        cfg.tls = false;
        cfg.group = group.map(Into::into);
        let (vtx, _) = broadcast::channel::<Arc<Vec<TagUpdate>>>(16);
        let (atx, _) = broadcast::channel(16);
        let sources = Sources {
            values: vtx.subscribe(),
            alarms: atx.subscribe(),
            snapshot: Arc::new(Vec::new),
            alarm_list: Arc::new(Vec::new),
            alarm_classes: Arc::new(|| vec![250, 500, 750, 999]),
        };
        let known = Arc::default();
        let p = Publisher::spawn(cfg, node.into(), Arc::default(), sources, known).unwrap();
        (p, vtx, atx)
    };
    let seen = listen(b.1).await;
    // The channels stay open until the publisher has stopped.
    let (old, _values, _alarms) = run(None, "plc-1a");
    wait_for(&seen, "skipper/_alarms/summary", "count").await;
    old.shutdown().await;

    let _one = run(Some("plc-1"), "plc-1a");
    let _two = run(Some("plc-2"), "plc-2a");
    for (pair, node) in [("plc-1", "plc-1a"), ("plc-2", "plc-2a")] {
        wait_for(&seen, &format!("skipper/_alarms/summary/{pair}"), "count").await;
        wait_for(&seen, &format!("skipper/_skipper/active/{pair}"), node).await;
    }
    let seen = seen.lock().unwrap();
    assert_eq!(seen["skipper/_alarms/summary"].0, "");
    assert_eq!(seen["skipper/_skipper/active"].0, "");
}
