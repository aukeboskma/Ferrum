//! The runtime's part of the central system monitoring (crate `skipper-monitor`).
//!
//! Every switch-over, every start and end of buffering, every lost PLC connection and every
//! script error becomes an event **with its cause**, decided here where the facts are: the
//! node that fences itself knows that the configuration database did not answer, the node
//! that takes over knows the other one stopped renewing its lease. Events always go to the
//! journal; with `[monitor]` they also go to the `skipper_monitor` database (buffered on
//! disk while it is away) and show on the page *System*.

use crate::api::{require, ApiState, Live};
use crate::auth::Role;
use axum::extract::{Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::{json, Value as Jv};
use skipper_config::LeaseOutcome;
use skipper_monitor::{cause, ComponentReport, Event, Health, Severity, Sink, SinkConfig};
use skipper_s7::LinkState;
use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

pub mod alarms;
mod dashboard;
pub mod engine;
mod limits;
pub(crate) mod logs;
mod network;

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MonitorConfig {
    /// The `skipper_monitor` database; `${VAR}` comes from the environment.
    pub conn: String,
    /// Events kept on disk while the database is away, beyond this the oldest go.
    #[serde(default = "spool_mb")]
    pub spool_max_mb: u64,
}

fn spool_mb() -> u64 {
    200
}

static SINK: OnceLock<Sink> = OnceLock::new();
static CONN: OnceLock<String> = OnceLock::new();

/// Start the writer when `[monitor]` is set. Call once, early.
pub fn start(cfg: &crate::config::Config) -> anyhow::Result<()> {
    let Some(m) = &cfg.monitor else {
        return Ok(());
    };
    let conn = crate::config::expand_env(&m.conn)?;
    let mut sc = SinkConfig::new(conn.clone());
    sc.spool_dir = cfg.storage.spool_dir.as_ref().map(|d| d.join("monitor"));
    sc.spool_max_bytes = m.spool_max_mb.max(1) * 1024 * 1024;
    let _ = SINK.set(Sink::start(sc));
    let _ = CONN.set(conn);
    Ok(())
}

/// Write an event to the journal and, with `[monitor]`, to the database.
pub fn emit(e: Event) {
    match SINK.get() {
        Some(s) => s.emit(e),
        None => e.log(),
    }
}

fn report(r: ComponentReport) {
    if let Some(s) = SINK.get() {
        s.component(r);
    }
}

fn version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

// --- redundancy ----------------------------------------------------------------------

/// The last lease renewals of this node, to tell why a switch-over happened.
pub struct LeaseWatch {
    group: String,
    me: String,
    ttl: Duration,
    recent: VecDeque<(DateTime<Utc>, u64, Option<String>)>,
    /// This server runs the scripts and reads no PLCs.
    scripts: bool,
}

impl LeaseWatch {
    pub fn new(group: &str, me: &str, ttl: Duration) -> LeaseWatch {
        engine::set_group(group, false);
        LeaseWatch {
            group: group.to_string(),
            me: me.to_string(),
            ttl,
            recent: VecDeque::new(),
            scripts: false,
        }
    }

    pub fn for_scripts(self) -> LeaseWatch {
        engine::set_group(&self.group, true);
        LeaseWatch {
            scripts: true,
            ..self
        }
    }

    /// Record one renewal: how long the database took, and the error if it failed.
    pub fn record(&mut self, took: Duration, error: Option<&str>) {
        let ms = took.as_millis() as u64;
        self.recent
            .push_back((Utc::now(), ms, error.map(str::to_string)));
        while self.recent.len() > 60 {
            self.recent.pop_front();
        }
        // Slow renewals come before a fencing: report them while there is still time.
        if error.is_none() && took > self.ttl / 5 {
            emit(
                Event::new("runtime", "lease_slow", Severity::Warning, format!(
                    "renewing the lease of {} took {ms} ms (fencing at {} ms without renewal)",
                    self.group,
                    (self.ttl * 4 / 5).as_millis()
                ))
                .cause("slow_database")
                .params(json!({ "group": self.group, "ms": ms, "fence_ms": (self.ttl * 4 / 5).as_millis() as u64 }))
                .object(self.group.clone())
                .repeats(format!("lease_slow:{}", self.group)),
            );
        }
    }

    fn black_box(&self) -> Jv {
        Jv::Array(
            self.recent
                .iter()
                .map(|(t, ms, e)| json!({ "at": t, "ms": ms, "error": e }))
                .collect(),
        )
    }

    /// This node took over. The cause comes from who had the lease before.
    pub fn became_active(&self, d: &LeaseOutcome) {
        let (cause, sev, msg) = match (&d.previous, d.expired_ms) {
            (Some(p), Some(ms)) if p != &self.me => (
                "expired",
                Severity::Warning,
                format!(
                    "{} is now active for {}: {p} stopped renewing its lease ({:.0} ms ago)",
                    self.me,
                    self.group,
                    ms.max(0.0)
                ),
            ),
            (Some(_), _) => (
                "own_lease",
                Severity::Info,
                format!(
                    "{} is active again for {} with its own lease",
                    self.me, self.group
                ),
            ),
            (None, _) => (
                "free",
                Severity::Info,
                format!(
                    "{} is now active for {}: the lease was free (handed over or first start)",
                    self.me, self.group
                ),
            ),
        };
        emit(
            Event::new("runtime", "switchover", sev, msg)
                .cause(cause)
                .params(json!({ "group": self.group, "node": self.me, "previous": d.previous, "expired_ms": d.expired_ms.map(|m| m.max(0.0).round()) }))
                .details(json!({ "renewals": self.black_box() }))
                .object(self.group.clone()),
        );
    }

    /// Another node holds the lease, so this one became standby.
    pub fn became_standby(&self, holder: Option<&str>) {
        emit(
            Event::new(
                "runtime",
                "standby",
                Severity::Warning,
                format!(
                    "{} became standby for {}: {} holds the lease",
                    self.me,
                    self.group,
                    holder.unwrap_or("another server")
                ),
            )
            .cause("lost_to_other")
            .params(json!({ "group": self.group, "node": self.me, "holder": holder }))
            .details(json!({ "renewals": self.black_box() }))
            .object(self.group.clone()),
        );
    }

    /// This node stopped its drivers because it could not renew its lease in time.
    pub fn fenced(&self, error: &str, since_renewal: Duration) {
        let c = cause::classify(error);
        let (kind, what) = if self.scripts {
            ("scripts_fencing", "running scripts")
        } else {
            ("fencing", "reading PLCs")
        };
        emit(
            Event::new("runtime", kind, Severity::Critical, format!(
                "{} stopped {what} for {}: no lease renewal for {} ms; {error} ({})",
                self.me,
                self.group,
                since_renewal.as_millis(),
                cause::advice(c)
            ))
            .cause(c)
            .params(json!({ "group": self.group, "node": self.me, "ms": since_renewal.as_millis() as u64, "error": error }))
            .details(json!({ "error": error, "renewals": self.black_box() }))
            .object(self.group.clone()),
        );
    }

    /// Clean stop: the lease is handed over at once.
    pub fn handed_over(&self) {
        emit(
            Event::new(
                "runtime",
                "handover",
                Severity::Info,
                format!("{} stops and hands {} over", self.me, self.group),
            )
            .cause("shutdown")
            .params(json!({ "group": self.group, "node": self.me }))
            .object(self.group.clone()),
        );
    }
}

/// The runtime started; with the reason the previous run ended when systemd knows it.
pub fn started(deployment: Option<i64>) {
    let node = skipper_monitor::hostname();
    emit(
        Event::new(
            "runtime",
            "started",
            Severity::Info,
            format!("runtime {} {} started", node, version()),
        )
        .params(json!({ "node": node, "version": version(), "deployment": deployment })),
    );
}

/// The configuration database did not answer the deployment poll.
pub fn config_db_unavailable(error: &str) {
    let c = cause::classify(error);
    emit(
        Event::new(
            "config_db",
            "config_db",
            Severity::Warning,
            format!(
                "configuration database unavailable: {error} ({})",
                cause::advice(c)
            ),
        )
        .cause(c)
        .params(json!({ "error": error }))
        .repeats(format!("config_db:{c}")),
    );
}

pub fn deploy_failed(error: &str) {
    emit(
        Event::new(
            "runtime",
            "deploy_failed",
            Severity::Error,
            format!("new deployment cannot be loaded, the running one stays: {error}"),
        )
        .cause("deploy")
        .params(json!({ "error": error }))
        .repeats("deploy_failed"),
    );
}

// --- scripts -------------------------------------------------------------------------

/// A script server without values of any node leaves the scripts to its partner.
pub fn scripts_without_values(node: &str, group: &str, after: Duration) {
    let s = after.as_secs();
    emit(
        Event::new(
            "runtime",
            "scripts_no_values",
            Severity::Error,
            format!("{node} stops the scripts of {group}: no values of any PLC server for {s} s"),
        )
        .cause("no_values")
        .params(json!({ "node": node, "group": group, "after_s": s }))
        .object(group),
    );
}

/// The scripts of the deployment do not start: these nodes still run them.
pub fn scripts_wait(group: &str, nodes: &[String]) {
    let nodes = nodes.join(", ");
    emit(
        Event::new(
            "runtime",
            "scripts_wait",
            Severity::Error,
            format!("scripts do not start on {group}: {nodes} still runs scripts itself"),
        )
        .cause("old_deployment")
        .params(json!({ "group": group, "nodes": nodes }))
        .object(group),
    );
}

/// Template and version of the instance a script belongs to (`<instance>.<script>`).
fn script_object(live: &Live, script: &str) -> (Option<String>, Jv) {
    let instance = script.rsplit_once('.').map(|(i, _)| i.to_string());
    let info = instance.as_ref().and_then(|i| {
        let objects = live.objects.read().ok()?;
        objects.iter().find(|o| &o.name == i).map(|o| json!({ "template": o.template, "template_version": o.template_version, "version": o.version }))
    });
    (instance, info.unwrap_or_else(|| json!({})))
}

pub fn script_error(live: &Live, script: &str, msg: &str, detail: &Jv, trigger: Option<&str>) {
    let (instance, obj) = script_object(live, script);
    let text = detail["text"].as_str().unwrap_or_default();
    let mut message = format!("script {script} failed: {msg}");
    if !text.is_empty() {
        message.push_str(&format!(" at `{text}`"));
    }
    if let Some(t) = trigger {
        message.push_str(&format!("; started by {t}"));
    }
    let mut e = Event::new(format!("script:{script}"), "script_error", Severity::Warning, message)
        .cause("exception")
        .params(json!({ "script": script, "msg": msg, "text": text, "type": detail["type"], "trigger": trigger, "template": obj["template"], "template_version": obj["template_version"] }))
        .details(json!({ "trace": detail["trace"], "trigger": trigger, "object": obj }))
        .repeats(format!("script_error:{script}:{msg}"));
    if let Some(i) = instance {
        e = e.object(i);
    }
    emit(e);
}

pub fn script_compile(live: &Live, script: &str, msg: &str) {
    let (instance, obj) = script_object(live, script);
    let mut e = Event::new(format!("script:{script}"), "script_compile", Severity::Error, format!("script {script} does not compile: {msg}"))
        .cause("syntax")
        .params(json!({ "script": script, "msg": msg, "template": obj["template"], "template_version": obj["template_version"] }))
        .details(json!({ "object": obj }))
        .repeats(format!("script_compile:{script}"));
    if let Some(i) = instance {
        e = e.object(i);
    }
    emit(e);
}

pub fn script_log(script: &str, level: &str, msg: &str) {
    let sev = if level == "error" {
        Severity::Error
    } else {
        Severity::Warning
    };
    emit(
        Event::new(
            format!("script:{script}"),
            "script_message",
            sev,
            format!("script {script}: {msg}"),
        )
        .cause("script")
        .params(json!({ "script": script, "msg": msg }))
        .repeats(format!("script_message:{script}:{msg}")),
    );
}

pub fn script_write_failed(script: &str, tag: &str, error: &str) {
    emit(
        Event::new(
            format!("script:{script}"),
            "script_write",
            Severity::Warning,
            format!("script {script} could not write {tag}: {error}"),
        )
        .cause("write")
        .params(json!({ "script": script, "tag": tag, "error": error }))
        .repeats(format!("script_write:{script}:{tag}")),
    );
}

pub fn script_restart(live: &Live, reason: &str, disabled: Option<&str>, hang: Option<&Jv>) {
    match (disabled, hang) {
        (Some(script), hang) => {
            let (instance, obj) = script_object(live, script);
            let h = hang.cloned().unwrap_or_else(|| json!({}));
            let at = match (h["line"].as_u64(), h["text"].as_str()) {
                (Some(l), Some(t)) => format!(" on line {l}: `{t}`"),
                (Some(l), None) => format!(" on line {l}"),
                _ => String::new(),
            };
            let mut e = Event::new(format!("script:{script}"), "script_timeout", Severity::Error, format!(
                "script {script} hung{at} for more than {} ms and is disabled until the next deployment{}",
                h["timeout_ms"].as_u64().unwrap_or(0),
                h["trigger"].as_str().map(|t| format!("; started by {t}")).unwrap_or_default()
            ))
            .cause("hung")
            .params(json!({ "script": script, "line": h["line"], "text": h["text"], "timeout_ms": h["timeout_ms"], "trigger": h["trigger"], "template": obj["template"], "template_version": obj["template_version"] }))
            .details(json!({ "hang": h, "object": obj }));
            if let Some(i) = instance {
                e = e.object(i);
            }
            emit(e);
        }
        (None, _) => emit(
            Event::new(
                "script_host",
                "script_host",
                Severity::Error,
                format!("the script host stopped and restarts: {reason}"),
            )
            .cause("host_stopped")
            .params(json!({ "reason": reason }))
            .repeats(format!("script_host:{reason}")),
        ),
    }
}

// --- watching drivers, historian and health -----------------------------------------

#[derive(Default)]
struct PlcState {
    connected: bool,
    since: Option<Instant>,
    reported: bool,
}

#[derive(Default)]
struct Watch {
    plcs: HashMap<String, PlcState>,
    hist_down: Option<(Instant, DateTime<Utc>, u64, u64)>,
    hist_reported: bool,
    hist_draining: Option<u64>,
    spool_level: u8,
    lost_bytes: u64,
    lost_samples: u64,
    started: Option<Instant>,
}

/// Grace after the start before a PLC or the historian that never connected counts.
const GRACE: Duration = Duration::from_secs(15);

impl Watch {
    fn drivers(&mut self, live: &Live) {
        let now: Vec<(String, LinkState)> = live
            .drivers
            .read()
            .map(|d| {
                d.iter()
                    // Switches and UPSes have events of their own.
                    .filter(|(n, _)| !crate::snmp::follows(n))
                    .map(|(n, d)| (n.clone(), d.status().borrow().state.clone()))
                    .collect()
            })
            .unwrap_or_default();
        self.plcs.retain(|n, s| {
            let here = now.iter().any(|(m, _)| m == n);
            if !here && s.reported {
                // Without this the alarm about it would never end.
                emit(plc_dropped(n));
            }
            here
        });
        for (name, state) in now {
            let s = self.plcs.entry(name.clone()).or_insert_with(|| PlcState {
                since: Some(Instant::now()),
                ..Default::default()
            });
            match state {
                LinkState::Connected { .. } => {
                    if !s.connected && s.reported {
                        let down = s.since.map_or(0, |t| t.elapsed().as_secs());
                        emit(
                            Event::new(
                                format!("plc:{name}"),
                                "plc_back",
                                Severity::Info,
                                format!("PLC {name} connected again after {down} s"),
                            )
                            .cause("cleared")
                            .params(json!({ "plc": name, "down_s": down }))
                            .object(name.clone()),
                        );
                    }
                    *s = PlcState {
                        connected: true,
                        since: Some(Instant::now()),
                        reported: false,
                    };
                }
                LinkState::Disconnected { error, .. } => {
                    let first = !s.connected && s.since.is_some_and(|t| t.elapsed() < GRACE);
                    if s.connected || (!s.reported && !first) {
                        let c = cause::classify(&error);
                        let was = s.connected;
                        emit(
                            Event::new(
                                format!("plc:{name}"),
                                "plc_lost",
                                Severity::Error,
                                if was {
                                    format!("connection to PLC {name} lost: {error}")
                                } else {
                                    format!("PLC {name} cannot be reached: {error}")
                                },
                            )
                            .cause(c)
                            .params(json!({ "plc": name, "error": error, "never": !was }))
                            .details(json!({ "error": error }))
                            .object(name.clone()),
                        );
                        if was {
                            s.since = Some(Instant::now());
                        }
                        s.connected = false;
                        s.reported = true;
                    }
                }
                LinkState::Connecting | LinkState::Stopped => {}
            }
        }
    }

    fn historian(&mut self, live: &Live, spool_max: u64) {
        let Some(rx) = live.diagnostics.historian.get() else {
            return;
        };
        let h = rx.borrow().clone();
        let started = *self.started.get_or_insert_with(Instant::now);
        if historian_idle(live, &h) {
            // Nothing to write, so no connection: that is not buffering.
            if let (Some((t, since, ..)), true) = (self.hist_down.take(), self.hist_reported) {
                emit(
                    Event::new(
                        "historian",
                        "buffering_end",
                        Severity::Info,
                        "nothing is waiting for the historian any more",
                    )
                    .cause("cleared")
                    .params(json!({ "since": since, "duration_s": t.elapsed().as_secs(), "spooled": 0, "waiting_mb": 0 })),
                );
            }
            self.hist_reported = false;
        } else if !h.connected {
            let down =
                self.hist_down
                    .get_or_insert((Instant::now(), Utc::now(), h.spooled, h.forwarded));
            if !self.hist_reported
                && (started.elapsed() > GRACE || down.0.elapsed() > Duration::from_secs(5))
            {
                self.hist_reported = true;
                let err = h
                    .last_error
                    .clone()
                    .unwrap_or_else(|| "no connection yet".into());
                let c = cause::classify(&err);
                emit(
                    Event::new(
                        "historian",
                        "buffering_start",
                        Severity::Warning,
                        format!(
                            "historian buffers on local disk since {}: {err} ({})",
                            down.1.format("%H:%M:%S"),
                            cause::advice(c)
                        ),
                    )
                    .cause(c)
                    .params(json!({ "error": err, "since": down.1, "spool": spool_max > 0 }))
                    .details(json!({ "error": err, "stats": h })),
                );
            }
        } else if let Some((t, since, spooled, forwarded)) = self.hist_down.take() {
            if self.hist_reported {
                let secs = t.elapsed().as_secs();
                let n = h.spooled.saturating_sub(spooled);
                emit(
                    Event::new("historian", "buffering_end", Severity::Info, format!(
                        "historian writes to the database again after {secs} s; {n} samples were buffered and are being forwarded"
                    ))
                    .cause("cleared")
                    .params(json!({ "since": since, "duration_s": secs, "spooled": n, "waiting_mb": h.spool_bytes / 1_048_576 }))
                    .details(json!({ "stats": h })),
                );
                self.hist_draining = Some(forwarded);
            }
            self.hist_reported = false;
        }
        if let (Some(from), true) = (self.hist_draining, h.connected && h.spool_bytes == 0) {
            emit(
                Event::new(
                    "historian",
                    "spool_drained",
                    Severity::Info,
                    format!(
                        "all buffered samples are in the database ({} forwarded)",
                        h.forwarded.saturating_sub(from)
                    ),
                )
                .cause("cleared")
                .params(json!({ "forwarded": h.forwarded.saturating_sub(from) })),
            );
            self.hist_draining = None;
        }
        if spool_max > 0 {
            let pct = h.spool_bytes as f64 / spool_max as f64 * 100.0;
            let level = u8::from(pct >= 50.0) + u8::from(pct >= 80.0);
            if level > self.spool_level {
                emit(
                    Event::new("historian", "spool_filling", if level == 2 { Severity::Error } else { Severity::Warning }, format!(
                        "historian spool is {pct:.0} % full ({} MB); beyond 100 % the oldest data is lost",
                        h.spool_bytes / 1_048_576
                    ))
                    .cause("spool")
                    .params(json!({ "pct": pct.round(), "mb": h.spool_bytes / 1_048_576 })),
                );
            }
            self.spool_level = level;
        }
        if h.spool_dropped_bytes > self.lost_bytes || h.dropped > self.lost_samples {
            emit(
                Event::new("historian", "data_lost", Severity::Error, format!(
                    "process data lost: {} samples dropped from memory, {} MB from a full spool",
                    h.dropped.saturating_sub(self.lost_samples),
                    h.spool_dropped_bytes.saturating_sub(self.lost_bytes) / 1_048_576
                ))
                .cause("spool_full")
                .params(json!({ "samples": h.dropped.saturating_sub(self.lost_samples), "mb": h.spool_dropped_bytes.saturating_sub(self.lost_bytes) / 1_048_576 }))
                .repeats("data_lost"),
            );
            self.lost_bytes = h.spool_dropped_bytes;
            self.lost_samples = h.dropped;
        }
    }
}

/// The writer connects at the first sample. A standby has none, and neither has an active
/// server without PLCs.
fn historian_idle(live: &Live, h: &skipper_historian::HistorianStats) -> bool {
    !h.connected
        && h.buffered == 0
        && h.spool_bytes == 0
        && (h.last_error.is_none() || live.role.read().is_ok_and(|r| *r == "standby"))
}

/// A PLC that was lost, and that this server no longer reads: standby, or moved by a deploy.
fn plc_dropped(name: &str) -> Event {
    Event::new(
        format!("plc:{name}"),
        "plc_dropped",
        Severity::Info,
        format!("PLC {name} is no longer read by this server"),
    )
    .cause("cleared")
    .params(json!({ "plc": name }))
    .object(name)
}

/// The internal tags have a driver as well, but are no PLC.
fn own_tags(driver: &str) -> bool {
    skipper_model::internal::node_of(driver).is_some()
}

/// Health of this runtime in one line, and the facts behind it.
fn health(live: &Live, node: &str) -> ComponentReport {
    let role = live.role.read().map(|r| *r).unwrap_or("unknown");
    let drivers: Vec<(String, bool)> = live
        .drivers
        .read()
        .map(|d| {
            d.iter()
                .filter(|(n, _)| !crate::snmp::follows(n) && !own_tags(n))
                .map(|(n, d)| {
                    (
                        n.clone(),
                        matches!(d.status().borrow().state, LinkState::Connected { .. }),
                    )
                })
                .collect()
        })
        .unwrap_or_default();
    let up = drivers.iter().filter(|d| d.1).count();
    // Per PLC its scan groups: asked and real interval, how long a cycle takes.
    let plcs: Vec<Jv> = live
        .drivers
        .read()
        .map(|d| {
            d.iter()
                .filter(|(n, _)| !own_tags(n))
                .map(|(n, d)| {
                    let s = d.status().borrow().clone();
                    json!({
                        "name": n,
                        "connected": matches!(s.state, LinkState::Connected { .. }),
                        "overruns": s.overruns,
                        "item_errors": s.item_errors,
                        "scan_groups": s.scan_groups,
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    let kind = match live.screen.get() {
        Some(s) if s.runs_scripts.get().is_some() => "scripts",
        Some(_) => "screen",
        None => "plc",
    };
    let hist = live.diagnostics.historian.get().map(|r| r.borrow().clone());
    let scripts = live.scripts.read().map(|s| s.clone()).unwrap_or_default();
    let disabled = scripts
        .values()
        .filter(|s| {
            s.last_error
                .as_deref()
                .is_some_and(|e| e.starts_with("timeout"))
        })
        .count();
    let failing = scripts.values().filter(|s| s.last_error.is_some()).count();
    let mut h = Health::Ok;
    let mut parts = vec![role.to_string()];
    if role != "standby" {
        if !drivers.is_empty() {
            parts.push(format!("{up} of {} PLCs connected", drivers.len()));
            if up == 0 {
                h = h.worst(Health::Fault);
            } else if up < drivers.len() {
                h = h.worst(Health::Degraded);
            }
        }
        if !scripts.is_empty() {
            parts.push(format!(
                "{} scripts, {failing} with errors, {disabled} disabled",
                scripts.len()
            ));
            if failing > 0 {
                h = h.worst(Health::Degraded);
            }
        }
    }
    match &hist {
        Some(s) if historian_idle(live, s) => {}
        Some(s) if !s.connected => {
            parts.push("historian buffers".into());
            h = h.worst(Health::Degraded);
        }
        Some(s) if s.spool_bytes > 0 => parts.push("historian forwards its buffer".into()),
        _ => {}
    }
    let mqtt = live.mqtt.read().ok();
    let mqtt = mqtt.and_then(|m| m.as_ref().map(|r| r.borrow().clone()));
    if (mqtt.as_ref()).is_some_and(|m| !m.connected && m.last_error.is_some()) {
        parts.push("not connected to the MQTT broker".into());
        h = h.worst(Health::Degraded);
    }
    let sink = SINK.get().map(Sink::status);
    ComponentReport {
        node: skipper_monitor::hostname(),
        component: "runtime".into(),
        health: h,
        summary: parts.join("; "),
        version: version().into(),
        interval_s: 5,
        data: json!({
            "node": node,
            "role": role,
            "deployment": live.deployment.read().ok().and_then(|d| *d),
            "plcs": plcs,
            "group": engine::group().unwrap_or_else(|| node.to_string()),
            "kind": kind,
            "historian": hist,
            "mqtt": mqtt,
            "scripts": scripts,
            "monitor": sink,
            "threads": std::thread::available_parallelism().map_or(1, |n| n.get()),
        }),
    }
}

/// Watch drivers and historian every second; report health every 5 s.
pub fn watch(live: Arc<Live>, node: String, spool_max: u64) {
    tokio::spawn(async move {
        let mut w = Watch::default();
        let mut network = network::Network::default();
        let mut tick = tokio::time::interval(Duration::from_secs(1));
        let mut n = 0u64;
        loop {
            tick.tick().await;
            w.drivers(&live);
            w.historian(&live, spool_max);
            network.round(n);
            if n % 5 == 0 {
                report(health(&live, &node));
                engine::report_layout(&node);
            }
            n += 1;
        }
    });
}

// --- page ---------------------------------------------------------------------------

type St = Arc<ApiState>;

pub fn routes() -> Router<St> {
    Router::new()
        .route("/system", get(page))
        .route("/system-broker.js", get(broker_js))
        .route("/api/system/overview", get(overview))
        .route("/api/system/events", get(events))
        .route("/api/system/trend", get(trend))
        .merge(limits::routes())
        .merge(logs::routes())
        .merge(dashboard::routes())
}

async fn page(State(st): State<St>, h: HeaderMap) -> Response {
    if let Err(r) = require(&st, &h, Role::Viewer) {
        return r;
    }
    Html(include_str!("../web/system.html")).into_response()
}

static CLIENT: tokio::sync::Mutex<Option<tokio_postgres::Client>> =
    tokio::sync::Mutex::const_new(None);

/// Run a read with the shared connection, connecting when needed.
async fn with_db<F, Fut>(f: F) -> Response
where
    F: FnOnce(tokio_postgres::Client) -> Fut,
    Fut: std::future::Future<Output = (tokio_postgres::Client, Result<Jv, tokio_postgres::Error>)>,
{
    let Some(conn) = CONN.get() else {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "no_monitor" })),
        )
            .into_response();
    };
    let mut slot = CLIENT.lock().await;
    let client = match slot.take().filter(|c| !c.is_closed()) {
        Some(c) => c,
        None => {
            let fut = skipper_pg::connect(conn);
            match tokio::time::timeout(Duration::from_secs(5), fut).await {
                Ok(Ok((c, connection))) => {
                    tokio::spawn(connection);
                    c
                }
                Ok(Err(e)) => return unavailable(&e.to_string()),
                Err(_) => return unavailable("monitor database does not answer"),
            }
        }
    };
    let (client, r) = f(client).await;
    *slot = Some(client);
    match r {
        Ok(v) => Json(v).into_response(),
        Err(e) => unavailable(&e.to_string()),
    }
}

fn unavailable(e: &str) -> Response {
    // The connection string stays on the server; the cause is enough for the page.
    (
        StatusCode::SERVICE_UNAVAILABLE,
        Json(json!({ "error": "unavailable", "cause": cause::classify(e) })),
    )
        .into_response()
}

async fn broker_js() -> Response {
    let kind = [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")];
    (kind, include_str!("../web/system-broker.js")).into_response()
}

async fn overview(State(st): State<St>, h: HeaderMap) -> Response {
    if let Err(r) = require(&st, &h, Role::Viewer) {
        return r;
    }
    with_db(|c| async move {
        let r = skipper_monitor::read::overview(&c).await;
        (c, r)
    })
    .await
}

#[derive(Deserialize)]
struct EventsQ {
    node: Option<String>,
    severity: Option<String>,
    kind: Option<String>,
    q: Option<String>,
    before: Option<i64>,
    limit: Option<i64>,
}

async fn events(State(st): State<St>, h: HeaderMap, Query(q): Query<EventsQ>) -> Response {
    if let Err(r) = require(&st, &h, Role::Viewer) {
        return r;
    }
    let f = skipper_monitor::read::EventFilter {
        node: q.node.filter(|s| !s.is_empty()),
        min_severity: q.severity.filter(|s| !s.is_empty()),
        kind: q.kind.filter(|s| !s.is_empty()),
        text: q.q.filter(|s| !s.is_empty()),
        before: q.before,
        limit: q.limit.unwrap_or(200),
        // Tracebacks and raw errors can show internals: engineers only.
        without_details: require(&st, &h, Role::Engineer).is_err(),
    };
    with_db(|c| async move {
        let r = skipper_monitor::read::events(&c, &f).await;
        (c, r)
    })
    .await
}

#[derive(Deserialize)]
struct TrendQ {
    node: String,
    key: String,
    minutes: Option<i32>,
}

async fn trend(State(st): State<St>, h: HeaderMap, Query(q): Query<TrendQ>) -> Response {
    if let Err(r) = require(&st, &h, Role::Viewer) {
        return r;
    }
    with_db(|c| async move {
        let r = skipper_monitor::read::trend(&c, &q.node, &q.key, q.minutes.unwrap_or(60)).await;
        (c, r)
    })
    .await
}
