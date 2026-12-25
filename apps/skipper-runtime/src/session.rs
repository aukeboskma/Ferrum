//! Logging in with a session, and logging out.
//!
//! The screens log in on `/login`: the runtime checks the password and sets a
//! session cookie (`HttpOnly`, `SameSite=Strict`, and `Secure` with HTTPS).
//! Logging out ends the session on the server, so the cookie is worthless
//! afterwards. HTTP Basic auth keeps working for scripts and tools.
//!
//! | Route              | What                                              |
//! |--------------------|---------------------------------------------------|
//! | `GET /login`       | Login screen                                      |
//! | `GET /login-flow.js` | Moving background of the login screen           |
//! | `POST /api/login`  | `{user, password}` -> session cookie; audited     |
//! | `POST /api/logout` | End the session; audited                          |
//! | `GET /session.js`  | Log-out button and "back to login" for every screen |
//!
//! Sessions live in memory and, with a configuration database, also in the
//! table `app_session` (only a SHA-256 of the token is stored). A node that
//! takes over (redundancy), another screen server or a restarted one finds the session
//! there, so operators stay logged in. A session ends after `session_idle_minutes` without use
//! (default 12 hours) and at the latest after `session_max_hours` (default 7 days).
//! The user's current role is looked up on every request, so a changed role or
//! a disabled account counts at once; a password change or a disabled account
//! also ends the user's other sessions.
//!
//! After [`MAX_FAILURES`] wrong passwords for one user name within
//! [`FAILURE_WINDOW`], logging in as that user is refused for [`LOCKOUT`].

use crate::api::ApiState;
use crate::auth::Role;
use argon2::password_hash::rand_core::{OsRng, RngCore};
use axum::body::Body;
use axum::extract::{Request, State};
use axum::http::{header, HeaderMap, HeaderValue, Method, StatusCode};
use axum::middleware::Next;
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use base64::Engine;
use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::json;
use sha2::{Digest, Sha256};
use skipper_audit::{AuditEvent, Category};
use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use tokio_postgres::Client;
use tracing::{info, warn};

type St = Arc<ApiState>;

const COOKIE: &str = "skipper_session";
/// Cookie name of this runtime, when it is not the first environment.
static ENV_COOKIE: OnceLock<String> = OnceLock::new();
pub const MAX_FAILURES: u32 = 5;
pub const FAILURE_WINDOW: Duration = Duration::from_secs(600);
pub const LOCKOUT: Duration = Duration::from_secs(300);
/// `last_seen` in the database is updated at most this often per session.
const DB_TOUCH: Duration = Duration::from_secs(60);
/// A session that this server has not seen for this long is looked up again first: it may
/// have been used, or ended, on another server in the meantime.
const DB_RECHECK: Duration = Duration::from_secs(300);

const MIGRATIONS: &[(i32, &str)] = &[(
    1,
    r#"
    CREATE TABLE app_session (
        token_hash text PRIMARY KEY,
        user_name  text NOT NULL,
        station    text,
        created_at timestamptz NOT NULL DEFAULT now(),
        last_seen  timestamptz NOT NULL DEFAULT now()
    );
    CREATE INDEX app_session_user ON app_session (user_name);
    COMMENT ON TABLE app_session IS 'Login sessions of the Skipper screens (SHA-256 of the token only)';
    "#,
)];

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
            "SELECT coalesce(max(version), 0) FROM skipper_schema WHERE component = 'sessions'",
            &[],
        )
        .await?
        .get(0);
    for (version, sql) in MIGRATIONS.iter().filter(|(v, _)| *v > current) {
        info!(version, "applying sessions migration");
        tx.batch_execute(sql).await?;
        tx.execute(
            "INSERT INTO skipper_schema (component, version) VALUES ('sessions', $1)",
            &[version],
        )
        .await?;
    }
    tx.commit().await
}

#[derive(Debug, Clone)]
struct Sess {
    user: String,
    created: DateTime<Utc>,
    last_seen: DateTime<Utc>,
    db_touched: Instant,
    /// Is in the database, so when it is not there any more it was ended.
    stored: bool,
}

pub struct Sessions {
    map: Mutex<HashMap<String, Sess>>,
    failures: Mutex<HashMap<String, (u32, Instant)>>,
    idle: chrono::Duration,
    max: chrono::Duration,
    conn: Option<String>,
    /// `Secure` on the cookie (HTTPS).
    secure: bool,
}

