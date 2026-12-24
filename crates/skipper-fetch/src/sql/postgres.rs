//! PostgreSQL. Values come as text, which works for every type it has.

use super::{host_port, too_many, Failed, MAX_ROWS};
use crate::{chain, tls, Fault, FetchError, Table};
use futures_util::{pin_mut, TryStreamExt};
use serde_json::Value as Json;
use skipper_model::fetch::{SqlSettings, Tls};
use std::collections::HashMap;
use tokio_postgres::config::SslMode;
use tokio_postgres::error::SqlState;
use tokio_postgres::types::Type;
use tokio_postgres::{Config, Error, NoTls, SimpleQueryMessage};
use tokio_postgres_rustls::MakeRustlsConnect;
use tracing::debug;

pub(crate) struct Client {
    client: tokio_postgres::Client,
    /// Column types per query.
    known: HashMap<String, Vec<Type>>,
}

pub(crate) async fn connect(s: &SqlSettings) -> Result<Client, FetchError> {
    let (host, port) = host_port(&s.address, 5432)?;
    let mut c = Config::new();
    c.host(host)
        .port(port)
        .dbname(s.database.trim())
        .user(s.user.trim())
        .password(&s.password)
        .application_name("skipper");
    let client = if s.tls == Tls::Off {
        c.ssl_mode(SslMode::Disable);
        let (client, connection) = c.connect(NoTls).await.map_err(|e| connecting(&e))?;
        tokio::spawn(async move {
            if let Err(e) = connection.await {
                debug!(error = %e, "connection closed");
            }
        });
        client
    } else {
        c.ssl_mode(SslMode::Require);
        let tls = tls::client(s.tls, &s.ca_pem).map_err(|e| FetchError::new(Fault::Settings, e))?;
        let tls = MakeRustlsConnect::new(tls);
        let (client, connection) = c.connect(tls).await.map_err(|e| connecting(&e))?;
        tokio::spawn(async move {
            if let Err(e) = connection.await {
                debug!(error = %e, "connection closed");
            }
        });
        client
    };
    let set = format!(
        "SET SESSION CHARACTERISTICS AS TRANSACTION READ ONLY; SET statement_timeout = {}",
        s.timeout_ms.max(100)
    );
    client
        .batch_execute(&set)
        .await
        .map_err(|e| connecting(&e))?;
    Ok(Client {
        client,
        known: HashMap::new(),
    })
}

fn connecting(e: &Error) -> FetchError {
    let text = chain(e);
    let fault = match e.code() {
        Some(c) if c.code().starts_with("28") || *c == SqlState::INVALID_CATALOG_NAME => {
            Fault::Login
        }
        Some(_) => Fault::Unreachable,
        None if text.contains("certificate") || text.to_lowercase().contains("tls") => Fault::Tls,
        None => Fault::Unreachable,
    };
    FetchError::new(fault, text)
}

fn failed(e: &Error) -> Failed {
    let fault = match e.code() {
        _ if e.is_closed() => Fault::Unreachable,
        Some(c) if *c == SqlState::QUERY_CANCELED => Fault::Timeout,
        // The server stops, or a network connection breaks.
        Some(c) if c.code().starts_with("57P") || c.code().starts_with("08") => Fault::Unreachable,
        Some(_) => Fault::Answer,
        None => Fault::Unreachable,
    };
    let text = match e.as_db_error() {
        Some(d) => format!("the database refuses the query: {}", d.message()),
        None => chain(e),
    };
    Failed {
        keep: fault != Fault::Unreachable,
        error: FetchError::new(fault, text),
    }
}

impl Client {
    pub(crate) async fn fetch(&mut self, query: &str) -> Result<Table, Failed> {
        // Also makes sure that it is one statement: a second one could allow changes.
        if !self.known.contains_key(query) {
            let s = self.client.prepare(query).await.map_err(|e| failed(&e))?;
            let types = s.columns().iter().map(|c| c.type_().clone()).collect();
            self.known.insert(query.to_string(), types);
        }
        let types = &self.known[query];
        let rows = self.client.simple_query_raw(query);
        let rows = rows.await.map_err(|e| failed(&e))?;
        pin_mut!(rows);
        let mut out = Table::default();
        while let Some(m) = rows.try_next().await.map_err(|e| failed(&e))? {
            match m {
                SimpleQueryMessage::RowDescription(c) => {
                    out.columns = c.iter().map(|c| c.name().to_string()).collect();
                }
                SimpleQueryMessage::Row(r) => {
                    if out.rows.len() == MAX_ROWS {
                        // The rest is still on its way.
                        return Err(Failed {
                            error: too_many(),
                            keep: false,
                        });
                    }
                    let cell = |i| cell(r.get(i), types.get(i));
                    out.rows.push((0..r.len()).map(cell).collect());
                }
                _ => {}
            }
        }
        Ok(out)
    }
}

fn cell(text: Option<&str>, ty: Option<&Type>) -> Json {
    let Some(text) = text else {
        return Json::Null;
    };
    let number = [
        Type::INT2,
        Type::INT4,
        Type::INT8,
        Type::OID,
        Type::FLOAT4,
        Type::FLOAT8,
        Type::NUMERIC,
    ];
    match ty {
        Some(t) if *t == Type::BOOL => Json::Bool(text == "t"),
        Some(t) if number.contains(t) => text
            .parse()
            .map(Json::Number)
            .unwrap_or_else(|_| text.into()),
        _ => text.into(),
    }
}
