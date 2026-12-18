use crate::schema;
use chrono::{DateTime, Utc};
use ferrum_core::{Sample, Value};
use futures_util::pin_mut;
use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{mpsc, watch};
use tokio_postgres::binary_copy::BinaryCopyInWriter;
use tokio_postgres::types::Type;
use tokio_postgres::Client;
use tracing::{debug, info, warn};

#[derive(Debug, Clone)]
pub struct HistorianConfig {
    /// libpq connection string of the history database.
    pub conn: String,
    /// Write when this many samples are waiting...
    pub batch_size: usize,
    /// ...or when the oldest waiting sample is this old.
    pub flush_interval: Duration,
    /// Samples kept in memory while the database is down. The oldest are
    /// dropped beyond this, and counted in [`HistorianStats::dropped`].
    pub buffer_limit: usize,
    /// A sample whose timestamp is more than this far behind the clock when it
    /// is written counts as late: its time range is recorded in
    /// `backfill_range` so that consumers (the data warehouse) recompute it.
    pub late_after: Duration,
}

impl HistorianConfig {
    pub fn new(conn: impl Into<String>) -> Self {
        Self {
            conn: conn.into(),
            batch_size: 10_000,
            flush_interval: Duration::from_secs(1),
            buffer_limit: 2_000_000,
            late_after: Duration::from_secs(300),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HistorianStats {
    pub connected: bool,
    pub timescale: bool,
    pub written: u64,
    pub buffered: usize,
    pub dropped: u64,
    pub flushes: u64,
    /// Samples written later than `late_after` (see [`HistorianConfig::late_after`]).
    pub late: u64,
    pub last_error: Option<String>,
}

struct Record {
    tag: Arc<str>,
    sample: Sample,
}

/// Handle to the historian writer task.
#[derive(Clone)]
pub struct Historian {
    tx: mpsc::Sender<Msg>,
    stats: watch::Receiver<HistorianStats>,
}

enum Msg {
    Records(Vec<Record>),
    Flush(tokio::sync::oneshot::Sender<()>),
}

impl Historian {
    pub fn start(cfg: HistorianConfig) -> Historian {
        let (tx, rx) = mpsc::channel(4096);
        let (st_tx, st_rx) = watch::channel(HistorianStats::default());
        tokio::spawn(run(cfg, rx, st_tx));
        Historian { tx, stats: st_rx }
    }

    /// Queue one sample.
    pub async fn record(&self, tag: Arc<str>, sample: Sample) {
        let _ = self
            .tx
            .send(Msg::Records(vec![Record { tag, sample }]))
            .await;
    }

    /// Queue many samples at once (cheaper than calling [`record`](Self::record) in a loop).
    pub async fn record_many(&self, items: impl IntoIterator<Item = (Arc<str>, Sample)>) {
        let v: Vec<Record> = items
            .into_iter()
            .map(|(tag, sample)| Record { tag, sample })
            .collect();
        if !v.is_empty() {
            let _ = self.tx.send(Msg::Records(v)).await;
        }
    }

    /// Write everything queued so far; returns when done (or when the database is down, after one attempt).
    pub async fn flush(&self) {
        let (tx, rx) = tokio::sync::oneshot::channel();
        if self.tx.send(Msg::Flush(tx)).await.is_ok() {
            let _ = rx.await;
        }
    }

    pub fn stats(&self) -> watch::Receiver<HistorianStats> {
        self.stats.clone()
    }
}

struct State {
    cfg: HistorianConfig,
    buf: VecDeque<Record>,
    ids: HashMap<Arc<str>, i32>,
    client: Option<Client>,
    stats: HistorianStats,
    st_tx: watch::Sender<HistorianStats>,
    retry_at: tokio::time::Instant,
    backoff: Duration,
}

async fn run(
    cfg: HistorianConfig,
    mut rx: mpsc::Receiver<Msg>,
    st_tx: watch::Sender<HistorianStats>,
) {
    let mut st = State {
        cfg,
        buf: VecDeque::new(),
        ids: HashMap::new(),
        client: None,
        stats: HistorianStats::default(),
        st_tx,
        retry_at: tokio::time::Instant::now(),
        backoff: Duration::from_millis(500),
    };
    let mut tick = tokio::time::interval(st.cfg.flush_interval);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        tokio::select! {
            m = rx.recv() => match m {
                Some(Msg::Records(v)) => {
                    st.push(v);
                    if st.buf.len() >= st.cfg.batch_size {
                        st.flush().await;
                    }
                }
                Some(Msg::Flush(done)) => {
                    st.flush().await;
                    let _ = done.send(());
                }
                None => {
                    st.flush().await;
                    return;
                }
            },
            _ = tick.tick() => st.flush().await,
        }
    }
}

impl State {
    fn push(&mut self, v: Vec<Record>) {
        self.buf.extend(v);
        let over = self.buf.len().saturating_sub(self.cfg.buffer_limit);
        if over > 0 {
            self.buf.drain(..over);
            self.stats.dropped += over as u64;
            warn!(
                dropped = over,
                "historian buffer full, oldest samples dropped"
            );
        }
        self.stats.buffered = self.buf.len();
    }

    fn publish(&self) {
        let _ = self.st_tx.send(self.stats.clone());
    }

    async fn ensure_client(&mut self) -> bool {
        if self.client.as_ref().is_some_and(|c| !c.is_closed()) {
            return true;
        }
        self.client = None;
        self.stats.connected = false;
        if tokio::time::Instant::now() < self.retry_at {
            return false;
        }
        match crate::connect(&self.cfg.conn).await {
            Ok(mut c) => match schema::migrate(&mut c).await {
                Ok(storage) => {
                    info!(?storage, "historian connected");
                    self.stats.connected = true;
                    self.stats.timescale = storage == schema::Storage::Timescale;
                    self.stats.last_error = None;
                    self.backoff = Duration::from_millis(500);
                    self.ids.clear();
                    self.client = Some(c);
                    true
                }
                Err(e) => self.fail(format!("migration failed: {e}")),
            },
            Err(e) => self.fail(format!("connect failed: {e}")),
        }
    }

    fn fail(&mut self, msg: String) -> bool {
        warn!(error = %msg, "historian database unavailable");
        self.stats.last_error = Some(msg);
        self.retry_at = tokio::time::Instant::now() + self.backoff;
        self.backoff = (self.backoff * 2).min(Duration::from_secs(30));
        self.publish();
        false
    }

    async fn flush(&mut self) {
        if self.buf.is_empty() {
            self.publish();
            return;
        }
        if !self.ensure_client().await {
            return;
        }
        while !self.buf.is_empty() {
            let n = self.buf.len().min(self.cfg.batch_size.max(1));
            match self.write(n).await {
                Ok(()) => {
                    self.buf.drain(..n);
                    self.stats.written += n as u64;
                    self.stats.flushes += 1;
                    self.stats.buffered = self.buf.len();
                    debug!(rows = n, "historian flush");
                }
                Err(e) => {
                    self.client = None;
                    self.stats.connected = false;
                    self.fail(format!("write failed: {e}"));
                    return;
                }
            }
        }
        self.publish();
    }

    /// Write the first `n` buffered records with one COPY.
    async fn write(&mut self, n: usize) -> Result<(), tokio_postgres::Error> {
        let Some(client) = self.client.as_ref() else {
            return Ok(());
        };
        // Resolve tag ids, creating unknown tags.
        let missing: Vec<String> = {
            let mut seen = std::collections::HashSet::new();
            self.buf
                .iter()
                .take(n)
                .filter(|r| !self.ids.contains_key(&r.tag) && seen.insert(r.tag.clone()))
                .map(|r| r.tag.to_string())
                .collect()
        };
        if !missing.is_empty() {
            client
                .execute("INSERT INTO tag (name) SELECT unnest($1::text[]) ON CONFLICT (name) DO NOTHING", &[&missing])
                .await?;
            for row in client
                .query("SELECT id, name FROM tag WHERE name = ANY($1)", &[&missing])
                .await?
            {
                let name: String = row.get(1);
                self.ids.insert(Arc::from(name.as_str()), row.get(0));
            }
        }

        // Record late samples first: recomputing a range twice is harmless,
        // missing one is not.
        let late_before = chrono::Duration::from_std(self.cfg.late_after)
            .ok()
            .and_then(|d| Utc::now().checked_sub_signed(d))
            .unwrap_or(DateTime::<Utc>::MIN_UTC);
        let mut late: Option<(DateTime<Utc>, DateTime<Utc>, i64)> = None;
        for r in self.buf.iter().take(n) {
            let ts = r.sample.timestamp;
            if ts < late_before {
                late = Some(match late {
                    None => (ts, ts, 1),
                    Some((lo, hi, c)) => (lo.min(ts), hi.max(ts), c + 1),
                });
            }
        }
        if let Some((lo, hi, count)) = late {
            client
                .execute(
                    "INSERT INTO backfill_range (ts_from, ts_to, samples) VALUES ($1, $2, $3)",
                    &[&lo, &hi, &count],
                )
                .await?;
            self.stats.late += count as u64;
        }

        let sink = client
            .copy_in("COPY sample (tag_id, ts, value_num, value_text, quality) FROM STDIN BINARY")
            .await?;
        let writer = BinaryCopyInWriter::new(
            sink,
            &[
                Type::INT4,
                Type::TIMESTAMPTZ,
                Type::FLOAT8,
                Type::TEXT,
                Type::INT2,
            ],
        );
        pin_mut!(writer);
        for r in self.buf.iter().take(n) {
            let Some(id) = self.ids.get(&r.tag) else {
                continue;
            };
            let (num, text) = split_value(r.sample.value.as_ref());
            let ts: DateTime<Utc> = r.sample.timestamp;
            let q = r.sample.quality.code();
            writer.as_mut().write(&[id, &ts, &num, &text, &q]).await?;
        }
        writer.finish().await?;
        Ok(())
    }
}

/// Numeric values go to `value_num`, everything else to `value_text`.
fn split_value(v: Option<&Value>) -> (Option<f64>, Option<String>) {
    match v {
        None => (None, None),
        Some(v) => match v.as_f64() {
            Some(f) => (Some(f), None),
            None => (None, Some(v.to_string())),
        },
    }
}
