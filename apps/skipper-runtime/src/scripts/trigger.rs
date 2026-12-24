//! When a change of a tag starts a script.
//!
//! Only another good value counts. A tag that becomes bad because a connection fails, and
//! good again with the same value, starts nothing: a script that counts pulses must not count
//! a switch-over of a PLC server. The value of the last run is in the memory of the script,
//! so a change while no server ran it starts it later.

use crate::api::{plain, Live};
use serde_json::Value as Json;
use skipper_core::Sample;
use skipper_model::ResolvedScript;
use skipper_s7::TagUpdate;
use std::collections::{HashMap, VecDeque};

pub struct Seen {
    /// Trigger tag of the scripts that have one.
    triggers: HashMap<String, String>,
    /// Last good value of every trigger tag.
    last: HashMap<String, Option<String>>,
}

fn text(s: &Sample) -> Option<String> {
    let v = s.value.as_ref().filter(|_| s.quality.is_good())?;
    Some(plain(v).to_string())
}

impl Seen {
    pub fn new(live: &Live, scripts: &[ResolvedScript]) -> Seen {
        let triggers: HashMap<String, String> = scripts
            .iter()
            .filter_map(|s| Some((s.id.clone(), s.on_change.clone()?)))
            .collect();
        let mut seen = Seen {
            last: HashMap::new(),
            triggers,
        };
        // Without a value yet, for example because the PLC still has to connect, the value of
        // the last run counts. When the scripts of a tag do not agree, the first value starts all.
        for (id, tag) in &seen.triggers {
            let then = live.script_memory.get(id).seen;
            seen.last
                .entry(tag.clone())
                .and_modify(|v| {
                    if *v != then {
                        *v = None;
                    }
                })
                .or_insert(then);
        }
        seen.look(live);
        seen
    }

    fn look(&mut self, live: &Live) {
        if let Ok(v) = live.values.read() {
            for (tag, last) in &mut self.last {
                if let Some(now) = v.get(tag.as_str()).and_then(text) {
                    *last = Some(now);
                }
            }
        }
    }

    /// Whether this update can start a script.
    pub fn is_new(&mut self, u: &TagUpdate) -> bool {
        let (Some(last), Some(now)) = (self.last.get_mut(u.tag.as_ref()), text(&u.sample)) else {
            return false;
        };
        if last.as_ref() == Some(&now) {
            return false;
        }
        *last = Some(now);
        true
    }

    /// Scripts whose trigger tag has another value now than at their last run.
    pub fn missed<'a>(
        &mut self,
        live: &Live,
        on_change: &HashMap<&str, Vec<&'a str>>,
    ) -> VecDeque<&'a str> {
        self.look(live);
        on_change
            .iter()
            .filter_map(|(tag, ids)| Some((self.last.get(*tag)?.as_ref()?, ids)))
            .flat_map(|(now, ids)| ids.iter().map(move |id| (now, *id)))
            .filter(|(now, id)| live.script_memory.get(id).seen.as_ref() != Some(*now))
            .map(|(_, id)| id)
            .collect()
    }

    /// The host finished a run. `again`: the trigger changed since it started.
    pub fn ran(&self, live: &Live, id: &str, msg: &Json, again: bool) {
        let state = msg["state"].as_str().map(str::to_string);
        let seen = self.triggers.get(id).filter(|_| !again);
        let seen = seen.and_then(|t| self.last.get(t)?.clone());
        live.script_memory.ran(id, state, seen);
        if msg["ok"] == true {
            live.script_memory.scanned(id);
        }
    }
}
