//! # skipper-alarms
//!
//! Alarm engine with the alarm states of ISA-18.2:
//!
//! ```text
//!   Normal ──condition──▶ Active/Unacked ──ack──▶ Active/Acked
//!     ▲                        │                      │
//!     │                     condition gone         condition gone
//!     │                        ▼                      │
//!     └────────ack─────── Returned/Unacked            │
//!     └───────────────────────────────────────────────┘
//! ```
//!
//! An alarm that returns to normal before it is acknowledged stays in the list
//! until an operator acknowledges it, so nothing goes unseen. While a tag has
//! bad quality its alarms are not evaluated (they keep their state).
//!
//! Every transition is a [`Transition`]; [`journal`] stores them in PostgreSQL.

pub mod journal;
mod mirror;
pub mod occurrence;
mod priorities;
pub mod shelf;

pub use shelf::Shelf;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use skipper_core::alarm::AlarmDef;
use skipper_core::Sample;
use std::collections::HashMap;
use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    ActiveUnacked,
    ActiveAcked,
    ReturnedUnacked,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Event {
    /// Condition became true.
    Raised,
    /// Condition became false (alarm may still need an ack).
    Cleared,
    Acked,
    /// Alarm left the list (cleared and acknowledged).
    Normal,
    /// Hidden from the alarm list for a while, see [`shelf`].
    Shelved,
    /// Back from the shelf: by a user, or because the time is over (no user).
    Unshelved,
}

impl Event {
    pub fn as_str(self) -> &'static str {
        match self {
            Event::Raised => "raised",
            Event::Cleared => "cleared",
            Event::Acked => "acked",
            Event::Normal => "normal",
            Event::Shelved => "shelved",
            Event::Unshelved => "unshelved",
        }
    }
}

/// For [`AlarmState::count`] from a server of an earlier version.
fn once() -> u32 {
    1
}

/// An alarm that is in the alarm list.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AlarmState {
    pub tag: Arc<str>,
    pub alarm: String,
    pub phase: Phase,
    pub priority: u16,
    pub message: String,
    /// The message in other languages, `{value}` filled in.
    #[serde(
        default,
        skip_serializing_if = "skipper_core::i18n::Translations::is_empty"
    )]
    pub message_i18n: skipper_core::i18n::Translations,
    pub value: Option<String>,
    pub raised_at: DateTime<Utc>,
    pub changed_at: DateTime<Utc>,
    pub acked_by: Option<String>,
    /// Set by [`AlarmEngine::list_all`] for a shelved alarm.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shelved_until: Option<DateTime<Utc>>,
    /// How many times it came in since it was last acknowledged and gone.
    #[serde(default = "once")]
    pub count: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Transition {
    pub ts: DateTime<Utc>,
    pub tag: Arc<str>,
    pub alarm: String,
    pub event: Event,
    pub priority: u16,
    pub message: String,
    pub value: Option<String>,
    pub user: Option<String>,
    /// Why it was shelved.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// Until when it is shelved.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until: Option<DateTime<Utc>>,
}

/// An alarm: its tag and its name.
pub type Key = (Arc<str>, String);

#[derive(Default)]
pub struct AlarmEngine {
    defs: HashMap<Arc<str>, Vec<AlarmDef>>,
    states: HashMap<Key, AlarmState>,
    shelves: HashMap<Key, Shelf>,
    epoch: u64,
}

impl AlarmEngine {
    pub fn new() -> Self {
        Self::default()
    }

    /// Replace the alarm definitions (after a deploy). Alarms that no longer
    /// exist leave the list with an `Normal` transition.
    pub fn set_definitions(
        &mut self,
        defs: impl IntoIterator<Item = (Arc<str>, Vec<AlarmDef>)>,
    ) -> Vec<Transition> {
        self.epoch += 1;
        self.defs = defs.into_iter().filter(|(_, d)| !d.is_empty()).collect();
        let mut out = Vec::new();
        let gone: Vec<(Arc<str>, String)> = self
            .states
            .keys()
            .filter(|(t, a)| {
                !self
                    .defs
                    .get(t)
                    .is_some_and(|d| d.iter().any(|x| &x.name == a))
            })
            .cloned()
            .collect();
        for k in gone {
            if let Some(s) = self.states.remove(&k) {
                out.push(transition(&s, Event::Normal, Utc::now(), None));
            }
        }
        out.extend(self.prune_shelves());
        // The journal does not store translations: give restored alarms theirs back.
        for s in self
            .states
            .values_mut()
            .filter(|s| s.message_i18n.is_empty())
        {
            let def = self
                .defs
                .get(&s.tag)
                .and_then(|d| d.iter().find(|d| d.name == s.alarm));
            if let Some(def) = def {
                s.message_i18n = def.translate(&s.message);
            }
        }
        out
    }

