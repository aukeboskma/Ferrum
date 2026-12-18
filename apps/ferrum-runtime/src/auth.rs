//! HTTP Basic authentication against users in the runtime configuration.
//!
//! Passwords are stored as Argon2 hashes (`ferrum-runtime hash-password`).
//! Run the API behind TLS (reverse proxy such as nginx or Caddy): Basic auth
//! sends the password with every request.

use argon2::password_hash::{
    rand_core::OsRng, PasswordHash, PasswordHasher, PasswordVerifier, SaltString,
};
use argon2::Argon2;
use base64::Engine;
use serde::Deserialize;
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    /// Look only.
    Viewer,
    /// Operate the plant: write writable attributes.
    Operator,
    /// Everything, including the audit trail.
    Engineer,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct User {
    pub name: String,
    /// Argon2 PHC string.
    pub password_hash: String,
    pub role: Role,
}

pub struct Authenticator {
    users: Vec<User>,
    /// Verified `Authorization` header values, so Argon2 runs once per user and session.
    cache: Mutex<HashMap<String, (String, Role, Instant)>>,
}

const CACHE_TTL: Duration = Duration::from_secs(300);

impl Authenticator {
    pub fn new(users: Vec<User>) -> Self {
        Self {
            users,
            cache: Mutex::new(HashMap::new()),
        }
    }

    /// Check an `Authorization: Basic ...` header. Returns user name and role.
    pub fn check(&self, header: Option<&str>) -> Option<(String, Role)> {
        let header = header?;
        if let Ok(cache) = self.cache.lock() {
            if let Some((u, r, at)) = cache.get(header) {
                if at.elapsed() < CACHE_TTL {
                    return Some((u.clone(), *r));
                }
            }
        }
        let b64 = header.strip_prefix("Basic ")?;
        let raw = base64::engine::general_purpose::STANDARD
            .decode(b64.trim())
            .ok()?;
        let text = String::from_utf8(raw).ok()?;
        let (name, password) = text.split_once(':')?;
        let user = self.users.iter().find(|u| u.name == name)?;
        let parsed = PasswordHash::new(&user.password_hash).ok()?;
        Argon2::default()
            .verify_password(password.as_bytes(), &parsed)
            .ok()?;
        if let Ok(mut cache) = self.cache.lock() {
            cache.retain(|_, v| v.2.elapsed() < CACHE_TTL);
            cache.insert(
                header.to_string(),
                (user.name.clone(), user.role, Instant::now()),
            );
        }
        Some((user.name.clone(), user.role))
    }
}

pub fn hash_password(password: &str) -> Result<String, String> {
    let salt = SaltString::generate(&mut OsRng);
    Argon2::default()
        .hash_password(password.as_bytes(), &salt)
        .map(|h| h.to_string())
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn basic_auth_roundtrip() {
        let hash = hash_password("geheim").unwrap_or_default();
        let a = Authenticator::new(vec![User {
            name: "auke".into(),
            password_hash: hash,
            role: Role::Operator,
        }]);
        let ok = format!(
            "Basic {}",
            base64::engine::general_purpose::STANDARD.encode("auke:geheim")
        );
        let bad = format!(
            "Basic {}",
            base64::engine::general_purpose::STANDARD.encode("auke:fout")
        );
        assert_eq!(a.check(Some(&ok)), Some(("auke".into(), Role::Operator)));
        assert_eq!(
            a.check(Some(&ok)),
            Some(("auke".into(), Role::Operator)),
            "cached"
        );
        assert_eq!(a.check(Some(&bad)), None);
        assert_eq!(a.check(None), None);
        assert!(Role::Engineer > Role::Operator);
    }
}
