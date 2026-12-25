//! Logging in with Windows accounts: Active Directory checks the password, groups in it
//! decide the role.
//!
//! | Route                       | Role     | What                                          |
//! |-----------------------------|----------|-----------------------------------------------|
//! | `GET /directory`            | engineer | Screen: domain controllers, groups and roles  |
//! | `GET /api/directory`        | engineer | The settings                                  |
//! | `PUT /api/directory`        | engineer | Change them; audited                          |
//! | `POST /api/directory/test`  | engineer | Try settings with an account, before saving   |
//!
//! Somebody logs in on the login screen as always, with the Windows name and password. A
//! user from Skipper itself (`/users`, or an emergency account in the runtime TOML) comes
//! first: when the domain controller is gone, those keep working. A name that exists on
//! `/users` never goes to the domain, so a disabled account there also blocks the Windows
//! account with that name.
//!
//! Skipper stores no Windows passwords. Who logged in is kept in `directory_user` with the
//! role and an end time (`hours` in the settings). After that the user has to log in again:
//! that is how an account that was disabled in Windows, or taken out of a group, ends here.
//!
//! HTTP Basic auth stays for the users of Skipper itself.

mod ldap;

use crate::api::{require, ApiState};
use crate::auth::Role;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::json;
use skipper_audit::{AuditEvent, Category};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, RwLock};
use tokio_postgres::Client;
use tracing::warn;

type St = Arc<ApiState>;

const MIGRATIONS: &[(i32, &str)] = &[
    (
    1,
    r#"
    CREATE TABLE directory_setting (
        only_row   boolean PRIMARY KEY DEFAULT true CHECK (only_row),
        settings   jsonb NOT NULL,
        changed_at timestamptz NOT NULL DEFAULT now(),
        changed_by text NOT NULL
    );
    COMMENT ON TABLE directory_setting IS 'Logging in with Windows accounts: domain controllers, groups and roles';
    CREATE TABLE directory_user (
        name       text PRIMARY KEY,
        full_name  text NOT NULL,
        role       text NOT NULL CHECK (role IN ('viewer', 'operator', 'engineer')),
        groups     text[] NOT NULL,
        checked_at timestamptz NOT NULL,
        until      timestamptz NOT NULL
    );
    COMMENT ON TABLE directory_user IS 'Windows accounts that logged in, until when their role counts';
    "#,
    ),
    (
        2,
        "ALTER TABLE directory_user DROP CONSTRAINT directory_user_role_check, ADD CONSTRAINT directory_user_role_check
         CHECK (role IN ('viewer', 'operator', 'maintenance', 'supervisor', 'engineer'))",
    ),
    (3, "ALTER TABLE directory_user ADD COLUMN custom_role text"),
];

pub async fn migrate(c: &mut Client) -> Result<(), tokio_postgres::Error> {
    crate::trendlib::migrate(c, "directory", 7_202_650, MIGRATIONS).await
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Transport {
    /// TLS from the start, port 636.
    #[default]
    Ldaps,
    /// Port 389, encrypted before the password is sent.
    StartTls,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Group {
    pub name: String,
    pub role: Role,
    /// A role from [`crate::roles`]; `role` is what it is based on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub custom_role: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Settings {
    pub enabled: bool,
    /// DNS name of the domain, e.g. `example.lan`.
    pub domain: String,
    /// Domain controllers (`name` or `name:port`), tried in this order.
    pub servers: Vec<String>,
    pub transport: Transport,
    /// Certificates to trust (PEM). Empty: those of the operating system.
    pub ca_pem: String,
    pub groups: Vec<Group>,
    /// How long a login counts before the password is asked again.
    pub hours: u16,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            enabled: false,
            domain: String::new(),
            servers: Vec::new(),
            transport: Transport::default(),
            ca_pem: String::new(),
            groups: Vec::new(),
            hours: 12,
        }
    }
}

impl Settings {
    fn tidy(mut self) -> Settings {
        self.domain = self.domain.trim().trim_matches('.').to_lowercase();
        self.ca_pem = self.ca_pem.trim().to_string();
        for s in &mut self.servers {
            *s = s.trim().to_string();
        }
        self.servers.retain(|s| !s.is_empty());
        for g in &mut self.groups {
            g.name = g.name.trim().to_string();
        }
        self.groups.retain(|g| !g.name.is_empty());
        self
    }

