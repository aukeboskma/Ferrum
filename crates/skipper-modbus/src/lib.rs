//! # skipper-modbus
//!
//! Modbus TCP driver for energy meters, frequency drives, weighing terminals, remote I/O
//! and serial devices behind a gateway.
//!
//! Layers, bottom to top:
//!
//! * [`address`]: addresses such as `HR100`, `3/IR20(DINT*0.001)` or `40101`.
//! * [`codec`]: registers to values and back, with word order and scaling.
//! * [`link`]: one TCP connection; requests, answers and exception codes.
//! * [`plan`]: which registers are read together.
//! * [`driver`]: polling task per device with scan groups, writes, reconnects and status.

pub mod address;
pub mod codec;
pub mod driver;
pub mod link;
pub mod plan;

pub use address::{AddressError, Area, ModbusAddress, Raw};
pub use codec::WordOrder;
pub use driver::{DriverConfig, ModbusDriver, ScanGroup, TagDef};
pub use link::{Exception, LinkConfig, LinkError};
