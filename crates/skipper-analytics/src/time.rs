//! Periods and the moments at which values are calculated.

use chrono::{DateTime, Datelike, Days, NaiveDate, TimeZone, Utc};
use chrono_tz::Tz;

pub const SECOND: i64 = 1_000_000;
pub const HOUR: i64 = 3600 * SECOND;
pub const DAY: i64 = 24 * HOUR;
/// The longest period in a formula.
pub const MAX_SPAN: i64 = 31 * DAY;

/// The second argument of `avg(tag, 1h)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Span {
    /// The last so many microseconds.
    Last(i64),
    /// Since the start of the current one, by the clock of the plant.
    Current(Period),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Period {
    Hour,
    Day,
    Week,
    Month,
}

impl Period {
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s.to_ascii_lowercase().as_str() {
            "hour" | "uur" => Self::Hour,
            "day" | "dag" => Self::Day,
            "week" => Self::Week,
            "month" | "maand" => Self::Month,
            _ => return None,
        })
    }
}

impl Span {
    /// Where the period that ends at `t` begins.
    pub fn start(self, t: i64, tz: Tz) -> i64 {
        match self {
            Span::Last(d) => t - d,
            Span::Current(p) => period_start(p, t, tz),
        }
    }

    /// The period never starts longer ago than this.
    pub fn longest(self) -> i64 {
        match self {
            Span::Last(d) => d,
            // With the hour that goes back in autumn.
            Span::Current(Period::Hour) => HOUR,
            Span::Current(Period::Day) => DAY + HOUR,
            Span::Current(Period::Week) => 7 * DAY + HOUR,
            Span::Current(Period::Month) => 31 * DAY + HOUR,
        }
    }
}

fn period_start(p: Period, t: i64, tz: Tz) -> i64 {
    if p == Period::Hour {
        return t - t.rem_euclid(HOUR);
    }
    let Some(local) = DateTime::<Utc>::from_timestamp_micros(t).map(|d| d.with_timezone(&tz))
    else {
        return t;
    };
    let day = local.date_naive();
    let first = match p {
        Period::Hour | Period::Day => day,
        Period::Week => day - Days::new(u64::from(day.weekday().num_days_from_monday())),
        Period::Month => day.with_day(1).unwrap_or(day),
    };
    midnight(first, tz).unwrap_or(t)
}

/// The first moment of a day.
fn midnight(day: NaiveDate, tz: Tz) -> Option<i64> {
    (0..3).find_map(|h| {
        // In some zones the clock goes forward at midnight.
        tz.from_local_datetime(&day.and_hms_opt(h, 0, 0)?)
            .earliest()
            .map(|d| d.timestamp_micros())
    })
}

/// The moments after `after`, up to and including `to`, that are a whole number of `step`s.
pub fn grid(after: i64, to: i64, step: i64) -> impl Iterator<Item = i64> {
    let step = step.max(1);
    let first = after.div_euclid(step) + 1;
    let last = to.div_euclid(step);
    (first..=last).map(move |k| k * step)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono_tz::Europe::Amsterdam;

    fn at(s: &str) -> i64 {
        s.parse::<DateTime<Utc>>()
            .unwrap_or_else(|e| panic!("{e}"))
            .timestamp_micros()
    }

    #[test]
    fn periods_start_by_the_local_clock() {
        let t = at("2026-07-15T21:30:00Z"); // Wednesday 23:30 in summer
        let start = |p| Span::Current(p).start(t, Amsterdam);
        assert_eq!(start(Period::Hour), at("2026-07-15T21:00:00Z"));
        assert_eq!(start(Period::Day), at("2026-07-14T22:00:00Z"));
        assert_eq!(start(Period::Week), at("2026-07-12T22:00:00Z"));
        assert_eq!(start(Period::Month), at("2026-06-30T22:00:00Z"));
        // The day on which the clock goes back has 25 hours.
        let t = at("2026-10-25T22:59:00Z");
        let s = Span::Current(Period::Day);
        assert_eq!(s.start(t, Amsterdam), at("2026-10-24T22:00:00Z"));
        assert!(t - s.start(t, Amsterdam) <= s.longest());
    }

    #[test]
    fn the_grid_does_not_depend_on_where_it_starts() {
        assert_eq!(grid(10, 40, 10).collect::<Vec<_>>(), [20, 30, 40]);
        assert_eq!(grid(11, 39, 10).collect::<Vec<_>>(), [20, 30]);
        assert_eq!(grid(40, 40, 10).count(), 0);
    }
}
