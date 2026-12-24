//! One task per web service or database. Per scan group it asks every request that a tag of
//! the group needs once, one after the other, and takes the values of the tags out of the
//! answers.
//!
//! * Only changed values (or qualities) are published.
//! * A request that fails makes its own tags bad; they keep their last value. The others go
//!   on.
//! * A request that runs on command is not asked here. Who runs it tells how it went
//!   ([`FetchDriver::ran`]), and that goes to its tags.
//! * When nothing answers, or the login is refused, all tags turn bad and the driver tries
//!   again, waiting longer each time. After a refused login it waits longer still, so that it
//!   does not lock the account.

use crate::arg::{fill, Lookup};
use crate::{convert, Client, Data, Fault, FetchError};
use chrono::{Local, Utc};
use serde_json::Value as Json;
use skipper_core::{BadReason, DataType, Quality, Sample, Value};
use skipper_driver::{DeviceError, Driver, DriverStatus, LinkState, ScanGroup, TagUpdate};
use skipper_model::fetch::{steps, FetchAddress, Last, Source, Step};
use skipper_model::procedure::{pieces, Piece};
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{broadcast, mpsc, oneshot, watch};
use tokio::time::Instant;
use tracing::{info, warn};

/// Other software is not a PLC: never ask more often than this.
const FASTEST: Duration = Duration::from_secs(1);
/// Without anything to read: look now and then whether the database is there.
const LOOK: Duration = Duration::from_secs(60);
const LOOK_TEXT: &str = "SELECT 1 AS ok";
/// After the start the values that go along may still have to come from a PLC.
const WARM_UP: Duration = Duration::from_secs(60);
const SOON: Duration = Duration::from_secs(3);

pub struct FetchConfig {
    /// Device name; used in updates and logs.
    pub name: String,
    /// With a readable password, or the reason why it cannot be used.
    pub source: Result<Source, String>,
    pub groups: Vec<ScanGroup<FetchAddress>>,
    /// Current values, for requests that need some.
    pub values: Lookup,
    /// First and longest wait after no connection.
    pub retry: (Duration, Duration),
    /// The same after a refused login.
    pub retry_login: (Duration, Duration),
}

impl FetchConfig {
    pub fn new(name: impl Into<String>, source: Result<Source, String>) -> FetchConfig {
        FetchConfig {
            name: name.into(),
            source,
            groups: Vec::new(),
            values: Arc::new(|_| None),
            retry: (Duration::from_secs(2), Duration::from_secs(60)),
            retry_login: (Duration::from_secs(60), Duration::from_secs(600)),
        }
    }
}

type Reply = oneshot::Sender<Vec<Result<Value, DeviceError>>>;

enum Command {
    Read(Vec<FetchAddress>, Reply),
    Ran(Ran),
    Shutdown,
}

/// How a request that runs on command went.
#[derive(Debug, Clone)]
pub struct Ran {
    pub request: String,
    pub object: Option<String>,
    pub result: Result<Data, FetchError>,
}

/// Handle to a running driver. Cheap to clone.
#[derive(Clone)]
pub struct FetchDriver {
    cmd: mpsc::Sender<Command>,
    updates: broadcast::Sender<Arc<Vec<TagUpdate>>>,
    status: watch::Receiver<DriverStatus>,
}

