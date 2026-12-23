//! Core types shared by every Skipper component.
//!
//! * [`Value`] and [`DataType`]: process values as they travel from a driver
//!   through the engine to the historian and the HMI.
//! * [`Quality`]: whether a value can be trusted (OPC-style good/uncertain/bad).
//! * [`Sample`]: a value with its quality and timestamp.
//! * [`version`]: Semantic Versioning helpers for the product and for objects.
//! * [`i18n`]: translatable texts (base text plus translations per language).

pub mod alarm;
pub mod i18n;
pub mod quality;
pub mod sample;
pub mod value;
pub mod version;

pub use quality::{BadReason, Quality};
pub use sample::Sample;
pub use value::{DataType, Value};
