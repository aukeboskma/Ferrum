//! History queries.

use chrono::{DateTime, Utc};
use skipper_core::Quality;
use std::time::Duration;
use tokio_postgres::Client;

#[derive(Debug, Clone, PartialEq)]
pub struct HistoryPoint {
    pub ts: DateTime<Utc>,
    pub value_num: Option<f64>,
    pub value_text: Option<String>,
    pub quality: Quality,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Aggregate {
    pub bucket: DateTime<Utc>,
    pub avg: Option<f64>,
    pub min: Option<f64>,
    pub max: Option<f64>,
    /// Last value in the bucket.
    pub last: Option<f64>,
    /// Number of samples with good quality.
    pub good: i64,
    pub count: i64,
}

/// Raw samples of one tag in `[from, to)`, oldest first, at most `limit`.
pub async fn raw(
    client: &Client,
    tag: &str,
    from: DateTime<Utc>,
    to: DateTime<Utc>,
    limit: i64,
) -> Result<Vec<HistoryPoint>, tokio_postgres::Error> {
    let rows = client
        .query(
            "SELECT s.ts, s.value_num, s.value_text, s.quality
               FROM sample s JOIN tag t ON t.id = s.tag_id
              WHERE t.name = $1 AND s.ts >= $2 AND s.ts < $3
              ORDER BY s.ts
              LIMIT $4",
            &[&tag, &from, &to, &limit],
        )
        .await?;
    Ok(rows
        .iter()
        .map(|r| HistoryPoint {
            ts: r.get(0),
            value_num: r.get(1),
            value_text: r.get(2),
            quality: Quality::from_code(r.get(3)).unwrap_or(Quality::Uncertain),
        })
        .collect())
}

/// Aggregates per time bucket (for trends over long periods). Uses `date_bin`,
/// so it works with and without TimescaleDB. Only good samples count towards
/// avg/min/max/last.
pub async fn aggregate(
    client: &Client,
    tag: &str,
    from: DateTime<Utc>,
    to: DateTime<Utc>,
    bucket: Duration,
) -> Result<Vec<Aggregate>, tokio_postgres::Error> {
    let secs = bucket.as_secs_f64().max(0.001);
    let rows = client
        .query(
            "SELECT date_bin(make_interval(secs => $4), s.ts, $2) AS b,
                    avg(s.value_num) FILTER (WHERE s.quality = 0),
                    min(s.value_num) FILTER (WHERE s.quality = 0),
                    max(s.value_num) FILTER (WHERE s.quality = 0),
                    (array_agg(s.value_num ORDER BY s.ts DESC) FILTER (WHERE s.quality = 0))[1],
                    count(*) FILTER (WHERE s.quality = 0),
                    count(*)
               FROM sample s JOIN tag t ON t.id = s.tag_id
              WHERE t.name = $1 AND s.ts >= $2 AND s.ts < $3
              GROUP BY b ORDER BY b",
            &[&tag, &from, &to, &secs],
        )
        .await?;
    Ok(rows
        .iter()
        .map(|r| Aggregate {
            bucket: r.get(0),
            avg: r.get(1),
            min: r.get(2),
            max: r.get(3),
            last: r.get(4),
            good: r.get(5),
            count: r.get(6),
        })
        .collect())
}

/// A tag as the historian knows it (also tags that are no longer deployed).
#[derive(Debug, Clone, PartialEq)]
pub struct HistTag {
    pub name: String,
    pub data_type: Option<String>,
    pub unit: Option<String>,
    pub description: Option<String>,
}

/// All tags in the history database, by name.
pub async fn catalog(client: &Client) -> Result<Vec<HistTag>, tokio_postgres::Error> {
    let rows = client
        .query(
            "SELECT name, data_type, unit, description FROM tag ORDER BY name",
            &[],
        )
        .await?;
    Ok(rows
        .iter()
        .map(|r| HistTag {
            name: r.get(0),
            data_type: r.get(1),
            unit: r.get(2),
            description: r.get(3),
        })
        .collect())
}

/// The last sample strictly before `ts`. With deadband logging this is the value
/// that was in force at `ts`, so a trend starts with it instead of with a gap.
pub async fn last_before(
    client: &Client,
    tag: &str,
    ts: DateTime<Utc>,
) -> Result<Option<HistoryPoint>, tokio_postgres::Error> {
    let row = client
        .query_opt(
            "SELECT s.ts, s.value_num, s.value_text, s.quality
               FROM sample s JOIN tag t ON t.id = s.tag_id
              WHERE t.name = $1 AND s.ts < $2
              ORDER BY s.ts DESC
              LIMIT 1",
            &[&tag, &ts],
        )
        .await?;
    Ok(row.map(|r| HistoryPoint {
        ts: r.get(0),
        value_num: r.get(1),
        value_text: r.get(2),
        quality: Quality::from_code(r.get(3)).unwrap_or(Quality::Uncertain),
    }))
}

/// Number of samples of one tag in `[from, to)`.
pub async fn count(
    client: &Client,
    tag: &str,
    from: DateTime<Utc>,
    to: DateTime<Utc>,
) -> Result<i64, tokio_postgres::Error> {
    Ok(client
        .query_one(
            "SELECT count(*) FROM sample s JOIN tag t ON t.id = s.tag_id
              WHERE t.name = $1 AND s.ts >= $2 AND s.ts < $3",
            &[&tag, &from, &to],
        )
        .await?
        .get(0))
}

/// One time bucket of a trend reduced to what a screen column can show: the first
/// and last value (for the step-hold line into and out of the bucket) and the
/// extremes (for the vertical stroke), so peaks are never averaged away.
#[derive(Debug, Clone, PartialEq)]
pub struct Envelope {
    pub bucket: DateTime<Utc>,
    pub first: Option<f64>,
    pub last: Option<f64>,
    pub min: Option<f64>,
    pub max: Option<f64>,
    /// Timestamp of the last sample in the bucket.
    pub last_ts: DateTime<Utc>,
    /// Samples in the bucket that were not good.
    pub not_good: i64,
}

/// Min/max/first/last per bucket of `bucket` length, for numeric tags over long
/// periods. Only good samples count towards the values.
pub async fn envelope(
    client: &Client,
    tag: &str,
    from: DateTime<Utc>,
    to: DateTime<Utc>,
    bucket: Duration,
) -> Result<Vec<Envelope>, tokio_postgres::Error> {
    let secs = bucket.as_secs_f64().max(0.001);
    let rows = client
        .query(
            "SELECT date_bin(make_interval(secs => $4), s.ts, $2) AS b,
                    (array_agg(s.value_num ORDER BY s.ts) FILTER (WHERE s.quality = 0))[1],
                    (array_agg(s.value_num ORDER BY s.ts DESC) FILTER (WHERE s.quality = 0))[1],
                    min(s.value_num) FILTER (WHERE s.quality = 0),
                    max(s.value_num) FILTER (WHERE s.quality = 0),
                    max(s.ts),
                    count(*) FILTER (WHERE s.quality <> 0)
               FROM sample s JOIN tag t ON t.id = s.tag_id
              WHERE t.name = $1 AND s.ts >= $2 AND s.ts < $3
              GROUP BY b ORDER BY b",
            &[&tag, &from, &to, &secs],
        )
        .await?;
    Ok(rows
        .iter()
        .map(|r| Envelope {
            bucket: r.get(0),
            first: r.get(1),
            last: r.get(2),
            min: r.get(3),
            max: r.get(4),
            last_ts: r.get(5),
            not_good: r.get(6),
        })
        .collect())
}
