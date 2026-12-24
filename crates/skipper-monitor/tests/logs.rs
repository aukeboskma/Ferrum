//! Needs SKIPPER_TEST_PG; skipped otherwise.
use chrono::{DateTime, TimeDelta, Utc};
use skipper_monitor::logs::{self, Filter, Line, Position};

fn line(ts: DateTime<Utc>, source: &str, priority: i16, message: &str) -> Line {
    Line {
        ts,
        source: source.into(),
        priority,
        pid: Some(1),
        message: message.into(),
    }
}

#[tokio::test]
async fn lines_of_all_machines() {
    let Ok(base) = std::env::var("SKIPPER_TEST_PG") else {
        return;
    };
    let schema = format!("logs_{}", std::process::id());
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

    let now = DateTime::from_timestamp_micros(Utc::now().timestamp_micros()).expect("time");
    let ago = |s| now - TimeDelta::seconds(s);
    let at = Position {
        cursor: Some("s=1;i=4".into()),
        last_ts: Some(now),
    };
    assert_eq!(
        logs::position(&c, "plc-1a").await.expect("position"),
        Position::default()
    );
    let a = [
        line(ago(40 * 86400), "sudo", 6, "long ago"),
        line(ago(20), "skipper-runtime", 6, "scan 100% ready"),
        // The same moment: their order stays.
        line(ago(10), "skipper-runtime", 4, "Lease renewal is slow"),
        line(ago(10), "skipper-runtime", 3, "lease lost"),
    ];
    logs::write(&mut c, "plc-1a", &a, &at, None)
        .await
        .expect("write");
    let b = [line(ago(15), "postgresql", 3, "no lease here")];
    logs::write(&mut c, "conf-1", &b, &at, None)
        .await
        .expect("write");
    assert_eq!(logs::position(&c, "plc-1a").await.expect("position"), at);

    let all = Filter {
        limit: 100,
        ..Default::default()
    };
    let c = &c;
    let read = |f: Filter| async move {
        let v = logs::read(c, &f).await.expect("read");
        v.as_array().cloned().unwrap_or_default()
    };
    let texts = |v: &[serde_json::Value]| -> Vec<String> {
        v.iter()
            .map(|l| l["message"].as_str().unwrap_or("").to_string())
            .collect()
    };
    let everything = read(all.clone()).await;
    assert_eq!(
        texts(&everything),
        [
            "lease lost",
            "Lease renewal is slow",
            "no lease here",
            "scan 100% ready",
            "long ago"
        ]
    );
    let f = |change: fn(&mut Filter)| {
        let mut f = all.clone();
        change(&mut f);
        read(f)
    };
    let bad = f(|f| f.priority = Some(3)).await;
    assert_eq!(texts(&bad), ["lease lost", "no lease here"]);
    let one = f(|f| f.node = Some("conf-1".into())).await;
    assert_eq!(texts(&one), ["no lease here"]);
    let found = f(|f| f.text = Some("LEASE -lost -\"no lease\"".into())).await;
    assert_eq!(texts(&found), ["Lease renewal is slow"]);
    assert_eq!(f(|f| f.text = Some("100% ready".into())).await.len(), 1);
    assert_eq!(f(|f| f.text = Some("1%0".into())).await.len(), 0);
    let mut period = all.clone();
    (period.from, period.to) = (Some(ago(15)), Some(ago(10)));
    assert_eq!(texts(&read(period).await), ["no lease here"]);

    // Page by page gives every line once, also within one moment.
    let (mut seen, mut before) = (Vec::new(), None);
    loop {
        let page = read(Filter {
            before,
            limit: 1,
            ..Default::default()
        })
        .await;
        let Some(l) = page.first() else { break };
        let ts = l["ts"].as_str().and_then(|t| t.parse().ok()).expect("ts");
        before = Some((ts, l["id"].as_i64().expect("id")));
        seen.push(l.clone());
    }
    assert_eq!(seen, everything);

    logs::purge(c, "plc-1a", 14, 2).await.expect("purge");
    assert_eq!(
        texts(&read(all.clone()).await),
        ["lease lost", "Lease renewal is slow", "no lease here"]
    );
    let s = logs::sources(c).await.expect("sources");
    assert_eq!(s["sources"].as_array().map(Vec::len), Some(2));
    assert_eq!(s["nodes"][0]["node"], "conf-1");
    assert_eq!(s["nodes"][0]["sends"], true);
    c.batch_execute(&format!("DROP SCHEMA {schema} CASCADE"))
        .await
        .expect("drop");
}
