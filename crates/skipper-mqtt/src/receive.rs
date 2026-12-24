//! Receiving values: a driver whose device is an MQTT broker.
//!
//! Sensors, cameras and gateways publish to the broker; [`MqttDriver`] subscribes to the
//! topics of its tags and turns every message into values. It looks like the drivers that
//! poll a PLC, with these differences:
//!
//! * There is no scan interval: a value changes when a message arrives. Messages in quick
//!   succession are all passed on, in order, so a short event is not lost.
//! * A connection to the broker says nothing about the sensor behind it. After a
//!   reconnect, a value the broker did not keep (*retained*) is `Uncertain` until the next
//!   message, and with [`ReceiveLink::silence`] a sensor that stops sending becomes bad.
//! * It only reads.
//!
//! Layers: [`value`] (a message to a value), [`connection`] (one connection to the broker),
//! [`listen`] (what is there, for the engineering screen), and the driver itself here.

pub mod connection;
pub mod listen;
pub mod value;

use chrono::{DateTime, Utc};
use connection::{Connection, Net};
use skipper_core::{BadReason, DataType, Quality, Sample, Value};
use skipper_driver::{DeviceError, Driver, DriverStatus, LinkState, ScanGroup, TagUpdate};
use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{broadcast, mpsc, oneshot, watch};
use tokio::time::Instant;
use tracing::{debug, info, warn};
use value::Found;

/// How long after connecting the broker has to send the values it kept.
const SETTLE: Duration = Duration::from_secs(3);
const TICK: Duration = Duration::from_millis(500);
/// Messages that are handled together when they are already waiting.
const BATCH: usize = 500;
/// Topics in one subscribe request.
const SUBSCRIBE: usize = 100;

/// How to reach a broker.
#[derive(Clone, PartialEq, Eq, Default)]
pub struct ReceiveLink {
    /// Host name or IP address, optionally with `:port`.
    pub address: String,
    pub tls: bool,
    /// CA certificate(s) in PEM; empty = the ones the operating system trusts.
    pub ca: String,
    pub user: Option<(String, String)>,
    /// A tag without a message for this long is bad. `None` = never.
    pub silence: Option<Duration>,
    /// What is wrong with the settings: the reason that there is no connection.
    pub problem: Option<String>,
}

impl std::fmt::Debug for ReceiveLink {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ReceiveLink")
            .field("address", &self.address)
            .field("tls", &self.tls)
            .field("user", &self.user.as_ref().map(|(u, _)| u))
            .field("silence", &self.silence)
            .field("problem", &self.problem)
            .finish_non_exhaustive()
    }
}

/// Where the value of a tag comes from.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Source {
    pub topic: String,
    /// Field in a JSON message; `None` = the whole message.
    pub field: Option<String>,
    pub data_type: DataType,
}

#[derive(Debug, Clone)]
pub struct ReceiveConfig {
    pub name: String,
    pub link: ReceiveLink,
    /// The groups only bring the tags; their interval has no meaning here.
    pub groups: Vec<ScanGroup<Source>>,
    pub reconnect_min: Duration,
    pub reconnect_max: Duration,
}

impl ReceiveConfig {
    pub fn new(name: impl Into<String>, link: ReceiveLink) -> Self {
        Self {
            name: name.into(),
            link,
            groups: Vec::new(),
            reconnect_min: Duration::from_millis(500),
            reconnect_max: Duration::from_secs(30),
        }
    }
}

enum Command {
    Read {
        sources: Vec<Source>,
        reply: oneshot::Sender<Vec<Result<Value, DeviceError>>>,
    },
    Shutdown,
}

/// Handle to a running driver. Cheap to clone.
#[derive(Clone)]
pub struct MqttDriver {
    cmd: mpsc::Sender<Command>,
    updates: broadcast::Sender<Arc<Vec<TagUpdate>>>,
    status: watch::Receiver<DriverStatus>,
}

