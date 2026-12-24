//! Fills: jobs that calculate a tag over the past, in `calc_fill`. They are made on any server
//! and done by the one that calculates, so that a take-over goes on where the other stopped.

use super::store::time;
use chrono::{DateTime, Utc};
use tokio_postgres::{Client, Error, GenericClient, Transaction};

pub const MIGRATION: &str = r#"
    CREATE TABLE calc_fill (
        id        bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
        tag_id    integer NOT NULL,
        formula   text NOT NULL,
        every_s   integer NOT NULL,
        asked     timestamptz NOT NULL,
        begun     timestamptz,
        at        timestamptz,
        state     text NOT NULL DEFAULT 'waiting'
                  CHECK (state IN ('waiting', 'running', 'done', 'stopped', 'failed')),
        stop      boolean NOT NULL DEFAULT false,
        problem   text,
        by_user   text NOT NULL,
        made      timestamptz NOT NULL DEFAULT now(),
        ended     timestamptz
    );
    CREATE UNIQUE INDEX calc_fill_open ON calc_fill (tag_id) WHERE state IN ('waiting', 'running');
    COMMENT ON TABLE calc_fill IS
        'Calculating a tag over the past: from when was asked, from when there was something to calculate, and up to when it is done';
"#;

/// Why a fill ended without all its results; also the texts `calc.problem.*` of the screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Problem {
    /// The formula is another one since a deploy, or the tag is not calculated any more.
    Changed,
    /// Nothing is stored of the tags in the formula.
    NoValues,
    /// More stored values than fit in memory.
    TooMany,
}

impl Problem {
    pub fn code(self) -> &'static str {
        match self {
            Self::Changed => "changed",
            Self::NoValues => "no_values",
            Self::TooMany => "too_many",
        }
    }
}

#[derive(Debug, Clone)]
pub struct Job {
    pub id: i64,
    pub tag_id: i32,
    pub formula: String,
    pub every_s: i32,
    pub asked: i64,
    /// After this moment the results are new.
    pub begun: Option<i64>,
    /// Up to here it is done.
    pub at: i64,
    pub stop: bool,
}

fn us(t: DateTime<Utc>) -> i64 {
    t.timestamp_micros()
}

/// The fill to work on: the oldest one that is not finished.
pub async fn next(c: &Client) -> Result<Option<Job>, Error> {
    let r = c
        .query_opt(
            "SELECT id, tag_id, formula, every_s, asked, begun, coalesce(at, begun, asked), stop
               FROM calc_fill WHERE state IN ('waiting', 'running') ORDER BY id LIMIT 1",
            &[],
        )
        .await?;
    Ok(r.map(|r| Job {
        id: r.get(0),
        tag_id: r.get(1),
        formula: r.get(2),
        every_s: r.get(3),
        asked: us(r.get(4)),
        begun: r.get::<_, Option<DateTime<Utc>>>(5).map(us),
        at: us(r.get(6)),
        stop: r.get(7),
    }))
}

pub async fn begin(c: &Client, id: i64, at: i64) -> Result<(), Error> {
    c.execute(
        "UPDATE calc_fill SET state = 'running', begun = $2, at = $2 WHERE id = $1",
        &[&id, &time(at)],
    )
    .await?;
    Ok(())
}

pub async fn moved(tx: &Transaction<'_>, id: i64, at: i64) -> Result<(), Error> {
    tx.execute(
        "UPDATE calc_fill SET at = $2 WHERE id = $1",
        &[&id, &time(at)],
    )
    .await?;
    Ok(())
}

pub async fn end(
    c: &impl GenericClient,
    id: i64,
    state: &str,
    problem: Option<Problem>,
) -> Result<(), Error> {
    c.execute(
        "UPDATE calc_fill SET state = $2, problem = $3, ended = now() WHERE id = $1",
        &[&id, &state, &problem.map(Problem::code)],
    )
    .await?;
    Ok(())
}

/// The first moment at which one of the tags has a stored value.
pub async fn first_value(c: &Client, ids: &[i32]) -> Result<Option<i64>, Error> {
    let r = c
        .query_one(
            "SELECT min(f.ts) FROM unnest($1::integer[]) AS i(id)
              CROSS JOIN LATERAL (SELECT ts FROM sample WHERE tag_id = i.id ORDER BY ts LIMIT 1) f",
            &[&ids],
        )
        .await?;
    Ok(r.get::<_, Option<DateTime<Utc>>>(0).map(us))
}

/// The last value of a calculated tag that no formula gave: from the time that it was read
/// from a PLC. Those are never replaced.
pub async fn last_measured(c: &Client, id: i32) -> Result<Option<i64>, Error> {
    let r = c
        .query_one(
            // Between the periods of the formulas; the first one begins at the beginning.
            "WITH f AS (
                SELECT since, lag(coalesce(ended, 'infinity'), 1, '-infinity') OVER (ORDER BY since) AS before
                  FROM calc_formula WHERE tag_id = $1)
             SELECT max(s.ts) FROM f CROSS JOIN LATERAL (
                SELECT ts FROM sample WHERE tag_id = $1 AND ts > f.before AND ts <= f.since
                 ORDER BY ts DESC LIMIT 1) s",
            &[&id],
        )
        .await?;
    Ok(r.get::<_, Option<DateTime<Utc>>>(0).map(us))
}

/// Note that the present formula gave all results after `from`.
pub async fn formula_since(tx: &Transaction<'_>, id: i32, from: i64) -> Result<(), Error> {
    let from = time(from);
    tx.execute(
        "DELETE FROM calc_formula WHERE tag_id = $1 AND ended IS NOT NULL AND since >= $2",
        &[&id, &from],
    )
    .await?;
    tx.execute(
        "UPDATE calc_formula SET ended = $2 WHERE tag_id = $1 AND ended > $2",
        &[&id, &from],
    )
    .await?;
    tx.execute(
        "UPDATE calc_formula SET since = $2 WHERE tag_id = $1 AND ended IS NULL AND since > $2",
        &[&id, &from],
    )
    .await?;
    Ok(())
}

/// Note that the formula of a stopped fill gave the results after `from` up to and including
/// `to`, and leave the periods around it as they are.
pub async fn formula_between(
    tx: &Transaction<'_>,
    job: &Job,
    from: i64,
    to: i64,
) -> Result<(), Error> {
    let (from, to) = (time(from), time(to));
    // What an older formula gave after the filled part.
    tx.execute(
        "INSERT INTO calc_formula (tag_id, since, ended, formula, every_s)
         SELECT tag_id, $2, ended, formula, every_s FROM calc_formula
          WHERE tag_id = $1 AND since < $2 AND ended > $2
         ON CONFLICT DO NOTHING",
        &[&job.tag_id, &to],
    )
    .await?;
    tx.execute(
        "DELETE FROM calc_formula WHERE tag_id = $1 AND ended IS NOT NULL AND since >= $2 AND since < $3",
        &[&job.tag_id, &from, &to],
    )
    .await?;
    tx.execute(
        "UPDATE calc_formula SET ended = $2 WHERE tag_id = $1 AND since < $2 AND ended > $2",
        &[&job.tag_id, &from],
    )
    .await?;
    tx.execute(
        "INSERT INTO calc_formula (tag_id, since, ended, formula, every_s) VALUES ($1, $2, $3, $4, $5)
         ON CONFLICT DO NOTHING",
        &[&job.tag_id, &from, &to, &job.formula, &job.every_s],
    )
    .await?;
    Ok(())
}
