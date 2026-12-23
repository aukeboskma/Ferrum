//! # skipper-s7
//!
//! S7Comm driver for Siemens S7-300 and S7-400 PLCs (and S7-1200/1500 with
//! PUT/GET enabled and optimized block access off).
//!
//! Layers, bottom to top:
//!
//! * [`address`]: STEP 7 addresses such as `DB10.DBD4:REAL` or `E0.1`.
//! * [`codec`]: S7 data formats (big-endian numbers, S7 strings, S5TIME, DATE_AND_TIME).
//! * [`proto`]: read/write job encoding with per-item results and real bit writes.
//! * [`link`]: one ISO-on-TCP connection; the handshake comes from `snap7-client`.
//! * [`plan`]: read optimisation (merge neighbours, fill PDUs).
//! * [`driver`]: polling task per PLC with scan groups, writes, reconnects and status.
//!
//! ```no_run
//! # async fn demo() -> Result<(), Box<dyn std::error::Error>> {
//! use skipper_s7::{DriverConfig, LinkConfig, S7Driver, ScanGroup, TagDef};
//! use std::time::Duration;
//!
//! let mut cfg = DriverConfig::new("PLC1", LinkConfig::new("192.168.0.10:102".parse()?, 0, 2));
//! cfg.groups.push(ScanGroup {
//!     name: "fast".into(),
//!     interval: Duration::from_millis(500),
//!     tags: vec![TagDef::new("TT101.PV", "DB10.DBD0:REAL".parse()?)],
//! });
//! let driver = S7Driver::spawn(cfg);
//! let mut updates = driver.subscribe();
//! while let Ok(batch) = updates.recv().await {
//!     for u in batch.iter() {
//!         println!("{} = {:?} ({})", u.tag, u.sample.value, u.sample.quality);
//!     }
//! }
//! # Ok(()) }
//! ```

pub mod address;
pub mod codec;
pub mod driver;
pub mod link;
pub mod plan;
pub mod proto;

pub use address::{AddressError, Area, S7Address};
pub use driver::{
    DriverConfig, DriverStatus, LinkState, ReadError, S7Driver, ScanGroup, TagDef, TagUpdate,
    WriteError,
};
pub use link::{LinkConfig, LinkError, S7Link};
