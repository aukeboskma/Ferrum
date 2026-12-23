//! Needs SKIPPER_TEST_PG; skipped otherwise.
use chrono::{DateTime, Utc};
use skipper_alarms::{journal, occurrence, AlarmEngine, Transition};
use skipper_core::alarm::{AlarmDef, Condition};
use skipper_core::{Sample, Value};
use std::sync::Arc;
use tokio_postgres::Client;

async fn database(name: &str) -> Option<Client> {
    let base = std::env::var("SKIPPER_TEST_PG").ok()?;
    let schema = format!("{name}_{}", std::process::id());
    let (mut c, conn) = tokio_postgres::connect(&base, tokio_postgres::NoTls)
        .await
        .expect("connect");
    tokio::spawn(conn);
    c.batch_execute(&format!("DROP SCHEMA IF EXISTS {schema} CASCADE; CREATE SCHEMA {schema}; SET search_path = {schema};"))
        .await
        .expect("schema");
    journal::migrate(&mut c).await.expect("migrate");
    Some(c)
}

const TAG: &str = "P101.Fault";

fn engine() -> AlarmEngine {
    let mut e = AlarmEngine::new();
    let def = AlarmDef {
        name: "Fault".into(),
        condition: Condition::Equals { value: true },
        priority: 500,
        message: "Pump fault".into(),
        message_i18n: Default::default(),
        deadband: 0.0,
    };
    e.set_definitions([(Arc::from(TAG), vec![def])]);
    e
}

fn at(second: i64) -> DateTime<Utc> {
    DateTime::from_timestamp(1_800_000_000 + second, 0).expect("time")
}

fn set(e: &mut AlarmEngine, on: bool, second: i64) -> Vec<Transition> {
    e.on_sample(&Arc::from(TAG), &Sample::good(Value::Bool(on), at(second)))
}

async fn rows(c: &Client) -> Vec<occurrence::Occurrence> {
    let f = journal::Filter {
        limit: 100,
        ..Default::default()
    };
    let mut l = occurrence::list(c, &f).await.expect("list");
    l.reverse(); // oldest first
    l
}

#[tokio::test]
async fn events_of_one_alarm_belong_together() {
    let Some(mut c) = database("occ").await else {
        return;
    };
    let mut e = engine();
    let mut t = set(&mut e, true, 0);
    t.extend(e.ack(TAG, "Fault", "anna"));
    t.extend(set(&mut e, false, 60));
    journal::write(&mut c, &t, "plc-1").await.expect("write");
    let l = rows(&c).await;
    assert_eq!(l.len(), 1);
    assert_eq!(l[0].cleared_at, Some(at(60)));
    assert_eq!(l[0].acked_by.as_deref(), Some("anna"));
    assert_eq!(l[0].ended_at, Some(at(60)));
    let names = |l: Vec<journal::JournalEntry>| l.into_iter().map(|e| e.event).collect::<Vec<_>>();
    let ev = occurrence::events(&c, l[0].id).await.expect("events");
    assert_eq!(names(ev), ["raised", "acked", "cleared", "normal"]);

    // Three times before anybody acknowledges: three numbers, one acknowledgement.
    for s in [100, 200, 300] {
        let mut t = set(&mut e, true, s);
        t.extend(set(&mut e, false, s + 10));
        journal::write(&mut c, &t, "plc-1").await.expect("write");
    }
    assert_eq!(e.list()[0].count, 3);
    let open = journal::open_alarms(&c).await.expect("open");
    assert_eq!(open[0].0.count, 3, "also after a restart");
    journal::write(&mut c, &e.ack(TAG, "Fault", "bert"), "plc-1")
        .await
        .expect("write");
    let l = rows(&c).await;
    assert_eq!(l.len(), 4);
    for (o, s) in l[1..].iter().zip([100, 200, 300]) {
        assert_eq!((o.raised_at, o.cleared_at), (at(s), Some(at(s + 10))));
        assert_eq!(o.acked_by.as_deref(), Some("bert"));
        assert!(o.ended_at.is_some());
    }
    let ev = occurrence::events(&c, l[1].id).await.expect("events");
    assert_eq!(names(ev), ["raised", "cleared", "acked"]);

    // A node takes over without the alarm list: the alarm keeps its number.
    journal::write(&mut c, &set(&mut e, true, 400), "plc-1")
        .await
        .expect("write");
    let mut other = engine();
    let mut t = set(&mut other, true, 403);
    t.extend(set(&mut other, false, 410));
    journal::write(&mut c, &t, "plc-1").await.expect("write");
    let l = rows(&c).await;
    assert_eq!(l.len(), 5);
    assert_eq!((l[4].raised_at, l[4].cleared_at), (at(400), Some(at(410))));
    let seconds: f64 = c
        .query_one(
            "SELECT extract(epoch FROM active_for)::float8 FROM alarm_occurrence WHERE id = $1",
            &[&l[4].id],
        )
        .await
        .expect("duration")
        .get(0);
    assert_eq!(seconds, 10.0);
    // Still in the list, so also in a period long after it.
    let f = journal::Filter {
        from: Some(at(1_000_000_000)),
        limit: 10,
        ..Default::default()
    };
    assert_eq!(occurrence::list(&c, &f).await.expect("list").len(), 1);
}

