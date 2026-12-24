//! The loader: reads the history database, writes the data warehouse.
//!
//! One [`Loader::run_once`] does, in order:
//!
//! 1. **Tags**: new historian tags become rows in `dim_tag`.
//! 2. **Hours**: every whole hour between the watermark and `now - lag` is
//!    aggregated per tag (time-weighted, see [`crate::twa`]) into
//!    `fact_tag_1h`, and per minute into `fact_tag_1m` for tags with
//!    `minute_detail`. An hour is always (re)written as a whole, so loading
//!    it twice gives the same result.
//! 3. **Late data**: hours named in the historian's `backfill_range` that were
//!    already loaded are loaded again, and step statistics over that time are
//!    recomputed.
//! 4. **Batch events**: new rows of `batch_event` update `dim_batch` and
//!    `fact_step`.
//! 5. **Step statistics**: for every finished step whose time is loaded, the
//!    time-weighted aggregates of the unit's fact tags over that step go to
//!    `fact_step_tag`.
//! 6. **Alarms**: new and still open alarm occurrences go to `fact_alarm`
//!    (see [`crate::alarms`]), events with a reason to `fact_event`
//!    (see [`crate::occurrences`]).
//!
//! Every loaded hour also gets its row in `dim_time` (see [`crate::time_dim`]).
//! The model (kinds, units, equipment) comes in through [`Loader::apply_model`].
//!
//! The historian samples are read once per hour, streamed in tag order, so
//! memory use does not grow with the number of samples.

use crate::twa::{aggregate, Partial, Point};
use chrono::{DateTime, Duration, DurationRound, Utc};
use futures_util::{pin_mut, TryStreamExt};
use skipper_events::{EventKind, Level, StoredEvent};
use std::collections::{BTreeSet, HashMap};
use tokio_postgres::binary_copy::BinaryCopyInWriter;
use tokio_postgres::types::{ToSql, Type};
use tokio_postgres::{Client, GenericClient};
use tracing::{debug, info};

#[derive(Debug, Clone)]
pub struct LoadConfig {
    /// An hour is loaded this long after it ended, so that samples still on
    /// their way to the historian are in. Must exceed the historian's
    /// `late_after`: a sample that arrives later than that is recorded in
    /// `backfill_range` and its hour is loaded again, but one that arrives
    /// between `lag` and `late_after` after its time would otherwise be missed
    /// by an hour that was already loaded.
    pub lag: Duration,
    /// How long a logged value stays in effect without a newer sample. Must
    /// exceed the runtime's `[historian] max_interval_s` (default 900 s);
    /// a longer silence means missing data and counts as not good.
    pub max_hold: Duration,
    /// At most this many hours per run (keeps a run short while catching up).
    pub max_hours_per_run: usize,
    /// The plant's time zone, for dates, weeks and shifts.
    pub timezone: chrono_tz::Tz,
}

impl Default for LoadConfig {
    fn default() -> Self {
        Self {
            lag: Duration::minutes(6),
            max_hold: Duration::hours(1),
            max_hours_per_run: 24,
            timezone: chrono_tz::Europe::Amsterdam,
        }
    }
}

/// Margin over the historian's `late_after` that [`LoadConfig::lag`] should keep.
pub const LAG_MARGIN: Duration = Duration::seconds(60);

/// What one run did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RunReport {
    pub new_tags: usize,
    pub hours: usize,
    pub reloaded_hours: usize,
    pub fact_rows: usize,
    pub events: usize,
    pub steps_with_stats: usize,
    /// Alarm occurrences written (new or changed).
    pub alarms: usize,
    /// Events with a reason, written (new or changed) or removed.
    pub occurrences: usize,
    /// Hours still to load after this run.
    pub hours_behind: i64,
}

#[derive(Debug, Clone, Copy)]
struct TagInfo {
    key: i32,
    kind: Kind,
    minute: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Fact,
    Dimension,
}

/// The tag kinds the data warehouse knows (`dim_tag.kind`).
pub const KINDS: [&str; 6] = ["analog", "flow", "counter", "digital", "state", "identity"];