impl MqttDriver {
    /// Start the driver task. It connects in the background.
    pub fn spawn(cfg: ReceiveConfig) -> MqttDriver {
        let (cmd, commands) = mpsc::channel(256);
        let (updates, _) = broadcast::channel(1024);
        let (status_tx, status) = watch::channel(DriverStatus::new(LinkState::Connecting, []));
        tokio::spawn(Worker::new(cfg, updates.clone(), status_tx).run(commands));
        MqttDriver {
            cmd,
            updates,
            status,
        }
    }
}

fn read_only() -> DeviceError {
    DeviceError::Refused("values received over MQTT are read only".into())
}

impl Driver for MqttDriver {
    type Address = Source;

    fn subscribe(&self) -> broadcast::Receiver<Arc<Vec<TagUpdate>>> {
        self.updates.subscribe()
    }

    fn status(&self) -> watch::Receiver<DriverStatus> {
        self.status.clone()
    }

    /// The last value that arrived: a broker cannot be asked for one.
    async fn read(&self, sources: Vec<Source>) -> Vec<Result<Value, DeviceError>> {
        let n = sources.len();
        let stopped = || (0..n).map(|_| Err(DeviceError::Stopped)).collect();
        let (reply, rx) = oneshot::channel();
        if self
            .cmd
            .send(Command::Read { sources, reply })
            .await
            .is_err()
        {
            return stopped();
        }
        rx.await.unwrap_or_else(|_| stopped())
    }

    async fn write(&self, items: Vec<(Source, Value)>) -> Vec<Result<(), DeviceError>> {
        items.iter().map(|_| Err(read_only())).collect()
    }

    async fn write_tag(&self, _tag: &str, _value: Value) -> Result<(), DeviceError> {
        Err(read_only())
    }

    async fn shutdown(&self) {
        let _ = self.cmd.send(Command::Shutdown).await;
    }
}

struct Tag {
    name: Arc<str>,
    source: Source,
    last: Option<Sample>,
    /// Last message with this value on the current connection.
    heard: Option<Instant>,
    /// The log already says that its messages cannot be used.
    reported: bool,
}

struct Worker {
    cfg: ReceiveConfig,
    device: Arc<str>,
    tags: Vec<Tag>,
    /// Topic -> the tags in its messages.
    topics: HashMap<String, Vec<usize>>,
    updates: broadcast::Sender<Arc<Vec<TagUpdate>>>,
    status_tx: watch::Sender<DriverStatus>,
    status: DriverStatus,
    changed: Vec<TagUpdate>,
    last_stamp: DateTime<Utc>,
}

enum End {
    Lost(String),
    Stop,
}

impl Worker {
    fn new(
        cfg: ReceiveConfig,
        updates: broadcast::Sender<Arc<Vec<TagUpdate>>>,
        status_tx: watch::Sender<DriverStatus>,
    ) -> Self {
        let tags: Vec<Tag> = cfg
            .groups
            .iter()
            .flat_map(|g| &g.tags)
            .map(|t| Tag {
                name: Arc::from(t.name.as_str()),
                source: t.address.clone(),
                last: None,
                heard: None,
                reported: false,
            })
            .collect();
        let mut topics: HashMap<String, Vec<usize>> = HashMap::new();
        for (i, t) in tags.iter().enumerate() {
            topics.entry(t.source.topic.clone()).or_default().push(i);
        }
        let status = status_tx.borrow().clone();
        Worker {
            device: Arc::from(cfg.name.as_str()),
            cfg,
            tags,
            topics,
            updates,
            status_tx,
            status,
            changed: Vec::new(),
            last_stamp: DateTime::<Utc>::MIN_UTC,
        }
    }

    fn state(&mut self, state: LinkState) {
        self.status.state = state;
        self.publish_status();
    }

    fn publish_status(&self) {
        let _ = self.status_tx.send(self.status.clone());
    }