/// The PLC moves to another server pair: the alarm goes on there, with its numbers.
#[tokio::test]
async fn numbers_survive_a_move_to_another_pair() {
    let Some(mut c) = database("occ_move").await else {
        return;
    };
    let mut one = engine();
    let mut t = set(&mut one, true, 0);
    t.extend(set(&mut one, false, 10));
    t.extend(set(&mut one, true, 20));
    journal::write(&mut c, &t, "plc-1").await.expect("write");
    one.hand_over(|tag| tag == TAG);
    assert!(one.list().is_empty());

    let open = journal::open_alarms(&c).await.expect("open");
    assert_eq!(open[0].1.as_deref(), Some("plc-1"));
    let mut two = engine();
    assert_eq!(two.restore(open.into_iter().map(|a| a.0)), 1);
    let mut t = set(&mut two, true, 25); // still active: not raised again
    assert!(t.is_empty());
    t.extend(set(&mut two, false, 30));
    t.extend(set(&mut two, true, 40));
    assert_eq!(two.list()[0].count, 3);
    t.extend(two.ack(TAG, "Fault", "anna"));
    journal::write(&mut c, &t, "plc-2").await.expect("write");
    let l = rows(&c).await;
    assert_eq!(l.len(), 3);
    assert!(l.iter().all(|o| o.acked_by.as_deref() == Some("anna")));
    assert!(l[1].ended_at.is_some() && l[2].ended_at.is_none());
}

#[tokio::test]
async fn an_older_journal_is_converted() {
    let Some(mut c) = database("occ_old").await else {
        return;
    };
    c.batch_execute(
        "DROP TRIGGER alarm_event_number ON alarm_event;
         DROP FUNCTION alarm_event_number(), alarm_event_occurrence(alarm_event);
         DROP TABLE alarm_occurrence;
         ALTER TABLE alarm_event DROP COLUMN occurrence;
         DELETE FROM skipper_schema WHERE component IN ('alarm_occurrences', 'alarm_priorities');
         INSERT INTO alarm_event (ts, tag, alarm, event, priority, message, user_name) VALUES
           ('2027-01-01 10:00Z', 'P101.Fault', 'Fault', 'raised', 2, 'Pump fault', NULL),
           ('2027-01-01 10:05Z', 'P101.Fault', 'Fault', 'cleared', 2, 'Pump fault', NULL),
           ('2027-01-01 10:07Z', 'P101.Fault', 'Fault', 'acked', 2, 'Pump fault', 'anna'),
           ('2027-01-01 10:07Z', 'P101.Fault', 'Fault', 'normal', 2, 'Pump fault', 'anna'),
           ('2027-01-01 11:00Z', 'P101.Fault', 'Fault', 'raised', 2, 'Pump fault', NULL)",
    )
    .await
    .expect("old journal");
    journal::migrate(&mut c).await.expect("migrate");
    journal::migrate(&mut c).await.expect("not twice");
    let l = rows(&c).await;
    assert_eq!(l.len(), 2);
    assert_eq!(l[0].priority, 300);
    assert!(l[0].ended_at.is_some() && l[1].ended_at.is_none());
    let events = occurrence::events(&c, l[0].id).await.expect("events");
    assert_eq!(events.len(), 4);
}
