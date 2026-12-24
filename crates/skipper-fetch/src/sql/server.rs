//! Microsoft SQL Server.

use super::{host_port, too_many, Failed, MAX_ROWS};
use crate::{tls, Fault, FetchError, Table};
use chrono::{DateTime, FixedOffset, NaiveDate, NaiveDateTime, NaiveTime};
use futures_util::TryStreamExt;
use serde_json::{Number, Value as Json};
use skipper_model::fetch::{SqlSettings, Tls};
use std::time::Duration;
use tiberius::{error::Error, SqlBrowser};
use tiberius::{AuthMethod, ColumnData, Config, EncryptionLevel, FromSql, QueryItem};
use tokio::net::TcpStream;
use tokio_util::compat::{Compat, TokioAsyncWriteCompatExt};

pub(crate) type Client = tiberius::Client<Compat<TcpStream>>;

/// Login failed, and the database cannot be opened with this login.
const LOGIN: [u32; 5] = [18456, 18452, 18486, 18488, 4060];

pub(crate) async fn connect(s: &SqlSettings) -> Result<Client, FetchError> {
    let mut c = Config::new();
    let address = s.address.trim();
    match address.split_once('\\') {
        // Its port comes from the SQL Server Browser, unless it is given.
        Some((host, instance)) if !instance.contains(':') && !host.contains(':') => {
            c.host(host);
            c.instance_name(instance);
        }
        _ => {
            // `server\INSTANCE:1433` and `server:1433\INSTANCE`: the port says enough.
            let plain = match address.split_once('\\') {
                Some((host, _)) if host.contains(':') => host.to_string(),
                Some((host, instance)) => {
                    let port = instance.split_once(':').map_or("", |(_, p)| p);
                    format!("{host}:{port}")
                }
                None => address.to_string(),
            };
            let (host, port) = host_port(&plain, 1433)?;
            c.host(host);
            c.port(port);
        }
    }
    c.database(s.database.trim());
    c.application_name("skipper");
    c.authentication(AuthMethod::sql_server(s.user.trim(), &s.password));
    c.handshake_timeout(None);
    c.command_timeout(Some(Duration::from_millis(s.timeout_ms.max(100))));
    match s.tls {
        // The login itself is always encrypted when the server can.
        Tls::Off => {
            c.encryption(EncryptionLevel::Off);
            c.trust_cert();
        }
        Tls::Unchecked => {
            c.encryption(EncryptionLevel::Required);
            c.trust_cert();
        }
        Tls::Verify => {
            c.encryption(EncryptionLevel::Required);
            if !s.ca_pem.trim().is_empty() {
                tls::check_certificates(&s.ca_pem)
                    .map_err(|e| FetchError::new(Fault::Settings, e))?;
                c.trust_cert_ca_bundle(s.ca_pem.trim().as_bytes());
            }
        }
    }
    let mut moved = false;
    loop {
        let tcp = TcpStream::connect_named(&c).await;
        let tcp = tcp.map_err(|e| connecting(&e))?;
        match tiberius::Client::connect(c.clone(), tcp.compat_write()).await {
            Ok(client) => return Ok(client),
            // A server of an availability group sends its readers to another one.
            Err(Error::Routing { host, port }) if !moved => {
                moved = true;
                c.host(host);
                c.port(port);
            }
            Err(e) => return Err(connecting(&e)),
        }
    }
}

fn connecting(e: &Error) -> FetchError {
    let text = e.to_string();
    let fault = match e {
        Error::Server(t) if LOGIN.contains(&t.code()) => Fault::Login,
        Error::Tls(_) => Fault::Tls,
        _ if text.contains("certificate") || text.contains("ncryption") => Fault::Tls,
        _ => Fault::Unreachable,
    };
    match e {
        Error::Server(t) => FetchError::new(fault, t.message()),
        _ => FetchError::new(fault, text),
    }
}

fn failed(e: &Error) -> Failed {
    let (fault, text) = match e {
        Error::Server(t) => (
            Fault::Answer,
            format!("the database refuses the query: {}", t.message()),
        ),
        Error::Io { kind, .. } if *kind == std::io::ErrorKind::TimedOut => {
            (Fault::Timeout, "no answer in time".to_string())
        }
        Error::Io { .. } | Error::Protocol(_) => (Fault::Unreachable, e.to_string()),
        _ => (Fault::Answer, e.to_string()),
    };
    // Only an answer of the server itself leaves the connection as it was; and an error
    // may have ended the batch halfway, so the transaction is looked at first.
    Failed {
        keep: matches!(e, Error::Server(_)),
        error: FetchError::new(fault, text),
    }
}

