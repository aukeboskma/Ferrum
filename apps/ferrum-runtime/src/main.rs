//! `ferrum-runtime`: the datalogger service.
//!
//! Polls PLCs and writes changes to the historian. Service events (start,
//! stop, PLC connected/disconnected, new deployment) go to the audit database
//! when one is configured.
//!
//! Two ways to configure PLCs and tags:
//!
//! * `[config_db]` in the TOML: everything deployed to this node with
//!   `ferrum deploy --node <name>` (templates/instances). Only attributes marked
//!   *historize* are stored. New deployments are picked up automatically, and the
//!   node reports which object versions it runs.
//! * `[[plc]]` sections (and CSV) in the TOML: every tag is stored. Handy for a quick start.
//!
//! ```text
//! ferrum-runtime --config /etc/ferrum/runtime.toml
//! ferrum-runtime --config runtime.toml --check     # validate only
//! ```

mod api;
mod auth;
mod config;
mod eng;
mod hmi;
mod i18n;
mod logfilter;
mod mqtt;
mod scripts;
mod steptext;
mod trend;

use anyhow::Result;
use clap::Parser;
use ferrum_audit::{AuditEvent, AuditLog, Category};
use ferrum_config::{ConfigStore, Kind};
use ferrum_historian::{Historian, HistorianConfig};
use ferrum_s7::{DriverConfig, LinkState, S7Driver};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tracing::{error, info, warn};

#[derive(Parser)]
#[command(
    name = "ferrum-runtime",
    version,
    about = "Ferrum runtime node: S7 drivers, historian, operator API"
)]
struct Cli {
    /// Print an Argon2 hash for a password (for `[[api.user]]`) and exit.
    #[arg(long, value_name = "PASSWORD")]
    hash_password: Option<String>,
    #[arg(
        long,
        short,
        env = "FERRUM_RUNTIME_CONFIG",
        default_value = "/etc/ferrum/runtime.toml"
    )]
    config: PathBuf,
    /// Validate the configuration and exit.
    #[arg(long)]
    check: bool,
    /// Seconds between status lines in the log.
    #[arg(long, default_value_t = 60)]
    status_every: u64,
}

/// What to run: driver configs plus which tags go to the historian (`None` = all).
struct Plan {
    drivers: Vec<DriverConfig>,
    tags: Vec<api::TagInfo>,
    historize: logfilter::LogSet,
    deployment: Option<i64>,
    running: Vec<(Kind, String, semver::Version)>,
    scripts: Vec<ferrum_model::ResolvedScript>,
    objects: Vec<api::ObjectInfo>,
    /// Tags that are published via MQTT or have alarms, with their topic path.
    mqtt: Vec<mqtt::TopicSource>,
}

async fn plan_from_db(store: &ConfigStore, node: &str) -> Result<Plan> {
    let deployment = store.latest_deployment(node).await?;
    let model = store.deployed(node).await?;
    let (drivers, tags) = ferrum_model::runtime::driver_configs(&model)?;
    let scripts = ferrum_model::runtime::scripts(&model)?;
    let objects = model
        .instances
        .iter()
        .map(|i| {
            let t = model.templates.iter().find(|t| t.name == i.template);
            api::ObjectInfo {
                name: i.name.clone(),
                template: i.template.clone(),
                template_version: t.map(|t| t.version.to_string()).unwrap_or_default(),
                version: i.version.to_string(),
                parent: i.parent.clone(),
                level: t.map(|t| t.level.to_string()).unwrap_or_default(),
                description: i.description.clone(),
                description_i18n: i.description_i18n.clone(),
            }
        })
        .collect();
    let mqtt = mqtt::from_model(&model, &tags)?;
    let historize: std::collections::HashMap<Arc<str>, Option<f64>> = tags
        .iter()
        .filter(|t| t.historize)
        .map(|t| (Arc::from(t.name.as_str()), t.log_deadband))
        .collect();
    let mut running: Vec<(Kind, String, semver::Version)> = Vec::new();
    running.extend(
        model
            .instances
            .iter()
            .map(|i| (Kind::Instance, i.name.clone(), i.version.clone())),
    );
    running.extend(
        model
            .templates
            .iter()
            .map(|t| (Kind::Template, t.name.clone(), t.version.clone())),
    );
    let infos = tags
        .iter()
        .filter_map(|t| {
            Some(api::TagInfo {
                name: t.name.clone(),
                device: t.device.clone()?,
                address: t.address.as_ref()?.to_string(),
                data_type: t.data_type,
                writable: t.access == ferrum_model::Access::ReadWrite,
                historize: t.historize,
                publish: t.publish,
                unit: t.unit.clone(),
                description: t.description.clone(),
                description_i18n: t.description_i18n.clone(),
                alarms: t.alarms.clone(),
                role: t.role,
            })
        })
        .collect();
    Ok(Plan {
        drivers,
        tags: infos,
        historize: Some(Arc::new(historize)),
        deployment,
        running,
        scripts,
        objects,
        mqtt,
    })
}

