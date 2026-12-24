//! What scripts remember between runs, kept in the history database.
//!
//! A script has its `state`, and the value of its trigger tag at its last run. Both go on
//! when the script host restarts, after a deployment, and on another server after a
//! switch-over: a counter counts on, and a change of the trigger tag that nobody saw during
//! the switch-over still starts the script.
//!
//! * The host sends the state after a run that changed it ([`memory.py`](./memory.py)). It is
//!   written at most [`FLUSH`] later, so that is what a server that fails can lose.
//! * Every row has the epoch of the server that runs the script. A server that takes over
//!   gives it a new one, and a late write of the previous server then does nothing.
//! * Whether a run is the first scan is decided here too, see [`Store::begin`].
//! * A standby server keeps a copy, for when the database fails together with the active
//!   server. Without copy and database a script waits [`TAKE_WAIT`] before it starts empty.

use skipper_model::ResolvedScript;
use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;
use tokio::sync::{broadcast, Notify};
use tokio::time::Instant;
use tokio_postgres::Client;
use tracing::{info, warn};

const FLUSH: Duration = Duration::from_millis(200);
const COPY_EVERY: Duration = Duration::from_millis(500);
const TAKE_WAIT: Duration = Duration::from_secs(120);
/// Scripts that stood still for longer than this start again: that is a first scan.
const PAUSE: Duration = Duration::from_secs(60);
const BEAT: Duration = Duration::from_secs(5);
const DB_WAIT: Duration = Duration::from_secs(5);

const MIGRATIONS: &[(i32, &str)] = &[
    (
        1,
        r#"
    CREATE SEQUENCE script_memory_epoch;
    CREATE TABLE script_memory (
        script     text PRIMARY KEY,
        state      text,
        seen       text,
        epoch      bigint NOT NULL,
        changed_at timestamptz NOT NULL DEFAULT now()
    ) WITH (fillfactor = 50);
    COMMENT ON TABLE script_memory IS 'What scripts remember between runs: state (JSON) and the trigger value of the last run';
    "#,
    ),
    (
        2,
        r#"
    ALTER TABLE script_memory ADD COLUMN scanned text;
    COMMENT ON COLUMN script_memory.scanned IS 'Versions of the object whose first scan is done';
    CREATE TABLE script_run (
        epoch    bigint PRIMARY KEY,
        server   text NOT NULL,
        process  text NOT NULL,
        alive_at timestamptz NOT NULL DEFAULT now()
    );
    COMMENT ON TABLE script_run IS 'Who runs the scripts with this epoch, and when that was last so';
    "#,
    ),
];

/// Text as it comes from the script host; nothing here looks inside.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Memory {
    pub state: Option<String>,
    pub seen: Option<String>,
    /// Versions of the object whose first scan is done.
    pub scanned: Option<String>,
}

#[derive(Default)]
struct Entry {
    memory: Memory,
    /// Another server, or this one, ran it until just now.
    goes_on: bool,
    first: bool,
    version: String,
    /// `None`: not registered in the database yet, because that was away.
    epoch: Option<i64>,
    /// Not in the database yet.
    dirty: bool,
}

#[derive(Default)]
pub struct Store {
    conn: OnceLock<String>,
    /// Name of this server, and of this run of the program.
    me: OnceLock<(String, String)>,
    /// Another server may run the scripts.
    redundant: AtomicBool,
    /// Scripts that run on this server.
    entries: Mutex<BTreeMap<String, Entry>>,
    /// The last known memory of scripts that do not run here now; `None`: nothing known.
    copy: Mutex<Option<HashMap<String, Entry>>>,
    db: tokio::sync::Mutex<Option<Client>>,
    changed: Notify,
    forget: OnceLock<broadcast::Sender<String>>,
}

impl Store {
    /// Keep the memory in this database from now on.
    pub fn persist(self: &Arc<Self>, conn: &str, server: &str, redundant: bool) {
        let _ = self.me.set((server.to_string(), process()));
        if self.conn.set(conn.to_string()).is_err() {
            return;
        }
        self.redundant.store(redundant, Relaxed);
        tokio::spawn(self.clone().write());
        tokio::spawn(self.clone().show_alive());
        if redundant {
            tokio::spawn(self.clone().keep_copy());
        }
    }

    /// The history database, when there is one.
    pub fn conn(&self) -> Option<String> {
        self.conn.get().cloned()
    }

