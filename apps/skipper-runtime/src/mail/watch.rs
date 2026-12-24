//! Decides which alarms and system messages go in a mail, and when. No clock, database or
//! network in here: [`Watch::step`] gets the time and the alarm list, and says what to send.
//!
//! An alarm is mailed once per rule for as long as it stays in the alarm list. One that
//! comes and goes without being acknowledged keeps its place there, so it does not fill the
//! mailbox. With `cleared` in the rule it is mailed when it is over too, and again when it
//! then comes back.

use super::periods::{self, Period};
use super::Rule;
use chrono::{DateTime, Datelike, Duration, NaiveTime, Utc};
use skipper_alarms::{Key, Phase};
use std::collections::{BTreeMap, HashMap, HashSet};

/// What comes in together goes in one mail.
const TOGETHER: Duration = Duration::seconds(10);

/// An alarm in the list now.
#[derive(Debug, Clone, PartialEq)]
pub struct Seen {
    pub key: Key,
    pub phase: Phase,
    pub priority: u16,
    pub message: String,
    pub messages: skipper_core::i18n::Translations,
    pub raised_at: DateTime<Utc>,
    pub changed_at: DateTime<Utc>,
    pub shelved: bool,
}

impl Seen {
    fn active(&self) -> bool {
        self.phase != Phase::ReturnedUnacked
    }

    /// Since when it is as it is now: an alarm that came back starts again.
    fn since(&self) -> DateTime<Utc> {
        match self.phase {
            Phase::ActiveUnacked => self.changed_at,
            _ => self.raised_at,
        }
    }
}

/// An alarm that a rule has mailed.
#[derive(Debug, Clone, PartialEq)]
pub struct Told {
    pub raised_at: DateTime<Utc>,
    pub priority: u16,
    pub message: String,
    /// It was mailed that it is over.
    pub over: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Topic {
    /// Connection with a PLC lost.
    Plc,
    /// Another server took over.
    Takeover,
    /// A script failed.
    Script,
    /// System alarms: limits, VMs and services ([`crate::monitor::alarms`]).
    System,
}

/// Something that happened to Skipper itself.
#[derive(Debug, Clone, PartialEq)]
pub struct Event {
    pub ts: DateTime<Utc>,
    pub topic: Topic,
    /// `mail.event.<code>` in the catalogue.
    pub code: &'static str,
    pub object: String,
    pub detail: String,
    /// It is over; only of interest to who heard that it started.
    pub good: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Line {
    pub ts: DateTime<Utc>,
    pub key: Key,
    pub priority: u16,
    pub message: String,
    pub messages: skipper_core::i18n::Translations,
}

/// The content of one mail.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct News {
    pub raised: Vec<Line>,
    pub cleared: Vec<Line>,
    pub events: Vec<Event>,
    pub periods: Vec<Period>,
}

impl News {
    fn is_empty(&self) -> bool {
        self.raised.is_empty()
            && self.cleared.is_empty()
            && self.events.is_empty()
            && self.periods.is_empty()
    }
}

pub type ToldKey = (i64, Key);

#[derive(Default)]
pub struct Watch {
    pub told: HashMap<ToldKey, Told>,
    /// Entries of `told` that changed since [`Watch::take_changes`].
    changed: HashSet<ToldKey>,
    last_mail: HashMap<i64, DateTime<Utc>>,
    events: BTreeMap<i64, Vec<Event>>,
    /// Lost connections that a rule has mailed.
    lost: HashSet<(i64, String)>,
    /// What there is to mail about events, per rule, as last looked up.
    pub periods: BTreeMap<i64, Vec<Period>>,
    /// Events that were mailed since [`Watch::take_periods`].
    told_periods: Vec<periods::Told>,
}

/// Is `ts` at a time that the rule is for?
pub fn on_duty(rule: &Rule, ts: DateTime<Utc>, zone: chrono_tz::Tz) -> bool {
    let local = ts.with_timezone(&zone);
    let (from, till, now) = (rule.from, rule.till, local.time());
    let day = |back: i64| {
        let d = (local.date_naive() - Duration::days(back)).weekday();
        rule.days.contains(&(d.number_from_monday() as u8))
    };
    if from == till {
        day(0)
    } else if from < till {
        day(0) && now >= from && now < till
    } else {
        // Through the night: the hours after midnight belong to the day it started.
        (day(0) && now >= from) || (day(1) && now < till)
    }
}

pub fn midnight() -> NaiveTime {
    NaiveTime::MIN
}

impl Watch {
    pub fn event(&mut self, rules: &[Rule], e: &Event) {
        for r in rules
            .iter()
            .filter(|r| r.enabled && r.topics.contains(&e.topic))
        {
            let list = self.events.entry(r.id).or_default();
            if e.good {
                // Back before anybody was told: nothing to tell.
                let n = list.len();
                list.retain(|x| x.good || x.topic != e.topic || x.object != e.object);
                let unsent = list.len() != n;
                if self.lost.remove(&(r.id, e.object.clone())) && r.cleared && !unsent {
                    list.push(e.clone());
                }
            } else {
                list.push(e.clone());
            }
        }
    }

