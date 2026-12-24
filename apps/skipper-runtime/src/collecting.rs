//! Records when this runtime is collecting process data, so a trend can show the periods
//! in which no Skipper server was collecting as a gap instead of a flat line.
//!
//! Samples alone cannot tell: with deadband logging an unchanged value is not stored
//! again (a valve bit can stay the same for days), so a long silence is normal. While its
//! drivers run, the active node keeps one row in `collect_span` (historian database)
//! whose `last_seen` it moves forward every [`BEAT`]. A crash or power loss leaves the row
//! at the last beat; the next start opens a new row. Times not covered by any row (of any
//! node) after the first row ever are gaps.

use std::time::Duration;

use chrono::{DateTime, Utc};
use skipper_s7::DriverStatus;
use tokio::sync::watch;
use tokio_postgres::Client;
use tracing::warn;

/// How often `last_seen` moves forward.
pub const BEAT: Duration = Duration::from_secs(15);
/// A span counts as running this long after its last beat (a missed beat or two).
const GRACE_MS: i64 = 3 * BEAT.as_millis() as i64;
/// Shorter gaps are not shown (a failover between two nodes).
const MIN_GAP_MS: i64 = 60_000;

const MIGRATIONS: &[(i32, &str)] = &[(
    1,
    r#"
    CREATE TABLE collect_span (
        id        text PRIMARY KEY,
        source    text NOT NULL,
        started   timestamptz NOT NULL,
        last_seen timestamptz NOT NULL
    );
    CREATE INDEX collect_span_seen ON collect_span (last_seen);
    COMMENT ON TABLE collect_span IS
        'Periods in which a runtime collected process data (drivers running); a trend shows the time outside every period as a gap';
    "#,
)];

async fn migrate(c: &mut Client) -> Result<(), tokio_postgres::Error> {
    crate::trendlib::migrate(c, "collect_span", 7_202_677, MIGRATIONS).await
}

/// Keep a span for the drivers whose status receivers are given; it ends when all of
/// those drivers have stopped. A database that is down only delays the beats: the span
/// is one row from start to the last beat, so it still covers the outage afterwards.
pub fn spawn(conn: String, source: String, drivers: Vec<watch::Receiver<DriverStatus>>) {
    if drivers.is_empty() {
        return;
    }
    tokio::spawn(async move {
        let started = Utc::now();
        let id = format!("{source}@{}", started.timestamp_micros());
        let mut client: Option<Client> = None;
        let mut tick = tokio::time::interval(BEAT);
        loop {
            tick.tick().await;
            let stopped = drivers.iter().all(|d| d.has_changed().is_err());
            if client.is_none() {
                client = connect(&conn).await;
            }
            if let Some(c) = &client {
                let res = c
                    .execute(
                        "INSERT INTO collect_span (id, source, started, last_seen) VALUES ($1, $2, $3, $4)
                         ON CONFLICT (id) DO UPDATE SET last_seen = EXCLUDED.last_seen",
                        &[&id, &source, &started, &Utc::now()],
                    )
                    .await;
                if let Err(e) = res {
                    warn!(error = %e, "could not record that process data is being collected");
                    client = None;
                }
            }
            if stopped {
                break;
            }
        }
    });
}

async fn connect(conn: &str) -> Option<Client> {
    let mut c = skipper_historian::connect(conn).await.ok()?;
    match migrate(&mut c).await {
        Ok(()) => Some(c),
        Err(e) => {
            warn!(error = %e, "collect_span migration failed");
            None
        }
    }
}

/// Periods between `from` and `to` in which no runtime was collecting. Empty when nothing
/// was ever recorded (an older historian), or when the table cannot be read.
pub async fn gaps(
    client: &Client,
    from: DateTime<Utc>,
    to: DateTime<Utc>,
) -> Vec<(DateTime<Utc>, DateTime<Utc>)> {
    let first = match client
        .query_one("SELECT min(started) FROM collect_span", &[])
        .await
    {
        Ok(r) => r.get::<_, Option<DateTime<Utc>>>(0),
        Err(_) => return Vec::new(), // no table yet
    };
    let Some(first) = first else {
        return Vec::new();
    };
    let lo = from - chrono::Duration::milliseconds(GRACE_MS);
    let rows = match client
        .query(
            "SELECT started, last_seen FROM collect_span
             WHERE last_seen >= $1 AND started <= $2 ORDER BY started",
            &[&lo, &to],
        )
        .await
    {
        Ok(r) => r,
        Err(e) => {
            warn!(error = %e, "reading collect_span");
            return Vec::new();
        }
    };
    let spans: Vec<(i64, i64)> = rows
        .iter()
        .map(|r| {
            let a: DateTime<Utc> = r.get(0);
            let b: DateTime<Utc> = r.get(1);
            (a.timestamp_millis(), b.timestamp_millis())
        })
        .collect();
    let ms = |t: DateTime<Utc>| t.timestamp_millis();
    let now = ms(Utc::now());
    find(&spans, ms(first), ms(from), ms(to).min(now))
        .into_iter()
        .filter_map(|(a, b)| {
            Some((
                DateTime::from_timestamp_millis(a)?,
                DateTime::from_timestamp_millis(b)?,
            ))
        })
        .collect()
}

/// Gaps (ms) in `from..to` not covered by any span (sorted by start), counted only after
/// `first`, the start of the first span ever.
fn find(spans: &[(i64, i64)], first: i64, from: i64, to: i64) -> Vec<(i64, i64)> {
    let mut out = Vec::new();
    let mut cursor = from.max(first);
    for &(start, seen) in spans {
        if start - cursor >= MIN_GAP_MS && start <= to {
            out.push((cursor, start));
        }
        cursor = cursor.max(seen + GRACE_MS);
    }
    if to - cursor >= MIN_GAP_MS {
        out.push((cursor, to));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIN: i64 = 60_000;

    #[test]
    fn outage_between_two_runs_is_a_gap() {
        // Ran 0-10 min, everything off until 30 min, ran again until 60.
        let spans = [(0, 10 * MIN), (30 * MIN, 60 * MIN)];
        assert_eq!(
            find(&spans, 0, 0, 60 * MIN),
            vec![(10 * MIN + GRACE_MS, 30 * MIN)]
        );
    }

    #[test]
    fn failover_and_overlap_are_no_gap() {
        // Node A until 20 min, node B from 20.5 min; a third span inside the second.
        let spans = [
            (0, 20 * MIN),
            (20 * MIN + 30_000, 60 * MIN),
            (25 * MIN, 26 * MIN),
        ];
        assert!(find(&spans, 0, 0, 60 * MIN).is_empty());
    }

    #[test]
    fn nothing_before_the_first_span_and_running_now() {
        // History from before collect_span existed is no gap; the open span reaches `to`.
        let spans = [(100 * MIN, 200 * MIN - BEAT.as_millis() as i64)];
        assert!(find(&spans, 100 * MIN, 0, 200 * MIN).is_empty());
    }

    #[test]
    fn stopped_until_now_is_a_gap_to_the_end() {
        let spans = [(0, 10 * MIN)];
        assert_eq!(
            find(&spans, 0, 5 * MIN, 30 * MIN),
            vec![(10 * MIN + GRACE_MS, 30 * MIN)]
        );
    }
}
