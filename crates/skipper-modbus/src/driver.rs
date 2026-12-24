//! The Modbus driver: one task per device that polls scan groups and executes writes.
//!
//! It behaves as the S7 driver does (writes first, only changes are published, bad quality
//! and back-off when the connection breaks), with what Modbus asks for on top:
//!
//! * TCP says nothing about the device behind a gateway, so the state is only `Connected`
//!   once something answered.
//! * A unit that does not answer is left alone for [`UNIT_REST`], so it does not slow down
//!   the other units on the same gateway.
//! * Devices refuse a whole request when one register in it does not exist. Such a request
//!   is read tag by tag once, to find out which tags cannot be read together.

use crate::address::ModbusAddress;
use crate::codec::{self, CodecError};
use crate::link::{Link, LinkConfig, LinkError};
use crate::plan::{self, Block, Learned};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use skipper_core::{BadReason, DataType, Quality, Sample, Value};
use skipper_driver::{DeviceError, Driver, DriverStatus, LinkState, TagUpdate};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{broadcast, mpsc, oneshot, watch};
use tokio::time::Instant;
use tracing::{debug, info, warn};

pub type TagDef = skipper_driver::TagDef<ModbusAddress>;
pub type ScanGroup = skipper_driver::ScanGroup<ModbusAddress>;

/// How long a unit that did not answer is left alone.
pub const UNIT_REST: Duration = Duration::from_secs(10);

/// A device may hang up when nothing was asked for this long; that is not a failure.
const IDLE: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DriverConfig {
    pub name: String,
    pub link: LinkConfig,
    pub groups: Vec<ScanGroup>,
    pub reconnect_min: Duration,
    pub reconnect_max: Duration,
}

impl DriverConfig {
    pub fn new(name: impl Into<String>, link: LinkConfig) -> Self {
        Self {
            name: name.into(),
            link,
            groups: Vec::new(),
            reconnect_min: Duration::from_millis(500),
            reconnect_max: Duration::from_secs(30),
        }
    }
}

type Reply<T> = oneshot::Sender<Vec<Result<T, DeviceError>>>;

enum Command {
    Write {
        items: Vec<(ModbusAddress, Value)>,
        reply: Reply<()>,
    },
    Read {
        addresses: Vec<ModbusAddress>,
        reply: Reply<Value>,
    },
    Shutdown,
}

/// Handle to a running driver. Cheap to clone.
#[derive(Clone)]
pub struct ModbusDriver {
    cmd: mpsc::Sender<Command>,
    updates: broadcast::Sender<Arc<Vec<TagUpdate>>>,
    status: watch::Receiver<DriverStatus>,
    tags: Arc<HashMap<String, ModbusAddress>>,
}

impl ModbusDriver {
    /// Start the driver task. It connects in the background.
    pub fn spawn(cfg: DriverConfig) -> ModbusDriver {
        let (cmd, commands) = mpsc::channel(256);
        let (updates, _) = broadcast::channel(1024);
        let (status_tx, status) = watch::channel(DriverStatus::new(
            LinkState::Connecting,
            cfg.groups.iter().map(|g| (g.name.as_str(), g.interval)),
        ));
        let tags = cfg
            .groups
            .iter()
            .flat_map(|g| &g.tags)
            .map(|t| (t.name.clone(), t.address.clone()))
            .collect();
        tokio::spawn(Worker::new(cfg, updates.clone(), status_tx).run(commands));
        ModbusDriver {
            cmd,
            updates,
            status,
            tags: Arc::new(tags),
        }
    }

    async fn ask<T: Clone>(
        &self,
        n: usize,
        command: impl FnOnce(Reply<T>) -> Command,
    ) -> Vec<Result<T, DeviceError>> {
        let (tx, rx) = oneshot::channel();
        let stopped = || (0..n).map(|_| Err(DeviceError::Stopped)).collect();
        if self.cmd.send(command(tx)).await.is_err() {
            return stopped();
        }
        rx.await.unwrap_or_else(|_| stopped())
    }
}

impl Driver for ModbusDriver {
    type Address = ModbusAddress;

    fn subscribe(&self) -> broadcast::Receiver<Arc<Vec<TagUpdate>>> {
        self.updates.subscribe()
    }

    fn status(&self) -> watch::Receiver<DriverStatus> {
        self.status.clone()
    }

