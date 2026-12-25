//! The alarm list for the screens, as one stream of changes for all of them.
//!
//! With thousands of alarms, sending the whole list on every transition does not work.
//! One task collects the transitions, builds the changed rows once every [`TICK`] and
//! hands the same text to every screen:
//!
//! * `{"full": true, "set": [row, ...]}`: the whole list, on connect and after a deploy
//!   or a takeover;
//! * `{"set": [row, ...], "del": [[tag, alarm], ...]}`: changed rows, and alarms that are
//!   normal again;
//! * `{"classes": [...]}`: other priority classes ([`super::classes`]);
//! * `{"shelving": bool}`: shelving was switched on or off ([`super::shelving`]).
//!
//! A row is the alarm state plus `object`, its `area` and `path` (the objects above it,
//! top first), and `shelved` when it is on the shelf. A shelved alarm that is not active
//! is a row with phase `normal`. The same task ends shelving when the time is over.

use super::classes::{self, Class};
use crate::api::{Live, ObjectInfo};
use crate::roles::Scope;
use chrono::Utc;
use serde_json::{json, Value};
use skipper_alarms::{AlarmEngine, Key};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};
use std::time::Duration;
use tokio::sync::broadcast;

const TICK: Duration = Duration::from_millis(250);

pub struct Feed {
    pub tx: broadcast::Sender<Arc<str>>,
    places: RwLock<Arc<Places>>,
    classes: RwLock<Arc<Vec<Class>>>,
    pub(super) shelving: AtomicBool,
}

impl Default for Feed {
    fn default() -> Self {
        Feed {
            tx: broadcast::channel(64).0,
            places: Default::default(),
            classes: RwLock::new(Arc::new(classes::standard())),
            shelving: AtomicBool::new(false),
        }
    }
}

impl Feed {
    pub fn places(&self) -> Arc<Places> {
        self.places.read().map(|p| p.clone()).unwrap_or_default()
    }

    /// Priority classes, most urgent first.
    pub fn classes(&self) -> Arc<Vec<Class>> {
        self.classes.read().map(|c| c.clone()).unwrap_or_default()
    }

    /// Can operators shelve alarms?
    pub fn shelving(&self) -> bool {
        self.shelving.load(Ordering::Relaxed)
    }

    pub fn set_classes(&self, list: Vec<Class>) {
        if let Ok(mut c) = self.classes.write() {
            *c = Arc::new(list);
        }
    }
}

/// Where the objects are in the plant: the objects above each one, top first.
#[derive(Default)]
pub struct Places {
    /// Object -> (area, path without the object itself).
    of: HashMap<String, (Option<String>, Vec<String>)>,
}

impl Places {
    pub fn new(objects: &[ObjectInfo]) -> Places {
        let by_name: HashMap<&str, &ObjectInfo> =
            objects.iter().map(|o| (o.name.as_str(), o)).collect();
        let of = objects
            .iter()
            .map(|o| {
                let mut area = (o.level == "area").then(|| o.name.clone());
                let mut path = Vec::new();
                let mut at = o;
                // The limit guards against a loop in the hierarchy.
                while let Some(p) = at.parent.as_deref().and_then(|p| by_name.get(p)) {
                    if path.len() >= 32 {
                        break;
                    }
                    if area.is_none() && p.level == "area" {
                        area = Some(p.name.clone());
                    }
                    path.push(p.name.clone());
                    at = p;
                }
                let area = area.or_else(|| path.last().cloned());
                path.reverse();
                (o.name.clone(), (area, path))
            })
            .collect();
        Places { of }
    }

    /// The object a tag belongs to: the longest name before a dot that is an object.
    pub fn object<'a>(&self, tag: &'a str) -> &'a str {
        let mut name = tag;
        while let Some((n, _)) = name.rsplit_once('.') {
            if self.of.contains_key(n) {
                return n;
            }
            name = n;
        }
        tag.rsplit_once('.').map_or(tag, |(o, _)| o)
    }

    pub fn has(&self, object: &str) -> bool {
        self.of.contains_key(object)
    }

    /// The objects above `object`, top first.
    pub fn path(&self, object: &str) -> &[String] {
        self.of.get(object).map_or(&[], |(_, path)| path)
    }

    /// Is the tag of `object`, or of something below it?
    pub fn is_below(&self, tag: &str, object: &str) -> bool {
        let own = self.object(tag);
        own == object
            || self
                .of
                .get(own)
                .is_some_and(|(_, path)| path.iter().any(|p| p == object))
    }
}

