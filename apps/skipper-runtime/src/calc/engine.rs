//! Keeps the stored results of all calculated tags up to date.
//!
//! Every tag has a result at every whole multiple of its interval. [`Engine::tick`] does the
//! moments that have become due, for all tags together, and then a piece of the *repairs*:
//! periods in which values arrived after they were used. A repair calculates the same moments
//! again and only replaces results that come out differently. When nothing else is left to do,
//! it works on the fills of the past, see [`fill`].

mod fill;

use super::store::{self, Progress, Row};
use super::{events, no_value, typed, CalcConfig};
use chrono::{DateTime, Utc};
use chrono_tz::Tz;
use skipper_analytics::time::{grid, HOUR, SECOND};
use skipper_analytics::{Formula, Series};
use skipper_core::quality::BadReason;
use skipper_core::{DataType, Quality, Sample};
use skipper_model::calc::{order, EventDef};
use skipper_model::ResolvedTag;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;
use tokio_postgres::{Client, Error};
use tracing::{info, warn};

/// At most this much time is calculated in one go, and written in one transaction.
const CHUNK: i64 = HOUR;
/// A silence of the servers is only seen after it has lasted a while.
const SILENCE_SEEN_LATE: i64 = 600 * SECOND;
/// The data warehouse has not read results that are younger than this.
const WAREHOUSE_LAG: i64 = 60 * SECOND;
/// How often to look for tags that were not in the history before.
const LOOK_AGAIN: i64 = 10 * SECOND;

struct Tag {
    name: Arc<str>,
    formula: Formula,
    data_type: DataType,
    every: i64,
    deadband: f64,
    event: Option<EventDef>,
    /// Too many values to work with: not calculated.
    refused: bool,
}

/// Decides which results are stored: changes, and now and then an unchanged one.
#[derive(Clone, Copy, Default)]
struct Filter(Option<Row>);

impl Filter {
    fn pass(&mut self, r: Row, deadband: f64, max_interval: i64) -> bool {
        let keep = match self.0 {
            None => true,
            Some(l) => {
                l.quality != r.quality
                    || match (l.value, r.value) {
                        (Some(a), Some(b)) => {
                            !same(a, b) && (b - a).abs() >= deadband || r.ts - l.ts >= max_interval
                        }
                        (None, None) => false,
                        _ => true,
                    }
            }
        };
        if keep {
            self.0 = Some(r);
        }
        keep
    }
}

/// Equal apart from the rounding of sums.
fn same(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-9 * a.abs().max(b.abs())
}

fn same_row(a: &Row, b: &Row) -> bool {
    a.ts == b.ts
        && a.quality == b.quality
        && match (a.value, b.value) {
            (Some(a), Some(b)) => same(a, b),
            (a, b) => a == b,
        }
}

/// The values of all tags that are used in a formula, up to one moment.
struct Inputs {
    series: HashMap<String, Series>,
    upto: i64,
}

/// A period of which the results may have changed.
struct Repair {
    /// Up to here it is done.
    at: i64,
    /// Per tag: after, up to and including. In the order of the tags.
    tags: Vec<Option<(i64, i64)>>,
    end: i64,
    inputs: Option<Inputs>,
    filters: Vec<Filter>,
    /// Something of this tag was replaced.
    changed: Vec<bool>,
    /// A fill met more values than fit in memory, and wrote nothing.
    too_many: bool,
}

struct State {
    progress: Progress,
    /// Id in the history, and since when the formula counts.
    ids: Vec<(i32, i64)>,
    input_ids: HashMap<String, i32>,
    inputs: Inputs,
    looked: i64,
    filters: Vec<Filter>,
    repair: Option<Repair>,
    fill: Option<fill::Fill>,
    /// Where the progress goes when the repair is done.
    backfill_id: i64,
}

#[derive(Default)]
pub struct Done {
    /// Newest result of the tags that have one.
    pub updates: Vec<(Arc<str>, Sample)>,
    /// There is more to do right away.
    pub more: bool,
    /// Tags that are not calculated, with the reason.
    pub problems: Vec<(String, String)>,
}

pub struct Engine {
    lag: i64,
    max_catch_up: i64,
    max_interval: i64,
    tz: Tz,
    /// In the order in which they are calculated.
    tags: Vec<Tag>,
    /// How long before a moment the values of each input count.
    back: HashMap<String, i64>,
    state: Option<State>,
}

