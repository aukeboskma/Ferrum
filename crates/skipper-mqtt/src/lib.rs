//! # skipper-mqtt
//!
//! Publishes process values and alarms to an MQTT broker, so that camera
//! systems, dashboards and other applications can show them without a
//! coupling of their own (a *unified namespace*).
//!
//! ## Topics
//!
//! The topic follows the ISA-95 / ISA-88 equipment hierarchy of the deployed
//! objects, below a configurable prefix (usually the site):
//!
//! ```text
//! <prefix>/<area>/<cell>/<unit>/<instance>/<attribute>          value (retained)
//! <prefix>/<…>/<instance>/<attribute>/alarm/<alarm>             alarm state (retained)
//! <prefix>/_alarms/summary                                      counts + most urgent (retained)
//! <prefix>/_alarms/events                                       every alarm transition
//! <prefix>/_skipper/node/<node>                                  node online/offline (retained, last will)
//! <prefix>/_skipper/active                                       which node publishes (retained)
//! ```
//!
//! With several servers that each read their own PLCs, `_alarms/summary` and `_skipper/active`
//! have the name of the server behind them ([`MqttConfig::group`]).
//!
//! ## Load
//!
//! * Only attributes with *publish* switched on are sent, and only when they
//!   change by at least their publish deadband (a quality change always counts).
//! * Changes are collected for `flush_ms`; a tag that changes several times in
//!   that window is sent once, with its latest value.
//! * Values are retained, so a consumer that connects later gets the current
//!   value at once and there is no need to re-send unchanged values.
//! * When the broker is slow or away, the queue is bounded: only the newest
//!   value per tag waits. After a reconnect everything is sent once again, so
//!   retained values are correct even if the broker lost them.
//!
//! Receiving values from other devices is in [`receive`].
//!
//! Only the active node publishes; the runtime starts and stops the publisher
//! together with the drivers.

pub mod config;
pub mod payload;
pub mod receive;
pub mod trial;

pub use config::{AlarmScope, MqttConfig};

use chrono::Utc;
use rumqttc::{
    AsyncClient, ClientError, Event, LastWill, MqttOptions, Packet, QoS, TlsConfiguration,
    Transport,
};
use skipper_alarms::{AlarmState, Transition};
use skipper_core::{Sample, Value};
use skipper_s7::TagUpdate;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::{broadcast, watch};
use tokio::task::JoinHandle;
use tracing::{info, warn};

/// How one tag appears on MQTT.
#[derive(Debug, Clone, PartialEq)]
pub struct TagTopic {
    /// Value topic; alarm topics hang below it.
    pub topic: String,
    /// Publish the value (otherwise the tag is only here for its alarms).
    pub publish: bool,
    /// Publish deadband in engineering units; `None` = every change.
    pub deadband: Option<f64>,
    pub unit: Option<String>,
}

/// Topics of all tags that are published or have alarms.
pub type TopicPlan = HashMap<Arc<str>, TagTopic>;

/// Where the publisher gets its data from.
pub struct Sources {
    pub values: broadcast::Receiver<Arc<Vec<TagUpdate>>>,
    pub alarms: broadcast::Receiver<Arc<Vec<Transition>>>,
    /// Current value of every tag (sent after a (re)connect or when the publisher lagged).
    pub snapshot: Arc<dyn Fn() -> Vec<(Arc<str>, Sample)> + Send + Sync>,
    /// Current alarm list, most urgent first.
    pub alarm_list: Arc<dyn Fn() -> Vec<AlarmState> + Send + Sync>,
    /// Highest priority number of each priority class, for the counts in the summary.
    pub alarm_classes: Arc<dyn Fn() -> Vec<u16> + Send + Sync>,
}

/// Publisher state for logs and the API.
#[derive(Debug, Clone, Default, serde::Serialize)]
pub struct MqttStatus {
    pub connected: bool,
    pub broker: String,
    /// Value topics this node publishes.
    pub topics: usize,
    /// Messages handed to the broker connection since start.
    pub published: u64,
    /// Changes not sent because they fell within the publish deadband.
    pub suppressed: u64,
    /// Changes replaced by a newer value before they were sent (flush window or full queue).
    pub coalesced: u64,
    pub last_error: Option<String>,
}

