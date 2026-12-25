//! HTTP Basic authentication.
//!
//! Users come from two places:
//!
//! * the configuration database (`app_user`, managed in the browser on `/users`,
//!   see [`crate::users`]): the normal way;
//! * `[[api.user]]` in the runtime TOML: emergency accounts that work even
//!   when the configuration database is down. They cannot be changed in the GUI.
//!
//! Passwords are stored as Argon2 hashes (`skipper-runtime --hash-password`).
//! Basic auth sends the password with every request, so run the API with
//! `[api] tls = true` (see [`crate::tls`]).

use argon2::password_hash::{
    rand_core::OsRng, PasswordHash, PasswordHasher, PasswordVerifier, SaltString,
};
use argon2::Argon2;
use base64::Engine;
use serde::Deserialize;
use std::collections::HashMap;
use std::sync::{Mutex, RwLock};
use std::time::{Duration, Instant};

/// From few to many rights. The three in the middle can all operate; what each of them may do
/// is decided per function in [`crate::rights`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Deserialize, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    /// Look only.
    Viewer,
    /// Operate the plant: write writable attributes.
    Operator,
    /// Technicians: devices by hand, faults and the service mode; not the process itself.
    Maintenance,
    /// Shift leader: what an operator may, plus recipes and parameters.
    Supervisor,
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
    /// Language of the screens for this user (`en`, `nl`, ...). The user can still
    /// pick another one in the browser.
    #[serde(default)]
    pub language: Option<String>,
    /// Role made on `/roles` ([`crate::roles`]); `role` is then what it is based on.
    #[serde(skip)]
    pub custom_role: Option<String>,
}

impl Role {
    pub fn as_str(self) -> &'static str {
        match self {
            Role::Viewer => "viewer",
            Role::Operator => "operator",
            Role::Maintenance => "maintenance",
            Role::Supervisor => "supervisor",
            Role::Engineer => "engineer",
        }
    }

    pub fn parse(s: &str) -> Option<Role> {
        match s {
            "viewer" => Some(Role::Viewer),
            "operator" => Some(Role::Operator),
            "maintenance" => Some(Role::Maintenance),
            "supervisor" => Some(Role::Supervisor),
            "engineer" => Some(Role::Engineer),
            _ => None,
        }
    }
}

pub struct Authenticator {
    /// From the TOML: always available.
    users: Vec<User>,
    /// From the configuration database (enabled users only).
    db_users: RwLock<Vec<User>>,
    /// Windows accounts that logged in, see [`crate::directory`].
    pub directory: crate::directory::Directory,
    /// Verified `Authorization` header values, so Argon2 runs once per user and session.
    cache: Mutex<HashMap<String, (String, Role, Instant)>>,
}

const CACHE_TTL: Duration = Duration::from_secs(300);

impl Authenticator {
    pub fn new(users: Vec<User>) -> Self {
        Self {
            users,
            db_users: RwLock::new(Vec::new()),
            directory: Default::default(),
            cache: Mutex::new(HashMap::new()),
        }
    }

    /// Replace the users from the configuration database. Forgets verified
    /// logins, so a changed password or a disabled account takes effect at once.
    pub fn set_db_users(&self, users: Vec<User>) {
        let changed = self
            .db_users
            .read()
            .map(|cur| {
                cur.len() != users.len()
                    || cur.iter().zip(&users).any(|(a, b)| {
                        a.name != b.name
                            || a.password_hash != b.password_hash
                            || a.role != b.role
                            || a.language != b.language
                            || a.custom_role != b.custom_role
                    })
            })
            .unwrap_or(true);
        if !changed {
            return;
        }
        if let Ok(mut d) = self.db_users.write() {
            *d = users;
        }
        if let Ok(mut c) = self.cache.lock() {
            c.clear();
        }
    }

    /// Names of the emergency accounts from the TOML.
    pub fn file_users(&self) -> Vec<(String, Role)> {
        self.users
            .iter()
            .map(|u| (u.name.clone(), u.role))
            .collect()
    }

    /// Every account that can log in, with its role.
    pub fn all_users(&self) -> Vec<(String, Role)> {
        let mut out = self.file_users();
        if let Ok(d) = self.db_users.read() {
            // A TOML account wins from a database account with the same name.
            for u in d.iter() {
                if !out.iter().any(|(n, _)| *n == u.name) {
                    out.push((u.name.clone(), u.role));
                }
            }
        }
        for (n, m) in self.directory.members() {
            if !out.iter().any(|(o, _)| *o == n) {
                out.push((n, m.role));
            }
        }
        out
    }

    /// Whether this is a user of Skipper itself, not a Windows account.
    pub fn is_own(&self, name: &str) -> bool {
        self.find(name).is_some()
    }

    /// Look a user up: TOML accounts first, then the database.
    fn find(&self, name: &str) -> Option<User> {
        if let Some(u) = self.users.iter().find(|u| u.name == name) {
            return Some(u.clone());
        }
        self.db_users
            .read()
            .ok()
            .and_then(|d| d.iter().find(|u| u.name == name).cloned())
    }

    /// Current role of a user (who must still exist and be enabled). Sessions
    /// carry only the name, so a changed role or a disabled account counts at once.
    pub fn role_of(&self, name: &str) -> Option<Role> {
        match self.find(name) {
            Some(u) => Some(u.role),
            None => self.directory.role_of(name),
        }
    }

    /// The role from `/roles` that a user has, see [`crate::roles`].
    pub fn custom_role(&self, name: &str) -> Option<String> {
        match self.find(name) {
            Some(u) => u.custom_role,
            None => self.directory.custom_role(name),
        }
    }

    /// Check the password of a user of Skipper itself. For a login or a confirmation use
    /// [`crate::directory::verify`], which knows the Windows accounts too.
    pub fn verify(&self, name: &str, password: &str) -> Option<Role> {
        let user = self.find(name)?;
        let parsed = PasswordHash::new(&user.password_hash).ok()?;
        Argon2::default()
            .verify_password(password.as_bytes(), &parsed)
            .ok()?;
        Some(user.role)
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
        let user = self.find(name)?;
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

impl Authenticator {
    /// Configured language of a user, normalised.
    pub fn language(&self, name: &str) -> Option<String> {
        self.find(name)
            .and_then(|u| u.language)
            .as_deref()
            .and_then(skipper_core::i18n::normalize_lang)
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
            custom_role: None,
            language: Some("NL".into()),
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
        assert!(Role::Engineer > Role::Supervisor);
        assert!(Role::Maintenance > Role::Operator);
        assert_eq!(a.language("auke").as_deref(), Some("nl"));
        assert_eq!(a.language("nobody"), None);
    }
}
