//! One connection to a broker, from connecting until it breaks. For the next attempt a new
//! one is made, so nothing of an old connection can turn up in it.

use super::ReceiveLink;
use rumqttc::{
    AsyncClient, ConnectReturnCode, ConnectionError, Event, MqttOptions, Packet, QoS,
    SubscribeFilter, SubscribeReasonCode, TlsConfiguration, Transport,
};
use std::hash::{BuildHasher, Hasher};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

/// A camera may publish pictures of megabytes; a larger message breaks the connection.
const MAX_MESSAGE: usize = 32 * 1024 * 1024;
const SYSTEM_CA: &str = "/etc/ssl/certs/ca-certificates.crt";

/// Why there is no connection, with a short code for the screen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConnectError {
    pub code: &'static str,
    pub text: String,
}

impl std::fmt::Display for ConnectError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.text)
    }
}

impl std::error::Error for ConnectError {}

fn fail(code: &'static str, text: impl Into<String>) -> ConnectError {
    let text = text.into();
    ConnectError { code, text }
}

impl From<ConnectionError> for ConnectError {
    fn from(e: ConnectionError) -> Self {
        use ConnectReturnCode as Code;
        match &e {
            ConnectionError::ConnectionRefused(Code::BadUserNamePassword | Code::NotAuthorized) => {
                fail("login", "the broker refuses the user name or the password")
            }
            ConnectionError::ConnectionRefused(c) => fail(
                "refused",
                format!("the broker refuses the connection: {c:?}"),
            ),
            ConnectionError::Tls(e) => fail("tls", format!("TLS: {e}")),
            ConnectionError::NetworkTimeout => fail("unreachable", "no answer in time"),
            ConnectionError::Io(io) => match io.kind() {
                std::io::ErrorKind::InvalidData => fail("tls", format!("TLS: {io}")),
                std::io::ErrorKind::ConnectionAborted
                | std::io::ErrorKind::ConnectionReset
                | std::io::ErrorKind::UnexpectedEof => {
                    fail("closed", format!("the broker closed the connection: {io}"))
                }
                _ => fail("unreachable", io.to_string()),
            },
            ConnectionError::MqttState(e) => {
                fail("closed", format!("the connection was closed: {e}"))
            }
            e => fail("closed", e.to_string()),
        }
    }
}

/// Something the broker did.
#[derive(Debug)]
pub enum Net {
    Up,
    /// Answer to one subscribe request: accepted or not, per topic.
    Subscribed(Vec<bool>),
    Message {
        topic: String,
        payload: Vec<u8>,
    },
    /// The last one.
    Down(ConnectError),
}

/// Host and port of an address such as `broker`, `192.0.2.1:1884` or `[2001:db8::1]:1883`.
pub fn host_port(address: &str, tls: bool) -> Result<(String, u16), String> {
    let a = address.trim();
    let bad = || {
        format!(
            "`{a}` is not the address of a broker: a name or IP address, with :port when needed"
        )
    };
    let default = if tls { 8883 } else { 1883 };
    let (host, port) = match a.strip_prefix('[').and_then(|r| r.split_once(']')) {
        Some((h, rest)) => (h, rest.strip_prefix(':')),
        None => match a.split_once(':') {
            Some((_, p)) if p.contains(':') => (a, None),
            Some((h, p)) => (h, Some(p)),
            None => (a, None),
        },
    };
    let port = match port {
        Some(p) => p.parse().ok().filter(|p| *p > 0).ok_or_else(bad)?,
        None => default,
    };
    if host.is_empty() || host.contains(|c: char| c.is_whitespace() || c == '/') {
        return Err(bad());
    }
    Ok((host.to_string(), port))
}

fn options(link: &ReceiveLink) -> Result<MqttOptions, ConnectError> {
    if let Some(p) = &link.problem {
        return Err(fail("settings", p.clone()));
    }
    let (host, port) = host_port(&link.address, link.tls).map_err(|e| fail("settings", e))?;
    // Two clients with one id push each other off the broker, so each has its own.
    let id = std::hash::RandomState::new().build_hasher().finish();
    let mut o = MqttOptions::new(format!("skipper-{:012x}", id >> 16), host, port);
    o.set_keep_alive(Duration::from_secs(15));
    o.set_clean_session(true);
    o.set_max_packet_size(MAX_MESSAGE, 256 * 1024);
    if let Some((user, password)) = &link.user {
        o.set_credentials(user.clone(), password.clone());
    }
    if link.tls {
        let ca = if link.ca.trim().is_empty() {
            std::fs::read(SYSTEM_CA).map_err(|e| fail("tls", format!("{SYSTEM_CA}: {e}")))?
        } else {
            link.ca.clone().into_bytes()
        };
        let tls = crate::tls_config(&ca, None).map_err(|e| fail("tls", e.0))?;
        o.set_transport(Transport::tls_with_config(TlsConfiguration::Rustls(
            Arc::new(tls),
        )));
    }
    Ok(o)
}

