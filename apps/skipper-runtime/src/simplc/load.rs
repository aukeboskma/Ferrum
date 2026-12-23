//! Heavy load in a simulation: for a limited time every value of every simulated PLC
//! changes, so you can see what the server, the databases and the screens can take.
//!
//! * A value changes once per scan of its own scan group, so every read finds a change.
//! * Batch and product numbers change once a minute: they start a new batch each time.
//!   Values with an alarm too, unless the alarms take part ([`Settings::alarms`]).
//! * Devices do not react to commands meanwhile. Afterwards the PLC memory is put back as
//!   it was before, so valves, phases and alarms are usable again.
//! * It always ends by itself: a few hundred thousand tags fill a disk in a day.

use super::{codec, span, Memory};
use crate::api::TagInfo;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use skipper_core::{DataType, Value};
use skipper_model::TagRole;
use skipper_s7::S7Address;
use std::collections::HashMap;
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;

/// Longest time that load may run.
pub const MAX_MINUTES: u32 = 8 * 60;
/// Seconds between two changes of a slow value.
const SLOW: u64 = 60;
/// How often the generator looks for values that are due.
const TICK: Duration = Duration::from_millis(50);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    /// Share of the values that change, 1 to 100.
    pub percent: u8,
    /// Ends by itself after this time.
    pub minutes: u32,
    /// Values with an alarm change every scan too: an alarm storm.
    #[serde(default)]
    pub alarms: bool,
}

impl Settings {
    pub fn valid(&self) -> bool {
        (1..=100).contains(&self.percent) && (1..=MAX_MINUTES).contains(&self.minutes)
    }
}

/// Load that is running.
#[derive(Debug, Clone, Serialize)]
pub struct Run {
    pub settings: Settings,
    pub since: DateTime<Utc>,
    pub until: DateTime<Utc>,
}

/// The switch, shared by all simulated PLCs of this process.
#[derive(Default)]
pub struct Load(RwLock<Option<Run>>);

impl Load {
    pub fn start(&self, settings: Settings) {
        let since = Utc::now();
        let until = since + chrono::Duration::minutes(i64::from(settings.minutes));
        if let Ok(mut r) = self.0.write() {
            *r = Some(Run {
                settings,
                since,
                until,
            });
        }
    }

    pub fn stop(&self) {
        if let Ok(mut r) = self.0.write() {
            *r = None;
        }
    }

    pub fn current(&self) -> Option<Run> {
        let run = self.0.read().ok()?.clone()?;
        (Utc::now() < run.until).then_some(run)
    }
}

/// All values of one PLC, grouped by how often they are read.
#[derive(Default)]
pub struct Values(Vec<Group>);

struct Group {
    interval: Duration,
    /// Number of the scan the values are at.
    at: Option<u64>,
    values: Vec<Changing>,
}

struct Changing {
    address: S7Address,
    seed: u64,
    identity: bool,
    alarm: bool,
}

impl Values {
    /// `tags`: scan interval, address and metadata of every tag.
    pub fn new<'a>(tags: impl Iterator<Item = (Duration, &'a S7Address, &'a TagInfo)>) -> Values {
        // Several tags can have one address: change that once, as often as it is read.
        let mut unique = HashMap::new();
        for (interval, a, info) in tags {
            let key = (a.area.code(), a.db, a.start, a.bit, a.data_type);
            let (identity, alarm) = (
                info.role == Some(TagRole::Identity),
                !info.alarms.is_empty(),
            );
            let e = unique.entry(key).or_insert_with(|| {
                let c = Changing {
                    address: a.clone(),
                    seed: super::seed(&info.name),
                    identity,
                    alarm,
                };
                (interval, c)
            });
            e.0 = e.0.min(interval);
            e.1.identity |= identity;
            e.1.alarm |= alarm;
        }
        let mut groups: HashMap<Duration, Vec<Changing>> = HashMap::new();
        for (interval, c) in unique.into_values() {
            groups.entry(interval).or_default().push(c);
        }
        Values(
            groups
                .into_iter()
                .map(|(interval, mut values)| {
                    // Bits last: a bit inside a word that is also read as a whole still changes.
                    values.sort_by_key(|c| {
                        let a = &c.address;
                        (
                            a.data_type == DataType::Bool,
                            a.area.code(),
                            a.db,
                            a.start,
                            a.bit,
                        )
                    });
                    Group {
                        interval: interval.max(Duration::from_millis(10)),
                        at: None,
                        values,
                    }
                })
                .collect(),
        )
    }

    /// Bring every group to where it is after `t`.
    fn step(&mut self, m: &Memory, s: &Settings, t: Duration) {
        for g in &mut self.0 {
            let n = (t.as_nanos() / g.interval.as_nanos()) as u64;
            if g.at == Some(n) {
                continue;
            }
            g.at = Some(n);
            let slow = t.as_secs();
            let mut writes = Vec::with_capacity(g.values.len());
            for c in &g.values {
                if c.seed / 7 % 100 >= u64::from(s.percent) {
                    continue;
                }
                let n = if c.identity || (c.alarm && !s.alarms) {
                    // Spread over the minute.
                    (slow + c.seed % SLOW) / SLOW
                } else {
                    n
                };
                writes.push((&c.address, value(c.address.data_type, c.seed, n)));
            }
            m.set_many(&writes);
        }
    }
}

