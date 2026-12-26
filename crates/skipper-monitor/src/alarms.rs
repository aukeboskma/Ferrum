//! System alarms: what the agents and the runtimes report, as alarms in the alarm list.
//!
//! One runtime at a time evaluates them (the holder of the lease `system-alarms` in
//! `mon_lease`), so an alarm is raised once, however many servers there are. The alarms
//! are in `mon_alarm`; every runtime shows them in its alarm list and any of them can
//! acknowledge one. They follow the same states as process alarms:
//!
//! * a condition (a full disk, a stopped service, a silent VM) is active for as long as it
//!   lasts and then waits for an acknowledgement;
//! * a moment (a switch-over, a script error, a fencing) comes in and is over at once; it
//!   stays in the list until somebody acknowledges it, with a count when it repeats.
//!
//! [`plan`] decides, without a database; [`apply`] writes the decision in one transaction.

use crate::settings::Settings;
use serde::Serialize;
use serde_json::{json, Value as Json};
use std::collections::{HashMap, HashSet};
use tokio_postgres::{Client, GenericClient};

/// Lease of the runtime that evaluates the system alarms.
pub const LEASE: &str = "system-alarms";

/// Kinds that come from the latest report of a VM.
const FROM_REPORT: &[&str] = &[
    "service_down",
    "disk",
    "disk_full",
    "memory",
    "cpu",
    "clock",
    "postgres",
    "connections",
    "broker",
];
/// Kinds that start and end with an event.
const FROM_EVENTS: &[&str] = &["buffering", "plc_lost"];

/// The latest report of a VM, as in `mon_node`.
#[derive(Debug, Clone)]
pub struct NodeRow {
    pub node: String,
    pub age_s: f64,
    pub interval_s: i32,
    pub data: Json,
}

/// An event from `mon_event` that can become an alarm.
#[derive(Debug, Clone)]
pub struct EventRow {
    pub id: i64,
    pub node: String,
    pub component: String,
    pub kind: String,
    pub cause: Option<String>,
    pub message: String,
    pub params: Json,
    pub object: Option<String>,
}

/// The events [`plan`] looks at.
pub const EVENT_KINDS: &[&str] = &[
    "switchover",
    "fencing",
    "scripts_fencing",
    "buffering_start",
    "buffering_end",
    "data_lost",
    "script_error",
    "script_compile",
    "script_timeout",
    "script_host",
    "plc_lost",
    "plc_back",
    "plc_dropped",
    "started",
];

/// A system alarm as it should be.
#[derive(Debug, Clone, PartialEq)]
pub struct Want {
    pub node: String,
    /// What it is about on that VM: `disk:/var`, `service:skipper-runtime`, `switchover:pair1`.
    pub what: String,
    pub kind: String,
    pub priority: u16,
    /// For the text: `value`, `limit`, `group`, `script`, `cause`, ...
    pub params: Json,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Step {
    /// The condition is there (again).
    Raise(Want),
    /// The condition is over.
    Clear { node: String, what: String },
    /// Came and went in one moment.
    Pulse(Want),
}

/// A system alarm as it is now.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Current {
    pub node: String,
    pub what: String,
    pub kind: String,
}

pub(crate) fn want(
    s: &Settings,
    node: &str,
    what: String,
    kind: &str,
    params: Json,
) -> Option<Want> {
    let a = s.alarm(kind);
    a.on.then(|| Want {
        node: node.to_string(),
        what,
        kind: kind.to_string(),
        priority: a.priority,
        params,
    })
}

fn round(v: Option<f64>) -> Json {
    v.map_or(Json::Null, |v| json!((v * 10.0).round() / 10.0))
}