impl Engine {
    pub fn new(cfg: &CalcConfig, tags: &[ResolvedTag], max_interval: Duration) -> Self {
        let ordered = order(tags).unwrap_or_else(|i| {
            // Cannot be saved like this.
            warn!(tag = %tags[i].name, "calculated tags depend on each other; none is calculated");
            Vec::new()
        });
        let mut back: HashMap<String, i64> = HashMap::new();
        for (_, f) in &ordered {
            for (n, b) in f.tags().iter().zip(f.back()) {
                let e = back.entry(n.clone()).or_default();
                *e = (*e).max(*b);
            }
        }
        Self {
            lag: i64::from(cfg.lag_s) * SECOND,
            max_catch_up: i64::from(cfg.max_catch_up_h) * HOUR,
            max_interval: i64::try_from(max_interval.as_micros()).unwrap_or(i64::MAX),
            tz: cfg.time_zone,
            tags: ordered
                .into_iter()
                .map(|(i, formula)| Tag {
                    name: Arc::from(tags[i].name.as_str()),
                    formula,
                    data_type: tags[i].data_type,
                    every: i64::from(tags[i].calc.as_ref().map_or(1, |c| c.every_s.max(1)))
                        * SECOND,
                    deadband: tags[i].log_deadband.unwrap_or(0.0),
                    event: tags[i].calc.as_ref().and_then(|c| c.event.clone()),
                    refused: false,
                })
                .collect(),
            back,
            state: None,
        }
    }

    /// Start again from the database at the next tick.
    pub fn forget(&mut self) {
        self.state = None;
    }

    pub fn all_bad(&self, now: DateTime<Utc>) -> Vec<(Arc<str>, Sample)> {
        self.tags
            .iter()
            .map(|t| {
                let s = Sample::bad(None, Quality::Bad(BadReason::CommFailure), now);
                (t.name.clone(), s)
            })
            .collect()
    }

    fn sample(&self, tag: usize, r: Row) -> Sample {
        let ts = store::time(r.ts);
        match r.value.and_then(|v| typed(self.tags[tag].data_type, v)) {
            Some(v) => Sample {
                quality: Quality::from_code(r.quality).unwrap_or(Quality::Uncertain),
                ..Sample::good(v, ts)
            },
            None => no_value(ts),
        }
    }

    /// The result of one tag at one moment.
    fn result(&self, tag: usize, t: i64, inputs: &Inputs, none: &Series) -> Row {
        let k = &self.tags[tag];
        let series: Vec<&Series> = k
            .formula
            .tags()
            .iter()
            .map(|n| inputs.series.get(n).unwrap_or(none))
            .collect();
        let o = k.formula.eval(t, self.tz, &series);
        // As the attribute can hold it, but a REAL with all its digits: sums need them.
        let value = o.value.and_then(|v| {
            if k.event.is_some() {
                return Some(f64::from(v != 0.0));
            }
            let fits = typed(k.data_type, v)?;
            if k.data_type == DataType::Real {
                Some(v)
            } else {
                fits.as_f64()
            }
        });
        let quality = match (value, o.uncertain) {
            (None, _) => no_value(store::time(t)).quality,
            (Some(_), true) => Quality::Uncertain,
            (Some(_), false) => Quality::Good,
        };
        Row {
            ts: t,
            value,
            quality: quality.code(),
        }
    }

    /// Is this input itself calculated?
    fn own(&self) -> HashSet<&str> {
        self.tags.iter().map(|t| &*t.name).collect()
    }