    /// Take over the memory of these scripts; they run here from now on.
    pub async fn take(&self, ids: &[String]) {
        if ids.is_empty() {
            return;
        }
        let limit = Instant::now() + TAKE_WAIT;
        let mut told = false;
        let mut stored = loop {
            if self.conn.get().is_none() {
                break HashMap::new();
            }
            let wanted = ids.to_vec();
            let me = self.me();
            let error = match self.with_db(|c| Box::pin(claim(c, wanted, me))).await {
                Ok(stored) => {
                    let known = stored.values().filter(|s| s.before.is_some()).count();
                    info!(scripts = ids.len(), known, "script memory taken over");
                    break stored;
                }
                Err(e) => e,
            };
            if self.copy.lock().is_ok_and(|c| c.is_some()) {
                warn!(%error, "history database unavailable: script memory as it was last known here");
                break HashMap::new();
            }
            if Instant::now() >= limit {
                warn!(%error, "script memory could not be read: scripts start empty");
                break HashMap::new();
            }
            if !std::mem::replace(&mut told, true) {
                warn!(%error, "scripts wait for their memory: history database unavailable");
            }
            tokio::time::sleep(Duration::from_secs(1)).await;
        };
        let (Ok(mut entries), Ok(mut copy)) = (self.entries.lock(), self.copy.lock()) else {
            return;
        };
        for id in ids {
            let copied = copy.as_mut().and_then(|c| c.remove(id));
            let entry = match (stored.remove(id), copied) {
                // What this server could not store is newer, unless another one had the script
                // in the meantime.
                (Some(s), Some(c)) if c.dirty && self.is_latest(&c, s.before) => Entry {
                    epoch: Some(s.epoch),
                    goes_on: s.goes_on,
                    ..c
                },
                (Some(s), _) => Entry {
                    memory: s.memory,
                    epoch: Some(s.epoch),
                    goes_on: s.goes_on,
                    ..Entry::default()
                },
                (None, Some(c)) => Entry {
                    epoch: None,
                    goes_on: true,
                    ..c
                },
                (None, None) => Entry::default(),
            };
            entries.insert(id.clone(), entry);
        }
        self.changed.notify_one();
    }

    fn is_latest(&self, own: &Entry, before: Option<i64>) -> bool {
        match own.epoch {
            Some(e) => before == Some(e),
            None => !self.redundant.load(Relaxed),
        }
    }

    /// The scripts start here now. That is a first scan when
    ///
    /// * the object or its template is new, or has another version than at the last one;
    /// * this server started, or nobody ran the scripts for [`PAUSE`];
    /// * the memory was emptied.
    ///
    /// It is none when another server ran them until just now (a switch-over, or scripts that
    /// move to a script server), or when only the script host starts again.
    pub fn begin(&self, scripts: &[ResolvedScript]) {
        let Ok(mut e) = self.entries.lock() else {
            return;
        };
        for s in scripts {
            if let Some(x) = e.get_mut(&s.id) {
                x.version = s.version.clone();
                x.first = !x.goes_on || x.memory.scanned.as_ref() != Some(&s.version);
            }
        }
    }

    pub fn is_first(&self, id: &str) -> bool {
        let e = self.entries.lock();
        e.is_ok_and(|e| e.get(id).is_some_and(|x| x.first))
    }

    /// A run ended without an error, so the first scan is done.
    pub fn scanned(&self, id: &str) {
        if let Ok(mut e) = self.entries.lock() {
            if let Some(x) = e.get_mut(id).filter(|x| x.first) {
                x.first = false;
                x.memory.scanned = Some(x.version.clone());
                x.dirty = true;
                self.changed.notify_one();
            }
        }
    }

    fn me(&self) -> (String, String) {
        self.me.get().cloned().unwrap_or_default()
    }

