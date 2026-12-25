//! Where the values of Skipper are published over MQTT: the screen and its settings. The
//! publishing itself is in [`crate::mqtt`], receiving in [`crate::mqtt_receive`].
//!
//! | Route                 | Role     | What                                                |
//! |-----------------------|----------|-----------------------------------------------------|
//! | `GET /mqtt`           | engineer | Screen: broker, topics, state per server            |
//! | `GET /api/mqtt`       | engineer | The settings; never the password                    |
//! | `PUT /api/mqtt`       | engineer | Change them; audited                                |
//! | `POST /api/mqtt/test` | engineer | Log in and see a message come back, before saving    |
//!
//! As long as nobody has saved anything, `[mqtt]` in the configuration file counts. The
//! installation writes the broker of its own there. What is saved here wins, for every server.
//! The settings are in the configuration database and are not copied to a new environment.
//! A simulation never reaches a broker.

use crate::api::{require, ApiState};
use crate::auth::Role;
use crate::secrets::{is_encrypted, Secrets};
use anyhow::{Context, Result};
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use serde_json::json;
use skipper_audit::{AuditEvent, Category};
use skipper_mqtt::config::AlarmScope;
use skipper_mqtt::MqttConfig;
use std::sync::{Arc, OnceLock};
use std::time::Duration;
use tokio::sync::watch;
use tokio_postgres::Client;

type St = Arc<ApiState>;

/// How often a server looks whether the settings have changed.
const LOOK: Duration = Duration::from_secs(5);

const MIGRATIONS: &[(i32, &str)] = &[(
    1,
    r#"
    CREATE TABLE mqtt_publish (
        only_row   boolean PRIMARY KEY DEFAULT true CHECK (only_row),
        settings   jsonb NOT NULL,
        password   text NOT NULL DEFAULT '',
        changed_at timestamptz NOT NULL DEFAULT now(),
        changed_by text NOT NULL
    );
    COMMENT ON TABLE mqtt_publish IS 'Broker that the values are published on. The password is encrypted with a key that is on the servers';
    "#,
)];

/// `[mqtt]` of the configuration file, with the password itself.
static FILE: OnceLock<Option<MqttConfig>> = OnceLock::new();

/// Once, at the start.
pub fn configure(cfg: &crate::config::Config) -> Result<()> {
    let mut file = cfg.mqtt.clone();
    if let Some(m) = &mut file {
        anyhow::ensure!(m.qos <= 1, "[mqtt] qos must be 0 or 1");
        if let Some(p) = &m.password {
            m.password = Some(crate::config::expand_env(p)?);
        }
    }
    let _ = FILE.set(file);
    Ok(())
}

fn file() -> Option<&'static MqttConfig> {
    FILE.get().and_then(Option::as_ref)
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Settings {
    enabled: bool,
    /// The broker of the installation: address and login come from `[mqtt]` in the file.
    installed: bool,
    host: String,
    /// 0: the usual one, 8883 with TLS and 1883 without.
    port: u16,
    tls: bool,
    /// Who signed the certificate of the broker (PEM). Empty: one that the system trusts.
    ca_pem: String,
    /// Empty: log in without a name and password.
    user: String,
    prefix: String,
    qos: u8,
    alarms: AlarmScope,
    /// Changes of one tag within this time become one message.
    flush_ms: u64,
}

impl Default for Settings {
    fn default() -> Self {
        let usual = MqttConfig::new("");
        Settings {
            enabled: false,
            installed: false,
            host: String::new(),
            port: 0,
            tls: usual.tls,
            ca_pem: String::new(),
            user: String::new(),
            prefix: usual.prefix,
            qos: usual.qos,
            alarms: usual.alarms,
            flush_ms: usual.flush_ms,
        }
    }
}

/// Where the password belongs, for [`crate::secrets`]: with another broker or user it cannot
/// be read, so nobody can have it sent to a broker of their own.
fn place(s: &Settings) -> String {
    format!("mqtt_publish:{}:{}", s.host, s.user)
}

impl Settings {
    /// What counts as long as nothing is saved.
    fn from_file(file: Option<&MqttConfig>) -> Settings {
        file.map_or_else(Settings::default, |f| Settings {
            enabled: f.enabled,
            installed: true,
            prefix: f.prefix.clone(),
            qos: f.qos,
            alarms: f.alarms,
            flush_ms: f.flush_ms,
            ..Settings::default()
        })
    }

