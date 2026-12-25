//! `[mqtt]` section of the runtime configuration.

use crate::SetupError;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// Which alarms are published.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AlarmScope {
    /// Every alarm of the node (alarms are rare, so this costs next to nothing).
    #[default]
    All,
    /// Only alarms of attributes that are published.
    Published,
    /// No alarms.
    None,
}

/// Connection to the MQTT broker and what to publish.
#[derive(Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MqttConfig {
    /// Set to false to keep the section but publish nothing.
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// Broker host name or IP.
    pub host: String,
    /// Broker port; 8883 with TLS, 1883 without.
    pub port: Option<u16>,
    /// MQTT client id; defaults to `skipper-<node>`. Must differ per node.
    pub client_id: Option<String>,
    pub username: Option<String>,
    /// `${VAR}` is replaced by the environment variable VAR.
    pub password: Option<String>,
    /// Encrypt the connection (default on).
    #[serde(default = "default_true")]
    pub tls: bool,
    /// CA certificate(s) in PEM that sign the broker's certificate.
    #[serde(default = "default_ca")]
    pub ca_file: PathBuf,
    /// The text of those certificates, in place of `ca_file`. From the screen, not the file.
    #[serde(skip)]
    pub ca_pem: Option<String>,
    /// Client certificate and key (PEM) when the broker wants certificate login.
    pub client_cert: Option<PathBuf>,
    pub client_key: Option<PathBuf>,
    /// First topic level, e.g. the site name: `zuivelfabriek/...`.
    #[serde(default = "default_prefix")]
    pub prefix: String,
    /// QoS for values (0 or 1). Alarms always use QoS 1.
    #[serde(default)]
    pub qos: u8,
    #[serde(default)]
    pub alarms: AlarmScope,
    /// Changes are collected and sent every `flush_ms`; within that time only the
    /// latest value of a tag is sent. Higher = less load, lower = faster.
    #[serde(default = "default_flush")]
    pub flush_ms: u64,
    /// Messages that may wait for the broker. When full (broker slow or away), only
    /// the newest value per tag is kept until there is room again.
    #[serde(default = "default_queue")]
    pub queue: usize,
    /// Publish every tag, not only those marked *publish*. Only for the TOML
    /// quick start (`[[plc]]`); deployed objects use the publish setting per attribute.
    #[serde(default)]
    pub publish_all_tags: bool,
    /// Name of this server or pair when others publish below the same prefix: the topics about
    /// the whole server then get it as last level.
    #[serde(skip)]
    pub group: Option<String>,
}

impl std::fmt::Debug for MqttConfig {
    /// Without the password.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MqttConfig")
            .field("host", &self.host)
            .field("port", &self.port())
            .field("tls", &self.tls)
            .field("username", &self.username)
            .field("prefix", &self.prefix)
            .finish_non_exhaustive()
    }
}

impl MqttConfig {
    /// Everything but the broker as it is without settings.
    pub fn new(host: impl Into<String>) -> MqttConfig {
        MqttConfig {
            enabled: true,
            host: host.into(),
            port: None,
            client_id: None,
            username: None,
            password: None,
            tls: true,
            ca_file: default_ca(),
            ca_pem: None,
            client_cert: None,
            client_key: None,
            prefix: default_prefix(),
            qos: 0,
            alarms: AlarmScope::default(),
            flush_ms: default_flush(),
            queue: default_queue(),
            publish_all_tags: false,
            group: None,
        }
    }

    /// The certificates that sign the certificate of the broker (PEM); nothing without TLS.
    pub fn ca(&self) -> Result<Vec<u8>, SetupError> {
        match &self.ca_pem {
            _ if !self.tls => Ok(Vec::new()),
            Some(pem) => Ok(pem.clone().into_bytes()),
            None => std::fs::read(&self.ca_file)
                .map_err(|e| SetupError(format!("read {}: {e}", self.ca_file.display()))),
        }
    }

    /// A topic about this server as a whole.
    pub(crate) fn server_topic(&self, levels: [&str; 2]) -> String {
        let common = crate::payload::topic(&self.prefix, levels);
        match &self.group {
            Some(g) => format!("{common}/{}", crate::payload::level(g)),
            None => common,
        }
    }

    pub fn port(&self) -> u16 {
        self.port.unwrap_or(if self.tls { 8883 } else { 1883 })
    }

    pub fn qos(&self) -> rumqttc::QoS {
        if self.qos >= 1 {
            rumqttc::QoS::AtLeastOnce
        } else {
            rumqttc::QoS::AtMostOnce
        }
    }
}

fn default_true() -> bool {
    true
}

fn default_ca() -> PathBuf {
    PathBuf::from("/etc/ssl/certs/ca-certificates.crt")
}

fn default_prefix() -> String {
    "skipper".into()
}

fn default_flush() -> u64 {
    200
}

fn default_queue() -> usize {
    10_000
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults() {
        let c: MqttConfig =
            serde_json::from_str(r#"{"host":"broker"}"#).unwrap_or_else(|e| panic!("{e}"));
        assert!(c.enabled && c.tls);
        assert_eq!(c.port(), 8883);
        assert_eq!(c.prefix, "skipper");
        assert_eq!(c.alarms, AlarmScope::All);
        assert_eq!(c.qos(), rumqttc::QoS::AtMostOnce);
        assert!(c == MqttConfig::new("broker"));
    }

    #[test]
    fn several_servers_below_one_prefix() {
        let mut c = MqttConfig::new("broker");
        let summary = ["_alarms", "summary"];
        assert_eq!(c.server_topic(summary), "skipper/_alarms/summary");
        c.group = Some("plc-2".into());
        assert_eq!(c.server_topic(summary), "skipper/_alarms/summary/plc-2");
        c.password = Some("s3cret".into());
        assert!(!format!("{c:?}").contains("s3cret"));
    }
}