    /// `alarms`: the whole list. `known`: whether an alarm still exists on this node.
    pub fn step(
        &mut self,
        now: DateTime<Utc>,
        zone: chrono_tz::Tz,
        rules: &[Rule],
        alarms: &[Seen],
        known: impl Fn(&str) -> bool,
        below: impl Fn(&str, &str) -> bool,
    ) -> Vec<(i64, News)> {
        let list: HashMap<&Key, &Seen> = alarms.iter().map(|a| (&a.key, a)).collect();
        let mut out = Vec::new();
        let ids: HashSet<i64> = rules.iter().map(|r| r.id).collect();
        let changed = &mut self.changed;
        self.told.retain(|k, _| {
            let keep = ids.contains(&k.0) && (list.contains_key(&k.1) || known(&k.1 .0));
            if !keep {
                changed.insert(k.clone());
            }
            keep
        });
        self.events.retain(|id, _| ids.contains(id));

        for r in rules {
            if !r.enabled {
                continue;
            }
            // What is over must leave the list, also when nobody wants a mail about it.
            let gone: Vec<Key> = self
                .told
                .iter()
                .filter(|((id, k), t)| {
                    *id == r.id && (t.over || !r.cleared) && !list.contains_key(k)
                })
                .map(|((_, k), _)| k.clone())
                .collect();
            for k in gone {
                self.forget(r.id, k);
            }
            let quiet = Duration::minutes(r.every_min.into());
            if self.last_mail.get(&r.id).is_some_and(|t| now - *t < quiet) {
                continue;
            }
            let delay = Duration::minutes(r.delay_min.into());
            let due = |a: &&Seen| {
                let since = a.since();
                // System alarms go to who asked for the topic, whatever the plant objects.
                let system = crate::monitor::alarms::is_system(&a.key.0);
                let wanted = (if system {
                    r.topics.contains(&Topic::System)
                } else {
                    r.alarms
                }) && !a.shelved
                    && a.priority <= r.priority
                    && (a.active() || r.delay_min == 0)
                    && !(r.unacked && a.phase == Phase::ActiveAcked)
                    && since >= r.since
                    && now - since >= delay
                    && on_duty(r, since, zone);
                let told = self.told.get(&(r.id, a.key.clone()));
                wanted
                    && told.is_none_or(|t| t.over && a.active())
                    && (system
                        || r.objects.is_empty()
                        || r.objects.iter().any(|o| below(&a.key.0, o)))
            };
            let raised: Vec<&Seen> = alarms.iter().filter(due).collect();
            let cleared: Vec<Key> = self
                .told
                .iter()
                .filter(|((id, k), t)| {
                    let active = list.get(k).is_some_and(|a| a.active());
                    *id == r.id && r.cleared && !t.over && !active
                })
                .map(|((_, k), _)| k.clone())
                .collect();
            let events = self.events.entry(r.id).or_default();
            events.retain(|e| e.good || on_duty(r, e.ts, zone));
            let ripe = |e: &Event| {
                let wait = if e.topic == Topic::Plc && !e.good {
                    delay
                } else {
                    Duration::zero()
                };
                now - e.ts >= wait
            };
            // Wait a moment after the first one, so what belongs together comes in one mail.
            let periods = self.periods.remove(&r.id).unwrap_or_default();
            let ready = !periods.is_empty()
                || !cleared.is_empty()
                || raised
                    .iter()
                    .any(|a| now - a.since() >= delay.max(TOGETHER))
                || events.iter().any(|e| ripe(e) && now - e.ts >= TOGETHER);
            if !ready {
                continue;
            }
            let (send, later): (Vec<Event>, Vec<Event>) = events.drain(..).partition(ripe);
            *events = later;
            for e in send.iter().filter(|e| e.topic == Topic::Plc && !e.good) {
                self.lost.insert((r.id, e.object.clone()));
            }
            self.told_periods
                .extend(periods.iter().map(|p| ((r.id, p.id), periods::done(r, p))));
            let mut news = News {
                events: send,
                periods,
                ..Default::default()
            };
            for a in raised {
                let k = (r.id, a.key.clone());
                self.changed.insert(k.clone());
                let told = Told {
                    raised_at: a.since(),
                    priority: a.priority,
                    message: a.message.clone(),
                    over: false,
                };
                self.told.insert(k, told);
                news.raised.push(Line {
                    ts: a.since(),
                    key: a.key.clone(),
                    priority: a.priority,
                    message: a.message.clone(),
                    messages: a.messages.clone(),
                });
            }
            for key in cleared {
                let k = (r.id, key.clone());
                let Some(t) = self.told.get_mut(&k) else {
                    continue;
                };
                t.over = true;
                let a = list.get(&key);
                news.cleared.push(Line {
                    ts: a.map_or(now, |a| a.changed_at),
                    priority: t.priority,
                    message: t.message.clone(),
                    messages: a.map(|a| a.messages.clone()).unwrap_or_default(),
                    key: key.clone(),
                });
                self.changed.insert(k);
                if a.is_none() {
                    self.forget(r.id, key);
                }
            }
            if news.is_empty() {
                continue;
            }
            for l in [&mut news.raised, &mut news.cleared] {
                l.sort_by(|a, b| a.priority.cmp(&b.priority).then(a.ts.cmp(&b.ts)));
            }
            self.last_mail.insert(r.id, now);
            out.push((r.id, news));
        }
        out
    }

