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
//!
//! Each tag has a **kind** (`dim_tag.kind`) that says whether it is a fact
//! (analog, flow, counter, digital) or a dimension (state, identity). Facts
//! are aggregated; dimensions are never averaged, they give the facts their
//! context.

pub mod load;
pub mod schema;
pub mod twa;

pub use load::{set_kind, LoadConfig, Loader, RunReport, KINDS};
pub use tokio_postgres::Client;