pub struct Audit {
    log: Option<Arc<AuditLog>>,
    station: String,
}

impl Audit {
    pub async fn record(&self, e: AuditEvent) {
        if let Some(a) = &self.log {
            if let Err(err) = a.record(&e.station(self.station.clone())).await {
                warn!(error = %err, "could not write audit event");
            }
        }
    }

    /// Many events in one transaction (bulk saves).
    pub async fn record_many(&self, events: Vec<AuditEvent>) {
        if let Some(a) = &self.log {
            let events: Vec<AuditEvent> = events
                .into_iter()
                .map(|e| e.station(self.station.clone()))
                .collect();
            if let Err(err) = a.record_many(&events).await {
                warn!(error = %err, count = events.len(), "could not write audit events");
            }
        }
    }
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()),
        )
        .init();
    let cli = Cli::parse();
    if let Some(pw) = &cli.hash_password {
        println!("{}", auth::hash_password(pw).map_err(anyhow::Error::msg)?);
        return Ok(());
    }
    let cfg = config::Config::load(&cli.config)?;
    let base = cli.config.parent().map(PathBuf::from).unwrap_or_default();

    let store = match &cfg.config_db {
        Some(c) => Some((
            Arc::new(ConfigStore::connect(&config::expand_env(&c.conn)?).await?),
            c.node.clone(),
            c.poll_secs,
        )),
        None => None,
    };
    let mut plan = match &store {
        Some((s, node, _)) => plan_from_db(s, node).await?,
        None => {
            let drivers = cfg.drivers(&base)?;
            let tags = drivers
                .iter()
                .flat_map(|d| {
                    d.groups
                        .iter()
                        .flat_map(move |g| g.tags.iter().map(move |t| (d.name.clone(), t)))
                })
                .map(|(dev, t)| api::TagInfo {
                    name: t.name.clone(),
                    device: dev,
                    address: t.address.to_string(),
                    data_type: t.address.data_type,
                    writable: false,
                    historize: true,
                    publish: cfg.mqtt.as_ref().is_some_and(|m| m.publish_all_tags),
                    unit: None,
                    description: String::new(),
                    description_i18n: Default::default(),
                    alarms: Vec::new(),
                    role: None,
                })
                .collect::<Vec<api::TagInfo>>();
            let mqtt = mqtt::from_tags(&tags);
            Plan {
                drivers,
                tags,
                historize: None,
                deployment: None,
                running: Vec::new(),
                scripts: Vec::new(),
                objects: Vec::new(),
                mqtt,
            }
        }
    };
    let tag_count: usize = plan
        .drivers
        .iter()
        .flat_map(|d| &d.groups)
        .map(|g| g.tags.len())
        .sum();
    if cli.check {
        println!(
            "configuration OK: {} PLC(s), {tag_count} tag(s)",
            plan.drivers.len()
        );
        for d in &plan.drivers {
            for g in &d.groups {
                println!(
                    "  {} / {}: {} tags every {:?}",
                    d.name,
                    g.name,
                    g.tags.len(),
                    g.interval
                );
            }
        }
        return Ok(());
    }

    let historian_conn = config::expand_env(&cfg.historian.conn)?;
    let historian = Historian::start(HistorianConfig::new(historian_conn.clone()));
    let max_interval = Duration::from_secs(cfg.historian.max_interval_s.max(1));
    let audit_log = match &cfg.audit {
        Some(a) => match AuditLog::connect(&config::expand_env(&a.conn)?).await {
            Ok(l) => Some(Arc::new(l)),
            Err(e) => {
                error!(error = %e, "audit database unavailable; service events are only logged locally");
                None
            }
        },
        None => None,
    };
    let audit = Arc::new(Audit {
        log: audit_log.clone(),
        station: std::env::var("HOSTNAME").unwrap_or_else(|_| "ferrum".into()),
    });
    audit
        .record(
            AuditEvent::new(Category::System, "service_start", "ferrum-runtime")
                .details(serde_json::json!({ "version": env!("CARGO_PKG_VERSION"), "plcs": plan.drivers.len(), "tags": tag_count, "deployment": plan.deployment })),
        )
        .await;
    info!(plcs = plan.drivers.len(), tags = tag_count, deployment = ?plan.deployment, "ferrum-runtime starting");

    let live = api::Live::new();
    spawn_alarm_journal(&live, historian_conn.clone());
    // Redundancy: only the node holding the lease runs drivers.
    let redundancy = match (&cfg.redundancy, &store) {
        (Some(r), Some(_)) => Some((
            r.group.clone(),
            r.node_id.clone().unwrap_or_else(|| audit.station.clone()),
            Duration::from_millis(r.ttl_ms.max(500)),
        )),
        (Some(_), None) => anyhow::bail!("[redundancy] needs [config_db]"),
        _ => None,
    };
    let node_id = redundancy
        .as_ref()
        .map_or_else(|| audit.station.clone(), |r| r.1.clone());
    let mqtt = mqtt::Mqtt::new(cfg.mqtt.clone(), node_id, live.clone())?;
    let mut active = redundancy.is_none();
    let mut last_renew = tokio::time::Instant::now();
    let mut handles = if active {
        start(max_interval, &plan, &historian, &audit, &live)
    } else {
        Vec::new()
    };
    live.install(plan.tags.clone(), &handles, plan.deployment);
    set_role(&live, redundancy.is_some(), active);
    let (script_tx, script_rx) = tokio::sync::mpsc::channel(1024);
    spawn_script_events(&live, &audit, script_rx);
    let mut host = start_scripts(&plan, &cfg.scripts, active, &live, &script_tx);
    let mut publisher = if active { mqtt.start(&plan.mqtt) } else { None };
    if let Some(a) = &cfg.api {
        if a.users.is_empty() {
            warn!("[api] has no users; nobody can log in");
        }
        let state = Arc::new(api::ApiState {
            live: live.clone(),
            auth: auth::Authenticator::new(a.users.clone()),
            audit: audit.clone(),
            audit_log: audit_log.clone(),
            historian_conn: historian_conn.clone(),
            config: store.as_ref().map(|s| s.0.clone()),
            config_conn: match &cfg.config_db {
                Some(c) => Some(config::expand_env(&c.conn)?),
                None => None,
            },
            node: store
                .as_ref()
                .map_or_else(|| "local".to_string(), |s| s.1.clone()),
            i18n: Arc::new(i18n::Catalogs::load(&cfg.i18n)?),
            mqtt_prefix: cfg.mqtt.as_ref().map(|m| m.prefix.clone()),
        });
        let listener = tokio::net::TcpListener::bind(&a.bind).await?;
        info!(bind = %a.bind, "operator API listening");
        tokio::spawn(async move {
            if let Err(e) = axum::serve(listener, api::router(state)).await {
                error!(error = %e, "API server stopped");
            }
        });
    }
    if let Some((s, node, _)) = &store {
        if let Err(e) = s.report_running(node, &plan.running).await {
            warn!(error = %e, "could not report running objects");
        }
    }

    let mut status = tokio::time::interval(Duration::from_secs(cli.status_every.max(1)));
    status.tick().await;
    let mut poll = tokio::time::interval(Duration::from_secs(
        store.as_ref().map_or(3600, |s| s.2.max(1)),
    ));
    poll.tick().await;
    let mut lease_tick = tokio::time::interval(
        redundancy
            .as_ref()
            .map_or(Duration::from_secs(3600), |r| r.2 / 3),
    );
    let stop = shutdown_signal();
    tokio::pin!(stop);
    loop {
        tokio::select! {
            _ = &mut stop => break,
            _ = status.tick() => {
                for (name, d) in &handles {
                    let s = d.status().borrow().clone();
                    info!(device = %name, state = ?s.state, cycles = s.cycles, overruns = s.overruns, item_errors = s.item_errors, "driver status");
                }
                let hs = historian.stats().borrow().clone();
                info!(connected = hs.connected, written = hs.written, buffered = hs.buffered, dropped = hs.dropped, "historian status");
                if let Some(p) = &publisher {
                    let m = p.status().borrow().clone();
                    info!(connected = m.connected, topics = m.topics, published = m.published, suppressed = m.suppressed, coalesced = m.coalesced, error = ?m.last_error, "mqtt status");
                }
            }
            _ = lease_tick.tick(), if redundancy.is_some() => {
                let (Some((s, _, _)), Some((group, me, ttl))) = (&store, &redundancy) else { continue };
                match s.lease(group, me, *ttl).await {
                    Ok(true) => {
                        last_renew = tokio::time::Instant::now();
                        if !active {
                            info!(group = %group, node = %me, "lease acquired: becoming ACTIVE");
                            active = true;
                            handles = start(max_interval, &plan, &historian, &audit, &live);
                            live.install(plan.tags.clone(), &handles, plan.deployment);
                            set_role(&live, true, true);
                            host = start_scripts(&plan, &cfg.scripts, true, &live, &script_tx);
                            publisher = mqtt.start(&plan.mqtt);
                            audit.record(AuditEvent::new(Category::System, "became_active", "ferrum-runtime").object(group.clone())).await;
                        }
                    }
                    Ok(false) => {
                        if active {
                            warn!(group = %group, "another node holds the lease: becoming STANDBY");
                            stop_scripts(&mut host).await;
                            mqtt.stop(&mut publisher).await;
                            demote(&mut handles, &live, &plan).await;
                            active = false;
                            set_role(&live, true, false);
                            audit.record(AuditEvent::new(Category::System, "became_standby", "ferrum-runtime").object(group.clone())).await;
                        }
                    }
                    Err(e) => {
                        // Self-fencing: without a renewed lease we must assume the standby takes over.
                        if active && last_renew.elapsed() >= *ttl * 4 / 5 {
                            error!(error = %e, "lease cannot be renewed: stopping drivers (fencing)");
                            stop_scripts(&mut host).await;
                            mqtt.stop(&mut publisher).await;
                            demote(&mut handles, &live, &plan).await;
                            active = false;
                            set_role(&live, true, false);
                        } else {
                            warn!(error = %e, "lease renewal failed");
                        }
                    }
                }
            }
            _ = poll.tick(), if store.is_some() => {
                let Some((s, node, _)) = &store else { continue };
                match s.latest_deployment(node).await {
                    Ok(id) if id != plan.deployment => match plan_from_db(s, node).await {
                        Ok(p) => {
                            info!(from = ?plan.deployment, to = ?p.deployment, "new deployment, restarting drivers");
                            stop_scripts(&mut host).await;
                            mqtt.stop(&mut publisher).await;
                            for (_, d) in &handles {
                                d.shutdown().await;
                            }
                            plan = p;
                            handles = if active { start(max_interval, &plan, &historian, &audit, &live) } else { Vec::new() };
                            live.install(plan.tags.clone(), &handles, plan.deployment);
                            host = start_scripts(&plan, &cfg.scripts, active, &live, &script_tx);
                            publisher = if active { mqtt.start(&plan.mqtt) } else { None };
                            if let Err(e) = s.report_running(node, &plan.running).await {
                                warn!(error = %e, "could not report running objects");
                            }
                            audit.record(AuditEvent::new(Category::System, "deployment_applied", "ferrum-runtime")
                                .object(node.clone())
                                .details(serde_json::json!({ "deployment": plan.deployment }))).await;
                        }
                        Err(e) => error!(error = %e, "new deployment cannot be loaded; keeping the running one"),
                    },
                    Ok(_) => {}
                    Err(e) => warn!(error = %e, "configuration database unavailable"),
                }
            }
        }
    }

    info!("stopping");
    stop_scripts(&mut host).await;
    for (_, d) in &handles {
        d.shutdown().await;
    }
    // After the drivers, so the final (out of service) values still go out.
    tokio::time::sleep(Duration::from_millis(300)).await;
    mqtt.stop(&mut publisher).await;
    if let (Some((s, _, _)), Some((group, me, _)), true) = (&store, &redundancy, active) {
        // Hand over at once instead of letting the lease expire.
        let _ = s.release(group, me).await;
    }
    // Let the forwarders hand over the final (out of service) samples before the last flush.
    tokio::time::sleep(Duration::from_millis(200)).await;
    historian.flush().await;
    audit
        .record(AuditEvent::new(
            Category::System,
            "service_stop",
            "ferrum-runtime",
        ))
        .await;
    Ok(())
}

