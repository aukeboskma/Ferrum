//! # skipper-monitor
//!
//! Central system monitoring. Every VM runs `skipper-agent` (machine figures, services) and
//! every Skipper process reports its own health and **events with their cause**: a
//! switch-over and why, the start and end of buffering and why, a script error with the
//! line that failed. All of it goes to one database, `skipper_monitor`, and from there to
//! the page *System* of every runtime.
//!
//! * [`schema`] creates the tables.
//! * [`Sink`] writes in the background and buffers on disk while the database is away, so
//!   the events of an outage arrive afterwards instead of being lost.
//! * [`logs`] keeps the technical logs of all VMs together.
//! * [`read`] answers the page.
//! * [`cause`] turns error texts into a cause that a person understands.

pub mod alarms;
pub mod cause;
pub mod engines;
pub mod logs;
pub mod network;
pub mod read;
pub mod schema;
pub mod settings;
pub mod sink;

pub use sink::{Sink, SinkConfig, SinkStatus};

use chrono::{DateTime, DurationRound, TimeDelta, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value as Json;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    Info,
    Warning,
    Error,
    Critical,
}

impl Severity {
    pub fn as_str(self) -> &'static str {
        match self {
            Severity::Info => "info",
            Severity::Warning => "warning",
            Severity::Error => "error",
            Severity::Critical => "critical",
        }
    }
}

/// One thing that happened, with what, why, the effect and what to do.
///
/// `kind` and `cause` are fixed codes: the page turns them into a sentence in the reader's
/// language with `params` (keys `system.kind.<kind>` and `system.cause.<cause>`).
/// `message` says the same in English, for the journal and when the page has no text.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Event {
    pub ts: DateTime<Utc>,
    pub node: String,
    /// `runtime`, `historian`, `plc:PLC1`, `script:TA100100.Dosing`, `service:skipper-runtime`, ...
    pub component: String,
    pub kind: String,
    pub severity: Severity,
    pub cause: Option<String>,
    pub message: String,
    pub params: Json,
    /// Traceback, the last lease renewals before a switch-over, counters, raw error text.
    pub details: Json,
    /// Pair, object instance or PLC the event is about.
    pub object: Option<String>,
    /// Set for messages that can repeat: one row per hour with a count instead of one per time.
    pub fingerprint: Option<String>,
    pub count: u32,
}

impl Event {
    pub fn new(
        component: impl Into<String>,
        kind: &str,
        severity: Severity,
        message: impl Into<String>,
    ) -> Event {
        Event {
            ts: Utc::now(),
            node: hostname(),
            component: component.into(),
            kind: kind.to_string(),
            severity,
            cause: None,
            message: message.into(),
            params: Json::Object(Default::default()),
            details: Json::Object(Default::default()),
            object: None,
            fingerprint: None,
            count: 1,
        }
    }

    pub fn cause(mut self, cause: impl Into<String>) -> Event {
        self.cause = Some(cause.into());
        self
    }

    /// Values for the sentence on the page, e.g. `{"holder": "plc-1a", "ms": 2600}`.
    pub fn params(mut self, params: Json) -> Event {
        self.params = params;
        self
    }

    pub fn details(mut self, details: Json) -> Event {
        self.details = details;
        self
    }

    pub fn object(mut self, object: impl Into<String>) -> Event {
        self.object = Some(object.into());
        self
    }

    /// Mark the event as one that can repeat; equal fingerprints within an hour are counted.
    pub fn repeats(mut self, fingerprint: impl Into<String>) -> Event {
        self.fingerprint = Some(fingerprint.into());
        self
    }

    /// Hour the event is counted in when it repeats.
    pub fn bucket(&self) -> Option<DateTime<Utc>> {
        self.fingerprint.as_ref()?;
        self.ts.duration_trunc(TimeDelta::hours(1)).ok()
    }

    /// Also write it to the journal, at the level that fits. A repeating event is written
    /// at most once a minute: the database counts every time, the journal need not.
    pub fn log(&self) {
        if let Some(f) = &self.fingerprint {
            static LAST: std::sync::Mutex<
                Option<std::collections::HashMap<String, std::time::Instant>>,
            > = std::sync::Mutex::new(None);
            let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
            let map = last.get_or_insert_with(Default::default);
            let now = std::time::Instant::now();
            if map
                .get(f)
                .is_some_and(|t| now.duration_since(*t) < std::time::Duration::from_secs(60))
            {
                return;
            }
            if map.len() > 10_000 {
                map.clear();
            }
            map.insert(f.clone(), now);
        }
        let (c, k, m) = (&self.component, &self.kind, &self.message);
        match self.severity {
            Severity::Info => tracing::info!(component = %c, kind = %k, cause = ?self.cause, "{m}"),
            Severity::Warning => {
                tracing::warn!(component = %c, kind = %k, cause = ?self.cause, "{m}")
            }
            _ => tracing::error!(component = %c, kind = %k, cause = ?self.cause, "{m}"),
        }
    }
}

/// Latest health of one Skipper process.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Health {
    Ok,
    Degraded,
    Fault,
}

impl Health {
    pub fn as_str(self) -> &'static str {
        match self {
            Health::Ok => "ok",
            Health::Degraded => "degraded",
            Health::Fault => "fault",
        }
    }

    pub fn worst(self, other: Health) -> Health {
        if other as u8 > self as u8 {
            other
        } else {
            self
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ComponentReport {
    pub node: String,
    pub component: String,
    pub health: Health,
    /// One line in plain words, e.g. "active; 12 of 12 PLCs connected; historian writes".
    pub summary: String,
    pub version: String,
    pub interval_s: i32,
    pub data: Json,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct NodeReport {
    pub node: String,
    pub role: String,
    pub version: String,
    pub interval_s: i32,
    pub data: Json,
}

/// Machine figures of one VM at one moment.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SampleRow {
    pub node: String,
    pub ts: DateTime<Utc>,
    pub data: Json,
    /// Per-minute average instead of a single reading.
    pub minute: bool,
}

/// Name of this VM, as `skipper-node` set it. The same name in every process on it.
/// `SKIPPER_MONITOR_NODE` overrides it (several test runtimes on one machine).
pub fn hostname() -> String {
    std::env::var("SKIPPER_MONITOR_NODE")
        .ok()
        .filter(|s| !s.is_empty())
        .or_else(|| std::fs::read_to_string("/proc/sys/kernel/hostname").ok())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .or_else(|| std::env::var("HOSTNAME").ok())
        .unwrap_or_else(|| "local".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repeating_events_share_an_hour() {
        let mut a = Event::new("script:X", "script_error", Severity::Warning, "x").repeats("f");
        a.ts = "2026-12-23T10:59:59Z".parse().expect("test value");
        let mut b = a.clone();
        b.ts = "2026-12-23T10:00:00Z".parse().expect("test value");
        assert_eq!(a.bucket(), b.bucket());
        let c = Event::new("runtime", "switchover", Severity::Error, "x");
        assert_eq!(c.bucket(), None);
    }

    #[test]
    fn worst_health_wins() {
        assert_eq!(Health::Ok.worst(Health::Fault), Health::Fault);
        assert_eq!(Health::Degraded.worst(Health::Ok), Health::Degraded);
    }
}