impl Sessions {
    pub fn new(idle: Duration, max: Duration, conn: Option<String>, secure: bool) -> Sessions {
        Sessions {
            map: Mutex::new(HashMap::new()),
            failures: Mutex::new(HashMap::new()),
            idle: chrono::Duration::from_std(idle).unwrap_or(chrono::Duration::hours(12)),
            max: chrono::Duration::from_std(max).unwrap_or(chrono::Duration::days(7)),
            conn,
            secure,
        }
    }

    fn valid(&self, s: &Sess, now: DateTime<Utc>) -> bool {
        now - s.last_seen <= self.idle && now - s.created <= self.max
    }

    /// The user of a session token (memory only; see [`layer`] for the database).
    pub fn user(&self, token: &str) -> Option<String> {
        let key = hash(token);
        let now = Utc::now();
        let mut m = self.map.lock().ok()?;
        let s = m.get_mut(&key)?;
        if !self.valid(s, now) {
            m.remove(&key);
            return None;
        }
        s.last_seen = now;
        Some(s.user.clone())
    }

    /// In memory, and sure enough to use without asking the database.
    fn known(&self, token: &str) -> bool {
        let now = Utc::now();
        let sure = |s: &Sess| !s.stored || s.db_touched.elapsed() < DB_RECHECK;
        self.map.lock().is_ok_and(|m| {
            m.get(&hash(token))
                .is_some_and(|s| self.valid(s, now) && sure(s))
        })
    }

    /// The database does not have it any more: ended on another server.
    fn ended(&self, key: &str) {
        if let Ok(mut m) = self.map.lock() {
            if m.get(key).is_some_and(|s| s.stored) {
                m.remove(key);
            }
        }
    }

    async fn db(&self) -> Option<Client> {
        let conn = self.conn.as_ref()?;
        match skipper_historian::connect(conn).await {
            Ok(mut c) => match migrate(&mut c).await {
                Ok(()) => Some(c),
                Err(e) => {
                    warn!(error = %e, "sessions migration failed");
                    None
                }
            },
            Err(e) => {
                warn!(error = %e, "sessions: configuration database unavailable");
                None
            }
        }
    }

    /// Bring a session that this node does not know yet (made on the other node,
    /// or before a restart) into memory.
    async fn load(&self, token: &str) {
        let Some(c) = self.db().await else { return };
        let key = hash(token);
        let row = c
            .query_opt(
                "SELECT user_name, created_at, last_seen FROM app_session WHERE token_hash = $1",
                &[&key],
            )
            .await;
        if let Ok(None) = row {
            self.ended(&key);
        }
        if let Ok(Some(r)) = row {
            let s = Sess {
                user: r.get(0),
                created: r.get(1),
                last_seen: r.get(2),
                db_touched: Instant::now(),
                stored: true,
            };
            if self.valid(&s, Utc::now()) {
                if let Ok(mut m) = self.map.lock() {
                    m.insert(key, s);
                }
            }
        }
    }

    /// Write `last_seen` to the database now and then, so the session stays valid on the other node.
    fn touch_later(self: &Arc<Self>, token: &str) {
        let key = hash(token);
        let due = self.map.lock().ok().and_then(|mut m| {
            let s = m.get_mut(&key)?;
            if s.db_touched.elapsed() < DB_TOUCH {
                return None;
            }
            s.db_touched = Instant::now();
            Some(s.last_seen)
        });
        let (Some(seen), true) = (due, self.conn.is_some()) else {
            return;
        };
        let me = self.clone();
        tokio::spawn(async move {
            if let Some(c) = me.db().await {
                let found = c
                    .execute(
                        "UPDATE app_session SET last_seen = $2 WHERE token_hash = $1",
                        &[&key, &seen],
                    )
                    .await;
                if let Ok(0) = found {
                    me.ended(&key);
                }
            }
        });
    }