/// Value number `n` of a tag; always different from number `n - 1`.
#[allow(clippy::cast_possible_truncation, clippy::cast_precision_loss)]
fn value(ty: DataType, seed: u64, n: u64) -> Value {
    let k = (seed >> 8).wrapping_add(n);
    match ty {
        DataType::Bool => Value::Bool(k % 2 == 1),
        DataType::Byte => Value::Byte((k % 200) as u8),
        DataType::Char => Value::Char(char::from(b'A' + (k % 26) as u8)),
        DataType::Word => Value::Word((k % 1000) as u16),
        DataType::Int => Value::Int((k % 1000) as i16),
        DataType::DWord => Value::DWord((k % 1_000_000) as u32),
        DataType::DInt => Value::DInt((k % 1_000_000) as i32),
        // Up and down between 5 and 95, in 40 to 100 steps, as a real measurement moves.
        DataType::Real => {
            let steps = 40 + seed % 61;
            let at = k % (2 * steps);
            let up = at.min(2 * steps - at);
            Value::Real(5.0 + 90.0 * up as f32 / steps as f32)
        }
        DataType::String(len) => {
            let mut s = format!("B{:06}", k % 1_000_000);
            // The digits that change are at the end.
            let cut = s.len().saturating_sub(usize::from(len));
            s.drain(..cut);
            Value::String(s)
        }
        DataType::S5Time => Value::S5Time((k % 900 * 10) as u32),
        DataType::Time => Value::Time((k % 100_000) as i32),
        DataType::TimeOfDay => Value::TimeOfDay((k % 86_400 * 1000) as u32),
        DataType::Date | DataType::DateTime => {
            let d = DateTime::from_timestamp(1_700_000_000 + (k % 20_000) as i64 * 86_400, 0)
                .unwrap_or_default()
                .naive_utc();
            if ty == DataType::Date {
                Value::Date(d.date())
            } else {
                Value::DateTime(d)
            }
        }
    }
}

impl Memory {
    /// Write many values under one lock, which is much cheaper than [`Memory::set`] for each.
    fn set_many(&self, writes: &[(&S7Address, Value)]) {
        let Ok(mut m) = self.0.lock() else { return };
        for (a, v) in writes {
            let Ok(b) = codec::encode(v, a.data_type) else {
                continue;
            };
            let (start, _) = span(a);
            let end = start + b.len();
            if end > super::AREA_BYTES {
                continue;
            }
            let area = m.entry((a.area.code(), a.db)).or_default();
            if area.len() < end {
                area.resize(end, 0);
            }
            if a.data_type == DataType::Bool {
                let mask = 1 << a.bit;
                area[start] = area[start] & !mask | if b == [1] { mask } else { 0 };
            } else {
                area[start..end].copy_from_slice(&b);
            }
        }
    }
}

