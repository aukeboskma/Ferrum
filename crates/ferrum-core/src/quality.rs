use serde::{Deserialize, Serialize};
use std::fmt;

/// Why a value is bad. Kept small on purpose: the reason is shown to operators
/// and logged, so every variant must mean something on the plant floor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BadReason {
    /// No connection to the device (yet).
    NotConnected,
    /// The connection broke while reading.
    CommFailure,
    /// The device answered, but rejected this item (wrong address, DB missing, ...).
    DeviceFailure,
    /// The tag configuration is invalid.
    ConfigError,
    /// The tag or its device is switched off by an engineer.
    OutOfService,
}

/// Quality of a value, modelled after OPC.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(tag = "status", content = "reason", rename_all = "snake_case")]
pub enum Quality {
    Good,
    /// The value is the last known good value; the source is currently not delivering.
    Uncertain,
    Bad(BadReason),
    /// Nothing has been read yet.
    #[default]
    Initial,
}

impl Quality {
    pub fn is_good(&self) -> bool {
        matches!(self, Quality::Good)
    }
}

impl fmt::Display for Quality {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Quality::Good => f.write_str("good"),
            Quality::Uncertain => f.write_str("uncertain"),
            Quality::Initial => f.write_str("initial"),
            Quality::Bad(r) => write!(f, "bad ({r:?})"),
        }
    }
}
