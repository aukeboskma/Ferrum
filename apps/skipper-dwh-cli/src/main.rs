//! `skipper-dwh`: load the data warehouse from the historian.
//!
//! ```text
//! skipper-dwh run                       # keep loading; only one instance is active at a time
//! skipper-dwh once                      # one run, then exit
//! skipper-dwh status                    # watermarks and row counts
//! skipper-dwh kind 'FT%.FT.PV' flow     # set the kind of matching tags
//! skipper-sim --list-tags | skipper-dwh kinds -   # kinds from a "name<TAB>kind" list
//! skipper-dwh --config '…' --node A,B run       # kinds, units and equipment from the model
//! skipper-dwh shift set night 22:00 06:00 --days 1-5
//! ```

use anyhow::{bail, Context, Result};
use chrono::Utc;
use clap::{Parser, Subcommand};
use skipper_dwh::{set_kind, LoadConfig, Loader, KINDS};
use std::io::BufRead;

mod model;
mod shifts;
use std::time::Duration;
use tracing::{info, warn};

#[derive(Parser)]
#[command(version, about = "Skipper data warehouse loader")]
struct Args {
    /// History database (libpq connection string).
    #[arg(long, env = "SKIPPER_HISTORY_DB", global = true, default_value = "")]
    history: String,
    /// Data warehouse database (libpq connection string).
    #[arg(long, env = "SKIPPER_DWH_DB", global = true, default_value = "")]
    dwh: String,
    /// Load an hour this many seconds after it ended. Must be longer than the
    /// historian's late_after, or samples that arrive that late are missed.
    #[arg(long, default_value_t = 360, global = true)]
    lag_s: i64,
    /// Seconds a logged value stays in effect without a newer sample; must be
    /// longer than the runtime's `max_interval_s`.
    #[arg(long, default_value_t = 3600, global = true)]
    max_hold_s: i64,
    /// At most this many hours per run.
    #[arg(long, default_value_t = 24, global = true)]
    max_hours: usize,
    /// Configuration database: take kinds, units and equipment from the deployed model.
    #[arg(long, env = "SKIPPER_CONFIG_DB", global = true, default_value = "")]
    config: String,
    /// Runtime node(s) whose deployment is the model, comma separated. Default: all of them.
    #[arg(long, env = "SKIPPER_DWH_NODE", global = true, default_value = "")]
    node: String,
    /// The plant's time zone, for dates, weeks and shifts.
    #[arg(
        long,
        env = "SKIPPER_DWH_TIMEZONE",
        global = true,
        default_value = "Europe/Amsterdam"
    )]
    timezone: String,
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Keep loading. A second instance waits as standby until the first stops.
    Run {
        /// Seconds between runs.
        #[arg(long, default_value_t = 60)]
        interval: u64,
    },
    /// One run, then exit.
    Once,
    /// Watermarks and row counts.
    Status,
    /// Set the kind (analog, flow, counter, digital, state, identity; `auto` = from the
    /// model again) of tags matching a LIKE pattern.
    Kind {
        pattern: String,
        kind: String,
        /// Also keep minute values for these tags.
        #[arg(long)]
        minute: bool,
        /// Stop keeping minute values for these tags.
        #[arg(long, conflicts_with = "minute")]
        no_minute: bool,
    },
    /// Set kinds from a file (or `-` for stdin) with lines `name<TAB>kind`.
    Kinds { file: String },
    /// Shifts (in local time).
    Shift {
        #[command(subcommand)]
        cmd: shifts::ShiftCmd,
    },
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
    if args.dwh.is_empty() {
        bail!("no data warehouse database: use --dwh or SKIPPER_DWH_DB");
    }
    let cfg = loader_cfg(&args)?;
    match args.cmd {
        Cmd::Shift { ref cmd } => {
            let mut dwh = dwh(&args.dwh).await?;
            shifts::run(&mut dwh, cmd, cfg.timezone).await?;
        }
        Cmd::Kind {
            pattern,
            kind,
            minute,
            no_minute,
        } => {
            check_kind(&kind)?;
            let dwh = dwh(&args.dwh).await?;
            let detail = (minute || no_minute).then_some(minute);
            let n = set_kind(&dwh, &pattern, &kind, detail).await?;
            println!("{n} tags set to {kind}");
        }
        Cmd::Kinds { file } => {
            let dwh = dwh(&args.dwh).await?;
            let reader: Box<dyn BufRead> = if file == "-" {
                Box::new(std::io::stdin().lock())
            } else {
                Box::new(std::io::BufReader::new(
                    std::fs::File::open(&file).with_context(|| format!("open {file}"))?,
                ))
            };
            let mut total = 0;
            for line in reader.lines() {
                let line = line?;
                let mut parts = line.split('\t');
                let (Some(name), Some(kind)) = (parts.next(), parts.next()) else {
                    continue;
                };
                if name.is_empty() || name.starts_with('#') {
                    continue;
                }
                check_kind(kind)?;
                total += set_kind(&dwh, name, kind, None).await?;
            }
            println!("{total} tags set");
        }
        Cmd::Status => {
            let dwh = dwh(&args.dwh).await?;
            for r in dwh
                .query(
                    "SELECT source, watermark, last_id, updated_at FROM load_state ORDER BY source",
                    &[],
                )
                .await?
            {
                let wm: Option<chrono::DateTime<Utc>> = r.get(1);
                let at: chrono::DateTime<Utc> = r.get(3);
                println!(
                    "{:<10} watermark {:<26} last id {:<10} updated {}",
                    r.get::<_, String>(0),
                    wm.map(|w| w.to_rfc3339()).unwrap_or_else(|| "-".into()),
                    r.get::<_, i64>(2),
                    at.to_rfc3339()
                );
            }
            for table in [
                "dim_tag",
                "fact_tag_1h",
                "fact_tag_1m",
                "dim_batch",
                "fact_step",
                "fact_step_tag",
                "dim_equipment",
                "fact_alarm",
                "fact_event",
                "dim_time",
            ] {
                let n: i64 = dwh
                    .query_one(&format!("SELECT count(*) FROM {table}"), &[])
                    .await?
                    .get(0);
                println!("{table:<14} {n} rows");
            }
        }
        Cmd::Once => {
            let lock = dwh(&args.dwh).await?;
            let got: bool = lock
                .query_one("SELECT pg_try_advisory_lock(7202613)", &[])
                .await?
                .get(0);
            if !got {
                bail!("another skipper-dwh is loading; try again later");
            }
            let mut loader = loader(&args, cfg).await?;
            if let Some(mut m) = model_source(&args).await? {
                m.refresh(&mut loader).await?;
            }
            loop {
                let rep = loader.run_once(Utc::now()).await?;
                println!("{rep:?}");
                if rep.hours_behind == 0 || rep.hours == 0 {
                    break;
                }
            }
        }
        Cmd::Run { interval } => {
            // One active loader: the one holding the advisory lock. The lock
            // is tied to this connection, so it is released when we die.
            let lock = dwh(&args.dwh).await?;
            loop {
                let got: bool = lock
                    .query_one("SELECT pg_try_advisory_lock(7202613)", &[])
                    .await?
                    .get(0);
                if got {
                    break;
                }
                info!("another skipper-dwh is active; standing by");
                tokio::time::sleep(Duration::from_secs(10)).await;
            }
            info!("active");
            let mut loader = loader(&args, cfg).await?;
            let mut models = model_source(&args).await?;
            loop {
                if let Some(m) = models.as_mut() {
                    if let Err(e) = m.refresh(&mut loader).await {
                        warn!(error = %e, "could not apply the deployed model");
                    }
                }
                match loader.run_once(Utc::now()).await {
                    Ok(rep) if rep.hours_behind > 0 && rep.hours > 0 => continue,
                    Ok(_) => {}
                    Err(e) => {
                        warn!(error = %e, "run failed; reconnecting");
                        tokio::time::sleep(Duration::from_secs(interval)).await;
                        loader = self::loader(&args, loader_cfg(&args)?).await?;
                        models = model_source(&args).await?;
                        continue;
                    }
                }
                if lock.is_closed() {
                    bail!("lost the data warehouse connection that holds the lock");
                }
                tokio::time::sleep(Duration::from_secs(interval)).await;
            }
        }
    }
    Ok(())
}

