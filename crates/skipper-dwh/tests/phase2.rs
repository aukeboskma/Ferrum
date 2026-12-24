//! Phase 2 end to end: model context, equipment history, alarm occurrences, time and
//! shifts. Needs PostgreSQL: set SKIPPER_TEST_PG (see skipper-historian's tests).
//! Without it the test is skipped.

use chrono::{DateTime, Duration, NaiveTime, TimeZone, Utc};
use skipper_core::{DataType, Sample, Value};
use skipper_dwh::{set_kind, LoadConfig, Loader, ModelSnapshot};
use skipper_events::{BatchEvent, EventKind, Level};
use skipper_historian::{Historian, HistorianConfig};
use skipper_model::deploy::Model;
use skipper_model::{Attribute, EquipmentLevel, Instance, TagRole, Template};
use std::sync::Arc;
use tokio_postgres::Client;

async fn schema(base: &str, name: &str) -> String {
    let schema = format!("t_{name}_{}", std::process::id());
    let c = skipper_historian::connect(base).await.expect("connect");
    c.batch_execute(&format!(
        "DROP SCHEMA IF EXISTS {schema} CASCADE; CREATE SCHEMA {schema};"
    ))
    .await
    .expect("schema");
    format!("{base} options='-csearch_path={schema}'")
}

fn model(tank_version: (u64, u64, u64)) -> Model {
    let area = Template::new("Area", EquipmentLevel::Area);
    let mut tank = Template::new("Tank", EquipmentLevel::Unit);
    let mut level = Attribute::new("Level", DataType::Real);
    level.role = Some(TagRole::Analog);
    let mut flow = Attribute::new("Flow", DataType::Real);
    flow.role = Some(TagRole::Flow);
    let mut step = Attribute::new("Step", DataType::Int);
    step.role = Some(TagRole::State);
    tank.attributes = vec![level, flow, step];
    let mut valve = Template::new("Valve", EquipmentLevel::ControlModule);
    valve.attributes = vec![Attribute::new("Open", DataType::Bool)];
    let mut t = Instance::new("TA100100", "Tank").in_parent("AR10");
    t.version = semver::Version::new(tank_version.0, tank_version.1, tank_version.2);
    Model {
        templates: vec![area, tank, valve],
        instances: vec![
            Instance::new("AR10", "Area"),
            t,
            Instance::new("XV100101", "Valve").in_parent("TA100100"),
        ],
        devices: vec![],
    }
}

fn event(ts: DateTime<Utc>, level: Level, kind: EventKind, step: Option<i32>) -> BatchEvent {
    BatchEvent {
        ts,
        unit: "TA100100".into(),
        work_id: Some("W1".into()),
        batch_id: "B1".into(),
        level,
        element: step.map(|s| s.to_string()).unwrap_or_else(|| "B1".into()),
        step_no: step,
        event: kind,
        product: Some("P1".into()),
        recipe: None,
        recipe_version: None,
        source: "test".into(),
    }
}

async fn alarm(c: &Client, ts: DateTime<Utc>, tag: &str, event: &str, user: Option<&str>) {
    c.execute(
        "INSERT INTO alarm_event (ts, tag, alarm, event, priority, message, user_name)
         VALUES ($1, $2, 'Hi', $3, 300, 'High', $4)",
        &[&ts, &tag, &event, &user],
    )
    .await
    .expect("alarm event");
}

async fn one<T: for<'a> tokio_postgres::types::FromSql<'a>>(c: &Client, sql: &str) -> T {
    c.query_one(sql, &[]).await.expect(sql).get(0)
}

