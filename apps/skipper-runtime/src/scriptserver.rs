//! A script server: one runtime, or a redundant pair, that runs the scripts of all nodes.
//!
//! With `[config_db] scripts = true` the runtime reads no PLCs. It is a screen server
//! ([`crate::link::screen`]) with a script host: it has the values of all nodes, and a script
//! writes through the active server of the node that owns the tag. It runs scripts only when
//! an engineer chose it on the page *Servers* and deployed.
//!
//! Two servers must never run the same script:
//!
//! * within a pair the lease decides, in the configuration database or with three votes
//!   ([`crate::votes`]), as for PLC servers. A
//!   server that could not renew it in time refuses the writes of its own scripts at once
//!   ([`ScriptServer::holds`]), also when the scripts themselves still have to stop;
//! * after a deployment that moves the scripts it waits until no node reports scripts of its
//!   own, and a node that still runs them refuses writes of scripts from here;
//! * without values it does not run them, and leaves them to the other server.

use crate::api::Live;
use crate::config::{expand_env, Config};
use crate::link::screen::Screen;
use crate::monitor::{self, LeaseWatch};
use crate::scripts::{self, ScriptEvent, ScriptHost};
use crate::votes::{Keeper, Look, Pair, Servers};
use crate::Audit;
use anyhow::{Context, Result};
use skipper_audit::{AuditEvent, Category};
use skipper_config::ConfigStore;
use skipper_model::ResolvedScript;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::{mpsc, watch};
use tokio::task::JoinHandle;
use tokio::time::Instant;
use tracing::{error, info, warn};

const LOOK: Duration = Duration::from_millis(200);
/// Without values for this long the other server may try. Longer than a switch-over of a node.
const NO_VALUES: Duration = Duration::from_secs(10);
/// Nodes get a new deployment a bit later than this server; say so only after this time.
const PATIENCE: Duration = Duration::from_secs(30);

pub struct ScriptServer {
    name: String,
    /// The scripts may write until then.
    until: Mutex<Option<Instant>>,
    waits_for: Mutex<Vec<String>>,
}

impl ScriptServer {
    pub fn new(name: String) -> ScriptServer {
        ScriptServer {
            name,
            until: Mutex::new(None),
            waits_for: Mutex::default(),
        }
    }

    /// Whether this is the active script server at this moment.
    pub fn holds(&self) -> bool {
        self.until
            .lock()
            .is_ok_and(|u| u.is_some_and(|u| Instant::now() < u))
    }

    fn hold(&self, until: Option<Instant>) {
        if let Ok(mut u) = self.until.lock() {
            *u = until;
        }
    }

    pub fn waits_for(&self) -> Vec<String> {
        self.waits_for.lock().map(|w| w.clone()).unwrap_or_default()
    }

    fn wait_for(&self, group: &str, nodes: Vec<String>) {
        if let Ok(mut w) = self.waits_for.lock() {
            if *w != nodes && !nodes.is_empty() {
                monitor::scripts_wait(group, &nodes);
            }
            *w = nodes;
        }
    }
}

/// Name of this server within its pair.
pub fn server_name(cfg: &Config, audit: &Audit) -> String {
    let own = cfg.redundancy.as_ref().and_then(|r| r.node_id.clone());
    own.unwrap_or_else(|| audit.station.clone())
}

pub struct Handle {
    stop: watch::Sender<bool>,
    task: JoinHandle<()>,
}

impl Handle {
    /// Stop the scripts and hand over at once.
    pub async fn stop(self) {
        let _ = self.stop.send(true);
        let _ = self.task.await;
    }
}

/// `node`: whose deployment to follow; a deployment goes to all nodes together.
pub async fn start(
    cfg: &Config,
    live: &Arc<Live>,
    screen: &Arc<Screen>,
    audit: &Arc<Audit>,
    store: &Arc<ConfigStore>,
    node: &str,
) -> Result<Handle> {
    let db = cfg.config_db.as_ref().context("[config_db] is missing")?;
    let own = screen.runs_scripts.get().context("no script server")?;
    if !cfg.scripts.enabled {
        warn!("[scripts] enabled = false: this script server runs nothing");
    }
    let history = expand_env(&cfg.historian.conn)?;
    live.script_memory
        .persist(&history, &own.name, cfg.redundancy.is_some());
    let (stop, stopped) = watch::channel(false);
    let (events, rx) = mpsc::channel(1024);
    crate::spawn_script_events(live, audit, rx);
    let lease = match &cfg.redundancy {
        Some(r) => Some(Lease {
            // Its own connection: reading a deployment must not hold up the lease.
            store: Arc::new(ConfigStore::connect(&expand_env(&db.conn)?).await?),
            votes: Servers::new(r)?,
            keeper: None,
            group: r.group.clone(),
            ttl: Duration::from_millis(r.ttl_ms.max(500)),
            server: own.clone(),
        }),
        None => None,
    };
    let runner = Runner {
        python: cfg.scripts.python.clone(),
        enabled: cfg.scripts.enabled,
        node: node.to_string(),
        me: db.node.clone(),
        live: live.clone(),
        screen: screen.clone(),
        audit: audit.clone(),
        store: store.clone(),
        server: own.clone(),
        events,
        plan: None,
        hosts: Vec::new(),
        failed: None,
        waiting: None,
    };
    let task = tokio::spawn(runner.run(lease, stopped));
    Ok(Handle { stop, task })
}