    /// Do what is due at `now`.
    pub async fn tick(&mut self, c: &mut Client, now: i64) -> Result<Done, Error> {
        let mut done = Done::default();
        if self.tags.is_empty() {
            return Ok(done);
        }
        let target = now - self.lag;
        let mut st = match self.state.take() {
            Some(s) => s,
            None => {
                let s = self.open(c, target, &mut done).await?;
                for (i, f) in s.filters.iter().enumerate() {
                    if let (Some(r), false) = (f.0, self.tags[i].refused) {
                        done.updates
                            .push((self.tags[i].name.clone(), self.sample(i, r)));
                    }
                }
                s
            }
        };
        let until = st.progress.until;
        let due = |t: &Tag| grid(until, target, t.every).next().is_some();
        if self.tags.iter().any(due) {
            let to = target.min(st.progress.until + CHUNK);
            if !self.advance(c, &mut st, to, now, &mut done).await? {
                // Another server did it: start again from what it wrote.
                info!("another server calculates these values as well");
                return Ok(Done::default());
            }
            done.more = to < target;
        }
        if !done.more {
            let mut worked = self.repair(c, &mut st).await?;
            if matches!(worked, Repaired::Nothing) {
                worked = self.fill(c, &mut st).await?;
            }
            match worked {
                Repaired::Nothing => {}
                Repaired::More => done.more = true,
                Repaired::Finished => {
                    // The newest result may be another one now.
                    let mut s = self.open(c, target, &mut done).await?;
                    s.looked = st.looked;
                    let newest = self.tags.iter().enumerate().filter(|(_, t)| !t.refused);
                    for (i, t) in newest {
                        if let Some(r) = s.filters[i].0 {
                            done.updates.push((t.name.clone(), self.sample(i, r)));
                        }
                    }
                    st = s;
                }
            }
        }
        self.state = Some(st);
        Ok(done)
    }

    async fn open(&mut self, c: &mut Client, target: i64, done: &mut Done) -> Result<State, Error> {
        let mut progress = store::progress(c, target).await?;
        if progress.until < target - self.max_catch_up {
            warn!(since = %store::time(progress.until), "too much to catch up on, calculating from now on");
            let tx = c.transaction().await?;
            let to = Progress {
                until: target,
                ..progress
            };
            if store::advance(&tx, progress, to).await? {
                tx.commit().await?;
                progress = to;
            }
        }
        let list: Vec<(&str, &str, i32)> = self
            .tags
            .iter()
            .map(|t| {
                (
                    &*t.name,
                    t.formula.source(),
                    i32::try_from(t.every / SECOND).unwrap_or(i32::MAX),
                )
            })
            .collect();
        let known = store::register(c, &list, progress.until).await?;
        let ids: Vec<(i32, i64)> = self
            .tags
            .iter()
            .map(|t| known.get(&*t.name).copied().unwrap_or((-1, i64::MAX)))
            .collect();
        let with_events: Vec<(i32, &EventDef)> = self
            .tags
            .iter()
            .zip(&ids)
            .filter_map(|(t, i)| Some((i.0, t.event.as_ref()?)))
            .collect();
        events::register(c, &with_events, progress.until).await?;
        let names: Vec<&str> = self.back.keys().map(String::as_str).collect();
        let input_ids = store::ids(c, &names).await?;
        let inputs = self.load(c, &input_ids, progress.until).await?;
        self.refuse_large(&inputs, done);
        let at: Vec<(i32, i64)> = ids.iter().map(|i| (i.0, progress.until)).collect();
        let last = store::last(c, &at).await?;
        Ok(State {
            progress,
            backfill_id: progress.backfill_id,
            input_ids,
            inputs,
            looked: target,
            filters: ids
                .iter()
                // What was stored before this formula says nothing about its results.
                .map(|i| Filter(last.get(&i.0).copied().filter(|r| r.ts > i.1)))
                .collect(),
            ids,
            repair: None,
            fill: None,
        })
    }

    fn refuse_large(&mut self, inputs: &Inputs, done: &mut Done) {
        for t in self.tags.iter_mut().filter(|t| !t.refused) {
            let large = |n: &&String| {
                inputs
                    .series
                    .get(*n)
                    .is_some_and(|s| s.len() > store::MAX_VALUES)
            };
            if let Some(n) = t.formula.tags().iter().find(large) {
                t.refused = true;
                done.problems.push((
                    t.name.to_string(),
                    format!("{n} has too many stored values in the period of the formula"),
                ));
            }
        }
    }

    /// The inputs with everything the formulas need for moments after `at`.
    async fn load(&self, c: &Client, ids: &HashMap<String, i32>, at: i64) -> Result<Inputs, Error> {
        let mut series: HashMap<String, Series> = HashMap::new();
        let from: Vec<(i32, i64)> = ids.iter().map(|(n, id)| (*id, at - self.back[n])).collect();
        let first = from.iter().map(|f| f.1).min().unwrap_or(at);
        let rows = store::read(c, &from, at, true).await?;
        let silences = store::silences(c, first - SILENCE_SEEN_LATE, at).await;
        let own = self.own();
        for (n, id) in ids {
            let s = series.entry(n.clone()).or_default();
            let quiet: &[i64] = if own.contains(n.as_str()) {
                &[]
            } else {
                &silences
            };
            store::fill(s, rows.get(id).map_or(&[], Vec::as_slice), quiet);
        }
        Ok(Inputs { series, upto: at })
    }

