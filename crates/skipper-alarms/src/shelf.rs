//! Shelving (ISA-18.2): an operator hides an alarm for a limited time, with a reason.
//!
//! A shelved alarm is still evaluated and its transitions still go to the journal; only
//! the alarm list of the operators leaves it out. When the time is over, or when someone
//! takes it off the shelf, the alarm shows up again in the state it has by then. An alarm
//! that came and went while it was shelved is therefore still waiting for acknowledgement.

use crate::{AlarmEngine, Event, Key, Transition};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Shelf {
    pub tag: Arc<str>,
    pub alarm: String,
    pub priority: u16,
    /// The message at the moment of shelving.
    pub message: String,
    pub by: String,
    pub reason: String,
    pub since: DateTime<Utc>,
    pub until: DateTime<Utc>,
}

impl Shelf {
    fn transition(&self, event: Event, ts: DateTime<Utc>, user: Option<&str>) -> Transition {
        let shelving = event == Event::Shelved;
        Transition {
            ts,
            tag: self.tag.clone(),
            alarm: self.alarm.clone(),
            event,
            priority: self.priority,
            message: self.message.clone(),
            value: None,
            user: user.map(str::to_string),
            reason: shelving.then(|| self.reason.clone()),
            until: shelving.then_some(self.until),
        }
    }
}

impl AlarmEngine {
    /// Shelve an alarm until `until`, or change the reason and end time of one that is
    /// already shelved. `None` when the alarm does not exist or `until` has passed.
    pub fn shelve(
        &mut self,
        tag: &str,
        alarm: &str,
        user: &str,
        reason: &str,
        until: DateTime<Utc>,
    ) -> Option<Transition> {
        let now = Utc::now();
        if until <= now {
            return None;
        }
        let def = self
            .defs
            .get(tag)
            .and_then(|d| d.iter().find(|d| d.name == alarm))?;
        let key: Key = (Arc::from(tag), alarm.to_string());
        let state = self.states.get(&key);
        let shelf = Shelf {
            tag: key.0.clone(),
            alarm: key.1.clone(),
            priority: def.priority,
            message: state.map_or_else(|| def.message.clone(), |s| s.message.clone()),
            by: user.to_string(),
            reason: reason.to_string(),
            since: now,
            until,
        };
        let t = shelf.transition(Event::Shelved, now, Some(user));
        self.shelves.insert(key, shelf);
        Some(t)
    }

    /// Take an alarm off the shelf before its time is over.
    pub fn unshelve(&mut self, tag: &str, alarm: &str, user: &str) -> Option<Transition> {
        let s = self.shelves.remove(&(Arc::from(tag), alarm.to_string()))?;
        Some(s.transition(Event::Unshelved, Utc::now(), Some(user)))
    }

    /// End the shelving of every alarm. `user`: who caused it.
    pub fn end_shelves(&mut self, user: Option<&str>) -> Vec<Transition> {
        let now = Utc::now();
        self.shelves
            .drain()
            .map(|(_, s)| s.transition(Event::Unshelved, now, user))
            .collect()
    }

    /// End the shelving of every alarm whose time is over at `now`.
    pub fn expire_shelves(&mut self, now: DateTime<Utc>) -> Vec<Transition> {
        let mut out = Vec::new();
        self.shelves.retain(|_, s| {
            let keep = s.until > now;
            if !keep {
                out.push(s.transition(Event::Unshelved, now, None));
            }
            keep
        });
        out
    }

    /// Take over the shelves from [`crate::journal::shelves`], see [`AlarmEngine::restore`].
    pub fn restore_shelves(&mut self, shelves: impl IntoIterator<Item = Shelf>) -> usize {
        self.epoch += 1;
        let before = self.shelves.len();
        for s in shelves {
            self.shelves
                .entry((s.tag.clone(), s.alarm.clone()))
                .or_insert(s);
        }
        self.shelves.len() - before
    }

    pub fn shelf(&self, key: &Key) -> Option<&Shelf> {
        self.shelves.get(key)
    }