/// What the latest report of a VM asks for.
fn from_report(s: &Settings, n: &NodeRow, out: &mut Vec<Want>) {
    let l = s.limits_for(&n.node);
    let m = &n.data["machine"];
    // The agent says how bad each check is; an older agent only which are not fine.
    let mut levels: Vec<(String, u64)> = match n.data["levels"].as_object() {
        Some(o) => o
            .iter()
            .map(|(k, v)| (k.clone(), v.as_u64().unwrap_or(0)))
            .collect(),
        None => n.data["problems"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|p| p.as_str().map(|p| (p.to_string(), 1)))
            .collect(),
    };
    levels.retain(|(_, lv)| *lv > 0);
    for (key, level) in levels {
        let (check, detail) = key.split_once(':').unwrap_or((key.as_str(), ""));
        let w = match check {
            "disk" => {
                let pct = m["disks"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .find(|d| d["mount"] == detail)
                    .and_then(|d| d["pct"].as_f64());
                let full = level >= 2 && s.alarm("disk_full").on;
                let (kind, limit) = if full {
                    ("disk_full", l.disk_fault_pct)
                } else {
                    ("disk", l.disk_warn_pct)
                };
                let params = json!({ "what": detail, "value": round(pct), "limit": limit });
                want(s, &n.node, key.clone(), kind, params)
            }
            "memory" => {
                let params =
                    json!({ "value": round(m["mem_pct"].as_f64()), "limit": l.memory_warn_pct });
                want(s, &n.node, key.clone(), "memory", params)
            }
            "cpu" => {
                let params = json!({ "value": round(m["cpu"].as_f64()), "limit": l.cpu_warn_pct, "after": l.cpu_warn_after_s });
                want(s, &n.node, key.clone(), "cpu", params)
            }
            "connections" => {
                let p = &n.data["postgres"];
                let params = json!({ "value": p["connections"], "limit": p["max_connections"] });
                want(s, &n.node, key.clone(), check, params)
            }
            "clock" | "postgres" | "broker" => want(s, &n.node, key.clone(), check, json!({})),
            _ => None,
        };
        out.extend(w);
    }
    for u in n.data["services"].as_array().into_iter().flatten() {
        let active = u["active"].as_str().unwrap_or("");
        if active == "active" || active == "activating" || active == "reloading" {
            continue;
        }
        let unit = u["unit"].as_str().unwrap_or("?");
        let name = unit.trim_end_matches(".service");
        let params = json!({ "what": name, "state": active, "result": u["result"] });
        out.extend(want(
            s,
            &n.node,
            format!("service:{name}"),
            "service_down",
            params,
        ));
    }
}

/// When a VM is gone: three missed reports, and never sooner than the setting.
pub fn silent_after(s: &Settings, interval_s: i32) -> f64 {
    (s.silent_after_s as f64).max(3.0 * f64::from(interval_s.max(1)))
}

fn short(text: &str) -> String {
    let t = text.trim();
    match t.char_indices().nth(200) {
        Some((i, _)) => format!("{}…", &t[..i]),
        None => t.to_string(),
    }
}

/// An event that raises, clears or pulses an alarm.
fn from_event(s: &Settings, e: &EventRow) -> Option<Step> {
    let p = &e.params;
    let group = p["group"].as_str().unwrap_or("").to_string();
    let cause = e.cause.clone().unwrap_or_default();
    match e.kind.as_str() {
        // Only a real switch-over: not the first start, nor a clean handover.
        "switchover" if cause == "expired" => {
            let node = p["node"].as_str().unwrap_or(&e.node);
            let params =
                json!({ "group": group, "previous": p["previous"], "ms": p["expired_ms"] });
            want(s, node, format!("switchover:{group}"), "switchover", params).map(Step::Pulse)
        }
        "fencing" | "scripts_fencing" => {
            let params = json!({ "group": group, "cause": cause, "ms": p["ms"], "scripts": e.kind == "scripts_fencing" });
            want(s, &e.node, format!("fencing:{group}"), "fencing", params).map(Step::Pulse)
        }
        "buffering_start" => want(
            s,
            &e.node,
            "buffering".into(),
            "buffering",
            json!({ "cause": cause }),
        )
        .map(Step::Raise),
        "buffering_end" => Some(Step::Clear {
            node: e.node.clone(),
            what: "buffering".into(),
        }),
        "data_lost" => want(
            s,
            &e.node,
            "data_lost".into(),
            "data_lost",
            json!({ "samples": p["samples"] }),
        )
        .map(Step::Pulse),
        "script_error" | "script_compile" | "script_timeout" | "script_host" => {
            let script = p["script"]
                .as_str()
                .map(str::to_string)
                .or_else(|| e.component.strip_prefix("script:").map(str::to_string))
                .unwrap_or_else(|| "script host".into());
            // The message starts with the name of the script; the text has it already.
            let own = format!("script {script} ");
            let text = e.message.strip_prefix(&own).unwrap_or(&e.message);
            let params = json!({ "what": script, "cause": cause, "text": short(text) });
            want(s, &e.node, format!("script:{script}"), "script", params).map(Step::Pulse)
        }
        "plc_lost" => {
            let plc = e
                .object
                .clone()
                .or_else(|| p["plc"].as_str().map(str::to_string))?;
            want(
                s,
                &e.node,
                format!("plc:{plc}"),
                "plc_lost",
                json!({ "what": plc, "cause": cause }),
            )
            .map(Step::Raise)
        }
        "plc_back" | "plc_dropped" => {
            let plc = e
                .object
                .clone()
                .or_else(|| p["plc"].as_str().map(str::to_string))?;
            Some(Step::Clear {
                node: e.node.clone(),
                what: format!("plc:{plc}"),
            })
        }
        _ => None,
    }
}

/// Decide what changes, from the reports of the VMs, the new events and what is in the
/// list now. Steps for alarms that do not change are left out where that is known.
pub fn plan(
    s: &Settings,
    nodes: &[NodeRow],
    events: &[EventRow],
    current: &[Current],
) -> Vec<Step> {
    let mut steps = Vec::new();
    let mut wanted: HashSet<(String, String)> = HashSet::new();
    let mut fresh: HashSet<&str> = HashSet::new();
    let known: HashSet<&str> = nodes.iter().map(|n| n.node.as_str()).collect();
    for n in nodes {
        let silent = n.age_s > silent_after(s, n.interval_s);
        let params = json!({ "s": n.age_s.round() as i64 });
        match want(s, &n.node, "node_silent".into(), "node_silent", params).filter(|_| silent) {
            Some(w) => steps.push(Step::Raise(w)),
            None => steps.push(Step::Clear {
                node: n.node.clone(),
                what: "node_silent".into(),
            }),
        }
        // Of a silent VM nothing is known: its alarms stay as they are.
        if silent {
            continue;
        }
        fresh.insert(&n.node);
        let mut list = Vec::new();
        from_report(s, n, &mut list);
        for w in list {
            wanted.insert((w.node.clone(), w.what.clone()));
            steps.push(Step::Raise(w));
        }
    }
    for c in current {
        let report = FROM_REPORT.contains(&c.kind.as_str());
        let over = (report && fresh.contains(c.node.as_str()) && !wanted.contains(&(c.node.clone(), c.what.clone())))
            // A VM that is no longer monitored at all.
            || ((report || c.kind == "node_silent") && !known.contains(c.node.as_str()))
            // Switched off on the page.
            || (FROM_EVENTS.contains(&c.kind.as_str()) && !s.alarm(&c.kind).on);
        if over {
            steps.push(Step::Clear {
                node: c.node.clone(),
                what: c.what.clone(),
            });
        }
    }
    // What events raised and did not clear yet, also earlier in this list.
    let mut open: Vec<(String, String)> = current
        .iter()
        .filter(|c| FROM_EVENTS.contains(&c.kind.as_str()))
        .map(|c| (c.node.clone(), c.what.clone()))
        .collect();
    for e in events {
        if e.kind == "started" && e.component == "runtime" {
            // The runtime before this one cannot say any more that it is over. The new one
            // reports again what is still wrong.
            open.retain(|(node, what)| {
                let mine = *node == e.node;
                if mine {
                    steps.push(Step::Clear {
                        node: node.clone(),
                        what: what.clone(),
                    });
                }
                !mine
            });
        }
        let step = from_event(s, e);
        if let Some(Step::Raise(w)) = &step {
            open.push((w.node.clone(), w.what.clone()));
        }
        steps.extend(step);
    }
    steps
}

/// A change of a system alarm, for the audit trail and the journal.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Change {
    pub node: String,
    pub what: String,
    pub kind: String,
    /// `raised`, `cleared`, `acked` or `normal`.
    pub event: &'static str,
    pub priority: u16,
    pub message: String,
}

