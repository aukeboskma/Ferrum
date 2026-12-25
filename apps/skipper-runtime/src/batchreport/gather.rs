//! Collecting the data of a report.

use super::scope::Scope;
use super::{Action, Alarm, Chart, Note, Report, ReportQ, Run, Step};
use crate::api::{ApiState, ObjectInfo};
use crate::trend::{self, Ev, TrendTag};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use chrono::{DateTime, Utc};
use skipper_alarms::journal::JournalEntry;
use skipper_audit::{AuditQuery, Category};
use skipper_core::i18n::pick;
use skipper_historian::reader;
use std::collections::{BTreeMap, HashMap};
use std::time::Duration;
use tokio_postgres::{Client, Row};
use tracing::warn;

type Pg<T> = Result<T, tokio_postgres::Error>;

/// Pens without a saved choice.
const USUAL_PENS: usize = 8;
const MAX_PENS: usize = 16;
/// Pens in one chart; more lines are hard to tell apart, certainly in print.
const PENS_PER_CHART: usize = 4;
/// Points per curve in the PDF.
const COLUMNS: i64 = 500;
/// Longest list of alarms or actions in a report.
const MAX_ROWS: usize = 5_000;
/// Journal and audit rows read for one report, before the unit is picked out.
const READ_LIMIT: i64 = 50_000;
/// The key of the pens of the report among the phase views ([`crate::steptext`]).
const VIEW: &str = "batch_report";

fn ms(ts: DateTime<Utc>) -> i64 {
    ts.timestamp_millis()
}

fn at(ms: i64) -> DateTime<Utc> {
    DateTime::from_timestamp_millis(ms).unwrap_or_default()
}

fn no_table(e: &tokio_postgres::Error) -> bool {
    e.code() == Some(&tokio_postgres::error::SqlState::UNDEFINED_TABLE)
}

// ---------- batches ----------

/// Which batches [`runs`] looks for.
pub struct Find {
    pub from: DateTime<Utc>,
    pub to: DateTime<Utc>,
    pub unit: Option<String>,
    /// Instead of the period: part of a batch id, work id or product.
    pub search: Option<String>,
    pub limit: i64,
}

/// `keys` selects (unit, batch_id); `filter` picks from the runs of those batches.
fn runs_sql(keys: &str, filter: &str) -> String {
    format!(
        "WITH k AS (SELECT DISTINCT unit, batch_id FROM batch_event WHERE {keys}),
         e AS (SELECT e.*, count(*) FILTER (WHERE level = 'batch' AND event = 'start')
                             OVER (PARTITION BY unit, batch_id ORDER BY ts, id) AS run
                 FROM batch_event e JOIN k USING (unit, batch_id)),
         r AS (SELECT unit, batch_id, min(ts) AS started,
                      max(ts) FILTER (WHERE level = 'batch' AND event IN ('end', 'abort')) AS ended,
                      coalesce(bool_or(level = 'batch' AND event = 'abort'), false) AS aborted,
                      (array_agg(work_id ORDER BY ts DESC, id DESC) FILTER (WHERE work_id IS NOT NULL))[1] AS work_id,
                      (array_agg(product ORDER BY ts DESC, id DESC) FILTER (WHERE product IS NOT NULL))[1] AS product,
                      (array_agg(recipe ORDER BY ts DESC, id DESC) FILTER (WHERE recipe IS NOT NULL))[1] AS recipe,
                      (array_agg(recipe_version ORDER BY ts DESC, id DESC) FILTER (WHERE recipe_version IS NOT NULL))[1] AS recipe_version
                 FROM e GROUP BY unit, batch_id, run),
         b AS (SELECT r.*, CASE WHEN ended IS NULL THEN
                      (SELECT min(n.ts) FROM batch_event n
                        WHERE n.unit = r.unit AND n.level = 'batch' AND n.event = 'start' AND n.ts > r.started)
                      END AS next FROM r)
         SELECT unit, batch_id, work_id, product, recipe, recipe_version, started, ended, aborted, next
           FROM b WHERE {filter} ORDER BY started DESC, unit LIMIT $1"
    )
}

