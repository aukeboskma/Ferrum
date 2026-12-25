//! `skipper-runtime`: the datalogger service.
//!
//! Polls PLCs and writes changes to the historian. Service events (start,
//! stop, PLC connected/disconnected, new deployment) go to the audit database
//! when one is configured.
//!
//! Two ways to configure PLCs and tags:
//!
//! * `[config_db]` in the TOML: everything deployed to this node with
//!   `skipper deploy --node <name>` (templates/instances). Only attributes marked
//!   *historize* are stored. New deployments are picked up automatically, and the
//!   node reports which object versions it runs.
//! * `[[plc]]` sections (and CSV) in the TOML: every tag is stored. Handy for a quick start.
//!
//! ```text
//! skipper-runtime --config /etc/skipper/runtime.toml
//! skipper-runtime --config runtime.toml --check     # validate only
//! ```

mod alarms;
mod api;
mod auth;
mod batch;
mod batchreport;
mod brand;
mod calc;
mod checkout;
mod client_program;
mod closed;
mod collecting;
mod config;
mod dali;
mod demo_users;
mod devices;
mod diagnostics;
mod directory;
mod discovery;
mod drivers;
mod eng;
mod eng_partial;
mod engineering;
mod entry;
mod environments;
mod export;
mod export_views;
mod fetch;
mod help;
mod hmi;
mod hmi_layout;
mod hmi_load;
mod hmi_manage;
mod hmi_menu;
mod hmi_object;
mod hmi_web;
mod i18n;
mod ide;
mod internal;
mod io;
mod io_import;
mod link;
mod live_stream;
mod logfilter;
mod mail;
mod monitor;
mod mqtt;
mod mqtt_publish;
mod mqtt_receive;
mod nodes;
mod notices;
mod opcua;
mod operate;
mod packages;
mod parameter_sets;
mod parameters;
mod procedures;
mod recipes;
mod rights;
mod roles;
mod screenshots;
mod scripts;
mod scriptserver;
mod secrets;
mod session;
mod simload;
mod simplc;
mod snmp;
mod stations;
mod steptext;
mod storage;
#[cfg(test)]
mod test_support;
mod theme;
mod tls;
mod tour;
mod trend;
mod trendlib;
mod trendphases;
mod users;
mod votes;

use anyhow::Result;
use clap::Parser;
use skipper_audit::{AuditEvent, AuditLog, Category};
use skipper_config::{ConfigStore, Kind};
use skipper_driver::LinkState;
use skipper_historian::{Historian, HistorianConfig};
use skipper_model::runtime::DeviceConfig;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tracing::{info, warn};

pub use storage::Audit;

#[derive(Parser)]
#[command(
    name = "skipper-runtime",
    version,
    about = "Skipper runtime node: S7 drivers, historian, operator API"
)]
struct Cli {
    /// Print an Argon2 hash for a password (for `[[api.user]]`) and exit.
    #[arg(long, value_name = "PASSWORD")]
    hash_password: Option<String>,
    #[arg(
        long,
        short,
        env = "SKIPPER_RUNTIME_CONFIG",
        default_value = "/etc/skipper/runtime.toml"
    )]
    config: PathBuf,
    /// Validate the configuration and exit.
    #[arg(long)]
    check: bool,
    /// Add the displays, faceplates and layouts of this file to the configuration database and
    /// exit. What already exists stays as it is.
    #[arg(long, value_name = "FILE")]
    load_displays: Option<PathBuf>,
    /// Add the accounts of the demo plant, one per role with its name as the password, and exit.
    /// Only for simulated PLCs. What already exists stays as it is.
    #[arg(long)]
    add_demo_users: bool,
    /// Seconds between status lines in the log.
    #[arg(long, default_value_t = 60)]
    status_every: u64,
}

/// What to run: driver configs plus which tags go to the historian (`None` = all).
struct Plan {
    drivers: Vec<DeviceConfig>,
    tags: Vec<api::TagInfo>,
    historize: logfilter::LogSet,
    deployment: Option<i64>,
    running: Vec<(Kind, String, semver::Version)>,
    scripts: Vec<skipper_model::ResolvedScript>,
    objects: Vec<api::ObjectInfo>,
    /// Tags that are published via MQTT or have alarms, with their topic path.
    mqtt: Vec<mqtt::TopicSource>,
    /// Units with a batch binding and their context tags.
    batch: Vec<skipper_model::runtime::BatchUnit>,
    /// Tags of this node that are calculated.
    calc: Vec<skipper_model::ResolvedTag>,
    /// Tags of this node that Skipper keeps itself.
    internal: Vec<skipper_model::ResolvedTag>,
    /// With several nodes: what the others do.
    share: Option<nodes::Share>,
    /// PLCs of this node that another node still reads: no driver for them yet.
    withheld: Vec<String>,
}