/// The text of an alarm: in the base language, and in the others.
pub struct Text {
    pub message: String,
    pub messages: Json,
}

async fn journal<C: GenericClient>(
    c: &C,
    ch: &Change,
    user: Option<&str>,
) -> Result<(), tokio_postgres::Error> {
    let priority = i16::try_from(ch.priority).unwrap_or(i16::MAX);
    c.execute(
        "INSERT INTO mon_alarm_event (node, what, kind, event, priority, message, user_name)
         VALUES ($1, $2, $3, $4, $5, $6, $7)",
        &[
            &ch.node,
            &ch.what,
            &ch.kind,
            &ch.event,
            &priority,
            &ch.message,
            &user,
        ],
    )
    .await?;
    Ok(())
}

/// Carry out the steps in one transaction. `text` makes the message of an alarm.
pub async fn apply(
    c: &mut Client,
    steps: &[Step],
    text: impl Fn(&Want) -> Text,
) -> Result<Vec<Change>, tokio_postgres::Error> {
    let tx = c.transaction().await?;
    let mut out = Vec::new();
    for step in steps {
        let (w, pulse) = match step {
            Step::Raise(w) => (w, false),
            Step::Pulse(w) => (w, true),
            Step::Clear { node, what } => {
                let row = tx
                    .query_opt(
                        "SELECT phase, kind, priority, message FROM mon_alarm WHERE node = $1 AND what = $2 FOR UPDATE",
                        &[node, what],
                    )
                    .await?;
                let Some(r) = row else { continue };
                let phase: String = r.get(0);
                let ch = |event| Change {
                    node: node.clone(),
                    what: what.clone(),
                    kind: r.get(1),
                    event,
                    priority: u16::try_from(r.get::<_, i16>(2)).unwrap_or(1),
                    message: r.get(3),
                };
                match phase.as_str() {
                    "active_unacked" => {
                        tx.execute(
                            "UPDATE mon_alarm SET phase = 'returned_unacked', changed_at = now() WHERE node = $1 AND what = $2",
                            &[node, what],
                        )
                        .await?;
                        out.push(ch("cleared"));
                    }
                    "active_acked" => {
                        tx.execute(
                            "DELETE FROM mon_alarm WHERE node = $1 AND what = $2",
                            &[node, what],
                        )
                        .await?;
                        out.push(ch("cleared"));
                        out.push(ch("normal"));
                    }
                    _ => {}
                }
                continue;
            }
        };
        let t = text(w);
        let priority = i16::try_from(w.priority).unwrap_or(i16::MAX);
        let row = tx
            .query_opt(
                "SELECT phase, priority, message FROM mon_alarm WHERE node = $1 AND what = $2 FOR UPDATE",
                &[&w.node, &w.what],
            )
            .await?;
        let ch = |event| Change {
            node: w.node.clone(),
            what: w.what.clone(),
            kind: w.kind.clone(),
            event,
            priority: w.priority,
            message: t.message.clone(),
        };
        let phase = row.as_ref().map(|r| r.get::<_, String>(0));
        let end = if pulse {
            "returned_unacked"
        } else {
            "active_unacked"
        };
        match phase.as_deref() {
            None => {
                tx.execute(
                    "INSERT INTO mon_alarm (node, what, kind, phase, priority, message, messages, params, raised_at, changed_at)
                     VALUES ($1, $2, $3, $4, $5, $6, $7, $8, now(), now())",
                    &[&w.node, &w.what, &w.kind, &end, &priority, &t.message, &t.messages, &w.params],
                )
                .await?;
                out.push(ch("raised"));
                if pulse {
                    out.push(ch("cleared"));
                }
            }
            // Active and stays so: only the figures in the text change.
            Some("active_unacked" | "active_acked") if !pulse => {
                let r = row
                    .as_ref()
                    .map(|r| (r.get::<_, i16>(1), r.get::<_, String>(2)));
                if r != Some((priority, t.message.clone())) {
                    tx.execute(
                        "UPDATE mon_alarm SET kind = $3, priority = $4, message = $5, messages = $6, params = $7
                          WHERE node = $1 AND what = $2",
                        &[&w.node, &w.what, &w.kind, &priority, &t.message, &t.messages, &w.params],
                    )
                    .await?;
                }
            }
            Some(_) => {
                // Back, or once more: it needs an acknowledgement again, with a count.
                tx.execute(
                    "UPDATE mon_alarm SET kind = $3, phase = $4, priority = $5, message = $6, messages = $7,
                            params = $8, changed_at = now(), acked_by = NULL,
                            count = CASE WHEN phase = 'active_acked' THEN 1 ELSE count + 1 END,
                            raised_at = CASE WHEN phase = 'active_acked' THEN now() ELSE raised_at END
                      WHERE node = $1 AND what = $2",
                    &[&w.node, &w.what, &w.kind, &end, &priority, &t.message, &t.messages, &w.params],
                )
                .await?;
                out.push(ch("raised"));
                if pulse {
                    out.push(ch("cleared"));
                }
            }
        }
    }
    for ch in &out {
        journal(&tx, ch, None).await?;
    }
    tx.commit().await?;
    Ok(out)
}

