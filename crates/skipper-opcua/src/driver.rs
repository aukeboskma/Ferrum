//! One task per server that polls scan groups and executes writes, like the S7 driver:
//!
//! * a write goes before the next cycle, and the groups with the written node are read again
//!   right after it;
//! * only changed values (or qualities) are published, one batch per cycle;
//! * when the connection breaks every tag turns bad, keeping its last value, and the driver
//!   connects again, waiting longer each time.

use crate::connect::{connect, Connection, UaLink};
use crate::convert::{from_value, to_value, Wire};
use crate::node;
use chrono::Utc;
use opcua::types::{
    AttributeId, DataValue, Error as UaError, NodeId, NumericRange, StatusCode, Variant, WriteValue,
};
use skipper_core::{BadReason, DataType, Quality, Sample, Value};
use skipper_driver::{DeviceError, Driver, DriverStatus, LinkState, ScanGroup, TagUpdate};
use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{broadcast, mpsc, oneshot, watch};
use tokio::time::Instant;
use tracing::{debug, info, warn};

/// A node and how to read it.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct UaAddress {
    /// See [`crate::node`].
    pub node: String,
    pub data_type: DataType,
}

/// Asked before every attempt to connect, so that settings that cannot be had right now
/// (a certificate in a database that is away) are tried again too.
pub type LinkSource = Arc<dyn Fn() -> Pin<Box<dyn Future<Output = UaLink> + Send>> + Send + Sync>;

#[derive(Clone)]
pub struct UaConfig {
    /// Device name; used in updates and logs.
    pub name: String,
    pub link: LinkSource,
    pub groups: Vec<ScanGroup<UaAddress>>,
    pub reconnect_min: Duration,
    pub reconnect_max: Duration,
}

impl UaConfig {
    pub fn new(name: impl Into<String>, link: UaLink) -> Self {
        let source: LinkSource = Arc::new(move || Box::pin(std::future::ready(link.clone())));
        Self::with_source(name, source)
    }

    pub fn with_source(name: impl Into<String>, link: LinkSource) -> Self {
        Self {
            name: name.into(),
            link,
            groups: Vec::new(),
            reconnect_min: Duration::from_secs(1),
            reconnect_max: Duration::from_secs(30),
        }
    }
}

type Reply<T> = oneshot::Sender<Vec<Result<T, DeviceError>>>;

enum Command {
    Write(Vec<(UaAddress, Value)>, Reply<()>),
    Read(Vec<UaAddress>, Reply<Value>),
    Shutdown,
}

/// Handle to a running driver. Cheap to clone.
#[derive(Clone)]
pub struct UaDriver {
    cmd: mpsc::Sender<Command>,
    updates: broadcast::Sender<Arc<Vec<TagUpdate>>>,
    status: watch::Receiver<DriverStatus>,
    tags: Arc<HashMap<String, UaAddress>>,
}

impl UaDriver {
    /// Start the driver task. It connects in the background.
    pub fn spawn(cfg: UaConfig) -> UaDriver {
        let (cmd, commands) = mpsc::channel(256);
        let (updates, _) = broadcast::channel(1024);
        let groups = cfg.groups.iter().map(|g| (g.name.as_str(), g.interval));
        let status = DriverStatus::new(LinkState::Connecting, groups);
        let (status_tx, status_rx) = watch::channel(status.clone());
        let all = cfg.groups.iter().flat_map(|g| &g.tags);
        let tags = all.map(|t| (t.name.clone(), t.address.clone())).collect();
        let now = Instant::now();
        let groups = cfg.groups.iter().map(|g| Group {
            interval: g.interval.max(Duration::from_millis(10)),
            names: g.tags.iter().map(|t| Arc::from(t.name.as_str())).collect(),
            addresses: g.tags.iter().map(|t| t.address.clone()).collect(),
            last: vec![None; g.tags.len()],
            nodes: None,
            due: now,
            started: None,
            failing: 0,
        });
        let worker = Worker {
            device: Arc::from(cfg.name.as_str()),
            groups: groups.collect(),
            cfg,
            updates: updates.clone(),
            status_tx,
            status,
            wires: HashMap::new(),
            batch: 0,
        };
        tokio::spawn(worker.run(commands));
        UaDriver {
            cmd,
            updates,
            status: status_rx,
            tags: Arc::new(tags),
        }
    }

