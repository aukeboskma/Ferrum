//! Views and functions on the historian for other software, such as a data warehouse on Microsoft SQL Server
//! or a query tool. They are in the schema `export` of the history database, and a read-only
//! account (`skipper-fleet reader`) sees nothing else. See `docs/data-for-others.md`.
//!
//! The tables may change, these views are what others build on: only add columns, at the end.
//! Text is `varchar`, because the ODBC driver treats `text` as a large object.

use std::time::Duration;
use tokio_postgres::Client;
use tracing::{info, warn};

/// Each view starts with a line `-- needs: <tables>`. Tables of a part that was never used on
/// this server do not exist, so its view waits for them.
const VIEWS: &str = concat!(
    include_str!("export_views.sql"),
    include_str!("export_functions.sql")
);
const NEEDS: &str = "-- needs: ";
/// Someone may be reading a view for minutes; replacing it must not hold up others behind it.
const LOCK_TIMEOUT: &str = "SET LOCAL lock_timeout = '2s'";
const RETRY: Duration = Duration::from_secs(60);

fn views() -> impl Iterator<Item = (Vec<&'static str>, &'static str)> {
    VIEWS.split(NEEDS).skip(1).filter_map(|part| {
        let (tables, sql) = part.split_once('\n')?;
        Some((tables.split(", ").collect(), sql))
    })
}

/// `VIEW` or `FUNCTION`, and its name.
fn made(sql: &str) -> (&'static str, &str) {
    let after = |kind| {
        let (_, rest) = sql.split_once(&format!("CREATE OR REPLACE {kind} "))?;
        rest.split([' ', '(']).next()
    };
    match after("VIEW") {
        Some(name) => ("VIEW", name),
        None => ("FUNCTION", after("FUNCTION").unwrap_or_default()),
    }
}

/// Make or replace the views. Returns whether all of them are there.
async fn apply(client: &mut Client, schema: &str) -> Result<bool, tokio_postgres::Error> {
    let mut complete = true;
    for (tables, sql) in views() {
        let tx = client.transaction().await?;
        // Several servers start at the same time.
        tx.batch_execute(&format!(
            "{LOCK_TIMEOUT}; SELECT pg_advisory_xact_lock(7_202_691); CREATE SCHEMA IF NOT EXISTS {schema}"
        ))
        .await?;
        let missing = "SELECT 1 FROM unnest($1::text[]) t WHERE to_regclass(t) IS NULL LIMIT 1";
        if tx.query_opt(missing, &[&tables]).await?.is_some() {
            complete = false;
            continue;
        }
        let sql = sql.replace("export.", &format!("{schema}."));
        let (kind, name) = made(&sql);
        // The comment tells which text made the view: the same one is left alone.
        let same = match kind {
            "VIEW" => "SELECT obj_description(to_regclass($1), 'pg_class') = md5($2)",
            _ => "SELECT obj_description(to_regproc($1), 'pg_proc') = md5($2)",
        };
        let same: Option<bool> = tx.query_one(same, &[&name, &sql]).await?.get(0);
        if same != Some(true) {
            tx.batch_execute(&sql).await?;
            let hash: String = tx.query_one("SELECT md5($1)", &[&sql]).await?.get(0);
            tx.batch_execute(&format!("COMMENT ON {kind} {name} IS '{hash}'"))
                .await?;
            tx.commit().await?;
            info!(name, "made a {} for other software", kind.to_lowercase());
        }
    }
    Ok(complete)
}

/// Keep trying until every view is there. Nothing else waits for it.
pub fn spawn(conn: String) {
    tokio::spawn(async move {
        let mut told = false;
        loop {
            // When there is no connection, the historian itself reports it.
            if let Ok(mut c) = skipper_historian::connect(&conn).await {
                match apply(&mut c, "export").await {
                    Ok(true) => return,
                    Ok(false) => {}
                    Err(e) if !told => {
                        told = true;
                        warn!(error = %e, "could not make the views for other software; trying again");
                    }
                    Err(_) => {}
                }
            }
            tokio::time::sleep(RETRY).await;
        }
    });
}

#[cfg(test)]
#[path = "export_views_tests.rs"]
mod tests;