/// Follow the switch for one PLC. `busy` is true while the load has the memory: the other
/// movements of the PLC wait.
pub(super) fn spawn(
    load: Arc<Load>,
    memory: Arc<Memory>,
    values: Arc<Mutex<Values>>,
    busy: Arc<std::sync::atomic::AtomicBool>,
) {
    use std::sync::atomic::Ordering::Relaxed;
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(TICK);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let start = tokio::time::Instant::now();
        // The memory from before the load.
        let mut before = None;
        loop {
            tick.tick().await;
            match load.current() {
                Some(run) => {
                    if before.is_none() {
                        busy.store(true, Relaxed);
                        before = memory.0.lock().ok().map(|m| m.clone());
                    }
                    if let Ok(mut v) = values.lock() {
                        v.step(&memory, &run.settings, start.elapsed());
                    }
                }
                None => {
                    if let (Some(b), Ok(mut m)) = (before.take(), memory.0.lock()) {
                        *m = b;
                    }
                    busy.store(false, Relaxed);
                }
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::super::tests::tag;
    use super::*;

    const ALL: Settings = Settings {
        percent: 100,
        minutes: 1,
        alarms: false,
    };

    #[test]
    fn every_type_changes_every_time_and_can_be_written() {
        for ty in [
            DataType::Bool,
            DataType::Byte,
            DataType::Word,
            DataType::DWord,
            DataType::Int,
            DataType::DInt,
            DataType::Real,
            DataType::Char,
            DataType::String(4),
            DataType::S5Time,
            DataType::Time,
            DataType::Date,
            DataType::TimeOfDay,
            DataType::DateTime,
        ] {
            for seed in [0, 12_345, u64::MAX] {
                for n in 1..300 {
                    let (a, b) = (value(ty, seed, n - 1), value(ty, seed, n));
                    assert_ne!(a, b, "{ty} {n}");
                    let raw = codec::encode(&b, ty).unwrap_or_else(|e| panic!("{ty}: {e}"));
                    assert_eq!(codec::decode(ty, &raw, 0), Ok(b), "{ty}");
                }
            }
        }
    }

    /// Every address of a PLC is different after one scan, also bits next to each other.
    #[test]
    fn whole_plc_changes_each_scan() {
        let tags: Vec<_> = (0..800)
            .map(|i| {
                tag(
                    &format!("V{i}.On"),
                    &format!("DB1.DBX{}.{}", i / 8, i % 8),
                    true,
                )
            })
            .chain((0..50).map(|i| {
                tag(
                    &format!("T{i}.PV"),
                    &format!("DB2.DBD{}:REAL", i * 4),
                    false,
                )
            }))
            .collect();
        let sec = Duration::from_secs(1);
        let mut v = Values::new(tags.iter().map(|(d, i)| (sec, &d.address, i)));
        let m = Memory::default();
        let read = |m: &Memory| -> Vec<_> { tags.iter().map(|t| m.value(&t.0.address)).collect() };
        v.step(&m, &ALL, sec);
        let a = read(&m);
        v.step(&m, &ALL, sec + sec / 2);
        assert_eq!(a, read(&m), "not more often than it is read");
        v.step(&m, &ALL, 2 * sec);
        assert!(a.iter().zip(read(&m)).all(|(a, b)| *a != b));
    }

    #[test]
    fn share_and_slow_values() {
        let (def, info) = tag("U.Batch", "DB1.DBD0:DINT", false);
        let info = TagInfo {
            role: Some(TagRole::Identity),
            ..info
        };
        let sec = Duration::from_secs(1);
        let m = Memory::default();
        let mut v = Values::new([(sec, &def.address, &info)].into_iter());
        let mut seen = std::collections::HashSet::new();
        for t in 0..120 {
            v.step(&m, &ALL, sec * t);
            seen.insert(m.value(&def.address).map(|v| v.to_string()));
        }
        assert!((2..=3).contains(&seen.len()), "{seen:?}");

        let tags: Vec<_> = (0..1000)
            .map(|i| tag(&format!("V{i}"), &format!("DB3.DBW{}:INT", i * 2), false))
            .collect();
        let mut v = Values::new(tags.iter().map(|(d, i)| (sec, &d.address, i)));
        let some = Settings { percent: 25, ..ALL };
        v.step(&m, &some, sec);
        let a: Vec<_> = tags.iter().map(|t| m.value(&t.0.address)).collect();
        v.step(&m, &some, 2 * sec);
        let changed = tags
            .iter()
            .zip(a)
            .filter(|(t, a)| m.value(&t.0.address) != *a)
            .count();
        assert!((180..320).contains(&changed), "{changed}");
    }

    /// After the load the PLC is as it was, and it reacts again.
    #[tokio::test]
    async fn memory_comes_back() {
        let (def, info) = tag("V.Open", "DB1.DBW0:INT", true);
        let load = Arc::new(Load::default());
        let memory = Arc::new(Memory::default());
        memory.set(&def.address, &Value::Int(-7));
        let values = Values::new([(Duration::from_millis(50), &def.address, &info)].into_iter());
        let busy = Arc::new(std::sync::atomic::AtomicBool::new(false));
        spawn(
            load.clone(),
            memory.clone(),
            Arc::new(Mutex::new(values)),
            busy.clone(),
        );
        let wait = |want: bool| {
            let (memory, busy, a) = (memory.clone(), busy.clone(), def.address.clone());
            async move {
                for _ in 0..100 {
                    tokio::time::sleep(Duration::from_millis(20)).await;
                    let own = memory.value(&a) == Some(Value::Int(-7));
                    if own != want && busy.load(std::sync::atomic::Ordering::Relaxed) == want {
                        return;
                    }
                }
                panic!("load {want} has no effect");
            }
        };
        load.start(ALL);
        wait(true).await;
        load.stop();
        wait(false).await;
    }
}
