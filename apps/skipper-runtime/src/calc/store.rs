//! The history database as the calculations see it. Times are microseconds since 1970.

use chrono::{DateTime, Utc};
use skipper_analytics::Series;
use std::collections::{BTreeMap, HashMap};
use tokio_postgres::{Client, Error, GenericClient, Transaction};

const MIGRATIONS: &[(i32, &str)] = &[
    (1, PROGRESS),
    (2, super::jobs::MIGRATION),
    (3, super::events::MIGRATION),
];

const PROGRESS: &str = r#"
    CREATE TABLE calc_progress (
        one         boolean PRIMARY KEY DEFAULT true CHECK (one),
        until       timestamptz NOT NULL,
        backfill_id bigint NOT NULL
    );
    COMMENT ON TABLE calc_progress IS
        'Up to when all calculated tags have their results, and up to which row of backfill_range late values are worked in';
    CREATE TABLE calc_formula (
        tag_id  integer NOT NULL,
        since   timestamptz NOT NULL,
        ended   timestamptz,
        formula text NOT NULL,
        every_s integer NOT NULL,
        PRIMARY KEY (tag_id, since)
    );
    COMMENT ON TABLE calc_formula IS
        'Which formula gave the stored values of a calculated tag, after `since` and up to and including `ended`';
    ALTER TABLE backfill_range ADD COLUMN IF NOT EXISTS source text;
    COMMENT ON COLUMN backfill_range.source IS
        'calc: written by the calculated tags, which need not read it again; otherwise empty';
    "#;

/// More stored values of one tag than this are not kept in memory.
pub const MAX_VALUES: usize = 2_000_000;
/// Rows of `backfill_range` younger than this may still have older ones that are not
/// committed yet.
const SETTLE_S: f64 = 5.0;

pub async fn migrate(c: &mut Client) -> Result<(), Error> {
    // The tables of the historian must be there, also on a server without a PLC.
    skipper_historian::schema::migrate(c).await?;
    crate::trendlib::migrate(c, "calc", 7_202_690, MIGRATIONS).await
}

pub fn time(us: i64) -> DateTime<Utc> {
    DateTime::from_timestamp_micros(us).unwrap_or_default()
}

pub async fn now(c: &Client) -> Result<i64, Error> {
    let r = c.query_one("SELECT clock_timestamp()", &[]).await?;
    Ok(r.get::<_, DateTime<Utc>>(0).timestamp_micros())
}

pub async fn ids(c: &impl GenericClient, names: &[&str]) -> Result<HashMap<String, i32>, Error> {
    let rows = c
        .query("SELECT name, id FROM tag WHERE name = ANY($1)", &[&names])
        .await?;
    Ok(rows.iter().map(|r| (r.get(0), r.get(1))).collect())
}

/// A stored value: `value` is `None` when it was bad.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Row {
    pub ts: i64,
    pub value: Option<f64>,
    pub quality: i16,
}

fn row(r: &tokio_postgres::Row, at: usize) -> Row {
    let quality: i16 = r.get(at + 2);
    Row {
        ts: r.get::<_, DateTime<Utc>>(at).timestamp_micros(),
        // 0 good, 1 uncertain.
        value: r
            .get::<_, Option<f64>>(at + 1)
            .filter(|_| (0..=1).contains(&quality)),
        quality,
    }
}

/// The values of several tags after each one's own moment up to and including `to`. With
/// `before` also the last one up to that moment.
pub async fn read(
    c: &impl GenericClient,
    from: &[(i32, i64)],
    to: i64,
    before: bool,
) -> Result<BTreeMap<i32, Vec<Row>>, Error> {
    let mut out: BTreeMap<i32, Vec<Row>> = BTreeMap::new();
    if from.is_empty() {
        return Ok(out);
    }
    let (ids, lo): (Vec<i32>, Vec<DateTime<Utc>>) = from.iter().map(|f| (f.0, time(f.1))).unzip();
    let limit = MAX_VALUES as i64 + 1;
    let rows = c
        .query(
            "SELECT i.id, s.ts, s.value_num, s.quality
               FROM unnest($1::integer[], $2::timestamptz[]) AS i(id, lo)
              CROSS JOIN LATERAL (
                (SELECT ts, value_num, quality FROM sample
                  WHERE $5 AND tag_id = i.id AND ts <= i.lo ORDER BY ts DESC LIMIT 1)
                UNION ALL
                (SELECT ts, value_num, quality FROM sample
                  WHERE tag_id = i.id AND ts > i.lo AND ts <= $3 ORDER BY ts LIMIT $4)
              ) s
              ORDER BY i.id, s.ts",
            &[&ids, &lo, &time(to), &limit, &before],
        )
        .await?;
    for r in &rows {
        out.entry(r.get(0)).or_default().push(row(r, 1));
    }
    Ok(out)
}

