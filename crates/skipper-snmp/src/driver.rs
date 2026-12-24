//! The SNMP driver: one task per device that polls scan groups and reads its health.
//!
//! It behaves as the other drivers do: only changes are published, and when the device is
//! gone every tag gets bad quality. The state is `Connected` once something answered,
//! because UDP itself has no connection.

use crate::address::{Change, SnmpAddress};
use crate::health::{Health, Probe};
use crate::session::{Session, SnmpError};
use crate::settings::SnmpSettings;
use crate::value::{convert, rate, Raw};
use chrono::Utc;
use skipper_core::{BadReason, Quality, Sample, Value};
use skipper_driver::{DeviceError, Driver, DriverStatus, LinkState, TagUpdate};
use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{broadcast, mpsc, oneshot, watch};
use tokio::time::Instant;
use tracing::{debug, info, warn};

pub type TagDef = skipper_driver::TagDef<SnmpAddress>;
pub type ScanGroup = skipper_driver::ScanGroup<SnmpAddress>;

/// Devices are not made for more, and their processors are slow.
const FASTEST: Duration = Duration::from_secs(1);

#[derive(Debug, Clone)]
pub struct DriverConfig {
    pub name: String,
    pub settings: SnmpSettings,
    pub groups: Vec<ScanGroup>,
    /// Why the settings cannot be used, such as a password that cannot be decrypted.
    pub problem: Option<String>,
    pub reconnect_min: Duration,
    pub reconnect_max: Duration,
}

impl DriverConfig {
    pub fn new(name: impl Into<String>, settings: SnmpSettings) -> Self {
        Self {
            name: name.into(),
            settings,
            groups: Vec::new(),
            problem: None,
            reconnect_min: Duration::from_secs(2),
            reconnect_max: Duration::from_secs(30),
        }
    }
}

type Answers = Vec<Result<Value, DeviceError>>;

enum Command {
    Read {
        addresses: Vec<SnmpAddress>,
        reply: oneshot::Sender<Answers>,
    },
    Shutdown,
}

/// Handle to a running driver. Cheap to clone.
#[derive(Clone)]
pub struct SnmpDriver {
    cmd: mpsc::Sender<Command>,
    updates: broadcast::Sender<Arc<Vec<TagUpdate>>>,
    status: watch::Receiver<DriverStatus>,
    health: watch::Receiver<Health>,
    tags: Arc<HashSet<String>>,
}

impl SnmpDriver {
    /// Start the driver task. It connects in the background.
    pub fn spawn(cfg: DriverConfig) -> SnmpDriver {
        let (cmd, commands) = mpsc::channel(64);
        let (updates, _) = broadcast::channel(1024);
        let first = DriverStatus::new(
            LinkState::Connecting,
            cfg.groups.iter().map(|g| (g.name.as_str(), g.interval)),
        );
        let (status_tx, status) = watch::channel(first.clone());
        let probe = Probe::new(cfg.settings.clone());
        let (health_tx, health) = watch::channel(probe.health.clone());
        let tags = cfg.groups.iter().flat_map(|g| &g.tags);
        let tags = Arc::new(tags.map(|t| t.name.clone()).collect());
        let now = Instant::now();
        let worker = Worker {
            device: Arc::from(cfg.name.as_str()),
            groups: cfg.groups.iter().map(GroupState::new).collect(),
            updates: updates.clone(),
            status: first,
            status_tx,
            probe,
            health_tx,
            health_due: now,
            cfg,
        };
        tokio::spawn(worker.run(commands));
        SnmpDriver {
            cmd,
            updates,
            status,
            health,
            tags,
        }
    }

    /// The state of the device; it closes when the driver stops.
    pub fn health(&self) -> watch::Receiver<Health> {
        self.health.clone()
    }
}

fn read_only() -> DeviceError {
    DeviceError::Refused("Skipper only reads over SNMP".into())
}

