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

    /// Compact numeric code for storage (historian, bus). Stable: never renumber.
    pub fn code(&self) -> i16 {
        match self {
            Quality::Good => 0,
            Quality::Uncertain => 1,
            Quality::Initial => 2,
            Quality::Bad(BadReason::NotConnected) => 10,
            Quality::Bad(BadReason::CommFailure) => 11,
            Quality::Bad(BadReason::DeviceFailure) => 12,
            Quality::Bad(BadReason::ConfigError) => 13,
            Quality::Bad(BadReason::OutOfService) => 14,
        }
    }

    pub fn from_code(code: i16) -> Option<Quality> {
        Some(match code {
            0 => Quality::Good,
            1 => Quality::Uncertain,
            2 => Quality::Initial,
            10 => Quality::Bad(BadReason::NotConnected),
            11 => Quality::Bad(BadReason::CommFailure),
            12 => Quality::Bad(BadReason::DeviceFailure),
            13 => Quality::Bad(BadReason::ConfigError),
            14 => Quality::Bad(BadReason::OutOfService),
            _ => return None,
        })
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_roundtrip() {
        for c in [0, 1, 2, 10, 11, 12, 13, 14] {
            assert_eq!(Quality::from_code(c).map(|q| q.code()), Some(c));
        }
        assert_eq!(Quality::from_code(99), None);
    }
}