/// Spawn drivers and their forwarding tasks.
fn start(
    max_interval: Duration,
    plan: &Plan,
    historian: &Historian,
    audit: &Arc<Audit>,
    live: &Arc<api::Live>,
) -> Vec<(String, S7Driver)> {
    let mut handles = Vec::new();
    for dcfg in &plan.drivers {
        let name = dcfg.name.clone();
        let driver = S7Driver::spawn(dcfg.clone());

        let mut rx = driver.subscribe();
        let h = historian.clone();
        let dev = name.clone();
        let mut filter = logfilter::LogFilter::new(plan.historize.clone(), max_interval);
        let live = live.clone();
        tokio::spawn(async move {
            let mut report = tokio::time::Instant::now();
            loop {
                match rx.recv().await {
                    Ok(batch) => {
                        live.apply(batch.clone());
                        let items: Vec<_> = batch
                            .iter()
                            .filter(|u| filter.pass(&u.tag, &u.sample))
                            .map(|u| (u.tag.clone(), u.sample.clone()))
                            .collect();
                        h.record_many(items).await;
                        if report.elapsed() >= Duration::from_secs(300) {
                            report = tokio::time::Instant::now();
                            info!(device = %dev, stored = filter.stored, suppressed_by_deadband = filter.suppressed, "historian filter");
                        }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(n)) => {
                        warn!(device = %dev, missed = n, "historian forwarder lagged; some changes not stored")
                    }
                    Err(_) => break,
                }
            }
        });

        let mut st = driver.status();
        let audit = audit.clone();
        let dev = name.clone();
        tokio::spawn(async move {
            let mut was_connected = false;
            while st.changed().await.is_ok() {
                let state = st.borrow_and_update().state.clone();
                let event = match (&state, was_connected) {
                    (LinkState::Connected { pdu_size }, false) => Some(
                        AuditEvent::new(Category::System, "plc_connected", "ferrum-runtime")
                            .object(dev.clone())
                            .details(serde_json::json!({ "pdu_size": pdu_size })),
                    ),
                    (LinkState::Disconnected { error, .. }, true) => Some(
                        AuditEvent::new(Category::System, "plc_disconnected", "ferrum-runtime")
                            .object(dev.clone())
                            .failed(error),
                    ),
                    _ => None,
                };
                was_connected = matches!(state, LinkState::Connected { .. });
                if let Some(e) = event {
                    audit.record(e).await;
                }
            }
        });
        handles.push((name, driver));
    }
    handles
}

