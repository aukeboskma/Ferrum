//! Switches and UPSes in the system monitoring: their state for the page *System* and the
//! system alarms ([`skipper_monitor::network`]), and an event for everything that changes.

use super::{emit, report};
use serde_json::{json, Value as Jv};
use skipper_monitor::network::COMPONENT;
use skipper_monitor::{ComponentReport, Event, Health as Level, Severity};
use skipper_snmp::health::Problem;
use skipper_snmp::Health;
use std::collections::BTreeMap;

/// Report the state this often, and at once when a problem comes or goes.
const EVERY_S: u64 = 10;

#[derive(Default)]
struct Seen {
    problems: Vec<Problem>,
    restarts: u32,
}

#[derive(Default)]
pub struct Network {
    seen: BTreeMap<String, Seen>,
    /// The last report had devices, or there was none yet: then an empty one is needed too.
    listed: Option<bool>,
}

fn same(a: &Problem, b: &Problem) -> bool {
    a.kind == b.kind && a.what == b.what
}

/// What a person reads in the journal; the page has its own sentences.
fn sentence(device: &str, p: &Problem) -> String {
    let more = |s: &str| match s {
        "" => String::new(),
        s => format!(" ({s})"),
    };
    match p.kind {
        "net_silent" => format!("{device} cannot be read over SNMP: {}", p.text),
        "port_down" => format!("port {}{} of {device} is down", p.what, more(&p.text)),
        "on_battery" => format!("{device} runs on its battery{}", more(&p.text)),
        "battery_low" => format!("the battery of {device} is almost empty{}", more(&p.text)),
        _ => format!("{device} reports a fault: {}", p.what),
    }
}

fn event(device: &str, p: &Problem, over: bool) -> Event {
    let (kind, severity, message) = if over {
        let kind = format!("{}_over", p.kind);
        (
            kind,
            Severity::Info,
            format!("over: {}", sentence(device, p)),
        )
    } else {
        let severity = match p.kind {
            "battery_low" => Severity::Critical,
            "port_down" => Severity::Warning,
            _ => Severity::Error,
        };
        (p.kind.to_string(), severity, sentence(device, p))
    };
    let mut e = Event::new(format!("snmp:{device}"), &kind, severity, message)
        .params(json!({ "device": device, "what": p.what, "text": p.text }))
        .object(device);
    if let (Some(c), false) = (p.cause, over) {
        e = e.cause(format!("net_{c}"));
    }
    e
}

/// The events between two readings of a device.
fn changes(device: &str, seen: &mut Seen, h: &Health) -> Vec<Event> {
    let mut out = Vec::new();
    if h.restarts > seen.restarts {
        out.push(
            Event::new(
                format!("snmp:{device}"),
                "net_restarted",
                Severity::Warning,
                format!("{device} started again"),
            )
            .params(json!({ "device": device }))
            .object(device),
        );
    }
    seen.restarts = h.restarts;
    let mut now = h.problems.clone();
    if !h.reachable {
        // The rest is not known, so it is not over either.
        let rest = seen.problems.iter().filter(|p| p.kind != "net_silent");
        now.extend(rest.cloned());
    }
    for p in now
        .iter()
        .filter(|p| !seen.problems.iter().any(|o| same(o, p)))
    {
        out.push(event(device, p, false));
    }
    for p in seen
        .problems
        .iter()
        .filter(|p| !now.iter().any(|n| same(n, p)))
    {
        out.push(event(device, p, true));
    }
    seen.problems = now;
    out
}

impl Network {
    /// Every second; `second` counts them.
    pub fn round(&mut self, second: u64) {
        let states = crate::snmp::states();
        self.seen.retain(|n, _| states.contains_key(n));
        let mut changed = false;
        for (name, h) in states.iter().filter(|(_, h)| h.at.is_some()) {
            let seen = self.seen.entry(name.clone()).or_default();
            for e in changes(name, seen, h) {
                changed = true;
                emit(e);
            }
        }
        let listed = self.listed.replace(!states.is_empty());
        let turn = second.is_multiple_of(EVERY_S) && !states.is_empty();
        if changed || turn || listed != self.listed {
            report(component(&states));
        }
    }
}

fn component(states: &BTreeMap<String, Health>) -> ComponentReport {
    let devices: Vec<Jv> = states
        .iter()
        .map(|(name, h)| {
            let mut v = json!(h);
            v["device"] = json!(name);
            v
        })
        .collect();
    let bad = states.values().filter(|h| !h.problems.is_empty()).count();
    ComponentReport {
        node: skipper_monitor::hostname(),
        component: COMPONENT.into(),
        // A switch without power says nothing about this VM.
        health: Level::Ok,
        summary: format!("SNMP: {} devices, {bad} with a problem", states.len()),
        version: super::version().into(),
        interval_s: EVERY_S as i32,
        data: json!({ "devices": devices }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn health(reachable: bool, kinds: &[(&'static str, &str)]) -> Health {
        let problems = kinds.iter().map(|(kind, what)| Problem {
            kind,
            what: what.to_string(),
            cause: None,
            text: String::new(),
        });
        Health {
            reachable,
            problems: problems.collect(),
            ..Default::default()
        }
    }

    #[test]
    fn an_event_for_what_changes() {
        let mut seen = Seen::default();
        let mut step = |h: Health| -> Vec<String> {
            let e = changes("SW1", &mut seen, &h);
            e.into_iter().map(|e| e.kind).collect()
        };
        assert_eq!(step(health(true, &[("port_down", "P3")])), ["port_down"]);
        assert!(step(health(true, &[("port_down", "P3")])).is_empty());
        // While it is silent nothing is known about the port.
        assert_eq!(step(health(false, &[("net_silent", "")])), ["net_silent"]);
        let back = step(health(true, &[("port_down", "P4")]));
        assert_eq!(back, ["port_down", "net_silent_over", "port_down_over"]);
        let mut h = health(true, &[]);
        h.restarts = 1;
        assert_eq!(step(h), ["net_restarted", "port_down_over"]);
    }
}
