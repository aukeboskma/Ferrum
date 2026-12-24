//! # skipper-opcua
//!
//! OPC UA client driver, for the S7-1500 (with its OPC UA server switched on) and any other
//! OPC UA server.
//!
//! * [`node`]: addresses such as `"DB_Motor"."Speed"` and `ns=3;s=...`.
//! * [`convert`]: OPC UA values to the data types of Skipper and back.
//! * [`identity`]: the certificate Skipper shows to a server.
//! * [`connect`]: choosing an endpoint, checking the server's certificate, the session.
//! * [`browse`]: walking through what a server offers, for the engineering screen.
//! * [`driver`]: polling task per server with scan groups, writes and reconnects.
//!
//! The driver reads each scan group in cycles, as the S7 driver does, and does not use
//! subscriptions: the number of monitored items of a CPU is limited and differs per type, and
//! this way an interval means the same for every PLC. Nodes are registered first, which is
//! what makes repeated reads cheap for an S7-1500.

pub mod browse;
pub mod connect;
pub mod convert;
pub mod driver;
pub mod identity;
pub mod node;

pub use connect::{ConnectError, Security, UaLink};
pub use driver::{LinkSource, UaConfig, UaDriver};
pub use identity::Identity;