    /// Add what was measured after the last time up to and including `to`.
    async fn extend(
        &self,
        c: &Client,
        ids: &HashMap<String, i32>,
        inputs: &mut Inputs,
        to: i64,
    ) -> Result<(), Error> {
        let own = self.own();
        let measured: Vec<(&String, i32)> = ids
            .iter()
            .filter(|(n, _)| !own.contains(n.as_str()))
            .map(|(n, id)| (n, *id))
            .collect();
        let from: Vec<(i32, i64)> = measured.iter().map(|m| (m.1, inputs.upto)).collect();
        let rows = store::read(c, &from, to, false).await?;
        let silences = store::silences(c, inputs.upto - SILENCE_SEEN_LATE, to).await;
        for (n, id) in measured {
            let s = inputs.series.entry(n.clone()).or_default();
            store::fill(s, rows.get(&id).map_or(&[], Vec::as_slice), &silences);
        }
        // The moments up to `to` are still to be calculated.
        for (n, s) in &mut inputs.series {
            s.forget_before(inputs.upto - self.back[n]);
        }
        inputs.upto = to;
        Ok(())
    }

    /// Calculate and store everything up to `to`. False when another server was first.
    async fn advance(
        &mut self,
        c: &mut Client,
        st: &mut State,
        to: i64,
        now: i64,
        done: &mut Done,
    ) -> Result<bool, Error> {
        if st.input_ids.len() < self.back.len() && now - st.looked >= LOOK_AGAIN {
            st.looked = now;
            let names: Vec<&str> = self.back.keys().map(String::as_str).collect();
            let ids = store::ids(c, &names).await?;
            if ids.len() > st.input_ids.len() {
                st.inputs = self.load(c, &ids, st.progress.until).await?;
                st.input_ids = ids;
            }
        }
        self.extend(c, &st.input_ids, &mut st.inputs, to).await?;
        self.refuse_large(&st.inputs, done);
        let none = Series::default();
        let mut rows = Vec::new();
        for i in 0..self.tags.len() {
            let t = &self.tags[i];
            if t.refused {
                continue;
            }
            let (id, since) = st.ids[i];
            let mut newest = None;
            let mut stored = Vec::new();
            for at in grid(st.progress.until.max(since), to, t.every) {
                let r = self.result(i, at, &st.inputs, &none);
                newest = Some(r);
                if st.filters[i].pass(r, t.deadband, self.max_interval) {
                    stored.push(r);
                    rows.push((id, r));
                }
            }
            if let Some(s) = st.inputs.series.get_mut(&*t.name) {
                store::fill(s, &stored, &[]);
            } else if self.back.contains_key(&*t.name) && !stored.is_empty() {
                let mut s = Series::default();
                store::fill(&mut s, &stored, &[]);
                st.inputs.series.insert(t.name.to_string(), s);
            }
            if let Some(r) = newest {
                done.updates.push((t.name.clone(), self.sample(i, r)));
            }
            tokio::task::yield_now().await;
        }
        let tx = c.transaction().await?;
        let next = Progress {
            until: to,
            ..st.progress
        };
        if !store::advance(&tx, st.progress, next).await? {
            return Ok(false);
        }
        store::write(&tx, &rows).await?;
        for (t, (id, _)) in self.tags.iter().zip(&st.ids) {
            let first = rows.iter().find(|r| r.0 == *id);
            if let (Some(def), Some(r)) = (&t.event, first) {
                events::sync(&tx, *id, def, r.1.ts).await?;
            }
        }
        let old: Vec<i64> = rows
            .iter()
            .map(|r| r.1.ts)
            .filter(|t| *t < now - WAREHOUSE_LAG)
            .collect();
        if let (Some(a), Some(b)) = (old.iter().min(), old.iter().max()) {
            store::note_late(&tx, *a, *b, old.len() as i64).await?;
        }
        tx.commit().await?;
        st.progress = next;
        Ok(true)
    }

