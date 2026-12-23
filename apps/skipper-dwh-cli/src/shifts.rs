//! `skipper-dwh shift`: set, list and remove shifts.

use anyhow::{bail, Context, Result};
use chrono::{DateTime, NaiveDate, NaiveTime, TimeZone, Utc};
use chrono_tz::Tz;
use clap::Subcommand;
use skipper_dwh::time_dim;

#[derive(Subcommand)]
pub enum ShiftCmd {
    /// Add or change a shift, e.g. `set night 22:00 06:00 --days 1-5`.
    Set {
        name: String,
        /// Local start time (HH:MM).
        start: String,
        /// Local end time (HH:MM); before the start = past midnight.
        end: String,
        /// Weekdays on which the shift starts: `1-5`, `1,3,5`; 1 = Monday.
        #[arg(long, default_value = "1-7")]
        days: String,
        /// Valid from this local date (YYYY-MM-DD); default now. Hours loaded before keep
        /// their shift unless they are loaded again.
        #[arg(long)]
        from: Option<String>,
    },
    /// The current shifts (`--all`: with their history).
    List {
        #[arg(long)]
        all: bool,
    },
    /// End a shift.
    Remove { name: String },
}

pub async fn run(dwh: &mut skipper_dwh::Client, cmd: &ShiftCmd, tz: Tz) -> Result<()> {
    match cmd {
        ShiftCmd::Set {
            name,
            start,
            end,
            days,
            from,
        } => {
            let from = match from {
                Some(d) => local_midnight(d, tz)?,
                None => Utc::now(),
            };
            let days = weekdays(days)?;
            match time_dim::set_shift(dwh, name, time(start)?, time(end)?, &days, from).await? {
                Ok(()) => println!("shift {name} set from {from}"),
                Err(e) => bail!("shift {name}: {e}"),
            }
        }
        ShiftCmd::List { all } => {
            for s in time_dim::shifts(&*dwh, *all).await? {
                println!(
                    "{:<12} {}-{} days {:?} from {}{}",
                    s.name,
                    s.start.format("%H:%M"),
                    s.end.format("%H:%M"),
                    s.weekdays,
                    s.valid_from.with_timezone(&tz).format("%Y-%m-%d %H:%M"),
                    s.valid_to
                        .map(|t| format!(" to {}", t.with_timezone(&tz).format("%Y-%m-%d %H:%M")))
                        .unwrap_or_default()
                );
            }
        }
        ShiftCmd::Remove { name } => {
            if !time_dim::remove_shift(&*dwh, name, Utc::now()).await? {
                bail!("no current shift {name}");
            }
            println!("shift {name} removed");
        }
    }
    Ok(())
}

fn time(s: &str) -> Result<NaiveTime> {
    NaiveTime::parse_from_str(s, "%H:%M").with_context(|| format!("time `{s}` (HH:MM)"))
}

fn local_midnight(d: &str, tz: Tz) -> Result<DateTime<Utc>> {
    let date = NaiveDate::parse_from_str(d, "%Y-%m-%d").with_context(|| format!("date `{d}`"))?;
    let local = tz
        .from_local_datetime(&date.and_time(NaiveTime::MIN))
        .earliest()
        .with_context(|| format!("no midnight on {d} in {tz}"))?;
    Ok(local.with_timezone(&Utc))
}

/// `1-5`, `1,3,5`, `6-7,1`.
pub fn weekdays(s: &str) -> Result<Vec<i16>> {
    let mut out = Vec::new();
    for part in s.split(',').map(str::trim).filter(|p| !p.is_empty()) {
        let (a, b) = part.split_once('-').unwrap_or((part, part));
        let (a, b): (i16, i16) = (a.trim().parse()?, b.trim().parse()?);
        if !(1..=7).contains(&a) || !(1..=7).contains(&b) || a > b {
            bail!("weekdays `{s}`: use 1 (Monday) to 7");
        }
        out.extend(a..=b);
    }
    out.sort_unstable();
    out.dedup();
    if out.is_empty() {
        bail!("no weekdays");
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    #[test]
    fn weekdays() {
        assert_eq!(super::weekdays("1-5").expect("w"), [1, 2, 3, 4, 5]);
        assert_eq!(super::weekdays("6-7,1").expect("w"), [1, 6, 7]);
        assert!(super::weekdays("0-3").is_err());
    }
}
