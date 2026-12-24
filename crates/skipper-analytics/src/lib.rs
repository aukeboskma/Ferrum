//! Calculated values.
//!
//! A formula such as `TA100100.Energy / TA100100.Volume` or `avg(TA100100.Temp, 1h)` is
//! parsed once ([`Formula`]) and then evaluated at moments in time over the stored values
//! of its tags ([`Series`]). There is no state between two moments, so the same formula
//! gives the same answer live, after an outage, and in the trend tool.

pub mod formula;
pub mod series;
pub mod time;

pub use formula::{Formula, FormulaError, Outcome};
pub use series::Series;
