use crate::{Quality, Value};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

/// One observation of a tag: value, quality and the time it was read.
///
/// `value` is `None` when the tag never had a good value. When a tag goes bad
/// after having been good, drivers keep the last value so the HMI can show it
/// greyed out.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Sample {
    pub value: Option<Value>,
    pub quality: Quality,
    pub timestamp: DateTime<Utc>,
}

impl Sample {
    pub fn good(value: Value, timestamp: DateTime<Utc>) -> Self {
        Self {
            value: Some(value),
            quality: Quality::Good,
            timestamp,
        }
    }

    pub fn bad(last: Option<Value>, quality: Quality, timestamp: DateTime<Utc>) -> Self {
        Self {
            value: last,
            quality,
            timestamp,
        }
    }
}
