//! Environments: fully separate Skipper installations on one server, like a Galaxy in
//! AVEVA System Platform. For example production, a test with a PLC, and a simulation.
//!
//! Every environment is its own runtime process with its own port and its own databases
//! (configuration, history, audit), so environments share no templates, objects,
//! displays, IO, history, users or deployments, and a problem in one does not reach
//! another. The runtime that systemd starts is the first environment. It also manages
//! the others: it makes their databases, starts them and restarts them after a crash.
//!
//! An environment of kind `simulation` never reaches a PLC: its drivers are redirected to
//! simulated PLCs ([`crate::simplc`]). The kind is fixed when the environment is made and
//! stored in its own configuration file; no screen can turn a simulation into something
//! else, or the other way round.
//!
//! Files, below `[environments] dir` (default `/var/lib/skipper/environments`):
//!
//! * `main.json`: name and kind of the first environment, as set on the screen;
//! * `<id>/environment.json`: name, kind, port and whether it must run;
//! * `<id>/runtime.toml`: configuration of its runtime, written from `environment.json`
//!   and the configuration of the first environment at every start.
//!
//! | Route                           | Role     | What                                    |
//! |---------------------------------|----------|-----------------------------------------|
//! | `GET /environments`             | viewer   | Choose an environment, or manage them   |
//! | `GET /environment.js`           | -        | Name of the environment on every screen |
//! | `GET /api/environment`          | -        | Name and kind of this environment       |
//! | `GET /api/environments`         | viewer   | All environments with their state       |
//! | `GET /api/environments/rights`  | engineer | Database servers where a right lacks    |
//! | `POST /api/environments/create` | engineer | Make one, empty or as a copy; audited   |
//! | `POST /api/environments/update` | engineer | Change name (and kind); audited         |
//! | `POST /api/environments/start`  | engineer | Start; audited                          |
//! | `POST /api/environments/stop`   | engineer | Stop; audited                           |
//! | `POST /api/environments/remove` | engineer | Take off the list, keep data; audited   |

mod databases;

use crate::api::{require, ApiState};
use crate::auth::Role;
use crate::config::Config;
use anyhow::{bail, Context, Result};
use axum::extract::State;
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use serde_json::json;
use skipper_audit::{AuditEvent, Category};
use std::collections::{BTreeMap, VecDeque};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, RwLock};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::sync::{oneshot, Mutex};
use tracing::{error, info, warn};

type St = Arc<ApiState>;

/// Set for the runtimes this process starts; they stop when their standard input closes.
const SUPERVISED: &str = "SKIPPER_SUPERVISED";
/// Id of the first environment (the runtime that manages the others).
const MAIN: &str = "main";
/// How long an environment gets to stop by itself.
const STOP_TIMEOUT: Duration = Duration::from_secs(20);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EnvKind {
    Production,
    /// Real PLCs, but not the running plant: a test PLC, a department under construction.
    Test,
    /// No PLCs at all, see [`crate::simplc`].
    Simulation,
}

/// `[environment]`: which environment this runtime is.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EnvironmentConfig {
    /// Set for environments made on the screen; empty for the first one.
    pub id: Option<String>,
    pub name: Option<String>,
    pub kind: Option<EnvKind>,
    /// Port of the runtime that manages the environments.
    pub manager_port: Option<u16>,
}

/// `[environments]`: managing other environments from this runtime.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EnvironmentsConfig {
    #[serde(default = "yes")]
    pub enabled: bool,
    #[serde(default = "default_dir")]
    pub dir: PathBuf,
    /// First port for new environments; default the one after `[api] bind`.
    pub first_port: Option<u16>,
    /// Address -> name of the database servers, to say on which one something must be done.
    #[serde(default)]
    pub servers: BTreeMap<String, String>,
}

fn yes() -> bool {
    true
}

fn default_dir() -> PathBuf {
    "/var/lib/skipper/environments".into()
}

impl Default for EnvironmentsConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            dir: default_dir(),
            first_port: None,
            servers: BTreeMap::new(),
        }
    }
}

/// `environment.json` of one environment.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Meta {
    id: String,
    name: String,
    kind: EnvKind,
    port: u16,
    /// Must run (also after a restart of the server).
    enabled: bool,
    created_by: String,
    created_at: chrono::DateTime<chrono::Utc>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct MainMeta {
    name: Option<String>,
    kind: Option<EnvKind>,
}

/// What the manager takes over from its own configuration for the others.
struct Basis {
    historian: String,
    audit: Option<String>,
    config: String,
    bind: SocketAddr,
    /// `[api]` (without port), `[i18n]` and `[scripts]` for the others.
    shared: toml::Table,
}

