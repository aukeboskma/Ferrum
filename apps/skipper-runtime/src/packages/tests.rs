#![allow(clippy::unwrap_used)]
use super::*;
use tokio_postgres::Client;

/// A schema of its own; `None` without SKIPPER_TEST_PG.
async fn database(name: &str) -> Option<(Client, String)> {
    let conn = std::env::var("SKIPPER_TEST_PG").ok()?;
    let mut c = skipper_historian::connect(&conn).await.unwrap();
    let schema = format!("{name}_{}", std::process::id());
    c.batch_execute(&format!(
        "CREATE SCHEMA {schema}; SET search_path = {schema}"
    ))
    .await
    .unwrap();
    crate::hmi::migrate(&mut c).await.unwrap();
    c.batch_execute(
        r#"INSERT INTO hmi_doc (kind, name, major, minor, patch, doc, saved_by) VALUES
            ('display', 'A', 1, 0, 0, '{"elements": []}', 'old'),
            ('display', 'A', 1, 1, 0, '{"elements": [{"id": "1", "symbol": "New", "object": "YV100101"}]}', 'anna'),
            ('display', 'A', 1, 10, 0, '{"elements": [{"id": "1", "symbol": "New", "object": "YV100102"}]}', 'bert'),
            ('display', 'B', 1, 0, 0, '{"elements": []}', 'old'),
            ('symbol', 'New', 1, 0, 0, '{"shapes": []}', 'anna');
           INSERT INTO hmi_release (kind, name, version, released_by) VALUES
            ('display', 'A', '1.0.0', 'x'), ('display', 'B', '1.0.0', 'x')"#,
    )
    .await
    .unwrap();
    Some((c, schema))
}

async fn drop_schema(c: &Client, schema: &str) {
    c.batch_execute(&format!("DROP SCHEMA {schema} CASCADE"))
        .await
        .unwrap();
}

fn item(kind: DocKind, name: &str) -> ItemReq {
    ItemReq {
        kind,
        name: name.into(),
        note: Some(format!("note {name}")),
    }
}

/// What somebody sees: the operator with `None`, a tester with the package.
async fn seen(c: &Client, package: Option<i64>) -> Vec<String> {
    c.query(
        "SELECT name || ' ' || version FROM hmi_released($1) ORDER BY 1",
        &[&package],
    )
    .await
    .unwrap()
    .iter()
    .map(|r| r.get(0))
    .collect()
}

async fn act(c: &mut Client, id: i64, user: &str, a: Action) -> Result<(), &'static str> {
    let rev = store::head(c, id).await.unwrap().rev;
    let done = store::act(c, id, user, a, rev, "because", true).await;
    done.map(|_| ()).map_err(|f| f.code)
}

async fn fill(
    c: &mut Client,
    id: i64,
    items: Vec<ItemReq>,
    message: &str,
) -> Result<(), &'static str> {
    let req = SaveReq {
        rev: store::head(c, id).await.unwrap().rev,
        title: "P".into(),
        message: message.into(),
        important: false,
        items,
    };
    let done = store::save(c, id, "carl", &req).await;
    done.map_err(|f| f.code)
}

