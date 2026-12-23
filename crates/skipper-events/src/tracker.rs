//! Derive batch events from the context tags a PLC keeps per unit.
//!
//! In the plant today each unit has a work id, a batch id, a product code and
//! a step number in a data block. [`UnitTracker`] watches those values and
//! turns changes into [`BatchEvent`]s:
//!
//! * batch id becomes non-empty → batch `start`;
//! * batch id changes or becomes empty → `end` of the running step and batch,
//!   then `start` of the new batch;
//! * step number changes while a batch runs → `end` of the old step, `start` of
//!   the new one (step `0` means no step);
//! * the optional hold flag → batch `hold` / `restart`.

use crate::{BatchEvent, EventKind, Level};
use chrono::{DateTime, Utc};

/// The values of a unit's context tags at one moment.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct UnitContext {
    pub work_id: Option<String>,
    /// Empty, `"0"` or `None` = no batch in the unit.
    pub batch_id: Option<String>,
    pub product: Option<String>,
    pub recipe: Option<String>,
    pub recipe_version: Option<String>,
    /// `0` or `None` = no step.
    pub step_no: Option<i32>,
    pub held: Option<bool>,
}

#[derive(Debug, Clone)]
struct Running {
    batch_id: String,
    ctx: UnitContext,
    step: Option<i32>,
    held: bool,
}

/// Tracks one unit.
#[derive(Debug, Clone)]
pub struct UnitTracker {
    unit: String,
    source: String,
    running: Option<Running>,
}

impl UnitTracker {
    pub fn new(unit: impl Into<String>, source: impl Into<String>) -> Self {
        Self {
            unit: unit.into(),
            source: source.into(),
            running: None,
        }
    }

    pub fn unit(&self) -> &str {
        &self.unit
    }

    /// Continue a batch that was already running, e.g. after a restart or failover,
    /// so the next update does not start it again. Built from the last stored events
    /// with [`crate::store::open_batches`].
    pub fn resume(&mut self, open: &crate::store::OpenBatch) {
        self.running = Some(Running {
            batch_id: open.batch_id.clone(),
            ctx: UnitContext {
                work_id: open.work_id.clone(),
                batch_id: Some(open.batch_id.clone()),
                product: open.product.clone(),
                recipe: open.recipe.clone(),
                recipe_version: open.recipe_version.clone(),
                step_no: open.step_no,
                held: Some(open.held),
            },
            step: open.step_no,
            held: open.held,
        });
    }

    /// Batch id of the batch now running, if any.
    pub fn batch_id(&self) -> Option<&str> {
        self.running.as_ref().map(|r| r.batch_id.as_str())
    }

    /// Feed the current context; returns the events it causes, in order.
    pub fn update(&mut self, ts: DateTime<Utc>, ctx: &UnitContext) -> Vec<BatchEvent> {
        let mut out = Vec::new();
        let new_batch = ctx
            .batch_id
            .as_deref()
            .map(str::trim)
            .filter(|b| !b.is_empty() && *b != "0")
            .map(str::to_string);
        let current = self.running.as_ref().map(|r| r.batch_id.clone());
        if new_batch != current {
            if let Some(run) = self.running.take() {
                if let Some(step) = run.step {
                    out.push(self.event(ts, &run, Level::Step, Some(step), EventKind::End));
                }
                out.push(self.event(ts, &run, Level::Batch, None, EventKind::End));
            }
            if let Some(batch_id) = new_batch {
                let run = Running {
                    batch_id,
                    ctx: ctx.clone(),
                    step: None,
                    held: false,
                };
                out.push(self.event(ts, &run, Level::Batch, None, EventKind::Start));
                self.running = Some(run);
            }
        }
        let Some(mut run) = self.running.take() else {
            return out;
        };
        // Keep the latest context (product may be written just after the batch id).
        for (have, new) in [
            (&mut run.ctx.work_id, &ctx.work_id),
            (&mut run.ctx.product, &ctx.product),
            (&mut run.ctx.recipe, &ctx.recipe),
            (&mut run.ctx.recipe_version, &ctx.recipe_version),
        ] {
            if new.is_some() {
                have.clone_from(new);
            }
        }
        let step = ctx.step_no.filter(|s| *s != 0);
        if step != run.step {
            if let Some(old) = run.step {
                out.push(self.event(ts, &run, Level::Step, Some(old), EventKind::End));
            }
            if let Some(new) = step {
                out.push(self.event(ts, &run, Level::Step, Some(new), EventKind::Start));
            }
            run.step = step;
        }
        if let Some(held) = ctx.held {
            if held != run.held {
                let kind = if held {
                    EventKind::Hold
                } else {
                    EventKind::Restart
                };
                out.push(self.event(ts, &run, Level::Batch, None, kind));
                run.held = held;
            }
        }
        self.running = Some(run);
        out
    }

