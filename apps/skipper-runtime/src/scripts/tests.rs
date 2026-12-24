//! What a script can do, with the real script host.

use super::*;
use skipper_core::quality::BadReason;
use skipper_core::{DataType, Quality, Sample, Value};
use skipper_s7::TagUpdate;

fn script(id: &str, code: &str) -> ResolvedScript {
    ResolvedScript {
        id: id.into(),
        instance: id.split('.').next().unwrap_or_default().into(),
        code: code.into(),
        interval_ms: None,
        on_change: Some("T1.Go".into()),
        on_start: false,
        clock: None,
        shared: false,
        version: String::new(),
        timeout_ms: 1000,
    }
}

fn shared(name: &str, code: &str) -> ResolvedScript {
    ResolvedScript {
        shared: true,
        on_change: None,
        instance: String::new(),
        ..script(&format!("shared.{name}"), code)
    }
}

fn set(live: &Live, tag: &str, value: Value, quality: Quality) {
    let sample = match quality {
        Quality::Good => Sample::good(value, chrono::Utc::now()),
        q => Sample::bad(Some(value), q, chrono::Utc::now()),
    };
    live.apply(Arc::new(vec![TagUpdate {
        device: "PLC1".into(),
        tag: tag.into(),
        sample,
    }]));
}

/// Start the scripts, and give everything they log until `count` runs ended.
async fn logged(live: &Arc<Live>, scripts: Vec<ResolvedScript>, count: usize) -> Vec<String> {
    let (tx, mut rx) = mpsc::channel(256);
    set(live, "T1.Go", Value::Int(1), Quality::Good);
    let host = ScriptHost::spawn("python3".into(), scripts, live.clone(), tx);
    let mut out = Vec::new();
    let mut ended = 0;
    let all = tokio::time::timeout(Duration::from_secs(20), async {
        while ended < count {
            match rx.recv().await {
                Some(ScriptEvent::Log { msg, .. }) => out.push(msg),
                Some(ScriptEvent::Done { .. }) => ended += 1,
                Some(ScriptEvent::Error { msg, line, .. }) => {
                    out.push(format!("line {}: {msg}", line.unwrap_or(0)));
                    ended += 1;
                }
                Some(ScriptEvent::Loaded { errors, .. }) => {
                    out.extend(errors.into_iter().map(|(id, e)| format!("{id}: {e}")));
                }
                Some(_) => {}
                None => break,
            }
        }
    });
    let done = all.await;
    host.shutdown().await;
    assert!(done.is_ok(), "only {out:?}");
    out
}

#[tokio::test]
async fn sees_how_good_a_value_is() {
    let live = Live::new(false);
    set(&live, "T1.PV", Value::Int(5), Quality::Good);
    let lost = Quality::Bad(BadReason::NotConnected);
    set(&live, "T2.PV", Value::Int(7), lost);
    let code = "log(quality('PV'), quality('T2.PV'), quality('T3.PV'))\n\
                log(is_good('PV'), is_good('PV', 'T2.PV'), tag('T2.PV'), me.PV + 1)";
    let out = logged(&live, vec![script("T1.Look", code)], 1).await;
    assert_eq!(out, ["good not_connected initial", "True False 7 6"]);
    // And good again.
    let (tx, mut rx) = mpsc::channel(256);
    let list = vec![script("T1.Look", "log(quality('T2.PV'))")];
    let live = Live::new(false);
    set(&live, "T2.PV", Value::Int(7), lost);
    let host = ScriptHost::spawn("python3".into(), list, live.clone(), tx);
    while !matches!(rx.recv().await, Some(ScriptEvent::Loaded { .. })) {}
    tokio::time::sleep(Duration::from_millis(200)).await;
    set(&live, "T2.PV", Value::Int(7), Quality::Good);
    set(&live, "T1.Go", Value::Int(2), Quality::Good);
    let log = async {
        loop {
            if let Some(ScriptEvent::Log { msg, .. }) = rx.recv().await {
                return msg;
            }
        }
    };
    let msg = tokio::time::timeout(Duration::from_secs(10), log).await;
    assert_eq!(msg, Ok("good".to_string()));
    host.shutdown().await;
}

