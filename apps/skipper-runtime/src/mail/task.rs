//! The task on the active server that watches the alarms and sends the mails.
//!
//! What was mailed and what still has to go is in the history database (`mail_told`,
//! `mail_out`), under the name of the node. So after a restart, or when the other server of
//! the pair takes over, nobody gets the same alarm twice and no mail is lost.

use super::send::Sender;
use super::text::compose;
use super::watch::{Event, Seen, Told, ToldKey, Topic, Watch};
use super::{periods, Loaded, Server};
use crate::api::{ApiState, Live};
use crate::i18n::Texts;
use anyhow::Result;
use chrono::{DateTime, Utc};
use skipper_audit::{AuditEvent, Category};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::broadcast::error::RecvError;
use tokio_postgres::Client;
use tracing::{info, warn};

const TICK: Duration = Duration::from_secs(2);
/// After this an alarm is no longer news.
const GIVE_UP: chrono::Duration = chrono::Duration::hours(24);
const KEEP_DAYS: i32 = 90;
/// After a restore, a deploy or a switchover the alarm list is not complete at once: an alarm
/// that is missing for a moment is not over.
const SETTLE: Duration = Duration::from_secs(10);
/// Events that wait until this server may send, so that a takeover is mailed too.
const MAX_EARLY: usize = 200;
/// How often to look for events; their duration is in minutes.
const PERIODS: Duration = Duration::from_secs(10);

/// A mail to one address. One per address, so that a wrong one does not stop the others.
struct Out {
    /// In `mail_out`; none when the database was down.
    id: Option<i64>,
    rule: String,
    to: String,
    subject: String,
    text: String,
    html: String,
    made: DateTime<Utc>,
    tries: i32,
    next: DateTime<Utc>,
}

/// What Skipper itself reports, as far as a mail can be about it.
fn event(e: &AuditEvent) -> Option<Event> {
    let (topic, code, good) = match (e.category, e.action.as_str()) {
        (Category::System, "plc_disconnected") => (Topic::Plc, "plc_disconnected", false),
        (Category::System, "plc_connected") => (Topic::Plc, "plc_connected", true),
        (Category::System, "became_active") => (Topic::Takeover, "became_active", false),
        (Category::Script, "error") => (Topic::Script, "script_error", false),
        (Category::Script, "compile_error") => (Topic::Script, "script_error", false),
        (Category::Script, "host_restart") => (Topic::Script, "script_restart", false),
        _ => return None,
    };
    let object = match topic {
        Topic::Takeover => e.station.clone(),
        _ => e.object.clone().or_else(|| e.station.clone()),
    };
    Some(Event {
        ts: e.ts,
        topic,
        code,
        object: object.unwrap_or_default(),
        detail: e
            .outcome
            .strip_prefix("failure: ")
            .unwrap_or_default()
            .to_string(),
        good,
    })
}

pub(super) fn epoch(live: &Live) -> Option<u64> {
    live.alarms.lock().ok().map(|e| e.epoch())
}

/// The alarm list, if it was not replaced since `epoch`.
fn seen(live: &Live, epoch: Option<u64>) -> Option<Vec<Seen>> {
    let e = live.alarms.lock().ok()?;
    if Some(e.epoch()) != epoch {
        return None;
    }
    let list = e
        .states()
        .map(|s| {
            let key = (s.tag.clone(), s.alarm.clone());
            Seen {
                shelved: e.shelf(&key).is_some(),
                key,
                phase: s.phase,
                priority: s.priority,
                message: s.message.clone(),
                messages: s.message_i18n.clone(),
                raised_at: s.raised_at,
                changed_at: s.changed_at,
            }
        })
        .collect();
    Some(list)
}

async fn connect(st: &ApiState) -> Result<Client> {
    let mut c = skipper_historian::connect(&st.historian_conn).await?;
    super::migrate_history(&mut c).await?;
    Ok(c)
}

#[derive(Default)]
pub(super) struct Mailer {
    watch: Watch,
    queue: Vec<Out>,
    /// Not in the database yet.
    unsaved: Vec<(ToldKey, Option<Told>)>,
    unsaved_periods: Vec<periods::Told>,
    periods_at: Option<tokio::time::Instant>,
    client: Option<Client>,
    /// The last mail failed: say so once.
    failing: bool,
    /// Why the password for the mail server cannot be used.
    problem: Option<String>,
}