async fn shutdown_signal() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{signal, SignalKind};
        match signal(SignalKind::terminate()) {
            Ok(mut term) => {
                tokio::select! {
                    _ = tokio::signal::ctrl_c() => {}
                    _ = term.recv() => {}
                }
            }
            Err(_) => {
                let _ = tokio::signal::ctrl_c().await;
            }
        }
    }
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
    }
}

/// Store alarm transitions in the historian database.
fn spawn_alarm_journal(live: &Arc<api::Live>, conn: String) {
    let mut rx = live.alarm_tx.subscribe();
    tokio::spawn(async move {
        let mut client: Option<tokio_postgres::Client> = None;
        loop {
            let batch = match rx.recv().await {
                Ok(b) => b,
                Err(tokio::sync::broadcast::error::RecvError::Lagged(n)) => {
                    warn!(missed = n, "alarm journal lagged; transitions not stored");
                    continue;
                }
                Err(_) => return,
            };
            for t in batch.iter() {
                info!(tag = %t.tag, alarm = %t.alarm, event = t.event.as_str(), priority = t.priority, "alarm");
            }
            if client.as_ref().is_none_or(|c| c.is_closed()) {
                client = match ferrum_historian::connect(&conn).await {
                    Ok(mut c) => match ferrum_alarms::journal::migrate(&mut c).await {
                        Ok(()) => Some(c),
                        Err(e) => {
                            warn!(error = %e, "alarm journal migration failed");
                            None
                        }
                    },
                    Err(e) => {
                        warn!(error = %e, "alarm journal database unavailable");
                        None
                    }
                };
            }
            if let Some(c) = &client {
                if let Err(e) = ferrum_alarms::journal::write(c, &batch).await {
                    warn!(error = %e, "could not store alarm transitions");
                }
            }
        }
    });
}

