//! HTTP/WebSocket API and the built-in HTML5 operator screen.
//!
//! | Route                | Role      | What                                              |
//! |----------------------|-----------|---------------------------------------------------|
//! | `GET /`              | viewer    | Operator screen (live table, write, trend)        |
//! | `GET /api/info`      | viewer    | Node, version, deployment                         |
//! | `GET /api/tags`      | viewer    | All tags with their metadata                      |
//! | `GET /api/values`    | viewer    | Snapshot of all current values                    |
//! | `GET /api/ws`        | viewer    | WebSocket: snapshot, then live changes            |
//! | `POST /api/write`    | operator  | Write a writable tag, see [`crate::operate`]      |
//! | `GET /api/history`   | viewer    | Raw or aggregated history of one tag              |
//! | `GET /api/audit`     | engineer  | Latest audit events                               |
//! | `GET /api/alarms/journal` | viewer | Alarm history                                   |
//!
//! The alarm page and `/api/alarms*` are in [`crate::alarms`].
//!
//! Process displays, symbols and faceplates (`/hmi`, `/api/hmi/*`) are in [`crate::hmi`].
//!
//! The engineering routes (`/eng`, `/api/eng/*`) are in [`crate::eng`], the trend
//! tool (`/trend`, `/api/trend/*`) in [`crate::trend`].

use crate::auth::{Authenticator, Role};
use crate::drivers::Handle;
use crate::roles::{Scope, Shown, Watch};
use crate::Audit;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::json;
use skipper_alarms::{AlarmEngine, Transition};
use skipper_audit::{AuditLog, AuditQuery};
use skipper_core::alarm::AlarmDef;
use skipper_core::{DataType, Sample, Value};
use skipper_driver::TagUpdate;
use std::collections::HashMap;
use std::sync::{Arc, RwLock};
use std::time::Duration;
use tokio::sync::broadcast;
use tracing::warn;

/// Metadata of a tag as the API shows it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TagInfo {
    pub name: String,
    pub device: String,
    pub address: String,
    pub data_type: DataType,
    /// Whether it can be written in this environment.
    pub writable: bool,
    /// Kept by Skipper itself: scripts may write it also when it is read only for operators.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub internal: bool,
    /// Meant for simulation only: refused in every other environment.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub sim_only: bool,
    /// Right, confirmation and allowed values.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub operate: Option<skipper_model::Operate>,
    pub historize: bool,
    /// Published via MQTT.
    #[serde(default)]
    pub publish: bool,
    /// Setting that is backed up daily, see [`crate::parameters`].
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub parameter: bool,
    pub unit: Option<String>,
    pub description: String,
    /// `description` in other languages.
    #[serde(skip_serializing_if = "skipper_core::i18n::Translations::is_empty")]
    pub description_i18n: skipper_core::i18n::Translations,
    pub alarms: Vec<AlarmDef>,
    /// Kind of signal from the template (drives how the trend tool draws it).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub role: Option<skipper_model::TagRole>,
}

impl TagInfo {
    /// The right ([`crate::rights`]) that operating this tag needs. `None`: never written.
    pub fn function(&self) -> Option<&str> {
        match &self.operate {
            Some(o) => Some(&o.function),
            None if !self.writable => None,
            None if self.parameter => Some(skipper_model::operate::PARAMETER_FUNCTION),
            None => Some(skipper_model::operate::DEFAULT_FUNCTION),
        }
    }
}