    async fn ask<T>(
        &self,
        n: usize,
        make: impl FnOnce(Reply<T>) -> Command,
    ) -> Vec<Result<T, DeviceError>> {
        let stopped = || (0..n).map(|_| Err(DeviceError::Stopped)).collect();
        let (tx, rx) = oneshot::channel();
        if self.cmd.send(make(tx)).await.is_err() {
            return stopped();
        }
        rx.await.unwrap_or_else(|_| stopped())
    }
}

impl Driver for UaDriver {
    type Address = UaAddress;

    fn subscribe(&self) -> broadcast::Receiver<Arc<Vec<TagUpdate>>> {
        self.updates.subscribe()
    }

    fn status(&self) -> watch::Receiver<DriverStatus> {
        self.status.clone()
    }

    async fn read(&self, addresses: Vec<UaAddress>) -> Vec<Result<Value, DeviceError>> {
        self.ask(addresses.len(), |tx| Command::Read(addresses, tx))
            .await
    }

    async fn write(&self, items: Vec<(UaAddress, Value)>) -> Vec<Result<(), DeviceError>> {
        self.ask(items.len(), |tx| Command::Write(items, tx)).await
    }

    async fn write_tag(&self, tag: &str, value: Value) -> Result<(), DeviceError> {
        let address = self.tags.get(tag).cloned();
        let address = address.ok_or_else(|| DeviceError::UnknownTag(tag.to_string()))?;
        let mut r = self.write(vec![(address, value)]).await;
        r.pop().unwrap_or(Err(DeviceError::Stopped))
    }

    async fn shutdown(&self) {
        let _ = self.cmd.send(Command::Shutdown).await;
    }
}

struct Group {
    interval: Duration,
    names: Vec<Arc<str>>,
    addresses: Vec<UaAddress>,
    last: Vec<Option<Sample>>,
    /// Per tag the (registered) node in this session.
    nodes: Option<Vec<Option<NodeId>>>,
    due: Instant,
    started: Option<Instant>,
    /// Tags that failed in the last cycle, to log a change only.
    failing: usize,
}

struct Worker {
    cfg: UaConfig,
    device: Arc<str>,
    groups: Vec<Group>,
    updates: broadcast::Sender<Arc<Vec<TagUpdate>>>,
    status_tx: watch::Sender<DriverStatus>,
    status: DriverStatus,
    /// How the nodes of this session carry their value, for writing.
    wires: HashMap<String, Wire>,
    /// Nodes per read; becomes smaller when the server finds its answers too large.
    batch: usize,
}

/// Why a session ended: an error, or `None` when the driver must stop.
type End = Option<String>;

impl Worker {
    fn publish_status(&self) {
        let _ = self.status_tx.send(self.status.clone());
    }

    fn state(&mut self, state: LinkState) {
        self.status.state = state;
        self.publish_status();
    }

    async fn run(mut self, mut cmd: mpsc::Receiver<Command>) {
        let mut wait = self.cfg.reconnect_min;
        let mut reason = BadReason::NotConnected;
        loop {
            self.state(LinkState::Connecting);
            let source = self.cfg.link.clone();
            let connecting = async move { connect(&source().await).await };
            tokio::pin!(connecting);
            let connected = loop {
                tokio::select! {
                    r = &mut connecting => break r,
                    c = cmd.recv() => if !refuse(c) { return self.stop(); },
                }
            };
            let error = match connected {
                Ok(mut c) => {
                    info!(device = %self.device, nodes_per_read = c.limits.read, "connected");
                    wait = self.cfg.reconnect_min;
                    reason = BadReason::CommFailure;
                    self.status.connects += 1;
                    self.state(LinkState::Connected { pdu_size: None });
                    self.wires.clear();
                    self.batch = c.limits.read;
                    for g in &mut self.groups {
                        g.nodes = None;
                        g.due = Instant::now();
                    }
                    let end = self.session(&mut c, &mut cmd).await;
                    c.close().await;
                    let Some(error) = end else {
                        return self.stop();
                    };
                    warn!(device = %self.device, error = %error, "connection lost");
                    error
                }
                Err(e) => {
                    debug!(device = %self.device, error = %e, "connect failed");
                    e.to_string()
                }
            };
            self.mark_all_bad(reason);
            self.state(LinkState::Disconnected {
                error,
                retry_in_ms: wait.as_millis() as u64,
            });
            let until = Instant::now() + wait;
            loop {
                tokio::select! {
                    _ = tokio::time::sleep_until(until) => break,
                    c = cmd.recv() => if !refuse(c) { return self.stop(); },
                }
            }
            wait = (wait * 2).min(self.cfg.reconnect_max);
        }
    }

