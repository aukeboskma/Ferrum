//! Limits and system alarms, set on the page *System* and stored in `mon_setting`.
//!
//! The agents read the limits from here, so every VM uses the same ones unless a VM has
//! its own. Which system alarms there are, and their priority, is here too.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use tokio_postgres::Client;

/// Highest (least urgent) alarm priority, as in the alarm engine.
pub const MAX_PRIORITY: u16 = 999;

/// When a VM counts as degraded (warning) or in fault (critical).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Limits {
    pub disk_warn_pct: f64,
    pub disk_fault_pct: f64,
    pub memory_warn_pct: f64,
    pub cpu_warn_pct: f64,
    /// How long CPU must stay above the limit before it counts, in seconds.
    pub cpu_warn_after_s: u64,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            disk_warn_pct: 85.0,
            disk_fault_pct: 95.0,
            memory_warn_pct: 90.0,
            cpu_warn_pct: 90.0,
            cpu_warn_after_s: 120,
        }
    }
}

/// The limits of one VM that differ from the general ones.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct LimitsOverride {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub disk_warn_pct: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub disk_fault_pct: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub memory_warn_pct: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cpu_warn_pct: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cpu_warn_after_s: Option<u64>,
}

/// One kind of system alarm.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AlarmSetting {
    pub on: bool,
    /// 1 is the most urgent, as for process alarms.
    pub priority: u16,
}

/// The kinds of system alarm, with whether they are on and their priority at first.
pub const KINDS: &[(&str, bool, u16)] = &[
    // A VM, its agent or the network to it is gone.
    ("node_silent", true, 200),
    // A service that must run on the VM does not.
    ("service_down", true, 300),
    ("disk", true, 600),
    ("disk_full", true, 300),
    ("memory", true, 600),
    ("cpu", true, 700),
    ("clock", true, 700),
    ("postgres", true, 300),
    // Without free connections nothing can log in to the database any more.
    ("connections", true, 300),
    // The MQTT broker does not answer.
    ("broker", true, 400),
    // Another server took over because the active one stopped renewing its lease.
    ("switchover", true, 400),
    // A server stopped reading or running scripts by itself.
    ("fencing", true, 200),
    // The historian keeps samples on disk because its database is away.
    ("buffering", true, 400),
    ("data_lost", true, 250),
    ("script", true, 500),
    // Off at first: a lost PLC is mostly a process matter, mailed with its own topic.
    ("plc_lost", false, 400),
    // Switches and UPSes, see `network`.
    ("net_silent", true, 400),
    ("port_down", true, 500),
    ("on_battery", true, 300),
    ("battery_low", true, 200),
    ("ups_fault", true, 400),
];

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Settings {
    pub limits: Limits,
    /// Per VM name.
    pub nodes: BTreeMap<String, LimitsOverride>,
    /// A VM that reports nothing for this long is gone. At least three reports.
    pub silent_after_s: u64,
    pub alarms: BTreeMap<String, AlarmSetting>,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            limits: Limits::default(),
            nodes: BTreeMap::new(),
            silent_after_s: 60,
            alarms: KINDS
                .iter()
                .map(|(k, on, priority)| {
                    (
                        k.to_string(),
                        AlarmSetting {
                            on: *on,
                            priority: *priority,
                        },
                    )
                })
                .collect(),
        }
    }
}

impl Settings {
    /// The limits that hold for `node`.
    pub fn limits_for(&self, node: &str) -> Limits {
        let mut l = self.limits.clone();
        if let Some(o) = self.nodes.get(node) {
            l.disk_warn_pct = o.disk_warn_pct.unwrap_or(l.disk_warn_pct);
            l.disk_fault_pct = o.disk_fault_pct.unwrap_or(l.disk_fault_pct);
            l.memory_warn_pct = o.memory_warn_pct.unwrap_or(l.memory_warn_pct);
            l.cpu_warn_pct = o.cpu_warn_pct.unwrap_or(l.cpu_warn_pct);
            l.cpu_warn_after_s = o.cpu_warn_after_s.unwrap_or(l.cpu_warn_after_s);
        }
        l
    }

    /// The setting of a kind; a kind added in a later version gets its first setting.
    pub fn alarm(&self, kind: &str) -> AlarmSetting {
        self.alarms.get(kind).copied().unwrap_or_else(|| {
            let (_, on, priority) = KINDS
                .iter()
                .find(|(k, _, _)| *k == kind)
                .copied()
                .unwrap_or(("", true, 500));
            AlarmSetting { on, priority }
        })
    }

    /// Fill in kinds that are missing, so the page shows all of them.
    pub fn complete(mut self) -> Settings {
        for (k, _, _) in KINDS {
            let s = self.alarm(k);
            self.alarms.entry(k.to_string()).or_insert(s);
        }
        self
    }