    pub(crate) async fn create(&self, user: &str, station: Option<String>) -> String {
        let mut raw = [0u8; 32];
        OsRng.fill_bytes(&mut raw);
        let token = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(raw);
        let now = Utc::now();
        if let Ok(mut m) = self.map.lock() {
            m.retain(|_, s| self.valid(s, now));
            m.insert(
                hash(&token),
                Sess {
                    user: user.to_string(),
                    created: now,
                    last_seen: now,
                    db_touched: Instant::now(),
                    stored: false,
                },
            );
        }
        if let Some(c) = self.db().await {
            let _ = c
                .execute(
                    "DELETE FROM app_session WHERE last_seen < now() - make_interval(mins => $1)
                        OR created_at < now() - make_interval(mins => $2)",
                    &[
                        &(self.idle.num_minutes() as i32),
                        &(self.max.num_minutes() as i32),
                    ],
                )
                .await;
            let stored = c
                .execute(
                    "INSERT INTO app_session (token_hash, user_name, station, created_at, last_seen)
                     VALUES ($1, $2, $3, $4, $4)",
                    &[&hash(&token), &user, &station, &now],
                )
                .await;
            match stored {
                Ok(_) => {
                    if let Ok(mut m) = self.map.lock() {
                        if let Some(s) = m.get_mut(&hash(&token)) {
                            s.stored = true;
                        }
                    }
                }
                Err(e) => warn!(error = %e, "session not stored in the configuration database"),
            }
        }
        token
    }

    async fn remove(&self, token: &str) {
        let key = hash(token);
        if let Ok(mut m) = self.map.lock() {
            m.remove(&key);
        }
        if let Some(c) = self.db().await {
            let _ = c
                .execute("DELETE FROM app_session WHERE token_hash = $1", &[&key])
                .await;
        }
    }

    /// End all sessions of a user, except the one with token `keep`.
    pub async fn remove_user(&self, user: &str, keep: Option<&str>) {
        let keep = keep.map(hash);
        if let Ok(mut m) = self.map.lock() {
            m.retain(|k, s| s.user != user || Some(k) == keep.as_ref());
        }
        if let Some(c) = self.db().await {
            let _ = c
                .execute(
                    "DELETE FROM app_session WHERE user_name = $1 AND token_hash IS DISTINCT FROM $2",
                    &[&user, &keep],
                )
                .await;
        }
    }

    /// `Some(wait)` while logging in as `user` is blocked.
    pub(crate) fn locked(&self, user: &str) -> Option<Duration> {
        let f = self.failures.lock().ok()?;
        let (n, since) = f.get(user)?;
        if *n >= MAX_FAILURES && since.elapsed() < LOCKOUT {
            Some(LOCKOUT - since.elapsed())
        } else {
            None
        }
    }

    pub(crate) fn failed(&self, user: &str) {
        if let Ok(mut f) = self.failures.lock() {
            let e = f.entry(user.to_string()).or_insert((0, Instant::now()));
            if e.1.elapsed() > FAILURE_WINDOW || (e.0 >= MAX_FAILURES && e.1.elapsed() >= LOCKOUT) {
                *e = (0, Instant::now());
            }
            e.0 += 1;
            if e.0 >= MAX_FAILURES {
                // The lockout runs from the last failure.
                e.1 = Instant::now();
            }
        }
    }

    pub(crate) fn succeeded(&self, user: &str) {
        if let Ok(mut f) = self.failures.lock() {
            f.remove(user);
        }
    }

    fn cookie(&self, token: &str) -> String {
        let secure = if self.secure { "; Secure" } else { "" };
        format!(
            "{}={token}; Path=/; HttpOnly; SameSite=Strict; Max-Age={}{secure}",
            cookie_name(),
            self.max.num_seconds()
        )
    }

    fn clear_cookie(&self) -> String {
        let secure = if self.secure { "; Secure" } else { "" };
        format!(
            "{}=; Path=/; HttpOnly; SameSite=Strict; Max-Age=0{secure}",
            cookie_name()
        )
    }
}

/// Keep the logins of environments on one server apart. Browsers send a cookie to every
/// port of a host, so each environment needs its own name. Call once, before serving.
pub fn set_environment(id: Option<&str>) {
    if let Some(id) = id {
        let _ = ENV_COOKIE.set(format!("{COOKIE}_{id}"));
    }
}

fn cookie_name() -> &'static str {
    ENV_COOKIE.get().map_or(COOKIE, String::as_str)
}

