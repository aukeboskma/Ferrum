//! A database. Skipper only reads: PostgreSQL gets a session that refuses changes, and in
//! SQL Server every query runs in a transaction that is undone.

mod postgres;
mod server;

use crate::{Fault, FetchError, Table};
use skipper_model::fetch::{SqlServer, SqlSettings};
use std::time::Duration;
use tokio::time::timeout;

/// Most rows in one answer.
pub const MAX_ROWS: usize = 1000;

pub(crate) fn too_many() -> FetchError {
    let text = format!("the query gives more than {MAX_ROWS} rows; let it select fewer");
    FetchError::new(Fault::Answer, text)
}

/// A failure, and whether the connection can still be used.
pub(crate) struct Failed {
    pub error: FetchError,
    pub keep: bool,
}

enum Connection {
    Server(Box<server::Client>),
    Postgres(postgres::Client),
}

pub struct Sql {
    settings: SqlSettings,
    connection: Option<Connection>,
}

impl Sql {
    pub(crate) fn new(settings: SqlSettings) -> Sql {
        Sql {
            settings,
            connection: None,
        }
    }

    pub(crate) async fn fetch(&mut self, query: &str) -> Result<Table, FetchError> {
        // The server may have closed a connection since the last time; that is no failure.
        let used = self.connection.is_some();
        match self.once(query).await {
            Err(e) if used && e.fault == Fault::Unreachable => self.once(query).await,
            r => r,
        }
    }

    async fn once(&mut self, query: &str) -> Result<Table, FetchError> {
        let time = Duration::from_millis(self.settings.timeout_ms.max(100));
        let mut c = match self.connection.take() {
            Some(c) => c,
            None => {
                let wait = time.min(Duration::from_secs(10));
                let none = || FetchError::new(Fault::Unreachable, "the database does not answer");
                let s = &self.settings;
                let connecting = async {
                    Ok(match s.server {
                        SqlServer::SqlServer => {
                            Connection::Server(Box::new(server::connect(s).await?))
                        }
                        SqlServer::Postgres => Connection::Postgres(postgres::connect(s).await?),
                    })
                };
                timeout(wait, connecting).await.map_err(|_| none())??
            }
        };
        let asking = async {
            match &mut c {
                Connection::Server(c) => server::fetch(c, query).await,
                Connection::Postgres(c) => c.fetch(query).await,
            }
        };
        match timeout(time, asking).await {
            Ok(Ok(table)) => {
                self.connection = Some(c);
                Ok(table)
            }
            Ok(Err(f)) => {
                if f.keep {
                    self.connection = Some(c);
                }
                Err(f.error)
            }
            // The query may still run; this connection is of no use any more.
            Err(_) => Err(FetchError::new(Fault::Timeout, "no answer in time")),
        }
    }
}

/// `host` or `host:port`, also for IPv6 between brackets.
pub(crate) fn host_port(address: &str, port: u16) -> Result<(String, u16), FetchError> {
    let address = address.trim();
    let wrong = || FetchError::new(Fault::Settings, format!("`{address}` is not an address"));
    let (host, given) = match address.strip_prefix('[') {
        Some(rest) => {
            let (host, after) = rest.split_once(']').ok_or_else(wrong)?;
            (host, after.strip_prefix(':'))
        }
        None => match address.split_once(':') {
            Some((host, port)) => (host, Some(port)),
            None => (address, None),
        },
    };
    let port = match given {
        Some(p) => p.parse().map_err(|_| wrong())?,
        None => port,
    };
    if host.is_empty() {
        return Err(wrong());
    }
    Ok((host.to_string(), port))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses() {
        for (text, host, port) in [
            ("db", "db", 5),
            ("192.0.2.1:77", "192.0.2.1", 77),
            ("[fd00::1]:77", "fd00::1", 77),
            ("[fd00::1]", "fd00::1", 5),
        ] {
            assert_eq!(host_port(text, 5), Ok((host.to_string(), port)));
        }
        for text in ["", ":5", "db:x", "[a"] {
            assert!(host_port(text, 5).is_err(), "{text}");
        }
    }
}