/// Acknowledge system alarms, by `(node, what)`.
pub async fn ack(
    c: &mut Client,
    items: &[(String, String)],
    user: &str,
) -> Result<Vec<Change>, tokio_postgres::Error> {
    let tx = c.transaction().await?;
    let mut out = Vec::new();
    for (node, what) in items {
        let row = tx
            .query_opt(
                "SELECT phase, kind, priority, message FROM mon_alarm WHERE node = $1 AND what = $2 FOR UPDATE",
                &[node, what],
            )
            .await?;
        let Some(r) = row else { continue };
        let phase: String = r.get(0);
        let ch = |event| Change {
            node: node.clone(),
            what: what.clone(),
            kind: r.get(1),
            event,
            priority: u16::try_from(r.get::<_, i16>(2)).unwrap_or(1),
            message: r.get(3),
        };
        match phase.as_str() {
            "active_unacked" => {
                tx.execute(
                    "UPDATE mon_alarm SET phase = 'active_acked', acked_by = $3, count = 1, changed_at = now()
                      WHERE node = $1 AND what = $2",
                    &[node, what, &user],
                )
                .await?;
                out.push(ch("acked"));
            }
            "returned_unacked" => {
                tx.execute(
                    "DELETE FROM mon_alarm WHERE node = $1 AND what = $2",
                    &[node, what],
                )
                .await?;
                out.push(ch("acked"));
                out.push(ch("normal"));
            }
            _ => {}
        }
    }
    for ch in &out {
        journal(&tx, ch, (ch.event == "acked").then_some(user)).await?;
    }
    tx.commit().await?;
    Ok(out)
}

