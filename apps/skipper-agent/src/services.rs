//! State of the systemd units that must run on this VM, with one `systemctl show` per
//! round. CPU, memory and tasks come from the unit's cgroup, so the Python processes of
//! the script host count with the runtime.

use serde::Serialize;
use std::collections::HashMap;
use std::time::Instant;

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Unit {
    pub unit: String,
    pub active: String,
    pub sub: String,
    /// `success`, `exit-code`, `signal`, `core-dump`, `oom-kill`, `timeout`, `watchdog`, ...
    pub result: String,
    pub restarts: u64,
    pub pid: u64,
    pub exit_status: Option<i64>,
    pub since: Option<String>,
    pub mem_mb: Option<f64>,
    pub cpu_pct: Option<f64>,
    pub tasks: Option<u64>,
    #[serde(skip)]
    pub cpu_ns: Option<u64>,
}

/// Parse the output of `systemctl show --property=... a b c`: blocks separated by an empty line.
pub fn parse(text: &str) -> Vec<Unit> {
    let num = |v: &str| v.parse::<u64>().ok().filter(|n| *n != u64::MAX);
    text.split("\n\n")
        .filter(|b| !b.trim().is_empty())
        .map(|block| {
            let kv: HashMap<&str, &str> = block.lines().filter_map(|l| l.split_once('=')).collect();
            let get = |k: &str| kv.get(k).copied().unwrap_or_default();
            Unit {
                unit: get("Id").to_string(),
                active: get("ActiveState").to_string(),
                sub: get("SubState").to_string(),
                result: get("Result").to_string(),
                restarts: num(get("NRestarts")).unwrap_or(0),
                pid: num(get("MainPID")).unwrap_or(0),
                exit_status: get("ExecMainStatus").parse().ok(),
                since: Some(get("ActiveEnterTimestamp").to_string()).filter(|s| !s.is_empty()),
                mem_mb: num(get("MemoryCurrent")).map(|b| b as f64 / 1_048_576.0),
                cpu_pct: None,
                tasks: num(get("TasksCurrent")),
                cpu_ns: num(get("CPUUsageNSec")),
            }
        })
        .collect()
}

pub struct Services {
    units: Vec<String>,
    last: Option<(Instant, HashMap<String, Unit>)>,
}

impl Services {
    pub fn new(units: Vec<String>) -> Services {
        let units = units
            .into_iter()
            .map(|u| {
                if u.contains('.') {
                    u
                } else {
                    format!("{u}.service")
                }
            })
            .collect();
        Services { units, last: None }
    }

    /// Current state, and the previous one to compare with.
    pub async fn read(&mut self) -> (Vec<Unit>, Option<HashMap<String, Unit>>) {
        if self.units.is_empty() {
            return (Vec::new(), None);
        }
        let out = tokio::process::Command::new("systemctl")
            .arg("show")
            .arg("--property=Id,ActiveState,SubState,Result,NRestarts,MainPID,ExecMainStatus,ActiveEnterTimestamp,MemoryCurrent,CPUUsageNSec,TasksCurrent")
            .args(&self.units)
            .output()
            .await;
        let now = Instant::now();
        let mut units = match out {
            Ok(o) => parse(&String::from_utf8_lossy(&o.stdout)),
            Err(e) => {
                tracing::warn!(error = %e, "cannot run systemctl");
                Vec::new()
            }
        };
        // A unit that systemd does not know is reported as missing, not left out.
        for name in &self.units {
            if !units.iter().any(|u| &u.unit == name) {
                units.push(Unit {
                    unit: name.clone(),
                    active: "missing".into(),
                    ..Default::default()
                });
            }
        }
        let previous = self.last.take();
        if let Some((t, before)) = &previous {
            let secs = now.duration_since(*t).as_secs_f64().max(0.001);
            for u in &mut units {
                if let (Some(a), Some(b)) = (u.cpu_ns, before.get(&u.unit).and_then(|p| p.cpu_ns)) {
                    if a >= b {
                        u.cpu_pct = Some((a - b) as f64 / 1e9 / secs * 100.0);
                    }
                }
            }
        }
        self.last = Some((
            now,
            units.iter().map(|u| (u.unit.clone(), u.clone())).collect(),
        ));
        (units, previous.map(|p| p.1))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_blocks() {
        let text = "Id=skipper-runtime.service\nActiveState=active\nSubState=running\nResult=success\nNRestarts=2\nMainPID=812\nExecMainStatus=0\nActiveEnterTimestamp=Wed 2026-12-23 10:00:01 CET\nMemoryCurrent=104857600\nCPUUsageNSec=5000000000\nTasksCurrent=18\n\nId=postgresql.service\nActiveState=failed\nSubState=failed\nResult=oom-kill\nNRestarts=0\nMainPID=0\nExecMainStatus=9\nActiveEnterTimestamp=\nMemoryCurrent=[not set]\nCPUUsageNSec=18446744073709551615\nTasksCurrent=[not set]\n";
        let u = parse(text);
        assert_eq!(u.len(), 2);
        assert_eq!(u[0].unit, "skipper-runtime.service");
        assert_eq!(u[0].restarts, 2);
        assert_eq!(u[0].mem_mb, Some(100.0));
        assert_eq!(u[1].result, "oom-kill");
        assert_eq!(u[1].mem_mb, None);
        assert_eq!(u[1].since, None);
    }
}
