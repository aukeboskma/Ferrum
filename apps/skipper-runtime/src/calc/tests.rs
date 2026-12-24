use super::engine::Engine;
use super::store::{self, MAX_VALUES};
use super::CalcConfig;
use chrono::DateTime;
use skipper_analytics::time::SECOND;
use skipper_core::DataType;
use skipper_model::calc::EventDef;
use skipper_model::{Attribute, Calc, EquipmentLevel, Instance, ResolvedTag, Resolver, Template};
use std::collections::BTreeMap;
use std::time::Duration;
use tokio_postgres::Client;

const LAG: i64 = 5;
/// The clock in these tests, seconds: 2026-03-02 09:00 UTC.
const T0: i64 = 1_772_442_000;

/// A history database in a schema of its own; `None` without SKIPPER_TEST_PG.
async fn db(schema: &str) -> Option<(Client, String)> {
    let Ok(conn) = std::env::var("SKIPPER_TEST_PG") else {
        eprintln!("SKIPPER_TEST_PG not set, skipping");
        return None;
    };
    let conn = format!("{conn} options='-csearch_path={schema}'");
    let mut c = skipper_historian::connect(&conn).await.expect("connect");
    c.batch_execute(&format!(
        "DROP SCHEMA IF EXISTS {schema} CASCADE; CREATE SCHEMA {schema}"
    ))
    .await
    .expect("schema");
    store::migrate(&mut c).await.expect("migrate");
    Some((c, conn))
}

/// Calculated tags `C.<name>`, each with its formula and interval, over tags `P.<name>`.
fn tags(calc: &[(&str, &str, u32)]) -> Vec<ResolvedTag> {
    let mut t = Template::new("C", EquipmentLevel::Unit);
    for (n, f, every_s) in calc {
        let mut a = Attribute::new(*n, DataType::Real);
        a.calc = Some(Calc {
            every_s: *every_s,
            ..Calc::new(*f)
        });
        t = t.attr(a);
    }
    let (t, i) = ([t], [Instance::new("C", "C")]);
    Resolver::new(&t, &i)
        .and_then(|r| r.all_tags())
        .expect("tags")
}

fn engine(calc: &[(&str, &str, u32)]) -> Engine {
    let cfg = CalcConfig {
        lag_s: LAG as u32,
        ..Default::default()
    };
    Engine::new(&cfg, &tags(calc), Duration::from_secs(900))
}

/// Store measured values: seconds after T0 and value, `None` for a bad one.
async fn measure(c: &Client, tag: &str, values: &[(i64, Option<f64>)]) {
    c.execute(
        "INSERT INTO tag (name) VALUES ($1) ON CONFLICT DO NOTHING",
        &[&tag],
    )
    .await
    .expect("tag");
    for (t, v) in values {
        let ts = DateTime::from_timestamp(T0 + t, 0).expect("time");
        let q: i16 = if v.is_some() { 0 } else { 11 };
        c.execute(
            "INSERT INTO sample (tag_id, ts, value_num, quality) SELECT id, $2, $3, $4 FROM tag WHERE name = $1",
            &[&tag, &ts, v, &q],
        )
        .await
        .expect("sample");
    }
}

/// What the historian notes about values that came late.
async fn note(c: &Client, from: i64, to: i64) {
    let t = |s| DateTime::from_timestamp(T0 + s, 0).expect("time");
    c.execute(
        "INSERT INTO backfill_range (ts_from, ts_to, samples, written_at) VALUES ($1, $2, 1, now() - interval '1 minute')",
        &[&t(from), &t(to)],
    )
    .await
    .expect("range");
}

/// Let the engine do everything up to `t`.
async fn run(e: &mut Engine, c: &mut Client, t: i64) {
    for _ in 0..500 {
        // Rows of the last seconds are left for later, and here seconds take no time.
        c.execute(
            "UPDATE backfill_range SET written_at = now() - interval '1 minute'",
            &[],
        )
        .await
        .expect("age");
        let d = e.tick(c, (T0 + t) * SECOND).await.expect("tick");
        assert!(d.problems.is_empty(), "{:?}", d.problems);
        if !d.more {
            return;
        }
    }
    panic!("never finished");
}

