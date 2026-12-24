//! Procedures that start by themselves, on the active server of the node with the database.
//!
//! * The values are read when it starts, so what the database gets belongs to that moment,
//!   also when it has to wait. All runs for one database go in the order in which they
//!   started.
//! * Without a connection a run is tried again until it reaches the database. Once it did, it
//!   is never sent again. A run on an interval is not kept: the next one comes soon.
//! * What was handled last is kept with the memory of the scripts, so a change during a
//!   switch-over still starts it afterwards, and once. The first value ever starts nothing.

use super::{fill, note, run, Answer, Call, Failure, Procedure};
use crate::api::{Live, ObjectInfo};
use axum::http::StatusCode;
use chrono::Utc;
use chrono_tz::Tz;
use serde_json::{json, Value as Json};
use skipper_analytics::{Formula, Series};
use skipper_core::Sample;
use skipper_fetch::plain;
use skipper_model::procedure::{condition, time_of_day, Name, Typed, When};
use skipper_monitor::{Event, Severity};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{broadcast, mpsc, watch};
use tokio::task::JoinHandle;
use tokio::time::Instant;
use tracing::{info, warn};

/// Who runs it, in the audit trail.
pub const BY: &str = "skipper-runtime";
/// Runs that wait for one database.
const MOST: usize = 1000;
/// A time of day that passed while no server ran is still done this much later.
const LATE_S: i64 = 3600;
/// Kept for a run that has still to be done: no value looks like this.
const OPEN: &str = "?";
/// Just after a start not every tag has its first value.
const VALUES_WITHIN: Duration = Duration::from_secs(10);
const RETRY: (Duration, Duration) = (Duration::from_secs(2), Duration::from_secs(60));
const RETRY_LOGIN: (Duration, Duration) = (Duration::from_secs(60), Duration::from_secs(600));

enum Trigger {
    Change(String),
    True(Formula),
    Interval(Duration),
    /// Seconds since midnight.
    Daily(i64),
}

/// One start for one object.
struct Entry {
    /// Its name in the memory.
    id: String,
    procedure: Arc<Procedure>,
    object: Option<String>,
    trigger: Trigger,
    wait: Duration,
    values: BTreeMap<String, Json>,
    /// A run on an interval is on its way.
    busy: AtomicBool,
}

/// A run that has to be done.
struct Job {
    entry: Arc<Entry>,
    call: Call,
    filled: Result<(), Failure>,
    why: String,
    /// To remember when it is done.
    seen: Option<String>,
}

pub struct Starts {
    stop: watch::Sender<bool>,
    tasks: Vec<JoinHandle<()>>,
    live: Arc<Live>,
    ids: Vec<String>,
}

impl Starts {
    /// `None` when there is nothing that starts by itself.
    pub fn spawn(live: &Arc<Live>, objects: &[ObjectInfo], tz: Tz) -> Option<Starts> {
        if live.simulation {
            return None;
        }
        let entries = entries(live, objects);
        if entries.is_empty() {
            return None;
        }
        info!(
            starts = entries.len(),
            "procedures that start by themselves"
        );
        let (stop, stopped) = watch::channel(false);
        let mut queues: HashMap<String, mpsc::Sender<Job>> = HashMap::new();
        let mut tasks = Vec::new();
        for e in &entries {
            let device = &e.procedure.device;
            if !queues.contains_key(device) {
                let (tx, rx) = mpsc::channel(MOST);
                queues.insert(device.clone(), tx);
                tasks.push(tokio::spawn(work(live.clone(), rx, stopped.clone())));
            }
        }
        let remembers = |e: &&Arc<Entry>| !matches!(e.trigger, Trigger::Interval(_));
        let ids = entries.iter().filter(remembers).map(|e| e.id.clone());
        let ids: Vec<String> = ids.collect();
        let w = Watcher {
            live: live.clone(),
            tz,
            queues,
            seen: vec![None; entries.len()],
            entries,
            stop: stopped,
        };
        tasks.push(tokio::spawn(w.run(ids.clone())));
        Some(Starts {
            stop,
            tasks,
            live: live.clone(),
            ids,
        })
    }

    /// A run that the database already has goes on by itself.
    pub async fn stop(self) {
        let _ = self.stop.send(true);
        for t in self.tasks {
            let _ = t.await;
        }
        self.live.script_memory.release(&self.ids).await;
    }
}

