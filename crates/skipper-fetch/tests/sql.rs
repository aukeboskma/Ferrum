//! Against real databases. PostgreSQL: SKIPPER_TEST_PG, as for the other tests. SQL Server:
//! SKIPPER_TEST_MSSQL, `address user password` (for example of the container
//! `mcr.microsoft.com/mssql/server`). Skipped otherwise.

use serde_json::json;
use skipper_core::{DataType, Value};
use skipper_fetch::{Client, Data, Fault};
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
