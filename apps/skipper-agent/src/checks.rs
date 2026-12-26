//! From readings to events: a service that stopped and why, a disk that fills up.
//! Each check has a level; an event is written when the level changes, not every round.

use crate::services::Unit;
use serde_json::json;
use skipper_monitor::{Event, Health, Severity};
use std::collections::HashMap;

/// Events for units that went down, came up or restarted since the previous round.
pub fn units(before: Option<&HashMap<String, Unit>>, now: &[Unit]) -> Vec<Event> {
    let mut out = Vec::new();
    for u in now {
        let comp = format!("service:{}", u.unit.trim_end_matches(".service"));
        let up = u.active == "active";
        let prev = before.and_then(|b| b.get(&u.unit));
        let params = json!({ "unit": u.unit, "result": u.result, "exit_status": u.exit_status, "restarts": u.restarts });
        match prev {
            None if !up => out.push(down(&comp, u, params)),
            None => {}
            Some(p) if p.active == "active" && !up => out.push(down(&comp, u, params)),
            Some(p) if p.active != "active" && up => out.push(
                Event::new(
                    &comp,
                    "service_up",
                    Severity::Info,
                    format!("{} runs again", u.unit),
                )
                .params(params),
            ),
            Some(p) if up && p.pid != 0 && u.pid != p.pid => {
                let crashed = u.restarts > p.restarts;
                let cause = if crashed {
                    cause_of(&u.result)
                } else {
                    "restarted"
                };
                let sev = if crashed {
                    Severity::Warning
                } else {
                    Severity::Info
                };
                out.push(
                    Event::new(
                        &comp,
                        "service_restart",
                        sev,
                        format!("{} was restarted ({cause})", u.unit),
                    )
                    .cause(cause)
                    .params(params),
                );
            }
            _ => {}
        }
    }
    out
}

fn cause_of(result: &str) -> &'static str {
    match result {
        "exit-code" => "exit-code",
        "signal" => "signal",
        "core-dump" => "core-dump",
        "oom-kill" => "oom-kill",
        "timeout" => "timeout",
        "watchdog" => "watchdog",
        "start-limit-hit" => "start-limit-hit",
        "success" => "stopped",
        _ => "unknown",
    }
}

fn down(comp: &str, u: &Unit, params: serde_json::Value) -> Event {
    let (cause, sev) = if u.active == "missing" {
        ("missing", Severity::Error)
    } else if u.result == "success" && u.active == "inactive" {
        ("stopped", Severity::Warning)
    } else {
        (cause_of(&u.result), Severity::Error)
    };
    Event::new(
        comp,
        "service_down",
        sev,
        format!("{} does not run ({cause})", u.unit),
    )
    .cause(cause)
    .params(params)
}

/// The MQTT broker on this VM cannot be read.
pub fn broker_silent(level: u8, error: &str) -> Event {
    let text = format!("the MQTT broker on this VM does not answer: {error}");
    Event::new("service:mosquitto", "broker", severity(level), text)
        .cause(skipper_monitor::cause::classify(error))
        .details(json!({ "error": error }))
}

pub fn broker_back() -> Event {
    let text = "the MQTT broker on this VM answers again";
    Event::new("service:mosquitto", "broker", Severity::Info, text).cause("cleared")
}

/// How full the connections of a database are. The last few are kept for its administrator.
pub fn connections_level(now: f64, max: f64) -> u8 {
    let pct = if max > 0.0 { now / max * 100.0 } else { 0.0 };
    u8::from(pct >= 80.0) + u8::from(pct >= 95.0)
}

pub fn connections(level: u8, now: f64, max: f64) -> Event {
    let text = format!("PostgreSQL on this VM: {now} of {max} connections in use");
    Event::new("service:postgresql", "connections", severity(level), text)
        .cause(if level == 0 {
            "cleared"
        } else {
            "connections_high"
        })
        .params(json!({ "now": now, "max": max }))
}

