//! System alarms in the alarm list of this runtime ([`skipper_monitor::alarms`]).
//!
//! Every runtime with `[monitor]` reads `mon_alarm` every few seconds and shows the alarms
//! in its alarm list, banner and pop-ups, under the tag `system/<VM>`. One of them, the
//! holder of the lease, also evaluates them and mails them with the topic *system*. Only an
//! active runtime that sends mails can hold it: not a standby, a screen server or a
//! simulation.

use crate::api::ApiState;
use crate::i18n::Texts;
use chrono::{DateTime, Utc};
use serde_json::{json, Value as Jv};
use skipper_alarms::{AlarmState, Event as AlarmEvent, Phase, Transition};
use skipper_monitor::alarms::{self as sys, Change, Text, Want};
use skipper_monitor::network;
use skipper_monitor::settings::{self, Settings};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};
use tokio_postgres::Client;
use tracing::{info, warn};

/// Tags of system alarms start with this, followed by the VM.
pub const PREFIX: &str = "system/";
/// The area system alarms are in, in the alarm list.
const AREA: &str = "System";

const READ: Duration = Duration::from_secs(2);
const EVALUATE: Duration = Duration::from_secs(5);
const LEASE_TTL_S: f64 = 20.0;
const SETTINGS: Duration = Duration::from_secs(30);
const PURGE: Duration = Duration::from_secs(3600);
/// How long what happened to the alarms of switches and UPSes is kept, as the agents do.
const HISTORY_DAYS: i32 = 365;

static STATES: RwLock<Vec<AlarmState>> = RwLock::new(Vec::new());
static KINDS: RwLock<Option<HashMap<String, String>>> = RwLock::new(None);
static LEADER: AtomicBool = AtomicBool::new(false);
/// Whether the list was read at all: without `[monitor]` there are no system alarms.
static ON: AtomicBool = AtomicBool::new(false);

pub fn is_system(tag: &str) -> bool {
    tag.starts_with(PREFIX)
}

/// The system alarms as alarm states, as last read.
pub fn states() -> Vec<AlarmState> {
    STATES.read().map(|s| s.clone()).unwrap_or_default()
}

/// This runtime evaluates and mails the system alarms.
pub fn leader() -> bool {
    LEADER.load(Ordering::Relaxed)
}

/// The row of a system alarm for the alarm list on the screens.
fn row(s: &AlarmState, kind: Option<&str>) -> Jv {
    let mut v = serde_json::to_value(s).unwrap_or_default();
    let node = s.tag.strip_prefix(PREFIX).unwrap_or(&s.tag);
    v["object"] = json!(node);
    v["area"] = json!(AREA);
    v["path"] = json!([AREA]);
    v["system"] = json!(true);
    v["kind"] = json!(kind);
    v
}

/// The rows of the system alarms, for [`crate::alarms::feed`].
pub fn rows() -> Vec<Jv> {
    let kinds = KINDS.read().ok();
    let kinds = kinds.as_ref().and_then(|k| k.as_ref());
    states()
        .iter()
        .map(|s| row(s, kinds.and_then(|k| k.get(&key(s))).map(String::as_str)))
        .collect()
}

fn key(s: &AlarmState) -> String {
    format!("{}|{}", s.tag, s.alarm)
}

fn phase(p: &str) -> Phase {
    match p {
        "active_acked" => Phase::ActiveAcked,
        "returned_unacked" => Phase::ReturnedUnacked,
        _ => Phase::ActiveUnacked,
    }
}

