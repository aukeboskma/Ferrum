//! Calculating a tag over the past, from a chosen moment up to the present.
//!
//! It is a repair of everything after that moment, without looking at which formula gave the
//! results that are there. Calculated tags that use this one follow for the time that they
//! have results of their own. Values that were measured, from before the tag had a formula,
//! are never replaced: the fill begins after them.

use super::super::events;
use super::super::jobs::{self, Job, Problem};
use super::{Engine, Repair, Repaired, State};
use crate::calc::store::{self, Row};
use skipper_analytics::time::{grid, HOUR, SECOND};
use tokio_postgres::{Client, Error, Transaction};
use tracing::info;

/// Calculated and written in one go. The present waits for it, so not too much.
const CHUNK: i64 = 6 * HOUR;

pub(super) struct Fill {
    job: Job,
    /// Which tag.
    tag: usize,
    begun: i64,
    /// Since when each formula counts, as if this one was used from the beginning.
    ids: Vec<(i32, i64)>,
    repair: Repair,
}

impl Engine {
    /// Do a piece of the oldest fill.
    pub(super) async fn fill(&self, c: &mut Client, st: &mut State) -> Result<Repaired, Error> {
        let Some(job) = jobs::next(c).await? else {
            st.fill = None;
            return Ok(Repaired::Nothing);
        };
        if job.stop {
            return self.stop_fill(c, st, &job).await;
        }
        let mut f = match st.fill.take().filter(|f| f.job.id == job.id) {
            Some(f) => f,
            None => match self.plan_fill(c, st, job).await? {
                Ok(f) => f,
                Err((job, problem)) => {
                    info!(
                        tag_id = job.tag_id,
                        problem = problem.code(),
                        "the past is not calculated"
                    );
                    if job.begun.is_some() {
                        return self.break_off(c, st, &job, "failed", Some(problem)).await;
                    }
                    jobs::end(c, job.id, "failed", Some(problem)).await?;
                    return Ok(Repaired::More);
                }
            },
        };
        // Up to the present, which moves on in the meantime.
        let until = st.progress.until;
        f.repair.end = until;
        for r in f.repair.tags.iter_mut().flatten() {
            r.1 = until;
        }
        let to = until.min(f.repair.at + CHUNK);
        let id = Some(f.job.id);
        if !self
            .redo(c, &f.ids, &st.input_ids, st.progress, &mut f.repair, to, id)
            .await?
        {
            return Ok(Repaired::Finished);
        }
        if f.repair.too_many {
            f.job.at = f.repair.at;
            f.job.begun = Some(f.begun);
            let problem = Some(Problem::TooMany);
            return self.break_off(c, st, &f.job, "failed", problem).await;
        }
        if to < until {
            st.fill = Some(f);
            return Ok(Repaired::More);
        }
        let tx = c.transaction().await?;
        if store::advance(&tx, st.progress, st.progress).await? {
            jobs::formula_since(&tx, f.job.tag_id, f.begun).await?;
            self.sync_events(&tx, st, f.job.tag_id, f.begun).await?;
            jobs::end(&tx, f.job.id, "done", None).await?;
            tx.commit().await?;
            info!(tag = %self.tags[f.tag].name, from = %store::time(f.begun), "calculated over the past");
        }
        // Reads the results again, and since when they count.
        Ok(Repaired::Finished)
    }