pub struct Loader {
    hist: Client,
    dwh: Client,
    cfg: LoadConfig,
    tags: HashMap<i32, TagInfo>,
    /// unit (or, without a model, object name) -> historian tag ids of its fact tags.
    objects: HashMap<String, Vec<i32>>,
}

fn hour(ts: DateTime<Utc>) -> DateTime<Utc> {
    ts.duration_trunc(Duration::hours(1)).unwrap_or(ts)
}

fn params<'a>(
    s: &'a [&'a (dyn ToSql + Sync)],
) -> impl ExactSizeIterator<Item = &'a dyn ToSql> + 'a {
    s.iter().map(|s| *s as _)
}

impl Loader {
    /// `hist` and `dwh` are connections to the history and the data warehouse
    /// database. Migrates the data warehouse schema.
    pub async fn new(
        hist: Client,
        mut dwh: Client,
        cfg: LoadConfig,
    ) -> Result<Loader, tokio_postgres::Error> {
        crate::schema::migrate(&mut dwh).await?;
        Ok(Loader {
            hist,
            dwh,
            cfg,
            tags: HashMap::new(),
            objects: HashMap::new(),
        })
    }

    pub fn dwh(&self) -> &Client {
        &self.dwh
    }

    /// Load everything that is due at `now`.
    pub async fn run_once(
        &mut self,
        now: DateTime<Utc>,
    ) -> Result<RunReport, tokio_postgres::Error> {
        let mut rep = RunReport {
            new_tags: self.sync_tags().await?,
            ..Default::default()
        };
        self.load_hours(now, &mut rep).await?;
        self.reload_late(&mut rep).await?;
        self.load_events(&mut rep).await?;
        self.step_stats(&mut rep).await?;
        rep.alarms = crate::alarms::load(&self.hist, &mut self.dwh).await?;
        rep.occurrences = crate::occurrences::load(&self.hist, &mut self.dwh).await?;
        if rep.hours > 0
            || rep.events > 0
            || rep.reloaded_hours > 0
            || rep.alarms + rep.occurrences > 0
        {
            info!(?rep, "data warehouse run");
        }
        Ok(rep)
    }

    /// Take kinds, units and equipment from a deployed model (`deployment` is its id, for
    /// `skipper-dwh status`). Changes to the equipment take effect at `at`.
    pub async fn apply_model(
        &mut self,
        snap: &crate::model_sync::ModelSnapshot,
        deployment: i64,
        at: DateTime<Utc>,
    ) -> Result<crate::model_sync::ModelReport, tokio_postgres::Error> {
        crate::model_sync::apply(&mut self.dwh, snap, deployment, at).await
    }

    async fn state(
        &self,
        source: &str,
    ) -> Result<(Option<DateTime<Utc>>, i64), tokio_postgres::Error> {
        Ok(self
            .dwh
            .query_opt(
                "SELECT watermark, last_id FROM load_state WHERE source = $1",
                &[&source],
            )
            .await?
            .map_or((None, 0), |r| (r.get(0), r.get(1))))
    }

    async fn set_state<C: GenericClient>(
        c: &C,
        source: &str,
        watermark: Option<DateTime<Utc>>,
        last_id: i64,
    ) -> Result<(), tokio_postgres::Error> {
        c.execute(
            "INSERT INTO load_state (source, watermark, last_id) VALUES ($1, $2, $3)
             ON CONFLICT (source) DO UPDATE SET watermark = $2, last_id = $3, updated_at = now()",
            &[&source, &watermark, &last_id],
        )
        .await?;
        Ok(())
    }

