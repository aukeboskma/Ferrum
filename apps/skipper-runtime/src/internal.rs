//! Internal tags on this server: values that Skipper keeps itself, see
//! [`skipper_model::internal`].
//!
//! They work as the tags of one more PLC, so logging, alarms, MQTT, triggers and writing need
//! nothing special. The last value of each is kept with the memory of the scripts
//! ([`crate::scripts::memory`]): the server that takes over goes on with it, and a late write
//! of the previous one does nothing.

use crate::drivers::Handle;
use crate::scripts::memory::Store;
use chrono::Utc;
use skipper_core::quality::BadReason;
use skipper_core::{DataType, Quality, Sample, Value};
use skipper_driver::{DeviceError, Driver, DriverStatus, LinkState, TagUpdate};
use skipper_model::ResolvedTag;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use tokio::sync::{broadcast, watch, Notify};
use tokio::task::JoinHandle;
use tracing::{info, warn};

struct Tag {
    data_type: DataType,
    initial: Option<Value>,
}

struct Inner {
    device: Arc<str>,
    tags: HashMap<Arc<str>, Tag>,
    /// `None` until the kept values are known, and after the stop.
    values: Mutex<Option<HashMap<Arc<str>, Value>>>,
    memory: Arc<Store>,
    tx: broadcast::Sender<Arc<Vec<TagUpdate>>>,
    status: watch::Sender<DriverStatus>,
    loading: Mutex<Option<JoinHandle<()>>>,
}

#[derive(Clone)]
pub struct Internal(Arc<Inner>);

/// Name in the memory. No script can be called this.
fn id(tag: &str) -> String {
    format!("internal:{tag}")
}

/// What was kept, when it still fits the type of the tag.
fn kept(text: &str, t: DataType) -> Option<Value> {
    let v: Value = serde_json::from_str(text).ok()?;
    let name = t.to_string();
    let same = name.split('[').next() == Some(v.type_name());
    let fits = match (&v, t) {
        (Value::String(s), DataType::String(n)) => s.len() <= usize::from(n),
        _ => same,
    };
    if fits {
        return Some(v);
    }
    // The type was changed: 5 is still 5.
    let plain = crate::scripts::values::plain(&v);
    Value::parse_as(&crate::scripts::value_text(&plain), t).ok()
}

/// Start them. The values come after `go`, so that everyone can subscribe first.
pub fn spawn(device: &str, tags: &[ResolvedTag], memory: Arc<Store>) -> (Handle, Arc<Notify>) {
    let known = tags.iter().filter_map(|t| {
        let initial = t.internal.as_ref()?.value(t.data_type).ok().flatten();
        let tag = Tag {
            data_type: t.data_type,
            initial,
        };
        Some((Arc::from(t.name.as_str()), tag))
    });
    let me = Internal(Arc::new(Inner {
        device: Arc::from(device),
        tags: known.collect(),
        values: Mutex::new(None),
        memory,
        tx: broadcast::channel(1024).0,
        status: watch::channel(DriverStatus::new(
            LinkState::Connected { pdu_size: None },
            [],
        ))
        .0,
        loading: Mutex::new(None),
    }));
    let go = Arc::new(Notify::new());
    let task = tokio::spawn(me.clone().load(go.clone()));
    if let Ok(mut l) = me.0.loading.lock() {
        *l = Some(task);
    }
    (Handle::new(me, |_| None::<()>), go)
}

impl Internal {
    fn ids(&self) -> Vec<String> {
        self.0.tags.keys().map(|t| id(t)).collect()
    }

    async fn load(self, go: Arc<Notify>) {
        go.notified().await;
        self.0.memory.take(&self.ids()).await;
        let now = Utc::now();
        let mut values = HashMap::new();
        let mut first = Vec::new();
        for (name, tag) in &self.0.tags {
            let text = self.0.memory.get(&id(name)).state;
            let old = text.as_deref().and_then(|s| kept(s, tag.data_type));
            if let (Some(text), None) = (&text, &old) {
                warn!(tag = %name, kept = %text, "kept value does not fit the type any more: starting with the initial value");
            }
            let sample = match old.or_else(|| tag.initial.clone()) {
                Some(v) => {
                    values.insert(name.clone(), v.clone());
                    Sample::good(v, now)
                }
                None => Sample::bad(None, Quality::Initial, now),
            };
            first.push(self.update(name.clone(), sample));
        }
        info!(tags = first.len(), "internal tags");
        if let Ok(mut v) = self.0.values.lock() {
            // Under the lock, so that no write is overtaken by its older value.
            *v = Some(values);
            let _ = self.0.tx.send(Arc::new(first));
        }
    }

    fn update(&self, tag: Arc<str>, sample: Sample) -> TagUpdate {
        TagUpdate {
            device: self.0.device.clone(),
            tag,
            sample,
        }
    }

    fn set(&self, tag: &str, value: Value) -> Result<(), DeviceError> {
        let unknown = || DeviceError::UnknownTag(tag.to_string());
        let (name, _) = self.0.tags.get_key_value(tag).ok_or_else(unknown)?;
        let mut values = self.0.values.lock().map_err(|_| DeviceError::Stopped)?;
        let values = values.as_mut().ok_or(DeviceError::NotConnected)?;
        if values.get(name) == Some(&value) {
            return Ok(());
        }
        let text = serde_json::to_string(&value).map_err(|e| DeviceError::Value(e.to_string()))?;
        self.0.memory.ran(&id(tag), Some(text), None);
        values.insert(name.clone(), value.clone());
        let u = self.update(name.clone(), Sample::good(value, Utc::now()));
        let _ = self.0.tx.send(Arc::new(vec![u]));
        Ok(())
    }
}