impl Mailer {
    async fn db(&mut self, st: &ApiState) -> Result<&mut Client> {
        let c = match self.client.take().filter(|c| !c.is_closed()) {
            Some(c) => c,
            None => connect(st).await?,
        };
        Ok(self.client.insert(c))
    }

    /// Go on where this node, or its partner, was.
    pub(super) async fn load(&mut self, st: &ApiState) -> Result<()> {
        let node = st.node.clone();
        let c = self.db(st).await?;
        let told = c
            .query(
                "SELECT rule, tag, alarm, raised_at, priority, message, over FROM mail_told WHERE node = $1",
                &[&node],
            )
            .await?;
        let out = c
            .query(
                "SELECT id, rule, recipient, subject, body, html, made_at, tries
                   FROM mail_out WHERE node = $1 AND state = 'queued' ORDER BY id",
                &[&node],
            )
            .await?;
        c.execute(
            "DELETE FROM mail_out WHERE made_at < now() - make_interval(days => $1)",
            &[&KEEP_DAYS],
        )
        .await?;
        c.execute(
            "DELETE FROM mail_event WHERE at < now() - make_interval(days => $1)",
            &[&KEEP_DAYS],
        )
        .await?;
        for r in &told {
            let tag: &str = r.get(1);
            let told = Told {
                raised_at: r.get(3),
                priority: u16::try_from(r.get::<_, i16>(4)).unwrap_or(1),
                message: r.get(5),
                over: r.get(6),
            };
            let key = (r.get(0), (Arc::from(tag), r.get(2)));
            self.watch.told.insert(key, told);
        }
        self.queue.extend(out.iter().map(|r| Out {
            id: Some(r.get(0)),
            rule: r.get(1),
            to: r.get(2),
            subject: r.get(3),
            text: r.get(4),
            html: r.get(5),
            made: r.get(6),
            tries: r.get(7),
            next: Utc::now(),
        }));
        Ok(())
    }

    /// Store new mails together with what they are about, in one transaction.
    pub(super) async fn save(&mut self, st: &ApiState) -> Result<()> {
        if self.unsaved.is_empty()
            && self.unsaved_periods.is_empty()
            && self.queue.iter().all(|m| m.id.is_some())
        {
            return Ok(());
        }
        let mut c = match self.client.take().filter(|c| !c.is_closed()) {
            Some(c) => c,
            None => connect(st).await?,
        };
        let tx = c.transaction().await?;
        let mut ids = Vec::new();
        for (i, m) in self
            .queue
            .iter()
            .enumerate()
            .filter(|(_, m)| m.id.is_none())
        {
            let r = tx
                .query_one(
                    "INSERT INTO mail_out (node, rule, recipient, subject, body, html, made_at, tries)
                     VALUES ($1, $2, $3, $4, $5, $6, $7, $8) RETURNING id",
                    &[
                        &st.node, &m.rule, &m.to, &m.subject, &m.text, &m.html, &m.made, &m.tries,
                    ],
                )
                .await?;
            ids.push((i, r.get::<_, i64>(0)));
        }
        for ((rule, (tag, alarm)), told) in &self.unsaved {
            tx.execute(
                "DELETE FROM mail_told WHERE node = $1 AND rule = $2 AND tag = $3 AND alarm = $4",
                &[&st.node, rule, &tag.as_ref(), alarm],
            )
            .await?;
            if let Some(t) = told {
                let priority = i16::try_from(t.priority).unwrap_or(i16::MAX);
                tx.execute(
                    "INSERT INTO mail_told (node, rule, tag, alarm, raised_at, priority, message, over)
                     VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
                    &[
                        &st.node, rule, &tag.as_ref(), alarm, &t.raised_at, &priority, &t.message,
                        &t.over,
                    ],
                )
                .await?;
            }
        }
        periods::save(&tx, &self.unsaved_periods).await?;
        tx.commit().await?;
        for (i, id) in ids {
            self.queue[i].id = Some(id);
        }
        self.unsaved.clear();
        self.unsaved_periods.clear();
        self.client = Some(c);
        Ok(())
    }

