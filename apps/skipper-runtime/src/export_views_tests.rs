use super::{apply, views};
use tokio_postgres::Client;

/// A history database in a schema of its own, with all its tables. Needs SKIPPER_TEST_PG.
async fn db(schema: &str) -> Option<Client> {
    let Ok(conn) = std::env::var("SKIPPER_TEST_PG") else {
        eprintln!("SKIPPER_TEST_PG not set, skipping");
        return None;
    };
    let conn = format!("{conn} options='-csearch_path={schema}'");
    let mut c = skipper_historian::connect(&conn).await.expect("connect");
    c.batch_execute(&format!(
        "DROP SCHEMA IF EXISTS {schema}, {schema}_out CASCADE; CREATE SCHEMA {schema}"
    ))
    .await
    .expect("schema");
    skipper_events::schema::migrate(&mut c)
        .await
        .expect("events");
    Some(c)
}

async fn rest(c: &mut Client) {
    skipper_alarms::journal::migrate(c).await.expect("alarms");
    crate::calc::store::migrate(c)
        .await
        .expect("calc and historian");
}

async fn rows(c: &Client, sql: &str) -> Vec<String> {
    let sql = format!("SELECT concat_ws('|', {sql}");
    let rows = c.query(&sql, &[]).await.expect("query");
    rows.iter().map(|r| r.get(0)).collect()
}

#[tokio::test]
async fn made_once_and_only_when_their_tables_are_there() {
    let Some(mut c) = db("t_export_made").await else {
        return;
    };
    let out = "t_export_made_out";
    assert!(!apply(&mut c, out).await.expect("some"));
    let made = format!("table_name) FROM information_schema.views WHERE table_schema = '{out}' ORDER BY table_name");
    assert_eq!(rows(&c, &made).await, ["batch", "batch_step"]);
    rest(&mut c).await;
    assert!(apply(&mut c, out).await.expect("all"));
    assert_eq!(rows(&c, &made).await.len(), 7);
    let functions = format!("proname) FROM pg_proc WHERE pronamespace = '{out}'::regnamespace");
    assert_eq!(
        rows(&c, &functions).await.len() + 7,
        views().count(),
        "each name is there once"
    );

    // Someone reads a view for a long time: the same views need no lock.
    let mut reader = skipper_historian::connect(&std::env::var("SKIPPER_TEST_PG").expect("set"))
        .await
        .expect("connect");
    let tx = reader.transaction().await.expect("begin");
    tx.query(&format!("SELECT * FROM {out}.batch"), &[])
        .await
        .expect("read");
    assert!(apply(&mut c, out).await.expect("again"));
}

#[tokio::test]
async fn values_as_other_databases_take_them() {
    let Some(mut c) = db("t_export_values").await else {
        return;
    };
    rest(&mut c).await;
    apply(&mut c, "t_export_values_out").await.expect("views");
    c.batch_execute(
        "INSERT INTO tag (id, name) OVERRIDING SYSTEM VALUE VALUES (1, 'TA100100.Temp'), (2, 'TA100100.Batch');
         INSERT INTO sample VALUES (1, '2026-03-02T09:00:00Z', 4.5, NULL, 0), (1, '2026-03-02T09:01:00Z', 'NaN', NULL, 0),
           (1, '2026-03-02T09:02:00Z', NULL, NULL, 10), (2, '2026-03-02T09:03:00Z', NULL, '''B1''', 0);
         INSERT INTO event_reason (list, grp, reason, position) VALUES ('L', 'Technical', 'Pump', 1);
         INSERT INTO event (tag_id, began, ended, min_s, list, reason_id, dropped) VALUES
           (1, '2026-03-02T09:00:00Z', '2026-03-02T09:10:00Z', 60, 'L', 1, false),
           (1, '2026-03-02T10:00:00Z', '2026-03-02T10:00:10Z', 60, 'L', NULL, false),
           (1, '2026-03-02T11:00:00Z', '2026-03-02T11:10:00Z', 60, 'L', NULL, true)",
    )
    .await
    .expect("rows");
    let sql =
        "object, ts_utc, value, value_text, good) FROM t_export_values_out.measurement ORDER BY ts";
    assert_eq!(
        rows(&c, sql).await,
        [
            "TA100100|2026-03-02 09:00:00|4.5|1",
            "TA100100|2026-03-02 09:01:00|1",
            "TA100100|2026-03-02 09:02:00|0",
            "TA100100|2026-03-02 09:03:00|B1|1"
        ]
    );
    let sql = "tag, duration_s, reason_group, reason) FROM t_export_values_out.event";
    assert_eq!(rows(&c, sql).await, ["TA100100.Temp|600|Technical|Pump"]);
}

