//! Time-weighted aggregation of deadband-logged samples.
//!
//! The historian stores a value only when it changes by more than its
//! deadband, so the samples are not evenly spaced and a plain average over
//! them is wrong: a temperature that sits at 72 °C for 50 minutes produces
//! one sample, the 10 minutes it wobbles around 60 °C produce dozens. Here
//! every value counts for the time it was in effect: from its own timestamp
//! until the next sample. The value in effect when an interval starts is the
//! last sample before it (`prev`).
//!
//! A value is held for at most `max_hold`. The runtime logs every tag at
//! least every `max_interval_s` (default 900 s), so a value older than that
//! without a newer sample means the data is missing (runtime or PLC down),
//! and that time counts as not good instead of repeating a stale value.
//!
//! [`Partial`]s are additive: the partials of consecutive intervals
//! [`merge`](Partial::merge) into the partial of the whole, so hours are
//! built from minutes without reading the samples twice.

use chrono::{DateTime, Duration, Utc};

/// One sample as the aggregation sees it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Point {
    pub ts: DateTime<Utc>,
    /// Numeric value; `None` for text values or no value.
    pub value: Option<f64>,
    /// Quality good (only good values count towards the measures).
    pub good: bool,
}

impl Point {
    fn usable(&self) -> Option<f64> {
        if self.good {
            self.value.filter(|v| v.is_finite())
        } else {
            None
        }
    }
}

/// Aggregate of one tag over one interval.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Partial {
    /// Σ value × seconds over the time a good value was in effect.
    /// For a flow in m³/h, `tw_sum / 3600` is the volume in m³; for a
    /// digital signal, `tw_sum` is the number of seconds it was 1.
    pub tw_sum: f64,
    /// Seconds during which a good value was in effect.
    pub good_secs: f64,
    pub min: Option<f64>,
    pub max: Option<f64>,
    /// Good value in effect at the start (or the first good value after it).
    pub first: Option<f64>,
    /// Good value in effect at the end.
    pub last: Option<f64>,
    /// Number of samples with a timestamp inside the interval.
    pub samples: i64,
    /// Sum of increases between consecutive good values; a decrease counts as
    /// a counter reset, after which the new value is the increase. For
    /// totalisers and running-hour counters.
    pub increase: f64,
    /// Number of times the good value changed (for digitals: switchings).
    pub transitions: i64,
}

impl Partial {
    /// Time-weighted average, if a good value was in effect at all.
    pub fn avg(&self) -> Option<f64> {
        (self.good_secs > 0.0).then_some(self.tw_sum / self.good_secs)
    }

    /// Share of `interval_secs` with a good value, 0..=100.
    pub fn good_pct(&self, interval_secs: f64) -> f64 {
        if interval_secs <= 0.0 {
            return 0.0;
        }
        (self.good_secs / interval_secs * 100.0).clamp(0.0, 100.0)
    }

    /// Combine with the partial of the interval right after this one.
    pub fn merge(&self, next: &Partial) -> Partial {
        Partial {
            tw_sum: self.tw_sum + next.tw_sum,
            good_secs: self.good_secs + next.good_secs,
            min: opt(self.min, next.min, f64::min),
            max: opt(self.max, next.max, f64::max),
            first: self.first.or(next.first),
            // The value in effect at the end of the whole is that of the later part.
            last: next.last,
            samples: self.samples + next.samples,
            increase: self.increase + next.increase,
            transitions: self.transitions + next.transitions,
        }
    }

    fn hold(&mut self, value: Option<f64>, secs: f64) {
        let Some(v) = value else {
            return;
        };
        if secs > 0.0 {
            self.tw_sum += v * secs;
            self.good_secs += secs;
        }
        self.see(v);
    }

    fn see(&mut self, v: f64) {
        self.min = Some(self.min.map_or(v, |m| m.min(v)));
        self.max = Some(self.max.map_or(v, |m| m.max(v)));
        if self.first.is_none() {
            self.first = Some(v);
        }
    }
}

fn opt(a: Option<f64>, b: Option<f64>, f: fn(f64, f64) -> f64) -> Option<f64> {
    match (a, b) {
        (Some(a), Some(b)) => Some(f(a, b)),
        (a, b) => a.or(b),
    }
}

