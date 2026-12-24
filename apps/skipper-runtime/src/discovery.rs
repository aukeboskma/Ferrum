//! Lets the Windows client find this server: answers DNS-SD questions for [`SERVICE`] over
//! mDNS (RFC 6762 and 6763). The client asks; nobody tries addresses or ports, so PLCs on the
//! same network notice nothing. The answer does not cross a router: in another VLAN the address
//! is typed in. It is only a hint: the client still checks the certificate.

use crate::config::{ApiConfig, Config};
use crate::environments::{EnvKind, Environments};
use anyhow::{Context, Result};
use mdns_sd::{IfKind, ServiceDaemon, ServiceInfo};
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;
use tracing::{info, warn};

/// The same in `apps/skipper-client/src/discovery.rs`.
const SERVICE: &str = "_skipper._tcp.local.";
/// How often a new name of the environment is looked at, and a failed start tried again.
const EVERY: Duration = Duration::from_secs(60);

/// What a client gets to know, before anybody has logged in.
#[derive(Debug, Clone, PartialEq)]
struct Announcement {
    host: String,
    port: u16,
    tls: bool,
    /// `[api] url`, when the address in the answer is not the right one.
    url: Option<String>,
    /// `screen` or `plc`.
    role: &'static str,
    environment: String,
    kind: &'static str,
}

impl Announcement {
    fn service(&self) -> Result<ServiceInfo> {
        // One label, and different for every environment of this server.
        let label: String = self
            .host
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
            .take(50)
            .collect();
        let instance = format!("{label}-{}", self.port);
        let port = self.port;
        let tls = if self.tls { "1" } else { "0" };
        let mut txt = vec![
            ("name", short(&self.host)),
            ("env", short(&self.environment)),
            ("kind", self.kind),
            ("role", self.role),
            ("tls", tls),
        ];
        if let Some(u) = self.url.as_deref().filter(|u| u.len() < 200) {
            txt.push(("url", u));
        }
        // Not the plain host name: that one belongs to the system (avahi, systemd-resolved).
        let host = format!("skipper-{}.local.", instance.to_ascii_lowercase());
        let service = ServiceInfo::new(SERVICE, &instance, &host, "", port, &txt[..])?;
        Ok(service.enable_addr_auto())
    }
}

/// A TXT entry holds at most 255 bytes.
fn short(s: &str) -> &str {
    let mut end = s.len().min(200);
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

/// Announce this server for as long as it runs, unless `[api] discovery = false`.
pub fn spawn(cfg: &Config, api: &ApiConfig, environments: Arc<Environments>) {
    let Ok(bind) = api.bind.parse::<SocketAddr>() else {
        return;
    };
    let script_server = cfg.config_db.as_ref().is_some_and(|c| c.scripts);
    // No screens to show on a script server or a closed one ([`crate::closed`]), and nobody
    // reaches a loopback address.
    if !api.discovery || script_server || !api.screens.is_empty() || bind.ip().is_loopback() {
        return;
    }
    let screen = cfg.config_db.as_ref().is_some_and(|c| c.screen);
    let mut wanted = Announcement {
        host: skipper_monitor::hostname(),
        port: bind.port(),
        tls: api.tls,
        url: api.url.clone(),
        role: if screen { "screen" } else { "plc" },
        environment: String::new(),
        kind: "",
    };
    tokio::spawn(async move {
        let mut daemon = None;
        let mut current: Option<Announcement> = None;
        let mut failed = false;
        let mut tick = tokio::time::interval(EVERY);
        loop {
            tick.tick().await;
            (wanted.environment, wanted.kind) = match environments.name_kind() {
                (name, Some(EnvKind::Production)) => (name, "production"),
                (name, Some(EnvKind::Test)) => (name, "test"),
                (name, Some(EnvKind::Simulation)) => (name, "simulation"),
                (name, None) => (name, ""),
            };
            if current.as_ref() == Some(&wanted) {
                continue;
            }
            match announce(&mut daemon, bind, &wanted) {
                Ok(()) => {
                    info!(
                        port = wanted.port,
                        "clients on this network can find this server (mDNS)"
                    );
                    current = Some(wanted.clone());
                    failed = false;
                }
                Err(e) => {
                    if !failed {
                        warn!(error = %format!("{e:#}"), "clients cannot find this server by themselves; their users can still type in the address");
                    }
                    failed = true;
                    daemon = None;
                }
            }
        }
    });
}

fn announce(daemon: &mut Option<ServiceDaemon>, bind: SocketAddr, a: &Announcement) -> Result<()> {
    if daemon.is_none() {
        *daemon = Some(start(bind)?);
    }
    let d = daemon.as_ref().context("mDNS is not running")?;
    // The same name again replaces the earlier announcement.
    Ok(d.register(a.service()?)?)
}

fn start(bind: SocketAddr) -> Result<ServiceDaemon> {
    let d = ServiceDaemon::new().context("UDP port 5353")?;
    if bind.ip().is_unspecified() {
        // The client asks over IPv4.
        d.disable_interface(IfKind::IPv6)?;
    } else {
        // Only where the screens are, for example not on the PLC network.
        d.disable_interface(IfKind::All)?;
        d.enable_interface(IfKind::Addr(bind.ip()))?;
    }
    Ok(d)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn example() -> Announcement {
        Announcement {
            host: "Scherm-1.plant.local".into(),
            port: 8443,
            tls: true,
            url: None,
            role: "screen",
            environment: "Zuivel é".repeat(60),
            kind: "production",
        }
    }

    #[test]
    fn tells_what_a_client_needs() {
        let s = example().service().unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(
            s.get_fullname(),
            "Scherm-1-plant-local-8443._skipper._tcp.local."
        );
        assert_eq!(s.get_hostname(), "skipper-scherm-1-plant-local-8443.local.");
        assert_eq!(s.get_port(), 8443);
        let get = |k: &str| s.get_property_val_str(k).unwrap_or("-").to_string();
        assert_eq!(get("name"), "Scherm-1.plant.local");
        assert_eq!((get("tls"), get("role")), ("1".into(), "screen".into()));
        assert_eq!(get("url"), "-");
        assert!(get("env").len() <= 200 && get("env").starts_with("Zuivel é"));
        let url = Announcement {
            url: Some("https://scada.example".into()),
            ..example()
        };
        let s = url.service().unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(s.get_property_val_str("url"), Some("https://scada.example"));
    }
}