#[tokio::test]
async fn a_package_is_tested_approved_published_and_rolled_back() {
    let Some((mut c, schema)) = database("packages_life").await else {
        return;
    };
    let before = ["A 1.0.0", "B 1.0.0"];
    let with = ["A 1.10.0", "B 1.0.0", "New 1.0.0"];
    let id = store::create(&mut c, "carl", "P").await.unwrap();
    assert_eq!(act(&mut c, id, "carl", Action::Submit).await, Err("empty"));
    let both = || vec![item(DocKind::Display, "A"), item(DocKind::Symbol, "New")];
    fill(&mut c, id, both(), "").await.unwrap();
    assert_eq!(
        act(&mut c, id, "carl", Action::Submit).await,
        Err("no_message")
    );
    fill(&mut c, id, both(), "New valves").await.unwrap();

    // Only testers see it; a visual is in one package at a time.
    assert_eq!(seen(&c, None).await, before);
    assert_eq!(seen(&c, Some(id)).await, with);
    let second = store::create(&mut c, "dora", "Q").await.unwrap();
    let a = vec![item(DocKind::Display, "A")];
    assert_eq!(fill(&mut c, second, a, "x").await, Err("taken"));
    assert_eq!(
        holding(&c, "display", "A").await.unwrap().as_deref(),
        Some("P")
    );

    // From here on the versions are fixed.
    act(&mut c, id, "carl", Action::Submit).await.unwrap();
    c.execute(
        "INSERT INTO hmi_doc (kind, name, major, minor, patch, doc, saved_by) VALUES ('display', 'A', 2, 0, 0, '{}', 'eve')",
        &[],
    )
    .await
    .unwrap();
    assert_eq!(seen(&c, Some(id)).await, with);
    let head = store::head(&c, id).await.unwrap();
    assert_eq!(
        head.authors,
        ["anna", "bert", "carl"],
        "not 'old' and 'eve'"
    );
    let items = store::items(&c, &head).await.unwrap();
    assert_eq!(items[0].newer.as_deref(), Some("2.0.0"));
    assert_eq!(
        act(&mut c, id, "Bert", Action::Approve).await,
        Err("own_work")
    );
    assert_eq!(act(&mut c, id, "eve", Action::Publish).await, Err("status"));
    act(&mut c, id, "eve", Action::Approve).await.unwrap();
    assert_eq!(seen(&c, None).await, before);

    act(&mut c, id, "carl", Action::Publish).await.unwrap();
    assert_eq!(seen(&c, None).await, with);
    assert_eq!(holding(&c, "display", "A").await.unwrap(), None);
    let notice = c
        .query_one("SELECT kind, body, items FROM operator_notice", &[])
        .await
        .unwrap();
    assert_eq!((notice.get(0), notice.get(1)), ("update", "New valves"));
    let told: Value = notice.get(2);
    assert_eq!(told[0]["note"], "note A");
    assert_eq!(told[0]["from"], "1.0.0");
    assert_eq!(told[0]["objects"], json!(["YV100102"]));

    act(&mut c, id, "carl", Action::Rollback).await.unwrap();
    assert_eq!(seen(&c, None).await, before);
    // Go on with it: the newest versions count again.
    act(&mut c, id, "carl", Action::Reopen).await.unwrap();
    assert_eq!(
        seen(&c, Some(id)).await,
        ["A 2.0.0", "B 1.0.0", "New 1.0.0"]
    );
    drop_schema(&c, &schema).await;
}

#[tokio::test]
async fn no_rollback_over_something_newer() {
    let Some((mut c, schema)) = database("packages_back").await else {
        return;
    };
    let mut done = Vec::new();
    for title in ["P", "Q"] {
        let id = store::create(&mut c, "carl", title).await.unwrap();
        fill(&mut c, id, vec![item(DocKind::Display, "A")], "text")
            .await
            .unwrap();
        for (user, a) in [
            ("carl", Action::Submit),
            ("eve", Action::Approve),
            ("eve", Action::Publish),
        ] {
            act(&mut c, id, user, a).await.unwrap();
        }
        c.execute(
            "INSERT INTO hmi_doc (kind, name, major, minor, patch, doc, saved_by) VALUES ('display', 'A', 2, 0, 0, '{}', 'x')
             ON CONFLICT DO NOTHING",
            &[],
        )
        .await
        .unwrap();
        done.push(id);
    }
    assert_eq!(
        act(&mut c, done[0], "carl", Action::Rollback).await,
        Err("moved_on")
    );
    act(&mut c, done[1], "carl", Action::Rollback)
        .await
        .unwrap();
    assert_eq!(seen(&c, None).await[0], "A 1.10.0");
    act(&mut c, done[0], "carl", Action::Rollback)
        .await
        .unwrap();
    assert_eq!(seen(&c, None).await[0], "A 1.0.0");

    // Renaming takes the packages along.
    let tx = c.transaction().await.unwrap();
    renamed(&tx, "display", "A", "Z").await.unwrap();
    tx.commit().await.unwrap();
    let left: i64 = c
        .query_one(
            "SELECT count(*) FROM hmi_package_item WHERE name = 'A'",
            &[],
        )
        .await
        .unwrap()
        .get(0);
    assert_eq!(left, 0);
    drop_schema(&c, &schema).await;
}

#[test]
fn testers_need_a_right() {
    let st = crate::test_support::state(String::new());
    let h = crate::test_support::headers;
    assert!(may(&st, &h("engineer"), ANY).is_ok());
    assert!(may(&st, &h("viewer"), ANY).is_err());
    let role = |r, f| st.rights.allowed("op", r, None, f);
    for f in ANY {
        assert!(!role(Role::Operator, f) && role(Role::Engineer, f), "{f}");
    }
}