impl Driver for SnmpDriver {
    type Address = SnmpAddress;

    fn subscribe(&self) -> broadcast::Receiver<Arc<Vec<TagUpdate>>> {
        self.updates.subscribe()
    }

    fn status(&self) -> watch::Receiver<DriverStatus> {
        self.status.clone()
    }

    async fn read(&self, addresses: Vec<SnmpAddress>) -> Answers {
        let n = addresses.len();
        let stopped = || (0..n).map(|_| Err(DeviceError::Stopped)).collect();
        let (reply, rx) = oneshot::channel();
        let sent = self.cmd.send(Command::Read { addresses, reply }).await;
        if sent.is_err() {
            return stopped();
        }
        rx.await.unwrap_or_else(|_| stopped())
    }

    async fn write(&self, items: Vec<(SnmpAddress, Value)>) -> Vec<Result<(), DeviceError>> {
        items.iter().map(|_| Err(read_only())).collect()
    }

    async fn write_tag(&self, tag: &str, _: Value) -> Result<(), DeviceError> {
        match self.tags.contains(tag) {
            true => Err(read_only()),
            false => Err(DeviceError::UnknownTag(tag.to_string())),
        }
    }

    async fn shutdown(&self) {
        let _ = self.cmd.send(Command::Shutdown).await;
    }
}

struct GroupState {
    interval: Duration,
    names: Vec<Arc<str>>,
    addresses: Vec<SnmpAddress>,
    oids: Vec<Vec<u64>>,
    last: Vec<Option<Sample>>,
    /// The reading before, for tags that show the speed of a counter.
    before: Vec<Option<(std::time::Instant, Raw)>>,
    due: Instant,
    last_started: Option<Instant>,
}

impl GroupState {
    fn new(g: &ScanGroup) -> GroupState {
        let n = g.tags.len();
        GroupState {
            interval: g.interval.max(FASTEST),
            names: g.tags.iter().map(|t| Arc::from(t.name.as_str())).collect(),
            addresses: g.tags.iter().map(|t| t.address.clone()).collect(),
            oids: g.tags.iter().map(|t| t.address.oid.clone()).collect(),
            last: vec![None; n],
            before: vec![None; n],
            due: Instant::now(),
            last_started: None,
        }
    }
}

struct Worker {
    cfg: DriverConfig,
    device: Arc<str>,
    groups: Vec<GroupState>,
    updates: broadcast::Sender<Arc<Vec<TagUpdate>>>,
    status_tx: watch::Sender<DriverStatus>,
    status: DriverStatus,
    probe: Probe,
    health_tx: watch::Sender<Health>,
    health_due: Instant,
}

enum Flow {
    Lost(SnmpError),
    Stop,
}

impl Worker {
    fn state(&mut self, state: LinkState) {
        self.status.state = state;
        self.publish_status();
    }

    fn publish_status(&self) {
        let _ = self.status_tx.send(self.status.clone());
    }

    fn publish_health(&self) {
        let _ = self.health_tx.send(self.probe.health.clone());
    }

