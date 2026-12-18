//! # ferrum-events
//!
//! Batch context for the historian. A process value on its own does not say
//! which batch, product or step was running; these events do.
//!
//! * [`BatchEvent`] is one ISA-88 event: a batch or a step of a batch started,
//!   ended, was held, restarted or aborted, in one unit.
//! * [`schema`] creates the `batch_event` table in the **history** database
//!   (component `events` in `ferrum_schema`).
//! * [`store`] writes and reads events.
//! * [`tracker::UnitTracker`] derives events from the context tags that the
//!   PLC keeps per unit today (work id, batch id, product, step number). Once
//!   the ISA-88 batch engine runs, it writes events itself.
//!
//! Batches are identified by two keys: the **work id** (the ISA-95 work order
//! or job, which can hold several batches) and the **batch id** (one execution
//! in a unit, ISA-88).

pub mod schema;
pub mod store;
pub mod tracker;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::fmt;

/// Level in the ISA-88 procedural model. PLC step sequences map to `Step`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Level {
    Batch,
    UnitProcedure,
    Operation,
    Phase,
    Step,
}

impl Level {
    pub fn as_str(&self) -> &'static str {
        match self {
            Level::Batch => "batch",
            Level::UnitProcedure => "unit_procedure",
            Level::Operation => "operation",
            Level::Phase => "phase",
            Level::Step => "step",
        }
    }

    pub fn parse(s: &str) -> Option<Level> {
        Some(match s {
            "batch" => Level::Batch,
            "unit_procedure" => Level::UnitProcedure,
            "operation" => Level::Operation,
            "phase" => Level::Phase,
            "step" => Level::Step,
            _ => return None,
        })
    }
}

impl fmt::Display for Level {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EventKind {
    Start,
    End,
    Hold,
    Restart,
    Abort,
}

impl EventKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            EventKind::Start => "start",
            EventKind::End => "end",
            EventKind::Hold => "hold",
            EventKind::Restart => "restart",
            EventKind::Abort => "abort",
        }
    }

    pub fn parse(s: &str) -> Option<EventKind> {
        Some(match s {
            "start" => EventKind::Start,
            "end" => EventKind::End,
            "hold" => EventKind::Hold,
            "restart" => EventKind::Restart,
            "abort" => EventKind::Abort,
            _ => return None,
        })
    }
}

impl fmt::Display for EventKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// One batch event.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BatchEvent {
    pub ts: DateTime<Utc>,
    /// Unit (ISA-88 unit, ISA-95 work unit), e.g. `FT01`.
    pub unit: String,
    /// Work order / job (ISA-95). May hold several batches.
    pub work_id: Option<String>,
    pub batch_id: String,
    pub level: Level,
    /// Name of the procedural element; for PLC steps the step number as text.
    pub element: String,
    /// Step number, when the element is a PLC step. Key into the step text catalogue.
    pub step_no: Option<i32>,
    pub event: EventKind,
    pub product: Option<String>,
    pub recipe: Option<String>,
    pub recipe_version: Option<String>,
    /// Where the event came from: `plc-tag`, `batch-engine`, `plantmaster`, `simulator`.
    pub source: String,
}

/// An event as stored, with its id (ids grow in insertion order; consumers
/// remember the last id they processed).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StoredEvent {
    pub id: i64,
    #[serde(flatten)]
    pub event: BatchEvent,
}
