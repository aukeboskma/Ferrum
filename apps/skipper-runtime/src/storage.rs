//! Nothing is lost when a database is down: audit events and alarm transitions
//! go to a spool on local disk (`[storage] spool_dir`) and are written later,
//! in their original order. The historian has its own spool (see
//! `skipper_historian::HistorianConfig::spool_dir`).
//!
//! Also here: rebuilding the alarm list from the journal when this node becomes
//! active (redundancy takeover or restart).

use crate::api;
use skipper_audit::{AuditEvent, AuditLog, Category};
use skipper_spool::{Spool, SpoolConfig};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tracing::{error, info, warn};

/// Events forwarded from the spool per database transaction.
const DRAIN_BATCH: usize = 500;

pub fn open_spool(dir: Option<&Path>, name: &str, max_mb: u64) -> Option<Arc<Mutex<Spool>>> {
    let dir = dir?.join(name);
    let cfg = SpoolConfig {
        max_bytes: max_mb.max(1) * 1024 * 1024,
        ..SpoolConfig::default()
    };
    match Spool::open(&dir, cfg) {
        Ok(s) => Some(Arc::new(Mutex::new(s))),
        Err(e) => {
            warn!(error = %e, dir = %dir.display(), "spool unavailable; {name} data is lost while its database is down");
            None
        }
    }
}

/// The audit trail of this server, also when its database is down now.
pub async fn open_audit(
    cfg: &crate::config::Config,
    spool_dir: Option<&Path>,
) -> anyhow::Result<(Option<Arc<AuditLog>>, Arc<Audit>)> {
    let audit_log = match &cfg.audit {
        Some(a) => {
            let conn = crate::config::expand_env(&a.conn)?;
            match AuditLog::connect(&conn).await {
                Ok(l) => Some(Arc::new(l)),
                Err(e) => {
                    // Keep going: the log reconnects by itself, and events wait in the spool.
                    error!(error = %e, "audit database unavailable at start; will keep retrying");
                    Some(Arc::new(AuditLog::lazy(&conn)))
                }
            }
        }
        None => None,
    };
    let audit = Audit::new(
        audit_log.clone(),
        open_spool(spool_dir, "audit", cfg.storage.audit_spool_max_mb),
        std::env::var("HOSTNAME").unwrap_or_else(|_| "skipper".into()),
    );
    Ok((audit_log, audit))
}

fn spool_waiting(spool: &Option<Arc<Mutex<Spool>>>) -> bool {
    spool
        .as_ref()
        .is_some_and(|s| s.lock().map(|s| !s.is_empty()).unwrap_or(false))
}

fn spool_append<T: serde::Serialize>(spool: &Arc<Mutex<Spool>>, items: &[T], what: &str) -> bool {
    match spool.lock() {
        Ok(mut s) => match s.append(items) {
            Ok(()) => true,
            Err(e) => {
                warn!(error = %e, "could not write {what} spool");
                false
            }
        },
        Err(_) => false,
    }
}

/// Audit trail with store-and-forward.
pub struct Audit {
    log: Option<Arc<AuditLog>>,
    spool: Option<Arc<Mutex<Spool>>>,
    pub station: String,
    /// Events of Skipper itself and of scripts, for [`crate::mail`].
    pub events: tokio::sync::broadcast::Sender<AuditEvent>,
}

impl Audit {
    pub fn new(
        log: Option<Arc<AuditLog>>,
        spool: Option<Arc<Mutex<Spool>>>,
        station: String,
    ) -> Arc<Audit> {
        let audit = Arc::new(Audit {
            log,
            spool,
            station,
            events: tokio::sync::broadcast::channel(256).0,
        });
        if audit.log.is_some() && audit.spool.is_some() {
            let a = audit.clone();
            tokio::spawn(async move {
                let mut tick = tokio::time::interval(Duration::from_secs(2));
                loop {
                    tick.tick().await;
                    a.drain().await;
                }
            });
        }
        audit
    }

    pub async fn record(&self, e: AuditEvent) {
        self.record_many(vec![e]).await;
    }

    /// Many events in one transaction (bulk saves).
    pub async fn record_many(&self, events: Vec<AuditEvent>) {
        let events: Vec<AuditEvent> = events
            .into_iter()
            .map(|e| e.station(self.station.clone()))
            .collect();
        for e in &events {
            if matches!(e.category, Category::System | Category::Script) {
                // Nobody listening is fine.
                let _ = self.events.send(e.clone());
            }
        }
        let Some(log) = &self.log else { return };
        if events.is_empty() {
            return;
        }
        // Keep the order: while older events wait in the spool, new ones queue behind them.
        if let Some(sp) = &self.spool {
            if spool_waiting(&self.spool) {
                if !spool_append(sp, &events, "audit") {
                    warn!(count = events.len(), "audit events lost");
                }
                return;
            }
        }
        let res = if events.len() == 1 {
            log.record(&events[0]).await.map(|_| ())
        } else {
            log.record_many(&events).await.map(|_| ())
        };
        if let Err(err) = res {
            match &self.spool {
                Some(sp) if spool_append(sp, &events, "audit") => {
                    warn!(error = %err, count = events.len(), "audit database unavailable; events spooled to disk");
                }
                _ => warn!(error = %err, count = events.len(), "could not write audit events"),
            }
        }
    }

