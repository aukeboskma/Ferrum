//! The S7 driver: one task per PLC that polls scan groups and executes writes.
//!
//! * Each PLC gets one connection and one tokio task. S7-300/400 CPUs serve one
//!   job at a time per connection anyway, and a single owner keeps the job
//!   order predictable.
//! * Writes have priority over polling: a pending write is sent before the next
//!   poll job, and the groups that contain the written address are re-read
//!   right after, so the HMI shows the new value at once.
//! * Only changed values (or quality changes) are published, one batch per
//!   group cycle.
//! * When the connection breaks, every tag turns bad (keeping its last value),
//!   and the driver reconnects with exponential back-off.

use crate::address::S7Address;
use crate::codec::{self, CodecError};
use crate::link::{LinkConfig, LinkError, S7Link};
use crate::plan::{PlanBuffers, PlanConfig, ReadPlan};
use crate::proto::{self, ItemError, WriteData, WriteItem};
use bytes::Bytes;
use chrono::Utc;
use serde::{Deserialize, Serialize};
use skipper_core::{BadReason, DataType, Quality, Sample, Value};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;
use thiserror::Error;
use tokio::sync::{broadcast, mpsc, oneshot, watch};
use tokio::time::Instant;
use tracing::{debug, info, warn};

/// A tag: a name and where it lives in the PLC.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TagDef {
    pub name: String,
    pub address: S7Address,
}

impl TagDef {
    pub fn new(name: impl Into<String>, address: S7Address) -> Self {
        Self {
            name: name.into(),
            address,
        }
    }
}

/// Tags polled at the same interval.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScanGroup {
    pub name: String,
    pub interval: Duration,
    pub tags: Vec<TagDef>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DriverConfig {
    /// Device name, e.g. `PLC_ONTVANGST`. Used in updates and logs.
    pub name: String,
    pub link: LinkConfig,
    pub groups: Vec<ScanGroup>,
    /// Merge tags into one read item when the gap between them is at most this many bytes.
    pub max_gap: u32,
    pub reconnect_min: Duration,
    pub reconnect_max: Duration,
}

impl DriverConfig {
    pub fn new(name: impl Into<String>, link: LinkConfig) -> Self {
        Self {
            name: name.into(),
            link,
            groups: Vec::new(),
            max_gap: 32,
            reconnect_min: Duration::from_millis(500),
            reconnect_max: Duration::from_secs(30),
        }
    }
}

/// A changed value.
#[derive(Debug, Clone, PartialEq)]
pub struct TagUpdate {
    pub device: Arc<str>,
    pub tag: Arc<str>,
    pub sample: Sample,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum LinkState {
    Connecting,
    Connected { pdu_size: u16 },
    Disconnected { error: String, retry_in_ms: u64 },
    Stopped,
}

/// Poll timing independent of whether the value changed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ScanStatus {
    pub name: String,
    pub requested_interval_ms: u64,
    pub actual_interval_ms: Option<u64>,
    pub last_completed: Option<chrono::DateTime<Utc>>,
    pub last_good: Option<chrono::DateTime<Utc>>,
    pub duration_us: u64,
}

/// Live diagnostics, published through a `watch` channel.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DriverStatus {
    pub scan_groups: Vec<ScanStatus>,
    pub state: LinkState,
    pub connects: u64,
    pub cycles: u64,
    /// Group cycles that started later than one interval after their due time.
    pub overruns: u64,
    pub jobs: u64,
    pub item_errors: u64,
    /// Duration of the last cycle per group, in microseconds.
    pub last_cycle_us: Vec<(String, u64)>,
}