/// The row of one alarm; `None` when it is normal and not shelved.
fn row(e: &AlarmEngine, places: &Places, key: &Key) -> Option<Value> {
    let shelf = e.shelf(key);
    let mut v = match (e.state(key), shelf) {
        (Some(s), _) => serde_json::to_value(s).ok()?,
        (None, Some(s)) => json!({
            "tag": s.tag, "alarm": s.alarm, "phase": "normal", "priority": s.priority,
            "message": s.message, "raised_at": null, "changed_at": s.since,
        }),
        (None, None) => return None,
    };
    let object = places.object(&key.0);
    v["object"] = json!(object);
    if let Some((area, path)) = places.of.get(object) {
        v["area"] = json!(area);
        v["path"] = json!(path);
    }
    if let Some(s) = shelf {
        v["shelved"] =
            json!({ "by": s.by, "reason": s.reason, "since": s.since, "until": s.until });
    }
    Some(v)
}

/// Every row, in no particular order.
pub fn rows(live: &Live) -> Vec<Value> {
    let places = live.alarm_feed.places();
    let Ok(e) = live.alarms.lock() else {
        return Vec::new();
    };
    let inactive = e
        .shelves()
        .map(|s| (s.tag.clone(), s.alarm.clone()))
        .filter(|k| e.state(k).is_none());
    let mut v: Vec<Value> = e
        .states()
        .map(|s| (s.tag.clone(), s.alarm.clone()))
        .chain(inactive)
        .filter_map(|k| row(&e, &places, &k))
        .collect();
    v.extend(crate::monitor::alarms::rows());
    v
}

pub fn full(live: &Live) -> Arc<str> {
    json!({ "full": true, "set": rows(live) })
        .to_string()
        .into()
}

/// A message of the feed for somebody with a limited role: only the alarms they may see, with
/// `view_only` where they cannot acknowledge.
pub fn limited(scope: &Scope, text: &Arc<str>) -> Arc<str> {
    if scope.everything() {
        return text.clone();
    }
    let mut m: Value = serde_json::from_str(text).unwrap_or_default();
    if let Some(set) = m["set"].as_array_mut() {
        limit(scope, set);
    }
    if let Some(del) = m["del"].as_array_mut() {
        del.retain(|d| d[0].as_str().is_some_and(|t| scope.sees_tag(t)));
    }
    m.to_string().into()
}

/// The same for rows of [`rows`].
pub fn limit(scope: &Scope, rows: &mut Vec<Value>) {
    scope.keep_tags(rows, "tag");
    for r in rows {
        if !scope.operates_tag(r["tag"].as_str().unwrap_or_default()) {
            r["view_only"] = json!(true);
        }
    }
}

fn changes(live: &Live, keys: &HashSet<Key>) -> Arc<str> {
    let places = live.alarm_feed.places();
    let (mut set, mut del) = (Vec::new(), Vec::new());
    if let Ok(e) = live.alarms.lock() {
        for k in keys {
            match row(&e, &places, k) {
                Some(r) => set.push(r),
                None => del.push(json!([k.0, k.1])),
            }
        }
    }
    json!({ "set": set, "del": del }).to_string().into()
}