    fn tidy(mut self) -> Settings {
        for s in [&mut self.host, &mut self.ca_pem, &mut self.user] {
            *s = s.trim().to_string();
        }
        self.prefix = self.prefix.trim().trim_matches('/').to_string();
        self
    }

    fn check(&self, file: Option<&MqttConfig>) -> Result<(), String> {
        if self.prefix.is_empty() || self.prefix.starts_with('$') {
            return Err("give the first part of the topics; it cannot start with $".into());
        }
        if self.prefix.contains(['+', '#', '\0']) || self.prefix.len() > 200 {
            return Err("the first part of the topics cannot contain + or #".into());
        }
        if self.qos > 1 {
            return Err("qos: 0 or 1".into());
        }
        if !(50..=60_000).contains(&self.flush_ms) {
            return Err("at most one message per tag: 50 to 60000 ms".into());
        }
        if self.installed {
            return match file {
                Some(_) => Ok(()),
                None => Err("this installation has no broker of its own".into()),
            };
        }
        if self.host.is_empty() && !self.enabled {
            return Ok(());
        }
        let host = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | ':');
        if self.host.is_empty() || !self.host.chars().all(host) {
            return Err("give the name or the address of the broker, without mqtt://".into());
        }
        // One colon is a port behind the name; an IPv6 address has more.
        if self.host.matches(':').count() == 1 {
            return Err("the port has a field of its own".into());
        }
        if self.tls && !self.ca_pem.is_empty() {
            skipper_mqtt::tls_config(self.ca_pem.as_bytes(), None).map_err(|e| e.0)?;
        }
        Ok(())
    }

    /// For the publisher, whether it is switched on or not.
    fn config(&self, password: &str, file: Option<&MqttConfig>) -> Result<MqttConfig, String> {
        let mut c = if self.installed {
            file.cloned().ok_or(NO_BROKER)?
        } else {
            MqttConfig {
                port: (self.port > 0).then_some(self.port),
                tls: self.tls,
                ca_pem: (!self.ca_pem.is_empty()).then(|| self.ca_pem.clone()),
                username: (!self.user.is_empty()).then(|| self.user.clone()),
                password: (!self.user.is_empty()).then(|| password.to_string()),
                ..MqttConfig::new(self.host.as_str())
            }
        };
        c.enabled = true;
        c.prefix = self.prefix.clone();
        c.qos = self.qos;
        c.alarms = self.alarms;
        c.flush_ms = self.flush_ms;
        Ok(c)
    }
}

const NO_BROKER: &str = "this server has no [mqtt] in its configuration file";

/// Where to publish; nothing when it is off, and in words why it cannot be done.
pub type Wanted = Result<Option<MqttConfig>, String>;

struct Saved {
    settings: Settings,
    /// As it is in the database.
    stored: String,
}

impl Saved {
    fn password(&self, secrets: &Secrets) -> Result<String, String> {
        if self.settings.installed || self.settings.user.is_empty() {
            return Ok(String::new());
        }
        let p = secrets.open(&place(&self.settings), &self.stored);
        p.map_err(|e| format!("password: {e}"))
    }
}

fn wanted(saved: Option<&Saved>, file: Option<&MqttConfig>, secrets: &Secrets) -> Wanted {
    match saved {
        None => Ok(file.filter(|f| f.enabled).cloned()),
        Some(s) if !s.settings.enabled => Ok(None),
        Some(s) => {
            let config = s.settings.config(&s.password(secrets)?, file)?;
            Ok(Some(config))
        }
    }
}

async fn connect(conn: &str) -> Result<Client> {
    let mut c = skipper_historian::connect(conn).await?;
    crate::trendlib::migrate(&mut c, "mqtt_publish", 7_202_655, MIGRATIONS).await?;
    Ok(c)
}

async fn read(c: &Client) -> Result<Option<Saved>> {
    let sql = "SELECT settings, password FROM mqtt_publish";
    let Some(r) = c.query_opt(sql, &[]).await? else {
        return Ok(None);
    };
    Ok(Some(Saved {
        settings: serde_json::from_value(r.get(0))?,
        stored: r.get(1),
    }))
}