fn hash(token: &str) -> String {
    Sha256::digest(token.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// The session token from the `Cookie` header, if any.
pub fn token(headers: &HeaderMap) -> Option<String> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .filter_map(|kv| kv.trim().split_once('='))
        .find(|(k, _)| *k == cookie_name())
        .map(|(_, v)| v.to_string())
        .filter(|v| !v.is_empty())
}

/// Runs before every request: load a session this node does not know yet, and
/// send a browser that is not logged in to the login screen instead of a bare 401.
pub async fn layer(State(st): State<St>, req: Request, next: Next) -> Response {
    if let Some(t) = token(req.headers()) {
        if !st.sessions.known(&t) {
            st.sessions.load(&t).await;
        }
        st.sessions.touch_later(&t);
    }
    if let Some(c) = &st.closed {
        if let Some(refusal) = c.refuse(&st, req.method(), req.uri(), req.headers()).await {
            return refusal;
        }
    }
    let wants_page = req.method() == Method::GET && wants_html(req.headers());
    let next_path = req
        .uri()
        .path_and_query()
        .map_or("/".to_string(), |p| p.as_str().to_string());
    let res = next.run(req).await;
    if res.status() == StatusCode::UNAUTHORIZED && wants_page {
        let target = format!("/login?next={}", url_encode(&next_path));
        return Response::builder()
            .status(StatusCode::SEE_OTHER)
            .header(header::LOCATION, target)
            .body(Body::empty())
            .unwrap_or_default();
    }
    res
}

/// A browser that opens a page, not a script of one.
pub(crate) fn wants_html(headers: &HeaderMap) -> bool {
    headers
        .get(header::ACCEPT)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|a| a.contains("text/html"))
}