fn run(r: &Row) -> Run {
    let ended: Option<DateTime<Utc>> = r.get(7);
    let next: Option<DateTime<Utc>> = r.get(9);
    // A PLC writes 0 when there is no work order, product or recipe.
    let filled = |i: usize| {
        r.get::<_, Option<String>>(i)
            .filter(|v| !matches!(v.trim(), "" | "0"))
    };
    Run {
        unit: r.get(0),
        batch_id: r.get(1),
        work_id: filled(2),
        product: filled(3),
        recipe: filled(4),
        recipe_version: filled(5),
        start: ms(r.get(6)),
        end: ended.or(next).map(ms),
        status: match (ended, r.get::<_, bool>(8), next) {
            (Some(_), true, _) => "aborted",
            (Some(_), false, _) => "done",
            (None, _, Some(_)) => "no_end",
            (None, _, None) => "running",
        },
    }
}

/// Newest first.
pub async fn runs(client: &Client, f: &Find) -> Pg<Vec<Run>> {
    let rows = match &f.search {
        Some(s) => {
            let like = s
                .replace('\\', "\\\\")
                .replace('%', "\\%")
                .replace('_', "\\_");
            let like = format!("%{like}%");
            let hit = "(batch_id ILIKE $3 OR work_id ILIKE $3 OR product ILIKE $3)";
            let sql = runs_sql(&format!("($2::text IS NULL OR unit = $2) AND {hit}"), hit);
            client.query(&sql, &[&f.limit, &f.unit, &like]).await
        }
        // A batch without any event for a month is not found by its period.
        None => {
            let sql = runs_sql(
                "($2::text IS NULL OR unit = $2) AND ts >= $3::timestamptz - interval '31 days' AND ts < $4::timestamptz",
                "started < $4 AND coalesce(ended, next, 'infinity') >= $3",
            );
            client
                .query(&sql, &[&f.limit, &f.unit, &f.from, &f.to])
                .await
        }
    };
    match rows {
        Ok(rows) => Ok(rows.iter().map(run).collect()),
        // No batch was ever recorded.
        Err(e) if no_table(&e) => Ok(Vec::new()),
        Err(e) => Err(e),
    }
}

async fn same_work(client: &Client, of: &Run) -> Pg<Vec<Run>> {
    let Some(work) = of.work_id.as_deref() else {
        return Ok(Vec::new());
    };
    let rows = client
        .query(
            &runs_sql("work_id = $2", "work_id = $2"),
            &[&200_i64, &work],
        )
        .await?;
    let mut out: Vec<Run> = rows.iter().map(run).collect();
    out.retain(|r| (&r.unit, &r.batch_id, r.start) != (&of.unit, &of.batch_id, of.start));
    out.reverse();
    Ok(out)
}

/// The events of one run, cut at the batch starts. `start` in ms, `None` = the last run.
fn pick_run(events: Vec<Ev>, start: Option<i64>) -> Vec<Ev> {
    let mut runs: Vec<Vec<Ev>> = Vec::new();
    for e in events {
        let first = e.level == "batch" && e.event == "start";
        match runs.last_mut() {
            Some(r) if !first => r.push(e),
            _ => runs.push(vec![e]),
        }
    }
    match start {
        None => runs.pop(),
        Some(s) => runs
            .into_iter()
            .find(|r| r.first().is_some_and(|e| e.ts == s)),
    }
    .unwrap_or_default()
}

async fn events(client: &Client, unit: &str, batch: &str) -> Pg<Vec<Ev>> {
    let rows = client
        .query(
            "SELECT ts, unit, work_id, batch_id, level, element, step_no, event, product, recipe
               FROM batch_event WHERE batch_id = $1 AND unit = $2 ORDER BY ts, id",
            &[&batch, &unit],
        )
        .await?;
    Ok(rows
        .iter()
        .map(|r| Ev {
            ts: ms(r.get(0)),
            unit: r.get(1),
            work_id: r.get(2),
            batch_id: r.get(3),
            level: r.get(4),
            element: r.get(5),
            step_no: r.get(6),
            event: r.get(7),
            product: r.get(8),
            recipe: r.get(9),
        })
        .collect())
}

/// The run on its own, with what [`runs`] knows and the event list does not.
pub async fn run_of(client: &Client, unit: &str, batch: &str, start: i64) -> Pg<Option<Run>> {
    let sql = runs_sql("unit = $2 AND batch_id = $3", "true");
    let rows = client.query(&sql, &[&10_000_i64, &unit, &batch]).await?;
    Ok(rows.iter().map(run).find(|r| r.start == start))
}

// ---------- alarms ----------

