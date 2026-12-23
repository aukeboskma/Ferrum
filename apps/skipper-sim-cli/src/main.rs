//! `skipper-sim`: fill a history database with a simulated dairy plant.
//!
//! ```text
//! skipper-sim --history "<conn>" --from 2027-01-04T00:00:00Z --hours 72   # history, as fast as possible
//! skipper-sim --history "<conn>" --realtime                               # live, one tick per second
//! ```

use anyhow::{Context, Result};
use chrono::{DateTime, Duration, Utc};
use clap::Parser;
use skipper_historian::{Historian, HistorianConfig};
use skipper_sim::{Plant, PlantConfig};

#[derive(Parser)]
#[command(
    version,
    about = "Skipper plant simulator (dairy: pasteuriser and two fermentation tanks)"
)]
struct Args {
    /// History database (libpq connection string).
    #[arg(long, env = "SKIPPER_HISTORY_DB")]
    history: String,
    /// Start of the simulated history (RFC 3339). Default: `--hours` before now.
    #[arg(long)]
    from: Option<DateTime<Utc>>,
    /// Hours to simulate (ignored with --realtime).
    #[arg(long, default_value_t = 24)]
    hours: i64,
    /// Run live against the clock, one tick per second, until stopped.
    #[arg(long)]
    realtime: bool,
    /// Extra random-walk tags for load.
    #[arg(long, default_value_t = 0)]
    extra_tags: usize,
    #[arg(long, default_value_t = 1)]
    seed: u64,
    /// Maximum interval between logged values, seconds.
    #[arg(long, default_value_t = 900)]
    max_interval_s: i64,
    /// Print the tags with their kind (fact/dimension) and exit.
    #[arg(long)]
    list_tags: bool,
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "info,tokio_postgres=warn".into()),
        )
        .init();
    let args = Args::parse();
    let mut plant = Plant::new(PlantConfig {
        seed: args.seed,
        extra_tags: args.extra_tags,
        max_interval_s: args.max_interval_s,
    });
    if args.list_tags {
        for t in plant.tags() {
            println!("{}\t{}\t{}", t.name, t.kind.as_str(), t.eng_unit);
        }
        return Ok(());
    }

    let mut events_db = skipper_historian::connect(&args.history)
        .await
        .context("connect to history database")?;
    skipper_events::schema::migrate(&mut events_db).await?;
    let mut cfg = HistorianConfig::new(args.history.clone());
    if !args.realtime {
        // Simulated history is old by definition; do not report it as late.
        cfg.late_after = std::time::Duration::from_secs(10 * 365 * 24 * 3600);
        cfg.batch_size = 50_000;
    }
    let historian = Historian::start(cfg);

    if args.realtime {
        let mut tick = tokio::time::interval(std::time::Duration::from_secs(1));
        loop {
            tick.tick().await;
            let (samples, events) = plant.tick(Utc::now(), 1.0);
            historian.record_many(samples).await;
            skipper_events::store::insert(&events_db, &events).await?;
        }
    }

    let from = args
        .from
        .unwrap_or_else(|| Utc::now() - Duration::hours(args.hours));
    let secs = args.hours * 3600;
    let (mut n_samples, mut n_events) = (0usize, 0usize);
    let mut samples = Vec::new();
    let mut events = Vec::new();
    for s in 1..=secs {
        let (out, ev) = plant.tick(from + Duration::seconds(s), 1.0);
        n_samples += out.len();
        n_events += ev.len();
        samples.extend(out);
        events.extend(ev);
        if samples.len() >= 50_000 || s == secs {
            historian.record_many(std::mem::take(&mut samples)).await;
            skipper_events::store::insert(&events_db, &std::mem::take(&mut events)).await?;
        }
        if s % (6 * 3600) == 0 {
            tracing::info!(hours = s / 3600, n_samples, n_events, "simulated");
        }
    }
    historian.flush().await;
    let stats = historian.stats().borrow().clone();
    println!(
        "{} hours simulated from {from}: {n_samples} samples, {n_events} batch events, {} written, last error {:?}",
        args.hours, stats.written, stats.last_error
    );
    Ok(())
}
