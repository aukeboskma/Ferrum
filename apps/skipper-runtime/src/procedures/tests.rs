use super::*;
use crate::api::{ObjectInfo, TagInfo};
use crate::scripts::{ScriptEvent, ScriptHost};
use crate::test_support::state;
use axum::extract::State;
use serde_json::from_value;
use skipper_core::{DataType, Value};
use skipper_driver::TagUpdate;
use start::Starts;
use tokio::sync::mpsc;

/// Objects `PL100100` and `PL100200` of template `Line`, with tags and a database `ERP`.
fn plant(live: &Arc<Live>, sql: Json) -> Vec<ObjectInfo> {
    let mut tags = Vec::new();
    let mut objects = Vec::new();
    for o in ["PL100100", "PL100200"] {
        for a in ["State", "BatchId", "Kg"] {
            tags.push(TagInfo {
                name: format!("{o}.{a}"),
                device: "PLC1".into(),
                address: String::new(),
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
                alarms: Vec::new(),
                role: None,
            });
        }
        objects.push(ObjectInfo {
            name: o.into(),
            template: "SpecialLine".into(),
            templates: vec!["SpecialLine".into(), "Line".into()],
            template_version: "1.0.0".into(),
            version: "1.0.0".into(),
            parent: None,
            level: String::new(),
            description: String::new(),
            description_i18n: Default::default(),
        });
    }
    let source: SqlSettings = from_value(sql).expect("settings");
    Source::Sql(source.clone()).check().expect("settings");
    let d = DeviceConfig {
        name: "ERP".into(),
        link: Link::Fetch(Source::Sql(source.clone())),
        groups: Vec::new(),
    };
    live.procedures.install(std::slice::from_ref(&d));
    let handle = crate::fetch::spawn("ERP", &Source::Sql(source), Vec::new());
    live.install(tags, &[("ERP".into(), handle)], None);
    *live.objects.write().expect("objects") = objects.clone();
    objects
}

fn put(live: &Live, values: &[(&str, Value)]) {
    let now = chrono::Utc::now();
    let one = |(t, v): &(&str, Value)| TagUpdate {
        device: "PLC1".into(),
        tag: (*t).into(),
        sample: Sample::good(v.clone(), now),
    };
    live.apply(Arc::new(values.iter().map(one).collect()));
}

fn text(s: &str) -> Value {
    Value::String(s.into())
}

fn call(procedure: &str, object: Option<&str>, values: Json) -> Call {
    Call {
        procedure: procedure.into(),
        object: object.map(str::to_string),
        values: from_value(values).expect("values"),
        by: "engineer".into(),
    }
}

#[tokio::test]
async fn values_come_from_tags_and_from_who_starts_it() {
    let live = Live::new(false);
    plant(
        &live,
        json!({ "server": "postgres", "address": "127.0.0.1:1", "database": "x", "user": "x", "password": "x",
            "requests": [
                { "name": "report", "text": "SELECT {me}, {me.BatchId}, {me.Kg?}, {PL100200.State}, {reason}, {more?}", "run": {} },
                { "name": "polled", "text": "SELECT 1" },
            ] }),
    );
    assert_eq!(live.procedures.all().len(), 1);
    let p = live.procedures.get("ERP.report").expect("there");
    let find = |object: Option<&str>, values: Json| {
        let mut c = call("ERP.report", object, values);
        fill(&live, &p.name, &p.params(), &mut c).map(|()| json!(c.values))
    };
    let e = find(Some("PL100100"), json!({ "reason": "x" })).expect_err("no values yet");
    assert!(e.again && e.error.contains("PL100100.BatchId"), "{e:?}");
    put(
        &live,
        &[
            ("PL100100.BatchId", text("B'1")),
            ("PL100200.State", Value::Int(5)),
        ],
    );
    let got = find(
        Some("PL100100"),
        json!({ "reason": { "tag": "PL100200.State" } }),
    );
    let want = json!({ "me": "PL100100", "me.BatchId": "B'1", "me.Kg": null, "PL100200.State": 5, "reason": 5, "more": null });
    assert_eq!(got, Ok(want));
    for (object, values, part) in [
        (None, json!({ "reason": 1 }), "needs an object"),
        (Some("PL100100"), json!({}), "`reason` has no value"),
        (
            Some("PL100100"),
            json!({ "reason": null }),
            "`reason` has no value",
        ),
        (Some("PL100100"), json!({ "reason": [1] }), "`reason`"),
        (
            Some("PL100100"),
            json!({ "reason": { "tag": "PL1.X" } }),
            "no tag `PL1.X`",
        ),
    ] {
        let e = find(object, values).expect_err(part);
        assert!(e.error.contains(part) && !e.again, "{e:?}");
    }
    assert!(p
        .check_given(&from_value(json!({ "me.BatchId": 1 })).expect("map"))
        .is_err());

    // Never from a simulation, and not from a standby server.
    let mut c = call("ERP.report", Some("PL100100"), json!({ "reason": "x" }));
    *live.role.write().expect("role") = "standby";
    let e = run(&live, &mut c).await.expect_err("standby");
    assert_eq!(e.status, 503);
    let simulation = Live::new(true);
    simulation.procedures.install(&[DeviceConfig {
        name: "ERP".into(),
        link: Link::Fetch(Source::Sql(SqlSettings {
            requests: vec![
                from_value(json!({ "name": "report", "text": "SELECT 1", "run": {} }))
                    .expect("request"),
            ],
            ..Default::default()
        })),
        groups: Vec::new(),
    }]);
    let e = run(&simulation, &mut call("ERP.report", None, json!({}))).await;
    assert_eq!(e.expect_err("simulation").status, 409);
}