/// Journal of the unit from `from` to `to`, oldest first, and for every alarm the part from
/// the last time it came up before `from`: it can still be active.
async fn journal(
    client: &Client,
    scope: &Scope,
    from: DateTime<Utc>,
    to: DateTime<Utc>,
) -> Pg<(Vec<JournalEntry>, bool)> {
    let known = client
        .query(
            "SELECT DISTINCT tag FROM alarm_event WHERE ts >= $1::timestamptz - interval '30 days' AND ts < $2",
            &[&from, &to],
        )
        .await?;
    let tags: Vec<String> = known
        .iter()
        .map(|r| r.get(0))
        .filter(|t: &String| scope.has(t))
        .collect();
    let rows = client
        .query(
            "WITH last AS (SELECT tag, alarm, max(ts) AS ts FROM alarm_event
                            WHERE tag = ANY($1) AND event = 'raised'
                              AND ts >= $2::timestamptz - interval '30 days' AND ts < $2
                            GROUP BY tag, alarm)
             SELECT e.id, e.ts, e.tag, e.alarm, e.event, e.priority, e.message, e.value, e.user_name
               FROM alarm_event e LEFT JOIN last USING (tag, alarm)
              WHERE e.tag = ANY($1) AND e.ts >= $2::timestamptz - interval '30 days' AND e.ts < $3
                AND e.ts >= coalesce(last.ts, $2) AND e.event IN ('raised', 'cleared', 'acked', 'normal')
              ORDER BY e.ts, e.id LIMIT $4",
            &[&tags, &from, &to, &READ_LIMIT],
        )
        .await?;
    let cut = rows.len() as i64 == READ_LIMIT;
    let entries = rows
        .iter()
        .map(|r| JournalEntry {
            id: r.get(0),
            ts: r.get(1),
            tag: r.get(2),
            alarm: r.get(3),
            event: r.get(4),
            priority: r.get(5),
            message: r.get(6),
            value: r.get(7),
            user: r.get(8),
            reason: None,
            until: None,
        })
        .collect();
    Ok((entries, cut))
}

/// One row per time that an alarm came up. Alarms that were over before `from` are dropped.
fn fold_alarms(entries: &[JournalEntry], from: i64) -> Vec<Alarm> {
    let mut out: Vec<Alarm> = Vec::new();
    let mut of: HashMap<(&str, &str), Vec<usize>> = HashMap::new();
    for e in entries {
        let t = ms(e.ts);
        let rows = of.entry((&e.tag, &e.alarm)).or_default();
        match e.event.as_str() {
            "raised" => {
                rows.push(out.len());
                out.push(Alarm {
                    tag: e.tag.clone(),
                    alarm: e.alarm.clone(),
                    priority: e.priority,
                    message: e.message.clone(),
                    value: e.value.clone(),
                    raised: t,
                    cleared: None,
                    acked: None,
                    acked_by: None,
                });
            }
            // `normal` alone: the alarm was removed from the model while active.
            "cleared" | "normal" => {
                if let Some(a) = rows.last().map(|i| &mut out[*i]) {
                    a.cleared.get_or_insert(t);
                }
            }
            // One acknowledgement covers every time it came up since the last one.
            "acked" => {
                for i in rows.iter().rev() {
                    let a = &mut out[*i];
                    if a.acked.is_some() {
                        break;
                    }
                    a.acked = Some(t);
                    a.acked_by.clone_from(&e.user);
                }
            }
            _ => {}
        }
    }
    out.retain(|a| a.raised >= from || a.cleared.is_none_or(|c| c >= from));
    out.sort_by_key(|a| a.raised);
    out
}

// ---------- actions and notes ----------