/// Stored results: seconds after T0 and value.
async fn stored(c: &Client, tag: &str) -> Vec<(i64, Option<f64>)> {
    c.query(
        "SELECT extract(epoch FROM s.ts)::bigint - $2, s.value_num
           FROM sample s JOIN tag t ON t.id = s.tag_id WHERE t.name = $1 ORDER BY s.ts",
        &[&tag, &T0],
    )
    .await
    .expect("read")
    .iter()
    .map(|r| (r.get(0), r.get(1)))
    .collect()
}

#[tokio::test]
async fn calculates_stores_changes_and_goes_on_after_a_stop() {
    let Some((mut c, _)) = db("t_calc_basic").await else {
        return;
    };
    let calc = [("Use", "P.Energy / P.Volume", 10), ("Twice", "Use * 2", 10)];
    measure(&c, "P.Energy", &[(-100, Some(10.0)), (21, Some(20.0))]).await;
    measure(
        &c,
        "P.Volume",
        &[(-100, Some(5.0)), (50, None), (75, Some(4.0))],
    )
    .await;
    let mut e = engine(&calc);
    run(&mut e, &mut c, LAG).await;
    for t in 1..=60 {
        run(&mut e, &mut c, t + LAG).await;
    }
    let use_ = [(10, Some(2.0)), (30, Some(4.0)), (50, None)];
    assert_eq!(stored(&c, "C.Use").await, use_);
    // Another server takes over later and catches up.
    let mut e = engine(&calc);
    let d = e
        .tick(&mut c, (T0 + 100 + LAG) * SECOND)
        .await
        .expect("tick");
    let newest = d.updates.last().expect("a live value");
    assert_eq!(&*newest.0, "C.Twice");
    assert_eq!(newest.1.timestamp.timestamp(), T0 + 100);
    let after: Vec<_> = stored(&c, "C.Twice").await;
    assert_eq!(
        after,
        [
            (10, Some(4.0)),
            (30, Some(8.0)),
            (50, None),
            (80, Some(10.0))
        ]
    );
    // The first one is still running: it notices, and nothing is written twice.
    let mut old = engine(&calc);
    run(&mut old, &mut c, 100 + LAG).await;
    for t in 101..=130 {
        measure(&c, "P.Energy", &[(t, Some(t as f64))]).await;
        run(&mut old, &mut c, t + LAG).await;
        run(&mut e, &mut c, t + LAG).await;
    }
    assert_eq!(
        stored(&c, "C.Use").await[4..],
        [(110, Some(27.5)), (120, Some(30.0)), (130, Some(32.5))]
    );
}

#[tokio::test]
async fn another_formula_counts_from_then_on() {
    let Some((mut c, _)) = db("t_calc_formula").await else {
        return;
    };
    measure(&c, "P.A", &[(-10, Some(1.0))]).await;
    let mut e = engine(&[("X", "P.A", 1)]);
    run(&mut e, &mut c, LAG).await;
    run(&mut e, &mut c, 100 + LAG).await;
    let mut e = engine(&[("X", "P.A + 10", 1)]);
    run(&mut e, &mut c, 200 + LAG).await;
    // A value from the time of the first formula comes in late: that formula is gone, so
    // those results stay.
    measure(&c, "P.A", &[(50, Some(5.0))]).await;
    note(&c, 50, 50).await;
    run(&mut e, &mut c, 201 + LAG).await;
    let x = stored(&c, "C.X").await;
    // Where a repair ends the result is stored once more.
    assert_eq!(x, [(1, Some(1.0)), (101, Some(15.0)), (201, Some(15.0))]);
}

#[tokio::test]
async fn a_silence_of_the_servers_gives_no_result() {
    let Some((mut c, _)) = db("t_calc_silence").await else {
        return;
    };
    c.batch_execute(
        "CREATE TABLE collect_span (id text, source text, started timestamptz, last_seen timestamptz)",
    )
    .await
    .expect("table");
    for (a, b) in [(-1000, 100), (400, 2000)] {
        let t = |s| DateTime::from_timestamp(T0 + s, 0).expect("time");
        c.execute(
            "INSERT INTO collect_span VALUES ('x', 'x', $1, $2)",
            &[&t(a), &t(b)],
        )
        .await
        .expect("span");
    }
    measure(&c, "P.A", &[(-10, Some(1.0)), (400, Some(1.0))]).await;
    let mut e = engine(&[("X", "P.A", 10)]);
    run(&mut e, &mut c, LAG).await;
    run(&mut e, &mut c, 600 + LAG).await;
    let x = stored(&c, "C.X").await;
    assert_eq!(x.len(), 3, "{x:?}");
    assert_eq!(x[1].1, None);
    assert!((100..=160).contains(&x[1].0), "{x:?}");
    assert_eq!(x[2], (400, Some(1.0)));
}