#[tokio::test]
async fn model_equipment_alarms_and_shifts() {
    let Ok(base) = std::env::var("SKIPPER_TEST_PG") else {
        return;
    };
    let hist_conn = schema(&base, "dwh2_hist").await;
    let dwh_conn = schema(&base, "dwh2_dwh").await;
    // 2026-11-02 20:00 UTC = 21:00 local (CET): the hours run over local midnight.
    let t0 = Utc
        .with_ymd_and_hms(2026, 11, 2, 20, 0, 0)
        .single()
        .expect("t0");

    // History: level, flow and step of the tank, the valve below it, one batch.
    let mut h = skipper_historian::connect(&hist_conn).await.expect("hist");
    skipper_events::schema::migrate(&mut h)
        .await
        .expect("events");
    skipper_alarms::journal::migrate(&mut h)
        .await
        .expect("alarms");
    let historian = Historian::start(HistorianConfig::new(hist_conn.clone()));
    let tag = |n: &str| -> Arc<str> { Arc::from(n) };
    for m in 0..6 * 60 {
        let ts = t0 + Duration::minutes(m);
        historian
            .record_many([
                (tag("TA100100.Level"), Sample::good(Value::Real(50.0), ts)),
                (tag("TA100100.Flow"), Sample::good(Value::Real(10.0), ts)),
                (
                    tag("TA100100.Step"),
                    Sample::good(Value::Int(if m < 60 { 10 } else { 20 }), ts),
                ),
                (
                    tag("XV100101.Open"),
                    Sample::good(Value::Bool(m % 2 == 0), ts),
                ),
            ])
            .await;
    }
    historian.flush().await;
    let b0 = t0 + Duration::minutes(30);
    skipper_events::store::insert(
        &h,
        &[
            event(b0, Level::Batch, EventKind::Start, None),
            event(b0, Level::Step, EventKind::Start, Some(10)),
            event(
                b0 + Duration::hours(1),
                Level::Step,
                EventKind::End,
                Some(10),
            ),
            event(
                b0 + Duration::hours(1),
                Level::Step,
                EventKind::Start,
                Some(20),
            ),
            event(
                b0 + Duration::hours(3),
                Level::Step,
                EventKind::End,
                Some(20),
            ),
            event(b0 + Duration::hours(3), Level::Batch, EventKind::End, None),
        ],
    )
    .await
    .expect("batch events");

    // Alarms: one normal life cycle in the batch, then a chattering alarm with one
    // acknowledgement for all of it, and one that stays open.
    let a0 = t0 + Duration::minutes(45);
    alarm(&h, a0, "TA100100.Level", "raised", None).await;
    alarm(
        &h,
        a0 + Duration::seconds(30),
        "TA100100.Level",
        "acked",
        Some("op1"),
    )
    .await;
    alarm(
        &h,
        a0 + Duration::seconds(90),
        "TA100100.Level",
        "cleared",
        None,
    )
    .await;
    alarm(
        &h,
        a0 + Duration::seconds(90),
        "TA100100.Level",
        "normal",
        None,
    )
    .await;
    let c0 = t0 + Duration::hours(4);
    for i in 0..4 {
        let ts = c0 + Duration::seconds(10 * i);
        alarm(&h, ts, "XV100101.Open", "raised", None).await;
        alarm(
            &h,
            ts + Duration::seconds(2),
            "XV100101.Open",
            "cleared",
            None,
        )
        .await;
    }
    alarm(
        &h,
        c0 + Duration::seconds(50),
        "XV100101.Open",
        "acked",
        Some("op2"),
    )
    .await;
    alarm(
        &h,
        c0 + Duration::seconds(50),
        "XV100101.Open",
        "normal",
        None,
    )
    .await;
    let open_at = t0 + Duration::hours(5);
    alarm(&h, open_at, "TA100100.Flow", "raised", None).await;

    // Data warehouse with a night shift from 22:00 to 06:00 local.
    let mut dwh = skipper_historian::connect(&dwh_conn).await.expect("dwh");
    skipper_dwh::schema::migrate(&mut dwh)
        .await
        .expect("migrate");
    skipper_dwh::time_dim::set_shift(
        &mut dwh,
        "night",
        NaiveTime::from_hms_opt(22, 0, 0).expect("t"),
        NaiveTime::from_hms_opt(6, 0, 0).expect("t"),
        &[1, 2, 3, 4, 5, 6, 7],
        t0 - Duration::days(30),
    )
    .await
    .expect("shift")
    .expect("no overlap");
    let clash = skipper_dwh::time_dim::set_shift(
        &mut dwh,
        "late",
        NaiveTime::from_hms_opt(14, 0, 0).expect("t"),
        NaiveTime::from_hms_opt(23, 0, 0).expect("t"),
        &[1],
        t0 - Duration::days(30),
    )
    .await
    .expect("shift");
    assert!(clash.is_err(), "late overlaps night");

    let hist = skipper_historian::connect(&hist_conn).await.expect("hist");
    let mut loader = Loader::new(hist, dwh, LoadConfig::default())
        .await
        .expect("loader");
    let d = &skipper_historian::connect(&dwh_conn).await.expect("dwh2");

    // 1. The model gives kinds and units; a hand-set kind stays.
    let rep = loader.run_once(t0).await.expect("run 0");
    assert_eq!(rep.alarms, 6, "{rep:?}");
    set_kind(loader.dwh(), "TA100100.Flow", "counter", None)
        .await
        .expect("manual");
    let snap = ModelSnapshot::from_model(&model((1, 0, 0))).expect("snapshot");
    let rep = loader
        .apply_model(&snap, 1, t0 - Duration::days(1))
        .await
        .expect("model");
    assert_eq!(rep.equipment_new, 3);
    let kinds: Vec<(String, String, String, Option<String>)> = d
        .query(
            "SELECT tag_name, kind, kind_source, unit_name FROM dim_tag ORDER BY tag_name",
            &[],
        )
        .await
        .expect("kinds")
        .iter()
        .map(|r| (r.get(0), r.get(1), r.get(2), r.get(3)))
        .collect();
    let unit = Some("TA100100".to_string());
    assert_eq!(
        kinds,
        [
            (
                "TA100100.Flow".into(),
                "counter".into(),
                "manual".into(),
                unit.clone()
            ),
            (
                "TA100100.Level".into(),
                "analog".into(),
                "model".into(),
                unit.clone()
            ),
            (
                "TA100100.Step".into(),
                "state".into(),
                "model".into(),
                unit.clone()
            ),
            (
                "XV100101.Open".into(),
                "digital".into(),
                "model".into(),
                unit.clone()
            ),
        ]
    );
    set_kind(loader.dwh(), "TA100100.Flow", "auto", None)
        .await
        .expect("auto");
    let flow: String = one(
        d,
        "SELECT kind FROM dim_tag WHERE tag_name = 'TA100100.Flow'",
    )
    .await;
    assert_eq!(flow, "flow");

    // 2. Load everything.
    let rep = loader
        .run_once(t0 + Duration::hours(6) + Duration::minutes(10))
        .await
        .expect("run 1");
    assert_eq!(rep.hours, 6, "{rep:?}");
    assert_eq!(rep.alarms, 0, "{rep:?}");

    // Step statistics include the valve below the unit.
    let valve_steps: i64 = one(
        d,
        "SELECT count(*) FROM rpt.batch_step_tag WHERE tag_name = 'XV100101.Open'",
    )
    .await;
    assert_eq!(valve_steps, 2);
    let state_rows: i64 = one(
        d,
        "SELECT count(*) FROM rpt.tag_hour WHERE tag_name = 'TA100100.Step'",
    )
    .await;
    assert_eq!(state_rows, 0, "a state is a dimension");

    // Time and shifts: 21:00 local is no shift, 22:00 to 01:00 (the next day) is night.
    let hours: Vec<(i32, String, Option<String>)> = d
        .query(
            "SELECT hour_of_day, date::text, shift FROM dim_time ORDER BY hour",
            &[],
        )
        .await
        .expect("time")
        .iter()
        .map(|r| (r.get(0), r.get(1), r.get(2)))
        .collect();
    let night = Some("night".to_string());
    assert_eq!(
        hours,
        [
            (21, "2026-11-02".into(), None),
            (22, "2026-11-02".into(), night.clone()),
            (23, "2026-11-02".into(), night.clone()),
            (0, "2026-11-03".into(), night.clone()),
            (1, "2026-11-03".into(), night.clone()),
            (2, "2026-11-03".into(), night.clone()),
        ]
    );
    let r = d
        .query_one(
            "SELECT unit_name, area, shift FROM rpt.tag_hour
              WHERE tag_name = 'XV100101.Open' AND hour = $1",
            &[&(t0 + Duration::hours(3))],
        )
        .await
        .expect("tag hour");
    assert_eq!(
        (
            r.get::<_, Option<String>>(0),
            r.get::<_, Option<String>>(1),
            r.get::<_, Option<String>>(2)
        ),
        (unit.clone(), Some("AR10".into()), night.clone())
    );
    let batches: i64 = one(
        d,
        "SELECT batches FROM rpt.batch_shift WHERE product = 'P1' AND shift IS NULL",
    )
    .await;
    assert_eq!(
        batches, 1,
        "the batch started at 21:30 local, before the night shift"
    );

    // Alarms.
    let first = d
        .query_one(
            "SELECT unit, batch_id, acked_by, unacked_s, active_s, chattering, shared_ack, ended_at IS NOT NULL
               FROM rpt.alarm WHERE tag = 'TA100100.Level'",
            &[],
        )
        .await
        .expect("first alarm");
    assert_eq!(first.get::<_, Option<String>>(0), unit);
    assert_eq!(first.get::<_, Option<String>>(1).as_deref(), Some("B1"));
    assert_eq!(first.get::<_, Option<String>>(2).as_deref(), Some("op1"));
    assert_eq!(first.get::<_, Option<f32>>(3), Some(30.0));
    assert_eq!(first.get::<_, Option<f32>>(4), Some(90.0));
    assert!(!first.get::<_, bool>(5) && !first.get::<_, bool>(6) && first.get::<_, bool>(7));
    let chatter: Vec<(bool, bool, Option<String>)> = d
        .query(
            "SELECT chattering, shared_ack, batch_id FROM rpt.alarm
              WHERE tag = 'XV100101.Open' ORDER BY raised_at",
            &[],
        )
        .await
        .expect("chatter")
        .iter()
        .map(|r| (r.get(0), r.get(1), r.get(2)))
        .collect();
    assert_eq!(
        chatter,
        [
            (false, true, None),
            (false, true, None),
            (false, true, None),
            (true, true, None),
        ],
        "the fourth within a minute chatters; one acknowledgement for all; after the batch"
    );
    let kpi = d
        .query_one(
            "SELECT raised, peak_10min, standing, chattering FROM rpt.alarm_kpi_hour
              WHERE unit = 'TA100100' AND hour = $1",
            &[&(t0 + Duration::hours(4))],
        )
        .await
        .expect("kpi");
    assert_eq!(
        (
            kpi.get::<_, i64>(0),
            kpi.get::<_, i64>(1),
            kpi.get::<_, i64>(2),
            kpi.get::<_, i64>(3)
        ),
        (4, 4, 0, 1)
    );
    let standing: i64 = d
        .query_one(
            "SELECT standing FROM rpt.alarm_kpi_hour WHERE unit = 'TA100100' AND hour = $1",
            &[&(t0 + Duration::hours(5))],
        )
        .await
        .expect("standing")
        .get(0);
    assert_eq!(standing, 1);

    // 3. The open alarm is acknowledged and cleared later: the next run updates it.
    alarm(
        &h,
        open_at + Duration::minutes(70),
        "TA100100.Flow",
        "acked",
        Some("op3"),
    )
    .await;
    alarm(
        &h,
        open_at + Duration::minutes(71),
        "TA100100.Flow",
        "cleared",
        None,
    )
    .await;
    alarm(
        &h,
        open_at + Duration::minutes(71),
        "TA100100.Flow",
        "normal",
        None,
    )
    .await;
    let rep = loader
        .run_once(t0 + Duration::hours(6) + Duration::minutes(11))
        .await
        .expect("run 2");
    assert_eq!(rep.alarms, 1, "{rep:?}");
    let r = d
        .query_one(
            "SELECT acked_by, unacked_s, ended_at FROM fact_alarm WHERE tag = 'TA100100.Flow'",
            &[],
        )
        .await
        .expect("updated");
    assert_eq!(r.get::<_, Option<String>>(0).as_deref(), Some("op3"));
    assert_eq!(r.get::<_, Option<f32>>(1), Some(4200.0));
    assert!(r.get::<_, Option<DateTime<Utc>>>(2).is_some());

    // 4. A new version of the tank: its old row is closed, a new one added.
    let rep = loader
        .apply_model(
            &ModelSnapshot::from_model(&model((1, 1, 0))).expect("snapshot"),
            2,
            t0 + Duration::hours(7),
        )
        .await
        .expect("model 2");
    assert_eq!((rep.equipment_new, rep.equipment_closed), (1, 1));
    let versions: Vec<(String, bool)> = d
        .query(
            "SELECT version, valid_to IS NULL FROM dim_equipment WHERE name = 'TA100100' ORDER BY valid_from",
            &[],
        )
        .await
        .expect("versions")
        .iter()
        .map(|r| (r.get(0), r.get(1)))
        .collect();
    assert_eq!(versions, [("1.0.0".into(), false), ("1.1.0".into(), true)]);
    let current: i64 = one(d, "SELECT count(*) FROM rpt.equipment").await;
    assert_eq!(current, 3);

    // 5. Loading again changes nothing.
    let counts = "SELECT (SELECT count(*) FROM fact_alarm) * 1000000 + (SELECT count(*) FROM fact_tag_1h) * 1000
                        + (SELECT count(*) FROM dim_time)";
    let before: i64 = one(d, counts).await;
    let rep = loader
        .run_once(t0 + Duration::hours(6) + Duration::minutes(12))
        .await
        .expect("run 3");
    assert_eq!((rep.hours, rep.alarms, rep.events), (0, 0, 0), "{rep:?}");
    let after: i64 = one(d, counts).await;
    assert_eq!(before, after);
}