    fn forget(&mut self, rule: i64, key: Key) {
        let k = (rule, key);
        self.told.remove(&k);
        self.changed.insert(k);
    }

    pub fn take_periods(&mut self) -> Vec<periods::Told> {
        std::mem::take(&mut self.told_periods)
    }

    /// What to store: the entry, or `None` when it is gone.
    pub fn take_changes(&mut self) -> Vec<(ToldKey, Option<Told>)> {
        let changed = std::mem::take(&mut self.changed);
        changed
            .into_iter()
            .map(|k| {
                let t = self.told.get(&k).cloned();
                (k, t)
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    const ZONE: chrono_tz::Tz = chrono_tz::Europe::Amsterdam;

    fn at(minute: i64) -> DateTime<Utc> {
        // Monday 09:00 in Amsterdam.
        DateTime::from_timestamp(1_798_444_800, 0).unwrap_or_default() + Duration::minutes(minute)
    }

    fn rule() -> Rule {
        Rule {
            id: 1,
            name: "duty".into(),
            to: vec!["duty@example.com".into()],
            since: at(-60),
            ..Rule::default()
        }
    }

    fn alarm(tag: &str, priority: u16, phase: Phase, since: i64) -> Seen {
        Seen {
            key: (Arc::from(tag), "HI".into()),
            phase,
            priority,
            message: "Level high".into(),
            messages: Default::default(),
            raised_at: at(since),
            changed_at: at(since),
            shelved: false,
        }
    }

    fn run(w: &mut Watch, minute: i64, r: &Rule, list: &[Seen]) -> Option<(usize, usize, usize)> {
        let below = |tag: &str, object: &str| tag.starts_with(object);
        let rules = std::slice::from_ref(r);
        let out = w.step(at(minute), ZONE, rules, list, |_| true, below);
        assert!(out.len() <= 1);
        let n = &out.first()?.1;
        Some((n.raised.len(), n.cleared.len(), n.events.len()))
    }

    use Phase::*;

    #[test]
    fn once_per_alarm_and_bundled() {
        let (mut w, r) = (Watch::default(), rule());
        let mut list = vec![alarm("TA100100.L", 100, ActiveUnacked, 0)];
        assert_eq!(run(&mut w, 0, &r, &list), None, "waits for more");
        list.push(alarm("TA100200.L", 200, ActiveUnacked, 1));
        list.push(alarm("TA100300.L", 900, ActiveUnacked, 1));
        assert_eq!(run(&mut w, 1, &r, &list), Some((2, 0, 0)), "not prio 900");
        assert_eq!(w.take_changes().len(), 2);
        assert_eq!(run(&mut w, 20, &r, &list), None);
        // Came and went, never acknowledged: nothing new.
        list[0].phase = ReturnedUnacked;
        assert_eq!(run(&mut w, 30, &r, &list), None);
        list[0] = alarm("TA100100.L", 100, ActiveUnacked, 31);
        assert_eq!(run(&mut w, 40, &r, &list), None);
        // Acknowledged and gone, then in again: a new alarm.
        assert_eq!(run(&mut w, 41, &r, &list[1..]), None);
        list[0] = alarm("TA100100.L", 100, ActiveUnacked, 42);
        assert_eq!(run(&mut w, 43, &r, &list), Some((1, 0, 0)));
        // A next mail only after `every_min`.
        list.push(alarm("TA100400.L", 100, ActiveUnacked, 44));
        assert_eq!(run(&mut w, 45, &r, &list), None);
        assert_eq!(run(&mut w, 48, &r, &list), Some((1, 0, 0)));
    }

    #[test]
    fn system_alarms_go_by_their_topic() {
        let list = [
            alarm("system/plc-1a", 200, ActiveUnacked, 0),
            alarm("TA100100.L", 100, ActiveUnacked, 0),
        ];
        // Alarms of the plant only, and only below TA1: not the system alarm.
        let r = Rule {
            objects: vec!["TA1".into()],
            ..rule()
        };
        assert_eq!(run(&mut Watch::default(), 1, &r, &list), Some((1, 0, 0)));
        // The topic, without the plant alarms: whatever the objects.
        let r = Rule {
            alarms: false,
            objects: vec!["TA1".into()],
            topics: vec![Topic::System],
            ..rule()
        };
        let mut w = Watch::default();
        assert_eq!(run(&mut w, 1, &r, &list), Some((1, 0, 0)));
        assert!(w.told.keys().all(|(_, k)| &*k.0 == "system/plc-1a"));
        // The priority still counts.
        let r = Rule { priority: 150, ..r };
        assert_eq!(run(&mut Watch::default(), 1, &r, &list), None);
    }

    #[test]
    fn delay_and_acknowledged() {
        let mut w = Watch::default();
        let r = Rule {
            delay_min: 10,
            unacked: true,
            ..rule()
        };
        let list = [
            alarm("TA100100.L", 100, ActiveUnacked, 0),
            alarm("TA100200.L", 100, ActiveAcked, 0),
            alarm("TA100300.L", 100, ReturnedUnacked, 0),
        ];
        assert_eq!(run(&mut w, 9, &r, &list), None);
        assert_eq!(run(&mut w, 10, &r, &list), Some((1, 0, 0)));
        // Without a delay a short alarm counts too.
        let (mut w, r) = (Watch::default(), rule());
        assert_eq!(run(&mut w, 1, &r, &list), Some((3, 0, 0)));
    }

    #[test]
    fn scope_shelved_and_old_alarms() {
        let mut w = Watch::default();
        let r = Rule {
            objects: vec!["TA1001".into()],
            ..rule()
        };
        let mut list = vec![
            alarm("TA100100.L", 100, ActiveUnacked, 0),
            alarm("TA100101.L", 100, ActiveUnacked, 0),
            alarm("TA100102.L", 100, ActiveUnacked, -90),
            alarm("TA100200.L", 100, ActiveUnacked, 0),
        ];
        list[1].shelved = true;
        assert_eq!(run(&mut w, 1, &r, &list), Some((1, 0, 0)));
        let off = Rule {
            enabled: false,
            ..rule()
        };
        assert_eq!(run(&mut Watch::default(), 1, &off, &list), None);
    }

    #[test]
    fn over_and_back_again() {
        let mut w = Watch::default();
        let r = Rule {
            cleared: true,
            every_min: 0,
            ..rule()
        };
        let mut list = vec![alarm("TA100100.L", 100, ActiveUnacked, 0)];
        assert_eq!(run(&mut w, 1, &r, &list), Some((1, 0, 0)));
        list[0].phase = ReturnedUnacked;
        assert_eq!(run(&mut w, 2, &r, &list), Some((0, 1, 0)));
        assert_eq!(run(&mut w, 3, &r, &list), None);
        list[0] = alarm("TA100100.L", 100, ActiveUnacked, 4);
        assert_eq!(run(&mut w, 5, &r, &list), Some((1, 0, 0)));
        // Acknowledged first, so it leaves the list at once.
        assert_eq!(run(&mut w, 6, &r, &[]), Some((0, 1, 0)));
        assert!(w.told.is_empty());
        // Not over but taken out of the model, or moved to another server: no mail.
        assert_eq!(
            run(&mut w, 8, &r, &[alarm("TA100100.L", 100, ActiveUnacked, 7)]),
            Some((1, 0, 0))
        );
        let rules = [r];
        let out = w.step(at(9), ZONE, &rules, &[], |_| false, |_, _| true);
        assert!(out.is_empty() && w.told.is_empty());
    }

    #[test]
    fn duty_hours() {
        let night = Rule {
            days: vec![1],
            from: NaiveTime::from_hms_opt(17, 0, 0).unwrap_or_default(),
            till: NaiveTime::from_hms_opt(7, 0, 0).unwrap_or_default(),
            ..rule()
        };
        let duty = |hour: i64| on_duty(&night, at(hour * 60), ZONE);
        // Hours after Monday 09:00.
        assert!(!duty(0) && !duty(7));
        assert!(duty(8) && duty(21), "Monday 17:00 to Tuesday 06:00");
        assert!(!duty(22) && !duty(32) && !duty(-3));
        assert!(on_duty(&rule(), at(0), ZONE));
    }

    #[test]
    fn messages_of_the_system() {
        let mut w = Watch::default();
        let r = Rule {
            topics: vec![Topic::Plc, Topic::Takeover],
            cleared: true,
            delay_min: 2,
            every_min: 0,
            ..rule()
        };
        let e = |topic, minute, good| Event {
            ts: at(minute),
            topic,
            code: "x",
            object: "PLC1".into(),
            detail: String::new(),
            good,
        };
        let rules = [r.clone()];
        w.event(&rules, &e(Topic::Script, 0, false));
        // Short: nobody hears of it.
        w.event(&rules, &e(Topic::Plc, 0, false));
        w.event(&rules, &e(Topic::Plc, 1, true));
        assert_eq!(run(&mut w, 5, &r, &[]), None);
        w.event(&rules, &e(Topic::Plc, 6, false));
        w.event(&rules, &e(Topic::Takeover, 6, false));
        assert_eq!(run(&mut w, 7, &r, &[]), Some((0, 0, 1)), "takeover at once");
        assert_eq!(run(&mut w, 8, &r, &[]), Some((0, 0, 1)));
        w.event(&rules, &e(Topic::Plc, 9, true));
        assert_eq!(run(&mut w, 10, &r, &[]), Some((0, 0, 1)), "and it is back");
    }
}