/// A port that passes everything on to the database once `open` is set.
async fn port(to: String, open: Arc<std::sync::atomic::AtomicBool>) -> String {
    let l = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("port");
    let at = l.local_addr().expect("address").to_string();
    tokio::spawn(async move {
        while let Ok((mut a, _)) = l.accept().await {
            if !open.load(std::sync::atomic::Ordering::Relaxed) {
                continue;
            }
            let to = to.clone();
            tokio::spawn(async move {
                let mut b = tokio::net::TcpStream::connect(to).await?;
                tokio::io::copy_bidirectional(&mut a, &mut b).await
            });
        }
    });
    at
}

/// Needs SKIPPER_TEST_PG; skipped otherwise.
#[tokio::test]
async fn starts_by_itself_by_a_script_and_by_a_person() {
    let Ok(conn) = std::env::var("SKIPPER_TEST_PG") else {
        eprintln!("SKIPPER_TEST_PG not set, skipping");
        return;
    };
    let db = skipper_historian::connect(&conn).await.expect("connect");
    db.batch_execute(
        "DROP SCHEMA IF EXISTS t_procedures CASCADE; CREATE SCHEMA t_procedures;
         CREATE TABLE t_procedures.log (id serial, line text, batch text, why text, kg float8)",
    )
    .await
    .expect("schema");
    let word = |key: &str| {
        let mut w = conn.split_whitespace().filter_map(|p| p.split_once('='));
        w.find(|(k, _)| *k == key)
            .map(|(_, v)| v.to_string())
            .unwrap_or_default()
    };
    let port_no = Some(word("port")).filter(|p| !p.is_empty());
    let to = format!(
        "{}:{}",
        word("host"),
        port_no.unwrap_or_else(|| "5432".into())
    );
    let open = Arc::new(std::sync::atomic::AtomicBool::new(true));
    let address = port(to, open.clone()).await;
    let insert = "INSERT INTO t_procedures.log (line, batch, why, kg) VALUES ({me}, {me.BatchId}, {why}, {me.Kg?}) RETURNING id, why";
    let live = Live::new(false);
    let objects = plant(
        &live,
        json!({ "server": "postgres", "address": address, "database": word("dbname"), "user": word("user"),
            "password": word("password"), "tls": "off", "timeout_ms": 1000, "requests": [
            { "name": "log", "text": insert, "run": { "writes": true, "confirm": "confirm", "start": [
                { "on": "change", "tag": "me.State", "for": "Line", "with": { "why": "{me.State}" } },
                { "on": "true", "condition": "me.Kg > 80", "for": "PL100100", "with": { "why": "'0012'" }, "wait_ms": 50 },
            ] } },
            { "name": "undone", "text": insert, "run": {} },
        ] }),
    );
    put(
        &live,
        &[
            ("PL100100.State", Value::Int(1)),
            ("PL100100.BatchId", text("B1")),
            ("PL100100.Kg", Value::Real(10.0)),
            ("PL100200.State", Value::Int(1)),
        ],
    );
    let starts = Starts::spawn(&live, &objects, chrono_tz::UTC).expect("starts");
    let seen = |n: usize| {
        let db = &db;
        async move {
            let q = "SELECT concat_ws(' ', line, batch, why, kg) FROM t_procedures.log ORDER BY id";
            for _ in 0..100 {
                let rows = db.query(q, &[]).await.expect("rows");
                if rows.len() >= n {
                    return rows.iter().map(|r| r.get(0)).collect::<Vec<String>>();
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            panic!("not {n} rows")
        }
    };
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(seen(0).await, Vec::<String>::new(), "nothing changed yet");

    put(&live, &[("PL100100.State", Value::Int(2))]);
    assert_eq!(seen(1).await, ["PL100100 B1 2 10"]);
    // The same value again is no change. The condition: only when it becomes true.
    put(&live, &[("PL100100.State", Value::Int(2))]);
    put(&live, &[("PL100100.Kg", Value::Real(81.0))]);
    assert_eq!(seen(2).await[1], "PL100100 B1 0012 81");
    put(&live, &[("PL100100.Kg", Value::Real(82.0))]);
    // The batch of this one comes a bit later.
    put(&live, &[("PL100200.State", Value::Int(2))]);
    tokio::time::sleep(Duration::from_millis(400)).await;
    put(&live, &[("PL100200.BatchId", text("B2"))]);
    assert_eq!(seen(3).await[2], "PL100200 B2 2");

    // Without a connection it waits, with the values of then and in the same order.
    open.store(false, std::sync::atomic::Ordering::Relaxed);
    put(&live, &[("PL100100.State", Value::Int(3))]);
    put(&live, &[("PL100100.State", Value::Int(4))]);
    tokio::time::sleep(Duration::from_millis(300)).await;
    put(&live, &[("PL100100.BatchId", text("B9"))]);
    open.store(true, std::sync::atomic::Ordering::Relaxed);
    assert_eq!(seen(5).await[3..], ["PL100100 B1 3 82", "PL100100 B1 4 82"]);

    // A change while no server ran still starts it, once.
    starts.stop().await;
    put(&live, &[("PL100100.State", Value::Int(5))]);
    let starts = Starts::spawn(&live, &objects, chrono_tz::UTC).expect("starts");
    assert_eq!(seen(6).await[5], "PL100100 B9 5 82");
    starts.stop().await;

    // Without permission to change data everything is undone, but the answer is there.
    let mut c = call("ERP.undone", Some("PL100100"), json!({ "why": "test" }));
    let a = run(&live, &mut c).await.expect("answer");
    assert_eq!(a.rows[0][1], "test");

    let code = r#"
rows = run("ERP.log", why=me.State)
me.Out = rows[0]["why"]
try:
    run("ERP.log", batch=1)
except ProcedureError as e:
    me.Error = str(e)
run("ERP.log", object="PL100200", why="later", wait=False)
"#;
    let templates: Vec<skipper_model::Template> = from_value(json!([{
        "name": "Line", "level": "unit", "version": "0.1.0",
        "attributes": [{ "name": "State", "data_type": "INT" }],
        "scripts": [{ "name": "Report", "code": code, "timeout_ms": 2000,
            "trigger": { "on": "change", "attribute": "State" } }],
    }]))
    .expect("template");
    let instances: Vec<skipper_model::Instance> =
        from_value(json!([{ "name": "PL100100", "template": "Line" }])).expect("instance");
    let model = skipper_model::Resolver::new(&templates, &instances).expect("model");
    let scripts = model.all_scripts().expect("scripts");
    let (tx, mut rx) = mpsc::channel(256);
    let host = ScriptHost::spawn("python3".into(), scripts, live.clone(), tx);
    let mut written = Vec::new();
    while written.len() < 2 {
        let e = tokio::time::timeout(Duration::from_secs(10), rx.recv()).await;
        match e.expect("in time").expect("event") {
            ScriptEvent::Write { tag, value, .. } => written.push((tag, value)),
            ScriptEvent::Error { msg, .. } => panic!("{msg}"),
            _ => {}
        }
    }
    assert_eq!(written[0], ("PL100100.Out".into(), json!("5")));
    let no = "ERP.log has no value `batch`";
    assert_eq!(written[1], ("PL100100.Error".into(), json!(no)));
    assert_eq!(
        seen(8).await[6..],
        ["PL100100 B9 5 82", "PL100200 B2 later"]
    );
    host.shutdown().await;

    // From a screen: confirmation first, then with the values that the operator gave.
    let mut st = state(String::new());
    Arc::get_mut(&mut st).expect("one owner").live = live.clone();
    let ask = |user: &str, body: Json| {
        let (st, headers) = (st.clone(), crate::test_support::headers(user));
        async move {
            let r = api::start(
                State(st),
                headers,
                axum::Json(from_value(body).expect("body")),
            )
            .await;
            let status = r.status().as_u16();
            let b = axum::body::to_bytes(r.into_body(), 100_000)
                .await
                .expect("body");
            (status, String::from_utf8_lossy(&b).into_owned())
        }
    };
    let body = |o: &str, v: Json, confirmed: bool| json!({ "procedure": "ERP.log", "object": o, "values": v, "confirmed": confirmed });
    let why = json!({ "why": "button" });
    let r = ask("viewer", body("PL100100", why.clone(), true)).await;
    assert_eq!(r.0, 403, "{r:?}");
    let r = ask("engineer", body("PL100100", why.clone(), false)).await;
    assert_eq!(r.0, 428, "{r:?}");
    let r = ask("engineer", body("PL1", why.clone(), true)).await;
    assert_eq!(r.0, 400, "{r:?}");
    // A person cannot pretend what a tag is.
    let r = ask(
        "engineer",
        body("PL100100", json!({ "me.BatchId": "x" }), true),
    )
    .await;
    assert_eq!(r.0, 400, "{r:?}");
    let r = ask("engineer", body("PL100100", why, true)).await;
    assert_eq!(r.0, 200, "{r:?}");
    assert_eq!(seen(9).await[8], "PL100100 B9 button 82");
}
