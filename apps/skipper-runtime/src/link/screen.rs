//! A screen server: one runtime that shows the values and alarms of all nodes together.
//!
//! With `[config_db] screen = true` the runtime reads no PLCs, runs no scripts and stores
//! nothing. It takes the deployed objects from the configuration database and everything
//! that moves from the servers of the nodes ([`crate::link`]). The rest of the runtime works
//! as always on that copy ([`Live`]): displays, alarm list, trends, engineering.
//!
//! * A connection to every server of every node, active or standby. A take-over is seen at
//!   once, because the connection to the new active server is already there.
//! * Without an active server of a node its values become bad (the last value stays) and its
//!   alarms stay in the list as they were last known. Every screen says so
//!   (`/links.js`, `GET /api/links`).
//! * A command goes to the active server of the node that owns the tag or the alarm, once.
//!   Without an answer nobody knows whether it was carried out, and the user is told that.
//! * Several screen servers can run beside each other; they do not know each other.

mod connection;

use crate::alarms::Change;
use crate::api::{require, ApiState, Live, TagInfo, WriteError};
use crate::auth::Role;
use crate::config::{expand_env, Config};
use crate::link::{AlarmItem, Command, Done, NodeState, Refusal, Wire};
use crate::scriptserver::{self, ScriptServer};
use crate::{plan_from_db, storage};
use anyhow::{bail, Context, Result};
use axum::extract::State;
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use chrono::Utc;
use serde::Serialize;
use serde_json::json;
use skipper_alarms::{Key, Transition};
use skipper_audit::{AuditEvent, Category};
use skipper_config::ConfigStore;
use skipper_core::{BadReason, Quality, Sample, Value};
use skipper_model::placement::Placement;
use skipper_s7::TagUpdate;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{Arc, Mutex, OnceLock, RwLock};
use std::time::Duration;
use tokio::sync::{mpsc, oneshot};
use tracing::{error, info};

/// How often to look for other servers and a new deployment.
const REFRESH: Duration = Duration::from_secs(2);
const DB_WAIT: Duration = Duration::from_secs(5);
/// Longer than a PLC may take to answer the server.
const ANSWER_WAIT: Duration = Duration::from_secs(15);

/// Node and name of a server.
pub type ServerId = (String, String);
type Call = (Command, oneshot::Sender<Result<Done, Refusal>>);

/// What is known of one server.
#[derive(Default)]
struct Known {
    connected: bool,
    state: NodeState,
    /// Counts up over all servers: the latest one to become active is the active one.
    active_since: u64,
    error: Option<String>,
    calls: Option<mpsc::Sender<Call>>,
}

#[derive(Default)]
pub struct Screen {
    servers: RwLock<BTreeMap<ServerId, Known>>,
    placement: RwLock<Placement>,
    /// PLCs in the deployment.
    plcs: RwLock<Vec<String>>,
    /// Which server sent the value of a tag last.
    values: Mutex<HashMap<Arc<str>, Arc<ServerId>>>,
    /// Which node has an alarm.
    alarms: Mutex<HashMap<Key, String>>,
    /// Names of the script servers.
    script_nodes: RwLock<HashSet<String>>,
    /// Set when this server is a script server itself.
    pub runs_scripts: OnceLock<Arc<ScriptServer>>,
}

#[derive(Debug, PartialEq, Serialize)]
struct NodeLink {
    node: String,
    /// There is an active server and it sends.
    ok: bool,
    /// A script server: it has no values or alarms.
    scripts: bool,
    /// Nodes that still run scripts themselves; until they stop, the script server waits.
    waits_for: Vec<String>,
    servers: Vec<ServerLink>,
}

#[derive(Debug, PartialEq, Serialize)]
struct ServerLink {
    name: String,
    connected: bool,
    active: bool,
    error: Option<String>,
}