    /// New historian tags into `dim_tag`; reload the tag map.
    async fn sync_tags(&mut self) -> Result<usize, tokio_postgres::Error> {
        let max: i32 = self
            .dwh
            .query_one("SELECT coalesce(max(hist_tag_id), 0) FROM dim_tag", &[])
            .await?
            .get(0);
        let rows = self
            .hist
            .query(
                "SELECT id, name, data_type, unit FROM tag WHERE id > $1 ORDER BY id",
                &[&max],
            )
            .await?;
        for r in &rows {
            let id: i32 = r.get(0);
            let name: String = r.get(1);
            let data_type: Option<String> = r.get(2);
            let unit: Option<String> = r.get(3);
            let (object, attribute) = match name.split_once('.') {
                Some((o, a)) => (Some(o), Some(a)),
                None => (None, None),
            };
            let kind = match data_type.as_deref() {
                Some("BOOL") => "digital",
                Some("STRING") | Some("CHAR") => "identity",
                _ => "analog",
            };
            self.dwh
                .execute(
                    "INSERT INTO dim_tag (hist_tag_id, tag_name, object_name, attribute, data_type, eng_unit, kind)
                     VALUES ($1, $2, $3, $4, $5, $6, $7) ON CONFLICT (hist_tag_id) DO NOTHING",
                    &[&id, &name, &object, &attribute, &data_type, &unit, &kind],
                )
                .await?;
        }
        crate::model_sync::apply_tags(&self.dwh).await?;
        self.tags.clear();
        self.objects.clear();
        for r in self
            .dwh
            .query(
                "SELECT hist_tag_id, tag_key, role, minute_detail, coalesce(unit_name, object_name)
                   FROM dim_tag",
                &[],
            )
            .await?
        {
            let role: String = r.get(2);
            let kind = if role == "fact" {
                Kind::Fact
            } else {
                Kind::Dimension
            };
            let id: i32 = r.get(0);
            self.tags.insert(
                id,
                TagInfo {
                    key: r.get(1),
                    kind,
                    minute: r.get(3),
                },
            );
            if let (Kind::Fact, Some(obj)) = (kind, r.get::<_, Option<String>>(4)) {
                self.objects.entry(obj).or_default().push(id);
            }
        }
        Ok(rows.len())
    }

    fn fact_ids(&self) -> Vec<i32> {
        let mut v: Vec<i32> = self
            .tags
            .iter()
            .filter(|(_, t)| t.kind == Kind::Fact)
            .map(|(id, _)| *id)
            .collect();
        v.sort_unstable();
        v
    }

    async fn load_hours(
        &mut self,
        now: DateTime<Utc>,
        rep: &mut RunReport,
    ) -> Result<(), tokio_postgres::Error> {
        let (wm, _) = self.state("tag_hours").await?;
        let start = match wm {
            Some(w) => w,
            None => {
                let first: Option<DateTime<Utc>> = self
                    .hist
                    .query_one("SELECT min(ts) FROM sample", &[])
                    .await?
                    .get(0);
                match first {
                    Some(f) => hour(f),
                    None => return Ok(()),
                }
            }
        };
        let end = hour(now - self.cfg.lag);
        let mut h = start;
        while h < end && rep.hours < self.cfg.max_hours_per_run {
            rep.fact_rows += self.load_hour(h, true).await?;
            rep.hours += 1;
            h += Duration::hours(1);
        }
        rep.hours_behind = ((end - h).num_hours()).max(0);
        Ok(())
    }

