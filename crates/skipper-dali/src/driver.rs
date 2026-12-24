//! The driver: one task per router that polls scan groups and gives commands.
//!
//! It behaves as the other drivers do (commands first, only changes are published, bad
//! quality and back-off when the connection breaks), with what lighting asks for on top:
//!
//! * A router knows the level and the state of single lamps, not of a group. The driver asks
//!   which lamps are in a group and combines theirs. A lamp in several groups is asked once
//!   per cycle.
//! * With many lamps a cycle takes long, so commands go in between two questions, and what a
//!   command touches is read again at once and after the fade.
//! * A router can tell what a wall panel switched. The driver then reads those lamps again
//!   without waiting for the next cycle.

use crate::address::{DaliAddress, Lamp, Point, Target};
use crate::link::{Link, LinkConfig, LinkError, Refusal};
use crate::message::{command, Topic};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use skipper_core::{BadReason, DataType, Quality, Sample, Value};
use skipper_driver::{DeviceError, Driver, DriverStatus, LinkState, TagUpdate};
use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{broadcast, mpsc, oneshot, watch};
use tokio::time::Instant;
use tracing::{debug, info, warn};

pub type TagDef = skipper_driver::TagDef<DaliAddress>;
pub type ScanGroup = skipper_driver::ScanGroup<DaliAddress>;

/// How long to trust the list of lamps in a group.
const MEMBERS_FOR: Duration = Duration::from_secs(600);

/// Unanswered questions in a row after which the connection is made again.
const MAX_SILENT: u32 = 3;

/// During a long cycle, publish what is known this often.
const PUBLISH_EVERY: Duration = Duration::from_millis(250);

/// After a longer fade the normal cycle shows the result.
const LONGEST_FADE: Duration = Duration::from_secs(60);

/// Status bits of a device.
mod state {
    pub const LAMP: u32 = 0x2;
    pub const MISSING: u32 = 0x4;
    const FAULTY: u32 = 0x8;
    pub const BATTERY: u32 = 0x4_0000;
    const TOO_HOT: u32 = 0x200_0000;
    const OVERLOAD: u32 = 0x400_0000;
    const COMMUNICATION: u32 = 0x800_0000;
    const SEVERE: u32 = 0x1000_0000;
    pub const ANY: u32 =
        LAMP | MISSING | FAULTY | BATTERY | TOO_HOT | OVERLOAD | COMMUNICATION | SEVERE;
}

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
        items: Vec<(DaliAddress, Value)>,
        reply: Reply<()>,
    },
    Read {
        addresses: Vec<DaliAddress>,
        reply: Reply<Value>,
    },
    Shutdown,
}

/// Handle to a running driver. Cheap to clone.
#[derive(Clone)]
pub struct DaliDriver {
    cmd: mpsc::Sender<Command>,
    updates: broadcast::Sender<Arc<Vec<TagUpdate>>>,
    status: watch::Receiver<DriverStatus>,
    tags: Arc<HashMap<String, DaliAddress>>,
}

