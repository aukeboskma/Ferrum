//! # skipper-dwh
//!
//! The Skipper data warehouse: a separate PostgreSQL database (`skipper_dwh`)
//! with a star schema, filled from the historian. It holds no raw samples,
//! only aggregates and context, so it stays small and heavy report queries
//! never slow down the historian.
//!
//! * [`twa`]: time-weighted aggregation, correct for deadband logging.
//! * [`schema`]: tables (`dim_*`, `fact_*`) and report views (`rpt.*`).
//! * [`load`]: the incremental loader.
//! * [`model_sync`]: kinds, units and the equipment hierarchy from the deployed model.
//! * [`alarms`]: alarm occurrences from the alarm journal.
//! * [`occurrences`]: events with a reason, such as stops.
//! * [`time_dim`]: hours in the plant's time zone and shifts.
//!
//! Each tag has a **kind** (`dim_tag.kind`) that says whether it is a fact
//! (analog, flow, counter, digital) or a dimension (state, identity). Facts
//! are aggregated; dimensions are never averaged, they give the facts their
//! context.

pub mod alarms;
pub mod load;
pub mod model_sync;
pub mod occurrences;
pub mod schema;
pub mod time_dim;
pub mod twa;

pub use load::{set_kind, LoadConfig, Loader, RunReport, KINDS};
pub use model_sync::{ModelReport, ModelSnapshot};
pub use tokio_postgres::Client;
