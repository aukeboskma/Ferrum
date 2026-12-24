//! Events: the periods in which a calculated tag is true, such as a machine that stands still.
//!
//! They follow from the stored results of the tag and are worked out again when those change,
//! so late values and a calculation over the past also give the right events. What someone
//! filled in stays with the event that covers most of the same time.
//!
//! An event is written when it begins; until it has lasted long enough, readers leave it out
//! ([`VISIBLE`]).

use super::store::{self, time, Row};
use chrono::{DateTime, Utc};
use skipper_model::calc::EventDef;
use tokio_postgres::{Client, Error, Transaction};

/// The year 9999: up to the newest result.
const FAR: i64 = 253_370_764_800_000_000;

pub const MIGRATION: &str = r#"
    CREATE TABLE event_reason (
        id       integer GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
        list     text NOT NULL,
        grp      text NOT NULL DEFAULT '',
        reason   text NOT NULL,
        position integer NOT NULL,
        active   boolean NOT NULL DEFAULT true,
        UNIQUE (list, grp, reason)
    );
    COMMENT ON TABLE event_reason IS
        'Reasons to choose from, per list. One that is taken off the list stays here for the events that have it';
    CREATE TABLE event_tag (
        tag_id integer PRIMARY KEY,
        min_s  integer NOT NULL,
        list   text NOT NULL
    );
    COMMENT ON TABLE event_tag IS 'Tags that give events now, and the list of reasons with each';
    CREATE TABLE event (
        id        bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
        tag_id    integer NOT NULL,
        began     timestamptz NOT NULL,
        ended     timestamptz,
        min_s     integer NOT NULL,
        list      text NOT NULL,
        reason_id integer REFERENCES event_reason,
        comment   text NOT NULL DEFAULT '',
        filled_by text,
        filled_at timestamptz,
        dropped   boolean NOT NULL DEFAULT false,
        changed   timestamptz NOT NULL DEFAULT clock_timestamp()
    );
    CREATE INDEX event_tag_began ON event (tag_id, began);
    CREATE INDEX event_began ON event (began);
    CREATE INDEX event_open ON event (tag_id) WHERE ended IS NULL;
    CREATE INDEX event_changed ON event (changed);
    COMMENT ON TABLE event IS
        'Periods in which a calculated tag is true. It counts once it has lasted min_s seconds';
    COMMENT ON COLUMN event.dropped IS
        'Was there, but not any more after the values were corrected';
"#;

/// Condition for events (`e`) that count.
pub const VISIBLE: &str =
    "(NOT e.dropped AND coalesce(e.ended, now()) - e.began >= make_interval(secs => e.min_s))";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Span {
    began: i64,
    ended: Option<i64>,
}

/// The periods in which the value was true. While it is unknown nothing changes; when it turns
/// out to be false afterwards, the period ended when it became unknown.
fn spans(rows: &[Row]) -> Vec<Span> {
    let mut out = Vec::new();
    let mut began: Option<i64> = None;
    let mut unknown: Option<i64> = None;
    for r in rows {
        match r.value {
            Some(v) if v != 0.0 => {
                began.get_or_insert(r.ts);
                unknown = None;
            }
            Some(_) => {
                if let Some(began) = began.take() {
                    let ended = Some(unknown.unwrap_or(r.ts));
                    out.push(Span { began, ended });
                }
                unknown = None;
            }
            None => {
                unknown.get_or_insert(r.ts);
            }
        }
    }
    if let Some(began) = began {
        out.push(Span { began, ended: None });
    }
    out
}

struct Known {
    id: i64,
    span: Span,
    filled: bool,
    visible: bool,
}

/// Which known event goes on as which period, by the time that they share. One that was filled
/// in goes first. One that is still going on counts up to `now`.
fn pair(new: &[Span], known: &[Known], now: i64) -> Vec<Option<usize>> {
    let shared = |a: &Span, b: &Span| {
        let end = |s: &Span| s.ended.unwrap_or(now.max(s.began));
        end(a).min(end(b)) - a.began.max(b.began)
    };
    let mut all: Vec<(bool, i64, usize, usize)> = Vec::new();
    for (k, old) in known.iter().enumerate() {
        // Both in the order of time.
        let first = new.partition_point(|n| n.ended.is_some_and(|e| e < old.span.began));
        for (n, s) in new.iter().enumerate().skip(first) {
            let time = shared(s, &old.span);
            if time < 0 {
                break;
            }
            all.push((old.filled, time, k, n));
        }
    }
    all.sort_by_key(|(filled, time, ..)| std::cmp::Reverse((*filled, *time)));
    let mut out = vec![None; new.len()];
    let mut used = vec![false; known.len()];
    for (_, _, k, n) in all {
        if !used[k] && out[n].is_none() {
            used[k] = true;
            out[n] = Some(k);
        }
    }
    out
}

