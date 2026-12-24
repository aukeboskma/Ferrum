use crate::schema;
use chrono::{DateTime, Utc};
use futures_util::pin_mut;
use serde::{Deserialize, Serialize};
use skipper_core::{Sample, Value};
use skipper_spool::{Spool, SpoolConfig};
use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{mpsc, watch};
use tokio::task::JoinSet;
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
    /// Samples kept in memory while the database is down. Beyond this they go
    /// to the spool on disk ([`spool_dir`](Self::spool_dir)); without a spool the
    /// oldest are dropped and counted in [`HistorianStats::dropped`].
    pub buffer_limit: usize,
    /// Store-and-forward directory. When set, samples that cannot be written
    /// (database down, or the memory buffer full) are kept on local disk and
    /// written later, oldest first. Survives a restart of the runtime.
    pub spool_dir: Option<PathBuf>,
    pub spool: SpoolConfig,
    /// Spooled batches forwarded per flush once the database is back, so live
    /// data keeps flowing while a backlog drains.
    pub drain_batches_per_flush: usize,
    /// A sample whose timestamp is more than this far behind the clock when it
    /// is written counts as late: its time range is recorded in
    /// `backfill_range` so that consumers (the data warehouse) recompute it.
    pub late_after: Duration,
    /// Batches written at the same time, each over its own connection: the database uses
    /// one core per connection. More than one is only opened when a batch has to wait.
    pub writers: usize,
}

impl HistorianConfig {
    pub fn new(conn: impl Into<String>) -> Self {
        Self {
            conn: conn.into(),
            batch_size: 10_000,
            flush_interval: Duration::from_secs(1),
            buffer_limit: 2_000_000,
            spool_dir: None,
            spool: SpoolConfig::default(),
            drain_batches_per_flush: 10,
            // Less than the lag of everything that reads the history as it comes in: the
            // calculated tags are 5 s behind, the data warehouse 2 minutes.
            late_after: Duration::from_secs(3),
            writers: std::thread::available_parallelism().map_or(1, |n| n.get().min(4)),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct HistorianStats {
    pub connected: bool,
    /// Open database connections for writing.
    pub writers: usize,
    pub timescale: bool,
    pub written: u64,
    pub buffered: usize,
    pub dropped: u64,
    pub flushes: u64,
    /// Samples written later than `late_after` (see [`HistorianConfig::late_after`]).
    pub late: u64,
    /// Samples written to the spool on disk.
    pub spooled: u64,
    /// Samples from the spool that reached the database.
    pub forwarded: u64,
    /// Bytes waiting in the spool.
    pub spool_bytes: u64,
    /// Bytes lost because the spool was full.
    pub spool_dropped_bytes: u64,
    pub last_error: Option<String>,
}

struct Record {
    tag: Arc<str>,
    sample: Sample,
}

/// A sample as stored in the spool.
#[derive(Serialize, Deserialize)]
struct Spooled {
    t: String,
    s: Sample,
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

/// A connection and the tag ids it has looked up.
struct Writer {
    client: Client,
    ids: HashMap<Arc<str>, i32>,
}

/// A batch that was written, or came back.
struct Done {
    writer: Writer,
    batch: Vec<Record>,
    /// Number of late samples.
    result: Result<u64, tokio_postgres::Error>,
}

struct State {
    cfg: HistorianConfig,
    buf: VecDeque<Record>,
    /// Connections that are not writing.
    idle: Vec<Writer>,
    /// One task per batch that is being written, so the runtime spreads them over the cores.
    busy: JoinSet<Done>,
    stats: HistorianStats,
    st_tx: watch::Sender<HistorianStats>,
    retry_at: tokio::time::Instant,
    backoff: Duration,
    spool: Option<Spool>,
}

async fn run(
    cfg: HistorianConfig,
    mut rx: mpsc::Receiver<Msg>,
    st_tx: watch::Sender<HistorianStats>,
) {
    let spool = cfg.spool_dir.as_ref().and_then(|dir| {
        match Spool::open(dir, cfg.spool.clone()) {
            Ok(s) => Some(s),
            Err(e) => {
                warn!(error = %e, dir = %dir.display(), "historian spool unavailable; samples are only buffered in memory");
                None
            }
        }
    });
    let mut st = State {
        cfg,
        spool,
        buf: VecDeque::new(),
        idle: Vec::new(),
        busy: JoinSet::new(),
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
                    st.dispatch(st.cfg.batch_size).await;
                }
                Some(Msg::Flush(done)) => {
                    st.flush().await;
                    let _ = done.send(());
                }
                None => {
                    st.flush().await;
                    // Keep what could not be written for the next start.
                    st.spill_all();
                    st.publish();
                    return;
                }
            },
            Some(done) = st.busy.join_next() => {
                st.finish(done);
                st.dispatch(st.cfg.batch_size).await;
            }
            _ = tick.tick() => {
                st.dispatch(1).await;
                st.drain_spool().await;
                st.publish();
            }
        }
    }
}

impl State {
    fn push(&mut self, v: Vec<Record>) {
        self.buf.extend(v);
        let over = self.buf.len().saturating_sub(self.cfg.buffer_limit);
        if over > 0 && self.spool.is_some() {
            self.spill(over);
        } else if over > 0 {
            self.buf.drain(..over);
            self.stats.dropped += over as u64;
            warn!(
                dropped = over,
                "historian buffer full, oldest samples dropped"
            );
        }
        self.stats.buffered = self.buf.len();
    }