/// The result that holds at every moment.
fn holds(rows: &[(i64, Option<f64>)], t: i64) -> Option<f64> {
    rows.iter()
        .rev()
        .find(|r| r.0 <= t)
        .and_then(|r| r.1)
        .map(|v| (v * 1e6).round() / 1e6)
}

#[tokio::test]
async fn late_values_give_the_results_they_would_have_given_in_time() {
    // The same values, once all in time and once with holes that are filled later.
    let calc = [
        ("Hour", "total(P.Flow, 10m) + P.Extra", 10),
        ("Peak", "max(Hour, 5m) - min(P.Flow, 3m)", 30),
        ("Runs", "count(P.On, 20m) + hours(P.On, hour)", 60),
        ("Alone", "P.Other * 2", 10),
    ];
    let end = 3 * 3600;
    // A small generator, so that every run has the same values.
    let mut seed = 42u64;
    let mut random = move |n: u64| {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        (seed >> 33) % n
    };
    let mut values: BTreeMap<&str, Vec<(i64, Option<f64>)>> = BTreeMap::new();
    for (tag, every) in [
        ("P.Flow", 7),
        ("P.Extra", 900),
        ("P.On", 300),
        ("P.Other", 60),
    ] {
        let mut t = -4000;
        while t < end {
            let v = match tag {
                "P.On" => random(2) as f64,
                _ => random(1000) as f64 / 8.0,
            };
            let bad = random(40) == 0;
            values
                .entry(tag)
                .or_default()
                .push((t, (!bad).then_some(v)));
            t += 1 + random(every * 2) as i64;
        }
    }
    let late = [(1000, 1300), (4000, 4010), (5000, 9100)];
    let is_late =
        |tag: &str, t: i64| tag != "P.Other" && late.iter().any(|(a, b)| (*a..=*b).contains(&t));
    let mut results = Vec::new();
    for (schema, in_time) in [("t_calc_time", true), ("t_calc_late", false)] {
        let Some((mut c, _)) = db(schema).await else {
            return;
        };
        for (tag, v) in &values {
            let now: Vec<_> = v
                .iter()
                .copied()
                .filter(|v| in_time || !is_late(tag, v.0))
                .collect();
            measure(&c, tag, &now).await;
        }
        let mut e = engine(&calc);
        run(&mut e, &mut c, LAG).await;
        if in_time {
            run(&mut e, &mut c, end).await;
        } else {
            // They come while the calculations go on.
            for (n, (a, b)) in late.iter().enumerate() {
                run(&mut e, &mut c, b + 500 + n as i64 * 13).await;
                for (tag, v) in &values {
                    let v: Vec<_> = v
                        .iter()
                        .copied()
                        .filter(|v| is_late(tag, v.0) && (*a..=*b).contains(&v.0))
                        .collect();
                    measure(&c, tag, &v).await;
                }
                note(&c, *a, *b).await;
            }
            run(&mut e, &mut c, end).await;
            // For the data warehouse; the calculations themselves do not start again.
            let own: i64 = c
                .query_one(
                    "SELECT count(*) FROM backfill_range WHERE source = 'calc'",
                    &[],
                )
                .await
                .expect("ranges")
                .get(0);
            assert!(own > 0);
        }
        let mut r = Vec::new();
        for (n, _, every) in calc {
            r.push((n, i64::from(every), stored(&c, &format!("C.{n}")).await));
        }
        results.push(r);
    }
    for (a, b) in results[0].iter().zip(&results[1]) {
        assert!(a.2.len() > 20, "{}: {} results", a.0, a.2.len());
        let moments = (1..(end - LAG) / a.1).map(|k| k * a.1);
        for t in moments {
            assert_eq!(holds(&a.2, t), holds(&b.2, t), "{} at {t}", a.0);
        }
        let mut times: Vec<i64> = b.2.iter().map(|r| r.0).collect();
        times.dedup();
        assert_eq!(times.len(), b.2.len(), "{}: two results at one moment", a.0);
    }
    // What did not depend on the late values was left alone.
    assert_eq!(results[0][3], results[1][3]);
}

