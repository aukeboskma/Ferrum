//! # skipper-aveva
//!
//! Take over objects and templates from AVEVA System Platform (formerly Wonderware
//! Application Server).
//!
//! The source is a **Galaxy dump**: in the IDE select one or more templates (all their
//! instances are exported) or instances, then *Galaxy > Export > Galaxy Dump*. The
//! result is a CSV file with one block per template:
//!
//! ```text
//! :TEMPLATE=$Valve
//! :Tagname,Area,SecurityGroup,Container,ContainedName,ShortDesc,UDAs,Extensions,Open.InputSource,...
//! YV110311,Area_1101,Default,,,"Inlet valve tank 1",<UDAInfo>...</UDAInfo>,<ExtensionInfo>...,PLC01.Fast.DB110,X0.0,...
//! ```
//!
//! AVEVA cannot export template definitions as CSV (an `.aaPKG` is a closed binary
//! format), but every instance row carries the definition of its template's attributes
//! (the `UDAs` and `Extensions` columns) plus the configured values. From all instances
//! of one template this crate rebuilds a Skipper template:
//!
//! * attributes with data type, unit, description, access, historisation and deadband;
//! * S7 I/O references (`PLC01.Fast.DB110,REAL4`, `DB110.DBD4`, `M10.3`, ...) turned into
//!   an address *pattern* with `{db}` / `{base}` parameters when the instances follow a
//!   regular layout, and into per-instance overrides where they do not;
//! * limit alarms (`Hi`, `HiHi`, `Lo`, `LoLo`) and discrete alarms, with per-instance
//!   overrides when limits differ;
//! * the containment / area hierarchy as Skipper parents, with ISA-88/95 levels.
//!
//! [`dump::parse`] reads the file, [`convert::convert`] produces Skipper objects plus a
//! [`convert::Report`] of everything that could not be mapped one to one.

pub mod convert;
pub mod dump;
pub mod item;
pub mod templates;

pub use convert::{convert, Conversion, DeviceMap, Options, Report, StepTextHint};
pub use dump::{parse, parse_many, Dump, DumpError, Section};
