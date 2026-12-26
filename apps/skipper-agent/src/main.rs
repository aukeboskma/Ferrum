//! skipper-agent: runs on every VM and reports to the `skipper_monitor` database.
//!
//! Every round (10 s by default) it reads CPU per core, memory, disks, network,
//! temperature and the systemd units of the VM's role, writes the latest state and a trend
//! row, and writes an event with its cause when something changes: a service that stopped
//! (and why: exit code, signal, out of memory), a disk that fills up, a clock that is not
//! synchronised. It also copies the journal of the VM, for the page *Logs*. While the database is away everything waits in a spool on disk.

mod broker;
mod central;
mod checks;
mod config;
mod journal;
mod machine;
mod postgres;
mod services;

use anyhow::Result;
use clap::Parser;
use serde_json::{json, Map, Value as Json};
use skipper_monitor::sink::Purge;
use skipper_monitor::{Event, NodeReport, SampleRow, Severity, Sink, SinkConfig};
use std::path::PathBuf;
use std::time::{Duration, Instant};

#[derive(Parser)]
#[command(
    version,
    about = "Skipper agent: machine figures and services of this VM"
)]
struct Cli {
    #[arg(long, default_value = "/etc/skipper/agent.toml")]
    config: PathBuf,
    /// Print one reading as JSON and stop, without the database.
    #[arg(long)]
    once: bool,
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "info,tokio_postgres=warn".into()),
        )
        .init();
    let cli = Cli::parse();
    let cfg = config::Config::load(&cli.config)?;
    let mut machine = machine::Machine::new()?;
    let mut services = services::Services::new(cfg.services.clone());
    if cli.once {
        tokio::time::sleep(Duration::from_millis(500)).await;
        let mut flat = Map::new();
        let m = machine.read(&mut flat);
        let (units, _) = services.read().await;
        println!(
            "{}",
            serde_json::to_string_pretty(
                &json!({ "machine": m, "services": units, "trend": flat })
            )?
        );
        return Ok(());
    }
    let sink = Sink::start(SinkConfig {
        conn: cfg.conn.clone(),
        spool_dir: cfg.spool_dir.clone(),
        spool_max_bytes: 200 * 1024 * 1024,
        purge: Some(Purge {
            node: cfg.node.clone(),
            raw_days: cfg.retention.raw_days,
            minute_days: cfg.retention.minute_days,
            event_days: cfg.retention.event_days,
        }),
    });
    if cfg.logs.enabled {
        tokio::spawn(journal::run(
            cfg.conn.clone(),
            cfg.node.clone(),
            cfg.logs.clone(),
        ));
    }
    let mut pg = cfg.postgres.clone().map(postgres::Postgres::new);
    let broker = cfg.broker.clone().map(broker::Broker::start);
    let mut levels = checks::Levels::default();
    let mut minute = Minute::default();
    let mut cpu_high_since: Option<Instant> = None;
    let mut ntp: Option<bool> = None;
    let mut ntp_checked: Option<Instant> = None;
    let mut pg_state: Json = Json::Null;
    let mut pg_checked: Option<Instant> = None;
    let started = chrono::Utc::now();
    let mut central = central::Central::new(&cfg.conn, &cfg.node);
    let mut tick = tokio::time::interval(Duration::from_secs(cfg.interval_s));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut stop = std::pin::pin!(shutdown());
    tracing::info!(node = %cfg.node, role = %cfg.role, services = ?cfg.services, "skipper-agent starting");
    loop {
        tokio::select! {
            _ = &mut stop => break,
            _ = tick.tick() => {}
        }
        let now = chrono::Utc::now();
        let mut flat = Map::new();
        let m = machine.read(&mut flat);
        let (units, before) = services.read().await;
        for e in checks::units(before.as_ref(), &units) {
            sink.emit(e.object(cfg.node.clone()));
        }
        for u in &units {
            let name = u.unit.trim_end_matches(".service");
            if let Some(c) = u.cpu_pct {
                flat.insert(format!("svc.{name}.cpu"), json!((c * 10.0).round() / 10.0));
            }
            if let Some(mb) = u.mem_mb {
                flat.insert(format!("svc.{name}.mem_mb"), json!(mb.round()));
            }
        }

        // Limits: those of the page System, or those of agent.toml.
        let limits = central.limits().await.unwrap_or_else(|| cfg.limits.clone());
        let l = &limits;
        for d in m["disks"].as_array().into_iter().flatten() {
            let (mount, p) = (
                d["mount"].as_str().unwrap_or("?"),
                d["pct"].as_f64().unwrap_or(0.0),
            );
            let level = u8::from(p >= l.disk_warn_pct) + u8::from(p >= l.disk_fault_pct);
            let ev = levels.set(&format!("disk:{mount}"), level, |lv| {
                Event::new("machine", "disk", checks::severity(lv), match lv {
                    0 => format!("disk {mount} back below {} %: {p} %", l.disk_warn_pct),
                    _ => format!("disk {mount} is {p} % full"),
                })
                .cause(if lv == 0 { "cleared" } else { "disk_full" })
                .params(json!({ "mount": mount, "pct": p, "free_gb": d["total_gb"].as_f64().unwrap_or(0.0) - d["used_gb"].as_f64().unwrap_or(0.0) }))
            });
            ev.into_iter().for_each(|e| sink.emit(e));
        }
        let mem = m["mem_pct"].as_f64().unwrap_or(0.0);
        if let Some(e) = levels.set("memory", u8::from(mem >= l.memory_warn_pct), |lv| {
            Event::new(
                "machine",
                "memory",
                checks::severity(lv),
                format!("memory {mem} % in use"),
            )
            .cause(if lv == 0 { "cleared" } else { "memory_full" })
            .params(json!({ "pct": mem, "swap_used_mb": m["swap_used_mb"] }))
        }) {
            sink.emit(e);
        }
        let cpu = m["cpu"].as_f64().unwrap_or(0.0);
        let core = m["cpu_max_core"].as_f64().unwrap_or(0.0);
        cpu_high_since = if cpu >= l.cpu_warn_pct {
            cpu_high_since.or(Some(Instant::now()))
        } else {
            None
        };
        let busy = cpu_high_since.is_some_and(|t| t.elapsed().as_secs() >= l.cpu_warn_after_s);
        if let Some(e) = levels.set("cpu", u8::from(busy), |lv| {
            Event::new(
                "machine",
                "cpu",
                checks::severity(lv),
                format!("CPU {cpu} % for more than {} s", l.cpu_warn_after_s),
            )
            .cause(if lv == 0 { "cleared" } else { "cpu_busy" })
            .params(json!({ "pct": cpu, "max_core": core, "after_s": l.cpu_warn_after_s }))
        }) {
            sink.emit(e);
        }
        if ntp_checked.is_none_or(|t| t.elapsed() >= Duration::from_secs(60)) {
            ntp_checked = Some(Instant::now());
            ntp = ntp_synchronized().await;
        }
        if let Some(e) = levels.set("clock", u8::from(ntp == Some(false)), |lv| {
            Event::new(
                "machine",
                "clock",
                checks::severity(lv),
                if lv == 0 {
                    "clock synchronised again"
                } else {
                    "clock is not synchronised (NTP)"
                },
            )
            .cause(if lv == 0 { "cleared" } else { "ntp" })
        }) {
            sink.emit(e);
        }
        if let Some(p) = &mut pg {
            if pg_checked.is_none_or(|t| t.elapsed() >= Duration::from_secs(30)) {
                pg_checked = Some(Instant::now());
                let r = p.read().await;
                let level = u8::from(r.is_err()) * 2;
                if let Some(e) = levels.set("postgres", level, |lv| match &r {
                    Err(err) => {
                        let cause = skipper_monitor::cause::classify(err);
                        Event::new(
                            "service:postgresql",
                            "database",
                            checks::severity(lv),
                            format!("PostgreSQL on this VM cannot be read: {err}"),
                        )
                        .cause(cause)
                        .details(json!({ "error": err }))
                    }
                    Ok(_) => Event::new(
                        "service:postgresql",
                        "database",
                        Severity::Info,
                        "PostgreSQL on this VM answers again",
                    )
                    .cause("cleared"),
                }) {
                    sink.emit(e);
                }
                if let Ok(v) = &r {
                    let now = v["connections"].as_f64().unwrap_or(0.0);
                    let max = v["max_connections"].as_f64().unwrap_or(0.0);
                    let level = checks::connections_level(now, max);
                    if let Some(e) =
                        levels.set("connections", level, |lv| checks::connections(lv, now, max))
                    {
                        sink.emit(e);
                    }
                }
                pg_state = match r {
                    Ok(v) => v,
                    Err(e) => json!({ "error": e }),
                };
            }
            if let Some(n) = pg_state["connections"].as_f64() {
                flat.insert("pg_connections".into(), json!(n));
            }
        }

        let mut mqtt = Json::Null;
        if let Some(b) = &broker {
            let r = b.read();
            if let Some(e) = levels.set("broker", u8::from(r.is_err()) * 2, |lv| match &r {
                Err(err) => checks::broker_silent(lv, err),
                Ok(_) => checks::broker_back(),
            }) {
                sink.emit(e);
            }
            mqtt = r.unwrap_or_else(|e| json!({ "error": e }));
            broker::trend(&mqtt, &mut flat);
        }

        let up = units.iter().filter(|u| u.active == "active").count();
        let health = levels.health().worst(if up < units.len() {
            skipper_monitor::Health::Fault
        } else {
            skipper_monitor::Health::Ok
        });
        sink.node(NodeReport {
            node: cfg.node.clone(),
            role: cfg.role.clone(),
            version: env!("CARGO_PKG_VERSION").to_string(),
            interval_s: i32::try_from(cfg.interval_s).unwrap_or(10),
            data: json!({
                "health": health.as_str(),
                "problems": levels.problems(),
                "levels": levels.levels(),
                "limits": l,
                "machine": m,
                "services": units,
                "services_up": up,
                "services_expected": units.len(),
                "ntp_synchronized": ntp,
                "postgres": pg_state,
                "broker": mqtt,
                "agent_started": started,
                "monitor": sink.status(),
            }),
        });
        let flat = Json::Object(flat);
        sink.sample(SampleRow {
            node: cfg.node.clone(),
            ts: now,
            data: flat.clone(),
            minute: false,
        });
        if let Some(avg) = minute.add(now, &flat) {
            sink.sample(SampleRow {
                node: cfg.node.clone(),
                ts: avg.0,
                data: avg.1,
                minute: true,
            });
        }
    }
    tracing::info!("skipper-agent stopping");
    // Give the writer a moment for the last round.
    tokio::time::sleep(Duration::from_millis(1500)).await;
    Ok(())
}

