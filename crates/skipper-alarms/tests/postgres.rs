//! Needs SKIPPER_TEST_PG; skipped otherwise.
use skipper_alarms::{journal, AlarmEngine};
use skipper_core::alarm::{AlarmDef, Condition};
use skipper_core::{Sample, Value};
use std::sync::Arc;

#[tokio::test]
async fn journal_roundtrip() {
    let Ok(base) = std::env::var("SKIPPER_TEST_PG") else {
        return;
    };
    let schema = format!("al_{}", std::process::id());
    let (mut c, conn) = tokio_postgres::connect(&base, tokio_postgres::NoTls)
        .await
        .expect("connect");
    tokio::spawn(conn);
    c.batch_execute(&format!("DROP SCHEMA IF EXISTS {schema} CASCADE; CREATE SCHEMA {schema}; SET search_path = {schema};")).await.expect("schema");
    journal::migrate(&mut c).await.expect("migrate");

    let tag: Arc<str> = Arc::from("P101.Storing");
    let mut e = AlarmEngine::new();
    e.set_definitions([(
        tag.clone(),
        vec![AlarmDef {
            name: "Storing".into(),
            condition: Condition::Equals { value: true },
            priority: 1,
            message: "Pomp in storing".into(),
            message_i18n: Default::default(),
            deadband: 0.0,
        }],
    )]);
    let mut t = e.on_sample(&tag, &Sample::good(Value::Bool(true), chrono::Utc::now()));
    t.extend(e.ack("P101.Storing", "Storing", "auke"));
    journal::write(&mut c, &t, "plc-1").await.expect("write");
    let rows = journal::query(&c, None, None, Some("P101.Storing"), 10)
        .await
        .expect("query");
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].event, "acked");
    assert_eq!(rows[0].user.as_deref(), Some("auke"));

    // The alarm is still active and acknowledged: a node taking over sees exactly that.
    let open = journal::open_alarms(&c).await.expect("open");
    assert_eq!(open.len(), 1);
    assert_eq!(open[0].0.phase, skipper_alarms::Phase::ActiveAcked);
    assert_eq!(open[0].0.acked_by.as_deref(), Some("auke"));

    assert_eq!(open[0].1.as_deref(), Some("plc-1"));
    let open = open.into_iter().map(|a| a.0);

    // A fresh engine (the new active node) restores it and does not raise it again.
    let mut e2 = AlarmEngine::new();
    e2.set_definitions([(
        tag.clone(),
        vec![AlarmDef {
            name: "Storing".into(),
            condition: Condition::Equals { value: true },
            priority: 1,
            message: "Pomp in storing".into(),
            message_i18n: Default::default(),
            deadband: 0.0,
        }],
    )]);
    assert_eq!(e2.restore(open), 1);
    let again = e2.on_sample(&tag, &Sample::good(Value::Bool(true), chrono::Utc::now()));
    assert!(again.is_empty(), "{again:?}");
    // Clearing it ends the alarm and removes it from alarm_current.
    let cleared = e2.on_sample(&tag, &Sample::good(Value::Bool(false), chrono::Utc::now()));
    assert_eq!(cleared.len(), 2);
    journal::write(&mut c, &cleared, "plc-1")
        .await
        .expect("write");
    assert!(journal::open_alarms(&c).await.expect("open").is_empty());

    // Shelving survives a restart, and the end of it removes the row.
    let until = chrono::Utc::now() + chrono::Duration::hours(1);
    let shelved = e2.shelve("P101.Storing", "Storing", "auke", "100% known_issue", until);
    journal::write(&mut c, shelved.as_slice(), "plc-1")
        .await
        .expect("write");
    let shelves = journal::shelves(&c).await.expect("shelves");
    assert_eq!(shelves.len(), 1);
    assert_eq!(shelves[0].0.reason, "100% known_issue");
    let mut e3 = AlarmEngine::new();
    assert_eq!(e3.restore_shelves(shelves.into_iter().map(|s| s.0)), 1);
    let over = e3.expire_shelves(until);
    journal::write(&mut c, &over, "plc-1").await.expect("write");
    assert!(journal::shelves(&c).await.expect("shelves").is_empty());

    // Filters of the history; `%` and `_` are ordinary characters.
    let all = journal::Filter {
        limit: 100,
        ..Default::default()
    };
    let rows = journal::history(&c, &all).await.expect("history");
    assert_eq!(rows.len(), 6);
    assert!(rows
        .windows(2)
        .all(|w| (w[0].ts, w[0].id) > (w[1].ts, w[1].id)));
    let count = |f: journal::Filter| {
        let c = &c;
        async move { journal::history(c, &f).await.expect("history").len() }
    };
    let text = |t: &str| journal::Filter {
        text: Some(t.into()),
        ..all.clone()
    };
    assert_eq!(count(text("0% known_")).await, 1);
    assert_eq!(count(text("0_ known")).await, 0);
    assert_eq!(count(text("POMP")).await, 6);
    let f = journal::Filter {
        events: Some(vec!["raised".into(), "acked".into()]),
        priorities: Some(vec![1]),
        tags: Some(vec!["P101.Storing".into()]),
        tag_regex: Some("^[A-Z]{1,4}10".into()),
        ..all.clone()
    };
    assert_eq!(count(f.clone()).await, 2);
    let f = journal::Filter {
        priorities: Some(vec![2]),
        ..f
    };
    assert_eq!(count(f).await, 0);
    let f = journal::Filter {
        before: Some((rows[3].ts, rows[3].id)),
        ..all.clone()
    };
    assert_eq!(count(f).await, 2);
}