    fn check(&self) -> Result<(), String> {
        let host = |s: &str| {
            !s.is_empty()
                && s.len() <= 253
                && s.chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-'))
        };
        if !self.ca_pem.is_empty() {
            ldap::check_certificate(&self.ca_pem)?;
        }
        if !(1..=168).contains(&self.hours) {
            return Err("hours: 1 to 168".into());
        }
        if self.servers.len() > 8 || self.groups.len() > 50 {
            return Err("at most 8 domain controllers and 50 groups".into());
        }
        for s in &self.servers {
            let (name, port) = s.split_once(':').unwrap_or((s, "636"));
            if !host(name) || port.parse::<u16>().is_err() {
                return Err(format!("domain controller `{s}`: name or name:port"));
            }
        }
        if (self.enabled || !self.domain.is_empty())
            && (!host(&self.domain) || !self.domain.contains('.'))
        {
            return Err("domain: the full name, like example.lan".into());
        }
        if self.enabled && self.servers.is_empty() {
            return Err("give at least one domain controller".into());
        }
        if self.enabled && self.groups.is_empty() {
            return Err("give at least one group, otherwise nobody can log in".into());
        }
        Ok(())
    }
}

/// An account in the domain whose password was right.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Found {
    /// Logon name, in lower case: this is the user name in Skipper.
    pub name: String,
    pub full_name: String,
    /// The highest role of its groups; `None`: in none of them, so no access.
    pub role: Option<Role>,
    /// The role from [`crate::roles`] that belongs to it. Of groups with an equally high role
    /// the first one in the settings counts.
    pub custom_role: Option<String>,
    /// The groups of the settings it is in.
    pub groups: Vec<String>,
    /// Groups of the settings that the domain does not have.
    pub unknown_groups: Vec<String>,
}

/// Why somebody cannot log in.
#[derive(Debug, Clone, PartialEq)]
pub enum Fail {
    Wrong,
    /// The Windows password has expired or must be changed first.
    Expired,
    NoRole,
    /// No domain controller answered as it should.
    Unavailable(String),
}

impl std::fmt::Display for Fail {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Fail::Wrong => f.write_str("wrong user name or password"),
            Fail::Expired => f.write_str("the Windows password must be changed first"),
            Fail::NoRole => f.write_str("this Windows account is in none of the groups"),
            Fail::Unavailable(e) => write!(f, "domain controller: {e}"),
        }
    }
}

