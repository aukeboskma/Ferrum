//! System alarms in a real database. Needs SKIPPER_TEST_PG; skipped otherwise.
use serde_json::json;
use skipper_monitor::alarms::{self as sys, Text, Want};
use skipper_monitor::settings::{self, Settings};

fn text(w: &Want) -> Text {
    Text {
        message: format!("{} {}", w.kind, w.params),
        messages: json!({}),
    }
}

async fn phases(c: &tokio_postgres::Client) -> Vec<(String, String, i32)> {
    c.query(
        "SELECT what, phase, count FROM mon_alarm ORDER BY what",
        &[],
    )
    .await
    .expect("alarms")
    .iter()
    .map(|r| (r.get(0), r.get(1), r.get(2)))
    .collect()
}

async fn round(c: &mut tokio_postgres::Client, me: &str) -> Vec<sys::Change> {
    let cursor = sys::lead(c, me, 20.0).await.expect("lead").expect("holder");
    let s = settings::load(c).await.expect("settings");
    let nodes = sys::nodes(c).await.expect("nodes");
    let events = sys::events(c, cursor).await.expect("events");
    let current = sys::current(c).await.expect("current");
    let steps = sys::plan(&s, &nodes, &events, &current);
    let out = sys::apply(c, &steps, text).await.expect("apply");
    sys::set_cursor(c, me, events.last().map(|e| e.id))
        .await
        .expect("cursor");
    out
}

#[tokio::test]
async fn conditions_moments_and_acknowledgements() {
    let Ok(base) = std::env::var("SKIPPER_TEST_PG") else {
        return;
    };
    let schema = format!("mon_alarm_{}", std::process::id());
    let (mut c, conn) = tokio_postgres::connect(&base, tokio_postgres::NoTls)
        .await
        .expect("connect");
    tokio::spawn(conn);
    c.batch_execute(&format!(
        "DROP SCHEMA IF EXISTS {schema} CASCADE; CREATE SCHEMA {schema}; SET search_path = {schema};"
    ))
    .await
    .expect("schema");
    skipper_monitor::schema::migrate(&mut c)
        .await
        .expect("migrate");

    // A full disk on one VM; nothing has been saved, so the first settings hold.
    let data = json!({
        "levels": { "disk:/var": 2 },
        "machine": { "disks": [{ "mount": "/var", "pct": 97.0 }] },
        "services": [{ "unit": "skipper-runtime.service", "active": "active" }]
    });
    c.execute(
        "INSERT INTO mon_node (node, role, version, interval_s, data) VALUES ('plc-1a', 'plc', '1', 10, $1)",
        &[&data],
    )
    .await
    .expect("node");
    let first = round(&mut c, "plc-1a").await;
    assert_eq!(first.len(), 1);
    assert_eq!(first[0].kind, "disk_full");
    assert_eq!(first[0].priority, 300);
    // Nothing changes: nothing happens.
    assert!(round(&mut c, "plc-1a").await.is_empty());

    // Another runtime does not get the lease while it is held.
    assert_eq!(sys::lead(&c, "plc-2a", 20.0).await.expect("lead"), None);

    // A switch-over twice: one alarm with a count, waiting for an acknowledgement.
    for _ in 0..2 {
        c.execute(
            "INSERT INTO mon_event (ts, last_ts, node, component, kind, severity, cause, message, params)
             VALUES (now(), now(), 'plc-1b', 'runtime', 'switchover', 'warning', 'expired', 'm',
                     '{\"group\": \"pair1\", \"node\": \"plc-1b\", \"previous\": \"plc-1a\"}')",
            &[],
        )
        .await
        .expect("event");
    }
    round(&mut c, "plc-1a").await;
    assert_eq!(
        phases(&c).await,
        vec![
            ("disk:/var".into(), "active_unacked".into(), 1),
            ("switchover:pair1".into(), "returned_unacked".into(), 2),
        ]
    );
    // The events are not counted again.
    assert!(round(&mut c, "plc-1a").await.is_empty());

    // Acknowledged: the switch-over leaves, the disk stays until it is fine.
    let items = vec![
        ("plc-1a".to_string(), "disk:/var".to_string()),
        ("plc-1b".to_string(), "switchover:pair1".to_string()),
    ];
    let acked = sys::ack(&mut c, &items, "auke").await.expect("ack");
    assert_eq!(acked.iter().filter(|a| a.event == "acked").count(), 2);
    assert_eq!(
        phases(&c).await,
        vec![("disk:/var".into(), "active_acked".into(), 1)]
    );
    let fine = json!({ "levels": { "disk:/var": 0 }, "machine": {}, "services": [] });
    c.execute("UPDATE mon_node SET data = $1", &[&fine])
        .await
        .expect("fine");
    let over = round(&mut c, "plc-1a").await;
    assert_eq!(
        over.iter().map(|o| o.event).collect::<Vec<_>>(),
        vec!["cleared", "normal"]
    );
    assert!(phases(&c).await.is_empty());

    // A VM that is gone; and a lower limit for it on the page.
    c.execute(
        "UPDATE mon_node SET reported_at = now() - interval '5 minutes'",
        &[],
    )
    .await
    .expect("old");
    let mut s = Settings::default();
    s.alarms.get_mut("node_silent").expect("kind").priority = 150;
    settings::save(&c, &s, "auke").await.expect("save");
    let gone = round(&mut c, "plc-1a").await;
    assert_eq!(gone[0].what, "node_silent");
    assert_eq!(gone[0].priority, 150);
    let journal: i64 = c
        .query_one("SELECT count(*) FROM mon_alarm_event", &[])
        .await
        .expect("journal")
        .get(0);
    assert!(journal >= 8);

    // The lease can be taken over once it has run out.
    sys::release(&c, "plc-1a").await.expect("release");
    assert!(sys::lead(&c, "plc-2a", 20.0).await.expect("lead").is_some());
    c.batch_execute(&format!("DROP SCHEMA {schema} CASCADE"))
        .await
        .expect("drop");
}