/// What to publish on, also when it changes. Without a configuration database that is what
/// the file says.
pub async fn follow(conn: Option<String>, secrets: Secrets, simulation: bool) -> Follower {
    let Some(conn) = conn.filter(|_| !simulation) else {
        let fixed = if simulation { None } else { file() };
        return Follower(watch::channel(wanted(None, fixed, &secrets)).1);
    };
    let mut db = None;
    let first = match look(&conn, &mut db, &secrets).await {
        Ok(w) => w,
        // Not what the file says: it may have been switched off on the screen.
        Err(e) => Err(format!("the settings cannot be read: {e:#}")),
    };
    let (tx, rx) = watch::channel(first);
    tokio::spawn(async move {
        while !tx.is_closed() {
            tokio::time::sleep(LOOK).await;
            // Without the database everything stays as it was.
            if let Ok(w) = look(&conn, &mut db, &secrets).await {
                tx.send_if_modified(|old| {
                    let new = *old != w;
                    *old = w;
                    new
                });
            }
        }
    });
    Follower(rx)
}

async fn look(conn: &str, db: &mut Option<Client>, secrets: &Secrets) -> Result<Wanted> {
    let round = async {
        let c = match db.take().filter(|c| !c.is_closed()) {
            Some(c) => c,
            None => connect(conn).await?,
        };
        let saved = read(&c).await?;
        *db = Some(c);
        Ok(wanted(saved.as_ref(), file(), secrets))
    };
    let answer = tokio::time::timeout(LOOK, round).await;
    answer.context("the configuration database does not answer")?
}

pub struct Follower(watch::Receiver<Wanted>);

impl Follower {
    pub fn now(&self) -> Wanted {
        self.0.borrow().clone()
    }

    /// Waits for other settings; for ever when they cannot change.
    pub async fn changed(&mut self) {
        if self.0.changed().await.is_err() {
            std::future::pending::<()>().await;
        }
    }
}

async fn database(st: &ApiState) -> Result<Client> {
    let conn = st.config_conn.as_ref();
    connect(conn.context("no configuration database ([config_db]) configured")?).await
}

/// First part of the topics, for the engineering screen.
pub async fn prefix(st: &ApiState) -> String {
    let saved = async { read(&database(st).await?).await }.await;
    let saved = saved.ok().flatten().map(|s| s.settings);
    saved.unwrap_or_else(|| Settings::from_file(file())).prefix
}

pub fn routes() -> Router<St> {
    Router::new()
        .route("/mqtt", get(page))
        .route("/api/mqtt", get(show).put(save))
        .route("/api/mqtt/test", post(test))
}

async fn page(State(st): State<St>, headers: HeaderMap) -> Response {
    match require(&st, &headers, Role::Engineer) {
        Ok(_) => Html(include_str!("../web/mqtt.html")).into_response(),
        Err(r) => r,
    }
}

fn bad(e: impl Into<String>) -> Response {
    (StatusCode::BAD_REQUEST, e.into()).into_response()
}

fn no_database(e: impl std::fmt::Display) -> Response {
    (StatusCode::SERVICE_UNAVAILABLE, e.to_string()).into_response()
}

async fn show(State(st): State<St>, headers: HeaderMap) -> Response {
    if let Err(r) = require(&st, &headers, Role::Engineer) {
        return r;
    }
    let saved = match async { read(&database(&st).await?).await }.await {
        Ok(s) => s,
        Err(e) => return no_database(e),
    };
    let password = saved.as_ref().map(|s| s.password(&st.secrets));
    Json(json!({
        "saved": saved.is_some(),
        "has_password": saved.as_ref().is_some_and(|s| !s.stored.is_empty()),
        "password_readable": saved.as_ref().is_some_and(|s| !s.stored.is_empty() && !is_encrypted(&s.stored)),
        "password_error": password.and_then(Result::err),
        "settings": saved.map_or_else(|| Settings::from_file(file()), |s| s.settings),
        "installed": file().map(|f| json!({
            "host": f.host, "port": f.port(), "tls": f.tls, "user": f.username,
        })),
        "simulation": st.live.simulation,
    }))
    .into_response()
}

#[derive(Deserialize)]
struct Req {
    settings: Settings,
    /// Left out: the password that is stored.
    password: Option<String>,
}

impl Req {
    /// The settings and the password to use. The stored password is only for the broker and
    /// the user that it was given for.
    fn complete(
        self,
        old: Option<&Saved>,
        secrets: &Secrets,
    ) -> Result<(Settings, String), String> {
        let s = self.settings.tidy();
        s.check(file())?;
        if s.installed || s.user.is_empty() {
            return Ok((s, String::new()));
        }
        if let Some(p) = self.password.filter(|p| !p.is_empty()) {
            return Ok((s, p));
        }
        match old.filter(|o| place(&o.settings) == place(&s) && !o.stored.is_empty()) {
            Some(o) => {
                let p = secrets.open(&place(&s), &o.stored);
                Ok((s, p.map_err(|e| format!("password: {e}"))?))
            }
            None => Err("give the password for this broker and user".into()),
        }
    }
}

