//! User management in the browser: accounts and roles in the configuration database.
//!
//! | Route                     | Role     | What                                              |
//! |---------------------------|----------|---------------------------------------------------|
//! | `GET /users`              | engineer | User management screen                            |
//! | `GET /api/users`          | engineer | All users (database and emergency accounts), no hashes |
//! | `POST /api/users/save`    | engineer | Create or change a user; audited                  |
//! | `POST /api/users/delete`  | engineer | Delete a user; audited                            |
//! | `POST /api/me/password`   | any      | Change your own password (old password required); audited |
//!
//! Every runtime node reloads the users every [`REFRESH`], so a change made on
//! one node reaches the others within seconds; the node where the change is
//! made applies it at once. Accounts in `[[api.user]]` of the runtime TOML stay
//! as emergency accounts for when the configuration database is down; the GUI
//! shows them but cannot change them.
//!
//! The table has its own entry (`users`) in `skipper_schema`.

use crate::api::{require, ApiState};
use crate::auth::{self, Role, User};
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::json;
use skipper_audit::{AuditEvent, Category};
use std::sync::Arc;
use std::time::Duration;
use tokio_postgres::Client;
use tracing::{info, warn};

type St = Arc<ApiState>;

/// How often a node reloads the users from the configuration database.
pub const REFRESH: Duration = Duration::from_secs(10);
/// Minimum password length.
pub const MIN_PASSWORD: usize = 8;

const MIGRATIONS: &[(i32, &str)] = &[
    (
    1,
    r#"
    CREATE TABLE app_user (
        name                text PRIMARY KEY,
        full_name           text NOT NULL DEFAULT '',
        password_hash       text NOT NULL,
        role                text NOT NULL CHECK (role IN ('viewer', 'operator', 'engineer')),
        language            text,
        enabled             boolean NOT NULL DEFAULT true,
        created_at          timestamptz NOT NULL DEFAULT now(),
        created_by          text NOT NULL,
        changed_at          timestamptz NOT NULL DEFAULT now(),
        changed_by          text NOT NULL,
        password_changed_at timestamptz NOT NULL DEFAULT now()
    );
    COMMENT ON TABLE app_user IS 'Skipper user accounts (managed on /users); passwords as Argon2 hashes';
    "#,
    ),
    (
        2,
        "ALTER TABLE app_user DROP CONSTRAINT app_user_role_check, ADD CONSTRAINT app_user_role_check
         CHECK (role IN ('viewer', 'operator', 'maintenance', 'supervisor', 'engineer'))",
    ),
    (
        3,
        "ALTER TABLE app_user ADD COLUMN custom_role text;
         COMMENT ON COLUMN app_user.custom_role IS 'Role from access_role; role is then its base'",
    ),
];

pub async fn migrate(client: &mut Client) -> Result<(), tokio_postgres::Error> {
    let tx = client.transaction().await?;
    tx.execute("SELECT pg_advisory_xact_lock(7_202_613)", &[])
        .await?;
    tx.batch_execute(
        "CREATE TABLE IF NOT EXISTS skipper_schema (
            component  text NOT NULL,
            version    integer NOT NULL,
            applied_at timestamptz NOT NULL DEFAULT now(),
            PRIMARY KEY (component, version)
        )",
    )
    .await?;
    let current: i32 = tx
        .query_one(
            "SELECT coalesce(max(version), 0) FROM skipper_schema WHERE component = 'users'",
            &[],
        )
        .await?
        .get(0);
    for (version, sql) in MIGRATIONS.iter().filter(|(v, _)| *v > current) {
        info!(version, "applying users migration");
        tx.batch_execute(sql).await?;
        tx.execute(
            "INSERT INTO skipper_schema (component, version) VALUES ('users', $1)",
            &[version],
        )
        .await?;
    }
    tx.commit().await
}

/// A user as the screen sees it (never the password hash).
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct UserInfo {
    pub name: String,
    pub full_name: String,
    pub role: Role,
    /// Role from [`crate::roles`]; `role` is what it is based on.
    pub custom_role: Option<String>,
    pub language: Option<String>,
    pub enabled: bool,
    /// `database`, `file` (emergency account from the runtime TOML, read-only) or `directory`
    /// (Windows account that is logged in, see [`crate::directory`]).
    pub source: &'static str,
    pub changed_at: Option<DateTime<Utc>>,
    pub changed_by: Option<String>,
    pub password_changed_at: Option<DateTime<Utc>>,
}