impl Screen {
    /// The active server of a node.
    fn active(&self, node: &str) -> Option<mpsc::Sender<Call>> {
        let servers = self.servers.read().ok()?;
        servers
            .iter()
            .filter(|((n, _), k)| n == node && k.connected && k.state.active)
            .max_by_key(|(_, k)| k.active_since)
            .and_then(|(_, k)| k.calls.clone())
    }

    async fn call(&self, node: &str, command: Command) -> Result<Done, Refusal> {
        self.call_within(node, command, ANSWER_WAIT).await
    }

    async fn call_within(
        &self,
        node: &str,
        command: Command,
        longest: Duration,
    ) -> Result<Done, Refusal> {
        let gone = || Refusal::unavailable(format!("no connection to the active server of {node}"));
        let calls = self.active(node).ok_or_else(gone)?;
        let (tx, rx) = oneshot::channel();
        calls.try_send((command, tx)).map_err(|_| gone())?;
        match tokio::time::timeout(longest, rx).await {
            Ok(Ok(r)) => r,
            // Not again on another server: a command must never be carried out twice.
            _ => Err(Refusal {
                status: StatusCode::GATEWAY_TIMEOUT.as_u16(),
                error: format!("no answer from {node}: check whether the command was carried out"),
            }),
        }
    }

    /// Let the node of the tag write it. Returns the value before.
    pub async fn write(
        &self,
        info: &TagInfo,
        text: &str,
        by: &str,
    ) -> Result<Option<Value>, WriteError> {
        // Another script server may be active by now.
        let script = by.starts_with("script:");
        if script && self.runs_scripts.get().is_some_and(|s| !s.holds()) {
            let e = "this script server is not the active one any more";
            return Err(WriteError::Remote(Refusal::unavailable(e)));
        }
        let node = match skipper_model::internal::node_of(&info.device) {
            Some(node) => node.to_string(),
            None => self.placement().owner(&info.device).to_string(),
        };
        let command = Command::Write {
            tag: info.name.clone(),
            text: text.to_string(),
            by: by.to_string(),
        };
        match self.call(&node, command).await {
            Ok(Done::Written { old }) => Ok(old.and_then(|w| w.open().1.value)),
            Ok(_) => Err(WriteError::Device("unexpected answer".into())),
            Err(r) => Err(WriteError::Remote(r)),
        }
    }

    /// Let the node of the database run a procedure.
    pub async fn run(
        &self,
        device: &str,
        call: crate::procedures::Call,
        longest: Duration,
    ) -> Result<crate::procedures::Answer, Refusal> {
        let script = call.by.starts_with("script:");
        if script && self.runs_scripts.get().is_some_and(|s| !s.holds()) {
            let e = "this script server is not the active one any more";
            return Err(Refusal::unavailable(e));
        }
        let node = self.placement().owner(device).to_string();
        let command = Command::Procedure(call);
        match self.call_within(&node, command, longest).await? {
            Done::Ran(a) => Ok(a),
            _ => Err(Refusal::unavailable("unexpected answer")),
        }
    }

    /// Let every node do its part. Returns what was done, and what went wrong.
    pub async fn change_alarms(&self, change: Change) -> (Vec<Transition>, Option<Refusal>) {
        let mut parts: BTreeMap<String, Vec<(String, String)>> = BTreeMap::new();
        if let Ok(owner) = self.alarms.lock() {
            for i in change.items {
                let key: Key = (Arc::from(i.0.as_str()), i.1.clone());
                if let Some(node) = owner.get(&key) {
                    parts.entry(node.clone()).or_default().push(i);
                }
            }
        }
        let calls = parts.into_iter().map(|(node, items)| {
            let part = Change {
                items,
                by: change.by.clone(),
                what: change.what.clone(),
            };
            async move { self.call(&node, Command::Alarms(part)).await }
        });
        let (mut done, mut error) = (Vec::new(), None);
        for r in futures_util::future::join_all(calls).await {
            match r {
                Ok(Done::Alarms(t)) => done.extend(t),
                Ok(_) => {}
                Err(r) => error = Some(r),
            }
        }
        (done, error)
    }