async fn actions(
    log: &skipper_audit::AuditLog,
    scope: &Scope,
    from: DateTime<Utc>,
    to: DateTime<Utc>,
    units: &BTreeMap<String, TrendTag>,
) -> Result<(Vec<Action>, bool), skipper_audit::AuditError> {
    let mut out = Vec::new();
    let mut cut = false;
    for category in [Category::OperatorAction, Category::Alarm] {
        let list = log
            .query(&AuditQuery {
                from: Some(from),
                to: Some(to),
                category: Some(category),
                limit: READ_LIMIT,
                ..Default::default()
            })
            .await?;
        cut |= list.len() as i64 == READ_LIMIT;
        for e in list.into_iter().map(|e| e.event) {
            let Some(tag) = e.object.filter(|t| scope.has(t)) else {
                continue;
            };
            // Notes and acknowledgements have their own place in the report.
            if e.action.starts_with("note") || (e.action == "ack" && e.comment.is_none()) {
                continue;
            }
            out.push(Action {
                t: ms(e.ts),
                user: e.user,
                second: e
                    .details
                    .as_ref()
                    .and_then(|d| d["second"].as_str())
                    .map(Into::into),
                station: e.station,
                unit: units.get(&tag).and_then(|t| t.unit.clone()),
                tag,
                action: e.action,
                old: e.old_value,
                new: e.new_value,
                comment: e.comment,
                failed: (e.outcome != "success").then(|| {
                    let why = e.outcome.strip_prefix("failure: ");
                    why.unwrap_or(&e.outcome).to_string()
                }),
            });
        }
    }
    out.sort_by_key(|a| a.t);
    Ok((out, cut))
}

/// Notes in the period about this unit, and those that are not about a tag.
async fn notes(
    client: &Client,
    scope: &Scope,
    from: DateTime<Utc>,
    to: DateTime<Utc>,
) -> Pg<Vec<Note>> {
    let rows = client
        .query(
            "SELECT ts, ts_end, tag, text, user_name FROM trend_note
              WHERE removed_at IS NULL AND ts < $2 AND coalesce(ts_end, ts) >= $1 ORDER BY ts",
            &[&from, &to],
        )
        .await;
    let rows = match rows {
        Ok(r) => r,
        // Nobody wrote a note yet.
        Err(e) if no_table(&e) => return Ok(Vec::new()),
        Err(e) => return Err(e),
    };
    Ok(rows
        .iter()
        .map(|r| Note {
            t: ms(r.get(0)),
            end: r.get::<_, Option<DateTime<Utc>>>(1).map(ms),
            tag: r.get(2),
            text: r.get(3),
            user: r.get(4),
        })
        .filter(|n| n.tag.as_deref().is_none_or(|t| scope.has(t)))
        .collect())
}

// ---------- pens ----------

/// The measurements to show: the given ones, or those saved for the unit or its template,
/// or the measurements of the unit itself, or of what belongs to it.
fn pens(
    asked: Option<&str>,
    saved: Option<&[String]>,
    catalog: &BTreeMap<String, TrendTag>,
    scope: &Scope,
    unit: &str,
) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut add = |t: &str| {
        // A saved name is an attribute of the unit; other objects have their full name.
        let own = format!("{unit}.{t}");
        let t = if catalog.contains_key(&own) { &own } else { t };
        if catalog.contains_key(t) && !out.iter().any(|x| x == t) {
            out.push(t.to_string());
        }
    };
    if let Some(tags) = asked {
        tags.split(',').map(str::trim).for_each(&mut add);
    } else if let Some(tags) = saved {
        tags.iter().for_each(|t| add(t));
    }
    if asked.is_some() || saved.is_some() {
        out.truncate(MAX_PENS);
        return out;
    }
    // A role from the template says more than a guess from the name.
    for (own, known) in [(true, true), (true, false), (false, true), (false, false)] {
        let tags = catalog
            .values()
            .filter(|t| matches!(t.kind, "analog" | "flow"))
            .filter(|t| (t.kind_source == "model") == known)
            .map(|t| &t.name)
            .filter(|t| scope.is_own(t) == own && scope.has(t));
        out.extend(tags.cloned());
        if !out.is_empty() {
            break;
        }
    }
    out.truncate(USUAL_PENS);
    out
}

/// One chart per engineering unit, so that every line has an axis with its own scale.
fn charts(tags: Vec<String>, catalog: &BTreeMap<String, TrendTag>) -> Vec<Chart> {
    let mut out: Vec<Chart> = Vec::new();
    for tag in tags {
        let unit = catalog
            .get(&tag)
            .and_then(|t| t.unit.clone())
            .filter(|u| !u.trim().is_empty());
        let same = out
            .iter_mut()
            .find(|c| c.unit.is_some() && c.unit == unit && c.tags.len() < PENS_PER_CHART);
        match same {
            Some(c) => c.tags.push(tag),
            None => out.push(Chart {
                unit,
                tags: vec![tag],
            }),
        }
    }
    out
}