#[derive(Debug, Clone, Error, PartialEq)]
pub enum WriteError {
    #[error("not connected to the PLC")]
    NotConnected,
    #[error("unknown tag `{0}`")]
    UnknownTag(String),
    #[error(transparent)]
    Codec(#[from] CodecError),
    #[error("PLC refused the write: {0}")]
    Plc(ItemError),
    #[error("communication error: {0}")]
    Link(String),
    #[error("driver stopped")]
    Stopped,
}

#[derive(Debug, Clone, Error, PartialEq)]
pub enum ReadError {
    #[error("not connected to the PLC")]
    NotConnected,
    #[error("PLC refused the read: {0}")]
    Plc(ItemError),
    #[error(transparent)]
    Codec(#[from] CodecError),
    #[error("communication error: {0}")]
    Link(String),
    #[error("driver stopped")]
    Stopped,
}

enum Command {
    Write {
        items: Vec<(S7Address, Value)>,
        reply: oneshot::Sender<Vec<Result<(), WriteError>>>,
    },
    Read {
        addrs: Vec<S7Address>,
        reply: oneshot::Sender<Vec<Result<Value, ReadError>>>,
    },
    Shutdown,
}

/// Handle to a running driver. Cheap to clone.
#[derive(Clone)]
pub struct S7Driver {
    cmd: mpsc::Sender<Command>,
    updates: broadcast::Sender<Arc<Vec<TagUpdate>>>,
    status: watch::Receiver<DriverStatus>,
    tags: Arc<HashMap<String, S7Address>>,
}

impl S7Driver {
    /// Start the driver task. It connects in the background.
    pub fn spawn(cfg: DriverConfig) -> S7Driver {
        let (cmd_tx, cmd_rx) = mpsc::channel(256);
        let (upd_tx, _) = broadcast::channel(1024);
        let (st_tx, st_rx) = watch::channel(DriverStatus {
            scan_groups: cfg
                .groups
                .iter()
                .map(|g| ScanStatus {
                    name: g.name.clone(),
                    requested_interval_ms: g.interval.as_millis().max(10) as u64,
                    actual_interval_ms: None,
                    last_completed: None,
                    last_good: None,
                    duration_us: 0,
                })
                .collect(),
            state: LinkState::Connecting,
            connects: 0,
            cycles: 0,
            overruns: 0,
            jobs: 0,
            item_errors: 0,
            last_cycle_us: Vec::new(),
        });
        let tags: HashMap<String, S7Address> = cfg
            .groups
            .iter()
            .flat_map(|g| g.tags.iter())
            .map(|t| (t.name.clone(), t.address.clone()))
            .collect();
        let worker = Worker::new(cfg, upd_tx.clone(), st_tx);
        tokio::spawn(worker.run(cmd_rx));
        S7Driver {
            cmd: cmd_tx,
            updates: upd_tx,
            status: st_rx,
            tags: Arc::new(tags),
        }
    }

    /// Receive batches of changed values. The first batch after (re)connecting contains every tag.
    pub fn subscribe(&self) -> broadcast::Receiver<Arc<Vec<TagUpdate>>> {
        self.updates.subscribe()
    }

    pub fn status(&self) -> watch::Receiver<DriverStatus> {
        self.status.clone()
    }

    /// Write values to absolute addresses. Bits are written as bits.
    pub async fn write(&self, items: Vec<(S7Address, Value)>) -> Vec<Result<(), WriteError>> {
        let n = items.len();
        let (tx, rx) = oneshot::channel();
        if self
            .cmd
            .send(Command::Write { items, reply: tx })
            .await
            .is_err()
        {
            return vec![Err(WriteError::Stopped); n];
        }
        rx.await
            .unwrap_or_else(|_| vec![Err(WriteError::Stopped); n])
    }

    /// Write one value to a configured tag.
    pub async fn write_tag(&self, tag: &str, value: Value) -> Result<(), WriteError> {
        let addr = self
            .tags
            .get(tag)
            .cloned()
            .ok_or_else(|| WriteError::UnknownTag(tag.to_string()))?;
        self.write(vec![(addr, value)])
            .await
            .pop()
            .unwrap_or(Err(WriteError::Stopped))
    }

