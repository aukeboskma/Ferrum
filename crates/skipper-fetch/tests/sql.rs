//! Against real databases. PostgreSQL: SKIPPER_TEST_PG, as for the other tests. SQL Server:
//! SKIPPER_TEST_MSSQL, `address user password` (for example of the container
//! `mcr.microsoft.com/mssql/server`). Skipped otherwise.

use serde_json::json;
use skipper_core::{DataType, Value};
use skipper_fetch::{run, Arg, Client, Data, Fault, Filled};
use skipper_model::fetch::{steps, Source, SqlServer, SqlSettings, Tls};
use std::time::{Duration, Instant};

fn postgres() -> Option<SqlSettings> {
    let conn = std::env::var("SKIPPER_TEST_PG").ok()?;
    let word = |k: &str| {
        let found = conn
            .split_whitespace()
            .find_map(|w| w.strip_prefix(k)?.strip_prefix('='));
        found.unwrap_or_default().to_string()
    };
    Some(SqlSettings {
        server: SqlServer::Postgres,
        address: match word("port").as_str() {
            "" => word("host"),
            p => format!("{}:{p}", word("host")),
        },
        database: word("dbname"),
        user: word("user"),
        password: word("password"),
        tls: Tls::Off,
        timeout_ms: 2000,
        ..Default::default()
    })
}

fn server() -> Option<SqlSettings> {
    let text = std::env::var("SKIPPER_TEST_MSSQL").ok()?;
    let mut w = text.split_whitespace().map(str::to_string);
    Some(SqlSettings {
        server: SqlServer::SqlServer,
        address: w.next()?,
        user: w.next()?,
        password: w.next()?,
        database: "master".into(),
        tls: Tls::Unchecked,
        timeout_ms: 2000,
        ..Default::default()
    })
}

async fn value(c: &mut Client, sql: &str, path: &str, ty: DataType) -> Result<Value, String> {
    let d = c.fetch(sql).await.map_err(|e| e.to_string())?;
    d.value(&steps(path)?, ty)
}

/// What both kinds have in common.
async fn common(s: &SqlSettings, slow: &str) {
    let mut c = Client::new(&Source::Sql(s.clone()));
    let orders = "SELECT * FROM (VALUES (1, 'A', 12.50), (2, 'B', NULL)) o (line, Product, kg)";
    let real = DataType::Real;
    assert_eq!(
        value(&mut c, orders, "kg", real).await,
        Ok(Value::Real(12.5))
    );
    let b = value(&mut c, orders, "[line=2].product", DataType::String(5)).await;
    assert_eq!(b, Ok(Value::String("B".into())));
    assert!(value(&mut c, orders, "[line=2].kg", real).await.is_err());
    assert_eq!(
        value(&mut c, orders, "count()", DataType::Int).await,
        Ok(Value::Int(2))
    );
    let Ok(Data::Table(t)) = c.fetch(orders).await else {
        panic!("no table")
    };
    // PostgreSQL makes names lower case.
    let columns = t.columns.join(",").to_lowercase();
    assert_eq!(columns, "line,product,kg");
    assert_eq!(t.rows[0], [json!(1), json!("A"), json!(12.5)]);
    // No rows, but the columns are there.
    let none = format!("{orders} WHERE line = 9");
    assert_eq!(
        value(&mut c, &none, "count()", DataType::Int).await,
        Ok(Value::Int(0))
    );

    let e = c
        .fetch("SELECT nothing FROM nowhere")
        .await
        .expect_err("no table");
    assert_eq!(e.fault, Fault::Answer);
    assert!(e.text.contains("nowhere"), "{e}");
    c.fetch(orders).await.expect("goes on after a mistake");
    let start = Instant::now();
    let e = c.fetch(slow).await.expect_err("too slow");
    assert_eq!(e.fault, Fault::Timeout, "{e}");
    assert!(start.elapsed() < Duration::from_secs(4));
    c.fetch(orders).await.expect("goes on after a slow one");

    let mut wrong = s.clone();
    wrong.password = "wrong".into();
    let e = Client::new(&Source::Sql(wrong))
        .fetch(orders)
        .await
        .expect_err("password");
    assert_eq!(e.fault, Fault::Login, "{e}");
    let mut away = s.clone();
    away.address = "127.0.0.1:1".into();
    let e = Client::new(&Source::Sql(away))
        .fetch(orders)
        .await
        .expect_err("nobody");
    assert_eq!(e.fault, Fault::Unreachable, "{e}");
}