impl Plan {
    /// What this node claims: its PLCs, and the calculated tags as one more.
    fn devices(&self) -> Vec<String> {
        let calc = (!self.calc.is_empty()).then_some(skipper_model::calc::DEVICE);
        self.drivers
            .iter()
            .map(|d| d.name.as_str())
            .chain(calc)
            .map(str::to_string)
            .collect()
    }

    /// The drivers, scripts and logging of `other` would do exactly the same.
    fn runs_the_same(&self, other: &Plan) -> bool {
        self.drivers == other.drivers
            && self.calc == other.calc
            && self.internal == other.internal
            && self.tags == other.tags
            && self.historize == other.historize
            && self.scripts == other.scripts
            && self.mqtt == other.mqtt
            && self.batch == other.batch
            && self.share.is_some() == other.share.is_some()
    }
}

/// `whole`: also what the other nodes run, for a screen server.
async fn plan_from_db(
    store: &ConfigStore,
    node: &str,
    simulation: bool,
    whole: bool,
) -> Result<Plan> {
    let deployment = store.latest_deployment(node).await?;
    let model = store.deployed(node).await?;
    let (mut drivers, mut tags) = skipper_model::runtime::driver_configs(&model)?;
    let mut scripts = skipper_model::runtime::scripts(&model)?;
    let mut batch = skipper_model::runtime::batch_units(&model)?;
    // With several nodes on this configuration only the own part runs here. The objects of
    // the others stay known, for the object tree and the displays.
    let placement = store.deployed_placement(node).await?;
    nodes::name_internal(placement.as_ref(), node, &model, &mut tags);
    let share = placement.filter(|_| !whole).map(|p| {
        nodes::Share::split(
            &p,
            node,
            &model,
            &mut drivers,
            &mut tags,
            &mut scripts,
            &mut batch,
        )
    });
    let objects = model
        .instances
        .iter()
        .map(|i| {
            let t = model.templates.iter().find(|t| t.name == i.template);
            api::ObjectInfo {
                name: i.name.clone(),
                template: i.template.clone(),
                templates: hmi_manage::template_chain(&model, &i.template),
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
            .filter(|i| share.as_ref().is_none_or(|s| s.objects.contains(&i.name)))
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
                address: match &t.address {
                    Some(a) => a.to_string(),
                    None if t.calc.is_some() || t.internal.is_some() => String::new(),
                    None => return None,
                },
                data_type: t.data_type,
                writable: match t.access {
                    skipper_model::Access::Read => false,
                    skipper_model::Access::ReadWrite => true,
                    skipper_model::Access::Simulation => simulation,
                },
                internal: t.internal.is_some(),
                sim_only: t.access == skipper_model::Access::Simulation,
                operate: t.operate.clone(),
                historize: t.historize,
                publish: t.publish,
                parameter: t.parameter,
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
        batch,
        internal: (tags.iter().filter(|t| t.internal.is_some()).cloned()).collect(),
        calc: tags.into_iter().filter(|t| t.calc.is_some()).collect(),
        share,
        withheld: Vec::new(),
    })
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "info,tokio_postgres=warn,opcua=error".into()),
        )
        .init();
    // For every TLS connection. Several libraries bring their own, so rustls cannot choose.
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    let cli = Cli::parse();
    if let Some(pw) = &cli.hash_password {
        println!("{}", auth::hash_password(pw).map_err(anyhow::Error::msg)?);
        return Ok(());
    }
    let cfg = config::Config::load(&cli.config)?;
    if let Some(file) = &cli.load_displays {
        return hmi_load::run(&cfg, file).await;
    }
    if cli.add_demo_users {
        return demo_users::run(&cfg).await;
    }
    calc::set_zone(&cfg.calc);
    if !cli.check {
        monitor::start(&cfg)?;
        mqtt_publish::configure(&cfg)?;
    }
    if cfg
        .config_db
        .as_ref()
        .is_some_and(|c| c.screen || c.scripts)
    {
        return link::screen::run(&cfg, cli.check).await;
    }
    let base = cli.config.parent().map(PathBuf::from).unwrap_or_default();

    if cfg.config_db.is_some() {
        snmp::configure(secrets::Secrets::load(&cfg)?);
    }
    let store = match &cfg.config_db {
        Some(c) => Some((
            Arc::new(ConfigStore::connect(&config::expand_env(&c.conn)?).await?),
            c.node.clone(),
            c.poll_secs,
        )),
        None => None,
    };
    if cfg.config_db.is_some() {
        mqtt_receive::configure(secrets::Secrets::load(&cfg)?);
    }
    let environments = environments::Environments::new(&cfg);
    if let Some(c) = &cfg.config_db {
        opcua::configure(config::expand_env(&c.conn)?, secrets::Secrets::load(&cfg)?);
        fetch::configure(secrets::Secrets::load(&cfg)?);
    }
    if let (Some((s, node, _)), false) = (&store, cli.check) {
        s.register_node(node).await?;
    }
    let mut plan = match &store {
        Some((s, node, _)) => plan_from_db(s, node, environments.simulation(), false).await?,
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
                    data_type: t.address.data_type(),
                    writable: false,
                    internal: false,
                    sim_only: false,
                    operate: None,
                    historize: true,
                    publish: cfg.mqtt.as_ref().is_some_and(|m| m.publish_all_tags),
                    parameter: false,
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
                batch: Vec::new(),
                calc: Vec::new(),
                internal: Vec::new(),
                share: None,
                withheld: Vec::new(),
            }
        }
    };
    monitor::engine::layout(&plan.drivers);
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
    let spool_dir = cfg.storage.spool_dir.as_deref();
    if spool_dir.is_none() {
        warn!("no [storage] spool_dir: process data, alarms and audit events are only buffered in memory while a database is down");
    }
    let mut hcfg = HistorianConfig::new(historian_conn.clone());
    if let Some(dir) = spool_dir {
        hcfg.spool_dir = Some(dir.join("historian"));
        hcfg.spool.max_bytes = cfg.storage.historian_spool_max_mb.max(1) * 1024 * 1024;
    }
    let historian = Historian::start(hcfg);
    let max_interval = Duration::from_secs(cfg.historian.max_interval_s.max(1));
    let (audit_log, audit) = storage::open_audit(&cfg, spool_dir).await?;
    audit
        .record(
            AuditEvent::new(Category::System, "service_start", "skipper-runtime")
                .details(serde_json::json!({ "version": env!("CARGO_PKG_VERSION"), "plcs": plan.drivers.len(), "tags": tag_count, "deployment": plan.deployment })),
        )
        .await;
    info!(plcs = plan.drivers.len(), tags = tag_count, deployment = ?plan.deployment, "skipper-runtime starting");
    monitor::started(plan.deployment);

    session::set_environment(environments.id());
    let live = api::Live::new(environments.simulation());
    let simulator = environments
        .simulation()
        .then(|| simplc::Simulator::new(live.load.clone()));
    let _ = live.diagnostics.historian.set(historian.stats());
    live.procedures.audit(&audit);
    fetch::connect(&live);
    storage::spawn_alarm_journal(
        &live,
        historian_conn.clone(),
        storage::open_spool(spool_dir, "alarms", cfg.storage.alarm_spool_max_mb),
        store
            .as_ref()
            .map_or_else(|| "local".to_string(), |s| s.1.clone()),
    );
    alarms::feed::spawn(live.clone());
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
    // Three votes decide instead of the configuration database.
    let votes = match (&cfg.redundancy, &store, &redundancy) {
        (Some(r), Some((s, _, _)), Some((group, me, ttl))) if !r.votes.is_empty() => {
            let pair = votes::Pair {
                group: group.clone(),
                me: me.clone(),
                ttl: *ttl,
            };
            Some(votes::Keeper::spawn(
                votes::Servers::new(r)?,
                pair,
                s.clone(),
            ))
        }
        _ => None,
    };
    let alarm_copy = redundancy
        .is_some()
        .then(|| storage::AlarmCopy::spawn(&historian_conn));
    let node_id = redundancy
        .as_ref()
        .map_or_else(|| audit.station.clone(), |r| r.1.clone());
    live.script_memory
        .persist(&historian_conn, &node_id, redundancy.is_some());
    let mqtt_conn = match &cfg.config_db {
        Some(c) => Some(config::expand_env(&c.conn)?),
        None => None,
    };
    let mqtt_wanted =
        mqtt_publish::follow(mqtt_conn, secrets::Secrets::load(&cfg)?, live.simulation).await;
    let pair = store.as_ref().map(|s| s.1.clone()).unwrap_or_default();
    let mut mqtt = mqtt::Mqtt::new(mqtt_wanted, node_id, pair, live.clone());
    let mut active = redundancy.is_none();
    let mut last_renew = tokio::time::Instant::now();
    let node_name = store
        .as_ref()
        .map_or_else(|| "local".to_string(), |s| s.1.clone());
    let spool_max = spool_dir.map_or(0, |_| {
        cfg.storage.historian_spool_max_mb.max(1) * 1024 * 1024
    });
    monitor::watch(live.clone(), node_name.clone(), spool_max);
    let mut lease_watch = redundancy
        .as_ref()
        .map(|(g, me, ttl)| monitor::LeaseWatch::new(g, me, *ttl));
    // Which PLCs another node still reads. A claim lasts a few polls, so that one slow answer
    // of the database does not lose it.
    let claim_ttl = Duration::from_secs(store.as_ref().map_or(10, |s| s.2.max(1)) * 4);
    let mut handles = if active {
        if let Some((s, node, _)) = &store {
            let wait = Duration::from_secs(5);
            plan.withheld = nodes::claim(s, node, &plan.devices(), claim_ttl, wait, &[]).await;
        }
        let scope =
            nodes::AlarmScope::new(&node_name, plan.share.as_ref(), &plan.tags, &plan.withheld);
        storage::restore_alarms(&live, &historian_conn, &scope).await;
        start(
            max_interval,
            &plan,
            &historian,
            &historian_conn,
            &audit,
            &live,
            simulator.as_ref(),
        )
        .await
    } else {
        Vec::new()
    };
    live.install(plan.tags.clone(), &handles, plan.deployment);
    set_role(&live, redundancy.is_some(), active);
    let (script_tx, script_rx) = tokio::sync::mpsc::channel(1024);
    spawn_script_events(&live, &audit, script_rx);
    let mut host = start_workers(&plan, &cfg, active, &live, &script_tx);
    let mut publisher = if active { mqtt.start(&plan) } else { None };
    export_views::spawn(historian_conn.clone());
    parameters::spawn(
        live.clone(),
        historian_conn.clone(),
        store
            .as_ref()
            .map_or_else(|| "local".to_string(), |s| s.1.clone()),
        audit.clone(),
    );
    if let Some(a) = &cfg.api {
        serve_api(Serve {
            cfg: &cfg,
            api: a,
            live: live.clone(),
            audit: audit.clone(),
            audit_log: audit_log.clone(),
            historian_conn: historian_conn.clone(),
            environments: environments.clone(),
            deploy_node: node_name.clone(),
            server: Some(
                redundancy
                    .as_ref()
                    .map_or_else(|| audit.station.clone(), |r| r.1.clone()),
            ),
        })
        .await?;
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
            // Every 1/5 ttl: the fencing check below then falls at 4/5 ttl, not at the
            // end of the lease, when the standby may already take over. The votes have their
            // own task that renews; here it is only a look at the result.
            .map_or(Duration::from_secs(3600), |r| {
                r.2 / if votes.is_some() { 20 } else { 5 }
            }),
    );
    // Longest wait for one configuration database call in this loop: well inside the
    // fencing margin (1/5 ttl), so a database that hangs cannot hold up fencing.
    let db_wait = redundancy
        .as_ref()
        .map_or(Duration::from_secs(5), |r| r.2 / 15);
    // Quick, so that a PLC that moves here is without values for a moment only.
    let mut waiting = tokio::time::interval(Duration::from_secs(1));
    let mut renew_claims = false;
    // The last error of each, to log it once and not every second.
    let mut lease_error = String::new();
    let mut database_error = String::new();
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
                info!(connected = hs.connected, written = hs.written, buffered = hs.buffered, dropped = hs.dropped, spool_bytes = hs.spool_bytes, forwarded = hs.forwarded, "historian status");
                if let Some(p) = &publisher {
                    let m = p.status().borrow().clone();
                    info!(connected = m.connected, topics = m.topics, published = m.published, suppressed = m.suppressed, coalesced = m.coalesced, error = ?m.last_error, "mqtt status");
                }
            }
            () = mqtt.changed() => {
                if active {
                    mqtt.stop(&mut publisher).await;
                    publisher = mqtt.start(&plan);
                }
            }
            _ = lease_tick.tick(), if redundancy.is_some() => {
                let (Some((s, _, _)), Some((group, me, ttl))) = (&store, &redundancy) else { continue };
                // A connection that hangs (network gone, no reset) must still end in an
                // error, or the fencing below never runs.
                // The lease runs from when the database handled the request, which is
                // after this moment: counting from here keeps fencing on the safe side.
                let lw = lease_watch.as_mut().expect("set with redundancy");
                let (sent, renewed) = if let Some(v) = &votes {
                    let r = v.renewed();
                    // This loop looks more often than the lease is renewed.
                    if let Some(took) = r.took {
                        lw.record(took, r.outcome.as_ref().err().map(String::as_str));
                    }
                    (r.since, r.outcome)
                } else {
                    let sent = tokio::time::Instant::now();
                    let renewed = match tokio::time::timeout(db_wait, s.lease_detail(group, me, *ttl)).await {
                        Ok(r) => r.map_err(|e| e.to_string()),
                        Err(_) => Err("configuration database does not answer".to_string()),
                    };
                    lw.record(sent.elapsed(), renewed.as_ref().err().map(String::as_str));
                    (sent, renewed)
                };
                if renewed.is_ok() {
                    lease_error.clear();
                }
                let detail = renewed.as_ref().ok().cloned();
                match renewed.map(|d| d.held) {
                    Ok(true) => {
                        last_renew = sent;
                        if !active {
                            if let Some(v) = &votes {
                                v.set_active(true);
                            }
                            if let Some(c) = &alarm_copy {
                                c.pause(true);
                            }
                            if let Some(d) = &detail {
                                lw.became_active(d);
                            }
                            active = true;
                            plan.withheld = nodes::claim(s, &node_name, &plan.devices(), claim_ttl, db_wait, &plan.withheld).await;
                            let scope = nodes::AlarmScope::new(&node_name, plan.share.as_ref(), &plan.tags, &plan.withheld);
                            storage::take_over_alarms(&live, &historian_conn, &scope, alarm_copy.as_deref()).await;
                            handles = start(max_interval, &plan, &historian, &historian_conn, &audit, &live, simulator.as_ref()).await;
                            live.install(plan.tags.clone(), &handles, plan.deployment);
                            set_role(&live, true, true);
                            host = start_workers(&plan, &cfg, true, &live, &script_tx);
                            publisher = mqtt.start(&plan);
                            record_later(&audit, AuditEvent::new(Category::System, "became_active", "skipper-runtime").object(group.clone()));
                        }
                    }
                    Ok(false) => {
                        if active {
                            lw.became_standby(detail.as_ref().and_then(|d| d.holder.as_deref()));
                            stop_workers(&mut host).await;
                            mqtt.stop(&mut publisher).await;
                            demote(&mut handles, &live, &plan).await;
                            active = false;
                            set_role(&live, true, false);
                            stands_by(votes.as_deref(), alarm_copy.as_deref());
                            record_later(&audit, AuditEvent::new(Category::System, "became_standby", "skipper-runtime").object(group.clone()));
                        }
                    }
                    Err(e) => {
                        // Self-fencing: without a renewed lease we must assume the standby takes over.
                        if active && last_renew.elapsed() >= *ttl * 4 / 5 {
                            lw.fenced(&e, last_renew.elapsed());
                            // The drivers first: that is what must stop in time.
                            demote(&mut handles, &live, &plan).await;
                            active = false;
                            stands_by(votes.as_deref(), alarm_copy.as_deref());
                            stop_workers(&mut host).await;
                            mqtt.stop(&mut publisher).await;
                            set_role(&live, true, false);
                        } else if e != lease_error {
                            warn!(error = %e, "lease renewal failed");
                            lease_error = e;
                        }
                    }
                }
            }
            _ = waiting.tick(), if active && (renew_claims || !plan.withheld.is_empty()) => {
                let Some((s, node, _)) = &store else { continue };
                renew_claims = false;
                let now = nodes::claim(s, node, &plan.devices(), claim_ttl, db_wait, &plan.withheld).await;
                if now != plan.withheld {
                    info!(waiting_for = ?now, "PLCs of this node changed hands, restarting drivers");
                    stop_workers(&mut host).await;
                    mqtt.stop(&mut publisher).await;
                    for (_, d) in &handles {
                        d.shutdown().await;
                    }
                    plan.withheld = now;
                    let scope = nodes::AlarmScope::new(&node_name, plan.share.as_ref(), &plan.tags, &plan.withheld);
                    storage::restore_alarms(&live, &historian_conn, &scope).await;
                    handles = start(max_interval, &plan, &historian, &historian_conn, &audit, &live, simulator.as_ref()).await;
                    live.install(plan.tags.clone(), &handles, plan.deployment);
                    host = start_workers(&plan, &cfg, true, &live, &script_tx);
                    publisher = mqtt.start(&plan);
                }
            }
            _ = poll.tick(), if store.is_some() => {
                let Some((s, node, _)) = &store else { continue };
                let latest = match tokio::time::timeout(db_wait, s.latest_deployment(node)).await {
                    Ok(r) => r.map_err(|e| e.to_string()),
                    Err(_) => Err("configuration database does not answer".to_string()),
                };
                if latest.is_ok() {
                    renew_claims = true;
                    database_error.clear();
                }
                match latest {
                    Ok(id) if id != plan.deployment => match plan_from_db(s, node, live.simulation, false).await {
                        // Something for another node only: nothing to restart here.
                        Ok(mut p) if p.share.is_some() && p.runs_the_same(&plan) => {
                            info!(from = ?plan.deployment, to = ?p.deployment, "new deployment, nothing changes on this node");
                            p.withheld = std::mem::take(&mut plan.withheld);
                            plan = p;
                            monitor::engine::layout(&plan.drivers);
                            live.install(plan.tags.clone(), &handles, plan.deployment);
                            if let Ok(mut o) = live.objects.write() {
                                *o = plan.objects.clone();
                            }
                            if let Err(e) = s.report_running(node, &plan.running).await {
                                warn!(error = %e, "could not report running objects");
                            }
                        }
                        Ok(p) => {
                            info!(from = ?plan.deployment, to = ?p.deployment, "new deployment, restarting drivers");
                            stop_workers(&mut host).await;
                            mqtt.stop(&mut publisher).await;
                            for (_, d) in &handles {
                                d.shutdown().await;
                            }
                            let before = std::mem::replace(&mut plan, p).withheld;
                            monitor::engine::layout(&plan.drivers);
                            nodes::hand_over(&live, plan.share.as_ref());
                            if active {
                                // Also lets go of the PLCs that moved to another node.
                                plan.withheld = nodes::claim(s, node, &plan.devices(), claim_ttl, db_wait, &before).await;
                                let scope = nodes::AlarmScope::new(&node_name, plan.share.as_ref(), &plan.tags, &plan.withheld);
                                storage::restore_alarms(&live, &historian_conn, &scope).await;
                            }
                            handles = if active { start(max_interval, &plan, &historian, &historian_conn, &audit, &live, simulator.as_ref()).await } else { Vec::new() };
                            live.install(plan.tags.clone(), &handles, plan.deployment);
                            host = start_workers(&plan, &cfg, active, &live, &script_tx);
                            publisher = if active { mqtt.start(&plan) } else { None };
                            if let Err(e) = s.report_running(node, &plan.running).await {
                                warn!(error = %e, "could not report running objects");
                            }
                            audit.record(AuditEvent::new(Category::System, "deployment_applied", "skipper-runtime")
                                .object(node.clone())
                                .details(serde_json::json!({ "deployment": plan.deployment }))).await;
                        }
                        Err(e) => monitor::deploy_failed(&e.to_string()),
                    },
                    Ok(_) => {}
                    Err(e) => {
                        if e != database_error {
                            monitor::config_db_unavailable(&e);
                            database_error = e;
                        }
                        // Soon again: the claims on the PLCs may be over by then.
                        poll.reset_after(Duration::from_secs(1));
                    }
                }
            }
        }
    }

    info!("stopping");
    environments.stop_all().await;
    stop_workers(&mut host).await;
    for (_, d) in &handles {
        d.shutdown().await;
    }
    // After the drivers, so the final (out of service) values still go out.
    tokio::time::sleep(Duration::from_millis(300)).await;
    mqtt.stop(&mut publisher).await;
    if let (Some((s, _, _)), Some((group, me, _)), true) = (&store, &redundancy, active) {
        // Hand over at once instead of letting the lease expire.
        if let Some(lw) = &lease_watch {
            lw.handed_over();
        }
        match &votes {
            Some(v) => v.release().await,
            None => {
                let _ = s.release(group, me).await;
            }
        }
    }
    // Let the forwarders hand over the final (out of service) samples before the last flush.
    tokio::time::sleep(Duration::from_millis(200)).await;
    historian.flush().await;
    audit
        .record(AuditEvent::new(
            Category::System,
            "service_stop",
            "skipper-runtime",
        ))
        .await;
    Ok(())
}