impl Basis {
    fn new(cfg: &Config) -> Option<Basis> {
        let (api, db) = (cfg.api.as_ref()?, cfg.config_db.as_ref()?);
        let mut a = toml::Table::new();
        a.insert("tls".into(), api.tls.into());
        a.insert("discovery".into(), api.discovery.into());
        let path = |p: &Path| toml::Value::from(p.to_string_lossy().into_owned());
        if let (Some(c), Some(k)) = (&api.tls_cert, &api.tls_key) {
            a.insert("tls_cert".into(), path(c));
            a.insert("tls_key".into(), path(k));
        }
        a.insert("tls_dir".into(), path(&api.tls_dir));
        a.insert("tls_names".into(), api.tls_names.clone().into());
        for (k, v) in [
            ("session_idle_minutes", api.session_idle_minutes),
            ("session_max_hours", api.session_max_hours),
        ] {
            a.insert(k.into(), i64::try_from(v).ok()?.into());
        }
        // The emergency accounts work everywhere; the other accounts are per environment.
        let users: Vec<toml::Value> = api
            .users
            .iter()
            .map(|u| {
                let mut t = toml::Table::new();
                t.insert("name".into(), u.name.clone().into());
                t.insert("password_hash".into(), u.password_hash.clone().into());
                t.insert("role".into(), u.role.as_str().into());
                if let Some(l) = &u.language {
                    t.insert("language".into(), l.clone().into());
                }
                t.into()
            })
            .collect();
        a.insert("user".into(), users.into());
        let mut i18n = toml::Table::new();
        if let Some(l) = &cfg.i18n.default_language {
            i18n.insert("default_language".into(), l.clone().into());
        }
        if let Some(d) = &cfg.i18n.dir {
            i18n.insert("dir".into(), path(d));
        }
        let mut scripts = toml::Table::new();
        scripts.insert("python".into(), cfg.scripts.python.clone().into());
        scripts.insert("enabled".into(), cfg.scripts.enabled.into());
        let mut shared = toml::Table::new();
        shared.insert("api".into(), a.into());
        shared.insert("i18n".into(), i18n.into());
        shared.insert("scripts".into(), scripts.into());
        if let Some(f) = &cfg.secrets.key_file {
            let secrets = toml::Table::from_iter([("key_file".to_string(), path(f))]);
            shared.insert("secrets".into(), secrets.into());
        }
        Some(Basis {
            historian: cfg.historian.conn.clone(),
            audit: cfg.audit.as_ref().map(|a| a.conn.clone()),
            config: db.conn.clone(),
            bind: api.bind.parse().ok()?,
            shared,
        })
    }

    /// The configuration file of environment `m`, whose directory is `dir`.
    fn runtime_toml(&self, m: &Meta, dir: &Path) -> Result<String> {
        let conn = |c: &str| -> Result<toml::Value> {
            let mut t = toml::Table::new();
            t.insert("conn".into(), databases::for_env(c, &m.id)?.into());
            Ok(t.into())
        };
        let mut t = self.shared.clone();
        t.insert("historian".into(), conn(&self.historian)?);
        if let Some(a) = &self.audit {
            t.insert("audit".into(), conn(a)?);
        }
        let mut db = conn(&self.config)?;
        if let Some(d) = db.as_table_mut() {
            d.insert("node".into(), m.id.clone().into());
            // A deployment shows up quickly; it is this server's own database.
            d.insert("poll_secs".into(), 3.into());
        }
        t.insert("config_db".into(), db);
        if let Some(a) = t.get_mut("api").and_then(|a| a.as_table_mut()) {
            let bind = SocketAddr::new(self.bind.ip(), m.port);
            a.insert("bind".into(), bind.to_string().into());
        }
        let mut storage = toml::Table::new();
        let spool = dir.join("spool").to_string_lossy().into_owned();
        storage.insert("spool_dir".into(), spool.into());
        t.insert("storage".into(), storage.into());
        let mut e = toml::Table::new();
        e.insert("id".into(), m.id.clone().into());
        e.insert("name".into(), m.name.clone().into());
        e.insert("kind".into(), toml::Value::try_from(m.kind)?);
        e.insert("manager_port".into(), i64::from(self.bind.port()).into());
        t.insert("environment".into(), e.into());
        Ok(format!(
            "# Written by Skipper at every start of this environment; changes here are lost.\n{}",
            toml::to_string(&t)?
        ))
    }
}

struct Child {
    /// Why it stopped the last time, when it was not asked to.
    error: Arc<RwLock<Option<String>>>,
    stop: oneshot::Sender<()>,
    task: tokio::task::JoinHandle<()>,
}

struct Manager {
    dir: PathBuf,
    first_port: u16,
    basis: Basis,
    exe: PathBuf,
    servers: BTreeMap<String, String>,
    /// This is a screen server: it has no reserve and must not read PLCs, so it only makes
    /// simulations.
    only_simulation: bool,
    /// Also serialises changes.
    children: Mutex<BTreeMap<String, Child>>,
}

/// This environment, and the manager of the others when this is the first one.
pub struct Environments {
    own: EnvironmentConfig,
    main: RwLock<MainMeta>,
    fallback_name: String,
    port: u16,
    tls: bool,
    /// One of a pair, which cannot manage environments.
    redundant: bool,
    manager: Option<Manager>,
}

