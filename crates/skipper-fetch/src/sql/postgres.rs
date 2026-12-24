//! PostgreSQL. Without values in the query the answer comes as text, which works for every
//! type it has; with values it is binary, see [`Cell`].

use super::{host_port, too_many, Failed, MAX_ROWS};
use crate::arg::{marked, Arg, Filled};
use crate::{chain, tls, Fault, FetchError, Table};
use bytes::BytesMut;
use chrono::{DateTime, NaiveDate, NaiveDateTime, NaiveTime, Utc};
use futures_util::{pin_mut, TryStreamExt};
use serde_json::Value as Json;
use skipper_model::fetch::{SqlSettings, Tls};
use std::collections::HashMap;
use tokio_postgres::config::SslMode;
use tokio_postgres::error::SqlState;
use tokio_postgres::types::{to_sql_checked, Format, FromSql, IsNull, ToSql, Type};
use tokio_postgres::{Config, Error, NoTls, SimpleQueryMessage};
use tokio_postgres_rustls::MakeRustlsConnect;
use tracing::debug;

pub(crate) struct Client {
    client: tokio_postgres::Client,
    /// Column types per query.
    known: HashMap<String, Vec<Type>>,
}

pub(crate) async fn connect(s: &SqlSettings, read_only: bool) -> Result<Client, FetchError> {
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
        "SET SESSION CHARACTERISTICS AS TRANSACTION {}; SET statement_timeout = {}",
        if read_only { "READ ONLY" } else { "READ WRITE" },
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
    pub(crate) async fn fetch(&mut self, query: &[Filled]) -> Result<Table, Failed> {
        self.rows(query, true).await
    }

    /// On a new connection, for a statement that may change something.
    pub(crate) async fn run_once(&mut self, text: &[Filled], keep: bool) -> Result<Table, Failed> {
        if keep {
            return self.rows(text, false).await;
        }
        let batch = |sql: &'static str| self.client.batch_execute(sql);
        batch("BEGIN").await.map_err(|e| failed(&e))?;
        let found = self.rows(text, false).await;
        // Closing the connection does the same.
        let _ = self.client.batch_execute("ROLLBACK").await;
        found
    }

    /// `strict`: too many rows is a failure, otherwise the rest is left out.
    async fn rows(&mut self, query: &[Filled], strict: bool) -> Result<Table, Failed> {
        let (query, args) = marked(query, "$");
        if args.is_empty() {
            self.plain(&query, strict).await
        } else {
            self.with_values(&query, &args, strict).await
        }
    }

    async fn with_values(
        &mut self,
        query: &str,
        args: &[&Arg],
        strict: bool,
    ) -> Result<Table, Failed> {
        let s = self.client.prepare(query).await.map_err(|e| failed(&e))?;
        let names = s.columns().iter().map(|c| c.name().to_string());
        let mut out = Table {
            columns: names.collect(),
            rows: Vec::new(),
        };
        let args: Vec<Text> = args.iter().map(|a| Text(a.text())).collect();
        let args = args.iter().map(|a| a as &(dyn ToSql + Sync));
        let rows = self.client.query_raw(&s, args);
        let rows = rows.await.map_err(|e| failed(&e))?;
        pin_mut!(rows);
        while let Some(r) = rows.try_next().await.map_err(|e| failed(&e))? {
            if out.rows.len() == MAX_ROWS {
                if !strict {
                    continue;
                }
                return Err(Failed {
                    error: too_many(),
                    keep: false,
                });
            }
            let mut row = Vec::with_capacity(r.len());
            for (i, column) in s.columns().iter().enumerate() {
                let cell = r.try_get::<_, Option<Cell>>(i).map_err(|_| Failed {
                    error: FetchError::new(
                        Fault::Answer,
                        format!(
                            "column `{}` is a {}: turn it into a text (::text)",
                            column.name(),
                            column.type_()
                        ),
                    ),
                    keep: false,
                })?;
                row.push(cell.map_or(Json::Null, |c| c.0));
            }
            out.rows.push(row);
        }
        Ok(out)
    }

    async fn plain(&mut self, query: &str, strict: bool) -> Result<Table, Failed> {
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
                    if out.rows.len() == MAX_ROWS && !strict {
                        continue;
                    }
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

/// Goes as text, whatever type the database wants: it reads it as if it was typed there.
#[derive(Debug)]
struct Text(Option<String>);

impl ToSql for Text {
    fn to_sql(
        &self,
        _: &Type,
        out: &mut BytesMut,
    ) -> Result<IsNull, Box<dyn std::error::Error + Sync + Send>> {
        Ok(match &self.0 {
            None => IsNull::Yes,
            Some(s) => {
                out.extend_from_slice(s.as_bytes());
                IsNull::No
            }
        })
    }

    fn accepts(_: &Type) -> bool {
        true
    }

    fn encode_format(&self, _: &Type) -> Format {
        Format::Text
    }

    to_sql_checked!();
}

/// A value from a binary answer, the same as [`cell`] makes of its text.
struct Cell(Json);

impl<'a> FromSql<'a> for Cell {
    fn from_sql(
        ty: &Type,
        raw: &'a [u8],
    ) -> Result<Self, Box<dyn std::error::Error + Sync + Send>> {
        fn time<T: ToString>(t: T) -> Json {
            t.to_string().into()
        }
        Ok(Cell(match *ty {
            Type::BOOL => bool::from_sql(ty, raw)?.into(),
            Type::INT2 => i16::from_sql(ty, raw)?.into(),
            Type::INT4 => i32::from_sql(ty, raw)?.into(),
            Type::INT8 => i64::from_sql(ty, raw)?.into(),
            Type::OID => u32::from_sql(ty, raw)?.into(),
            // By way of text, so 0.1 does not become 0.10000000149.
            Type::FLOAT4 => cell(Some(&f32::from_sql(ty, raw)?.to_string()), Some(ty)),
            Type::FLOAT8 => cell(Some(&f64::from_sql(ty, raw)?.to_string()), Some(ty)),
            Type::NUMERIC => cell(numeric(raw).as_deref(), Some(ty)),
            Type::DATE => time(NaiveDate::from_sql(ty, raw)?),
            Type::TIME => time(NaiveTime::from_sql(ty, raw)?),
            Type::TIMESTAMP => time(NaiveDateTime::from_sql(ty, raw)?),
            Type::TIMESTAMPTZ => DateTime::<Utc>::from_sql(ty, raw)?.to_rfc3339().into(),
            Type::JSON | Type::JSONB => Json::from_sql(ty, raw)?.to_string().into(),
            // A function without a result gives this.
            Type::VOID => Json::Null,
            Type::UUID => uuid(raw).into(),
            _ => <&str>::from_sql(ty, raw)?.into(),
        }))
    }

    fn accepts(ty: &Type) -> bool {
        matches!(
            *ty,
            Type::BOOL
                | Type::INT2
                | Type::INT4
                | Type::INT8
                | Type::OID
                | Type::FLOAT4
                | Type::FLOAT8
                | Type::NUMERIC
                | Type::DATE
                | Type::TIME
                | Type::TIMESTAMP
                | Type::TIMESTAMPTZ
                | Type::JSON
                | Type::JSONB
                | Type::VOID
                | Type::UUID
        ) || <&str as FromSql>::accepts(ty)
    }
}

fn uuid(raw: &[u8]) -> String {
    let hex: String = raw.iter().map(|b| format!("{b:02x}")).collect();
    let part = |r: std::ops::Range<usize>| hex.get(r).unwrap_or_default().to_string();
    [
        part(0..8),
        part(8..12),
        part(12..16),
        part(16..20),
        part(20..32),
    ]
    .join("-")
}

/// A `numeric` as text: groups of four digits, how many of them are before the point, a sign
/// and the number of decimals. `None` for NaN and infinity.
fn numeric(raw: &[u8]) -> Option<String> {
    let mut words = raw
        .as_chunks::<2>()
        .0
        .iter()
        .map(|b| i16::from_be_bytes(*b));
    let _ = words.next()?;
    let (weight, sign, scale) = (words.next()?, words.next()?, words.next()?);
    if !matches!(sign, 0 | 0x4000) {
        return None;
    }
    let groups: Vec<i16> = words.collect();
    let group = |i: i32| {
        let g = usize::try_from(i).ok().and_then(|i| groups.get(i));
        g.copied().unwrap_or(0)
    };
    let weight = i32::from(weight);
    let whole: String = (0..=weight.max(0))
        .map(|i| if weight < 0 { 0 } else { group(i) })
        .map(|g| format!("{g:04}"))
        .collect();
    let whole = match whole.trim_start_matches('0') {
        "" => "0",
        w => w,
    };
    let scale = usize::try_from(scale).unwrap_or(0);
    let mut part = String::new();
    let mut i = weight + 1;
    while part.len() < scale {
        part.push_str(&format!("{:04}", group(i)));
        i += 1;
    }
    part.truncate(scale);
    let sign = if sign == 0 { "" } else { "-" };
    let point = if scale == 0 { "" } else { "." };
    Some(format!("{sign}{whole}{point}{part}"))
}