    async fn run(mut self, mut cmd: mpsc::Receiver<Command>) {
        let mut backoff = self.cfg.reconnect_min;
        let mut ever = false;
        loop {
            self.state(LinkState::Connecting);
            let was = self.status.connects;
            let opened = match &self.cfg.problem {
                Some(p) => Err(SnmpError::Settings(p.clone())),
                None => Session::connect(&self.cfg.settings).await,
            };
            let error = match opened {
                Ok(mut s) => match self.session(&mut s, &mut cmd).await {
                    Flow::Lost(e) => e,
                    Flow::Stop => return self.stop(),
                },
                Err(e) => e,
            };
            if self.status.connects > was {
                warn!(device = %self.device, %error, "connection lost");
                ever = true;
                backoff = self.cfg.reconnect_min;
            } else {
                debug!(device = %self.device, %error, "connect failed");
            }
            self.probe.silent(&error);
            self.publish_health();
            self.mark_all_bad(if ever {
                BadReason::CommFailure
            } else {
                BadReason::NotConnected
            });
            self.state(LinkState::Disconnected {
                error: error.to_string(),
                retry_in_ms: backoff.as_millis() as u64,
            });
            // Wait for the back-off, but keep answering commands.
            let until = Instant::now() + backoff;
            loop {
                tokio::select! {
                    () = tokio::time::sleep_until(until) => break,
                    c = cmd.recv() => match c {
                        None | Some(Command::Shutdown) => return self.stop(),
                        Some(Command::Read { addresses, reply }) => {
                            let _ = reply.send(vec![Err(DeviceError::NotConnected); addresses.len()]);
                        }
                    }
                }
            }
            backoff = (backoff * 2).min(self.cfg.reconnect_max);
        }
    }

    fn stop(&mut self) {
        self.mark_all_bad(BadReason::OutOfService);
        self.state(LinkState::Stopped);
    }

    /// Something answered.
    fn answered(&mut self) {
        self.status.jobs += 1;
        if !matches!(self.status.state, LinkState::Connected { .. }) {
            self.status.connects += 1;
            info!(device = %self.device, "connected");
            self.state(LinkState::Connected { pdu_size: None });
        }
    }

    /// Poll and serve commands until the device is gone or the driver stops.
    async fn session(&mut self, s: &mut Session, cmd: &mut mpsc::Receiver<Command>) -> Flow {
        let now = Instant::now();
        self.health_due = now;
        for g in &mut self.groups {
            g.due = now;
            g.before.fill(None);
        }
        loop {
            // The health first: it also shows whether the device is there at all.
            let next = (0..self.groups.len()).min_by_key(|&i| self.groups[i].due);
            let next = next.filter(|&i| self.groups[i].due < self.health_due);
            let due = next.map_or(self.health_due, |i| self.groups[i].due);
            let r = tokio::select! {
                biased;
                c = cmd.recv() => match c {
                    None | Some(Command::Shutdown) => return Flow::Stop,
                    Some(Command::Read { addresses, reply }) => {
                        self.on_request(s, &addresses, reply).await
                    }
                },
                () = tokio::time::sleep_until(due) => match next {
                    Some(i) => self.poll_group(s, i).await,
                    None => self.read_health(s).await,
                },
            };
            if let Err(e) = r {
                return Flow::Lost(e);
            }
        }
    }

    async fn on_request(
        &mut self,
        s: &mut Session,
        addresses: &[SnmpAddress],
        reply: oneshot::Sender<Answers>,
    ) -> Result<(), SnmpError> {
        let oids: Vec<Vec<u64>> = addresses.iter().map(|a| a.oid.clone()).collect();
        let r = s.get(&oids).await;
        let out = match &r {
            Ok(raw) => addresses
                .iter()
                .zip(raw)
                .map(|(a, raw)| convert(a, raw, None).map_err(DeviceError::Value))
                .collect(),
            Err(e) => vec![Err(DeviceError::Link(e.to_string())); addresses.len()],
        };
        let _ = reply.send(out);
        match r {
            Err(e) if e.is_link() => Err(e),
            _ => Ok(()),
        }
    }

    async fn read_health(&mut self, s: &mut Session) -> Result<(), SnmpError> {
        let every = Duration::from_secs(u64::from(self.cfg.settings.health_s.clamp(2, 3600)));
        let started = Instant::now();
        match self.probe.read(s).await {
            Ok(()) => {
                self.answered();
                self.publish_health();
            }
            Err(e) if e.is_link() => return Err(e),
            Err(e) => {
                self.answered();
                warn!(device = %self.device, error = %e, "state of the device not read");
            }
        }
        // A large switch may need longer than the interval; leave it some rest.
        self.health_due = (started + every).max(Instant::now() + FASTEST);
        Ok(())
    }