    /// Aggregate one hour for all fact tags and replace its rows.
    async fn load_hour(
        &mut self,
        h: DateTime<Utc>,
        advance: bool,
    ) -> Result<usize, tokio_postgres::Error> {
        let end = h + Duration::hours(1);
        let ids = self.fact_ids();
        let mut prev: HashMap<i32, Point> = HashMap::new();
        let lookback = h - self.cfg.max_hold;
        for r in self
            .hist
            .query(
                "SELECT t.id, p.ts, p.value_num, p.quality FROM tag t
                 CROSS JOIN LATERAL (SELECT ts, value_num, quality FROM sample s
                                      WHERE s.tag_id = t.id AND s.ts < $1 AND s.ts >= $2
                                      ORDER BY s.ts DESC LIMIT 1) p
                 WHERE t.id = ANY($3)",
                &[&h, &lookback, &ids],
            )
            .await?
        {
            prev.insert(
                r.get(0),
                Point {
                    ts: r.get(1),
                    value: r.get(2),
                    good: r.get::<_, i16>(3) == 0,
                },
            );
        }

        let minutes: Vec<DateTime<Utc>> = (0..=60).map(|m| h + Duration::minutes(m)).collect();
        let whole = [h, end];
        let max_hold = self.cfg.max_hold;
        let mut hours: Vec<(i32, DateTime<Utc>, Partial, f64)> = Vec::new();
        let mut mins: Vec<(i32, DateTime<Utc>, Partial, f64)> = Vec::new();
        let mut finish = |id: i32, pts: &[Point], prev: Option<Point>| {
            let Some(info) = self.tags.get(&id) else {
                return;
            };
            let numeric =
                prev.is_some_and(|p| p.value.is_some()) || pts.iter().any(|p| p.value.is_some());
            if !numeric {
                return;
            }
            if info.minute {
                let (parts, _) = aggregate(prev, pts, &minutes, Some(max_hold));
                let mut total = Partial::default();
                for (i, p) in parts.iter().enumerate() {
                    total = if i == 0 { *p } else { total.merge(p) };
                    mins.push((info.key, minutes[i], *p, 60.0));
                }
                hours.push((info.key, h, total, 3600.0));
            } else {
                let (parts, _) = aggregate(prev, pts, &whole, Some(max_hold));
                if let Some(p) = parts.first() {
                    hours.push((info.key, h, *p, 3600.0));
                }
            }
        };

        let stream = self
            .hist
            .query_raw(
                "SELECT tag_id, ts, value_num, quality FROM sample
                  WHERE ts >= $1 AND ts < $2 AND tag_id = ANY($3)
                  ORDER BY tag_id, ts",
                params(&[&h, &end, &ids]),
            )
            .await?;
        pin_mut!(stream);
        let mut cur: Option<i32> = None;
        let mut pts: Vec<Point> = Vec::new();
        while let Some(r) = stream.try_next().await? {
            let id: i32 = r.get(0);
            if cur != Some(id) {
                if let Some(c) = cur {
                    finish(c, &pts, prev.remove(&c));
                }
                cur = Some(id);
                pts.clear();
            }
            pts.push(Point {
                ts: r.get(1),
                value: r.get(2),
                good: r.get::<_, i16>(3) == 0,
            });
        }
        if let Some(c) = cur {
            finish(c, &pts, prev.remove(&c));
        }
        // Tags without samples this hour: their last value held all hour.
        for (id, p) in prev.drain() {
            finish(id, &[], Some(p));
        }

        let tx = self.dwh.transaction().await?;
        tx.execute("DELETE FROM fact_tag_1h WHERE bucket = $1", &[&h])
            .await?;
        tx.execute(
            "DELETE FROM fact_tag_1m WHERE bucket >= $1 AND bucket < $2",
            &[&h, &end],
        )
        .await?;
        copy_facts(&tx, "fact_tag_1h", &hours).await?;
        copy_facts(&tx, "fact_tag_1m", &mins).await?;
        crate::time_dim::fill_hours(&tx, self.cfg.timezone, &[h]).await?;
        if advance {
            Self::set_state(&tx, "tag_hours", Some(end), 0).await?;
        }
        tx.commit().await?;
        debug!(hour = %h, hours = hours.len(), minutes = mins.len(), "hour loaded");
        Ok(hours.len() + mins.len())
    }

    async fn reload_late(&mut self, rep: &mut RunReport) -> Result<(), tokio_postgres::Error> {
        let (wm, _) = self.state("tag_hours").await?;
        let Some(wm) = wm else {
            return Ok(());
        };
        let (_, mut last_id) = self.state("backfill").await?;
        let rows = self
            .hist
            .query(
                "SELECT id, ts_from, ts_to FROM backfill_range WHERE id > $1 ORDER BY id LIMIT 1000",
                &[&last_id],
            )
            .await?;
        if rows.is_empty() {
            return Ok(());
        }
        let mut hours = BTreeSet::new();
        for r in &rows {
            last_id = r.get(0);
            let from: DateTime<Utc> = r.get(1);
            let to: DateTime<Utc> = r.get(2);
            let mut h = hour(from);
            while h <= to && h < wm {
                hours.insert(h);
                h += Duration::hours(1);
            }
            self.dwh
                .execute(
                    "UPDATE fact_step SET stats_at = NULL WHERE end_ts >= $1 AND start_ts <= $2",
                    &[&from, &to],
                )
                .await?;
        }
        for h in hours {
            rep.fact_rows += self.load_hour(h, false).await?;
            rep.reloaded_hours += 1;
        }
        Self::set_state(&self.dwh, "backfill", None, last_id).await?;
        Ok(())
    }

