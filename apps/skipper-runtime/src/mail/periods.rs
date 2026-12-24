//! Mails about events: periods in which a condition is true, such as a line that stands still
//! (see [`crate::calc::events`]).
//!
//! The server that calculates a condition mails its events. What was mailed is in the history
//! database per rule and event, not per server, so a condition can move to another server.

use super::watch::on_duty;
use super::Rule;
use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use skipper_core::i18n::Translations;
use std::collections::{BTreeMap, HashMap, HashSet};
use tokio_postgres::{Client, Error, Transaction};

/// An event that was long enough only longer ago than this is no longer news. It comes from
/// values that were late, or from a calculation over the past.
const NEWS: Duration = Duration::hours(1);

/// The part of a rule about events.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct EventRule {
    /// Tags of the conditions. Empty: all of them.
    pub conditions: Vec<String>,
    /// Only when it lasts this long.
    pub after_min: u16,
    /// Only when nobody has chosen a reason by then.
    pub no_reason: bool,
    /// Also when it is over.
    pub over: bool,
}

impl EventRule {
    pub fn check(&self) -> Result<(), String> {
        if self.after_min > 1440 {
            return Err("at most 1440 minutes".into());
        }
        if self.conditions.len() > 200 {
            return Err("at most 200 conditions".into());
        }
        Ok(())
    }
}

/// An event as it is now.
#[derive(Debug, Clone, PartialEq)]
pub struct Period {
    pub id: i64,
    pub tag: String,
    /// What the condition says about itself.
    pub description: String,
    pub descriptions: Translations,
    pub began: DateTime<Utc>,
    pub ended: Option<DateTime<Utc>>,
    /// Up to where the conditions are calculated: one that goes on was still true then.
    pub until: DateTime<Utc>,
    /// It does not count when it is shorter.
    pub min: Duration,
    pub reason: Option<String>,
    pub comment: String,
}

impl Period {
    pub fn lasted(&self) -> Duration {
        self.ended.unwrap_or(self.until) - self.began
    }
}

/// Rule and event, and whether there is nothing more to mail about it.
pub type Told = ((i64, i64), bool);

/// What a rule has to mail now: events that are news, and those that are over. `told`: what it
/// mailed before.
fn due(
    r: &Rule,
    list: &[Period],
    told: &HashMap<(i64, i64), bool>,
    now: DateTime<Utc>,
    zone: chrono_tz::Tz,
) -> Vec<Period> {
    let Some(e) = r.events.as_ref().filter(|_| r.enabled) else {
        return Vec::new();
    };
    let wanted = |p: &&Period| match told.get(&(r.id, p.id)) {
        Some(done) => !done && e.over && p.ended.is_some(),
        None => {
            let wait = p.min.max(Duration::minutes(e.after_min.into()));
            (e.conditions.is_empty() || e.conditions.contains(&p.tag))
                && p.lasted() >= wait
                && (p.ended.is_none() || now - (p.began + wait) < NEWS)
                && !(e.no_reason && p.reason.is_some())
                && p.began >= r.since
                && on_duty(r, p.began, zone)
        }
    };
    list.iter().filter(wanted).cloned().collect()
}

/// After mailing `p`: is that all there is to say?
pub fn done(r: &Rule, p: &Period) -> bool {
    p.ended.is_some() || !r.events.as_ref().is_some_and(|e| e.over)
}

/// Per rule what there is to mail, about the conditions that this server calculates (`own`,
/// with what they say about themselves).
pub async fn read(
    c: &Client,
    rules: &[Rule],
    own: &HashMap<String, (String, Translations)>,
    now: DateTime<Utc>,
    zone: chrono_tz::Tz,
) -> Result<BTreeMap<i64, Vec<Period>>, Error> {
    if own.is_empty() || !there(c).await? {
        return Ok(BTreeMap::new());
    }
    let names: Vec<&str> = own.keys().map(String::as_str).collect();
    let rows = c
        .query(
            "SELECT e.id, t.name, e.began, e.ended, p.until, e.min_s, r.grp, r.reason, e.comment
               FROM event e JOIN tag t ON t.id = e.tag_id CROSS JOIN calc_progress p
               LEFT JOIN event_reason r ON r.id = e.reason_id
              WHERE NOT e.dropped AND t.name = ANY($1)
                AND (e.ended IS NULL OR e.ended > $2
                     OR e.id IN (SELECT event FROM mail_event WHERE NOT done))
              ORDER BY e.began",
            &[&names, &(now - NEWS)],
        )
        .await?;
    let list: Vec<Period> = rows
        .iter()
        .map(|r| {
            let tag: String = r.get(1);
            let group: Option<String> = r.get(6);
            let reason: Option<String> = r.get(7);
            let (description, descriptions) = own.get(&tag).cloned().unwrap_or_default();
            Period {
                id: r.get(0),
                description,
                descriptions,
                tag,
                began: r.get(2),
                ended: r.get(3),
                until: r.get(4),
                min: Duration::seconds(r.get::<_, i32>(5).into()),
                reason: reason.map(|r| match group.filter(|g| !g.is_empty()) {
                    Some(g) => format!("{g}: {r}"),
                    None => r,
                }),
                comment: r.get(8),
            }
        })
        .collect();
    let ids: Vec<i64> = list.iter().map(|p| p.id).collect();
    let told = c
        .query(
            "SELECT rule, event, done FROM mail_event WHERE event = ANY($1)",
            &[&ids],
        )
        .await?;
    let told = told
        .iter()
        .map(|r| ((r.get(0), r.get(1)), r.get(2)))
        .collect();
    Ok(rules
        .iter()
        .map(|r| (r.id, due(r, &list, &told, now, zone)))
        .filter(|(_, l)| !l.is_empty())
        .collect())
}