fn state(r: &Jv) -> Option<(AlarmState, String)> {
    let node = r["node"].as_str()?;
    let ts = |k: &str| {
        r[k].as_str()
            .and_then(|t| t.parse::<DateTime<Utc>>().ok())
            .unwrap_or_else(Utc::now)
    };
    let s = AlarmState {
        tag: Arc::from(format!("{PREFIX}{node}")),
        alarm: r["what"].as_str()?.to_string(),
        phase: phase(r["phase"].as_str().unwrap_or("")),
        priority: r["priority"]
            .as_u64()
            .and_then(|p| u16::try_from(p).ok())
            .unwrap_or(1),
        message: r["message"].as_str().unwrap_or("").to_string(),
        message_i18n: serde_json::from_value(r["message_i18n"].clone()).unwrap_or_default(),
        value: None,
        raised_at: ts("raised_at"),
        changed_at: ts("changed_at"),
        acked_by: r["acked_by"].as_str().map(str::to_string),
        shelved_until: None,
        count: r["count"]
            .as_u64()
            .and_then(|c| u32::try_from(c).ok())
            .unwrap_or(1),
    };
    Some((s, r["kind"].as_str().unwrap_or("").to_string()))
}

/// Put a new list in place and tell the screens what changed.
fn install(st: &ApiState, list: Vec<(AlarmState, String)>) {
    let old: HashMap<String, AlarmState> = states().into_iter().map(|s| (key(&s), s)).collect();
    let kinds: HashMap<String, String> = list.iter().map(|(s, k)| (key(s), k.clone())).collect();
    let new: Vec<AlarmState> = list.into_iter().map(|(s, _)| s).collect();
    let set: Vec<Jv> = new
        .iter()
        .filter(|s| old.get(&key(s)) != Some(s))
        .map(|s| row(s, kinds.get(&key(s)).map(String::as_str)))
        .collect();
    let keys: std::collections::HashSet<String> = new.iter().map(key).collect();
    let del: Vec<Jv> = old
        .values()
        .filter(|s| !keys.contains(&key(s)))
        .map(|s| json!([s.tag, s.alarm]))
        .collect();
    if let Ok(mut k) = KINDS.write() {
        *k = Some(kinds);
    }
    if let Ok(mut s) = STATES.write() {
        *s = new;
    }
    if !set.is_empty() || !del.is_empty() {
        let msg = json!({ "set": set, "del": del }).to_string();
        let _ = st.live.alarm_feed.tx.send(msg.into());
    }
}

/// The text of an alarm in every language the runtime has.
fn text(st: &ApiState, w: &Want) -> Text {
    let p = &w.params;
    let s = |k: &str| match &p[k] {
        Jv::String(s) => s.clone(),
        Jv::Null => String::new(),
        v => v.to_string(),
    };
    let render = |t: &Texts| {
        let work = if p["scripts"].as_bool() == Some(true) {
            t.get("system.alarm.work_scripts", &[])
        } else {
            t.get("system.alarm.work_plc", &[])
        };
        let cause = match p["cause"].as_str() {
            // Switches and UPSes have reasons of their own.
            Some(c) if skipper_monitor::network::KINDS.contains(&w.kind.as_str()) => {
                t.get(&format!("system.net.why.{c}"), &[])
            }
            Some(c) if !c.is_empty() => t.get(&format!("system.alarm.cause.{c}"), &[]),
            _ => String::new(),
        };
        let cause = if cause.starts_with("system.") {
            s("cause")
        } else {
            cause
        };
        let fill = [
            ("node", w.node.clone()),
            ("what", s("what")),
            ("value", s("value")),
            ("limit", s("limit")),
            ("after", s("after")),
            ("s", s("s")),
            ("state", s("state")),
            ("group", s("group")),
            ("previous", s("previous")),
            ("ms", s("ms")),
            ("samples", s("samples")),
            ("text", s("text")),
            ("cause", cause),
            ("work", work),
        ];
        let fill: Vec<(&str, &str)> = fill.iter().map(|(k, v)| (*k, v.as_str())).collect();
        t.get(&format!("system.alarm.{}", w.kind), &fill)
    };
    let message = render(&Texts::new(&st.i18n, "en"));
    let mut messages = serde_json::Map::new();
    for l in st.i18n.languages() {
        let Some(code) = l["code"].as_str().filter(|c| *c != "en") else {
            continue;
        };
        messages.insert(code.to_string(), json!(render(&Texts::new(&st.i18n, code))));
    }
    Text {
        message,
        messages: Jv::Object(messages),
    }
}