    async fn plan_fill(
        &self,
        c: &Client,
        st: &State,
        job: Job,
    ) -> Result<Result<Fill, (Job, Problem)>, Error> {
        let same = |i: &usize| {
            let t = &self.tags[*i];
            t.formula.source() == job.formula && t.every == i64::from(job.every_s) * SECOND
        };
        let found = st.ids.iter().position(|i| i.0 == job.tag_id).filter(same);
        let Some(tag) = found else {
            return Ok(Err((job, Problem::Changed)));
        };
        if self.tags[tag].refused {
            return Ok(Err((job, Problem::TooMany)));
        }
        let until = st.progress.until;
        let begun = match job.begun {
            Some(b) => b,
            None => {
                let inputs: Vec<i32> = self.tags[tag]
                    .formula
                    .tags()
                    .iter()
                    .filter_map(|n| st.input_ids.get(n).copied())
                    .collect();
                let first = jobs::first_value(c, &inputs).await?;
                let Some(first) = first.filter(|f| *f < until) else {
                    return Ok(Err((job, Problem::NoValues)));
                };
                let measured = jobs::last_measured(c, job.tag_id).await?;
                let b = job.asked.max(first - 1).max(measured.unwrap_or(i64::MIN));
                let b = b.min(until);
                jobs::begin(c, job.id, b).await?;
                b
            }
        };
        let at = if job.begun.is_some() { job.at } else { begun };
        let mut ids = st.ids.clone();
        ids[tag].1 = begun;
        // This tag, and those that use it.
        let tags = self
            .users(tag)
            .into_iter()
            .enumerate()
            .map(|(i, used)| {
                let from = if i == tag { at } else { at.max(ids[i].1) };
                (used && (i == tag || !self.tags[i].refused)).then_some((from, until))
            })
            .collect::<Vec<_>>();
        info!(tag = %self.tags[tag].name, from = %store::time(at), "calculating the past");
        Ok(Ok(Fill {
            tag,
            begun,
            ids,
            repair: Repair {
                at,
                end: until,
                changed: vec![false; tags.len()],
                too_many: false,
                filters: Vec::new(),
                tags,
                inputs: None,
            },
            job,
        }))
    }

    /// Which calculated tags use this one, itself included, directly or by way of another.
    fn users(&self, tag: usize) -> Vec<bool> {
        let mut uses = vec![false; self.tags.len()];
        for (i, t) in self.tags.iter().enumerate() {
            uses[i] = i == tag
                || self.tags[..i]
                    .iter()
                    .zip(&uses)
                    .any(|(o, u)| *u && t.formula.tags().iter().any(|n| *n == *o.name));
        }
        uses
    }

    /// The events of a tag after `begun`, and of the tags that use it.
    async fn sync_events(
        &self,
        tx: &Transaction<'_>,
        st: &State,
        tag_id: i32,
        begun: i64,
    ) -> Result<(), Error> {
        let Some(tag) = st.ids.iter().position(|i| i.0 == tag_id) else {
            return Ok(());
        };
        for (i, used) in self.users(tag).into_iter().enumerate() {
            if let (true, Some(def)) = (used, &self.tags[i].event) {
                let (id, since) = st.ids[i];
                let from = if i == tag { begun } else { begun.max(since) };
                events::sync(tx, id, def, from + 1).await?;
            }
        }
        Ok(())
    }

    async fn stop_fill(
        &self,
        c: &mut Client,
        st: &mut State,
        job: &Job,
    ) -> Result<Repaired, Error> {
        if job.begun.is_none() {
            jobs::end(c, job.id, "stopped", None).await?;
            return Ok(Repaired::More);
        }
        self.break_off(c, st, job, "stopped", None).await
    }

    /// End a fill halfway: what it calculated stays, and does not hold until the next result.
    async fn break_off(
        &self,
        c: &mut Client,
        st: &mut State,
        job: &Job,
        state: &str,
        problem: Option<Problem>,
    ) -> Result<Repaired, Error> {
        st.fill = None;
        let begun = job.begun.unwrap_or(job.at);
        let every = i64::from(job.every_s) * SECOND;
        let since = c
            .query_opt(
                "SELECT since FROM calc_formula WHERE tag_id = $1 AND ended IS NULL",
                &[&job.tag_id],
            )
            .await?
            .map(|r| {
                r.get::<_, chrono::DateTime<chrono::Utc>>(0)
                    .timestamp_micros()
            });
        let tx = c.transaction().await?;
        if store::advance(&tx, st.progress, st.progress).await? {
            let next = grid(job.at, job.at + every, every).next().unwrap_or(job.at);
            if job.at > begun && since.is_none_or(|s| next < s) {
                store::clear(&tx, job.tag_id, job.at, next).await?;
                let none = Row {
                    ts: next,
                    value: None,
                    quality: super::no_value(store::time(next)).quality.code(),
                };
                store::write(&tx, &[(job.tag_id, none)]).await?;
                store::note_late(&tx, next, next, 1).await?;
                jobs::formula_between(&tx, job, begun, next).await?;
            } else if job.at > begun {
                jobs::formula_since(&tx, job.tag_id, begun).await?;
            }
            if job.at > begun {
                self.sync_events(&tx, st, job.tag_id, begun).await?;
            }
            jobs::end(&tx, job.id, state, problem).await?;
            tx.commit().await?;
        }
        Ok(Repaired::Finished)
    }
}