#[tokio::test]
async fn too_many_values_are_refused() {
    let Some((mut c, _)) = db("t_calc_large").await else {
        return;
    };
    measure(&c, "P.A", &[(-1, Some(1.0))]).await;
    measure(&c, "P.B", &[(-1, Some(1.0))]).await;
    c.execute(
        "INSERT INTO sample (tag_id, ts, value_num, quality)
         SELECT (SELECT id FROM tag WHERE name = 'P.A'), to_timestamp($1::float8) - n * interval '0.1 second', 1, 0
           FROM generate_series(1, $2::int) n",
        &[&(T0 as f64), &(MAX_VALUES as i32 + 10)],
    )
    .await
    .expect("values");
    let mut e = engine(&[("X", "avg(P.A, 7d)", 10), ("Y", "P.B", 10)]);
    let d = e.tick(&mut c, (T0 + LAG) * SECOND).await.expect("tick");
    assert_eq!(d.problems.len(), 1);
    assert_eq!(d.problems[0].0, "C.X");
    run(&mut e, &mut c, 30 + LAG).await;
    assert!(stored(&c, "C.X").await.is_empty());
    assert_eq!(stored(&c, "C.Y").await, [(10, Some(1.0))]);
}

/// Ask for a tag over the past, from seconds after T0.
async fn ask(c: &Client, tag: &str, from: i64) -> i64 {
    c.query_one(
        "INSERT INTO calc_fill (tag_id, formula, every_s, asked, by_user)
         SELECT f.tag_id, f.formula, f.every_s, $2, 'test'
           FROM calc_formula f JOIN tag t ON t.id = f.tag_id WHERE t.name = $1 AND f.ended IS NULL
         RETURNING id",
        &[&tag, &DateTime::from_timestamp(T0 + from, 0).expect("time")],
    )
    .await
    .expect("ask")
    .get(0)
}

async fn state(c: &Client, id: i64) -> (String, Option<String>) {
    let r = c
        .query_one("SELECT state, problem FROM calc_fill WHERE id = $1", &[&id])
        .await
        .expect("state");
    (r.get(0), r.get(1))
}

/// Periods of the formulas of a tag, seconds after T0.
async fn periods(c: &Client, tag: &str) -> Vec<(i64, Option<i64>, String)> {
    c.query(
        "SELECT extract(epoch FROM since)::bigint - $2, extract(epoch FROM ended)::bigint - $2, formula
           FROM calc_formula f JOIN tag t ON t.id = f.tag_id WHERE t.name = $1 ORDER BY since",
        &[&tag, &T0],
    )
    .await
    .expect("periods")
    .iter()
    .map(|r| (r.get(0), r.get(1), r.get(2)))
    .collect()
}

#[tokio::test]
async fn the_past_gets_the_results_it_would_have_had() {
    // Two days: once calculated all along, once filled afterwards.
    let calc = [
        ("Hour", "avg(P.A, 1h) + P.B", 60),
        ("Sum", "max(Hour, 2h) - min(Hour, 1h)", 300),
        ("Other", "P.B * 2", 60),
    ];
    let end = 2 * 86_400;
    let a: Vec<_> = (0..end / 40)
        .map(|n| (n * 40 + 7, (n % 97 != 0).then_some(((n * n) % 211) as f64)))
        .collect();
    let b: Vec<_> = (0..end / 5000)
        .map(|n| (n * 5000, Some((n % 7) as f64)))
        .collect();
    let mut all = Vec::new();
    for (schema, later) in [("t_calc_along", false), ("t_calc_fill", true)] {
        let Some((mut c, _)) = db(schema).await else {
            return;
        };
        let start = if later { end - 7200 } else { 0 };
        measure(&c, "P.A", &a).await;
        measure(&c, "P.B", &b).await;
        let mut e = engine(&calc);
        run(&mut e, &mut c, start + LAG).await;
        run(&mut e, &mut c, end - 3600 + LAG).await;
        if later {
            // Asked from before there was anything; another server takes over halfway.
            let id = ask(&c, "C.Hour", -999_999).await;
            e.tick(&mut c, (T0 + end - 3000 + LAG) * SECOND)
                .await
                .expect("tick");
            assert_eq!(state(&c, id).await.0, "running");
            let mut e = engine(&calc);
            run(&mut e, &mut c, end + LAG).await;
            assert_eq!(state(&c, id).await, ("done".into(), None));
            assert_eq!(periods(&c, "C.Hour").await.len(), 1);
            assert!(periods(&c, "C.Hour").await[0].0 <= 0);
            // It used the other one for the time it had results only; now also before.
            let sum = stored(&c, "C.Sum").await;
            assert!(sum[0].0 > start, "{:?}", sum[0]);
            let id = ask(&c, "C.Sum", 0).await;
            run(&mut e, &mut c, end + LAG + 60).await;
            assert_eq!(state(&c, id).await.0, "done");
            assert!(stored(&c, "C.Other").await[0].0 > start);
        } else {
            run(&mut e, &mut c, end + LAG + 60).await;
        }
        let mut results = Vec::new();
        for (n, every) in [("C.Hour", 60), ("C.Sum", 300)] {
            let rows = stored(&c, n).await;
            let mut times: Vec<i64> = rows.iter().map(|r| r.0).collect();
            times.dedup();
            assert_eq!(times.len(), rows.len(), "{n}: two results at one moment");
            // The first hours differ: what is not known yet at the start.
            let moments = (3 * 3600 / every..end / every).map(|k| holds(&rows, k * every));
            results.push(moments.collect::<Vec<_>>());
        }
        all.push(results);
    }
    assert!(all[0][0].iter().flatten().count() > 2000);
    assert_eq!(all[0], all[1]);
}

