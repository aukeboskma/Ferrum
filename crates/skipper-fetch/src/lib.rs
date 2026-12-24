//! # skipper-fetch
//!
//! Reads values from other software, such as a laboratory, maintenance or ERP system: from
//! a web service that answers with JSON (REST), or from a database (SQL Server and
//! PostgreSQL). Reading changes nothing; [`run`] starts a procedure that may.
//!
//! * The settings and the addresses are in [`skipper_model::fetch`].
//! * [`Data`] is an answer, and finds and converts the values in it.
//! * [`Client`] asks one request; [`FetchDriver`] does so for all tags of a device.

mod arg;
mod data;
mod driver;
mod rest;
mod sql;
mod tls;

pub use arg::{plain, Arg, Filled, Lookup};
pub use data::{convert, Data, Table};
pub use driver::{FetchConfig, FetchDriver, Ran};
pub use rest::MAX_BYTES;
pub use sql::{run, NotRun, MAX_ROWS};
pub use tls::check_certificates;

use skipper_model::fetch::Source;
use std::fmt;

/// What went wrong, as far as it matters for what to do next.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fault {
    /// The settings cannot be used.
    Settings,
    /// Nothing answers at this address.
    Unreachable,
    /// The certificate is not trusted, or the other side does not encrypt.
    Tls,
    /// The other side does not accept the user, password or key.
    Login,
    /// No answer in time.
    Timeout,
    /// The other side refuses this request, or the answer cannot be used.
    Answer,
}

impl Fault {
    /// Stable text, for translations on the screen.
    pub fn code(self) -> &'static str {
        match self {
            Fault::Settings => "settings",
            Fault::Unreachable => "unreachable",
            Fault::Tls => "tls",
            Fault::Login => "login",
            Fault::Timeout => "timeout",
            Fault::Answer => "answer",
        }
    }

    /// Whether every other request would fail in the same way.
    pub fn is_general(self) -> bool {
        !matches!(self, Fault::Timeout | Fault::Answer)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FetchError {
    pub fault: Fault,
    pub text: String,
}

impl FetchError {
    pub(crate) fn new(fault: Fault, text: impl fmt::Display) -> FetchError {
        FetchError {
            fault,
            text: text.to_string(),
        }
    }
}

impl fmt::Display for FetchError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.text)
    }
}

impl std::error::Error for FetchError {}

/// An error with everything behind it; the first line alone often says nothing.
pub(crate) fn chain(e: &dyn std::error::Error) -> String {
    let mut out = e.to_string();
    let mut next = e.source();
    while let Some(e) = next {
        let text = e.to_string();
        if !out.contains(&text) {
            out = format!("{out}: {text}");
        }
        next = e.source();
    }
    out
}

/// A connection with a web service or database. It connects when it is first needed, and
/// again after an error.
pub enum Client {
    Rest(rest::Rest),
    Sql(Box<sql::Sql>),
}

impl Client {
    /// `source` with a readable password.
    pub fn new(source: &Source) -> Client {
        match source {
            Source::Rest(s) => Client::Rest(rest::Rest::new(s.clone())),
            Source::Sql(s) => Client::Sql(Box::new(sql::Sql::new(s.clone()))),
        }
    }

    /// Ask one request; `text` as in [`skipper_model::fetch::Request`].
    pub async fn fetch(&mut self, text: &str) -> Result<Data, FetchError> {
        self.ask(&[Filled::Text(text.into())]).await
    }

    /// The same, with values.
    pub async fn ask(&mut self, text: &[Filled]) -> Result<Data, FetchError> {
        match self {
            Client::Rest(c) => c.fetch(&arg::path(text)).await.map(Data::Json),
            Client::Sql(c) => c.fetch(text).await.map(Data::Table),
        }
    }
}