impl Environments {
    pub fn new(cfg: &Config) -> Arc<Environments> {
        let own = cfg.environment.clone();
        let port = cfg
            .api
            .as_ref()
            .and_then(|a| a.bind.parse::<SocketAddr>().ok())
            .map_or(0, |a| a.port());
        // A redundant pair shares its databases, which the other node would not know about.
        let manages = cfg.environments.enabled && own.id.is_none() && cfg.redundancy.is_none();
        let manager = manages
            .then(|| {
                Some(Manager {
                    dir: cfg.environments.dir.clone(),
                    first_port: cfg
                        .environments
                        .first_port
                        .unwrap_or(port.saturating_add(1)),
                    basis: Basis::new(cfg)?,
                    exe: std::env::current_exe().ok()?,
                    servers: cfg.environments.servers.clone(),
                    only_simulation: cfg.config_db.as_ref().is_some_and(|c| c.screen),
                    children: Mutex::default(),
                })
            })
            .flatten();
        let main = manager
            .as_ref()
            .and_then(|m| std::fs::read(m.dir.join("main.json")).ok())
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        Arc::new(Environments {
            own,
            main: RwLock::new(main),
            fallback_name: cfg
                .config_db
                .as_ref()
                .map_or_else(|| "Skipper".into(), |c| c.node.clone()),
            port,
            tls: cfg.api.as_ref().is_some_and(|a| a.tls),
            redundant: cfg.redundancy.is_some(),
            manager,
        })
    }

    /// Whether this runtime must stay away from every PLC.
    pub fn simulation(&self) -> bool {
        self.own.kind == Some(EnvKind::Simulation)
    }

    /// Suffix that keeps the login cookies apart: browsers share cookies between ports.
    pub fn id(&self) -> Option<&str> {
        self.own.id.as_deref()
    }

    /// Name of this environment as the screens show it.
    pub fn name(&self) -> String {
        self.name_kind().0
    }

    pub fn name_kind(&self) -> (String, Option<EnvKind>) {
        let m = self.main.read().map(|m| m.clone()).unwrap_or_default();
        (
            m.name
                .or_else(|| self.own.name.clone())
                .unwrap_or_else(|| self.fallback_name.clone()),
            m.kind.or(self.own.kind),
        )
    }

    /// Start every environment that must run.
    pub async fn start_all(&self) {
        let Some(m) = &self.manager else { return };
        let mut children = m.children.lock().await;
        for meta in m.list() {
            if meta.enabled {
                if let Err(e) = m.start(&mut children, &meta) {
                    error!(environment = %meta.id, error = %e, "environment cannot start");
                }
            }
        }
    }

    /// Stop all environments, because this process stops.
    pub async fn stop_all(&self) {
        let Some(m) = &self.manager else { return };
        let mut children = m.children.lock().await;
        let all: Vec<Child> = std::mem::take(&mut *children).into_values().collect();
        let tasks: Vec<_> = all
            .into_iter()
            .map(|c| {
                let _ = c.stop.send(());
                c.task
            })
            .collect();
        for t in tasks {
            let _ = t.await;
        }
    }
}

/// Completes when the manager that started this runtime closes the pipe to it, also when
/// the manager itself is gone. Never completes for a runtime that was started otherwise.
pub async fn manager_gone() {
    if std::env::var_os(SUPERVISED).is_none() {
        return std::future::pending().await;
    }
    let (tx, rx) = oneshot::channel();
    // A plain thread: a pending read on tokio's stdin would hold up the exit.
    std::thread::spawn(move || {
        let _ = std::io::copy(&mut std::io::stdin().lock(), &mut std::io::sink());
        let _ = tx.send(());
    });
    let _ = rx.await;
}

/// Write a file that may hold password hashes, in one step.
fn write_file(path: &Path, text: &str) -> Result<()> {
    use std::io::Write;
    let tmp = path.with_extension("new");
    let _ = std::fs::remove_file(&tmp);
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
    let mut f = o
        .open(&tmp)
        .with_context(|| format!("write {}", tmp.display()))?;
    f.write_all(text.as_bytes())?;
    f.sync_all()?;
    std::fs::rename(&tmp, path).with_context(|| format!("write {}", path.display()))
}

impl Manager {
    fn env_dir(&self, id: &str) -> PathBuf {
        self.dir.join(id)
    }

    fn list(&self) -> Vec<Meta> {
        let mut out: Vec<Meta> = std::fs::read_dir(&self.dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| {
                let text = std::fs::read(e.path().join("environment.json")).ok()?;
                match serde_json::from_slice::<Meta>(&text) {
                    // The id is also the name of the directory and of the databases.
                    Ok(m) if valid_id(&m.id) && e.file_name() == m.id.as_str() => Some(m),
                    Ok(_) => None,
                    Err(err) => {
                        warn!(file = %e.path().display(), error = %err, "environment.json is not valid");
                        None
                    }
                }
            })
            .collect();
        out.sort_by_key(|m| m.port);
        out
    }

    fn find(&self, id: &str) -> Option<Meta> {
        self.list().into_iter().find(|m| m.id == id)
    }