/// Enabled users with their hashes, for the authenticator.
pub async fn load_enabled(client: &Client) -> Result<Vec<User>, tokio_postgres::Error> {
    let rows = client
        .query(
            "SELECT name, password_hash, role, language, custom_role FROM app_user WHERE enabled ORDER BY name",
            &[],
        )
        .await?;
    Ok(rows
        .iter()
        .filter_map(|r| {
            Some(User {
                name: r.get(0),
                password_hash: r.get(1),
                role: Role::parse(r.get(2))?,
                language: r.get(3),
                custom_role: r.get(4),
            })
        })
        .collect())
}

pub async fn list(client: &Client) -> Result<Vec<UserInfo>, tokio_postgres::Error> {
    let rows = client
        .query(
            "SELECT name, full_name, role, language, enabled, changed_at, changed_by, password_changed_at,
                    custom_role
               FROM app_user ORDER BY name",
            &[],
        )
        .await?;
    Ok(rows
        .iter()
        .filter_map(|r| {
            Some(UserInfo {
                name: r.get(0),
                full_name: r.get(1),
                role: Role::parse(r.get(2))?,
                custom_role: r.get(8),
                language: r.get(3),
                enabled: r.get(4),
                source: "database",
                changed_at: Some(r.get(5)),
                changed_by: Some(r.get(6)),
                password_changed_at: Some(r.get(7)),
            })
        })
        .collect())
}

/// Reload the users of this node from the configuration database, now and every [`REFRESH`].
pub fn spawn_refresh(st: St) {
    if st.config_conn.is_none() {
        return;
    }
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(REFRESH);
        let mut client: Option<Client> = None;
        let mut warned = false;
        loop {
            tick.tick().await;
            if client.as_ref().is_none_or(|c| c.is_closed()) {
                client = connect(&st).await.ok();
            }
            let Some(c) = &client else {
                if !warned {
                    warn!("users not loaded: configuration database unavailable (emergency accounts still work)");
                    warned = true;
                }
                continue;
            };
            match load_enabled(c).await {
                Ok(users) => {
                    if warned {
                        info!(
                            users = users.len(),
                            "users loaded from the configuration database"
                        );
                    }
                    warned = false;
                    st.auth.set_db_users(users);
                }
                Err(e) => {
                    warn!(error = %e, "could not load users");
                    client = None;
                }
            }
        }
    });
}

async fn connect(st: &ApiState) -> Result<Client, String> {
    let Some(conn) = &st.config_conn else {
        return Err("no configuration database ([config_db]) configured".into());
    };
    let mut c = skipper_historian::connect(conn)
        .await
        .map_err(|e| e.to_string())?;
    migrate(&mut c).await.map_err(|e| e.to_string())?;
    Ok(c)
}

async fn client(st: &ApiState) -> Result<Client, Response> {
    connect(st)
        .await
        .map_err(|e| (StatusCode::SERVICE_UNAVAILABLE, e).into_response())
}

pub async fn reload(st: &ApiState, c: &Client) {
    match load_enabled(c).await {
        Ok(u) => st.auth.set_db_users(u),
        Err(e) => warn!(error = %e, "could not reload users"),
    }
}

pub fn routes() -> Router<St> {
    Router::new()
        .route("/users", get(page))
        .route("/api/users", get(get_users))
        .route("/api/users/save", post(save))
        .route("/api/users/delete", post(delete))
        .route("/api/me/password", post(own_password))
}

async fn page(State(st): State<St>, headers: HeaderMap) -> Response {
    if let Err(r) = require(&st, &headers, Role::Engineer) {
        return r;
    }
    Html(include_str!("../web/users.html")).into_response()
}