/// Level of one check: 0 fine, 1 warning, 2 fault.
#[derive(Default)]
pub struct Levels {
    levels: HashMap<String, u8>,
}

impl Levels {
    /// Record the level of `key`; returns an event when it changed.
    pub fn set(&mut self, key: &str, level: u8, make: impl FnOnce(u8) -> Event) -> Option<Event> {
        let old = self.levels.insert(key.to_string(), level).unwrap_or(0);
        (old != level).then(|| make(level))
    }

    pub fn health(&self) -> Health {
        match self.levels.values().copied().max().unwrap_or(0) {
            0 => Health::Ok,
            1 => Health::Degraded,
            _ => Health::Fault,
        }
    }

    /// Checks that are not fine, for the page.
    pub fn problems(&self) -> Vec<String> {
        let mut v: Vec<String> = self
            .levels
            .iter()
            .filter(|(_, l)| **l > 0)
            .map(|(k, _)| k.clone())
            .collect();
        v.sort();
        v
    }

    /// How bad each check is, for the system alarms; 0 is fine.
    pub fn levels(&self) -> std::collections::BTreeMap<&str, u8> {
        self.levels.iter().map(|(k, l)| (k.as_str(), *l)).collect()
    }
}

pub fn severity(level: u8) -> Severity {
    match level {
        0 => Severity::Info,
        1 => Severity::Warning,
        _ => Severity::Error,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unit(active: &str, result: &str, pid: u64, restarts: u64) -> Unit {
        Unit {
            unit: "skipper-runtime.service".into(),
            active: active.into(),
            result: result.into(),
            pid,
            restarts,
            ..Default::default()
        }
    }

    fn map(u: Unit) -> HashMap<String, Unit> {
        HashMap::from([(u.unit.clone(), u)])
    }

    #[test]
    fn crash_restart_and_stop() {
        let before = map(unit("active", "success", 10, 0));
        let e = units(Some(&before), &[unit("active", "signal", 11, 1)]);
        assert_eq!(e[0].kind, "service_restart");
        assert_eq!(e[0].cause.as_deref(), Some("signal"));
        let e = units(Some(&before), &[unit("active", "success", 12, 0)]);
        assert_eq!(e[0].cause.as_deref(), Some("restarted"));
        let e = units(Some(&before), &[unit("failed", "oom-kill", 0, 0)]);
        assert_eq!(
            (e[0].kind.as_str(), e[0].cause.as_deref()),
            ("service_down", Some("oom-kill"))
        );
        let e = units(Some(&before), &[unit("inactive", "success", 0, 0)]);
        assert_eq!(e[0].severity, Severity::Warning);
        assert!(units(Some(&before), &[unit("active", "success", 10, 0)]).is_empty());
        let e = units(None, &[unit("missing", "", 0, 0)]);
        assert_eq!(e[0].cause.as_deref(), Some("missing"));
    }

    #[test]
    fn connections_run_out() {
        let level = |now| connections_level(now, 100.0);
        assert_eq!((level(79.0), level(80.0), level(95.0)), (0, 1, 2));
        assert_eq!(connections_level(5.0, 0.0), 0);
        assert_eq!(connections(2, 97.0, 100.0).severity, Severity::Error);
    }

    #[test]
    fn levels_only_report_changes() {
        let mut l = Levels::default();
        let mk = |lv| Event::new("x", "disk", severity(lv), "x");
        assert!(l.set("disk:/", 0, mk).is_none());
        assert!(l.set("disk:/", 1, mk).is_some());
        assert!(l.set("disk:/", 1, mk).is_none());
        assert_eq!(l.health(), Health::Degraded);
        assert_eq!(l.problems(), vec!["disk:/".to_string()]);
        assert!(l.set("disk:/", 0, mk).is_some());
        assert_eq!(l.health(), Health::Ok);
    }
}