    /// Do a piece of the repairs.
    async fn repair(&mut self, c: &mut Client, st: &mut State) -> Result<Repaired, Error> {
        if st.repair.is_none() {
            let (ranges, last) = store::late_ranges(c, st.progress.backfill_id).await?;
            if last == st.progress.backfill_id {
                return Ok(Repaired::Nothing);
            }
            st.backfill_id = last;
            st.repair = self.plan(c, st, &ranges).await?;
        }
        let end = match &mut st.repair {
            None => true,
            Some(r) => {
                let to = r.end.min(r.at + CHUNK);
                if !self
                    .redo(c, &st.ids, &st.input_ids, st.progress, r, to, None)
                    .await?
                {
                    // Another server goes on with it.
                    return Ok(Repaired::Finished);
                }
                to >= r.end
            }
        };
        if !end {
            return Ok(Repaired::More);
        }
        let repaired = st.repair.take().is_some();
        let tx = c.transaction().await?;
        let next = Progress {
            backfill_id: st.backfill_id,
            ..st.progress
        };
        if store::advance(&tx, st.progress, next).await? {
            tx.commit().await?;
            st.progress = next;
        }
        Ok(if repaired {
            Repaired::Finished
        } else {
            Repaired::Nothing
        })
    }

    /// Which results depend on the values that came late.
    async fn plan(
        &self,
        c: &Client,
        st: &State,
        ranges: &[(i64, i64)],
    ) -> Result<Option<Repair>, Error> {
        let until = st.progress.until;
        let oldest = until - self.max_catch_up;
        let ids: Vec<i32> = st.input_ids.values().copied().collect();
        // Per input: from where to where it may be different.
        let mut inputs: HashMap<&str, (i64, i64)> = HashMap::new();
        let own = self.own();
        for (a, b) in ranges {
            let (a, b) = ((*a).max(oldest), (*b).min(until));
            if a > b {
                continue;
            }
            let touched = store::touched(c, &ids, a, b).await?;
            for (n, id) in &st.input_ids {
                if own.contains(n.as_str()) {
                    continue;
                }
                if let Some(next) = touched.get(id) {
                    // The last late value holds until the next one.
                    let end = next.unwrap_or(until).min(until);
                    let e = inputs.entry(n.as_str()).or_insert((a, end));
                    *e = (e.0.min(a), e.1.max(end));
                }
            }
        }
        let mut tags = Vec::with_capacity(self.tags.len());
        for (i, t) in self.tags.iter().enumerate() {
            let mut range: Option<(i64, i64)> = None;
            for (n, back) in t.formula.tags().iter().zip(t.formula.back()) {
                if let Some((a, b)) = inputs.get(n.as_str()) {
                    let b = b.saturating_add(*back);
                    range = Some(range.map_or((*a, b), |r| (r.0.min(*a), r.1.max(b))));
                }
            }
            let range = range
                .filter(|_| !t.refused)
                .map(|(a, b)| {
                    // One moment more: that result is stored again, so that the last repaired
                    // one does not hold for longer than it should.
                    let b = (b.div_euclid(t.every) + 1).saturating_mul(t.every);
                    ((a - 1).max(st.ids[i].1), b.min(until))
                })
                .filter(|(a, b)| a < b);
            if let Some(r) = range {
                inputs.insert(&t.name, r);
            }
            tags.push(range);
        }
        let hit = || tags.iter().flatten();
        let (Some(at), Some(end)) = (hit().map(|r| r.0).min(), hit().map(|r| r.1).max()) else {
            return Ok(None);
        };
        info!(from = %store::time(at), to = %store::time(end), tags = hit().count(), "values came late, calculating again");
        Ok(Some(Repair {
            at,
            end,
            changed: vec![false; tags.len()],
            too_many: false,
            filters: Vec::new(),
            tags,
            inputs: None,
        }))
    }

