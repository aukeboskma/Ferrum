//! End-to-end: simulated plant -> historian -> data warehouse.
//! Needs PostgreSQL: set SKIPPER_TEST_PG (see skipper-historian's tests).
//! Without it the test is skipped.

use chrono::{DateTime, Duration, TimeZone, Utc};
use skipper_core::{Sample, Value};
use skipper_dwh::{set_kind, LoadConfig, Loader};
use skipper_historian::{Historian, HistorianConfig};
use skipper_sim::{Plant, PlantConfig};
use std::sync::Arc;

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

/// Time-weighted average computed in SQL, independent of the Rust code.
async fn sql_twa(
    c: &tokio_postgres::Client,
    tag: &str,
    h0: DateTime<Utc>,
    h1: DateTime<Utc>,
) -> f64 {
    c.query_one(
        "WITH s AS (
             SELECT ts, value_num FROM sample JOIN tag ON tag.id = sample.tag_id
              WHERE tag.name = $1 AND ts < $3
                AND ts >= (SELECT max(ts) FROM sample JOIN tag ON tag.id = sample.tag_id
                            WHERE tag.name = $1 AND ts <= $2)),
         seg AS (
             SELECT value_num,
                    greatest(ts, $2) AS a,
                    least(coalesce(lead(ts) OVER (ORDER BY ts), $3), $3) AS b
               FROM s)
         SELECT sum(value_num * extract(epoch FROM b - a)) / sum(extract(epoch FROM b - a))
           FROM seg WHERE b > a",
        &[&tag, &h0, &h1],
    )
    .await
    .expect("sql twa")
    .get::<_, f64>(0)
}