#[tokio::test]
async fn batches_and_their_steps() {
    let Some(mut c) = db("t_export_batch").await else {
        return;
    };
    apply(&mut c, "t_export_batch_out").await.expect("views");
    c.batch_execute(
        "INSERT INTO batch_event (ts, unit, batch_id, level, element, step_no, event, product, work_id, source)
         SELECT '2026-03-02T09:00:00Z'::timestamptz + m * interval '1 minute', 'TA100100', b, l, x, n, e, p, '0', 'test'
           FROM (VALUES (0, 'B1', 'batch', 'B1', NULL::int, 'start', NULL), (0, 'B1', 'step', '10', 10, 'start', 'Milk'),
                        (5, 'B1', 'step', '10', 10, 'end', NULL), (5, 'B1', 'step', '20', 20, 'start', NULL),
                        (9, 'B1', 'batch', 'B1', NULL, 'end', NULL),
                        (20, 'B1', 'batch', 'B1', NULL, 'start', 'Cream'), (25, 'B1', 'batch', 'B1', NULL, 'abort', NULL),
                        (30, 'B2', 'batch', 'B2', NULL, 'start', NULL), (40, 'B3', 'batch', 'B3', NULL, 'start', NULL))
                v(m, b, l, x, n, e, p)",
    )
    .await
    .expect("events");
    let sql = "batch_id, work_id, product, duration_s, status) FROM t_export_batch_out.batch ORDER BY started";
    assert_eq!(
        rows(&c, sql).await,
        [
            "B1|Milk|540|done",
            "B1|Cream|300|aborted",
            "B2|600|no_end",
            "B3|running"
        ]
    );
    // The last step has no end of its own.
    let sql = "step_no, duration_s) FROM t_export_batch_out.batch_step ORDER BY started";
    assert_eq!(rows(&c, sql).await, ["10|300", "20|240"]);
}