async fn get_users(State(st): State<St>, headers: HeaderMap) -> Response {
    let me = match require(&st, &headers, Role::Engineer) {
        Ok(u) => u,
        Err(r) => return r,
    };
    let mut out: Vec<UserInfo> = st
        .auth
        .file_users()
        .into_iter()
        .map(|(name, role)| UserInfo {
            name,
            full_name: String::new(),
            role,
            custom_role: None,
            language: None,
            enabled: true,
            source: "file",
            changed_at: None,
            changed_by: None,
            password_changed_at: None,
        })
        .collect();
    let db = match &st.config_conn {
        Some(_) => {
            let c = match client(&st).await {
                Ok(c) => c,
                Err(r) => return r,
            };
            match list(&c).await {
                Ok(v) => v,
                Err(e) => {
                    return (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response()
                }
            }
        }
        None => Vec::new(),
    };
    out.extend(db);
    let windows = st.auth.directory.members().into_iter();
    out.extend(windows.map(|(name, m)| UserInfo {
        name,
        full_name: m.full_name,
        role: m.role,
        custom_role: m.custom_role,
        language: None,
        enabled: true,
        source: "directory",
        changed_at: Some(m.checked_at),
        changed_by: None,
        password_changed_at: None,
    }));
    Json(json!({
        "me": me,
        "users": out,
        "editable": st.config_conn.is_some(),
        "min_password": MIN_PASSWORD,
    }))
    .into_response()
}

#[derive(Debug, Deserialize)]
struct SaveReq {
    name: String,
    #[serde(default)]
    full_name: String,
    role: Role,
    /// Instead of `role`: a role from [`crate::roles`].
    #[serde(default)]
    custom_role: Option<String>,
    #[serde(default)]
    language: Option<String>,
    #[serde(default = "yes")]
    enabled: bool,
    /// Required for a new user; leave out to keep the password.
    #[serde(default)]
    password: Option<String>,
    #[serde(default)]
    comment: Option<String>,
}

fn yes() -> bool {
    true
}

fn bad(msg: impl Into<String>) -> Response {
    (StatusCode::BAD_REQUEST, msg.into()).into_response()
}

/// User names: letters, digits, `.`, `-`, `_`, 1 to 64 characters (also used in Basic auth, so no `:`).
pub fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
}