    fn stop(&mut self) {
        self.mark_all_bad(BadReason::OutOfService);
        self.state(LinkState::Stopped);
    }

    async fn session(&mut self, c: &mut Connection, cmd: &mut mpsc::Receiver<Command>) -> End {
        loop {
            let next = self.groups.iter().enumerate().min_by_key(|(_, g)| g.due);
            let next = next.map(|(i, g)| (i, g.due));
            let due = async {
                match next {
                    Some((i, t)) => {
                        tokio::time::sleep_until(t).await;
                        i
                    }
                    None => std::future::pending().await,
                }
            };
            let result = tokio::select! {
                biased;
                x = cmd.recv() => match x {
                    None | Some(Command::Shutdown) => return None,
                    Some(Command::Write(items, reply)) => {
                        let (results, r) = self.write(c, &items).await;
                        let _ = reply.send(results);
                        r
                    }
                    Some(Command::Read(addresses, reply)) => {
                        let (results, r) = self.read_once(c, &addresses).await;
                        let _ = reply.send(results);
                        r
                    }
                },
                // The session noticed it itself, also while nothing is due.
                r = &mut c.task => return Some(match r {
                    Ok(code) if code.is_bad() => format!("connection closed: {code}"),
                    _ => "connection closed by the server".to_string(),
                }),
                i = due => self.poll(c, i).await,
            };
            if let Err(e) = result {
                return Some(describe(&e));
            }
        }
    }

    /// Values of any number of nodes, in as many requests as needed.
    async fn read_nodes(
        &mut self,
        c: &Connection,
        nodes: &[NodeId],
    ) -> Result<Vec<DataValue>, UaError> {
        let mut out = Vec::with_capacity(nodes.len());
        while out.len() < nodes.len() {
            let end = nodes.len().min(out.len() + self.batch.max(1));
            let part = &nodes[out.len()..end];
            self.status.jobs += 1;
            match c.read_values(part).await {
                Ok(v) => out.extend(v),
                Err(e) if part.len() > 1 && too_large(e.status()) => {
                    self.batch = part.len() / 2;
                    info!(device = %self.device, nodes_per_read = self.batch, "answers too large for the server; reading fewer nodes at once");
                }
                Err(e) => return Err(e),
            }
        }
        Ok(out)
    }

    /// Find the nodes of a group and have the server prepare them for repeated reading.
    async fn prepare(
        &self,
        c: &Connection,
        addresses: &[UaAddress],
    ) -> Result<Vec<Option<NodeId>>, UaError> {
        let mut nodes: Vec<Option<NodeId>> = Vec::with_capacity(addresses.len());
        for a in addresses {
            match node::resolve(&a.node, &c.namespaces) {
                Ok(n) => nodes.push(Some(n)),
                Err(e) => {
                    warn!(device = %self.device, address = %a.node, error = %e, "unusable address");
                    nodes.push(None);
                }
            }
        }
        let known: Vec<usize> = (0..nodes.len()).filter(|&i| nodes[i].is_some()).collect();
        for part in known.chunks(c.limits.register.max(1)) {
            let ids: Vec<NodeId> = part.iter().filter_map(|&i| nodes[i].clone()).collect();
            match c.wait(c.session.register_nodes(&ids)).await {
                Ok(r) if r.len() == ids.len() => {
                    for (&i, id) in part.iter().zip(r) {
                        nodes[i] = Some(id);
                    }
                }
                // Not every server can, and some have room for a limited number.
                Ok(_) => break,
                Err(e) if gone(e.status()) => return Err(e),
                Err(e) => {
                    debug!(device = %self.device, error = %e, "nodes not registered");
                    break;
                }
            }
        }
        Ok(nodes)
    }