/// The last stored value of every tag up to and including its own moment.
pub async fn last(c: &impl GenericClient, at: &[(i32, i64)]) -> Result<HashMap<i32, Row>, Error> {
    let (ids, lo): (Vec<i32>, Vec<DateTime<Utc>>) = at.iter().map(|f| (f.0, time(f.1))).unzip();
    let rows = c
        .query(
            "SELECT i.id, s.ts, s.value_num, s.quality
               FROM unnest($1::integer[], $2::timestamptz[]) AS i(id, lo)
              CROSS JOIN LATERAL (
                SELECT ts, value_num, quality FROM sample
                 WHERE tag_id = i.id AND ts <= i.lo ORDER BY ts DESC LIMIT 1) s",
            &[&ids, &lo],
        )
        .await?;
    Ok(rows.iter().map(|r| (r.get(0), row(r, 1))).collect())
}

/// For every tag with values in the range: when its first value after the range is.
pub async fn touched(
    c: &Client,
    ids: &[i32],
    from: i64,
    to: i64,
) -> Result<HashMap<i32, Option<i64>>, Error> {
    let rows = c
        .query(
            "SELECT i.id, (SELECT ts FROM sample WHERE tag_id = i.id AND ts > $3 ORDER BY ts LIMIT 1)
               FROM unnest($1::integer[]) AS i(id)
              WHERE EXISTS (SELECT 1 FROM sample WHERE tag_id = i.id AND ts >= $2 AND ts <= $3)",
            &[&ids, &time(from), &time(to)],
        )
        .await?;
    Ok(rows
        .iter()
        .map(|r| {
            let next: Option<DateTime<Utc>> = r.get(1);
            (r.get(0), next.map(|t| t.timestamp_micros()))
        })
        .collect())
}

/// Moments at which the servers stopped collecting process data, see [`crate::collecting`].
pub async fn silences(c: &Client, from: i64, to: i64) -> Vec<i64> {
    crate::collecting::gaps(c, time(from), time(to))
        .await
        .into_iter()
        .map(|g| g.0.timestamp_micros())
        .filter(|t| *t > from && *t <= to)
        .collect()
}

/// Put values and silences in a series, in order of time.
pub fn fill(s: &mut Series, rows: &[Row], silences: &[i64]) {
    let mut quiet = silences.iter().copied().peekable();
    for r in rows {
        while let Some(t) = quiet.next_if(|t| *t < r.ts) {
            if s.last_ts().is_some_and(|l| l < t) {
                s.push(t, None);
            }
        }
        s.push(r.ts, r.value);
    }
    for t in quiet {
        if s.last_ts().is_some_and(|l| l < t) {
            s.push(t, None);
        }
    }
}

/// Where the calculations are.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Progress {
    pub until: i64,
    pub backfill_id: i64,
}

/// Read the progress, or begin at `now`.
pub async fn progress(c: &Client, now: i64) -> Result<Progress, Error> {
    let r = c
        .query_one(
            "WITH new AS (
                INSERT INTO calc_progress (until, backfill_id)
                SELECT $1, coalesce((SELECT max(id) FROM backfill_range), 0)
                ON CONFLICT (one) DO NOTHING RETURNING until, backfill_id)
             SELECT until, backfill_id FROM new
             UNION ALL SELECT until, backfill_id FROM calc_progress LIMIT 1",
            &[&time(now)],
        )
        .await?;
    Ok(Progress {
        until: r.get::<_, DateTime<Utc>>(0).timestamp_micros(),
        backfill_id: r.get(1),
    })
}

/// Move on, unless another server did so in the meantime. Holds the row until the end of the
/// transaction, so two servers cannot write results at the same time.
pub async fn advance(tx: &Transaction<'_>, from: Progress, to: Progress) -> Result<bool, Error> {
    let n = tx
        .execute(
            "UPDATE calc_progress SET until = $3, backfill_id = $4 WHERE until = $1 AND backfill_id = $2",
            &[
                &time(from.until),
                &from.backfill_id,
                &time(to.until),
                &to.backfill_id,
            ],
        )
        .await?;
    Ok(n == 1)
}