fn set_role(live: &api::Live, redundant: bool, active: bool) {
    if let Ok(mut r) = live.role.write() {
        *r = match (redundant, active) {
            (false, _) => "single",
            (true, true) => "active",
            (true, false) => "standby",
        };
    }
}

/// Stop all drivers and clear the live values (they are no longer updated).
async fn demote(handles: &mut Vec<(String, S7Driver)>, live: &api::Live, plan: &Plan) {
    for (_, d) in handles.iter() {
        d.shutdown().await;
    }
    handles.clear();
    if let Ok(mut v) = live.values.write() {
        v.clear();
    }
    live.install(plan.tags.clone(), handles, plan.deployment);
}

/// Start the script host when this node is active and the deployment has scripts.
fn start_scripts(
    plan: &Plan,
    cfg: &config::ScriptsConfig,
    active: bool,
    live: &Arc<api::Live>,
    events: &tokio::sync::mpsc::Sender<scripts::ScriptEvent>,
) -> Option<scripts::ScriptHost> {
    if let Ok(mut o) = live.objects.write() {
        *o = plan.objects.clone();
    }
    if let Ok(mut st) = live.scripts.write() {
        *st = plan
            .scripts
            .iter()
            .map(|s| {
                let trigger = match (&s.interval_ms, &s.on_change) {
                    (Some(ms), _) => format!("every {ms} ms"),
                    (_, Some(t)) => format!("on change of {t}"),
                    _ => String::new(),
                };
                (
                    s.id.clone(),
                    scripts::ScriptStatus {
                        trigger,
                        ..Default::default()
                    },
                )
            })
            .collect();
    }
    if !active || !cfg.enabled || plan.scripts.is_empty() {
        return None;
    }
    scripts::announce(&plan.scripts);
    Some(scripts::ScriptHost::spawn(
        cfg.python.clone(),
        plan.scripts.clone(),
        live.clone(),
        events.clone(),
    ))
}