pub(crate) async fn fetch(c: &mut Client, query: &str) -> Result<Table, Failed> {
    const UNDO: &str = "WHILE @@TRANCOUNT > 0 ROLLBACK TRANSACTION";
    // In batches of their own: a query may have to be the first of its batch.
    run(c, &format!("{UNDO}; SET XACT_ABORT ON; BEGIN TRANSACTION")).await?;
    let found = rows(c, query).await;
    if found.as_ref().err().is_none_or(|f| f.keep) {
        run(c, UNDO).await?;
    }
    found
}

async fn run(c: &mut Client, sql: &str) -> Result<(), Failed> {
    let r = c.simple_query(sql).await.map_err(|e| failed(&e))?;
    r.into_results().await.map(drop).map_err(|e| failed(&e))
}

/// The rows of the first result: a stored procedure can give several.
async fn rows(c: &mut Client, query: &str) -> Result<Table, Failed> {
    let mut stream = c.simple_query(query).await.map_err(|e| failed(&e))?;
    let mut out = Table::default();
    while let Some(item) = stream.try_next().await.map_err(|e| failed(&e))? {
        match item {
            QueryItem::Metadata(m) if m.result_index() == 0 => {
                let names = m.columns().iter().map(|c| c.name().to_string());
                out.columns = names.collect();
            }
            QueryItem::Row(r) if r.result_index() == 0 => {
                if out.rows.len() == MAX_ROWS {
                    return Err(Failed {
                        error: too_many(),
                        keep: false,
                    });
                }
                out.rows.push(r.cells().map(|(_, d)| cell(d)).collect());
            }
            _ => {}
        }
    }
    if out.columns.is_empty() {
        return Err(Failed {
            error: FetchError::new(Fault::Answer, "the query gives no rows and no columns"),
            keep: true,
        });
    }
    Ok(out)
}

fn cell(d: &ColumnData<'static>) -> Json {
    fn time<'a, T: FromSql<'a> + ToString>(d: &'a ColumnData<'static>) -> Json {
        match T::from_sql(d) {
            Ok(Some(t)) => t.to_string().into(),
            _ => Json::Null,
        }
    }
    match d {
        ColumnData::U8(v) => (*v).into(),
        ColumnData::I16(v) => (*v).into(),
        ColumnData::I32(v) => (*v).into(),
        ColumnData::I64(v) => (*v).into(),
        // By way of text, so 0.1 does not become 0.10000000149.
        ColumnData::F32(v) => v.and_then(|v| v.to_string().parse().ok()).into_number(),
        ColumnData::F64(v) => v.and_then(Number::from_f64).into_number(),
        ColumnData::Bit(v) => (*v).into(),
        ColumnData::String(v) => v.as_deref().into(),
        ColumnData::Guid(v) => v.map(|v| v.to_string()).into(),
        ColumnData::Numeric(v) => match v {
            Some(v) => {
                // Without decimals it stays an integer, exact for long numbers.
                let text = match v.scale() {
                    0 => v.value().to_string(),
                    _ => v.to_string(),
                };
                text.parse()
                    .map(Json::Number)
                    .unwrap_or_else(|_| text.clone().into())
            }
            None => Json::Null,
        },
        ColumnData::Xml(v) => v.as_ref().map(|v| v.to_string()).into(),
        ColumnData::DateTime(_) | ColumnData::SmallDateTime(_) | ColumnData::DateTime2(_) => {
            time::<NaiveDateTime>(d)
        }
        ColumnData::Date(_) => time::<NaiveDate>(d),
        ColumnData::Time(_) => time::<NaiveTime>(d),
        ColumnData::DateTimeOffset(_) => match DateTime::<FixedOffset>::from_sql(d) {
            Ok(Some(t)) => t.to_rfc3339().into(),
            _ => Json::Null,
        },
        // Pictures and files are no values.
        ColumnData::Binary(_) => Json::Null,
    }
}

trait IntoNumber {
    fn into_number(self) -> Json;
}

impl IntoNumber for Option<Number> {
    fn into_number(self) -> Json {
        self.map_or(Json::Null, Json::Number)
    }
}