/// Decides whether a change is worth publishing (deadband per tag).
#[derive(Default)]
pub struct Deadband {
    last: HashMap<Arc<str>, Sample>,
}

impl Deadband {
    pub fn pass(&mut self, tag: &Arc<str>, s: &Sample, deadband: Option<f64>) -> bool {
        let keep = match (self.last.get(tag), deadband) {
            (None, _) => true,
            (Some(l), _) if l.quality != s.quality => true,
            (Some(l), Some(db)) => match (
                l.value.as_ref().and_then(Value::as_f64),
                s.value.as_ref().and_then(Value::as_f64),
            ) {
                (Some(a), Some(b)) => (a - b).abs() >= db,
                _ => l.value != s.value,
            },
            (Some(l), None) => l.value != s.value,
        };
        if keep {
            self.last.insert(tag.clone(), s.clone());
        }
        keep
    }

    /// Forget the last values, so the next value of every tag is sent.
    pub fn reset(&mut self) {
        self.last.clear();
    }
}

/// A running publisher. Dropping it without [`Publisher::shutdown`] aborts it.
pub struct Publisher {
    stop: Option<tokio::sync::oneshot::Sender<()>>,
    task: Option<JoinHandle<()>>,
    status: watch::Receiver<MqttStatus>,
}

impl Drop for Publisher {
    fn drop(&mut self) {
        if let Some(t) = self.task.take() {
            t.abort();
        }
    }
}

/// Error building the connection (bad TLS files and the like).
#[derive(Debug)]
pub struct SetupError(pub String);

impl std::fmt::Display for SetupError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for SetupError {}

fn options(cfg: &MqttConfig, node: &str, will_topic: &str) -> Result<MqttOptions, SetupError> {
    let id = cfg
        .client_id
        .clone()
        .unwrap_or_else(|| format!("skipper-{node}"));
    let mut o = MqttOptions::new(id, cfg.host.clone(), cfg.port());
    o.set_keep_alive(Duration::from_secs(15));
    o.set_clean_session(true);
    o.set_request_channel_capacity(cfg.queue.max(100));
    o.set_max_packet_size(256 * 1024, 256 * 1024);
    o.set_last_will(LastWill::new(
        will_topic,
        node_payload(node, "offline"),
        QoS::AtLeastOnce,
        true,
    ));
    if let Some(u) = &cfg.username {
        o.set_credentials(u.clone(), cfg.password.clone().unwrap_or_default());
    }
    if cfg.tls {
        let read = |p: &std::path::Path| {
            std::fs::read(p).map_err(|e| SetupError(format!("read {}: {e}", p.display())))
        };
        let ca = cfg.ca()?;
        let client_auth = match (&cfg.client_cert, &cfg.client_key) {
            (Some(c), Some(k)) => Some((read(c)?, read(k)?)),
            (None, None) => None,
            _ => return Err(SetupError("client_cert and client_key go together".into())),
        };
        o.set_transport(Transport::tls_with_config(TlsConfiguration::Rustls(
            Arc::new(tls_config(&ca, client_auth)?),
        )));
    }
    Ok(o)
}