    async fn poll_group(&mut self, s: &mut Session, gi: usize) -> Result<(), SnmpError> {
        let started = Instant::now();
        let r = s.get(&self.groups[gi].oids).await;
        let raw = match r {
            Ok(raw) => {
                self.answered();
                raw
            }
            Err(e) if e.is_link() => return Err(e),
            Err(e) => {
                warn!(device = %self.device, error = %e, "scan group not read");
                vec![Raw::Missing; self.groups[gi].oids.len()]
            }
        };
        let good = self.publish(gi, raw);
        let g = &mut self.groups[gi];
        let actual = g
            .last_started
            .map(|t| started.duration_since(t).as_millis() as u64);
        g.last_started = Some(started);
        g.due += g.interval;
        let now = Instant::now();
        if g.due < now {
            self.status.overruns += 1;
            g.due = (started + g.interval).max(now);
        }
        self.status.cycles += 1;
        let us = started.elapsed().as_micros() as u64;
        if let Some(scan) = self.status.scan_groups.get_mut(gi) {
            scan.actual_interval_ms = actual;
            scan.last_completed = Some(Utc::now());
            if good {
                scan.last_good = scan.last_completed;
            }
            scan.duration_us = us;
            let name = scan.name.clone();
            let cycles = &mut self.status.last_cycle_us;
            match cycles.iter_mut().find(|(n, _)| *n == name) {
                Some(e) => e.1 = us,
                None => cycles.push((name, us)),
            }
        }
        self.publish_status();
        Ok(())
    }

    /// Send out what changed; whether every tag is good.
    fn publish(&mut self, gi: usize, raw: Vec<Raw>) -> bool {
        let (ts, now) = (Utc::now(), std::time::Instant::now());
        let g = &mut self.groups[gi];
        let mut batch = Vec::new();
        let mut good = true;
        for (i, raw) in raw.into_iter().enumerate() {
            let a = &g.addresses[i];
            let mut speed = None;
            if matches!(a.change(), Change::Rate(_)) && raw != Raw::Missing {
                let reading = (now, raw.clone());
                let before = g.before[i].replace(reading.clone());
                speed = before.and_then(|b| rate(&b, &reading));
                if speed.is_none() {
                    // The first reading, or the device started again: known at the next one.
                    good = false;
                    continue;
                }
            }
            let last = g.last[i].as_ref();
            let sample = match convert(a, &raw, speed) {
                Ok(v) => Sample::good(v, ts),
                Err(_) => {
                    good = false;
                    self.status.item_errors += 1;
                    let q = Quality::Bad(BadReason::DeviceFailure);
                    Sample::bad(last.and_then(|s| s.value.clone()), q, ts)
                }
            };
            if last.is_some_and(|p| p.value == sample.value && p.quality == sample.quality) {
                continue;
            }
            batch.push(TagUpdate {
                device: self.device.clone(),
                tag: g.names[i].clone(),
                sample: sample.clone(),
            });
            g.last[i] = Some(sample);
        }
        if !batch.is_empty() {
            let _ = self.updates.send(Arc::new(batch));
        }
        good
    }

    fn mark_all_bad(&mut self, reason: BadReason) {
        let (ts, q) = (Utc::now(), Quality::Bad(reason));
        for g in &mut self.groups {
            let mut batch = Vec::new();
            for (i, last) in g.last.iter_mut().enumerate() {
                if last.as_ref().is_some_and(|s| s.quality == q) {
                    continue;
                }
                let s = Sample::bad(last.as_ref().and_then(|s| s.value.clone()), q, ts);
                batch.push(TagUpdate {
                    device: self.device.clone(),
                    tag: g.names[i].clone(),
                    sample: s.clone(),
                });
                *last = Some(s);
            }
            if !batch.is_empty() {
                let _ = self.updates.send(Arc::new(batch));
            }
        }
    }
}