    async fn show_alive(self: Arc<Self>) {
        let mut tick = tokio::time::interval(BEAT);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tick.tick().await;
            // An error is told where the memory is stored.
            let _ = self.alive().await;
        }
    }

    async fn alive(&self) -> Result<(), String> {
        let epochs: std::collections::BTreeSet<i64> = match self.entries.lock() {
            Ok(e) => e.values().filter_map(|x| x.epoch).collect(),
            Err(_) => return Ok(()),
        };
        if epochs.is_empty() {
            return Ok(());
        }
        let (epochs, me) = (epochs.into_iter().collect(), self.me());
        self.with_db(|c| Box::pin(alive(c, epochs, me))).await
    }

    /// These scripts stopped here: write what is left, and leave them to another server.
    pub async fn release(&self, ids: &[String]) {
        if self.conn.get().is_some() {
            let r = tokio::time::timeout(Duration::from_secs(2), async {
                self.flush().await?;
                self.alive().await
            })
            .await;
            if let Err(e) = r.unwrap_or_else(|_| Err("no answer".into())) {
                warn!(error = %e, "history database unavailable: last script memory not stored");
            }
        }
        if let (Ok(mut e), Ok(mut c)) = (self.entries.lock(), self.copy.lock()) {
            let c = c.get_or_insert_default();
            c.extend(ids.iter().filter_map(|id| e.remove_entry(id)));
        }
    }

    pub fn get(&self, id: &str) -> Memory {
        let e = self.entries.lock();
        e.ok()
            .and_then(|e| e.get(id).map(|x| x.memory.clone()))
            .unwrap_or_default()
    }

    /// After a run: the new state if it changed, and the value of the trigger tag if the run
    /// used the latest one.
    pub fn ran(&self, id: &str, state: Option<String>, seen: Option<String>) {
        let Ok(mut e) = self.entries.lock() else {
            return;
        };
        let Some(x) = e.get_mut(id) else {
            return;
        };
        let mut changed = false;
        for (new, now) in [(state, &mut x.memory.state), (seen, &mut x.memory.seen)] {
            if new.is_some() && *now != new {
                *now = new;
                changed = true;
            }
        }
        x.dirty |= changed;
        if changed {
            self.changed.notify_one();
        }
    }

    /// Empty the state of a script that runs here; `false` when it does not.
    pub fn forget(&self, id: &str) -> bool {
        let known = self.entries.lock().is_ok_and(|e| e.contains_key(id));
        if known {
            self.ran(id, Some("{}".into()), None);
            if let Ok(mut e) = self.entries.lock() {
                if let Some(x) = e.get_mut(id) {
                    x.first = true;
                    x.memory.scanned = None;
                    x.dirty = true;
                }
            }
            self.changed.notify_one();
            let _ = self.forget_tx().send(id.to_string());
        }
        known
    }

    /// Scripts whose running copy must be emptied too.
    pub fn forgotten(&self) -> broadcast::Receiver<String> {
        self.forget_tx().subscribe()
    }

    fn forget_tx(&self) -> &broadcast::Sender<String> {
        self.forget.get_or_init(|| broadcast::channel(64).0)
    }

    async fn write(self: Arc<Self>) {
        let mut failed = false;
        loop {
            self.changed.notified().await;
            tokio::time::sleep(FLUSH).await;
            while let Err(e) = self.flush().await {
                if !std::mem::replace(&mut failed, true) {
                    warn!(error = %e, "script memory cannot be stored; will keep trying");
                }
                tokio::time::sleep(Duration::from_secs(1)).await;
            }
            if std::mem::take(&mut failed) {
                info!("script memory stored again");
            }
        }
    }

    async fn flush(&self) -> Result<(), String> {
        type Row = (String, Memory, Option<i64>);
        let rows: Vec<Row> = match self.entries.lock() {
            Ok(e) => e
                .iter()
                .filter(|(_, x)| x.dirty)
                .map(|(id, x)| (id.clone(), x.memory.clone(), x.epoch))
                .collect(),
            Err(_) => return Ok(()),
        };
        if rows.is_empty() {
            return Ok(());
        }
        let stored = rows.clone();
        let epochs = self.with_db(|c| Box::pin(store(c, stored))).await?;
        let Ok(mut e) = self.entries.lock() else {
            return Ok(());
        };
        for (id, memory, _) in rows {
            let Some(x) = e.get_mut(&id) else { continue };
            match epochs.get(&id) {
                Some(epoch) => x.epoch = Some(*epoch),
                None => {
                    warn!(script = %id, "script memory not stored: another server runs this script now")
                }
            }
            x.dirty = x.memory != memory;
            if x.dirty {
                self.changed.notify_one();
            }
        }
        Ok(())
    }

    async fn keep_copy(self: Arc<Self>) {
        let mut tick = tokio::time::interval(COPY_EVERY);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let mut since: Option<chrono::DateTime<chrono::Utc>> = None;
        loop {
            tick.tick().await;
            if self.entries.lock().is_ok_and(|e| !e.is_empty()) {
                // Active: what was copied before is too old for the next time.
                if let Ok(mut c) = self.copy.lock() {
                    *c = None;
                }
                since = None;
                continue;
            }
            let from = since;
            let Ok((now, rows)) = self.with_db(|c| Box::pin(newer(c, from))).await else {
                continue;
            };
            since = Some(now);
            if let Ok(mut c) = self.copy.lock() {
                let c = c.get_or_insert_default();
                for (id, new) in rows {
                    // Not over what this server could not store itself.
                    if !c.get(&id).is_some_and(|x| x.dirty && x.epoch == new.epoch) {
                        c.insert(id, new);
                    }
                }
            }
        }
    }

    async fn with_db<T>(
        &self,
        f: impl for<'a> FnOnce(
            &'a mut Client,
        )
            -> futures_util::future::BoxFuture<'a, Result<T, tokio_postgres::Error>>,
    ) -> Result<T, String> {
        let conn = self.conn.get().ok_or("no database")?;
        let mut db = self.db.lock().await;
        let work = async {
            if db.as_ref().is_none_or(Client::is_closed) {
                *db = Some(connect(conn).await?);
            }
            match db.as_mut() {
                Some(c) => f(c).await.map(Some),
                None => Ok(None),
            }
        };
        let r = tokio::time::timeout(DB_WAIT, work).await;
        let error = match r {
            Ok(Ok(Some(v))) => return Ok(v),
            Ok(Ok(None)) => "no database".to_string(),
            Ok(Err(e)) => e
                .as_db_error()
                .map_or_else(|| e.to_string(), |d| d.message().to_string()),
            Err(_) => "no answer".to_string(),
        };
        *db = None;
        Err(error)
    }
}