impl FetchDriver {
    /// Start the driver task.
    pub fn spawn(cfg: FetchConfig) -> FetchDriver {
        let (cmd, commands) = mpsc::channel(64);
        let (updates, _) = broadcast::channel(1024);
        let sql = matches!(cfg.source, Ok(Source::Sql(_)));
        let texts = |s: &Source| -> HashMap<String, Result<Vec<Piece>, String>> {
            let all = s.requests().iter().filter(|r| r.run.is_none());
            all.map(|r| (r.name.clone(), pieces(&r.text, sql)))
                .collect()
        };
        let mut texts = cfg.source.as_ref().map(texts).unwrap_or_default();
        let on_command: HashSet<String> = cfg.source.as_ref().map_or_else(
            |_| HashSet::new(),
            |s| {
                let all = s.requests().iter().filter(|r| r.run.is_some());
                all.map(|r| r.name.clone()).collect()
            },
        );
        let mut results = Vec::new();
        let mut groups = Vec::new();
        for mut g in cfg.groups {
            let (own, polled) = g
                .tags
                .into_iter()
                .partition::<Vec<_>, _>(|t| on_command.contains(&t.address.request));
            results.extend(own.into_iter().map(Tag::new));
            g.tags = polled;
            if !g.tags.is_empty() {
                groups.push(g);
            }
        }
        let now = Instant::now();
        let mut groups: Vec<Group> = groups.into_iter().map(|g| Group::new(g, now)).collect();
        if !on_command.is_empty() && groups.is_empty() {
            let look = vec![Piece::Text(LOOK_TEXT.into())];
            texts.insert(String::new(), Ok(look));
            groups.push(Group::look(now));
        }
        let intervals = groups.iter().map(|g| (g.name.as_str(), g.interval));
        let status = DriverStatus::new(LinkState::Connecting, intervals);
        let (status_tx, status_rx) = watch::channel(status.clone());
        let worker = Worker {
            device: Arc::from(cfg.name.as_str()),
            texts,
            values: cfg.values,
            results,
            runs: Vec::new(),
            begin: now,
            client: cfg.source.as_ref().map(Client::new).map_err(Clone::clone),
            groups,
            retry: cfg.retry,
            retry_login: cfg.retry_login,
            failures: 0,
            down: false,
            outcome: BTreeMap::new(),
            cmd: commands,
            waiting: VecDeque::new(),
            updates: updates.clone(),
            status_tx,
            status,
        };
        tokio::spawn(worker.run());
        FetchDriver {
            cmd,
            updates,
            status: status_rx,
        }
    }
}

impl FetchDriver {
    /// Tell the tags of a request that runs on command how it went.
    pub async fn ran(&self, ran: Ran) {
        let _ = self.cmd.send(Command::Ran(ran)).await;
    }
}

impl Driver for FetchDriver {
    type Address = FetchAddress;

    fn subscribe(&self) -> broadcast::Receiver<Arc<Vec<TagUpdate>>> {
        self.updates.subscribe()
    }

    fn status(&self) -> watch::Receiver<DriverStatus> {
        self.status.clone()
    }

    async fn read(&self, addresses: Vec<FetchAddress>) -> Vec<Result<Value, DeviceError>> {
        let n = addresses.len();
        let (tx, rx) = oneshot::channel();
        if self.cmd.send(Command::Read(addresses, tx)).await.is_ok() {
            if let Ok(r) = rx.await {
                return r;
            }
        }
        vec![Err(DeviceError::Stopped); n]
    }

    async fn write(&self, items: Vec<(FetchAddress, Value)>) -> Vec<Result<(), DeviceError>> {
        items.iter().map(|_| Err(read_only())).collect()
    }

    async fn write_tag(&self, _: &str, _: Value) -> Result<(), DeviceError> {
        Err(read_only())
    }

    async fn shutdown(&self) {
        let _ = self.cmd.send(Command::Shutdown).await;
    }
}

fn read_only() -> DeviceError {
    DeviceError::Refused("a tag of other software is read only".into())
}

struct Tag {
    name: Arc<str>,
    address: FetchAddress,
    path: Vec<Step>,
    last: Option<Sample>,
}

impl Tag {
    fn new(t: skipper_driver::TagDef<FetchAddress>) -> Tag {
        Tag {
            name: Arc::from(t.name.as_str()),
            // The model has checked it.
            path: steps(&t.address.path).unwrap_or_default(),
            address: t.address,
            last: None,
        }
    }
}

struct Group {
    name: String,
    interval: Duration,
    tags: Vec<Tag>,
    /// What its tags need, each once.
    requests: Vec<String>,
    due: Instant,
    started: Option<Instant>,
    /// Tags without a value although there was an answer, to log a change only.
    failing: usize,
}

impl Group {
    fn new(g: ScanGroup<FetchAddress>, now: Instant) -> Group {
        let mut requests: Vec<String> = Vec::new();
        for t in &g.tags {
            let key = t.address.key();
            if !requests.contains(&key) {
                requests.push(key);
            }
        }
        Group {
            name: g.name,
            interval: g.interval.max(FASTEST),
            tags: g.tags.into_iter().map(Tag::new).collect(),
            requests,
            due: now,
            started: None,
            failing: 0,
        }
    }

    fn look(now: Instant) -> Group {
        Group {
            name: "connection".into(),
            interval: LOOK,
            tags: Vec::new(),
            requests: vec![String::new()],
            due: now,
            started: None,
            failing: 0,
        }
    }
}

/// The driver must stop.
struct Stop;

