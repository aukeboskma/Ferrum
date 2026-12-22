//! Keeps the connection of a [`ConfigStore`](crate::ConfigStore) alive.
//!
//! When the database goes away (a restart, an upgrade), a background task connects again and
//! puts the new client in place. Calls in the meantime fail at once instead of waiting for
//! the database: the runtime renews its redundancy lease through the same store and must
//! notice in time that it cannot.

use std::sync::{Arc, Weak};
use std::time::Duration;
use tokio::sync::Mutex;
use tokio_postgres::tls::NoTlsStream;
use tokio_postgres::{Client, Connection, Error, NoTls, Socket};

const RETRY: Duration = Duration::from_secs(1);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);

/// Share `client` and keep it connected until the last strong reference is gone.
pub(crate) fn keep_connected(
    conn: &str,
    client: Client,
    connection: Connection<Socket, NoTlsStream>,
) -> Arc<Mutex<Client>> {
    let shared = Arc::new(Mutex::new(client));
    tokio::spawn(supervise(
        conn.to_string(),
        Arc::downgrade(&shared),
        connection,
    ));
    shared
}

async fn supervise(
    conn: String,
    shared: Weak<Mutex<Client>>,
    mut connection: Connection<Socket, NoTlsStream>,
) {
    loop {
        if let Err(e) = connection.await {
            tracing::warn!(error = %e, "configuration database connection closed");
        }
        connection = loop {
            // The store itself is gone: a normal close.
            if shared.strong_count() == 0 {
                return;
            }
            tokio::time::sleep(RETRY).await;
            let Some((client, connection)) = connect(&conn).await else {
                continue;
            };
            let Some(store) = shared.upgrade() else {
                return;
            };
            *store.lock().await = client;
            tracing::info!("configuration database connected again");
            break connection;
        };
    }
}

async fn connect(conn: &str) -> Option<(Client, Connection<Socket, NoTlsStream>)> {
    let attempt: Result<_, Error> =
        tokio::time::timeout(CONNECT_TIMEOUT, tokio_postgres::connect(conn, NoTls))
            .await
            .ok()?;
    attempt
        .inspect_err(|e| tracing::debug!(error = %e, "configuration database still unavailable"))
        .ok()
}