impl Fail {
    /// For the login screen (`session.<code>`).
    pub fn code(&self) -> &'static str {
        match self {
            Fail::Wrong => "wrong",
            Fail::Expired => "expired",
            Fail::NoRole => "no_role",
            Fail::Unavailable(_) => "no_domain",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Member {
    pub full_name: String,
    pub role: Role,
    pub custom_role: Option<String>,
    pub checked_at: DateTime<Utc>,
    until: DateTime<Utc>,
}

/// What this node knows of the domain; read again every [`crate::users::REFRESH`].
#[derive(Default)]
pub struct Directory {
    settings: RwLock<Arc<Settings>>,
    members: RwLock<HashMap<String, Member>>,
    /// Every name on `/users`, disabled ones included, in lower case.
    taken: RwLock<HashSet<String>>,
}

impl Directory {
    fn settings(&self) -> Arc<Settings> {
        self.settings.read().map(|s| s.clone()).unwrap_or_default()
    }

    /// Somebody who logged in with a Windows account, as long as that counts.
    pub fn role_of(&self, name: &str) -> Option<Role> {
        let m = self.members.read().ok()?;
        m.get(name).filter(|m| m.until > Utc::now()).map(|m| m.role)
    }

    pub fn custom_role(&self, name: &str) -> Option<String> {
        let m = self.members.read().ok()?;
        m.get(name)?.custom_role.clone()
    }

    pub fn members(&self) -> Vec<(String, Member)> {
        let now = Utc::now();
        let mut out: Vec<_> = self
            .members
            .read()
            .map(|m| {
                let current = m.iter().filter(|(_, m)| m.until > now);
                current.map(|(n, m)| (n.clone(), m.clone())).collect()
            })
            .unwrap_or_default();
        out.sort_by(|a, b| a.0.cmp(&b.0));
        out
    }

    fn is_taken(&self, name: &str) -> bool {
        let name = name.to_lowercase();
        self.taken.read().is_ok_and(|t| t.contains(&name))
    }

    fn set(&self, settings: Settings, members: HashMap<String, Member>, taken: HashSet<String>) {
        if let Ok(mut s) = self.settings.write() {
            *s = Arc::new(settings);
        }
        if let Ok(mut m) = self.members.write() {
            *m = members;
        }
        if let Ok(mut t) = self.taken.write() {
            *t = taken;
        }
    }
}

/// `jan` for `DOMAIN\jan` and for `jan@example.lan`; another address stays as it is.
fn bare(typed: &str, domain: &str) -> String {
    let t = typed.trim().to_lowercase();
    let t = t.rsplit_once('\\').map_or(t.as_str(), |(_, n)| n);
    match t.split_once('@') {
        Some((n, d)) if d == domain => n.to_string(),
        _ => t.to_string(),
    }
}

/// The name that wrong passwords are counted for.
pub fn count_as(st: &ApiState, typed: &str) -> String {
    let s = st.auth.directory.settings();
    if !s.enabled || st.auth.is_own(typed) {
        return typed.to_string();
    }
    bare(typed, &s.domain)
}

/// Check a name and password: users of Skipper itself first, then the domain. Returns the
/// name to use from here on, which can differ from what was typed.
pub async fn verify(st: &ApiState, typed: &str, password: &str) -> Result<(String, Role), Fail> {
    if st.auth.is_own(typed) {
        let role = st.auth.verify(typed, password).ok_or(Fail::Wrong)?;
        return Ok((typed.to_string(), role));
    }
    let dir = &st.auth.directory;
    let s = dir.settings();
    let name = bare(typed, &s.domain);
    if !s.enabled || dir.is_taken(&name) {
        return Err(Fail::Wrong);
    }
    let found = ldap::login(&s, &name, password).await?;
    // The logon name can differ from the address that was typed.
    if dir.is_taken(&found.name) || st.auth.is_own(&found.name) {
        return Err(Fail::Wrong);
    }
    let mut role = found.role.ok_or(Fail::NoRole)?;
    if let Some(r) = found.custom_role.as_deref().and_then(|r| st.rights.rule(r)) {
        role = r.base;
    }
    let now = Utc::now();
    let member = Member {
        full_name: found.full_name,
        role,
        custom_role: found.custom_role,
        checked_at: now,
        until: now + chrono::Duration::hours(s.hours.into()),
    };
    if let Err(e) = store_member(st, &found.name, &member, &found.groups).await {
        warn!(error = %e, user = %found.name, "Windows login not stored; it counts on this node only");
    }
    if let Ok(mut m) = dir.members.write() {
        m.insert(found.name.clone(), member);
    }
    Ok((found.name, role))
}

async fn connect(st: &ApiState) -> anyhow::Result<Client> {
    let Some(conn) = &st.config_conn else {
        anyhow::bail!("no configuration database ([config_db]) configured");
    };
    let mut c = skipper_historian::connect(conn).await?;
    crate::users::migrate(&mut c).await?;
    migrate(&mut c).await?;
    Ok(c)
}

async fn store_member(
    st: &ApiState,
    name: &str,
    m: &Member,
    groups: &[String],
) -> anyhow::Result<()> {
    connect(st)
        .await?
        .execute(
            "INSERT INTO directory_user (name, full_name, role, groups, checked_at, until, custom_role)
             VALUES ($1, $2, $3, $4, $5, $6, $7)
             ON CONFLICT (name) DO UPDATE SET full_name = $2, role = $3, groups = $4,
                    checked_at = $5, until = $6, custom_role = $7",
            &[
                &name,
                &m.full_name,
                &m.role.as_str(),
                &groups,
                &m.checked_at,
                &m.until,
                &m.custom_role,
            ],
        )
        .await?;
    Ok(())
}

pub(crate) async fn read_settings(c: &Client) -> anyhow::Result<Settings> {
    let row = c
        .query_opt("SELECT settings FROM directory_setting", &[])
        .await?;
    Ok(match row {
        Some(r) => serde_json::from_value(r.get(0))?,
        None => Settings::default(),
    })
}

pub(crate) async fn load(st: &ApiState, c: &Client) -> anyhow::Result<()> {
    let settings = read_settings(c).await?;
    let mut members = HashMap::new();
    if settings.enabled {
        let rows = c
            .query(
                "SELECT name, full_name, role, checked_at, until, custom_role FROM directory_user WHERE until > now()",
                &[],
            )
            .await?;
        for r in rows {
            let Some(role) = Role::parse(r.get(2)) else {
                continue;
            };
            let member = Member {
                full_name: r.get(1),
                role,
                custom_role: r.get(5),
                checked_at: r.get(3),
                until: r.get(4),
            };
            members.insert(r.get(0), member);
        }
    }
    let taken = c.query("SELECT lower(name) FROM app_user", &[]).await?;
    let taken = taken.iter().map(|r| r.get(0)).collect();
    st.auth.directory.set(settings, members, taken);
    Ok(())
}

pub fn spawn_refresh(st: St) {
    if st.config_conn.is_none() {
        return;
    }
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(crate::users::REFRESH);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let mut client: Option<Client> = None;
        let mut warned = false;
        loop {
            tick.tick().await;
            let r = async {
                let c = match client.take().filter(|c| !c.is_closed()) {
                    Some(c) => c,
                    None => connect(&st).await?,
                };
                load(&st, &c).await?;
                anyhow::Ok(c)
            };
            match r.await {
                Ok(c) => {
                    client = Some(c);
                    warned = false;
                }
                Err(e) if !warned => {
                    warn!(error = %e, "settings for Windows accounts not read; the last known ones stay");
                    warned = true;
                }
                Err(_) => {}
            }
        }
    });
}