    /// Look up the events that there is something to mail about.
    pub(super) async fn look_up(&mut self, st: &ApiState, set: &Loaded, server: &Server) {
        // What was mailed must be stored first, or it would be found again.
        if !self.unsaved_periods.is_empty()
            || self.periods_at.is_some_and(|t| t.elapsed() < PERIODS)
        {
            return;
        }
        self.periods_at = Some(tokio::time::Instant::now());
        self.watch.periods.clear();
        let Some(asked) = periods::asked(&set.rules) else {
            return;
        };
        // Only the server that calculates a condition has the tag.
        let own = st.live.tags.read().ok().map(|tags| {
            tags.values()
                .filter(|t| t.device == skipper_model::calc::DEVICE)
                .filter(|t| asked.is_empty() || asked.contains(t.name.as_str()))
                .map(|t| {
                    let about = (t.description.clone(), t.description_i18n.clone());
                    (t.name.clone(), about)
                })
                .collect()
        });
        let Some(own) = own else { return };
        let found = async {
            let c = self.db(st).await?;
            anyhow::Ok(periods::read(c, &set.rules, &own, Utc::now(), server.zone()).await?)
        };
        match found.await {
            Ok(p) => self.watch.periods = p,
            Err(e) => tracing::debug!(error = %e, "events for the mails not read"),
        }
    }

    pub(super) fn look(
        &mut self,
        st: &ApiState,
        set: &Loaded,
        server: &Server,
        epoch: Option<u64>,
    ) {
        let Some(mut list) = seen(&st.live, epoch) else {
            return;
        };
        // One server mails the system alarms: the one that evaluates them.
        if crate::monitor::alarms::leader() {
            list.extend(crate::monitor::alarms::states().into_iter().map(|s| Seen {
                key: (s.tag.clone(), s.alarm.clone()),
                shelved: false,
                phase: s.phase,
                priority: s.priority,
                message: s.message,
                messages: s.message_i18n,
                raised_at: s.raised_at,
                changed_at: s.changed_at,
            }));
        }
        let now = Utc::now();
        let zone = server.zone();
        let places = st.live.alarm_feed.places();
        let tags = st.live.tags.read().ok();
        let known = |tag: &str| {
            let t = tags.as_ref().and_then(|t| t.get(tag));
            t.is_some_and(|t| !t.alarms.is_empty()) || crate::monitor::alarms::is_system(tag)
        };
        let below = |tag: &str, object: &str| places.is_below(tag, object);
        let news = self.watch.step(now, zone, &set.rules, &list, known, below);
        let place = st.environments.id().map(|_| st.environments.name());
        for (id, news) in news {
            let Some(rule) = set.rules.iter().find(|r| r.id == id) else {
                continue;
            };
            let texts = Texts::new(&st.i18n, &rule.lang);
            let m = compose(&texts, rule, &news, zone, place.as_deref(), &server.url);
            self.queue.extend(rule.to.iter().map(|to| Out {
                id: None,
                rule: rule.name.clone(),
                to: to.clone(),
                subject: m.subject.clone(),
                text: m.text.clone(),
                html: m.html.clone(),
                made: now,
                tries: 0,
                next: now,
            }));
        }
        self.unsaved.extend(self.watch.take_changes());
        self.unsaved_periods.extend(self.watch.take_periods());
    }

