//! # skipper-historian
//!
//! Stores process values in PostgreSQL. When the TimescaleDB extension is
//! available the `sample` table becomes a hypertable with compression;
//! without it Skipper still works on plain PostgreSQL (14+).
//!
//! * [`Historian`] is the writer: it buffers samples and writes them in bulk
//!   with `COPY ... BINARY`, the fastest way into PostgreSQL. When the
//!   database is unreachable it keeps buffering (up to a limit) and writes
//!   everything once the database is back.
//! * [`reader`] queries raw and aggregated history.
//! * [`schema`] creates and migrates the tables.
//!
//! Operator actions and other audit events do **not** go here; they go to the
//! separate audit database (`skipper-audit`).

pub mod reader;
pub mod schema;
mod writer;

pub use writer::{Historian, HistorianConfig, HistorianStats};

/// Connect with a libpq-style connection string, e.g.
/// `host=127.0.0.1 user=skipper password=... dbname=skipper_history`. See [`skipper_pg::connect`]
/// for a database on two servers.
pub async fn connect(conn: &str) -> Result<tokio_postgres::Client, tokio_postgres::Error> {
    let (client, connection) = skipper_pg::connect(conn).await?;
    tokio::spawn(async move {
        if let Err(e) = connection.await {
            tracing::warn!(error = %e, "historian database connection closed");
        }
    });
    Ok(client)
}