    /// Empty the memory of a script on the server that runs it.
    pub async fn forget_script(&self, script: &str) -> Result<(), Refusal> {
        let runs =
            |k: &Known| k.connected && k.state.active && k.state.scripts.contains_key(script);
        let node = self.servers.read().ok().and_then(|s| {
            let mut found = s.iter().filter(|(_, k)| runs(k)).map(|((n, _), _)| n);
            found.next().cloned()
        });
        let node = node.ok_or_else(|| Refusal::unavailable("no server runs this script now"))?;
        let script = script.to_string();
        self.call(&node, Command::ForgetScript { script })
            .await
            .map(|_| ())
    }

    /// Values come in from at least one node.
    pub fn has_active_node(&self) -> bool {
        self.servers
            .read()
            .is_ok_and(|s| s.values().any(|k| k.connected && k.state.active))
    }

    /// Values of this node come in.
    pub fn is_active(&self, node: &str) -> bool {
        self.active(node).is_some()
    }

    /// Nodes that run scripts themselves.
    pub fn nodes_with_scripts(&self) -> Vec<String> {
        let mut out: Vec<String> = match self.servers.read() {
            Ok(s) => s
                .iter()
                .filter(|(_, k)| k.connected && k.state.active && !k.state.scripts.is_empty())
                .map(|((n, _), _)| n.clone())
                .collect(),
            Err(_) => Vec::new(),
        };
        out.dedup();
        out
    }

    pub fn placement(&self) -> Placement {
        self.placement.read().map(|p| p.clone()).unwrap_or_default()
    }

    /// Every PLC with the status its node gives, as [`Live::driver_status`] does for own ones.
    pub fn driver_status(&self) -> Vec<serde_json::Value> {
        let mut known: BTreeMap<String, serde_json::Value> = BTreeMap::new();
        if let Ok(s) = self.servers.read() {
            for k in s.values().filter(|k| k.connected && k.state.active) {
                for d in &k.state.drivers {
                    if let Some(name) = d["name"].as_str() {
                        known.insert(name.to_string(), d.clone());
                    }
                }
            }
        }
        let plcs = self.plcs.read().map(|p| p.clone()).unwrap_or_default();
        plcs.into_iter()
            .map(|name| {
                known.remove(&name).unwrap_or_else(|| {
                    let status =
                        skipper_driver::DriverStatus::new(skipper_driver::LinkState::Stopped, []);
                    json!({ "name": name, "status": status })
                })
            })
            .collect()
    }

    fn links(&self) -> Vec<NodeLink> {
        let mut out: Vec<NodeLink> = Vec::new();
        let Ok(servers) = self.servers.read() else {
            return out;
        };
        let runs_scripts = self.placement().scripts;
        let script_nodes = self.script_nodes.read().map(|s| s.clone());
        let script_nodes = script_nodes.unwrap_or_default();
        for ((node, name), k) in servers.iter() {
            let scripts = script_nodes.contains(node);
            // One that is not in use yet may be off.
            if scripts && runs_scripts.as_ref() != Some(node) {
                continue;
            }
            let active = k.connected && k.state.active;
            let server = ServerLink {
                name: name.clone(),
                connected: k.connected,
                active,
                error: k.error.clone(),
            };
            match out.last_mut().filter(|l| &l.node == node) {
                Some(l) => {
                    l.ok |= active;
                    l.waits_for.extend(k.state.waits_for.iter().cloned());
                    l.servers.push(server);
                }
                None => out.push(NodeLink {
                    node: node.clone(),
                    ok: active,
                    scripts,
                    waits_for: k.state.waits_for.clone(),
                    servers: vec![server],
                }),
            }
        }
        // A node that never had a server here still owns PLCs.
        if let Ok(p) = self.placement.read() {
            let owners: HashSet<&str> = std::iter::once(p.default_node.as_str())
                .chain(p.devices.values().map(String::as_str))
                // On the script server itself the page would only say that it is itself.
                .chain(
                    p.scripts
                        .as_deref()
                        .filter(|_| self.runs_scripts.get().is_none()),
                )
                .collect();
            for node in owners {
                if !node.is_empty() && !out.iter().any(|l| l.node == node) {
                    out.push(NodeLink {
                        node: node.to_string(),
                        ok: false,
                        scripts: runs_scripts.as_deref() == Some(node),
                        waits_for: Vec::new(),
                        servers: Vec::new(),
                    });
                }
            }
        }
        out.sort_by(|a, b| a.node.cmp(&b.node));
        out
    }