/// The system alarms in the list, as rows like those of the alarm engine.
pub async fn list(c: &Client) -> Result<Vec<Json>, tokio_postgres::Error> {
    let rows = c
        .query(
            "SELECT node, what, kind, phase, priority, message, messages, params, raised_at,
                    changed_at, acked_by, count
               FROM mon_alarm",
            &[],
        )
        .await?;
    Ok(rows
        .iter()
        .map(|r| {
            json!({
                "node": r.get::<_, String>(0),
                "what": r.get::<_, String>(1),
                "kind": r.get::<_, String>(2),
                "phase": r.get::<_, String>(3),
                "priority": r.get::<_, i16>(4),
                "message": r.get::<_, String>(5),
                "message_i18n": r.get::<_, Json>(6),
                "params": r.get::<_, Json>(7),
                "raised_at": r.get::<_, chrono::DateTime<chrono::Utc>>(8),
                "changed_at": r.get::<_, chrono::DateTime<chrono::Utc>>(9),
                "acked_by": r.get::<_, Option<String>>(10),
                "count": r.get::<_, i32>(11),
            })
        })
        .collect())
}

/// What happened to the system alarms, newest first.
pub async fn history(c: &Client, limit: i64) -> Result<Json, tokio_postgres::Error> {
    let r = c
        .query_one(
            "SELECT coalesce(json_agg(t), '[]'::json) FROM (
               SELECT ts, node, what, kind, event, priority, message, user_name AS user
                 FROM mon_alarm_event ORDER BY id DESC LIMIT $1) t",
            &[&limit.clamp(1, 2000)],
        )
        .await?;
    Ok(r.get(0))
}