/// Live state shared between the drivers and the API.
pub struct Live {
    /// Every driver of this process talks to a simulated PLC. Fixed at start.
    pub simulation: bool,
    /// Heavy load on the simulated PLCs, see [`crate::simload`].
    pub load: Arc<crate::simplc::load::Load>,
    /// Changed values since the start.
    pub changes: std::sync::atomic::AtomicU64,
    pub diagnostics: crate::diagnostics::Metrics,
    pub values: RwLock<HashMap<Arc<str>, Sample>>,
    pub tags: RwLock<HashMap<String, TagInfo>>,
    pub drivers: RwLock<HashMap<String, Handle>>,
    pub deployment: RwLock<Option<i64>>,
    /// `active`, `standby` or `single`.
    pub role: RwLock<&'static str>,
    pub tx: broadcast::Sender<Arc<Vec<TagUpdate>>>,
    /// Parameters written through Skipper go here, see [`crate::parameters`].
    pub param_writes:
        std::sync::OnceLock<tokio::sync::mpsc::UnboundedSender<crate::parameters::Write>>,
    pub alarms: std::sync::Mutex<AlarmEngine>,
    pub alarm_tx: broadcast::Sender<Arc<Vec<Transition>>>,
    /// Changes of the alarm list for the screens.
    pub alarm_feed: crate::alarms::feed::Feed,
    /// Colours of the process displays.
    pub theme: crate::theme::Current,
    pub scripts: RwLock<std::collections::BTreeMap<String, crate::scripts::ScriptStatus>>,
    /// What the scripts of this server remember.
    pub script_memory: Arc<crate::scripts::memory::Store>,
    /// Deployed objects (instances) for the object view.
    pub objects: RwLock<Vec<ObjectInfo>>,
    /// What can be run in other databases.
    pub procedures: crate::procedures::Procedures,
    /// Set on a screen server: values, alarms and commands go by the servers of the nodes.
    pub screen: std::sync::OnceLock<Arc<crate::link::screen::Screen>>,
    /// MQTT publisher status while it runs (active node with `[mqtt]`).
    pub mqtt: RwLock<Option<tokio::sync::watch::Receiver<skipper_mqtt::MqttStatus>>>,
}

/// One deployed instance, for the object tree and faceplates.
#[derive(Debug, Clone, Serialize)]
pub struct ObjectInfo {
    pub name: String,
    pub template: String,
    /// Its template and the ones that is derived from, nearest first.
    pub templates: Vec<String>,
    pub template_version: String,
    pub version: String,
    pub parent: Option<String>,
    pub level: String,
    pub description: String,
    #[serde(skip_serializing_if = "skipper_core::i18n::Translations::is_empty")]
    pub description_i18n: skipper_core::i18n::Translations,
}

/// Why a write was refused.
#[derive(Debug)]
pub enum WriteError {
    Standby,
    UnknownTag,
    ReadOnly,
    SimulationOnly,
    Parse(String),
    NotRunning,
    Device(String),
    /// From the server of the node, or there was none.
    Remote(crate::link::Refusal),
}

impl WriteError {
    pub fn status(&self) -> StatusCode {
        match self {
            WriteError::Standby | WriteError::NotRunning => StatusCode::SERVICE_UNAVAILABLE,
            WriteError::UnknownTag => StatusCode::NOT_FOUND,
            WriteError::ReadOnly | WriteError::SimulationOnly => StatusCode::FORBIDDEN,
            WriteError::Parse(_) => StatusCode::BAD_REQUEST,
            WriteError::Device(_) => StatusCode::BAD_GATEWAY,
            WriteError::Remote(r) => {
                StatusCode::from_u16(r.status).unwrap_or(StatusCode::BAD_GATEWAY)
            }
        }
    }
}

impl std::fmt::Display for WriteError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            WriteError::Standby => f.write_str("this node is standby; write via the active node"),
            WriteError::UnknownTag => f.write_str("unknown tag"),
            WriteError::ReadOnly => f.write_str("tag is read-only"),
            WriteError::SimulationOnly => {
                f.write_str("this command only works in a simulation environment")
            }
            WriteError::Parse(e) => f.write_str(e),
            WriteError::NotRunning => f.write_str("device not running"),
            WriteError::Device(e) => f.write_str(e),
            WriteError::Remote(r) => f.write_str(&r.error),
        }
    }
}