/// Tag names with formula and interval, all calculated tags of this moment. Returns the id of
/// each and since when its present formula counts.
pub async fn register(
    c: &mut Client,
    tags: &[(&str, &str, i32)],
    at: i64,
) -> Result<HashMap<String, (i32, i64)>, Error> {
    let names: Vec<&str> = tags.iter().map(|t| t.0).collect();
    let tx = c.transaction().await?;
    // One server at a time.
    tx.execute("SELECT 1 FROM calc_progress FOR UPDATE", &[])
        .await?;
    tx.execute(
        "INSERT INTO tag (name) SELECT unnest($1::text[]) ON CONFLICT (name) DO NOTHING",
        &[&names],
    )
    .await?;
    let ids = ids(&tx, &names).await?;
    let list: Vec<(i32, &str, i32)> = tags
        .iter()
        .filter_map(|t| Some((*ids.get(t.0)?, t.1, t.2)))
        .collect();
    let (id, formula, every): (Vec<i32>, Vec<&str>, Vec<i32>) = (
        list.iter().map(|l| l.0).collect(),
        list.iter().map(|l| l.1).collect(),
        list.iter().map(|l| l.2).collect(),
    );
    tx.execute(
        "UPDATE calc_formula f SET ended = greatest($4, since)
          WHERE ended IS NULL AND NOT EXISTS (
            SELECT 1 FROM unnest($1::integer[], $2::text[], $3::integer[]) AS n(id, formula, every_s)
             WHERE n.id = f.tag_id AND n.formula = f.formula AND n.every_s = f.every_s)",
        &[&id, &formula, &every, &time(at)],
    )
    .await?;
    tx.execute(
        "INSERT INTO calc_formula (tag_id, since, formula, every_s)
         SELECT n.id, $4, n.formula, n.every_s
           FROM unnest($1::integer[], $2::text[], $3::integer[]) AS n(id, formula, every_s)
          WHERE NOT EXISTS (SELECT 1 FROM calc_formula f WHERE f.tag_id = n.id AND f.ended IS NULL)
         ON CONFLICT (tag_id, since) DO UPDATE
            SET ended = NULL, formula = EXCLUDED.formula, every_s = EXCLUDED.every_s",
        &[&id, &formula, &every, &time(at)],
    )
    .await?;
    let since: HashMap<i32, i64> = tx
        .query(
            "SELECT tag_id, since FROM calc_formula WHERE ended IS NULL",
            &[],
        )
        .await?
        .iter()
        .map(|r| (r.get(0), r.get::<_, DateTime<Utc>>(1).timestamp_micros()))
        .collect();
    tx.commit().await?;
    Ok(ids
        .into_iter()
        .filter_map(|(n, id)| Some((n, (id, *since.get(&id)?))))
        .collect())
}

pub async fn write(tx: &Transaction<'_>, rows: &[(i32, Row)]) -> Result<(), Error> {
    if rows.is_empty() {
        return Ok(());
    }
    let id: Vec<i32> = rows.iter().map(|r| r.0).collect();
    let ts: Vec<DateTime<Utc>> = rows.iter().map(|r| time(r.1.ts)).collect();
    let v: Vec<Option<f64>> = rows.iter().map(|r| r.1.value).collect();
    let q: Vec<i16> = rows.iter().map(|r| r.1.quality).collect();
    tx.execute(
        "INSERT INTO sample (tag_id, ts, value_num, quality)
         SELECT * FROM unnest($1::integer[], $2::timestamptz[], $3::double precision[], $4::smallint[])",
        &[&id, &ts, &v, &q],
    )
    .await?;
    Ok(())
}

/// Take away the values of a calculated tag after `from` up to and including `to`.
pub async fn clear(tx: &Transaction<'_>, id: i32, from: i64, to: i64) -> Result<(), Error> {
    tx.execute(
        "DELETE FROM sample WHERE tag_id = $1 AND ts > $2 AND ts <= $3",
        &[&id, &time(from), &time(to)],
    )
    .await?;
    Ok(())
}

/// Tell the data warehouse that there are other values than it has read.
pub async fn note_late(tx: &Transaction<'_>, from: i64, to: i64, n: i64) -> Result<(), Error> {
    tx.execute(
        "INSERT INTO backfill_range (ts_from, ts_to, samples, source) VALUES ($1, $2, $3, 'calc')",
        &[&time(from), &time(to), &n],
    )
    .await?;
    Ok(())
}

/// Ranges with late process values after row `id`, and the last row looked at.
pub async fn late_ranges(c: &Client, id: i64) -> Result<(Vec<(i64, i64)>, i64), Error> {
    let rows = c
        .query(
            "SELECT id, ts_from, ts_to, source IS NOT DISTINCT FROM 'calc',
                    written_at < now() - make_interval(secs => $2)
               FROM backfill_range WHERE id > $1 ORDER BY id LIMIT 10000",
            &[&id, &SETTLE_S],
        )
        .await?;
    let mut last = id;
    let mut ranges = Vec::new();
    let us = |r: &tokio_postgres::Row, i| r.get::<_, DateTime<Utc>>(i).timestamp_micros();
    for r in rows.iter().take_while(|r| r.get::<_, bool>(4)) {
        last = r.get(0);
        if !r.get::<_, bool>(3) {
            ranges.push((us(r, 1), us(r, 2)));
        }
    }
    Ok((ranges, last))
}

/// The values that held at each of the moments, for formulas that look at nothing else. Costs
/// the same for a day as for a year.
pub async fn sampled(c: &Client, id: i32, at: &[i64]) -> Result<Vec<Row>, Error> {
    let at: Vec<DateTime<Utc>> = at.iter().map(|t| time(*t)).collect();
    let rows = c
        .query(
            "SELECT DISTINCT s.ts, s.value_num, s.quality
               FROM unnest($2::timestamptz[]) AS m(t)
              CROSS JOIN LATERAL (
                SELECT ts, value_num, quality FROM sample
                 WHERE tag_id = $1 AND ts <= m.t ORDER BY ts DESC LIMIT 1) s
              ORDER BY s.ts",
            &[&id, &at],
        )
        .await?;
    Ok(rows.iter().map(|r| row(r, 0)).collect())
}