fn secs(a: DateTime<Utc>, b: DateTime<Utc>) -> f64 {
    (b - a).num_microseconds().map_or(0.0, |us| us as f64 / 1e6)
}

/// Aggregate one tag over consecutive intervals.
///
/// * `prev`: the last sample before `edges[0]`, if any.
/// * `samples`: the samples in `[edges[0], edges[last])`, oldest first.
/// * `edges`: interval boundaries, ascending; `n + 1` edges give `n` partials.
/// * `max_hold`: how long a value stays in effect without a newer sample
///   (`None`: until the next sample).
///
/// Returns one [`Partial`] per interval and the sample in effect at the end.
pub fn aggregate(
    prev: Option<Point>,
    samples: &[Point],
    edges: &[DateTime<Utc>],
    max_hold: Option<Duration>,
) -> (Vec<Partial>, Option<Point>) {
    // The good value of `held` at time `at`, if it has not expired.
    let valid = |held: Option<Point>, at: DateTime<Utc>| -> Option<f64> {
        let h = held?;
        match max_hold {
            Some(m) if h.ts + m < at => None,
            _ => h.usable(),
        }
    };
    // Seconds of [from, to) during which `held` is in effect.
    let span = |held: Option<Point>, from: DateTime<Utc>, to: DateTime<Utc>| -> f64 {
        let end = match (held, max_hold) {
            (Some(h), Some(m)) => to.min(h.ts + m),
            _ => to,
        };
        if end > from {
            secs(from, end)
        } else {
            0.0
        }
    };
    let mut out = Vec::with_capacity(edges.len().saturating_sub(1));
    let mut held = prev;
    let mut i = 0;
    for w in edges.windows(2) {
        let (start, end) = (w[0], w[1]);
        let mut p = Partial::default();
        let mut cursor = start;
        // Skip samples before the interval (should not happen with correct input).
        while i < samples.len() && samples[i].ts < start {
            held = Some(samples[i]);
            i += 1;
        }
        while i < samples.len() && samples[i].ts < end {
            let s = samples[i];
            p.hold(valid(held, cursor), span(held, cursor, s.ts));
            let old = valid(held, s.ts);
            p.samples += 1;
            if let Some(new) = s.usable() {
                if let Some(old) = old {
                    let d = new - old;
                    p.increase += if d >= 0.0 { d } else { new.max(0.0) };
                    if new != old {
                        p.transitions += 1;
                    }
                }
                p.see(new);
            }
            held = Some(s);
            cursor = s.ts;
            i += 1;
        }
        p.hold(valid(held, cursor), span(held, cursor, end));
        p.last = valid(held, end);
        out.push(p);
    }
    (out, held)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn t(s: i64) -> DateTime<Utc> {
        Utc.timestamp_opt(1_800_000_000 + s, 0)
            .single()
            .expect("ts")
    }

    fn p(s: i64, v: f64) -> Point {
        Point {
            ts: t(s),
            value: Some(v),
            good: true,
        }
    }

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-9
    }

    #[test]
    fn held_value_dominates_average() {
        // 72 for 50 min (one sample), then ten samples of 60 over the last 10 min.
        let mut s = vec![p(0, 72.0)];
        for k in 0..10 {
            s.push(p(3000 + 60 * k, 60.0));
        }
        let (parts, _) = aggregate(None, &s, &[t(0), t(3600)], None);
        let a = parts[0].avg().expect("avg");
        assert!(close(a, (72.0 * 3000.0 + 60.0 * 600.0) / 3600.0), "{a}");
        // Plain average of the samples would be about 61.
        assert_eq!(parts[0].samples, 11);
        assert_eq!(parts[0].min, Some(60.0));
        assert_eq!(parts[0].max, Some(72.0));
        assert_eq!(parts[0].first, Some(72.0));
        assert_eq!(parts[0].last, Some(60.0));
        assert_eq!(parts[0].transitions, 1);
    }

    #[test]
    fn prev_value_carries_into_interval_without_samples() {
        let prev = Some(p(-100_000, 5.0));
        let (parts, held) = aggregate(prev, &[], &[t(0), t(60), t(120)], None);
        assert_eq!(parts.len(), 2);
        for q in &parts {
            assert_eq!(q.avg(), Some(5.0));
            assert!(close(q.good_pct(60.0), 100.0));
            assert_eq!(q.samples, 0);
        }
        assert_eq!(held, prev);
    }

    #[test]
    fn unknown_start_and_bad_quality_reduce_coverage() {
        let bad = Point {
            ts: t(30),
            value: Some(99.0),
            good: false,
        };
        let s = [p(10, 1.0), bad, p(50, 3.0)];
        let (parts, _) = aggregate(None, &s, &[t(0), t(60)], None);
        let q = parts[0];
        // good: 10..30 at 1.0, 50..60 at 3.0
        assert!(close(q.good_secs, 30.0));
        assert!(close(q.avg().expect("avg"), (20.0 + 30.0) / 30.0));
        assert!(close(q.good_pct(60.0), 50.0));
        assert_eq!(q.max, Some(3.0), "bad value 99 must not count");
    }

    #[test]
    fn minutes_merge_into_hour() {
        let mut s = Vec::new();
        for k in 0..200 {
            s.push(p(k * 17, (k % 13) as f64));
        }
        let minutes: Vec<_> = (0..=60).map(|m| t(0) + Duration::minutes(m)).collect();
        let (parts, _) = aggregate(Some(p(-5, 4.0)), &s, &minutes, Some(Duration::seconds(12)));
        let merged = parts.iter().skip(1).fold(parts[0], |acc, q| acc.merge(q));
        let (hour, _) = aggregate(
            Some(p(-5, 4.0)),
            &s,
            &[t(0), t(3600)],
            Some(Duration::seconds(12)),
        );
        let h = hour[0];
        assert!(close(merged.tw_sum, h.tw_sum));
        assert!(close(merged.good_secs, h.good_secs));
        assert_eq!(merged.min, h.min);
        assert_eq!(merged.max, h.max);
        assert_eq!(merged.first, h.first);
        assert_eq!(merged.last, h.last);
        assert_eq!(merged.samples, h.samples);
        assert!(close(merged.increase, h.increase));
        assert_eq!(merged.transitions, h.transitions);
    }

    #[test]
    fn counter_increase_survives_reset() {
        let s = [p(0, 100.0), p(10, 150.0), p(20, 5.0), p(30, 25.0)];
        let (parts, _) = aggregate(Some(p(-1, 90.0)), &s, &[t(0), t(60)], None);
        assert!(close(parts[0].increase, 10.0 + 50.0 + 5.0 + 20.0));
    }

    #[test]
    fn stale_value_expires() {
        // One sample, then nothing for an hour: with a 15-minute hold only
        // the first 15 minutes count.
        let prev = Some(p(0, 10.0));
        let (parts, _) = aggregate(prev, &[], &[t(0), t(3600)], Some(Duration::minutes(15)));
        assert!(close(parts[0].good_secs, 900.0));
        assert!(close(parts[0].good_pct(3600.0), 25.0));
        assert_eq!(parts[0].avg(), Some(10.0));
        assert_eq!(parts[0].last, None);
        // Expired before the interval: nothing at all.
        let (parts, _) = aggregate(prev, &[], &[t(3600), t(7200)], Some(Duration::minutes(15)));
        assert_eq!(parts[0].avg(), None);
        assert_eq!(parts[0].min, None);
        // A new sample after the gap does not count as an increase.
        let s = [p(4000, 50.0)];
        let (parts, _) = aggregate(prev, &s, &[t(3600), t(7200)], Some(Duration::minutes(15)));
        assert!(close(parts[0].increase, 0.0));
        assert_eq!(parts[0].transitions, 0);
        // The new sample is held for 15 minutes too.
        assert!(close(parts[0].good_secs, 900.0));
    }

    #[test]
    fn digital_on_time_and_switchings() {
        let s = [p(0, 0.0), p(600, 1.0), p(1800, 0.0), p(3000, 1.0)];
        let (parts, _) = aggregate(None, &s, &[t(0), t(3600)], None);
        assert!(close(parts[0].tw_sum, 1200.0 + 600.0), "seconds on");
        assert_eq!(parts[0].transitions, 3);
    }
}