fn loader_cfg(args: &Args) -> Result<LoadConfig> {
    let late_after = skipper_historian::HistorianConfig::new("").late_after;
    let min_lag =
        chrono::Duration::from_std(late_after).unwrap_or_default() + skipper_dwh::load::LAG_MARGIN;
    if chrono::Duration::seconds(args.lag_s) < min_lag {
        warn!(
            lag_s = args.lag_s,
            "--lag-s is shorter than the historian's late_after ({} s) plus a margin: samples that arrive \
             that late can be missing from the hourly values; use at least {} s",
            late_after.as_secs(),
            min_lag.num_seconds()
        );
    }
    Ok(LoadConfig {
        lag: chrono::Duration::seconds(args.lag_s),
        max_hold: chrono::Duration::seconds(args.max_hold_s),
        max_hours_per_run: args.max_hours,
        timezone: args
            .timezone
            .parse()
            .map_err(|e| anyhow::anyhow!("time zone `{}`: {e}", args.timezone))?,
    })
}

async fn model_source(args: &Args) -> Result<Option<model::ModelSource>> {
    if args.config.is_empty() {
        return Ok(None);
    }
    Ok(Some(
        model::ModelSource::connect(&args.config, &args.node).await?,
    ))
}

fn check_kind(kind: &str) -> Result<()> {
    if !KINDS.contains(&kind) && kind != "auto" {
        bail!(
            "unknown kind `{kind}`; use one of {} or auto",
            KINDS.join(", ")
        );
    }
    Ok(())
}

async fn dwh(conn: &str) -> Result<skipper_dwh::Client> {
    let mut c = skipper_historian::connect(conn)
        .await
        .context("connect to data warehouse database")?;
    skipper_dwh::schema::migrate(&mut c).await?;
    Ok(c)
}

async fn loader(args: &Args, cfg: LoadConfig) -> Result<Loader> {
    if args.history.is_empty() {
        bail!("no history database: use --history or SKIPPER_HISTORY_DB");
    }
    let hist = skipper_historian::connect(&args.history)
        .await
        .context("connect to history database")?;
    let dwh = skipper_historian::connect(&args.dwh)
        .await
        .context("connect to data warehouse database")?;
    Ok(Loader::new(hist, dwh, cfg).await?)
}