async fn connect() -> anyhow::Result<Client> {
    let conn = super::CONN
        .get()
        .ok_or_else(|| anyhow::anyhow!("no [monitor]"))?;
    let (mut c, connection) = skipper_pg::connect(conn).await?;
    tokio::spawn(connection);
    skipper_monitor::schema::migrate(&mut c).await?;
    Ok(c)
}

/// May this runtime evaluate the system alarms?
fn may_lead(st: &ApiState) -> bool {
    let standby = st.live.role.read().is_ok_and(|r| *r == "standby");
    st.config_conn.is_some()
        && st.live.screen.get().is_none()
        && !st.environments.simulation()
        && !standby
}

#[derive(Default)]
struct Evaluator {
    settings: Option<(Instant, Settings)>,
    purged: Option<Instant>,
}

impl Evaluator {
    async fn round(
        &mut self,
        st: &ApiState,
        c: &mut Client,
        me: &str,
        cursor: i64,
    ) -> anyhow::Result<()> {
        if self
            .settings
            .as_ref()
            .is_none_or(|(t, _)| t.elapsed() >= SETTINGS)
        {
            self.settings = Some((Instant::now(), settings::load(c).await?));
        }
        let Some((_, s)) = &self.settings else {
            return Ok(());
        };
        let nodes = sys::nodes(c).await?;
        let events = sys::events(c, cursor).await?;
        let current = sys::current(c).await?;
        let mut steps = sys::plan(s, &nodes, &events, &current);
        steps.extend(network::plan(s, &network::reports(c).await?, &current));
        if self.purged.is_none_or(|t| t.elapsed() >= PURGE) {
            self.purged = Some(Instant::now());
            network::purge(c, HISTORY_DAYS).await?;
        }
        let changes = sys::apply(c, &steps, |w| text(st, w)).await?;
        for ch in changes.iter().filter(|c| c.event == "raised") {
            info!(node = %ch.node, what = %ch.what, priority = ch.priority, "system alarm: {}", ch.message);
        }
        sys::set_cursor(c, me, events.last().map(|e| e.id)).await?;
        Ok(())
    }
}

/// Read, and where this runtime holds the lease evaluate, the system alarms.
pub fn spawn(st: Arc<ApiState>) {
    if super::CONN.get().is_none() {
        return;
    }
    ON.store(true, Ordering::Relaxed);
    // Both servers of a pair have the same node; the lease needs the VM.
    let me = skipper_monitor::hostname();
    tokio::spawn(async move {
        let mut client: Option<Client> = None;
        let mut eval = Evaluator::default();
        let mut evaluated: Option<Instant> = None;
        let mut warned = false;
        let mut tick = tokio::time::interval(READ);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tick.tick().await;
            let c = match client.take().filter(|c| !c.is_closed()) {
                Some(c) => client.insert(c),
                None => match connect().await {
                    Ok(c) => client.insert(c),
                    Err(e) => {
                        LEADER.store(false, Ordering::Relaxed);
                        if !std::mem::replace(&mut warned, true) {
                            warn!(error = %e, "system alarms wait for the monitor database");
                        }
                        continue;
                    }
                },
            };
            let r: anyhow::Result<()> = async {
                if evaluated.is_none_or(|t| t.elapsed() >= EVALUATE) {
                    evaluated = Some(Instant::now());
                    let lead = if may_lead(&st) {
                        sys::lead(c, &me, LEASE_TTL_S).await?
                    } else {
                        if leader() {
                            sys::release(c, &me).await?;
                        }
                        None
                    };
                    if LEADER.swap(lead.is_some(), Ordering::Relaxed) != lead.is_some() {
                        info!(leader = lead.is_some(), "evaluating the system alarms");
                    }
                    if let Some(cursor) = lead {
                        eval.round(&st, c, &me, cursor).await?;
                    }
                }
                let active = st.live.role.read().is_ok_and(|r| *r == "active");
                super::engine::poll(c, &me, active).await?;
                let list = sys::list(c).await?;
                install(&st, list.iter().filter_map(state).collect());
                Ok(())
            }
            .await;
            match r {
                Ok(()) => warned = false,
                Err(e) => {
                    client = None;
                    if !std::mem::replace(&mut warned, true) {
                        warn!(error = %e, "system alarms not read");
                    }
                }
            }
        }
    });
}