    // ---- What the connections report ----

    fn connected(&self, id: &ServerId, calls: mpsc::Sender<Call>) {
        if let Ok(mut s) = self.servers.write() {
            let k = s.entry(id.clone()).or_default();
            *k = Known {
                connected: true,
                calls: Some(calls),
                ..Default::default()
            };
        }
    }

    fn disconnected(&self, live: &Live, id: &ServerId, error: String) {
        let mut was = false;
        if let Ok(mut s) = self.servers.write() {
            if let Some(k) = s.get_mut(id) {
                was = k.connected;
                *k = Known {
                    error: Some(error),
                    ..Default::default()
                };
            } else {
                let k = Known {
                    error: Some(error),
                    ..Default::default()
                };
                s.insert(id.clone(), k);
            }
        }
        if was {
            self.stopped(live, id);
        }
    }

    fn state(&self, live: &Live, id: &ServerId, state: NodeState) {
        let mut stopped = false;
        if let Ok(mut s) = self.servers.write() {
            let next = s.values().map(|k| k.active_since).max().unwrap_or(0) + 1;
            if let Some(k) = s.get_mut(id) {
                if state.active != k.state.active {
                    info!(node = %id.0, server = %id.1, active = state.active, "server changed");
                    stopped = !state.active;
                    k.active_since = next;
                }
                k.state = state.clone();
            }
        }
        // On a script server those are its own.
        if state.active && self.runs_scripts.get().is_none() {
            if let Ok(mut s) = live.scripts.write() {
                s.extend(state.scripts);
            }
        }
        if stopped {
            self.stopped(live, id);
        }
    }

    /// The connection ended, or the server is not active any more. A server that hung for a
    /// while sends for a moment as if it is still the active one. The real one sends only
    /// changes, so let it put everything right.
    fn stopped(&self, live: &Live, id: &ServerId) {
        self.values_gone(live, id, None);
        if let Some(calls) = self.active(&id.0) {
            let _ = calls.try_send((Command::Resend, oneshot::channel().0));
        }
    }

    fn values(&self, live: &Live, id: &Arc<ServerId>, v: Vec<Wire>) {
        let batch: Vec<TagUpdate> = v
            .into_iter()
            .map(|w| {
                let (tag, sample) = w.open();
                TagUpdate {
                    device: Arc::from(""),
                    tag,
                    sample,
                }
            })
            .collect();
        if let Ok(mut from) = self.values.lock() {
            for u in &batch {
                from.insert(u.tag.clone(), id.clone());
            }
        }
        live.apply(Arc::new(batch));
    }

    /// Values this server does not send (any more): keep the last one, but say it is old.
    /// `except`: tags it did just send.
    fn values_gone(&self, live: &Live, id: &ServerId, except: Option<&HashSet<Arc<str>>>) {
        let mut gone = Vec::new();
        if let Ok(mut from) = self.values.lock() {
            from.retain(|tag, server| {
                let keep = **server != *id || except.is_some_and(|e| e.contains(tag));
                if !keep {
                    gone.push(tag.clone());
                }
                keep
            });
        }
        let now = Utc::now();
        let batch: Vec<TagUpdate> = match live.values.read() {
            Ok(v) => gone
                .into_iter()
                .map(|tag| TagUpdate {
                    device: Arc::from(""),
                    sample: Sample {
                        value: v.get(&tag).and_then(|s| s.value.clone()),
                        quality: Quality::Bad(BadReason::NotConnected),
                        timestamp: now,
                    },
                    tag,
                })
                .collect(),
            Err(_) => return,
        };
        if !batch.is_empty() {
            live.apply(Arc::new(batch));
        }
    }