impl DaliDriver {
    /// Start the driver task. It connects in the background.
    pub fn spawn(cfg: DriverConfig) -> DaliDriver {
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
        DaliDriver {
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

impl Driver for DaliDriver {
    type Address = DaliAddress;

    fn subscribe(&self) -> broadcast::Receiver<Arc<Vec<TagUpdate>>> {
        self.updates.subscribe()
    }

    fn status(&self) -> watch::Receiver<DriverStatus> {
        self.status.clone()
    }

    async fn read(&self, addresses: Vec<DaliAddress>) -> Vec<Result<Value, DeviceError>> {
        self.ask(addresses.len(), |reply| Command::Read { addresses, reply })
            .await
    }

    async fn write(&self, items: Vec<(DaliAddress, Value)>) -> Vec<Result<(), DeviceError>> {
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

/// What to send for a value: the command and its parameters.
fn encode(a: &DaliAddress, v: &Value) -> Result<(Topic, String), DeviceError> {
    let number = |min: f64, max: f64| {
        let n = v.as_f64().map(f64::round);
        n.filter(|n| (min..=max).contains(n)).ok_or_else(|| {
            DeviceError::Value(format!("`{}` takes a value from {min} to {max}", a.text()))
        })
    };
    let level = |n: f64| {
        let command = match a.target {
            Target::Group(_) => command::GROUP_LEVEL,
            Target::Lamp(_) => command::LAMP_LEVEL,
        };
        (Topic::of(command, a.target), format!(",L:{n}"))
    };
    match (a.point, v) {
        (Point::Level, _) => Ok(level(number(0.0, 100.0)?)),
        (Point::On, Value::Bool(on)) => Ok(level(if *on { 100.0 } else { 0.0 })),
        (Point::Scene(block), _) => {
            let topic = Topic {
                block: Some(block),
                ..Topic::of(command::RECALL_SCENE, a.target)
            };
            Ok((topic, format!(",S:{}", number(1.0, 16.0)?)))
        }
        (p, _) if p.is_writable() => Err(DeviceError::Value(format!("{v} is not on or off"))),
        _ => Err(DeviceError::Refused(format!(
            "`{}` can only be read",
            a.text()
        ))),
    }
}

/// What went wrong with a question or a tag.
#[derive(Debug, Clone, PartialEq)]
enum Failure {
    Silent,
    Refused(Refusal),
    Value(String),
}

impl From<Failure> for DeviceError {
    fn from(f: Failure) -> Self {
        match f {
            Failure::Silent => DeviceError::Link("the router does not answer".into()),
            Failure::Refused(e) => DeviceError::Refused(e.to_string()),
            Failure::Value(e) => DeviceError::Value(e),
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

struct GroupState {
    name: String,
    interval: Duration,
    names: Vec<Arc<str>>,
    addresses: Vec<DaliAddress>,
    last: Vec<Option<Sample>>,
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
    members: HashMap<u16, (Instant, Arc<[Lamp]>)>,
    /// Panels and sensors in a group: they have no level.
    no_level: HashSet<Lamp>,
    /// What changed and when to read it again.
    again: Vec<(Instant, Target)>,
    /// Questions in a row without an answer.
    silent: u32,
}

/// Why the session does not go on.
enum End {
    Reconnect(LinkError),
    Stop,
}

type Answers = HashMap<Topic, Result<String, Failure>>;
type Commands = mpsc::Receiver<Command>;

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
                interval: g.interval.max(Duration::from_millis(100)),
                names: g.tags.iter().map(|t| Arc::from(t.name.as_str())).collect(),
                addresses: g.tags.iter().map(|t| t.address.clone()).collect(),
                last: vec![None; g.tags.len()],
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
            members: HashMap::new(),
            no_level: HashSet::new(),
            again: Vec::new(),
            silent: 0,
        }
    }

    fn state(&mut self, state: LinkState) {
        self.status.state = state;
        self.publish_status();
    }

    fn publish_status(&self) {
        let _ = self.status_tx.send(self.status.clone());
    }

    async fn run(mut self, mut cmd: Commands) {
        let mut backoff = self.cfg.reconnect_min;
        let mut ever = false;
        loop {
            self.state(LinkState::Connecting);
            let connected = self.status.connects;
            let end = match Link::connect(&self.cfg.link).await {
                Ok(mut link) => self.session(&mut link, &mut cmd).await,
                Err(e) => End::Reconnect(e),
            };
            let End::Reconnect(error) = end else {
                return self.stop();
            };
            if self.status.connects > connected {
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
    async fn session(&mut self, link: &mut Link, cmd: &mut Commands) -> End {
        self.silent = 0;
        self.members.clear();
        self.no_level.clear();
        self.again.clear();
        // Something may accept the connection and not be a router.
        match link.ask(&Topic::new(command::PROTOCOL)).await {
            Err(LinkError::Refused(_)) | Ok(_) => {}
            Err(e) => return End::Reconnect(e),
        }
        self.status.connects += 1;
        info!(device = %self.device, "connected");
        self.state(LinkState::Connected { pdu_size: None });
        let now = Instant::now();
        for g in &mut self.groups {
            g.due = now;
        }
        loop {
            let next = (0..self.groups.len()).min_by_key(|&i| self.groups[i].due);
            let due = next.map(|i| self.groups[i].due);
            let again = self.again.iter().map(|(t, _)| *t).min();
            let wait = async {
                match due.into_iter().chain(again).min() {
                    Some(t) => tokio::time::sleep_until(t).await,
                    None => std::future::pending().await,
                }
            };
            let r = tokio::select! {
                biased;
                c = cmd.recv() => self.command(link, c).await,
                () = wait => match next {
                    Some(gi) if again.is_none_or(|a| self.groups[gi].due < a) => {
                        self.poll_group(link, cmd, gi).await
                    }
                    _ => self.read_again(link, cmd).await,
                },
                r = link.listen() => r.map_err(End::Reconnect),
            };
            if let Err(end) = r {
                return end;
            }
            self.hear(link);
        }
    }

    /// Boxed, because reading for a command can happen in the middle of a cycle.
    fn command<'a>(
        &'a mut self,
        link: &'a mut Link,
        c: Option<Command>,
    ) -> Pin<Box<dyn Future<Output = Result<(), End>> + Send + 'a>> {
        Box::pin(async move {
            match c {
                None | Some(Command::Shutdown) => Err(End::Stop),
                Some(Command::Write { items, reply }) => {
                    let mut out = Vec::with_capacity(items.len());
                    let mut end = Ok(());
                    for (a, v) in &items {
                        out.push(match &end {
                            Err(End::Reconnect(e)) => Err(DeviceError::Link(e.to_string())),
                            Err(End::Stop) => Err(DeviceError::Stopped),
                            Ok(()) => self.write_one(link, a, v).await.unwrap_or_else(|e| {
                                let text = e.to_string();
                                end = Err(End::Reconnect(e));
                                Err(DeviceError::Link(text))
                            }),
                        });
                        match out.last() {
                            Some(Err(e)) => {
                                warn!(device = %self.device, address = %a, error = %e, "write failed");
                            }
                            _ => info!(device = %self.device, address = %a, value = %v, "write"),
                        }
                    }
                    let _ = reply.send(out);
                    end
                }
                Some(Command::Read { addresses, reply }) => {
                    let mut out = Vec::with_capacity(addresses.len());
                    let mut known = Answers::new();
                    for a in &addresses {
                        match self.value(link, None, &mut known, a).await {
                            Ok(r) => out.push(r.map_err(Into::into)),
                            Err(end) => {
                                let e = match &end {
                                    End::Reconnect(e) => DeviceError::Link(e.to_string()),
                                    End::Stop => DeviceError::Stopped,
                                };
                                out.resize(addresses.len(), Err(e));
                                let _ = reply.send(out);
                                return Err(end);
                            }
                        }
                    }
                    let _ = reply.send(out);
                    Ok(())
                }
            }
        })
    }

    /// `Err` when the connection is of no use any more.
    async fn write_one(
        &mut self,
        link: &mut Link,
        a: &DaliAddress,
        v: &Value,
    ) -> Result<Result<(), DeviceError>, LinkError> {
        let (topic, mut parameters) = match encode(a, v) {
            Ok(x) => x,
            Err(e) => return Ok(Err(e)),
        };
        let fade = self.cfg.link.fade;
        parameters += &format!(",F:{}", (fade.as_millis() / 10).min(65535));
        self.status.jobs += 1;
        let r = link.command(&topic, &parameters).await;
        // Also when it failed: only reading back tells what the lamps do.
        self.changed(a.target, fade);
        Ok(match r {
            Ok(()) => Ok(()),
            Err(LinkError::Refused(e)) => Err(DeviceError::Refused(e.to_string())),
            Err(e) if e.is_fatal() => return Err(e),
            Err(_) => Err(DeviceError::Link("the router did not confirm it".into())),
        })
    }

    /// Read a target again now and once the lamps are done.
    fn changed(&mut self, target: Target, fade: Duration) {
        let now = Instant::now();
        self.again.retain(|(_, t)| *t != target);
        self.again.push((now + Duration::from_millis(50), target));
        let after = fade.min(LONGEST_FADE) + Duration::from_millis(300);
        self.again.push((now + after, target));
    }

    /// Take in what the router told by itself.
    fn hear(&mut self, link: &mut Link) {
        for m in std::mem::take(&mut link.heard) {
            if let Some(t) = m.topic.target {
                let fade = m.fade.map_or(700, |f| u64::from(f) * 10);
                self.changed(t, Duration::from_millis(fade));
            }
        }
    }

    /// Ask something, unless it is already known in this round. Commands go first.
    async fn ask(
        &mut self,
        link: &mut Link,
        cmd: Option<&mut Commands>,
        known: &mut Answers,
        topic: Topic,
    ) -> Result<Result<String, Failure>, End> {
        if let Some(r) = known.get(&topic) {
            return Ok(r.clone());
        }
        if let Some(cmd) = cmd {
            while let Ok(c) = cmd.try_recv() {
                self.command(link, Some(c)).await?;
            }
        }
        self.status.jobs += 1;
        let r = match link.ask(&topic).await {
            Ok(data) => Ok(data),
            Err(LinkError::Refused(e)) => Err(Failure::Refused(e)),
            Err(e @ LinkError::Timeout(_)) => {
                self.silent += 1;
                if self.silent >= MAX_SILENT {
                    return Err(End::Reconnect(e));
                }
                warn!(device = %self.device, question = %topic.text(""), "no answer");
                Err(Failure::Silent)
            }
            Err(e) => return Err(End::Reconnect(e)),
        };
        if r != Err(Failure::Silent) {
            self.silent = 0;
        }
        self.hear(link);
        known.insert(topic, r.clone());
        Ok(r)
    }

    /// The devices of a target.
    async fn devices(
        &mut self,
        link: &mut Link,
        cmd: Option<&mut Commands>,
        known: &mut Answers,
        target: Target,
    ) -> Result<Result<Arc<[Lamp]>, Failure>, End> {
        let g = match target {
            Target::Lamp(l) => return Ok(Ok(Arc::from([l]))),
            Target::Group(g) => g,
        };
        if let Some((at, m)) = self.members.get(&g) {
            if at.elapsed() < MEMBERS_FOR {
                return Ok(Ok(m.clone()));
            }
        }
        let topic = Topic::of(command::MEMBERS, target);
        let text = match self.ask(link, cmd, known, topic).await? {
            Ok(t) => t,
            Err(f) => return Ok(Err(f)),
        };
        let mut lamps: Vec<Lamp> = text
            .split([',', '@'])
            .filter_map(|l| Lamp::parse(l.trim()))
            .collect();
        lamps.sort_unstable();
        lamps.dedup();
        if lamps.is_empty() {
            return Ok(Err(Failure::Value(format!("group {g} is empty"))));
        }
        let lamps: Arc<[Lamp]> = lamps.into();
        // A panel can have been replaced by a lamp.
        self.no_level.retain(|l| !lamps.contains(l));
        self.members.insert(g, (Instant::now(), lamps.clone()));
        Ok(Ok(lamps))
    }

    async fn value(
        &mut self,
        link: &mut Link,
        mut cmd: Option<&mut Commands>,
        known: &mut Answers,
        a: &DaliAddress,
    ) -> Result<Result<Value, Failure>, End> {
        let group = matches!(a.target, Target::Group(_));
        let single = match a.point {
            Point::Scene(block) => Some(Topic {
                block: Some(block),
                ..Topic::of(command::LAST_SCENE, a.target)
            }),
            Point::Power if group => Some(Topic::of(command::GROUP_POWER, a.target)),
            Point::Power => Some(Topic::of(command::LAMP_POWER, a.target)),
            _ => None,
        };
        if let Some(topic) = single {
            let r = self.ask(link, cmd, known, topic).await?;
            return Ok(r.and_then(|t| number(&t)).and_then(|n| {
                // Above 16 it says what else happened last: off, a level.
                let other = matches!(a.point, Point::Scene(_)) && n > 16.0;
                a.number(if other { 0.0 } else { n })
                    .map_err(Failure::Value)
            }));
        }

        let devices = self.devices(link, cmd.as_deref_mut(), known, a.target);
        let devices = match devices.await? {
            Ok(d) => d,
            Err(f) => return Ok(Err(f)),
        };
        if matches!(a.point, Point::Level | Point::On) {
            let mut levels = Vec::with_capacity(devices.len());
            for &l in devices.iter() {
                if group && self.no_level.contains(&l) {
                    continue;
                }
                let topic = Topic::of(command::LEVEL, Target::Lamp(l));
                match self.ask(link, cmd.as_deref_mut(), known, topic).await? {
                    Ok(t) => match level(&t) {
                        Ok(n) => levels.push(n),
                        Err(f) => return Ok(Err(f)),
                    },
                    Err(Failure::Refused(Refusal::NO_PROPERTY)) if group => {
                        self.no_level.insert(l);
                    }
                    // `missing` tells about this one.
                    Err(Failure::Refused(Refusal::NO_DEVICE)) if group => {}
                    Err(f) => return Ok(Err(f)),
                }
            }
            if levels.is_empty() {
                let text = format!("{} has no lamps with a level", a.target);
                return Ok(Err(Failure::Value(text)));
            }
            let n = if a.point == Point::On {
                f64::from(u8::from(levels.iter().any(|l| *l > 0.0)))
            } else {
                levels.iter().sum::<f64>() / levels.len() as f64
            };
            return Ok(a.number(n).map_err(Failure::Value));
        }

        let mut states = Vec::with_capacity(devices.len());
        for &l in devices.iter() {
            let topic = Topic::of(command::STATE, Target::Lamp(l));
            match self.ask(link, cmd.as_deref_mut(), known, topic).await? {
                Ok(t) => match t.trim().parse::<u32>() {
                    Ok(s) => states.push((l, s)),
                    Err(_) => return Ok(Err(Failure::Value(format!("`{t}` is not a state")))),
                },
                Err(Failure::Refused(Refusal::NO_DEVICE)) if group => {
                    states.push((l, state::MISSING));
                }
                Err(Failure::Refused(Refusal::NO_PROPERTY)) if group => {}
                Err(f) => return Ok(Err(f)),
            }
        }
        let with = |bits: u32| states.iter().filter(move |(_, s)| s & bits != 0);
        let n = match a.point {
            Point::LampFault => with(state::LAMP).count() as f64,
            Point::Missing => with(state::MISSING).count() as f64,
            Point::BatteryFault => with(state::BATTERY).count() as f64,
            Point::State => f64::from(states.first().map_or(0, |(_, s)| *s)),
            Point::FaultList => {
                let max = match a.data_type {
                    DataType::String(n) => n.into(),
                    _ => 80,
                };
                let list: Vec<Lamp> = with(state::ANY).map(|(l, _)| *l).collect();
                return Ok(Ok(Value::String(fault_list(&list, max))));
            }
            _ => with(state::ANY).count() as f64,
        };
        Ok(a.number(n).map_err(Failure::Value))
    }

    async fn poll_group(
        &mut self,
        link: &mut Link,
        cmd: &mut Commands,
        gi: usize,
    ) -> Result<(), End> {
        let started = Instant::now();
        let g = &mut self.groups[gi];
        let actual_interval_ms = g
            .last_started
            .map(|t| started.duration_since(t).as_millis() as u64);
        g.last_started = Some(started);
        let tags: Vec<usize> = (0..g.addresses.len()).collect();
        let all_good = self.read_tags(link, cmd, gi, &tags).await?;

        let g = &mut self.groups[gi];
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
        Ok(())
    }

    /// Read what recent commands touched.
    async fn read_again(&mut self, link: &mut Link, cmd: &mut Commands) -> Result<(), End> {
        let now = Instant::now();
        let mut targets = Vec::new();
        self.again.retain(|(at, t)| {
            if *at <= now {
                targets.push(*t);
            }
            *at > now
        });
        for gi in 0..self.groups.len() {
            let tags: Vec<usize> = (0..self.groups[gi].addresses.len())
                .filter(|&i| {
                    let a = &self.groups[gi].addresses[i];
                    (a.point.is_writable() || a.point == Point::Power)
                        && targets.iter().any(|t| self.touches(*t, a.target))
                })
                .collect();
            if !tags.is_empty() {
                self.read_tags(link, cmd, gi, &tags).await?;
            }
        }
        Ok(())
    }

    /// Whether two targets have a lamp in common, as far as is known.
    fn touches(&self, a: Target, b: Target) -> bool {
        let has = |t: Target, l: &Lamp| match t {
            Target::Lamp(x) => x == *l,
            Target::Group(g) => self.members.get(&g).is_some_and(|(_, m)| m.contains(l)),
        };
        a == b
            || match (a, b) {
                (Target::Lamp(l), t) | (t, Target::Lamp(l)) => has(t, &l),
                (Target::Group(g), t) => self
                    .members
                    .get(&g)
                    .is_some_and(|(_, m)| m.iter().any(|l| has(t, l))),
            }
    }

    /// Read tags of a scan group and publish them. Returns whether all are good.
    async fn read_tags(
        &mut self,
        link: &mut Link,
        cmd: &mut Commands,
        gi: usize,
        tags: &[usize],
    ) -> Result<bool, End> {
        let mut known = Answers::new();
        let mut results = Vec::new();
        let mut published = Instant::now();
        let mut all_good = !tags.is_empty();
        for &i in tags {
            let a = self.groups[gi].addresses[i].clone();
            let r = self.value(link, Some(&mut *cmd), &mut known, &a).await?;
            all_good &= r.is_ok();
            results.push((i, r));
            if published.elapsed() >= PUBLISH_EVERY {
                self.publish(gi, std::mem::take(&mut results));
                published = Instant::now();
            }
        }
        self.publish(gi, results);
        Ok(all_good)
    }

    /// Send out what changed.
    fn publish(&mut self, gi: usize, results: Vec<(usize, Result<Value, Failure>)>) {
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

    fn mark_all_bad(&mut self, reason: BadReason) {
        let ts = Utc::now();
        let q = Quality::Bad(reason);
        for g in &mut self.groups {
            let mut batch = Vec::new();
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
            if !batch.is_empty() {
                let _ = self.updates.send(Arc::new(batch));
            }
        }
    }
}

fn number(text: &str) -> Result<f64, Failure> {
    let n = text.trim().parse::<f64>().ok().filter(|n| n.is_finite());
    n.ok_or_else(|| Failure::Value(format!("`{text}` is not a number")))
}

fn level(text: &str) -> Result<f64, Failure> {
    // The top bit means: a level is set, but the lamp is off.
    match number(text)? {
        n if n >= 2_147_483_648.0 => Ok(0.0),
        n if (0.0..=100.0).contains(&n) => Ok(n),
        _ => Err(Failure::Value(format!("`{text}` is not a level"))),
    }
}

/// The devices separated by spaces, as many as fit, and how many more there are.
fn fault_list(lamps: &[Lamp], max: usize) -> String {
    let all: Vec<String> = lamps.iter().map(Lamp::to_string).collect();
    let whole = all.join(" ");
    if whole.len() <= max {
        return whole;
    }
    (0..all.len())
        .rev()
        .map(|n| format!("{} +{}", all[..n].join(" "), all.len() - n))
        .map(|s| s.trim().to_string())
        .find(|s| s.len() <= max)
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands_as_in_the_manual() {
        let text = |a: &str, v: Value| {
            let a = DaliAddress::new(a, None).map_err(DeviceError::Value)?;
            encode(&a, &v).map(|(t, p)| t.text(&p))
        };
        let ok = |s: &str| Ok(s.to_string());
        assert_eq!(
            text("dali:G17.level", Value::Real(59.6)),
            ok(">V:1,C:13,G:17,L:60#")
        );
        assert_eq!(
            text("dali:1.2.3.4.on", Value::Bool(true)),
            ok(">V:1,C:14,L:100,@1.2.3.4#")
        );
        assert_eq!(
            text("dali:G17.B2.scene", Value::Int(5)),
            ok(">V:1,C:11,G:17,B:2,S:5#")
        );
        for (a, v) in [
            ("dali:G17.level", Value::Real(101.0)),
            ("dali:G17.level", Value::Real(f32::NAN)),
            ("dali:G17.scene", Value::Int(0)),
            ("dali:G17.scene", Value::Int(17)),
            ("dali:G17.fault", Value::Bool(false)),
            ("dali:G17.power", Value::Real(5.0)),
        ] {
            assert!(text(a, v).is_err(), "{a}");
        }
    }

    #[test]
    fn levels() {
        assert_eq!(level("25"), Ok(25.0));
        assert_eq!(level("2147483649"), Ok(0.0));
        assert!(level("101").is_err() && level("").is_err());
    }

    #[test]
    fn a_long_list_says_how_many_more() {
        let l: Vec<Lamp> = (1..=5)
            .filter_map(|n| Lamp::parse(&format!("1.1.1.{n}")))
            .collect();
        assert_eq!(fault_list(&l[..2], 80), "1.1.1.1 1.1.1.2");
        assert_eq!(fault_list(&l, 20), "1.1.1.1 1.1.1.2 +3");
        assert_eq!(fault_list(&l, 4), "+5");
        assert_eq!(fault_list(&[], 80), "");
    }
}