/// rustls client configuration with an explicit crypto provider (aws-lc-rs), so it does
/// not depend on which providers other crates switch on.
pub fn tls_config(
    ca: &[u8],
    client_auth: Option<(Vec<u8>, Vec<u8>)>,
) -> Result<rustls::ClientConfig, SetupError> {
    use rustls::pki_types::pem::PemObject;
    use rustls::pki_types::{CertificateDer, PrivateKeyDer};
    let err = |what: &str, e: &dyn std::fmt::Display| SetupError(format!("{what}: {e}"));
    let mut roots = rustls::RootCertStore::empty();
    for c in CertificateDer::pem_slice_iter(ca) {
        let c = c.map_err(|e| err("CA file", &e))?;
        roots.add(c).map_err(|e| err("CA certificate", &e))?;
    }
    if roots.is_empty() {
        return Err(SetupError("CA file holds no certificates".into()));
    }
    let builder = rustls::ClientConfig::builder_with_provider(Arc::new(
        rustls::crypto::aws_lc_rs::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .map_err(|e| err("TLS", &e))?
    .with_root_certificates(roots);
    match client_auth {
        None => Ok(builder.with_no_client_auth()),
        Some((cert, key)) => {
            let certs = CertificateDer::pem_slice_iter(&cert)
                .collect::<Result<Vec<_>, _>>()
                .map_err(|e| err("client certificate", &e))?;
            let key = PrivateKeyDer::from_pem_slice(&key).map_err(|e| err("client key", &e))?;
            builder
                .with_client_auth_cert(certs, key)
                .map_err(|e| err("client certificate", &e))
        }
    }
}

fn node_payload(node: &str, state: &str) -> Vec<u8> {
    serde_json::json!({
        "node": node, "state": state, "version": env!("CARGO_PKG_VERSION"),
        "t": payload::time(Utc::now()),
    })
    .to_string()
    .into_bytes()
}

impl Publisher {
    /// Connect (in the background) and start publishing.
    ///
    /// `known` holds the value topics published by an earlier publisher of this
    /// process; topics that are no longer in `plan` are cleared on the broker
    /// (an empty retained message), so removed objects do not linger.
    pub fn spawn(
        cfg: MqttConfig,
        node: String,
        plan: Arc<TopicPlan>,
        sources: Sources,
        known: Arc<Mutex<HashSet<String>>>,
    ) -> Result<Publisher, SetupError> {
        let node_topic = payload::topic(&cfg.prefix, ["_skipper", "node", &node]);
        let opts = options(&cfg, &node, &node_topic)?;
        let (client, mut eventloop) = AsyncClient::new(opts, cfg.queue.max(100));
        let status = MqttStatus {
            broker: format!("{}:{}", cfg.host, cfg.port()),
            topics: plan.values().filter(|t| t.publish).count(),
            ..Default::default()
        };
        let (status_tx, status_rx) = watch::channel(status);
        let status_tx = Arc::new(status_tx);
        let (conn_tx, conn_rx) = watch::channel(0u64);
        let (stop_tx, stop_rx) = tokio::sync::oneshot::channel();

        // The event loop drives the connection: it must be polled all the time.
        let st = status_tx.clone();
        let stopping = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let quiet = stopping.clone();
        let poller = tokio::spawn(async move {
            let mut connects = 0u64;
            let mut was_error = false;
            loop {
                match eventloop.poll().await {
                    Ok(Event::Incoming(Packet::ConnAck(_))) => {
                        connects += 1;
                        was_error = false;
                        st.send_modify(|s| {
                            s.connected = true;
                            s.last_error = None;
                        });
                        let _ = conn_tx.send(connects);
                    }
                    Ok(Event::Outgoing(rumqttc::Outgoing::Disconnect)) => {
                        st.send_modify(|s| s.connected = false);
                    }
                    Ok(_) => {}
                    Err(_) if quiet.load(std::sync::atomic::Ordering::Relaxed) => {
                        st.send_modify(|s| s.connected = false);
                        return;
                    }
                    Err(e) => {
                        let msg = e.to_string();
                        if !was_error {
                            warn!(error = %msg, "MQTT connection lost; retrying");
                        }
                        was_error = true;
                        st.send_modify(|s| {
                            s.connected = false;
                            s.last_error = Some(msg);
                        });
                        tokio::time::sleep(Duration::from_secs(2)).await;
                    }
                }
            }
        });

        let worker = Worker {
            cfg,
            node,
            node_topic,
            plan,
            client,
            status: status_tx,
            known,
            deadband: Deadband::default(),
            pending: HashMap::new(),
            alarm_dirty: HashSet::new(),
            alarm_events: Vec::new(),
            summary_dirty: false,
            first_connect: true,
            stopping,
        };
        let task = tokio::spawn(worker.run(sources, conn_rx, stop_rx, poller));
        Ok(Publisher {
            stop: Some(stop_tx),
            task: Some(task),
            status: status_rx,
        })
    }

    pub fn status(&self) -> watch::Receiver<MqttStatus> {
        self.status.clone()
    }

    /// Mark this node offline on the broker, send what is queued and disconnect.
    pub async fn shutdown(mut self) {
        if let Some(s) = self.stop.take() {
            let _ = s.send(());
        }
        if let Some(t) = self.task.take() {
            let _ = tokio::time::timeout(Duration::from_secs(3), t).await;
        }
    }
}

struct Worker {
    cfg: MqttConfig,
    node: String,
    node_topic: String,
    plan: Arc<TopicPlan>,
    client: AsyncClient,
    status: Arc<watch::Sender<MqttStatus>>,
    known: Arc<Mutex<HashSet<String>>>,
    deadband: Deadband,
    /// Latest value per tag waiting for the next flush.
    pending: HashMap<Arc<str>, Sample>,
    /// Alarms whose retained state must be sent.
    alarm_dirty: HashSet<(Arc<str>, String)>,
    alarm_events: Vec<(String, Vec<u8>)>,
    summary_dirty: bool,
    first_connect: bool,
    /// Set before our own disconnect, so the event loop ends without a warning.
    stopping: Arc<std::sync::atomic::AtomicBool>,
}

impl Worker {
    async fn run(
        mut self,
        mut src: Sources,
        mut conn: watch::Receiver<u64>,
        mut stop: tokio::sync::oneshot::Receiver<()>,
        poller: JoinHandle<()>,
    ) {
        let mut flush = tokio::time::interval(Duration::from_millis(self.cfg.flush_ms.max(10)));
        flush.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let mut alarms_open = true;
        loop {
            tokio::select! {
                _ = &mut stop => break,
                r = src.values.recv() => match r {
                    Ok(batch) => self.take(&batch),
                    Err(broadcast::error::RecvError::Lagged(n)) => {
                        warn!(missed = n, "MQTT publisher lagged; sending all values again");
                        self.resend_all(&src);
                    }
                    Err(broadcast::error::RecvError::Closed) => break,
                },
                r = src.alarms.recv(), if alarms_open => match r {
                    Ok(batch) => self.take_alarms(&batch),
                    Err(broadcast::error::RecvError::Lagged(_)) => {
                        // States are taken from the alarm list at flush time; just refresh all.
                        for a in (src.alarm_list)() {
                            self.alarm_dirty.insert((a.tag.clone(), a.alarm.clone()));
                        }
                        self.summary_dirty = true;
                    }
                    Err(broadcast::error::RecvError::Closed) => alarms_open = false,
                },
                r = conn.changed() => {
                    if r.is_err() { break; }
                    self.on_connect(&src);
                }
                _ = flush.tick() => self.flush(&src),
            }
        }
        // Going down (shutdown or standby): say so, then disconnect cleanly.
        self.flush(&src);
        let _ = self.client.try_publish(
            self.node_topic.clone(),
            QoS::AtLeastOnce,
            true,
            node_payload(&self.node, "offline"),
        );
        self.stopping
            .store(true, std::sync::atomic::Ordering::Relaxed);
        let _ = self.client.try_disconnect();
        // Let the event loop send what is queued, then stop it.
        let _ = tokio::time::timeout(Duration::from_secs(2), async {
            while self.status.borrow().connected {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await;
        poller.abort();
        self.status.send_modify(|s| s.connected = false);
    }

    fn take(&mut self, batch: &[TagUpdate]) {
        let mut suppressed = 0;
        let mut coalesced = 0;
        for u in batch {
            let Some(t) = self.plan.get(&u.tag) else {
                continue;
            };
            if !t.publish {
                continue;
            }
            if self.deadband.pass(&u.tag, &u.sample, t.deadband) {
                if self
                    .pending
                    .insert(u.tag.clone(), u.sample.clone())
                    .is_some()
                {
                    coalesced += 1;
                }
            } else {
                suppressed += 1;
            }
        }
        if suppressed + coalesced > 0 {
            self.status.send_modify(|s| {
                s.suppressed += suppressed;
                s.coalesced += coalesced;
            });
        }
    }

    fn alarm_topic(&self, tag: &Arc<str>, alarm: &str) -> Option<String> {
        let t = self.plan.get(tag);
        let base = match (self.cfg.alarms, t) {
            (AlarmScope::None, _) => return None,
            (AlarmScope::Published, Some(t)) if t.publish => t.topic.clone(),
            (AlarmScope::Published, _) => return None,
            (AlarmScope::All, Some(t)) => t.topic.clone(),
            (AlarmScope::All, None) => {
                payload::topic(&self.cfg.prefix, [tag.replace('.', "/").as_str()])
            }
        };
        Some(format!("{base}/alarm/{}", payload::level(alarm)))
    }

    fn take_alarms(&mut self, batch: &[Transition]) {
        let events = payload::topic(&self.cfg.prefix, ["_alarms", "events"]);
        for t in batch {
            let Some(topic) = self.alarm_topic(&t.tag, &t.alarm) else {
                continue;
            };
            self.alarm_events
                .push((events.clone(), payload::alarm_event(t, &topic)));
            self.alarm_dirty.insert((t.tag.clone(), t.alarm.clone()));
            self.summary_dirty = true;
        }
    }

    fn resend_all(&mut self, src: &Sources) {
        self.deadband.reset();
        for (tag, s) in (src.snapshot)() {
            if self.plan.get(&tag).is_some_and(|t| t.publish) {
                self.deadband.pass(&tag, &s, None);
                self.pending.insert(tag, s);
            }
        }
    }

    fn on_connect(&mut self, src: &Sources) {
        info!(broker = %self.status.borrow().broker, node = %self.node, "MQTT connected");
        let now = payload::time(Utc::now());
        self.send(
            self.node_topic.clone(),
            QoS::AtLeastOnce,
            true,
            node_payload(&self.node, "active"),
        );
        let active = serde_json::json!({ "node": self.node, "t": now }).to_string();
        self.send(
            self.cfg.server_topic(["_skipper", "active"]),
            QoS::AtLeastOnce,
            true,
            active.into_bytes(),
        );
        let topics: HashSet<String> = self
            .plan
            .values()
            .filter(|t| t.publish)
            .map(|t| t.topic.clone())
            .collect();
        if self.first_connect {
            self.first_connect = false;
            // Clear what an earlier deployment published and this one does not.
            let stale: Vec<String> = self
                .known
                .lock()
                .map(|k| k.difference(&topics).cloned().collect())
                .unwrap_or_default();
            // From before there were several servers.
            let shared = [["_skipper", "active"], ["_alarms", "summary"]];
            let shared = shared.map(|l| payload::topic(&self.cfg.prefix, l));
            let shared = shared.into_iter().filter(|_| self.cfg.group.is_some());
            for t in stale.into_iter().chain(shared) {
                self.send(t, QoS::AtLeastOnce, true, Vec::new());
            }
            if let Ok(mut k) = self.known.lock() {
                *k = topics;
            }
        }
        // The broker may have lost retained messages: send everything once.
        self.resend_all(src);
        for a in (src.alarm_list)() {
            if self.alarm_topic(&a.tag, &a.alarm).is_some() {
                self.alarm_dirty.insert((a.tag.clone(), a.alarm.clone()));
            }
        }
        self.summary_dirty = self.cfg.alarms != AlarmScope::None;
    }

    /// Hand a message to the connection. `false` when its queue is full.
    fn send(&self, topic: String, qos: QoS, retain: bool, payload: Vec<u8>) -> bool {
        match self.client.try_publish(topic, qos, retain, payload) {
            Ok(()) => {
                self.status.send_modify(|s| s.published += 1);
                true
            }
            Err(ClientError::TryRequest(_) | ClientError::Request(_)) => false,
        }
    }

    fn flush(&mut self, src: &Sources) {
        if !self.status.borrow().connected {
            // Keep only the newest value per tag until the broker is back; on
            // reconnect everything is sent anyway.
            return;
        }
        let qos = self.cfg.qos();
        // Alarms first: they are few and matter most.
        for (topic, p) in std::mem::take(&mut self.alarm_events) {
            if !self.send(topic, QoS::AtLeastOnce, false, p) {
                break;
            }
        }
        if !self.alarm_dirty.is_empty() || self.summary_dirty {
            let list = (src.alarm_list)();
            let by_key: HashMap<(&str, &str), &AlarmState> = list
                .iter()
                .map(|a| ((a.tag.as_ref(), a.alarm.as_str()), a))
                .collect();
            let now = Utc::now();
            for (tag, alarm) in std::mem::take(&mut self.alarm_dirty) {
                let Some(topic) = self.alarm_topic(&tag, &alarm) else {
                    continue;
                };
                let state = by_key.get(&(tag.as_ref(), alarm.as_str())).copied();
                self.send(
                    topic,
                    QoS::AtLeastOnce,
                    true,
                    payload::alarm_state(&tag, &alarm, state, now),
                );
            }
            if std::mem::take(&mut self.summary_dirty) {
                let visible: Vec<AlarmState> = list
                    .into_iter()
                    .filter(|a| self.alarm_topic(&a.tag, &a.alarm).is_some())
                    .collect();
                self.send(
                    self.cfg.server_topic(["_alarms", "summary"]),
                    QoS::AtLeastOnce,
                    true,
                    payload::alarm_summary(&visible, &(src.alarm_classes)(), now, 20),
                );
            }
        }
        if self.pending.is_empty() {
            return;
        }
        let mut sent = 0u64;
        let mut keep: HashMap<Arc<str>, Sample> = HashMap::new();
        let mut full = false;
        for (tag, s) in std::mem::take(&mut self.pending) {
            let Some(t) = self.plan.get(&tag) else {
                continue;
            };
            if full {
                keep.insert(tag, s);
                continue;
            }
            let p = payload::sample(&s, t.unit.as_deref());
            match self.client.try_publish(t.topic.clone(), qos, true, p) {
                Ok(()) => sent += 1,
                Err(_) => {
                    full = true;
                    keep.insert(tag, s);
                }
            }
        }
        self.pending = keep;
        self.status.send_modify(|st| st.published += sent);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::DateTime;
    use skipper_core::quality::BadReason;
    use skipper_core::Quality;

    fn at(secs: i64, v: Value) -> Sample {
        Sample::good(
            v,
            DateTime::from_timestamp(1_800_000_000 + secs, 0).unwrap_or_default(),
        )
    }

    #[test]
    fn deadband() {
        let mut d = Deadband::default();
        let t: Arc<str> = Arc::from("T.PV");
        assert!(d.pass(&t, &at(0, Value::Real(10.0)), Some(0.5)));
        assert!(!d.pass(&t, &at(1, Value::Real(10.4)), Some(0.5)));
        assert!(d.pass(&t, &at(2, Value::Real(10.5)), Some(0.5)));
        let mut bad = at(3, Value::Real(10.5));
        bad.quality = Quality::Bad(BadReason::CommFailure);
        assert!(d.pass(&t, &bad, Some(0.5)));
        // Without deadband: every real change, but not the same value again.
        let b: Arc<str> = Arc::from("V.Open");
        assert!(d.pass(&b, &at(0, Value::Bool(false)), None));
        assert!(!d.pass(&b, &at(1, Value::Bool(false)), None));
        assert!(d.pass(&b, &at(2, Value::Bool(true)), None));
        // Strings with a deadband: compared as text.
        let s: Arc<str> = Arc::from("U.Batch");
        assert!(d.pass(&s, &at(0, Value::String("B1".into())), Some(1.0)));
        assert!(!d.pass(&s, &at(1, Value::String("B1".into())), Some(1.0)));
        assert!(d.pass(&s, &at(2, Value::String("B2".into())), Some(1.0)));
    }
}