    async fn read(&self, addresses: Vec<ModbusAddress>) -> Vec<Result<Value, DeviceError>> {
        self.ask(addresses.len(), |reply| Command::Read { addresses, reply })
            .await
    }

    async fn write(&self, items: Vec<(ModbusAddress, Value)>) -> Vec<Result<(), DeviceError>> {
        self.ask(items.len(), |reply| Command::Write { items, reply })
            .await
    }

    async fn write_tag(&self, tag: &str, value: Value) -> Result<(), DeviceError> {
        let address = self.tags.get(tag).cloned();
        let address = address.ok_or_else(|| DeviceError::UnknownTag(tag.to_string()))?;
        self.write(vec![(address, value)])
            .await
            .pop()
            .unwrap_or(Err(DeviceError::Stopped))
    }

    async fn shutdown(&self) {
        let _ = self.cmd.send(Command::Shutdown).await;
    }
}

struct GroupState {
    name: String,
    interval: Duration,
    names: Vec<Arc<str>>,
    addresses: Vec<ModbusAddress>,
    last: Vec<Option<Sample>>,
    learned: Learned,
    /// `None`: make it again before the next cycle.
    plan: Option<Vec<Block>>,
    due: Instant,
    last_started: Option<Instant>,
}

struct Worker {
    cfg: DriverConfig,
    device: Arc<str>,
    groups: Vec<GroupState>,
    updates: broadcast::Sender<Arc<Vec<TagUpdate>>>,
    status_tx: watch::Sender<DriverStatus>,
    status: DriverStatus,
    /// Units that did not answer, and when to try them again.
    resting: HashMap<u8, Instant>,
    /// Something answered on this connection.
    answered: bool,
    last_request: Instant,
}

enum Flow {
    Continue,
    Reconnect(LinkError),
    Stop,
}

/// What went wrong with one tag.
enum Failure {
    /// The unit does not answer.
    Silent,
    /// The device refused, with the reason.
    Refused(String),
    Value(CodecError),
}

impl From<Failure> for DeviceError {
    fn from(f: Failure) -> Self {
        match f {
            Failure::Silent => DeviceError::Link("the unit does not answer".into()),
            Failure::Refused(e) => DeviceError::Refused(e),
            Failure::Value(e) => DeviceError::Value(e.to_string()),
        }
    }
}

impl Failure {
    fn quality(&self) -> Quality {
        Quality::Bad(match self {
            Failure::Silent => BadReason::CommFailure,
            Failure::Refused(_) | Failure::Value(_) => BadReason::DeviceFailure,
        })
    }
}

type TagResults = Vec<(usize, Result<Value, Failure>)>;