    /// Forward spooled events, oldest first.
    async fn drain(&self) {
        let (Some(log), Some(sp)) = (&self.log, &self.spool) else {
            return;
        };
        let mut forwarded = 0usize;
        loop {
            let peeked = match sp.lock() {
                Ok(mut s) if !s.is_empty() => s.peek::<AuditEvent>(DRAIN_BATCH),
                _ => break,
            };
            let (events, pos) = match peeked {
                Ok(v) => v,
                Err(e) => {
                    warn!(error = %e, "could not read audit spool");
                    return;
                }
            };
            if !events.is_empty() {
                if let Err(e) = log.record_many(&events).await {
                    if forwarded > 0 {
                        info!(forwarded, "audit spool partly forwarded");
                    }
                    tracing::debug!(error = %e, "audit database still unavailable");
                    return;
                }
                forwarded += events.len();
            }
            if let Ok(mut s) = sp.lock() {
                if let Err(e) = s.commit(pos) {
                    warn!(error = %e, "could not update audit spool cursor");
                    return;
                }
            }
        }
        if forwarded > 0 {
            info!(
                forwarded,
                "spooled audit events written to the audit database"
            );
        }
    }
}

/// Store alarm transitions in the journal (historian database), with store-and-forward.
pub fn spawn_alarm_journal(
    live: &Arc<api::Live>,
    conn: String,
    spool: Option<Arc<Mutex<Spool>>>,
    node: String,
) {
    let mut rx = live.alarm_tx.subscribe();
    tokio::spawn(async move {
        let mut client: Option<tokio_postgres::Client> = None;
        let mut tick = tokio::time::interval(Duration::from_secs(5));
        loop {
            let batch: Option<Arc<Vec<skipper_alarms::Transition>>> = tokio::select! {
                r = rx.recv() => match r {
                    Ok(b) => Some(b),
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(n)) => {
                        warn!(missed = n, "alarm journal lagged; transitions not stored");
                        continue;
                    }
                    Err(_) => return,
                },
                _ = tick.tick() => None,
            };
            if let Some(b) = &batch {
                for t in b.iter() {
                    info!(tag = %t.tag, alarm = %t.alarm, event = t.event.as_str(), priority = t.priority, "alarm");
                }
            }
            let waiting = spool_waiting(&spool);
            if batch.is_none() && !waiting {
                continue;
            }
            if client.as_ref().is_none_or(|c| c.is_closed()) {
                client = connect_journal(&conn).await;
            }
            // Older transitions first.
            if waiting {
                if let (Some(c), Some(sp)) = (client.as_mut(), &spool) {
                    drain_journal(c, sp, &node).await;
                }
            }
            let Some(batch) = batch else { continue };
            let direct = !spool_waiting(&spool);
            let stored = match client.as_mut() {
                Some(c) if direct => match skipper_alarms::journal::write(c, &batch, &node).await {
                    Ok(()) => true,
                    Err(e) => {
                        warn!(error = %e, "could not store alarm transitions");
                        false
                    }
                },
                _ => false,
            };
            if !stored {
                match &spool {
                    Some(sp) if spool_append(sp, &batch, "alarm") => {}
                    _ => warn!(count = batch.len(), "alarm transitions lost"),
                }
            }
        }
    });
}

pub async fn connect_journal(conn: &str) -> Option<tokio_postgres::Client> {
    match skipper_historian::connect(conn).await {
        Ok(mut c) => match skipper_alarms::journal::migrate(&mut c).await {
            Ok(()) => Some(c),
            Err(e) => {
                warn!(error = %e, "alarm journal migration failed");
                None
            }
        },
        Err(e) => {
            warn!(error = %e, "alarm journal database unavailable");
            None
        }
    }
}

async fn drain_journal(c: &mut tokio_postgres::Client, sp: &Arc<Mutex<Spool>>, node: &str) {
    let mut forwarded = 0usize;
    loop {
        let peeked = match sp.lock() {
            Ok(mut s) if !s.is_empty() => s.peek::<skipper_alarms::Transition>(DRAIN_BATCH),
            _ => break,
        };
        let (items, pos) = match peeked {
            Ok(v) => v,
            Err(e) => {
                warn!(error = %e, "could not read alarm spool");
                return;
            }
        };
        if !items.is_empty() {
            if let Err(e) = skipper_alarms::journal::write(c, &items, node).await {
                warn!(error = %e, "could not forward spooled alarm transitions");
                return;
            }
            forwarded += items.len();
        }
        if let Ok(mut s) = sp.lock() {
            if let Err(e) = s.commit(pos) {
                warn!(error = %e, "could not update alarm spool cursor");
                return;
            }
        }
    }
    if forwarded > 0 {
        info!(
            forwarded,
            "spooled alarm transitions written to the journal"
        );
    }
}

