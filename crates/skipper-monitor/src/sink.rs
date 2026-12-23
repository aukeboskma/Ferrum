//! Background writer to the `skipper_monitor` database.
//!
//! Callers never wait for the database: [`Sink`] methods put a record in a channel and
//! return. Events and samples go to a spool on disk while the database is away and are
//! written afterwards in order, so the events *about* an outage (a switch-over because the
//! configuration database stopped answering) are not lost with it. Health reports are only
//! the latest state: an old one is replaced, not queued.

use crate::{ComponentReport, Event, NodeReport, SampleRow};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use skipper_spool::{Spool, SpoolConfig};
use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::time::Duration;
use tokio::sync::{mpsc, watch};
use tokio::time::Instant;
use tokio_postgres::Client;
use tracing::{info, warn};

/// Records kept in memory when there is no spool directory.
const MEMORY_LIMIT: usize = 20_000;
const BATCH: usize = 500;

#[derive(Debug, Clone)]
pub struct SinkConfig {
    pub conn: String,
    /// Directory for the spool on disk; `None` keeps at most 20 000 records in memory.
    pub spool_dir: Option<PathBuf>,
    pub spool_max_bytes: u64,
    /// Delete this VM's old rows now and then. Set by the agent, one per VM.
    pub purge: Option<Purge>,
}

#[derive(Debug, Clone)]
pub struct Purge {
    pub node: String,
    pub raw_days: u32,
    pub minute_days: u32,
    pub event_days: u32,
}

impl SinkConfig {
    pub fn new(conn: impl Into<String>) -> SinkConfig {
        SinkConfig {
            conn: conn.into(),
            spool_dir: None,
            spool_max_bytes: 200 * 1024 * 1024,
            purge: None,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct SinkStatus {
    pub connected: bool,
    pub events: u64,
    pub samples: u64,
    /// Records waiting in memory or on disk.
    pub waiting: u64,
    pub spool_bytes: u64,
    /// Records lost: channel full, memory full or spool full.
    pub dropped: u64,
    pub down_since: Option<DateTime<Utc>>,
    pub last_error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "snake_case")]
enum Queued {
    Event(Event),
    Sample(SampleRow),
}

enum Msg {
    Queue(Queued),
    Node(NodeReport),
    Component(ComponentReport),
}

#[derive(Clone)]
pub struct Sink {
    tx: mpsc::Sender<Msg>,
    status: watch::Receiver<SinkStatus>,
    dropped: std::sync::Arc<std::sync::atomic::AtomicU64>,
}

impl Sink {
    pub fn start(cfg: SinkConfig) -> Sink {
        let (tx, rx) = mpsc::channel(10_000);
        let (status_tx, status) = watch::channel(SinkStatus::default());
        let dropped = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0));
        tokio::spawn(run(cfg, rx, status_tx, dropped.clone()));
        Sink {
            tx,
            status,
            dropped,
        }
    }