struct Worker {
    device: Arc<str>,
    client: Result<Client, String>,
    /// Text per request, for those that are read with the scan.
    texts: HashMap<String, Result<Vec<Piece>, String>>,
    values: Lookup,
    /// Tags with the result of a request that runs on command.
    results: Vec<Tag>,
    /// Told while a request was running.
    runs: Vec<Ran>,
    begin: Instant,
    groups: Vec<Group>,
    retry: (Duration, Duration),
    retry_login: (Duration, Duration),
    /// How many times in a row nothing was possible.
    failures: u32,
    down: bool,
    /// Per request what went wrong the last time.
    outcome: BTreeMap<String, Option<String>>,
    cmd: mpsc::Receiver<Command>,
    /// Asked while a request was running.
    waiting: VecDeque<(Vec<FetchAddress>, Reply)>,
    updates: broadcast::Sender<Arc<Vec<TagUpdate>>>,
    status_tx: watch::Sender<DriverStatus>,
    status: DriverStatus,
}

impl Worker {
    async fn run(mut self) {
        while self.step().await.is_ok() {}
        self.all_bad(BadReason::OutOfService);
        self.results_gone();
        self.status.state = LinkState::Stopped;
        self.publish_status();
    }

    async fn step(&mut self) -> Result<(), Stop> {
        for r in std::mem::take(&mut self.runs) {
            self.ran(r);
        }
        if let Some((addresses, reply)) = self.waiting.pop_front() {
            let results = self.read(&addresses).await?;
            let _ = reply.send(results);
            return Ok(());
        }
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
        tokio::select! {
            biased;
            c = self.cmd.recv() => match c {
                Some(Command::Read(a, reply)) => {
                    self.waiting.push_back((a, reply));
                    Ok(())
                }
                Some(Command::Ran(r)) => {
                    self.ran(r);
                    Ok(())
                }
                Some(Command::Shutdown) | None => Err(Stop),
            },
            i = due => self.poll(i).await,
        }
    }

    /// Ask one request (`order@PL100100`), and stop at once when the driver must stop.
    async fn fetch(&mut self, key: &str) -> Result<Result<Data, FetchError>, Stop> {
        if let Err(e) = &self.client {
            return Ok(Err(FetchError::new(Fault::Settings, e)));
        }
        let wrong = |e: String| Ok(Err(FetchError::new(Fault::Answer, e)));
        let (request, object) = match key.split_once('@') {
            Some((r, o)) => (r, Some(o)),
            None => (key, None),
        };
        let text = match self.texts.get(request) {
            Some(Ok(t)) => match fill(t, object, &self.values) {
                Ok(t) => t,
                Err(e) => return wrong(e),
            },
            Some(Err(e)) => return wrong(e.clone()),
            None => return wrong(format!("there is no request `{request}` to read")),
        };
        let client = match &mut self.client {
            Ok(c) => c,
            Err(e) => return Ok(Err(FetchError::new(Fault::Settings, e))),
        };
        self.status.jobs += 1;
        let asking = client.ask(&text);
        tokio::pin!(asking);
        loop {
            tokio::select! {
                r = &mut asking => return Ok(r),
                c = self.cmd.recv() => match c {
                    Some(Command::Read(a, reply)) => self.waiting.push_back((a, reply)),
                    Some(Command::Ran(r)) => self.runs.push(r),
                    Some(Command::Shutdown) | None => return Err(Stop),
                },
            }
        }
    }

    async fn poll(&mut self, i: usize) -> Result<(), Stop> {
        let started = Instant::now();
        let mut answers: HashMap<String, Result<Data, FetchError>> = HashMap::new();
        for request in self.groups[i].requests.clone() {
            let r = self.fetch(&request).await?;
            if let Err(e) = &r {
                if e.fault.is_general() {
                    self.disconnected(e);
                    return Ok(());
                }
            }
            self.note(&request, r.as_ref().err());
            answers.insert(request, r);
        }
        if self.down || self.status.connects == 0 {
            info!(device = %self.device, "connected");
            self.status.connects += 1;
        }
        self.down = false;
        self.failures = 0;
        self.publish(i, &answers);
        self.timing(i, started, answers.values().all(Result::is_ok));
        self.state();
        Ok(())
    }

    /// Remember and log what became of a request, when that is news.
    fn note(&mut self, request: &str, error: Option<&FetchError>) {
        let new = error.map(|e| e.text.clone());
        let old = self.outcome.insert(request.to_string(), new.clone());
        if old.as_ref() == Some(&new) {
            return;
        }
        match new {
            Some(e) => warn!(device = %self.device, request, error = %e, "request failed"),
            None if old.is_some() => info!(device = %self.device, request, "request works again"),
            None => {}
        }
    }