#[tokio::test]
async fn measured_values_are_never_replaced() {
    let Some((mut c, _)) = db("t_calc_measured").await else {
        return;
    };
    measure(&c, "P.A", &[(-1000, Some(1.0))]).await;
    // The tag was read from a PLC first.
    measure(&c, "C.X", &[(-800, Some(77.0)), (-500, Some(78.0))]).await;
    let mut e = engine(&[("X", "P.A", 10)]);
    run(&mut e, &mut c, LAG).await;
    run(&mut e, &mut c, 100 + LAG).await;
    let id = ask(&c, "C.X", -900).await;
    run(&mut e, &mut c, 200 + LAG).await;
    assert_eq!(state(&c, id).await.0, "done");
    let x = stored(&c, "C.X").await;
    assert_eq!(
        x[..3],
        [(-800, Some(77.0)), (-500, Some(78.0)), (-490, Some(1.0))]
    );
    assert_eq!(periods(&c, "C.X").await, [(-500, None, "P.A".into())]);
}

#[tokio::test]
async fn a_stopped_fill_leaves_the_rest_as_it_was() {
    let Some((mut c, _)) = db("t_calc_stop").await else {
        return;
    };
    let day = 86_400;
    measure(&c, "P.A", &[(-3 * day, Some(1.0))]).await;
    let mut e = engine(&[("X", "P.A", 60)]);
    run(&mut e, &mut c, LAG).await;
    let mut e = engine(&[("X", "P.A + 1", 60)]);
    run(&mut e, &mut c, 120 + LAG).await;
    let id = ask(&c, "C.X", -2 * day).await;
    e.tick(&mut c, (T0 + 121 + LAG) * SECOND)
        .await
        .expect("tick");
    c.execute("UPDATE calc_fill SET stop = true", &[])
        .await
        .expect("stop");
    run(&mut e, &mut c, 180 + LAG).await;
    assert_eq!(state(&c, id).await.0, "stopped");
    let x = stored(&c, "C.X").await;
    let done = -2 * day + 6 * 3600;
    assert_eq!(x[0].1, Some(2.0));
    assert_eq!(holds(&x, done), Some(2.0));
    assert_eq!(holds(&x, done + 60), None);
    assert_eq!(holds(&x, 120), Some(2.0));
    let p = periods(&c, "C.X").await;
    assert_eq!(p[0], (-2 * day, Some(done + 60), "P.A + 1".into()));
    assert_eq!(p.last().map(|p| p.1), Some(None));
    // A deploy with another formula ends what was still to be done.
    let id = ask(&c, "C.X", -day).await;
    let mut e = engine(&[("X", "P.A + 2", 60)]);
    run(&mut e, &mut c, 240 + LAG).await;
    assert_eq!(
        state(&c, id).await,
        ("failed".into(), Some("changed".into()))
    );
    // Nothing to calculate with.
    let mut e = engine(&[("X", "P.None", 60)]);
    run(&mut e, &mut c, 300 + LAG).await;
    let id = ask(&c, "C.X", -day).await;
    run(&mut e, &mut c, 360 + LAG).await;
    assert_eq!(
        state(&c, id).await,
        ("failed".into(), Some("no_values".into()))
    );
}