pub fn routes() -> Router<St> {
    Router::new()
        .route("/directory", get(page))
        .route("/api/directory", get(show).put(save))
        .route("/api/directory/test", post(test))
}

async fn page(State(st): State<St>, headers: HeaderMap) -> Response {
    match require(&st, &headers, Role::Engineer) {
        Ok(_) => Html(include_str!("../web/directory.html")).into_response(),
        Err(r) => r,
    }
}

fn no_database(e: impl std::fmt::Display) -> Response {
    (StatusCode::SERVICE_UNAVAILABLE, e.to_string()).into_response()
}

async fn show(State(st): State<St>, headers: HeaderMap) -> Response {
    if let Err(r) = require(&st, &headers, Role::Engineer) {
        return r;
    }
    let read = async { read_settings(&connect(&st).await?).await };
    match read.await {
        Ok(s) => Json(s).into_response(),
        Err(e) => no_database(e),
    }
}

async fn save(State(st): State<St>, headers: HeaderMap, Json(new): Json<Settings>) -> Response {
    let user = match require(&st, &headers, Role::Engineer) {
        Ok(u) => u,
        Err(r) => return r,
    };
    let mut new = new.tidy();
    if let Err(e) = new.check() {
        return (StatusCode::BAD_REQUEST, e).into_response();
    }
    let stored = async {
        let c = connect(&st).await?;
        for g in &mut new.groups {
            if let Some(custom) = &g.custom_role {
                let base = crate::roles::base_of(&c, custom).await?;
                g.role = base.ok_or_else(|| anyhow::anyhow!("no such role `{custom}`"))?;
            }
        }
        let old = read_settings(&c).await?;
        c.execute(
            "INSERT INTO directory_setting (settings, changed_by) VALUES ($1, $2)
             ON CONFLICT (only_row) DO UPDATE
                SET settings = $1, changed_by = $2, changed_at = now()",
            &[&json!(new), &user],
        )
        .await?;
        // A role that was given under the old settings must not outlive them.
        let asks_again = !new.enabled || old.groups != new.groups || old.domain != new.domain;
        if asks_again {
            c.execute("DELETE FROM directory_user", &[]).await?;
        }
        load(&st, &c).await?;
        anyhow::Ok(old)
    };
    let old = match stored.await {
        Ok(o) => o,
        Err(e) => return no_database(e),
    };
    st.audit
        .record(
            AuditEvent::new(Category::Security, "directory_changed", &user)
                .change(Some(json!(old)), Some(json!(new))),
        )
        .await;
    Json(json!({ "ok": true })).into_response()
}

#[derive(Deserialize)]
struct TestReq {
    settings: Settings,
    user: String,
    password: String,
}

async fn test(State(st): State<St>, headers: HeaderMap, Json(req): Json<TestReq>) -> Response {
    if let Err(r) = require(&st, &headers, Role::Engineer) {
        return r;
    }
    let s = req.settings.tidy();
    if let Err(e) = s.check() {
        return (StatusCode::BAD_REQUEST, e).into_response();
    }
    if s.servers.is_empty() || s.domain.is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            "give the domain and a domain controller",
        )
            .into_response();
    }
    let name = bare(&req.user, &s.domain);
    if st.sessions.locked(&name).is_some() {
        return (StatusCode::TOO_MANY_REQUESTS, "too many wrong passwords").into_response();
    }
    match ldap::login(&s, &name, &req.password).await {
        Ok(f) => Json(json!({ "ok": true, "found": f })).into_response(),
        Err(e) => {
            if e == Fail::Wrong {
                st.sessions.failed(&name);
            }
            Json(json!({ "ok": false, "code": e.code(), "error": e.to_string() })).into_response()
        }
    }
}

#[cfg(test)]
mod tests;