#[tokio::test]
async fn reads_from_postgres() {
    let Some(s) = postgres() else {
        return eprintln!("SKIPPER_TEST_PG not set, skipping");
    };
    common(&s, "SELECT pg_sleep(5)").await;
    let mut c = Client::new(&Source::Sql(s));
    let sql = "SELECT true AS b, now()::date AS d, '2026-03-01 12:00'::timestamp AS t, 'x'::char(3) AS c, 9007199254740993 AS n";
    let Ok(Data::Table(t)) = c.fetch(sql).await else {
        panic!("no table")
    };
    assert_eq!(t.rows[0][0], json!(true));
    assert_eq!(t.rows[0][4], json!(9_007_199_254_740_993_i64));
    let at = value(&mut c, sql, "t", DataType::DateTime)
        .await
        .expect("time");
    assert_eq!(at.to_string(), "2026-03-01 12:00:00");

    // Changes are refused, also when somebody tries to get around it.
    for sql in [
        "CREATE TABLE skipper_fetch_no (a int)",
        "SELECT 1; SET transaction_read_only = off",
    ] {
        let e = c.fetch(sql).await.expect_err(sql);
        assert_eq!(e.fault, Fault::Answer, "{e}");
    }
    let e = c
        .fetch("SELECT generate_series(1, 5000)")
        .await
        .expect_err("many");
    assert!(e.text.contains("1000"), "{e}");
    c.fetch("SELECT 1").await.expect("goes on");
    // The server closes the connection between two requests.
    let _ = c
        .fetch("SELECT pg_terminate_backend(pg_backend_pid())")
        .await;
    c.fetch("SELECT 1").await.expect("connects again");
}

#[tokio::test]
async fn reads_from_sql_server() {
    let Some(s) = server() else {
        return eprintln!("SKIPPER_TEST_MSSQL not set, skipping");
    };
    common(&s, "WAITFOR DELAY '00:00:05'; SELECT 1 AS a").await;
    let mut c = Client::new(&Source::Sql(s.clone()));
    let sql = "SELECT CAST(1 AS bit) b, CAST('2026-03-01T12:00:00' AS datetime) t, CAST('2026-03-01' AS date) d,
        CAST('2026-03-01T12:00:00.5' AS datetime2) t2, CAST('12:30' AS time) c, CAST(-0.25 AS decimal(9,3)) n, CAST(7 AS decimal(5,0)) z,
        CAST(1.5 AS money) m, CAST(0.1 AS real) r, N'Crème' x, CAST(9007199254740993 AS bigint) l, NULL e";
    let Ok(Data::Table(t)) = c.fetch(sql).await else {
        panic!("no table")
    };
    let want = json!([
        true,
        "2026-03-01 12:00:00",
        "2026-03-01",
        "2026-03-01 12:00:00.500",
        "12:30:00",
        -0.25,
        7,
        1.5,
        0.1,
        "Crème",
        9_007_199_254_740_993_i64,
        null
    ]);
    // `-0.250` is a number with the same value but another text.
    assert_eq!(serde_json::to_value(&t.rows[0]).expect("json"), want);

    // A stored procedure may be asked; what a query changes is undone.
    c.fetch("EXEC sp_who").await.expect("procedure");
    let make = "IF OBJECT_ID('skipper_fetch_no') IS NULL CREATE TABLE skipper_fetch_no (a int); INSERT skipper_fetch_no VALUES (1); SELECT a FROM skipper_fetch_no";
    c.fetch(make).await.expect("inside the transaction");
    let e = c
        .fetch("SELECT a FROM skipper_fetch_no")
        .await
        .expect_err("undone");
    assert_eq!(e.fault, Fault::Answer, "{e}");
    let many = "SELECT TOP 5000 a.object_id FROM sys.all_objects a CROSS JOIN sys.all_objects b";
    let e = c.fetch(many).await.expect_err("many");
    assert!(e.text.contains("1000"), "{e}");
    c.fetch("SELECT 1 AS a").await.expect("goes on");

    let mut strict = s.clone();
    strict.tls = Tls::Verify;
    let e = Client::new(&Source::Sql(strict))
        .fetch("SELECT 1")
        .await
        .expect_err("own certificate");
    assert_eq!(e.fault, Fault::Tls, "{e}");
    let mut plain = s;
    plain.tls = Tls::Off;
    Client::new(&Source::Sql(plain))
        .fetch("SELECT 1 AS a")
        .await
        .expect("not encrypted");
}

