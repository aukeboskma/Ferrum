//! Figures of a PostgreSQL on this VM: connections, database sizes, replication.

use serde_json::{json, Value as Json};
use std::time::Duration;
use tokio_postgres::Client;

pub struct Postgres {
    conn: String,
    client: Option<Client>,
}

impl Postgres {
    pub fn new(conn: String) -> Postgres {
        Postgres { conn, client: None }
    }

    /// `Err` holds the reason the database cannot be read.
    pub async fn read(&mut self) -> Result<Json, String> {
        if self.client.as_ref().is_none_or(|c| c.is_closed()) {
            let fut = tokio_postgres::connect(&self.conn, tokio_postgres::NoTls);
            let (client, connection) = tokio::time::timeout(Duration::from_secs(5), fut)
                .await
                .map_err(|_| "database does not answer".to_string())?
                .map_err(|e| e.to_string())?;
            tokio::spawn(connection);
            self.client = Some(client);
        }
        let Some(c) = &self.client else {
            return Err("not connected".into());
        };
        let r = tokio::time::timeout(Duration::from_secs(5), query(c)).await;
        match r {
            Ok(Ok(v)) => Ok(v),
            Ok(Err(e)) => {
                self.client = None;
                Err(e.to_string())
            }
            Err(_) => {
                self.client = None;
                Err("database does not answer".into())
            }
        }
    }
}

async fn query(c: &Client) -> Result<Json, tokio_postgres::Error> {
    let row = c
        .query_one(
            // Only what takes one of `max_connections`, and without those kept for the
            // administrator (the second setting came with PostgreSQL 16).
            // The type of somebody else's connection is hidden from this user.
            "SELECT (SELECT count(*) FROM pg_stat_activity
                       WHERE datid IS NOT NULL AND usesysid IS NOT NULL
                         AND coalesce(backend_type, 'client backend') = 'client backend')::bigint,
                    current_setting('max_connections')::bigint
                      - current_setting('superuser_reserved_connections')::bigint
                      - coalesce(current_setting('reserved_connections', true), '0')::bigint,
                    pg_is_in_recovery(),
                    (SELECT coalesce(max(extract(epoch FROM now() - query_start)), 0)::float8
                       FROM pg_stat_activity WHERE state = 'active' AND query_start IS NOT NULL
                         AND backend_type = 'client backend'),
                    (SELECT coalesce(json_agg(json_build_object('db', datname,
                              'mb', round(pg_database_size(datname) / 1048576.0))), '[]'::json)
                       FROM pg_database WHERE datname LIKE 'skipper%'),
                    (SELECT coalesce(json_agg(json_build_object('to', client_addr::text, 'state', state,
                              'lag_s', extract(epoch FROM replay_lag))), '[]'::json)
                       FROM pg_stat_replication)",
            &[],
        )
        .await?;
    let connections: i64 = row.get(0);
    let max: i64 = row.get(1);
    Ok(json!({
        "connections": connections,
        "max_connections": max,
        "replica": row.get::<_, bool>(2),
        "longest_query_s": row.get::<_, f64>(3),
        "databases": row.get::<_, Json>(4),
        "replication": row.get::<_, Json>(5),
    }))
}