    async fn load_events(&mut self, rep: &mut RunReport) -> Result<(), tokio_postgres::Error> {
        loop {
            let (_, last_id) = self.state("events").await?;
            let events = skipper_events::store::read_after(&self.hist, last_id, 5000).await?;
            let Some(last) = events.last().map(|e| e.id) else {
                return Ok(());
            };
            let tx = self.dwh.transaction().await?;
            for e in &events {
                apply_event(&tx, e).await?;
            }
            Self::set_state(&tx, "events", None, last).await?;
            tx.commit().await?;
            if let Some(first) = events.iter().map(|e| e.event.ts).min() {
                crate::alarms::relink_batches(&self.dwh, first - Duration::days(1)).await?;
            }
            rep.events += events.len();
            if events.len() < 5000 {
                return Ok(());
            }
        }
    }

    async fn step_stats(&mut self, rep: &mut RunReport) -> Result<(), tokio_postgres::Error> {
        let (wm, _) = self.state("tag_hours").await?;
        let Some(wm) = wm else {
            return Ok(());
        };
        let steps = self
            .dwh
            .query(
                "SELECT step_key, unit, start_ts, end_ts FROM fact_step
                  WHERE stats_at IS NULL AND end_ts IS NOT NULL AND end_ts <= $1
                  ORDER BY end_ts LIMIT 2000",
                &[&wm],
            )
            .await?;
        for s in &steps {
            let step_key: i64 = s.get(0);
            let unit: String = s.get(1);
            let start: DateTime<Utc> = s.get(2);
            let end: DateTime<Utc> = s.get(3);
            let ids = self.objects.get(&unit).cloned().unwrap_or_default();
            let mut rows: Vec<(i32, Partial, f64)> = Vec::new();
            if !ids.is_empty() && end > start {
                let mut prev: HashMap<i32, Point> = HashMap::new();
                let lookback = start - self.cfg.max_hold;
                for r in self
                    .hist
                    .query(
                        "SELECT t.id, p.ts, p.value_num, p.quality FROM tag t
                         CROSS JOIN LATERAL (SELECT ts, value_num, quality FROM sample s
                                              WHERE s.tag_id = t.id AND s.ts < $1 AND s.ts >= $2
                                              ORDER BY s.ts DESC LIMIT 1) p
                         WHERE t.id = ANY($3)",
                        &[&start, &lookback, &ids],
                    )
                    .await?
                {
                    prev.insert(
                        r.get(0),
                        Point {
                            ts: r.get(1),
                            value: r.get(2),
                            good: r.get::<_, i16>(3) == 0,
                        },
                    );
                }
                let mut by_tag: HashMap<i32, Vec<Point>> = HashMap::new();
                for r in self
                    .hist
                    .query(
                        "SELECT tag_id, ts, value_num, quality FROM sample
                          WHERE ts >= $1 AND ts < $2 AND tag_id = ANY($3) ORDER BY tag_id, ts",
                        &[&start, &end, &ids],
                    )
                    .await?
                {
                    by_tag.entry(r.get(0)).or_default().push(Point {
                        ts: r.get(1),
                        value: r.get(2),
                        good: r.get::<_, i16>(3) == 0,
                    });
                }
                let secs = (end - start).num_milliseconds() as f64 / 1000.0;
                for id in &ids {
                    let pts = by_tag.remove(id).unwrap_or_default();
                    let p0 = prev.get(id).copied();
                    if !(p0.is_some_and(|p| p.value.is_some())
                        || pts.iter().any(|p| p.value.is_some()))
                    {
                        continue;
                    }
                    let (parts, _) = aggregate(p0, &pts, &[start, end], Some(self.cfg.max_hold));
                    if let (Some(p), Some(info)) = (parts.first(), self.tags.get(id)) {
                        rows.push((info.key, *p, secs));
                    }
                }
            }
            let tx = self.dwh.transaction().await?;
            tx.execute(
                "DELETE FROM fact_step_tag WHERE step_key = $1",
                &[&step_key],
            )
            .await?;
            for (tag_key, p, secs) in &rows {
                tx.execute(
                    "INSERT INTO fact_step_tag (step_key, tag_key, avg, min, max, first, last, samples,
                                                good_pct, tw_sum, good_secs, increase, transitions)
                     VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13)",
                    &[
                        &step_key,
                        tag_key,
                        &p.avg(),
                        &p.min,
                        &p.max,
                        &p.first,
                        &p.last,
                        &(p.samples as i32),
                        &(p.good_pct(*secs) as f32),
                        &p.tw_sum,
                        &(p.good_secs as f32),
                        &p.increase,
                        &(p.transitions as i32),
                    ],
                )
                .await?;
            }
            tx.execute(
                "UPDATE fact_step SET stats_at = now() WHERE step_key = $1",
                &[&step_key],
            )
            .await?;
            tx.commit().await?;
            rep.steps_with_stats += 1;
        }
        Ok(())
    }
}