async fn connect(conn: &str) -> Result<Client, tokio_postgres::Error> {
    let mut c = skipper_historian::connect(conn).await?;
    crate::trendlib::migrate(&mut c, "scriptmemory", 7_202_640, MIGRATIONS).await?;
    Ok(c)
}

struct Claimed {
    memory: Memory,
    epoch: i64,
    /// The epoch before, when the script was known.
    before: Option<i64>,
    /// Someone ran it until just now, and that was not an earlier run of this program.
    goes_on: bool,
}

fn process() -> String {
    let now = chrono::Utc::now().timestamp_micros();
    format!("{}-{now}", std::process::id())
}

async fn alive(
    c: &mut Client,
    epochs: Vec<i64>,
    (server, process): (String, String),
) -> Result<(), tokio_postgres::Error> {
    c.execute(
        "INSERT INTO script_run (epoch, server, process) SELECT e, $2, $3 FROM unnest($1::bigint[]) e
         ON CONFLICT (epoch) DO UPDATE SET alive_at = now()",
        &[&epochs, &server, &process],
    )
    .await?;
    Ok(())
}

/// From now on only writes with the new epoch count.
async fn claim(
    c: &mut Client,
    ids: Vec<String>,
    (server, process): (String, String),
) -> Result<HashMap<String, Claimed>, tokio_postgres::Error> {
    let tx = c.transaction().await?;
    let epoch: i64 = tx
        .query_one("SELECT nextval('script_memory_epoch')", &[])
        .await?
        .get(0);
    let before: HashMap<String, (i64, bool)> = tx
        .query(
            "SELECT m.script, m.epoch, coalesce(r.alive_at > now() - make_interval(secs => $2)
                    AND (r.server <> $3 OR r.process = $4), false)
               FROM script_memory m LEFT JOIN script_run r USING (epoch)
              WHERE m.script = ANY($1) ORDER BY m.script FOR UPDATE OF m",
            &[&ids, &PAUSE.as_secs_f64(), &server, &process],
        )
        .await?
        .iter()
        .map(|r| (r.get(0), (r.get(1), r.get(2))))
        .collect();
    tx.execute(
        "INSERT INTO script_run (epoch, server, process) VALUES ($1, $2, $3)",
        &[&epoch, &server, &process],
    )
    .await?;
    tx.execute(
        "DELETE FROM script_run WHERE alive_at < now() - interval '1 day'",
        &[],
    )
    .await?;
    let rows = tx
        .query(
            "INSERT INTO script_memory AS m (script, epoch)
             SELECT s, $2 FROM unnest($1::text[]) s ORDER BY s
             ON CONFLICT (script) DO UPDATE SET epoch = EXCLUDED.epoch
             RETURNING script, state, seen, scanned",
            &[&ids, &epoch],
        )
        .await?;
    tx.commit().await?;
    let claimed = rows.iter().map(|r| {
        let id: String = r.get(0);
        let before = before.get(&id).copied();
        let memory = memory(r);
        (
            id,
            Claimed {
                memory,
                epoch,
                before: before.map(|b| b.0),
                goes_on: before.is_some_and(|b| b.1),
            },
        )
    });
    Ok(claimed.collect())
}

