//! Decides which changes go to the historian: only historized tags, and for tags with a
//! deadband only changes of at least that size. A change inside the deadband is still
//! stored once the last stored sample is older than the maximum interval, and a quality
//! change is always stored.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use chrono::{DateTime, Utc};
use skipper_core::{Quality, Sample};

/// Historized tags with their deadband (`None` = every change). `None` as a whole = log all.
pub type LogSet = Option<Arc<HashMap<Arc<str>, Option<f64>>>>;

pub struct LogFilter {
    tags: LogSet,
    max_interval: Duration,
    last: HashMap<Arc<str>, (Option<f64>, Quality, DateTime<Utc>)>,
    pub stored: u64,
    pub suppressed: u64,
}

impl LogFilter {
    pub fn new(tags: LogSet, max_interval: Duration) -> Self {
        Self {
            tags,
            max_interval,
            last: HashMap::new(),
            stored: 0,
            suppressed: 0,
        }
    }

    pub fn pass(&mut self, tag: &Arc<str>, s: &Sample) -> bool {
        let deadband = match &self.tags {
            None => None,
            Some(m) => match m.get(tag) {
                None => return false, // not historized
                Some(d) => *d,
            },
        };
        let Some(db) = deadband else {
            self.stored += 1;
            return true;
        };
        let v = s.value.as_ref().and_then(|v| v.as_f64());
        let keep = match (self.last.get(tag), v) {
            (Some((Some(lv), q, ts)), Some(v)) => {
                *q != s.quality
                    || (v - lv).abs() >= db
                    || (s.timestamp - *ts)
                        .to_std()
                        .is_ok_and(|d| d >= self.max_interval)
            }
            _ => true,
        };
        if keep {
            self.last.insert(tag.clone(), (v, s.quality, s.timestamp));
            self.stored += 1;
        } else {
            self.suppressed += 1;
        }
        keep
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use skipper_core::Value;

    fn at(secs: i64, v: f32) -> Sample {
        let t = DateTime::from_timestamp(1_700_000_000 + secs, 0).unwrap_or_default();
        Sample::good(Value::Real(v), t)
    }

    #[test]
    fn deadband_and_max_interval() {
        let tag: Arc<str> = Arc::from("T.PV");
        let other: Arc<str> = Arc::from("T.Other");
        let set: HashMap<Arc<str>, Option<f64>> = [(tag.clone(), Some(0.5))].into_iter().collect();
        let mut f = LogFilter::new(Some(Arc::new(set)), Duration::from_secs(60));
        assert!(f.pass(&tag, &at(0, 10.0))); // first value
        assert!(!f.pass(&tag, &at(1, 10.3))); // inside deadband
        assert!(!f.pass(&tag, &at(2, 9.6)));
        assert!(f.pass(&tag, &at(3, 10.6))); // 0.6 from the stored 10.0
        assert!(!f.pass(&tag, &at(4, 10.7)));
        assert!(f.pass(&tag, &at(70, 10.8))); // max interval passed
        let mut bad = at(71, 10.8);
        bad.quality = Quality::Bad(skipper_core::quality::BadReason::NotConnected);
        assert!(f.pass(&tag, &bad)); // quality change
        assert!(!f.pass(&other, &at(72, 1.0))); // not historized
        assert_eq!((f.stored, f.suppressed), (4, 3));
    }

    #[test]
    fn no_set_logs_everything() {
        let mut f = LogFilter::new(None, Duration::from_secs(60));
        let tag: Arc<str> = Arc::from("X");
        assert!(f.pass(&tag, &at(0, 1.0)) && f.pass(&tag, &at(1, 1.0001)));
    }
}
