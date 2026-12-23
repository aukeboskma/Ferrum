//! Batch events from the context tags of units (ISA-88).
//!
//! A unit template with a batch binding names the attributes that hold the batch id,
//! step number, work id, product, recipe and hold flag. On the active node this task
//! watches those tags, feeds a [`UnitTracker`] per unit and stores the resulting
//! events in the `batch_event` table of the history database. Bad-quality samples are
//! ignored, so a lost PLC connection does not end a batch. After a restart or failover
//! the open batches are read back from the table, so they are not started twice.

use crate::api::plain;
use chrono::Utc;
use skipper_events::tracker::{UnitContext, UnitTracker};
use skipper_events::BatchEvent;
use skipper_model::runtime::BatchUnit;
use skipper_s7::TagUpdate;
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc;
use tracing::{info, warn};

/// Source written on every event.
pub const SOURCE: &str = "plc-tag";
/// Events kept in memory while the database is unreachable.
const MAX_PENDING: usize = 20_000;
/// How long to wait for the database at the start before going on without the open batches.
const RESUME_WAIT: Duration = Duration::from_secs(120);

struct Unit {
    tracker: UnitTracker,
    ctx: UnitContext,
    /// The batch id tag has been read at least once.
    seen: bool,
}

/// Apply one sample to a unit's context. Returns whether the context changed.
fn set_field(ctx: &mut UnitContext, field: &str, v: &skipper_core::Value) -> bool {
    let text = || match plain(v) {
        serde_json::Value::String(s) => s.trim().to_string(),
        serde_json::Value::Number(n) => match n.as_f64() {
            Some(f) if f.fract() == 0.0 && f.abs() < 1e15 => format!("{}", f as i64),
            _ => n.to_string(),
        },
        other => other.to_string(),
    };
    let before = ctx.clone();
    match field {
        "batch_id" => ctx.batch_id = Some(text()),
        "work_id" => ctx.work_id = Some(text()),
        "product" => ctx.product = Some(text()),
        "recipe" => ctx.recipe = Some(text()),
        "recipe_version" => ctx.recipe_version = Some(text()),
        "step" => ctx.step_no = v.as_f64().map(|f| f as i32),
        "held" => {
            ctx.held = match v {
                skipper_core::Value::Bool(b) => Some(*b),
                other => other.as_f64().map(|f| f != 0.0),
            }
        }
        _ => {}
    }
    *ctx != before
}

