//! DEXPI 2.0 import for Skipper.
//!
//! P&IDs (via the AutoCAD-to-DEXPI conversion) describe which equipment, instruments and
//! valves exist and where. This crate reads that into an [`Inventory`] and, with a
//! [`Mapping`], proposes Skipper instances in the ISA-95 hierarchy. PLC addresses are not
//! on a P&ID; the engineer adds them to the proposed instances.

pub mod inventory;
pub mod mapping;

pub use inventory::{DexpiError, Instrument, Inventory, Item};
pub use mapping::{Hierarchy, ImportPlan, Mapping, MappingError};
