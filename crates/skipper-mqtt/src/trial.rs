//! Try the settings for publishing before they are used: log in, and see a message come back.
//!
//! A broker drops a message that an account may not publish without a word, so only a message
//! that comes back proves that publishing works.

use crate::receive::connection::{ConnectError, Connection, Net};
use crate::receive::ReceiveLink;
use crate::{payload, MqttConfig};
use std::time::Duration;

const LONGEST: Duration = Duration::from_secs(10);
const ECHO: Duration = Duration::from_secs(3);

fn fail(code: &'static str, text: impl Into<String>) -> ConnectError {
    let text = text.into();
    ConnectError { code, text }
}

fn link(cfg: &MqttConfig) -> Result<ReceiveLink, ConnectError> {
    if cfg.client_cert.is_some() {
        let e = "a login with a client certificate cannot be tried here";
        return Err(fail("settings", e));
    }
    let ca = cfg.ca().map_err(|e| fail("tls", e.0))?;
    let host = match cfg.host.contains(':') {
        true => format!("[{}]", cfg.host),
        false => cfg.host.clone(),
    };
    Ok(ReceiveLink {
        address: format!("{host}:{}", cfg.port()),
        tls: cfg.tls,
        ca: String::from_utf8_lossy(&ca).into_owned(),
        user: (cfg.username.clone()).map(|u| (u, cfg.password.clone().unwrap_or_default())),
        ..Default::default()
    })
}

/// `Ok`: a message below the prefix came back. The code `echo` says that the login works and
/// the message did not come back.
pub async fn trial(cfg: &MqttConfig) -> Result<(), ConnectError> {
    let mut c = Connection::open(&link(cfg)?)?;
    let run = tokio::time::timeout(LONGEST, exchange(&mut c, cfg)).await;
    c.close().await;
    run.unwrap_or_else(|_| Err(fail("unreachable", "no answer in time")))
}

async fn exchange(c: &mut Connection, cfg: &MqttConfig) -> Result<(), ConnectError> {
    let topic = payload::topic(&cfg.prefix, ["_skipper", "test"]);
    let refused = || {
        let e = format!("the broker does not pass on messages on `{topic}`");
        fail("echo", e)
    };
    loop {
        let next = tokio::time::timeout(LONGEST, c.next()).await;
        match next.map_err(|_| fail("unreachable", "no answer in time"))? {
            Net::Up => {
                let r = c.subscribe(std::slice::from_ref(&topic)).await;
                r.map_err(|e| fail("closed", e))?;
            }
            Net::Subscribed(accepted) => {
                if accepted.contains(&false) {
                    return Err(refused());
                }
                c.publish(&topic, b"test").map_err(|e| fail("closed", e))?;
                break;
            }
            Net::Message { .. } => {}
            Net::Down(e) => return Err(e),
        }
    }
    match tokio::time::timeout(ECHO, c.next()).await {
        Ok(Net::Message { .. }) => Ok(()),
        Ok(Net::Down(e)) => Err(e),
        _ => Err(refused()),
    }
}