/// Turns tag updates into batch events. Kept apart from the database for testing.
pub struct Tracker {
    units: Vec<Unit>,
    index: HashMap<Arc<str>, Vec<(usize, &'static str)>>,
}

impl Tracker {
    pub fn new(units: &[BatchUnit]) -> Self {
        let mut index: HashMap<Arc<str>, Vec<(usize, &'static str)>> = HashMap::new();
        for (i, (_, fields)) in units.iter().enumerate() {
            for (field, tag) in fields {
                index
                    .entry(Arc::from(tag.as_str()))
                    .or_default()
                    .push((i, *field));
            }
        }
        Self {
            units: units
                .iter()
                .map(|(name, _)| Unit {
                    tracker: UnitTracker::new(name.clone(), SOURCE),
                    ctx: UnitContext::default(),
                    seen: false,
                })
                .collect(),
            index,
        }
    }

    pub fn unit_names(&self) -> Vec<String> {
        self.units
            .iter()
            .map(|u| u.tracker.unit().to_string())
            .collect()
    }

    pub fn resume(&mut self, open: &[skipper_events::store::OpenBatch]) {
        for o in open {
            if let Some(u) = self.units.iter_mut().find(|u| u.tracker.unit() == o.unit) {
                u.tracker.resume(o);
            }
        }
    }

    /// Feed a batch of tag updates; returns the events, in order.
    pub fn apply(&mut self, updates: &[TagUpdate]) -> Vec<BatchEvent> {
        let mut changed: Vec<(usize, chrono::DateTime<Utc>)> = Vec::new();
        for u in updates {
            let Some(targets) = self.index.get(&u.tag) else {
                continue;
            };
            if !u.sample.quality.is_good() {
                continue;
            }
            let Some(v) = &u.sample.value else { continue };
            for (i, field) in targets {
                let unit = &mut self.units[*i];
                if *field == "batch_id" {
                    unit.seen = true;
                }
                if set_field(&mut unit.ctx, field, v) {
                    match changed.iter_mut().find(|(j, _)| j == i) {
                        Some(c) => c.1 = c.1.max(u.sample.timestamp),
                        None => changed.push((*i, u.sample.timestamp)),
                    }
                }
            }
        }
        let mut out = Vec::new();
        for (i, ts) in changed {
            let unit = &mut self.units[i];
            // Until the batch id has been read, a missing value would end a running batch.
            if unit.seen {
                out.extend(unit.tracker.update(ts, &unit.ctx));
            }
        }
        out
    }
}

/// Run the tracker until every sender of `rx` is gone (the drivers stopped).
pub fn spawn(units: Vec<BatchUnit>, conn: String, mut rx: mpsc::Receiver<Arc<Vec<TagUpdate>>>) {
    if units.is_empty() {
        return;
    }
    tokio::spawn(async move {
        let mut tracker = Tracker::new(&units);
        let watched: HashSet<Arc<str>> = tracker.index.keys().cloned().collect();
        let mut db: Option<tokio_postgres::Client> = None;
        let mut pending: VecDeque<BatchEvent> = VecDeque::new();
        // Resume open batches before the first update. At a switch-over the database may be
        // switching too: keep the updates until it is back.
        let mut waiting: VecDeque<Arc<Vec<TagUpdate>>> = VecDeque::new();
        let limit = tokio::time::Instant::now() + RESUME_WAIT;
        let mut again = tokio::time::interval(Duration::from_secs(2));
        again.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let mut ended = false;
        while db.is_none() && !ended && tokio::time::Instant::now() < limit {
            again.tick().await;
            let attempt = resume(&conn, &mut tracker);
            tokio::pin!(attempt);
            db = loop {
                tokio::select! {
                    r = &mut attempt => break r,
                    m = rx.recv(), if !ended => match m {
                        Some(b) if b.iter().any(|u| watched.contains(&u.tag)) => waiting.push_back(b),
                        Some(_) => {}
                        None => ended = true,
                    },
                }
            };
        }
        if db.is_none() {
            warn!("batch events: open batches not resumed");
        }
        for batch in waiting {
            pending.extend(tracker.apply(&batch));
        }
        flush(&conn, &mut db, &mut pending).await;
        let mut retry = tokio::time::interval(Duration::from_secs(5));
        loop {
            tokio::select! {
                msg = rx.recv() => {
                    let Some(batch) = msg else { break };
                    let ev = tracker.apply(&batch);
                    if ev.is_empty() { continue; }
                    pending.extend(ev);
                    while pending.len() > MAX_PENDING {
                        pending.pop_front();
                        warn!("batch events: buffer full, oldest event dropped");
                    }
                    flush(&conn, &mut db, &mut pending).await;
                }
                _ = retry.tick(), if !pending.is_empty() => flush(&conn, &mut db, &mut pending).await,
            }
        }
        flush(&conn, &mut db, &mut pending).await;
        if !pending.is_empty() {
            warn!(lost = pending.len(), "batch events not stored at shutdown");
        }
    });
}

/// Read the open batches back; `None` when the database cannot be reached.
async fn resume(conn: &str, tracker: &mut Tracker) -> Option<tokio_postgres::Client> {
    let c = match connect(conn).await {
        Ok(c) => c,
        Err(e) => {
            warn!(error = %e, "batch events: history database unavailable");
            return None;
        }
    };
    match skipper_events::store::open_batches(&c, &tracker.unit_names(), SOURCE).await {
        Ok(open) => {
            info!(open = open.len(), "batch tracking started");
            tracker.resume(&open);
            Some(c)
        }
        Err(e) => {
            warn!(error = %e, "could not read open batches");
            None
        }
    }
}

async fn connect(conn: &str) -> Result<tokio_postgres::Client, tokio_postgres::Error> {
    let (mut c, connection) = skipper_pg::connect(conn).await?;
    tokio::spawn(async move {
        if let Err(e) = connection.await {
            warn!(error = %e, "batch event connection closed");
        }
    });
    skipper_events::schema::migrate(&mut c).await?;
    Ok(c)
}

async fn flush(
    conn: &str,
    db: &mut Option<tokio_postgres::Client>,
    pending: &mut VecDeque<BatchEvent>,
) {
    if pending.is_empty() {
        return;
    }
    if db.as_ref().is_none_or(|c| c.is_closed()) {
        match connect(conn).await {
            Ok(c) => *db = Some(c),
            Err(e) => {
                warn!(error = %e, pending = pending.len(), "batch events: history database unavailable");
                *db = None;
                return;
            }
        }
    }
    let Some(c) = db.as_ref() else { return };
    let events: Vec<BatchEvent> = pending.iter().cloned().collect();
    match skipper_events::store::insert(c, &events).await {
        Ok(_) => {
            for e in &events {
                info!(unit = %e.unit, batch = %e.batch_id, level = %e.level, element = %e.element, event = %e.event, "batch event");
            }
            pending.clear();
        }
        Err(e) => {
            warn!(error = %e, pending = pending.len(), "batch events: insert failed, will retry");
            *db = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use skipper_core::{Sample, Value};
    use skipper_events::{EventKind, Level};

    fn up(tag: &str, v: Value, s: i64) -> TagUpdate {
        TagUpdate {
            device: Arc::from("PLC1"),
            tag: Arc::from(tag),
            sample: Sample::good(
                v,
                chrono::DateTime::from_timestamp(1_800_000_000 + s, 0).expect("ts"),
            ),
        }
    }

    fn units() -> Vec<BatchUnit> {
        vec![(
            "FT01".into(),
            vec![
                ("batch_id", "FT01.BatchId".into()),
                ("step", "FT01.Step".into()),
                ("work_id", "FT01.WorkId".into()),
            ],
        )]
    }

    #[test]
    fn steps_and_batches_from_tags() {
        let mut t = Tracker::new(&units());
        // Step before the batch id was ever read: nothing yet.
        assert!(t.apply(&[up("FT01.Step", Value::Int(3), 0)]).is_empty());
        let ev = t.apply(&[
            up("FT01.WorkId", Value::DInt(77), 1),
            up("FT01.BatchId", Value::DInt(12345), 1),
        ]);
        let kinds: Vec<_> = ev.iter().map(|e| (e.level, e.event)).collect();
        assert_eq!(
            kinds,
            vec![
                (Level::Batch, EventKind::Start),
                (Level::Step, EventKind::Start)
            ]
        );
        assert_eq!(ev[0].batch_id, "12345");
        assert_eq!(ev[0].work_id.as_deref(), Some("77"));
        assert_eq!(ev[1].step_no, Some(3));
        let ev = t.apply(&[up("FT01.Step", Value::Int(4), 2)]);
        assert_eq!(ev.len(), 2);
        // Bad quality is ignored.
        let mut bad = up("FT01.BatchId", Value::DInt(0), 3);
        bad.sample.quality = skipper_core::Quality::Bad(skipper_core::BadReason::CommFailure);
        assert!(t.apply(&[bad]).is_empty());
        let ev = t.apply(&[up("FT01.BatchId", Value::DInt(0), 4)]);
        let kinds: Vec<_> = ev.iter().map(|e| (e.level, e.event)).collect();
        assert_eq!(
            kinds,
            vec![
                (Level::Step, EventKind::End),
                (Level::Batch, EventKind::End)
            ]
        );
    }

    #[test]
    fn resumed_batch_is_not_started_again() {
        let mut t = Tracker::new(&units());
        t.resume(&[skipper_events::store::OpenBatch {
            unit: "FT01".into(),
            batch_id: "12345".into(),
            work_id: Some("77".into()),
            product: None,
            recipe: None,
            recipe_version: None,
            step_no: Some(4),
            held: false,
        }]);
        let ev = t.apply(&[
            up("FT01.BatchId", Value::DInt(12345), 10),
            up("FT01.Step", Value::Int(4), 10),
            up("FT01.WorkId", Value::DInt(77), 10),
        ]);
        assert!(ev.is_empty(), "{ev:?}");
        let ev = t.apply(&[up("FT01.Step", Value::Int(5), 11)]);
        assert_eq!(ev.len(), 2);
    }
}