    async fn poll(&mut self, c: &Connection, i: usize) -> Result<(), UaError> {
        let started = Instant::now();
        if self.groups[i].nodes.is_none() {
            let nodes = self.prepare(c, &self.groups[i].addresses).await?;
            self.groups[i].nodes = Some(nodes);
        }
        let nodes = self.groups[i].nodes.clone().unwrap_or_default();
        let ids: Vec<NodeId> = nodes.iter().flatten().cloned().collect();
        let mut values = self.read_nodes(c, &ids).await?.into_iter();

        let ts = Utc::now();
        let g = &mut self.groups[i];
        let mut batch = Vec::new();
        let mut failing = 0;
        let mut example = None;
        for (n, id) in nodes.iter().enumerate() {
            let a = &g.addresses[n];
            let result = match id.as_ref().and_then(|_| values.next()) {
                Some(v) => {
                    if let Some(w) = v.value.as_ref().and_then(Wire::of) {
                        if self.wires.get(&a.node) != Some(&w) {
                            self.wires.insert(a.node.clone(), w);
                        }
                    }
                    decode(&v, a.data_type)
                }
                None => Err((BadReason::ConfigError, "unusable address".to_string())),
            };
            let last = g.last[n].as_ref();
            let sample = match result {
                Ok((v, Quality::Good)) => Sample::good(v, ts),
                Ok((v, q)) => Sample::bad(Some(v), q, ts),
                Err((why, text)) => {
                    failing += 1;
                    example.get_or_insert_with(|| format!("{} ({}): {text}", g.names[n], a.node));
                    Sample::bad(last.and_then(|s| s.value.clone()), Quality::Bad(why), ts)
                }
            };
            if last.is_none_or(|s| s.value != sample.value || s.quality != sample.quality) {
                batch.push(TagUpdate {
                    device: self.device.clone(),
                    tag: g.names[n].clone(),
                    sample: sample.clone(),
                });
                g.last[n] = Some(sample);
            }
        }
        self.status.item_errors += failing as u64;
        let group = &self.cfg.groups[i].name;
        if failing != g.failing {
            match example {
                Some(e) => {
                    warn!(device = %self.device, group, failing, of = nodes.len(), example = %e, "tags without a value")
                }
                None => info!(device = %self.device, group, "all tags have a value again"),
            }
            g.failing = failing;
        }

        // Skip missed cycles instead of catching up.
        let interval = g
            .started
            .map(|t| started.duration_since(t).as_millis() as u64);
        g.started = Some(started);
        g.due += g.interval;
        if g.due < started {
            self.status.overruns += 1;
            g.due = started + g.interval;
        }
        self.status.cycles += 1;
        let us = started.elapsed().as_micros() as u64;
        let now = Some(Utc::now());
        if let Some(s) = self.status.scan_groups.get_mut(i) {
            s.actual_interval_ms = interval;
            s.last_completed = now;
            if failing == 0 {
                s.last_good = now;
            }
            s.duration_us = us;
        }
        match self
            .status
            .last_cycle_us
            .iter_mut()
            .find(|(n, _)| n == group)
        {
            Some(e) => e.1 = us,
            None => self.status.last_cycle_us.push((group.clone(), us)),
        }
        if !batch.is_empty() {
            let _ = self.updates.send(Arc::new(batch));
        }
        self.publish_status();
        Ok(())
    }

