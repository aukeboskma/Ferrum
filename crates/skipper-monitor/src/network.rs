//! Switches and UPSes among the system alarms.
//!
//! The runtime that reads them (over SNMP) reports their state in `mon_component`,
//! component [`COMPONENT`]. The alarms follow that state, as those of a VM follow the report
//! of its agent: another runtime that takes over reading goes on with the same alarms. In
//! `mon_alarm` the name of the device takes the place of the VM.

use crate::alarms::{want, Current, Step};
use crate::settings::Settings;
use serde_json::{json, Value as Json};
use std::collections::{HashMap, HashSet};
use tokio_postgres::Client;

pub const COMPONENT: &str = "network";

/// The kinds of system alarm that come from here.
pub const KINDS: &[&str] = &[
    "net_silent",
    "port_down",
    "on_battery",
    "battery_low",
    "ups_fault",
];

/// The latest report of a runtime.
#[derive(Debug, Clone)]
pub struct Report {
    pub age_s: f64,
    pub interval_s: i32,
    pub data: Json,
}

/// What an alarm is about: `port_down:P3`, `on_battery`.
fn key(kind: &str, what: &str) -> String {
    match what {
        "" => kind.to_string(),
        w => format!("{kind}:{w}"),
    }
}

/// Decide what changes.
pub fn plan(s: &Settings, reports: &[Report], current: &[Current]) -> Vec<Step> {
    // After a switch-over the old report still has the device: the newest one counts.
    let mut devices: HashMap<&str, (&Report, &Json)> = HashMap::new();
    for r in reports {
        for d in r.data["devices"].as_array().into_iter().flatten() {
            let Some(name) = d["device"].as_str() else {
                continue;
            };
            let newest = devices.get(name).is_none_or(|(o, _)| r.age_s < o.age_s);
            if newest {
                devices.insert(name, (r, d));
            }
        }
    }
    let mut steps = Vec::new();
    let mut wanted: HashSet<(String, String)> = HashSet::new();
    let fresh = |r: &Report| r.age_s <= 3.0 * f64::from(r.interval_s.max(1)) + 5.0;
    // Not read yet, by a runtime that just started: nothing is known.
    let known = |d: &Json| !d["at"].is_null();
    for (name, (r, d)) in &devices {
        if !fresh(r) || !known(d) {
            continue;
        }
        for p in d["problems"].as_array().into_iter().flatten() {
            let kind = p["kind"].as_str().unwrap_or_default();
            if !KINDS.contains(&kind) {
                continue;
            }
            let (what, text) = (
                p["what"].as_str().unwrap_or_default(),
                p["text"].as_str().unwrap_or_default(),
            );
            let params = json!({
                "what": match (kind, text) {
                    ("port_down", t) if !t.is_empty() => format!("{what} ({t})"),
                    _ => what.to_string(),
                },
                // Behind the sentence, where there is something to say.
                "text": if text.is_empty() { String::new() } else { format!(" ({text})") },
                "cause": p["cause"],
            });
            if let Some(w) = want(s, name, key(kind, what), kind, params) {
                wanted.insert((w.node.clone(), w.what.clone()));
                steps.push(Step::Raise(w));
            }
        }
    }
    for c in current.iter().filter(|c| KINDS.contains(&c.kind.as_str())) {
        let over = match devices.get(c.node.as_str()) {
            // Nobody reads it any more.
            None => true,
            Some((r, d)) => {
                let silent = d["reachable"] == json!(false) && c.kind != "net_silent";
                // Of a silent device nothing is known: its alarms stay as they are.
                fresh(r)
                    && known(d)
                    && (!silent || !s.alarm(&c.kind).on)
                    && !wanted.contains(&(c.node.clone(), c.what.clone()))
            }
        };
        if over {
            steps.push(Step::Clear {
                node: c.node.clone(),
                what: c.what.clone(),
            });
        }
    }
    steps
}

pub async fn reports(c: &Client) -> Result<Vec<Report>, tokio_postgres::Error> {
    let rows = c
        .query(
            "SELECT extract(epoch FROM now() - reported_at)::float8, interval_s, data
               FROM mon_component WHERE component = $1",
            &[&COMPONENT],
        )
        .await?;
    Ok(rows
        .iter()
        .map(|r| Report {
            age_s: r.get(0),
            interval_s: r.get(1),
            data: r.get(2),
        })
        .collect())
}

/// Delete old history: the agents only do that for their own VM.
pub async fn purge(c: &Client, days: i32) -> Result<(), tokio_postgres::Error> {
    c.execute(
        "DELETE FROM mon_alarm_event WHERE kind = ANY($1) AND ts < now() - make_interval(days => $2)",
        &[&KINDS, &days],
    )
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn report(age_s: f64, devices: Json) -> Report {
        Report {
            age_s,
            interval_s: 10,
            data: json!({ "devices": devices }),
        }
    }

    fn switch(reachable: bool, problems: Json) -> Json {
        json!([{ "device": "SW1", "at": "2026-12-24T08:00:00Z", "reachable": reachable, "problems": problems }])
    }

    fn port() -> Json {
        json!([{ "kind": "port_down", "what": "P3", "text": "PLC1", "cause": null }])
    }

    fn silent() -> Json {
        json!([{ "kind": "net_silent", "what": "", "text": "timeout", "cause": "silent" }])
    }

    fn now(kind: &str, what: &str) -> Current {
        Current {
            node: "SW1".into(),
            what: what.into(),
            kind: kind.into(),
        }
    }

    #[test]
    fn alarms_follow_the_state() {
        let s = Settings::default();
        let steps = plan(&s, &[report(1.0, switch(true, port()))], &[]);
        let [Step::Raise(w)] = steps.as_slice() else {
            panic!("{steps:?}")
        };
        assert_eq!((w.node.as_str(), w.what.as_str()), ("SW1", "port_down:P3"));
        assert_eq!(
            (w.params["what"].as_str(), w.priority),
            (Some("P3 (PLC1)"), 500)
        );

        let there = [now("port_down", "port_down:P3")];
        let clear = |s: &Settings, r: &[Report]| {
            let steps = plan(s, r, &there);
            steps.iter().any(|s| matches!(s, Step::Clear { .. }))
        };
        assert!(!clear(&s, &[report(1.0, switch(true, port()))]));
        assert!(clear(&s, &[report(1.0, switch(true, json!([])))]));
        // Silent, an old report, or not read yet: not known, so it stays.
        assert!(!clear(&s, &[report(1.0, switch(false, silent()))]));
        assert!(!clear(&s, &[report(90.0, switch(true, json!([])))]));
        assert!(!clear(
            &s,
            &[report(1.0, json!([{ "device": "SW1", "at": null }]))]
        ));
        // Another runtime reads it now.
        let both = [
            report(20.0, switch(true, json!([]))),
            report(2.0, switch(true, port())),
        ];
        assert!(!clear(&s, &both));
        // No longer read at all, or switched off on the page.
        assert!(clear(&s, &[report(1.0, json!([]))]));
        let mut off = Settings::default();
        if let Some(a) = off.alarms.get_mut("port_down") {
            a.on = false;
        }
        assert!(clear(&off, &[report(1.0, switch(true, port()))]));
    }

    #[test]
    fn a_silent_device_that_answers_again() {
        let s = Settings::default();
        let steps = plan(
            &s,
            &[report(1.0, switch(true, json!([])))],
            &[now("net_silent", "net_silent"), now("cpu", "cpu")],
        );
        assert_eq!(
            steps,
            [Step::Clear {
                node: "SW1".into(),
                what: "net_silent".into()
            }],
            "and nothing that is not from here"
        );
    }
}