    /// Take over an alarm list (from [`journal::open_alarms`]) when this node
    /// becomes active, so active alarms are not raised again and keep their
    /// acknowledgement. Alarms already in the list are kept as they are. Alarms
    /// without a definition leave the list at the next
    /// [`set_definitions`](Self::set_definitions).
    pub fn restore(&mut self, states: impl IntoIterator<Item = AlarmState>) -> usize {
        self.epoch += 1;
        let mut n = 0;
        for s in states {
            let key = (s.tag.clone(), s.alarm.clone());
            if let std::collections::hash_map::Entry::Vacant(e) = self.states.entry(key) {
                e.insert(s);
                n += 1;
            }
        }
        n
    }

    /// Forget the alarms of tags that another node evaluates from now on. Without
    /// transitions: the alarms are not over, the other node takes them over.
    pub fn hand_over(&mut self, moved: impl Fn(&str) -> bool) {
        self.epoch += 1;
        self.states.retain(|(tag, _), _| !moved(tag));
        self.shelves.retain(|(tag, _), _| !moved(tag));
    }

    /// Forget the alarm list (a node that becomes standby no longer evaluates alarms).
    pub fn clear_states(&mut self) {
        self.epoch += 1;
        self.states.clear();
        self.shelves.clear();
    }

    /// Changes whenever the list was replaced without transitions (restore, clear, deploy):
    /// whoever follows the transitions must then read the whole list again.
    pub fn epoch(&self) -> u64 {
        self.epoch
    }

    pub fn state(&self, key: &Key) -> Option<&AlarmState> {
        self.states.get(key)
    }

    /// Every alarm that is not normal, shelved ones included, in no particular order.
    pub fn states(&self) -> impl Iterator<Item = &AlarmState> {
        self.states.values()
    }

    pub fn has_alarms(&self, tag: &str) -> bool {
        self.defs.contains_key(tag)
    }

    /// Evaluate the alarms of one tag for a new sample.
    pub fn on_sample(&mut self, tag: &Arc<str>, sample: &Sample) -> Vec<Transition> {
        let mut out = Vec::new();
        let Some(defs) = self.defs.get(tag) else {
            return out;
        };
        let Some(value) = sample.value.as_ref().filter(|_| sample.quality.is_good()) else {
            return out;
        };
        for def in defs {
            let key = (tag.clone(), def.name.clone());
            let active = matches!(
                self.states.get(&key).map(|s| s.phase),
                Some(Phase::ActiveUnacked | Phase::ActiveAcked)
            );
            let Some(now) = def.evaluate(value, active) else {
                continue;
            };
            let ts = sample.timestamp;
            match (self.states.get_mut(&key), now) {
                (None, true) => {
                    let s = AlarmState {
                        tag: tag.clone(),
                        alarm: def.name.clone(),
                        phase: Phase::ActiveUnacked,
                        priority: def.priority,
                        message: def.render(value),
                        message_i18n: def.render_i18n(value),
                        value: Some(value.to_string()),
                        raised_at: ts,
                        changed_at: ts,
                        acked_by: None,
                        shelved_until: None,
                        count: 1,
                    };
                    out.push(transition(&s, Event::Raised, ts, None));
                    self.states.insert(key, s);
                }
                (Some(s), true) if s.phase == Phase::ReturnedUnacked => {
                    // Came back before anyone acknowledged it: active again, still unacked.
                    s.phase = Phase::ActiveUnacked;
                    s.count += 1;
                    s.changed_at = ts;
                    s.value = Some(value.to_string());
                    s.message = def.render(value);
                    s.message_i18n = def.render_i18n(value);
                    out.push(transition(s, Event::Raised, ts, None));
                }
                (Some(s), false) if s.phase == Phase::ActiveUnacked => {
                    s.phase = Phase::ReturnedUnacked;
                    s.changed_at = ts;
                    s.value = Some(value.to_string());
                    out.push(transition(s, Event::Cleared, ts, None));
                }
                (Some(s), false) if s.phase == Phase::ActiveAcked => {
                    s.value = Some(value.to_string());
                    out.push(transition(s, Event::Cleared, ts, None));
                    out.push(transition(s, Event::Normal, ts, None));
                    self.states.remove(&key);
                }
                _ => {}
            }
        }
        out
    }

    /// Acknowledge one alarm. Returns the transitions (empty if there was nothing to acknowledge).
    pub fn ack(&mut self, tag: &str, alarm: &str, user: &str) -> Vec<Transition> {
        let ts = Utc::now();
        let key: Key = (Arc::from(tag), alarm.to_string());
        let mut out = Vec::new();
        let remove = match self.states.get_mut(&key) {
            Some(s) if s.phase == Phase::ActiveUnacked => {
                s.phase = Phase::ActiveAcked;
                s.count = 1;
                s.acked_by = Some(user.to_string());
                s.changed_at = ts;
                out.push(transition(s, Event::Acked, ts, Some(user)));
                false
            }
            Some(s) if s.phase == Phase::ReturnedUnacked => {
                out.push(transition(s, Event::Acked, ts, Some(user)));
                out.push(transition(s, Event::Normal, ts, Some(user)));
                true
            }
            _ => false,
        };
        if remove {
            self.states.remove(&key);
        }
        out
    }