pub struct Connection {
    client: AsyncClient,
    events: mpsc::Receiver<Net>,
    task: JoinHandle<()>,
}

impl Drop for Connection {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Connection {
    /// Start connecting. [`Net::Up`] says that it worked.
    pub fn open(link: &ReceiveLink) -> Result<Connection, ConnectError> {
        let (client, mut eventloop) = AsyncClient::new(options(link)?, 16);
        let (tx, events) = mpsc::channel(1024);
        // The event loop must be polled all the time, or the broker thinks we are gone.
        let task = tokio::spawn(async move {
            loop {
                let net = match eventloop.poll().await {
                    Ok(Event::Incoming(Packet::ConnAck(_))) => Net::Up,
                    Ok(Event::Incoming(Packet::SubAck(a))) => Net::Subscribed(
                        a.return_codes
                            .iter()
                            .map(|c| matches!(c, SubscribeReasonCode::Success(_)))
                            .collect(),
                    ),
                    Ok(Event::Incoming(Packet::Publish(p))) => Net::Message {
                        topic: p.topic,
                        payload: p.payload.to_vec(),
                    },
                    Ok(_) => continue,
                    Err(e) => {
                        let _ = tx.send(Net::Down(e.into())).await;
                        return;
                    }
                };
                if tx.send(net).await.is_err() {
                    return;
                }
            }
        });
        Ok(Connection {
            client,
            events,
            task,
        })
    }

    pub async fn next(&mut self) -> Net {
        let ended = || Net::Down(fail("closed", "the connection ended"));
        self.events.recv().await.unwrap_or_else(ended)
    }

    /// The next event when it is already there.
    pub fn waiting(&mut self) -> Option<Net> {
        self.events.try_recv().ok()
    }

    /// QoS 1: the broker sends each message with the QoS of its sender, but no higher.
    pub async fn subscribe(&self, topics: &[String]) -> Result<(), String> {
        let filters = topics
            .iter()
            .map(|t| SubscribeFilter::new(t.clone(), QoS::AtLeastOnce));
        let r = self.client.subscribe_many(filters).await;
        r.map_err(|e| format!("cannot subscribe: {e}"))
    }

    /// Not kept by the broker.
    pub fn publish(&self, topic: &str, payload: &[u8]) -> Result<(), String> {
        let r = (self.client).try_publish(topic, QoS::AtLeastOnce, false, payload);
        r.map_err(|e| format!("cannot publish: {e}"))
    }

    /// Say goodbye, so that the broker does not wait for us.
    pub async fn close(&mut self) {
        let _ = self.client.try_disconnect();
        self.events.close();
        let _ = tokio::time::timeout(Duration::from_millis(500), &mut self.task).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_of_brokers() {
        let ok = |a: &str, tls| host_port(a, tls).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(ok(" broker ", true), ("broker".into(), 8883));
        assert_eq!(ok("192.0.2.1", false), ("192.0.2.1".into(), 1883));
        assert_eq!(ok("192.0.2.1:1884", true), ("192.0.2.1".into(), 1884));
        assert_eq!(ok("[2001:db8::1]:99", true), ("2001:db8::1".into(), 99));
        assert_eq!(ok("2001:db8::1", false), ("2001:db8::1".into(), 1883));
        for a in ["", ":1883", "broker:", "broker:0", "mqtt://broker", "a b"] {
            assert!(host_port(a, true).is_err(), "{a}");
        }
    }

    #[test]
    fn no_password_in_the_log() {
        let link = ReceiveLink {
            address: "broker".into(),
            user: Some(("skipper".into(), "s3cret".into())),
            ..Default::default()
        };
        let text = format!("{link:?}");
        assert!(text.contains("skipper") && !text.contains("s3cret"));
    }
}