#[tokio::test]
async fn shares_functions() {
    let live = Live::new(false);
    set(&live, "T1.PV", Value::Real(2.0), Quality::Good);
    let list = vec![
        shared(
            "Dosing",
            "from shared.Units import KILO\n\
             def dose(tank):\n    log('for', tank)\n    return tag('T1.PV') * KILO\n\
             def broken():\n    return 1 / 0",
        ),
        shared("Units", "KILO = 1000"),
        shared("Wrong", "def ("),
        script(
            "T1.A",
            "from shared.Dosing import dose\nlog(dose('T1'), quality('PV'))",
        ),
        script("T1.B", "import shared.Dosing\n\nshared.Dosing.broken()"),
        script("T1.C", "from shared import Wrong"),
        script("T1.D", "from shared import Nope"),
    ];
    let mut out = logged(&live, list, 4).await;
    out.sort();
    assert!(out[0].starts_with("2000.0 good"), "{out:?}");
    assert_eq!(out[1], "for T1");
    let broken = "ZeroDivisionError: division by zero (in shared.Dosing, line 6: return 1 / 0)";
    assert!(out.contains(&format!("line 3: {broken}")), "{out:?}");
    let has = |text: &str| out.iter().any(|l| l.contains(text));
    assert!(has("shared.Wrong: line 1"), "{out:?}");
    assert!(has("shared.Wrong does not compile: line 1"), "{out:?}");
    assert!(has("cannot import name 'Nope'"), "{out:?}");
}

#[tokio::test]
async fn starts_at_a_time() {
    let live = Live::new(false);
    let now = clock::now() + chrono::Duration::seconds(3);
    let at = chrono::Timelike::num_seconds_from_midnight(&now);
    let mut s = script("T1.Shift", "log('shift')");
    s.on_change = None;
    s.clock = Some(skipper_model::script::Clock {
        at: vec![at],
        days: Vec::new(),
    });
    assert_eq!(logged(&live, vec![s], 1).await, ["shift"]);
}

/// Needs SKIPPER_TEST_PG; skipped otherwise.
#[tokio::test]
async fn reads_the_history() {
    let Ok(base) = std::env::var("SKIPPER_TEST_PG") else {
        return;
    };
    let schema = format!("sh_{}", std::process::id());
    let c = skipper_historian::connect(&base).await.expect("connect");
    let sql = format!("DROP SCHEMA IF EXISTS {schema} CASCADE; CREATE SCHEMA {schema};");
    c.batch_execute(&sql).await.expect("schema");
    let conn = format!("{base} options='-csearch_path={schema}'");
    let live = Live::new(false);
    live.script_memory.persist(&conn, "a", false);
    let tag = |name: &str, historize| crate::api::TagInfo {
        name: name.into(),
        device: "PLC1".into(),
        address: String::new(),
        data_type: DataType::Int,
        writable: false,
        internal: false,
        sim_only: false,
        operate: None,
        historize,
        publish: false,
        parameter: false,
        unit: None,
        description: String::new(),
        description_i18n: Default::default(),
        alarms: Vec::new(),
        role: None,
    };
    live.install(vec![tag("T1.PV", true), tag("T1.Off", false)], &[], None);
    let h =
        skipper_historian::Historian::start(skipper_historian::HistorianConfig::new(conn.clone()));
    let start: chrono::DateTime<chrono::Utc> = "2026-12-24T05:00:00Z".parse().expect("time");
    for (min, v) in [(-30, 10), (60, 20), (120, 40)] {
        let ts = start + chrono::Duration::minutes(min);
        h.record_many(vec![(Arc::from("T1.PV"), Sample::good(Value::Int(v), ts))])
            .await;
    }
    let written = async {
        while h.stats().borrow().written < 3 {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(20), written)
        .await
        .expect("written");
    // 06:00 to 09:00 on the clock of the plant.
    let code = "p = dict(start='2026-12-24T06:00', end='2026-12-24T09:00')\n\
        for x in history('PV', **p): log(x.time.strftime('%H:%M'), x.value, x.good)\n\
        s = history_stats('T1.PV', **p)\n\
        log(round(s.average, 3), s.minimum, s.maximum, s.increase)\n\
        try:\n    history('Off', hours=1)\nexcept HistoryError as e:\n    log(e)\n\
        history('PV', limit=1, **p)";
    let out = logged(&live, vec![script("T1.Past", code)], 1).await;
    let drop = format!("DROP SCHEMA {schema} CASCADE");
    let want = [
        "06:00 10 True",
        "07:00 20 True",
        "08:00 40 True",
        "23.333 10.0 40.0 30.0",
        "`T1.Off` is not logged",
        "line 9: HistoryError: `T1.PV` has more than 1 values in this period: ask a shorter one",
    ];
    assert_eq!(out, want);
    let _ = c.batch_execute(&drop).await;
}
