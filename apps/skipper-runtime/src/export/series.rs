//! From stored samples to rows. The historian stores a value when it changed, so a value
//! holds until the next one.

use super::book::Cell;
use chrono::{DateTime, Days, NaiveTime, TimeDelta, TimeZone, Utc};
use chrono_tz::Tz;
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

/// Seconds in the longest interval.
pub const DAY: i64 = 86_400;

/// The start of the interval that `t` is in: 10:00, 10:15, ... on whole hours, and a day at
/// midnight on the clock of the reader.
fn floor(t: DateTime<Utc>, every: i64, zone: Tz) -> DateTime<Utc> {
    if every == DAY {
        return midnight(t, zone, 0);
    }
    DateTime::from_timestamp(t.timestamp().div_euclid(every) * every, 0).unwrap_or(t)
}

/// Midnight of the day of `t`, `days` later.
fn midnight(t: DateTime<Utc>, zone: Tz, days: u64) -> DateTime<Utc> {
    let day = t.with_timezone(&zone).date_naive() + Days::new(days);
    let at = |h| {
        zone.from_local_datetime(&(day.and_time(NaiveTime::MIN) + TimeDelta::hours(h)))
            .earliest()
    };
    // Where the clock goes forward at midnight, that day starts at one.
    at(0).or_else(|| at(1)).map_or(t, |x| x.to_utc())
}

fn next(t: DateTime<Utc>, every: i64, zone: Tz) -> DateTime<Utc> {
    match every {
        DAY => midnight(t, zone, 1),
        _ => t + TimeDelta::seconds(every),
    }
}

/// The end of the first `n` intervals of a period from `from`.
pub fn after(from: DateTime<Utc>, every: i64, zone: Tz, n: usize) -> Option<DateTime<Utc>> {
    let start = floor(from, every, zone);
    if every == DAY {
        return Some(midnight(start, zone, n as u64));
    }
    start.checked_add_signed(TimeDelta::seconds(every.checked_mul(n as i64)?))
}

/// The rows of a period, and whether there were more than `limit`. `every` is the interval in
/// seconds, with the time zone of the reader.
pub fn rows(
    pens: &[Vec<Point>],
    (from, to): (DateTime<Utc>, DateTime<Utc>),
    how: How,
    (every, zone): (i64, Tz),
    limit: usize,
) -> (Vec<Vec<Cell>>, bool) {
    let mut walks: Vec<Walk> = pens.iter().map(|p| Walk { points: p, next: 0 }).collect();
    let mut out = Vec::new();
    if how == How::Changes {
        let all = pens.iter().flatten().map(|p| p.ts.max(from));
        let mut times: Vec<_> = all.filter(|t| *t < to).collect();
        times.sort_unstable();
        times.dedup();
        for t in times.iter().take(limit) {
            let mut row = vec![Cell::Time(*t)];
            row.extend(walks.iter_mut().map(|w| w.at(*t)));
            out.push(row);
        }
        return (out, times.len() > limit);
    }
    let mut t = floor(from, every, zone);
    while t < to {
        if out.len() == limit {
            return (out, true);
        }
        let end = next(t, every, zone);
        let (a, b) = (t.max(from), end.min(to));
        let mut row = vec![Cell::Time(t)];
        row.extend(walks.iter_mut().map(|w| match how {
            How::Average => w.average(a, b),
            _ => w.at(a),
        }));
        out.push(row);
        t = end;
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
        let (rows, more) = rows(pens, (at(0), at(180)), how, (every, Tz::UTC), 100);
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
    fn a_day_is_a_day_on_the_clock() {
        // The clock goes forward in the night of 27 to 28 March 2027: that day has 23 hours.
        let utc = |s: &str| s.parse::<DateTime<Utc>>().expect("time");
        let (from, to) = (utc("2027-03-27T09:00:00Z"), utc("2027-03-29T09:00:00Z"));
        let zone = Tz::Europe__Amsterdam;
        let pens = [vec![Point {
            ts: from,
            value: Cell::Number(1.0),
        }]];
        let (r, more) = rows(&pens, (from, to), How::Average, (DAY, zone), 10);
        let times: Vec<_> = r.iter().map(|r| r[0].clone()).collect();
        let days = [
            "2027-03-26T23:00:00Z",
            "2027-03-27T23:00:00Z",
            "2027-03-28T22:00:00Z",
        ];
        assert_eq!(times, days.map(|d| Cell::Time(utc(d))));
        assert!(!more);
        assert_eq!(after(from, DAY, zone, 2), Some(utc(days[2])));
        assert_eq!(after(from, 3600, zone, 2), Some(from + TimeDelta::hours(2)));
    }

    #[test]
    fn stops_at_the_limit() {
        let pens = [pen(&[(0, Some(1.0)), (1, Some(2.0)), (2, Some(3.0))])];
        for how in [How::Changes, How::Last] {
            let (r, more) = rows(&pens, (at(0), at(180)), how, (1, Tz::UTC), 2);
            assert_eq!((r.len(), more), (2, true));
        }
    }
}