#[tokio::test]
async fn simulated_plant_into_warehouse() {
    let Ok(base) = std::env::var("SKIPPER_TEST_PG") else {
        return;
    };
    let hist_conn = schema(&base, "dwh_hist").await;
    let dwh_conn = schema(&base, "dwh_dwh").await;

    // 1. Six hours of plant history.
    let t0 = Utc
        .with_ymd_and_hms(2026, 11, 2, 0, 0, 0)
        .single()
        .expect("t0");
    let mut plant = Plant::new(PlantConfig {
        seed: 3,
        extra_tags: 20,
        ..Default::default()
    });
    let mut events_db = skipper_historian::connect(&hist_conn)
        .await
        .expect("connect");
    skipper_events::schema::migrate(&mut events_db)
        .await
        .expect("events schema");
    let mut cfg = HistorianConfig::new(hist_conn.clone());
    cfg.late_after = std::time::Duration::from_secs(100 * 365 * 24 * 3600);
    let historian = Historian::start(cfg);
    let mut events = Vec::new();
    for s in 1..=6 * 3600 {
        let (out, ev) = plant.tick(t0 + Duration::seconds(s), 1.0);
        historian.record_many(out).await;
        events.extend(ev);
    }
    historian.flush().await;
    skipper_events::store::insert(&events_db, &events)
        .await
        .expect("events");

    // 2. Loader: first run only learns the tags; then the kinds are set.
    let hist = skipper_historian::connect(&hist_conn).await.expect("hist");
    let dwh = skipper_historian::connect(&dwh_conn).await.expect("dwh");
    let mut loader = Loader::new(hist, dwh, LoadConfig::default())
        .await
        .expect("loader");
    let rep = loader.run_once(t0).await.expect("run 0");
    assert_eq!(rep.new_tags, plant.tags().len());
    assert_eq!(rep.hours, 0);
    assert_eq!(rep.events, events.len());
    for t in plant.tags() {
        let minute = t.name.ends_with(".TT.PV");
        set_kind(loader.dwh(), &t.name, t.kind.as_str(), Some(minute))
            .await
            .expect("kind");
    }

    // 3. Load the six hours.
    let rep = loader
        .run_once(t0 + Duration::hours(6) + Duration::minutes(10))
        .await
        .expect("run 1");
    assert_eq!(rep.hours, 6, "{rep:?}");
    assert_eq!(rep.hours_behind, 0);
    assert!(rep.steps_with_stats > 10, "{rep:?}");
    let d = &skipper_historian::connect(&dwh_conn).await.expect("dwh2");

    let facts = plant
        .tags()
        .iter()
        .filter(|t| !matches!(t.kind.as_str(), "state" | "identity"))
        .count() as i64;
    let rows: i64 = d
        .query_one("SELECT count(*) FROM fact_tag_1h", &[])
        .await
        .expect("count")
        .get(0);
    assert_eq!(
        rows,
        6 * facts,
        "every fact tag has a row every hour, also without samples"
    );
    let dims: i64 = d
        .query_one(
            "SELECT count(*) FROM fact_tag_1h JOIN dim_tag USING (tag_key) WHERE role = 'dimension'",
            &[],
        )
        .await
        .expect("dims")
        .get(0);
    assert_eq!(dims, 0, "dimensions are never aggregated");
    let minutes: i64 = d
        .query_one("SELECT count(*) FROM fact_tag_1m", &[])
        .await
        .expect("mins")
        .get(0);
    assert_eq!(
        minutes,
        6 * 60 * 3,
        "minute detail for the three temperatures"
    );

    // 4. The time-weighted averages agree with an independent SQL computation.
    let hist = skipper_historian::connect(&hist_conn).await.expect("hist");
    for (tag, hh) in [("FT01.TT.PV", 2), ("PA01.FT.PV", 3), ("FT02.LT.PV", 4)] {
        let h0 = t0 + Duration::hours(hh);
        let expected = sql_twa(&hist, tag, h0, h0 + Duration::hours(1)).await;
        let got: f64 = d
            .query_one(
                "SELECT avg FROM rpt.tag_hour WHERE tag_name = $1 AND hour = $2",
                &[&tag, &h0],
            )
            .await
            .expect("hour")
            .get(0);
        assert!(
            (got - expected).abs() < 1e-6,
            "{tag} {h0}: {got} vs {expected}"
        );
    }
    // Minutes add up to the hour.
    let (h_avg, m_avg): (f64, f64) = {
        let r = d
            .query_one(
                "SELECT (SELECT avg FROM fact_tag_1h JOIN dim_tag USING (tag_key)
                          WHERE tag_name = 'FT01.TT.PV' AND bucket = $1),
                        (SELECT sum(tw_sum) / sum(good_secs) FROM fact_tag_1m JOIN dim_tag USING (tag_key)
                          WHERE tag_name = 'FT01.TT.PV' AND bucket >= $1 AND bucket < $1 + interval '1 hour')",
                &[&(t0 + Duration::hours(2))],
            )
            .await
            .expect("minutes");
        (r.get(0), r.get(1))
    };
    assert!((h_avg - m_avg).abs() < 1e-6);

    // 5. Batches, work orders and steps.
    let batches: i64 = d
        .query_one(
            "SELECT count(*) FROM rpt.batch WHERE product <> 'CIP' AND work_id IS NOT NULL",
            &[],
        )
        .await
        .expect("batches")
        .get(0);
    assert!(batches >= 3, "{batches}");
    let open_steps: i64 = d
        .query_one(
            "SELECT count(*) FROM fact_step s JOIN dim_batch b USING (batch_key)
              WHERE b.end_ts IS NOT NULL AND s.end_ts IS NULL",
            &[],
        )
        .await
        .expect("open")
        .get(0);
    assert_eq!(open_steps, 0, "steps of finished batches are closed");
    // Fermentation runs at the recipe temperature: 43 °C for yoghurt, 30 °C for quark.
    let rows = d
        .query(
            "SELECT product, avg(avg) FROM rpt.batch_step_tag
              WHERE step_no = 30 AND attribute = 'TT.PV' AND unit LIKE 'FT%' GROUP BY product",
            &[],
        )
        .await
        .expect("ferment");
    assert!(!rows.is_empty(), "no finished fermentation step");
    for r in rows {
        let product: String = r.get(0);
        let t: f64 = r.get(1);
        let target = if product == "YOG" { 43.0 } else { 30.0 };
        assert!(
            (t - target).abs() < 1.0,
            "{product}: fermentation at {t} °C"
        );
    }
    let wo: i64 = d
        .query_one("SELECT count(*) FROM rpt.work_order", &[])
        .await
        .expect("wo")
        .get(0);
    assert!(wo >= 2);

    // 6. Late data: an outage buffer arrives for hour 1, which is already loaded.
    let mut late_cfg = HistorianConfig::new(hist_conn.clone());
    late_cfg.late_after = std::time::Duration::from_secs(0);
    let late = Historian::start(late_cfg);
    let h1 = t0 + Duration::hours(1);
    let before: f64 = d
        .query_one(
            "SELECT avg FROM rpt.tag_hour WHERE tag_name = 'SIM.X00001.PV' AND hour = $1",
            &[&h1],
        )
        .await
        .expect("before")
        .get(0);
    let tag: Arc<str> = Arc::from("SIM.X00001.PV");
    late.record_many((0..60).map(|m| {
        (
            tag.clone(),
            Sample::good(
                Value::Real(1000.0),
                h1 + Duration::minutes(m) + Duration::milliseconds(500),
            ),
        )
    }))
    .await;
    late.flush().await;
    let rep = loader
        .run_once(t0 + Duration::hours(6) + Duration::minutes(11))
        .await
        .expect("run 2");
    assert_eq!(rep.reloaded_hours, 1, "{rep:?}");
    let after: f64 = d
        .query_one(
            "SELECT avg FROM rpt.tag_hour WHERE tag_name = 'SIM.X00001.PV' AND hour = $1",
            &[&h1],
        )
        .await
        .expect("after")
        .get(0);
    assert!(
        after > before + 100.0,
        "late samples counted: {before} -> {after}"
    );

    // 7. Loading again changes nothing.
    let rep = loader
        .run_once(t0 + Duration::hours(6) + Duration::minutes(12))
        .await
        .expect("run 3");
    assert_eq!((rep.hours, rep.reloaded_hours, rep.events), (0, 0, 0));
}