fn entries(live: &Live, objects: &[ObjectInfo]) -> Vec<Arc<Entry>> {
    // With several nodes: only objects with tags on this one.
    let here: HashSet<String> = match live.tags.read() {
        Ok(t) => t
            .keys()
            .filter_map(|t| Some(t.split_once('.')?.0.to_string()))
            .collect(),
        Err(_) => return Vec::new(),
    };
    let mut out = Vec::new();
    // Another node may still use the database: then it starts them.
    let in_use = |p: &Arc<Procedure>| live.drivers.read().is_ok_and(|d| d.contains_key(&p.device));
    for p in live.procedures.all().into_iter().filter(in_use) {
        for s in &p.run.start {
            let wanted = s.object.trim();
            let who: Vec<Option<String>> = if wanted.is_empty() {
                vec![None]
            } else if objects.iter().any(|o| o.name == wanted) {
                vec![Some(wanted.to_string())]
            } else {
                let of = |o: &&ObjectInfo| {
                    o.templates.iter().any(|t| t == wanted) && here.contains(&o.name)
                };
                objects
                    .iter()
                    .filter(of)
                    .map(|o| Some(o.name.clone()))
                    .collect()
            };
            if who.is_empty() {
                warn!(procedure = %p.name, "starts for `{wanted}`, but there is no such object or template on this server");
            }
            for object in who {
                let trigger = match &s.when {
                    When::Change { tag } => {
                        let name = Name::parse(tag.trim());
                        let tag = name.and_then(|n| n.tag(object.as_deref()));
                        tag.map(Trigger::Change).ok_or("no tag".to_string())
                    }
                    When::True { condition: c } => {
                        condition(c, object.as_deref()).map(Trigger::True)
                    }
                    When::Interval { every_s } => {
                        let every = Duration::from_secs(u64::from(*every_s).max(1));
                        Ok(Trigger::Interval(every))
                    }
                    When::Daily { at } => time_of_day(at)
                        .map(|t| Trigger::Daily(t.into()))
                        .ok_or("no time".to_string()),
                };
                let trigger = match trigger {
                    Ok(t) => t,
                    Err(e) => {
                        warn!(procedure = %p.name, error = %e, "does not start by itself");
                        continue;
                    }
                };
                let known = |t: &String| live.tags.read().is_ok_and(|k| k.contains_key(t));
                let tags: Vec<&String> = match &trigger {
                    Trigger::Change(t) => vec![t],
                    Trigger::True(f) => f.tags().iter().collect(),
                    _ => Vec::new(),
                };
                if let Some(t) = tags.into_iter().find(|t| !known(t)) {
                    warn!(procedure = %p.name, tag = %t, "does not start by itself: no such tag on this server");
                    continue;
                }
                let what = match &trigger {
                    Trigger::Change(t) => format!("change {t}"),
                    Trigger::True(f) => format!("true {}", f.source()),
                    Trigger::Interval(d) => format!("every {} s", d.as_secs()),
                    Trigger::Daily(s) => format!("daily {s}"),
                };
                let own = |v: &String| typed(v, object.as_deref());
                out.push(Arc::new(Entry {
                    id: format!(
                        "procedure:{}:{what}:{}",
                        p.name,
                        object.as_deref().unwrap_or_default()
                    ),
                    values: s.values.iter().map(|(k, v)| (k.clone(), own(v))).collect(),
                    procedure: p.clone(),
                    trigger,
                    wait: Duration::from_millis(s.wait_ms.into()),
                    object,
                    busy: AtomicBool::new(false),
                }));
            }
        }
    }
    out
}

struct Watcher {
    live: Arc<Live>,
    tz: Tz,
    /// Per database.
    queues: HashMap<String, mpsc::Sender<Job>>,
    entries: Vec<Arc<Entry>>,
    /// Last value, outcome or day that was handled, per entry.
    seen: Vec<Option<String>>,
    stop: watch::Receiver<bool>,
}

/// What an engineer typed for a name that has to be given.
pub fn typed(text: &str, object: Option<&str>) -> Json {
    match Typed::parse(text) {
        Typed::Value(v) => v,
        Typed::From(p) => match p.name.tag(object) {
            Some(t) => json!({ "tag": t }),
            None => json!(object),
        },
    }
}

fn good(s: &Sample) -> Option<Json> {
    plain(s.value.as_ref().filter(|_| s.quality.is_good())?)
}

