//! `ferrum-logger`: the phase 1 datalogger.
//!
//! Polls every configured PLC and writes every change to the historian.
//! Service events (start, stop, PLC connected/disconnected) go to the audit
//! database when one is configured.
//!
//! ```text
//! ferrum-logger --config /etc/ferrum/logger.toml
//! ferrum-logger --config logger.toml --check     # validate only
//! ```

mod config;

use anyhow::Result;
use clap::Parser;
use ferrum_audit::{AuditEvent, AuditLog, Category};
use ferrum_historian::{Historian, HistorianConfig};
use ferrum_s7::{LinkState, S7Driver};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tracing::{error, info, warn};

#[derive(Parser)]
#[command(
    name = "ferrum-logger",
    version,
    about = "Ferrum datalogger: S7 PLCs to the historian"
)]
struct Cli {
    #[arg(
        long,
        short,
        env = "FERRUM_LOGGER_CONFIG",
        default_value = "/etc/ferrum/logger.toml"
    )]
    config: PathBuf,
    /// Validate the configuration and exit.
    #[arg(long)]
    check: bool,
    /// Seconds between status lines in the log.
    #[arg(long, default_value_t = 60)]
    status_every: u64,
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()),
        )
        .init();
    let cli = Cli::parse();
    let cfg = config::Config::load(&cli.config)?;
    let base = cli.config.parent().map(PathBuf::from).unwrap_or_default();
    let drivers = cfg.drivers(&base)?;
    let tag_count: usize = drivers
        .iter()
        .flat_map(|d| &d.groups)
        .map(|g| g.tags.len())
        .sum();
    if cli.check {
        println!(
            "configuration OK: {} PLC(s), {tag_count} tag(s)",
            drivers.len()
        );
        for d in &drivers {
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

    let historian = Historian::start(HistorianConfig::new(config::expand_env(
        &cfg.historian.conn,
    )?));
    let audit = match &cfg.audit {
        Some(a) => match AuditLog::connect(&config::expand_env(&a.conn)?).await {
            Ok(l) => Some(Arc::new(l)),
            Err(e) => {
                // Not fatal for data logging; the log line keeps the evidence.
                error!(error = %e, "audit database unavailable; service events are only logged locally");
                None
            }
        },
        None => None,
    };
    let audit_event = |e: AuditEvent| {
        let audit = audit.clone();
        async move {
            if let Some(a) = audit {
                if let Err(err) = a.record(&e).await {
                    warn!(error = %err, "could not write audit event");
                }
            }
        }
    };
    let host = std::env::var("HOSTNAME").unwrap_or_else(|_| "ferrum".into());
    audit_event(
        AuditEvent::new(Category::System, "service_start", "ferrum-logger")
            .station(host.clone())
            .details(serde_json::json!({ "version": env!("CARGO_PKG_VERSION"), "plcs": drivers.len(), "tags": tag_count })),
    )
    .await;
    info!(
        plcs = drivers.len(),
        tags = tag_count,
        "ferrum-logger starting"
    );

    let mut handles = Vec::new();
    for dcfg in drivers {
        let name = dcfg.name.clone();
        let driver = S7Driver::spawn(dcfg);
        // Forward value changes. Tag names are global, so the device is not part of the key.
        let mut rx = driver.subscribe();
        let h = historian.clone();
        let dev = name.clone();
        tokio::spawn(async move {
            loop {
                match rx.recv().await {
                    Ok(batch) => {
                        h.record_many(batch.iter().map(|u| (u.tag.clone(), u.sample.clone())))
                            .await
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(n)) => {
                        warn!(device = %dev, missed = n, "historian forwarder lagged; some changes not stored")
                    }
                    Err(_) => break,
                }
            }
        });
        // Connection state changes to the audit trail.
        let mut st = driver.status();
        let ae = audit.clone();
        let dev = name.clone();
        let station = host.clone();
        tokio::spawn(async move {
            let mut was_connected = false;
            while st.changed().await.is_ok() {
                let state = st.borrow_and_update().state.clone();
                let connected = matches!(state, LinkState::Connected { .. });
                let event = match (&state, was_connected) {
                    (LinkState::Connected { pdu_size }, false) => Some(
                        AuditEvent::new(Category::System, "plc_connected", "ferrum-logger")
                            .object(dev.clone())
                            .details(serde_json::json!({ "pdu_size": pdu_size })),
                    ),
                    (LinkState::Disconnected { error, .. }, true) => Some(
                        AuditEvent::new(Category::System, "plc_disconnected", "ferrum-logger")
                            .object(dev.clone())
                            .failed(error),
                    ),
                    _ => None,
                };
                was_connected = connected;
                if let (Some(e), Some(a)) = (event, ae.as_ref()) {
                    let _ = a.record(&e.station(station.clone())).await;
                }
            }
        });
        handles.push((name, driver));
    }

    let mut every = tokio::time::interval(Duration::from_secs(cli.status_every.max(1)));
    every.tick().await;
    let stop = shutdown_signal();
    tokio::pin!(stop);
    loop {
        tokio::select! {
            _ = &mut stop => break,
            _ = every.tick() => {
                for (name, d) in &handles {
                    let s = d.status().borrow().clone();
                    info!(device = %name, state = ?s.state, cycles = s.cycles, overruns = s.overruns, item_errors = s.item_errors, "driver status");
                }
                let hs = historian.stats().borrow().clone();
                info!(connected = hs.connected, written = hs.written, buffered = hs.buffered, dropped = hs.dropped, "historian status");
            }
        }
    }

    info!("stopping");
    for (_, d) in &handles {
        d.shutdown().await;
    }
    historian.flush().await;
    audit_event(AuditEvent::new(Category::System, "service_stop", "ferrum-logger").station(host))
        .await;
    Ok(())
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