impl Live {
    /// `simulation`: whether this runtime only knows simulated PLCs.
    pub fn new(simulation: bool) -> Arc<Live> {
        let (tx, _) = broadcast::channel(4096);
        let (alarm_tx, _) = broadcast::channel(1024);
        Arc::new(Live {
            simulation,
            load: Default::default(),
            changes: Default::default(),
            diagnostics: crate::diagnostics::Metrics::default(),
            alarms: std::sync::Mutex::new(AlarmEngine::new()),
            alarm_tx,
            alarm_feed: Default::default(),
            theme: Default::default(),
            values: RwLock::new(HashMap::new()),
            tags: RwLock::new(HashMap::new()),
            drivers: RwLock::new(HashMap::new()),
            deployment: RwLock::new(None),
            role: RwLock::new("single"),
            scripts: RwLock::new(Default::default()),
            script_memory: Default::default(),
            objects: RwLock::new(Vec::new()),
            mqtt: RwLock::new(None),
            param_writes: Default::default(),
            procedures: Default::default(),
            screen: Default::default(),
            tx,
        })
    }

    /// Whether this node may write the tag at all, apart from who asks.
    pub fn may_write(&self, info: &TagInfo) -> Result<(), WriteError> {
        if self.role.read().is_ok_and(|r| *r == "standby") {
            return Err(WriteError::Standby);
        }
        if info.sim_only && !self.simulation {
            return Err(WriteError::SimulationOnly);
        }
        if !info.writable {
            return Err(WriteError::ReadOnly);
        }
        Ok(())
    }

    /// Write a value given as text to a tag. Returns the previous and the written value.
    /// Used by the operator API and by scripts (`by`); auditing is up to the caller.
    pub async fn write_text(
        &self,
        tag: &str,
        text: &str,
        by: &str,
    ) -> Result<(Option<Value>, Value), WriteError> {
        let info = self
            .tags
            .read()
            .ok()
            .and_then(|t| t.get(tag).cloned())
            .ok_or(WriteError::UnknownTag)?;
        match self.may_write(&info) {
            Err(WriteError::ReadOnly) if info.internal && by.starts_with("script:") => {}
            r => r?,
        }
        let value =
            Value::parse_as(text, info.data_type).map_err(|e| WriteError::Parse(e.to_string()))?;
        if let Some(screen) = self.screen.get() {
            return screen.write(&info, text, by).await.map(|old| (old, value));
        }
        let old = self
            .values
            .read()
            .ok()
            .and_then(|v| v.get(tag).and_then(|s| s.value.clone()));
        let driver = self
            .drivers
            .read()
            .ok()
            .and_then(|d| d.get(&info.device).cloned())
            .ok_or(WriteError::NotRunning)?;
        driver
            .write_tag(tag, value.clone())
            .await
            .map_err(|e| WriteError::Device(e.to_string()))?;
        if let (true, Some(tx)) = (info.parameter, self.param_writes.get()) {
            let _ = tx.send(crate::parameters::Write {
                tag: tag.to_string(),
                value: crate::parameters::text(&value),
                by: by.to_string(),
                ts: Utc::now(),
            });
        }
        Ok((old, value))
    }