/// What the alarms are now, for [`plan`].
pub async fn current(c: &Client) -> Result<Vec<Current>, tokio_postgres::Error> {
    Ok(c.query("SELECT node, what, kind FROM mon_alarm", &[])
        .await?
        .iter()
        .map(|r| Current {
            node: r.get(0),
            what: r.get(1),
            kind: r.get(2),
        })
        .collect())
}

/// The latest report of every VM, its age on the database clock.
pub async fn nodes(c: &Client) -> Result<Vec<NodeRow>, tokio_postgres::Error> {
    Ok(c
        .query(
            "SELECT node, extract(epoch FROM now() - reported_at)::float8, interval_s, data FROM mon_node",
            &[],
        )
        .await?
        .iter()
        .map(|r| NodeRow {
            node: r.get(0),
            age_s: r.get(1),
            interval_s: r.get(2),
            data: r.get(3),
        })
        .collect())
}

/// Take or keep the lease; `Some(cursor)` when this one holds it. The cursor is the last
/// event looked at, so the next holder goes on where this one was.
pub async fn lead(c: &Client, me: &str, ttl_s: f64) -> Result<Option<i64>, tokio_postgres::Error> {
    let r = c
        .query_opt(
            "INSERT INTO mon_lease (name, holder, until, cursor)
             VALUES ($1, $2, now() + make_interval(secs => $3),
                     (SELECT coalesce(max(id), 0) FROM mon_event WHERE ts < now() - interval '5 minutes'))
             ON CONFLICT (name) DO UPDATE SET holder = $2, until = now() + make_interval(secs => $3)
              WHERE mon_lease.holder = $2 OR mon_lease.until < now()
             RETURNING cursor",
            &[&LEASE, &me, &ttl_s],
        )
        .await?;
    Ok(r.map(|r| r.get(0)))
}

/// Let go of the lease, on a clean stop.
pub async fn release(c: &Client, me: &str) -> Result<(), tokio_postgres::Error> {
    c.execute(
        "UPDATE mon_lease SET until = now() WHERE name = $1 AND holder = $2",
        &[&LEASE, &me],
    )
    .await?;
    Ok(())
}

/// New events after `cursor`, oldest first.
pub async fn events(c: &Client, cursor: i64) -> Result<Vec<EventRow>, tokio_postgres::Error> {
    let kinds: Vec<&str> = EVENT_KINDS.to_vec();
    Ok(c.query(
        "SELECT id, node, component, kind, cause, message, params, object FROM mon_event
              WHERE id > $1 AND kind = ANY($2) ORDER BY id LIMIT 1000",
        &[&cursor, &kinds],
    )
    .await?
    .iter()
    .map(|r| EventRow {
        id: r.get(0),
        node: r.get(1),
        component: r.get(2),
        kind: r.get(3),
        cause: r.get(4),
        message: r.get(5),
        params: r.get(6),
        object: r.get(7),
    })
    .collect())
}

/// Where the next holder goes on: after `last`, or after the newest event when there were
/// none of interest.
pub async fn set_cursor(
    c: &Client,
    me: &str,
    last: Option<i64>,
) -> Result<(), tokio_postgres::Error> {
    c.execute(
        "UPDATE mon_lease SET cursor = coalesce($3, (SELECT coalesce(max(id), cursor) FROM mon_event))
          WHERE name = $1 AND holder = $2",
        &[&LEASE, &me, &last],
    )
    .await?;
    Ok(())
}

