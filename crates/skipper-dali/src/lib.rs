//! # skipper-dali
//!
//! Lighting on DALI, through routers that offer a text protocol on TCP port 50000. A router
//! knows groups of lamps and scenes; this driver recalls scenes, dims groups and single
//! lamps, and reads levels, power and failures.
//!
//! * [`address`]: what a tag can be, `dali:G17.level` for example
//! * [`message`]: the text messages
//! * [`link`]: one connection
//! * [`driver`]: polling and writing
//! * [`browse`]: the names of groups and scenes, for the engineering screen

pub mod address;
pub mod browse;
pub mod driver;
pub mod link;
pub mod message;

pub use address::{DaliAddress, Lamp, Point, Target};
pub use browse::{browse, Group, Scene};
pub use driver::{DaliDriver, DriverConfig, ScanGroup, TagDef};
pub use link::{LinkConfig, LinkError, DEFAULT_PORT};
