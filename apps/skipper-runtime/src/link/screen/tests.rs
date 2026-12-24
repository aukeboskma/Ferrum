use super::connection::Connections;
use super::*;
use crate::alarms::What;
use crate::api::ObjectInfo;
use crate::config::ApiConfig;
use crate::test_support::state as test_state;
use skipper_alarms::{AlarmEngine, Phase};
use skipper_config::nodes::Server;
use skipper_core::alarm::{AlarmDef, Condition};
use skipper_core::DataType;

const LEVEL: &str = "TA200100.Level";
const FAULT: &str = "TA200100.Fault";

fn ok<T, E: std::fmt::Display>(r: Result<T, E>) -> T {
    r.unwrap_or_else(|e| panic!("{e}"))
}

fn tag(name: &str, device: &str) -> TagInfo {
    let alarm = AlarmDef {
        name: "Fault".into(),
        condition: Condition::Equals { value: true },
        priority: 2,
        message: "Tank fault".into(),
        message_i18n: Default::default(),
        deadband: 0.0,
    };
    TagInfo {
        name: name.into(),
        device: device.into(),
        address: "DB1.DBD0".into(),
        data_type: DataType::Real,
        writable: true,
        internal: false,
        sim_only: false,
        operate: None,
        historize: false,
        publish: false,
        parameter: false,
        unit: None,
        description: String::new(),
        description_i18n: Default::default(),
        alarms: if name.ends_with("Fault") {
            vec![alarm]
        } else {
            Vec::new()
        },
        role: None,
    }
}

/// A server of a node on its own port, without PLCs.
struct Pair {
    live: Arc<Live>,
    server: Server,
}

async fn pair(node: &str, name: &str, device: &str, active: bool, tls: bool) -> Pair {
    let port = {
        let l = ok(std::net::TcpListener::bind("127.0.0.1:0"));
        ok(l.local_addr()).port()
    };
    let dir = std::env::temp_dir().join(format!("skipper-link-{name}-{}", std::process::id()));
    let mut api: ApiConfig = ok(toml::from_str(&format!("bind = '127.0.0.1:{port}'")));
    api.tls = tls;
    api.tls_dir = dir.clone();
    let mut st = test_state(String::new());
    if let Some(s) = Arc::get_mut(&mut st) {
        s.link_token = Some(format!("secret of {name}"));
    }
    let live = st.live.clone();
    set(&live.role, if active { "active" } else { "standby" });
    live.install(vec![tag(LEVEL, device), tag(FAULT, device)], &[], Some(1));
    ok(crate::tls::serve(&api, crate::api::router(st)).await);
    let cert = api.certificate().map(|c| ok(std::fs::read_to_string(c)));
    let _ = std::fs::remove_dir_all(dir);
    let server = Server {
        node: node.into(),
        name: name.into(),
        url: format!("{}://127.0.0.1:{port}", if tls { "https" } else { "http" }),
        cert,
        token: format!("secret of {name}"),
    };
    Pair { live, server }
}

fn set<T>(l: &RwLock<T>, v: T) {
    if let Ok(mut l) = l.write() {
        *l = v;
    }
}

fn say(live: &Live, tag: &str, value: Value) {
    live.apply(Arc::new(vec![TagUpdate {
        device: "PLC2".into(),
        tag: tag.into(),
        sample: Sample::good(value, Utc::now()),
    }]));
}

fn screen_server() -> (Arc<Live>, Arc<Screen>) {
    let (live, screen) = (Live::new(false), Arc::new(Screen::default()));
    let _ = live.screen.set(screen.clone());
    live.install(vec![tag(LEVEL, "PLC2"), tag(FAULT, "PLC2")], &[], Some(1));
    set(
        &screen.placement,
        Placement {
            default_node: "plc-1".into(),
            devices: [("PLC2".to_string(), "plc-2".to_string())].into(),
            ..Default::default()
        },
    );
    set(&live.objects, Vec::<ObjectInfo>::new());
    (live, screen)
}

fn value(live: &Live, tag: &str) -> Option<(Option<Value>, bool)> {
    let v = live.values.read().ok()?;
    v.get(tag).map(|s| (s.value.clone(), s.quality.is_good()))
}

fn phase(live: &Live) -> Option<Phase> {
    let e: std::sync::MutexGuard<'_, AlarmEngine> = live.alarms.lock().ok()?;
    e.state(&(FAULT.into(), "Fault".into())).map(|s| s.phase)
}