fn url_encode(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' | b'/' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

pub fn routes() -> Router<St> {
    Router::new()
        .route("/login", get(page))
        .route(
            "/login-flow.js",
            get(|| script(include_str!("../web/login-flow.js"))),
        )
        .route(
            "/session.js",
            get(|| script(include_str!("../web/session.js"))),
        )
        .route(
            "/workspaces.js",
            get(|| script(include_str!("../web/workspaces.js"))),
        )
        .route("/api/login", post(login))
        .route("/api/logout", post(logout))
}

async fn page() -> Response {
    Html(include_str!("../web/login.html")).into_response()
}

async fn script(source: &'static str) -> Response {
    (
        [
            (header::CONTENT_TYPE, "text/javascript; charset=utf-8"),
            (header::CACHE_CONTROL, "no-cache"),
        ],
        source,
    )
        .into_response()
}

#[derive(Deserialize)]
struct LoginReq {
    user: String,
    password: String,
}

fn station(headers: &HeaderMap) -> Option<String> {
    headers
        .get("x-forwarded-for")
        .or_else(|| headers.get(header::USER_AGENT))
        .and_then(|v| v.to_str().ok())
        .map(|s| s.chars().take(200).collect())
}

async fn login(State(st): State<St>, headers: HeaderMap, Json(req): Json<LoginReq>) -> Response {
    let typed = req.user.trim().to_string();
    let user = crate::directory::count_as(&st, &typed);
    let client = station(&headers);
    if let Some(wait) = st.sessions.locked(&user) {
        st.audit
            .record(
                AuditEvent::new(Category::Security, "login", user.clone())
                    .details(json!({ "client": client }))
                    .failed("locked after too many wrong passwords"),
            )
            .await;
        return (
            StatusCode::TOO_MANY_REQUESTS,
            Json(json!({ "error": "locked", "seconds": wait.as_secs() + 1 })),
        )
            .into_response();
    }
    let checked = crate::directory::verify(&st, &typed, &req.password).await;
    let (name, role) = match checked {
        Ok(x) => x,
        Err(why) => {
            use crate::directory::Fail;
            if why == Fail::Wrong {
                st.sessions.failed(&user);
            }
            st.audit
                .record(
                    AuditEvent::new(Category::Security, "login", user.clone())
                        .details(json!({ "client": client }))
                        .failed(&why),
                )
                .await;
            let status = match why {
                Fail::Unavailable(_) => StatusCode::SERVICE_UNAVAILABLE,
                _ => StatusCode::UNAUTHORIZED,
            };
            return (status, Json(json!({ "error": why.code() }))).into_response();
        }
    };
    st.sessions.succeeded(&user);
    let user = name;
    if st.closed.is_some() && role < Role::Engineer {
        st.audit
            .record(
                AuditEvent::new(Category::Security, "login", user)
                    .details(json!({ "client": client, "maintenance": true }))
                    .failed("this server is for engineers only"),
            )
            .await;
        return (StatusCode::FORBIDDEN, Json(json!({ "error": "engineer" }))).into_response();
    }
    let token = st.sessions.create(&user, station(&headers)).await;
    if let Some(c) = &st.closed {
        c.permit(&token);
    }
    st.audit
        .record(
            AuditEvent::new(Category::Security, "login", user.clone())
                .details(json!({ "role": role, "maintenance": st.closed.is_some() })),
        )
        .await;
    let mut res = Json(json!({ "ok": true, "user": user, "role": role })).into_response();
    if let Ok(v) = HeaderValue::from_str(&st.sessions.cookie(&token)) {
        res.headers_mut().insert(header::SET_COOKIE, v);
    }
    res
}

async fn logout(State(st): State<St>, headers: HeaderMap) -> Response {
    if let Some(t) = token(&headers) {
        if let Some(user) = st.sessions.user(&t) {
            st.audit
                .record(AuditEvent::new(Category::Security, "logout", user))
                .await;
        }
        st.sessions.remove(&t).await;
    }
    let mut res = Json(json!({ "ok": true })).into_response();
    if let Ok(v) = HeaderValue::from_str(&st.sessions.clear_cookie()) {
        res.headers_mut().insert(header::SET_COOKIE, v);
    }
    res
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_cookie() {
        let mut h = HeaderMap::new();
        h.insert(
            header::COOKIE,
            HeaderValue::from_static("lang=nl; skipper_session=abc123; other=1"),
        );
        assert_eq!(token(&h).as_deref(), Some("abc123"));
        let mut h = HeaderMap::new();
        h.insert(header::COOKIE, HeaderValue::from_static("skipper_session="));
        assert_eq!(token(&h), None);
    }

    #[tokio::test]
    async fn session_lifecycle_and_lockout() {
        let s = Arc::new(Sessions::new(
            Duration::from_secs(3600),
            Duration::from_secs(7200),
            None,
            true,
        ));
        let t = s.create("auke", None).await;
        assert_eq!(s.user(&t).as_deref(), Some("auke"));
        assert!(s.cookie(&t).contains("HttpOnly"));
        assert!(s.cookie(&t).contains("Secure"));
        let t2 = s.create("auke", None).await;
        s.remove_user("auke", Some(&t2)).await;
        assert_eq!(s.user(&t), None, "other sessions ended");
        assert_eq!(s.user(&t2).as_deref(), Some("auke"), "own session kept");
        s.remove(&t2).await;
        assert_eq!(s.user(&t2), None);

        for _ in 0..MAX_FAILURES {
            assert!(s.locked("jan").is_none());
            s.failed("jan");
        }
        assert!(s.locked("jan").is_some());
        assert!(s.locked("piet").is_none());
    }

    /// Two screen servers share the sessions: one that was away for a while asks again.
    #[tokio::test]
    async fn asks_again_after_a_while() {
        let hour = Duration::from_secs(3600);
        let s = Sessions::new(hour, hour, None, true);
        let t = s.create("auke", None).await;
        let set = |stored, ago: Duration| {
            let mut m = s.map.lock().expect("map");
            let x = m.get_mut(&hash(&t)).expect("session");
            x.stored = stored;
            x.db_touched = Instant::now().checked_sub(ago).expect("time");
        };
        assert!(s.known(&t));
        set(true, DB_RECHECK);
        assert!(!s.known(&t), "may have ended on the other server");
        set(false, DB_RECHECK);
        assert!(s.known(&t), "never was in the database");
        s.ended(&hash(&t));
        assert!(s.user(&t).is_some(), "so it cannot be gone from there");
        set(true, DB_RECHECK);
        s.ended(&hash(&t));
        assert!(s.user(&t).is_none());
    }

    #[test]
    fn idle_sessions_expire() {
        let s = Sessions::new(
            Duration::from_secs(60),
            Duration::from_secs(3600),
            None,
            false,
        );
        let old = Utc::now() - chrono::Duration::seconds(120);
        let sess = Sess {
            user: "x".into(),
            created: old,
            last_seen: old,
            db_touched: Instant::now(),
            stored: false,
        };
        assert!(!s.valid(&sess, Utc::now()));
        assert_eq!(url_encode("/trend?tag=TT 1"), "/trend%3Ftag%3DTT%201");
    }
}
