//! From stored samples to rows. The historian stores a value when it changed, so a value
//! holds until the next one.

use super::book::Cell;
use chrono::{DateTime, Utc};
use serde::Deserialize;
use skipper_historian::reader::HistoryPoint;

#[derive(Debug, Clone, Copy, Default, PartialEq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum How {
    /// A row for every moment that one of the tags changed.
    #[default]
    Changes,
    /// The value at fixed moments.
    Last,
    /// The average over every interval, weighted by how long each value lasted.
    Average,
}

/// A value from a moment on; empty while the quality is bad.
pub struct Point {
    ts: DateTime<Utc>,
    value: Cell,
}

impl From<HistoryPoint> for Point {
    fn from(p: HistoryPoint) -> Point {
        let value = match (p.quality.is_good(), p.value_num, p.value_text) {
            (true, Some(n), _) => Cell::Number(n),
            // Texts are stored in quotes.
            (true, None, Some(t)) => Cell::Text(t.trim_matches('\'').to_string()),
            _ => Cell::Empty,
        };
        Point { ts: p.ts, value }
    }
}

/// Goes through the points of one tag once.
struct Walk<'a> {
    points: &'a [Point],
    next: usize,
}

impl Walk<'_> {
    /// The value at `t`; `t` never goes back.
    fn at(&mut self, t: DateTime<Utc>) -> Cell {
        while self.points.get(self.next).is_some_and(|p| p.ts <= t) {
            self.next += 1;
        }
        self.current()
    }

    fn current(&self) -> Cell {
        match self.next.checked_sub(1) {
            Some(i) => self.points[i].value.clone(),
            None => Cell::Empty,
        }
    }

    /// Average from `a` to `b`. For a text, the value at the start.
    fn average(&mut self, a: DateTime<Utc>, b: DateTime<Utc>) -> Cell {
        let start = self.at(a);
        let (mut sum, mut time, mut from, mut now) = (0.0, 0.0, a, start.clone());
        loop {
            let next = self.points.get(self.next).filter(|p| p.ts < b);
            let until = next.map_or(b, |p| p.ts);
            if let Cell::Number(n) = now {
                let ms = (until - from).num_microseconds().unwrap_or(0) as f64;
                sum += n * ms;
                time += ms;
            }
            let Some(p) = next else { break };
            (from, now) = (p.ts, p.value.clone());
            self.next += 1;
        }
        match start {
            Cell::Text(_) => start,
            _ if time > 0.0 => Cell::Number(sum / time),
            _ => Cell::Empty,
        }
    }
}

/// The rows from `from` up to `to`, and whether there were more than `limit`.
pub fn rows(
    pens: &[Vec<Point>],
    from: DateTime<Utc>,
    to: DateTime<Utc>,
    how: How,
    every: i64,
    limit: usize,
) -> (Vec<Vec<Cell>>, bool) {
    let mut walks: Vec<Walk> = pens.iter().map(|p| Walk { points: p, next: 0 }).collect();
    let mut out = Vec::new();
    if how == How::Changes {
        let all = pens.iter().flatten().map(|p| p.ts.max(from));
        let mut times: Vec<_> = all.collect();
        times.sort_unstable();
        times.dedup();
        for t in times.iter().take(limit) {
            let mut row = vec![Cell::Time(*t)];
            row.extend(walks.iter_mut().map(|w| w.at(*t)));
            out.push(row);
        }
        return (out, times.len() > limit);
    }
    // On whole intervals: 10:00, 10:15, ... whatever the start of the period is.
    let first = from.timestamp().div_euclid(every) * every;
    let step = chrono::Duration::seconds(every);
    let mut t = DateTime::from_timestamp(first, 0).unwrap_or(from);
    while t < to {
        if out.len() == limit {
            return (out, true);
        }
        let (a, b) = (t.max(from), (t + step).min(to));
        let mut row = vec![Cell::Time(t)];
        row.extend(walks.iter_mut().map(|w| match how {
            How::Average => w.average(a, b),
            _ => w.at(a),
        }));
        out.push(row);
        t += step;
    }
    (out, false)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(s: i64) -> DateTime<Utc> {
        DateTime::from_timestamp(1_800_000_000 + s, 0).unwrap_or_default()
    }

    fn pen(points: &[(i64, Option<f64>)]) -> Vec<Point> {
        let point = |(s, v): &(i64, Option<f64>)| Point {
            ts: at(*s),
            value: v.map_or(Cell::Empty, Cell::Number),
        };
        points.iter().map(point).collect()
    }

    fn run(pens: &[Vec<Point>], how: How, every: i64) -> Vec<(i64, Vec<Option<f64>>)> {
        let (rows, more) = rows(pens, at(0), at(180), how, every, 100);
        assert!(!more);
        let number = |c: &Cell| match c {
            Cell::Number(n) => Some(*n),
            _ => None,
        };
        rows.iter()
            .map(|r| {
                let Cell::Time(t) = r[0] else {
                    panic!("no time")
                };
                (
                    (t - at(0)).num_seconds(),
                    r[1..].iter().map(number).collect(),
                )
            })
            .collect()
    }

    #[test]
    fn values_hold_until_the_next_one() {
        // The first was stored an hour before the period; the quality is bad from 60 to 90.
        let a = pen(&[(-3600, Some(10.0)), (60, None), (90, Some(20.0))]);
        let b = pen(&[(30, Some(1.0))]);
        let pens = [a, b];
        assert_eq!(
            run(&pens, How::Changes, 60),
            [
                (0, vec![Some(10.0), None]),
                (30, vec![Some(10.0), Some(1.0)]),
                (60, vec![None, Some(1.0)]),
                (90, vec![Some(20.0), Some(1.0)]),
            ]
        );
        assert_eq!(
            run(&pens, How::Last, 60),
            [
                (0, vec![Some(10.0), None]),
                (60, vec![None, Some(1.0)]),
                (120, vec![Some(20.0), Some(1.0)]),
            ]
        );
    }

    #[test]
    fn averages_are_weighted_by_time() {
        // 10 for 45 s and 50 for 15 s; without weighing it would be 30.
        let pens = [pen(&[(0, Some(10.0)), (45, Some(50.0)), (130, None)])];
        assert_eq!(
            run(&pens, How::Average, 60),
            [
                (0, vec![Some(20.0)]),
                (60, vec![Some(50.0)]),
                (120, vec![Some(50.0)]),
            ]
        );
    }

    #[test]
    fn stops_at_the_limit() {
        let pens = [pen(&[(0, Some(1.0)), (1, Some(2.0)), (2, Some(3.0))])];
        for how in [How::Changes, How::Last] {
            let (r, more) = rows(&pens, at(0), at(180), how, 1, 2);
            assert_eq!((r.len(), more), (2, true));
        }
    }
}