/// From the columns script, state, seen, scanned.
fn memory(r: &tokio_postgres::Row) -> Memory {
    Memory {
        state: r.get(1),
        seen: r.get(2),
        scanned: r.get(3),
    }
}

/// Returns the epoch of every row that was written.
async fn store(
    c: &mut Client,
    rows: Vec<(String, Memory, Option<i64>)>,
) -> Result<HashMap<String, i64>, tokio_postgres::Error> {
    let tx = c.transaction().await?;
    let mut out = HashMap::new();
    let (known, new): (Vec<_>, Vec<_>) = rows.into_iter().partition(|r| r.2.is_some());
    for (rows, sql) in [
        (
            known,
            "UPDATE script_memory m SET state = v.state, seen = v.seen, scanned = v.scanned, changed_at = now()
               FROM unnest($1::text[], $2::text[], $3::text[], $4::text[], $5::bigint[]) v (script, state, seen, scanned, epoch)
              WHERE m.script = v.script AND m.epoch = v.epoch
             RETURNING m.script, m.epoch",
        ),
        (
            new,
            "INSERT INTO script_memory AS m (script, state, seen, scanned, epoch)
             SELECT script, state, seen, scanned, coalesce(epoch, (SELECT nextval('script_memory_epoch')))
               FROM unnest($1::text[], $2::text[], $3::text[], $4::text[], $5::bigint[]) v (script, state, seen, scanned, epoch)
             ON CONFLICT (script) DO UPDATE
                SET state = EXCLUDED.state, seen = EXCLUDED.seen, scanned = EXCLUDED.scanned, epoch = EXCLUDED.epoch, changed_at = now()
             RETURNING m.script, m.epoch",
        ),
    ] {
        if rows.is_empty() {
            continue;
        }
        let ids: Vec<&str> = rows.iter().map(|r| r.0.as_str()).collect();
        let states: Vec<_> = rows.iter().map(|r| r.1.state.as_deref()).collect();
        let seen: Vec<_> = rows.iter().map(|r| r.1.seen.as_deref()).collect();
        let scanned: Vec<_> = rows.iter().map(|r| r.1.scanned.as_deref()).collect();
        let epochs: Vec<_> = rows.iter().map(|r| r.2).collect();
        let done = tx.query(sql, &[&ids, &states, &seen, &scanned, &epochs]).await?;
        out.extend(done.iter().map(|r| (r.get(0), r.get(1))));
    }
    tx.commit().await?;
    Ok(out)
}

type Newer = (chrono::DateTime<chrono::Utc>, Vec<(String, Entry)>);

/// What changed since the last look. With some overlap: a row counts from the start of its
/// transaction, and may show up later.
async fn newer(
    c: &mut Client,
    since: Option<chrono::DateTime<chrono::Utc>>,
) -> Result<Newer, tokio_postgres::Error> {
    let now = c.query_one("SELECT now()", &[]).await?.get(0);
    let rows = c
        .query(
            "SELECT script, state, seen, scanned, epoch FROM script_memory
              WHERE $1::timestamptz IS NULL OR changed_at > $1::timestamptz - interval '10 s'",
            &[&since],
        )
        .await?;
    let entry = |r: &tokio_postgres::Row| Entry {
        memory: memory(r),
        epoch: Some(r.get(4)),
        ..Entry::default()
    };
    Ok((now, rows.iter().map(|r| (r.get(0), entry(r))).collect()))
}

/// The stored state of one script and when it changed.
pub async fn stored(
    conn: &str,
    script: &str,
) -> Result<Option<(Option<String>, chrono::DateTime<chrono::Utc>)>, tokio_postgres::Error> {
    let c = connect(conn).await?;
    let row = c
        .query_opt(
            "SELECT state, changed_at FROM script_memory WHERE script = $1",
            &[&script],
        )
        .await?;
    Ok(row.map(|r| (r.get(0), r.get(1))))
}

#[cfg(test)]
mod tests;
