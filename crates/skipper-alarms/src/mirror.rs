//! The alarm list of a screen server: a copy of what other nodes evaluate.
//!
//! The engine has no definitions there, so it never raises or clears an alarm by itself.

use crate::{AlarmEngine, AlarmState, Key, Shelf};

impl AlarmEngine {
    /// Take over one alarm as the other node has it. With neither a state nor a shelf the
    /// alarm is normal and leaves the list.
    pub fn mirror(&mut self, key: Key, state: Option<AlarmState>, shelf: Option<Shelf>) {
        match state {
            Some(s) => self.states.insert(key.clone(), s),
            None => self.states.remove(&key),
        };
        match shelf {
            Some(s) => self.shelves.insert(key, s),
            None => self.shelves.remove(&key),
        };
    }

    /// Many alarms were replaced at once, see [`AlarmEngine::epoch`].
    pub fn mirrored(&mut self) {
        self.epoch += 1;
    }
}