/// Averages per minute, for the trends beyond a day.
#[derive(Default)]
struct Minute {
    start: Option<chrono::DateTime<chrono::Utc>>,
    sums: std::collections::BTreeMap<String, (f64, u32)>,
}

impl Minute {
    /// Add a reading; returns the finished minute when this reading starts a new one.
    fn add(
        &mut self,
        ts: chrono::DateTime<chrono::Utc>,
        flat: &Json,
    ) -> Option<(chrono::DateTime<chrono::Utc>, Json)> {
        use chrono::{DurationRound, TimeDelta};
        let m = ts.duration_trunc(TimeDelta::minutes(1)).ok()?;
        let mut done = None;
        if self.start.is_some_and(|s| s != m) {
            let avg: Map<String, Json> = self
                .sums
                .iter()
                .map(|(k, (s, n))| {
                    (
                        k.clone(),
                        json!(((s / f64::from(*n)) * 10.0).round() / 10.0),
                    )
                })
                .collect();
            done = self.start.map(|s| (s, Json::Object(avg)));
            self.sums.clear();
        }
        self.start = Some(m);
        for (k, v) in flat.as_object().into_iter().flatten() {
            if let Some(x) = v.as_f64() {
                let e = self.sums.entry(k.clone()).or_default();
                e.0 += x;
                e.1 += 1;
            }
        }
        done
    }
}