    fn publish(&mut self) {
        if let Some(sp) = &self.spool {
            let s = sp.stats();
            self.stats.spool_bytes = s.bytes;
            self.stats.spool_dropped_bytes = s.dropped_bytes;
        }
        let _ = self.st_tx.send(self.stats.clone());
    }

    /// Move the oldest `n` buffered samples to the spool.
    fn spill(&mut self, n: usize) {
        let Some(sp) = self.spool.as_mut() else {
            return;
        };
        let n = n.min(self.buf.len());
        if n == 0 {
            return;
        }
        let items: Vec<Spooled> = self
            .buf
            .iter()
            .take(n)
            .map(|r| Spooled {
                t: r.tag.to_string(),
                s: r.sample.clone(),
            })
            .collect();
        match sp.append(&items) {
            Ok(()) => {
                self.buf.drain(..n);
                self.stats.spooled += n as u64;
                self.stats.buffered = self.buf.len();
                debug!(samples = n, "samples spooled to disk");
            }
            Err(e) => {
                // Disk trouble: keep them in memory (the buffer limit still applies).
                warn!(error = %e, "could not write historian spool");
            }
        }
    }

    fn spill_all(&mut self) {
        let n = self.buf.len();
        self.spill(n);
    }

    /// A connection to write a batch of samples; `None` when all are in use, or when the
    /// database is away.
    async fn writer(&mut self) -> Option<Writer> {
        while let Some(w) = self.idle.pop() {
            if !w.client.is_closed() {
                return Some(w);
            }
        }
        if self.busy.len() >= self.cfg.writers.max(1) {
            return None;
        }
        if tokio::time::Instant::now() < self.retry_at {
            return None;
        }
        let first = self.busy.is_empty();
        if first {
            self.stats.connected = false;
        }
        let mut client = match crate::connect(&self.cfg.conn).await {
            Ok(c) => c,
            Err(e) => {
                self.fail(format!("connect failed: {e}"));
                return None;
            }
        };
        if first {
            match schema::migrate(&mut client).await {
                Ok(storage) => {
                    info!(?storage, "historian connected");
                    self.stats.timescale = storage == schema::Storage::Timescale;
                }
                Err(e) => {
                    self.fail(format!("migration failed: {e}"));
                    return None;
                }
            }
        }
        self.stats.connected = true;
        self.stats.last_error = None;
        self.backoff = Duration::from_millis(500);
        Some(Writer {
            client,
            ids: HashMap::new(),
        })
    }

    fn fail(&mut self, msg: String) {
        warn!(error = %msg, "historian database unavailable");
        self.stats.last_error = Some(msg);
        self.retry_at = tokio::time::Instant::now() + self.backoff;
        self.backoff = (self.backoff * 2).min(Duration::from_secs(30));
        self.publish();
    }

    /// Hand out batches to connections that are free, while at least `min` samples wait.
    /// Without a database the samples go to the spool.
    async fn dispatch(&mut self, min: usize) {
        let size = self.cfg.batch_size.max(1);
        while self.buf.len() >= min.max(1) {
            // A connection that will be free soon is good enough for less than a batch.
            if self.idle.is_empty() && !self.busy.is_empty() && self.buf.len() < size {
                break;
            }
            let Some(mut writer) = self.writer().await else {
                if self.busy.is_empty() {
                    self.spill_all();
                    self.publish();
                }
                break;
            };
            let n = self.buf.len().min(size);
            let batch: Vec<Record> = self.buf.drain(..n).collect();
            let late_after = self.cfg.late_after;
            self.busy.spawn(async move {
                let result = writer.write(&batch, late_after).await;
                Done {
                    writer,
                    batch,
                    result,
                }
            });
        }
        self.count();
    }

    /// Take back a connection and the outcome of its batch.
    fn finish(&mut self, done: Result<Done, tokio::task::JoinError>) {
        match done {
            Ok(Done {
                writer,
                batch,
                result: Ok(late),
            }) => {
                self.stats.written += batch.len() as u64;
                self.stats.late += late;
                self.stats.flushes += 1;
                self.idle.push(writer);
                debug!(rows = batch.len(), "historian flush");
            }
            Ok(Done {
                batch,
                result: Err(e),
                ..
            }) => {
                for r in batch.into_iter().rev() {
                    self.buf.push_front(r);
                }
                self.lost_connection(&e);
            }
            Err(e) => warn!(error = %e, "historian write ended unexpectedly; its samples are lost"),
        }
        self.count();
        self.publish();
    }

    fn count(&mut self) {
        self.stats.buffered = self.buf.len();
        self.stats.writers = self.idle.len() + self.busy.len();
    }

