//! One connection to a router: one question at a time, matched by what the answer repeats.

use crate::message::{error_text, Kind, Message, Reader, Topic};
use bytes::BytesMut;
use serde::{Deserialize, Serialize};
use std::fmt;
use std::time::Duration;
use thiserror::Error;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::time::Instant;

pub const DEFAULT_PORT: u16 = 50000;

/// Rest between two messages: a router can be flooded.
const PAUSE: Duration = Duration::from_millis(10);

/// No message is this long; the other side speaks something else.
const MAX_WAITING: usize = 1 << 20;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LinkConfig {
    /// IP address or host name, optionally with `:port`. Looked up at every connect.
    pub address: String,
    /// How long the lamps take to change after a command.
    pub fade: Duration,
    pub connect_timeout: Duration,
    pub request_timeout: Duration,
}

impl LinkConfig {
    pub fn new(address: impl Into<String>) -> Self {
        Self {
            address: address.into(),
            fade: Duration::from_millis(700),
            connect_timeout: Duration::from_secs(3),
            request_timeout: Duration::from_secs(3),
        }
    }

    pub fn host(&self) -> String {
        let a = self.address.trim();
        if a.contains(':') {
            a.to_string()
        } else {
            format!("{a}:{DEFAULT_PORT}")
        }
    }
}

/// The router understood the message and refuses it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Refusal(pub u32);

impl Refusal {
    pub const NO_DEVICE: Refusal = Refusal(11);
    pub const NO_PROPERTY: Refusal = Refusal(12);
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} (code {})", error_text(self.0), self.0)
    }
}

#[derive(Debug, Error)]
pub enum LinkError {
    #[error("connection failed: {0}")]
    Connect(String),
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("the router does not answer within {0:?}")]
    Timeout(Duration),
    #[error("this is not a lighting router: {0}")]
    Protocol(&'static str),
    #[error("{0}")]
    Refused(Refusal),
}

impl LinkError {
    /// Whether the connection is of no use any more. After a timeout it is: a late answer
    /// is recognised and skipped.
    pub fn is_fatal(&self) -> bool {
        !matches!(self, LinkError::Refused(_) | LinkError::Timeout(_))
    }
}

pub struct Link {
    stream: TcpStream,
    buf: BytesMut,
    reader: Reader,
    timeout: Duration,
    last: Instant,
    /// What the router told by itself while an answer was awaited.
    pub heard: Vec<Message>,
}

impl Link {
    pub async fn connect(cfg: &LinkConfig) -> Result<Link, LinkError> {
        let host = cfg.host();
        let stream = tokio::time::timeout(cfg.connect_timeout, TcpStream::connect(&host))
            .await
            .map_err(|_| LinkError::Connect(format!("no answer from {host}")))?
            .map_err(|e| LinkError::Connect(format!("{host}: {e}")))?;
        stream.set_nodelay(true)?;
        Ok(Link {
            stream,
            buf: BytesMut::with_capacity(2048),
            reader: Reader::default(),
            timeout: cfg.request_timeout,
            last: Instant::now(),
            heard: Vec::new(),
        })
    }

    /// Ask something and return what comes after the `=` in the answer.
    pub async fn ask(&mut self, topic: &Topic) -> Result<String, LinkError> {
        let m = self.exchange(topic, "").await?;
        match m.kind {
            Kind::Error => Err(LinkError::Refused(Refusal(code(&m.data)))),
            _ => Ok(m.data),
        }
    }

    /// Give a command and wait until the router confirms it.
    pub async fn command(&mut self, topic: &Topic, parameters: &str) -> Result<(), LinkError> {
        let m = self.exchange(topic, &format!("{parameters},A:1")).await?;
        match (m.kind, code(&m.data)) {
            // The confirmation is "diagnostic 0": success.
            (_, 0) => Ok(()),
            (Kind::Error, c) => Err(LinkError::Refused(Refusal(c))),
            _ if m.data.is_empty() => Ok(()),
            (_, c) => Err(LinkError::Refused(Refusal(c))),
        }
    }

    async fn exchange(&mut self, topic: &Topic, extra: &str) -> Result<Message, LinkError> {
        tokio::time::sleep_until(self.last + PAUSE).await;
        let text = topic.text(extra);
        let after = self.timeout;
        // A message that is only half sent leaves the connection useless.
        tokio::time::timeout(after, self.stream.write_all(text.as_bytes()))
            .await
            .map_err(|_| LinkError::Protocol("it does not take the message"))??;
        // Safe to abandon halfway: what has come in stays in `buf`.
        let answer = tokio::time::timeout(after, self.answer(topic)).await;
        self.last = Instant::now();
        answer.map_err(|_| LinkError::Timeout(after))?
    }

    async fn answer(&mut self, topic: &Topic) -> Result<Message, LinkError> {
        loop {
            let m = self.next().await?;
            match m.kind {
                Kind::Command => self.heard.push(m),
                _ if m.topic == *topic => return Ok(m),
                // An answer that came too late for its question.
                _ => {}
            }
        }
    }

    /// Wait until the router tells something by itself. Can be cancelled at any time.
    pub async fn listen(&mut self) -> Result<(), LinkError> {
        loop {
            let m = self.next().await?;
            if m.kind == Kind::Command {
                self.heard.push(m);
                return Ok(());
            }
        }
    }

    async fn next(&mut self) -> Result<Message, LinkError> {
        loop {
            if let Some(m) = self.reader.next(&mut self.buf) {
                return Ok(m);
            }
            if self.buf.len() > MAX_WAITING {
                return Err(LinkError::Protocol("a message without an end"));
            }
            if self.stream.read_buf(&mut self.buf).await? == 0 {
                return Err(LinkError::Io(std::io::ErrorKind::UnexpectedEof.into()));
            }
        }
    }
}

fn code(data: &str) -> u32 {
    data.trim().parse().unwrap_or(u32::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_and_port() {
        assert_eq!(LinkConfig::new(" 192.0.2.1 ").host(), "192.0.2.1:50000");
        assert_eq!(LinkConfig::new("light-1:1234").host(), "light-1:1234");
    }
}