async fn copy_facts(
    c: &tokio_postgres::Transaction<'_>,
    table: &str,
    rows: &[(i32, DateTime<Utc>, Partial, f64)],
) -> Result<(), tokio_postgres::Error> {
    if rows.is_empty() {
        return Ok(());
    }
    let sink = c
        .copy_in(&format!(
            "COPY {table} (tag_key, bucket, avg, min, max, first, last, samples, good_pct,
                           tw_sum, good_secs, increase, transitions) FROM STDIN BINARY"
        ))
        .await?;
    let writer = BinaryCopyInWriter::new(
        sink,
        &[
            Type::INT4,
            Type::TIMESTAMPTZ,
            Type::FLOAT8,
            Type::FLOAT8,
            Type::FLOAT8,
            Type::FLOAT8,
            Type::FLOAT8,
            Type::INT4,
            Type::FLOAT4,
            Type::FLOAT8,
            Type::FLOAT4,
            Type::FLOAT8,
            Type::INT4,
        ],
    );
    pin_mut!(writer);
    for (key, bucket, p, secs) in rows {
        writer
            .as_mut()
            .write(&[
                key,
                bucket,
                &p.avg(),
                &p.min,
                &p.max,
                &p.first,
                &p.last,
                &(p.samples as i32),
                &(p.good_pct(*secs) as f32),
                &p.tw_sum,
                &(p.good_secs as f32),
                &p.increase,
                &(p.transitions as i32),
            ])
            .await?;
    }
    writer.finish().await?;
    Ok(())
}

