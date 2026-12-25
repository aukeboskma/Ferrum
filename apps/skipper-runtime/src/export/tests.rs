use super::*;
use crate::test_support::{headers, state};
use calamine::{Data, Reader as _, Xlsx};
use serde_json::json;

fn reader_nl() -> Reader {
    Reader {
        lang: Some("nl".into()),
        tz: Some("Europe/Amsterdam".into()),
        rows: None,
    }
}

#[tokio::test]
async fn file_opens_and_keeps_what_was_in_it() {
    let st = state("unused".into());
    let Ok(job) = job(&st, &headers("viewer"), &reader_nl(), Role::Viewer) else {
        panic!("refused")
    };
    let ts = DateTime::from_timestamp(1_798_444_800, 0).expect("time");
    let row = vec![
        Cell::Time(ts),
        Cell::Text("=1+1".into()),
        Cell::Number(12.5),
        Cell::value(&json!("007")),
        Cell::value(&json!("42.5")),
        Cell::Number(f64::NAN),
    ];
    let heads = ["a", "b", "c", "d", "e", "f"].map(String::from).into();
    let r = job
        .answer(&st, "values", Table::new(heads, vec![row], true), vec![])
        .await;
    assert_eq!(r.status(), StatusCode::OK);
    let bytes = axum::body::to_bytes(r.into_body(), 1 << 20)
        .await
        .expect("body");
    let mut x = Xlsx::new(std::io::Cursor::new(bytes)).expect("xlsx");
    let s = x.worksheet_range("Waarden").expect("sheet");
    let at = |c| s.get_value((1, c)).cloned().unwrap_or(Data::Empty);
    let Data::DateTime(t) = at(0) else {
        panic!("no time: {:?}", at(0))
    };
    // 28 December 2026 09:00 in Amsterdam.
    assert_eq!(t.as_f64(), 46384.375);
    assert_eq!(at(1), Data::String("=1+1".into()));
    assert_eq!(at(2), Data::Float(12.5));
    assert_eq!(at(3), Data::String("007".into()));
    assert_eq!(at(4), Data::Float(42.5));
    assert_eq!(at(5), Data::String("NaN".into()));
    let info = x.worksheet_range("Over").expect("about");
    let said: Vec<String> = info.rows().map(|r| r[0].to_string()).collect();
    assert!(
        said.iter().any(|l| l.starts_with("Niet volledig")),
        "{said:?}"
    );
}

#[tokio::test]
async fn who_may_and_what_is_refused() {
    let st = state("unused".into());
    let audit = |who| job(&st, &headers(who), &reader_nl(), Role::Engineer).is_ok();
    assert!(audit("engineer") && !audit("viewer"));
    let wrong = Reader {
        lang: None,
        tz: Some("Mars/Olympus".into()),
        rows: None,
    };
    assert!(job(&st, &headers("viewer"), &wrong, Role::Viewer).is_err());
}

#[tokio::test]
async fn the_screen_gets_the_same_cells_as_the_file() {
    let st = state("unused".into());
    let on_screen = Reader {
        rows: Some(1_000_000),
        ..reader_nl()
    };
    let Ok(job) = job(&st, &headers("viewer"), &on_screen, Role::Viewer) else {
        panic!("refused")
    };
    assert_eq!(job.list(), query::MAX_ROWS as i64);
    let ts = DateTime::from_timestamp_millis(1_798_444_800_250).expect("time");
    let row = vec![
        Cell::Time(ts),
        Cell::Text("<b>".into()),
        Cell::Number(12.5),
        Cell::Empty,
        Cell::Number(f64::INFINITY),
    ];
    let heads = ["a", "b", "c", "d", "e"].map(String::from).into();
    let table = Table::new(heads, vec![row], true);
    let v = crate::test_support::body(job.answer(&st, "values", table, vec![]).await).await;
    let want = json!({
        "heads": ["a", "b", "c", "d", "e"],
        "rows": [[{ "t": 1_798_444_800_250_i64 }, "<b>", 12.5, null, "inf"]],
        "cut": true,
    });
    assert_eq!(v, want);
}

/// The rows on the screen are the first rows of the whole answer, in every way of reading.
/// Needs SKIPPER_TEST_PG; skipped otherwise. Runs in a schema of its own.
#[tokio::test]
async fn first_rows_are_those_of_the_whole_period() {
    let Ok(conn) = std::env::var("SKIPPER_TEST_PG") else {
        eprintln!("SKIPPER_TEST_PG not set, skipping");
        return;
    };
    let conn = format!("{conn} options='-csearch_path=export_screen'");
    let mut c = skipper_historian::connect(&conn).await.expect("connect");
    c.batch_execute("DROP SCHEMA IF EXISTS export_screen CASCADE; CREATE SCHEMA export_screen")
        .await
        .expect("schema");
    skipper_historian::schema::migrate(&mut c)
        .await
        .expect("migrate");
    // A changes every 7 s and B every 50 s, both from before the period.
    c.batch_execute(
        "INSERT INTO tag (name) VALUES ('A'), ('B');
         INSERT INTO sample (tag_id, ts, value_num, quality)
         SELECT t.id, '2026-03-02T08:59:00Z'::timestamptz + make_interval(secs => n * s), n, 0
           FROM (VALUES ('A', 7), ('B', 50)) AS w(name, s) JOIN tag t USING (name), generate_series(0, 200) n",
    )
    .await
    .expect("samples");
    let st = state(conn);
    for how in ["changes", "last", "average"] {
        let ask = async |rows: usize| {
            let uri = format!(
                "/x?tags=B,A&from=2026-03-02T09:00:10Z&to=2026-03-02T09:20:00Z&every=10&how={how}&rows={rows}"
            );
            let uri: axum::http::Uri = uri.parse().expect("uri");
            let r = trend(
                State(st.clone()),
                headers("viewer"),
                Query::try_from_uri(&uri).expect("reader"),
                Query::try_from_uri(&uri).expect("query"),
            );
            crate::test_support::body(r.await).await
        };
        let all = ask(5000).await;
        let rows = all["rows"].as_array().expect("rows");
        assert_eq!(all["cut"], json!(false), "{how}");
        assert!(rows.len() > 100, "{how}: {}", rows.len());
        for n in [1, 20, 100] {
            let some = ask(n).await;
            assert_eq!(some["cut"], json!(true), "{how} {n}");
            assert_eq!(
                some["rows"].as_array().expect("rows")[..],
                rows[..n],
                "{how} {n}"
            );
        }
    }
}
