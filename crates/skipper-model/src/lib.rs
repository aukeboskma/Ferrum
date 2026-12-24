//! # skipper-model
//!
//! The engineering object model, in the spirit of AVEVA System Platform and
//! structured after ISA-88 / ISA-95:
//!
//! * A [`Template`] describes a kind of equipment (`Pomp`, `Klep`, `Tank`):
//!   its attributes, which of them are historised or writable, and how each
//!   attribute maps onto PLC memory (an address *pattern* with placeholders).
//!   Templates can derive from another template.
//! * An [`Instance`] is one piece of equipment (`P101`): a template plus
//!   parameter values (DB number, base offset, PLC), its place in the
//!   equipment hierarchy and optional attribute overrides.
//! * Both carry a Semantic Version. [`versioning`] computes the next version
//!   from what changed, so the runtime can always say which version runs.
//! * [`io`] is the central I/O list that attributes can link to by tag name.
//! * [`operate`] is the security class of an attribute: right, confirmation, allowed values.
//! * [`procedure`] is what goes along with a request to a database, and what starts it.
//! * [`calc`] is an attribute with a formula instead of a PLC address.
//! * [`resolve`] turns instances into concrete tags (name + S7 address).
//! * [`deploy`] compares what runs with what is configured and produces a
//!   deploy plan with per-object version changes.
//! * [`partial`] composes what runs when only some objects are deployed or undeployed.
//! * [`address`] says where a tag lives in its device, for every kind of device.
//! * [`bulk`] creates many instances at once from CSV or JSON, so a script or
//!   spreadsheet can generate them.

pub mod address;
pub mod bulk;
pub mod calc;
pub mod deploy;
pub mod fetch;
pub mod hierarchy;
pub mod internal;
pub mod io;
pub mod mqtt;
pub mod object;
pub mod opcua;
pub mod operate;
pub mod partial;
pub mod placement;
pub mod procedure;
pub mod resolve;
pub mod runtime;
pub mod script;
pub mod versioning;

pub mod dali;

pub use address::{AddressKind, TagAddress};
pub use calc::Calc;
pub use hierarchy::EquipmentLevel;
pub use io::{IoLink, IoPoint};
pub use object::{
    Access, Attribute, AttributeOverride, BatchBinding, Device, DeviceKind, Instance, Script,
    TagRole, Template, Trigger,
};
pub use operate::{Confirm, Entry, Operate};
pub use resolve::{resolve_instance, ResolvedScript, ResolvedTag, Resolver};