    pub fn shelves(&self) -> impl Iterator<Item = &Shelf> {
        self.shelves.values()
    }

    /// Drop shelves of alarms that no longer exist (after a deploy).
    pub(crate) fn prune_shelves(&mut self) -> Vec<Transition> {
        let (defs, now) = (&self.defs, Utc::now());
        let mut out = Vec::new();
        self.shelves.retain(|(tag, alarm), s| {
            let keep = defs
                .get(tag)
                .is_some_and(|d| d.iter().any(|x| &x.name == alarm));
            if !keep {
                out.push(s.transition(Event::Unshelved, now, None));
            }
            keep
        });
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use skipper_core::alarm::{AlarmDef, Condition};
    use skipper_core::{Sample, Value};

    fn engine() -> (AlarmEngine, Arc<str>) {
        let tag: Arc<str> = Arc::from("PV100101.Storing");
        let mut e = AlarmEngine::new();
        e.set_definitions([(
            tag.clone(),
            vec![AlarmDef {
                name: "Storing".into(),
                condition: Condition::Equals { value: true },
                priority: 3,
                message: "Valve fault".into(),
                message_i18n: [("nl".to_string(), "Storing klep".to_string())].into(),
                deadband: 0.0,
            }],
        )]);
        (e, tag)
    }

    fn set(e: &mut AlarmEngine, tag: &Arc<str>, on: bool) -> usize {
        e.on_sample(tag, &Sample::good(Value::Bool(on), Utc::now()))
            .len()
    }

    #[test]
    fn hides_until_the_time_is_over() {
        let (mut e, tag) = engine();
        set(&mut e, &tag, true);
        let until = Utc::now() + chrono::Duration::minutes(5);
        assert!(e.shelve(&tag, "nope", "auke", "x", until).is_none());
        assert!(e.shelve(&tag, "Storing", "auke", "x", Utc::now()).is_none());
        let t = e.shelve(&tag, "Storing", "auke", "maintenance", until);
        let t = t.unwrap_or_else(|| panic!("not shelved"));
        assert_eq!(t.event, Event::Shelved);
        assert_eq!(t.reason.as_deref(), Some("maintenance"));
        assert_eq!(t.until, Some(until));
        assert!(e.list().is_empty(), "shelved alarms are not in the list");
        assert_eq!(set(&mut e, &tag, false), 1, "still evaluated");

        assert!(e.expire_shelves(Utc::now()).is_empty());
        let t = e.expire_shelves(until);
        assert_eq!(t.len(), 1);
        assert_eq!((t[0].event, &t[0].user), (Event::Unshelved, &None));
        assert_eq!(e.list().len(), 1, "came and went unseen: waits for an ack");
    }

    #[test]
    fn unshelve_and_redeploy() {
        let (mut e, tag) = engine();
        let until = Utc::now() + chrono::Duration::minutes(5);
        assert!(e.unshelve(&tag, "Storing", "auke").is_none());
        // Also possible while the alarm is not active.
        assert!(e.shelve(&tag, "Storing", "auke", "test", until).is_some());
        assert_eq!(
            e.unshelve(&tag, "Storing", "jan").and_then(|t| t.user),
            Some("jan".into())
        );
        assert!(e.shelve(&tag, "Storing", "auke", "test", until).is_some());
        let t = e.set_definitions(Vec::new());
        assert_eq!(t.len(), 1);
        assert_eq!(t[0].event, Event::Unshelved);
        assert_eq!(e.shelves().count(), 0);
    }

    #[test]
    fn restored_alarms_get_their_translation_back() {
        let (mut e, tag) = engine();
        set(&mut e, &tag, true);
        let mut states = e.list();
        states[0].message_i18n.clear();
        let (mut e2, _) = engine();
        let defs = std::mem::take(&mut e2.defs);
        e2.restore(states);
        e2.set_definitions(defs);
        assert_eq!(e2.list()[0].message_i18n["nl"], "Storing klep");
    }
}