    async fn read_once(
        &mut self,
        c: &Connection,
        addresses: &[UaAddress],
    ) -> (Vec<Result<Value, DeviceError>>, Result<(), UaError>) {
        let mut out = Vec::with_capacity(addresses.len());
        let mut ids = Vec::new();
        for a in addresses {
            match node::resolve(&a.node, &c.namespaces) {
                Ok(id) => {
                    ids.push(id);
                    out.push(Err(DeviceError::NotConnected));
                }
                Err(e) => out.push(Err(DeviceError::Refused(e.to_string()))),
            }
        }
        match self.read_nodes(c, &ids).await {
            Ok(values) => {
                let slots = out.iter_mut().zip(addresses);
                let open = slots.filter(|(o, _)| matches!(o, Err(DeviceError::NotConnected)));
                for ((o, a), v) in open.zip(values) {
                    *o = match decode(&v, a.data_type) {
                        Ok((v, _)) => Ok(v),
                        Err((_, text)) => Err(DeviceError::Refused(text)),
                    };
                }
                (out, Ok(()))
            }
            Err(e) => (lost(addresses.len(), &e), Err(e)),
        }
    }

    /// How a node carries its value, for one that was not read yet.
    async fn wire(&self, c: &Connection, id: &NodeId) -> Result<Option<Wire>, UaError> {
        let ids = [id.clone()];
        let v = c.read_values(&ids).await?.pop().and_then(|v| v.value);
        if let Some(w) = v.as_ref().and_then(Wire::of) {
            return Ok(Some(w));
        }
        let t = c.read_attributes(&ids, AttributeId::DataType).await?.pop();
        Ok(match t.and_then(|v| v.value) {
            Some(Variant::NodeId(t)) => Wire::of_data_type(&t),
            _ => None,
        })
    }

    async fn write(
        &mut self,
        c: &Connection,
        items: &[(UaAddress, Value)],
    ) -> (Vec<Result<(), DeviceError>>, Result<(), UaError>) {
        let mut out: Vec<Result<(), DeviceError>> = Vec::with_capacity(items.len());
        let mut wire: Vec<(usize, WriteValue)> = Vec::new();
        for (i, (a, v)) in items.iter().enumerate() {
            let id = match node::resolve(&a.node, &c.namespaces) {
                Ok(id) => id,
                Err(e) => {
                    out.push(Err(DeviceError::Refused(e.to_string())));
                    continue;
                }
            };
            let known = match self.wires.get(&a.node) {
                Some(w) => Some(*w),
                None => match self.wire(c, &id).await {
                    Ok(w) => w,
                    Err(e) => return (lost(items.len(), &e), Err(e)),
                },
            };
            let Some(kind) = known else {
                let text = "the server does not say what type this is".to_string();
                out.push(Err(DeviceError::Refused(text)));
                continue;
            };
            let Some(value) = from_value(v, kind) else {
                let text = format!("{v} does not fit the type in the server ({kind:?})");
                out.push(Err(DeviceError::Value(text)));
                continue;
            };
            out.push(Ok(()));
            wire.push((
                i,
                WriteValue {
                    node_id: id,
                    attribute_id: AttributeId::Value as u32,
                    index_range: NumericRange::None,
                    // Only the value: an S7-1500 refuses a write with a status or a time.
                    value: DataValue {
                        value: Some(value),
                        ..DataValue::null()
                    },
                },
            ));
        }
        for part in wire.chunks(c.limits.write.max(1)) {
            let values: Vec<WriteValue> = part.iter().map(|(_, w)| w.clone()).collect();
            self.status.jobs += 1;
            match c.wait(c.session.write(&values)).await {
                Ok(codes) => {
                    for (n, (i, _)) in part.iter().enumerate() {
                        let code = codes
                            .get(n)
                            .copied()
                            .unwrap_or(StatusCode::BadUnknownResponse);
                        if code.is_bad() {
                            out[*i] = Err(DeviceError::Refused(explain(code)));
                        }
                    }
                }
                // Not known what arrived: the caller must not think that it did.
                Err(e) => return (lost(items.len(), &e), Err(e)),
            }
        }
        for ((a, v), r) in items.iter().zip(&out) {
            match r {
                Ok(()) => info!(device = %self.device, address = %a.node, value = %v, "write"),
                Err(e) => {
                    warn!(device = %self.device, address = %a.node, error = %e, "write failed")
                }
            }
        }
        let now = Instant::now();
        for g in &mut self.groups {
            if items
                .iter()
                .any(|(w, _)| g.addresses.iter().any(|a| a.node == w.node))
            {
                g.due = g.due.min(now);
            }
        }
        (out, Ok(()))
    }