    /// The alarm list without the shelved alarms: most urgent first, then newest first.
    pub fn list(&self) -> Vec<AlarmState> {
        let mut v = self.list_all();
        v.retain(|s| s.shelved_until.is_none());
        v
    }

    /// As [`list`](Self::list), with the shelved alarms (that are not normal).
    pub fn list_all(&self) -> Vec<AlarmState> {
        let mut v: Vec<AlarmState> = self
            .states
            .iter()
            .map(|(k, s)| AlarmState {
                shelved_until: self.shelves.get(k).map(|s| s.until),
                ..s.clone()
            })
            .collect();
        v.sort_by(|a, b| {
            a.priority
                .cmp(&b.priority)
                .then(b.raised_at.cmp(&a.raised_at))
        });
        v
    }
}

fn transition(s: &AlarmState, event: Event, ts: DateTime<Utc>, user: Option<&str>) -> Transition {
    Transition {
        ts,
        tag: s.tag.clone(),
        alarm: s.alarm.clone(),
        event,
        priority: s.priority,
        message: s.message.clone(),
        value: s.value.clone(),
        user: user.map(str::to_string),
        reason: None,
        until: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use skipper_core::alarm::Condition;
    use skipper_core::{BadReason, Quality, Value};

    fn engine() -> (AlarmEngine, Arc<str>) {
        let tag: Arc<str> = Arc::from("TT101.PV");
        let mut e = AlarmEngine::new();
        e.set_definitions([(
            tag.clone(),
            vec![
                AlarmDef {
                    name: "HI".into(),
                    condition: Condition::Above { limit: 80.0 },
                    priority: 2,
                    message: "Temperatuur hoog: {value}".into(),
                    message_i18n: Default::default(),
                    deadband: 1.0,
                },
                AlarmDef {
                    name: "HIHI".into(),
                    condition: Condition::Above { limit: 95.0 },
                    priority: 1,
                    message: "Temperatuur te hoog".into(),
                    message_i18n: Default::default(),
                    deadband: 1.0,
                },
            ],
        )]);
        (e, tag)
    }

    fn s(v: f32) -> Sample {
        Sample::good(Value::Real(v), Utc::now())
    }

    fn events(t: &[Transition]) -> Vec<(String, Event)> {
        t.iter().map(|x| (x.alarm.clone(), x.event)).collect()
    }

    #[test]
    fn raise_ack_clear() {
        let (mut e, tag) = engine();
        assert!(e.on_sample(&tag, &s(50.0)).is_empty());
        assert_eq!(
            events(&e.on_sample(&tag, &s(81.0))),
            vec![("HI".into(), Event::Raised)]
        );
        assert!(e.on_sample(&tag, &s(80.5)).is_empty(), "inside deadband");
        assert_eq!(
            events(&e.on_sample(&tag, &s(96.0))),
            vec![("HIHI".into(), Event::Raised)]
        );
        assert_eq!(e.list()[0].alarm, "HIHI", "priority 1 first");
        assert_eq!(e.list()[0].phase, Phase::ActiveUnacked);
        assert_eq!(
            events(&e.ack("TT101.PV", "HI", "auke")),
            vec![("HI".into(), Event::Acked)]
        );
        let t = e.on_sample(&tag, &s(70.0));
        assert_eq!(
            events(&t),
            vec![
                ("HI".into(), Event::Cleared),
                ("HI".into(), Event::Normal),
                ("HIHI".into(), Event::Cleared)
            ]
        );
        assert_eq!(e.list().len(), 1);
        assert_eq!(
            e.list()[0].phase,
            Phase::ReturnedUnacked,
            "unacked alarm stays visible"
        );
        assert_eq!(
            events(&e.ack("TT101.PV", "HIHI", "auke")),
            vec![
                ("HIHI".into(), Event::Acked),
                ("HIHI".into(), Event::Normal)
            ]
        );
        assert!(e.list().is_empty());
    }

    #[test]
    fn bad_quality_freezes_and_redeploy_removes() {
        let (mut e, tag) = engine();
        e.on_sample(&tag, &s(85.0));
        let bad = Sample::bad(
            Some(Value::Real(10.0)),
            Quality::Bad(BadReason::CommFailure),
            Utc::now(),
        );
        assert!(e.on_sample(&tag, &bad).is_empty());
        assert_eq!(e.list().len(), 1);
        let t = e.set_definitions(Vec::new());
        assert_eq!(events(&t), vec![("HI".into(), Event::Normal)]);
        assert!(e.list().is_empty());
    }

    #[test]
    fn returns_and_comes_back_unacked() {
        let (mut e, tag) = engine();
        e.on_sample(&tag, &s(85.0));
        e.on_sample(&tag, &s(70.0));
        assert_eq!(
            events(&e.on_sample(&tag, &s(85.0))),
            vec![("HI".into(), Event::Raised)]
        );
        assert_eq!(e.list()[0].phase, Phase::ActiveUnacked);
        assert!(e.ack("nope", "HI", "x").is_empty());
    }
}