    fn save(&self, m: &Meta) -> Result<()> {
        let dir = self.env_dir(&m.id);
        std::fs::create_dir_all(&dir).with_context(|| format!("create {}", dir.display()))?;
        write_file(
            &dir.join("environment.json"),
            &serde_json::to_string_pretty(m)?,
        )
    }

    fn start(&self, children: &mut BTreeMap<String, Child>, m: &Meta) -> Result<()> {
        if children.contains_key(&m.id) {
            return Ok(());
        }
        let dir = self.env_dir(&m.id);
        let file = dir.join("runtime.toml");
        write_file(&file, &self.basis.runtime_toml(m, &dir)?)?;
        let error = Arc::new(RwLock::new(None));
        let (stop, stopped) = oneshot::channel();
        let task = tokio::spawn(supervise(
            self.exe.clone(),
            file,
            m.id.clone(),
            error.clone(),
            stopped,
        ));
        children.insert(m.id.clone(), Child { error, stop, task });
        Ok(())
    }

    async fn stop(&self, children: &mut BTreeMap<String, Child>, id: &str) {
        if let Some(c) = children.remove(id) {
            let _ = c.stop.send(());
            let _ = c.task.await;
        }
    }

    /// The lowest free port from `first_port` on.
    fn free_port(&self) -> Result<u16> {
        let used: Vec<u16> = self.list().iter().map(|m| m.port).collect();
        (self.first_port..self.first_port.saturating_add(200))
            .find(|p| {
                !used.contains(p)
                    && std::net::TcpListener::bind(SocketAddr::new(self.basis.bind.ip(), *p))
                        .is_ok()
            })
            .context("no free port for a new environment")
    }

    /// Connection strings (with `${VAR}`) of an environment; `main` is this runtime.
    fn config_conn(&self, id: &str) -> Result<String> {
        if id == MAIN {
            Ok(self.basis.config.clone())
        } else {
            databases::for_env(&self.basis.config, id)
        }
    }

    fn conns(&self) -> Vec<&str> {
        let mut v = vec![self.basis.config.as_str(), self.basis.historian.as_str()];
        v.extend(self.basis.audit.as_deref());
        v
    }
}