async fn until(what: &str, f: impl Fn() -> bool) {
    for _ in 0..400 {
        if f() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("never: {what}");
}

fn ack() -> Change {
    Change {
        items: vec![(FAULT.into(), "Fault".into())],
        by: "auke".into(),
        what: What::Ack,
    }
}

#[tokio::test]
async fn shows_and_operates_the_active_server() {
    let a = pair("plc-2", "plc-2a", "PLC2", true, true).await;
    let b = pair("plc-2", "plc-2b", "PLC2", false, false).await;
    say(&a.live, LEVEL, Value::Real(12.5));
    let (live, screen) = screen_server();
    let mut c = Connections::default();
    c.follow(vec![a.server.clone(), b.server.clone()], &live, &screen);

    let good = |x: f32| Some((Some(Value::Real(x)), true));
    until("first values", || value(&live, LEVEL) == good(12.5)).await;
    say(&a.live, LEVEL, Value::Real(13.0));
    until("a change", || value(&live, LEVEL) == good(13.0)).await;
    until("both servers", || {
        let l = screen.links();
        l.iter()
            .any(|n| n.node == "plc-2" && n.ok && n.servers.iter().all(|s| s.connected))
    })
    .await;
    // The node without a server is there too, and does not answer.
    assert!(screen.links().iter().any(|n| n.node == "plc-1" && !n.ok));

    // An alarm, acknowledged from here and evaluated there.
    say(&a.live, FAULT, Value::Bool(true));
    until("the alarm", || phase(&live) == Some(Phase::ActiveUnacked)).await;
    let (done, error) = screen.change_alarms(ack()).await;
    assert_eq!((done.len(), error), (1, None));
    assert_eq!(done[0].user.as_deref(), Some("auke"));
    assert_eq!(phase(&a.live), Some(Phase::ActiveAcked));
    until("the ack", || phase(&live) == Some(Phase::ActiveAcked)).await;

    // The server decides about a write; here the PLC is not running.
    let e = live.write_text(LEVEL, "5", "auke").await;
    assert!(
        matches!(&e, Err(WriteError::Remote(r)) if r.error == "device not running"),
        "{e:?}"
    );

    // The other server takes over, and does not have the alarm any more.
    set(&a.live.role, "standby");
    until("old values", || {
        value(&live, LEVEL) == Some((Some(Value::Real(13.0)), false))
    })
    .await;
    assert_eq!(phase(&live), Some(Phase::ActiveAcked));
    let e = live.write_text(LEVEL, "5", "auke").await;
    assert!(matches!(&e, Err(e) if e.status() == StatusCode::SERVICE_UNAVAILABLE));
    let (done, error) = screen.change_alarms(ack()).await;
    assert!(done.is_empty() && error.is_some());
    say(&b.live, LEVEL, Value::Real(14.0));
    set(&b.live.role, "active");
    until("the other server", || value(&live, LEVEL) == good(14.0)).await;
    until("its alarms", || phase(&live).is_none()).await;

    // The old one hung and thinks for a moment that it is still active.
    say(&a.live, LEVEL, Value::Real(99.0));
    set(&a.live.role, "active");
    until("the wrong server", || value(&live, LEVEL) == good(99.0)).await;
    set(&a.live.role, "standby");
    until("the right one again", || value(&live, LEVEL) == good(14.0)).await;
    until("and its alarms", || phase(&live).is_none()).await;

    // Taken off the list: its values are no longer up to date.
    c.follow(vec![a.server.clone()], &live, &screen);
    assert_eq!(value(&live, LEVEL), Some((Some(Value::Real(14.0)), false)));
}

#[tokio::test]
async fn refuses_a_wrong_secret_and_a_wrong_certificate() {
    let a = pair("plc-2", "plc-2c", "PLC2", true, true).await;
    let other = pair("plc-2", "plc-2d", "PLC2", true, true).await;
    let (live, screen) = screen_server();
    let mut c = Connections::default();
    let error = || {
        screen
            .links()
            .iter()
            .find_map(|n| n.servers.first()?.error.clone())
    };

    let mut wrong = a.server.clone();
    wrong.token = "guess".into();
    c.follow(vec![wrong], &live, &screen);
    until("401", || error().is_some_and(|e| e.contains("401"))).await;

    let mut wrong = a.server.clone();
    wrong.cert = other.server.cert;
    c.follow(vec![wrong], &live, &screen);
    until("certificate", || {
        error().is_some_and(|e| e.contains("certificate"))
    })
    .await;

    // The right ones, on the same connection task.
    c.follow(vec![a.server], &live, &screen);
    until("connected", || screen.links().iter().any(|n| n.ok)).await;
}

#[test]
fn a_moved_alarm_stays_with_its_new_node() {
    let (live, screen) = screen_server();
    let key: Key = (FAULT.into(), "Fault".into());
    let mut e = AlarmEngine::new();
    e.set_definitions([(key.0.clone(), tag(FAULT, "PLC2").alarms)]);
    e.on_sample(&key.0, &Sample::good(Value::Bool(true), Utc::now()));
    let item = || AlarmItem {
        key: key.clone(),
        state: e.state(&key).cloned(),
        shelf: None,
    };
    screen.alarms(&live, "plc-1", true, vec![item()], Vec::new());
    screen.alarms(&live, "plc-2", true, vec![item()], Vec::new());
    // The old node is later: it has no alarms left.
    screen.alarms(&live, "plc-1", true, Vec::new(), Vec::new());
    assert_eq!(phase(&live), Some(Phase::ActiveUnacked));
    screen.alarms(&live, "plc-2", true, Vec::new(), Vec::new());
    assert_eq!(phase(&live), None);
}