    fn mark_all_bad(&mut self, reason: BadReason) {
        let ts = Utc::now();
        let q = Quality::Bad(reason);
        let mut batch = Vec::new();
        for g in &mut self.groups {
            for (name, last) in g.names.iter().zip(&mut g.last) {
                if last.as_ref().is_some_and(|s| s.quality == q) {
                    continue;
                }
                let s = Sample::bad(last.as_ref().and_then(|s| s.value.clone()), q, ts);
                batch.push(TagUpdate {
                    device: self.device.clone(),
                    tag: name.clone(),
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

/// Answer a command while there is no connection; `false`: stop the driver.
fn refuse(c: Option<Command>) -> bool {
    match c {
        None | Some(Command::Shutdown) => return false,
        Some(Command::Write(items, reply)) => {
            let _ = reply.send(vec![Err(DeviceError::NotConnected); items.len()]);
        }
        Some(Command::Read(addresses, reply)) => {
            let _ = reply.send(vec![Err(DeviceError::NotConnected); addresses.len()]);
        }
    }
    true
}

fn lost<T: Clone>(n: usize, e: &UaError) -> Vec<Result<T, DeviceError>> {
    vec![Err(DeviceError::Link(describe(e))); n]
}

fn describe(e: &UaError) -> String {
    if e.status() == StatusCode::BadTimeout {
        return "timed out: the server does not answer".into();
    }
    format!("connection closed: {e}")
}

fn too_large(code: StatusCode) -> bool {
    [
        StatusCode::BadResponseTooLarge,
        StatusCode::BadRequestTooLarge,
        StatusCode::BadTooManyOperations,
        StatusCode::BadEncodingLimitsExceeded,
    ]
    .contains(&code)
}

/// The connection or the session is no longer usable.
fn gone(code: StatusCode) -> bool {
    [
        StatusCode::BadTimeout,
        StatusCode::BadConnectionClosed,
        StatusCode::BadNotConnected,
        StatusCode::BadSecureChannelClosed,
        StatusCode::BadSecureChannelIdInvalid,
        StatusCode::BadSessionClosed,
        StatusCode::BadSessionIdInvalid,
    ]
    .contains(&code)
}

/// What an engineer or operator can do with, for the usual refusals.
fn explain(code: StatusCode) -> String {
    let text = match code {
        StatusCode::BadNodeIdUnknown | StatusCode::BadNodeIdInvalid => {
            "this address does not exist in the server"
        }
        StatusCode::BadNotWritable => "this value cannot be written in the server",
        StatusCode::BadNotReadable => "this value cannot be read in the server",
        StatusCode::BadUserAccessDenied => "this user has no rights to it in the server",
        StatusCode::BadTypeMismatch => "the server expects another data type",
        StatusCode::BadOutOfRange => "the server finds the value out of range",
        _ => return code.to_string(),
    };
    format!("{text} ({code})")
}

fn decode(v: &DataValue, ty: DataType) -> Result<(Value, Quality), (BadReason, String)> {
    let code = v.status.unwrap_or(StatusCode::Good);
    if code.is_bad() {
        let reason = match code {
            StatusCode::BadNotConnected
            | StatusCode::BadNoCommunication
            | StatusCode::BadCommunicationError => BadReason::CommFailure,
            StatusCode::BadOutOfService => BadReason::OutOfService,
            _ => BadReason::DeviceFailure,
        };
        return Err((reason, explain(code)));
    }
    let value = to_value(v.value.as_ref().unwrap_or(&Variant::Empty), ty);
    let value = value.map_err(|e| (BadReason::ConfigError, e))?;
    let quality = if code.is_good() {
        Quality::Good
    } else {
        Quality::Uncertain
    };
    Ok((value, quality))
}