/// Keep one environment running until `stopped`.
async fn supervise(
    exe: PathBuf,
    config: PathBuf,
    id: String,
    error: Arc<RwLock<Option<String>>>,
    mut stopped: oneshot::Receiver<()>,
) {
    let set = |why: Option<String>| {
        if let Ok(mut e) = error.write() {
            *e = why;
        }
    };
    let mut wait = Duration::from_secs(2);
    loop {
        let child = tokio::process::Command::new(&exe)
            .arg("--config")
            .arg(&config)
            .env(SUPERVISED, "1")
            .stdin(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn();
        let started = tokio::time::Instant::now();
        let why = match child {
            Err(e) => e.to_string(),
            Ok(mut child) => {
                info!(environment = %id, pid = ?child.id(), "environment started");
                // Held here, because `wait` closes it, and that means "stop" to the runtime.
                let stdin = child.stdin.take();
                let tail = child.stderr.take().map(|e| tokio::spawn(last_lines(e)));
                let status = tokio::select! {
                    s = child.wait() => s,
                    _ = &mut stopped => {
                        drop(stdin);
                        if tokio::time::timeout(STOP_TIMEOUT, child.wait()).await.is_err() {
                            warn!(environment = %id, "environment does not stop; killing it");
                            let _ = child.kill().await;
                        }
                        info!(environment = %id, "environment stopped");
                        set(None);
                        return;
                    }
                };
                let text = match tail {
                    Some(t) => t.await.unwrap_or_default(),
                    None => String::new(),
                };
                match status {
                    _ if !text.is_empty() => text,
                    Ok(s) => s.to_string(),
                    Err(e) => e.to_string(),
                }
            }
        };
        error!(environment = %id, error = %why, "environment stopped by itself; starting it again");
        set(Some(why));
        wait = if started.elapsed() > Duration::from_secs(60) {
            Duration::from_secs(2)
        } else {
            (wait * 2).min(Duration::from_secs(60))
        };
        tokio::select! {
            () = tokio::time::sleep(wait) => {}
            _ = &mut stopped => {
                set(None);
                return;
            }
        }
    }
}

/// Pass standard error on to our own, and keep the end of it.
async fn last_lines(e: tokio::process::ChildStderr) -> String {
    let mut lines = BufReader::new(e).lines();
    let mut tail = VecDeque::new();
    while let Ok(Some(l)) = lines.next_line().await {
        eprintln!("{l}");
        tail.push_back(l);
        if tail.len() > 6 {
            tail.pop_front();
        }
    }
    Vec::from(tail).join("\n")
}

fn valid_id(id: &str) -> bool {
    id != MAIN
        && (1..=24).contains(&id.len())
        && id.starts_with(|c: char| c.is_ascii_lowercase())
        && id
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
}

/// `<database>_old` and `<database>_new` are what a restored backup leaves behind, see
/// `deploy/fleet/skipper-node`.
fn reserved_id(id: &str) -> bool {
    id.split('_')
        .next_back()
        .is_some_and(|x| x == "old" || x == "new")
}

/// Id for a name: `PLC-test 2` gives `plc_test_2`.
fn id_from(name: &str) -> String {
    let mut s = String::new();
    for c in name.trim().to_lowercase().chars() {
        if c.is_ascii_alphanumeric() {
            s.push(c);
        } else if !s.is_empty() && !s.ends_with('_') {
            s.push('_');
        }
    }
    if !s.starts_with(|c: char| c.is_ascii_lowercase()) {
        s.insert_str(0, "env_");
    }
    s.truncate(20);
    let s = s.trim_end_matches('_').to_string();
    if s == MAIN {
        "env_main".into()
    } else {
        s
    }
}

fn check_name(name: &str) -> Result<String, Response> {
    let n = name.trim();
    if n.is_empty() || n.chars().count() > 40 || n.chars().any(char::is_control) {
        return Err(fail(StatusCode::UNPROCESSABLE_ENTITY, "name"));
    }
    Ok(n.to_string())
}

/// An error the screen has a text for (`envs.err.<code>`).
fn fail(status: StatusCode, code: &str) -> Response {
    (status, Json(json!({ "error": code }))).into_response()
}

fn internal(e: &anyhow::Error) -> Response {
    error!(error = format!("{e:#}"), "environments");
    (
        StatusCode::INTERNAL_SERVER_ERROR,
        Json(json!({ "error": "failed", "message": format!("{e:#}") })),
    )
        .into_response()
}

pub fn routes() -> Router<St> {
    Router::new()
        .route("/environments", get(page))
        .route("/environment.js", get(script))
        .route("/api/environment", get(own))
        .route("/api/environments", get(list))
        .route("/api/environments/rights", get(rights))
        .route("/api/environments/create", post(create))
        .route("/api/environments/update", post(update))
        .route("/api/environments/start", post(start))
        .route("/api/environments/stop", post(stop))
        .route("/api/environments/remove", post(remove))
}

async fn page(State(st): State<St>, headers: HeaderMap) -> Response {
    if let Err(r) = require(&st, &headers, Role::Viewer) {
        return r;
    }
    Html(include_str!("../web/environments.html")).into_response()
}

async fn script() -> Response {
    (
        [
            (header::CONTENT_TYPE, "text/javascript; charset=utf-8"),
            (header::CACHE_CONTROL, "no-cache"),
        ],
        include_str!("../web/environment.js"),
    )
        .into_response()
}

/// Needs no login: the login screen shows where you are about to log in.
async fn own(State(st): State<St>) -> Response {
    let e = &st.environments;
    let (name, kind) = e.name_kind();
    Json(json!({
        "id": e.own.id.as_deref().unwrap_or(MAIN),
        "name": name,
        "kind": kind,
        "manager_port": if e.manager.is_some() { Some(e.port) } else { e.own.manager_port },
    }))
    .into_response()
}

async fn list(State(st): State<St>, headers: HeaderMap) -> Response {
    if let Err(r) = require(&st, &headers, Role::Viewer) {
        return r;
    }
    let engineer = require(&st, &headers, Role::Engineer).is_ok();
    let e = &st.environments;
    let (name, kind) = e.name_kind();
    let mut envs = vec![json!({
        "id": e.own.id.as_deref().unwrap_or(MAIN), "name": name, "kind": kind,
        "port": e.port, "state": "running", "this": true,
    })];
    let Some(m) = &e.manager else {
        return Json(json!({
            "manager": false, "redundant": e.redundant, "tls": e.tls, "environments": envs,
        }))
        .into_response();
    };
    let metas = m.list();
    // Not the lock: making an environment holds it for a while.
    let errors: BTreeMap<String, String> = m.children.try_lock().map_or_else(
        |_| BTreeMap::new(),
        |c| {
            c.iter()
                .filter_map(|(k, c)| Some((k.clone(), c.error.read().ok()?.clone()?)))
                .collect()
        },
    );
    for meta in metas {
        let error = errors.get(&meta.id);
        let state = if !meta.enabled {
            "stopped"
        } else if answers(m.basis.bind, meta.port).await {
            "running"
        } else if error.is_some() {
            "failed"
        } else {
            "starting"
        };
        let error = error.filter(|_| engineer && state == "failed");
        envs.push(json!({
            "id": meta.id, "name": meta.name, "kind": meta.kind, "port": meta.port,
            "state": state, "error": error, "this": false,
            "created_by": meta.created_by, "created_at": meta.created_at,
        }));
    }
    Json(json!({
        "manager": true, "can_manage": engineer, "tls": e.tls,
        "only_simulation": m.only_simulation, "environments": envs,
    }))
    .into_response()
}

/// What the databases still need before an environment can be made; empty when nothing.
async fn rights(State(st): State<St>, headers: HeaderMap) -> Response {
    match manager(&st, &headers) {
        Ok((_, m)) => Json(databases::missing_rights(&m.conns(), &m.servers).await).into_response(),
        Err(r) => r,
    }
}

/// Whether something listens on the port of an environment.
async fn answers(bind: SocketAddr, port: u16) -> bool {
    let ip = match bind.ip() {
        i if i.is_unspecified() && i.is_ipv4() => std::net::Ipv4Addr::LOCALHOST.into(),
        i if i.is_unspecified() => std::net::Ipv6Addr::LOCALHOST.into(),
        i => i,
    };
    let c = tokio::net::TcpStream::connect(SocketAddr::new(ip, port));
    matches!(
        tokio::time::timeout(Duration::from_millis(300), c).await,
        Ok(Ok(_))
    )
}

fn manager<'a>(st: &'a ApiState, headers: &HeaderMap) -> Result<(String, &'a Manager), Response> {
    let user = require(st, headers, Role::Engineer)?;
    match &st.environments.manager {
        Some(m) => Ok((user, m)),
        None => Err(fail(StatusCode::NOT_FOUND, "no_manager")),
    }
}