impl Watcher {
    async fn run(mut self, ids: Vec<String>) {
        let mut stop = self.stop.clone();
        tokio::select! {
            () = self.live.script_memory.take(&ids) => {}
            _ = stop.changed() => return,
        }
        for (i, e) in self.entries.iter().enumerate() {
            self.seen[i] = self.live.script_memory.get(&e.id).seen;
        }
        let mut by_tag: HashMap<String, Vec<usize>> = HashMap::new();
        let mut timers: Vec<(usize, Duration, Instant)> = Vec::new();
        for (i, e) in self.entries.iter().enumerate() {
            match &e.trigger {
                Trigger::Change(t) => by_tag.entry(t.clone()).or_default().push(i),
                Trigger::True(f) => {
                    for t in f.tags() {
                        by_tag.entry(t.clone()).or_default().push(i);
                    }
                }
                Trigger::Interval(d) => timers.push((i, *d, Instant::now() + *d)),
                Trigger::Daily(_) => {}
            }
        }
        // Subscribe before looking, so that no change falls between the two.
        let mut rx = self.live.tx.subscribe();
        self.look(0..self.entries.len());
        let mut clock = tokio::time::interval(Duration::from_secs(1));
        clock.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            let next = timers.iter().map(|t| t.2).min();
            let next = next.unwrap_or_else(|| Instant::now() + Duration::from_secs(3600));
            tokio::select! {
                _ = stop.changed() => return,
                _ = clock.tick() => self.days(),
                () = tokio::time::sleep_until(next) => {
                    let now = Instant::now();
                    for (i, every, due) in &mut timers {
                        if *due <= now {
                            *due = (*due + *every).max(now);
                            let e = &self.entries[*i];
                            // Slower than its interval: skip, never pile up.
                            if !e.busy.swap(true, Relaxed) {
                                self.fire(*i, format!("every {} s", every.as_secs()), None, None);
                            }
                        }
                    }
                }
                batch = rx.recv() => match batch {
                    Ok(b) => {
                        for u in b.iter() {
                            for i in by_tag.get(u.tag.as_ref()).cloned().unwrap_or_default() {
                                // From the update itself: two changes can be in the queue.
                                if matches!(self.entries[i].trigger, Trigger::Change(_)) {
                                    self.changed(i, &u.sample);
                                } else {
                                    self.look([i]);
                                }
                            }
                        }
                    }
                    Err(broadcast::error::RecvError::Lagged(n)) => {
                        warn!(missed = n, "starting procedures lagged behind the changes; looking at the current values");
                        self.look(0..self.entries.len());
                    }
                    Err(broadcast::error::RecvError::Closed) => return,
                },
            }
        }
    }

    /// Compare with the current values.
    fn look(&mut self, which: impl IntoIterator<Item = usize>) {
        for i in which {
            let e = self.entries[i].clone();
            let now = |t: &str| self.live.values.read().ok()?.get(t).cloned();
            match &e.trigger {
                Trigger::Change(t) => {
                    if let Some(s) = now(t) {
                        self.changed(i, &s);
                    }
                }
                Trigger::True(f) => {
                    let at = Utc::now().timestamp_micros();
                    let one = |t: &String| {
                        let mut s = Series::default();
                        let good = now(t).filter(|s| s.quality.is_good());
                        s.push(at, good.and_then(|s| s.value?.as_f64()));
                        s
                    };
                    let series: Vec<Series> = f.tags().iter().map(one).collect();
                    let known = f.eval(at, self.tz, &series.iter().collect::<Vec<_>>());
                    let Some(v) = known.value else { continue };
                    let is = if v != 0.0 { "true" } else { "false" };
                    let was = self.seen[i].replace(is.into());
                    if was.as_deref() == Some(is) {
                        continue;
                    }
                    if is == "true" && was.is_some() {
                        self.fire(i, format!("{} is true", f.source()), Some(is.into()), None);
                    } else {
                        self.live.script_memory.ran(&e.id, None, Some(is.into()));
                    }
                }
                _ => {}
            }
        }
    }

    fn changed(&mut self, i: usize, s: &Sample) {
        let Some(value) = good(s) else { return };
        let now = value.to_string();
        let was = self.seen[i].replace(now.clone());
        if was.as_ref() == Some(&now) {
            return;
        }
        let e = self.entries[i].clone();
        let Trigger::Change(tag) = &e.trigger else {
            return;
        };
        if was.is_some() {
            let why = format!("change of {tag} to {now}");
            self.fire(i, why, Some(now), Some((tag, value)));
        } else {
            self.live.script_memory.ran(&e.id, None, Some(now));
        }
    }

    fn days(&mut self) {
        let now = Utc::now().with_timezone(&self.tz);
        let today = now.date_naive().to_string();
        let second = i64::from(chrono::Timelike::num_seconds_from_midnight(&now));
        for i in 0..self.entries.len() {
            let Trigger::Daily(at) = self.entries[i].trigger else {
                continue;
            };
            if second < at || self.seen[i].as_ref() == Some(&today) {
                continue;
            }
            let first = self.seen[i].replace(today.clone()).is_none();
            // New today, or no server ran for a long time: from the next day on.
            if second - at > if first { 1 } else { LATE_S } {
                let id = &self.entries[i].id;
                self.live.script_memory.ran(id, None, Some(today.clone()));
                continue;
            }
            let why = format!("time {:02}:{:02}", at / 3600, at % 3600 / 60);
            self.fire(i, why, Some(today.clone()), None);
        }
    }

    /// `changed`: the tag that changed, with its new value. By now it can have another one.
    fn fire(&self, i: usize, why: String, seen: Option<String>, changed: Option<(&str, Json)>) {
        let entry = self.entries[i].clone();
        let Some(queue) = self.queues.get(&entry.procedure.device).cloned() else {
            return;
        };
        let live = self.live.clone();
        let mut values = entry.values.clone();
        if let Some((tag, new)) = changed.filter(|_| entry.wait.is_zero()) {
            for v in values.values_mut() {
                if v.get("tag").and_then(Json::as_str) == Some(tag) {
                    *v = new.clone();
                }
            }
            for p in entry.procedure.params() {
                if p.name.tag(entry.object.as_deref()).as_deref() == Some(tag) {
                    values.insert(p.name.to_string(), new.clone());
                }
            }
        }
        let make = move || {
            let mut call = Call {
                procedure: entry.procedure.name.clone(),
                object: entry.object.clone(),
                values,
                by: BY.into(),
            };
            let filled = fill(
                &live,
                &entry.procedure.name,
                &entry.procedure.params(),
                &mut call,
            );
            let job = Job {
                entry,
                call,
                filled,
                why,
                seen,
            };
            if let Err(e) = queue.try_send(job) {
                let job = e.into_inner();
                job.entry.busy.store(false, Relaxed);
                crate::monitor::emit(
                    Event::new(
                        format!("procedure:{}", job.call.procedure),
                        "procedure_lost",
                        Severity::Error,
                        format!("{} was not run: {MOST} runs are waiting already", job.call.procedure),
                    )
                    .cause("database")
                    .object(job.call.object.as_deref().unwrap_or(&job.call.procedure))
                    .params(json!({ "procedure": job.call.procedure, "trigger": job.why, "most": MOST }))
                    .repeats(format!("procedure_lost:{}", job.call.procedure)),
                );
            }
        };
        let wait = self.entries[i].wait;
        if wait.is_zero() {
            return make();
        }
        let mut stop = self.stop.clone();
        tokio::spawn(async move {
            tokio::select! {
                () = tokio::time::sleep(wait) => make(),
                _ = stop.changed() => {}
            }
        });
    }
}