    /// The PLCs with their status, for the screens.
    pub fn driver_status(&self) -> Vec<serde_json::Value> {
        if let Some(screen) = self.screen.get() {
            return screen.driver_status();
        }
        let drivers = self.drivers.read();
        drivers
            .map(|d| {
                d.iter()
                    .filter(|(n, _)| skipper_model::internal::node_of(n).is_none())
                    .map(|(n, drv)| json!({ "name": n, "status": drv.status().borrow().clone() }))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Store a batch of updates and pass it on to WebSocket clients.
    pub fn apply(&self, batch: Arc<Vec<TagUpdate>>) {
        if let Ok(mut v) = self.values.write() {
            for u in batch.iter() {
                v.insert(u.tag.clone(), u.sample.clone());
            }
        }
        self.changes
            .fetch_add(batch.len() as u64, std::sync::atomic::Ordering::Relaxed);
        let mut transitions = Vec::new();
        if let Ok(mut e) = self.alarms.lock() {
            for u in batch.iter() {
                transitions.extend(e.on_sample(&u.tag, &u.sample));
            }
        }
        self.emit(transitions);
        let _ = self.tx.send(batch);
    }

    pub fn emit(&self, transitions: Vec<Transition>) {
        if !transitions.is_empty() {
            let _ = self.alarm_tx.send(Arc::new(transitions));
        }
    }

    pub fn alarm_list(&self) -> Vec<skipper_alarms::AlarmState> {
        let mut v = self.alarms.lock().map(|e| e.list()).unwrap_or_default();
        v.extend(crate::monitor::alarms::states());
        v
    }

    /// With the shelved alarms.
    pub fn alarm_list_all(&self) -> Vec<skipper_alarms::AlarmState> {
        self.alarms.lock().map(|e| e.list_all()).unwrap_or_default()
    }

    /// Replace tags and drivers after a (re)deploy.
    pub fn install(
        &self,
        tags: Vec<TagInfo>,
        drivers: &[(String, Handle)],
        deployment: Option<i64>,
    ) {
        // A screen server evaluates no alarms, it takes over the list of the others.
        if self.screen.get().is_none() {
            let defs: Vec<(Arc<str>, Vec<AlarmDef>)> = tags
                .iter()
                .map(|t| (Arc::from(t.name.as_str()), t.alarms.clone()))
                .collect();
            let gone = self
                .alarms
                .lock()
                .map(|mut e| e.set_definitions(defs))
                .unwrap_or_default();
            self.emit(gone);
        }
        if let Ok(mut t) = self.tags.write() {
            *t = tags.into_iter().map(|x| (x.name.clone(), x)).collect();
            if let Ok(mut v) = self.values.write() {
                v.retain(|k, _| t.contains_key(k.as_ref()));
            }
        }
        if let Ok(mut d) = self.drivers.write() {
            *d = drivers.iter().cloned().collect();
        }
        if let Ok(mut d) = self.deployment.write() {
            *d = deployment;
        }
    }
}

pub struct ApiState {
    pub live: Arc<Live>,
    pub auth: Authenticator,
    pub sessions: Arc<crate::session::Sessions>,
    /// Set when this server shows no screens.
    pub closed: Option<crate::closed::Closed>,
    /// Set when engineering is done on another server.
    pub engineering: Option<crate::engineering::Elsewhere>,
    /// Who may operate which function.
    pub rights: crate::rights::Rights,
    pub audit: Arc<Audit>,
    pub audit_log: Option<Arc<AuditLog>>,
    pub historian_conn: String,
    /// Configuration database, for the engineering screen.
    pub config: Option<Arc<skipper_config::ConfigStore>>,
    /// Connection string of the configuration database (step texts, phase views).
    pub config_conn: Option<String>,
    pub node: String,
    /// Node whose deployments the engineering screen shows. A deployment goes to all nodes.
    pub deploy_node: String,
    /// Secret of the link with the screen servers; `None`: no link.
    pub link_token: Option<String>,
    /// Message catalogues of the screens.
    pub i18n: Arc<crate::i18n::Catalogs>,
    /// MQTT topic prefix of this node (to show topics in the engineering screen).
    pub mqtt_prefix: Option<String>,
    /// This environment, and the manager of the others.
    pub environments: Arc<crate::environments::Environments>,
    /// For passwords in the database that Skipper has to use itself.
    pub secrets: crate::secrets::Secrets,
}

type St = Arc<ApiState>;

pub fn router(state: St) -> Router {
    Router::new()
        .route("/", get(index))
        .route("/api/info", get(info))
        .merge(crate::diagnostics::routes())
        .route("/api/tags", get(tags))
        .route("/api/values", get(values))
        .route("/api/ws", get(ws))
        .route("/api/history", get(history))
        .route("/api/audit", get(audit))
        .route("/api/scripts", get(scripts))
        .route("/api/objects", get(objects))
        .route("/api/alarms/journal", get(journal))
        .merge(crate::alarms::routes())
        .merge(crate::theme::routes())
        .merge(crate::batchreport::routes())
        .merge(crate::brand::routes())
        .merge(crate::dali::routes())
        .merge(crate::devices::routes())
        .merge(crate::directory::routes())
        .merge(crate::checkout::routes())
        .merge(crate::client_program::routes())
        .merge(crate::closed::routes())
        .merge(crate::eng::routes())
        .merge(crate::eng_partial::routes())
        .merge(crate::entry::routes())
        .merge(crate::environments::routes())
        .merge(crate::fetch::routes())
        .merge(crate::export::routes())
        .merge(crate::help::routes())
        .merge(crate::tour::routes())
        .merge(crate::trend::routes())
        .merge(crate::i18n::routes())
        .merge(crate::io::routes())
        .merge(crate::link::routes())
        .merge(crate::link::screen::routes())
        .merge(crate::mail::routes())
        .merge(crate::monitor::routes())
        .merge(crate::mqtt_receive::routes())
        .merge(crate::nodes::routes())
        .merge(crate::notices::routes())
        .merge(crate::opcua::routes())
        .merge(crate::scripts::api::routes())
        .merge(crate::snmp::routes())
        .merge(crate::hmi::routes())
        .merge(crate::hmi_layout::routes())
        .merge(crate::hmi_manage::routes())
        .merge(crate::hmi_menu::routes())
        .merge(crate::hmi_object::routes())
        .merge(crate::ide::routes())
        .merge(crate::operate::routes())
        .merge(crate::packages::routes())
        .merge(crate::parameter_sets::routes())
        .merge(crate::parameters::routes())
        .merge(crate::procedures::api::routes())
        .merge(crate::recipes::routes())
        .merge(crate::rights::routes())
        .merge(crate::roles::routes())
        .merge(crate::screenshots::routes())
        .merge(crate::session::routes())
        .merge(crate::simload::routes())
        .merge(crate::stations::routes())
        .merge(crate::users::routes())
        .layer(axum::middleware::from_fn_with_state(
            state.clone(),
            crate::session::layer,
        ))
        .with_state(state)
}

fn unauthorized() -> Response {
    (
        // No WWW-Authenticate: browsers go to /login (see session::layer) instead
        // of their own password prompt. Scripts still send Basic auth up front.
        StatusCode::UNAUTHORIZED,
        "login required",
    )
        .into_response()
}

/// Who is asking: a session cookie (screens) or HTTP Basic auth (scripts).
pub fn identify(st: &ApiState, headers: &HeaderMap) -> Option<(String, Role)> {
    if let Some(user) = crate::session::token(headers).and_then(|t| st.sessions.user(&t)) {
        return st.auth.role_of(&user).map(|r| (user, r));
    }
    st.auth.check(
        headers
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok()),
    )
}

pub fn require(st: &ApiState, headers: &HeaderMap, role: Role) -> Result<String, Response> {
    match identify(st, headers) {
        Some((user, r)) if r >= role => Ok(user),
        Some(_) => Err((StatusCode::FORBIDDEN, "not allowed for your role").into_response()),
        None => Err(unauthorized()),
    }
}

/// Plain JSON for the UI: numbers and booleans as such, everything else as text.
pub fn plain(v: &Value) -> serde_json::Value {
    match v {
        Value::Bool(b) => json!(b),
        Value::Char(_) | Value::String(_) | Value::Date(_) | Value::DateTime(_) => {
            json!(v.to_string().trim_matches('\''))
        }
        other => other
            .as_f64()
            .map_or_else(|| json!(other.to_string()), |f| json!(f)),
    }
}

pub(crate) fn sample_json(tag: &str, s: &Sample) -> serde_json::Value {
    json!({ "tag": tag, "v": s.value.as_ref().map(plain), "q": s.quality.to_string(), "good": s.quality.is_good(), "ts": s.timestamp })
}

async fn index(State(st): State<St>, headers: HeaderMap) -> Response {
    if let Err(r) = require(&st, &headers, Role::Viewer) {
        return r;
    }
    Html(include_str!("../web/index.html")).into_response()
}

async fn info(State(st): State<St>, headers: HeaderMap) -> Response {
    let user = match require(&st, &headers, Role::Viewer) {
        Ok(u) => u,
        Err(r) => return r,
    };
    let role = identify(&st, &headers).map(|x| x.1);
    let deployment = st.live.deployment.read().ok().and_then(|d| *d);
    let node_role = st.live.role.read().map(|r| *r).unwrap_or("single");
    let tags = st.live.tags.read().map(|t| t.len()).unwrap_or(0);
    let devices = st.live.driver_status();
    let mqtt = st
        .live
        .mqtt
        .read()
        .ok()
        .and_then(|m| m.as_ref().map(|r| r.borrow().clone()));
    Json(json!({
        "node": st.node, "role": node_role, "version": env!("CARGO_PKG_VERSION"), "deployment": deployment,
        "tags": tags, "devices": devices, "user": user, "mqtt": mqtt,
        "can_write": node_role != "standby" && role.is_some_and(|r| r >= Role::Operator),
        // Whether something is hidden or cannot be operated because of the role.
        "limited": !Scope::of(&st, &user).everything(),
        "can_audit": role.is_some_and(|r| r >= Role::Engineer),
        "can_engineer": st.config.is_some() && role.is_some_and(|r| r >= Role::Engineer),
    }))
    .into_response()
}

async fn tags(State(st): State<St>, headers: HeaderMap) -> Response {
    if let Err(r) = require(&st, &headers, Role::Viewer) {
        return r;
    }
    let mut list: Vec<TagInfo> = st
        .live
        .tags
        .read()
        .map(|t| t.values().cloned().collect())
        .unwrap_or_default();
    list.sort_by(|a, b| a.name.cmp(&b.name));
    let scope = Scope::asking(&st, &headers);
    let list = list
        .into_iter()
        .filter(|t| scope.sees_tag(&t.name))
        .map(|row| Shown {
            view_only: !scope.operates_tag(&row.name),
            row,
        });
    Json(list.collect::<Vec<_>>()).into_response()
}

fn snapshot(live: &Live, scope: &Scope) -> Vec<serde_json::Value> {
    let mut out: Vec<(String, serde_json::Value)> = live
        .values
        .read()
        .map(|v| {
            v.iter()
                .filter(|(k, _)| scope.sees_tag(k))
                .map(|(k, s)| (k.to_string(), sample_json(k, s)))
                .collect()
        })
        .unwrap_or_default();
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out.into_iter().map(|x| x.1).collect()
}

async fn values(State(st): State<St>, headers: HeaderMap) -> Response {
    if let Err(r) = require(&st, &headers, Role::Viewer) {
        return r;
    }
    Json(snapshot(&st.live, &Scope::asking(&st, &headers))).into_response()
}

#[derive(Deserialize)]
struct WsQ {
    /// `alarms=false`: without the alarm list, for screens that follow `/api/alarms/ws`.
    alarms: Option<bool>,
    /// `scoped=true`: only the tags the client asks for, see [`crate::live_stream`].
    #[serde(default)]
    scoped: bool,
}

async fn ws(
    State(st): State<St>,
    headers: HeaderMap,
    Query(q): Query<WsQ>,
    upgrade: WebSocketUpgrade,
) -> Response {
    let user = match require(&st, &headers, Role::Viewer) {
        Ok(u) => u,
        Err(r) => return r,
    };
    let watch = Watch::new(st.clone(), user);
    if q.scoped {
        return upgrade
            .max_message_size(crate::live_stream::MAX_MESSAGE)
            .on_upgrade(move |socket| crate::live_stream::serve(st, socket, watch));
    }
    upgrade.on_upgrade(move |socket| live_socket(st, socket, q.alarms.unwrap_or(true), watch))
}

/// Sends `{"snapshot":[...]}` first, then `{"updates":[...]}` at most every 100 ms and
/// (with `alarms`) the whole alarm list at most every second.
async fn live_socket(st: St, mut socket: WebSocket, alarms: bool, mut watch: Watch) {
    let _connection = crate::diagnostics::Connection::new(st.live.clone());
    let mut rx = st.live.tx.subscribe();
    let mut arx = st.live.alarm_tx.subscribe();
    let mut first = json!({ "snapshot": snapshot(&st.live, watch.scope()) });
    if alarms {
        first["alarms"] = json!(crate::alarms::visible(&st.live, watch.scope()));
    }
    if socket
        .send(Message::Text(first.to_string().into()))
        .await
        .is_err()
    {
        return;
    }
    let mut pending: HashMap<Arc<str>, Sample> = HashMap::new();
    let mut tick = tokio::time::interval(Duration::from_millis(100));
    let (mut alarms_changed, mut alarms_sent) = (false, tokio::time::Instant::now());
    loop {
        tokio::select! {
            r = rx.recv() => match r {
                Ok(batch) => for u in batch.iter().filter(|u| watch.sees_tag(&u.tag)) { pending.insert(u.tag.clone(), u.sample.clone()); },
                Err(broadcast::error::RecvError::Lagged(_)) => {
                    // Too slow: resend everything.
                    pending.clear();
                    let msg = json!({ "snapshot": snapshot(&st.live, watch.scope()) }).to_string();
                    if socket.send(Message::Text(msg.into())).await.is_err() { return; }
                }
                Err(_) => return,
            },
            a = arx.recv(), if alarms => match a {
                Ok(_) | Err(broadcast::error::RecvError::Lagged(_)) => alarms_changed = true,
                Err(_) => return,
            },
            _ = tick.tick() => {
                if watch.changed() {
                    pending.clear();
                    alarms_changed = alarms;
                    let msg = json!({ "snapshot": snapshot(&st.live, watch.scope()) }).to_string();
                    if socket.send(Message::Text(msg.into())).await.is_err() { return; }
                }
                if alarms_changed && alarms_sent.elapsed() >= Duration::from_secs(1) {
                    (alarms_changed, alarms_sent) = (false, tokio::time::Instant::now());
                    let msg = json!({ "alarms": crate::alarms::visible(&st.live, watch.scope()) }).to_string();
                    if socket.send(Message::Text(msg.into())).await.is_err() { return; }
                }
                if !pending.is_empty() {
                    let ups: Vec<serde_json::Value> = pending.drain().map(|(k, s)| sample_json(&k, &s)).collect();
                    if socket.send(Message::Text(json!({ "updates": ups }).to_string().into())).await.is_err() { return; }
                }
            }
            m = socket.recv() => match m {
                Some(Ok(Message::Close(_))) | None | Some(Err(_)) => return,
                _ => {}
            },
        }
    }
}

async fn objects(State(st): State<St>, headers: HeaderMap) -> Response {
    if let Err(r) = require(&st, &headers, Role::Viewer) {
        return r;
    }
    let list = st
        .live
        .objects
        .read()
        .map(|o| o.clone())
        .unwrap_or_default();
    Json(Scope::asking(&st, &headers).objects(list)).into_response()
}

async fn scripts(State(st): State<St>, headers: HeaderMap) -> Response {
    if let Err(r) = require(&st, &headers, Role::Viewer) {
        return r;
    }
    let mut list = st
        .live
        .scripts
        .read()
        .map(|s| s.clone())
        .unwrap_or_default();
    // `<object>.<script>`, like a tag.
    let scope = Scope::asking(&st, &headers);
    list.retain(|id, _| scope.sees_tag(id));
    Json(list).into_response()
}

#[derive(Deserialize)]
struct HistQ {
    tag: String,
    from: DateTime<Utc>,
    to: DateTime<Utc>,
    /// Bucket size in seconds; without it raw samples are returned.
    bucket: Option<f64>,
}

async fn history(State(st): State<St>, headers: HeaderMap, Query(q): Query<HistQ>) -> Response {
    if let Err(r) = require(&st, &headers, Role::Viewer) {
        return r;
    }
    if !Scope::asking(&st, &headers).sees_tag(&q.tag) {
        return (StatusCode::FORBIDDEN, "not visible for your role").into_response();
    }
    let client = match skipper_historian::connect(&st.historian_conn).await {
        Ok(c) => c,
        Err(e) => return (StatusCode::SERVICE_UNAVAILABLE, e.to_string()).into_response(),
    };
    let result = match q.bucket {
        Some(b) if b > 0.0 => skipper_historian::reader::aggregate(&client, &q.tag, q.from, q.to, Duration::from_secs_f64(b))
            .await
            .map(|rows| rows.iter().map(|a| json!({ "ts": a.bucket, "avg": a.avg, "min": a.min, "max": a.max, "last": a.last })).collect::<Vec<_>>()),
        _ => skipper_historian::reader::raw(&client, &q.tag, q.from, q.to, 20_000)
            .await
            .map(|rows| rows.iter().map(|p| json!({ "ts": p.ts, "v": p.value_num, "text": p.value_text, "good": p.quality.is_good() })).collect::<Vec<_>>()),
    };
    match result {
        Ok(rows) => Json(rows).into_response(),
        Err(e) => {
            warn!(error = %e, "history query failed");
            (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response()
        }
    }
}

#[derive(Deserialize)]
struct AuditQ {
    limit: Option<i64>,
    object: Option<String>,
    user: Option<String>,
}

async fn audit(State(st): State<St>, headers: HeaderMap, Query(q): Query<AuditQ>) -> Response {
    if let Err(r) = require(&st, &headers, Role::Engineer) {
        return r;
    }
    let Some(log) = &st.audit_log else {
        return (StatusCode::SERVICE_UNAVAILABLE, "no audit database").into_response();
    };
    let query = AuditQuery {
        limit: q.limit.unwrap_or(200).min(5000),
        object: q.object,
        user: q.user,
        ..Default::default()
    };
    match log.query(&query).await {
        Ok(ev) => Json(ev).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

#[derive(Deserialize)]
struct JournalQ {
    limit: Option<i64>,
    tag: Option<String>,
}

async fn journal(State(st): State<St>, headers: HeaderMap, Query(q): Query<JournalQ>) -> Response {
    if let Err(r) = require(&st, &headers, Role::Viewer) {
        return r;
    }
    let mut client = match skipper_historian::connect(&st.historian_conn).await {
        Ok(c) => c,
        Err(e) => return (StatusCode::SERVICE_UNAVAILABLE, e.to_string()).into_response(),
    };
    if let Err(e) = skipper_alarms::journal::migrate(&mut client).await {
        return (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response();
    }
    let scope = Scope::asking(&st, &headers);
    match skipper_alarms::journal::query(
        &client,
        None,
        None,
        q.tag.as_deref(),
        q.limit.unwrap_or(200).min(5000),
    )
    .await
    {
        Ok(mut rows) => {
            rows.retain(|r| scope.sees_tag(&r.tag));
            Json(rows).into_response()
        }
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}