impl Driver for Internal {
    type Address = ();

    fn subscribe(&self) -> broadcast::Receiver<Arc<Vec<TagUpdate>>> {
        self.0.tx.subscribe()
    }

    fn status(&self) -> watch::Receiver<DriverStatus> {
        self.0.status.subscribe()
    }

    async fn read(&self, addresses: Vec<()>) -> Vec<Result<Value, DeviceError>> {
        let none = || Err(DeviceError::Value("an internal tag has no address".into()));
        addresses.iter().map(|_| none()).collect()
    }

    async fn write(&self, items: Vec<((), Value)>) -> Vec<Result<(), DeviceError>> {
        let none = || Err(DeviceError::Value("an internal tag has no address".into()));
        items.iter().map(|_| none()).collect()
    }

    async fn write_tag(&self, tag: &str, value: Value) -> Result<(), DeviceError> {
        self.set(tag, value)
    }

    async fn shutdown(&self) {
        let loading = self.0.loading.lock().ok().and_then(|mut l| l.take());
        if let Some(l) = loading {
            l.abort();
            let _ = l.await;
        }
        let last = self.0.values.lock().ok().and_then(|mut v| v.take());
        let now = Utc::now();
        let out = Quality::Bad(BadReason::OutOfService);
        let gone: Vec<TagUpdate> = last
            .into_iter()
            .flatten()
            .map(|(t, v)| self.update(t, Sample::bad(Some(v), out, now)))
            .collect();
        if !gone.is_empty() {
            let _ = self.0.tx.send(Arc::new(gone));
        }
        self.0.memory.release(&self.ids()).await;
        self.0.status.send_modify(|s| s.state = LinkState::Stopped);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use skipper_model::internal::Internal as Definition;
    use skipper_model::{Attribute, EquipmentLevel, Instance, Resolver, Template};
    use std::time::Duration;

    fn tags(level: DataType) -> Vec<ResolvedTag> {
        let attr = |name: &str, t, initial: &str| {
            let mut a = Attribute::new(name, t);
            a.internal = Some(Definition::new(initial));
            a
        };
        let t = Template::new("Tank", EquipmentLevel::Unit)
            .attr(attr("Total", level, "5"))
            .attr(attr("Name", DataType::String(10), ""))
            .attr(attr("Day", DataType::Date, ""));
        let (t, i) = (vec![t], vec![Instance::new("TA100100", "Tank")]);
        let r = Resolver::new(&t, &i).unwrap_or_else(|e| panic!("{e}"));
        r.all_tags().unwrap_or_else(|e| panic!("{e}"))
    }

    async fn started(
        level: DataType,
        memory: &Arc<Store>,
    ) -> (
        Handle,
        broadcast::Receiver<Arc<Vec<TagUpdate>>>,
        Vec<TagUpdate>,
    ) {
        let (h, go) = spawn("@internal:main", &tags(level), memory.clone());
        let mut rx = h.subscribe();
        let early = h.write_tag("TA100100.Total", Value::DInt(1)).await;
        assert_eq!(early, Err(DeviceError::NotConnected));
        go.notify_one();
        let first = tokio::time::timeout(Duration::from_secs(5), rx.recv()).await;
        let Ok(Ok(first)) = first else {
            panic!("no first values")
        };
        (h, rx, first.to_vec())
    }

    fn value(u: &[TagUpdate], tag: &str) -> Option<Value> {
        u.iter()
            .find(|u| u.tag.as_ref() == tag)
            .and_then(|u| u.sample.value.clone())
    }

    #[tokio::test]
    async fn keeps_its_values() {
        let memory: Arc<Store> = Arc::default();
        let (h, mut rx, first) = started(DataType::DInt, &memory).await;
        assert_eq!(first.len(), 3);
        assert_eq!(value(&first, "TA100100.Total"), Some(Value::DInt(5)));
        let text = Value::String(String::new());
        assert_eq!(value(&first, "TA100100.Name"), Some(text));
        assert_eq!(value(&first, "TA100100.Day"), None);
        for _ in 0..2 {
            // The same value again is no change.
            let w = h.write_tag("TA100100.Total", Value::DInt(7)).await;
            assert_eq!(w, Ok(()));
        }
        assert!(h.write_tag("TA100100.Nope", Value::DInt(7)).await.is_err());
        h.shutdown().await;
        let one = rx.recv().await.map(|u| value(&u, "TA100100.Total"));
        assert_eq!(one, Ok(Some(Value::DInt(7))));
        let gone = rx.recv().await.map(|u| (u.len(), u[0].sample.quality));
        let out = Quality::Bad(BadReason::OutOfService);
        assert_eq!(gone, Ok((2, out)));
        assert!(h.write_tag("TA100100.Total", Value::DInt(8)).await.is_err());

        // Started again, now as another type.
        let (h, _, first) = started(DataType::Real, &memory).await;
        assert_eq!(value(&first, "TA100100.Total"), Some(Value::Real(7.0)));
        h.shutdown().await;
    }
}