    pub(super) async fn send(&mut self, st: &ApiState, server: &Server, password: &str) {
        let now = Utc::now();
        if !self.queue.iter().any(|m| m.next <= now) {
            return;
        }
        let sender = match &self.problem {
            None => Sender::new(server, password),
            Some(e) => Err(format!("password: {e}")),
        };
        let mut reached = true;
        let mut left = Vec::new();
        for mut m in std::mem::take(&mut self.queue) {
            if m.next > now || !reached {
                left.push(m);
                continue;
            }
            let r = match &sender {
                Ok(s) => s.send(&m.to, &m.subject, &m.text, &m.html).await,
                Err(e) => Err(super::send::Failure {
                    error: e.clone(),
                    answered: false,
                }),
            };
            m.tries += 1;
            let (state, error) = match r {
                Ok(()) => {
                    self.failing = false;
                    ("sent", None)
                }
                Err(f) => {
                    reached = f.answered;
                    let over = Utc::now() - m.made > GIVE_UP;
                    if !std::mem::replace(&mut self.failing, true) || over {
                        warn!(to = %m.to, error = %f.error, "mail not sent");
                        let e = AuditEvent::new(Category::System, "mail_failed", "skipper-runtime")
                            .object(m.to.clone())
                            .failed(&f.error);
                        st.audit.record(e).await;
                    }
                    (if over { "failed" } else { "queued" }, Some(f.error))
                }
            };
            if let Some(id) = m.id {
                let stored = match self.db(st).await {
                    Ok(c) => c
                        .execute(
                            "UPDATE mail_out SET state = $2, tries = $3, error = $4,
                                    sent_at = CASE WHEN $2 = 'sent' THEN now() END
                              WHERE id = $1",
                            &[&id, &state, &m.tries, &error],
                        )
                        .await
                        .map(|_| ())
                        .map_err(anyhow::Error::from),
                    Err(e) => Err(e),
                };
                if let Err(e) = stored {
                    warn!(error = %e, "state of a mail not stored");
                }
            }
            if state == "queued" {
                // 30 s, 1 min, 2 min, ... at most half an hour.
                let wait = 30 * 2_i64.pow(m.tries.clamp(1, 7) as u32 - 1);
                m.next = Utc::now() + chrono::Duration::seconds(wait.min(1800));
                left.push(m);
            }
        }
        self.queue = left;
    }
}

pub fn spawn(st: Arc<ApiState>) {
    // A screen server shows the alarms of all nodes; the nodes send the mails themselves.
    if st.config_conn.is_none() || st.live.screen.get().is_some() {
        return;
    }
    let mut events = st.audit.events.subscribe();
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(TICK);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let mut mailer: Option<Mailer> = None;
        let mut set = Loaded::default();
        let mut read_at: Option<tokio::time::Instant> = None;
        let mut warned = false;
        let mut early: Vec<Event> = Vec::new();
        let mut list = (None, tokio::time::Instant::now());
        loop {
            tokio::select! {
                r = events.recv() => {
                    match r {
                        Ok(e) => early.extend(event(&e).filter(|_| early.len() < MAX_EARLY)),
                        Err(RecvError::Lagged(_)) => {}
                        Err(RecvError::Closed) => return,
                    }
                    continue;
                }
                _ = tick.tick() => {}
            }
            if read_at.is_none_or(|t| t.elapsed() >= crate::users::REFRESH) {
                read_at = Some(tokio::time::Instant::now());
                match super::load(&st).await {
                    Ok(s) => {
                        set = s;
                        warned = false;
                    }
                    Err(e) if !warned => {
                        warn!(error = %e, "mail settings not read; the last known ones stay");
                        warned = true;
                    }
                    Err(_) => {}
                }
                // During an update the active server may be one that cannot decrypt yet.
                let sends = st.live.role.read();
                if sends.is_ok_and(|r| matches!(*r, "single" | "active")) {
                    if let Err(e) = super::protect(&st, &mut set).await {
                        warn!(error = %e, "password of the mail server not encrypted yet");
                    }
                }
            }
            let standby = st.live.role.read().is_ok_and(|r| *r == "standby");
            let Some((server, password)) =
                set.server.clone().filter(|(s, _)| s.enabled && !standby)
            else {
                mailer = None;
                let recent = Utc::now() - chrono::Duration::minutes(1);
                early.retain(|e| e.ts > recent);
                continue;
            };
            let m = match &mut mailer {
                Some(m) => m,
                None => {
                    let mut m = Mailer::default();
                    if let Err(e) = m.load(&st).await {
                        warn!(error = %e, "mails wait for the history database");
                        continue;
                    }
                    info!(waiting = m.queue.len(), "sending mails about alarms");
                    mailer.insert(m)
                }
            };
            for e in early.drain(..) {
                m.watch.event(&set.rules, &e);
            }
            let epoch = epoch(&st.live);
            if list.0 != epoch {
                list = (epoch, tokio::time::Instant::now());
            }
            if list.1.elapsed() >= SETTLE {
                m.look_up(&st, &set, &server).await;
                m.look(&st, &set, &server, epoch);
            }
            // Without the database the mails still go, from memory.
            if let Err(e) = m.save(&st).await {
                tracing::debug!(error = %e, "mails not stored");
            }
            m.problem = set.problem.clone();
            m.send(&st, &server, &password).await;
        }
    });
}