async fn save(State(st): State<St>, headers: HeaderMap, Json(req): Json<Req>) -> Response {
    let user = match require(&st, &headers, Role::Engineer) {
        Ok(u) => u,
        Err(r) => return r,
    };
    if st.live.simulation {
        let e = "a simulation environment never reaches a broker";
        return (StatusCode::CONFLICT, e).into_response();
    }
    let typed = req.password.as_ref().is_some_and(|p| !p.is_empty());
    let stored = async {
        let c = database(&st).await?;
        let old = read(&c).await?;
        let (new, password) = match req.complete(old.as_ref(), &st.secrets) {
            Ok(x) => x,
            Err(e) => return Ok(Err(e)),
        };
        let closed = st.secrets.close(&place(&new), &password)?;
        c.execute(
            "INSERT INTO mqtt_publish (settings, password, changed_by) VALUES ($1, $2, $3)
             ON CONFLICT (only_row) DO UPDATE
                SET settings = $1, password = $2, changed_by = $3, changed_at = now()",
            &[&json!(new), &closed, &user],
        )
        .await?;
        anyhow::Ok(Ok((old.map(|o| o.settings), new)))
    };
    let (old, new) = match stored.await {
        Ok(Ok(x)) => x,
        Ok(Err(e)) => return bad(e),
        Err(e) => return no_database(e),
    };
    let e = AuditEvent::new(Category::Engineering, "mqtt_publish_changed", user)
        .change(old.map(|o| json!(o)), Some(json!(new)))
        .details(json!({ "password_changed": typed }));
    st.audit.record(e).await;
    Json(json!({ "ok": true })).into_response()
}