async fn save(State(st): State<St>, headers: HeaderMap, Json(mut req): Json<SaveReq>) -> Response {
    let me = match require(&st, &headers, Role::Engineer) {
        Ok(u) => u,
        Err(r) => return r,
    };
    let name = req.name.trim().to_string();
    if !valid_name(&name) {
        return bad("user name: 1-64 letters, digits, '.', '-' or '_'");
    }
    if st.auth.file_users().iter().any(|(n, _)| *n == name) {
        return bad("this is an emergency account from the runtime configuration file; it cannot be changed here");
    }
    if let Some(p) = &req.password {
        if p.chars().count() < MIN_PASSWORD {
            return bad(format!("password: at least {MIN_PASSWORD} characters"));
        }
    }
    let language = req
        .language
        .as_deref()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .and_then(skipper_core::i18n::normalize_lang);
    let c = match client(&st).await {
        Ok(c) => c,
        Err(r) => return r,
    };
    let old = match list(&c).await {
        Ok(v) => v.into_iter().find(|u| u.name == name),
        Err(e) => return (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    };
    if let Some(custom) = &req.custom_role {
        match crate::roles::base_of(&c, custom).await {
            Ok(Some(base)) => req.role = base,
            Ok(None) => return bad(format!("no such role `{custom}`")),
            Err(e) => return (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
        }
    }
    if name == me && (!req.enabled || req.role < Role::Engineer) {
        return bad("you cannot disable yourself or take away your own engineer role");
    }
    let hash = match &req.password {
        Some(p) => match auth::hash_password(p) {
            Ok(h) => Some(h),
            Err(e) => return (StatusCode::INTERNAL_SERVER_ERROR, e).into_response(),
        },
        None => None,
    };
    let res = match (&old, &hash) {
        (None, None) => return bad("a new user needs a password"),
        (None, Some(h)) => {
            c.execute(
                "INSERT INTO app_user (name, full_name, password_hash, role, language, enabled, created_by, changed_by, custom_role)
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $7, $8)",
                &[&name, &req.full_name, h, &req.role.as_str(), &language, &req.enabled, &me, &req.custom_role],
            )
            .await
        }
        (Some(_), h) => {
            c.execute(
                "UPDATE app_user SET full_name = $2, role = $3, language = $4, enabled = $5,
                        changed_at = now(), changed_by = $6,
                        password_hash = coalesce($7, password_hash),
                        password_changed_at = CASE WHEN $7::text IS NULL THEN password_changed_at ELSE now() END,
                        custom_role = $8
                  WHERE name = $1",
                &[&name, &req.full_name, &req.role.as_str(), &language, &req.enabled, &me, h, &req.custom_role],
            )
            .await
        }
    };
    if let Err(e) = res {
        return (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response();
    }
    let new_info = json!({
        "full_name": req.full_name, "role": req.role, "custom_role": req.custom_role, "language": language,
        "enabled": req.enabled, "password_changed": hash.is_some(),
    });
    let old_info = old.as_ref().map(|o| {
        json!({ "full_name": o.full_name, "role": o.role, "custom_role": o.custom_role, "language": o.language, "enabled": o.enabled })
    });
    let mut ev = AuditEvent::new(
        Category::Security,
        if old.is_some() {
            "user_changed"
        } else {
            "user_created"
        },
        me.clone(),
    )
    .object(name.clone())
    .change(old_info, Some(new_info));
    if let Some(cm) = req.comment.filter(|c| !c.trim().is_empty()) {
        ev = ev.comment(cm);
    }
    st.audit.record(ev).await;
    reload(&st, &c).await;
    if hash.is_some() || !req.enabled {
        st.sessions.remove_user(&name, None).await;
    }
    info!(user = %name, by = %me, "user saved");
    Json(json!({ "ok": true })).into_response()
}

#[derive(Debug, Deserialize)]
struct DeleteReq {
    name: String,
    #[serde(default)]
    comment: Option<String>,
}

async fn delete(State(st): State<St>, headers: HeaderMap, Json(req): Json<DeleteReq>) -> Response {
    let me = match require(&st, &headers, Role::Engineer) {
        Ok(u) => u,
        Err(r) => return r,
    };
    if req.name == me {
        return bad("you cannot delete yourself");
    }
    let c = match client(&st).await {
        Ok(c) => c,
        Err(r) => return r,
    };
    let old = match list(&c).await {
        Ok(v) => v.into_iter().find(|u| u.name == req.name),
        Err(e) => return (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    };
    let Some(old) = old else {
        return (StatusCode::NOT_FOUND, "no such user").into_response();
    };
    if let Err(e) = c
        .execute("DELETE FROM app_user WHERE name = $1", &[&req.name])
        .await
    {
        return (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response();
    }
    let mut ev = AuditEvent::new(Category::Security, "user_deleted", me.clone())
        .object(req.name.clone())
        .change(
            Some(json!({ "full_name": old.full_name, "role": old.role, "enabled": old.enabled })),
            None,
        );
    if let Some(cm) = req.comment.filter(|c| !c.trim().is_empty()) {
        ev = ev.comment(cm);
    }
    st.audit.record(ev).await;
    reload(&st, &c).await;
    st.sessions.remove_user(&req.name, None).await;
    if let Err(e) = crate::rights::forget_user(&st, &req.name).await {
        warn!(user = %req.name, error = %e, "rights of the deleted user not removed");
    }
    Json(json!({ "ok": true })).into_response()
}

#[derive(Debug, Deserialize)]
struct PasswordReq {
    old: String,
    new: String,
}

async fn own_password(
    State(st): State<St>,
    headers: HeaderMap,
    Json(req): Json<PasswordReq>,
) -> Response {
    let me = match require(&st, &headers, Role::Viewer) {
        Ok(u) => u,
        Err(r) => return r,
    };
    if st.auth.file_users().iter().any(|(n, _)| *n == me) {
        return bad("emergency accounts are changed in the runtime configuration file");
    }
    if !st.auth.is_own(&me) {
        return bad("this is a Windows account; change the password in Windows");
    }
    if st.auth.verify(&me, &req.old).is_none() {
        st.audit
            .record(
                AuditEvent::new(Category::Security, "password_change", me.clone())
                    .object(me.clone())
                    .failed("wrong current password"),
            )
            .await;
        return (StatusCode::FORBIDDEN, "current password is wrong").into_response();
    }
    if req.new.chars().count() < MIN_PASSWORD {
        return bad(format!("password: at least {MIN_PASSWORD} characters"));
    }
    let hash = match auth::hash_password(&req.new) {
        Ok(h) => h,
        Err(e) => return (StatusCode::INTERNAL_SERVER_ERROR, e).into_response(),
    };
    let c = match client(&st).await {
        Ok(c) => c,
        Err(r) => return r,
    };
    match c
        .execute(
            "UPDATE app_user SET password_hash = $2, password_changed_at = now(), changed_at = now(), changed_by = $1
              WHERE name = $1",
            &[&me, &hash],
        )
        .await
    {
        Ok(1) => {}
        Ok(_) => return (StatusCode::NOT_FOUND, "no such user").into_response(),
        Err(e) => return (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
    st.audit
        .record(
            AuditEvent::new(Category::Security, "password_change", me.clone()).object(me.clone()),
        )
        .await;
    reload(&st, &c).await;
    let current = crate::session::token(&headers);
    st.sessions.remove_user(&me, current.as_deref()).await;
    Json(json!({ "ok": true })).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn user_names() {
        assert!(valid_name("auke"));
        assert!(valid_name("j.de-vries_2"));
        assert!(!valid_name(""));
        assert!(!valid_name("a:b"));
        assert!(!valid_name("met spatie"));
        assert!(!valid_name(&"x".repeat(65)));
    }
}