    /// Connected as long as one of the requests works: otherwise the reason is shown.
    fn state(&mut self) {
        let failed = self
            .outcome
            .iter()
            .filter_map(|(r, e)| Some((r, e.as_ref()?)));
        let mut failed = failed.collect::<Vec<_>>().into_iter();
        self.status.state = match failed.next() {
            Some((request, e)) if failed.len() + 1 == self.outcome.len() => {
                let next = self.groups.iter().map(|g| g.due).min();
                let wait = next.map_or(Duration::ZERO, |d| d - Instant::now());
                LinkState::Disconnected {
                    error: format!("{request}: {e}"),
                    retry_in_ms: wait.as_millis() as u64,
                }
            }
            _ => LinkState::Connected { pdu_size: None },
        };
        self.publish_status();
    }

    fn publish(&mut self, i: usize, answers: &HashMap<String, Result<Data, FetchError>>) {
        let ts = Utc::now();
        let g = &mut self.groups[i];
        let mut batch = Vec::new();
        let (mut failing, mut bad, mut example) = (0, 0, None);
        for t in &mut g.tags {
            let ty = t.address.data_type;
            let result = match answers.get(&t.address.key()) {
                Some(Ok(d)) => d.find(&t.path).map_err(|e| (BadReason::DeviceFailure, e)),
                // The request itself is in the log already.
                _ => Err((BadReason::DeviceFailure, String::new())),
            }
            .and_then(|v| {
                // An empty value is no mistake in the configuration.
                let why = if v.is_null() {
                    BadReason::DeviceFailure
                } else {
                    BadReason::ConfigError
                };
                convert(&v, ty).map_err(|e| (why, e))
            });
            let sample = match result {
                Ok(v) => Sample::good(v, ts),
                Err((why, text)) => {
                    bad += 1;
                    if !text.is_empty() {
                        failing += 1;
                        example.get_or_insert_with(|| {
                            format!("{} ({}): {text}", t.name, t.address.text())
                        });
                    }
                    let last = t.last.as_ref().and_then(|s| s.value.clone());
                    Sample::bad(last, Quality::Bad(why), ts)
                }
            };
            let same = |s: &Sample| s.value == sample.value && s.quality == sample.quality;
            if !t.last.as_ref().is_some_and(same) {
                batch.push(TagUpdate {
                    device: self.device.clone(),
                    tag: t.name.clone(),
                    sample: sample.clone(),
                });
                t.last = Some(sample);
            }
        }
        self.status.item_errors += bad;
        if failing != g.failing {
            match example {
                Some(e) => {
                    warn!(device = %self.device, group = %g.name, failing, of = g.tags.len(), example = %e, "tags without a value")
                }
                None => {
                    info!(device = %self.device, group = %g.name, "every answer has its values again")
                }
            }
            g.failing = failing;
        }
        if !batch.is_empty() {
            let _ = self.updates.send(Arc::new(batch));
        }
    }

    fn timing(&mut self, i: usize, started: Instant, good: bool) {
        let g = &mut self.groups[i];
        let interval = g.started.map(|t| (started - t).as_millis() as u64);
        g.started = Some(started);
        // Skip missed cycles instead of catching up.
        g.due += g.interval;
        if !good && self.begin.elapsed() < WARM_UP {
            g.due = g.due.min(Instant::now() + SOON);
        }
        if g.due < Instant::now() {
            self.status.overruns += 1;
            g.due = Instant::now() + g.interval;
        }
        self.status.cycles += 1;
        let us = started.elapsed().as_micros() as u64;
        let now = Some(Utc::now());
        if let Some(s) = self.status.scan_groups.get_mut(i) {
            s.actual_interval_ms = interval;
            s.last_completed = now;
            if good {
                s.last_good = now;
            }
            s.duration_us = us;
        }
        let last = &mut self.status.last_cycle_us;
        match last.iter_mut().find(|(n, _)| *n == g.name) {
            Some(e) => e.1 = us,
            None => last.push((g.name.clone(), us)),
        }
    }

    /// Nothing is possible now: all tags bad, and wait.
    fn disconnected(&mut self, e: &FetchError) {
        let (first, most) = match e.fault {
            Fault::Login => self.retry_login,
            _ => self.retry,
        };
        let wait = first.saturating_mul(1 << self.failures.min(16)).min(most);
        self.failures += 1;
        if !self.down {
            warn!(device = %self.device, error = %e, "not connected");
        }
        self.down = true;
        self.outcome.clear();
        self.all_bad(BadReason::NotConnected);
        let due = Instant::now() + wait;
        for g in &mut self.groups {
            g.due = due;
        }
        self.status.state = LinkState::Disconnected {
            error: e.text.clone(),
            retry_in_ms: wait.as_millis() as u64,
        };
        self.publish_status();
    }