/// A value from `t` on. `first` to `last` and `lo` to `hi` differ when the samples of a
/// column were put together. `None`: no good value.
#[derive(Debug, Clone, PartialEq)]
pub struct Point {
    pub t: i64,
    pub v: Option<Envelope>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Envelope {
    pub first: f64,
    pub last: f64,
    pub lo: f64,
    pub hi: f64,
}

/// Curves of the charts, by tag.
pub type Curves = HashMap<String, Vec<Point>>;

pub async fn curves(st: &ApiState, r: &Report) -> Pg<Curves> {
    let client = skipper_historian::connect(&st.historian_conn).await?;
    let (from, to) = (at(r.run.start), at(r.to));
    let bucket = Duration::from_millis(((r.to - r.run.start) / COLUMNS).max(1) as u64);
    let mut out = Curves::new();
    for tag in r.charts.iter().flat_map(|c| &c.tags) {
        let raw = |p: &reader::HistoryPoint, t: i64| Point {
            t,
            v: p.value_num
                .filter(|v| p.quality.is_good() && v.is_finite())
                .map(|v| Envelope {
                    first: v,
                    last: v,
                    lo: v,
                    hi: v,
                }),
        };
        let before = reader::last_before(&client, tag, from).await?;
        let mut points: Vec<Point> = before.iter().map(|p| raw(p, r.run.start)).collect();
        if reader::count(&client, tag, from, to).await? <= 2 * COLUMNS {
            let rows = reader::raw(&client, tag, from, to, 2 * COLUMNS).await?;
            points.extend(rows.iter().map(|p| raw(p, ms(p.ts))));
        } else {
            let rows = reader::envelope(&client, tag, from, to, bucket).await?;
            points.extend(rows.iter().map(|e| Point {
                t: ms(e.bucket),
                v: match (e.first, e.last, e.min, e.max) {
                    (Some(first), Some(last), Some(lo), Some(hi)) => Some(Envelope {
                        first,
                        last,
                        lo,
                        hi,
                    }),
                    _ => None,
                },
            }));
        }
        out.insert(tag.clone(), points);
    }
    Ok(out)
}

// ---------- the report ----------

/// Step texts and the saved pens. Scopes: the unit, its template, the templates that is
/// derived from, `*`.
async fn labels(
    st: &ApiState,
    langs: &[String],
    scopes: &[String],
) -> Result<(Vec<crate::steptext::StepText>, Option<Vec<String>>), String> {
    let client = trend::config_client(st)
        .await
        .map_err(|_| "no configuration database".to_string())?;
    let texts = crate::steptext::list(&client, langs, true)
        .await
        .map_err(|e| e.to_string())?;
    let views = crate::steptext::views(&client)
        .await
        .map_err(|e| e.to_string())?;
    let saved = scopes.iter().find_map(|s| {
        views
            .iter()
            .find(|v| v.phase == VIEW && v.scope == *s)
            .map(|v| v.attributes.clone())
    });
    Ok((texts, saved))
}

/// `role`: what the reader may see.
pub async fn report(
    st: &ApiState,
    role: &crate::roles::Scope,
    q: &ReportQ,
) -> Result<Report, Response> {
    let internal = |e: tokio_postgres::Error| super::internal(e);
    let client = skipper_historian::connect(&st.historian_conn)
        .await
        .map_err(|e| (StatusCode::SERVICE_UNAVAILABLE, e.to_string()).into_response())?;
    let gone = || (StatusCode::NOT_FOUND, "no such batch").into_response();
    if !role.sees(&q.unit) {
        return Err(gone());
    }
    let all = match events(&client, &q.unit, &q.batch).await {
        Err(e) if no_table(&e) => return Err(gone()),
        r => r.map_err(internal)?,
    };
    let folded = trend::fold(&pick_run(all, q.start));
    let Some(batch) = folded.into_iter().next() else {
        return Err(gone());
    };
    let Some(run) = run_of(&client, &q.unit, &q.batch, batch.start)
        .await
        .map_err(internal)?
    else {
        return Err(gone());
    };
    let to = run.end.unwrap_or_else(|| ms(Utc::now())).max(run.start);
    // Times are in ms, the databases have µs: include the last ms.
    let (from_ts, to_ts) = (at(run.start), at(to + 1));

    let objects: Vec<ObjectInfo> = st
        .live
        .objects
        .read()
        .map(|o| o.clone())
        .unwrap_or_default();
    let unit = objects.iter().find(|o| o.name == run.unit);
    let langs = trend::lang_order(st, q.lang.as_deref());
    let lang = langs.first().cloned().unwrap_or_default();
    let scope = Scope::new(&objects, &run.unit);
    let mut catalog = trend::catalog(st).await;
    catalog.retain(|tag, _| role.sees_tag(tag));
    let mut warnings = Vec::new();

    let mut scopes = vec![run.unit.clone()];
    scopes.extend(unit.iter().flat_map(|u| u.templates.iter().cloned()));
    scopes.push("*".into());
    let (texts, saved) = labels(st, &langs, &scopes).await.unwrap_or_else(|e| {
        warn!(error = %e, "batch report without step texts");
        warnings.push("steptexts");
        Default::default()
    });
    let end = run.end;
    let steps = batch
        .steps
        .into_iter()
        .map(|mut s| {
            s.end = s.end.or(end);
            let text = s.step_no.and_then(|no| {
                scopes
                    .iter()
                    .find_map(|sc| texts.iter().find(|t| t.step_no == no && t.scope == *sc))
            });
            Step {
                text: text.map(|t| t.text.clone()),
                phase: text.and_then(|t| t.phase.clone()),
                span: s,
            }
        })
        .collect();
    let mut holds = batch.holds;
    holds.iter_mut().for_each(|h| h.end = h.end.or(end));

    let mut same_work = same_work(&client, &run).await.map_err(internal)?;
    same_work.retain(|r| role.sees(&r.unit));

    let mut alarms = match journal(&client, &scope, from_ts, to_ts).await {
        Ok((entries, cut)) => {
            if cut {
                warnings.push("alarms_cut");
            }
            fold_alarms(&entries, run.start)
        }
        Err(e) if no_table(&e) => Vec::new(),
        Err(e) => {
            warn!(error = %e, "batch report without alarms");
            warnings.push("alarms");
            Vec::new()
        }
    };
    alarms.retain(|a| role.sees_tag(&a.tag));
    if let Ok(tags) = st.live.tags.read() {
        // The journal has the base language only; the definition knows the translations.
        for a in &mut alarms {
            let def = tags
                .get(&a.tag)
                .and_then(|t| t.alarms.iter().find(|d| d.name == a.alarm));
            if let Some(d) = def {
                a.message = pick(&a.message, &d.translate(&a.message), &lang).to_string();
            }
        }
    }

    let mut acts = Vec::new();
    match &st.audit_log {
        None => warnings.push("actions"),
        Some(log) => match actions(log, &scope, from_ts, to_ts, &catalog).await {
            Ok((list, cut)) => {
                acts = list;
                if cut {
                    warnings.push("actions_cut");
                }
            }
            Err(e) => {
                warn!(error = %e, "batch report without operator actions");
                warnings.push("actions");
            }
        },
    }
    acts.retain(|a| role.sees_tag(&a.tag));
    if alarms.len() > MAX_ROWS {
        alarms.truncate(MAX_ROWS);
        warnings.push("alarms_cut");
    }
    if acts.len() > MAX_ROWS {
        acts.truncate(MAX_ROWS);
        warnings.push("actions_cut");
    }
    warnings.sort_unstable();
    warnings.dedup();

    let mut notes = notes(&client, &scope, from_ts, to_ts)
        .await
        .map_err(internal)?;
    notes.retain(|n| n.tag.as_deref().is_none_or(|t| role.sees_tag(t)));
    let tags = pens(
        q.tags.as_deref(),
        saved.as_deref(),
        &catalog,
        &scope,
        &run.unit,
    );
    Ok(Report {
        unit_description: unit
            .map(|u| pick(&u.description, &u.description_i18n, &lang).to_string())
            .unwrap_or_default(),
        template: unit.map(|u| u.template.clone()),
        charts: charts(tags, &catalog),
        run,
        to,
        steps,
        holds,
        same_work,
        alarms,
        actions: acts,
        notes,
        warnings,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev(ts: i64, level: &str, event: &str) -> Ev {
        Ev {
            ts,
            unit: "U".into(),
            work_id: None,
            batch_id: "1".into(),
            level: level.into(),
            element: "1".into(),
            step_no: None,
            event: event.into(),
            product: None,
            recipe: None,
        }
    }

    #[test]
    fn a_batch_id_that_is_used_again_is_another_run() {
        let all = vec![
            ev(1, "batch", "start"),
            ev(2, "step", "start"),
            ev(3, "batch", "end"),
            ev(9, "batch", "start"),
        ];
        let times =
            |start| -> Vec<i64> { pick_run(all.clone(), start).iter().map(|e| e.ts).collect() };
        assert_eq!(times(Some(1)), [1, 2, 3]);
        assert_eq!(times(None), [9]);
        assert!(times(Some(5)).is_empty());
        assert!(pick_run(vec![], None).is_empty());
    }

    fn entry(t: i64, event: &str) -> JournalEntry {
        JournalEntry {
            id: t,
            ts: at(t),
            tag: "U.PV".into(),
            alarm: "HI".into(),
            event: event.into(),
            priority: 2,
            message: "High".into(),
            value: None,
            user: (event == "acked").then(|| "anna".into()),
            reason: None,
            until: None,
        }
    }

    #[test]
    fn alarms_become_one_row_per_time_they_came_up() {
        let rows = |list: &[(i64, &str)], from| {
            let e: Vec<_> = list.iter().map(|(t, e)| entry(*t, e)).collect();
            fold_alarms(&e, from)
                .into_iter()
                .map(|a| (a.raised, a.cleared, a.acked, a.acked_by))
                .collect::<Vec<_>>()
        };
        let anna = Some("anna".to_string());
        // Twice, with one acknowledgement at the end.
        let twice = [
            (10, "raised"),
            (12, "cleared"),
            (14, "raised"),
            (15, "cleared"),
            (20, "acked"),
            (20, "normal"),
        ];
        assert_eq!(
            rows(&twice, 0),
            [
                (10, Some(12), Some(20), anna.clone()),
                (14, Some(15), Some(20), anna.clone())
            ]
        );
        // Still active when the batch started, and one that was over by then.
        assert_eq!(
            rows(
                &[(1, "raised"), (2, "acked"), (30, "cleared"), (30, "normal")],
                10
            ),
            [(1, Some(30), Some(2), anna)]
        );
        assert!(rows(&[(1, "raised"), (2, "cleared")], 10).is_empty());
        // The journal starts halfway.
        assert!(rows(&[(11, "cleared"), (12, "acked")], 10).is_empty());
    }

    fn tag(name: &str, unit: Option<&str>, kind: &'static str) -> (String, TrendTag) {
        let t = TrendTag {
            name: name.into(),
            unit: unit.map(Into::into),
            kind,
            ..Default::default()
        };
        (name.into(), t)
    }

    #[test]
    fn pens_and_charts() {
        let cat: BTreeMap<_, _> = [
            tag("U.Step", None, "state"),
            tag("U.T1", Some("°C"), "analog"),
            tag("U.T2", Some("°C"), "analog"),
            tag("U.F", Some("l/h"), "flow"),
            tag("V.X", None, "analog"),
        ]
        .into();
        let scope = Scope::new(&[], "U");
        let usual = pens(None, None, &cat, &scope, "U");
        assert_eq!(usual, ["U.F", "U.T1", "U.T2"]);
        let saved = ["T2".to_string(), "V.X".into(), "Gone".into(), "T2".into()];
        assert_eq!(pens(None, Some(&saved), &cat, &scope, "U"), ["U.T2", "V.X"]);
        assert_eq!(
            pens(Some("U.Step"), Some(&saved), &cat, &scope, "U"),
            ["U.Step"]
        );
        assert!(pens(Some(""), None, &cat, &scope, "U").is_empty());
        // With roles in the model, guesses are left out.
        let mut known = cat.clone();
        if let Some(t) = known.get_mut("U.T1") {
            t.kind_source = "model";
        }
        assert_eq!(pens(None, None, &known, &scope, "U"), ["U.T1"]);
        let c = charts(usual, &cat);
        assert_eq!(c.len(), 2);
        assert_eq!(c[1].tags, ["U.T1", "U.T2"]);
    }

    /// Needs SKIPPER_TEST_PG; skipped otherwise. Runs in a schema of its own.
    #[tokio::test]
    #[allow(clippy::unwrap_used)]
    async fn batches_and_alarms_from_the_database() {
        let Ok(conn) = std::env::var("SKIPPER_TEST_PG") else {
            return;
        };
        let mut c = skipper_historian::connect(&conn).await.unwrap();
        let schema = format!("batchreport_test_{}", std::process::id());
        c.batch_execute(&format!(
            "CREATE SCHEMA {schema}; SET search_path = {schema}"
        ))
        .await
        .unwrap();
        let find = |search: Option<&str>, from, to| Find {
            from: at(from),
            to: at(to),
            unit: None,
            search: search.map(Into::into),
            limit: 10,
        };
        // Before the first batch there is no table.
        assert!(runs(&c, &find(None, 0, 99)).await.unwrap().is_empty());
        skipper_events::schema::migrate(&mut c).await.unwrap();
        skipper_alarms::journal::migrate(&mut c).await.unwrap();
        c.batch_execute(
            "INSERT INTO batch_event (ts, unit, work_id, batch_id, level, element, step_no, event, product, source)
             SELECT to_timestamp(t), u, w, b, l, e, s, k, p, 'x' FROM (VALUES
               (10, 'U1', 'W1', '7',   'batch', '7', NULL, 'start', 'old'),
               (11, 'U1', 'W1', '7',   'step',  '5', 5,    'start', 'milk'),
               (20, 'U1', 'W1', '7',   'step',  '5', 5,    'end',   'milk'),
               (20, 'U1', 'W1', '7',   'batch', '7', NULL, 'end',   'milk'),
               -- The end of this one was missed; the same id comes back later.
               (30, 'U1', 'W2', '8',   'batch', '8', NULL, 'start', NULL),
               (40, 'U1', 'W1', '7',   'batch', '7', NULL, 'start', NULL),
               (15, 'U2', 'W1', '9_9', 'batch', '9', NULL, 'start', NULL)
             ) v(t, u, w, b, l, e, s, k, p);
             INSERT INTO alarm_event (ts, tag, alarm, event, priority, message)
             SELECT to_timestamp(t), g, 'HI', k, 2, 'High' FROM (VALUES
               (1, 'U1.PV', 'raised'), (2, 'U1.PV', 'cleared'), (5, 'U1.PV', 'raised'),
               (6, 'U1.PV', 'acked'), (12, 'U1.PV', 'cleared'), (12, 'U1.PV', 'normal'),
               (13, 'U1.PV', 'raised'), (25, 'U1.PV', 'cleared'), (14, 'U2.PV', 'raised')
             ) v(t, g, k)",
        )
        .await
        .unwrap();
        let brief = |r: &[Run]| -> Vec<(String, i64, Option<i64>, &str)> {
            r.iter()
                .map(|r| {
                    let s = |ms: i64| ms / 1000;
                    (r.batch_id.clone(), s(r.start), r.end.map(s), r.status)
                })
                .collect()
        };
        let all = runs(&c, &find(None, 0, 99_000)).await.unwrap();
        let first = ("7".to_string(), 10, Some(20), "done");
        assert_eq!(
            brief(&all),
            [
                ("7".into(), 40, None, "running"),
                ("8".into(), 30, Some(40), "no_end"),
                ("9_9".into(), 15, None, "running"),
                first.clone(),
            ]
        );
        // The product can be written after the batch id.
        assert_eq!(all[3].product.as_deref(), Some("milk"));
        let early = runs(&c, &find(None, 0, 12_000)).await.unwrap();
        assert_eq!(brief(&early), [first]);
        let hit = runs(&c, &find(Some("9_"), 0, 0)).await.unwrap();
        assert_eq!(hit.len(), 1, "_ is not a wildcard");
        let others = same_work(&c, &all[3]).await.unwrap();
        assert_eq!(
            brief(&others),
            [
                ("9_9".into(), 15, None, "running"),
                ("7".into(), 40, None, "running")
            ]
        );
        assert_eq!(events(&c, "U1", "7").await.unwrap().len(), 5);

        let scope = Scope::new(&[], "U1");
        let (entries, cut) = journal(&c, &scope, at(10_000), at(20_000)).await.unwrap();
        let rows: Vec<_> = fold_alarms(&entries, 10_000)
            .iter()
            .map(|a| (a.raised, a.cleared, a.acked))
            .collect();
        assert!(!cut);
        assert_eq!(
            rows,
            [(5_000, Some(12_000), Some(6_000)), (13_000, None, None)]
        );
        c.batch_execute(&format!("DROP SCHEMA {schema} CASCADE"))
            .await
            .unwrap();
    }
}
