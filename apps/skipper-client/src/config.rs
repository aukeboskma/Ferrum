//! Settings of this PC. Edited in the settings window, kept in `%APPDATA%\Skipper\client.json`.

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// Addresses such as `https://scada-a:8443`, the preferred one first.
    pub servers: Vec<String>,
    /// Name on `/stations`; empty is the computer name.
    pub station: String,
    /// `en` or `nl`; empty follows Windows.
    pub language: String,
    pub autostart: bool,
    /// Keep the monitors on.
    pub keep_awake: bool,
    /// Only an engineer closes the client or changes these settings.
    pub locked: bool,
    /// Self-made certificates that somebody here approved: server to SHA-256.
    pub trusted: BTreeMap<String, String>,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            servers: Vec::new(),
            station: String::new(),
            language: String::new(),
            autostart: false,
            keep_awake: true,
            locked: false,
            trusted: BTreeMap::new(),
        }
    }
}

impl Config {
    /// The settings, or the defaults when there are none yet.
    pub fn load(path: &Path) -> Result<Config> {
        match std::fs::read_to_string(path) {
            Ok(s) => {
                serde_json::from_str(&s).with_context(|| format!("cannot read {}", path.display()))
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Config::default()),
            Err(e) => Err(e).with_context(|| format!("cannot read {}", path.display())),
        }
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        // Never half a file, also when the power fails.
        let tmp = path.with_extension("json.new");
        std::fs::write(&tmp, serde_json::to_vec_pretty(self)?)?;
        std::fs::rename(&tmp, path).with_context(|| format!("cannot write {}", path.display()))
    }

    /// Check and tidy up what somebody typed.
    pub fn tidy(mut self) -> Result<Config> {
        let mut servers = Vec::new();
        for s in self.servers.iter().map(|s| s.trim()) {
            if s.is_empty() {
                continue;
            }
            let o = origin(s).with_context(|| format!("not a server address: {s}"))?;
            if !servers.contains(&o) {
                servers.push(o);
            }
        }
        if servers.is_empty() {
            bail!("enter the address of the Skipper server");
        }
        self.servers = servers;
        self.station = self.station.trim().to_uppercase();
        if self.station.len() > 63
            || !self
                .station
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        {
            bail!("workstation name: letters, digits, '-', '_' and '.' only");
        }
        let used = &self.servers;
        self.trusted.retain(|s, _| used.contains(s));
        Ok(self)
    }

    /// Whether a page of this address belongs to one of the servers.
    pub fn is_ours(&self, url: &str) -> bool {
        origin_of(url).is_some_and(|o| self.servers.contains(&o))
    }
}

/// `scada-a:8443/hmi` to `https://scada-a:8443`. Without a scheme it is HTTPS.
fn origin(s: &str) -> Option<String> {
    let s = if s.contains("://") {
        s.to_string()
    } else {
        format!("https://{s}")
    };
    origin_of(&s)
}

/// Scheme, host and port of an http(s) address, in lower case and without a default port.
pub fn origin_of(url: &str) -> Option<String> {
    let (scheme, rest) = url.split_once("://")?;
    let scheme = scheme.to_ascii_lowercase();
    let default = match scheme.as_str() {
        "https" => "443",
        "http" => "80",
        _ => return None,
    };
    let host = rest
        .split(['/', '?', '#', '\\'])
        .next()?
        .to_ascii_lowercase();
    // No user name in the address: it only serves to hide where you go.
    let ok = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | ':' | '[' | ']');
    if host.is_empty() || !host.chars().all(ok) {
        return None;
    }
    let (name, port) = split_port(&host)?;
    if port.is_empty() || port == default {
        Some(format!("{scheme}://{name}"))
    } else {
        Some(format!("{scheme}://{name}:{port}"))
    }
}

/// Host and port; the port is empty when it is not there. `[::1]:8443` is IPv6.
fn split_port(host: &str) -> Option<(&str, &str)> {
    let (name, port) = match host.rfind(']') {
        Some(i) => (&host[..=i], host[i + 1..].strip_prefix(':').unwrap_or("")),
        None => host.split_once(':').unwrap_or((host, "")),
    };
    let ok = !name.is_empty() && (port.is_empty() || port.parse::<u16>().is_ok_and(|p| p > 0));
    ok.then_some((name, port))
}

/// Host name and port to connect to, from an origin.
pub fn host_port(origin: &str) -> Option<(String, u16)> {
    let (scheme, host) = origin.split_once("://")?;
    let (name, port) = split_port(host)?;
    let port = match port {
        "" if scheme == "http" => 80,
        "" => 443,
        p => p.parse().ok()?,
    };
    Some((name.trim_matches(['[', ']']).to_string(), port))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses() {
        assert_eq!(
            origin("SCADA-A:8443/hmi").as_deref(),
            Some("https://scada-a:8443")
        );
        assert_eq!(
            origin("https://scada-a:443/").as_deref(),
            Some("https://scada-a")
        );
        assert_eq!(
            origin("http://10.0.0.5:8080").as_deref(),
            Some("http://10.0.0.5:8080")
        );
        assert_eq!(
            origin("[fe80::1]:8443").as_deref(),
            Some("https://[fe80::1]:8443")
        );
        for bad in [
            "",
            "https://",
            "ftp://x",
            "a b",
            "x:99999",
            "x:0",
            "https://scada@evil",
            "file:///c:/x",
        ] {
            assert_eq!(origin(bad), None, "{bad}");
        }
        assert_eq!(host_port("https://scada-a"), Some(("scada-a".into(), 443)));
        assert_eq!(host_port("http://[::1]:8080"), Some(("::1".into(), 8080)));
    }

    #[test]
    fn only_pages_of_the_servers() {
        let c = Config {
            servers: vec![
                "scada-a:8443".into(),
                " ".into(),
                "https://SCADA-A:8443/".into(),
            ],
            station: " ctrl-1 ".into(),
            trusted: [("https://old".to_string(), "aa".to_string())].into(),
            ..Config::default()
        }
        .tidy()
        .expect("valid");
        assert_eq!(c.servers, ["https://scada-a:8443"]);
        assert_eq!(c.station, "CTRL-1");
        assert!(c.trusted.is_empty(), "no trust for a server that is gone");
        assert!(c.is_ours("https://scada-a:8443/login?next=/station"));
        assert!(!c.is_ours("https://scada-a:8443.evil.example/"));
        assert!(!c.is_ours("https://scada-a:8443@evil.example/"));
        assert!(!c.is_ours("http://scada-a:8443/"));
        assert!(Config::default().tidy().is_err());
    }

    #[test]
    fn survives_a_restart() {
        let dir = std::env::temp_dir().join(format!("skipper-client-{}", std::process::id()));
        let path = dir.join("client.json");
        assert_eq!(Config::load(&path).expect("default"), Config::default());
        let c = Config {
            servers: vec!["https://a".into()],
            locked: true,
            ..Config::default()
        };
        c.save(&path).expect("save");
        c.save(&path).expect("replace");
        assert_eq!(Config::load(&path).expect("load"), c);
        std::fs::write(&path, "{").expect("write");
        assert!(Config::load(&path).is_err());
        let _ = std::fs::remove_dir_all(dir);
    }
}