/// Every alarm per kind, for counting in tests and on the page.
pub fn by_kind(current: &[Current]) -> HashMap<&str, usize> {
    let mut m = HashMap::new();
    for c in current {
        *m.entry(c.kind.as_str()).or_insert(0) += 1;
    }
    m
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(name: &str, age: f64, data: Json) -> NodeRow {
        NodeRow {
            node: name.into(),
            age_s: age,
            interval_s: 10,
            data,
        }
    }

    fn raised(steps: &[Step]) -> Vec<(String, String, String)> {
        steps
            .iter()
            .filter_map(|s| match s {
                Step::Raise(w) | Step::Pulse(w) => {
                    Some((w.node.clone(), w.what.clone(), w.kind.clone()))
                }
                Step::Clear { .. } => None,
            })
            .collect()
    }

    fn cleared(steps: &[Step]) -> Vec<(String, String)> {
        steps
            .iter()
            .filter_map(|s| match s {
                Step::Clear { node, what } => Some((node.clone(), what.clone())),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn a_report_raises_and_clears() {
        let s = Settings::default();
        let data = json!({
            "levels": { "disk:/var": 2, "memory": 0, "cpu": 1 },
            "machine": { "disks": [{ "mount": "/var", "pct": 96.4 }], "cpu": 97.0, "mem_pct": 40.0 },
            "services": [
                { "unit": "skipper-runtime.service", "active": "active" },
                { "unit": "skipper-agent.service", "active": "failed", "result": "exit-code" }
            ]
        });
        let cur = vec![Current {
            node: "plc-1a".into(),
            what: "memory".into(),
            kind: "memory".into(),
        }];
        let steps = plan(&s, &[node("plc-1a", 3.0, data)], &[], &cur);
        let r = raised(&steps);
        assert!(r.contains(&("plc-1a".into(), "disk:/var".into(), "disk_full".into())));
        assert!(r.contains(&("plc-1a".into(), "cpu".into(), "cpu".into())));
        assert!(r.contains(&(
            "plc-1a".into(),
            "service:skipper-agent".into(),
            "service_down".into()
        )));
        assert_eq!(r.len(), 3);
        let c = cleared(&steps);
        assert!(c.contains(&("plc-1a".into(), "memory".into())));
        assert!(c.contains(&("plc-1a".into(), "node_silent".into())));
        let disk = steps.iter().find_map(|s| match s {
            Step::Raise(w) if w.kind == "disk_full" => Some(w.clone()),
            _ => None,
        });
        assert_eq!(disk.expect("disk").params["value"], 96.4);
    }

    #[test]
    fn a_database_that_fills_up() {
        let data = json!({
            "levels": { "connections": 1 },
            "postgres": { "connections": 84, "max_connections": 100 }
        });
        let steps = plan(&Settings::default(), &[node("conf-1", 3.0, data)], &[], &[]);
        let found = steps.iter().find_map(|s| match s {
            Step::Raise(w) if w.kind == "connections" => Some(w.params.clone()),
            _ => None,
        });
        assert_eq!(found, Some(json!({ "value": 84, "limit": 100 })));
    }

    #[test]
    fn a_silent_vm_keeps_its_alarms() {
        let s = Settings::default();
        let cur = vec![Current {
            node: "hist-1".into(),
            what: "disk:/".into(),
            kind: "disk".into(),
        }];
        let steps = plan(&s, &[node("hist-1", 90.0, json!({}))], &[], &cur);
        assert_eq!(
            raised(&steps),
            vec![("hist-1".into(), "node_silent".into(), "node_silent".into())]
        );
        assert!(cleared(&steps).is_empty());
        // Three reports at the least.
        let slow = NodeRow {
            interval_s: 30,
            ..node("hist-1", 70.0, json!({}))
        };
        assert!(raised(&plan(&s, &[slow], &[], &[])).is_empty());
    }

    #[test]
    fn a_vm_that_is_gone_from_the_list_takes_its_alarms_along() {
        let s = Settings::default();
        let cur = vec![
            Current {
                node: "old-1".into(),
                what: "node_silent".into(),
                kind: "node_silent".into(),
            },
            Current {
                node: "old-1".into(),
                what: "script:T1.X".into(),
                kind: "script".into(),
            },
        ];
        let steps = plan(&s, &[], &[], &cur);
        assert_eq!(
            cleared(&steps),
            vec![("old-1".into(), "node_silent".into())]
        );
    }

    fn event(kind: &str, cause: Option<&str>, params: Json) -> EventRow {
        EventRow {
            id: 1,
            node: "plc-1b".into(),
            component: "runtime".into(),
            kind: kind.into(),
            cause: cause.map(str::to_string),
            message: "msg".into(),
            params,
            object: None,
        }
    }

    #[test]
    fn events_become_moments_or_conditions() {
        let mut s = Settings::default();
        let events = vec![
            event(
                "switchover",
                Some("expired"),
                json!({ "group": "pair1", "node": "plc-1b", "previous": "plc-1a" }),
            ),
            event(
                "switchover",
                Some("free"),
                json!({ "group": "pair1", "node": "plc-1b" }),
            ),
            event("buffering_start", Some("refused"), json!({})),
            EventRow {
                component: "script:T1.Div".into(),
                ..event(
                    "script_error",
                    Some("exception"),
                    json!({ "script": "T1.Div" }),
                )
            },
            event("buffering_end", None, json!({})),
        ];
        let steps = plan(&s, &[], &events, &[]);
        assert!(
            matches!(&steps[0], Step::Pulse(w) if w.what == "switchover:pair1" && w.priority == 400)
        );
        assert!(matches!(&steps[1], Step::Raise(w) if w.what == "buffering"));
        assert!(matches!(&steps[2], Step::Pulse(w) if w.what == "script:T1.Div"));
        assert!(matches!(&steps[3], Step::Clear { what, .. } if what == "buffering"));
        assert_eq!(steps.len(), 4);
        // Off: not raised, and what is there leaves.
        s.alarms.get_mut("buffering").expect("kind").on = false;
        let cur = vec![Current {
            node: "hist-1".into(),
            what: "buffering".into(),
            kind: "buffering".into(),
        }];
        let steps = plan(&s, &[], &events[2..3], &cur);
        assert_eq!(
            steps,
            vec![Step::Clear {
                node: "hist-1".into(),
                what: "buffering".into()
            }]
        );
    }

    #[test]
    fn a_restart_ends_what_the_old_runtime_reported() {
        let mut s = Settings::default();
        s.alarms.get_mut("plc_lost").expect("kind").on = true;
        let lost = EventRow {
            object: Some("PLC1".into()),
            ..event("plc_lost", Some("refused"), json!({}))
        };
        let cur = |node: &str| Current {
            node: node.into(),
            what: "buffering".into(),
            kind: "buffering".into(),
        };
        let clear = |what: &str| Step::Clear {
            node: "plc-1b".into(),
            what: what.into(),
        };
        let events = [
            lost.clone(),
            event("started", None, json!({})),
            event("buffering_start", Some("refused"), json!({})),
        ];
        let steps = plan(&s, &[], &events, &[cur("plc-1b"), cur("plc-2a")]);
        assert!(matches!(&steps[0], Step::Raise(w) if w.what == "plc:PLC1"));
        assert_eq!(steps[1..3], [clear("buffering"), clear("plc:PLC1")]);
        assert!(matches!(&steps[3], Step::Raise(w) if w.what == "buffering"));
        assert_eq!(steps.len(), 4);
        // Standby, or the PLC moved to another server.
        let dropped = EventRow {
            kind: "plc_dropped".into(),
            ..lost
        };
        assert_eq!(plan(&s, &[], &[dropped], &[]), [clear("plc:PLC1")]);
    }

    #[test]
    fn a_plc_alarm_is_off_at_first() {
        let s = Settings::default();
        let e = EventRow {
            object: Some("PLC1".into()),
            ..event("plc_lost", Some("refused"), json!({}))
        };
        assert!(plan(&s, &[], &[e], &[]).is_empty());
    }
}