struct Lease {
    store: Arc<ConfigStore>,
    /// Three votes that decide instead of the configuration database, when there are any.
    votes: Servers,
    /// Asks the votes, as long as this server wants to be active.
    keeper: Option<Arc<Keeper>>,
    group: String,
    ttl: Duration,
    server: Arc<ScriptServer>,
}

impl Lease {
    /// How often to look; a lease that is not renewed ends this much earlier.
    fn every(&self) -> Duration {
        // The keeper renews by itself: this is only a look at the result.
        self.ttl / if self.votes.is_empty() { 5 } else { 20 }
    }

    async fn ask(&mut self) -> Look {
        if !self.votes.is_empty() {
            let keeper = self.keeper.get_or_insert_with(|| {
                let pair = Pair {
                    group: self.group.clone(),
                    me: self.server.name.clone(),
                    ttl: self.ttl,
                };
                Keeper::spawn(self.votes.clone(), pair, self.store.clone())
            });
            return keeper.renewed();
        }
        // Counting from before the request keeps this on the safe side.
        let since = Instant::now();
        let renew = self
            .store
            .lease_detail(&self.group, &self.server.name, self.ttl);
        let outcome = match tokio::time::timeout(self.ttl / 5, renew).await {
            Ok(r) => r.map_err(|e| e.to_string()),
            Err(_) => Err("configuration database does not answer".into()),
        };
        Look {
            since,
            outcome,
            took: Some(since.elapsed()),
        }
    }

    /// Let the other server take over at once.
    async fn give_up(&mut self, held: bool) {
        self.server.hold(None);
        if let Some(k) = self.keeper.take() {
            k.release().await;
        } else if held {
            let release = self.store.release(&self.group, &self.server.name);
            let _ = tokio::time::timeout(self.ttl, release).await;
        }
    }

    /// Renew while `wanted`; tells in `held` whether this is the active server. Ends when
    /// nobody listens any more.
    async fn keep(mut self, mut wanted: watch::Receiver<bool>, held: watch::Sender<bool>) {
        let me = self.server.name.clone();
        let mut tick = tokio::time::interval(self.every());
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let mut until = Instant::now();
        let mut renewed = Instant::now();
        let mut watch = LeaseWatch::new(&self.group, &me, self.ttl).for_scripts();
        loop {
            tokio::select! {
                _ = tick.tick() => {}
                r = wanted.changed() => if r.is_err() { break },
            }
            if !*wanted.borrow_and_update() {
                let had = held.send_replace(false);
                self.give_up(had).await;
                continue;
            }
            let look = self.ask().await;
            if let Some(took) = look.took {
                watch.record(took, look.outcome.as_ref().err().map(String::as_str));
            }
            let error = match look.outcome {
                Ok(d) if d.held => {
                    until = look.since + self.ttl * 4 / 5;
                    renewed = look.since;
                    self.server.hold(Some(until));
                    if !held.send_replace(true) {
                        watch.became_active(&d);
                    }
                    continue;
                }
                Ok(d) => {
                    self.server.hold(None);
                    if held.send_replace(false) {
                        watch.became_standby(d.holder.as_deref());
                    }
                    continue;
                }
                Err(e) => e,
            };
            if Instant::now() + self.every() >= until && held.send_replace(false) {
                self.server.hold(None);
                watch.fenced(&error, renewed.elapsed());
            }
        }
        let had = held.send_replace(false);
        if had {
            watch.handed_over();
        }
        self.give_up(had).await;
    }
}

/// Scripts of one deployment.
struct Plan {
    deployment: Option<i64>,
    /// Per node of their objects: each its own script host, so that a slow script only holds
    /// up scripts of the same part of the plant, as when they ran there.
    scripts: BTreeMap<String, Vec<ResolvedScript>>,
}

struct Runner {
    python: String,
    enabled: bool,
    node: String,
    me: String,
    live: Arc<Live>,
    screen: Arc<Screen>,
    audit: Arc<Audit>,
    store: Arc<ConfigStore>,
    server: Arc<ScriptServer>,
    events: mpsc::Sender<ScriptEvent>,
    plan: Option<Plan>,
    hosts: Vec<ScriptHost>,
    /// Deployment that could not be loaded, and when to try again.
    failed: Option<Instant>,
    /// Since when other nodes keep the scripts from starting.
    waiting: Option<Instant>,
}