    /// Calculate a period again and replace the results that are different. False when another
    /// server took over.
    #[allow(clippy::too_many_arguments)]
    async fn redo(
        &self,
        c: &mut Client,
        ids: &[(i32, i64)],
        input_ids: &HashMap<String, i32>,
        progress: Progress,
        r: &mut Repair,
        to: i64,
        fill: Option<i64>,
    ) -> Result<bool, Error> {
        // Only what these tags need, and the results of other formulas that they use.
        let used: HashSet<&str> = self
            .tags
            .iter()
            .zip(&r.tags)
            .filter(|(_, range)| range.is_some())
            .flat_map(|(t, _)| t.formula.tags().iter().map(String::as_str))
            .collect();
        let input_ids: HashMap<String, i32> = input_ids
            .iter()
            .filter(|(n, _)| used.contains(n.as_str()))
            .map(|(n, id)| (n.clone(), *id))
            .collect();
        let mut inputs = match r.inputs.take() {
            Some(i) => i,
            None => {
                let at: Vec<(i32, i64)> = ids
                    .iter()
                    .zip(&r.tags)
                    .map(|(i, t)| (i.0, t.map_or(r.at, |t| t.0)))
                    .collect();
                let last = store::last(c, &at).await?;
                r.filters = ids
                    .iter()
                    .map(|i| Filter(last.get(&i.0).copied().filter(|r| r.ts > i.1)))
                    .collect();
                self.load(c, &input_ids, r.at).await?
            }
        };
        self.extend(c, &input_ids, &mut inputs, to).await?;
        if fill.is_some() && inputs.series.values().any(|s| s.len() > store::MAX_VALUES) {
            r.too_many = true;
            return Ok(true);
        }
        // What is stored now: some calculated tags are only read here.
        let from: Vec<(i32, i64)> = ids
            .iter()
            .enumerate()
            .filter(|(i, _)| r.tags[*i].is_some() || used.contains(&*self.tags[*i].name))
            .map(|(_, id)| (id.0, r.at))
            .collect();
        let mut stored = store::read(c, &from, to, false).await?;
        let none = Series::default();
        let mut replace = Vec::new();
        for (i, t) in self.tags.iter().enumerate() {
            let mut rows = stored.remove(&ids[i].0).unwrap_or_default();
            if let Some((a, b)) = r.tags[i] {
                let (a, b) = (a.max(r.at), b.min(to));
                if a < b {
                    let last = b == r.tags[i].map_or(b, |t| t.1);
                    let mut fresh = Vec::new();
                    for at in grid(a, b, t.every) {
                        let n = self.result(i, at, &inputs, &none);
                        if r.filters[i].pass(n, t.deadband, self.max_interval) {
                            fresh.push(n);
                        }
                    }
                    let inside = |r: &Row| r.ts > a && r.ts <= b;
                    let old = rows.iter().filter(|r| inside(r));
                    let equal = old.clone().count() == fresh.len()
                        && old.zip(&fresh).all(|(a, b)| same_row(a, b));
                    r.changed[i] |= !equal;
                    if last && r.changed[i] {
                        // Where the repair ends, see `plan`.
                        let at = b.div_euclid(t.every) * t.every;
                        if at > a && fresh.last().is_none_or(|f| f.ts < at) {
                            fresh.push(self.result(i, at, &inputs, &none));
                        }
                    }
                    if !equal || (last && r.changed[i]) {
                        rows.retain(|r| !inside(r));
                        rows.extend(&fresh);
                        rows.sort_by_key(|r| r.ts);
                        replace.push((ids[i].0, a, b, fresh));
                    }
                }
            }
            if used.contains(&*t.name) {
                let s = inputs.series.entry(t.name.to_string()).or_default();
                store::fill(s, &rows, &[]);
            }
            tokio::task::yield_now().await;
        }
        let tx = c.transaction().await?;
        if !store::advance(&tx, progress, progress).await? {
            return Ok(false);
        }
        for (id, a, b, fresh) in &replace {
            store::clear(&tx, *id, *a, *b).await?;
            let rows: Vec<(i32, Row)> = fresh.iter().map(|f| (*id, *f)).collect();
            store::write(&tx, &rows).await?;
        }
        // A fill does this once at its end.
        if fill.is_none() {
            for (t, (id, _)) in self.tags.iter().zip(ids) {
                let first = replace.iter().find(|r| r.0 == *id);
                if let (Some(def), Some(r)) = (&t.event, first) {
                    events::sync(&tx, *id, def, r.1 + 1).await?;
                }
            }
        }
        if let (Some(a), Some(b)) = (
            replace.iter().map(|r| r.1).min(),
            replace.iter().map(|r| r.2).max(),
        ) {
            let n = replace.iter().map(|r| r.3.len() as i64).sum();
            store::note_late(&tx, a, b, n).await?;
        }
        if let Some(id) = fill {
            super::jobs::moved(&tx, id, to).await?;
        }
        tx.commit().await?;
        r.inputs = Some(inputs);
        r.at = to;
        Ok(true)
    }
}

enum Repaired {
    Nothing,
    More,
    Finished,
}