fn one(v: serde_json::Value) -> Filled {
    Filled::Value(Arg::from_json(&v).expect("one value"))
}

fn text(s: &str) -> Filled {
    Filled::Text(s.into())
}

/// Values go beside the text, whatever is in them.
async fn values(s: &SqlSettings) {
    let nasty = "x'); DROP TABLE t; -- {me}";
    let mut c = Client::new(&Source::Sql(s.clone()));
    let (int, float) = match s.server {
        SqlServer::Postgres => ("::int", "::float8"),
        SqlServer::SqlServer => ("", ""),
    };
    let query = [
        text("SELECT "),
        one(json!(nasty)),
        text(" AS a, "),
        one(json!(5)),
        text(&format!("{int} + 1 AS b, ")),
        one(json!(0.1)),
        text(&format!("{float} AS c, CAST(")),
        one(json!("2026-03-01")),
        text(" AS date) AS d, "),
        one(json!(null)),
        text(" AS e"),
    ];
    let Ok(Data::Table(t)) = c.ask(&query).await else {
        panic!("no table: {:?}", c.ask(&query).await)
    };
    assert_eq!(t.columns, ["a", "b", "c", "d", "e"]);
    let want = json!([nasty, 6, 0.1, "2026-03-01", null]);
    assert_eq!(json!(t.rows[0]), want);
}

async fn count(s: &SqlSettings, table: &str) -> serde_json::Value {
    let q = [text(&format!("SELECT count(*) AS n FROM {table}"))];
    run(s, &q, false).await.expect("count").rows[0][0].clone()
}

#[tokio::test]
async fn runs_in_postgres() {
    let Some(s) = postgres() else {
        return eprintln!("SKIPPER_TEST_PG not set, skipping");
    };
    values(&s).await;
    for sql in [
        "DROP TABLE IF EXISTS skipper_run",
        "CREATE TABLE skipper_run (batch text, n int)",
        "CREATE OR REPLACE PROCEDURE skipper_report(b text, INOUT n int) LANGUAGE plpgsql AS $$ BEGIN INSERT INTO skipper_run VALUES (b, n); n := n + 1; END $$",
    ] {
        run(&s, &[text(sql)], true).await.expect(sql);
    }
    let call = |b: &str| {
        [
            text("CALL skipper_report("),
            one(json!(b)),
            text(", "),
            one(json!(7)),
            text(")"),
        ]
    };
    let t = run(&s, &call("B1"), true).await.expect("runs");
    assert_eq!(
        (t.columns.as_slice(), &t.rows[0][0]),
        (&["n".to_string()][..], &json!(8))
    );
    run(&s, &call("B2"), false).await.expect("tried");
    assert_eq!(count(&s, "skipper_run").await, json!(1), "a try is undone");
    // Reading cannot start it.
    let e = Client::new(&Source::Sql(s.clone())).ask(&call("B3")).await;
    assert_eq!(e.expect_err("read only").fault, Fault::Answer);
    // All types that a result can have.
    let q = [
        text("SELECT 12.50::numeric(9,2), -0.0005::numeric, 123456789.1::numeric, 10000::numeric, 0::numeric, 'NaN'::numeric, 1.5::float4, '2026-03-01 12:00'::timestamp, '{\"a\":1}'::jsonb, '00000000-0000-0000-0000-00000000000a'::uuid, 'x'::char(3), "),
        one(json!(true)),
        text("::bool"),
    ];
    let t = run(&s, &q, true).await.expect("types");
    let want = json!([
        12.50,
        -0.0005,
        123456789.1,
        10000,
        0,
        null,
        1.5,
        "2026-03-01 12:00:00",
        "{\"a\":1}",
        "00000000-0000-0000-0000-00000000000a",
        "x  ",
        true
    ]);
    assert_eq!(serde_json::to_value(&t.rows[0]).expect("json"), want);
    // Too slow: PostgreSQL undoes it, and that is known.
    let slow = "WITH a AS (INSERT INTO skipper_run VALUES ('slow', 1)) SELECT pg_sleep(5)";
    let e = run(&s, &[text(slow)], true).await.expect_err("slow");
    assert_eq!((e.error.fault, e.again), (Fault::Timeout, false));
    assert!(!e.error.text.contains("check whether"), "{}", e.error);
    assert_eq!(count(&s, "skipper_run").await, json!(1));
    nobody(&s).await;
    run(&s, &[text("DROP TABLE skipper_run")], true)
        .await
        .expect("drop");
}

