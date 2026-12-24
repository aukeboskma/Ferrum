//! The stored values of one tag, prepared for quick answers about any period.
//!
//! A stored value holds until the next one: the historian only stores changes. Running sums
//! are kept with every value, so an average over a week costs as much as one over a minute.

/// Values per block of which the extremes are kept.
const BLOCK: usize = 64;

/// Times are microseconds since 1970, as the database keeps them.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Series {
    points: Vec<Point>,
    /// Lowest and highest value of every full or partial block.
    blocks: Vec<(f64, f64)>,
    /// The last value that was not missing.
    last_good: Option<f64>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Point {
    ts: i64,
    /// NaN: no (good) value from here on.
    value: f64,
    /// Sums over everything before `ts`, in seconds.
    sums: Sums,
}

/// What happened up to some moment. The difference of two of these describes a period.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Sums {
    /// Value times seconds.
    pub integral: f64,
    /// Seconds with a value.
    pub known: f64,
    /// Seconds with a value other than zero.
    pub on: f64,
    /// Sum of all rises; a counter that starts again counts from zero.
    pub increase: f64,
    /// Times the value went from zero to something else.
    pub starts: f64,
}

impl Sums {
    fn minus(self, o: Sums) -> Sums {
        Sums {
            integral: self.integral - o.integral,
            known: self.known - o.known,
            on: self.on - o.on,
            increase: self.increase - o.increase,
            starts: self.starts - o.starts,
        }
    }
}

fn seconds(us: i64) -> f64 {
    us as f64 / 1e6
}

impl Point {
    fn sums_at(&self, t: i64) -> Sums {
        let mut s = self.sums;
        if !self.value.is_nan() {
            let d = seconds(t - self.ts);
            s.integral += self.value * d;
            s.known += d;
            if self.value != 0.0 {
                s.on += d;
            }
        }
        s
    }
}

impl Series {
    /// Add the next value; `None` is a bad or missing one. Values come in order of time; of
    /// two with the same time the last counts.
    pub fn push(&mut self, ts: i64, value: Option<f64>) {
        let value = value.filter(|v| v.is_finite()).unwrap_or(f64::NAN);
        let mut sums = Sums::default();
        if let Some(p) = self.points.last() {
            if ts < p.ts {
                return;
            }
            if ts == p.ts {
                let same = p.value == value || (p.value.is_nan() && value.is_nan());
                if !same {
                    self.replace_last(ts, value);
                }
                return;
            }
            sums = p.sums_at(ts);
        }
        if let (Some(before), false) = (self.last_good, value.is_nan()) {
            sums.increase += rise(before, value);
            if before == 0.0 && value != 0.0 {
                sums.starts += 1.0;
            }
        }
        if !value.is_nan() {
            self.last_good = Some(value);
        }
        if self.points.len() % BLOCK == 0 {
            self.blocks.push((f64::INFINITY, f64::NEG_INFINITY));
        }
        if let (Some(b), false) = (self.blocks.last_mut(), value.is_nan()) {
            *b = (b.0.min(value), b.1.max(value));
        }
        self.points.push(Point { ts, value, sums });
    }

    fn replace_last(&mut self, ts: i64, value: f64) {
        let mut keep: Vec<(i64, f64)> = self.points.iter().map(|p| (p.ts, p.value)).collect();
        keep.pop();
        keep.push((ts, value));
        *self = Self::rebuilt(keep);
    }

    fn rebuilt(points: impl IntoIterator<Item = (i64, f64)>) -> Self {
        let mut s = Series::default();
        for (ts, v) in points {
            s.push(ts, Some(v));
        }
        s
    }

    pub fn len(&self) -> usize {
        self.points.len()
    }

    pub fn is_empty(&self) -> bool {
        self.points.is_empty()
    }

    pub fn last_ts(&self) -> Option<i64> {
        self.points.last().map(|p| p.ts)
    }

    /// Forget what is not needed for periods that start at `from` or later. Only does
    /// something when at least half can go, so calling it often is cheap.
    pub fn forget_before(&mut self, from: i64) {
        let Some(first) = self.at(from) else { return };
        if first < BLOCK || first * 2 < self.points.len() {
            return;
        }
        *self = Self::rebuilt(self.points[first..].iter().map(|p| (p.ts, p.value)));
    }

    /// Index of the value that holds at `t`.
    fn at(&self, t: i64) -> Option<usize> {
        self.points.partition_point(|p| p.ts <= t).checked_sub(1)
    }

    /// The value that holds at `t`.
    pub fn value(&self, t: i64) -> Option<f64> {
        let v = self.points[self.at(t)?].value;
        (!v.is_nan()).then_some(v)
    }

