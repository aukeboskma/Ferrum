//! Settings of a device that is read over SNMP.

use serde::{Deserialize, Serialize};
use snmp2::v3::{Auth, AuthProtocol, Cipher, Security};

pub const DEFAULT_PORT: u16 = 161;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Version {
    #[serde(rename = "1")]
    V1,
    #[default]
    #[serde(rename = "2c")]
    V2c,
    #[serde(rename = "3")]
    V3,
}

/// How a user proves who it is, in version 3.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Login {
    Md5,
    Sha1,
    #[default]
    Sha256,
    Sha512,
}

/// How version 3 encrypts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Privacy {
    /// Not at all; the password itself is never on the network.
    None,
    Des,
    #[default]
    Aes128,
    Aes256,
}

/// What the device is, for its health.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    /// Find out from what the device offers.
    #[default]
    Auto,
    Switch,
    Ups,
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SnmpSettings {
    /// IP address or host name, optionally with `:port`. Looked up at every connect.
    pub address: String,
    #[serde(default)]
    pub version: Version,
    /// Versions 1 and 2c: the word that gives access. The runtime stores it encrypted, for
    /// this address only, as it does the passwords.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub community: String,
    /// Version 3.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub user: String,
    #[serde(default)]
    pub login: Login,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub password: String,
    #[serde(default)]
    pub privacy: Privacy,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub privacy_password: String,
    #[serde(default)]
    pub role: Role,
    /// Ports that must be up: numbers or names, with commas between them.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub ports: String,
    /// How often the health is read, in seconds.
    #[serde(default = "health_s")]
    pub health_s: u32,
    /// How long to wait for an answer. Each question is asked three times.
    #[serde(default = "timeout_ms")]
    pub timeout_ms: u64,
}

fn health_s() -> u32 {
    10
}

fn timeout_ms() -> u64 {
    2000
}

impl SnmpSettings {
    pub fn new(address: impl Into<String>) -> SnmpSettings {
        SnmpSettings {
            address: address.into(),
            version: Version::default(),
            community: String::new(),
            user: String::new(),
            login: Login::default(),
            password: String::new(),
            privacy: Privacy::default(),
            privacy_password: String::new(),
            role: Role::default(),
            ports: String::new(),
            health_s: health_s(),
            timeout_ms: timeout_ms(),
        }
    }

    /// Host and port to connect to.
    pub fn host(&self) -> String {
        // An IPv6 address without a port has several colons.
        let a = self.address.trim();
        match a.matches(':').count() {
            0 => format!("{a}:{DEFAULT_PORT}"),
            1 => a.to_string(),
            _ if a.starts_with('[') && a.contains("]:") => a.to_string(),
            _ => format!("[{}]:{DEFAULT_PORT}", a.trim_matches(['[', ']'])),
        }
    }

    /// The ports that must be up, as written.
    pub fn watched(&self) -> Vec<&str> {
        self.ports
            .split(',')
            .map(str::trim)
            .filter(|p| !p.is_empty())
            .collect()
    }

    /// Why this cannot work. The passwords are readable here, not encrypted.
    pub fn check(&self) -> Result<(), String> {
        let host = self.host();
        let (name, port) = host.rsplit_once(':').unwrap_or((&host, ""));
        if name.is_empty()
            || name.contains(|c: char| c.is_whitespace() || c == '/')
            || !port.parse::<u16>().is_ok_and(|p| p > 0)
        {
            return Err(format!(
                "`{}` is not an address, such as 192.0.2.40 or 192.0.2.40:161",
                self.address
            ));
        }
        if self.version != Version::V3 {
            return Ok(());
        }
        if self.user.trim().is_empty() {
            return Err("SNMP version 3 needs a user".into());
        }
        // Shorter ones are refused by the standard, and by the devices.
        let short = |p: &str| p.chars().count() < 8;
        if short(&self.password) {
            return Err("the password needs at least 8 characters".into());
        }
        if self.privacy != Privacy::None && short(&self.privacy_password) {
            return Err("the password for encryption needs at least 8 characters".into());
        }
        if self.privacy == Privacy::Aes256 && matches!(self.login, Login::Md5 | Login::Sha1) {
            return Err("AES-256 needs SHA-256 or SHA-512".into());
        }
        Ok(())
    }

    pub(crate) fn security(&self) -> Security {
        let auth = match self.privacy {
            Privacy::None => Auth::AuthNoPriv,
            p => Auth::AuthPriv {
                cipher: match p {
                    Privacy::Des => Cipher::Des,
                    Privacy::Aes256 => Cipher::Aes256,
                    _ => Cipher::Aes128,
                },
                privacy_password: self.privacy_password.as_bytes().to_vec(),
            },
        };
        Security::new(self.user.trim().as_bytes(), self.password.as_bytes())
            .with_auth(auth)
            .with_auth_protocol(match self.login {
                Login::Md5 => AuthProtocol::Md5,
                Login::Sha1 => AuthProtocol::Sha1,
                Login::Sha256 => AuthProtocol::Sha256,
                Login::Sha512 => AuthProtocol::Sha512,
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_left_out_gets_a_default() {
        let s: SnmpSettings =
            serde_json::from_str(r#"{"address":"192.0.2.40"}"#).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(s, SnmpSettings::new("192.0.2.40"));
        assert_eq!(s.host(), "192.0.2.40:161");
        assert!(s.check().is_ok());
    }

    #[test]
    fn checked() {
        let mut s = SnmpSettings::new("http://192.0.2.40");
        assert!(s.check().is_err());
        s.address = "sw1.example:1161".into();
        assert!(s.check().is_ok());
        s.version = Version::V3;
        assert!(s.check().is_err(), "no user");
        s.user = "skipper".into();
        s.password = "longenough".into();
        s.privacy_password = "short".into();
        assert!(s.check().is_err());
        s.privacy_password = "longenough2".into();
        assert!(s.check().is_ok());
        (s.login, s.privacy) = (Login::Sha1, Privacy::Aes256);
        assert!(s.check().is_err());
    }

    #[test]
    fn list_of_ports() {
        let mut s = SnmpSettings::new("x");
        s.ports = " 1, Gi1/0/24 ,,3".into();
        assert_eq!(s.watched(), ["1", "Gi1/0/24", "3"]);
    }
}
