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

use anyhow::Result;
use clap::Parser;
use ferrum_audit::{AuditEvent, AuditLog, Category};
use ferrum_config::{ConfigStore, Kind};
use ferrum_historian::{Historian, HistorianConfig};
use ferrum_s7::{DriverConfig, LinkState, S7Driver};
use std::collections::HashSet;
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
    historize: Option<Arc<HashSet<Arc<str>>>>,
    deployment: Option<i64>,
    running: Vec<(Kind, String, semver::Version)>,
}

async fn plan_from_db(store: &ConfigStore, node: &str) -> Result<Plan> {
    let deployment = store.latest_deployment(node).await?;
    let model = store.deployed(node).await?;
    let (drivers, tags) = ferrum_model::runtime::driver_configs(&model)?;
    let historize: HashSet<Arc<str>> = tags
        .iter()
        .filter(|t| t.historize)
        .map(|t| Arc::from(t.name.as_str()))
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
                unit: t.unit.clone(),
                description: t.description.clone(),
                alarms: t.alarms.clone(),
            })
        })
        .collect();
    Ok(Plan {
        drivers,
        tags: infos,
        historize: Some(Arc::new(historize)),
        deployment,
        running,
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
            ConfigStore::connect(&config::expand_env(&c.conn)?).await?,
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
                    unit: None,
                    description: String::new(),
                    alarms: Vec::new(),
                })
                .collect();
            Plan {
                drivers,
                tags,
                historize: None,
                deployment: None,
                running: Vec::new(),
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
    let mut active = redundancy.is_none();
    let mut last_renew = tokio::time::Instant::now();
    let mut handles = if active {
        start(&plan, &historian, &audit, &live)
    } else {
        Vec::new()
    };
    live.install(plan.tags.clone(), &handles, plan.deployment);
    set_role(&live, redundancy.is_some(), active);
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
            node: store
                .as_ref()
                .map_or_else(|| "local".to_string(), |s| s.1.clone()),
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
            }
            _ = lease_tick.tick(), if redundancy.is_some() => {
                let (Some((s, _, _)), Some((group, me, ttl))) = (&store, &redundancy) else { continue };
                match s.lease(group, me, *ttl).await {
                    Ok(true) => {
                        last_renew = tokio::time::Instant::now();
                        if !active {
                            info!(group = %group, node = %me, "lease acquired: becoming ACTIVE");
                            active = true;
                            handles = start(&plan, &historian, &audit, &live);
                            live.install(plan.tags.clone(), &handles, plan.deployment);
                            set_role(&live, true, true);
                            audit.record(AuditEvent::new(Category::System, "became_active", "ferrum-runtime").object(group.clone())).await;
                        }
                    }
                    Ok(false) => {
                        if active {
                            warn!(group = %group, "another node holds the lease: becoming STANDBY");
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
                            for (_, d) in &handles {
                                d.shutdown().await;
                            }
                            plan = p;
                            handles = if active { start(&plan, &historian, &audit, &live) } else { Vec::new() };
                            live.install(plan.tags.clone(), &handles, plan.deployment);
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
    for (_, d) in &handles {
        d.shutdown().await;
    }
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
        let filter = plan.historize.clone();
        let live = live.clone();
        tokio::spawn(async move {
            loop {
                match rx.recv().await {
                    Ok(batch) => {
                        live.apply(batch.clone());
                        let items = batch
                            .iter()
                            .filter(|u| filter.as_ref().is_none_or(|f| f.contains(&u.tag)))
                            .map(|u| (u.tag.clone(), u.sample.clone()));
                        h.record_many(items).await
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