async fn stop_scripts(host: &mut Option<scripts::ScriptHost>) {
    if let Some(h) = host.take() {
        h.shutdown().await;
    }
}

/// Apply what the script host reports: writes go to the PLC, errors to log and audit.
fn spawn_script_events(
    live: &Arc<api::Live>,
    audit: &Arc<Audit>,
    mut rx: tokio::sync::mpsc::Receiver<scripts::ScriptEvent>,
) {
    use scripts::ScriptEvent as E;
    let live = live.clone();
    let audit = audit.clone();
    tokio::spawn(async move {
        let script_event = |action: &str, script: &str| {
            AuditEvent::new(Category::Script, action, format!("script:{script}")).object(script)
        };
        while let Some(ev) = rx.recv().await {
            match ev {
                E::Loaded { count, errors } => {
                    info!(count, failed = errors.len(), "scripts loaded");
                    for (id, msg) in errors {
                        error!(script = %id, %msg, "script does not compile");
                        if let Ok(mut st) = live.scripts.write() {
                            if let Some(s) = st.get_mut(&id) {
                                s.errors += 1;
                                s.last_error = Some(msg.clone());
                            }
                        }
                        audit
                            .record(script_event("compile_error", &id).failed(&msg))
                            .await;
                    }
                }
                E::Write { script, tag, value } => {
                    let text = scripts::value_text(&value);
                    if let Err(e) = live.write_text(&tag, &text).await {
                        warn!(script = %script, tag = %tag, error = %e, "script write failed");
                        audit
                            .record(
                                script_event("write", &script)
                                    .attribute(tag)
                                    .change(None, Some(serde_json::json!(text)))
                                    .failed(&e),
                            )
                            .await;
                    }
                }
                E::Log { script, msg } => info!(script = %script, "{msg}"),
                E::Done { script, ms } => {
                    if let Ok(mut st) = live.scripts.write() {
                        if let Some(s) = st.get_mut(&script) {
                            s.runs += 1;
                            s.last_ms = Some(ms);
                            s.last_error = None;
                        }
                    }
                }
                E::Error { script, msg, line } => {
                    let msg = match line {
                        Some(l) => format!("line {l}: {msg}"),
                        None => msg,
                    };
                    // Log and audit only when the error changes, not on every run.
                    let new = live.scripts.write().ok().is_some_and(|mut st| {
                        st.get_mut(&script).is_some_and(|s| {
                            s.runs += 1;
                            s.errors += 1;
                            let new = s.last_error.as_deref() != Some(msg.as_str());
                            s.last_error = Some(msg.clone());
                            new
                        })
                    });
                    if new {
                        warn!(script = %script, %msg, "script error");
                        audit
                            .record(script_event("error", &script).failed(&msg))
                            .await;
                    }
                }
                E::Restart { reason, disabled } => {
                    error!(%reason, "script host stopped; restarting");
                    if let Some(id) = &disabled {
                        error!(script = %id, "script disabled until the next deployment");
                        if let Ok(mut st) = live.scripts.write() {
                            if let Some(s) = st.get_mut(id) {
                                s.errors += 1;
                                s.last_error =
                                    Some("timeout: disabled until the next deployment".into());
                            }
                        }
                    }
                    audit
                        .record(
                            AuditEvent::new(Category::Script, "host_restart", "ferrum-runtime")
                                .failed(&reason),
                        )
                        .await;
                }
            }
        }
    });
}