pub fn spawn(live: Arc<Live>) {
    let mut rx = live.alarm_tx.subscribe();
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(TICK);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let mut dirty: HashSet<Key> = HashSet::new();
        let mut all = false;
        let mut epoch = None;
        let mut objects = None;
        loop {
            tokio::select! {
                r = rx.recv() => match r {
                    Ok(b) => dirty.extend(b.iter().map(|t| (t.tag.clone(), t.alarm.clone()))),
                    Err(broadcast::error::RecvError::Lagged(_)) => all = true,
                    Err(_) => return,
                },
                _ = tick.tick() => {
                    let expired = live.alarms.lock().map(|mut e| {
                        let now = Some(e.epoch());
                        all |= std::mem::replace(&mut epoch, now) != now;
                        e.expire_shelves(Utc::now())
                    });
                    // Comes back to this task as transitions.
                    live.emit(expired.unwrap_or_default());
                    if let Ok(o) = live.objects.read() {
                        // A deploy replaces the vector.
                        let now = Some((o.as_ptr() as usize, o.len()));
                        if std::mem::replace(&mut objects, now) != now {
                            all = true;
                            if let Ok(mut p) = live.alarm_feed.places.write() {
                                *p = Arc::new(Places::new(&o));
                            }
                        }
                    }
                    if live.alarm_feed.tx.receiver_count() > 0 && (all || !dirty.is_empty()) {
                        let msg = if all { full(&live) } else { changes(&live, &dirty) };
                        let _ = live.alarm_feed.tx.send(msg);
                    }
                    all = false;
                    dirty.clear();
                }
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use skipper_core::alarm::{AlarmDef, Condition};
    use skipper_core::Sample;

    fn object(name: &str, level: &str, parent: Option<&str>) -> ObjectInfo {
        ObjectInfo {
            name: name.into(),
            template: String::new(),
            templates: Vec::new(),
            template_version: String::new(),
            version: String::new(),
            parent: parent.map(Into::into),
            level: level.into(),
            description: String::new(),
            description_i18n: Default::default(),
        }
    }

    fn plant() -> Vec<ObjectInfo> {
        vec![
            object("SITE", "site", None),
            object("PLC1", "area", Some("SITE")),
            object("TA100100", "unit", Some("PLC1")),
            object("PV100101", "control_module", Some("TA100100")),
            object("LOOP1", "unit", Some("LOOP2")),
            object("LOOP2", "unit", Some("LOOP1")),
        ]
    }

    #[test]
    fn places_of_objects() {
        let p = Places::new(&plant());
        let (area, path) = &p.of["PV100101"];
        assert_eq!(area.as_deref(), Some("PLC1"));
        assert_eq!(path, &["SITE", "PLC1", "TA100100"]);
        assert_eq!(p.object("PV100101.Status.Storing"), "PV100101");
        assert_eq!(p.object("XX1.Status.Storing"), "XX1.Status");
        assert!(p.is_below("PV100101.Storing", "PLC1"));
        assert!(p.is_below("PV100101.Storing", "PV100101"));
        assert!(!p.is_below("PV100101.Storing", "LOOP1"));
    }

    async fn next(rx: &mut broadcast::Receiver<Arc<str>>) -> Value {
        let m = tokio::time::timeout(Duration::from_secs(5), rx.recv()).await;
        let m = m.ok().and_then(Result::ok).unwrap_or_default();
        serde_json::from_str(&m).unwrap_or_default()
    }

    #[tokio::test]
    async fn sends_changes_and_ends_shelving() {
        let live = Live::new(false);
        if let Ok(mut o) = live.objects.write() {
            *o = plant();
        }
        let tag: Arc<str> = Arc::from("PV100101.Storing");
        let def = AlarmDef {
            name: "Storing".into(),
            condition: Condition::Equals { value: true },
            priority: 3,
            message: "Valve fault".into(),
            message_i18n: Default::default(),
            deadband: 0.0,
        };
        let sample = |on| Sample::good(skipper_core::Value::Bool(on), Utc::now());
        let with = |f: &dyn Fn(&mut AlarmEngine) -> Vec<skipper_alarms::Transition>| {
            let t = live.alarms.lock().map(|mut e| f(&mut e));
            live.emit(t.unwrap_or_default());
        };
        with(&|e| e.set_definitions([(tag.clone(), vec![def.clone()])]));
        let mut rx = live.alarm_feed.tx.subscribe();
        spawn(live.clone());
        assert_eq!(next(&mut rx).await["full"], true);

        with(&|e| e.on_sample(&tag, &sample(true)));
        let m = next(&mut rx).await;
        assert_eq!(m["set"][0]["object"], "PV100101");
        assert_eq!(m["set"][0]["area"], "PLC1");
        assert_eq!(m["set"][0]["phase"], "active_unacked");

        let until = Utc::now() + chrono::Duration::milliseconds(700);
        with(&|e| {
            e.shelve(&tag, "Storing", "auke", "test", until)
                .into_iter()
                .collect()
        });
        with(&|e| e.ack(&tag, "Storing", "auke"));
        with(&|e| e.on_sample(&tag, &sample(false)));
        let m = next(&mut rx).await;
        assert_eq!(m["set"][0]["phase"], "normal");
        assert_eq!(m["set"][0]["shelved"]["reason"], "test");
        assert!(live.alarm_list().is_empty());

        // The time is over and the alarm is normal: the row disappears.
        let m = next(&mut rx).await;
        assert_eq!(m["del"], json!([["PV100101.Storing", "Storing"]]));
    }
}