/// What the API needs, see [`serve_api`].
struct Serve<'a> {
    cfg: &'a config::Config,
    api: &'a config::ApiConfig,
    live: Arc<api::Live>,
    audit: Arc<Audit>,
    audit_log: Option<Arc<AuditLog>>,
    historian_conn: String,
    environments: Arc<environments::Environments>,
    deploy_node: String,
    /// Name of this server for the screen servers; `None` on a screen server itself.
    server: Option<String>,
}

/// Start the API with the screens, and the other environments of this server.
async fn serve_api(s: Serve<'_>) -> Result<()> {
    let Serve {
        cfg,
        api: a,
        live,
        audit,
        audit_log,
        historian_conn,
        environments,
        deploy_node,
        server,
    } = s;
    if a.users.is_empty() && cfg.config_db.is_none() {
        warn!("[api] has no users and there is no [config_db]; nobody can log in");
    }
    // Only with a configuration database can a screen server find this one.
    let server = server.filter(|_| cfg.config_db.is_some());
    let link_token = server.is_some().then(link::new_token);
    let state = Arc::new(api::ApiState {
        live,
        auth: auth::Authenticator::new(a.users.clone()),
        sessions: Arc::new(session::Sessions::new(
            Duration::from_secs(a.session_idle_minutes.max(1) * 60),
            Duration::from_secs(a.session_max_hours.max(1) * 3600),
            match &cfg.config_db {
                Some(c) => Some(config::expand_env(&c.conn)?),
                None => None,
            },
            a.tls,
        )),
        closed: closed::Closed::new(cfg)?,
        engineering: engineering::Elsewhere::new(cfg)?,
        rights: rights::Rights::new(cfg.config_db.is_some()),
        audit,
        audit_log,
        historian_conn,
        // Its own connection: a long engineering save must not hold up the lease
        // renewal (and with it the fencing) on the runtime's connection.
        config: match &cfg.config_db {
            Some(c) => Some(Arc::new(
                ConfigStore::connect(&config::expand_env(&c.conn)?).await?,
            )),
            None => None,
        },
        config_conn: match &cfg.config_db {
            Some(c) => Some(config::expand_env(&c.conn)?),
            None => None,
        },
        node: cfg
            .config_db
            .as_ref()
            .map_or_else(|| "local".to_string(), |c| c.node.clone()),
        deploy_node,
        link_token: link_token.clone(),
        i18n: Arc::new(i18n::Catalogs::load(&cfg.i18n)?),
        environments: environments.clone(),
        secrets: secrets::Secrets::load(cfg)?,
    });
    users::spawn_refresh(state.clone());
    directory::spawn_refresh(state.clone());
    mail::spawn(state.clone());
    monitor::alarms::spawn(state.clone());
    rights::spawn_refresh(state.clone());
    alarms::classes::spawn_refresh(state.clone());
    alarms::shelving::spawn_refresh(state.clone());
    theme::spawn_refresh(state.clone());
    let (config, node) = (state.config.clone(), state.node.clone());
    tls::serve(a, api::router(state)).await?;
    if let (Some(store), Some(name), Some(token)) = (config, server, link_token) {
        link::spawn_register(store, node, name, token, a);
    }
    // After this one listens, so a shared self-signed certificate exists.
    environments.start_all().await;
    discovery::spawn(cfg, a, environments);
    Ok(())
}

