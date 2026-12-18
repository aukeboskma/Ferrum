//! History queries.

use chrono::{DateTime, Utc};
use ferrum_core::Quality;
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
