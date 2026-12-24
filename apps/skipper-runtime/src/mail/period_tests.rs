//! From an event in the history to the mail. Needs SKIPPER_TEST_PG; skipped otherwise.

use super::tests::{database, mail_server, put_server};
use super::*;
use crate::test_support::{body, headers};
use skipper_core::DataType;

const TAG: &str = "PA100100_Stop.Active";

/// A look of the server for events, and the mails that come of it.
async fn mails(st: &St, set: &Loaded, server: &Server) -> Vec<String> {
    // Every time another server, that has only the database to go by.
    let mut m = task::Mailer::default();
    m.load(st).await.expect("load");
    m.look_up(st, set, server).await;
    m.look(st, set, server, task::epoch(&st.live));
    m.save(st).await.expect("save");
    let c = skipper_historian::connect(&st.historian_conn).await;
    let c = c.expect("connect");
    let sql = "UPDATE mail_out SET state = 'sent' WHERE state = 'queued' RETURNING subject || E'\\n' || body";
    let rows = c.query(sql, &[]).await.expect("mails");
    rows.iter().map(|r| r.get(0)).collect()
}

#[tokio::test]
async fn from_event_to_mail() {
    let Some((admin, st)) = database("mail_event_test").await else {
        return;
    };
    let (port, _) = mail_server().await;
    let server = Server {
        enabled: true,
        host: "127.0.0.1".into(),
        port,
        security: Security::None,
        from: "Skipper <scada@example.com>".into(),
        url: "https://scada.example.lan".into(),
        ..Server::default()
    };
    body(put_server(&st, &server, None).await).await;
    let rule = Rule {
        name: "Line".into(),
        to: vec!["duty@example.com".into()],
        alarms: false,
        events: Some(periods::EventRule {
            after_min: 15,
            over: true,
            ..Default::default()
        }),
        ..Rule::default()
    };
    body(save_rule(State(st.clone()), headers("engineer"), Json(rule)).await).await;
    let c = config(&st).await.expect("config");
    c.execute("UPDATE mail_rule SET since = now() - interval '1 day'", &[])
        .await
        .expect("since");
    let set = load(&st).await.expect("load");

    // Nothing was ever calculated here: no table with events.
    assert!(mails(&st, &set, &server).await.is_empty());
    let mut h = skipper_historian::connect(&st.historian_conn)
        .await
        .expect("connect");
    crate::calc::store::migrate(&mut h).await.expect("migrate");
    h.batch_execute(&format!(
        "INSERT INTO tag (name) VALUES ('{TAG}');
         INSERT INTO event_tag SELECT id, 60, 'Stops' FROM tag;
         INSERT INTO event_reason (list, grp, reason, position) VALUES ('Stops', 'Technical', 'Pump', 1);
         INSERT INTO calc_progress VALUES (true, now(), 0);
         INSERT INTO event (tag_id, began, min_s, list) SELECT id, now() - interval '20 min', 60, 'Stops' FROM tag"
    ))
    .await
    .expect("event");
    // Another server calculates it.
    assert!(mails(&st, &set, &server).await.is_empty());
    let info = crate::api::TagInfo {
        name: TAG.into(),
        device: skipper_model::calc::DEVICE.into(),
        address: String::new(),
        data_type: DataType::Bool,
        writable: false,
        internal: false,
        sim_only: false,
        operate: None,
        historize: true,
        publish: false,
        parameter: false,
        description: "Line stands still".into(),
        description_i18n: Default::default(),
        unit: None,
        alarms: Vec::new(),
        role: None,
    };
    let tags = &st.live.tags;
    tags.write().expect("lock").insert(TAG.into(), info);
    let got = mails(&st, &set, &server).await;
    assert_eq!(got.len(), 1);
    let subject =
        "Event: PA100100_Stop, Line stands still, going on for 20 min, no reason chosen yet";
    assert!(got[0].starts_with(subject), "{}", got[0]);
    assert!(got[0].contains("https://scada.example.lan/events"));
    assert!(mails(&st, &set, &server).await.is_empty(), "once");

    h.batch_execute("UPDATE event SET ended = began + interval '95 min', reason_id = 1")
        .await
        .expect("over");
    let got = mails(&st, &set, &server).await;
    assert_eq!(got.len(), 1);
    let subject =
        "Event over: PA100100_Stop, Line stands still, lasted 1 h 35 min, reason: Technical: Pump";
    assert!(got[0].starts_with(subject), "{}", got[0]);
    assert!(mails(&st, &set, &server).await.is_empty(), "once");

    let v = body(show(State(st.clone()), headers("engineer")).await).await;
    assert_eq!(v["conditions"], json!([TAG]));
    assert_eq!(v["rules"][0]["events"]["after_min"], json!(15));
    admin
        .batch_execute("DROP SCHEMA mail_event_test CASCADE")
        .await
        .expect("drop");
}