    /// Why these settings cannot be saved.
    pub fn check(&self) -> Result<(), String> {
        let pct = |name: &str, v: Option<f64>| match v {
            Some(v) if !(1.0..=100.0).contains(&v) => {
                Err(format!("{name} must be between 1 and 100 %"))
            }
            _ => Ok(()),
        };
        let mut all = vec![("", self.limits.clone())];
        all.extend(self.nodes.keys().map(|n| (n.as_str(), self.limits_for(n))));
        for (node, l) in all {
            let at = if node.is_empty() {
                String::new()
            } else {
                format!(" ({node})")
            };
            pct(&format!("disk warning{at}"), Some(l.disk_warn_pct))?;
            pct(&format!("disk fault{at}"), Some(l.disk_fault_pct))?;
            pct(&format!("memory{at}"), Some(l.memory_warn_pct))?;
            pct(&format!("CPU{at}"), Some(l.cpu_warn_pct))?;
            if l.disk_fault_pct < l.disk_warn_pct {
                return Err(format!("disk fault must not be below disk warning{at}"));
            }
            if l.cpu_warn_after_s > 3600 {
                return Err(format!("CPU time{at} must be at most 3600 s"));
            }
        }
        if self.nodes.keys().any(|n| n.is_empty() || n.len() > 100) {
            return Err("a VM needs a name of at most 100 characters".into());
        }
        if !(10..=3600).contains(&self.silent_after_s) {
            return Err("a VM is gone after 10 to 3600 s".into());
        }
        for (k, a) in &self.alarms {
            if !KINDS.iter().any(|(x, _, _)| x == k) {
                return Err(format!("unknown system alarm {k}"));
            }
            if !(1..=MAX_PRIORITY).contains(&a.priority) {
                return Err(format!("priority of {k} must be 1 to {MAX_PRIORITY}"));
            }
        }
        Ok(())
    }
}

/// The settings as stored, or the first settings when nobody saved any yet.
pub async fn load(c: &Client) -> Result<Settings, tokio_postgres::Error> {
    let row = c
        .query_opt("SELECT value FROM mon_setting WHERE name = 'system'", &[])
        .await?;
    let s = row
        .and_then(|r| serde_json::from_value::<Settings>(r.get(0)).ok())
        .unwrap_or_default();
    Ok(s.complete())
}

/// Who changed the settings last, and when.
pub async fn changed(
    c: &Client,
) -> Result<Option<(String, chrono::DateTime<chrono::Utc>)>, tokio_postgres::Error> {
    Ok(c.query_opt(
        "SELECT changed_by, changed_at FROM mon_setting WHERE name = 'system'",
        &[],
    )
    .await?
    .map(|r| (r.get(0), r.get(1))))
}

pub async fn save(c: &Client, s: &Settings, by: &str) -> Result<(), tokio_postgres::Error> {
    let value = serde_json::to_value(s).unwrap_or_default();
    c.execute(
        "INSERT INTO mon_setting (name, value, changed_by) VALUES ('system', $1, $2)
         ON CONFLICT (name) DO UPDATE SET value = $1, changed_by = $2, changed_at = now()",
        &[&value, &by],
    )
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_vm_can_have_its_own_limits() {
        let mut s = Settings::default();
        s.nodes.insert(
            "hist-1".into(),
            LimitsOverride {
                disk_warn_pct: Some(70.0),
                ..Default::default()
            },
        );
        assert_eq!(s.limits_for("hist-1").disk_warn_pct, 70.0);
        assert_eq!(s.limits_for("hist-1").disk_fault_pct, 95.0);
        assert_eq!(s.limits_for("plc-1a").disk_warn_pct, 85.0);
        assert!(s.check().is_ok());
    }

    #[test]
    fn settings_are_checked() {
        let mut s = Settings::default();
        s.limits.disk_fault_pct = 80.0;
        assert!(s.check().is_err());
        let mut s = Settings::default();
        s.alarms.insert(
            "cpu".into(),
            AlarmSetting {
                on: true,
                priority: 0,
            },
        );
        assert!(s.check().is_err());
        let mut s = Settings::default();
        s.nodes.insert(
            "x".into(),
            LimitsOverride {
                memory_warn_pct: Some(120.0),
                ..Default::default()
            },
        );
        assert!(s.check().is_err());
    }

    #[test]
    fn old_settings_get_new_kinds() {
        let s: Settings = serde_json::from_value(
            serde_json::json!({ "alarms": { "cpu": { "on": false, "priority": 900 } } }),
        )
        .expect("settings");
        let s = s.complete();
        assert!(!s.alarm("cpu").on);
        assert_eq!(s.alarm("node_silent").priority, 200);
        assert_eq!(s.alarms.len(), KINDS.len());
    }
}
