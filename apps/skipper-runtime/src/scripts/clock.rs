//! Scripts that start at a time of the day.
//!
//! The moment that was handled last is kept with the memory of the script. A moment that
//! passed while no server ran the scripts is still done up to [`LATE`] later, and none is done
//! twice: not after a switch-over, and not when the clock goes back an hour in autumn. In
//! spring a time that does not exist comes when the clock jumps.

use crate::api::Live;
use chrono::{Datelike, Duration, NaiveDateTime, NaiveTime};
use skipper_model::script::Clock;
use skipper_model::ResolvedScript;

const LATE: Duration = Duration::hours(1);

struct Entry<'a> {
    id: &'a str,
    clock: &'a Clock,
    /// The moment that was started last; as text, so that it sorts by time.
    done: String,
}

pub struct Clocks<'a>(Vec<Entry<'a>>);

/// The last moment up to now.
fn latest(c: &Clock, now: NaiveDateTime) -> Option<NaiveDateTime> {
    // Back a week for a script that runs on one day.
    (0..8).find_map(|back| {
        let day = now.date() - Duration::days(back);
        let weekday = day.weekday().number_from_monday() as u8;
        if !c.days.is_empty() && !c.days.contains(&weekday) {
            return None;
        }
        let at = c.at.iter().rev();
        at.filter_map(|s| NaiveTime::from_num_seconds_from_midnight_opt(*s, 0))
            .map(|t| day.and_time(t))
            .find(|t| *t <= now)
    })
}

/// With the times, because another moment counts when those are changed.
fn key(c: &Clock, t: Option<NaiveDateTime>) -> String {
    let t = t.map_or("-".to_string(), |t| t.to_string());
    format!("{t}|{c}")
}

impl<'a> Clocks<'a> {
    pub fn new(
        live: &Live,
        scripts: impl Iterator<Item = &'a ResolvedScript>,
        now: NaiveDateTime,
    ) -> Clocks<'a> {
        let entry = |s: &'a ResolvedScript| {
            let clock = s.clock.as_ref()?;
            let own = format!("|{clock}");
            let known = live.script_memory.get(&s.id).seen;
            let done = known.filter(|k| k.ends_with(&own)).unwrap_or_else(|| {
                // New: what passed today already is not for this script.
                let k = key(clock, latest(clock, now));
                live.script_memory.ran(&s.id, None, Some(k.clone()));
                k
            });
            Some(Entry {
                id: &s.id,
                clock,
                done,
            })
        };
        Clocks(scripts.filter_map(entry).collect())
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Scripts to start now, each with its moment as `06:00`.
    pub fn due(&mut self, live: &Live, now: NaiveDateTime) -> Vec<(&'a str, String)> {
        let mut out = Vec::new();
        for e in &mut self.0 {
            let Some(t) = latest(e.clock, now) else {
                continue;
            };
            let k = key(e.clock, Some(t));
            if k <= e.done {
                continue;
            }
            e.done = k;
            if now - t <= LATE {
                out.push((e.id, t.format("%H:%M").to_string()));
            } else {
                self::store(live, e);
            }
        }
        out
    }

    /// The run ended. Only now, so that one that was broken off is done again.
    pub fn ran(&self, live: &Live, id: &str) {
        if let Some(e) = self.0.iter().find(|e| e.id == id) {
            store(live, e);
        }
    }
}

fn store(live: &Live, e: &Entry<'_>) {
    live.script_memory.ran(e.id, None, Some(e.done.clone()));
}

pub fn now() -> NaiveDateTime {
    let now = chrono::Utc::now();
    now.with_timezone(&crate::calc::zone()).naive_local()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(s: &str) -> NaiveDateTime {
        NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M:%S").unwrap_or_else(|e| panic!("{e}"))
    }

    fn script(at: &[u32], days: &[u8]) -> ResolvedScript {
        ResolvedScript {
            id: "TA100100.Shift".into(),
            instance: "TA100100".into(),
            code: String::new(),
            interval_ms: None,
            on_change: None,
            on_start: false,
            clock: Some(Clock {
                at: at.iter().map(|h| h * 900).collect(),
                days: days.to_vec(),
            }),
            shared: false,
            version: String::new(),
            timeout_ms: 1000,
        }
    }

    async fn known(s: &ResolvedScript) -> std::sync::Arc<Live> {
        let live = Live::new(false);
        live.script_memory.take(std::slice::from_ref(&s.id)).await;
        live
    }

    fn starts(c: &mut Clocks<'_>, live: &Live, now: &str) -> Vec<String> {
        let due = c.due(live, t(now)).into_iter();
        due.map(|(id, at)| {
            c.ran(live, id);
            at
        })
        .collect()
    }

    #[tokio::test]
    async fn once_per_moment_and_late_after_a_standstill() {
        // 06:00 and 14:00.
        let s = script(&[24, 56], &[]);
        let live = known(&s).await;
        let one = || std::iter::once(&s);
        let mut c = Clocks::new(&live, one(), t("2026-12-23 06:10:00"));
        assert!(starts(&mut c, &live, "2026-12-23 06:10:01").is_empty());
        assert!(starts(&mut c, &live, "2026-12-23 13:59:59").is_empty());
        assert_eq!(starts(&mut c, &live, "2026-12-23 14:00:00"), ["14:00"]);
        assert!(starts(&mut c, &live, "2026-12-23 14:00:01").is_empty());
        // Another server goes on.
        let mut c = Clocks::new(&live, one(), t("2026-12-23 14:00:05"));
        assert!(starts(&mut c, &live, "2026-12-23 14:00:05").is_empty());
        let mut c = Clocks::new(&live, one(), t("2026-12-24 06:20:00"));
        assert_eq!(starts(&mut c, &live, "2026-12-24 06:20:00"), ["06:00"]);
        let mut c = Clocks::new(&live, one(), t("2026-12-24 15:30:00"));
        assert!(starts(&mut c, &live, "2026-12-24 15:30:00").is_empty());
        // Other times: what already passed today is not for them.
        let s = script(&[60], &[]);
        let mut c = Clocks::new(&live, std::iter::once(&s), t("2026-12-24 15:30:00"));
        assert!(starts(&mut c, &live, "2026-12-24 15:30:00").is_empty());
    }

    #[tokio::test]
    async fn weekdays_and_the_hour_that_comes_twice() {
        // Monday and Friday 06:00; 2026-12-24 is a Thursday.
        let s = script(&[24], &[1, 5]);
        let live = known(&s).await;
        let mut c = Clocks::new(&live, std::iter::once(&s), t("2026-12-24 05:00:00"));
        assert!(starts(&mut c, &live, "2026-12-24 06:00:00").is_empty());
        assert_eq!(starts(&mut c, &live, "2026-12-25 06:00:00"), ["06:00"]);
        assert!(starts(&mut c, &live, "2026-12-26 06:00:00").is_empty());
        assert_eq!(starts(&mut c, &live, "2026-12-28 06:00:00"), ["06:00"]);

        // 02:15 and 02:45, while the clock goes from 03:00 back to 02:00.
        let s = script(&[9, 11], &[]);
        let live = known(&s).await;
        let mut c = Clocks::new(&live, std::iter::once(&s), t("2026-10-25 02:00:00"));
        assert_eq!(starts(&mut c, &live, "2026-10-25 02:15:00"), ["02:15"]);
        assert_eq!(starts(&mut c, &live, "2026-10-25 02:45:00"), ["02:45"]);
        for again in ["02:00:00", "02:15:00", "02:45:00"] {
            assert!(starts(&mut c, &live, &format!("2026-10-25 {again}")).is_empty());
        }
    }
}