async fn audit(st: &ApiState, action: &str, user: &str, id: &str, details: serde_json::Value) {
    st.audit
        .record(
            AuditEvent::new(Category::Engineering, action, user)
                .object(id.to_string())
                .details(details),
        )
        .await;
}

#[derive(Deserialize)]
struct CreateReq {
    name: String,
    kind: EnvKind,
    /// Copy templates, objects, displays, trends and accounts of this environment.
    #[serde(default)]
    copy_from: Option<String>,
}

async fn create(State(st): State<St>, headers: HeaderMap, Json(req): Json<CreateReq>) -> Response {
    let user = match manager(&st, &headers) {
        Ok((u, _)) => u,
        Err(r) => return r,
    };
    let name = match check_name(&req.name) {
        Ok(n) => n,
        Err(r) => return r,
    };
    // In its own task: closing the browser halfway must not leave half an environment.
    let task = tokio::spawn(async move {
        let Some(m) = &st.environments.manager else {
            return fail(StatusCode::NOT_FOUND, "no_manager");
        };
        if m.only_simulation && req.kind != EnvKind::Simulation {
            return fail(StatusCode::UNPROCESSABLE_ENTITY, "only_simulation");
        }
        let mut children = m.children.lock().await;
        let metas = m.list();
        let same = |n: &str| n.to_lowercase() == name.to_lowercase();
        if same(&st.environments.name_kind().0) || metas.iter().any(|x| same(&x.name)) {
            return fail(StatusCode::CONFLICT, "exists");
        }
        if let Some(c) = &req.copy_from {
            if c != MAIN && !metas.iter().any(|x| &x.id == c) {
                return fail(StatusCode::NOT_FOUND, "unknown");
            }
        }
        match build(m, &name, req.kind, req.copy_from.as_deref(), &user).await {
            Ok((meta, notes)) => {
                audit(
                    &st,
                    "environment_create",
                    &user,
                    &meta.id,
                    json!({ "name": meta.name, "kind": meta.kind, "port": meta.port, "copy_from": req.copy_from }),
                )
                .await;
                if let Err(e) = m.start(&mut children, &meta) {
                    return internal(&e);
                }
                Json(json!({ "id": meta.id, "port": meta.port, "notes": notes })).into_response()
            }
            Err(e) => internal(&e),
        }
    });
    task.await
        .unwrap_or_else(|e| internal(&anyhow::anyhow!("{e}")))
}

/// Make the databases and files of a new environment.
async fn build(
    m: &Manager,
    name: &str,
    kind: EnvKind,
    copy_from: Option<&str>,
    user: &str,
) -> Result<(Meta, Vec<String>)> {
    let base = id_from(name);
    let mut id = None;
    // A removed environment keeps its databases, so its id stays taken.
    for n in 1..100 {
        let c = if n == 1 {
            base.clone()
        } else {
            format!("{base}_{n}")
        };
        if !reserved_id(&c) && !m.env_dir(&c).exists() && !databases::exist(&m.conns(), &c).await? {
            id = Some(c);
            break;
        }
    }
    let Some(id) = id.filter(|i| valid_id(i)) else {
        bail!("no free id for environment `{name}`");
    };
    let meta = Meta {
        id: id.clone(),
        name: name.to_string(),
        kind,
        port: m.free_port()?,
        enabled: true,
        created_by: user.to_string(),
        created_at: chrono::Utc::now(),
    };
    // Before the databases: this fails when the directory is not writable.
    std::fs::create_dir_all(m.env_dir(&id))
        .with_context(|| format!("create {}", m.env_dir(&id).display()))?;
    let mut made = Vec::new();
    let result = async {
        databases::create(&m.conns(), &id, &mut made).await?;
        let from = m.config_conn(copy_from.unwrap_or(MAIN))?;
        let to = m.config_conn(&id)?;
        let notes = databases::fill(&from, &to, copy_from.is_some(), &meta, user).await?;
        m.save(&meta)?;
        Ok(notes)
    }
    .await;
    match result {
        Ok(notes) => Ok((meta, notes)),
        Err(e) => {
            // Only what this call made: nobody has used it yet.
            databases::drop_new(&made).await;
            let _ = std::fs::remove_dir_all(m.env_dir(&id));
            Err(e)
        }
    }
}