async fn there(c: &Client) -> Result<bool, Error> {
    let r = c
        .query_one("SELECT to_regclass('event') IS NOT NULL", &[])
        .await?;
    Ok(r.get(0))
}

pub async fn save(tx: &Transaction<'_>, told: &[Told]) -> Result<(), Error> {
    for ((rule, event), done) in told {
        tx.execute(
            "INSERT INTO mail_event (rule, event, done) VALUES ($1, $2, $3)
             ON CONFLICT (rule, event) DO UPDATE SET done = $3",
            &[rule, event, done],
        )
        .await?;
    }
    Ok(())
}

/// The conditions there are, for the settings.
pub async fn conditions(c: &Client) -> Result<Vec<String>, Error> {
    if !there(c).await? {
        return Ok(Vec::new());
    }
    let rows = c
        .query(
            "SELECT DISTINCT t.name FROM event_tag e JOIN tag t ON t.id = e.tag_id ORDER BY 1",
            &[],
        )
        .await?;
    Ok(rows.iter().map(|r| r.get(0)).collect())
}

/// The tags in `rules` that are worth a look; none when no rule is about events.
pub fn asked(rules: &[Rule]) -> Option<HashSet<&str>> {
    let mut all = HashSet::new();
    let mut any = false;
    for e in rules
        .iter()
        .filter(|r| r.enabled)
        .filter_map(|r| r.events.as_ref())
    {
        if e.conditions.is_empty() {
            return Some(HashSet::new());
        }
        any = true;
        all.extend(e.conditions.iter().map(String::as_str));
    }
    any.then_some(all)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ZONE: chrono_tz::Tz = chrono_tz::Europe::Amsterdam;

    fn at(minute: i64) -> DateTime<Utc> {
        // Monday 09:00 in Amsterdam.
        DateTime::from_timestamp(1_798_444_800, 0).unwrap_or_default() + Duration::minutes(minute)
    }

    fn rule(events: EventRule) -> Rule {
        Rule {
            id: 1,
            alarms: false,
            events: Some(events),
            since: at(-600),
            ..Rule::default()
        }
    }

    fn period(began: i64, ended: Option<i64>, until: i64) -> Period {
        Period {
            id: 7,
            tag: "PA100100_Stop.Active".into(),
            description: String::new(),
            descriptions: Default::default(),
            began: at(began),
            ended: ended.map(at),
            until: at(until),
            min: Duration::minutes(1),
            reason: None,
            comment: String::new(),
        }
    }

    fn news(r: &Rule, p: &Period, told: Option<bool>, now: i64) -> bool {
        let told = told.map(|d| ((1, 7), d)).into_iter().collect();
        !due(r, std::slice::from_ref(p), &told, at(now), ZONE).is_empty()
    }

    #[test]
    fn long_enough_and_once() {
        let r = rule(EventRule {
            after_min: 15,
            ..EventRule::default()
        });
        assert!(!news(&r, &period(0, None, 14), None, 14));
        assert!(news(&r, &period(0, None, 15), None, 15));
        assert!(!news(&r, &period(0, Some(10), 20), None, 20), "short");
        assert!(news(&r, &period(0, Some(15), 20), None, 20), "just over");
        assert!(!news(&r, &period(0, None, 30), Some(true), 30));
        // The calculation was behind: nobody knows whether it still goes on.
        assert!(!news(&r, &period(0, None, 5), None, 180));
        // Its own minimum counts when that is longer.
        let r = rule(EventRule::default());
        assert!(!news(&r, &period(0, None, 0), None, 1));
        assert!(news(&r, &period(0, None, 1), None, 1));
    }

    #[test]
    fn over_only_when_it_was_mailed() {
        let r = rule(EventRule {
            over: true,
            ..EventRule::default()
        });
        assert!(!news(&r, &period(0, None, 30), Some(false), 30));
        assert!(news(&r, &period(0, Some(300), 300), Some(false), 900));
        assert!(!news(&r, &period(0, Some(30), 31), Some(true), 31));
        assert!(!done(&r, &period(0, None, 5)) && done(&r, &period(0, Some(5), 5)));
        assert!(done(&rule(EventRule::default()), &period(0, None, 5)));
    }

    #[test]
    fn not_the_past_nor_others() {
        let r = rule(EventRule::default());
        assert!(!news(&r, &period(0, Some(10), 90), None, 90), "long ago");
        assert!(news(&r, &period(-500, None, 0), None, 0), "still going on");
        assert!(
            !news(&r, &period(-700, None, 0), None, 0),
            "older than the rule"
        );
        let e = |conditions: &[&str], no_reason| {
            rule(EventRule {
                conditions: conditions.iter().map(|s| s.to_string()).collect(),
                no_reason,
                ..EventRule::default()
            })
        };
        let mut p = period(0, None, 5);
        assert!(!news(&e(&["PA100200_Stop.Active"], false), &p, None, 5));
        assert!(news(&e(&["PA100100_Stop.Active"], true), &p, None, 5));
        p.reason = Some("Technical: Pump".into());
        assert!(!news(&e(&[], true), &p, None, 5));
        assert!(news(&e(&[], false), &p, None, 5));
        let evening = Rule {
            from: chrono::NaiveTime::from_hms_opt(17, 0, 0).unwrap_or_default(),
            ..r
        };
        assert!(!news(&evening, &p, None, 5));
    }
}
