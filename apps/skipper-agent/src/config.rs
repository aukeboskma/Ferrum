//! `/etc/skipper/agent.toml`, written by `skipper-node` from the role of the VM.

use anyhow::{Context, Result};
use serde::Deserialize;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    /// Name of this VM; empty = the host name.
    #[serde(default)]
    pub node: String,
    /// Task of the VM (`plc`, `conf`, `hist`, ...), shown on the page.
    #[serde(default)]
    pub role: String,
    /// The `skipper_monitor` database. `${VAR}` is taken from the environment.
    pub conn: String,
    /// systemd units that must run on this VM.
    #[serde(default)]
    pub services: Vec<String>,
    #[serde(default = "interval")]
    pub interval_s: u64,
    #[serde(default)]
    pub spool_dir: Option<PathBuf>,
    #[serde(default)]
    pub retention: Retention,
    #[serde(default)]
    pub logs: Logs,
    #[serde(default)]
    pub limits: Limits,
    /// A local PostgreSQL to report on (connections, sizes, replication), e.g.
    /// `host=127.0.0.1 user=skipper password=${SKIPPER_DB_PASSWORD} dbname=postgres`.
    #[serde(default)]
    pub postgres: Option<String>,
    /// The MQTT broker on this VM, to report its load.
    #[serde(default)]
    pub broker: Option<crate::broker::BrokerConfig>,
}

fn interval() -> u64 {
    10
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Retention {
    pub raw_days: u32,
    pub minute_days: u32,
    pub event_days: u32,
}

impl Default for Retention {
    fn default() -> Self {
        Retention {
            raw_days: 30,
            minute_days: 365,
            event_days: 365,
        }
    }
}

/// The journal of this VM, for the page *Logs*; see [`crate::journal`].
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Logs {
    pub enabled: bool,
    pub days: u32,
    /// Of this VM; beyond this the oldest go sooner.
    pub max_lines: u32,
    /// Per service. What a service writes beyond this is counted, not copied.
    pub max_per_minute: u32,
}

impl Default for Logs {
    fn default() -> Self {
        Logs {
            enabled: true,
            days: 14,
            max_lines: 1_000_000,
            max_per_minute: 1000,
        }
    }
}

/// The limits of agent.toml count until the page *System* has saved its own, see
/// [`crate::central`].
pub use skipper_monitor::settings::Limits;

impl Config {
    pub fn load(path: &Path) -> Result<Config> {
        let text = std::fs::read_to_string(path)
            .with_context(|| format!("cannot read {}", path.display()))?;
        let mut c: Config =
            toml::from_str(&text).with_context(|| format!("in {}", path.display()))?;
        if c.node.is_empty() {
            c.node = skipper_monitor::hostname();
        }
        c.conn = expand(&c.conn)?;
        if let Some(p) = &c.postgres {
            c.postgres = Some(expand(p)?);
        }
        c.interval_s = c.interval_s.clamp(2, 300);
        Ok(c)
    }
}

/// `${VAR}` from the environment.
fn expand(s: &str) -> Result<String> {
    let mut out = String::new();
    let mut rest = s;
    while let Some(i) = rest.find("${") {
        out.push_str(&rest[..i]);
        let end = rest[i..].find('}').context("`${` without `}`")? + i;
        let name = &rest[i + 2..end];
        out.push_str(
            &std::env::var(name)
                .with_context(|| format!("environment variable {name} is not set"))?,
        );
        rest = &rest[end + 1..];
    }
    out.push_str(rest);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expands_variables() {
        std::env::set_var("SKIPPER_AGENT_TEST_PW", "geheim");
        assert_eq!(
            expand("password=${SKIPPER_AGENT_TEST_PW} x").expect("test value"),
            "password=geheim x"
        );
        assert!(expand("${SKIPPER_AGENT_TEST_MISSING}").is_err());
    }

    #[test]
    fn defaults() {
        let c: Config = toml::from_str("conn = \"x\"").expect("test value");
        assert_eq!(c.interval_s, 10);
        assert_eq!(c.retention.raw_days, 30);
        assert!(c.logs.enabled);
        assert_eq!(c.limits.disk_fault_pct, 95.0);
    }
}