    /// What happened after `from` up to and including `to`.
    pub fn sums(&self, from: i64, to: i64) -> Sums {
        let up_to = |t| {
            self.at(t)
                .map_or_else(Sums::default, |i| self.points[i].sums_at(t))
        };
        up_to(to).minus(up_to(from))
    }

    /// Lowest and highest value that held between `from` and `to`.
    pub fn extremes(&self, from: i64, to: i64) -> Option<(f64, f64)> {
        let end = self.at(to)? + 1;
        let mut i = self.at(from).unwrap_or(0);
        let mut m = (f64::INFINITY, f64::NEG_INFINITY);
        while i < end {
            if i % BLOCK == 0 && i + BLOCK <= end {
                let b = self.blocks[i / BLOCK];
                m = (m.0.min(b.0), m.1.max(b.1));
                i += BLOCK;
            } else {
                // `min` and `max` skip NaN.
                let v = self.points[i].value;
                m = (m.0.min(v), m.1.max(v));
                i += 1;
            }
        }
        (m.0 <= m.1).then_some(m)
    }
}

/// How much a counter went up. A fall to less than half is a counter that started again;
/// a smaller one is noise.
fn rise(before: f64, now: f64) -> f64 {
    if now >= before {
        now - before
    } else if now >= 0.0 && now < before / 2.0 {
        now
    } else {
        0.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const S: i64 = 1_000_000;

    fn series(points: &[(i64, Option<f64>)]) -> Series {
        let mut s = Series::default();
        for (t, v) in points {
            s.push(t * S, *v);
        }
        s
    }

    #[test]
    fn a_value_holds_until_the_next_one() {
        let s = series(&[(10, Some(2.0)), (20, Some(4.0)), (30, None)]);
        assert_eq!(s.value(9 * S), None);
        assert_eq!(s.value(10 * S), Some(2.0));
        assert_eq!(s.value(29 * S), Some(4.0));
        assert_eq!(s.value(30 * S), None);
        let w = s.sums(15 * S, 40 * S);
        assert_eq!((w.integral, w.known), (5.0 * 2.0 + 10.0 * 4.0, 15.0));
        // Before the first value nothing is known.
        assert_eq!(s.sums(0, 12 * S).known, 2.0);
    }

    #[test]
    fn counters_and_starts() {
        let s = series(&[
            (0, Some(90.0)),
            (1, Some(100.0)),
            (2, Some(99.5)),
            (3, None),
            (4, Some(3.0)),
            (5, Some(5.0)),
        ]);
        let up = s.sums(0, 9 * S).increase;
        assert_eq!(up, 10.0 + 3.0 + 2.0);
        let m = series(&[
            (0, Some(0.0)),
            (1, Some(1.0)),
            (3, Some(0.0)),
            (4, Some(1.0)),
        ]);
        let w = m.sums(0, 6 * S);
        assert_eq!((w.starts, w.on), (2.0, 4.0));
        // The start at the left edge belongs to the period before.
        assert_eq!(m.sums(S, 6 * S).starts, 1.0);
    }

    #[test]
    fn extremes_with_blocks_match_a_plain_search() {
        let mut s = Series::default();
        let v = |i: i64| ((i * 7919) % 1009) as f64;
        for i in 0..1000 {
            s.push(i * S, (i % 13 != 0).then(|| v(i)));
        }
        for (a, b) in [
            (0, 999),
            (5, 70),
            (64, 191),
            (63, 192),
            (500, 500),
            (130, 131),
        ] {
            let want = (a..=b).filter(|i| i % 13 != 0).map(v);
            let (lo, hi) = (
                want.clone().fold(f64::INFINITY, f64::min),
                want.fold(f64::NEG_INFINITY, f64::max),
            );
            let got = s.extremes(a * S, b * S);
            assert_eq!(got, (lo <= hi).then_some((lo, hi)), "{a}..{b}");
        }
    }

    #[test]
    fn same_time_and_forgetting() {
        let mut s = series(&[
            (0, Some(1.0)),
            (1, Some(2.0)),
            (1, Some(3.0)),
            (0, Some(9.0)),
        ]);
        assert_eq!(s.len(), 2);
        assert_eq!(s.value(S), Some(3.0));
        for i in 2..500 {
            s.push(i * S, Some(i as f64));
        }
        let before = s.sums(400 * S, 499 * S);
        s.forget_before(400 * S);
        assert_eq!(s.len(), 100);
        assert_eq!(s.sums(400 * S, 499 * S), before);
    }
}