    async fn run(mut self, mut cmd: mpsc::Receiver<Command>) {
        let mut backoff = self.cfg.reconnect_min;
        let mut ever = false;
        loop {
            self.state(LinkState::Connecting);
            let connects = self.status.connects;
            let error = match Connection::open(&self.cfg.link) {
                Ok(mut c) => {
                    let end = self.session(&mut c, &mut cmd).await;
                    match end {
                        End::Lost(e) => e,
                        End::Stop => {
                            c.close().await;
                            return self.stop();
                        }
                    }
                }
                Err(e) => e.to_string(),
            };
            if self.status.connects > connects {
                warn!(device = %self.device, %error, "connection to the MQTT broker lost");
                ever = true;
                backoff = self.cfg.reconnect_min;
            } else {
                debug!(device = %self.device, %error, "connect failed");
            }
            self.mark_all(Quality::Bad(if ever {
                BadReason::CommFailure
            } else {
                BadReason::NotConnected
            }));
            self.state(LinkState::Disconnected {
                error,
                retry_in_ms: backoff.as_millis() as u64,
            });
            let until = Instant::now() + backoff;
            loop {
                tokio::select! {
                    () = tokio::time::sleep_until(until) => break,
                    c = cmd.recv() => if self.command(c, false) { return self.stop() },
                }
            }
            backoff = (backoff * 2).min(self.cfg.reconnect_max);
        }
    }

    fn stop(&mut self) {
        self.mark_all(Quality::Bad(BadReason::OutOfService));
        self.state(LinkState::Stopped);
    }

    /// Returns true when the driver must stop.
    fn command(&self, c: Option<Command>, connected: bool) -> bool {
        let Some(Command::Read { sources, reply }) = c else {
            return true;
        };
        let answers = sources.iter().map(|s| {
            if !connected {
                return Err(DeviceError::NotConnected);
            }
            let of_topic = self.topics.get(&s.topic);
            let last = of_topic.into_iter().flatten().find_map(|&i| {
                let t = self.tags.get(i).filter(|t| t.source == *s)?;
                t.last.as_ref()
            });
            match last {
                Some(Sample {
                    value: Some(v),
                    quality: Quality::Good,
                    ..
                }) => Ok(v.clone()),
                Some(l) => Err(DeviceError::Value(format!(
                    "no usable value: {}",
                    l.quality
                ))),
                None => Err(DeviceError::Value("no message received yet".into())),
            }
        });
        let _ = reply.send(answers.collect());
        false
    }

    async fn session(&mut self, c: &mut Connection, cmd: &mut mpsc::Receiver<Command>) -> End {
        for t in &mut self.tags {
            t.heard = None;
        }
        // Since when there is a connection.
        let mut up: Option<Instant> = None;
        let mut settled = false;
        // Requests the broker still has to answer, in the order in which they went out.
        let mut asked: VecDeque<Vec<String>> = VecDeque::new();
        let mut tick = tokio::time::interval(TICK);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let mut told = self.status.jobs;
        loop {
            tokio::select! {
                biased;
                r = cmd.recv() => if self.command(r, up.is_some()) { return End::Stop },
                _ = tick.tick() => {
                    let Some(since) = up else { continue };
                    if !settled && since.elapsed() >= SETTLE {
                        settled = true;
                        self.nothing_kept();
                    }
                    self.silent(since);
                    self.flush();
                    if told != self.status.jobs {
                        told = self.status.jobs;
                        self.publish_status();
                    }
                }
                e = c.next() => {
                    let mut event = Some(e);
                    let mut n = 0;
                    while let Some(e) = event.take() {
                        match e {
                            Net::Up => {
                                up = Some(Instant::now());
                                self.status.connects += 1;
                                info!(device = %self.device, topics = self.topics.len(), "connected to the MQTT broker");
                                self.state(LinkState::Connected { pdu_size: None });
                                let topics: Vec<String> = self.topics.keys().cloned().collect();
                                for some in topics.chunks(SUBSCRIBE) {
                                    if let Err(e) = c.subscribe(some).await {
                                        return End::Lost(e);
                                    }
                                    asked.push_back(some.to_vec());
                                }
                            }
                            Net::Subscribed(accepted) => {
                                self.subscribed(&asked.pop_front().unwrap_or_default(), &accepted);
                            }
                            Net::Message { topic, payload } => self.message(&topic, &payload),
                            Net::Down(e) => {
                                self.flush();
                                return End::Lost(e.to_string());
                            }
                        }
                        n += 1;
                        if n < BATCH {
                            event = c.waiting();
                        }
                    }
                    self.flush();
                }
            }
        }
    }