/// Spawn drivers and their forwarding tasks. With a `simulator` (a simulation environment)
/// every driver gets a simulated PLC instead of the configured address.
async fn start(
    max_interval: Duration,
    plan: &Plan,
    historian: &Historian,
    historian_conn: &str,
    audit: &Arc<Audit>,
    live: &Arc<api::Live>,
    simulator: Option<&simplc::Simulator>,
) -> Vec<(String, drivers::Handle)> {
    let mut handles = Vec::new();
    let mut collecting = Vec::new();
    // Batch context tags of all drivers go to one tracker; it stops with the drivers.
    let (batch_tx, batch_rx) = tokio::sync::mpsc::channel(1024);
    let batch_tx = (!plan.batch.is_empty()).then_some(batch_tx);
    let devices = plan
        .drivers
        .iter()
        .filter(|d| !plan.withheld.contains(&d.name));
    // One more for the internal tags, when there are any.
    let internal = plan.internal.first().and_then(|t| t.device.clone());
    for dcfg in devices.map(Some).chain(internal.is_some().then_some(None)) {
        let (name, driver, go) = match (dcfg, &internal) {
            (Some(d), _) => match drivers::spawn(d, &plan.tags, simulator).await {
                Some(driver) => (d.name.clone(), driver, None),
                None => continue,
            },
            (None, Some(name)) => {
                let memory = live.script_memory.clone();
                let (driver, go) = internal::spawn(name, &plan.internal, memory);
                (name.clone(), driver, Some(go))
            }
            (None, None) => continue,
        };
        if let Some(tx) = batch_tx.clone() {
            let mut rx = driver.subscribe();
            tokio::spawn(async move {
                loop {
                    match rx.recv().await {
                        Ok(b) => {
                            if tx.send(b).await.is_err() {
                                break;
                            }
                        }
                        Err(tokio::sync::broadcast::error::RecvError::Lagged(n)) => {
                            warn!(
                                missed = n,
                                "batch tracker lagged; context changes may be missed"
                            )
                        }
                        Err(_) => break,
                    }
                }
            });
        }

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

        if let Some(go) = go {
            go.notify_one();
            handles.push((name, driver));
            continue;
        }
        let mut st = driver.status();
        let audit = audit.clone();
        let dev = name.clone();
        tokio::spawn(async move {
            let mut was_connected = false;
            while st.changed().await.is_ok() {
                let state = st.borrow_and_update().state.clone();
                let event = match (&state, was_connected) {
                    (LinkState::Connected { pdu_size }, false) => Some(
                        AuditEvent::new(Category::System, "plc_connected", "skipper-runtime")
                            .object(dev.clone())
                            .details(serde_json::json!({ "pdu_size": pdu_size })),
                    ),
                    (LinkState::Disconnected { error, .. }, true) => Some(
                        AuditEvent::new(Category::System, "plc_disconnected", "skipper-runtime")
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
        collecting.push(driver.status());
        handles.push((name, driver));
    }
    collecting::spawn(
        historian_conn.to_string(),
        audit.station.clone(),
        collecting,
    );
    if batch_tx.is_some() {
        drop(batch_tx);
        batch::spawn(plan.batch.clone(), historian_conn.to_string(), batch_rx);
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
                    () = environments::manager_gone() => {}
                    () = monitor::engine::hand_over_requested() => {}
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

fn set_role(live: &api::Live, redundant: bool, active: bool) {
    if let Ok(mut r) = live.role.write() {
        *r = match (redundant, active) {
            (false, _) => "single",
            (true, true) => "active",
            (true, false) => "standby",
        };
    }
}

/// This server is standby now, and no driver runs any more.
fn stands_by(votes: Option<&votes::Keeper>, alarms: Option<&storage::AlarmCopy>) {
    if let Some(v) = votes {
        v.set_active(false);
    }
    if let Some(a) = alarms {
        a.pause(false);
    }
}

/// Without waiting for the audit database: that may be away at a switch-over.
fn record_later(audit: &Arc<Audit>, event: AuditEvent) {
    let audit = audit.clone();
    tokio::spawn(async move { audit.record(event).await });
}

/// Stop all drivers and clear the live values (they are no longer updated).
async fn demote(handles: &mut Vec<(String, drivers::Handle)>, live: &api::Live, plan: &Plan) {
    for (_, d) in handles.iter() {
        d.shutdown().await;
    }
    handles.clear();
    if let Ok(mut v) = live.values.write() {
        v.clear();
    }
    storage::clear_alarms(live);
    live.install(plan.tags.clone(), handles, plan.deployment);
}

/// What works with the values of the drivers.
#[derive(Default)]
struct Workers {
    scripts: Option<scripts::ScriptHost>,
    calc: Option<calc::Calculator>,
    procedures: Option<procedures::start::Starts>,
}

/// Start what the deployment has of it, when this node is active.
fn start_workers(
    plan: &Plan,
    cfg: &config::Config,
    active: bool,
    live: &Arc<api::Live>,
    events: &tokio::sync::mpsc::Sender<scripts::ScriptEvent>,
) -> Workers {
    let withheld = plan
        .withheld
        .iter()
        .any(|d| d == skipper_model::calc::DEVICE);
    let conn = config::expand_env(&cfg.historian.conn).ok();
    let calc = conn.filter(|_| active && !withheld).and_then(|conn| {
        let max_interval = Duration::from_secs(cfg.historian.max_interval_s.max(1));
        calc::Calculator::start(&cfg.calc, &plan.calc, conn, max_interval, live.clone())
    });
    live.procedures.install(&plan.drivers);
    Workers {
        scripts: start_scripts(plan, &cfg.scripts, active, live, events),
        calc,
        procedures: active
            .then(|| procedures::start::Starts::spawn(live, &plan.objects, calc::zone()))
            .flatten(),
    }
}

async fn stop_workers(w: &mut Workers) {
    if let Some(p) = w.procedures.take() {
        p.stop().await;
    }
    if let Some(c) = w.calc.take() {
        c.stop().await;
    }
    if let Some(h) = w.scripts.take() {
        h.shutdown().await;
    }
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
        *st = scripts::not_run_yet(&plan.scripts);
    }
    if !active || !cfg.enabled || plan.scripts.iter().all(|s| s.shared) {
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
                        monitor::script_compile(&live, &id, &msg);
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
                    if let Err(e) = live
                        .write_text(&tag, &text, &format!("script:{script}"))
                        .await
                    {
                        monitor::script_write_failed(&script, &tag, &e.to_string());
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
                E::Log { script, msg, level } if level != "info" => {
                    monitor::script_log(&script, &level, &msg)
                }
                E::Log { script, msg, .. } => info!(script = %script, "{msg}"),
                E::Done { script, ms } => {
                    if let Ok(mut st) = live.scripts.write() {
                        if let Some(s) = st.get_mut(&script) {
                            s.runs += 1;
                            s.last_ms = Some(ms);
                            s.last_error = None;
                        }
                    }
                }
                E::Error {
                    script,
                    msg,
                    line,
                    detail,
                    trigger,
                } => {
                    monitor::script_error(&live, &script, &msg, &detail, trigger.as_deref());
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
                        audit
                            .record(script_event("error", &script).failed(&msg))
                            .await;
                    }
                }
                E::Restart {
                    reason,
                    disabled,
                    hang,
                } => {
                    monitor::script_restart(&live, &reason, disabled.as_deref(), hang.as_ref());
                    if let Some(id) = &disabled {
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
                            AuditEvent::new(Category::Script, "host_restart", "skipper-runtime")
                                .failed(&reason),
                        )
                        .await;
                }
            }
        }
    });
}