async fn apply_event<C: GenericClient>(
    c: &C,
    se: &StoredEvent,
) -> Result<(), tokio_postgres::Error> {
    let e = &se.event;
    let find =
        "SELECT batch_key FROM dim_batch WHERE unit = $1 AND batch_id = $2 AND start_ts <= $3
                ORDER BY start_ts DESC LIMIT 1";
    match (e.level, e.event) {
        (Level::Batch, EventKind::Start) => {
            c.execute(
                "INSERT INTO dim_batch (batch_id, unit, work_id, product, recipe, recipe_version, start_ts)
                 VALUES ($1, $2, $3, $4, $5, $6, $7) ON CONFLICT DO NOTHING",
                &[&e.batch_id, &e.unit, &e.work_id, &e.product, &e.recipe, &e.recipe_version, &e.ts],
            )
            .await?;
        }
        (Level::Batch, kind @ (EventKind::End | EventKind::Abort)) => {
            let status = if kind == EventKind::Abort {
                "aborted"
            } else {
                "done"
            };
            for r in c
                .query(
                    "UPDATE dim_batch SET end_ts = $3, status = $4,
                            work_id = coalesce($5, work_id), product = coalesce($6, product),
                            recipe = coalesce($7, recipe), recipe_version = coalesce($8, recipe_version)
                      WHERE unit = $1 AND batch_id = $2 AND end_ts IS NULL
                      RETURNING batch_key",
                    &[&e.unit, &e.batch_id, &e.ts, &status, &e.work_id, &e.product, &e.recipe, &e.recipe_version],
                )
                .await?
            {
                let key: i64 = r.get(0);
                c.execute(
                    "UPDATE fact_step SET end_ts = $2,
                            duration_s = extract(epoch FROM $2 - start_ts)::real
                      WHERE batch_key = $1 AND end_ts IS NULL",
                    &[&key, &e.ts],
                )
                .await?;
            }
        }
        (Level::Batch, EventKind::Hold) => {
            c.execute(
                "UPDATE dim_batch SET holds = holds + 1 WHERE unit = $1 AND batch_id = $2 AND end_ts IS NULL",
                &[&e.unit, &e.batch_id],
            )
            .await?;
        }
        (Level::Batch, EventKind::Restart) => {}
        (level, EventKind::Start) => {
            let key: i64 = match c.query_opt(find, &[&e.unit, &e.batch_id, &e.ts]).await? {
                Some(r) => r.get(0),
                None => {
                    // The batch start was missed; start the batch here.
                    c.query_one(
                        "INSERT INTO dim_batch (batch_id, unit, work_id, product, recipe, recipe_version, start_ts)
                         VALUES ($1, $2, $3, $4, $5, $6, $7) RETURNING batch_key",
                        &[&e.batch_id, &e.unit, &e.work_id, &e.product, &e.recipe, &e.recipe_version, &e.ts],
                    )
                    .await?
                    .get(0)
                }
            };
            c.execute(
                "INSERT INTO fact_step (batch_key, unit, level, element, step_no, start_ts)
                 VALUES ($1, $2, $3, $4, $5, $6) ON CONFLICT DO NOTHING",
                &[
                    &key,
                    &e.unit,
                    &level.as_str(),
                    &e.element,
                    &e.step_no,
                    &e.ts,
                ],
            )
            .await?;
        }
        (level, EventKind::End | EventKind::Abort) => {
            if let Some(r) = c.query_opt(find, &[&e.unit, &e.batch_id, &e.ts]).await? {
                let key: i64 = r.get(0);
                c.execute(
                    "UPDATE fact_step SET end_ts = $4,
                            duration_s = extract(epoch FROM $4 - start_ts)::real
                      WHERE batch_key = $1 AND level = $2 AND element = $3 AND end_ts IS NULL",
                    &[&key, &level.as_str(), &e.element, &e.ts],
                )
                .await?;
            }
        }
        (_, EventKind::Hold | EventKind::Restart) => {}
    }
    Ok(())
}

/// Set the kind of the tags whose name matches `pattern` (SQL `LIKE`, e.g.
/// `FT%.FT.PV`), and optionally their minute detail. A kind set this way wins over the
/// model; kind `auto` hands the tags back to the model (or the default for their data
/// type). A tag that becomes a dimension loses its fact rows. Returns the number of tags
/// changed.
pub async fn set_kind(
    dwh: &Client,
    pattern: &str,
    kind: &str,
    minute_detail: Option<bool>,
) -> Result<u64, tokio_postgres::Error> {
    let n = if kind == "auto" {
        let n = dwh
            .execute(
                &format!(
                    "UPDATE dim_tag SET kind = {}, kind_source = 'default',
                            minute_detail = coalesce($2, minute_detail)
                      WHERE tag_name LIKE $1",
                    crate::model_sync::DEFAULT_KIND_SQL
                ),
                &[&pattern, &minute_detail],
            )
            .await?;
        crate::model_sync::apply_tags(dwh).await?;
        n
    } else {
        dwh.execute(
            "UPDATE dim_tag SET kind = $2, kind_source = 'manual',
                    minute_detail = coalesce($3, minute_detail)
              WHERE tag_name LIKE $1",
            &[&pattern, &kind, &minute_detail],
        )
        .await?
    };
    drop_dimension_facts(dwh).await?;
    Ok(n)
}

/// Remove the fact rows of tags that are dimensions.
pub(crate) async fn drop_dimension_facts<C: GenericClient>(
    c: &C,
) -> Result<(), tokio_postgres::Error> {
    c.batch_execute(
        "DELETE FROM fact_tag_1h WHERE tag_key IN (SELECT tag_key FROM dim_tag WHERE role = 'dimension');
         DELETE FROM fact_tag_1m WHERE tag_key IN (SELECT tag_key FROM dim_tag WHERE role = 'dimension');
         DELETE FROM fact_step_tag WHERE tag_key IN (SELECT tag_key FROM dim_tag WHERE role = 'dimension');",
    )
    .await
}