    async fn read(
        &mut self,
        addresses: &[FetchAddress],
    ) -> Result<Vec<Result<Value, DeviceError>>, Stop> {
        let mut answers: HashMap<String, Result<Data, DeviceError>> = HashMap::new();
        let mut out = Vec::with_capacity(addresses.len());
        for a in addresses {
            if self.down {
                out.push(Err(DeviceError::NotConnected));
                continue;
            }
            let key = a.key();
            if !answers.contains_key(&key) {
                let r = self.fetch(&key).await?;
                let r = r.map_err(|e| match e.fault {
                    Fault::Answer => DeviceError::Refused(e.text),
                    _ => DeviceError::Link(e.text),
                });
                answers.insert(key.clone(), r);
            }
            out.push(match &answers[&key] {
                Ok(d) => steps(&a.path)
                    .and_then(|p| d.value(&p, a.data_type))
                    .map_err(DeviceError::Value),
                Err(e) => Err(e.clone()),
            });
        }
        Ok(out)
    }

    /// A request that runs on command was run.
    fn ran(&mut self, r: Ran) {
        let ts = Utc::now();
        let mut batch = Vec::new();
        for t in &mut self.results {
            let a = &t.address;
            if a.request != r.request || (a.object.is_some() && a.object != r.object) {
                continue;
            }
            let value = match (t.path.as_slice(), &r.result) {
                ([Step::Last(l)], result) => last(*l, result.as_ref().err(), a.data_type),
                (path, Ok(d)) => d.value(path, a.data_type),
                (_, Err(e)) => Err(e.text.clone()),
            };
            let sample = match value {
                Ok(v) => Sample::good(v, ts),
                Err(e) => {
                    if r.result.is_ok() {
                        warn!(device = %self.device, tag = %t.name, error = %e, "no value in the result");
                    }
                    let last = t.last.as_ref().and_then(|s| s.value.clone());
                    Sample::bad(last, Quality::Bad(BadReason::DeviceFailure), ts)
                }
            };
            batch.push(TagUpdate {
                device: self.device.clone(),
                tag: t.name.clone(),
                sample: sample.clone(),
            });
            t.last = Some(sample);
        }
        if !batch.is_empty() {
            let _ = self.updates.send(Arc::new(batch));
        }
    }

    fn results_gone(&mut self) {
        let ts = Utc::now();
        let q = Quality::Bad(BadReason::OutOfService);
        let batch = self.results.iter().filter_map(|t| {
            Some(TagUpdate {
                device: self.device.clone(),
                tag: t.name.clone(),
                sample: Sample::bad(t.last.as_ref()?.value.clone(), q, ts),
            })
        });
        let batch: Vec<TagUpdate> = batch.collect();
        if !batch.is_empty() {
            let _ = self.updates.send(Arc::new(batch));
        }
    }

    fn all_bad(&mut self, reason: BadReason) {
        let ts = Utc::now();
        let q = Quality::Bad(reason);
        let mut batch = Vec::new();
        for t in self.groups.iter_mut().flat_map(|g| &mut g.tags) {
            if t.last.as_ref().is_some_and(|s| s.quality == q) {
                continue;
            }
            let s = Sample::bad(t.last.as_ref().and_then(|s| s.value.clone()), q, ts);
            batch.push(TagUpdate {
                device: self.device.clone(),
                tag: t.name.clone(),
                sample: s.clone(),
            });
            t.last = Some(s);
        }
        if !batch.is_empty() {
            let _ = self.updates.send(Arc::new(batch));
        }
    }

    fn publish_status(&self) {
        let _ = self.status_tx.send(self.status.clone());
    }
}

fn last(what: Last, error: Option<&FetchError>, ty: DataType) -> Result<Value, String> {
    let v = match what {
        Last::Ok => Json::Bool(error.is_none()),
        Last::Error => {
            let text = error.map_or("", |e| &e.text);
            let most = match ty {
                DataType::String(n) => n as usize,
                _ => usize::MAX,
            };
            // Better a part of it than nothing.
            text.chars().take(most).collect::<String>().into()
        }
        Last::Time => Local::now()
            .naive_local()
            .format("%Y-%m-%dT%H:%M:%S%.3f")
            .to_string()
            .into(),
    };
    convert(&v, ty)
}