fn transition(ch: &Change, user: &str) -> Transition {
    let event = match ch.event {
        "acked" => AlarmEvent::Acked,
        "normal" => AlarmEvent::Normal,
        "cleared" => AlarmEvent::Cleared,
        _ => AlarmEvent::Raised,
    };
    Transition {
        ts: Utc::now(),
        tag: Arc::from(format!("{PREFIX}{}", ch.node)),
        alarm: ch.what.clone(),
        event,
        priority: ch.priority,
        message: ch.message.clone(),
        value: None,
        user: Some(user.to_string()),
        reason: None,
        until: None,
    }
}

/// Tag and alarm.
type Items = Vec<(String, String)>;

/// Take the system alarms out of `items`: (system alarms, the others).
pub fn split(items: Items) -> (Items, Items) {
    items.into_iter().partition(|(tag, _)| is_system(tag))
}

/// Acknowledge system alarms (tag, alarm); the transitions are for the audit trail.
pub async fn ack(
    st: &ApiState,
    items: &[(String, String)],
    user: &str,
) -> Result<Vec<Transition>, String> {
    if !ON.load(Ordering::Relaxed) {
        return Err("no monitor database on this server".into());
    }
    let pairs: Vec<(String, String)> = items
        .iter()
        .filter_map(|(t, a)| Some((t.strip_prefix(PREFIX)?.to_string(), a.clone())))
        .collect();
    let mut c = connect().await.map_err(|e| e.to_string())?;
    let changes = sys::ack(&mut c, &pairs, user)
        .await
        .map_err(|e| e.to_string())?;
    // Show it at once, not at the next read.
    if let Ok(list) = sys::list(&c).await {
        install(st, list.iter().filter_map(state).collect());
    }
    Ok(changes.iter().map(|ch| transition(ch, user)).collect())
}

/// For the page: the alarms now and what happened to them.
pub async fn overview(c: &Client) -> Result<Jv, tokio_postgres::Error> {
    Ok(json!({
        "alarms": sys::list(c).await?,
        "history": sys::history(c, 200).await?,
        "leader": c.query_opt("SELECT holder, until > now() FROM mon_lease WHERE name = $1", &[&sys::LEASE]).await?
            .map(|r| json!({ "node": r.get::<_, String>(0), "valid": r.get::<_, bool>(1) })),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_row_from_the_database() {
        let r = json!({
            "node": "plc-1a", "what": "disk:/var", "kind": "disk", "phase": "returned_unacked",
            "priority": 300, "message": "Disk", "message_i18n": { "nl": "Schijf" },
            "raised_at": "2026-12-23T10:00:00Z", "changed_at": "2026-12-23T10:01:00Z",
            "acked_by": null, "count": 2
        });
        let (s, kind) = state(&r).expect("state");
        assert_eq!(&*s.tag, "system/plc-1a");
        assert_eq!(s.phase, Phase::ReturnedUnacked);
        assert_eq!(s.count, 2);
        assert_eq!(kind, "disk");
        let row = row(&s, Some("disk"));
        assert_eq!(row["object"], "plc-1a");
        assert_eq!(row["area"], AREA);
        assert_eq!(row["message_i18n"]["nl"], "Schijf");
        let (sys, rest) = split(vec![
            ("system/plc-1a".into(), "cpu".into()),
            ("TA100100.Level".into(), "Hi".into()),
        ]);
        assert_eq!((sys.len(), rest.len()), (1, 1));
    }
}