    fn alarms(
        &self,
        live: &Live,
        node: &str,
        full: bool,
        items: Vec<AlarmItem>,
        transitions: Vec<Transition>,
    ) {
        let (Ok(mut owner), Ok(mut e)) = (self.alarms.lock(), live.alarms.lock()) else {
            return;
        };
        if full {
            let now: HashSet<&Key> = items.iter().map(|i| &i.key).collect();
            owner.retain(|k, n| {
                let keep = n != node || now.contains(k);
                if !keep {
                    e.mirror(k.clone(), None, None);
                }
                keep
            });
            e.mirrored();
        }
        for i in items {
            if i.state.is_some() || i.shelf.is_some() {
                owner.insert(i.key.clone(), node.to_string());
            } else if owner.get(&i.key).is_some_and(|n| n != node) {
                // It moved to another node, which has it now.
                continue;
            } else {
                owner.remove(&i.key);
            }
            e.mirror(i.key, i.state, i.shelf);
        }
        drop((owner, e));
        live.emit(transitions);
    }
}

/// Run as a screen server until the service stops.
pub async fn run(cfg: &Config, check: bool) -> Result<()> {
    let db = cfg.config_db.as_ref().context("[config_db] is missing")?;
    if (cfg.redundancy.is_some() && !db.scripts) || !cfg.plcs.is_empty() {
        bail!("a screen server reads no PLCs: [redundancy] and [[plc]] do not go with [config_db] screen = true");
    }
    if db.screen && db.scripts {
        bail!("[config_db]: choose screen or scripts, one server cannot be both");
    }
    let api = cfg.api.as_ref().context("a screen server needs [api]")?;
    let store = Arc::new(ConfigStore::connect(&expand_env(&db.conn)?).await?);
    if check {
        let what = if db.scripts { "script" } else { "screen" };
        println!("configuration OK: {what} server");
        return Ok(());
    }
    let environments = crate::environments::Environments::new(cfg);
    let simulation = environments.simulation();
    let historian_conn = expand_env(&cfg.historian.conn)?;
    let spool_dir = cfg.storage.spool_dir.as_deref();
    let (audit_log, audit) = storage::open_audit(cfg, spool_dir).await?;
    crate::session::set_environment(environments.id());

    let mut stop = std::pin::pin!(crate::shutdown_signal());
    // A deployment goes to all nodes together, so that of the default node has everything.
    let node = loop {
        if let Some(n) = store.nodes().await?.into_iter().next() {
            break n.name;
        }
        info!("no server that reads PLCs has started yet: waiting for it");
        tokio::select! {
            () = &mut stop => return Ok(()),
            () = tokio::time::sleep(REFRESH) => {}
        }
    };

    let live = Live::new(simulation);
    let screen = Arc::new(Screen::default());
    let _ = live.screen.set(screen.clone());
    let server = db.scripts.then(|| scriptserver::server_name(cfg, &audit));
    if let Some(name) = &server {
        if !store.register_script_node(&db.node).await? {
            bail!(
                "node `{}` reads PLCs: give the script server another name",
                db.node
            );
        }
        crate::set_role(&live, cfg.redundancy.is_some(), false);
        let s = ScriptServer::new(name.clone());
        let _ = screen.runs_scripts.set(Arc::new(s));
        crate::monitor::watch(live.clone(), db.node.clone(), 0);
    }
    let mut deployment = load(&store, &node, &live, &screen).await?;
    crate::alarms::feed::spawn(live.clone());
    let system = |action: &str| {
        AuditEvent::new(Category::System, action, "skipper-runtime")
            .details(json!({ "version": env!("CARGO_PKG_VERSION"), "screen_server": db.node }))
    };
    audit.record(system("service_start")).await;
    crate::monitor::started(deployment);
    info!(name = %db.node, ?deployment, "screen server starting");
    crate::serve_api(crate::Serve {
        cfg,
        api,
        live: live.clone(),
        audit: audit.clone(),
        audit_log,
        historian_conn: historian_conn.clone(),
        environments: environments.clone(),
        deploy_node: node.clone(),
        server: server.clone(),
    })
    .await?;
    let runner = match server {
        Some(_) => Some(scriptserver::start(cfg, &live, &screen, &audit, &store, &node).await?),
        None => None,
    };

    let mut connections = connection::Connections::default();
    let mut tick = tokio::time::interval(REFRESH);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut failed = false;
    loop {
        tokio::select! {
            () = &mut stop => break,
            _ = tick.tick() => {}
        }
        let refresh = async {
            let mut servers = store.servers().await?;
            if runner.is_none() {
                let scripts = store.script_servers().await?;
                if let Ok(mut s) = screen.script_nodes.write() {
                    *s = scripts.iter().map(|s| s.node.clone()).collect();
                }
                servers.extend(scripts);
            }
            connections.follow(servers, &live, &screen);
            if store.latest_deployment(&node).await? != deployment {
                deployment = load(&store, &node, &live, &screen).await?;
                info!(?deployment, "new deployment");
            }
            anyhow::Ok(())
        };
        let r = tokio::time::timeout(DB_WAIT, refresh).await;
        match r.unwrap_or_else(|_| Err(anyhow::anyhow!("no answer"))) {
            Ok(()) => failed = false,
            // The connections go on without the database.
            Err(e) if !failed => {
                failed = true;
                crate::monitor::config_db_unavailable(&e.to_string());
            }
            Err(_) => {}
        }
        tidy(&live);
    }
    info!("stopping");
    if let Some(r) = runner {
        r.stop().await;
    }
    environments.stop_all().await;
    audit.record(system("service_stop")).await;
    Ok(())
}