/// Without a connection it was certainly not carried out.
async fn nobody(s: &SqlSettings) {
    let mut away = s.clone();
    away.address = "127.0.0.1:1".into();
    let e = run(&away, &[text("SELECT 1")], true).await;
    let e = e.expect_err("nobody");
    assert_eq!((e.error.fault, e.again), (Fault::Unreachable, true));
}

#[tokio::test]
async fn runs_in_sql_server() {
    let Some(s) = server() else {
        return eprintln!("SKIPPER_TEST_MSSQL not set, skipping");
    };
    values(&s).await;
    for sql in [
        "DROP TABLE IF EXISTS skipper_run",
        "CREATE TABLE skipper_run (batch nvarchar(40), n int, at datetime)",
        "CREATE OR ALTER PROCEDURE skipper_report @batch nvarchar(40), @n int, @at datetime = NULL AS BEGIN SET NOCOUNT ON; INSERT skipper_run VALUES (@batch, @n, @at); SELECT @n + 1 AS n; RETURN 5 END",
        "CREATE OR ALTER PROCEDURE skipper_log @batch nvarchar(40) AS INSERT skipper_run VALUES (@batch, 0, NULL)",
        "CREATE OR ALTER PROCEDURE skipper_wrong AS BEGIN SELECT 1 AS a; THROW 50001, 'no such batch', 1 END",
        "CREATE OR ALTER PROCEDURE skipper_open AS BEGIN BEGIN TRAN; INSERT skipper_run VALUES ('open', 0, NULL) END",
    ] {
        run(&s, &[text(sql)], true).await.expect(sql);
    }
    let call = |b: &str| {
        [
            text("EXEC skipper_report @batch = "),
            one(json!(b)),
            text(", @n = "),
            one(json!(7)),
            text(", @at = "),
            one(json!("2026-03-01")),
        ]
    };
    let t = run(&s, &call("B1"), true).await.expect("runs");
    assert_eq!(json!(t), json!({ "columns": ["n"], "rows": [[8]] }));
    run(&s, &call("B2"), false).await.expect("tried");
    assert_eq!(count(&s, "skipper_run").await, json!(1), "a try is undone");
    let read = Client::new(&Source::Sql(s.clone())).ask(&call("B3")).await;
    read.expect("reads its answer");
    assert_eq!(
        count(&s, "skipper_run").await,
        json!(1),
        "reading is undone"
    );
    // The value a procedure returns, and one without rows.
    let returned = [
        text("DECLARE @r int; EXEC @r = skipper_log "),
        one(json!("B4")),
        text("; SELECT @r AS result"),
    ];
    let t = run(&s, &returned, true).await.expect("returned");
    assert_eq!(json!(t.rows), json!([[0]]));
    let log = [text("EXEC skipper_log "), one(json!("B5"))];
    let t = run(&s, &log, true).await.expect("no rows");
    assert!(t.columns.is_empty());
    assert_eq!(count(&s, "skipper_run").await, json!(3));

    // An error after the first rows is an error.
    let e = run(&s, &[text("EXEC skipper_wrong")], true).await;
    let e = e.expect_err("throws");
    assert!(e.error.text.contains("no such batch"), "{}", e.error);
    assert!(!e.again);
    let e = run(&s, &[text("EXEC skipper_open")], true).await;
    let e = e.expect_err("open transaction");
    // SQL Server says so itself when the procedure was called with values.
    assert!(
        e.error.text.to_lowercase().contains("transaction"),
        "{}",
        e.error
    );
    assert_eq!(count(&s, "skipper_run").await, json!(3));
    let slow = [text("WAITFOR DELAY '00:00:05'")];
    let e = run(&s, &slow, true).await.expect_err("slow");
    assert_eq!((e.error.fault, e.again), (Fault::Timeout, false));
    assert!(e.error.text.contains("check whether"), "{}", e.error);
    nobody(&s).await;
    for sql in [
        "DROP PROCEDURE skipper_report, skipper_log, skipper_wrong, skipper_open",
        "DROP TABLE skipper_run",
    ] {
        run(&s, &[text(sql)], true).await.expect(sql);
    }
}