/// An engine of which some tags give events that count after so many seconds.
fn with_events(calc: &[(&str, &str, u32)], events: &[(&str, u32)]) -> Engine {
    let mut tags = tags(calc);
    for t in &mut tags {
        let min_s = events
            .iter()
            .find(|e| t.name == format!("C.{}", e.0))
            .map(|e| e.1);
        if let (Some(c), Some(min_s)) = (&mut t.calc, min_s) {
            c.event = Some(EventDef {
                min_s,
                reasons: "Stops".into(),
            });
        }
    }
    let cfg = CalcConfig {
        lag_s: LAG as u32,
        ..Default::default()
    };
    Engine::new(&cfg, &tags, Duration::from_secs(900))
}

/// Events of a tag, seconds after T0, and the comment with each.
async fn events(c: &Client, tag: &str) -> Vec<(i64, Option<i64>, String)> {
    c.query(
        "SELECT extract(epoch FROM began)::bigint - $2, extract(epoch FROM ended)::bigint - $2, comment
           FROM event e JOIN tag t ON t.id = e.tag_id WHERE t.name = $1 AND NOT dropped ORDER BY began",
        &[&tag, &T0],
    )
    .await
    .expect("events")
    .iter()
    .map(|r| (r.get(0), r.get(1), r.get(2)))
    .collect()
}

#[tokio::test]
async fn events_follow_the_results_and_keep_what_was_filled_in() {
    let Some((mut c, _)) = db("t_calc_events").await else {
        return;
    };
    let calc = [("Stop", "not P.Run", 10)];
    let on = Some(1.0);
    let off = Some(0.0);
    measure(&c, "P.Run", &[(-10, on), (100, off), (130, on), (200, off)]).await;
    let mut e = with_events(&calc, &[("Stop", 60)]);
    run(&mut e, &mut c, LAG).await;
    for t in 1..40 {
        run(&mut e, &mut c, t * 10 + LAG).await;
    }
    // The short one is gone; the other one goes on.
    assert_eq!(events(&c, "C.Stop").await, [(200, None, String::new())]);
    c.execute("UPDATE event SET comment = 'belt', filled_by = 'x'", &[])
        .await
        .expect("fill in");
    // It ended before, as a late value says, and there was another one later.
    measure(&c, "P.Run", &[(290, on), (320, off)]).await;
    note(&c, 290, 320).await;
    run(&mut e, &mut c, 400 + LAG).await;
    let empty = String::new();
    assert_eq!(
        events(&c, "C.Stop").await,
        [(200, Some(290), "belt".into()), (320, None, empty.clone())]
    );
    // Another server goes on with it.
    let mut e = with_events(&calc, &[("Stop", 60)]);
    measure(&c, "P.Run", &[(445, on)]).await;
    run(&mut e, &mut c, 500 + LAG).await;
    assert_eq!(
        events(&c, "C.Stop").await[1],
        (320, Some(450), empty.clone())
    );
    // Over the past, from before the tag was there.
    measure(&c, "P.Run", &[(-5000, off), (-4000, on)]).await;
    let id = ask(&c, "C.Stop", -4500).await;
    run(&mut e, &mut c, 600 + LAG).await;
    assert_eq!(state(&c, id).await.0, "done");
    assert_eq!(
        events(&c, "C.Stop").await,
        [
            (-4490, Some(-4000), empty.clone()),
            (200, Some(290), "belt".into()),
            (320, Some(450), empty)
        ]
    );
    // An open one ends when the tag gives no events any more.
    measure(&c, "P.Run", &[(610, off)]).await;
    run(&mut e, &mut c, 700 + LAG).await;
    assert_eq!(events(&c, "C.Stop").await[3].1, None);
    let mut e = engine(&calc);
    run(&mut e, &mut c, 710 + LAG).await;
    assert_eq!(events(&c, "C.Stop").await[3].1, Some(700));
}