/// Take over the deployed tags and objects of all nodes.
async fn load(
    store: &ConfigStore,
    node: &str,
    live: &Live,
    screen: &Screen,
) -> Result<Option<i64>> {
    let plan = match plan_from_db(store, node, live.simulation, true).await {
        Ok(p) => p,
        Err(e) => {
            error!(error = %e, "deployment cannot be loaded");
            return Err(e);
        }
    };
    let placement = store.deployed_placement(node).await?;
    if let Ok(mut p) = screen.placement.write() {
        *p = placement.unwrap_or_else(|| Placement {
            default_node: node.to_string(),
            ..Default::default()
        });
    }
    if let Ok(mut p) = screen.plcs.write() {
        *p = plan.drivers.iter().map(|d| d.name.clone()).collect();
    }
    if let (Ok(mut s), None) = (live.scripts.write(), screen.runs_scripts.get()) {
        s.clear();
    }
    live.procedures.install(&plan.drivers);
    live.install(plan.tags, &[], plan.deployment);
    if let Ok(mut o) = live.objects.write() {
        *o = plan.objects;
    }
    Ok(plan.deployment)
}

/// Forget values of tags that are not deployed any more. A good one may belong to a
/// deployment that is not loaded here yet.
fn tidy(live: &Live) {
    if let (Ok(tags), Ok(mut v)) = (live.tags.read(), live.values.write()) {
        v.retain(|t, s| s.quality.is_good() || tags.contains_key(t.as_ref()));
    }
}

type St = Arc<ApiState>;

pub fn routes() -> Router<St> {
    Router::new()
        .route("/links.js", get(script))
        .route("/api/links", get(links))
}

async fn script() -> Response {
    let headers = [
        (header::CONTENT_TYPE, "text/javascript; charset=utf-8"),
        (header::CACHE_CONTROL, "no-cache"),
    ];
    (headers, include_str!("../../web/links.js")).into_response()
}

/// `null` on a server that reads its own PLCs.
async fn links(State(st): State<St>, headers: HeaderMap) -> Response {
    if let Err(r) = require(&st, &headers, Role::Viewer) {
        return r;
    }
    Json(st.live.screen.get().map(|s| s.links())).into_response()
}

#[cfg(test)]
mod tests;