/// Do the runs for one database one after the other.
async fn work(live: Arc<Live>, mut jobs: mpsc::Receiver<Job>, mut stop: watch::Receiver<bool>) {
    loop {
        let job = tokio::select! {
            j = jobs.recv() => match j {
                Some(j) => j,
                None => return,
            },
            _ = stop.changed() => return,
        };
        let entry = job.entry.clone();
        let done = one(&live, job, &mut stop).await;
        entry.busy.store(false, Relaxed);
        if !done {
            return;
        }
    }
}

/// `false`: this server stops.
async fn one(live: &Arc<Live>, job: Job, stop: &mut watch::Receiver<bool>) -> bool {
    let Job {
        entry,
        mut call,
        mut filled,
        why,
        seen,
    } = job;
    let until = Instant::now() + VALUES_WITHIN;
    while filled.as_ref().is_err_and(|f| f.again) && Instant::now() < until {
        tokio::select! {
            () = tokio::time::sleep(Duration::from_millis(250)) => {}
            _ = stop.changed() => return false,
        }
        let p = &entry.procedure;
        filled = fill(live, &p.name, &p.params(), &mut call);
    }
    let remember = |s: &Option<String>| {
        if s.is_some() {
            live.script_memory.ran(&entry.id, None, s.clone());
        }
    };
    // Before it is sent: when this server fails now, another one must not send it as well.
    remember(&seen);
    if let Err(f) = filled {
        note(live, &call, &Err(f), &why).await;
        return true;
    }
    let mut failures = 0u32;
    loop {
        // On its own, because it goes on when this server stops, and must be written down.
        let (l, mut c, w) = (live.clone(), call.clone(), why.clone());
        let again = move |f: &Failure| f.again || f.status == StatusCode::SERVICE_UNAVAILABLE;
        let running = tokio::spawn(async move {
            let r: Result<Answer, Failure> = run(&l, &mut c).await;
            let retry = r.as_ref().err().filter(|f| again(f)).cloned();
            if retry.is_none() || failures == 0 {
                note(&l, &c, &r, &w).await;
            }
            retry
        });
        let retry = tokio::select! {
            r = running => r.ok().flatten(),
            _ = stop.changed() => return false,
        };
        let Some(f) = retry else {
            if failures > 0 {
                remember(&seen);
                info!(procedure = %call.procedure, "run after all");
            }
            return true;
        };
        if matches!(entry.trigger, Trigger::Interval(_)) {
            return true;
        }
        remember(&seen.as_ref().map(|_| OPEN.to_string()));
        let (first, most) = if f.login { RETRY_LOGIN } else { RETRY };
        let wait = first.saturating_mul(1 << failures.min(10)).min(most);
        failures += 1;
        tokio::select! {
            () = tokio::time::sleep(wait) => {}
            _ = stop.changed() => return false,
        }
    }
}