/// Work out the events of a tag again from the results of `from` on.
pub async fn sync(tx: &Transaction<'_>, id: i32, def: &EventDef, from: i64) -> Result<(), Error> {
    // Where the period began that `from` is in, if it is in one.
    let before = store::last(tx, &[(id, from - 1)]).await?.remove(&id);
    let covering = match before {
        Some(r) if r.value != Some(0.0) => {
            tx.query_opt(
                "SELECT began, ended FROM event WHERE tag_id = $1 AND began < $2 AND NOT dropped
                  ORDER BY began DESC LIMIT 1",
                &[&id, &time(from)],
            )
            .await?
        }
        _ => None,
    };
    let us = |t: DateTime<Utc>| t.timestamp_micros();
    let a = covering
        // When the value was true, only an event that goes on up to `from`.
        .filter(|r| {
            before.is_some_and(|b| b.value.is_none())
                || r.get::<_, Option<DateTime<Utc>>>(1)
                    .is_none_or(|e| us(e) >= from)
        })
        .map_or(from, |r| us(r.get(0)));
    let rows = store::read(tx, &[(id, a - 1)], FAR, false).await?;
    let mut new = spans(rows.get(&id).map_or(&[], Vec::as_slice));
    let min = i64::from(def.min_s) * 1_000_000;
    new.retain(|s| s.ended.is_none_or(|e| e - s.began >= min));
    let known: Vec<Known> = tx
        .query(
            &format!(
                "SELECT e.id, e.began, e.ended, e.filled_by IS NOT NULL, {VISIBLE} FROM event e
                  WHERE e.tag_id = $1 AND NOT e.dropped AND (e.began >= $2 OR e.ended > $2 OR e.ended IS NULL)
                  ORDER BY e.began"
            ),
            &[&id, &time(a)],
        )
        .await?
        .iter()
        .map(|r| Known {
            id: r.get(0),
            span: Span {
                began: us(r.get(1)),
                ended: r.get::<_, Option<DateTime<Utc>>>(2).map(us),
            },
            filled: r.get(3),
            visible: r.get(4),
        })
        .collect();
    let now = rows.get(&id).and_then(|r| r.last()).map_or(a, |r| r.ts);
    let pairs = pair(&new, &known, now);
    for (i, k) in known.iter().enumerate() {
        if pairs.contains(&Some(i)) {
            continue;
        }
        let sql = if k.filled || k.visible {
            "UPDATE event SET dropped = true, ended = coalesce(ended, began), changed = clock_timestamp() WHERE id = $1"
        } else {
            "DELETE FROM event WHERE id = $1"
        };
        tx.execute(sql, &[&k.id]).await?;
    }
    for (s, k) in new.iter().zip(&pairs) {
        let (began, ended) = (time(s.began), s.ended.map(time));
        let min_s = seconds(def);
        match k.map(|k| &known[k]) {
            Some(k) => {
                tx.execute(
                    "UPDATE event SET began = $2, ended = $3, min_s = $4, list = $5, changed = clock_timestamp()
                      WHERE id = $1 AND (began, ended, min_s, list) IS DISTINCT FROM ($2, $3, $4, $5)",
                    &[&k.id, &began, &ended, &min_s, &def.reasons],
                )
                .await?;
            }
            None => {
                tx.execute(
                    "INSERT INTO event (tag_id, began, ended, min_s, list) VALUES ($1, $2, $3, $4, $5)",
                    &[&id, &began, &ended, &min_s, &def.reasons],
                )
                .await?;
            }
        }
    }
    Ok(())
}

/// The tags that give events from now on. Those of others end.
pub async fn register(c: &mut Client, tags: &[(i32, &EventDef)], at: i64) -> Result<(), Error> {
    let tx = c.transaction().await?;
    tx.execute("DELETE FROM event_tag", &[]).await?;
    for (id, def) in tags {
        tx.execute(
            "INSERT INTO event_tag (tag_id, min_s, list) VALUES ($1, $2, $3)",
            &[id, &seconds(def), &def.reasons],
        )
        .await?;
    }
    tx.execute(
        "UPDATE event SET ended = greatest(began, $1), changed = clock_timestamp()
          WHERE ended IS NULL AND tag_id NOT IN (SELECT tag_id FROM event_tag)",
        &[&time(at)],
    )
    .await?;
    tx.commit().await
}

fn seconds(def: &EventDef) -> i32 {
    i32::try_from(def.min_s).unwrap_or(i32::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(v: &[(i64, Option<f64>)]) -> Vec<Row> {
        v.iter()
            .map(|(ts, value)| Row {
                ts: *ts,
                value: *value,
                quality: 0,
            })
            .collect()
    }

    fn span(began: i64, ended: Option<i64>) -> Span {
        Span { began, ended }
    }

    #[test]
    fn unknown_values_do_not_split_a_period() {
        let on = Some(1.0);
        let off = Some(0.0);
        let r = rows(&[(1, on), (3, None), (4, on), (6, None), (7, None), (9, off)]);
        assert_eq!(spans(&r), [span(1, Some(6))]);
        assert_eq!(
            spans(&rows(&[(1, off), (2, on), (5, None)])),
            [span(2, None)]
        );
        assert_eq!(spans(&rows(&[(1, None), (2, off)])), []);
    }

    #[test]
    fn a_filled_in_event_keeps_the_best_period() {
        let known = |id, began, ended, filled| Known {
            id,
            span: span(began, ended),
            filled,
            visible: true,
        };
        // Split in two: the longest part keeps the reason.
        let new = [span(0, Some(10)), span(20, Some(100))];
        assert_eq!(
            pair(&new, &[known(1, 0, Some(100), true)], 200),
            [None, Some(0)]
        );
        // Two become one: the one with a reason goes on.
        let old = [known(1, 0, Some(60), false), known(2, 70, None, true)];
        assert_eq!(pair(&[span(0, None)], &old, 200), [Some(1)]);
    }
}