impl Runner {
    async fn run(mut self, lease: Option<Lease>, mut stop: watch::Receiver<bool>) {
        let redundant = lease.is_some();
        let (want, wanted) = watch::channel(false);
        let (held_tx, mut held) = watch::channel(false);
        let lease = lease.map(|l| tokio::spawn(l.keep(wanted, held_tx.clone())));
        let mut tick = tokio::time::interval(LOOK);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let mut values: Option<Instant> = None;
        let mut active = false;
        loop {
            tokio::select! {
                _ = stop.changed() => break,
                _ = tick.tick() => {}
                _ = held.changed() => {}
            }
            if self.screen.has_active_node() {
                values = Some(Instant::now());
            }
            let sees = values.is_some_and(|v| v.elapsed() < NO_VALUES);
            let changed = want.send_if_modified(|w| std::mem::replace(w, sees) != sees);
            if changed && !sees && active {
                monitor::scripts_without_values(&self.server.name, &self.me, NO_VALUES);
            }
            if !redundant {
                let far = Instant::now() + Duration::from_secs(3600);
                self.server.hold(sees.then_some(far));
                held_tx.send_replace(sees);
            }
            let holds = *held.borrow_and_update();
            if holds != active {
                active = holds;
                self.switched(redundant, active).await;
            }
            self.look(active).await;
        }
        info!("stopping scripts");
        self.stop_hosts().await;
        // Ends the lease task, which hands over at once.
        drop(want);
        if let Some(l) = lease {
            let _ = l.await;
        }
    }

    async fn switched(&mut self, redundant: bool, active: bool) {
        info!(server = %self.server.name, active, "script server changed");
        crate::set_role(&self.live, redundant, active);
        if !active {
            self.stop_hosts().await;
        }
        let action = if active {
            "became_active"
        } else {
            "became_standby"
        };
        let e =
            AuditEvent::new(Category::System, action, "skipper-runtime").object(self.me.clone());
        // Not waiting: the audit database may be away as well.
        let audit = self.audit.clone();
        tokio::spawn(async move { audit.record(e).await });
    }

    async fn stop_hosts(&mut self) {
        let hosts = std::mem::take(&mut self.hosts);
        futures_util::future::join_all(hosts.into_iter().map(ScriptHost::shutdown)).await;
    }

    /// Follow the deployment, and start the scripts when they may run here.
    async fn look(&mut self, active: bool) {
        let deployment = self.live.deployment.read().ok().and_then(|d| *d);
        if self.plan.as_ref().map(|p| p.deployment) != Some(deployment)
            && self.failed.is_none_or(|t| t <= Instant::now())
        {
            match self.load(deployment).await {
                Ok(plan) => {
                    self.failed = None;
                    self.stop_hosts().await;
                    let all: Vec<ResolvedScript> =
                        plan.scripts.values().flatten().cloned().collect();
                    info!(
                        ?deployment,
                        scripts = all.len(),
                        "scripts of the deployment"
                    );
                    if let Ok(mut s) = self.live.scripts.write() {
                        *s = scripts::not_run_yet(&all);
                    }
                    self.plan = Some(plan);
                }
                Err(e) => {
                    error!(error = %e, "scripts of the deployment cannot be loaded; keeping the running ones");
                    self.failed = Some(Instant::now() + Duration::from_secs(5));
                }
            }
        }
        let scripts = self.plan.as_ref().map(|p| &p.scripts);
        let Some(scripts) = scripts.filter(|s| active && self.enabled && !s.is_empty()) else {
            self.waiting = None;
            self.server.wait_for(&self.me, Vec::new());
            return;
        };
        if !self.hosts.is_empty() {
            return;
        }
        let others = self.screen.nodes_with_scripts();
        if !others.is_empty() {
            let since = *self.waiting.get_or_insert_with(Instant::now);
            if since.elapsed() > PATIENCE {
                self.server.wait_for(&self.me, others);
            }
            return;
        }
        self.waiting = None;
        self.server.wait_for(&self.me, Vec::new());
        for s in scripts.values() {
            scripts::announce(s);
            self.hosts.push(ScriptHost::spawn(
                self.python.clone(),
                s.clone(),
                self.live.clone(),
                self.events.clone(),
            ));
        }
    }

    async fn load(&self, deployment: Option<i64>) -> Result<Plan> {
        let placement = self.screen.placement();
        let mut scripts: BTreeMap<String, Vec<ResolvedScript>> = BTreeMap::new();
        if placement.scripts.as_ref() == Some(&self.me) {
            let model = self.store.deployed(&self.node).await?;
            let (_, tags) = skipper_model::runtime::driver_configs(&model)?;
            let homes = placement.homes(&model, &tags);
            let all = skipper_model::runtime::scripts(&model)?;
            let (shared, own): (Vec<_>, Vec<_>) = all.into_iter().partition(|s| s.shared);
            for s in own {
                let home = homes.get(s.instance.as_str()).copied().unwrap_or_default();
                scripts.entry(home.to_string()).or_default().push(s);
            }
            for host in scripts.values_mut() {
                host.extend(shared.iter().cloned());
            }
        }
        Ok(Plan {
            deployment,
            scripts,
        })
    }
}