/// The alarm list as it is in the journal, of all nodes.
#[derive(Clone)]
struct StoredAlarms {
    states: Vec<(skipper_alarms::AlarmState, Option<String>)>,
    shelves: Vec<(skipper_alarms::Shelf, Option<String>)>,
}

async fn stored_alarms(c: &tokio_postgres::Client) -> Option<StoredAlarms> {
    match (
        skipper_alarms::journal::open_alarms(c).await,
        skipper_alarms::journal::shelves(c).await,
    ) {
        (Ok(states), Ok(shelves)) => Some(StoredAlarms { states, shelves }),
        (Err(e), _) | (_, Err(e)) => {
            warn!(error = %e, "stored alarm list not read");
            None
        }
    }
}

fn restore(live: &api::Live, stored: StoredAlarms, scope: &crate::nodes::AlarmScope<'_>) {
    let states = stored
        .states
        .into_iter()
        .filter(|(s, node)| scope.takes(&s.tag, node.as_deref()))
        .map(|(s, _)| s);
    let shelves = stored
        .shelves
        .into_iter()
        .filter(|(s, node)| scope.takes(&s.tag, node.as_deref()))
        .map(|(s, _)| s);
    if let Ok(mut e) = live.alarms.lock() {
        let n = e.restore(states);
        e.restore_shelves(shelves);
        info!(alarms = n, "alarm list restored from the journal");
    }
}

/// Take over the alarm list from the journal before the drivers start, so
/// alarms that are still active are not raised again and keep their
/// acknowledgement. Best effort: without the database the list starts empty.
pub async fn restore_alarms(live: &api::Live, conn: &str, scope: &crate::nodes::AlarmScope<'_>) {
    let stored = match connect_journal(conn).await {
        Some(c) => stored_alarms(&c).await,
        None => None,
    };
    match stored {
        Some(s) => restore(live, s, scope),
        None => warn!("alarm list not restored: journal database unavailable"),
    }
}

/// [`restore_alarms`] at a switch-over. The database may have been on the same machine as the
/// server that failed: then the copy that this server kept as standby has to do.
pub async fn take_over_alarms(
    live: &api::Live,
    conn: &str,
    scope: &crate::nodes::AlarmScope<'_>,
    copy: Option<&AlarmCopy>,
) {
    let fresh = async { stored_alarms(&connect_journal(conn).await?).await };
    let fresh = tokio::time::timeout(Duration::from_secs(1), fresh).await;
    if let Ok(Some(s)) = fresh {
        return restore(live, s, scope);
    }
    match copy.and_then(|c| c.last.lock().ok()?.clone()) {
        Some(s) => {
            warn!("journal database unavailable: alarm list from a few seconds ago");
            restore(live, s, scope);
        }
        None => warn!("alarm list not restored: journal database unavailable"),
    }
}

/// The alarm list that a standby server keeps at hand.
pub struct AlarmCopy {
    last: Mutex<Option<StoredAlarms>>,
    paused: std::sync::atomic::AtomicBool,
}

impl AlarmCopy {
    pub fn spawn(conn: &str) -> Arc<AlarmCopy> {
        let copy = Arc::new(AlarmCopy {
            last: Mutex::new(None),
            paused: false.into(),
        });
        let (c, conn) = (copy.clone(), conn.to_string());
        tokio::spawn(async move {
            let mut client: Option<tokio_postgres::Client> = None;
            let mut tick = tokio::time::interval(Duration::from_secs(3));
            loop {
                tick.tick().await;
                if c.paused() {
                    client = None;
                    continue;
                }
                if client.as_ref().is_none_or(|c| c.is_closed()) {
                    client = connect_journal(&conn).await;
                }
                let Some(db) = &client else { continue };
                let stored = stored_alarms(db).await;
                if let (Some(s), false, Ok(mut last)) = (stored, c.paused(), c.last.lock()) {
                    *last = Some(s);
                }
            }
        });
        copy
    }

    fn paused(&self) -> bool {
        self.paused.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// The active server has the list itself.
    pub fn pause(&self, on: bool) {
        self.paused.store(on, std::sync::atomic::Ordering::SeqCst);
        // What was read before being active is too old for the next time.
        if let (false, Ok(mut last)) = (on, self.last.lock()) {
            *last = None;
        }
    }
}

/// A standby node no longer evaluates alarms: forget its list.
pub fn clear_alarms(live: &api::Live) {
    if let Ok(mut e) = live.alarms.lock() {
        e.clear_states();
    }
}