/// The answer has a `code` that the screen has a text for.
async fn test(State(st): State<St>, headers: HeaderMap, Json(req): Json<Req>) -> Response {
    if let Err(r) = require(&st, &headers, Role::Engineer) {
        return r;
    }
    let failed = |code: &str, error: String| {
        Json(json!({ "ok": false, "code": code, "error": error })).into_response()
    };
    if st.live.simulation {
        return failed("simulation", String::new());
    }
    let old = match async { read(&database(&st).await?).await }.await {
        Ok(o) => o,
        Err(e) => return no_database(e),
    };
    let config = match req.complete(old.as_ref(), &st.secrets) {
        Ok((s, _)) if !s.installed && s.host.is_empty() => {
            return bad("give the name or the address of the broker, without mqtt://")
        }
        Ok((s, p)) => s.config(&p, file()),
        Err(e) => return bad(e),
    };
    match config {
        Ok(c) => match skipper_mqtt::trial::trial(&c).await {
            Ok(()) => Json(json!({ "ok": true })).into_response(),
            Err(e) => failed(e.code, e.text),
        },
        Err(e) => bad(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{body, headers};

    fn typed() -> Settings {
        Settings {
            enabled: true,
            host: "192.0.2.30".into(),
            user: "skipper".into(),
            ..Default::default()
        }
    }

    fn saved(settings: Settings, secrets: &Secrets) -> Saved {
        let stored = secrets.close(&place(&settings), "s3cret").expect("close");
        Saved { settings, stored }
    }

    #[test]
    fn what_is_saved_wins_from_the_file() {
        let secrets = Secrets::from_text(&"k".repeat(40)).expect("key");
        let mut f = MqttConfig::new("mqtt-1");
        f.username = Some("skipper".into());
        f.password = Some("from the file".into());
        let get = |s: Option<&Saved>, f: Option<&MqttConfig>| wanted(s, f, &secrets);

        assert_eq!(get(None, None), Ok(None));
        assert_eq!(get(None, Some(&f)), Ok(Some(f.clone())));
        let mut off = f.clone();
        off.enabled = false;
        assert_eq!(get(None, Some(&off)), Ok(None));

        // Another broker.
        let s = saved(typed(), &secrets);
        let c = get(Some(&s), Some(&f)).expect("readable").expect("on");
        assert_eq!((c.host.as_str(), c.port()), ("192.0.2.30", 8883));
        assert_eq!(c.password.as_deref(), Some("s3cret"));
        // The password is for that broker only.
        let mut moved = saved(typed(), &secrets);
        moved.settings.host = "192.0.2.66".into();
        assert!(get(Some(&moved), None).is_err());

        // The installed broker, with other topics.
        let mut own = Settings::from_file(Some(&f));
        own.prefix = "plant".into();
        let mut s = saved(own, &secrets);
        let c = get(Some(&s), Some(&f)).expect("readable").expect("on");
        assert_eq!((c.host.as_str(), c.prefix.as_str()), ("mqtt-1", "plant"));
        assert_eq!(c.password, f.password);
        assert!(get(Some(&s), None).is_err(), "no broker in the file");
        s.settings.enabled = false;
        assert_eq!(get(Some(&s), Some(&f)), Ok(None));
    }

    #[test]
    fn settings_that_cannot_work_are_refused() {
        let ok = |change: fn(&mut Settings)| {
            let mut s = typed();
            change(&mut s);
            s.tidy().check(None).is_ok()
        };
        assert!(ok(|_| ()));
        assert!(ok(|s| s.prefix = "/plant/north/".into()));
        assert!(ok(|s| s.host = "2001:db8::30".into()));
        assert!(!ok(|s| s.prefix = "plant/#".into()));
        assert!(!ok(|s| s.prefix = "$SYS".into()));
        assert!(!ok(|s| s.prefix = " ".into()));
        assert!(!ok(|s| s.host = String::new()));
        assert!(!ok(|s| s.host = "mqtt://192.0.2.30".into()));
        assert!(!ok(|s| s.host = "192.0.2.30:8883".into()));
        assert!(!ok(|s| s.ca_pem = "no certificate".into()));
        assert!(!ok(|s| s.qos = 2));
        assert!(!ok(|s| s.flush_ms = 0));
        assert!(!ok(|s| s.installed = true));
    }

    /// Needs SKIPPER_TEST_PG; skipped otherwise.
    #[tokio::test]
    async fn an_engineer_changes_it_and_the_servers_follow() {
        let Ok(conn) = std::env::var("SKIPPER_TEST_PG") else {
            eprintln!("SKIPPER_TEST_PG not set, skipping");
            return;
        };
        let admin = skipper_historian::connect(&conn).await.expect("connect");
        let fresh = "DROP SCHEMA IF EXISTS t_mqttpub CASCADE; CREATE SCHEMA t_mqttpub";
        admin.batch_execute(fresh).await.expect("schema");
        let conn = format!("{conn} options='-c search_path=t_mqttpub'");
        let mut st = crate::test_support::state(conn.clone());
        let key = || Secrets::from_text(&"k".repeat(40)).expect("key");
        let s = Arc::get_mut(&mut st).expect("one owner");
        s.config_conn = Some(conn.clone());
        s.secrets = key();
        let mut follower = follow(Some(conn.clone()), key(), false).await;
        assert_eq!(follower.now(), Ok(None));
        let put = |who, settings, password: Option<&str>| {
            let password = password.map(str::to_string);
            let req = Json(Req { settings, password });
            save(State(st.clone()), headers(who), req)
        };
        let status = |r: Response| r.status();

        assert_eq!(
            status(put("viewer", typed(), Some("s3cret")).await),
            StatusCode::FORBIDDEN
        );
        assert_eq!(
            status(put("engineer", typed(), None).await),
            StatusCode::BAD_REQUEST,
            "no password yet"
        );
        body(put("engineer", typed(), Some("s3cret")).await).await;
        follower.changed().await;
        let c = follower.now().expect("readable").expect("on");
        assert_eq!(c.password.as_deref(), Some("s3cret"));

        // The password stays with a change of something else, not with another broker.
        let mut other = typed();
        other.prefix = "plant".into();
        body(put("engineer", other.clone(), None).await).await;
        assert_eq!(prefix(&st).await, "plant");
        other.host = "192.0.2.66".into();
        assert_eq!(
            status(put("engineer", other, None).await),
            StatusCode::BAD_REQUEST
        );

        let r = body(show(State(st.clone()), headers("engineer")).await).await;
        assert_eq!(r["settings"]["host"], "192.0.2.30");
        assert_eq!(r["has_password"], true);
        assert_eq!(r["password_readable"], false);
        assert!(!r.to_string().contains("s3cret"));

        // A simulation reaches no broker, whatever is saved.
        let sim = follow(Some(conn), key(), true).await;
        assert_eq!(sim.now(), Ok(None));
    }
}