#[derive(Deserialize)]
struct IdReq {
    id: String,
}

#[derive(Deserialize)]
struct UpdateReq {
    id: String,
    name: String,
    kind: Option<EnvKind>,
}

async fn update(State(st): State<St>, headers: HeaderMap, Json(req): Json<UpdateReq>) -> Response {
    let (user, m) = match manager(&st, &headers) {
        Ok(x) => x,
        Err(r) => return r,
    };
    let name = match check_name(&req.name) {
        Ok(n) => n,
        Err(r) => return r,
    };
    let mut children = m.children.lock().await;
    let (own_name, own_kind) = st.environments.name_kind();
    let taken = |id: &str, n: &str| id != req.id && n.to_lowercase() == name.to_lowercase();
    if taken(MAIN, &own_name) || m.list().iter().any(|x| taken(&x.id, &x.name)) {
        return fail(StatusCode::CONFLICT, "exists");
    }
    let sim = Some(EnvKind::Simulation);
    let done = if req.id == MAIN {
        if (req.kind == sim) != (own_kind == sim) {
            return fail(StatusCode::CONFLICT, "kind_fixed");
        }
        let new = MainMeta {
            name: Some(name.clone()),
            kind: req.kind,
        };
        let write = || -> Result<()> {
            std::fs::create_dir_all(&m.dir)
                .with_context(|| format!("create {}", m.dir.display()))?;
            write_file(
                &m.dir.join("main.json"),
                &serde_json::to_string_pretty(&new)?,
            )
        };
        let r = write();
        if let (Ok(()), Ok(mut main)) = (&r, st.environments.main.write()) {
            *main = new;
        }
        r
    } else {
        let Some(mut meta) = m.find(&req.id) else {
            return fail(StatusCode::NOT_FOUND, "unknown");
        };
        let kind = req.kind.unwrap_or(meta.kind);
        if (kind == EnvKind::Simulation) != (meta.kind == EnvKind::Simulation) {
            return fail(StatusCode::CONFLICT, "kind_fixed");
        }
        meta.name = name.clone();
        meta.kind = kind;
        let saved = m.save(&meta);
        if saved.is_ok() && children.contains_key(&meta.id) {
            // The runtime reads its name at the start.
            m.stop(&mut children, &meta.id).await;
            m.start(&mut children, &meta)
        } else {
            saved
        }
    };
    match done {
        Ok(()) => {
            audit(
                &st,
                "environment_update",
                &user,
                &req.id,
                json!({ "name": name, "kind": req.kind }),
            )
            .await;
            Json(json!({ "ok": true })).into_response()
        }
        Err(e) => internal(&e),
    }
}

async fn start(State(st): State<St>, headers: HeaderMap, Json(req): Json<IdReq>) -> Response {
    enable(&st, &headers, &req.id, true).await
}

async fn stop(State(st): State<St>, headers: HeaderMap, Json(req): Json<IdReq>) -> Response {
    enable(&st, &headers, &req.id, false).await
}

async fn enable(st: &ApiState, headers: &HeaderMap, id: &str, on: bool) -> Response {
    let (user, m) = match manager(st, headers) {
        Ok(x) => x,
        Err(r) => return r,
    };
    let mut children = m.children.lock().await;
    let Some(mut meta) = m.find(id) else {
        return fail(StatusCode::NOT_FOUND, "unknown");
    };
    meta.enabled = on;
    if let Err(e) = m.save(&meta) {
        return internal(&e);
    }
    if on {
        if let Err(e) = m.start(&mut children, &meta) {
            return internal(&e);
        }
    } else {
        m.stop(&mut children, id).await;
    }
    let action = if on {
        "environment_start"
    } else {
        "environment_stop"
    };
    audit(st, action, &user, id, json!({ "name": meta.name })).await;
    Json(json!({ "ok": true })).into_response()
}

#[derive(Deserialize)]
struct RemoveReq {
    id: String,
    /// The name, typed again.
    confirm: String,
}

