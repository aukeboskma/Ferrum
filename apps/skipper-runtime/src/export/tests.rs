use super::*;
use crate::test_support::{headers, state};
use calamine::{Data, Reader as _, Xlsx};
use serde_json::json;

fn reader_nl() -> Reader {
    Reader {
        lang: Some("nl".into()),
        tz: Some("Europe/Amsterdam".into()),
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
    };
    assert!(job(&st, &headers("viewer"), &wrong, Role::Viewer).is_err());
}