    fn put(&self, m: Msg) {
        if self.tx.try_send(m).is_err() {
            self.dropped
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
    }

    /// Log the event in the journal and send it to the database.
    pub fn emit(&self, e: Event) {
        e.log();
        self.put(Msg::Queue(Queued::Event(e)));
    }

    pub fn sample(&self, s: SampleRow) {
        self.put(Msg::Queue(Queued::Sample(s)));
    }

    pub fn node(&self, r: NodeReport) {
        self.put(Msg::Node(r));
    }

    pub fn component(&self, r: ComponentReport) {
        self.put(Msg::Component(r));
    }

    pub fn status(&self) -> SinkStatus {
        let mut s = self.status.borrow().clone();
        s.dropped += self.dropped.load(std::sync::atomic::Ordering::Relaxed);
        s
    }
}

/// Where queued records wait: the spool, or memory without one.
enum Store {
    Disk(Spool),
    Memory(VecDeque<Queued>),
}

impl Store {
    fn push(&mut self, items: Vec<Queued>, dropped: &mut u64) {
        match self {
            Store::Disk(s) => {
                if let Err(e) = s.append(&items) {
                    warn!(error = %e, "could not write the monitor spool");
                    *dropped += items.len() as u64;
                }
            }
            Store::Memory(m) => {
                m.extend(items);
                while m.len() > MEMORY_LIMIT {
                    m.pop_front();
                    *dropped += 1;
                }
            }
        }
    }
}

async fn connect(conn: &str) -> Result<Client, String> {
    let fut = async {
        let (mut client, connection) =
            skipper_pg::connect(conn).await.map_err(|e| e.to_string())?;
        tokio::spawn(async move {
            if let Err(e) = connection.await {
                warn!(error = %e, "monitor database connection closed");
            }
        });
        crate::schema::migrate(&mut client)
            .await
            .map_err(|e| e.to_string())?;
        Ok(client)
    };
    tokio::time::timeout(Duration::from_secs(5), fut)
        .await
        .unwrap_or_else(|_| Err("monitor database does not answer".to_string()))
}

async fn run(
    cfg: SinkConfig,
    mut rx: mpsc::Receiver<Msg>,
    status_tx: watch::Sender<SinkStatus>,
    _dropped: std::sync::Arc<std::sync::atomic::AtomicU64>,
) {
    let mut store = match cfg.spool_dir.as_ref().map(|d| {
        Spool::open(
            d,
            SpoolConfig {
                max_bytes: cfg.spool_max_bytes.max(1024 * 1024),
                segment_bytes: 8 * 1024 * 1024,
                sync: true,
            },
        )
    }) {
        Some(Ok(s)) => Store::Disk(s),
        Some(Err(e)) => {
            warn!(error = %e, "monitor spool unavailable; keeping events in memory");
            Store::Memory(VecDeque::new())
        }
        None => Store::Memory(VecDeque::new()),
    };
    let mut status = SinkStatus::default();
    let mut client: Option<Client> = None;
    let mut next_try = Instant::now();
    let mut backoff = Duration::from_secs(1);
    let mut nodes: HashMap<String, NodeReport> = HashMap::new();
    let mut comps: HashMap<(String, String), ComponentReport> = HashMap::new();
    let mut next_purge = Instant::now() + Duration::from_secs(60);
    let mut tick = tokio::time::interval(Duration::from_secs(1));
    let mut open = true;
    while open {
        tokio::select! {
            m = rx.recv() => match m {
                Some(m) => take(m, &mut store, &mut nodes, &mut comps, &mut status.dropped),
                None => open = false,
            },
            _ = tick.tick() => {}
        }
        while let Ok(m) = rx.try_recv() {
            take(m, &mut store, &mut nodes, &mut comps, &mut status.dropped);
        }
        if client.as_ref().is_some_and(|c| c.is_closed()) {
            client = None;
        }
        if client.is_none() && Instant::now() >= next_try {
            match connect(&cfg.conn).await {
                Ok(c) => {
                    if status.down_since.is_some() {
                        info!("monitor database reachable again");
                    }
                    client = Some(c);
                    backoff = Duration::from_secs(1);
                    status.down_since = None;
                    status.last_error = None;
                }
                Err(e) => {
                    if status.down_since.is_none() {
                        warn!(error = %e, "monitor database unavailable; events wait");
                        status.down_since = Some(Utc::now());
                    }
                    status.last_error = Some(e);
                    next_try = Instant::now() + backoff;
                    backoff = (backoff * 2).min(Duration::from_secs(30));
                }
            }
        }
        if let Some(c) = &mut client {
            if let Err(e) = flush(c, &mut store, &mut nodes, &mut comps, &mut status).await {
                warn!(error = %e, "could not write to the monitor database");
                status.last_error = Some(e.to_string());
                status.down_since.get_or_insert_with(Utc::now);
                client = None;
                next_try = Instant::now() + backoff;
            } else if let (Some(p), true) = (&cfg.purge, Instant::now() >= next_purge) {
                next_purge = Instant::now() + Duration::from_secs(3600);
                if let Err(e) = purge(c, p).await {
                    warn!(error = %e, "could not delete old monitor rows");
                }
            }
        }
        status.connected = client.is_some();
        (status.waiting, status.spool_bytes) = match &store {
            Store::Disk(s) => (u64::from(!s.is_empty()), s.stats().bytes),
            Store::Memory(m) => (m.len() as u64, 0),
        };
        status_tx.send_replace(status.clone());
    }
}

fn take(
    m: Msg,
    store: &mut Store,
    nodes: &mut HashMap<String, NodeReport>,
    comps: &mut HashMap<(String, String), ComponentReport>,
    dropped: &mut u64,
) {
    match m {
        Msg::Queue(q) => store.push(vec![q], dropped),
        Msg::Node(r) => {
            nodes.insert(r.node.clone(), r);
        }
        Msg::Component(r) => {
            comps.insert((r.node.clone(), r.component.clone()), r);
        }
    }
}

async fn flush(
    c: &mut Client,
    store: &mut Store,
    nodes: &mut HashMap<String, NodeReport>,
    comps: &mut HashMap<(String, String), ComponentReport>,
    status: &mut SinkStatus,
) -> Result<(), tokio_postgres::Error> {
    loop {
        let (batch, pos) = match store {
            Store::Disk(s) => match s.peek::<Queued>(BATCH) {
                Ok((b, p)) => (b, Some(p)),
                Err(e) => {
                    warn!(error = %e, "could not read the monitor spool");
                    break;
                }
            },
            Store::Memory(m) => (m.iter().take(BATCH).cloned().collect(), None),
        };
        if batch.is_empty() {
            break;
        }
        let tx = c.transaction().await?;
        for q in &batch {
            match q {
                Queued::Event(e) => {
                    write_event(&tx, e).await?;
                    status.events += 1;
                }
                Queued::Sample(s) => {
                    let table = if s.minute {
                        "mon_sample_minute"
                    } else {
                        "mon_sample"
                    };
                    tx.execute(
                        &format!("INSERT INTO {table} (node, ts, data) VALUES ($1, $2, $3)"),
                        &[&s.node, &s.ts, &s.data],
                    )
                    .await?;
                    status.samples += 1;
                }
            }
        }
        tx.commit().await?;
        match store {
            Store::Disk(s) => {
                if let Some(p) = pos {
                    if let Err(e) = s.commit(p) {
                        warn!(error = %e, "could not update the monitor spool");
                        break;
                    }
                }
            }
            Store::Memory(m) => {
                m.drain(..batch.len().min(m.len()));
            }
        }
    }
    for r in nodes.values() {
        c.execute(
            "INSERT INTO mon_node (node, role, version, interval_s, reported_at, data)
             VALUES ($1, $2, $3, $4, now(), $5)
             ON CONFLICT (node) DO UPDATE SET role = EXCLUDED.role, version = EXCLUDED.version,
               interval_s = EXCLUDED.interval_s, reported_at = now(), data = EXCLUDED.data",
            &[&r.node, &r.role, &r.version, &r.interval_s, &r.data],
        )
        .await?;
    }
    nodes.clear();
    for r in comps.values() {
        c.execute(
            "INSERT INTO mon_component (node, component, health, summary, version, interval_s, reported_at, data)
             VALUES ($1, $2, $3, $4, $5, $6, now(), $7)
             ON CONFLICT (node, component) DO UPDATE SET health = EXCLUDED.health,
               summary = EXCLUDED.summary, version = EXCLUDED.version,
               interval_s = EXCLUDED.interval_s, reported_at = now(), data = EXCLUDED.data",
            &[&r.node, &r.component, &r.health.as_str(), &r.summary, &r.version, &r.interval_s, &r.data],
        )
        .await?;
    }
    comps.clear();
    Ok(())
}

async fn write_event(
    tx: &tokio_postgres::Transaction<'_>,
    e: &Event,
) -> Result<(), tokio_postgres::Error> {
    let count = i32::try_from(e.count).unwrap_or(i32::MAX);
    tx.execute(
        "INSERT INTO mon_event (ts, last_ts, count, node, component, kind, severity, cause, message,
                                params, details, object, fingerprint, bucket)
         VALUES ($1, $1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13)
         ON CONFLICT (node, fingerprint, bucket) WHERE fingerprint IS NOT NULL DO UPDATE SET
           count = mon_event.count + EXCLUDED.count,
           last_ts = greatest(mon_event.last_ts, EXCLUDED.last_ts),
           severity = EXCLUDED.severity, message = EXCLUDED.message,
           params = EXCLUDED.params, details = EXCLUDED.details",
        &[
            &e.ts,
            &count,
            &e.node,
            &e.component,
            &e.kind,
            &e.severity.as_str(),
            &e.cause,
            &e.message,
            &e.params,
            &e.details,
            &e.object,
            &e.fingerprint,
            &e.bucket(),
        ],
    )
    .await?;
    Ok(())
}

async fn purge(c: &Client, p: &Purge) -> Result<(), tokio_postgres::Error> {
    let days = |d: u32| i32::try_from(d.max(1)).unwrap_or(i32::MAX);
    c.execute(
        "DELETE FROM mon_sample WHERE node = $1 AND ts < now() - make_interval(days => $2)",
        &[&p.node, &days(p.raw_days)],
    )
    .await?;
    c.execute(
        "DELETE FROM mon_sample_minute WHERE node = $1 AND ts < now() - make_interval(days => $2)",
        &[&p.node, &days(p.minute_days)],
    )
    .await?;
    c.execute(
        "DELETE FROM mon_event WHERE node = $1 AND last_ts < now() - make_interval(days => $2)",
        &[&p.node, &days(p.event_days)],
    )
    .await?;
    c.execute(
        "DELETE FROM mon_alarm_event WHERE node = $1 AND ts < now() - make_interval(days => $2)",
        &[&p.node, &days(p.event_days)],
    )
    .await?;
    Ok(())
}