async fn ntp_synchronized() -> Option<bool> {
    let out = tokio::process::Command::new("timedatectl")
        .args(["show", "-p", "NTPSynchronized", "--value"])
        .output()
        .await
        .ok()?;
    match String::from_utf8_lossy(&out.stdout).trim() {
        "yes" => Some(true),
        "no" => Some(false),
        _ => None,
    }
}

async fn shutdown() {
    let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()).ok();
    tokio::select! {
        _ = tokio::signal::ctrl_c() => {}
        _ = async { match &mut term { Some(t) => { t.recv().await; } None => std::future::pending().await } } => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn minute_averages() {
        let mut m = Minute::default();
        let t = |s: &str| {
            s.parse::<chrono::DateTime<chrono::Utc>>()
                .expect("test value")
        };
        assert!(m
            .add(t("2026-12-23T10:00:05Z"), &json!({"cpu": 10.0}))
            .is_none());
        assert!(m
            .add(t("2026-12-23T10:00:15Z"), &json!({"cpu": 20.0}))
            .is_none());
        let (ts, avg) = m
            .add(t("2026-12-23T10:01:05Z"), &json!({"cpu": 50.0}))
            .expect("test value");
        assert_eq!(ts, t("2026-12-23T10:00:00Z"));
        assert_eq!(avg["cpu"], json!(15.0));
    }
}