    /// Write everything that waits; returns when that is done, or when it cannot be done now.
    async fn flush(&mut self) {
        loop {
            self.dispatch(1).await;
            let Some(done) = self.busy.join_next().await else {
                break;
            };
            self.finish(done);
        }
        self.drain_spool().await;
        self.publish();
    }

    fn lost_connection(&mut self, e: &tokio_postgres::Error) {
        // The others are most likely gone as well; the next attempt waits for the back-off.
        self.idle.clear();
        self.stats.connected = false;
        self.fail(format!("write failed: {e}"));
        self.spill_all();
        self.publish();
    }

    /// Forward spooled samples, oldest first, a limited number of batches per call.
    async fn drain_spool(&mut self) {
        // Live samples first.
        if self.buf.len() >= self.cfg.batch_size || self.spool.as_ref().is_none_or(Spool::is_empty)
        {
            return;
        }
        let Some(mut writer) = self.writer().await else {
            return;
        };
        if self.drain_with(&mut writer).await {
            self.idle.push(writer);
        }
        self.count();
    }

    /// False when the connection cannot be used again.
    async fn drain_with(&mut self, writer: &mut Writer) -> bool {
        let mut moved = 0usize;
        for _ in 0..self.cfg.drain_batches_per_flush.max(1) {
            let Some(sp) = self.spool.as_mut() else {
                return true;
            };
            let (items, pos) = match sp.peek::<Spooled>(self.cfg.batch_size.max(1)) {
                Ok(v) => v,
                Err(e) => {
                    warn!(error = %e, "could not read historian spool");
                    return true;
                }
            };
            let batch: Vec<Record> = items
                .into_iter()
                .map(|x| Record {
                    tag: Arc::from(x.t.as_str()),
                    sample: x.s,
                })
                .collect();
            let n = batch.len();
            if n > 0 {
                match writer.write(&batch, self.cfg.late_after).await {
                    Ok(late) => self.stats.late += late,
                    Err(e) => {
                        // Nothing committed: the spool keeps them.
                        self.lost_connection(&e);
                        return false;
                    }
                }
                self.stats.written += n as u64;
                self.stats.forwarded += n as u64;
                self.stats.flushes += 1;
            }
            let Some(sp) = self.spool.as_mut() else {
                return true;
            };
            if let Err(e) = sp.commit(pos) {
                warn!(error = %e, "could not update historian spool cursor");
                return true;
            }
            moved += n;
            if n > 0 {
                debug!(rows = n, "spooled samples forwarded");
            }
            if sp.is_empty() {
                if moved > 0 {
                    info!(forwarded = self.stats.forwarded, "historian spool drained");
                }
                return true;
            }
        }
        true
    }
}

impl Writer {
    /// Write records with one COPY. Returns how many were late.
    async fn write(
        &mut self,
        recs: &[Record],
        late_after: Duration,
    ) -> Result<u64, tokio_postgres::Error> {
        let client = &mut self.client;
        // Resolve tag ids, creating unknown tags.
        let mut missing: Vec<String> = {
            let mut seen = std::collections::HashSet::new();
            recs.iter()
                .filter(|r| !self.ids.contains_key(&r.tag) && seen.insert(r.tag.clone()))
                .map(|r| r.tag.to_string())
                .collect()
        };
        if !missing.is_empty() {
            // In a fixed order, or two connections that add the same tags wait for each other.
            missing.sort_unstable();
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

        // PostgreSQL reports a COPY as done before it commits it. When the server stops at that
        // moment the rows are gone, so only the answer to COMMIT counts.
        let tx = client.transaction().await?;
        let sink = tx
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
        for r in recs {
            let Some(id) = self.ids.get(&r.tag) else {
                continue;
            };
            let (num, text) = split_value(r.sample.value.as_ref());
            let ts: DateTime<Utc> = r.sample.timestamp;
            let q = r.sample.quality.code();
            writer.as_mut().write(&[id, &ts, &num, &text, &q]).await?;
        }
        writer.finish().await?;
        // Look at the clock when the rows are there: writing takes time too.
        let late_before = chrono::Duration::from_std(late_after)
            .ok()
            .and_then(|d| Utc::now().checked_sub_signed(d))
            .unwrap_or(DateTime::<Utc>::MIN_UTC);
        let mut late: Option<(DateTime<Utc>, DateTime<Utc>, u64)> = None;
        for r in recs {
            let ts = r.sample.timestamp;
            if ts < late_before {
                late = Some(match late {
                    None => (ts, ts, 1),
                    Some((lo, hi, c)) => (lo.min(ts), hi.max(ts), c + 1),
                });
            }
        }
        let late_count = late.map_or(0, |l| l.2);
        if let Some((lo, hi, count)) = late {
            tx.execute(
                "INSERT INTO backfill_range (ts_from, ts_to, samples) VALUES ($1, $2, $3)",
                &[&lo, &hi, &(count as i64)],
            )
            .await?;
        }
        tx.commit().await?;
        Ok(late_count)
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
