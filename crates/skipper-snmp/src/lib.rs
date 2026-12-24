//! # skipper-snmp
//!
//! Reads network switches, UPSes and other devices over SNMP (versions 1, 2c and 3).
//!
//! Two things come out of one driver:
//!
//! * ordinary tags, with addresses such as `snmp:ifOperStatus.3` ([`address`]);
//! * the [`health`] of the device: which ports are up, whether a UPS runs on its battery.
//!   That needs no tags. It only uses standard tables (IF-MIB, UPS-MIB), so it works for
//!   any make.
//!
//! The driver only reads. It never sends a `set`.

pub mod address;
pub mod driver;
pub mod health;
pub mod names;
pub mod session;
pub mod settings;
pub mod value;

pub use address::SnmpAddress;
pub use driver::{DriverConfig, SnmpDriver};
pub use health::Health;
pub use session::{Session, SnmpError};
pub use settings::SnmpSettings;