/// Take an environment off the list. Its databases stay, and its files move aside.
async fn remove(State(st): State<St>, headers: HeaderMap, Json(req): Json<RemoveReq>) -> Response {
    let (user, m) = match manager(&st, &headers) {
        Ok(x) => x,
        Err(r) => return r,
    };
    let mut children = m.children.lock().await;
    let Some(meta) = m.find(&req.id) else {
        return fail(StatusCode::NOT_FOUND, "unknown");
    };
    if req.confirm.trim() != meta.name {
        return fail(StatusCode::UNPROCESSABLE_ENTITY, "confirm");
    }
    m.stop(&mut children, &meta.id).await;
    let aside = m.dir.join(".removed");
    let to = aside.join(format!(
        "{}-{}",
        meta.id,
        chrono::Utc::now().format("%Y%m%d%H%M%S")
    ));
    let moved = std::fs::create_dir_all(&aside)
        .and_then(|()| std::fs::rename(m.env_dir(&meta.id), &to))
        .with_context(|| format!("move to {}", to.display()));
    if let Err(e) = moved {
        return internal(&e);
    }
    let names: Vec<String> = m
        .conns()
        .iter()
        .filter_map(|c| databases::for_env(c, &meta.id).ok())
        .filter_map(|c| databases::name(&c))
        .collect();
    audit(
        &st,
        "environment_remove",
        &user,
        &meta.id,
        json!({ "name": meta.name, "databases_kept": names }),
    )
    .await;
    Json(json!({ "databases": names })).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    const MAIN_TOML: &str = r#"
        [historian]
        conn = "host=127.0.0.1 user=skipper password=${SKIPPER_DB_PASSWORD} dbname=skipper_history"
        [audit]
        conn = "host=127.0.0.1 user=skipper password=${SKIPPER_DB_PASSWORD} dbname=skipper_audit"
        [config_db]
        conn = "host=127.0.0.1 user=skipper password=${SKIPPER_DB_PASSWORD} dbname=skipper_config"
        node = "demo"
        [mqtt]
        host = "broker"
        [api]
        bind = "0.0.0.0:8443"
        tls = true
        http_redirect = "0.0.0.0:8080"
        [[api.user]]
        name = "eng"
        password_hash = "$argon2id$x"
        role = "engineer"
        language = "nl"
    "#;

    fn meta(kind: EnvKind) -> Meta {
        Meta {
            id: "sim".into(),
            name: "Simulatie \"A\"".into(),
            kind,
            port: 8444,
            enabled: true,
            created_by: "eng".into(),
            created_at: chrono::Utc::now(),
        }
    }

    #[test]
    fn ids_come_from_names() {
        assert_eq!(id_from("PLC-test 2"), "plc_test_2");
        assert_eq!(id_from("  Afdeling / Zuid "), "afdeling_zuid");
        assert_eq!(id_from("1235"), "env_1235");
        assert_eq!(id_from("Main"), "env_main");
        assert_eq!(id_from("é!"), "env");
        for n in ["a very long name for an environment", "é", "1", "removed"] {
            assert!(valid_id(&id_from(n)), "{n}");
        }
        assert!(!valid_id("../x") && !valid_id("main") && !valid_id("A") && !valid_id(""));
    }

    #[test]
    fn names_that_a_restore_uses_are_not_given_away() {
        for id in ["old", "new", "sim_old", "plant_new"] {
            assert!(reserved_id(id), "{id}");
        }
        for id in ["old_2", "sim", "renewal", "new_plant"] {
            assert!(!reserved_id(id), "{id}");
        }
    }

    #[test]
    fn a_screen_server_only_makes_simulations() {
        let manager = |text: &str| {
            let cfg: Config = toml::from_str(text).unwrap_or_else(|e| panic!("{e}"));
            let e = Environments::new(&cfg);
            e.manager.as_ref().map(|m| m.only_simulation)
        };
        assert_eq!(manager(MAIN_TOML), Some(false));
        let screen = MAIN_TOML.replace("node = \"demo\"", "node = \"s\"\nscreen = true");
        assert_eq!(manager(&screen), Some(true));
    }

    #[test]
    fn child_configuration_is_separate() {
        let cfg: Config = toml::from_str(MAIN_TOML).unwrap_or_else(|e| panic!("{e}"));
        let basis = Basis::new(&cfg).unwrap_or_else(|| panic!("no basis"));
        let text = basis
            .runtime_toml(&meta(EnvKind::Simulation), Path::new("/x/sim"))
            .unwrap_or_else(|e| panic!("{e}"));
        let c: Config = toml::from_str(&text).unwrap_or_else(|e| panic!("{e}\n{text}"));
        // The password stays a reference, and no database is shared.
        for (conn, db) in [
            (&c.historian.conn, "skipper_history_sim"),
            (
                &c.audit.as_ref().map(|a| a.conn.clone()).unwrap_or_default(),
                "skipper_audit_sim",
            ),
            (
                &c.config_db
                    .as_ref()
                    .map(|a| a.conn.clone())
                    .unwrap_or_default(),
                "skipper_config_sim",
            ),
        ] {
            assert!(conn.contains("${SKIPPER_DB_PASSWORD}"), "{conn}");
            assert!(conn.ends_with(&format!("dbname={db}")), "{conn}");
        }
        // Nothing leaves a simulation, and only the manager redirects port 8080.
        assert!(c.mqtt.is_none() && c.plcs.is_empty());
        let api = c.api.as_ref().unwrap_or_else(|| panic!("no api"));
        assert_eq!(api.bind, "0.0.0.0:8444");
        assert!(api.tls && api.http_redirect.is_none());
        assert_eq!(api.users.len(), 1);
        let e = Environments::new(&c);
        assert!(e.simulation() && e.manager.is_none());
        assert_eq!(e.name_kind().0, "Simulatie \"A\"");
        assert!(!Environments::new(&cfg).simulation());
    }
}
