//! The first scan of a script, as in a PLC.
//!
//! In a script `first_scan` is true from the start until a run ends without an error. What
//! counts as a start is decided in [`super::memory`]: a switch-over does not. A script with
//! the trigger *start* runs in the first scan only.
//!
//! Just after a start the PLCs still have to connect. A script that uses `first_scan` waits
//! for the tags that it names, so that it does not set itself up with values that are not
//! there; after [`PATIENCE`] it runs anyway.

use crate::api::Live;
use skipper_model::ResolvedScript;
use std::collections::HashMap;
use std::time::Duration;
use tokio::time::Instant;

const PATIENCE: Duration = Duration::from_secs(30);
const LOOK: Duration = Duration::from_millis(200);
/// A start script that failed runs again after this time, and then ever later.
const RETRY: Duration = Duration::from_secs(1);
const RETRY_MAX: Duration = Duration::from_secs(60);

pub struct FirstScan<'a> {
    began: Instant,
    /// Scripts with the trigger *start*, and how long to wait after an error.
    starters: HashMap<&'a str, Duration>,
    /// Tags that must have a value, for scripts that use the first scan.
    needs: HashMap<&'a str, Vec<String>>,
    /// Scripts to run later.
    later: Vec<(&'a str, Instant)>,
}

impl<'a> FirstScan<'a> {
    pub fn new(live: &Live, scripts: impl Iterator<Item = &'a ResolvedScript>) -> FirstScan<'a> {
        let mut f = FirstScan {
            began: Instant::now(),
            starters: HashMap::new(),
            needs: HashMap::new(),
            later: Vec::new(),
        };
        let tags = live.tags.read();
        for s in scripts {
            if s.on_start {
                f.starters.insert(&s.id, RETRY);
            }
            if s.on_start || s.code.contains("first_scan") {
                let named = named(&s.instance, &s.code).into_iter();
                let known = |t: &String| tags.as_ref().is_ok_and(|k| k.contains_key(t.as_str()));
                f.needs.insert(&s.id, named.filter(known).collect());
            }
        }
        f
    }

    /// Start scripts that did not run yet.
    pub fn starting(&self, live: &Live) -> Vec<&'a str> {
        let mut ids: Vec<&str> = self.starters.keys().copied().collect();
        ids.retain(|id| live.script_memory.is_first(id));
        ids.sort_unstable();
        ids
    }

    /// The memory of this script was emptied. A bit later: the host must know it first.
    pub fn again(&mut self, id: &str) {
        if let Some(id) = self.starter(id) {
            self.later.push((id, Instant::now() + LOOK));
        }
    }

    pub fn starter(&self, id: &str) -> Option<&'a str> {
        self.starters.get_key_value(id).map(|(id, _)| *id)
    }

    /// Whether this run has to wait for values; it is then in [`FirstScan::due`] later.
    pub fn hold(&mut self, live: &Live, id: &'a str) -> bool {
        let Some(needs) = self.needs.get(id) else {
            return false;
        };
        if self.began.elapsed() >= PATIENCE || !live.script_memory.is_first(id) {
            return false;
        }
        let there = live.values.read().is_ok_and(|v| {
            let has = |t: &String| v.get(t.as_str()).is_some_and(|s| s.value.is_some());
            needs.iter().all(has)
        });
        if !there {
            self.later.push((id, Instant::now() + LOOK));
        }
        !there
    }

    /// After a run: a start script that is not done yet runs again.
    pub fn ended(&mut self, live: &Live, id: &'a str) {
        if let Some(wait) = self.starters.get_mut(id) {
            if live.script_memory.is_first(id) {
                self.later.push((id, Instant::now() + *wait));
                *wait = (*wait * 2).min(RETRY_MAX);
            }
        }
    }

    pub fn next(&self) -> Option<Instant> {
        self.later.iter().map(|l| l.1).min()
    }

    pub fn due(&mut self) -> Vec<&'a str> {
        let now = Instant::now();
        let due = self.later.iter().filter(|l| l.1 <= now).map(|l| l.0);
        let due = due.collect();
        self.later.retain(|l| l.1 > now);
        due
    }
}

/// Tags that the code can mean: `me.PV` and every quoted text. Too many does no harm.
fn named(instance: &str, code: &str) -> Vec<String> {
    let word = |c: char| c.is_alphanumeric() || c == '_';
    let mut out: Vec<String> = Vec::new();
    for (at, _) in code.match_indices("me.") {
        let own = !code[..at].ends_with(|c: char| word(c) || c == '.');
        let name: String = code[at + 3..].chars().take_while(|c| word(*c)).collect();
        if own && !name.is_empty() {
            out.push(format!("{instance}.{name}"));
        }
    }
    for line in code.lines() {
        for q in ['\'', '"'] {
            out.extend(line.split(q).skip(1).step_by(2).map(String::from));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tags_in_the_code() {
        let n = named("T1", "x = me.PV + time.time()\nname.X = tag('T2.Level')");
        assert_eq!(n, ["T1.PV", "T2.Level"]);
    }
}