    /// The time for a sample: every one later than the one before, so that two messages in
    /// one instant stay two rows in the historian.
    fn stamp(&mut self) -> DateTime<Utc> {
        let next = self
            .last_stamp
            .checked_add_signed(chrono::Duration::microseconds(1));
        self.last_stamp = next.map_or_else(Utc::now, |n| n.max(Utc::now()));
        self.last_stamp
    }

    fn set(&mut self, i: usize, value: Option<Value>, quality: Quality, at: DateTime<Utc>) {
        let Some(t) = self.tags.get_mut(i) else {
            return;
        };
        let value = value.or_else(|| t.last.as_ref().and_then(|l| l.value.clone()));
        let same = |l: &Sample| l.value == value && l.quality == quality;
        if t.last.as_ref().is_some_and(same) {
            return;
        }
        let sample = Sample {
            value,
            quality,
            timestamp: at,
        };
        t.last = Some(sample.clone());
        self.changed.push(TagUpdate {
            device: self.device.clone(),
            tag: t.name.clone(),
            sample,
        });
    }

    fn flush(&mut self) {
        if !self.changed.is_empty() {
            let _ = self
                .updates
                .send(Arc::new(std::mem::take(&mut self.changed)));
        }
    }

    fn mark_all(&mut self, quality: Quality) {
        let at = self.stamp();
        for i in 0..self.tags.len() {
            self.set(i, None, quality, at);
        }
        self.flush();
    }

    fn message(&mut self, topic: &str, payload: &[u8]) {
        self.status.jobs += 1;
        let Some(tags) = self.topics.get(topic).cloned() else {
            return;
        };
        let at = self.stamp();
        let mut message = value::Message::new(payload);
        for i in tags {
            let Some(t) = self.tags.get_mut(i) else {
                continue;
            };
            let (value, quality) = match message.find(&t.source) {
                // Many devices send only what changed.
                Found::Absent => continue,
                Found::Value(v) => {
                    t.reported = false;
                    (Some(v), Quality::Good)
                }
                Found::Unusable(why) => {
                    self.status.item_errors += 1;
                    if !std::mem::replace(&mut t.reported, true) {
                        warn!(device = %self.device, tag = %t.name, %topic, %why, "message cannot be used");
                    }
                    (None, Quality::Bad(BadReason::DeviceFailure))
                }
            };
            t.heard = Some(Instant::now());
            self.set(i, value, quality, at);
        }
    }

    fn subscribed(&mut self, topics: &[String], accepted: &[bool]) {
        let at = self.stamp();
        for (topic, ok) in topics.iter().zip(accepted) {
            if *ok {
                continue;
            }
            warn!(device = %self.device, %topic, "the broker refuses this topic; may the user read it?");
            for i in self.topics.get(topic).cloned().unwrap_or_default() {
                if let Some(t) = self.tags.get_mut(i) {
                    t.heard = Some(Instant::now());
                }
                self.status.item_errors += 1;
                self.set(i, None, Quality::Bad(BadReason::DeviceFailure), at);
            }
        }
    }

    /// Tags for which the broker kept no message: the old value may no longer be right.
    fn nothing_kept(&mut self) {
        let at = self.stamp();
        for i in 0..self.tags.len() {
            let Some(t) = self.tags.get(i).filter(|t| t.heard.is_none()) else {
                continue;
            };
            let known = t.last.as_ref().is_some_and(|l| l.value.is_some());
            let quality = if known {
                Quality::Uncertain
            } else {
                Quality::Initial
            };
            self.set(i, None, quality, at);
        }
    }

    fn silent(&mut self, since: Instant) {
        let Some(limit) = self.cfg.link.silence else {
            return;
        };
        let at = self.stamp();
        for i in 0..self.tags.len() {
            let Some(t) = self.tags.get(i) else { continue };
            if t.heard.unwrap_or(since).elapsed() < limit {
                continue;
            }
            // A refused topic or an unusable message keeps its own reason.
            let refused = Quality::Bad(BadReason::DeviceFailure);
            if t.last.as_ref().is_none_or(|l| l.quality != refused) {
                self.set(i, None, Quality::Bad(BadReason::CommFailure), at);
            }
        }
    }
}