    /// Read addresses once, outside the scan groups.
    pub async fn read(&self, addrs: Vec<S7Address>) -> Vec<Result<Value, ReadError>> {
        let n = addrs.len();
        let (tx, rx) = oneshot::channel();
        if self
            .cmd
            .send(Command::Read { addrs, reply: tx })
            .await
            .is_err()
        {
            return vec![Err(ReadError::Stopped); n];
        }
        rx.await
            .unwrap_or_else(|_| vec![Err(ReadError::Stopped); n])
    }

    /// Stop the driver and close the connection.
    pub async fn shutdown(&self) {
        let _ = self.cmd.send(Command::Shutdown).await;
    }
}

struct GroupState {
    name: String,
    interval: Duration,
    names: Vec<Arc<str>>,
    addrs: Vec<S7Address>,
    last: Vec<Option<Sample>>,
    isolated: HashSet<usize>,
    plan: Option<ReadPlan>,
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
}

enum Flow {
    Continue,
    Reconnect(LinkError),
    Stop,
}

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
                addrs: g.tags.iter().map(|t| t.address.clone()).collect(),
                last: vec![None; g.tags.len()],
                isolated: HashSet::new(),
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
        }
    }

    fn publish_status(&self) {
        let _ = self.status_tx.send(self.status.clone());
    }

    async fn run(mut self, mut cmd: mpsc::Receiver<Command>) {
        let mut backoff = self.cfg.reconnect_min;
        let mut first = true;
        loop {
            self.status.state = LinkState::Connecting;
            self.publish_status();
            match S7Link::connect(&self.cfg.link).await {
                Ok(mut link) => {
                    info!(device = %self.device, pdu = link.pdu_size(), "connected");
                    backoff = self.cfg.reconnect_min;
                    first = false;
                    self.status.connects += 1;
                    self.status.state = LinkState::Connected {
                        pdu_size: link.pdu_size(),
                    };
                    self.publish_status();
                    let now = Instant::now();
                    for g in &mut self.groups {
                        g.plan = None;
                        g.due = now;
                    }
                    match self.session(&mut link, &mut cmd).await {
                        Flow::Stop => break,
                        Flow::Reconnect(e) => {
                            warn!(device = %self.device, error = %e, "connection lost");
                            self.mark_all_bad(BadReason::CommFailure);
                            self.status.state = LinkState::Disconnected {
                                error: e.to_string(),
                                retry_in_ms: 0,
                            };
                            self.publish_status();
                        }
                        Flow::Continue => {}
                    }
                }
                Err(e) => {
                    debug!(device = %self.device, error = %e, "connect failed");
                    self.mark_all_bad(if first {
                        BadReason::NotConnected
                    } else {
                        BadReason::CommFailure
                    });
                    self.status.state = LinkState::Disconnected {
                        error: e.to_string(),
                        retry_in_ms: backoff.as_millis() as u64,
                    };
                    self.publish_status();
                    // Wait for the back-off, but keep answering commands.
                    let until = Instant::now() + backoff;
                    loop {
                        tokio::select! {
                            _ = tokio::time::sleep_until(until) => break,
                            c = cmd.recv() => match c {
                                None | Some(Command::Shutdown) => { self.stop(); return; }
                                Some(Command::Write { items, reply }) => { let _ = reply.send(vec![Err(WriteError::NotConnected); items.len()]); }
                                Some(Command::Read { addrs, reply }) => { let _ = reply.send(vec![Err(ReadError::NotConnected); addrs.len()]); }
                            }
                        }
                    }
                    backoff = (backoff * 2).min(self.cfg.reconnect_max);
                }
            }
        }
        self.stop();
    }

    fn stop(&mut self) {
        self.mark_all_bad(BadReason::OutOfService);
        self.status.state = LinkState::Stopped;
        self.publish_status();
    }

    /// Poll and serve commands until the connection breaks or the driver stops.
    async fn session(&mut self, link: &mut S7Link, cmd: &mut mpsc::Receiver<Command>) -> Flow {
        let pcfg = PlanConfig {
            pdu_size: link.pdu_size(),
            max_gap: self.cfg.max_gap,
        };
        loop {
            let next = self.groups.iter().map(|g| g.due).min();
            let sleep = async {
                match next {
                    Some(t) => tokio::time::sleep_until(t).await,
                    None => std::future::pending().await,
                }
            };
            let flow = tokio::select! {
                biased;
                c = cmd.recv() => match c {
                    None | Some(Command::Shutdown) => Flow::Stop,
                    Some(Command::Write { items, reply }) => {
                        let (results, flow) = self.do_write(link, &items).await;
                        let _ = reply.send(results);
                        flow
                    }
                    Some(Command::Read { addrs, reply }) => {
                        let (results, flow) = read_once(link, &addrs, pcfg).await;
                        let _ = reply.send(results);
                        flow
                    }
                },
                _ = sleep => {
                    let now = Instant::now();
                    let gi = self.groups.iter().enumerate().min_by_key(|(_, g)| g.due).map(|(i, _)| i).unwrap_or(0);
                    self.poll_group(link, gi, pcfg, now).await
                }
            };
            match flow {
                Flow::Continue => {}
                other => return other,
            }
        }
    }

    async fn poll_group(
        &mut self,
        link: &mut S7Link,
        gi: usize,
        pcfg: PlanConfig,
        now: Instant,
    ) -> Flow {
        let started = Instant::now();
        let g = &mut self.groups[gi];
        let actual_interval_ms = g
            .last_started
            .map(|t| started.duration_since(t).as_millis() as u64);
        g.last_started = Some(started);
        if g.plan.is_none() {
            let plan = ReadPlan::build(g.addrs.iter().enumerate(), pcfg, &g.isolated);
            debug!(group = %g.name, tags = plan.tag_count(), jobs = plan.jobs.len(), bytes = plan.bytes_per_cycle(), "read plan built");
            g.plan = Some(plan);
        }
        let Some(plan) = g.plan.take() else {
            return Flow::Continue;
        };
        let (bufs, flow) = execute(link, &plan, &mut self.status.jobs).await;
        if let Flow::Reconnect(e) = flow {
            self.groups[gi].plan = Some(plan);
            return Flow::Reconnect(e);
        }

        let ts = Utc::now();
        let mut values: Vec<(usize, Result<Value, Quality>)> = Vec::with_capacity(plan.tag_count());
        let mut suspects = Vec::new();
        let g = &mut self.groups[gi];
        for (i, res, shared) in plan.results(&bufs) {
            let addr = &g.addrs[i];
            match res {
                Ok(bytes) => match codec::decode(addr.data_type, bytes, addr.bit) {
                    Ok(v) => values.push((i, Ok(v))),
                    Err(e) => {
                        warn!(tag = %g.names[i], error = %e, "decode failed");
                        values.push((i, Err(Quality::Bad(BadReason::ConfigError))));
                    }
                },
                Err(e) => {
                    self.status.item_errors += 1;
                    if shared && !g.isolated.contains(&i) {
                        suspects.push(i);
                    }
                    debug!(tag = %g.names[i], error = %e, "item error");
                    values.push((i, Err(Quality::Bad(BadReason::DeviceFailure))));
                }
            }
        }

        // Tags that failed together with neighbours: read them one by one to find the culprit(s),
        // then give the bad ones a range of their own so the rest of the range reads fine again.
        if !suspects.is_empty() {
            let addrs: Vec<S7Address> = suspects.iter().map(|&i| g.addrs[i].clone()).collect();
            let (single, flow) = read_once(link, &addrs, pcfg).await;
            if let Flow::Reconnect(e) = flow {
                g.plan = Some(plan);
                return Flow::Reconnect(e);
            }
            for (&i, r) in suspects.iter().zip(single) {
                g.isolated.insert(i);
                if let Ok(v) = r {
                    if let Some(slot) = values.iter_mut().find(|(t, _)| *t == i) {
                        slot.1 = Ok(v);
                    }
                }
            }
            info!(group = %g.name, isolated = suspects.len(), "isolating failing tags");
            g.plan = None; // rebuild next cycle
        } else {
            g.plan = Some(plan);
        }

        let all_good = !values.is_empty() && values.iter().all(|(_, r)| r.is_ok());
        let mut batch = Vec::new();
        for (i, r) in values {
            let sample = match r {
                Ok(v) => Sample::good(v, ts),
                Err(q) => Sample::bad(g.last[i].as_ref().and_then(|s| s.value.clone()), q, ts),
            };
            let changed = match &g.last[i] {
                Some(prev) => prev.value != sample.value || prev.quality != sample.quality,
                None => true,
            };
            if changed {
                batch.push(TagUpdate {
                    device: self.device.clone(),
                    tag: g.names[i].clone(),
                    sample: sample.clone(),
                });
                g.last[i] = Some(sample);
            }
        }

        // Schedule the next cycle; skip missed cycles instead of bursting.
        g.due += g.interval;
        if g.due < now {
            self.status.overruns += 1;
            g.due = now + g.interval;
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
        match self
            .status
            .last_cycle_us
            .iter_mut()
            .find(|(n, _)| *n == g.name)
        {
            Some(e) => e.1 = us,
            None => self.status.last_cycle_us.push((g.name.clone(), us)),
        }
        if !batch.is_empty() {
            let _ = self.updates.send(Arc::new(batch));
        }
        self.publish_status();
        Flow::Continue
    }

    async fn do_write(
        &mut self,
        link: &mut S7Link,
        items: &[(S7Address, Value)],
    ) -> (Vec<Result<(), WriteError>>, Flow) {
        let mut results: Vec<Result<(), WriteError>> = vec![Ok(()); items.len()];
        // Encode, and split large values into PDU-sized pieces.
        let max = (usize::from(link.pdu_size()).saturating_sub(
            proto::REQUEST_OVERHEAD + proto::ADDRESS_ITEM_LEN + proto::DATA_ITEM_HEADER,
        )) & !1;
        let mut wire: Vec<(usize, WriteItem)> = Vec::new();
        for (i, (addr, value)) in items.iter().enumerate() {
            if addr.data_type == DataType::Bool {
                match value {
                    Value::Bool(b) => wire.push((
                        i,
                        WriteItem {
                            area: addr.area,
                            db: addr.db,
                            start: addr.start,
                            data: WriteData::Bit {
                                bit: addr.bit,
                                value: *b,
                            },
                        },
                    )),
                    v => {
                        results[i] = Err(CodecError::Mismatch {
                            value: v.to_string(),
                            ty: DataType::Bool,
                        }
                        .into())
                    }
                }
                continue;
            }
            match codec::encode(value, addr.data_type) {
                Ok(bytes) => {
                    let unit = if addr.area.is_element_addressed() {
                        2
                    } else {
                        1
                    };
                    for (k, chunk) in bytes.chunks(max.max(2)).enumerate() {
                        let off = (k * max.max(2) / unit) as u32;
                        wire.push((
                            i,
                            WriteItem {
                                area: addr.area,
                                db: addr.db,
                                start: addr.start + off,
                                data: WriteData::Bytes(Bytes::copy_from_slice(chunk)),
                            },
                        ));
                    }
                }
                Err(e) => results[i] = Err(e.into()),
            }
        }

        // Pack into jobs.
        let pdu = usize::from(link.pdu_size());
        let mut start = 0;
        while start < wire.len() {
            let mut end = start;
            let mut size = proto::REQUEST_OVERHEAD;
            while end < wire.len()
                && end - start < proto::MAX_ITEMS_PER_PDU
                && (end == start || size + wire[end].1.request_size() <= pdu)
            {
                size += wire[end].1.request_size();
                end += 1;
            }
            let job: Vec<WriteItem> = wire[start..end].iter().map(|(_, w)| w.clone()).collect();
            self.status.jobs += 1;
            match link.write(&job).await {
                Ok(rs) => {
                    for ((i, _), r) in wire[start..end].iter().zip(rs) {
                        if let Err(e) = r {
                            results[*i] = Err(WriteError::Plc(e));
                        }
                    }
                }
                Err(e) => {
                    for (i, _) in &wire[start..end] {
                        results[*i] = Err(WriteError::Link(e.to_string()));
                    }
                    if e.is_fatal() {
                        for (i, _) in &wire[end..] {
                            results[*i] = Err(WriteError::Link(e.to_string()));
                        }
                        return (results, Flow::Reconnect(e));
                    }
                }
            }
            start = end;
        }

        // Re-read the groups that contain a written address soon.
        let now = Instant::now();
        for g in &mut self.groups {
            if g.addrs
                .iter()
                .any(|a| items.iter().any(|(w, _)| overlaps(a, w)))
            {
                g.due = g.due.min(now);
            }
        }
        for (i, r) in results.iter().enumerate() {
            match r {
                Ok(()) => {
                    info!(device = %self.device, address = %items[i].0, value = %items[i].1, "write")
                }
                Err(e) => {
                    warn!(device = %self.device, address = %items[i].0, error = %e, "write failed")
                }
            }
        }
        (results, Flow::Continue)
    }

    fn mark_all_bad(&mut self, reason: BadReason) {
        let ts = Utc::now();
        let mut batch = Vec::new();
        for g in &mut self.groups {
            for (i, last) in g.last.iter_mut().enumerate() {
                let q = Quality::Bad(reason);
                if last.as_ref().map(|s| s.quality) == Some(q) {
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
        }
        if !batch.is_empty() {
            let _ = self.updates.send(Arc::new(batch));
        }
    }
}

fn overlaps(a: &S7Address, b: &S7Address) -> bool {
    a.area == b.area && a.db == b.db && a.start < b.end() && b.start < a.end()
}

/// Run every job of a plan. Stops at the first fatal link error.
async fn execute(link: &mut S7Link, plan: &ReadPlan, jobs: &mut u64) -> (PlanBuffers, Flow) {
    let mut bufs = plan.buffers();
    for (j, job) in plan.jobs.iter().enumerate() {
        *jobs += 1;
        match link.read(&job.items).await {
            Ok(r) => plan.store(j, r, &mut bufs),
            Err(e) if e.is_fatal() => return (bufs, Flow::Reconnect(e)),
            Err(e) => {
                warn!(error = %e, "read job rejected");
                plan.fail(j, ItemError::Other(0), &mut bufs);
            }
        }
    }
    (bufs, Flow::Continue)
}

async fn read_once(
    link: &mut S7Link,
    addrs: &[S7Address],
    pcfg: PlanConfig,
) -> (Vec<Result<Value, ReadError>>, Flow) {
    let all: HashSet<usize> = (0..addrs.len()).collect();
    let plan = ReadPlan::build(addrs.iter().enumerate(), pcfg, &all);
    let mut jobs = 0;
    let (bufs, flow) = execute(link, &plan, &mut jobs).await;
    if let Flow::Reconnect(e) = flow {
        let msg = e.to_string();
        return (
            vec![Err(ReadError::Link(msg)); addrs.len()],
            Flow::Reconnect(e),
        );
    }
    let mut out: Vec<Result<Value, ReadError>> =
        vec![Err(ReadError::Plc(ItemError::Missing)); addrs.len()];
    for (i, res, _) in plan.results(&bufs) {
        out[i] = match res {
            Ok(b) => codec::decode(addrs[i].data_type, b, addrs[i].bit).map_err(ReadError::from),
            Err(e) => Err(ReadError::Plc(e)),
        };
    }
    (out, Flow::Continue)
}