#[tokio::test]
async fn late_values_give_the_same_events() {
    let calc = [
        ("Low", "P.A < 40 or P.B > 90", 10),
        ("Both", "Low and avg(P.A, 2m) < 60", 30),
    ];
    let end = 6 * 3600;
    let mut all = Vec::new();
    let value = |n: i64, k: i64| Some(((n * n * k + n * 7) % 101) as f64);
    for (schema, in_time) in [("t_calc_ev_time", true), ("t_calc_ev_late", false)] {
        let Some((mut c, _)) = db(schema).await else {
            return;
        };
        let mut late = Vec::new();
        for (tag, k, every) in [("P.A", 3, 95), ("P.B", 5, 140)] {
            let v: Vec<_> = (0..end / every)
                .map(|n| (n * every - 200, value(n, k)))
                .collect();
            let is_late =
                |t: i64| !in_time && ((2000..3000).contains(&t) || (9000..15000).contains(&t));
            let (l, now): (Vec<_>, Vec<_>) = v.into_iter().partition(|v| is_late(v.0));
            measure(&c, tag, &now).await;
            late.push((tag, l));
        }
        let mut e = with_events(&calc, &[("Low", 30), ("Both", 0)]);
        run(&mut e, &mut c, LAG).await;
        run(&mut e, &mut c, 12_000).await;
        for (tag, l) in &late {
            measure(&c, tag, l).await;
        }
        if !in_time {
            note(&c, 2000, 3000).await;
            note(&c, 9000, 15000).await;
        }
        run(&mut e, &mut c, end).await;
        let mut lists = Vec::new();
        for t in ["C.Low", "C.Both"] {
            let l = events(&c, t).await;
            assert!(l.len() > 20, "{t}: {}", l.len());
            lists.push(l);
        }
        all.push(lists);
    }
    assert_eq!(all[0], all[1]);
}

#[tokio::test]
async fn events_go_to_the_data_warehouse() {
    let Some((mut c, conn)) = db("t_calc_ev_dwh").await else {
        return;
    };
    let base = std::env::var("SKIPPER_TEST_PG").expect("test database");
    c.batch_execute("DROP SCHEMA IF EXISTS t_calc_ev_dwh2 CASCADE; CREATE SCHEMA t_calc_ev_dwh2")
        .await
        .expect("schema");
    let dwh = format!("{base} options='-csearch_path=t_calc_ev_dwh2'");
    let connect = |s: String| async move { skipper_historian::connect(&s).await.expect("connect") };
    let mut dwh = connect(dwh).await;
    skipper_dwh::schema::migrate(&mut dwh)
        .await
        .expect("migrate");
    let hist = connect(conn).await;
    // No events yet.
    let load = skipper_dwh::occurrences::load;
    assert_eq!(load(&hist, &mut dwh).await.expect("load"), 0);

    measure(
        &c,
        "P.Run",
        &[(-10, Some(1.0)), (100, Some(0.0)), (300, Some(1.0))],
    )
    .await;
    let mut e = with_events(&[("Stop", "not P.Run", 10)], &[("Stop", 60)]);
    run(&mut e, &mut c, LAG).await;
    run(&mut e, &mut c, 250 + LAG).await;
    assert_eq!(load(&hist, &mut dwh).await.expect("load"), 1);
    run(&mut e, &mut c, 400 + LAG).await;
    c.batch_execute(
        "INSERT INTO event_reason (list, grp, reason, position) VALUES ('Stops', 'Technical', 'Belt', 0);
         UPDATE event SET reason_id = 1, filled_by = 'x', changed = clock_timestamp()",
    )
    .await
    .expect("reason");
    assert_eq!(load(&hist, &mut dwh).await.expect("load"), 1);
    assert_eq!(load(&hist, &mut dwh).await.expect("load"), 0);
    let r = dwh
        .query_one(
            "SELECT unit, duration_s, reason_group, reason FROM rpt.event",
            &[],
        )
        .await
        .expect("view");
    let got: (String, f64, String, String) = (r.get(0), r.get(1), r.get(2), r.get(3));
    assert_eq!(got, ("C".into(), 200.0, "Technical".into(), "Belt".into()));
    // Late values say that it did not stop.
    c.batch_execute("DELETE FROM sample WHERE value_num = 0 AND tag_id = (SELECT id FROM tag WHERE name = 'P.Run')")
        .await
        .expect("delete");
    note(&c, 100, 300).await;
    run(&mut e, &mut c, 500 + LAG).await;
    assert_eq!(load(&hist, &mut dwh).await.expect("load"), 1);
    let n: i64 = dwh
        .query_one("SELECT count(*) FROM rpt.event", &[])
        .await
        .expect("count")
        .get(0);
    assert_eq!(n, 0);
}