/// The same answers as the screen `/query`, on values at odd moments, with bad ones in between.
#[tokio::test]
async fn retrieval_as_on_the_screen() {
    use crate::export::series::{rows as on_screen, How, Point};
    use chrono::{DateTime, Utc};
    use skipper_historian::reader;

    let Some(mut c) = db("t_export_modes").await else {
        return;
    };
    rest(&mut c).await;
    apply(&mut c, "t_export_modes_out").await.expect("views");
    c.batch_execute(
        "SET timezone = 'Europe/Amsterdam';
         INSERT INTO tag (id, name) OVERRIDING SYSTEM VALUE VALUES (1, 'A_1.Temp'), (2, 'AB1.Temp'), (3, 'B.Late');
         -- Over the night in which the clock goes forward; often the same value again.
         INSERT INTO sample SELECT 1, '2026-03-28T03:00:00Z'::timestamptz + g * interval '611 seconds' + (g * g % 97) * interval '1 second',
                                   g / 3 % 7 * 1.5, NULL, CASE WHEN g % 11 = 0 THEN 10 ELSE 0 END FROM generate_series(0, 400) g;
         INSERT INTO sample SELECT 3, '2026-03-29T12:00:00Z', 7, NULL, 0",
    )
    .await
    .expect("rows");
    let at = |s: &str| s.parse::<DateTime<Utc>>().expect("time");
    let period = (at("2026-03-28T05:07:13Z"), at("2026-03-30T21:40:00Z"));
    let zone = chrono_tz::Tz::Europe__Amsterdam;
    for tag in ["A_1.Temp", "B.Late"] {
        let before = reader::last_before(&c, tag, period.0).await.expect("read");
        let points = reader::raw(&c, tag, period.0, period.1, 9999)
            .await
            .expect("read");
        let pen: Vec<Point> = before.into_iter().chain(points).map(Point::from).collect();
        let pens = [pen];
        for every in [60, 900, 3600, 86_400] {
            for (how, name) in [(How::Last, "cyclic"), (How::Average, "average")] {
                let (want, _) = on_screen(&pens, period, how, (every, zone), 99_999);
                let want: Vec<_> = want.iter().map(|r| (cell(&r[0]), cell(&r[1]))).collect();
                let sql = format!(
                    "SELECT (extract(epoch FROM ts) * 1000)::float8, value
                       FROM t_export_modes_out.{name}($1, $2, $3, make_interval(secs => {every}))"
                );
                let got = c
                    .query(&sql, &[&tag, &period.0, &period.1])
                    .await
                    .expect("query");
                assert_eq!(got.len(), want.len(), "{name} {every}");
                for (g, w) in got.iter().zip(&want) {
                    assert_eq!(g.get::<_, Option<f64>>(0), w.0, "{name} {every}");
                    let (g, w) = (g.get::<_, Option<f64>>(1), w.1);
                    let same = g == w || g.zip(w).is_some_and(|(g, w)| (g - w).abs() < 1e-9);
                    assert!(same, "{tag} {name} {every}: {g:?} {w:?}");
                }
            }
        }
    }

    // `_` is no wildcard, % is.
    let of = |tags: &str| {
        format!("count(DISTINCT tag)) FROM t_export_modes_out.cyclic('{tags}', '2026-03-28', '2026-03-29', '1 hour')")
    };
    assert_eq!(rows(&c, &of("A_1.Temp")).await, ["1"]);
    assert_eq!(rows(&c, &of("A%, B.Late")).await, ["3"]);
    // Full has every stored value, delta only the changes, and the value at the start.
    let count = |f: &str| {
        format!("count(*), count(*) FILTER (WHERE value IS NOT DISTINCT FROM before AND quality = was)) FROM
        (SELECT *, lag(value) OVER w AS before, lag(quality) OVER w AS was
           FROM t_export_modes_out.{f}('A_1.Temp', '2026-03-28T05:07:13Z', '2026-04-02') WINDOW w AS (ORDER BY ts)) x")
    };
    let full = rows(&c, &count("full")).await;
    let stored = "count(*)) FROM sample WHERE tag_id = 1 AND ts >= '2026-03-28T05:07:13Z'";
    assert!(full[0].starts_with(&format!("{}|", rows(&c, stored).await[0])));
    assert!(!full[0].ends_with("|0"));
    assert!(rows(&c, &count("delta")).await[0].ends_with("|0"));
    for wrong in [
        "'2026-03-29', '2026-03-28', '1 hour'",
        "'2026-03-28', '2026-03-29', '2 days'",
        "'2000-01-01', '2026-01-01', '1 second'",
    ] {
        let sql = format!("SELECT * FROM t_export_modes_out.average('A_1.Temp', {wrong})");
        assert!(c.query(&sql, &[]).await.is_err(), "{wrong}");
    }
}

fn cell(c: &crate::export::book::Cell) -> Option<f64> {
    use crate::export::book::Cell;
    match c {
        Cell::Number(n) => Some(*n),
        Cell::Time(t) => Some(t.timestamp_millis() as f64),
        _ => None,
    }
}