    fn event(
        &self,
        ts: DateTime<Utc>,
        run: &Running,
        level: Level,
        step: Option<i32>,
        kind: EventKind,
    ) -> BatchEvent {
        BatchEvent {
            ts,
            unit: self.unit.clone(),
            work_id: run.ctx.work_id.clone(),
            batch_id: run.batch_id.clone(),
            level,
            element: match step {
                Some(s) => s.to_string(),
                None => run.batch_id.clone(),
            },
            step_no: step,
            event: kind,
            product: run.ctx.product.clone(),
            recipe: run.ctx.recipe.clone(),
            recipe_version: run.ctx.recipe_version.clone(),
            source: self.source.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn t(s: i64) -> DateTime<Utc> {
        Utc.timestamp_opt(1_800_000_000 + s, 0)
            .single()
            .expect("ts")
    }

    fn ctx(batch: &str, step: i32) -> UnitContext {
        UnitContext {
            work_id: Some("W1".into()),
            batch_id: Some(batch.into()),
            product: Some("YOG".into()),
            step_no: Some(step),
            ..Default::default()
        }
    }

    fn kinds(ev: &[BatchEvent]) -> Vec<String> {
        ev.iter()
            .map(|e| format!("{}:{}:{}", e.level, e.element, e.event))
            .collect()
    }

    #[test]
    fn batch_and_steps() {
        let mut tr = UnitTracker::new("FT01", "test");
        assert!(tr.update(t(0), &ctx("", 0)).is_empty());
        assert_eq!(
            kinds(&tr.update(t(1), &ctx("B1", 10))),
            ["batch:B1:start", "step:10:start"]
        );
        assert!(tr.update(t(2), &ctx("B1", 10)).is_empty());
        assert_eq!(
            kinds(&tr.update(t(3), &ctx("B1", 20))),
            ["step:10:end", "step:20:start"]
        );
        assert_eq!(kinds(&tr.update(t(4), &ctx("B1", 0))), ["step:20:end"]);
        assert_eq!(
            kinds(&tr.update(t(5), &ctx("B2", 10))),
            ["batch:B1:end", "batch:B2:start", "step:10:start"]
        );
        let ev = tr.update(t(6), &ctx("0", 0));
        assert_eq!(kinds(&ev), ["step:10:end", "batch:B2:end"]);
        assert_eq!(ev[0].work_id.as_deref(), Some("W1"));
        assert_eq!(ev[0].step_no, Some(10));
        assert_eq!(tr.batch_id(), None);
    }

    #[test]
    fn hold_and_restart() {
        let mut tr = UnitTracker::new("FT01", "test");
        tr.update(t(0), &ctx("B1", 10));
        let mut c = ctx("B1", 10);
        c.held = Some(true);
        assert_eq!(kinds(&tr.update(t(1), &c)), ["batch:B1:hold"]);
        assert!(tr.update(t(2), &c).is_empty());
        c.held = Some(false);
        assert_eq!(kinds(&tr.update(t(3), &c)), ["batch:B1:restart"]);
    }

    #[test]
    fn late_product_is_kept() {
        let mut tr = UnitTracker::new("FT01", "test");
        let mut c = ctx("B1", 0);
        c.product = None;
        tr.update(t(0), &c);
        c.product = Some("ROOM".into());
        c.step_no = Some(10);
        let ev = tr.update(t(1), &c);
        assert_eq!(ev[0].product.as_deref(), Some("ROOM"));
    }
}