impl Worker {
    fn new(
        cfg: DriverConfig,
        updates: broadcast::Sender<Arc<Vec<TagUpdate>>>,
        status_tx: watch::Sender<DriverStatus>,
    ) -> Self {
        let now = Instant::now();
        let groups = cfg
            .groups
            .iter()
            .map(|g| GroupState {
                name: g.name.clone(),
                interval: g.interval.max(Duration::from_millis(10)),
                names: g.tags.iter().map(|t| Arc::from(t.name.as_str())).collect(),
                addresses: g.tags.iter().map(|t| t.address.clone()).collect(),
                last: vec![None; g.tags.len()],
                learned: Learned::default(),
                plan: None,
                due: now,
                last_started: None,
            })
            .collect();
        let status = status_tx.borrow().clone();
        Worker {
            device: Arc::from(cfg.name.as_str()),
            cfg,
            groups,
            updates,
            status_tx,
            status,
            resting: HashMap::new(),
            answered: false,
            last_request: now,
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
            self.answered = false;
            self.resting.clear();
            let error = match Link::connect(&self.cfg.link).await {
                Ok(mut link) => {
                    self.last_request = Instant::now();
                    for g in &mut self.groups {
                        g.due = self.last_request;
                    }
                    match self.session(&mut link, &mut cmd).await {
                        Flow::Reconnect(e) => e,
                        _ => return self.stop(),
                    }
                }
                Err(e) => e,
            };
            if self.answered {
                warn!(device = %self.device, %error, "connection lost");
                ever = true;
                backoff = self.cfg.reconnect_min;
            } else {
                debug!(device = %self.device, %error, "connect failed");
            }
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
                        Some(Command::Write { items, reply }) => {
                            let _ = reply.send(vec![Err(DeviceError::NotConnected); items.len()]);
                        }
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

    /// Poll and serve commands until the connection breaks or the driver stops.
    async fn session(&mut self, link: &mut Link, cmd: &mut mpsc::Receiver<Command>) -> Flow {
        loop {
            let next = (0..self.groups.len()).min_by_key(|&i| self.groups[i].due);
            let due = next.map(|i| self.groups[i].due);
            let sleep = async {
                match due {
                    Some(t) => tokio::time::sleep_until(t).await,
                    None => std::future::pending().await,
                }
            };
            let flow = tokio::select! {
                biased;
                c = cmd.recv() => self.command(link, c).await,
                () = sleep => self.poll_group(link, cmd, next.unwrap_or(0)).await,
            };
            if !matches!(flow, Flow::Continue) {
                return flow;
            }
        }
    }

    async fn command(&mut self, link: &mut Link, c: Option<Command>) -> Flow {
        match c {
            None | Some(Command::Shutdown) => Flow::Stop,
            Some(Command::Write { items, reply }) => {
                let (results, flow) = self.do_write(link, &items).await;
                let _ = reply.send(results);
                flow
            }
            Some(Command::Read { addresses, reply }) => {
                let mut out = Vec::with_capacity(addresses.len());
                let mut flow = Flow::Continue;
                for a in &addresses {
                    if let Flow::Reconnect(e) = &flow {
                        out.push(Err(DeviceError::Link(e.to_string())));
                        continue;
                    }
                    let unit = a.unit.unwrap_or(self.cfg.link.unit);
                    // Asked for by a person: also try a unit that rests.
                    out.push(match self.read_one(link, a, unit).await {
                        Ok(r) => r.map_err(Into::into),
                        Err(e) => {
                            let text = e.to_string();
                            flow = Flow::Reconnect(e);
                            Err(DeviceError::Link(text))
                        }
                    });
                }
                let _ = reply.send(out);
                flow
            }
        }
    }

    /// Before a request: make sure the device did not hang up in a quiet period. Nothing
    /// was sent yet, so this is safe before a write too.
    async fn wake(&mut self, link: &mut Link) -> Result<(), LinkError> {
        if self.last_request.elapsed() >= IDLE && link.is_closed() {
            debug!(device = %self.device, "the device closed the idle connection");
            *link = Link::connect(&self.cfg.link).await?;
        }
        self.last_request = Instant::now();
        self.status.jobs += 1;
        Ok(())
    }

    /// Keep the state up to date with what a request gave. `Err` when the connection is of
    /// no use any more.
    fn outcome<T>(
        &mut self,
        unit: u8,
        r: Result<T, LinkError>,
    ) -> Result<Result<T, LinkError>, LinkError> {
        self.last_request = Instant::now();
        let silent = match &r {
            Err(e) if e.is_fatal() => return r.map(Ok),
            Err(LinkError::Timeout { .. }) => true,
            Err(LinkError::Exception(e)) => e.is_gateway(),
            _ => false,
        };
        // The gateway itself is there when it sends an exception.
        if !matches!(r, Err(LinkError::Timeout { .. })) && !self.answered {
            self.answered = true;
            self.status.connects += 1;
            info!(device = %self.device, "connected");
            self.state(LinkState::Connected { pdu_size: None });
        }
        if silent {
            if let Err(e) = &r {
                warn!(device = %self.device, unit, error = %e, "unit does not answer");
            }
            self.resting.insert(unit, Instant::now() + UNIT_REST);
            // Nobody left who answers: start over with a new connection.
            if matches!(r, Err(LinkError::Timeout { .. })) && self.all_resting() {
                return r.map(Ok);
            }
        } else if self.resting.remove(&unit).is_some() {
            info!(device = %self.device, unit, "unit answers again");
        }
        Ok(r)
    }

    fn all_resting(&self) -> bool {
        self.groups
            .iter()
            .flat_map(|g| &g.addresses)
            .all(|a| self.rests(a.unit.unwrap_or(self.cfg.link.unit)))
    }

    fn rests(&self, unit: u8) -> bool {
        self.resting.get(&unit).is_some_and(|t| *t > Instant::now())
    }

    async fn read_block(
        &mut self,
        link: &mut Link,
        b: &Block,
    ) -> Result<Result<Vec<u16>, LinkError>, LinkError> {
        self.wake(link).await?;
        let r = link.read(b.unit, b.area, b.offset, b.count).await;
        self.outcome(b.unit, r)
    }

    async fn read_one(
        &mut self,
        link: &mut Link,
        a: &ModbusAddress,
        unit: u8,
    ) -> Result<Result<Value, Failure>, LinkError> {
        let b = Block {
            unit,
            area: a.area,
            offset: a.offset,
            count: a.count(),
            tags: vec![0],
        };
        Ok(match self.read_block(link, &b).await? {
            Ok(regs) => self.value(a, &b, &regs),
            Err(e) => Err(failure(&e)),
        })
    }

    /// Take one tag out of the registers of its block.
    fn value(&self, a: &ModbusAddress, b: &Block, regs: &[u16]) -> Result<Value, Failure> {
        let from = usize::from(a.offset - b.offset);
        let own = &regs[from..from + usize::from(a.count())];
        if a.area.is_bits() {
            return Ok(Value::Bool(own[0] != 0));
        }
        codec::decode(a, own, self.cfg.link.order).map_err(Failure::Value)
    }

    async fn poll_group(
        &mut self,
        link: &mut Link,
        cmd: &mut mpsc::Receiver<Command>,
        gi: usize,
    ) -> Flow {
        let started = Instant::now();
        let g = &mut self.groups[gi];
        let actual_interval_ms = g
            .last_started
            .map(|t| started.duration_since(t).as_millis() as u64);
        g.last_started = Some(started);
        let blocks = match g.plan.take() {
            Some(p) => p,
            None => plan::build(&g.addresses, &self.cfg.link, &g.learned),
        };
        let mut all_good = !g.addresses.is_empty();
        let mut relearn = false;
        for b in &blocks {
            // A cycle over a serial line can take seconds; an operator should not wait for it.
            while let Ok(c) = cmd.try_recv() {
                let flow = self.command(link, Some(c)).await;
                if !matches!(flow, Flow::Continue) {
                    return flow;
                }
            }
            let results = if self.rests(b.unit) {
                b.tags.iter().map(|&i| (i, Err(Failure::Silent))).collect()
            } else {
                match self.read_tags(link, gi, b, &mut relearn).await {
                    Ok(r) => r,
                    Err(e) => return Flow::Reconnect(e),
                }
            };
            all_good &= results.iter().all(|(_, r)| r.is_ok());
            self.publish(gi, results);
        }

        let g = &mut self.groups[gi];
        g.plan = (!relearn).then_some(blocks);
        // Schedule the next cycle; skip missed cycles instead of bursting.
        g.due += g.interval;
        let now = Instant::now();
        if g.due < now {
            self.status.overruns += 1;
            g.due = (started + g.interval).max(now);
        }
        self.status.cycles += 1;
        let us = started.elapsed().as_micros() as u64;
        if let Some(scan) = self.status.scan_groups.get_mut(gi) {
            scan.actual_interval_ms = actual_interval_ms;
            scan.last_completed = Some(Utc::now());
            if all_good {
                scan.last_good = scan.last_completed;
            }
            scan.duration_us = us;
        }
        let cycles = &mut self.status.last_cycle_us;
        match cycles.iter_mut().find(|(n, _)| *n == g.name) {
            Some(e) => e.1 = us,
            None => cycles.push((g.name.clone(), us)),
        }
        self.publish_status();
        Flow::Continue
    }

    /// Read the tags of a block; one by one when the device refuses them together.
    async fn read_tags(
        &mut self,
        link: &mut Link,
        gi: usize,
        b: &Block,
        relearn: &mut bool,
    ) -> Result<TagResults, LinkError> {
        let answer = self.read_block(link, b).await?;
        let refused = match answer {
            Ok(regs) => {
                let g = &self.groups[gi];
                return Ok(b
                    .tags
                    .iter()
                    .map(|&i| (i, self.value(&g.addresses[i], b, &regs)))
                    .collect());
            }
            Err(e) => e,
        };
        let permanent = matches!(&refused, LinkError::Exception(x) if x.is_permanent());
        if !permanent || b.tags.len() == 1 {
            return Ok(b
                .tags
                .iter()
                .map(|&i| (i, Err(failure(&refused))))
                .collect());
        }

        let mut out = Vec::with_capacity(b.tags.len());
        let mut bad = Vec::new();
        for &i in &b.tags {
            if self.rests(b.unit) {
                out.push((i, Err(Failure::Silent)));
                continue;
            }
            let a = self.groups[gi].addresses[i].clone();
            let r = self.read_one(link, &a, b.unit).await?;
            if matches!(r, Err(Failure::Refused(_))) {
                bad.push(i);
            }
            out.push((i, r));
        }
        *relearn = true;
        info!(device = %self.device, unit = b.unit, offset = b.offset, count = b.count,
            refused = bad.len(), "the device refuses these registers together, reading them apart");
        let learned = &mut self.groups[gi].learned;
        let first = learned.no_gap.insert((b.unit, b.area));
        if bad.is_empty() && !(first && self.cfg.link.max_gap > 0) {
            // Each is fine, only not together.
            bad.clone_from(&b.tags);
        }
        learned.alone.extend(bad);
        Ok(out)
    }

    /// Send out what changed.
    fn publish(&mut self, gi: usize, results: TagResults) {
        let ts = Utc::now();
        let g = &mut self.groups[gi];
        let mut batch = Vec::new();
        for (i, r) in results {
            let last = g.last[i].as_ref();
            let sample = match r {
                Ok(v) => Sample::good(v, ts),
                Err(f) => {
                    self.status.item_errors += 1;
                    Sample::bad(last.and_then(|s| s.value.clone()), f.quality(), ts)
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
    }

    async fn do_write(
        &mut self,
        link: &mut Link,
        items: &[(ModbusAddress, Value)],
    ) -> (Vec<Result<(), DeviceError>>, Flow) {
        let mut results = Vec::with_capacity(items.len());
        let mut flow = Flow::Continue;
        for (a, v) in items {
            let r = if let Flow::Reconnect(e) = &flow {
                Err(DeviceError::Link(e.to_string()))
            } else {
                match self.write_one(link, a, v).await {
                    Ok(r) => r,
                    Err(e) => {
                        let text = e.to_string();
                        flow = Flow::Reconnect(e);
                        Err(DeviceError::Link(text))
                    }
                }
            };
            match &r {
                Ok(()) => info!(device = %self.device, address = %a, value = %v, "write"),
                Err(e) => warn!(device = %self.device, address = %a, error = %e, "write failed"),
            }
            results.push(r);
        }
        // Read back soon, so the screens show the new value at once.
        let now = Instant::now();
        let own = self.cfg.link.unit;
        for g in &mut self.groups {
            let written = |a: &ModbusAddress| items.iter().any(|(w, _)| overlaps(a, w, own));
            if g.addresses.iter().any(written) {
                g.due = g.due.min(now);
            }
        }
        (results, flow)
    }

    async fn write_one(
        &mut self,
        link: &mut Link,
        a: &ModbusAddress,
        v: &Value,
    ) -> Result<Result<(), DeviceError>, LinkError> {
        if !a.area.is_writable() {
            return Ok(Err(DeviceError::Refused(format!(
                "`{}` can only be read",
                a.text()
            ))));
        }
        let unit = a.unit.unwrap_or(self.cfg.link.unit);
        let r = match (a.data_type, v) {
            (DataType::Bool, Value::Bool(on)) => {
                self.wake(link).await?;
                match a.bit {
                    Some(bit) => link.write_bit(unit, a.offset, bit, *on).await,
                    None => link.write_coil(unit, a.offset, *on).await,
                }
            }
            _ => match codec::encode(a, v, self.cfg.link.order) {
                Ok(regs) => {
                    self.wake(link).await?;
                    link.write_registers(unit, a.offset, &regs).await
                }
                Err(e) => return Ok(Err(DeviceError::Value(e.to_string()))),
            },
        };
        Ok(match self.outcome(unit, r)? {
            Ok(()) => Ok(()),
            Err(LinkError::Exception(e)) => Err(DeviceError::Refused(e.to_string())),
            // The device may have done it: only reading back tells.
            Err(e) => Err(DeviceError::Link(e.to_string())),
        })
    }

    fn mark_all_bad(&mut self, reason: BadReason) {
        for gi in 0..self.groups.len() {
            let ts = Utc::now();
            let q = Quality::Bad(reason);
            let g = &mut self.groups[gi];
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

fn failure(e: &LinkError) -> Failure {
    match e {
        LinkError::Exception(x) if !x.is_gateway() => Failure::Refused(x.to_string()),
        _ => Failure::Silent,
    }
}

fn overlaps(a: &ModbusAddress, b: &ModbusAddress, own: u8) -> bool {
    a.unit.unwrap_or(own) == b.unit.unwrap_or(own)
        && a.area == b.area
        && u32::from(a.offset) < b.end()
        && u32::from(b.offset) < a.end()
}
